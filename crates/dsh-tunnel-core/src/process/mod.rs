use std::{
    io,
    process::{ExitStatus, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    time::timeout,
};
#[cfg(unix)]
pub(crate) mod posix;
#[cfg(unix)]
use posix::Group;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Group;

pub struct Tree {
    pub child: Child,
    group: Group,
    cleaned: bool,
}
impl Tree {
    pub fn spawn(cmd: &mut Command, stdin: bool) -> io::Result<Self> {
        // On Windows a missing batch file can still start cmd.exe successfully.
        let program = std::path::Path::new(cmd.as_std().get_program());
        if cfg!(windows) && program.is_absolute() && !program.try_exists()? {
            return Err(io::ErrorKind::NotFound.into());
        }
        cmd.kill_on_drop(true)
            .stdin(if stdin { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Group::prepare(cmd);
        let child = cmd.spawn()?;
        let group = Group::attach(&child)?;
        Ok(Self {
            child,
            group,
            cleaned: false,
        })
    }
    pub async fn terminate(&mut self, grace: Duration) -> io::Result<()> {
        if self.cleaned {
            return Ok(());
        }
        let (stop, exit) = tokio::join!(
            self.group.stop(grace),
            timeout(grace * 2 + Duration::from_millis(300), self.child.wait())
        );
        stop?;
        exit.map_err(|_| io::ErrorKind::TimedOut)??;
        self.cleaned = true;
        Ok(())
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        if !self.cleaned {
            self.group.abort()
        }
    }
}

pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
async fn read(
    mut stream: impl AsyncRead + Unpin,
    limit: usize,
    strict: bool,
) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0; 4096];
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        if out.len() > limit {
            if strict {
                return Err(io::ErrorKind::InvalidData.into());
            }
            out.drain(..out.len() - limit);
        }
    }
    Ok(out)
}
pub async fn run(
    cmd: &mut Command,
    input: Option<&[u8]>,
    duration: Duration,
    limit: usize,
) -> io::Result<Output> {
    let mut tree = Tree::spawn(cmd, input.is_some())?;
    let mut stdin = tree.child.stdin.take();
    let stdout = tree.child.stdout.take().unwrap();
    let stderr = tree.child.stderr.take().unwrap();
    let result = timeout(duration, async {
        let write = async move {
            if let (Some(bytes), Some(mut pipe)) = (input, stdin.take()) {
                pipe.write_all(bytes).await?
            }
            Ok(())
        };
        let (status, stdout, stderr, _) = tokio::try_join!(
            tree.child.wait(),
            read(stdout, limit, input.is_some()),
            read(stderr, 8192, false),
            write
        )?;
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    })
    .await
    .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()));
    tree.terminate(Duration::from_millis(350)).await?;
    result
}
