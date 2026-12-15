use nix::{
    errno::Errno,
    sys::signal::{Signal, killpg},
    unistd::Pid,
};
use std::{io, time::Duration};
use tokio::{
    process::{Child, Command},
    time::{Instant, sleep},
};
pub struct Group(Pid);
impl Group {
    pub fn prepare(cmd: &mut Command) {
        cmd.process_group(0);
    }
    pub fn attach(child: &Child) -> io::Result<Self> {
        Ok(Self(Pid::from_raw(
            child.id().ok_or(io::ErrorKind::NotFound)? as i32,
        )))
    }
    pub fn abort(&self) {
        let _ = killpg(self.0, Signal::SIGKILL);
    }
    pub async fn stop(&self, grace: Duration) -> io::Result<()> {
        terminate(grace, |s| killpg(self.0, s)).await
    }
}
async fn terminate(
    grace: Duration,
    mut signal: impl FnMut(Option<Signal>) -> nix::Result<()>,
) -> io::Result<()> {
    for action in [Signal::SIGTERM, Signal::SIGKILL] {
        let deadline = Instant::now() + grace;
        let mut next = Some(action);
        loop {
            match signal(next.take()) {
                Err(Errno::ESRCH) => return Ok(()),
                Err(e) => return Err(e.into()),
                Ok(()) => (),
            }
            if Instant::now() >= deadline {
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
    }
    Err(io::ErrorKind::TimedOut.into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn escalation_only_after_grace() {
        let mut signals = vec![];
        terminate(Duration::from_secs(1), |s| {
            if let Some(s) = s {
                signals.push(s)
            }
            if s == Some(Signal::SIGKILL) {
                Err(Errno::ESRCH)
            } else {
                Ok(())
            }
        })
        .await
        .unwrap();
        assert_eq!(signals, [Signal::SIGTERM, Signal::SIGKILL])
    }
    #[tokio::test]
    async fn gone_and_denied() {
        for e in [Errno::ESRCH, Errno::EPERM] {
            let result = terminate(Duration::ZERO, |s| {
                assert_eq!(s, Some(Signal::SIGTERM));
                Err(e)
            })
            .await;
            assert_eq!(result.is_ok(), e == Errno::ESRCH)
        }
    }
}
