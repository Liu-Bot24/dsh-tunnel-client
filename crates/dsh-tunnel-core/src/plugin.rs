use crate::{Error, Result, launch::Runtime, process, store};
use flate2::read::GzDecoder;
use semver::Version;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

pub const NAME: &str = env!("PLUGIN_NAME");
pub const VERSION: &str = env!("PLUGIN_VERSION");
pub const PACKAGE: &[u8] = include_bytes!(env!("PLUGIN_ARCHIVE"));
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub state: &'static str,
    pub installed_version: Option<String>,
    pub bundle_enabled: bool,
    pub bundled_version: &'static str,
    pub package_available: bool,
    pub can_install: bool,
    pub can_uninstall: bool,
    pub blocked_by_running_dsh: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Inspect,
    Install,
    Uninstall,
}
fn compare(version: &str) -> Ordering {
    Version::parse(version.trim().trim_start_matches('v'))
        .unwrap_or(Version::new(0, 0, 0))
        .cmp_precedence(&Version::parse(VERSION).unwrap())
}
pub fn failure(diagnostic: &str) -> Error {
    let text = diagnostic.to_ascii_lowercase();
    if text.contains("unable to open database file") || text.contains("err_sqlite_error") {
        Error::Database
    } else if ["eacces", "eperm", "permission denied", "access is denied"]
        .iter()
        .any(|p| text.contains(p))
    {
        Error::Permission
    } else {
        Error::Install
    }
}
fn installed(dir: &Path) -> Option<String> {
    let m: Value = serde_json::from_slice(&fs::read(dir.join("package.json")).ok()?).ok()?;
    if m["name"] != NAME {
        return None;
    }
    Some(m["version"].as_str()?.to_string())
}
pub(crate) fn relative(path: &[u8]) -> Result<PathBuf> {
    let s = std::str::from_utf8(path).map_err(|_| Error::Archive)?;
    let s = s
        .strip_prefix("package/")
        .ok_or(Error::Archive)?
        .trim_end_matches('/');
    if s.contains(['\\', ':', '\0'])
        || s.split('/')
            .any(|part| matches!(part, "" | "." | "..") || part.ends_with([' ', '.']))
    {
        return Err(Error::Archive);
    }
    Ok(PathBuf::from(s))
}
fn extract(bytes: &[u8], dst: &Path) -> Result<()> {
    let mut archive = tar::Archive::new(GzDecoder::new(bytes));
    let mut remaining = 16 * 1024 * 1024u64;
    for item in archive.entries().map_err(|_| Error::Archive)? {
        let mut entry = item.map_err(|_| Error::Archive)?;
        let path = dst.join(relative(&entry.path_bytes())?);
        remaining = remaining.checked_sub(entry.size()).ok_or(Error::Archive)?;
        match entry.header().entry_type() {
            tar::EntryType::Directory => store::mkdir(&path)?,
            tar::EntryType::Regular => {
                store::mkdir(path.parent().ok_or(Error::Archive)?)?;
                let mut f = fs::File::create_new(path)?;
                if io::copy(&mut entry, &mut f)? != entry.size() {
                    return Err(Error::Archive);
                }
            }
            _ => return Err(Error::Archive),
        }
    }
    if installed(dst).as_deref() != Some(VERSION) {
        return Err(Error::InvalidInstall);
    }
    Ok(())
}
pub struct Plugin<'a> {
    runtime: &'a Runtime,
    profile: PathBuf,
    archive: &'a [u8],
}
impl<'a> Plugin<'a> {
    pub fn new(runtime: &'a Runtime) -> Self {
        Self {
            runtime,
            profile: runtime.layout.dsh_home.join("profiles/web"),
            archive: PACKAGE,
        }
    }
    fn target(&self) -> PathBuf {
        self.profile.join("node_modules").join(NAME)
    }
    fn manifest(&self) -> Result<Option<Value>> {
        match fs::read(self.profile.join("package.json")) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
                .ok()
                .filter(Value::is_object)
                .map(Some)
                .ok_or(Error::Manifest),
            _ => Err(Error::Manifest),
        }
    }
    pub fn package(&self) -> Result<PathBuf> {
        let dir = self.runtime.layout.home.join(".dsh-tunnel");
        store::private_dir(&dir).map_err(|_| Error::Package)?;
        let dir = dir.join("packages");
        store::private_dir(&dir).map_err(|_| Error::Package)?;
        let hash = Sha256::digest(self.archive)[..6]
            .iter()
            .fold(String::new(), |mut s, b| {
                use std::fmt::Write;
                write!(s, "{b:02x}").unwrap();
                s
            });
        let p = dir.join(format!("{NAME}-{VERSION}-{}.tgz", &hash[..12]));
        if !p
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == self.archive.len() as u64)
            || fs::read(&p).as_deref().ok() != Some(self.archive)
        {
            store::atomic(&p, self.archive).map_err(|_| Error::Package)?;
        }
        Ok(p)
    }
    pub fn inspect(&self, busy: bool) -> Result<Status> {
        let manifest = self.manifest()?.unwrap_or(Value::Null);
        let version = installed(&self.target());
        let enabled = manifest["dsh"]["profile"]["bundles"]
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s == NAME));
        let available = self.package().is_ok();
        let stale = manifest["dependencies"][NAME]
            .as_str()
            .and_then(|s| s.strip_prefix("file:"))
            .is_some_and(|s| matches!(self.profile.join(s).try_exists(), Ok(false)));
        let state = match (version.as_deref(), enabled) {
            (Some(v), true) => match compare(v) {
                Ordering::Greater => "newer",
                Ordering::Less => "outdated",
                Ordering::Equal if stale => "broken",
                _ => "installed",
            },
            (Some(_), false) => "inactive",
            (None, true) => "broken",
            _ => "missing",
        };
        Ok(Status {
            state,
            package_available: available,
            can_install: available && !busy && !matches!(state, "installed" | "newer"),
            can_uninstall: !busy && (version.is_some() || enabled),
            installed_version: version,
            bundle_enabled: enabled,
            bundled_version: VERSION,
            blocked_by_running_dsh: busy,
        })
    }
    async fn init(&self) -> Result<Value> {
        if let Some(m) = self.manifest()? {
            return Ok(m);
        }
        let out = process::run(
            self.runtime
                .command()
                .args(["--profile", "web", "--dump-config"]),
            None,
            Duration::from_secs(120),
            65536,
        )
        .await
        .map_err(|e| {
            if e.kind() == ErrorKind::TimedOut {
                Error::InstallTimeout
            } else {
                Error::Init
            }
        })?;
        if !out.status.success() {
            return Err(
                match failure(&String::from_utf8_lossy(&[out.stdout, out.stderr].concat())) {
                    Error::Install => Error::Init,
                    e => e,
                },
            );
        }
        self.manifest()?.ok_or(Error::Init)
    }
    pub async fn apply(&self, action: Action, busy: bool) -> Result<Status> {
        if action == Action::Inspect {
            return self.inspect(busy);
        }
        let add = action == Action::Install;
        if busy {
            return Err(if add {
                Error::InstallBusy
            } else {
                Error::UninstallBusy
            });
        }
        let before = self.inspect(false)?;
        if add && matches!(before.state, "installed" | "newer") {
            return Ok(before);
        }
        let mut manifest = if add {
            Some(self.init().await?)
        } else {
            self.manifest()?
        };
        let replace = before
            .installed_version
            .as_deref()
            .is_none_or(|v| compare(v) == Ordering::Less);
        if let Some(m) = manifest.as_mut() {
            if add {
                if before
                    .installed_version
                    .as_deref()
                    .is_none_or(|v| compare(v) != Ordering::Greater)
                {
                    if !m["dependencies"].is_object() {
                        m["dependencies"] = json!({})
                    }
                    m["dependencies"][NAME] = json!(format!("file:{}", self.package()?.display()));
                }
                if !m["dsh"].is_object() {
                    m["dsh"] = json!({})
                }
                if !m["dsh"]["profile"].is_object() {
                    m["dsh"]["profile"] = json!({})
                }
                if !m["dsh"]["profile"]["bundles"].is_array() {
                    m["dsh"]["profile"]["bundles"] = json!([])
                }
            } else if let Some(d) = m["dependencies"].as_object_mut() {
                d.shift_remove(NAME);
            }
            if let Some(b) = m
                .pointer_mut("/dsh/profile/bundles")
                .and_then(Value::as_array_mut)
            {
                if !add {
                    b.retain(|n| n != NAME)
                } else if !b.iter().any(|n| n == NAME) {
                    b.push(json!(NAME))
                }
            }
        }
        self.commit(manifest.as_ref(), add, replace)?;
        let after = self.inspect(false)?;
        if add && !matches!(after.state, "installed" | "newer") {
            return Err(Error::InvalidInstall);
        }
        if !add && after.state != "missing" {
            return Err(Error::InvalidRemoval);
        }
        Ok(after)
    }
    fn commit(&self, manifest: Option<&Value>, add: bool, replace: bool) -> Result<()> {
        let target = self.target();
        let modules = target.parent().unwrap();
        let staging = if add && replace {
            store::mkdir(modules)?;
            let dir = tempfile::Builder::new()
                .prefix(&format!(".{NAME}-staging-"))
                .tempdir_in(modules)?;
            extract(self.archive, dir.path())?;
            Some(dir)
        } else {
            None
        };
        let backup = modules.join(format!("{NAME}.backup-{}", Uuid::new_v4()));
        let move_old = (!add || replace) && target.symlink_metadata().is_ok();
        if move_old {
            fs::rename(&target, &backup).map_err(|_| {
                if add {
                    Error::Install
                } else {
                    Error::Uninstall
                }
            })?;
        }
        let mut swapped = false;
        let saved = (|| -> Result<()> {
            if let Some(dir) = &staging {
                fs::rename(dir.path(), &target)?;
                swapped = true;
            }
            if let Some(m) = manifest {
                store::json(&self.profile.join("package.json"), m)
                    .map_err(|_| Error::Permission)?;
            }
            Ok(())
        })();
        if let Err(e) = saved {
            if swapped {
                fs::rename(&target, staging.unwrap().path())?
            }
            if move_old {
                fs::rename(&backup, &target)?
            }
            return Err(e);
        }
        if move_old {
            if backup.symlink_metadata()?.is_dir() {
                fs::remove_dir_all(backup)?
            } else {
                fs::remove_file(backup)?
            }
        }
        Ok(())
    }
}
#[test]
fn rejects_traversal() {
    for s in [
        "package/../x",
        "/package/a",
        "other/x",
        "package/./x",
        "package/..\\x",
        "package/C:/x",
        "package//etc",
        "package/dir/../x",
        "package/.. /x",
        "package/./",
        "package/x:alt",
    ] {
        assert_eq!(relative(s.as_bytes()), Err(Error::Archive))
    }
    assert_eq!(
        relative(b"package/src/ok.js").unwrap(),
        PathBuf::from("src/ok.js")
    )
}
#[test]
fn invalid_package_keeps_previous() {
    let root = tempfile::tempdir().unwrap();
    let p = root.path().to_path_buf();
    let runtime = Runtime::new(
        crate::launch::Layout {
            resources: p.clone(),
            home: p.clone(),
            dsh_home: p,
            isolated: true,
        },
        "dsh",
    )
    .unwrap();
    let mut plugin = Plugin::new(&runtime);
    plugin.archive = b"invalid";
    store::mkdir(&plugin.target()).unwrap();
    fs::write(plugin.target().join("original"), b"1").unwrap();
    assert!(plugin.commit(None, true, true).is_err());
    assert!(plugin.target().join("original").exists());
}
