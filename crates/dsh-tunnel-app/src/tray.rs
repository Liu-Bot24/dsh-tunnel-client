use dsh_tunnel_core::{
    Result,
    endpoint::LOCAL,
    service::AppService,
    tray_model::{Node, model},
};
use std::sync::{Arc, Mutex};
use tauri::{
    AppHandle, Manager,
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

#[derive(Default)]
struct Cache(Mutex<Vec<Node>>);
fn submenu(app: &AppHandle, node: &Node) -> tauri::Result<Submenu<tauri::Wry>> {
    let menu = Submenu::new(app, node.label.replace('&', "&&"), true)?;
    for child in &node.children {
        if !child.children.is_empty() {
            menu.append(&submenu(app, child)?)?
        } else if let Some(id) = child.action.as_ref() {
            menu.append(&MenuItem::with_id(
                app,
                id,
                &child.label,
                true,
                None::<&str>,
            )?)?
        } else {
            menu.append(&MenuItem::new(app, &child.label, false, None::<&str>)?)?
        }
    }
    Ok(menu)
}
fn build(app: &AppHandle, nodes: &[Node]) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::new(app)?;
    for node in nodes {
        if node.label.is_empty() {
            menu.append(&PredefinedMenuItem::separator(app)?)?
        } else if let Some(id) = node.action.as_ref() {
            menu.append(&MenuItem::with_id(
                app,
                id,
                &node.label,
                true,
                None::<&str>,
            )?)?
        } else {
            menu.append(&submenu(app, node)?)?
        }
    }
    Ok(menu)
}
pub fn refresh(app: &AppHandle) -> tauri::Result<()> {
    let Some(tray) = app.tray_by_id("main-tray") else {
        return Ok(());
    };
    let cache = app.state::<Cache>();
    let nodes = model(&app.state::<Arc<AppService>>().snapshot());
    if *cache.0.lock().unwrap() != nodes {
        tray.set_menu(Some(build(app, &nodes)?))?;
        *cache.0.lock().unwrap() = nodes;
    }
    Ok(())
}
pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let nodes = model(&app.state::<Arc<AppService>>().snapshot());
    let menu = build(app, &nodes)?;
    app.manage(Cache(Mutex::new(nodes)));
    #[cfg(target_os = "macos")]
    let icon = Image::from_bytes(include_bytes!("../../../resources/trayTemplate@2x.png"))?;
    #[cfg(windows)]
    let icon = Image::from_bytes(include_bytes!("../../../resources/app-icon.ico"))?;
    let last = Mutex::new(None::<std::time::Instant>);
    TrayIconBuilder::with_id("main-tray")
        .tooltip("DSH Tunnel")
        .icon_templated(icon)
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_tray_icon_event(move |tray, event| {
            let show = match event {
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => true,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => {
                    let previous = last.lock().unwrap().replace(std::time::Instant::now());
                    cfg!(windows) || previous.is_some_and(|t| t.elapsed().as_millis() < 450)
                }
                _ => false,
            };
            if show {
                super::show(tray.app_handle())
            }
        })
        .on_menu_event(|app, event| {
            let id = event.id().as_ref().to_string();
            match id.as_str() {
                "show" => super::show(app),
                "quit" => super::quit(app),
                _ => {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let service = app.state::<Arc<AppService>>();
                        if action(&service, &id).await.is_err() {
                            super::show(&app);
                            let message = match id.split(':').next().unwrap() {
                                "local-start" => "本机 DSH 启动失败，请在主窗口查看状态。",
                                "local-open" => "WebUI 无法打开，请在主窗口查看状态。",
                                "local-stop" => "本机 DSH 停止失败，请在主窗口查看状态。",
                                "start" => "连接失败，请在主窗口查看状态。",
                                "open" => "DSH 无法打开，请在主窗口查看状态。",
                                _ => "断开失败，请在主窗口查看状态。",
                            };
                            super::host::alert(&app, message)
                        }
                    });
                }
            }
        })
        .build(app)?;
    Ok(())
}
async fn action(s: &AppService, id: &str) -> Result<()> {
    match id {
        "local-start" => {
            super::resources::ready().await?;
            if !s.start_local().await?.cancelled {
                s.access(LOCAL, false).await?;
            }
        }
        "local-open" => {
            s.access(LOCAL, false).await?;
        }
        "local-stop" => {
            s.stop_local().await?;
        }
        _ => {
            if let Some((op, key)) = id.split_once(':') {
                match op {
                    "start" => {
                        s.start(key).await?;
                        s.access(key, false).await?;
                    }
                    "open" => {
                        s.access(key, false).await?;
                    }
                    "stop" => {
                        s.stop(key).await?;
                    }
                    _ => (),
                }
            }
        }
    }
    Ok(())
}
