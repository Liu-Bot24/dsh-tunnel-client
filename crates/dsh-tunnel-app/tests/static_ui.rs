use std::{fs, path::PathBuf};
fn read(path: &str) -> String {
    fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path),
    )
    .unwrap()
}
fn config() -> serde_json::Value {
    serde_json::from_str(&read("crates/dsh-tunnel-app/tauri.conf.json")).unwrap()
}
#[test]
fn app_scope_and_bridge() {
    let m: serde_json::Value =
        serde_json::from_str(&read("crates/dsh-tunnel-app/capabilities/main.json")).unwrap();
    assert_eq!(m["windows"], serde_json::json!(["main"]));
    assert!(m["remote"].is_null());
    let bridge = read("ui/bridge.js");
    for permission in m["permissions"].as_array().unwrap() {
        let p = permission.as_str().unwrap();
        if matches!(p, "core:event:allow-listen" | "core:event:allow-unlisten") {
            continue;
        }
        let cmd = p.strip_prefix("allow-").unwrap().replace('-', "_");
        assert!(bridge.contains(&format!("invoke('{cmd}'")));
        assert!(read("crates/dsh-tunnel-app/src/commands.rs").contains(&format!("fn {cmd}(")));
    }
    for path in [
        "ui/bridge.js",
        "ui/app.js",
        "crates/dsh-tunnel-app/src/commands.rs",
    ] {
        let source = read(path);
        assert!(!source.contains("token") && !source.contains("authUrl"));
    }
    let js = read("ui/app.js");
    assert!(js.contains("!skipPairingCheck && endpoint"));
    assert!(!js.contains("window.confirm"));
    assert!(
        js.contains("companionPluginBusy || !state?.canInstall")
            && js.contains("companionPluginBusy || !state?.canUninstall")
    );
}
#[test]
fn tray_singleton_close_quit_and_native_open() {
    let main = read("crates/dsh-tunnel-app/src/main.rs");
    let tray = read("crates/dsh-tunnel-app/src/tray.rs");
    let host = read("crates/dsh-tunnel-app/src/host.rs");
    assert_eq!(tray.matches("TrayIconBuilder::").count(), 1);
    for text in [
        "tauri_plugin_single_instance::init",
        "WindowEvent::CloseRequested",
        "w.hide()",
        "RunEvent::ExitRequested",
        "service.quit().await",
        "RunEvent::Reopen",
        "PermissionResponse::Deny",
        "NewWindowResponse::Deny",
    ] {
        assert!(main.contains(text), "{text}")
    }
    assert!(!main.contains(".menu("));
    assert!(tray.contains("show_menu_on_left_click"));
    assert!(tray.contains("icon_templated"));
    assert!(host.contains("NSWorkspace") && host.contains("ShellExecuteW"));
    assert!(!host.contains("Command::"));
}
#[test]
fn icons_and_bundled_resources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources");
    let mac = fs::read(root.join("app-icon.icns")).unwrap();
    assert_eq!(&mac[..4], b"icns");
    let win = fs::read(root.join("app-icon.ico")).unwrap();
    assert_eq!(&win[..4], &[0, 0, 1, 0]);
    assert!(u16::from_le_bytes([win[4], win[5]]) >= 8);
    for (file, width, height) in [
        ("trayTemplate.png", 18, 16),
        ("trayTemplate@2x.png", 36, 32),
    ] {
        let data = fs::read(root.join(file)).unwrap();
        assert_eq!(&data[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!((data[19], data[23]), (width, height));
        assert_eq!(data[25], 6)
    }
    let c = config();
    let bundle = &c["bundle"];
    assert_eq!(bundle["macOS"]["minimumSystemVersion"], "12.0");
    assert_eq!(bundle["windows"]["nsis"]["installMode"], "currentUser");
    assert_eq!(
        bundle["windows"]["webviewInstallMode"]["type"],
        "embedBootstrapper"
    );
    let resources = bundle["resources"].as_object().unwrap();
    assert_eq!(resources.len(), 3);
    for (src, dest) in [
        ("resources/dsh-runner", "dsh-runner/"),
        ("resources/plugin-tools", "plugin-tools/"),
        ("node_modules/pnpm", "pnpm/"),
    ] {
        assert_eq!(resources[&format!("../../{src}/")], dest)
    }
    let package: serde_json::Value = serde_json::from_str(&read("package.json")).unwrap();
    assert_eq!(package["devDependencies"]["pnpm"], "11.19.0");
    assert_eq!(package["version"], c["version"]);
    assert_eq!(c["version"], env!("CARGO_PKG_VERSION"));
    for file in ["pnpm", "pnpm.cmd"] {
        assert!(read(&format!("resources/plugin-tools/{file}")).contains("DSH_TUNNEL_PNPM_PATH"))
    }
    for file in ["dsh", "dsh.cmd"] {
        let s = read(&format!("resources/dsh-runner/{file}"));
        assert!(s.contains("--yes @deepseek-ai/dsh"));
        assert!(!s.contains("@latest") && !s.contains("--package"))
    }
    assert!(read("ui/index.html").contains(dsh_tunnel_core::launch::DEFAULT));
    assert!(!dsh_tunnel_core::plugin::PACKAGE.is_empty());
}

#[test]
fn windows_minimize_controls_the_webview_not_the_taskbar_window() {
    let main = read("crates/dsh-tunnel-app/src/main.rs");
    let (_, rest) = main.split_once("fn sync_webview_visibility(").unwrap();
    let (handler, _) = rest.split_once("\n}").unwrap();
    assert!(handler.contains("window.is_minimized()"));
    assert!(handler.contains("webview.hide()") && handler.contains("webview.show()"));
    assert!(!handler.contains("window.hide()"));
    assert!(main.contains("WindowEvent::Resized("));
    assert!(main.contains("w.unminimize()"));
}
