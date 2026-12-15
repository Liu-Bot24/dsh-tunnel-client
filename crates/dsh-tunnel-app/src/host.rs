use crate::tray;
use async_trait::async_trait;
use dsh_tunnel_core::{Error, Result, manager::Event, service::Host};
use std::path::Path;
use tauri::{AppHandle, Emitter};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

pub struct Desktop(pub AppHandle);
pub fn alert(app: &AppHandle, msg: &str) {
    app.dialog()
        .message(msg)
        .kind(MessageDialogKind::Error)
        .title("DSH Tunnel")
        .show(|_| {});
}
pub async fn ask(app: &AppHandle, title: &str, text: String, ok: String) -> bool {
    let (send, recv) = tokio::sync::oneshot::channel();
    app.dialog()
        .message(text)
        .kind(MessageDialogKind::Warning)
        .title(title)
        .buttons(MessageDialogButtons::OkCancelCustom(ok, "取消".into()))
        .show(move |answer| {
            let _ = send.send(answer);
        });
    recv.await.unwrap_or(false)
}
#[async_trait]
impl Host for Desktop {
    fn emit(&self, event: Event) {
        let app = &self.0;
        let _ = match event {
            Event::Local(state) => app.emit_to("main", "local-dsh:state", state),
            Event::Tunnel(state) => app.emit_to("main", "tunnels:state", state),
            Event::Endpoints(entries) => app.emit_to("main", "endpoints:changed", entries),
        };
        // Never call back into a manager synchronously while processing a state transition.
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let _ = tray::refresh(&handle);
        });
    }
    async fn ask_port(&self, p: u16, next: u16) -> bool {
        ask(
            &self.0,
            "本地端口已占用",
            format!("本地端口 {p} 已被其他程序占用\n可以改用 {next} 启动本机 DSH。"),
            format!("改用 {next}"),
        )
        .await
    }
    fn reveal(&self, path: &Path) -> Result<()> {
        tauri_plugin_opener::reveal_item_in_dir(path).map_err(|_| Error::Internal)
    }
    fn copy(&self, text: &str) -> Result<()> {
        arboard::Clipboard::new()
            .and_then(|mut c| c.set_text(text))
            .map_err(|_| Error::Internal)
    }
    fn open_url(&self, url: &str) -> Result<()> {
        if native_open(url) {
            Ok(())
        } else {
            Err(Error::Internal)
        }
    }
}
#[cfg(target_os = "macos")]
fn native_open(url: &str) -> bool {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};
    NSURL::URLWithString(&NSString::from_str(url))
        .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
}
#[cfg(windows)]
fn native_open(url: &str) -> bool {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide: Vec<_> = url.encode_utf16().chain([0]).collect();
    // SAFETY: the NUL-terminated URL lives for the call. The OS selects the default browser.
    (unsafe {
        ShellExecuteW(
            null_mut(),
            null(),
            wide.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize)
        > 32
}
