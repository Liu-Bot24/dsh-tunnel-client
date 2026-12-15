use super::*;
use crate::tray_model::model;
use std::{
    net::TcpListener,
    sync::atomic::{AtomicBool, Ordering},
};
#[derive(Default)]
struct Mock {
    accept: AtomicBool,
    asked: AtomicBool,
    opened: AtomicBool,
    copied: AtomicBool,
}
#[async_trait]
impl Host for Mock {
    async fn ask_port(&self, p: u16, next: u16) -> bool {
        assert!(next > p);
        self.asked.store(true, Ordering::SeqCst);
        self.accept.load(Ordering::SeqCst)
    }
    fn emit(&self, _: Event) {}
    fn open_url(&self, url: &str) -> Result<()> {
        assert!(url.contains("?token="));
        self.opened.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn copy(&self, text: &str) -> Result<()> {
        assert!(text.contains("?token="));
        self.copied.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn reveal(&self, path: &Path) -> Result<()> {
        assert!(path.is_file());
        Ok(())
    }
}
fn setup(p: u16) -> (tempfile::TempDir, Arc<Mock>, AppService) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::isolated(dir.path(), dir.path().into());
    let host = Arc::new(Mock::default());
    let mut e = Endpoint::local();
    e.remote_port = p;
    Store(paths.data.join("endpoints.json")).save(&[e]).unwrap();
    let worker = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/worker.cjs");
    store::json(&paths.data.join("settings.json"),&json!({"dshLaunchCommand":format!("node \"{}\" auth @deepseek-ai/dsh@latest",worker.display())})).unwrap();
    let svc = AppService::new(paths, host.clone()).unwrap();
    (dir, host, svc)
}
fn listener() -> TcpListener {
    TcpListener::bind(("127.0.0.1", 0)).unwrap()
}
#[tokio::test]
async fn fallback_cancel_accept_persist_and_owned_cleanup() {
    // Keep the fallback pair away from OS-assigned ephemeral ports in concurrent tests.
    let listener = (34000..35000)
        .find_map(|p| TcpListener::bind(("127.0.0.1", p)).ok())
        .unwrap();
    let p = listener.local_addr().unwrap().port();
    let (_dir, h, svc) = setup(p);
    let next = http::next(p).unwrap();
    assert!(http::available(next));
    assert_eq!(http::next(u16::MAX), Err(Error::NoPort));
    assert!(svc.start_local().await.unwrap().cancelled);
    assert!(h.asked.load(Ordering::SeqCst));
    assert_eq!(svc.local().port(), p);
    h.accept.store(true, Ordering::SeqCst);
    let started = svc.start_local().await.unwrap();
    assert!(started.state.owned);
    let port = started.state.port;
    assert_eq!(svc.store.load().0[0].port(), port);
    assert!(!svc.access(LOCAL, false).await.unwrap().contains("token"));
    svc.access(LOCAL, true).await.unwrap();
    assert!(h.opened.load(Ordering::SeqCst) && h.copied.load(Ordering::SeqCst));
    assert_eq!(
        svc.save_settings(json!({"dshLaunchCommand":"other"}))
            .await
            .err(),
        Some(Error::CommandBusy)
    );
    assert_eq!(
        svc.save_local(json!({"name":"host","remotePort":p}))
            .await
            .err(),
        Some(Error::PortBusy)
    );
    assert_eq!(
        svc.plugin(Action::Install).await.err(),
        Some(Error::InstallBusy)
    );
    assert_eq!(
        svc.plugin(Action::Uninstall).await.err(),
        Some(Error::UninstallBusy)
    );
    svc.manager.fail_stop.store(true, Ordering::SeqCst);
    assert_eq!(svc.quit().await, Err(Error::Stop));
    assert!(svc.manager.local().owned);
    assert_eq!(
        svc.plugin(Action::Install).await.err(),
        Some(Error::InstallBusy)
    );
    svc.quit().await.unwrap();
    assert!(http::available(port));
    assert!(!http::available(p));
}
#[tokio::test]
async fn read_only_delete_port_and_save_guards() {
    let l = listener();
    let p = l.local_addr().unwrap().port();
    let (_dir, _, mut svc) = setup(p);
    let mut remote = json!({"id":"one","name":"One","sshHost":"alias","localPort":p});
    assert_eq!(svc.save(remote.clone()).await.err(), Some(Error::Taken(p)));
    assert!(svc.delete(LOCAL).await.is_err());
    remote["localPort"] = json!(http::next(p).unwrap());
    svc.save(remote.clone()).await.unwrap();
    svc.status = Status::ReadOnly;
    assert_eq!(svc.delete("one").await.err(), Some(Error::ReadOnly));
    assert!(svc.find("one").is_ok());
    assert_eq!(svc.save(remote).await.err(), Some(Error::ReadOnly));
    assert_eq!(
        svc.save_local(json!({"name":"changed","remotePort":p}))
            .await
            .err(),
        Some(Error::ReadOnly)
    );
    svc.status = Status::Loaded;
    assert!(svc.delete("one").await.unwrap());
    assert_eq!(svc.snapshot().endpoints.len(), 1);
}
#[tokio::test]
async fn fifo_operations_and_recovery_after_error() {
    let p = listener().local_addr().unwrap().port();
    let (_d, _h, svc) = setup(p);
    let guard = svc.local_ops.lock().await;
    let mut first = Box::pin(svc.save_local(json!({"name":"","remotePort":p})));
    let mut second = Box::pin(svc.save_local(json!({"name":"new","remotePort":p})));
    assert!(futures::poll!(&mut first).is_pending());
    assert!(futures::poll!(&mut second).is_pending());
    drop(guard);
    assert!(futures::poll!(&mut second).is_pending());
    assert!(first.await.is_err());
    assert_eq!(second.await.unwrap().name, "new");
}
#[test]
fn tray_local_owned_external_remote_empty_and_retries() {
    let (_d, _h, svc) = setup(32271);
    let mut s = svc.snapshot();
    assert_eq!(model(&s)[2].children[0].label, "启动并打开");
    assert_eq!(model(&s)[3].children[0].label, "没有远程主机");
    s.local_dsh.state = "running";
    assert!(model(&s)[2].children[1].action.is_none());
    s.local_dsh.owned = true;
    assert_eq!(model(&s)[2].children[1].label, "停止");
    s.local_dsh.state = "error";
    assert_eq!(model(&s)[2].children[0].label, "重试停止");
    s.endpoints
        .push(Endpoint::parse(&json!({"id":"a","name":"a","sshHost":"a"})).unwrap());
    assert_eq!(
        model(&s)[3].children[0].children[0].action.as_deref(),
        Some("start:a")
    );
    s.tunnels.push(TunnelView {
        endpoint_id: "a".into(),
        state: "connected",
        url: String::new(),
        pid: None,
        active: true,
        error: None,
        auth_required: false,
        auth_available: false,
    });
    assert_eq!(
        model(&s)[3].children[0].children[1].action.as_deref(),
        Some("stop:a")
    );
    s.tunnels[0].state = "error";
    assert_eq!(model(&s)[3].children[0].children[0].label, "重试断开");
}

#[tokio::test]
async fn active_connection_can_only_be_renamed_and_failed_disconnect_preserves_entry() {
    let (dir, _, mut svc) = setup(35511);
    let file = dir
        .path()
        .join(if cfg!(windows) { "ssh.cmd" } else { "ssh" });
    let worker = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/worker.cjs");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(
            &file,
            format!(
                "#!/bin/sh\nexec node '{}' legacy \"$@\"\n",
                worker.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    std::fs::write(
        &file,
        format!("@echo off\r\nnode \"{}\" legacy %*\r\n", worker.display()),
    )
    .unwrap();
    Arc::get_mut(&mut svc.manager).unwrap().ssh.executable = file;
    let port = http::next(35520).unwrap();
    let mut v = json!({"name":"before","sshHost":"alias","id":"host","localPort":port});
    svc.save(v.clone()).await.unwrap();
    svc.start("host").await.unwrap();
    v["name"] = json!("renamed");
    svc.save(v.clone()).await.unwrap();
    v["sshPort"] = json!(2222);
    assert_eq!(svc.save(v).await.err(), Some(Error::Disconnect));
    svc.manager.fail_stop.store(true, Ordering::SeqCst);
    assert_eq!(svc.delete("host").await, Err(Error::SshStop));
    assert_eq!(svc.find("host").unwrap().name, "renamed");
    assert_eq!(svc.store.load().0.len(), 2);
    svc.delete("host").await.unwrap();
    assert_eq!(svc.store.load().0.len(), 1);
    assert!(http::available(port));
}
