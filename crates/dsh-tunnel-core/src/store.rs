use crate::{
    Error, Result,
    endpoint::{Endpoint, unique},
    launch::{DEFAULT, parse},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use time::{OffsetDateTime, macros::format_description};

pub fn mkdir(p: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.recursive(true).create(p)
}
pub fn private_dir(p: &Path) -> io::Result<()> {
    mkdir(p)?;
    if !p.symlink_metadata()?.is_dir() {
        return Err(io::Error::other("invalid directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
pub fn atomic(p: &Path, body: &[u8]) -> io::Result<()> {
    let parent = p.parent().ok_or(io::ErrorKind::InvalidInput)?;
    mkdir(parent)?;
    let mut temp = tempfile::Builder::new()
        .suffix(".tmp")
        .tempfile_in(parent)?;
    temp.write_all(body)?;
    temp.as_file().sync_all()?;
    temp.persist(p)?;
    Ok(())
}
pub fn json(p: &Path, value: &impl Serialize) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|_| Error::Internal)?;
    bytes.push(b'\n');
    atomic(p, &bytes)?;
    Ok(())
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Created,
    Loaded,
    Migrated,
    Recovered,
    ReadOnly,
}
pub struct Store(pub PathBuf);
impl Store {
    pub fn save(&self, entries: &[Endpoint]) -> Result<()> {
        unique(entries, true)?;
        json(&self.0, &entries)
    }
    fn parse(raw: &[u8]) -> Result<Vec<Endpoint>> {
        let values: Vec<Value> = serde_json::from_slice(raw).map_err(|_| Error::Internal)?;
        let items = values
            .iter()
            .map(Endpoint::parse)
            .collect::<Result<Vec<_>>>()?;
        unique(&items, false)?;
        Ok(items)
    }
    pub fn load(&self) -> (Vec<Endpoint>, Status) {
        self.initialize(|raw| {
            let stamp = OffsetDateTime::now_utc()
                .format(format_description!(
                    "[year]-[month]-[day]T[hour]-[minute]-[second]-[subsecond digits:3]Z"
                ))
                .map_err(io::Error::other)?;
            let path = self.0.with_added_extension(format!("{stamp}.corrupt"));
            let mut file = fs::OpenOptions::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                file.mode(0o600);
            }
            let mut f = file.write(true).create_new(true).open(path)?;
            f.write_all(raw)?;
            f.sync_all()
        })
    }
    pub(crate) fn initialize(
        &self,
        backup: impl FnOnce(&[u8]) -> io::Result<()>,
    ) -> (Vec<Endpoint>, Status) {
        use Status::*;
        let defaults = vec![Endpoint::local()];
        let (items, status) = match fs::read(&self.0) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (defaults, Created),
            Err(_) => return (defaults, ReadOnly),
            Ok(raw) => match Self::parse(&raw) {
                Ok(items) if items.iter().any(Endpoint::is_local) => return (items, Loaded),
                Ok(mut items) => {
                    items.insert(0, Endpoint::local());
                    (items, Migrated)
                }
                Err(_) if backup(&raw).is_ok() => (defaults, Recovered),
                Err(_) => return (defaults, ReadOnly),
            },
        };
        let s = if self.save(&items).is_ok() {
            status
        } else {
            ReadOnly
        };
        (items, s)
    }
}
pub const THEMES: [(&str, u32); 5] = [
    ("whale-song", 0x061923),
    ("nautical-chart", 0xf7f3e4),
    ("phosphor", 0x050806),
    ("bauhaus-signal", 0xf1eedf),
    ("soft-porcelain", 0xfbfafd),
];
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub theme: String,
    pub dsh_launch_command: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: THEMES[0].0.into(),
            dsh_launch_command: DEFAULT.into(),
        }
    }
}
impl Settings {
    pub fn parse(v: &Value) -> Result<Self> {
        let mut s = Self::default();
        if !v.is_object() {
            return Err(Error::Internal);
        }
        if !v["theme"].is_null() {
            s.theme = v["theme"].as_str().ok_or(Error::Internal)?.into()
        }
        if !THEMES.iter().any(|(id, _)| *id == s.theme) {
            return Err(Error::Internal);
        }
        if !v["dshLaunchCommand"].is_null() {
            s.dsh_launch_command = v["dshLaunchCommand"]
                .as_str()
                .ok_or(Error::Empty)?
                .trim()
                .into();
            parse(&s.dsh_launch_command)?;
        }
        Ok(s)
    }
    pub fn load(p: &Path) -> Result<Self> {
        match fs::read(p) {
            Ok(b) => Self::parse(&serde_json::from_slice(&b).map_err(|_| Error::Internal)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(Error::Internal),
        }
    }
}
#[test]
fn failed_backup_does_not_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let s = Store(d.path().join("endpoints.json"));
    fs::write(&s.0, [255, 2]).unwrap();
    assert_eq!(
        s.initialize(|_| Err(io::ErrorKind::PermissionDenied.into()))
            .1,
        Status::ReadOnly
    );
    assert_eq!(fs::read(&s.0).unwrap(), [255, 2]);
}
