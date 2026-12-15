#[cfg(feature = "portable")]
mod runtime_archive;
fn main() {
    #[cfg(feature = "portable")]
    runtime_archive::build().expect("assemble runtime resources");
    let commands = &[
        "endpoints_list",
        "endpoints_save",
        "endpoints_delete",
        "endpoints_confirm_delete",
        "settings_get",
        "settings_save",
        "companion_plugin_status",
        "companion_plugin_install",
        "companion_plugin_uninstall",
        "companion_plugin_show_package",
        "tunnels_start",
        "tunnels_stop",
        "ssh_pairing_inspect",
        "ssh_pairing_pair",
        "endpoints_copy_link",
        "endpoints_open",
        "local_dsh_start",
        "local_dsh_save",
        "local_dsh_stop",
        "local_dsh_open",
    ];
    let manifest = tauri_build::AppManifest::new().commands(commands);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("build desktop resources");
}
