//! Exercise a real DSH installation with an isolated home. Never print the link.
use dsh_tunnel_core::{
    endpoint::{Endpoint, LOCAL},
    http::{self, Probe},
    launch::{Layout, Runtime},
    manager::Manager,
    ssh::Ssh,
    web_auth::Handoff,
};
use std::{env, path::PathBuf, sync::Arc};
#[tokio::main]
async fn main() {
    let temp = tempfile::tempdir().unwrap();
    let mut args = env::args().skip(1);
    let executable = args.next().expect("provide absolute DSH path");
    let mut e = Endpoint::local();
    let serving = args.next();
    let root = serving
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| temp.path().to_owned());
    e.remote_port = args
        .next()
        .map(|s| s.parse().unwrap())
        .unwrap_or_else(|| http::next(31900).unwrap());
    assert!(e.port() != 3080 && http::available(e.port()));
    let home = root.join("artifacts");
    std::fs::create_dir_all(&home).unwrap();
    let profile = root.join("home");
    let mut rt = Runtime::new(
        Layout {
            home: home.clone(),
            dsh_home: profile,
            resources: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources"),
            isolated: true,
        },
        &format!("\"{executable}\""),
    )
    .unwrap();
    let pnpm = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/pnpm");
    if pnpm.exists() {
        let mut dirs = env::split_paths(&rt.path).collect::<Vec<_>>();
        dirs.insert(0, pnpm.parent().unwrap().join(".bin"));
        rt.path = env::join_paths(dirs).unwrap()
    }
    assert!(
        rt.supports_no_open().await,
        "verification requires DSH with --no-open support"
    );
    let ssh = Ssh {
        executable: "unused".into(),
        identity: home.join("unused"),
        known_hosts: home.join("unused"),
        isolated: true,
    };
    let store = Handoff {
        dir: home.join(".dsh-tunnel"),
        owner: uuid::Uuid::new_v4().to_string(),
    };
    let m = Manager::new(e.clone(), ssh, store.clone(), Arc::new(|_| {}));
    let start = m.claim(e.clone(), Some(rt)).unwrap().await;
    let mut verified = false;
    if start.is_ok() && m.local().owned {
        let probe = http::probe(e.port()).await;
        verified = m.resolve(&e).await.is_ok()
            && (!matches!(probe, Probe::Auth) || store.read(e.port()).is_some());
        println!(
            "port={} state={} owned={} listener={:?} verified={}",
            e.port(),
            m.local().state,
            m.local().owned,
            probe,
            verified
        );
        if serving.is_some() && verified {
            println!("ready");
            let _ = tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new()))
                .await;
        }
    }
    if m.active(LOCAL) {
        m.stop(LOCAL).await.unwrap();
    }
    m.shutdown().await.unwrap();
    assert!(http::available(e.port()) && store.read(e.port()).is_none() && !m.local().owned);
    println!("stopped, process tree reaped, port released, handoff removed");
    start.unwrap();
    assert!(verified);
}
