use crate::{
    Error, Result,
    store::{atomic, private_dir},
};
use serde_json::{Value, json};
use std::{fs, io::ErrorKind, path::PathBuf};
use url::Url;

pub const AUTH: &str = "dsh web authentication required; reopen the URL printed by dsh web.";
#[derive(Clone)]
pub struct Link(pub(crate) Url);
impl Link {
    pub fn value(&self) -> &str {
        self.0.as_str()
    }
    pub fn parse(input: &str, port: u16) -> Option<Self> {
        let u = Url::parse(input).ok()?;
        if u.scheme() != "http"
            || u.username() != ""
            || u.password().is_some()
            || !matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
            || u.path() != "/"
            || u.fragment().is_some_and(|v| !v.is_empty())
            || u.port_or_known_default() != Some(port)
        {
            return None;
        }
        let valid = {
            let mut values = u.query_pairs().filter(|(k, _)| k == "token");
            let t = values.next()?.1;
            (20..=256).contains(&t.len())
                && t.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                && values.next().is_none()
        };
        valid.then_some(Self(u))
    }
    pub fn from_line(s: &str, port: u16) -> Option<Self> {
        let rest = s.trim().strip_prefix("dsh web:")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        Self::parse(rest.split_whitespace().next()?, port)
    }
    pub fn forwarded(mut self, local: u16) -> Self {
        self.0.set_host(Some("127.0.0.1")).unwrap();
        self.0.set_port(Some(local)).unwrap();
        self.0.set_fragment(None);
        self
    }
    pub fn record(v: &Value, port: u16) -> Option<Self> {
        if v["version"] != 1 || v["port"] != port {
            return None;
        }
        Self::parse(v["url"].as_str()?, port)
    }
}
#[derive(Clone)]
pub struct Handoff {
    pub dir: PathBuf,
    pub owner: String,
}
impl Handoff {
    pub fn path(&self, p: u16) -> PathBuf {
        self.dir.join(format!("web-auth-{p}.json"))
    }
    fn body(&self, p: u16) -> Option<Value> {
        let file = self.path(p);
        if !self.dir.symlink_metadata().ok()?.is_dir() {
            return None;
        }
        let m = file.symlink_metadata().ok()?;
        if !m.is_file() || m.len() > 8192 {
            return None;
        }
        serde_json::from_slice(&fs::read(file).ok()?).ok()
    }
    pub fn read(&self, p: u16) -> Option<Link> {
        Link::record(&self.body(p)?, p)
    }
    pub fn publish(&self, p: u16, link: &Link, pid: Option<u32>) -> Result<()> {
        let url = Link::parse(link.value(), p).ok_or(Error::Internal)?;
        private_dir(&self.dir)?;
        let body = json!({"version":1,"ownerId":self.owner,"port":p,"pid":pid,"url":url.value()});
        atomic(&self.path(p), format!("{body}\n").as_bytes())?;
        Ok(())
    }
    pub fn clear(&self, p: u16) -> Result<()> {
        match self.dir.symlink_metadata() {
            Ok(m) if m.is_dir() => (),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            _ => return Err(Error::Internal),
        }
        match fs::remove_file(self.path(p)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(Error::Internal),
            _ => Ok(()),
        }
    }
    pub fn remove(&self, p: u16) -> Result<()> {
        if self.body(p).is_some_and(|v| v["ownerId"] == self.owner) {
            self.clear(p)?
        }
        Ok(())
    }
}
