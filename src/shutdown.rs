//! One normal shutdown request, followed by at most one explicitly authorized retry.
use std::{ffi::OsString, io, os::windows::ffi::OsStringExt, path::PathBuf};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_MACHINE_LOCKED, ERROR_PRIVILEGE_NOT_HELD,
        ERROR_SHUTDOWN_IN_PROGRESS, ERROR_SHUTDOWN_USERS_LOGGED_ON,
    },
    System::{RemoteDesktop::*, SystemInformation::GetSystemDirectoryW},
};

const NORMAL: &[&str] = &["/s", "/t", "0", "/d", "p:0:0"];
const FORCED: &[&str] = &["/s", "/t", "0", "/f", "/d", "p:0:0"];

#[derive(Debug, Clone, Copy)]
pub struct Request {
    pub force_when_locked: bool,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Submitted,
    Declined,
}
#[derive(Debug)]
pub enum Error {
    Launch(io::Error),
    Windows(u32),
}

impl Error {
    pub fn message(&self) -> String {
        match self {
            Self::Launch(e) => format!("无法启动 Windows 关机程序。\n{e}"),
            Self::Windows(code) => {
                let detail = match *code {
                    ERROR_MACHINE_LOCKED => {
                        "电脑处于锁屏状态，Windows 未执行关机。请解锁后重试。".to_owned()
                    }
                    ERROR_ACCESS_DENIED | ERROR_PRIVILEGE_NOT_HELD => {
                        "Windows 拒绝了关机请求，请检查当前账户的关机权限。".to_owned()
                    }
                    ERROR_SHUTDOWN_IN_PROGRESS => "Windows 正在关机，无需重复请求。".to_owned(),
                    ERROR_SHUTDOWN_USERS_LOGGED_ON => {
                        "还有其他用户处于登录状态，请先让他们保存工作并注销。".to_owned()
                    }
                    _ => io::Error::from_raw_os_error(*code as i32).to_string(),
                };
                format!("{detail}\nWindows 错误代码 {code}")
            }
        }
    }
}

fn system_action() -> io::Result<PathBuf> {
    let mut dir = [0u16; 1024];
    let len = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    if len == 0 || len >= dir.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(&dir[..len])).join("shutdown.exe"))
}

// WTS session flags have the documented polarity on the supported Windows 10/11 systems.
// An unknown, disconnected or already unlocked session must not authorize /f.
fn locked_session() -> bool {
    let mut bytes = 0u32;
    let mut buffer = std::ptr::null_mut();
    unsafe {
        if WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut bytes,
        ) == 0
            || buffer.is_null()
        {
            return false;
        }
        let locked = bytes as usize >= std::mem::size_of::<WTSINFOEXW>()
            && active_and_locked(&*buffer.cast::<WTSINFOEXW>());
        WTSFreeMemory(buffer.cast());
        locked
    }
}

fn active_and_locked(info: &WTSINFOEXW) -> bool {
    if info.Level != 1 {
        return false;
    }
    // Level 1 identifies the active union member in WTSINFOEXW.
    let session = unsafe { &info.Data.WTSInfoExLevel1 };
    session.SessionState == WTSActive && session.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK
}

#[cfg(not(test))]
fn invoke(args: &[&str]) -> Result<(), Error> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    let result = std::process::Command::new(system_action().map_err(Error::Launch)?)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(Error::Launch)?;
    match result.status.code() {
        Some(0) => Ok(()),
        Some(code) => Err(Error::Windows(code as u32)),
        None => Err(Error::Launch(io::Error::other("关机程序异常退出。"))),
    }
}

// A test binary never contains the command invocation above.
#[cfg(test)]
thread_local! {
    pub static CALLS: std::cell::RefCell<Vec<Vec<String>>> = const {std::cell::RefCell::new(Vec::new())};
    pub static REJECT_NEXT: std::cell::Cell<Option<u32>>=const {std::cell::Cell::new(None)};
}
#[cfg(test)]
fn invoke(args: &[&str]) -> Result<(), Error> {
    CALLS.with(|c| {
        c.borrow_mut()
            .push(args.iter().map(|s| s.to_string()).collect())
    });
    REJECT_NEXT
        .with(|c| c.take())
        .map_or(Ok(()), |n| Err(Error::Windows(n)))
}

impl Request {
    pub fn submit(self, confirm_normal: impl FnOnce() -> bool) -> Result<Outcome, Error> {
        self.run(invoke, locked_session, confirm_normal)
    }

    fn run(
        self,
        mut send: impl FnMut(&[&str]) -> Result<(), Error>,
        still_locked: impl FnOnce() -> bool,
        confirm_normal: impl FnOnce() -> bool,
    ) -> Result<Outcome, Error> {
        match send(NORMAL) {
            Ok(()) => Ok(Outcome::Submitted),
            Err(Error::Windows(ERROR_MACHINE_LOCKED)) => {
                // The first attempt can race an unlock. Never upgrade an unrelated error.
                if self.force_when_locked && still_locked() {
                    send(FORCED)?;
                } else if confirm_normal() {
                    send(NORMAL)?;
                } else {
                    return Ok(Outcome::Declined);
                }
                Ok(Outcome::Submitted)
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(enabled: bool) -> Request {
        Request {
            force_when_locked: enabled,
        }
    }
    #[test]
    fn require_explicit_lock_on_active_session() {
        let mut info = WTSINFOEXW::default();
        assert!(!active_and_locked(&info));
        info.Level = 1;
        for (state, flags, locked) in [
            (WTSActive, WTS_SESSIONSTATE_LOCK as i32, true),
            (WTSActive, WTS_SESSIONSTATE_UNLOCK as i32, false),
            (WTSActive, -1, false),
            (WTSDisconnected, WTS_SESSIONSTATE_LOCK as i32, false),
        ] {
            info.Data.WTSInfoExLevel1.SessionState = state;
            info.Data.WTSInfoExLevel1.SessionFlags = flags;
            assert_eq!(active_and_locked(&info), locked);
        }
    }
    #[test]
    fn executable_and_arguments() {
        let file = system_action().unwrap();
        assert!(file.is_absolute() && file.is_file() && file.ends_with("shutdown.exe"));
        assert_eq!(NORMAL, ["/s", "/t", "0", "/d", "p:0:0"]);
        assert_eq!(FORCED, ["/s", "/t", "0", "/f", "/d", "p:0:0"]);
    }
    #[test]
    fn success_never_forces_even_when_enabled() {
        for enabled in [false, true] {
            let mut count = 0;
            let result = request(enabled).run(
                |args| {
                    count += 1;
                    assert_eq!(args, NORMAL);
                    Ok(())
                },
                || panic!("unexpected check"),
                || panic!("unexpected prompt"),
            );
            assert_eq!(result.unwrap(), Outcome::Submitted);
            assert_eq!(count, 1)
        }
    }
    #[test]
    fn lock_retry_matrix() {
        for opted_in in [false, true] {
            for locked in [false, true] {
                for accepted in [false, true] {
                    let mut calls = Vec::new();
                    let mut prompts = 0;
                    let result = request(opted_in).run(
                        |args| {
                            calls.push(args.iter().map(|s| s.to_string()).collect::<Vec<String>>());
                            if calls.len() == 1 {
                                Err(Error::Windows(1271))
                            } else {
                                Ok(())
                            }
                        },
                        || locked,
                        || {
                            prompts += 1;
                            accepted
                        },
                    );
                    let force = opted_in && locked;
                    assert_eq!(prompts, if force { 0 } else { 1 });
                    assert_eq!(calls[0], NORMAL);
                    if force || accepted {
                        assert_eq!(result.unwrap(), Outcome::Submitted);
                        assert_eq!(calls.len(), 2);
                        assert_eq!(calls[1], if force { FORCED } else { NORMAL });
                    } else {
                        assert_eq!(calls.len(), 1);
                        assert_eq!(result.unwrap(), Outcome::Declined);
                    }
                }
            }
        }
    }
    #[test]
    fn a_second_failure_never_loops() {
        for enabled in [false, true] {
            let mut count = 0;
            let error = request(enabled)
                .run(
                    |_| {
                        count += 1;
                        Err(Error::Windows(1271))
                    },
                    || true,
                    || true,
                )
                .unwrap_err();
            assert_eq!(count, 2);
            assert!(error.message().contains("锁屏"));
            assert!(!error.message().contains("权限"));
        }
    }
    #[test]
    fn unrelated_failures_do_not_escalate() {
        for code in [5, 1314, 1115, 1191, 87, 42] {
            let error = request(true)
                .run(
                    |args| {
                        assert_eq!(args, NORMAL);
                        Err(Error::Windows(code))
                    },
                    || panic!("no lock query"),
                    || panic!("no retry"),
                )
                .unwrap_err();
            assert!(error.message().contains(&code.to_string()));
            assert_eq!(
                error.message().contains("关机权限"),
                matches!(code, 5 | 1314)
            );
        }
        let error = request(true)
            .run(
                |_| Err(Error::Launch(io::Error::from_raw_os_error(1271))),
                || panic!("no query on launch error"),
                || panic!("no retry"),
            )
            .unwrap_err();
        assert!(matches!(error, Error::Launch(_)));
    }
}
