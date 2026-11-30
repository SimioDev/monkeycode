use std::fmt;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

pub(crate) const GIT_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const MAX_GIT_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_DIFF_LINES: usize = 2000;
pub(crate) const MAX_UNTRACKED_BYTES: usize = 256 * 1024;
pub(crate) const MAX_FILES: usize = 5000;
const MAX_DIR_LISTING: usize = 200;
const BINARY_SNIFF_BYTES: usize = 8000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
}

impl ChangeKind {
    pub(crate) fn letter(self) -> char {
        match self {
            ChangeKind::Modified => 'M',
            ChangeKind::Added => 'A',
            ChangeKind::Deleted => 'D',
            ChangeKind::Renamed => 'R',
            ChangeKind::Copied => 'C',
            ChangeKind::TypeChanged => 'T',
        }
    }

    fn from_status_char(c: char) -> Option<ChangeKind> {
        match c {
            '.' | ' ' => None,
            'A' => Some(ChangeKind::Added),
            'D' => Some(ChangeKind::Deleted),
            'R' => Some(ChangeKind::Renamed),
            'C' => Some(ChangeKind::Copied),
            'T' => Some(ChangeKind::TypeChanged),
            _ => Some(ChangeKind::Modified),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileChange {
    pub(crate) path: String,
    pub(crate) orig_path: Option<String>,
    pub(crate) index: Option<ChangeKind>,
    pub(crate) worktree: Option<ChangeKind>,
    pub(crate) conflicted: bool,
    pub(crate) untracked: bool,
}

impl FileChange {
    #[cfg(test)]
    pub(crate) fn status_label(&self) -> String {
        if self.untracked {
            return "??".to_string();
        }
        if self.conflicted {
            return "UU".to_string();
        }
        let letter = |kind: Option<ChangeKind>| kind.map_or(' ', ChangeKind::letter);
        format!("{}{}", letter(self.index), letter(self.worktree))
    }

    pub(crate) fn is_staged(&self) -> bool {
        self.index.is_some() && !self.conflicted && !self.untracked
    }

    pub(crate) fn is_unstaged(&self) -> bool {
        self.worktree.is_some() && !self.conflicted && !self.untracked
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BranchInfo {
    pub(crate) head: String,
    pub(crate) upstream: Option<String>,
    pub(crate) ahead_behind: Option<(u32, u32)>,
}

impl BranchInfo {
    pub(crate) fn summary(&self) -> String {
        let mut text = if self.head.is_empty() {
            "(unknown)".to_string()
        } else {
            self.head.clone()
        };
        if let Some(upstream) = &self.upstream {
            text.push_str(&format!(" -> {upstream}"));
        }
        if let Some((ahead, behind)) = self.ahead_behind {
            text.push_str(&format!("  +{ahead} -{behind}"));
        }
        text
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StatusSnapshot {
    pub(crate) root: PathBuf,
    pub(crate) branch: BranchInfo,
    pub(crate) files: Vec<FileChange>,
    pub(crate) files_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChangesError {
    NoDirectory,
    NotARepo(String),
    GitUnavailable,
    TimedOut,
    Failed(String),
}

impl fmt::Display for ChangesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChangesError::NoDirectory => {
                write!(f, "This pane has no known working directory, so there are no changes to show.")
            }
            ChangesError::NotARepo(dir) => write!(f, "{dir} is not inside a git repository."),
            ChangesError::GitUnavailable => write!(f, "git could not be started. Is it installed and on PATH?"),
            ChangesError::TimedOut => write!(f, "git took longer than {} seconds to answer.", GIT_TIMEOUT.as_secs()),
            ChangesError::Failed(message) => write!(f, "git failed: {message}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiffText {
    pub(crate) lines: Vec<String>,
    pub(crate) truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiffLineKind {
    Added,
    Removed,
    Hunk,
    Meta,
    Context,
}

pub(crate) fn classify_diff_line(line: &str) -> DiffLineKind {
    if line.starts_with("@@") {
        DiffLineKind::Hunk
    } else if line.starts_with("+++") || line.starts_with("---") {
        DiffLineKind::Meta
    } else if line.starts_with('+') {
        DiffLineKind::Added
    } else if line.starts_with('-') {
        DiffLineKind::Removed
    } else if line.starts_with("diff ")
        || line.starts_with("index ")
        || line.starts_with("new file")
        || line.starts_with("deleted file")
        || line.starts_with("old mode")
        || line.starts_with("new mode")
        || line.starts_with("similarity ")
        || line.starts_with("rename ")
        || line.starts_with("Binary files")
        || line.starts_with("== ")
    {
        DiffLineKind::Meta
    } else {
        DiffLineKind::Context
    }
}

pub(crate) fn parse_branch_header(header: &str, info: &mut BranchInfo) {
    if let Some(head) = header.strip_prefix("branch.head ") {
        info.head = head.trim().to_string();
    } else if let Some(upstream) = header.strip_prefix("branch.upstream ") {
        let upstream = upstream.trim();
        if !upstream.is_empty() {
            info.upstream = Some(upstream.to_string());
        }
    } else if let Some(ab) = header.strip_prefix("branch.ab ") {
        info.ahead_behind = parse_ahead_behind(ab);
    }
}

pub(crate) fn parse_ahead_behind(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split_whitespace();
    let ahead = parts.next()?.strip_prefix('+')?.parse().ok()?;
    let behind = parts.next()?.strip_prefix('-')?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((ahead, behind))
}

fn nth_field_rest(entry: &str, fields_before_path: usize) -> Option<&str> {
    let mut rest = entry;
    for _ in 0..fields_before_path {
        let (_, tail) = rest.split_once(' ')?;
        rest = tail;
    }
    (!rest.is_empty()).then_some(rest)
}

fn xy_of(entry: &str) -> Option<(char, char)> {
    let mut chars = entry.get(2..)?.chars();
    let x = chars.next()?;
    let y = chars.next()?;
    Some((x, y))
}

pub(crate) fn parse_status_v2(raw: &[u8]) -> (BranchInfo, Vec<FileChange>) {
    let text = String::from_utf8_lossy(raw);
    let mut branch = BranchInfo::default();
    let mut files = Vec::new();
    let mut records = text.split('\0');
    while let Some(record) = records.next() {
        if record.is_empty() {
            continue;
        }
        if let Some(header) = record.strip_prefix("# ") {
            parse_branch_header(header, &mut branch);
            continue;
        }
        let kind = record.as_bytes()[0];
        match kind {
            b'1' => {
                if let (Some((x, y)), Some(path)) = (xy_of(record), nth_field_rest(record, 8)) {
                    files.push(FileChange {
                        path: path.to_string(),
                        orig_path: None,
                        index: ChangeKind::from_status_char(x),
                        worktree: ChangeKind::from_status_char(y),
                        conflicted: false,
                        untracked: false,
                    });
                }
            }
            b'2' => {
                let orig = records.next().filter(|o| !o.is_empty()).map(str::to_string);
                if let (Some((x, y)), Some(path)) = (xy_of(record), nth_field_rest(record, 9)) {
                    files.push(FileChange {
                        path: path.to_string(),
                        orig_path: orig,
                        index: ChangeKind::from_status_char(x),
                        worktree: ChangeKind::from_status_char(y),
                        conflicted: false,
                        untracked: false,
                    });
                }
            }
            b'u' => {
                if let Some(path) = nth_field_rest(record, 10) {
                    files.push(FileChange {
                        path: path.to_string(),
                        orig_path: None,
                        index: None,
                        worktree: None,
                        conflicted: true,
                        untracked: false,
                    });
                }
            }
            b'?' => {
                if let Some(path) = record.strip_prefix("? ").filter(|p| !p.is_empty()) {
                    files.push(FileChange {
                        path: path.to_string(),
                        orig_path: None,
                        index: None,
                        worktree: None,
                        conflicted: false,
                        untracked: true,
                    });
                }
            }
            _ => {}
        }
    }
    (branch, files)
}

pub(crate) fn truncate_diff(text: &str, max_lines: usize) -> DiffText {
    let mut lines: Vec<String> = Vec::new();
    let mut truncated = false;
    for line in text.lines() {
        if lines.len() >= max_lines {
            truncated = true;
            break;
        }
        lines.push(line.trim_end_matches('\r').to_string());
    }
    DiffText { lines, truncated }
}

pub(crate) fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(BINARY_SNIFF_BYTES).any(|&b| b == 0)
}

struct GitOutput {
    stdout: Vec<u8>,
    stdout_truncated: bool,
    stderr: String,
    success: bool,
}

fn read_capped<R: Read>(mut reader: R, cap: usize) -> (Vec<u8>, bool) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => return (buffer, false),
            Ok(n) => {
                let room = cap.saturating_sub(buffer.len());
                if n > room {
                    buffer.extend_from_slice(&chunk[..room]);
                    return (buffer, true);
                }
                buffer.extend_from_slice(&chunk[..n]);
            }
        }
    }
}

fn run_git(dir: &Path, args: &[&str], timeout: Duration, max_bytes: usize) -> Result<GitOutput, ChangesError> {
    let mut child = Command::new("git")
        .arg("--no-pager")
        .arg("--literal-pathspecs")
        .arg("-c")
        .arg("core.fsmonitor=false")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| ChangesError::GitUnavailable)?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_handle = std::thread::spawn(move || match stdout {
        Some(pipe) => read_capped(pipe, max_bytes),
        None => (Vec::new(), false),
    });
    let err_handle = std::thread::spawn(move || match stderr {
        Some(pipe) => read_capped(pipe, 4096).0,
        None => Vec::new(),
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ChangesError::TimedOut);
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let (stdout, stdout_truncated) = out_handle.join().unwrap_or_default();
    if stdout_truncated {
        let _ = child.kill();
        let _ = child.wait();
    }
    let stderr = String::from_utf8_lossy(&err_handle.join().unwrap_or_default()).trim().to_string();
    let success = status.is_some_and(|s| s.success()) || stdout_truncated;
    Ok(GitOutput { stdout, stdout_truncated, stderr, success })
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or("").trim().to_string()
}

pub(crate) fn load_status(dir: Option<&Path>) -> Result<StatusSnapshot, ChangesError> {
    let dir = dir.ok_or(ChangesError::NoDirectory)?;
    if !dir.is_dir() {
        return Err(ChangesError::NotARepo(dir.display().to_string()));
    }
    let top = run_git(dir, &["rev-parse", "--show-toplevel"], GIT_TIMEOUT, 8192)?;
    if !top.success {
        return Err(if top.stderr.contains("not a git repository") {
            ChangesError::NotARepo(dir.display().to_string())
        } else {
            ChangesError::Failed(first_line(&top.stderr))
        });
    }
    let root = String::from_utf8_lossy(&top.stdout).trim_end_matches(['\n', '\r']).to_string();
    if root.is_empty() {
        return Err(ChangesError::NotARepo(dir.display().to_string()));
    }
    let root = PathBuf::from(root);
    let status = run_git(&root, &["status", "--porcelain=v2", "--branch", "-z"], GIT_TIMEOUT, MAX_GIT_OUTPUT_BYTES)?;
    if !status.success {
        return Err(ChangesError::Failed(first_line(&status.stderr)));
    }
    let (branch, mut files) = parse_status_v2(&status.stdout);
    let mut files_truncated = status.stdout_truncated;
    if files.len() > MAX_FILES {
        files.truncate(MAX_FILES);
        files_truncated = true;
    }
    Ok(StatusSnapshot { root, branch, files, files_truncated })
}

fn is_safe_relative(path: &str) -> bool {
    let p = Path::new(path);
    !path.is_empty() && p.is_relative() && p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn git_diff_section(root: &Path, cached: bool, pathspecs: &[&str]) -> Result<(String, bool), ChangesError> {
    let mut args: Vec<&str> = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M"];
    if cached {
        args.push("--cached");
    }
    args.push("--");
    args.extend(pathspecs.iter().copied());
    let out = run_git(root, &args, GIT_TIMEOUT, MAX_GIT_OUTPUT_BYTES)?;
    if !out.success {
        return Err(ChangesError::Failed(first_line(&out.stderr)));
    }
    Ok((String::from_utf8_lossy(&out.stdout).into_owned(), out.stdout_truncated))
}

fn untracked_preview(root: &Path, path: &str) -> DiffText {
    let note = |text: &str| DiffText { lines: vec![text.to_string()], truncated: false };
    if !is_safe_relative(path.trim_end_matches('/')) {
        return note("Path is outside the repository, not shown.");
    }
    let full = root.join(path.trim_end_matches('/'));
    let Ok(meta) = std::fs::symlink_metadata(&full) else {
        return note("The file no longer exists.");
    };
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(&full).map(|t| t.display().to_string()).unwrap_or_default();
        return note(&format!("Symbolic link -> {target}"));
    }
    if meta.is_dir() {
        let mut names: Vec<String> = match std::fs::read_dir(&full) {
            Ok(entries) => entries
                .flatten()
                .take(MAX_DIR_LISTING + 1)
                .map(|e| {
                    let mut name = e.file_name().to_string_lossy().into_owned();
                    if e.file_type().is_ok_and(|t| t.is_dir()) {
                        name.push('/');
                    }
                    name
                })
                .collect(),
            Err(_) => return note("Untracked directory (could not be listed)."),
        };
        names.sort();
        let truncated = names.len() > MAX_DIR_LISTING;
        names.truncate(MAX_DIR_LISTING);
        let mut lines = vec!["== Untracked directory ==".to_string()];
        lines.extend(names);
        return DiffText { lines, truncated };
    }
    if !meta.is_file() {
        return note("Not a regular file, not shown.");
    }
    let Ok(file) = std::fs::File::open(&full) else {
        return note("The file could not be read.");
    };
    let (bytes, cut) = read_capped(file, MAX_UNTRACKED_BYTES);
    if looks_binary(&bytes) {
        return note(&format!("Binary file ({} bytes), content not shown.", meta.len()));
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = vec!["== Untracked file ==".to_string()];
    let mut body = truncate_diff(&text, MAX_DIFF_LINES);
    lines.append(&mut body.lines);
    DiffText { lines, truncated: body.truncated || cut }
}

pub(crate) fn load_diff(root: &Path, change: &FileChange) -> Result<DiffText, ChangesError> {
    if change.untracked {
        return Ok(untracked_preview(root, &change.path));
    }
    let mut pathspecs: Vec<&str> = vec![change.path.as_str()];
    if let Some(orig) = change.orig_path.as_deref() {
        pathspecs.push(orig);
    }
    let mut combined = String::new();
    let mut byte_truncated = false;
    let sections: [(bool, &str); 2] = [(true, "== Staged changes =="), (false, "== Unstaged changes ==")];
    for (cached, title) in sections {
        let wanted = if change.conflicted {
            !cached
        } else if cached {
            change.is_staged()
        } else {
            change.is_unstaged()
        };
        if !wanted {
            continue;
        }
        let (text, cut) = git_diff_section(root, cached, &pathspecs)?;
        byte_truncated |= cut;
        if text.trim().is_empty() {
            continue;
        }
        let show_title = change.is_staged() && change.is_unstaged();
        if show_title {
            combined.push_str(title);
            combined.push('\n');
        }
        combined.push_str(&text);
        if !combined.ends_with('\n') {
            combined.push('\n');
        }
    }
    if combined.trim().is_empty() {
        return Ok(DiffText { lines: vec!["No textual changes to show.".to_string()], truncated: false });
    }
    let mut diff = truncate_diff(&combined, MAX_DIFF_LINES);
    diff.truncated |= byte_truncated;
    Ok(diff)
}

pub(crate) fn spawn_status(dir: Option<PathBuf>) -> Receiver<Result<StatusSnapshot, ChangesError>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(load_status(dir.as_deref()));
    });
    rx
}

pub(crate) fn spawn_diff(root: PathBuf, change: FileChange) -> Receiver<Result<DiffText, ChangesError>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(load_diff(&root, &change));
    });
    rx
}

pub(crate) enum ChangesLoad {
    Idle,
    Loading,
    Ready(StatusSnapshot),
    Failed(ChangesError),
}

type DiffResult = Result<DiffText, ChangesError>;

pub(crate) struct ChangesState {
    pub(crate) load: ChangesLoad,
    pub(crate) selected: usize,
    pub(crate) diffs: std::collections::HashMap<String, DiffResult>,
    pub(crate) scroll_to_selected: bool,
    status_rx: Option<Receiver<Result<StatusSnapshot, ChangesError>>>,
    diff_pending: Option<(String, Receiver<DiffResult>)>,
    restore_path: Option<String>,
}

impl Default for ChangesState {
    fn default() -> Self {
        ChangesState {
            load: ChangesLoad::Idle,
            selected: 0,
            diffs: std::collections::HashMap::new(),
            scroll_to_selected: false,
            status_rx: None,
            diff_pending: None,
            restore_path: None,
        }
    }
}

impl ChangesState {
    pub(crate) fn refresh(&mut self, dir: Option<PathBuf>) {
        self.restore_path = self.selected_change().map(|change| change.path.clone());
        self.diffs.clear();
        self.diff_pending = None;
        self.status_rx = Some(spawn_status(dir));
        self.load = ChangesLoad::Loading;
    }

    pub(crate) fn reset(&mut self) {
        *self = ChangesState::default();
    }

    pub(crate) fn files(&self) -> &[FileChange] {
        match &self.load {
            ChangesLoad::Ready(snapshot) => &snapshot.files,
            _ => &[],
        }
    }

    pub(crate) fn selected_change(&self) -> Option<&FileChange> {
        self.files().get(self.selected)
    }

    pub(crate) fn select(&mut self, index: usize) {
        let len = self.files().len();
        self.selected = if len == 0 { 0 } else { index.min(len - 1) };
    }

    pub(crate) fn move_selection(&mut self, delta: isize) {
        let len = self.files().len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let next = (self.selected as isize + delta).clamp(0, len as isize - 1);
        self.selected = next as usize;
        self.scroll_to_selected = true;
    }

    #[cfg(test)]
    pub(crate) fn is_busy(&self) -> bool {
        matches!(self.load, ChangesLoad::Loading) || self.diff_pending.is_some()
    }

    pub(crate) fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.status_rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.status_rx = None;
                    changed = true;
                    match result {
                        Ok(snapshot) => {
                            let wanted = self.restore_path.take();
                            self.selected = wanted
                                .and_then(|path| snapshot.files.iter().position(|f| f.path == path))
                                .unwrap_or(0);
                            self.load = ChangesLoad::Ready(snapshot);
                        }
                        Err(error) => {
                            self.selected = 0;
                            self.load = ChangesLoad::Failed(error);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status_rx = None;
                    self.load = ChangesLoad::Failed(ChangesError::Failed("the git worker stopped unexpectedly".to_string()));
                    changed = true;
                }
            }
        }
        if let Some((path, rx)) = &self.diff_pending {
            match rx.try_recv() {
                Ok(result) => {
                    let path = path.clone();
                    self.diff_pending = None;
                    self.diffs.insert(path, result);
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    let path = path.clone();
                    self.diff_pending = None;
                    self.diffs.insert(path, Err(ChangesError::Failed("the git worker stopped unexpectedly".to_string())));
                    changed = true;
                }
            }
        }
        changed
    }

    pub(crate) fn ensure_diff(&mut self) {
        let ChangesLoad::Ready(snapshot) = &self.load else {
            return;
        };
        let Some(change) = snapshot.files.get(self.selected) else {
            return;
        };
        if self.diffs.contains_key(&change.path) {
            return;
        }
        if self.diff_pending.as_ref().is_some_and(|(path, _)| *path == change.path) {
            return;
        }
        let rx = spawn_diff(snapshot.root.clone(), change.clone());
        self.diff_pending = Some((change.path.clone(), rx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nul(parts: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for part in parts {
            out.extend_from_slice(part.as_bytes());
            out.push(0);
        }
        out
    }

    const H: &str = "1234567890123456789012345678901234567890";

    #[test]
    fn parses_ordinary_entries_with_staged_and_unstaged_state() {
        let raw = nul(&[
            &format!("1 .M N... 100644 100644 100644 {H} {H} src/main.rs"),
            &format!("1 A. N... 000000 100644 100644 {H} {H} new.txt"),
            &format!("1 MD N... 100644 100644 000000 {H} {H} both.txt"),
            &format!("1 .D N... 100644 100644 000000 {H} {H} gone.txt"),
        ]);
        let (_, files) = parse_status_v2(&raw);
        assert_eq!(files.len(), 4);
        assert_eq!(files[0].path, "src/main.rs");
        assert_eq!(files[0].index, None);
        assert_eq!(files[0].worktree, Some(ChangeKind::Modified));
        assert!(files[0].is_unstaged() && !files[0].is_staged());
        assert_eq!(files[1].index, Some(ChangeKind::Added));
        assert!(files[1].is_staged() && !files[1].is_unstaged());
        assert_eq!(files[2].status_label(), "MD");
        assert!(files[2].is_staged() && files[2].is_unstaged());
        assert_eq!(files[3].status_label(), " D");
    }

    #[test]
    fn parses_a_rename_with_its_original_path() {
        let raw = nul(&[
            &format!("2 R. N... 100644 100644 100644 {H} {H} R100 new name.txt"),
            "old name.txt",
            &format!("1 .M N... 100644 100644 100644 {H} {H} after.txt"),
        ]);
        let (_, files) = parse_status_v2(&raw);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "new name.txt");
        assert_eq!(files[0].orig_path.as_deref(), Some("old name.txt"));
        assert_eq!(files[0].index, Some(ChangeKind::Renamed));
        assert_eq!(files[1].path, "after.txt");
    }

    #[test]
    fn parses_untracked_and_ignores_ignored_entries() {
        let raw = nul(&["? notes/todo.md", "? dir/", "! target/"]);
        let (_, files) = parse_status_v2(&raw);
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|f| f.untracked));
        assert_eq!(files[0].status_label(), "??");
        assert_eq!(files[1].path, "dir/");
    }

    #[test]
    fn parses_unmerged_entries_as_conflicts() {
        let raw = nul(&[&format!("u UU N... 100644 100644 100644 100644 {H} {H} {H} conflicted file.rs")]);
        let (_, files) = parse_status_v2(&raw);
        assert_eq!(files.len(), 1);
        assert!(files[0].conflicted);
        assert_eq!(files[0].path, "conflicted file.rs");
        assert_eq!(files[0].status_label(), "UU");
        assert!(!files[0].is_staged());
    }

    #[test]
    fn keeps_unicode_and_odd_characters_in_paths_untouched() {
        let raw = nul(&[
            &format!("1 .M N... 100644 100644 100644 {H} {H} caf\u{e9}/\u{65e5}\u{672c} \"quoted\" \\ tab.txt"),
            "? emoji \u{1f412}.txt",
        ]);
        let (_, files) = parse_status_v2(&raw);
        assert_eq!(files[0].path, "caf\u{e9}/\u{65e5}\u{672c} \"quoted\" \\ tab.txt");
        assert_eq!(files[1].path, "emoji \u{1f412}.txt");
    }

    #[test]
    fn empty_and_garbage_output_yield_nothing_without_panicking() {
        assert_eq!(parse_status_v2(b"").1, vec![]);
        assert_eq!(parse_status_v2(b"\0\0\0").1, vec![]);
        let garbage: Vec<u8> = vec![0xff, 0xfe, 0x00, b'1', 0x00, b'2', b' ', 0x00, b'u', 0x00, b'?', 0x00, b'#', 0x00];
        let _ = parse_status_v2(&garbage);
        let truncated_entries = nul(&["1 .M", "2 R. N... 1 2 3 a b", "u UU x", "? ", "1", "2", "u", "# ", "# branch.ab"]);
        assert_eq!(parse_status_v2(&truncated_entries).1, vec![]);
        let multibyte_xy = nul(&["1 \u{e9}\u{e9} N... a b c d e path"]);
        let _ = parse_status_v2(&multibyte_xy);
        let short = nul(&["1 \u{e9}"]);
        let _ = parse_status_v2(&short);
    }

    #[test]
    fn parses_branch_headers_with_upstream_and_counts() {
        let raw = nul(&[
            "# branch.oid abcdef",
            "# branch.head main",
            "# branch.upstream origin/main",
            "# branch.ab +3 -1",
        ]);
        let (branch, files) = parse_status_v2(&raw);
        assert!(files.is_empty());
        assert_eq!(branch.head, "main");
        assert_eq!(branch.upstream.as_deref(), Some("origin/main"));
        assert_eq!(branch.ahead_behind, Some((3, 1)));
        assert_eq!(branch.summary(), "main -> origin/main  +3 -1");
    }

    #[test]
    fn branch_without_upstream_has_no_ahead_behind() {
        let raw = nul(&["# branch.oid (initial)", "# branch.head (detached)"]);
        let (branch, _) = parse_status_v2(&raw);
        assert_eq!(branch.head, "(detached)");
        assert_eq!(branch.upstream, None);
        assert_eq!(branch.ahead_behind, None);
        assert_eq!(branch.summary(), "(detached)");
    }

    #[test]
    fn ahead_behind_parser_rejects_malformed_text() {
        assert_eq!(parse_ahead_behind("+0 -0"), Some((0, 0)));
        assert_eq!(parse_ahead_behind("+12 -34"), Some((12, 34)));
        for bad in ["", "+1", "1 -1", "+a -b", "+1 -2 -3", "-1 +2", "+99999999999 -1"] {
            assert_eq!(parse_ahead_behind(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn diff_truncation_caps_lines_and_flags_it() {
        let text: String = (0..10).map(|i| format!("line {i}\n")).collect();
        let cut = truncate_diff(&text, 4);
        assert_eq!(cut.lines.len(), 4);
        assert!(cut.truncated);
        let whole = truncate_diff(&text, 10);
        assert_eq!(whole.lines.len(), 10);
        assert!(!whole.truncated);
        assert_eq!(truncate_diff("", 5), DiffText { lines: vec![], truncated: false });
        assert_eq!(truncate_diff("a\r\nb", 5).lines, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn binary_detection_looks_for_nul_bytes() {
        assert!(looks_binary(b"PNG\0\x01\x02"));
        assert!(!looks_binary("plain text \u{e9}".as_bytes()));
        assert!(!looks_binary(b""));
        let mut late = vec![b'a'; BINARY_SNIFF_BYTES];
        late.push(0);
        assert!(!looks_binary(&late));
    }

    #[test]
    fn diff_lines_are_classified_for_coloring() {
        assert_eq!(classify_diff_line("+added"), DiffLineKind::Added);
        assert_eq!(classify_diff_line("-removed"), DiffLineKind::Removed);
        assert_eq!(classify_diff_line("@@ -1 +1 @@"), DiffLineKind::Hunk);
        assert_eq!(classify_diff_line("+++ b/file"), DiffLineKind::Meta);
        assert_eq!(classify_diff_line("--- a/file"), DiffLineKind::Meta);
        assert_eq!(classify_diff_line("diff --git a/x b/x"), DiffLineKind::Meta);
        assert_eq!(classify_diff_line(" context"), DiffLineKind::Context);
        assert_eq!(classify_diff_line(""), DiffLineKind::Context);
    }

    #[test]
    fn relative_path_check_rejects_escapes() {
        assert!(is_safe_relative("a/b.txt"));
        assert!(!is_safe_relative("../x"));
        assert!(!is_safe_relative("/etc/passwd"));
        assert!(!is_safe_relative("a/../../x"));
        assert!(!is_safe_relative(""));
    }

    #[test]
    fn read_capped_stops_at_the_limit() {
        let data = vec![b'x'; 20000];
        let (buffer, cut) = read_capped(&data[..], 100);
        assert_eq!(buffer.len(), 100);
        assert!(cut);
        let (buffer, cut) = read_capped(&data[..], 30000);
        assert_eq!(buffer.len(), 20000);
        assert!(!cut);
    }

    fn git_available() -> bool {
        Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success())
    }

    fn unique_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("monkeyshell-git-changes-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }

    fn init_repo(tag: &str) -> PathBuf {
        let dir = unique_dir(tag);
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["config", "user.name", "Test"]);
        git(&dir, &["config", "user.email", "test@example.invalid"]);
        dir
    }

    fn find<'a>(snapshot: &'a StatusSnapshot, path: &str) -> &'a FileChange {
        snapshot.files.iter().find(|f| f.path == path).unwrap_or_else(|| panic!("{path} missing from {:?}", snapshot.files))
    }

    #[test]
    fn reading_a_repo_never_runs_the_fsmonitor_or_textconv_commands_its_config_names() {
        if !git_available() {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let dir = init_repo("hostile");
        let marker = dir.join("MARKER_RAN");
        let hook = dir.join("hook.sh");
        std::fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\nexit 0\n", marker.display())).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        git(&dir, &["config", "core.fsmonitor", hook.to_str().unwrap()]);
        git(&dir, &["config", "diff.evil.textconv", hook.to_str().unwrap()]);
        std::fs::write(dir.join(".gitattributes"), "*.txt diff=evil\n").unwrap();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "init"]);
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        let _ = std::fs::remove_file(&marker);

        let snapshot = load_status(Some(&dir)).unwrap();
        let change = find(&snapshot, "a.txt").clone();
        let _ = load_diff(&snapshot.root, &change).unwrap();

        assert!(!marker.exists(), "the repository config was allowed to run a command");
    }

    #[test]
    fn a_real_repo_reports_branch_files_and_diffs() {
        if !git_available() {
            return;
        }
        let dir = init_repo("real");
        std::fs::write(dir.join("tracked.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(dir.join("old name.txt"), "rename me\nsome stable content here\nmore\n").unwrap();
        std::fs::write(dir.join("doomed.txt"), "bye\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "init"]);

        std::fs::write(dir.join("tracked.txt"), "one\nTWO\nthree\nfour\n").unwrap();
        git(&dir, &["mv", "old name.txt", "new name.txt"]);
        std::fs::remove_file(dir.join("doomed.txt")).unwrap();
        std::fs::write(dir.join("staged.txt"), "fresh\n").unwrap();
        git(&dir, &["add", "staged.txt"]);
        std::fs::write(dir.join("caf\u{e9} \u{65e5}\u{672c}.txt"), "unicode\n").unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/inner.txt"), "inner\n").unwrap();

        let snapshot = load_status(Some(&dir.join("sub"))).unwrap();
        assert_eq!(snapshot.root, dir);
        assert_eq!(snapshot.branch.head, "main");
        assert_eq!(snapshot.branch.ahead_behind, None);

        let tracked = find(&snapshot, "tracked.txt");
        assert_eq!(tracked.status_label(), " M");
        let renamed = find(&snapshot, "new name.txt");
        assert_eq!(renamed.orig_path.as_deref(), Some("old name.txt"));
        assert_eq!(renamed.index, Some(ChangeKind::Renamed));
        assert_eq!(find(&snapshot, "doomed.txt").status_label(), " D");
        assert_eq!(find(&snapshot, "staged.txt").status_label(), "A ");
        assert!(find(&snapshot, "caf\u{e9} \u{65e5}\u{672c}.txt").untracked);
        assert!(find(&snapshot, "sub/").untracked);

        let diff = load_diff(&snapshot.root, tracked).unwrap();
        assert!(!diff.truncated);
        assert!(diff.lines.iter().any(|l| l == "-two"));
        assert!(diff.lines.iter().any(|l| l == "+TWO"));
        assert!(diff.lines.iter().any(|l| l == "+four"));
        assert!(diff.lines.iter().any(|l| l.starts_with("@@")));

        let staged = load_diff(&snapshot.root, find(&snapshot, "staged.txt")).unwrap();
        assert!(staged.lines.iter().any(|l| l == "+fresh"));

        let deleted = load_diff(&snapshot.root, find(&snapshot, "doomed.txt")).unwrap();
        assert!(deleted.lines.iter().any(|l| l == "-bye"));

        let untracked = load_diff(&snapshot.root, find(&snapshot, "caf\u{e9} \u{65e5}\u{672c}.txt")).unwrap();
        assert!(untracked.lines.iter().any(|l| l == "unicode"));

        let folder = load_diff(&snapshot.root, find(&snapshot, "sub/")).unwrap();
        assert!(folder.lines.iter().any(|l| l == "inner.txt"));

        let before_head = Command::new("git").arg("-C").arg(&dir).args(["status", "--porcelain"]).output().unwrap().stdout;
        let again = load_status(Some(&dir)).unwrap();
        assert_eq!(again.files.len(), snapshot.files.len());
        let after = Command::new("git").arg("-C").arg(&dir).args(["status", "--porcelain"]).output().unwrap().stdout;
        assert_eq!(before_head, after);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_with_staged_and_unstaged_edits_shows_both_sections() {
        if !git_available() {
            return;
        }
        let dir = init_repo("both");
        std::fs::write(dir.join("f.txt"), "a\nb\nc\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "init"]);
        std::fs::write(dir.join("f.txt"), "a\nB\nc\n").unwrap();
        git(&dir, &["add", "f.txt"]);
        std::fs::write(dir.join("f.txt"), "a\nB\nC\n").unwrap();

        let snapshot = load_status(Some(&dir)).unwrap();
        let change = find(&snapshot, "f.txt");
        assert_eq!(change.status_label(), "MM");
        let diff = load_diff(&snapshot.root, change).unwrap();
        assert!(diff.lines.iter().any(|l| l == "== Staged changes =="));
        assert!(diff.lines.iter().any(|l| l == "== Unstaged changes =="));
        assert!(diff.lines.iter().any(|l| l == "+B"));
        assert!(diff.lines.iter().any(|l| l == "+C"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_large_diff_is_truncated_with_a_flag() {
        if !git_available() {
            return;
        }
        let dir = init_repo("large");
        std::fs::write(dir.join("big.txt"), "x\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "init"]);
        let body: String = (0..(MAX_DIFF_LINES + 500)).map(|i| format!("line {i}\n")).collect();
        std::fs::write(dir.join("big.txt"), body).unwrap();
        let snapshot = load_status(Some(&dir)).unwrap();
        let diff = load_diff(&snapshot.root, find(&snapshot, "big.txt")).unwrap();
        assert_eq!(diff.lines.len(), MAX_DIFF_LINES);
        assert!(diff.truncated);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn binary_untracked_files_are_not_dumped() {
        if !git_available() {
            return;
        }
        let dir = init_repo("binary");
        std::fs::write(dir.join("seed.txt"), "s\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "init"]);
        std::fs::write(dir.join("blob.bin"), [0u8, 1, 2, 3, 0, 255]).unwrap();
        let snapshot = load_status(Some(&dir)).unwrap();
        let diff = load_diff(&snapshot.root, find(&snapshot, "blob.bin")).unwrap();
        assert_eq!(diff.lines.len(), 1);
        assert!(diff.lines[0].starts_with("Binary file"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_large_untracked_text_file_is_capped() {
        if !git_available() {
            return;
        }
        let dir = init_repo("bigfile");
        std::fs::write(dir.join("seed.txt"), "s\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "init"]);
        let body: String = (0..(MAX_DIFF_LINES * 2)).map(|i| format!("row {i}\n")).collect();
        std::fs::write(dir.join("long.txt"), body).unwrap();
        let snapshot = load_status(Some(&dir)).unwrap();
        let diff = load_diff(&snapshot.root, find(&snapshot, "long.txt")).unwrap();
        assert!(diff.truncated);
        assert!(diff.lines.len() <= MAX_DIFF_LINES + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_clean_repo_has_no_files() {
        if !git_available() {
            return;
        }
        let dir = init_repo("clean");
        let snapshot = load_status(Some(&dir)).unwrap();
        assert!(snapshot.files.is_empty());
        assert_eq!(snapshot.branch.head, "main");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_directory_that_is_not_a_repo_gives_a_clear_message() {
        if !git_available() {
            return;
        }
        let dir = unique_dir("norepo");
        let error = load_status(Some(&dir)).unwrap_err();
        assert!(matches!(error, ChangesError::NotARepo(_)), "{error:?}");
        assert!(error.to_string().contains("not inside a git repository"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_directory_or_no_directory_never_panics() {
        assert_eq!(load_status(None).unwrap_err(), ChangesError::NoDirectory);
        assert!(ChangesError::NoDirectory.to_string().contains("no known working directory"));
        let missing = std::env::temp_dir().join("monkeyshell-definitely-missing-dir-xyz");
        assert!(matches!(load_status(Some(&missing)), Err(ChangesError::NotARepo(_))));
    }

    #[test]
    fn a_corrupted_repo_reports_a_failure_instead_of_panicking() {
        if !git_available() {
            return;
        }
        let dir = init_repo("broken");
        std::fs::write(dir.join("f.txt"), "x\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "init"]);
        std::fs::write(dir.join(".git/index"), b"garbage-not-an-index").unwrap();
        let result = load_status(Some(&dir));
        assert!(result.is_err(), "{result:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_background_loader_delivers_a_result() {
        let rx = spawn_status(None);
        let result = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(result.unwrap_err(), ChangesError::NoDirectory);
    }
}
