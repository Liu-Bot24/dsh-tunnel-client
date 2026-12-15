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
pub(crate) async fn terminate(
    grace: Duration,
    mut signal: impl FnMut(Option<Signal>) -> nix::Result<()>,
) -> io::Result<()> {
    let mut denied = false;
    for action in [Signal::SIGTERM, Signal::SIGKILL] {
        let deadline = Instant::now() + grace;
        let mut next = Some(action);
        loop {
            match signal(next.take()) {
                Err(Errno::ESRCH) => return Ok(()),
                // macOS also answers EPERM while the group holds only exited, not yet
                // reaped processes, so EPERM is a failure only if it outlasts the grace.
                Err(Errno::EPERM) => denied = true,
                Err(e) => return Err(e.into()),
                Ok(()) => denied = false,
            }
            if Instant::now() >= deadline {
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
    }
    Err(if denied {
        Errno::EPERM.into()
    } else {
        io::ErrorKind::TimedOut.into()
    })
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
    async fn unreaped_zombie_group_is_not_reported_as_denied() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 30"]);
        Group::prepare(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let group = Group::attach(&child).unwrap();
        killpg(group.0, Signal::SIGTERM).unwrap();
        // The leader has exited but is not reaped yet; macOS reports EPERM for such a group.
        sleep(Duration::from_millis(300)).await;
        let reap = tokio::spawn(async move {
            sleep(Duration::from_millis(200)).await;
            child.wait().await
        });
        group.stop(Duration::from_secs(2)).await.unwrap();
        reap.await.unwrap().unwrap();
    }
    #[tokio::test]
    async fn gone_and_denied() {
        for e in [Errno::ESRCH, Errno::EPERM] {
            let mut signals = vec![];
            let result = terminate(Duration::ZERO, |s| {
                signals.extend(s);
                Err(e)
            })
            .await;
            if e == Errno::ESRCH {
                assert!(result.is_ok());
                assert_eq!(signals, [Signal::SIGTERM]);
            } else {
                // A denial that persists through both phases is never reported as success.
                assert_eq!(
                    result.unwrap_err().raw_os_error(),
                    Some(Errno::EPERM as i32)
                );
                assert_eq!(signals, [Signal::SIGTERM, Signal::SIGKILL]);
            }
        }
    }
}
