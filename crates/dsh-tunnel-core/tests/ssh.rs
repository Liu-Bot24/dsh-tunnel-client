use dsh_tunnel_core::{
    Error,
    endpoint::Endpoint,
    ssh::{Mode, Ssh, diagnostic},
};
use serde_json::json;
use std::fs;
fn endpoint() -> Endpoint {
    Endpoint::parse(&json!({"name":"remote","sshHost":"alias","sshUser":"tester","sshPort":2222,"remotePort":31421})).unwrap()
}
#[test]
fn arguments_identity_alias_and_strict_trust() {
    let d = tempfile::tempdir().unwrap();
    let ssh = Ssh {
        executable: "ssh".into(),
        known_hosts: d.path().join("hosts"),
        identity: d.path().join("key"),
        isolated: false,
    };
    assert!(ssh.command(&Endpoint::local(), Mode::Tunnel).is_err());
    for identity in [false, true] {
        if identity {
            fs::write(&ssh.identity, []).unwrap()
        }
        for mode in [Mode::Reader, Mode::Tunnel, Mode::Config] {
            let cmd = ssh.command(&endpoint(), mode).unwrap();
            let args = cmd
                .as_std()
                .get_args()
                .map(|s| s.to_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(&args[args.len() - 3..], ["-p", "2222", "tester@alias"]);
            if mode == Mode::Config {
                assert_eq!(args[0], "-G");
                continue;
            }
            for opt in [
                "BatchMode=yes",
                "StrictHostKeyChecking=yes",
                "ConnectTimeout=10",
            ] {
                assert!(args.contains(&opt))
            }
            assert_eq!(args.contains(&"-i"), identity);
            if mode == Mode::Tunnel {
                for opt in [
                    "-N",
                    "-T",
                    "ExitOnForwardFailure=yes",
                    "ServerAliveInterval=30",
                    "ServerAliveCountMax=3",
                    "-L",
                    "127.0.0.1:13080:127.0.0.1:31421",
                ] {
                    assert!(args.contains(&opt))
                }
            } else {
                assert!(args.iter().any(|s| s.starts_with("UserKnownHostsFile=")))
            }
        }
    }
    assert_eq!(
        diagnostic(b"Permission denied for private target", false),
        Error::Auth
    );
    assert_eq!(diagnostic(b"private target", false), Error::Ended);
    assert!(!include_str!("../src/handoff-reader.js").contains("token"))
}
#[cfg(unix)]
#[tokio::test]
async fn remote_runtime_order_exit_status_bounds_and_deadline() {
    use std::{os::unix::fs::PermissionsExt, time::Duration};
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("fake");
    let ssh = Ssh {
        executable: path.clone(),
        known_hosts: d.path().join("hosts"),
        identity: d.path().join("key"),
        isolated: false,
    };
    let calls = d.path().join("calls");
    let e = endpoint();
    for (mode, n, ok) in [
        ("apple", 2, true),
        ("intel", 3, true),
        ("missing", 3, false),
        ("failure", 1, false),
        ("partial", 1, false),
        ("empty", 1, true),
        ("wrong", 1, true),
        ("bad", 1, false),
        ("big", 1, false),
        ("stall", 1, false),
    ] {
        fs::write(&calls, "").unwrap();
        let body = format!(
            r#"#!/bin/sh
cat >/dev/null
echo "$@" >> '{}'
case '{}' in
apple) case " $* " in *" /opt/homebrew/bin/node "*) ;; *) exit 127 ;; esac ;;
intel) case " $* " in *" /usr/local/bin/node "*) ;; *) exit 127 ;; esac ;;
missing) exit 127 ;;
failure) exit 1 ;;
partial) echo partial;exit 127 ;;
empty) exit 0 ;;
wrong) echo '{{"version":1,"port":1}}';exit 0 ;;
bad) echo '{{';exit 0 ;;
big) head -c 5000 /dev/zero;exit 0 ;;
stall) sleep 20;exit 0 ;;
esac
echo '{{"version":1,"port":31421,"url":"http://127.0.0.1:31421/?token=synthetic-testing-only-123"}}'
"#,
            calls.display(),
            mode
        );
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        let result = ssh
            .read_with_timeout(
                &e,
                Duration::from_millis(if mode == "stall" { 300 } else { 3000 }),
            )
            .await;
        assert_eq!(result.is_ok(), ok, "{mode}");
        if let Ok(l) = result {
            assert_eq!(l.is_some(), matches!(mode, "apple" | "intel"))
        }
        let log = fs::read_to_string(&calls).unwrap();
        assert_eq!(log.lines().count(), n, "{mode}");
        assert!(!log.contains("token"));
    }
}
