use std::ffi::CString;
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

        match unsafe { forkpty(&winsize, None) }.map_err(io::Error::from)? {
            ForkptyResult::Child => {
                unsafe {
                    let _ = signal(Signal::SIGPIPE, SigHandler::SigDfl);
                }
                reset_child_env();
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

fn reset_child_env() {
    unsafe {
        std::env::set_var("TERM", "xterm-256color");
        std::env::set_var("COLORTERM", "truecolor");
        std::env::remove_var("VTE_VERSION");
    }
    let terminator_keys: Vec<String> = std::env::vars()
        .map(|(key, _)| key)
        .filter(|key| key.starts_with("TERMINATOR_"))
        .collect();
    for key in terminator_keys {
        unsafe {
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
