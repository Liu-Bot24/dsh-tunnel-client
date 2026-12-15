use crate::{Error, Result, endpoint::Endpoint, process, web_auth::Link};
use std::{path::PathBuf, time::Duration};
use tokio::{process::Command, time::Instant};

#[derive(Clone)]
pub struct Ssh {
    pub executable: PathBuf,
    pub identity: PathBuf,
    pub known_hosts: PathBuf,
    pub isolated: bool,
}
impl Ssh {
    pub fn command(&self, e: &Endpoint, mode: Mode) -> Result<Command> {
        let host = e.ssh_host.as_ref().ok_or(Error::Internal)?;
        let mut c = Command::new(&self.executable);
        if self.isolated {
            c.args([
                "-F",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
                "-o",
                "IdentitiesOnly=yes",
                "-o",
                "IdentityFile=none",
                "-o",
                "UpdateHostKeys=no",
            ]);
        }
        if mode == Mode::Config {
            c.arg("-G");
        } else {
            if mode == Mode::Tunnel {
                c.arg("-N");
            }
            c.args([
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "StrictHostKeyChecking=yes",
            ]);
            if mode == Mode::Tunnel {
                c.args(["-o", "ExitOnForwardFailure=yes"]);
            }
            c.args(["-o", "ConnectTimeout=10"]);
            if mode == Mode::Tunnel {
                c.args([
                    "-o",
                    "ServerAliveInterval=30",
                    "-o",
                    "ServerAliveCountMax=3",
                    "-L",
                    &format!("127.0.0.1:{}:127.0.0.1:{}", e.port(), e.remote_port),
                ]);
            }
            if self.identity.is_file() {
                c.arg("-i").arg(&self.identity);
            }
            if mode == Mode::Reader || self.isolated {
                let path = self.known_hosts.to_string_lossy();
                let path = if path.contains(' ') {
                    format!("\"{path}\"")
                } else {
                    path.into_owned()
                };
                c.arg("-o").arg(format!("UserKnownHostsFile={path}"));
            }
        }
        if let Some(p) = e.ssh_port {
            c.arg("-p").arg(p.to_string());
        }
        c.arg(match &e.ssh_user {
            None => host.clone(),
            Some(u) => format!("{u}@{host}"),
        });
        Ok(c)
    }
    pub async fn read(&self, e: &Endpoint) -> Result<Option<Link>> {
        self.read_with_timeout(e, Duration::from_secs(10)).await
    }
    pub async fn read_with_timeout(&self, e: &Endpoint, limit: Duration) -> Result<Option<Link>> {
        let deadline = Instant::now() + limit;
        let script =
            include_str!("handoff-reader.js").replace("__PORT__", &e.remote_port.to_string());
        for runtime in ["node", "/opt/homebrew/bin/node", "/usr/local/bin/node"] {
            let mut c = self.command(e, Mode::Reader)?;
            c.args([runtime, "-"]);
            let out = process::run(
                &mut c,
                Some(script.as_bytes()),
                deadline.saturating_duration_since(Instant::now()),
                4096,
            )
            .await
            .map_err(|_| Error::NoLink)?;
            if out.status.code() == Some(127) && out.stdout.is_empty() {
                continue;
            }
            if !out.status.success() {
                return Err(Error::NoLink);
            }
            if out.stdout.iter().all(u8::is_ascii_whitespace) {
                return Ok(None);
            }
            let record = serde_json::from_slice(&out.stdout).map_err(|_| Error::NoLink)?;
            return Ok(Link::record(&record, e.remote_port).map(|l| l.forwarded(e.port())));
        }
        Err(Error::NoLink)
    }
}
#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Mode {
    Config,
    Tunnel,
    Reader,
}
pub fn diagnostic(raw: &[u8], signal: bool) -> Error {
    let s = String::from_utf8_lossy(raw).to_ascii_lowercase();
    for (pattern, e) in [
        ("permission denied", Error::Auth),
        ("could not resolve hostname", Error::Dns),
        ("connection refused", Error::Refused),
        ("host key verification failed", Error::HostKey),
        ("timed out", Error::Unreachable),
        ("no route to host", Error::Unreachable),
    ] {
        if s.contains(pattern) {
            return e;
        }
    }
    if signal { Error::Lost } else { Error::Ended }
}
