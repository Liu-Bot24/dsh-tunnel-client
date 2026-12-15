use dsh_tunnel_core::{
    Error,
    launch::{Layout, Runtime},
    plugin::*,
    store,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn runtime(root: &Path, mode: &str) -> Runtime {
    let layout = Layout {
        home: root.into(),
        dsh_home: root.join("dsh root"),
        resources: root.into(),
        isolated: true,
    };
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/worker.cjs");
    Runtime::new(layout, &format!("node \"{}\" {mode}", script.display())).unwrap()
}
fn manifest(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}
#[tokio::test]
async fn init_selected_cli_stable_path_and_busy_guards() {
    let d = tempfile::tempdir().unwrap();
    let rt = runtime(d.path(), "init");
    let p = Plugin::new(&rt);
    assert_eq!(
        p.apply(Action::Install, true).await.unwrap_err(),
        Error::InstallBusy
    );
    assert_eq!(
        p.apply(Action::Uninstall, true).await.unwrap_err(),
        Error::UninstallBusy
    );
    assert!(!rt.layout.dsh_home.exists());
    let unavailable = p.inspect(true).unwrap();
    assert!(
        unavailable.blocked_by_running_dsh
            && !unavailable.can_install
            && !unavailable.can_uninstall
    );
    let a = p.apply(Action::Install, false).await.unwrap();
    assert_eq!(a.state, "installed");
    assert_eq!(a.bundled_version, "0.1.13");
    let file = p.package().unwrap();
    assert!(file.starts_with(d.path().join(".dsh-tunnel/packages")));
    assert_eq!(fs::read(&file).unwrap(), PACKAGE);
    let m = manifest(&rt.layout.dsh_home.join("profiles/web/package.json"));
    assert_eq!(m["dependencies"][NAME], format!("file:{}", file.display()));
}
#[tokio::test]
async fn stdout_diagnostics_and_invalid_manifest() {
    let d = tempfile::tempdir().unwrap();
    let rt = runtime(d.path(), "denied");
    let p = Plugin::new(&rt);
    assert_eq!(
        p.apply(Action::Install, false).await.unwrap_err(),
        Error::Permission
    );
    assert_eq!(failure("ERR_SQLITE_ERROR"), Error::Database);
    assert_eq!(failure("EPERM"), Error::Permission);
    assert_eq!(failure("secret"), Error::Install);
    let path = rt.layout.dsh_home.join("profiles/web");
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("package.json"), "{").unwrap();
    assert_eq!(p.inspect(false).unwrap_err(), Error::Manifest);
}
#[tokio::test]
async fn isolated_update_stale_repair_and_uninstall_keep_order() {
    let d = tempfile::tempdir().unwrap();
    let rt = runtime(d.path(), "denied");
    let p = Plugin::new(&rt);
    let profile = rt.layout.dsh_home.join("profiles/web");
    let path = profile.join("package.json");
    let modules = profile.join("node_modules");
    let target = modules.join(NAME);
    let sentinel = target.join("keep");
    let original = json!({"z":true,"dependencies":{"another":"1",(NAME):"file:missing.tgz","x":"2"},"a":2,"dsh":{"profile":{"bundles":["a",NAME,"b"]}}});
    store::json(&path, &original).unwrap();
    store::json(
        &target.join("package.json"),
        &json!({"name":NAME,"version":"0.1.13-rc.3"}),
    )
    .unwrap();
    store::json(&modules.join("another/keep"), &json!(1)).unwrap();
    assert_eq!(p.inspect(false).unwrap().state, "outdated");
    assert_eq!(
        p.apply(Action::Install, false).await.unwrap().state,
        "installed"
    );
    assert!(target.join("client.js").exists());
    store::json(&path, &original).unwrap();
    fs::write(&sentinel, "untouched").unwrap();
    let raw = fs::read(&path).unwrap();
    assert_eq!(p.inspect(false).unwrap().state, "broken");
    assert_eq!(fs::read(&path).unwrap(), raw);
    assert_eq!(
        p.apply(Action::Install, false).await.unwrap().state,
        "installed"
    );
    assert!(sentinel.exists());
    let mut m = manifest(&path);
    assert_eq!(m["dsh"]["profile"]["bundles"], json!(["a", NAME, "b"]));
    m["dsh"]["profile"]["bundles"] = json!(["a", "b"]);
    store::json(&path, &m).unwrap();
    assert_eq!(p.inspect(false).unwrap().state, "inactive");
    p.apply(Action::Install, false).await.unwrap();
    assert!(sentinel.exists());
    store::json(
        &target.join("package.json"),
        &json!({"name":NAME,"version":"5.0.0"}),
    )
    .unwrap();
    assert_eq!(
        p.apply(Action::Install, false).await.unwrap().state,
        "newer"
    );
    assert!(sentinel.exists());
    assert_eq!(
        p.apply(Action::Uninstall, false).await.unwrap().state,
        "missing"
    );
    assert!(!target.exists());
    assert!(modules.join("another/keep").exists());
    let m = manifest(&path);
    assert_eq!(
        m.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["z", "dependencies", "a", "dsh"]
    );
    assert_eq!(m["dependencies"], json!({"another":"1","x":"2"}));
    assert_eq!(m["dsh"]["profile"]["bundles"], json!(["a", "b"]));
    store::json(&path, &original).unwrap();
    assert_eq!(p.inspect(false).unwrap().state, "broken");
    assert_eq!(
        p.apply(Action::Uninstall, false).await.unwrap().state,
        "missing"
    );
    assert_eq!(fs::read_dir(modules).unwrap().count(), 1);
}

#[tokio::test]
async fn init_failure_and_versions_are_classified_without_replacing_newer_files() {
    let root = tempfile::tempdir().unwrap();
    let mut rt = runtime(root.path(), "unused");
    rt.executable = root.path().join("not-installed");
    let plugin = Plugin::new(&rt);
    assert_eq!(
        plugin.apply(Action::Install, false).await.unwrap_err(),
        Error::Init
    );
    let profile = rt.layout.dsh_home.join("profiles/web");
    store::json(
        &profile.join("package.json"),
        &json!({"dsh":{"profile":{"bundles":[NAME]}}}),
    )
    .unwrap();
    for (version, state) in [
        ("invalid", "outdated"),
        ("0.1.13-beta.1", "outdated"),
        ("0.1.13-rc.10", "outdated"),
        ("0.1.13+build.2", "installed"),
        ("0.2.0", "newer"),
    ] {
        store::json(
            &profile.join("node_modules").join(NAME).join("package.json"),
            &json!({"name":NAME,"version":version}),
        )
        .unwrap();
        assert_eq!(plugin.inspect(false).unwrap().state, state)
    }
}
