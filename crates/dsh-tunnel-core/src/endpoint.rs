use crate::{Error, Result};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;
pub const LOCAL: &str = "local-dsh";
pub const PREVIEW: &str = "dsh_tunnel_preview=web";
#[derive(Serialize, Clone, Debug, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub mode: &'static str,
    pub ssh_host: Option<String>,
    pub ssh_user: Option<String>,
    pub ssh_port: Option<u16>,
    pub remote_port: u16,
    pub local_port: Option<u16>,
}
fn absent(v: &Value) -> bool {
    v.is_null() || v == ""
}
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::String(s) => {
            let s = s.trim();
            for (prefix, radix) in [("0x", 16), ("0b", 2), ("0o", 8)] {
                if s.to_ascii_lowercase().starts_with(prefix) {
                    return u16::from_str_radix(&s[2..], radix).ok().map(f64::from);
                }
            }
            s.parse().ok()
        }
        Value::Bool(true) => Some(1.),
        Value::Array(a) if a.len() == 1 && !a[0].is_boolean() => number(&a[0]),
        _ => v.as_f64(),
    }
}
fn port(v: &Value, default: Option<u16>, err: Error) -> Result<Option<u16>> {
    if absent(v) {
        return Ok(default);
    }
    number(v)
        .filter(|n| (1.0..=65535.).contains(n) && n.fract() == 0.)
        .map(|n| Some(n as u16))
        .ok_or(err)
}
fn text(v: &Value, limit: usize, empty: Error, long: Error) -> Result<String> {
    let s = v.as_str().ok_or(empty)?.trim();
    if s.is_empty() {
        return Err(empty);
    }
    if s.encode_utf16().count() > limit {
        return Err(long);
    }
    Ok(s.into())
}
fn valid(s: &str, extra: &str) -> bool {
    !s.starts_with('-')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || extra.as_bytes().contains(&c))
}
impl Endpoint {
    pub fn local() -> Self {
        Self::parse(&json!({"mode":"local","name":"本机 DSH"})).unwrap()
    }
    pub fn is_local(&self) -> bool {
        self.mode == "local"
    }
    pub fn parse(v: &Value) -> Result<Self> {
        if !v.is_object() {
            return Err(Error::Internal);
        }
        let mode = match &v["mode"] {
            Value::Null => "ssh",
            s if s == "local" => "local",
            s if s == "ssh" => "ssh",
            _ => return Err(Error::Internal),
        };
        let name = text(&v["name"], 80, Error::Name, Error::LongName)?;
        let mut e = Self {
            id: String::new(),
            mode,
            name,
            ssh_host: None,
            ssh_user: None,
            ssh_port: None,
            remote_port: 3080,
            local_port: None,
        };
        if !e.is_local() {
            let host = text(&v["sshHost"], 255, Error::Host, Error::LongHost)?;
            if !valid(&host, "_.:[]-") {
                return Err(Error::BadHost);
            }
            e.ssh_host = Some(host);
            if !v["sshUser"].is_null()
                && !v["sshUser"].as_str().is_some_and(|s| s.trim().is_empty())
            {
                let user = text(&v["sshUser"], 80, Error::BadUser, Error::LongUser)?;
                if !valid(&user, "._-") {
                    return Err(Error::BadUser);
                }
                e.ssh_user = Some(user);
            }
            e.ssh_port = port(&v["sshPort"], None, Error::SshPort)?;
            e.local_port = port(&v["localPort"], Some(13080), Error::LocalPort)?;
        }
        e.id = if absent(&v["id"]) {
            if e.is_local() {
                LOCAL.into()
            } else {
                uuid::Uuid::new_v4().to_string()
            }
        } else {
            text(&v["id"], 128, Error::Internal, Error::Internal)?
        };
        if !valid(&e.id, "_-") || e.id.starts_with('_') || e.is_local() != (e.id == LOCAL) {
            return Err(Error::Internal);
        }
        e.remote_port = port(&v["remotePort"], Some(3080), Error::RemotePort)?.unwrap();
        Ok(e)
    }
    pub fn same_connection(&self, other: &Self) -> bool {
        self.ssh_host == other.ssh_host
            && self.ssh_user == other.ssh_user
            && self.ssh_port == other.ssh_port
            && self.remote_port == other.remote_port
            && self.local_port == other.local_port
    }
    pub fn port(&self) -> u16 {
        self.local_port.unwrap_or(self.remote_port)
    }
    pub fn url(&self) -> String {
        let base = format!("http://127.0.0.1:{}/", self.port());
        if self.is_local() {
            base
        } else {
            format!("{base}?{PREVIEW}")
        }
    }
}
pub fn unique(items: &[Endpoint], require_local: bool) -> Result<()> {
    let mut ids = HashSet::new();
    let mut ports = HashSet::new();
    for e in items {
        if !ids.insert(e.id.as_str()) {
            return Err(Error::Duplicate);
        }
        if let Some(p) = e.local_port
            && !ports.insert(p)
        {
            return Err(Error::Assigned(p));
        }
    }
    if require_local && !ids.contains(LOCAL) {
        return Err(Error::NoLocal);
    }
    Ok(())
}
