use crate::{
    Error,
    endpoint::{Endpoint, LOCAL},
    http,
    launch::{Layout, Runtime},
    manager::{Event, Manager},
    pairing::{Target, scan},
    ssh::Ssh,
    store::{Status, Store},
    web_auth::Handoff,
};
use base64::prelude::*;
use russh::{
    keys::{Algorithm, PrivateKey},
    server,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering},
    },
    time::Duration,
};
use tokio::time::{sleep, timeout};

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next_u64() as usize) % (hi - lo)
    }
    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next_u64() as u8).collect()
    }
}

fn next_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(40500);
    (0..1500)
        .map(|_| NEXT.fetch_add(1, Ordering::Relaxed))
        .find(|p| http::available(*p))
        .expect("free test port")
}

fn worker() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/worker.cjs")
}

// Bug 02: Corrupt endpoint store backs up original bytes with create_new before recovering;
// if backup fails or file cannot be read, runs ReadOnly and leaves original bytes untouched.
#[test]
fn prop_bug_02_corrupt_store_exclusive_backup_and_readonly_preservation() {
    let mut rng = Rng::new(0x0202_2026);
    for i in 0..25 {
        let dir = tempfile::tempdir().unwrap();
        let store = Store(dir.path().join("endpoints.json"));
        let raw = match i % 3 {
            0 => {
                let n = rng.range(2, 128);
                let mut b = rng.bytes(n);
                b[0] = 0xff;
                b
            }
            1 => format!("{{\"invalid\":{}}}", rng.next_u64()).into_bytes(),
            _ => format!("[{{\"mode\":\"bad-{}\"}}]", rng.next_u64()).into_bytes(),
        };
        fs::write(&store.0, &raw).unwrap();

        // Backup failure must NEVER overwrite original bytes and must return ReadOnly.
        let (items_ro, status_ro) =
            store.initialize(|_| Err(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(status_ro, Status::ReadOnly);
        assert_eq!(items_ro, vec![Endpoint::local()]);
        assert_eq!(fs::read(&store.0).unwrap(), raw);

        // Normal load backs up exact original bytes into a new .corrupt file and recovers defaults.
        let (items_rec, status_rec) = store.load();
        assert_eq!(status_rec, Status::Recovered);
        assert_eq!(items_rec, vec![Endpoint::local()]);
        let backups: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "corrupt"))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read(backups[0].path()).unwrap(), raw);

        // Unreadable path (directory where file expected) runs ReadOnly with defaults.
        let bad_path = dir.path().join(format!("unreadable-{i}"));
        fs::create_dir(&bad_path).unwrap();
        let (items_dir, status_dir) = Store(bad_path).load();
        assert_eq!(status_dir, Status::ReadOnly);
        assert_eq!(items_dir, vec![Endpoint::local()]);
    }
}

// Bug 08: Persistent EPERM never reports success; ESRCH never escalates to SIGKILL;
// transient macOS unreaped-zombie EPERM followed by ESRCH succeeds.
#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn prop_bug_08_posix_group_termination_eperm_esrch_and_zombie() {
    use crate::process::posix::terminate;
    use nix::{errno::Errno, sys::signal::Signal};

    let mut rng = Rng::new(0x0808_2026);

    // Class A: Persistent EPERM across varying grace durations must fail with EPERM.
    for _ in 0..20 {
        let grace = Duration::from_millis(rng.range(0, 150) as u64);
        let mut signals = Vec::new();
        let res = terminate(grace, |s| {
            signals.extend(s);
            Err(Errno::EPERM)
        })
        .await;
        assert_eq!(res.unwrap_err().raw_os_error(), Some(Errno::EPERM as i32));
        assert_eq!(signals, [Signal::SIGTERM, Signal::SIGKILL]);
    }

    // Class B: Group already gone (ESRCH on SIGTERM) succeeds without SIGKILL.
    for _ in 0..20 {
        let grace = Duration::from_millis(rng.range(25, 300) as u64);
        let mut signals = Vec::new();
        let res = terminate(grace, |s| {
            signals.extend(s);
            Err(Errno::ESRCH)
        })
        .await;
        assert!(res.is_ok());
        assert_eq!(signals, [Signal::SIGTERM]);
    }

    // Class C: Transient EPERM (unreaped zombie group on macOS) clearing within grace succeeds.
    for _ in 0..20 {
        let zombie_ticks = rng.range(1, 6);
        let grace = Duration::from_millis(250);
        let mut calls = 0usize;
        let res = terminate(grace, |_| {
            calls += 1;
            if calls <= zombie_ticks {
                Err(Errno::EPERM)
            } else {
                Err(Errno::ESRCH)
            }
        })
        .await;
        assert!(
            res.is_ok(),
            "transient EPERM for {zombie_ticks} ticks must not fail"
        );
    }
}

// Bug 09: Termination failure retains owned/active state for retry and blocks new starts,
// including when the wrapper process has already exited before group cleanup fails.
#[tokio::test]
async fn prop_bug_09_failed_termination_retains_ownership_and_blocks_restart() {
    let mut rng = Rng::new(0x0909_2026);

    for case in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let mut local = Endpoint::local();
        local.remote_port = next_port();

        let ssh_exe = d.join(if cfg!(windows) { "ssh.cmd" } else { "ssh" });
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(
                &ssh_exe,
                format!(
                    "#!/bin/sh\ncd '{}'\nexec node '{}' legacy \"$@\"\n",
                    d.display(),
                    worker().display()
                ),
            )
            .unwrap();
            fs::set_permissions(&ssh_exe, fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(windows)]
        fs::write(
            &ssh_exe,
            format!(
                "@echo off\r\ncd /d \"{}\"\r\nnode \"{}\" legacy %*\r\n",
                d.display(),
                worker().display()
            ),
        )
        .unwrap();

        let ssh = Ssh {
            executable: ssh_exe,
            identity: d.join("id"),
            known_hosts: d.join("known_hosts"),
            isolated: false,
        };
        let mgr = Manager::new(
            local.clone(),
            ssh,
            Handoff {
                dir: d.join("records"),
                owner: format!("owner-{}", rng.next_u64()),
            },
            Arc::new(|_| {}),
        );

        let rt = |mode: &str| {
            Runtime::new(
                Layout {
                    resources: d.to_path_buf(),
                    home: d.to_path_buf(),
                    dsh_home: d.to_path_buf(),
                    isolated: true,
                },
                &format!(
                    "node \"{}\" {mode} @deepseek-ai/dsh@next",
                    worker().display()
                ),
            )
            .unwrap()
        };

        match case {
            // Case 0: explicit local stop fails -> retains owned, rejects restart, retry succeeds.
            0 => {
                mgr.claim(local.clone(), Some(rt("legacy")))
                    .unwrap()
                    .await
                    .unwrap();
                mgr.fail_stop.store(true, Ordering::SeqCst);
                assert_eq!(mgr.stop(LOCAL).await, Err(Error::Stop));
                assert!(mgr.local().owned);
                assert_eq!(mgr.local().state, "error");
                assert_eq!(
                    mgr.claim(local.clone(), Some(rt("legacy"))).err(),
                    Some(Error::PortBusy)
                );
                mgr.stop(LOCAL).await.unwrap();
                assert!(!mgr.local().owned);
            }
            // Case 1: wrapper crashes, group cleanup fails -> still retains owned for retry.
            1 => {
                mgr.fail_stop.store(true, Ordering::SeqCst);
                mgr.claim(local.clone(), Some(rt("crash")))
                    .unwrap()
                    .await
                    .unwrap();
                timeout(Duration::from_secs(9), async {
                    while mgr.local().state != "error" {
                        sleep(Duration::from_millis(30)).await;
                    }
                })
                .await
                .unwrap();
                assert!(mgr.local().owned);
                assert_eq!(
                    mgr.claim(local.clone(), Some(rt("legacy"))).err(),
                    Some(Error::PortBusy)
                );
                mgr.stop(LOCAL).await.unwrap();
                assert!(!mgr.local().owned);
            }
            // Case 2: remote SSH tunnel disconnect fails -> retains active, blocks new start.
            _ => {
                let id = format!("remote-{}", rng.range(10, 999));
                let remote = Endpoint::parse(&json!({
                    "id": id,
                    "name": "Remote",
                    "sshHost": "alias",
                    "sshUser": "tester",
                    "sshPort": 22,
                    "localPort": next_port()
                }))
                .unwrap();
                let Event::Tunnel(t) = mgr.claim(remote.clone(), None).unwrap().await.unwrap()
                else {
                    panic!("expected tunnel event");
                };
                assert_eq!(t.state, "connected");
                mgr.fail_stop.store(true, Ordering::SeqCst);
                assert_eq!(mgr.stop(&remote.id).await, Err(Error::SshStop));
                assert!(mgr.active(&remote.id));
                assert_eq!(mgr.claim(remote.clone(), None).err(), Some(Error::SshStop));
                mgr.stop(&remote.id).await.unwrap();
                assert!(!mgr.active(&remote.id));
            }
        }
    }
}

struct ResetHandler;
impl server::Handler for ResetHandler {
    type Error = russh::Error;
}

// Bug 25: Once host key is captured during scan, subsequent socket reset/rejection errors
// are consumed cleanly and scan returns the captured key without crashing or failing.
#[tokio::test]
async fn prop_bug_25_host_key_capture_consumes_post_capture_socket_errors() {
    for _ in 0..6 {
        let server_key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let expected_fp = format!(
            "SHA256:{}",
            BASE64_STANDARD_NO_PAD
                .encode(Sha256::digest(server_key.public_key().to_bytes().unwrap()))
        );
        let config = Arc::new(server::Config {
            keys: vec![server_key],
            auth_rejection_time: Duration::from_millis(1),
            ..Default::default()
        });
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            if let Ok((stream, _)) = listener.accept().await
                && let Ok(session) = server::run_stream(config, stream, ResetHandler).await
            {
                let _ = session.await;
            }
        });
        let target = Target {
            host: "127.0.0.1".into(),
            user: "tester".into(),
            port,
        };
        let captured = scan(&target)
            .await
            .expect("scan must succeed after capture");
        assert_eq!(captured.fingerprint(), expected_fp);
        task.abort();
    }
}
