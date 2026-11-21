use std::ffi::{CString, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

use nix::fcntl::{FcntlArg, OFlag, fcntl};
use nix::pty::{ForkptyResult, Winsize, forkpty};
use nix::sys::signal::{SigHandler, Signal, kill, signal};
use nix::unistd::{Pid, execvp};

pub struct Pty {
    master: File,
    child_pid: Pid,
    exited: bool,
}

impl Pty {
    pub fn spawn(rows: u16, cols: u16) -> io::Result<Pty> {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let shell_cstring =
            CString::new(shell).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let args = [shell_cstring.clone()];
        let winsize = Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let terminator_keys = terminator_env_keys();

        match unsafe { forkpty(&winsize, None) }.map_err(io::Error::from)? {
            ForkptyResult::Child => {
                unsafe {
                    let _ = signal(Signal::SIGPIPE, SigHandler::SigDfl);
                }
                reset_child_env(&terminator_keys);
                let _ = execvp(&shell_cstring, &args);
                unsafe {
                    libc::_exit(127);
                }
            }
            ForkptyResult::Parent { child, master } => {
                set_nonblocking(&master)?;
                Ok(Pty {
                    master: File::from(master),
                    child_pid: child,
                    exited: false,
                })
            }
        }
    }

    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.master.read(buf)
    }

    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.master.write_all(bytes)
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let winsize = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe {
            libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &winsize);
        }
        let _ = kill(self.child_pid, Signal::SIGWINCH);
    }

    pub fn try_wait(&mut self) -> Option<ExitStatus> {
        if self.exited {
            return None;
        }
        let mut status: libc::c_int = 0;
        let result = unsafe { libc::waitpid(self.child_pid.as_raw(), &mut status, libc::WNOHANG) };
        if result == self.child_pid.as_raw() {
            self.exited = true;
            Some(ExitStatus::from_raw(status))
        } else {
            None
        }
    }
}

fn terminator_env_keys() -> Vec<OsString> {
    terminator_keys_from(std::env::vars_os())
}

fn terminator_keys_from(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<OsString> {
    vars.into_iter()
        .map(|(key, _)| key)
        .filter(|key| key.to_string_lossy().starts_with("TERMINATOR_"))
        .collect()
}

fn reset_child_env(terminator_keys: &[OsString]) {
    unsafe {
        std::env::set_var("TERM", "xterm-256color");
        std::env::set_var("COLORTERM", "truecolor");
        std::env::remove_var("VTE_VERSION");
        for key in terminator_keys {
            std::env::remove_var(key);
        }
    }
}

fn set_nonblocking(fd: impl AsFd) -> io::Result<()> {
    let flags = fcntl(fd.as_fd(), FcntlArg::F_GETFL).map_err(io::Error::from)?;
    let mut oflags = OFlag::from_bits_truncate(flags);
    oflags.insert(OFlag::O_NONBLOCK);
    fcntl(fd.as_fd(), FcntlArg::F_SETFL(oflags)).map_err(io::Error::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn terminator_keys_from_filters_by_prefix() {
        let vars = vec![
            (OsString::from("TERMINATOR_UUID"), OsString::from("1")),
            (OsString::from("TERM"), OsString::from("xterm")),
            (OsString::from("TERMINATOR_DBUS_NAME"), OsString::from("x")),
            (OsString::from("PATH"), OsString::from("/bin")),
        ];
        let keys = terminator_keys_from(vars);
        assert_eq!(
            keys,
            vec![
                OsString::from("TERMINATOR_UUID"),
                OsString::from("TERMINATOR_DBUS_NAME"),
            ]
        );
    }

    #[test]
    fn terminator_keys_from_never_panics_on_non_utf8_keys() {
        let invalid_key = OsString::from_vec(vec![0xFF, 0xFE, b'_']);
        let vars = vec![
            (invalid_key.clone(), OsString::from("value")),
            (OsString::from("TERMINATOR_PROFILE"), OsString::from("1")),
        ];
        let keys = terminator_keys_from(vars);
        assert_eq!(keys, vec![OsString::from("TERMINATOR_PROFILE")]);
    }
}
