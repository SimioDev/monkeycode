use std::path::Path;

#[test]
fn loads_valid_toml() {
    let cfg = monkeycode_config::Config::load_or_default(Path::new("tests/fixtures/sample.toml"));
    assert_eq!(cfg.font_family, "JetBrains Mono");
    assert_eq!(cfg.font_size, 14.0);
    assert_eq!(
        cfg.colors.background,
        monkeycode_vt::Rgb {
            r: 0x1e,
            g: 0x1e,
            b: 0x2e
        }
    );
    assert_eq!(
        cfg.colors.foreground,
        monkeycode_vt::Rgb {
            r: 0xcd,
            g: 0xd6,
            b: 0xf4
        }
    );
}

#[test]
fn missing_file_returns_default() {
    let cfg =
        monkeycode_config::Config::load_or_default(Path::new("tests/fixtures/does-not-exist.toml"));
    assert_eq!(cfg.font_family, "monospace");
    assert_eq!(cfg.font_size, 13.0);
}

#[test]
fn malformed_toml_returns_default_instead_of_panicking() {
    let path = std::env::temp_dir().join("monkeycode_config_malformed_test.toml");
    std::fs::write(&path, "this is not : valid toml [[[").unwrap();
    let cfg = monkeycode_config::Config::load_or_default(&path);
    assert_eq!(cfg.font_family, "monospace");
    std::fs::remove_file(&path).ok();
}
