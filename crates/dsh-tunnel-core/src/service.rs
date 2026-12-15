use crate::{
    Error, Result,
    endpoint::{Endpoint, LOCAL},
    http,
    launch::{Layout, Runtime},
    manager::{Event, LocalState, Manager, TunnelView},
    plugin::{Action, Plugin, Status as PluginStatus},
    ssh::Ssh,
    store::{self, Settings, Status, Store},
    web_auth::Handoff,
};
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    env,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::Mutex as AsyncMutex;

#[async_trait]
pub trait Host: Send + Sync {
    async fn ask_port(&self, port: u16, next: u16) -> bool;
    fn emit(&self, event: Event);
    fn open_url(&self, url: &str) -> Result<()>;
    fn copy(&self, text: &str) -> Result<()>;
    fn reveal(&self, path: &Path) -> Result<()>;
}
pub struct Paths {
    pub data: PathBuf,
    pub layout: Layout,
}
impl Paths {
    // Verification override. Keep settings, handoffs, SSH files and the DSH profile
    // together beneath a disposable root. Never fall back to real user data.
    pub fn isolated(root: &Path, resources: PathBuf) -> Self {
        let home = root.join("home");
        Self {
            data: root.join("data"),
            layout: Layout {
                dsh_home: home.join(".dsh"),
                resources,
                home,
                isolated: true,
            },
        }
    }
    pub fn resolve(resources: PathBuf) -> Result<Self> {
        if let Some(p) = env::var_os("DSH_TUNNEL_DATA_DIR") {
            if !Path::new(&p).is_absolute() {
                return Err(Error::Internal);
            }
            return Ok(Self::isolated(Path::new(&p), resources));
        }
        let home = dirs::home_dir().ok_or(Error::Internal)?;
        let data = dirs::data_dir().ok_or(Error::Internal)?.join("DSH Tunnel");
        let dsh_home = env::var_os("DSH_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".dsh"));
        Ok(Self {
            data,
            layout: Layout {
                resources,
                home,
                dsh_home,
                isolated: false,
            },
        })
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub endpoints: Vec<Endpoint>,
    pub tunnels: Vec<TunnelView>,
    pub local_dsh: LocalState,
}
#[derive(Serialize)]
pub struct Started {
    pub cancelled: bool,
    pub state: LocalState,
}
struct Data {
    entries: Vec<Endpoint>,
    settings: Settings,
    runtime: Runtime,
}
pub struct AppService {
    data: Mutex<Data>,
    paths: Paths,
    store: Store,
    pub status: Status,
    pub bad_settings: bool,
    pub manager: Arc<Manager>,
    host: Arc<dyn Host>,
    local_ops: AsyncMutex<()>,
    edits: AsyncMutex<()>,
    pairing: AsyncMutex<()>,
}
impl AppService {
    pub fn new(paths: Paths, host: Arc<dyn Host>) -> Result<Self> {
        if paths.layout.isolated {
            store::mkdir(&paths.layout.home)?
        }
        let store = Store(paths.data.join("endpoints.json"));
        let (mut entries, status) = store.load();
        entries.sort_by_key(|e| !e.is_local());
        let settings = Settings::load(&paths.data.join("settings.json"));
        let bad_settings = settings.is_err();
        let settings = settings.unwrap_or_default();
        let runtime = Runtime::new(paths.layout.clone(), &settings.dsh_launch_command)?;
        let ssh = Ssh {
            identity: paths.data.join("ssh/id_ed25519"),
            known_hosts: paths.layout.home.join(".ssh/known_hosts"),
            isolated: paths.layout.isolated,
            executable: "ssh".into(),
        };
        let handoff = Handoff {
            dir: paths.layout.home.join(".dsh-tunnel"),
            owner: uuid::Uuid::new_v4().to_string(),
        };
        let send = host.clone();
        let manager = Manager::new(
            entries[0].clone(),
            ssh,
            handoff,
            Arc::new(move |e| send.emit(e)),
        );
        Ok(Self {
            data: Mutex::new(Data {
                entries,
                settings,
                runtime,
            }),
            paths,
            store,
            status,
            bad_settings,
            manager,
            host,
            local_ops: AsyncMutex::new(()),
            edits: AsyncMutex::new(()),
            pairing: AsyncMutex::new(()),
        })
    }
    pub fn find(&self, id: &str) -> Result<Endpoint> {
        self.data
            .lock()
            .unwrap()
            .entries
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or(Error::Internal)
    }
    fn local(&self) -> Endpoint {
        self.data.lock().unwrap().entries[0].clone()
    }
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            endpoints: self.data.lock().unwrap().entries.clone(),
            tunnels: self.manager.tunnels(),
            local_dsh: self.manager.local(),
        }
    }
    pub async fn list(&self) -> Snapshot {
        self.manager.inspect(&self.local()).await;
        self.snapshot()
    }
    pub fn settings(&self) -> Settings {
        self.data.lock().unwrap().settings.clone()
    }
    fn runtime(&self) -> Runtime {
        self.data.lock().unwrap().runtime.clone()
    }
    pub async fn save_settings(&self, v: Value) -> Result<Settings> {
        let settings = Settings::parse(&v)?;
        let changed = self.settings().dsh_launch_command != settings.dsh_launch_command;
        if changed && self.manager.local().busy() {
            return Err(Error::CommandBusy);
        }
        let _serial = self.local_ops.lock().await;
        let mut data = self.data.lock().unwrap();
        let next = if data.settings.dsh_launch_command != settings.dsh_launch_command {
            if self.manager.local().busy() {
                return Err(Error::CommandBusy);
            }
            Some(Runtime::new(
                self.paths.layout.clone(),
                &settings.dsh_launch_command,
            )?)
        } else {
            None
        };
        store::json(&self.paths.data.join("settings.json"), &settings)?;
        if let Some(rt) = next {
            data.runtime = rt
        }
        data.settings = settings.clone();
        Ok(settings)
    }
    fn writable(&self) -> Result<()> {
        if self.status == Status::ReadOnly {
            Err(Error::ReadOnly)
        } else {
            Ok(())
        }
    }
    fn persist(&self, id: &str, next: Option<&Endpoint>) -> Result<()> {
        self.writable()?;
        let mut data = self.data.lock().unwrap();
        let mut items: Vec<_> = data
            .entries
            .iter()
            .filter(|e| e.id != id)
            .cloned()
            .collect();
        if let Some(e) = next {
            if e.is_local() {
                items.insert(0, e.clone())
            } else {
                items.push(e.clone())
            }
        }
        self.store.save(&items)?;
        data.entries = items.clone();
        drop(data);
        self.host.emit(Event::Endpoints(items));
        Ok(())
    }
    pub async fn save(&self, input: Value) -> Result<Endpoint> {
        let _edit = self.edits.lock().await;
        let e = Endpoint::parse(&input)?;
        if e.is_local() {
            return Err(Error::Internal);
        }
        if self.manager.active(&e.id) {
            if !self.find(&e.id)?.same_connection(&e) {
                return Err(Error::Disconnect);
            }
        } else if !http::available(e.port()) {
            return Err(Error::Taken(e.port()));
        }
        self.persist(&e.id, Some(&e))?;
        Ok(e)
    }
    pub async fn delete(&self, id: &str) -> Result<bool> {
        let _edit = self.edits.lock().await;
        if self.find(id)?.is_local() {
            return Err(Error::Internal);
        }
        self.writable()?;
        self.manager.stop(id).await?;
        self.persist(id, None)?;
        Ok(true)
    }
    pub async fn save_local(&self, v: Value) -> Result<Endpoint> {
        let _serial = self.local_ops.lock().await;
        let e = Endpoint::parse(
            &json!({"mode":"local","name":v["name"],"remotePort":v["remotePort"]}),
        )?;
        if self.local().port() != e.port() {
            if self.manager.local().busy() {
                return Err(Error::PortBusy);
            }
            if !http::available(e.port()) {
                return Err(Error::Taken(e.port()));
            }
        }
        self.persist(LOCAL, Some(&e))?;
        self.manager.inspect(&e).await;
        Ok(e)
    }
    pub async fn plugin(&self, action: Action) -> Result<PluginStatus> {
        let _serial = self.local_ops.lock().await;
        let state = self.manager.inspect(&self.local()).await;
        Plugin::new(&self.runtime())
            .apply(action, state.busy())
            .await
    }
    pub fn reveal(&self) -> Result<()> {
        self.host.reveal(&Plugin::new(&self.runtime()).package()?)
    }
    pub async fn start_local(&self) -> Result<Started> {
        let _serial = self.local_ops.lock().await;
        let mut e = self.local();
        let rt = self.runtime();
        let outcome = self.manager.claim(e.clone(), Some(rt.clone()))?.await;
        let mut cancelled = false;
        match outcome {
            Err(Error::Occupied(p)) => {
                let next = http::next(p)?;
                if self.host.ask_port(p, next).await {
                    self.writable()?;
                    e.remote_port = next;
                    self.manager.claim(e.clone(), Some(rt))?.await?;
                    self.persist(LOCAL, Some(&e))?;
                } else {
                    cancelled = true
                }
            }
            Err(err) => return Err(err),
            _ => (),
        }
        let state = self.manager.local();
        Ok(Started {
            cancelled: cancelled || state.state == "stopped",
            state,
        })
    }
    pub async fn stop_local(&self) -> Result<LocalState> {
        self.manager.stop(LOCAL).await?;
        Ok(self.manager.local())
    }
    pub async fn start(&self, id: &str) -> Result<TunnelView> {
        let op = {
            let _edit = self.edits.lock().await;
            self.manager.claim(self.find(id)?, None)?
        };
        match op.await? {
            Event::Tunnel(t) => Ok(t),
            _ => Err(Error::Internal),
        }
    }
    pub async fn stop(&self, id: &str) -> Result<Option<TunnelView>> {
        if id == LOCAL {
            return Err(Error::Internal);
        }
        match self.manager.stop(id).await? {
            Some(Event::Tunnel(t)) => Ok(Some(t)),
            _ => Ok(None),
        }
    }
    pub async fn access(&self, id: &str, copy: bool) -> Result<String> {
        let _serial = if id == LOCAL {
            Some(self.local_ops.lock().await)
        } else {
            None
        };
        let e = self.find(id)?;
        if e.is_local() {
            self.manager.inspect(&e).await;
        }
        let link = self.manager.resolve(&e).await?;
        if copy {
            self.host.copy(link.value())?
        } else {
            self.host.open_url(link.value())?
        }
        Ok(e.url())
    }
    pub async fn pair(&self, id: &str, password: &str, approved: &str) -> Result<()> {
        let _lock = self.pairing.lock().await;
        self.manager
            .ssh
            .pair(&self.find(id)?, password, approved)
            .await
    }
    pub async fn quit(&self) -> Result<()> {
        self.manager.shutdown().await
    }
}

#[cfg(test)]
mod tests;
