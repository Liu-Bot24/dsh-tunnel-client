//! Opt-in visual verification on an isolated profile. Capture only our own WKWebView.
use block2::RcBlock;
use objc2_app_kit::NSImage;
use objc2_foundation::NSError;
use objc2_web_kit::WKWebView;
use std::{path::PathBuf, time::Duration};
use tauri::{Manager, WebviewWindow};

pub fn schedule(window: &WebviewWindow) {
    let Some(root) = std::env::var_os("DSH_TUNNEL_DATA_DIR") else {
        return;
    };
    if std::env::var_os("DSH_TUNNEL_VERIFY_TRAY").is_some() {
        let app = window.app_handle().clone();
        let report = PathBuf::from(&root).join("tray.txt");
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(4)).await;
            if let Some(tray) = app.tray_by_id("main-tray")
                && let Ok(Some(rect)) = tray.rect()
            {
                let _ = std::fs::write(report, format!("{rect:?}"));
                let _ = tray.show_menu();
            }
        });
    }
    if std::env::var_os("DSH_TUNNEL_SNAPSHOT").is_none() {
        return;
    }
    let path = PathBuf::from(root).join("window.tiff");
    let window = window.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let _ = window.eval("document.querySelectorAll('.endpoint-row')[1]?.click()");
        tokio::time::sleep(Duration::from_millis(400)).await;
        let _ = window.with_webview(move |webview| {
            let done = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
                // SAFETY: WebKit owns the nullable image until this completion block returns.
                if let Some(image) = unsafe { image.as_ref() }
                    && let Some(data) = image.TIFFRepresentation()
                {
                    let _ = std::fs::write(&path, data.to_vec());
                }
            });
            // SAFETY: with_webview runs on AppKit's main thread with a live WKWebView.
            unsafe {
                let view: &WKWebView = &*webview.inner().cast();
                view.takeSnapshotWithConfiguration_completionHandler(None, &done);
            }
        });
    });
}
