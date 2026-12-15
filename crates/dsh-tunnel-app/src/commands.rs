use dsh_tunnel_core::{
    Error, Result,
    endpoint::{Endpoint, LOCAL},
    manager::{LocalState, TunnelView},
    pairing::Inspection,
    plugin::{Action, Status},
    service::{AppService, Snapshot, Started},
    store::Settings,
};
use serde_json::{Value, json};
use std::sync::Arc;
type Service<'a> = tauri::State<'a, Arc<AppService>>;
#[tauri::command]
pub async fn endpoints_list(svc: Service<'_>) -> Result<Snapshot> {
    Ok(svc.list().await)
}
#[tauri::command]
pub async fn endpoints_save(svc: Service<'_>, input: Value) -> Result<Endpoint> {
    svc.save(input).await
}
#[tauri::command]
pub async fn endpoints_delete(svc: Service<'_>, id: String) -> Result<bool> {
    svc.delete(&id).await
}
#[tauri::command]
pub async fn endpoints_confirm_delete(
    svc: Service<'_>,
    id: String,
    app: tauri::AppHandle,
) -> Result<bool> {
    let endpoint = svc.find(&id)?;
    Ok(super::host::ask(
        &app,
        "DSH Tunnel",
        format!("删除“{}”？", endpoint.name),
        "删除".into(),
    )
    .await)
}
#[tauri::command]
pub async fn settings_get(svc: Service<'_>) -> Result<Settings> {
    Ok(svc.settings())
}
#[tauri::command]
pub async fn settings_save(
    svc: Service<'_>,
    input: Value,
    window: tauri::WebviewWindow,
) -> Result<Settings> {
    let s = svc.save_settings(input).await?;
    let _ = window.set_background_color(Some(super::background(&s.theme)));
    Ok(s)
}
#[tauri::command]
pub async fn companion_plugin_status(svc: Service<'_>) -> Result<Status> {
    svc.plugin(Action::Inspect).await
}
#[tauri::command]
pub async fn companion_plugin_install(svc: Service<'_>) -> Result<Status> {
    super::resources::ready().await?;
    svc.plugin(Action::Install).await
}
#[tauri::command]
pub async fn companion_plugin_uninstall(svc: Service<'_>) -> Result<Status> {
    svc.plugin(Action::Uninstall).await
}
#[tauri::command]
pub async fn companion_plugin_show_package(svc: Service<'_>) -> Result<bool> {
    svc.reveal()?;
    Ok(true)
}
#[tauri::command]
pub async fn tunnels_start(svc: Service<'_>, id: String) -> Result<TunnelView> {
    svc.start(&id).await
}
#[tauri::command]
pub async fn tunnels_stop(svc: Service<'_>, id: String) -> Result<Option<TunnelView>> {
    svc.stop(&id).await
}
#[tauri::command]
pub async fn ssh_pairing_inspect(svc: Service<'_>, id: String) -> Result<Inspection> {
    svc.manager.ssh.inspect(&svc.find(&id)?).await
}
#[tauri::command]
pub async fn ssh_pairing_pair(svc: Service<'_>, input: Value) -> Result<Value> {
    let id = input["endpointId"].as_str().ok_or(Error::Internal)?;
    let approved = input["approvedFingerprint"]
        .as_str()
        .ok_or(Error::Confirm)?;
    svc.pair(
        id,
        input["password"].as_str().ok_or(Error::Password)?,
        approved,
    )
    .await?;
    Ok(json!({"paired":true,"fingerprint":approved}))
}
#[tauri::command]
pub async fn endpoints_copy_link(svc: Service<'_>, id: String) -> Result<Value> {
    svc.access(&id, true).await?;
    Ok(json!({"copied":true}))
}
#[tauri::command]
pub async fn endpoints_open(svc: Service<'_>, id: String) -> Result<String> {
    svc.access(&id, false).await
}
#[tauri::command]
pub async fn local_dsh_start(svc: Service<'_>) -> Result<Started> {
    super::resources::ready().await?;
    svc.start_local().await
}
#[tauri::command]
pub async fn local_dsh_save(svc: Service<'_>, input: Value) -> Result<Endpoint> {
    svc.save_local(input).await
}
#[tauri::command]
pub async fn local_dsh_stop(svc: Service<'_>) -> Result<LocalState> {
    svc.stop_local().await
}
#[tauri::command]
pub async fn local_dsh_open(svc: Service<'_>) -> Result<String> {
    svc.access(LOCAL, false).await
}
