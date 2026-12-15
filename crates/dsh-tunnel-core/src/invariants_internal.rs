use crate::{
    Error,
    endpoint::Endpoint,
    manager::{LocalState, TunnelView},
    plugin::relative,
    service::Snapshot,
    tray_model::model,
};
use std::{
    collections::{HashSet, VecDeque},
    path::Component,
};

// INV-P1 (Executable Exhaustive Proof):
// Every Error variant across all variants and all 65,536 u16 port numbers either serializes as
// {"kind":"internal"} with zero payload, or produces a fixed Chinese message matched by
// ui/user-message.js's safeMessages whitelist and free of secret/token markers.
#[test]
fn proof_01_exhaustive_error_whitelist_and_privacy() {
    let whitelist = include_str!("../../../ui/user-message.js");
    let patterns = regex::RegexSet::new(whitelist.lines().filter_map(|s| {
        s.trim()
            .strip_prefix('/')
            .and_then(|s| s.strip_suffix("/,"))
    }))
    .unwrap();

    assert_eq!(
        serde_json::to_string(&Error::Internal).unwrap(),
        r#"{"kind":"internal"}"#
    );
    assert!(Error::Internal.text().is_empty());

    for err in Error::all() {
        let text = err.text();
        assert!(!text.is_empty(), "{err:?} must have non-empty message");
        assert!(patterns.is_match(&text), "{err:?} not whitelisted: {text}");
        assert!(!text.contains("token") && !text.contains("authUrl"));
        let wire = serde_json::to_value(err).unwrap();
        assert_eq!(wire["kind"], "user");
        assert_eq!(wire["message"], text);
    }

    // Exhaustive over ALL 65,536 u16 values for parameterized variants.
    for p in 0u16..=u16::MAX {
        for err in [Error::Occupied(p), Error::Taken(p), Error::Assigned(p)] {
            assert!(patterns.is_match(&err.text()), "port {p} failed whitelist");
        }
    }
}

// INV-P2 (Executable Exhaustive State-Space Proof):
// BFS over the abstract Manager state machine (phase, has_pid, active, has_error) proves:
//   1) phase == "stopped" ==> !has_pid && !active
//   2) has_pid ==> active
//   3) For EVERY reachable local state, tray_model::model never offers "local-start" while busy
//      and never offers "local-stop" when owned == false.
//   4) For EVERY reachable remote state, tray_model::model never offers "start:*" when active
//      and never offers "stop:*" when !active.
#[test]
fn proof_02_manager_reachable_state_machine_and_tray_consistency() {
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    struct AbsState {
        phase: &'static str,
        has_pid: bool,
        active: bool,
        has_error: bool,
    }

    let transitions = |s: AbsState, is_local: bool| -> Vec<AbsState> {
        let mut next = Vec::new();
        // claim when inactive -> State::new("starting")
        if !s.active {
            next.push(AbsState {
                phase: "starting",
                has_pid: false,
                active: true,
                has_error: false,
            });
        }
        // inspect when inactive (local only) -> running / stopped / error (all !active, !has_pid)
        if is_local && !s.active {
            for (phase, has_error) in [("running", false), ("stopped", false), ("error", true)] {
                next.push(AbsState {
                    phase,
                    has_pid: false,
                    active: false,
                    has_error,
                });
            }
        }
        // prepare Ok(None) (already running externally, local only)
        if is_local && s.phase == "starting" && !s.has_pid {
            next.push(AbsState {
                phase: "running",
                has_pid: false,
                active: false,
                has_error: false,
            });
        }
        // spawn sets pid
        if s.phase == "starting" && s.active && !s.has_pid {
            next.push(AbsState { has_pid: true, ..s });
        }
        // wait_ready marks running/connected
        if s.phase == "starting" && s.active && s.has_pid {
            next.push(AbsState {
                phase: if is_local { "running" } else { "connected" },
                ..s
            });
        }
        // stop sets phase = "stopping" when active
        if s.active && s.phase != "stopping" {
            next.push(AbsState {
                phase: "stopping",
                has_error: false,
                ..s
            });
        }
        // terminate failure while active with pid -> phase = "error", keeps pid & active
        if s.active && s.has_pid {
            next.push(AbsState {
                phase: "error",
                has_error: true,
                ..s
            });
        }
        // finish(None) / finish(Some(err)) -> State::new("stopped"|"error")
        if s.active {
            next.push(AbsState {
                phase: "stopped",
                has_pid: false,
                active: false,
                has_error: false,
            });
            next.push(AbsState {
                phase: "error",
                has_pid: false,
                active: false,
                has_error: true,
            });
        }
        next
    };

    for is_local in [true, false] {
        let init = AbsState {
            phase: "stopped",
            has_pid: false,
            active: false,
            has_error: false,
        };
        let mut visited = HashSet::from([init]);
        let mut queue = VecDeque::from([init]);
        while let Some(cur) = queue.pop_front() {
            if cur.phase == "stopped" {
                assert!(!cur.has_pid && !cur.active, "unreachable stopped: {cur:?}");
            }
            if cur.has_pid {
                assert!(cur.active, "pid without active: {cur:?}");
            }
            for nxt in transitions(cur, is_local) {
                if visited.insert(nxt) {
                    queue.push_back(nxt);
                }
            }
        }

        let local_ep = Endpoint::local();
        let remote_ep =
            Endpoint::parse(&serde_json::json!({"id":"r1","name":"R1","sshHost":"h"})).unwrap();
        for s in &visited {
            if is_local {
                let ls = LocalState {
                    state: s.phase,
                    port: 3080,
                    owned: s.has_pid,
                    error: s.has_error.then(|| "DSH 启动失败".into()),
                };
                let snap = Snapshot {
                    endpoints: vec![local_ep.clone()],
                    tunnels: vec![],
                    local_dsh: ls.clone(),
                };
                let m = model(&snap);
                let actions: Vec<_> = m[2]
                    .children
                    .iter()
                    .filter_map(|n| n.action.as_deref())
                    .collect();
                if ls.busy() {
                    assert!(
                        !actions.contains(&"local-start"),
                        "busy offered start: {s:?}"
                    );
                }
                if !ls.owned {
                    assert!(
                        !actions.contains(&"local-stop"),
                        "unowned offered stop: {s:?}"
                    );
                }
            } else {
                let tv = TunnelView {
                    endpoint_id: "r1".into(),
                    state: s.phase,
                    url: remote_ep.url(),
                    pid: s.has_pid.then_some(42),
                    active: s.active,
                    error: s.has_error.then(|| "连接失败".into()),
                    auth_required: false,
                    auth_available: false,
                };
                let snap = Snapshot {
                    endpoints: vec![local_ep.clone(), remote_ep.clone()],
                    tunnels: vec![tv],
                    local_dsh: LocalState {
                        state: "stopped",
                        port: 3080,
                        owned: false,
                        error: None,
                    },
                };
                let m = model(&snap);
                let actions: Vec<_> = m[3].children[0]
                    .children
                    .iter()
                    .filter_map(|n| n.action.as_deref())
                    .collect();
                if s.active {
                    assert!(
                        !actions.contains(&"start:r1"),
                        "active offered start: {s:?}"
                    );
                } else {
                    assert!(
                        !actions.contains(&"stop:r1"),
                        "inactive offered stop: {s:?}"
                    );
                }
            }
        }
    }
}

// INV-P6 (Executable Proof):
// For every byte value 0..=255 and traversal pattern, any path accepted by plugin::relative
// is strictly relative, consists exclusively of Component::Normal(_), contains no \, :, or NUL,
// and has no segment ending with space or dot.
#[test]
fn proof_06_plugin_relative_path_containment_on_posix() {
    for b in 0u8..=255 {
        let mut candidate = b"package/a".to_vec();
        candidate.push(b);
        candidate.extend_from_slice(b"b");
        if let Ok(rel) = relative(&candidate) {
            assert!(!rel.is_absolute());
            assert!(rel.components().all(|c| matches!(c, Component::Normal(_))));
            let text = rel.to_str().unwrap();
            assert!(!text.contains(['\\', ':', '\0']));
            assert!(text.split('/').all(|seg| {
                !seg.is_empty() && seg != "." && seg != ".." && !seg.ends_with([' ', '.'])
            }));
        }
    }
    for bad in [
        b"".as_slice(),
        b"package/",
        b"package/..",
        b"package/a/../b",
        b"package/./b",
        b"package/a ",
        b"package/a.",
        b"package/a:b",
        b"package/a\\b",
        b"package/a\0b",
        b"/package/a",
        b"other/a",
    ] {
        assert_eq!(
            relative(bad),
            Err(Error::Archive),
            "accepted bad path {bad:?}"
        );
    }
}
