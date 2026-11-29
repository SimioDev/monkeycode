use std::time::{SystemTime, UNIX_EPOCH};

use monkeyshell_config::Config;

fn unique_tmp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("monkeyshell_config_save_{tag}_{nanos}"))
}

#[test]
fn save_then_load_or_default_round_trips_a_default_config() {
    let dir = unique_tmp_dir("roundtrip_default");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("monkeyshell.toml");

    let config = Config::default();
    config.save(&path).expect("save should succeed");

    let loaded = Config::load_or_default(&path);
    assert_eq!(loaded, config);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn save_then_load_or_default_round_trips_a_selection_background_override() {
    let dir = unique_tmp_dir("roundtrip_selection");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("monkeyshell.toml");

    let config = Config {
        font_size: 21.0,
        colors: monkeyshell_config::Theme {
            background_opacity: 0.85,
            selection_background: Some(monkeyshell_vt::Rgb {
                r: 0x44,
                g: 0x47,
                b: 0x5a,
            }),
            ..Config::default().colors
        },
        ..Config::default()
    };
    config.save(&path).expect("save should succeed");

    let loaded = Config::load_or_default(&path);
    assert_eq!(loaded, config);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn save_then_load_or_default_round_trips_a_divider_color_override() {
    let dir = unique_tmp_dir("roundtrip_divider_color");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("monkeyshell.toml");

    let config = Config {
        colors: monkeyshell_config::Theme {
            divider_color: monkeyshell_vt::Rgb {
                r: 0x80,
                g: 0x80,
                b: 0x80,
            },
            ..Config::default().colors
        },
        ..Config::default()
    };
    config.save(&path).expect("save should succeed");

    let loaded = Config::load_or_default(&path);
    assert_eq!(loaded, config);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn save_then_load_or_default_round_trips_a_focus_border_color_override() {
    let dir = unique_tmp_dir("roundtrip_focus_border_color");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("monkeyshell.toml");

    let config = Config {
        colors: monkeyshell_config::Theme {
            focus_border_color: monkeyshell_vt::Rgb {
                r: 0x11,
                g: 0x22,
                b: 0x33,
            },
            ..Config::default().colors
        },
        ..Config::default()
    };
    config.save(&path).expect("save should succeed");

    let loaded = Config::load_or_default(&path);
    assert_eq!(loaded, config);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn save_creates_missing_parent_directories() {
    let root = unique_tmp_dir("creates_parents");
    let path = root.join("nested").join("deep").join("monkeyshell.toml");

    Config::default().save(&path).expect("save should succeed");
    assert!(path.exists());

    std::fs::remove_dir_all(&root).ok();
}

#[cfg(unix)]
#[test]
fn save_does_not_corrupt_an_existing_file_when_the_write_fails() {
    use std::os::unix::fs::PermissionsExt;

    let dir = unique_tmp_dir("write_failure");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("monkeyshell.toml");
    std::fs::write(&path, "original content, must survive").unwrap();

    let mut perms = std::fs::metadata(&dir).unwrap().permissions();
    perms.set_mode(0o555);
    std::fs::set_permissions(&dir, perms).unwrap();

    let result = Config::default().save(&path);

    let mut perms = std::fs::metadata(&dir).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&dir, perms).unwrap();

    assert!(
        result.is_err(),
        "save into a read-only directory should fail, not silently succeed \
         (if this runs as root, permission checks are bypassed and this \
         assertion is expected to fail — run the test suite as a regular user)"
    );

    let content = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        content, "original content, must survive",
        "a failed save must never touch the pre-existing file at `path`"
    );

    std::fs::remove_dir_all(&dir).ok();
}
