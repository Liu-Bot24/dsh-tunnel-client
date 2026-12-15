use dsh_tunnel_core::Result;
use std::path::PathBuf;
use tauri::AppHandle;

#[cfg(not(feature = "portable"))]
pub fn resolve(app: &AppHandle) -> tauri::Result<PathBuf> {
    use tauri::Manager;
    if cfg!(debug_assertions) {
        Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources"))
    } else {
        app.path().resource_dir()
    }
}
#[cfg(not(feature = "portable"))]
pub async fn ready() -> Result<()> {
    Ok(())
}

#[cfg(feature = "portable")]
mod portable {
    use super::*;
    use dsh_tunnel_core::Error;
    use std::{fs, path::Path, sync::OnceLock};
    use tokio::sync::watch;
    static ARCHIVE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/runtime.tar.zst"));
    static READY: OnceLock<watch::Receiver<Option<Result<()>>>> = OnceLock::new();
    fn valid(dir: &Path) -> bool {
        [
            ".complete",
            "plugin-tools/pnpm.cmd",
            "dsh-runner/dsh.cmd",
            "pnpm/bin/pnpm.cjs",
        ]
        .iter()
        .all(|file| dir.join(file).is_file())
    }
    fn install(dir: &Path) -> std::io::Result<()> {
        if valid(dir) {
            return Ok(());
        }
        let parent = dir.parent().unwrap();
        fs::create_dir_all(parent)?;
        let tmp = tempfile::Builder::new()
            .prefix(".runtime-")
            .tempdir_in(parent)?;
        tar::Archive::new(zstd::Decoder::new(ARCHIVE)?).unpack(tmp.path())?;
        fs::write(tmp.path().join(".complete"), env!("RUNTIME_ID"))?;
        if !valid(tmp.path()) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        if dir.exists() && !valid(dir) {
            let previous = tempfile::tempdir_in(parent)?;
            fs::rename(dir, previous.path().join("incomplete"))?;
        }
        match fs::rename(tmp.path(), dir) {
            Err(_) if valid(dir) => Ok(()),
            other => other,
        }
    }
    pub fn resolve(_: &AppHandle) -> std::io::Result<PathBuf> {
        let base = std::env::var_os("DSH_TUNNEL_DATA_DIR")
            .map(PathBuf::from)
            .or_else(dirs::data_local_dir)
            .ok_or(std::io::ErrorKind::NotFound)?;
        let path = base.join("DSH Tunnel/runtime").join(concat!(
            env!("CARGO_PKG_VERSION"),
            "-",
            env!("RUNTIME_ID")
        ));
        let dest = path.clone();
        let (tx, rx) = watch::channel(None);
        let _ = READY.set(rx);
        tauri::async_runtime::spawn_blocking(move || {
            let _ = tx.send(Some(install(&dest).map_err(|_| Error::Start)));
        });
        Ok(path)
    }
    pub async fn ready() -> Result<()> {
        let mut rx = READY.get().ok_or(Error::Start)?.clone();
        let result = *rx
            .wait_for(Option::is_some)
            .await
            .map_err(|_| Error::Start)?;
        result.unwrap_or(Err(Error::Start))
    }
    #[test]
    fn runtime_installed_once_and_repaired() {
        let temp = tempfile::tempdir().unwrap();
        let dst = temp.path().join("test");
        install(&dst).unwrap();
        assert!(valid(&dst));
        let marker = dst.join("keep");
        fs::write(&marker, "test").unwrap();
        install(&dst).unwrap();
        assert!(marker.exists());
        fs::remove_file(dst.join(".complete")).unwrap();
        install(&dst).unwrap();
        assert!(valid(&dst));
    }
}
#[cfg(feature = "portable")]
pub use portable::{ready, resolve};
