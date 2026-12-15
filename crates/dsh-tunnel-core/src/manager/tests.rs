use super::*;
use crate::{endpoint::LOCAL, launch::Layout};
use serde_json::json;
use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};
use tempfile::TempDir;
fn worker() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/worker.cjs")
}
// An external process binds after spawn. Keep each test's candidate unique
// and outside the OS ephemeral range used by concurrent HTTP clients.
fn port() -> u16 {
    use std::sync::atomic::AtomicU16;
    static NEXT: AtomicU16 = AtomicU16::new(36500);
    (0..1000)
        .map(|_| NEXT.fetch_add(1, Ordering::Relaxed))
        .find(|p| http::available(*p))
        .expect("free fixture port")
}
struct Setup {
    dir: TempDir,
    m: Arc<Manager>,
    e: Endpoint,
    events: Arc<Mutex<Vec<Event>>>,
}
impl Setup {
    fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let mut e = Endpoint::local();
        e.remote_port = port();
        let events = Arc::new(Mutex::new(vec![]));
        let log = events.clone();
        let exe = d.join(if cfg!(windows) { "ssh.cmd" } else { "ssh" });
        if mode != "missing" {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::write(
                    &exe,
                    format!(
                        "#!/bin/sh\ncd '{}'\nexec node '{}' {mode} \"$@\"\n",
                        d.display(),
                        worker().display()
                    ),
                )
                .unwrap();
                fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
            }
            #[cfg(windows)]
            fs::write(
                &exe,
                format!(
                    "@echo off\r\ncd /d \"{}\"\r\nnode \"{}\" {mode} %*\r\n",
                    d.display(),
                    worker().display()
                ),
            )
            .unwrap();
        }
        let ssh = Ssh {
            executable: exe,
            identity: d.join("id"),
            known_hosts: d.join("known_hosts"),
            isolated: false,
        };
        let m = Manager::new(
            e.clone(),
            ssh,
            Handoff {
                dir: d.join("records"),
                owner: "test".into(),
            },
            Arc::new(move |ev| log.lock().unwrap().push(ev)),
        );
        Self { dir, m, e, events }
    }
    fn runtime(&self, mode: &str) -> Runtime {
        let home = self.dir.path().to_path_buf();
        Runtime::new(
            Layout {
                resources: home.clone(),
                dsh_home: home.clone(),
                home,
                isolated: true,
            },
            &format!(
                "node \"{}\" {mode} @deepseek-ai/dsh@next",
                worker().display()
            ),
        )
        .unwrap()
    }
    fn remote(&self) -> Endpoint {
        Endpoint::parse(&json!({"id":"test","name":"test","sshHost":"alias","sshUser":"fixture","sshPort":22,"localPort":self.e.port()})).unwrap()
    }
    async fn start(&self, mode: &str) -> Result<Event> {
        self.m
            .claim(self.e.clone(), Some(self.runtime(mode)))?
            .await
    }
    async fn tunnel(&self) -> Result<Event> {
        self.m.claim(self.remote(), None)?.await
    }
}
async fn until(check: impl Fn() -> bool) {
    timeout(Duration::from_secs(9), async {
        while !check() {
            sleep(Duration::from_millis(30)).await
        }
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn authenticated_child_publish_stop_and_privacy() {
    let f = Setup::new("unused");
    let p = f.e.port();
    f.start("auth").await.unwrap();
    assert!(f.m.local().owned);
    assert!(f.m.store.read(p).is_some());
    assert!(f.m.resolve(&f.e).await.unwrap().value().contains("?token="));
    assert!(!format!("{:?}", f.events.lock().unwrap()).contains("token"));
    let external = Setup::new("unused");
    let state = external.m.inspect(&f.e).await;
    assert!(!state.owned);
    assert_eq!(state.state, "running");
    external.m.inspect(&f.e).await;
    assert_eq!(external.events.lock().unwrap().len(), 1);
    external
        .m
        .claim(f.e.clone(), Some(external.runtime("missing")))
        .unwrap()
        .await
        .unwrap();
    assert_eq!(external.m.stop(LOCAL).await.err(), Some(Error::External));
    assert_eq!(external.m.resolve(&f.e).await.err(), Some(Error::NoLink));
    external
        .m
        .store
        .publish(p, &f.m.store.read(p).unwrap(), Some(999999))
        .unwrap();
    assert!(external.m.resolve(&f.e).await.is_ok());
    external.m.shutdown().await.unwrap();
    assert_eq!(http::probe(p).await, Probe::Auth);
    let (a, b) = tokio::join!(f.m.stop(LOCAL), f.m.stop(LOCAL));
    assert!(a.is_ok() && b.is_ok());
    assert!(f.m.store.read(p).is_none());
    assert_eq!(http::probe(p).await, Probe::Free)
}
#[tokio::test]
async fn coalesced_local_rejects_port_change_and_cancels_before_spawn() {
    let f = Setup::new("unused");
    let m = &f.m;
    let op = m.claim(f.e.clone(), Some(f.runtime("tree"))).unwrap();
    let second = m.claim(f.e.clone(), Some(f.runtime("tree"))).unwrap();
    let mut changed = f.e.clone();
    changed.remote_port = port();
    assert_eq!(
        m.claim(changed, Some(f.runtime("tree"))).err(),
        Some(Error::OtherPort)
    );
    m.shutdown().await.unwrap();
    assert_eq!(op.await, second.await);
    assert!(!f.dir.path().join("child.pid").exists());
    assert!(!m.local().owned)
}
#[tokio::test]
async fn spawn_errors_network_and_missing_install() {
    let f = Setup::new("missing");
    assert_eq!(f.start("network").await.err(), Some(Error::Network));
    let mut rt = f.runtime("none");
    rt.executable = f.dir.path().join("absent");
    assert_eq!(
        f.m.claim(f.e.clone(), Some(rt)).unwrap().await.err(),
        Some(Error::Missing)
    );
    assert_eq!(f.tunnel().await.err(), Some(Error::SshStart));
    for (text, error) in [
        ("ETIMEDOUT", Error::DownloadTimeout),
        ("未找到 npx", Error::Npx),
        ("unknown diagnostic", Error::Start),
    ] {
        assert_eq!(startup_error(text.as_bytes()), error)
    }
}
#[tokio::test]
async fn local_failed_termination_retries_and_blocks_restart() {
    let f = Setup::new("unused");
    f.start("legacy").await.unwrap();
    let external = Setup::new("unused");
    assert!(!external.m.inspect(&f.e).await.owned);
    f.m.fail_stop.store(true, Ordering::SeqCst);
    assert!(f.m.shutdown().await.is_err());
    assert!(f.m.local().owned);
    assert_eq!(f.start("legacy").await.err(), Some(Error::PortBusy));
    f.m.shutdown().await.unwrap();
    assert!(!f.m.local().owned)
}
#[tokio::test]
async fn tree_stop_early_exit_crash_and_start_cancel() {
    let external = Setup::new("unused");
    external.start("legacy").await.unwrap();
    for mode in ["tree", "early", "waiting", "crash"] {
        let f = Setup::new("unused");
        let path = f.dir.path().join("child.pid");
        let op = f.m.claim(f.e.clone(), Some(f.runtime(mode))).unwrap();
        until(|| path.is_file()).await;
        if mode == "waiting" {
            f.m.stop(LOCAL).await.unwrap();
            let _ = op.await;
        } else {
            op.await.unwrap();
            if mode == "crash" {
                until(|| f.m.local().state == "error" && !f.m.local().owned).await;
                assert_eq!(f.m.local().error, Some(Error::Stopped.text()))
            } else {
                f.m.stop(LOCAL).await.unwrap();
            }
        }
        assert_eq!(http::probe(f.e.port()).await, Probe::Free);
        assert_eq!(http::probe(external.e.port()).await, Probe::Dsh);
        assert_dead(&path);
    }
    external.m.shutdown().await.unwrap()
}
fn assert_dead(path: &Path) {
    let pid = fs::read_to_string(path).unwrap().parse::<u32>().unwrap();
    #[cfg(unix)]
    assert_eq!(
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid as i32), None),
        Err(nix::errno::Errno::ESRCH)
    );
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{OpenProcess, WaitForSingleObject},
        };
        let h = OpenProcess(0x00100000, 0, pid);
        if !h.is_null() {
            // Job accounting may reach zero before the process handle is signalled.
            let result = WaitForSingleObject(h, 2000);
            assert_eq!(result, 0, "descendant {pid} survived shutdown");
            CloseHandle(h);
        }
    }
}
#[tokio::test]
async fn ssh_claim_coalescing_guard_and_pending_stop() {
    let f = Setup::new("legacy");
    let m = &f.m;
    let e = f.remote();
    let a = m.claim(e.clone(), None).unwrap();
    let b = m.claim(e.clone(), None).unwrap();
    let mut other = e.clone();
    other.id = "alt".into();
    assert_eq!(m.claim(other, None).err(), Some(Error::Assigned(e.port())));
    let mut changed = e.clone();
    changed.ssh_port = Some(1);
    assert_eq!(m.claim(changed, None).err(), Some(Error::Disconnect));
    m.stop("test").await.unwrap();
    assert_eq!(a.await, b.await);
    assert!(!m.active("test"));
    assert!(m.claim(f.e.clone(), None).is_err());
    let Event::Tunnel(t) = f.tunnel().await.unwrap() else {
        panic!()
    };
    assert!(t.active);
    assert_eq!(t.state, "connected");
    m.fail_stop.store(true, Ordering::SeqCst);
    assert_eq!(m.stop("test").await.err(), Some(Error::SshStop));
    assert!(m.active("test"));
    m.stop("test").await.unwrap();
}
#[tokio::test]
async fn port_claim_released_and_retried() {
    let f = Setup::new("legacy");
    let l = TcpListener::bind(("127.0.0.1", f.e.port())).unwrap();
    assert_eq!(f.tunnel().await.err(), Some(Error::Taken(f.e.port())));
    assert!(!f.m.active("test"));
    drop(l);
    // Wait for a refused connection without racing the manager with another
    // bind. Retry the *same* endpoint once, and require a live SSH listener.
    wait_for_release(f.e.port(), Duration::from_secs(5))
        .await
        .unwrap();
    let Event::Tunnel(view) = f.tunnel().await.unwrap() else {
        panic!()
    };
    assert_eq!(view.state, "connected");
    assert!(view.pid.is_some());
    f.m.shutdown().await.unwrap()
}
#[tokio::test]
async fn ssh_auth_available_or_absent_and_private() {
    for mode in ["auth", "unavailable"] {
        let f = Setup::new(mode);
        let Event::Tunnel(t) = f.tunnel().await.unwrap() else {
            panic!()
        };
        assert!(t.auth_required);
        assert_eq!(t.auth_available, mode == "auth");
        assert!(!serde_json::to_string(&t).unwrap().contains("token"));
        let result = f.m.resolve(&f.remote()).await;
        if mode == "auth" {
            assert!(result.unwrap().value().ends_with("#dsh_tunnel_preview=web"))
        } else {
            assert_eq!(result.err(), Some(Error::NoLink))
        }
        f.m.shutdown().await.unwrap()
    }
}
#[tokio::test]
async fn disconnect_during_refresh_invalidates_result() {
    let f = Setup::new("refresh");
    f.tunnel().await.unwrap();
    let e = f.remote();
    let marker = f.dir.path().join("read");
    let (link, _) = tokio::join!(f.m.resolve(&e), async {
        until(|| fs::read_to_string(&marker).is_ok_and(|s| s == "second")).await;
        f.m.stop("test").await.unwrap()
    });
    assert!(matches!(link.err(), Some(Error::Lost | Error::NoLink)))
}
#[tokio::test]
async fn readiness_timeout_forces_uncooperative_ssh() {
    let f = Setup::new("unready");
    assert_eq!(f.tunnel().await.err(), Some(Error::NoResponse));
    assert!(!f.m.active("test"));
    until(|| http::available(f.e.port())).await;
}

#[tokio::test]
async fn failure_after_wrapper_exit_keeps_group_for_retry() {
    let f = Setup::new("unused");
    f.m.fail_stop.store(true, Ordering::SeqCst);
    f.start("crash").await.unwrap();
    until(|| f.m.local().state == "error").await;
    assert!(f.m.local().owned);
    assert_eq!(f.m.local().error, Some(Error::Stop.text()));
    f.m.stop(LOCAL).await.unwrap();
    assert_dead(&f.dir.path().join("child.pid"));
    assert!(http::available(f.e.port()));
}
#[tokio::test]
async fn external_listener_must_release_before_reporting_stopped() {
    let f = Setup::new("unused");
    f.start("legacy").await.unwrap();
    assert_eq!(
        wait_for_release(f.e.port(), Duration::from_millis(250)).await,
        Err(Error::Stop)
    );
    f.m.stop(LOCAL).await.unwrap();
    assert_eq!(
        wait_for_release(f.e.port(), Duration::from_millis(250)).await,
        Ok(())
    );
}
