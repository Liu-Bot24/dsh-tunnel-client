use super::{Error, Key, Ssh, Target, hashed, identity, scan};
use base64::prelude::*;
use hmac::{Hmac, KeyInit, Mac};
use russh::{
    Channel, ChannelId,
    keys::{Algorithm, PrivateKey},
    server::{self, Auth, ChannelOpenHandle, Msg, Session, VerifiedPublicKey},
};
use russh_sftp::protocol::{
    Attrs, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
    StatusCode,
};
use std::{
    borrow::Cow,
    fs,
    sync::{Arc, Mutex},
    time::Duration,
};
type Buffer = Arc<Mutex<Vec<u8>>>;
struct TestServer {
    keyboard: bool,
    reject: bool,
    keys: Buffer,
    channel: Option<Channel<Msg>>,
}
impl server::Handler for TestServer {
    type Error = russh::Error;
    async fn auth_password(&mut self, _: &str, _: &str) -> Result<Auth, Self::Error> {
        Ok(if self.keyboard {
            Auth::reject()
        } else {
            Auth::Accept
        })
    }
    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        if let Some(mut r) = response {
            return Ok(if r.next().is_some_and(|b| !b.is_empty()) {
                Auth::Accept
            } else {
                Auth::reject()
            });
        }
        Ok(Auth::Partial {
            name: "".into(),
            instructions: "".into(),
            prompts: Cow::Owned(vec![("Password".into(), false)]),
        })
    }
    async fn auth_publickey(
        &mut self,
        _: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        let line = key.public_key.to_openssh().unwrap();
        let encoded = line.split_whitespace().nth(1).unwrap();
        Ok(
            if !self.reject && String::from_utf8_lossy(&self.keys.lock().unwrap()).contains(encoded)
            {
                Auth::Accept
            } else {
                Auth::reject()
            },
        )
    }
    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channel = Some(channel);
        reply.accept().await;
        Ok(())
    }
    async fn subsystem_request(
        &mut self,
        id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        assert_eq!(name, "sftp");
        session.channel_success(id)?;
        let stream = self.channel.take().unwrap().into_stream();
        let keys = Keys(self.keys.clone());
        tokio::spawn(async move {
            russh_sftp::server::run(stream, keys).await;
        });
        Ok(())
    }
}
struct Keys(Buffer);
fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: String::new(),
        language_tag: String::new(),
    }
}
impl russh_sftp::server::Handler for Keys {
    type Error = StatusCode;
    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }
    async fn realpath(&mut self, id: u32, _: SftpString) -> Result<Name, StatusCode> {
        Ok(Name {
            id,
            files: vec![File::dummy("/C:/Example")],
        })
    }
    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        if path.as_bytes().ends_with(b"authorized_keys") {
            return Err(StatusCode::NoSuchFile);
        }
        Ok(Attrs {
            id,
            attrs: FileAttributes::empty(),
        })
    }
    async fn open(
        &mut self,
        id: u32,
        file: SftpString,
        flags: OpenFlags,
        attr: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        assert_eq!(file.as_bytes(), b"/C:/Example/.ssh/authorized_keys");
        assert!(flags.contains(OpenFlags::APPEND));
        assert_eq!(attr.permissions, Some(0o600));
        Ok(Handle {
            id,
            handle: file.into(),
        })
    }
    async fn write(
        &mut self,
        id: u32,
        _: SftpHandle,
        _: u64,
        body: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        self.0.lock().unwrap().extend(body);
        Ok(ok(id))
    }
    async fn close(&mut self, id: u32, _: SftpHandle) -> Result<Status, StatusCode> {
        Ok(ok(id))
    }
}
#[tokio::test]
async fn scan_pin_install_and_real_public_key_login() {
    for (keyboard, reject) in [(false, false), (true, false), (false, true)] {
        let dir = tempfile::tempdir().unwrap();
        let config = Arc::new(server::Config {
            keys: vec![PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()],
            auth_rejection_time: Duration::from_millis(1),
            ..Default::default()
        });
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let t = Target {
            user: "fixture".into(),
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
        };
        let keys = Buffer::default();
        let shared = keys.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let handler = TestServer {
                    keyboard,
                    reject,
                    keys: shared.clone(),
                    channel: None,
                };
                let config = config.clone();
                tokio::spawn(async move {
                    if let Ok(s) = server::run_stream(config, stream, handler).await {
                        let _ = s.await;
                    }
                });
            }
        });
        let ssh = Ssh {
            identity: dir.path().join("app/id_ed25519"),
            known_hosts: dir.path().join("test/known_hosts"),
            executable: "unused".into(),
            isolated: true,
        };
        let password = uuid::Uuid::new_v4().to_string();
        let k = scan(&t).await.unwrap();
        assert!(k.fingerprint().starts_with("SHA256:"));
        assert_eq!(
            ssh.pair_target(&t, &password, "changed").await,
            Err(Error::Changed)
        );
        assert!(!ssh.identity.exists());
        let result = ssh.pair_target(&t, &password, &k.fingerprint()).await;
        if reject {
            assert_eq!(result, Err(Error::Verify));
            assert!(!ssh.known_hosts.exists())
        } else {
            result.unwrap();
            let hosts = fs::read_to_string(&ssh.known_hosts).unwrap();
            assert!(k.trusted(&hosts, &t.token()));
            assert!(!hosts.contains(&password));
            assert!(!k.trusted(&hosts, "other"));
            assert!(String::from_utf8_lossy(&keys.lock().unwrap()).contains("ssh-ed25519"));
            assert!(!String::from_utf8_lossy(&keys.lock().unwrap()).contains(&password));
        }
        task.abort();
    }
}
#[test]
fn aliases_ports_and_hashed_hosts() {
    let t = Target::parse("host alias\nhostname [::1]\nuser test\nport 2222\nport 1").unwrap();
    assert_eq!(t.token(), "[::1]:2222");
    assert!(Target::parse("host alias\nport 22").is_err());
    let salt = [4; 20];
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(&salt).unwrap();
    mac.update(t.token().as_bytes());
    let h = format!(
        "|1|{}|{}",
        BASE64_STANDARD.encode(salt),
        BASE64_STANDARD.encode(mac.finalize().into_bytes())
    );
    assert_eq!(hashed(&h, &t.token()), Some(true));
    let k = Key {
        kind: "ssh-ed25519".into(),
        raw: vec![7; 32],
    };
    let line = format!("{h} ssh-ed25519 {}", BASE64_STANDARD.encode(&k.raw));
    assert!(k.trusted(&line, &t.token()));
    assert!(!k.trusted(&line, "[::1]:22"));
}
#[test]
fn identity_reused_and_missing_public_half_restored() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("id_ed25519");
    let k = identity(&path).unwrap();
    let bytes = fs::read(&path).unwrap();
    assert_eq!(identity(&path).unwrap().public_key(), k.public_key());
    fs::remove_file(path.with_extension("pub")).unwrap();
    identity(&path).unwrap();
    assert!(path.with_extension("pub").is_file());
    assert_eq!(bytes, fs::read(&path).unwrap())
}
