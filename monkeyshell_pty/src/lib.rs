use std::collections::BTreeMap;
use std::ffi::{CString, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use nix::fcntl::{FcntlArg, FdFlag, OFlag, fcntl};
use nix::pty::{ForkptyResult, Winsize, forkpty};
use nix::sys::signal::{SigHandler, Signal, kill, signal};
use nix::unistd::{Pid, chdir, execvpe, tcgetpgrp};

pub struct Pty {
    master: File,
    child_pid: Pid,
    exited: bool,
}

impl Pty {
    pub fn spawn(rows: u16, cols: u16) -> io::Result<Pty> {
        Pty::spawn_in_dir(rows, cols, None)
    }

    /// Same as `spawn`, but the shell's current directory is set to `cwd`
    /// before it execs. `cwd: None` behaves exactly like `spawn` (inherits
    /// this process's own cwd, no `chdir` call at all). A `cwd: Some(path)`
    /// that does not exist (or is not a directory) falls back to `$HOME`;
    /// if that is unusable too, it is silently dropped and the shell starts
    /// wherever it would have without this call — never a hard failure.
    pub fn spawn_in_dir(rows: u16, cols: u16, cwd: Option<&Path>) -> io::Result<Pty> {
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
        let child_envp = build_child_envp();
        let cwd_cstring = resolve_spawn_cwd(cwd);

        match unsafe { forkpty(&winsize, None) }.map_err(io::Error::from)? {
            ForkptyResult::Child => {
                unsafe {
                    let _ = signal(Signal::SIGPIPE, SigHandler::SigDfl);
                }
                if let Some(dir) = cwd_cstring.as_deref() {
                    let _ = chdir(dir);
                }
                let _ = execvpe(&shell_cstring, &args, &child_envp);
                unsafe {
                    libc::_exit(127);
                }
            }
            ForkptyResult::Parent { child, master } => {
                set_nonblocking(&master)?;
                set_cloexec(&master)?;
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

    /// Writes as much of `bytes` as the kernel will currently accept without
    /// blocking (the master fd is `O_NONBLOCK`). Returns the number of bytes
    /// actually written, which can be less than `bytes.len()` — or `0` — if
    /// the pty's buffer is full (the child isn't reading fast enough, e.g. a
    /// shell line-editor processing a very large paste); that is reported as
    /// `Ok(0)`, not an error, since it isn't one. Callers that need every
    /// byte delivered must retry with the remainder on a later call.
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.master.write(bytes) {
            Ok(n) => Ok(n),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => Ok(0),
            Err(err) => Err(err),
        }
    }

    /// True when something other than the shell itself owns the terminal's
    /// foreground process group (a running command, ssh session, editor...).
    /// Any failure to find out reports false so callers never block a close
    /// on a question the OS could not answer.
    pub fn has_foreground_job(&self) -> bool {
        tcgetpgrp(&self.master).is_ok_and(|group| group != self.child_pid)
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

fn resolve_spawn_cwd(cwd: Option<&Path>) -> Option<CString> {
    let requested = cwd?;
    let candidate = if requested.is_dir() {
        requested.to_path_buf()
    } else {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        if !home.is_dir() {
            return None;
        }
        home
    };
    CString::new(candidate.as_os_str().as_bytes().to_vec()).ok()
}

const SCRUB_ENV_PREFIXES: [&str; 4] = ["TERMINATOR_", "KITTY_", "WEZTERM_", "ALACRITTY_"];
const SCRUB_ENV_EXACT: [&str; 4] = ["VTE_VERSION", "TERM_PROGRAM", "WINDOWID", "COLORFGBG"];

fn should_scrub_env_key(key: &OsString) -> bool {
    let key = key.to_string_lossy();
    SCRUB_ENV_PREFIXES.iter().any(|prefix| key.starts_with(prefix))
        || SCRUB_ENV_EXACT.contains(&key.as_ref())
}

fn env_keys_to_scrub_from(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<OsString> {
    vars.into_iter()
        .map(|(key, _)| key)
        .filter(should_scrub_env_key)
        .collect()
}

fn build_child_envp() -> Vec<CString> {
    let scrub_keys = env_keys_to_scrub_from(std::env::vars_os());
    let mut env: BTreeMap<OsString, OsString> = std::env::vars_os()
        .filter(|(key, _)| !scrub_keys.contains(key))
        .collect();
    env.insert(OsString::from("TERM"), OsString::from("xterm-256color"));
    env.insert(OsString::from("COLORTERM"), OsString::from("truecolor"));
    env.into_iter()
        .filter_map(|(key, value)| env_pair_to_cstring(&key, &value))
        .collect()
}

fn env_pair_to_cstring(key: &OsString, value: &OsString) -> Option<CString> {
    let mut bytes = key.as_bytes().to_vec();
    bytes.push(b'=');
    bytes.extend_from_slice(value.as_bytes());
    CString::new(bytes).ok()
}

fn set_nonblocking(fd: impl AsFd) -> io::Result<()> {
    let flags = fcntl(fd.as_fd(), FcntlArg::F_GETFL).map_err(io::Error::from)?;
    let mut oflags = OFlag::from_bits_truncate(flags);
    oflags.insert(OFlag::O_NONBLOCK);
    fcntl(fd.as_fd(), FcntlArg::F_SETFL(oflags)).map_err(io::Error::from)?;
    Ok(())
}

fn set_cloexec(fd: impl AsFd) -> io::Result<()> {
    let flags = fcntl(fd.as_fd(), FcntlArg::F_GETFD).map_err(io::Error::from)?;
    let mut fdflags = FdFlag::from_bits_truncate(flags);
    fdflags.insert(FdFlag::FD_CLOEXEC);
    fcntl(fd.as_fd(), FcntlArg::F_SETFD(fdflags)).map_err(io::Error::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn env_keys_to_scrub_from_filters_by_prefix() {
        let vars = vec![
            (OsString::from("TERMINATOR_UUID"), OsString::from("1")),
            (OsString::from("KITTY_WINDOW_ID"), OsString::from("1")),
            (OsString::from("WEZTERM_PANE"), OsString::from("1")),
            (OsString::from("ALACRITTY_SOCKET"), OsString::from("1")),
            (OsString::from("TERM"), OsString::from("xterm")),
            (OsString::from("TERMINATOR_DBUS_NAME"), OsString::from("x")),
            (OsString::from("PATH"), OsString::from("/bin")),
        ];
        let keys = env_keys_to_scrub_from(vars);
        assert_eq!(
            keys,
            vec![
                OsString::from("TERMINATOR_UUID"),
                OsString::from("KITTY_WINDOW_ID"),
                OsString::from("WEZTERM_PANE"),
                OsString::from("ALACRITTY_SOCKET"),
                OsString::from("TERMINATOR_DBUS_NAME"),
            ]
        );
    }

    #[test]
    fn env_keys_to_scrub_from_filters_exact_keys() {
        let vars = vec![
            (OsString::from("VTE_VERSION"), OsString::from("1")),
            (OsString::from("TERM_PROGRAM"), OsString::from("x")),
            (OsString::from("WINDOWID"), OsString::from("1")),
            (OsString::from("COLORFGBG"), OsString::from("1;0")),
            (OsString::from("PATH"), OsString::from("/bin")),
        ];
        let keys = env_keys_to_scrub_from(vars);
        assert_eq!(
            keys,
            vec![
                OsString::from("VTE_VERSION"),
                OsString::from("TERM_PROGRAM"),
                OsString::from("WINDOWID"),
                OsString::from("COLORFGBG"),
            ]
        );
    }

    #[test]
    fn env_keys_to_scrub_from_never_panics_on_non_utf8_keys() {
        let invalid_key = OsString::from_vec(vec![0xFF, 0xFE, b'_']);
        let vars = vec![
            (invalid_key.clone(), OsString::from("value")),
            (OsString::from("TERMINATOR_PROFILE"), OsString::from("1")),
        ];
        let keys = env_keys_to_scrub_from(vars);
        assert_eq!(keys, vec![OsString::from("TERMINATOR_PROFILE")]);
    }

    #[test]
    fn env_pair_to_cstring_builds_key_equals_value() {
        let result = env_pair_to_cstring(&OsString::from("TERM"), &OsString::from("xterm"));
        assert_eq!(result, CString::new("TERM=xterm").ok());
    }

    #[test]
    fn env_pair_to_cstring_drops_pairs_with_an_interior_nul_byte_instead_of_panicking() {
        let value_with_nul = OsString::from_vec(vec![b'a', 0x00, b'b']);
        let result = env_pair_to_cstring(&OsString::from("FOO"), &value_with_nul);
        assert_eq!(result, None);
    }

    #[test]
    fn spawned_pty_master_fd_has_cloexec_set() {
        let pty = Pty::spawn(24, 80).unwrap();
        let flags = fcntl(pty.master.as_fd(), FcntlArg::F_GETFD).unwrap();
        assert!(
            FdFlag::from_bits_truncate(flags).contains(FdFlag::FD_CLOEXEC),
            "a pane's pty master fd must not survive into another pane's exec'd shell"
        );
    }
}
