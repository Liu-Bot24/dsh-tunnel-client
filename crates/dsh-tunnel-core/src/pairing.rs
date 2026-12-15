use crate::{
    Error, Result,
    endpoint::Endpoint,
    process,
    ssh::{Mode, Ssh},
    store,
};
use base64::prelude::*;
use hmac::{Hmac, KeyInit, Mac};
use russh::{
    client::{self, KeyboardInteractiveAuthResponse as Reply},
    keys::{
        Algorithm, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate, ssh_key::LineEnding,
    },
};
use russh_sftp::{
    client::SftpSession,
    protocol::{FileAttributes, OpenFlags},
};
use serde::Serialize;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    fs,
    io::{ErrorKind, Write},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    endpoint_id: String,
    host: String,
    port: u16,
    target: String,
    key_type: String,
    pub fingerprint: String,
    trusted: bool,
    requires_pairing: bool,
}
pub(crate) struct Target {
    pub(crate) host: String,
    pub(crate) user: String,
    pub(crate) port: u16,
}
impl Target {
    fn parse(s: &str) -> Result<Self> {
        let field = |key: &str| {
            s.lines()
                .find_map(|l| {
                    let mut it = l.split_whitespace();
                    if it.next()? == key { it.next() } else { None }
                })
                .ok_or(Error::Config)
        };
        let host = field("hostname")?.trim_matches(['[', ']']).to_string();
        let port = field("port")?.parse().map_err(|_| Error::Config)?;
        if port == 0 || host.is_empty() {
            return Err(Error::Config);
        }
        Ok(Self {
            host,
            user: field("user")?.into(),
            port,
        })
    }
    fn token(&self) -> String {
        if self.port == 22 {
            self.host.clone()
        } else {
            format!("[{}]:{}", self.host, self.port)
        }
    }
}
fn hashed(s: &str, host: &str) -> Option<bool> {
    let (salt, expected) = s.strip_prefix("|1|")?.split_once('|')?;
    let mut mac = Hmac::<Sha1>::new_from_slice(&BASE64_STANDARD.decode(salt).ok()?).ok()?;
    mac.update(host.as_bytes());
    Some(
        mac.verify_slice(&BASE64_STANDARD.decode(expected).ok()?)
            .is_ok(),
    )
}
pub(crate) struct Key {
    pub(crate) raw: Vec<u8>,
    pub(crate) kind: String,
}
impl Key {
    pub(crate) fn fingerprint(&self) -> String {
        format!(
            "SHA256:{}",
            BASE64_STANDARD_NO_PAD.encode(Sha256::digest(&self.raw))
        )
    }
    pub(crate) fn trusted(&self, contents: &str, host: &str) -> bool {
        let encoded = BASE64_STANDARD.encode(&self.raw);
        contents.lines().any(|line| {
            let mut fields = line.split_whitespace();
            let Some(hosts) = fields.next() else {
                return false;
            };
            !hosts.starts_with(['#', '@'])
                && fields.next() == Some(self.kind.as_str())
                && fields.next() == Some(encoded.as_str())
                && hosts
                    .split(',')
                    .any(|s| s == host || hashed(s, host) == Some(true))
        })
    }
    fn trust(&self, path: &Path, host: &str) -> Result<()> {
        store::mkdir(path.parent().ok_or(Error::Trust)?)?;
        let contents = read_hosts(path)?;
        if !self.trusted(&contents, host) {
            let mut opts = fs::OpenOptions::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts
                .create(true)
                .append(true)
                .open(path)
                .map_err(|_| Error::Trust)?;
            let prefix = if !contents.is_empty() && !contents.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            writeln!(
                f,
                "{prefix}{host} {} {}",
                self.kind,
                BASE64_STANDARD.encode(&self.raw)
            )
            .map_err(|_| Error::Trust)?;
        }
        Ok(())
    }
}
fn read_hosts(p: &Path) -> Result<String> {
    match fs::read(p) {
        Ok(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        _ => Err(Error::Trust),
    }
}
enum Verifier {
    Scan(Arc<Mutex<Option<Key>>>),
    Pinned(Vec<u8>),
}
impl client::Handler for Verifier {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        k: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, russh::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = k else {
            return Ok(false);
        };
        let Ok(raw) = key.to_bytes() else {
            return Ok(false);
        };
        match self {
            Self::Scan(slot) => {
                *slot.lock().unwrap() = Some(Key {
                    raw,
                    kind: key.algorithm().to_string(),
                });
                Ok(false)
            }
            Self::Pinned(expected) => Ok(bool::from(raw.ct_eq(expected))),
        }
    }
}
type Session = client::Handle<Verifier>;
async fn connect(t: &Target, v: Verifier) -> Result<Session> {
    let mut config = client::Config::default();
    config.preferred.key = Cow::Owned(
        [
            "ssh-ed25519",
            "ecdsa-sha2-nistp256",
            "ecdsa-sha2-nistp384",
            "ecdsa-sha2-nistp521",
            "rsa-sha2-512",
            "rsa-sha2-256",
            "ssh-rsa",
        ]
        .iter()
        .filter_map(|s| s.parse().ok())
        .collect(),
    );
    client::connect(Arc::new(config), (t.host.as_str(), t.port), v)
        .await
        .map_err(|e| match e {
            russh::Error::IO(ref err) if err.kind() == ErrorKind::ConnectionRefused => {
                Error::Refused
            }
            russh::Error::IO(_) => Error::Unreachable,
            _ => Error::Pair,
        })
}
pub(crate) async fn scan(t: &Target) -> Result<Key> {
    let slot = Arc::new(Mutex::new(None));
    let result = timeout(
        Duration::from_secs(10),
        connect(t, Verifier::Scan(slot.clone())),
    )
    .await;
    // The deliberate handshake rejection (or a late reset) is expected after capture.
    if let Some(k) = slot.lock().unwrap().take() {
        return Ok(k);
    }
    Err(match result {
        Ok(Err(Error::Refused)) => Error::Refused,
        Err(_) | Ok(Err(Error::Unreachable)) => Error::Unreachable,
        _ => Error::Scan,
    })
}
fn identity(path: &Path) -> Result<PrivateKey> {
    store::private_dir(path.parent().ok_or(Error::Identity)?)?;
    let public = path.with_extension("pub");
    let key = if path.try_exists()? {
        PrivateKey::read_openssh_file(path).map_err(|_| Error::Identity)?
    } else {
        if public.try_exists()? {
            return Err(Error::Identity);
        }
        let mut k = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
            .map_err(|_| Error::Identity)?;
        k.set_comment("dsh-tunnel-client");
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        tmp.write_all(
            k.to_openssh(LineEnding::LF)
                .map_err(|_| Error::Identity)?
                .as_bytes(),
        )?;
        tmp.persist_noclobber(path).map_err(|_| Error::Identity)?;
        k
    };
    if !public.try_exists()? {
        let line = key.public_key().to_openssh().map_err(|_| Error::Identity)?;
        store::atomic(&public, format!("{line}\n").as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(public, fs::Permissions::from_mode(0o644))?
        }
    }
    Ok(key)
}
async fn authenticate(s: &mut Session, user: &str, password: &str) -> Result<()> {
    if s.authenticate_password(user, password)
        .await
        .map_err(|_| Error::Login)?
        .success()
    {
        return Ok(());
    }
    let mut result = s
        .authenticate_keyboard_interactive_start(user, None)
        .await
        .map_err(|_| Error::Login)?;
    for _ in 0..8 {
        match result {
            Reply::Success => return Ok(()),
            Reply::Failure { .. } => break,
            Reply::InfoRequest { prompts, .. } if prompts.len() <= 16 => {
                result = s
                    .authenticate_keyboard_interactive_respond(vec![
                        password.to_string();
                        prompts.len()
                    ])
                    .await
                    .map_err(|_| Error::Login)?
            }
            _ => break,
        }
    }
    Err(Error::Login)
}
async fn authorize(
    s: &Session,
    line: &str,
) -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let channel = s.channel_open_session().await?;
    channel.request_subsystem(true, "sftp").await?;
    let sftp = SftpSession::new(channel.into_stream()).await?;
    let home = sftp.canonicalize(".").await?;
    let dir = format!("{}/.ssh", home.to_string().trim_end_matches(['/', '\\']));
    let file = format!("{dir}/authorized_keys");
    let attrs = |mode| FileAttributes {
        permissions: Some(mode),
        ..FileAttributes::empty()
    };
    if !sftp.try_exists(dir.as_str()).await? {
        sftp.create_dir(dir.as_str()).await?
    }
    let _ = sftp.set_metadata(dir.as_str(), attrs(0o700)).await;
    let mut bytes = Vec::new();
    if sftp.try_exists(file.as_str()).await? {
        let mut input = sftp.open(file.as_str()).await?;
        (&mut input).take(1048577).read_to_end(&mut bytes).await?;
        input.close().await?;
        if bytes.len() > 1048576 {
            return Err("oversize".into());
        }
    }
    if !String::from_utf8_lossy(&bytes)
        .lines()
        .any(|l| l.trim() == line.trim())
    {
        let mut f = sftp
            .open_with_flags_and_attributes(
                file.as_str(),
                OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::APPEND,
                attrs(0o600),
            )
            .await?;
        let prefix = if !bytes.is_empty() && !bytes.ends_with(b"\n") {
            "\n"
        } else {
            ""
        };
        f.write_all(format!("{prefix}{}\n", line.trim()).as_bytes())
            .await?;
        f.flush().await?;
        f.close().await?;
    }
    let _ = sftp.set_metadata(file.as_str(), attrs(0o600)).await;
    sftp.close().await?;
    Ok(())
}
impl Ssh {
    async fn target(&self, e: &Endpoint) -> Result<Target> {
        let out = process::run(
            &mut self.command(e, Mode::Config)?,
            None,
            Duration::from_secs(10),
            262144,
        )
        .await
        .map_err(|e| match e.kind() {
            ErrorKind::TimedOut => Error::ConfigTimeout,
            ErrorKind::NotFound => Error::OpenSsh,
            _ => Error::ReadConfig,
        })?;
        if !out.status.success() {
            return Err(Error::ReadConfig);
        }
        Target::parse(&String::from_utf8_lossy(&out.stdout))
    }
    pub async fn inspect(&self, e: &Endpoint) -> Result<Inspection> {
        let t = self.target(e).await?;
        let k = scan(&t).await?;
        let trusted = k.trusted(&read_hosts(&self.known_hosts)?, &t.token());
        Ok(Inspection {
            endpoint_id: e.id.clone(),
            target: format!("{}@{}:{}", t.user, t.host, t.port),
            host: t.host,
            port: t.port,
            fingerprint: k.fingerprint(),
            key_type: k.kind,
            trusted,
            requires_pairing: !trusted,
        })
    }
    pub async fn pair(&self, e: &Endpoint, password: &str, approved: &str) -> Result<()> {
        if password.is_empty() {
            return Err(Error::Password);
        }
        if password.encode_utf16().count() > 1024 {
            return Err(Error::LongPassword);
        }
        if approved.is_empty() {
            return Err(Error::Confirm);
        }
        let t = self.target(e).await?;
        self.pair_target(&t, password, approved).await
    }
    async fn pair_target(&self, t: &Target, password: &str, approved: &str) -> Result<()> {
        let key = scan(t).await?;
        if key.fingerprint() != approved {
            return Err(Error::Changed);
        }
        let id = identity(&self.identity).map_err(|_| Error::Identity)?;
        let public = id.public_key().to_openssh().map_err(|_| Error::Identity)?;
        timeout(Duration::from_secs(20), async {
            let mut s = connect(t, Verifier::Pinned(key.raw.clone())).await?;
            authenticate(&mut s, &t.user, password).await?;
            authorize(&s, &public).await.map_err(|_| Error::Pair)
        })
        .await
        .map_err(|_| Error::Pair)??;
        timeout(Duration::from_secs(12), async {
            let mut verify = connect(t, Verifier::Pinned(key.raw.clone()))
                .await
                .map_err(|_| Error::Verify)?;
            if !verify
                .authenticate_publickey(
                    t.user.clone(),
                    PrivateKeyWithHashAlg::new(Arc::new(id), None),
                )
                .await
                .map_err(|_| Error::Verify)?
                .success()
            {
                return Err(Error::Verify);
            }
            key.trust(&self.known_hosts, &t.token())
        })
        .await
        .map_err(|_| Error::Verify)?
    }
}

#[cfg(test)]
mod tests;
