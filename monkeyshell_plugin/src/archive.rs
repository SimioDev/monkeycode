use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const MAX_ENTRIES: usize = 200;
const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 20 * 1024 * 1024;
const SYMLINK_MODE: u32 = 0o120000;
const FILE_TYPE_MASK: u32 = 0o170000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveError {
    Io(String),
    Zip(String),
    UnsafePath(String),
    Symlink(String),
    TooManyEntries,
    TooLarge,
    MissingManifest,
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArchiveError::Io(message) => write!(f, "file error: {message}"),
            ArchiveError::Zip(message) => write!(f, "not a valid plugin archive: {message}"),
            ArchiveError::UnsafePath(path) => write!(f, "archive entry `{path}` would escape the plugin folder"),
            ArchiveError::Symlink(path) => write!(f, "archive entry `{path}` is a symbolic link"),
            ArchiveError::TooManyEntries => write!(f, "archive has more than {MAX_ENTRIES} entries"),
            ArchiveError::TooLarge => write!(f, "archive is larger than the allowed size"),
            ArchiveError::MissingManifest => write!(f, "archive does not contain a plugin.toml"),
        }
    }
}

impl std::error::Error for ArchiveError {}

impl From<io::Error> for ArchiveError {
    fn from(err: io::Error) -> Self {
        ArchiveError::Io(err.to_string())
    }
}

impl From<zip::result::ZipError> for ArchiveError {
    fn from(err: zip::result::ZipError) -> Self {
        ArchiveError::Zip(err.to_string())
    }
}

fn common_top_folder(names: &[PathBuf]) -> Option<PathBuf> {
    let first = names.first()?.components().next()?;
    let all_share = names.iter().all(|name| {
        let mut parts = name.components();
        parts.next() == Some(first) && parts.next().is_some()
    });
    all_share.then(|| PathBuf::from(first.as_os_str()))
}

pub fn extract(archive: &Path, dest: &Path) -> Result<(), ArchiveError> {
    let mut zip = ZipArchive::new(File::open(archive)?)?;
    if zip.len() > MAX_ENTRIES {
        return Err(ArchiveError::TooManyEntries);
    }
    let mut names = Vec::with_capacity(zip.len());
    let mut declared_total: u64 = 0;
    for index in 0..zip.len() {
        let entry = zip.by_index(index)?;
        let name = entry
            .enclosed_name()
            .ok_or_else(|| ArchiveError::UnsafePath(entry.name().to_string()))?;
        if entry.unix_mode().is_some_and(|mode| mode & FILE_TYPE_MASK == SYMLINK_MODE) {
            return Err(ArchiveError::Symlink(entry.name().to_string()));
        }
        if entry.size() > MAX_FILE_BYTES {
            return Err(ArchiveError::TooLarge);
        }
        declared_total = declared_total.saturating_add(entry.size());
        names.push(name);
    }
    if declared_total > MAX_TOTAL_BYTES {
        return Err(ArchiveError::TooLarge);
    }
    let strip = if names.iter().any(|name| name == Path::new("plugin.toml")) {
        None
    } else {
        common_top_folder(&names)
    };

    fs::create_dir_all(dest)?;
    let mut written_total: u64 = 0;
    for (index, name) in names.into_iter().enumerate() {
        let mut entry = zip.by_index(index)?;
        let relative = match &strip {
            Some(prefix) => name.strip_prefix(prefix).map(Path::to_path_buf).unwrap_or(name),
            None => name,
        };
        if relative.as_os_str().is_empty() {
            continue;
        }
        let target = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut limited = (&mut entry).take(MAX_FILE_BYTES + 1);
        let mut out = File::create(&target)?;
        let copied = io::copy(&mut limited, &mut out)?;
        out.flush()?;
        written_total += copied;
        if copied > MAX_FILE_BYTES || written_total > MAX_TOTAL_BYTES {
            return Err(ArchiveError::TooLarge);
        }
        let executable = entry.unix_mode().is_some_and(|mode| mode & 0o111 != 0);
        fs::set_permissions(&target, fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }))?;
    }
    if !dest.join("plugin.toml").is_file() {
        return Err(ArchiveError::MissingManifest);
    }
    Ok(())
}

fn collect_files(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) -> Result<(), ArchiveError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            collect_files(&path, base, out)?;
        } else if let Ok(relative) = path.strip_prefix(base) {
            out.push(relative.to_path_buf());
        }
    }
    Ok(())
}

pub fn list_plugin_files(dir: &Path) -> Result<Vec<PathBuf>, ArchiveError> {
    let mut files = Vec::new();
    collect_files(dir, dir, &mut files)?;
    files.sort();
    Ok(files)
}

pub fn pack(plugin_dir: &Path, out: &Path) -> Result<(), ArchiveError> {
    let files = list_plugin_files(plugin_dir)?;
    let mut writer = ZipWriter::new(File::create(out)?);
    for relative in files {
        let source = plugin_dir.join(&relative);
        let executable = fs::metadata(&source)?.permissions().mode() & 0o111 != 0;
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(if executable { 0o755 } else { 0o644 });
        writer.start_file(relative.to_string_lossy().replace('\\', "/"), options)?;
        let mut contents = Vec::new();
        File::open(&source)?.read_to_end(&mut contents)?;
        writer.write_all(&contents)?;
    }
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn make_zip(path: &Path, entries: &[(&str, &[u8], u32)]) {
        let mut writer = ZipWriter::new(File::create(path).unwrap());
        for (name, data, mode) in entries {
            let options = SimpleFileOptions::default().unix_permissions(*mode);
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn pack_then_extract_round_trips_files_and_the_executable_bit() {
        let tmp = tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(src.join("lib")).unwrap();
        fs::write(src.join("plugin.toml"), "id = \"a\"").unwrap();
        fs::write(src.join("run.sh"), "#!/bin/sh\necho hi\n").unwrap();
        fs::set_permissions(src.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(src.join("lib/data.txt"), "data").unwrap();

        let archive = tmp.path().join("a.mcplugin");
        pack(&src, &archive).unwrap();
        let out = tmp.path().join("out");
        extract(&archive, &out).unwrap();

        assert_eq!(fs::read_to_string(out.join("plugin.toml")).unwrap(), "id = \"a\"");
        assert_eq!(fs::read_to_string(out.join("lib/data.txt")).unwrap(), "data");
        let mode = fs::metadata(out.join("run.sh")).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "scripts must stay executable");
        let plain = fs::metadata(out.join("plugin.toml")).unwrap().permissions().mode();
        assert_eq!(plain & 0o111, 0);
    }

    #[test]
    fn a_single_top_level_folder_is_stripped() {
        let tmp = tempdir().unwrap();
        let archive = tmp.path().join("a.zip");
        make_zip(&archive, &[("my-plugin/plugin.toml", b"x", 0o644), ("my-plugin/run.sh", b"y", 0o755)]);
        let out = tmp.path().join("out");
        extract(&archive, &out).unwrap();
        assert!(out.join("plugin.toml").is_file());
        assert!(out.join("run.sh").is_file());
    }

    #[test]
    fn entries_that_escape_the_destination_are_rejected_and_write_nothing_outside() {
        let tmp = tempdir().unwrap();
        let archive = tmp.path().join("evil.zip");
        make_zip(&archive, &[("plugin.toml", b"x", 0o644), ("../escaped.txt", b"pwn", 0o644)]);
        let out = tmp.path().join("out");
        assert!(matches!(extract(&archive, &out), Err(ArchiveError::UnsafePath(_))));
        assert!(!tmp.path().join("escaped.txt").exists());

        let absolute = tmp.path().join("abs.zip");
        make_zip(&absolute, &[("/tmp/absolute-escape", b"pwn", 0o644)]);
        assert!(matches!(extract(&absolute, &tmp.path().join("out2")), Err(ArchiveError::UnsafePath(_))));
    }

    #[test]
    fn symbolic_links_are_rejected() {
        let tmp = tempdir().unwrap();
        let archive = tmp.path().join("link.zip");
        let mut writer = ZipWriter::new(File::create(&archive).unwrap());
        writer.start_file("plugin.toml", SimpleFileOptions::default()).unwrap();
        writer.write_all(b"x").unwrap();
        writer.add_symlink("evil", "/etc/passwd", SimpleFileOptions::default()).unwrap();
        writer.finish().unwrap();
        assert!(matches!(extract(&archive, &tmp.path().join("out")), Err(ArchiveError::Symlink(_))));
    }

    #[test]
    fn an_archive_without_a_manifest_is_rejected() {
        let tmp = tempdir().unwrap();
        let archive = tmp.path().join("nomanifest.zip");
        make_zip(&archive, &[("run.sh", b"x", 0o755)]);
        assert_eq!(extract(&archive, &tmp.path().join("out")), Err(ArchiveError::MissingManifest));
    }

    #[test]
    fn size_and_entry_limits_are_enforced() {
        let tmp = tempdir().unwrap();
        let big = tmp.path().join("big.zip");
        let payload = vec![0u8; (MAX_FILE_BYTES + 1) as usize];
        make_zip(&big, &[("plugin.toml", b"x", 0o644), ("blob", &payload, 0o644)]);
        assert_eq!(extract(&big, &tmp.path().join("o1")), Err(ArchiveError::TooLarge));

        let many = tmp.path().join("many.zip");
        let names: Vec<String> = (0..=MAX_ENTRIES).map(|i| format!("f{i}")).collect();
        let entries: Vec<(&str, &[u8], u32)> = names.iter().map(|n| (n.as_str(), &b"x"[..], 0o644)).collect();
        make_zip(&many, &entries);
        assert_eq!(extract(&many, &tmp.path().join("o2")), Err(ArchiveError::TooManyEntries));
    }

    #[test]
    fn garbage_that_is_not_a_zip_is_a_readable_error_not_a_panic() {
        let tmp = tempdir().unwrap();
        let junk = tmp.path().join("junk.mcplugin");
        fs::write(&junk, b"this is not a zip").unwrap();
        assert!(matches!(extract(&junk, &tmp.path().join("out")), Err(ArchiveError::Zip(_))));
        assert!(matches!(
            extract(&tmp.path().join("missing.zip"), &tmp.path().join("out")),
            Err(ArchiveError::Io(_))
        ));
    }
}
