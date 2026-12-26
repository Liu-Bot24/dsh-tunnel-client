use async_trait::async_trait;
use dsh_tunnel_core::{
    Error, Result,
    endpoint::Endpoint,
    http::{self, Probe, TITLE},
    launch::{DEFAULT, Layout, Runtime, infer},
    manager::{Event, LocalState, Manager},
    plugin::{Action, NAME, Plugin, VERSION},
    service::{AppService, Host, Paths},
    ssh::{Mode, Ssh},
    store::{self, Settings, Status, Store, THEMES},
    web_auth::{AUTH, Handoff, Link},
};
use serde_json::{Value, json};
use std::{
    env, fs,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU16, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener as AsyncTcpListener,
    time::{sleep, timeout},
};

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
    fn bool(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    fn ascii(&mut self, len: usize, alphabet: &[u8]) -> String {
        (0..len)
            .map(|_| alphabet[self.range(0, alphabet.len())] as char)
            .collect()
    }
}

fn next_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(38500);
    (0..1500)
        .map(|_| NEXT.fetch_add(1, Ordering::Relaxed))
        .find(|p| http::available(*p))
        .expect("free test port")
}

fn worker() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/worker.cjs")
}

fn write_wrapper(path: &Path, dir: &Path, mode: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(
            path,
            format!(
                "#!/bin/sh\ncd '{}'\nexec node '{}' {mode} \"$@\"\n",
                dir.display(),
                worker().display()
            ),
        )
        .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    fs::write(
        path,
        format!(
            "@echo off\r\ncd /d \"{}\"\r\nnode \"{}\" {mode} %*\r\n",
            dir.display(),
            worker().display()
        ),
    )
    .unwrap();
}

fn assert_pid_dead(pid: u32) {
    #[cfg(unix)]
    assert_eq!(
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid as i32), None),
        Err(nix::errno::Errno::ESRCH),
        "descendant {pid} still alive"
    );
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{OpenProcess, WaitForSingleObject},
        };
        let h = OpenProcess(0x00100000, 0, pid);
        if !h.is_null() {
            assert_eq!(
                WaitForSingleObject(h, 2000),
                0,
                "descendant {pid} still alive"
            );
            CloseHandle(h);
        }
    }
}

struct NoopHost;
#[async_trait]
impl Host for NoopHost {
    async fn ask_port(&self, _: u16, _: u16) -> bool {
        false
    }
    fn emit(&self, _: Event) {}
    fn open_url(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn copy(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn reveal(&self, _: &Path) -> Result<()> {
        Ok(())
    }
}

// Bug 01: Legacy configs lacking the local entry add it once (Migrated) and never duplicate it.
#[test]
fn prop_bug_01_legacy_missing_local_migrated_once() {
    let mut rng = Rng::new(0x0101_2026);
    let alpha = b"abcdefghijklmnopqrstuvwxyz0123456789";

    for _ in 0..30 {
        let dir = tempfile::tempdir().unwrap();
        let store = Store(dir.path().join("endpoints.json"));
        let count = rng.range(0, 6);
        let mut items = Vec::new();
        for i in 0..count {
            let id = format!("host-{i}-{}", rng.ascii(6, alpha));
            let host = format!("{}.example", rng.ascii(5, alpha));
            let local_port = 14000 + (i as u16) * 3 + rng.range(0, 3) as u16;
            let remote_port = 3000 + rng.range(1, 500) as u16;
            let mut obj = json!({
                "id": id,
                "name": format!("Host {i}"),
                "mode": "ssh",
                "sshHost": host,
                "localPort": local_port,
                "remotePort": remote_port
            });
            if rng.bool() {
                obj["sshUser"] = json!(rng.ascii(4, alpha));
            }
            if rng.bool() {
                obj["sshPort"] = json!(22 + rng.range(0, 100));
            }
            items.push(Endpoint::parse(&obj).unwrap());
        }
        store::json(&store.0, &items).unwrap();

        let (first, st1) = store.load();
        assert_eq!(st1, Status::Migrated);
        assert_eq!(first.len(), count + 1);
        assert!(first[0].is_local());
        assert_eq!(first.iter().filter(|e| e.is_local()).count(), 1);
        assert_eq!(&first[1..], items.as_slice());

        for _ in 0..rng.range(1, 4) {
            let (again, st) = store.load();
            assert_eq!(st, Status::Loaded);
            assert_eq!(again, first);
            assert_eq!(again.iter().filter(|e| e.is_local()).count(), 1);
        }
    }
}

// Bug 03: Deprecated `dshRuntime` field in settings is silently ignored and dropped on save.
#[test]
fn prop_bug_03_deprecated_dsh_runtime_ignored() {
    let mut rng = Rng::new(0x0303_2026);
    let alpha = b"abcdefghijklmnopqrstuvwxyz0123456789-_";

    for i in 0..50 {
        let theme = THEMES[rng.range(0, THEMES.len())].0;
        let cmd = if rng.bool() {
            DEFAULT.to_string()
        } else {
            format!("dsh-{}", rng.ascii(6, alpha))
        };
        let legacy: Value = match i % 5 {
            0 => json!(rng.ascii(8, alpha)),
            1 => json!(rng.range(0, 1000)),
            2 => json!(rng.bool()),
            3 => json!({"legacy": rng.ascii(4, alpha)}),
            _ => json!([rng.ascii(3, alpha), 1]),
        };
        let base = Settings::parse(&json!({"theme": theme, "dshLaunchCommand": cmd})).unwrap();
        let with_legacy = Settings::parse(&json!({
            "theme": theme,
            "dshLaunchCommand": cmd,
            "dshRuntime": legacy
        }))
        .unwrap();
        assert_eq!(with_legacy.theme, base.theme);
        assert_eq!(with_legacy.dsh_launch_command, base.dsh_launch_command);
        let serialized = serde_json::to_value(&with_legacy).unwrap();
        assert!(serialized.get("dshRuntime").is_none());
    }
}

// Bug 04: Local DSH state events are emitted only when fields actually change.
#[tokio::test]
async fn prop_bug_04_local_state_events_deduplicated() {
    let mut rng = Rng::new(0x0404_2026);

    for i in 0..6 {
        let dir = tempfile::tempdir().unwrap();
        let mut local = Endpoint::local();
        let occupied = i % 2 == 1;
        let _guard = if occupied {
            let l = TcpListener::bind(("127.0.0.1", next_port())).unwrap();
            local.remote_port = l.local_addr().unwrap().port();
            Some(l)
        } else {
            local.remote_port = next_port();
            None
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let mgr = Manager::new(
            local.clone(),
            Ssh {
                executable: "ssh".into(),
                identity: dir.path().join("id"),
                known_hosts: dir.path().join("known_hosts"),
                isolated: true,
            },
            Handoff {
                dir: dir.path().join("handoff"),
                owner: format!("o-{i}"),
            },
            Arc::new(move |ev| sink.lock().unwrap().push(ev)),
        );
        let first = mgr.inspect(&local).await;
        let baseline = events.lock().unwrap().len();
        let repeats = rng.range(2, 6);
        for _ in 0..repeats {
            let again = mgr.inspect(&local).await;
            assert_eq!(again, first);
        }
        assert_eq!(
            events.lock().unwrap().len(),
            baseline,
            "repeated unchanged inspect must not emit duplicate events"
        );
    }
}

// Bug 05: On POSIX, local DSH enters its own process group and stop terminates the entire group.
#[cfg(unix)]
#[tokio::test]
async fn prop_bug_05_posix_process_group_kills_entire_tree() {
    use dsh_tunnel_core::process::Tree;
    use nix::unistd::{Pid, getpgid};
    use std::os::unix::fs::PermissionsExt;

    let mut rng = Rng::new(0x0505_2026);
    let my_pgid = getpgid(None).unwrap();

    for i in 0..4 {
        let dir = tempfile::tempdir().unwrap();
        let num_children = rng.range(1, 4);
        let pid_file = dir.path().join(format!("pids-{i}.txt"));
        let script = dir.path().join("wrapper.sh");
        let mut body = String::from("#!/bin/sh\ntrap '' TERM\n");
        for _ in 0..num_children {
            body.push_str(&format!(
                "(trap '' TERM; sleep 60) &\necho $! >> '{}'\n",
                pid_file.display()
            ));
        }
        body.push_str("sleep 60\n");
        fs::write(&script, body).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let mut cmd = tokio::process::Command::new(&script);
        let mut tree = Tree::spawn(&mut cmd, false).unwrap();
        let leader = Pid::from_raw(tree.child.id().unwrap() as i32);
        let child_pgid = getpgid(Some(leader)).unwrap();
        assert_eq!(child_pgid, leader, "child must lead its own process group");
        assert_ne!(child_pgid, my_pgid);

        timeout(Duration::from_secs(5), async {
            while fs::read_to_string(&pid_file)
                .map(|s| s.lines().count())
                .unwrap_or(0)
                < num_children
            {
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        let pids: Vec<u32> = fs::read_to_string(&pid_file)
            .unwrap()
            .lines()
            .map(|l| l.trim().parse().unwrap())
            .collect();
        tree.terminate(Duration::from_millis(150)).await.unwrap();
        for pid in pids {
            assert_pid_dead(pid);
        }
    }
}

// Bug 07: Stopping local DSH never reports "stopped" while the port is still responding.
// On Windows the Job Object also ends a detached listener, so the precondition cannot be built.
#[cfg(unix)]
#[tokio::test]
async fn prop_bug_07_still_responding_port_never_reports_stopped() {
    struct PidCleanup(Option<u32>);
    impl Drop for PidCleanup {
        fn drop(&mut self) {
            if let Some(pid) = self.0 {
                #[cfg(unix)]
                let _ = nix::sys::signal::kill(
                    nix::unistd::Pid::from_raw(pid as i32),
                    nix::sys::signal::Signal::SIGKILL,
                );
                #[cfg(windows)]
                unsafe {
                    use windows_sys::Win32::{
                        Foundation::CloseHandle,
                        System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess},
                    };
                    let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
                    if !h.is_null() {
                        TerminateProcess(h, 1);
                        CloseHandle(h);
                    }
                }
            }
        }
    }

    for i in 0..2 {
        let dir = tempfile::tempdir().unwrap();
        let port = next_port();
        let pid_file = dir.path().join("rogue.pid");
        let launcher = dir.path().join("rogue.cjs");
        // Wrapper spawns a detached HTTP listener that survives group termination.
        fs::write(
            &launcher,
            format!(
                concat!(
                    "const fs = require('node:fs');\n",
                    "const {{ spawn }} = require('node:child_process');\n",
                    "if (process.argv.includes('--detached')) {{\n",
                    "  const http = require('node:http');\n",
                    "  http.createServer((req, res) => res.end('<title>DeepSeek Harness</title>'))\n",
                    "    .listen({port}, '127.0.0.1');\n",
                    "}} else {{\n",
                    "  const c = spawn(process.execPath, [__filename, '--detached'], {{ detached: true, stdio: 'ignore' }});\n",
                    "  fs.writeFileSync({pid:?}, String(c.pid));\n",
                    "  c.unref();\n",
                    "  setInterval(() => {{}}, 1000);\n",
                    "}}\n"
                ),
                port = port,
                pid = pid_file.to_string_lossy().as_ref()
            ),
        )
        .unwrap();

        let mut local = Endpoint::local();
        local.remote_port = port;
        let rt = Runtime::new(
            Layout {
                resources: dir.path().to_path_buf(),
                home: dir.path().to_path_buf(),
                dsh_home: dir.path().to_path_buf(),
                isolated: true,
            },
            &format!("node \"{}\" @deepseek-ai/dsh@next", launcher.display()),
        )
        .unwrap();
        let mgr = Manager::new(
            local.clone(),
            Ssh {
                executable: "ssh".into(),
                identity: dir.path().join("id"),
                known_hosts: dir.path().join("known_hosts"),
                isolated: true,
            },
            Handoff {
                dir: dir.path().join("handoff"),
                owner: format!("o-{i}"),
            },
            Arc::new(|_| {}),
        );

        let mut cleanup = PidCleanup(None);
        mgr.claim(local, Some(rt)).unwrap().await.unwrap();
        cleanup.0 = fs::read_to_string(&pid_file)
            .ok()
            .and_then(|s| s.trim().parse().ok());
        assert_eq!(mgr.local().state, "running");

        let res = mgr.stop(dsh_tunnel_core::endpoint::LOCAL).await;
        assert_eq!(
            res,
            Err(Error::Stop),
            "must report Error::Stop while port still responds"
        );
        assert_ne!(mgr.local().state, "stopped");
        drop(cleanup);
    }
}

// Bug 10: After wrapper crashes, surviving descendants in the process group are cleaned up.
#[tokio::test]
async fn prop_bug_10_wrapper_crash_cleans_up_descendants() {
    let mut rng = Rng::new(0x1010_2026);

    for i in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let port = next_port();
        let exit_code = [2, 7, 42][i];
        let pid_file = dir.path().join("desc.pid");
        let script = dir.path().join("crasher.cjs");
        let delay_ms = 250 + rng.range(0, 150);
        fs::write(
            &script,
            format!(
                concat!(
                    "const fs = require('node:fs');\n",
                    "const http = require('node:http');\n",
                    "const {{ spawn }} = require('node:child_process');\n",
                    "if (process.argv.includes('--child')) {{\n",
                    "  process.on('SIGTERM', () => {{}});\n",
                    "  http.createServer((req, res) => res.end('<title>DeepSeek Harness</title>'))\n",
                    "    .listen({port}, '127.0.0.1');\n",
                    "}} else {{\n",
                    "  const c = spawn(process.execPath, [__filename, '--child'], {{ stdio: 'ignore' }});\n",
                    "  fs.writeFileSync({pid:?}, String(c.pid));\n",
                    "  setTimeout(() => process.exit({exit_code}), {delay_ms});\n",
                    "}}\n"
                ),
                port = port,
                pid = pid_file.to_string_lossy().as_ref(),
                exit_code = exit_code,
                delay_ms = delay_ms
            ),
        )
        .unwrap();

        let mut local = Endpoint::local();
        local.remote_port = port;
        let rt = Runtime::new(
            Layout {
                resources: dir.path().to_path_buf(),
                home: dir.path().to_path_buf(),
                dsh_home: dir.path().to_path_buf(),
                isolated: true,
            },
            &format!("node \"{}\" @deepseek-ai/dsh@next", script.display()),
        )
        .unwrap();
        let mgr = Manager::new(
            local.clone(),
            Ssh {
                executable: "ssh".into(),
                identity: dir.path().join("id"),
                known_hosts: dir.path().join("known_hosts"),
                isolated: true,
            },
            Handoff {
                dir: dir.path().join("handoff"),
                owner: format!("o-{i}"),
            },
            Arc::new(|_| {}),
        );

        let _ = mgr.claim(local, Some(rt)).unwrap().await;
        timeout(Duration::from_secs(9), async {
            while mgr.local().state != "error" || mgr.local().owned {
                sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap();

        let pid: u32 = fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_pid_dead(pid);
        assert_eq!(http::probe(port).await, Probe::Free);
    }
}

// Bug 11: Busy = owned OR state in {starting, running, stopping}; busy blocks plugin & port edits.
#[tokio::test]
async fn prop_bug_11_busy_definition_and_guards() {
    let mut rng = Rng::new(0x1111_2026);
    let states = ["stopped", "starting", "running", "stopping", "error"];

    for _ in 0..50 {
        let port = rng.range(1, 65536) as u16;
        let err = rng.bool().then(|| format!("err-{}", rng.next_u64()));
        for state in states {
            for owned in [false, true] {
                let s = LocalState {
                    state,
                    port,
                    owned,
                    error: err.clone(),
                };
                let expected = owned || matches!(state, "starting" | "running" | "stopping");
                assert_eq!(s.busy(), expected, "mismatch for ({state}, owned={owned})");
            }
        }
    }

    // Verify busy guard on Plugin::apply and AppService::save_local.
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new(
        Layout {
            resources: dir.path().to_path_buf(),
            home: dir.path().to_path_buf(),
            dsh_home: dir.path().to_path_buf(),
            isolated: true,
        },
        "dsh",
    )
    .unwrap();
    let plugin = Plugin::new(&rt);
    assert_eq!(
        plugin.apply(Action::Install, true).await.unwrap_err(),
        Error::InstallBusy
    );
    assert_eq!(
        plugin.apply(Action::Uninstall, true).await.unwrap_err(),
        Error::UninstallBusy
    );
}

// Bug 13: Hardcoded DSH version or @latest/@next infers --no-open without spawning a version probe.
#[tokio::test]
async fn prop_bug_13_inferred_version_skips_blocking_probe() {
    let mut rng = Rng::new(0x1313_2026);
    let dir = tempfile::tempdir().unwrap();
    let stall = dir
        .path()
        .join(if cfg!(windows) { "stall.cmd" } else { "stall" });
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(&stall, "#!/bin/sh\nsleep 30\n").unwrap();
        fs::set_permissions(&stall, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    fs::write(&stall, "@echo off\r\nping -n 30 127.0.0.1 >nul\r\n").unwrap();

    let layout = Layout {
        resources: dir.path().to_path_buf(),
        home: dir.path().to_path_buf(),
        dsh_home: dir.path().to_path_buf(),
        isolated: true,
    };

    for i in 0..60 {
        let (ver, expected) = match i % 5 {
            0 => ("latest".to_string(), true),
            1 => ("next".to_string(), true),
            2 => {
                let rc = rng.range(0, 20);
                (format!("0.1.0-rc.{rc}"), rc >= 8)
            }
            3 => {
                let maj = rng.range(0, 3);
                let min = rng.range(0, 5);
                let pat = rng.range(0, 10);
                let ok = (maj, min, pat) >= (0, 1, 0);
                (format!("{maj}.{min}.{pat}"), ok)
            }
            _ => {
                let min = rng.range(2, 6);
                let rc = rng.range(0, 10);
                (format!("0.{min}.0-rc.{rc}"), true)
            }
        };
        let prefix = if rng.bool() { "--package=" } else { "" };
        let spec = format!("{prefix}@deepseek-ai/dsh@{ver}");
        assert_eq!(infer(std::slice::from_ref(&spec)), Some(expected));

        let cmd_str = format!("\"{}\" --yes {spec}", stall.display());
        let rt = Runtime::new(layout.clone(), &cmd_str).unwrap();
        let started = Instant::now();
        let web = rt.web(31000 + (i as u16)).await;
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "inferred version {ver} must not execute blocking probe"
        );
        let has_no_open = web.as_std().get_args().any(|a| a == "--no-open");
        assert_eq!(has_no_open, expected, "wrong --no-open for {ver}");
    }
}

// Bug 14: Version probe puts executable's directory ahead of system PATH and bounds probe stalls.
#[cfg(unix)]
#[tokio::test]
async fn prop_bug_14_version_probe_adjacent_path_and_timeout() {
    use std::os::unix::fs::PermissionsExt;
    let mut rng = Rng::new(0x1414_2026);

    for i in 0..5 {
        let dir = tempfile::Builder::new()
            .prefix(&format!("probe dir {i} "))
            .tempdir()
            .unwrap();
        let sub = dir.path().join(format!("bin {}", rng.range(10, 99)));
        fs::create_dir_all(&sub).unwrap();
        let ver = format!("0.{}.0-rc.{}", rng.range(1, 4), rng.range(8, 20));
        let fake_node = sub.join("node");
        let fake_dsh = sub.join("dsh");
        fs::write(&fake_node, format!("#!/bin/sh\necho {ver}\n")).unwrap();
        fs::write(&fake_dsh, "#!/usr/bin/env node\n").unwrap();
        fs::set_permissions(&fake_node, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&fake_dsh, fs::Permissions::from_mode(0o755)).unwrap();

        let layout = Layout {
            resources: dir.path().to_path_buf(),
            home: dir.path().to_path_buf(),
            dsh_home: dir.path().to_path_buf(),
            isolated: true,
        };
        let rt = Runtime::new(layout, &format!("'{}'", fake_dsh.display())).unwrap();
        let dirs: Vec<PathBuf> = env::split_paths(&rt.path).collect();
        assert_eq!(dirs[1], sub, "executable dir must precede system PATH");
        assert!(rt.supports_no_open().await);
    }

    // Timeout bound on stalling probe.
    let dir = tempfile::tempdir().unwrap();
    let stall = dir.path().join("stall");
    fs::write(&stall, "#!/bin/sh\nsleep 20\n").unwrap();
    fs::set_permissions(&stall, fs::Permissions::from_mode(0o755)).unwrap();
    let rt = Runtime::new(
        Layout {
            resources: dir.path().to_path_buf(),
            home: dir.path().to_path_buf(),
            dsh_home: dir.path().to_path_buf(),
            isolated: true,
        },
        &format!("'{}'", stall.display()),
    )
    .unwrap();
    let t0 = Instant::now();
    assert!(!rt.supports_no_open().await);
    assert!(t0.elapsed() < Duration::from_secs(8));
}

async fn spawn_auth_server(valid_token: String, location: String) -> (u16, Arc<AtomicUsize>) {
    let listener = AsyncTcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                continue;
            }
            count.fetch_add(1, Ordering::SeqCst);
            let req = String::from_utf8_lossy(&buf[..n]);
            let (status, body) = if req.contains(&valid_token) {
                (
                    format!(
                        "303 See Other\r\nLocation: {location}\r\nSet-Cookie: session=ok; HttpOnly"
                    ),
                    "",
                )
            } else if req.to_ascii_lowercase().contains("cookie: session=ok") {
                ("200 OK".to_string(), TITLE)
            } else {
                ("401 Unauthorized".to_string(), AUTH)
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    (port, hits)
}

// Bug 15: Never returns bare/stale links for auth servers; contacts only expected 127.0.0.1 port;
// 303 redirect target must resolve to exact root `/`.
#[tokio::test]
async fn prop_bug_15_access_link_auth_port_and_redirect_strictness() {
    let mut rng = Rng::new(0x1515_2026);
    let alpha = b"abcdefghijklmnopqrstuvwxyz0123456789_-";

    // A: Stale tokens on auth-required servers NEVER return a bare or stale link.
    for _ in 0..10 {
        let good = format!("good-{}", rng.ascii(20, alpha));
        let stale = format!("stale-{}", rng.ascii(20, alpha));
        let (port, _) = spawn_auth_server(good, "/".into()).await;
        let stale_link = Link::parse(&format!("http://127.0.0.1:{port}/?token={stale}"), port);
        let res = http::resolve(port, stale_link.clone(), async { stale_link }, rng.bool()).await;
        assert_eq!(res.err(), Some(Error::NoLink));
    }

    // B: Wrong port candidates NEVER contact the other port.
    for _ in 0..5 {
        let good = format!("tok-{}", rng.ascii(20, alpha));
        let (p1, _) = spawn_auth_server(good.clone(), "/".into()).await;
        let (p2, hits2) = spawn_auth_server(good.clone(), "/".into()).await;
        let wrong = Link::parse(&format!("http://127.0.0.1:{p2}/?token={good}"), p2);
        let res = http::resolve(p1, wrong, async { None }, false).await;
        assert_eq!(res.err(), Some(Error::NoLink));
        assert_eq!(hits2.load(Ordering::SeqCst), 0);
    }

    // C: Non-root 303 redirect targets are always rejected.
    for i in 0..10 {
        let good = format!("tok-{}", rng.ascii(20, alpha));
        let seg = rng.ascii(6, alpha);
        let bad_loc = match i % 5 {
            0 => format!("/{seg}"),
            1 => format!("//{seg}.invalid/"),
            2 => format!("/?token={seg}"),
            3 => format!("/#{seg}"),
            _ => format!("http://127.0.0.1:{}/", 1 + (i as u16)),
        };
        let (port, _) = spawn_auth_server(good.clone(), bad_loc).await;
        let link = Link::parse(&format!("http://127.0.0.1:{port}/?token={good}"), port);
        let res = http::resolve(port, link, async { None }, false).await;
        assert_eq!(res.err(), Some(Error::NoLink));
    }
}

// Bug 16: If tunnel is disconnected or replaced while resolving link, result is invalidated.
#[tokio::test]
async fn prop_bug_16_disconnect_or_replace_invalidates_resolve() {
    for case in 0..2 {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let port = next_port();
        let exe = d.join(if cfg!(windows) { "ssh.cmd" } else { "ssh" });
        write_wrapper(&exe, d, "refresh");
        let mgr = Manager::new(
            Endpoint::local(),
            Ssh {
                executable: exe,
                identity: d.join("id"),
                known_hosts: d.join("known_hosts"),
                isolated: false,
            },
            Handoff {
                dir: d.join("handoff"),
                owner: format!("o-{case}"),
            },
            Arc::new(|_| {}),
        );
        let remote = Endpoint::parse(&json!({
            "id": format!("r-{case}"),
            "name": "Remote",
            "sshHost": "alias",
            "sshUser": "tester",
            "sshPort": 22,
            "localPort": port
        }))
        .unwrap();
        mgr.claim(remote.clone(), None).unwrap().await.unwrap();
        let marker = d.join("read");
        let (res, _) = tokio::join!(mgr.resolve(&remote), async {
            timeout(Duration::from_secs(8), async {
                while fs::read_to_string(&marker).ok().as_deref() != Some("second") {
                    sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
            mgr.stop(&remote.id).await.unwrap();
            if case == 1 {
                // Replace with a brand-new tunnel record on the same endpoint.
                let _ = mgr.claim(remote.clone(), None).unwrap().await;
            }
        });
        assert!(
            matches!(res.err(), Some(Error::Lost | Error::NoLink)),
            "stale resolve must be invalidated (case {case})"
        );
        let _ = mgr.shutdown().await;
    }
}

// Bug 17: Failed pre-spawn local port claim releases active reservation so retry succeeds.
#[tokio::test]
async fn prop_bug_17_failed_port_claim_released_for_retry() {
    for i in 0..4 {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let port = next_port();
        let exe = d.join(if cfg!(windows) { "ssh.cmd" } else { "ssh" });
        write_wrapper(&exe, d, "legacy");
        let mgr = Manager::new(
            Endpoint::local(),
            Ssh {
                executable: exe,
                identity: d.join("id"),
                known_hosts: d.join("known_hosts"),
                isolated: false,
            },
            Handoff {
                dir: d.join("handoff"),
                owner: format!("o-{i}"),
            },
            Arc::new(|_| {}),
        );
        let remote = Endpoint::parse(&json!({
            "id": format!("retry-{i}"),
            "name": "Retry",
            "sshHost": "alias",
            "sshUser": "tester",
            "sshPort": 22,
            "localPort": port
        }))
        .unwrap();

        let holder = TcpListener::bind(("127.0.0.1", port)).unwrap();
        assert_eq!(
            mgr.claim(remote.clone(), None).unwrap().await.err(),
            Some(Error::Taken(port))
        );
        assert!(!mgr.active(&remote.id), "failed claim must clear active");
        drop(holder);
        timeout(Duration::from_secs(5), async {
            while http::probe(port).await != Probe::Free {
                sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap();
        let Event::Tunnel(v) = mgr.claim(remote.clone(), None).unwrap().await.unwrap() else {
            panic!("expected tunnel");
        };
        assert_eq!(v.state, "connected");
        mgr.shutdown().await.unwrap();
    }
}

// Bug 19: Remote auth reader inherits system SSH config (aliases, keys) rather than app-key only.
#[test]
fn prop_bug_19_remote_reader_preserves_system_ssh_config() {
    let mut rng = Rng::new(0x1919_2026);
    let alpha = b"abcdefghijklmnopqrstuvwxyz0123456789";

    for i in 0..50 {
        let dir = tempfile::tempdir().unwrap();
        let id_path = dir.path().join("id_ed25519");
        let has_id = rng.bool();
        if has_id {
            fs::write(&id_path, b"dummy").unwrap();
        }
        let ssh = Ssh {
            executable: "ssh".into(),
            identity: id_path,
            known_hosts: dir.path().join("known_hosts"),
            isolated: false,
        };
        let alias = format!("alias-{i}-{}", rng.ascii(5, alpha));
        let mut obj = json!({
            "name": "Remote",
            "sshHost": alias,
            "localPort": 15000 + (i as u16)
        });
        let user = rng.bool().then(|| rng.ascii(5, alpha));
        if let Some(u) = &user {
            obj["sshUser"] = json!(u);
        }
        let ssh_port = rng.bool().then(|| 22 + rng.range(0, 5000) as u16);
        if let Some(p) = ssh_port {
            obj["sshPort"] = json!(p);
        }
        let e = Endpoint::parse(&obj).unwrap();
        let cmd = ssh.command(&e, Mode::Reader).unwrap();
        let args: Vec<&str> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_str().unwrap())
            .collect();

        assert!(!args.contains(&"-F"), "must not override system ssh config");
        assert!(!args.contains(&"IdentitiesOnly=yes"));
        assert!(!args.contains(&"IdentityFile=none"));
        assert_eq!(args.contains(&"-i"), has_id);
        assert!(args.iter().any(|a| a.starts_with("UserKnownHostsFile=")));
        let expected_dest = match &user {
            Some(u) => format!("{u}@{alias}"),
            None => alias,
        };
        assert_eq!(args.last().copied(), Some(expected_dest.as_str()));
    }
}

// Bug 20: Remote reader tries node, /opt/homebrew/bin/node, /usr/local/bin/node in exact order,
// advancing ONLY on exit code 127 with empty stdout.
#[cfg(unix)]
#[tokio::test]
async fn prop_bug_20_remote_node_fallback_order_and_exit127_empty_only() {
    use std::os::unix::fs::PermissionsExt;
    let mut rng = Rng::new(0x2020_2026);
    let alpha = b"abcdefghijklmnopqrstuvwxyz0123456789";

    let dir = tempfile::tempdir().unwrap();
    let fake_ssh = dir.path().join("fake-ssh");
    let log_file = dir.path().join("calls.log");
    let ssh = Ssh {
        executable: fake_ssh.clone(),
        identity: dir.path().join("id"),
        known_hosts: dir.path().join("hosts"),
        isolated: false,
    };
    let e = Endpoint::parse(&json!({
        "name": "Remote",
        "sshHost": "alias",
        "remotePort": 31421,
        "localPort": 13421
    }))
    .unwrap();

    // Case A: Non-127 exits and 127-with-stdout must stop after 1 attempt.
    for i in 0..12 {
        fs::write(&log_file, "").unwrap();
        let (code, noise) = if i % 2 == 0 {
            let codes = [1, 2, 13, 126, 128, 255];
            (codes[i / 2 % codes.len()], String::new())
        } else {
            (127, {
                let n = rng.range(1, 20);
                rng.ascii(n, alpha)
            })
        };
        let body = format!(
            "#!/bin/sh\ncat >/dev/null\necho \"$@\" >> '{}'\nprintf '%s' '{}'\nexit {code}\n",
            log_file.display(),
            noise
        );
        fs::write(&fake_ssh, body).unwrap();
        fs::set_permissions(&fake_ssh, fs::Permissions::from_mode(0o755)).unwrap();
        let res = ssh.read_with_timeout(&e, Duration::from_secs(3)).await;
        assert_eq!(res.err(), Some(Error::NoLink));
        let lines: Vec<String> = fs::read_to_string(&log_file)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(
            lines.len(),
            1,
            "code={code} noise={noise:?} must not fall back"
        );
    }

    // Case B: Exit 127 with empty stdout advances in exact runtime order.
    let order = ["node", "/opt/homebrew/bin/node", "/usr/local/bin/node"];
    for target_idx in 0..=3 {
        fs::write(&log_file, "").unwrap();
        let hit = if target_idx < 3 {
            order[target_idx]
        } else {
            "NONE"
        };
        let body = format!(
            concat!(
                "#!/bin/sh\n",
                "cat >/dev/null\n",
                "last2=$(echo \"$@\" | awk '{{print $(NF-1)}}')\n",
                "echo \"$last2\" >> '{}'\n",
                "if [ \"$last2\" = '{}' ]; then\n",
                "  echo '{{\"version\":1,\"port\":31421,\"url\":\"http://127.0.0.1:31421/?token=synthetic-testing-only-999\"}}'\n",
                "  exit 0\n",
                "fi\n",
                "exit 127\n"
            ),
            log_file.display(),
            hit
        );
        fs::write(&fake_ssh, body).unwrap();
        fs::set_permissions(&fake_ssh, fs::Permissions::from_mode(0o755)).unwrap();
        let res = ssh.read_with_timeout(&e, Duration::from_secs(3)).await;
        let tried: Vec<String> = fs::read_to_string(&log_file)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        if target_idx < 3 {
            assert!(res.unwrap().is_some());
            assert_eq!(tried, order[..=target_idx]);
        } else {
            assert_eq!(res.err(), Some(Error::NoLink));
            assert_eq!(tried, order);
        }
    }
}

// Bug 21: Plugin version comparison follows SemVer pre-release precedence.
#[test]
fn prop_bug_21_plugin_prerelease_version_precedence() {
    let mut rng = Rng::new(0x2121_2026);
    let dir = tempfile::tempdir().unwrap();
    let rt = Runtime::new(
        Layout {
            resources: dir.path().to_path_buf(),
            home: dir.path().to_path_buf(),
            dsh_home: dir.path().to_path_buf(),
            isolated: true,
        },
        "dsh",
    )
    .unwrap();
    let plugin = Plugin::new(&rt);
    let profile = rt.layout.dsh_home.join("profiles/web");
    store::json(
        &profile.join("package.json"),
        &json!({"dsh": {"profile": {"bundles": [NAME]}}}),
    )
    .unwrap();
    let pkg_json = profile.join("node_modules").join(NAME).join("package.json");
    let bundled = semver::Version::parse(VERSION).unwrap();

    for i in 0..80 {
        let (ver, expected) = match i % 5 {
            // Pre-release of exact bundled version must ALWAYS be outdated (< release).
            0 => {
                let tag = ["alpha", "beta", "rc"][rng.range(0, 3)];
                let n = rng.range(0, 50);
                (format!("{VERSION}-{tag}.{n}"), "outdated")
            }
            // Build metadata on bundled version is equal -> installed.
            1 => (format!("{VERSION}+build.{}", rng.range(1, 99)), "installed"),
            // Higher patch/minor/major -> newer.
            2 => {
                let next_patch = bundled.patch + 1 + rng.range(0, 5) as u64;
                let v = format!("{}.{}.{next_patch}", bundled.major, bundled.minor);
                (v, "newer")
            }
            // Lower patch -> outdated.
            3 => {
                let p = rng.range(0, bundled.patch as usize);
                (
                    format!("{}.{}.{p}", bundled.major, bundled.minor),
                    "outdated",
                )
            }
            // Leading v + prerelease -> outdated.
            _ => (format!("v{VERSION}-rc.{}", rng.range(1, 20)), "outdated"),
        };
        store::json(&pkg_json, &json!({"name": NAME, "version": ver})).unwrap();
        let st = plugin.inspect(false).unwrap();
        assert_eq!(st.state, expected, "version {ver} misclassified");
    }
}

// Bug 22: Every plugin operation re-probes real local DSH state before running.
#[tokio::test]
async fn prop_bug_22_plugin_operations_reprobe_live_local_dsh() {
    for _ in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let port = next_port();
        let paths = Paths::isolated(dir.path(), dir.path().to_path_buf());
        let mut local = Endpoint::local();
        local.remote_port = port;
        Store(paths.data.join("endpoints.json"))
            .save(&[local])
            .unwrap();
        let svc = AppService::new(paths, Arc::new(NoopHost)).unwrap();
        // Cached state starts as stopped.
        assert_eq!(svc.manager.local().state, "stopped");

        // Now an external DSH starts on `port` without going through AppService.
        let listener = AsyncTcpListener::bind(("127.0.0.1", port)).await.unwrap();
        let server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{TITLE}",
                    TITLE.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let inspected = svc.plugin(Action::Inspect).await.unwrap();
        assert!(inspected.blocked_by_running_dsh);
        assert!(!inspected.can_install);
        assert!(!inspected.can_uninstall);
        assert_eq!(
            svc.plugin(Action::Install).await.unwrap_err(),
            Error::InstallBusy
        );
        assert_eq!(
            svc.plugin(Action::Uninstall).await.unwrap_err(),
            Error::UninstallBusy
        );
        server.abort();
    }
}

// Bug 23: Plugin install/uninstall uses isolated archive extraction, never runs `pnpm add`.
#[tokio::test]
async fn prop_bug_23_isolated_archive_install_never_invokes_pnpm() {
    let mut rng = Rng::new(0x2323_2026);
    let alpha = b"abcdefghijklmnopqrstuvwxyz0123456789";

    for i in 0..10 {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let tools = root.join("plugin-tools");
        fs::create_dir_all(&tools).unwrap();
        let sentinel = root.join("pnpm-was-called.flag");
        let pnpm_bin = tools.join(if cfg!(windows) { "pnpm.cmd" } else { "pnpm" });
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(
                &pnpm_bin,
                format!("#!/bin/sh\necho bad > '{}'\nexit 99\n", sentinel.display()),
            )
            .unwrap();
            fs::set_permissions(&pnpm_bin, fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(windows)]
        fs::write(
            &pnpm_bin,
            format!(
                "@echo off\r\necho bad > \"{}\"\r\nexit /b 99\r\n",
                sentinel.display()
            ),
        )
        .unwrap();

        let dsh_home = root.join("dsh");
        let profile = dsh_home.join("profiles/web");
        let modules = profile.join("node_modules");
        let sibling_name = format!("pkg-{i}-{}", rng.ascii(5, alpha));
        let sibling_body = format!("keep-{}", rng.ascii(16, alpha));
        let sibling_file = modules.join(&sibling_name).join("index.js");
        fs::create_dir_all(sibling_file.parent().unwrap()).unwrap();
        fs::write(&sibling_file, &sibling_body).unwrap();

        let extra_key = format!("k_{}", rng.ascii(4, alpha));
        store::json(
            &profile.join("package.json"),
            &json!({
                "zFirst": i,
                (extra_key.as_str()): true,
                "dependencies": { (sibling_name.as_str()): "1.0.0" },
                "dsh": { "profile": { "bundles": ["existing-bundle"] } }
            }),
        )
        .unwrap();

        let rt = Runtime::new(
            Layout {
                resources: root.to_path_buf(),
                home: root.to_path_buf(),
                dsh_home,
                isolated: true,
            },
            "dsh",
        )
        .unwrap();
        let plugin = Plugin::new(&rt);
        let installed = plugin.apply(Action::Install, false).await.unwrap();
        assert_eq!(installed.state, "installed");
        assert!(!sentinel.exists(), "plugin install must never invoke pnpm");
        assert_eq!(fs::read_to_string(&sibling_file).unwrap(), sibling_body);

        let uninstalled = plugin.apply(Action::Uninstall, false).await.unwrap();
        assert_eq!(uninstalled.state, "missing");
        assert!(
            !sentinel.exists(),
            "plugin uninstall must never invoke pnpm"
        );
        assert_eq!(fs::read_to_string(&sibling_file).unwrap(), sibling_body);

        let manifest: Value =
            serde_json::from_slice(&fs::read(profile.join("package.json")).unwrap()).unwrap();
        assert_eq!(manifest["zFirst"], i);
        assert_eq!(manifest[&extra_key], true);
        assert_eq!(manifest["dependencies"][&sibling_name], "1.0.0");
    }
}

// Bug 24: External command failure classification inspects BOTH stdout and stderr.
#[tokio::test]
async fn prop_bug_24_command_failure_classifies_stdout_and_stderr_together() {
    let mut rng = Rng::new(0x2424_2026);
    let alpha = b"abcdefghijklmnopqrstuvwxyz0123456789";

    let patterns = [
        ("EACCES", Error::Permission),
        ("EPERM", Error::Permission),
        ("Permission Denied", Error::Permission),
        ("Access Is Denied", Error::Permission),
        ("ERR_SQLITE_ERROR", Error::Database),
        ("Unable to open database file", Error::Database),
    ];

    for (idx, (needle, expected)) in patterns.iter().enumerate() {
        for stream in ["stdout", "stderr"] {
            let dir = tempfile::tempdir().unwrap();
            let prefix = {
                let n = rng.range(3, 12);
                rng.ascii(n, alpha)
            };
            let suffix = {
                let n = rng.range(3, 12);
                rng.ascii(n, alpha)
            };
            let script = dir.path().join(format!("fail-{idx}-{stream}.cjs"));
            let out_fn = if stream == "stdout" {
                "process.stdout.write"
            } else {
                "process.stderr.write"
            };
            let msg = format!("{prefix} {needle} {suffix}");
            fs::write(&script, format!("{out_fn}({msg:?}); process.exit(1);\n")).unwrap();

            let rt = Runtime::new(
                Layout {
                    resources: dir.path().to_path_buf(),
                    home: dir.path().to_path_buf(),
                    dsh_home: dir.path().join("dsh"),
                    isolated: true,
                },
                &format!("node \"{}\"", script.display()),
            )
            .unwrap();
            let err = Plugin::new(&rt)
                .apply(Action::Install, false)
                .await
                .unwrap_err();
            assert_eq!(err, *expected, "failed to classify {needle} on {stream}");
        }
    }
}

// Bug 26 (Rust side; paired with Node property test in test/bug-properties.test.cjs):
// Internal errors never leak diagnostics across IPC, and ui/user-message.js enforces the whitelist.
#[test]
fn prop_bug_26_error_whitelist_and_no_diagnostic_leak() {
    let mut rng = Rng::new(0x2626_2026);
    let alpha = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 /._:-";
    let js = include_str!("../../../ui/user-message.js");
    let guard = "safeMessages.some((pattern) => pattern.test(candidate)) ? candidate : fallback";
    assert!(
        js.contains(guard),
        "ui/user-message.js must filter through safeMessages whitelist"
    );
    let set = regex::RegexSet::new(js.lines().filter_map(|s| {
        s.trim()
            .strip_prefix('/')
            .and_then(|s| s.strip_suffix("/,"))
    }))
    .unwrap();

    for i in 0..100 {
        let secret = format!("secret-{i}-{}", {
            let n = rng.range(8, 48);
            rng.ascii(n, alpha)
        });
        let err = Error::from(std::io::Error::other(secret.clone()));
        let wire = serde_json::to_string(&err).unwrap();
        assert_eq!(wire, r#"{"kind":"internal"}"#);
        assert!(!wire.contains(&secret));
        assert!(!set.is_match(&secret));
        assert!(!set.is_match(&format!("DSH 启动失败 ({secret})")));

        let p = rng.range(1, 65536) as u16;
        for e in [Error::Occupied(p), Error::Taken(p), Error::Assigned(p)] {
            assert!(set.is_match(&e.text()));
        }
    }
}
