use std::time::{SystemTime, UNIX_EPOCH};

use monkeycode_config::Config;

fn unique_tmp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("monkeycode_config_profiles_{tag}_{nanos}"))
}

#[test]
fn profiles_dir_is_a_profiles_subdir_next_to_the_config_file() {
    let path = std::path::Path::new("/home/user/.config/monkeycode/monkeycode.toml");
    assert_eq!(
        monkeycode_config::profiles_dir(path),
        std::path::PathBuf::from("/home/user/.config/monkeycode/profiles")
    );
}

#[test]
fn profiles_dir_falls_back_to_a_relative_profiles_dir_for_a_bare_filename() {
    let path = std::path::Path::new("monkeycode.toml");
    assert_eq!(monkeycode_config::profiles_dir(path), std::path::PathBuf::from("profiles"));
}

#[test]
fn list_profiles_on_a_missing_directory_is_empty_not_an_error() {
    let dir = unique_tmp_dir("list_missing");
    assert!(monkeycode_config::list_profiles(&dir).is_empty());
}

#[test]
fn save_then_list_then_load_profile_round_trips() {
    let dir = unique_tmp_dir("roundtrip");
    let config = Config {
        font_size: 22.0,
        ..Config::default()
    };

    monkeycode_config::save_profile(&dir, "trabajo", &config).expect("save should succeed");

    assert_eq!(monkeycode_config::list_profiles(&dir), vec!["trabajo".to_string()]);

    let loaded = monkeycode_config::load_profile(&dir, "trabajo").expect("profile should load");
    assert_eq!(loaded.font_size, 22.0);
    assert_eq!(loaded.active_profile, None);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn save_profile_never_persists_the_active_profile_pointer() {
    let dir = unique_tmp_dir("no_self_pointer");
    let config = Config {
        active_profile: Some("some-other-profile".to_string()),
        ..Config::default()
    };

    monkeycode_config::save_profile(&dir, "personal", &config).expect("save should succeed");
    let loaded = monkeycode_config::load_profile(&dir, "personal").expect("profile should load");
    assert_eq!(loaded.active_profile, None);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn load_profile_returns_none_for_a_name_that_does_not_exist() {
    let dir = unique_tmp_dir("load_missing");
    assert!(monkeycode_config::load_profile(&dir, "ghost").is_none());
}

#[test]
fn list_profiles_is_sorted_and_ignores_non_toml_files() {
    let dir = unique_tmp_dir("sorted");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("zeta.toml"), "").unwrap();
    std::fs::write(dir.join("alpha.toml"), "").unwrap();
    std::fs::write(dir.join("notes.txt"), "").unwrap();

    assert_eq!(monkeycode_config::list_profiles(&dir), vec!["alpha".to_string(), "zeta".to_string()]);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn delete_profile_removes_the_file() {
    let dir = unique_tmp_dir("delete");
    monkeycode_config::save_profile(&dir, "trabajo", &Config::default()).unwrap();

    monkeycode_config::delete_profile(&dir, "trabajo").expect("delete should succeed");

    assert!(monkeycode_config::list_profiles(&dir).is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn delete_profile_on_a_name_that_does_not_exist_is_not_an_error() {
    let dir = unique_tmp_dir("delete_missing");
    monkeycode_config::delete_profile(&dir, "ghost").expect("deleting a missing profile is a no-op");
}

#[test]
fn rename_profile_moves_the_file_to_the_new_name() {
    let dir = unique_tmp_dir("rename");
    monkeycode_config::save_profile(&dir, "trabajo", &Config::default()).unwrap();

    monkeycode_config::rename_profile(&dir, "trabajo", "work").expect("rename should succeed");

    assert_eq!(monkeycode_config::list_profiles(&dir), vec!["work".to_string()]);
    assert!(monkeycode_config::load_profile(&dir, "trabajo").is_none());
    assert!(monkeycode_config::load_profile(&dir, "work").is_some());

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn rename_profile_refuses_to_overwrite_an_existing_profile() {
    let dir = unique_tmp_dir("rename_collision");
    monkeycode_config::save_profile(&dir, "trabajo", &Config::default()).unwrap();
    monkeycode_config::save_profile(&dir, "personal", &Config::default()).unwrap();

    let result = monkeycode_config::rename_profile(&dir, "trabajo", "personal");

    assert!(result.is_err());
    assert!(monkeycode_config::load_profile(&dir, "trabajo").is_some());
    assert!(monkeycode_config::load_profile(&dir, "personal").is_some());

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn sanitize_profile_name_rejects_path_traversal_and_empty_names() {
    assert!(monkeycode_config::sanitize_profile_name("").is_none());
    assert!(monkeycode_config::sanitize_profile_name("   ").is_none());
    assert!(monkeycode_config::sanitize_profile_name(".").is_none());
    assert!(monkeycode_config::sanitize_profile_name("..").is_none());
    assert!(monkeycode_config::sanitize_profile_name("../escape").is_none());
    assert!(monkeycode_config::sanitize_profile_name("a/b").is_none());
    assert_eq!(
        monkeycode_config::sanitize_profile_name(" trabajo ").unwrap(),
        "trabajo"
    );
}

#[test]
fn save_profile_rejects_an_invalid_name_instead_of_writing_outside_the_profiles_dir() {
    let dir = unique_tmp_dir("save_invalid_name");
    let result = monkeycode_config::save_profile(&dir, "../escape", &Config::default());
    assert!(result.is_err());
}

#[test]
fn active_profile_field_round_trips_through_save_and_load() {
    let dir = unique_tmp_dir("active_pointer");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("monkeycode.toml");

    let config = Config {
        active_profile: Some("trabajo".to_string()),
        ..Config::default()
    };
    config.save(&path).unwrap();

    let loaded = Config::load_or_default(&path);
    assert_eq!(loaded.active_profile, Some("trabajo".to_string()));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_config_file_without_the_active_profile_key_still_loads_with_none() {
    let path = std::path::Path::new("tests/fixtures/sample.toml");
    let cfg = Config::load_or_default(path);
    assert_eq!(cfg.active_profile, None);
}
