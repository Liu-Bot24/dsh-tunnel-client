#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod commands;
mod host;
mod resources;
#[cfg(target_os = "macos")]
mod snapshot;
mod tray;
use dsh_tunnel_core::{
    service::{AppService, Paths},
    store::{Status, THEMES},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tauri::{
    AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    webview::{Color, NewWindowResponse, PermissionResponse},
};

static CLOSING: AtomicBool = AtomicBool::new(false);
static CLEAN: AtomicBool = AtomicBool::new(false);
fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
// WM_SIZE also fires for minimization and restoration. Query IsIconic through
// Tauri rather than treating a focus loss or a particular size as minimized.
// Only hide the child WebView: hiding the top-level window loses its taskbar entry.
#[cfg(windows)]
fn sync_webview_visibility(app: &AppHandle, hidden: &AtomicBool) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let Ok(minimized) = window.is_minimized() else {
        return;
    };
    if hidden.swap(minimized, Ordering::Relaxed) == minimized {
        return;
    }
    let webview: &tauri::Webview = window.as_ref();
    let result = if minimized {
        webview.hide()
    } else {
        webview.show()
    };
    if result.is_err() {
        hidden.store(!minimized, Ordering::Relaxed);
    }
}

fn quit(app: &AppHandle) {
    if CLOSING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let service = app.state::<Arc<AppService>>();
        if service.quit().await.is_ok() {
            CLEAN.store(true, Ordering::SeqCst);
            app.exit(0)
        } else {
            CLOSING.store(false, Ordering::SeqCst);
            show(&app);
            host::alert(&app, "仍有连接或本机 DSH 未能停止，请重试。")
        }
    });
}
fn background(theme: &str) -> Color {
    let rgb = THEMES
        .iter()
        .find(|(id, _)| *id == theme)
        .unwrap_or(&THEMES[0])
        .1;
    Color((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255)
}
fn allowed(url: &tauri::Url) -> bool {
    matches!(
        url.as_str(),
        "tauri://localhost/"
            | "tauri://localhost/index.html"
            | "http://tauri.localhost/"
            | "http://tauri.localhost/index.html"
    )
}
fn setup(app: &mut tauri::App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let paths =
        Paths::resolve(resources::resolve(&handle)?).map_err(|_| "data directory unavailable")?;
    let profile = paths.layout.isolated.then(|| paths.data.join("webview"));
    let service = Arc::new(
        AppService::new(paths, Arc::new(host::Desktop(handle.clone())))
            .map_err(|_| "cannot initialize settings")?,
    );
    let settings = service.settings();
    app.manage(service.clone());
    let mut window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("DSH Tunnel")
        .inner_size(940., 680.)
        .min_inner_size(760., 540.)
        .center()
        .background_color(background(&settings.theme))
        .initialization_script(format!("window.__initialTheme = '{}';", settings.theme))
        .on_navigation(allowed)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_permission_request(|_, _| PermissionResponse::Deny)
        .disable_drag_drop_handler();
    if let Some(p) = profile {
        window = window.data_directory(p)
    }
    // Tauri runs setup after Builder::build. Handle WebView2 creation errors
    // here, before the event loop converts a failed setup hook into a panic.
    #[cfg(windows)]
    let main = window.build().unwrap_or_else(|_| {
        startup_failed();
        std::process::exit(1)
    });
    #[cfg(not(windows))]
    let main = window.build()?;
    main.on_window_event({
        let app = handle.clone();
        #[cfg(windows)]
        let webview_hidden = AtomicBool::new(false);
        move |e| {
            #[cfg(windows)]
            if matches!(e, WindowEvent::Resized(_) | WindowEvent::Focused(_)) {
                sync_webview_visibility(&app, &webview_hidden);
            }
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
                #[cfg(windows)]
                quit(&app);
            }
        }
    });
    tray::init(&handle)?;
    #[cfg(target_os = "macos")]
    snapshot::schedule(&main);
    match service.status {
        Status::Recovered => {
            host::alert(&handle, "主机配置已损坏。原文件已备份，并已恢复默认配置。")
        }
        Status::ReadOnly => host::alert(
            &handle,
            "无法安全读取或保存主机配置。当前将以只读模式运行。",
        ),
        _ => (),
    }
    if service.bad_settings {
        host::alert(&handle, "无法读取界面设置，已恢复默认设置。")
    }
    #[cfg(unix)]
    tauri::async_runtime::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};
        if let (Ok(mut term), Ok(mut interrupt)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) {
            loop {
                tokio::select! {_=term.recv()=>quit(&handle),_=interrupt.recv()=>quit(&handle)}
            }
        }
    });
    Ok(())
}
fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            commands::endpoints_list,
            commands::endpoints_save,
            commands::endpoints_delete,
            commands::endpoints_confirm_delete,
            commands::settings_get,
            commands::settings_save,
            commands::companion_plugin_status,
            commands::companion_plugin_install,
            commands::companion_plugin_uninstall,
            commands::companion_plugin_show_package,
            commands::tunnels_start,
            commands::tunnels_stop,
            commands::ssh_pairing_inspect,
            commands::ssh_pairing_pair,
            commands::endpoints_copy_link,
            commands::endpoints_open,
            commands::local_dsh_start,
            commands::local_dsh_save,
            commands::local_dsh_stop,
            commands::local_dsh_open
        ])
        .setup(setup)
        .build(tauri::generate_context!());
    let Ok(app) = app else {
        #[cfg(windows)]
        startup_failed();
        std::process::exit(1);
    };
    app.run(|app, event| match event {
        RunEvent::ExitRequested { api, .. } if !CLEAN.load(Ordering::SeqCst) => {
            api.prevent_exit();
            quit(app)
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show(app),
        _ => (),
    })
}
#[cfg(windows)]
fn startup_failed() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let message = wide(
        "无法启动 DSH Tunnel。请检查应用文件并安装 Microsoft Edge WebView2 Evergreen 运行时。\nhttps://developer.microsoft.com/microsoft-edge/webview2/",
    );
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            wide("DSH Tunnel").as_ptr(),
            MB_ICONERROR,
        );
    }
}
#[test]
fn trusted_main_document_only() {
    for (url, expected) in [
        ("tauri://localhost/index.html", true),
        ("http://tauri.localhost/", true),
        ("tauri://localhost/other", false),
        ("https://example.test/", false),
        ("tauri://localhost/?q", false),
    ] {
        assert_eq!(allowed(&tauri::Url::parse(url).unwrap()), expected)
    }
}
