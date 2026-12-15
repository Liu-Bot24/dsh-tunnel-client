use std::{env, fs, path::PathBuf, process::Command};
fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let plugin = root.join("plugins/artifact-preview");
    println!("cargo:rerun-if-changed={}", plugin.display());
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(plugin.join("package.json")).unwrap()).unwrap();
    let name = manifest["name"].as_str().unwrap();
    let version = manifest["version"].as_str().unwrap();
    let archive = root.join(format!("resources/plugins/{name}-{version}.tgz"));
    if !archive.exists() {
        let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
        assert!(
            Command::new(npm)
                .current_dir(&root)
                .args(["run", "plugin:pack"])
                .status()
                .expect("Node.js and npm required")
                .success()
        );
    }
    println!("cargo:rerun-if-changed={}", archive.display());
    println!("cargo:rustc-env=PLUGIN_NAME={name}");
    println!("cargo:rustc-env=PLUGIN_VERSION={version}");
    println!("cargo:rustc-env=PLUGIN_ARCHIVE={}", archive.display());
}
