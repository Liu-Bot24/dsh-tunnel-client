use std::{
    io,
    mem::{size_of, zeroed},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    time::{sleep, timeout},
};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    System::{Diagnostics::ToolHelp::*, JobObjects::*, Threading::*},
};

pub struct Group {
    job: Option<OwnedHandle>,
    pid: u32,
    process: OwnedHandle,
}
impl Group {
    pub fn prepare(cmd: &mut Command) {
        // Suspend the wrapper until assignment so even a short-lived .cmd cannot escape.
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    }
    pub fn attach(child: &Child) -> io::Result<Self> {
        let pid = child.id().ok_or(io::ErrorKind::NotFound)?;
        // SAFETY: each returned process, thread, snapshot and job handle has one owner.
        unsafe {
            let process = OpenProcess(
                PROCESS_SET_QUOTA
                    | PROCESS_TERMINATE
                    | PROCESS_QUERY_LIMITED_INFORMATION
                    | 0x00100000,
                0,
                pid,
            );
            if process.is_null() {
                return Err(io::Error::last_os_error());
            }
            let process = OwnedHandle::from_raw_handle(process);
            let handle = CreateJobObjectW(null(), null());
            let mut job = None;
            if !handle.is_null() {
                let owned = OwnedHandle::from_raw_handle(handle);
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                if SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ) != 0
                    && AssignProcessToJobObject(handle, process.as_raw_handle()) != 0
                {
                    job = Some(owned)
                }
            }
            let raw = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if raw == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let snapshot = OwnedHandle::from_raw_handle(raw);
            let mut item: THREADENTRY32 = zeroed();
            item.dwSize = size_of::<THREADENTRY32>() as u32;
            let mut found = Thread32First(snapshot.as_raw_handle(), &mut item);
            while found != 0 {
                if item.th32OwnerProcessID == pid {
                    let raw = OpenThread(THREAD_SUSPEND_RESUME, 0, item.th32ThreadID);
                    if raw.is_null() {
                        return Err(io::Error::last_os_error());
                    }
                    let t = OwnedHandle::from_raw_handle(raw);
                    if ResumeThread(t.as_raw_handle()) == u32::MAX {
                        return Err(io::Error::last_os_error());
                    }
                    return Ok(Self { job, pid, process });
                }
                found = Thread32Next(snapshot.as_raw_handle(), &mut item);
            }
            Err(io::ErrorKind::NotFound.into())
        }
    }
    pub fn abort(&self) {
        if let Some(j) = &self.job {
            unsafe {
                TerminateJobObject(j.as_raw_handle(), 1);
            }
        }
    }
    fn active(job: &OwnedHandle) -> io::Result<bool> {
        unsafe {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = zeroed();
            if QueryInformationJobObject(
                job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(info.ActiveProcesses != 0)
        }
    }
    pub async fn stop(&self, grace: Duration) -> io::Result<()> {
        if let Some(j) = &self.job {
            if !Self::active(j)? {
                return Ok(());
            }
            if unsafe { TerminateJobObject(j.as_raw_handle(), 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
            return timeout(grace, async {
                while Self::active(j)? {
                    sleep(Duration::from_millis(20)).await
                }
                Ok(())
            })
            .await
            .map_err(|_| io::ErrorKind::TimedOut)?;
        }
        if unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } == 0 {
            return Ok(());
        }
        let status = timeout(
            Duration::from_secs(5),
            Command::new("taskkill.exe")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/pid", &self.pid.to_string(), "/t", "/f"])
                .kill_on_drop(true)
                .status(),
        )
        .await
        .map_err(|_| io::ErrorKind::TimedOut)??;
        if status.success() {
            Ok(())
        } else {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }
}
