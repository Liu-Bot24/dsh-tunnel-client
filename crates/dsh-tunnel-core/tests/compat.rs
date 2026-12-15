use dsh_tunnel_core::{Error, endpoint::*, launch::*, store::*, web_auth::*};
use serde_json::json;
use std::{fs, path::Path};
use tempfile::tempdir;
#[test]
fn aliases_defaults_and_markers() {
    let e =
        Endpoint::parse(&json!({"name":" Work Mac ","sshHost":"work-mac","sshUser":" "})).unwrap();
    assert_eq!(e.name, "Work Mac");
    assert!(uuid::Uuid::parse_str(&e.id).is_ok());
    assert_eq!(e.ssh_user, None);
    assert_eq!(e.ssh_port, None);
    assert_eq!(e.url(), "http://127.0.0.1:13080/?dsh_tunnel_preview=web");
    let l = Endpoint::local();
    assert_eq!(l.id, LOCAL);
    assert!(l.ssh_host.is_none() && l.local_port.is_none());
    assert_eq!(l.url(), "http://127.0.0.1:3080/");
}
#[test]
fn rejects_reserved_mode_options_and_bad_ports() {
    for v in [
        json!({"id":LOCAL}),
        json!({"id":"x","mode":"local"}),
        json!({"mode":"direct"}),
        json!({"sshHost":"-oProxyCommand=bad"}),
        json!({"sshUser":"-F"}),
        json!({"localPort":70000}),
        json!({"sshPort":"3.1"}),
        json!({"remotePort":0}),
        json!({"name":"🐋".repeat(41)}),
    ] {
        let mut e = json!({"name":"host","sshHost":"alias"});
        e.as_object_mut()
            .unwrap()
            .extend(v.as_object().unwrap().clone());
        assert!(Endpoint::parse(&e).is_err())
    }
    assert_eq!(
        Endpoint::parse(
            &json!({"name":"🐋".repeat(40),"sshHost":"[::1]","localPort":1234.0,"sshPort":" 22 "})
        )
        .unwrap()
        .ssh_port,
        Some(22)
    )
}
#[test]
fn legacy_0113_bytes() {
    let d = tempdir().unwrap();
    let s = Store(d.path().join("endpoints.json"));
    for bytes in [
        include_bytes!("fixtures/legacy.json").as_slice(),
        include_bytes!("fixtures/endpoints.json"),
    ] {
        fs::write(&s.0, bytes).unwrap();
        let (v, status) = s.load();
        assert_eq!(status, Status::Loaded);
        assert_eq!(v.len(), 3);
        assert_eq!(fs::read(&s.0).unwrap(), bytes);
        s.save(&v).unwrap();
        assert_eq!(
            fs::read(&s.0).unwrap(),
            include_bytes!("fixtures/endpoints.json")
        );
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(&s.0).unwrap().mode() & 0o777, 0o600);
        }
    }
    let p = d.path().join("settings.json");
    for settings in [
        json!({"theme":"phosphor"}),
        json!({"theme":"phosphor","dshRuntime":"obsolete"}),
    ] {
        json(&p, &settings).unwrap();
        let data = Settings::load(&p).unwrap();
        assert_eq!(data.dsh_launch_command, DEFAULT);
        json(&p, &data).unwrap();
        assert_eq!(
            fs::read(&p).unwrap(),
            include_bytes!("fixtures/settings.json")
        )
    }
    let mut store = Handoff {
        dir: d.path().join(".dsh-tunnel"),
        owner: "00000000-0000-4000-8000-000000000001".into(),
    };
    let bytes = include_bytes!("fixtures/web-auth-31842.json");
    let p = store.path(31842);
    mkdir(&store.dir).unwrap();
    fs::write(&p, bytes).unwrap();
    let link = store.read(31842).unwrap();
    store.publish(31842, &link, Some(440)).unwrap();
    assert_eq!(fs::read(&p).unwrap(), bytes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(fs::metadata(&p).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(&store.dir).unwrap().mode() & 0o777, 0o700);
    }
    let own = std::mem::take(&mut store.owner);
    store.remove(31842).unwrap();
    assert!(p.exists());
    store.owner = own;
    store.remove(31842).unwrap();
    assert!(!p.exists())
}
#[test]
fn store_migration_uniqueness_recovery() {
    let d = tempdir().unwrap();
    let s = Store(d.path().join("endpoints.json"));
    assert_eq!(s.load().1, Status::Created);
    let l = Endpoint::local();
    assert_eq!(s.save(&[l.clone(), l.clone()]), Err(Error::Duplicate));
    let a = Endpoint::parse(&json!({"name":"A","sshHost":"a"})).unwrap();
    let mut b = a.clone();
    b.id = "b".into();
    assert_eq!(s.save(&[l, a.clone(), b]), Err(Error::Assigned(13080)));
    assert_eq!(s.save(std::slice::from_ref(&a)), Err(Error::NoLocal));
    json(&s.0, &vec![a]).unwrap();
    assert_eq!(s.load().1, Status::Migrated);
    assert_eq!(s.load().1, Status::Loaded);
    fs::write(&s.0, [255, 42]).unwrap();
    assert_eq!(s.load().1, Status::Recovered);
    let backup = fs::read_dir(d.path())
        .unwrap()
        .flatten()
        .find(|e| e.path().extension().unwrap() == "corrupt")
        .unwrap();
    assert_eq!(fs::read(backup.path()).unwrap(), [255, 42]);
    assert_eq!(Store(d.path().into()).load().1, Status::ReadOnly)
}
#[test]
fn settings_and_parser() {
    for (name, _) in THEMES {
        assert_eq!(Settings::parse(&json!({"theme":name})).unwrap().theme, name)
    }
    assert!(Settings::parse(&json!({"theme":"other"})).is_err());
    for bad in [
        " ",
        "foo\nbar",
        "x\0y",
        "'abc",
        "''",
        "a".repeat(2049).as_str(),
    ] {
        assert!(Settings::parse(&json!({"dshLaunchCommand":bad})).is_err())
    }
    assert_eq!(
        parse(r#""C:\Program Files\nodejs\npx.cmd" 'a b' --yes "" "x\"y""#).unwrap(),
        [
            r"C:\Program Files\nodejs\npx.cmd",
            "a b",
            "--yes",
            "",
            "x\"y"
        ]
    );
    for (ver, ok) in [
        ("0.1.0-rc.7", Some(false)),
        ("0.1.0-rc.8", Some(true)),
        ("0.1.0", Some(true)),
        ("0.0.9", Some(false)),
        ("0.2.2-rc.5", Some(true)),
        ("latest", Some(true)),
        ("next", Some(true)),
        ("dev", None),
    ] {
        for prefix in ["", "--package="] {
            assert_eq!(infer(&[format!("{prefix}@deepseek-ai/dsh@{ver}")]), ok)
        }
    }
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("npx.cmd");
    fs::write(&path, []).unwrap();
    assert_eq!(resolve("npx", &[tmp.path().into()], true), path);
    assert_eq!(resolve("dsh", &[], false), Path::new("dsh"));
}
#[test]
fn validate_auth_and_forward() {
    let t = "a".repeat(20);
    for host in ["[::1]", "localhost", "127.0.0.1"] {
        let l = Link::from_line(&format!("dsh web: http://{host}:32001/?token={t}#"), 32001)
            .unwrap()
            .forwarded(12345);
        assert_eq!(l.value(), format!("http://127.0.0.1:12345/?token={t}"))
    }
    for s in [
        "https://localhost:2/",
        "http://host:2/",
        "http://user@localhost:2/",
        "http://localhost:1/",
        "http://localhost:2/path",
        "http://localhost:2/?token=dup&",
    ] {
        assert!(Link::parse(&format!("{s}?token={t}"), 2).is_none())
    }
    for suffix in ["#a", "&token=again"] {
        assert!(Link::parse(&format!("http://localhost:2/?token={t}{suffix}"), 2).is_none())
    }
}
#[cfg(unix)]
#[test]
fn refuses_symlink_handoff() {
    let d = tempdir().unwrap();
    let h = Handoff {
        dir: d.path().join("link"),
        owner: "test".into(),
    };
    std::os::unix::fs::symlink(d.path(), &h.dir).unwrap();
    fs::write(
        h.path(31842),
        include_bytes!("fixtures/web-auth-31842.json"),
    )
    .unwrap();
    assert!(h.read(31842).is_none());
    assert!(h.clear(31842).is_err())
}
