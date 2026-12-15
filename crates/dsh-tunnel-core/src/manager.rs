//! Each start has one supervisor. All waiters observe the same watch channel.
//! The supervisor owns the process group until cleanup succeeds, including retries.
use crate::{
    Error, Result,
    endpoint::{Endpoint, LOCAL},
    http::{self, Probe},
    launch::Runtime,
    process::Tree,
    ssh::{self, Mode, Ssh},
    web_auth::{Handoff, Link},
};
use futures::future::join_all;
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    sync::{Notify, watch},
    time::{sleep, timeout},
};
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct LocalState {
    pub state: &'static str,
    pub port: u16,
    pub owned: bool,
    pub error: Option<String>,
}
impl LocalState {
    pub fn busy(&self) -> bool {
        self.owned || matches!(self.state, "starting" | "running" | "stopping")
    }
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TunnelView {
    pub endpoint_id: String,
    pub state: &'static str,
    pub url: String,
    pub pid: Option<u32>,
    pub active: bool,
    pub error: Option<String>,
    pub auth_required: bool,
    pub auth_available: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Local(LocalState),
    Tunnel(TunnelView),
    Endpoints(Vec<Endpoint>),
}
type Emit = Arc<dyn Fn(Event) + Send + Sync>;
#[derive(Clone)]
struct State {
    phase: &'static str,
    pid: Option<u32>,
    active: bool,
    error: Option<Error>,
    required: bool,
    link: Option<Link>,
}
impl State {
    fn new(phase: &'static str) -> Self {
        Self {
            phase,
            pid: None,
            active: phase == "starting",
            error: None,
            required: false,
            link: None,
        }
    }
    fn event(&self, e: &Endpoint) -> Event {
        let error = self.error.map(Error::text);
        if e.is_local() {
            Event::Local(LocalState {
                state: self.phase,
                owned: self.pid.is_some(),
                port: e.port(),
                error,
            })
        } else {
            Event::Tunnel(TunnelView {
                endpoint_id: e.id.clone(),
                state: self.phase,
                url: e.url(),
                pid: self.pid,
                active: self.active,
                error,
                auth_required: self.required,
                auth_available: self.link.is_some(),
            })
        }
    }
}
struct Record {
    endpoint: Endpoint,
    state: watch::Sender<State>,
    stop: Notify,
    emit: Emit,
}
impl Record {
    fn new(endpoint: Endpoint, state: State, emit: Emit) -> Arc<Self> {
        Arc::new(Self {
            endpoint,
            state: watch::channel(state).0,
            stop: Notify::new(),
            emit,
        })
    }
    fn view(&self) -> Event {
        self.state.borrow().event(&self.endpoint)
    }
    fn update(&self, f: impl FnOnce(&mut State)) {
        let mut event = None;
        self.state.send_modify(|s| {
            let prev = s.event(&self.endpoint);
            f(s);
            let next = s.event(&self.endpoint);
            if next != prev {
                event = Some(next)
            }
        });
        if let Some(ev) = event {
            (self.emit)(ev)
        }
    }
    fn finish(&self, err: Option<Error>) {
        self.update(|s| {
            *s = State::new(if err.is_some() { "error" } else { "stopped" });
            s.error = err;
        })
    }
    async fn settled(&self) -> Result<Event> {
        let mut rx = self.state.subscribe();
        let s = rx
            .wait_for(|s| !matches!(s.phase, "starting" | "stopping"))
            .await
            .map_err(|_| Error::Internal)?;
        match s.error {
            Some(err) => Err(err),
            None => Ok(s.event(&self.endpoint)),
        }
    }
    async fn stop(&self, quit: bool) -> Result<Event> {
        let mut signal = false;
        self.update(|s| {
            if s.active && s.phase != "stopping" {
                signal = true;
                s.phase = "stopping";
                s.error = None
            }
        });
        if signal {
            self.stop.notify_one()
        }
        if !self.state.borrow().active {
            if !quit && self.endpoint.is_local() && self.state.borrow().phase == "running" {
                return Err(Error::External);
            }
            return Ok(self.view());
        }
        self.settled().await
    }
}
struct Registry {
    records: HashMap<String, Arc<Record>>,
    closing: bool,
}
pub struct Manager {
    inner: Mutex<Registry>,
    pub ssh: Ssh,
    store: Handoff,
    emit: Emit,
    #[cfg(test)]
    pub(crate) fail_stop: std::sync::atomic::AtomicBool,
}
impl Manager {
    pub fn new(local: Endpoint, ssh: Ssh, store: Handoff, emit: Emit) -> Arc<Self> {
        let record = Record::new(local, State::new("stopped"), emit.clone());
        Arc::new(Self {
            inner: Mutex::new(Registry {
                closing: false,
                records: HashMap::from([(LOCAL.to_owned(), record)]),
            }),
            ssh,
            store,
            emit,
            #[cfg(test)]
            fail_stop: false.into(),
        })
    }
    fn record(&self, id: &str) -> Option<Arc<Record>> {
        self.inner.lock().unwrap().records.get(id).cloned()
    }
    fn all(&self) -> Vec<Arc<Record>> {
        self.inner
            .lock()
            .unwrap()
            .records
            .values()
            .cloned()
            .collect()
    }
    pub fn local(&self) -> LocalState {
        let Event::Local(s) = self.record(LOCAL).unwrap().view() else {
            unreachable!()
        };
        s
    }
    pub fn tunnels(&self) -> Vec<TunnelView> {
        self.all()
            .iter()
            .filter_map(|r| {
                if let Event::Tunnel(t) = r.view() {
                    Some(t)
                } else {
                    None
                }
            })
            .collect()
    }
    pub fn active(&self, id: &str) -> bool {
        self.record(id).is_some_and(|r| r.state.borrow().active)
    }
    pub async fn inspect(&self, e: &Endpoint) -> LocalState {
        let current = self.record(LOCAL).unwrap();
        if current.state.borrow().active {
            return self.local();
        }
        let mut next = match http::probe(e.port()).await {
            Probe::Dsh | Probe::Auth => State::new("running"),
            Probe::Free => State::new("stopped"),
            Probe::Occupied => State::new("error"),
        };
        if next.phase == "error" {
            next.error = Some(Error::Occupied(e.port()))
        }
        let ev = next.event(e);
        let changed = {
            let mut inner = self.inner.lock().unwrap();
            let old = &inner.records[LOCAL];
            if Arc::ptr_eq(&current, old) && !old.state.borrow().active && old.view() != ev {
                inner.records.insert(
                    LOCAL.into(),
                    Record::new(e.clone(), next, self.emit.clone()),
                );
                true
            } else {
                false
            }
        };
        if changed {
            (self.emit)(ev)
        }
        self.local()
    }
    pub fn claim(
        self: &Arc<Self>,
        e: Endpoint,
        runtime: Option<Runtime>,
    ) -> Result<impl Future<Output = Result<Event>> + use<>> {
        if e.is_local() != runtime.is_some() {
            return Err(Error::Internal);
        }
        let (record, launch) = {
            let mut inner = self.inner.lock().unwrap();
            if inner.closing {
                return Err(Error::Busy);
            }
            if let Some(old) = inner.records.get(&e.id)
                && old.state.borrow().active
            {
                let s = old.state.borrow();
                if !e.same_connection(&old.endpoint) {
                    return Err(if !e.is_local() {
                        Error::Disconnect
                    } else if s.phase == "starting" {
                        Error::OtherPort
                    } else {
                        Error::PortBusy
                    });
                }
                if s.phase == "stopping" {
                    return Err(Error::Busy);
                }
                if s.phase == "error" {
                    return Err(if e.is_local() {
                        Error::PortBusy
                    } else {
                        Error::SshStop
                    });
                }
                (old.clone(), false)
            } else {
                if !e.is_local()
                    && inner
                        .records
                        .values()
                        .any(|r| r.endpoint.local_port == e.local_port && r.state.borrow().active)
                {
                    return Err(Error::Assigned(e.port()));
                }
                let r = Record::new(e.clone(), State::new("starting"), self.emit.clone());
                inner.records.insert(e.id, r.clone());
                (r, true)
            }
        };
        if launch {
            (self.emit)(record.view());
            let this = self.clone();
            let r = record.clone();
            tokio::spawn(async move {
                this.supervise(r, runtime).await;
            });
        }
        Ok(async move { record.settled().await })
    }
    pub async fn stop(&self, id: &str) -> Result<Option<Event>> {
        match self.record(id) {
            Some(r) => r.stop(false).await.map(Some),
            None => Ok(None),
        }
    }
    pub async fn shutdown(&self) -> Result<()> {
        self.inner.lock().unwrap().closing = true;
        let records = self.all();
        let results = join_all(records.iter().map(|r| r.stop(true))).await;
        if results.iter().any(Result::is_err) {
            self.inner.lock().unwrap().closing = false;
            return Err(Error::Stop);
        }
        Ok(())
    }
    async fn prepare(
        &self,
        e: &Endpoint,
        runtime: Option<Runtime>,
    ) -> Result<Option<tokio::process::Command>> {
        let port = e.port();
        if let Some(rt) = runtime {
            match http::probe(port).await {
                Probe::Dsh | Probe::Auth => return Ok(None),
                Probe::Occupied => return Err(Error::Occupied(port)),
                Probe::Free => (),
            }
            self.store.clear(port).map_err(|_| Error::Start)?;
            Ok(Some(rt.web(port).await))
        } else {
            tokio::task::yield_now().await;
            if !http::available(port) {
                return Err(Error::Taken(port));
            }
            self.ssh.command(e, Mode::Tunnel).map(Some)
        }
    }
    async fn supervise(self: Arc<Self>, r: Arc<Record>, runtime: Option<Runtime>) {
        let e = &r.endpoint;
        let local = e.is_local();
        let port = e.port();
        let ready = tokio::select! {biased;
        _=r.stop.notified()=>{r.finish(None);return},
        v=self.prepare(e,runtime)=>v
        };
        let mut cmd = match ready {
            Err(err) => {
                r.finish(Some(err));
                return;
            }
            Ok(None) => {
                r.update(|s| {
                    *s = State::new(if s.phase == "stopping" {
                        "stopped"
                    } else {
                        "running"
                    })
                });
                return;
            }
            Ok(Some(cmd)) => cmd,
        };
        if r.state.borrow().phase == "stopping" {
            r.finish(None);
            return;
        }
        let mut tree = match Tree::spawn(&mut cmd, false) {
            Ok(t) => t,
            Err(err) => {
                r.finish(Some(if !local {
                    Error::SshStart
                } else if err.kind() == std::io::ErrorKind::NotFound {
                    Error::Missing
                } else {
                    Error::Start
                }));
                return;
            }
        };
        let pid = tree.child.id();
        r.update(|s| s.pid = pid);
        let stdout = tree.child.stdout.take().unwrap();
        let stderr = tree.child.stderr.take().unwrap();
        let output = tokio::spawn(stdout_task(stdout, r.clone(), self.store.clone()));
        let tail = Arc::new(Mutex::new(Vec::new()));
        let mut diagnostic = tokio::spawn(drain(
            stderr,
            tail.clone(),
            if local { 8192 } else { 16384 },
        ));
        let mut reason = tokio::select! {biased;
        _=r.stop.notified()=>None,
        exit=tree.child.wait()=>{
        let _=timeout(Duration::from_millis(100),&mut diagnostic).await;
        let raw=tail.lock().unwrap();
        Some(if !local{ssh::diagnostic(&raw,exit.is_ok_and(|s|s.code().is_none()))}else if r.state.borrow().phase=="running"{Error::Stopped}else{startup_error(&raw)})
        },
        err=self.wait_ready(&r)=>Some(err)
        };
        loop {
            let failed = if local { Error::Stop } else { Error::SshStop };
            let grace = Duration::from_secs(if local { 5 } else { 1 });
            #[cfg(test)]
            let simulated = self
                .fail_stop
                .swap(false, std::sync::atomic::Ordering::SeqCst);
            #[cfg(not(test))]
            let simulated = false;
            if !simulated && tree.terminate(grace).await.is_ok() {
                break;
            }
            r.update(|s| {
                s.phase = "error";
                s.error = Some(failed);
                s.link = None
            });
            r.stop.notified().await;
            reason = None;
        }
        output.abort();
        let _ = output.await;
        diagnostic.abort();
        if local {
            let removed = self.store.remove(port);
            if reason.is_none()
                && (removed.is_err()
                    || wait_for_release(port, Duration::from_secs(5))
                        .await
                        .is_err())
            {
                reason = Some(Error::Stop)
            }
        }
        r.finish(reason)
    }
    async fn wait_ready(&self, r: &Record) -> Error {
        let e = &r.endpoint;
        let local = e.is_local();
        let wait = async {
            loop {
                if local {
                    match http::probe(e.port()).await {
                        Probe::Dsh => return false,
                        Probe::Auth if r.state.borrow().link.is_some() => return true,
                        _ => (),
                    }
                } else if let Some(auth) = http::ready(&e.url()).await {
                    return auth;
                }
                sleep(Duration::from_millis(if local { 250 } else { 200 })).await;
            }
        };
        let Ok(required) = timeout(Duration::from_secs(if local { 300 } else { 12 }), wait).await
        else {
            return if local {
                Error::Timeout
            } else {
                Error::NoResponse
            };
        };
        let fresh = if !local && required {
            self.ssh.read(e).await.ok().flatten()
        } else {
            None
        };
        r.update(|s| {
            if s.phase == "starting" {
                s.phase = if local { "running" } else { "connected" };
                s.required = required;
                if !local {
                    s.link = fresh
                }
            }
        });
        std::future::pending().await
    }
    pub async fn resolve(&self, e: &Endpoint) -> Result<Link> {
        let local = e.is_local();
        let id = &e.id;
        let r = self.record(id).ok_or(Error::Connect)?;
        let phase = if local { "running" } else { "connected" };
        if r.state.borrow().phase != phase {
            return Err(if local {
                Error::NotRunning
            } else {
                Error::Connect
            });
        }
        let cached = r.state.borrow().link.clone();
        let result = http::resolve(
            e.port(),
            cached,
            async {
                if local {
                    self.store.read(e.port())
                } else {
                    self.ssh.read(e).await.ok().flatten()
                }
            },
            !local,
        )
        .await?;
        if !self
            .record(id)
            .is_some_and(|current| Arc::ptr_eq(&current, &r))
            || r.state.borrow().phase != phase
        {
            return Err(if local { Error::Stopped } else { Error::Lost });
        }
        if !local {
            r.update(|s| s.link = result.0.query().is_some().then(|| result.clone()))
        }
        Ok(result)
    }
}
async fn wait_for_release(port: u16, limit: Duration) -> Result<()> {
    timeout(limit, async {
        while http::probe(port).await != Probe::Free {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .map_err(|_| Error::Stop)
}
async fn stdout_task(mut stream: impl AsyncRead + Unpin, r: Arc<Record>, store: Handoff) {
    let mut buf = [0; 4096];
    let mut line = vec![];
    let mut capturing = r.endpoint.is_local();
    while let Ok(n) = stream.read(&mut buf).await {
        if n == 0 {
            break;
        }
        if !capturing {
            continue;
        }
        for &b in &buf[..n] {
            if b == b'\n' {
                let p = r.endpoint.port();
                if let Some(link) = Link::from_line(&String::from_utf8_lossy(&line), p) {
                    let _ = store.publish(p, &link, r.state.borrow().pid);
                    r.update(|s| s.link = Some(link));
                    capturing = false;
                    break;
                }
                line.clear()
            } else if line.len() < 8192 {
                line.push(b)
            }
        }
    }
}
async fn drain(mut stream: impl AsyncRead + Unpin, tail: Arc<Mutex<Vec<u8>>>, limit: usize) {
    let mut buf = [0; 4096];
    while let Ok(n) = stream.read(&mut buf).await {
        if n == 0 {
            break;
        }
        let mut t = tail.lock().unwrap();
        t.extend_from_slice(&buf[..n]);
        let excess = t.len().saturating_sub(limit);
        t.drain(..excess);
    }
}
pub fn startup_error(bytes: &[u8]) -> Error {
    let s = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    if s.contains("未找到 npx")
        || s.contains("npx: not found")
        || s.contains("npx: command not found")
        || (s.contains("npx") && s.contains("not recognized"))
    {
        return Error::Npx;
    }
    if ["enotfound", "eai_again", "getaddrinfo"]
        .iter()
        .any(|p| s.contains(p))
        || s.contains("network") && (s.contains("failed") || s.contains("unavailable"))
    {
        return Error::Network;
    }
    if s.contains("etimedout")
        || s.contains("timeout") && (s.contains("network") || s.contains("fetch"))
    {
        return Error::DownloadTimeout;
    }
    Error::Start
}

#[cfg(test)]
mod tests;
