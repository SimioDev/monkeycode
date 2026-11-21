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
fn loads_valid_background_opacity_from_toml() {
    let path = std::env::temp_dir().join("monkeycode_config_valid_opacity_test.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\nbackground_opacity = 0.85\n",
    )
    .unwrap();
    let cfg = monkeycode_config::Config::load_or_default(&path);
    assert_eq!(cfg.colors.background_opacity, 0.85);
    std::fs::remove_file(&path).ok();
}

#[test]
fn missing_background_opacity_key_defaults_to_fully_opaque() {
    let cfg = monkeycode_config::Config::load_or_default(Path::new("tests/fixtures/sample.toml"));
    assert_eq!(cfg.colors.background_opacity, 1.0);
}

#[test]
fn nan_background_opacity_falls_back_to_default_not_nan() {
    let path = std::env::temp_dir().join("monkeycode_config_opacity_nan.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\nbackground_opacity = nan\n",
    )
    .unwrap();
    let cfg = monkeycode_config::Config::load_or_default(&path);
    assert!(
        !cfg.colors.background_opacity.is_nan(),
        "background_opacity must never be NaN, got {}",
        cfg.colors.background_opacity
    );
    assert_eq!(cfg.colors.background_opacity, 1.0);
    std::fs::remove_file(&path).ok();
}

#[test]
fn out_of_range_background_opacity_is_clamped_not_panicking() {
    let cases = [(1.5_f32, 1.0_f32), (-0.2_f32, 0.0_f32)];
    for (i, (input, expected)) in cases.iter().enumerate() {
        let path = std::env::temp_dir().join(format!("monkeycode_config_opacity_clamp_{i}.toml"));
        std::fs::write(
            &path,
            format!(
                "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\nbackground_opacity = {input}\n"
            ),
        )
        .unwrap();
        let cfg = monkeycode_config::Config::load_or_default(&path);
        assert_eq!(
            cfg.colors.background_opacity, *expected,
            "case {i}: input {input} should clamp to {expected}"
        );
        std::fs::remove_file(&path).ok();
    }
}

#[test]
fn malformed_toml_returns_default_instead_of_panicking() {
    let path = std::env::temp_dir().join("monkeycode_config_malformed_test.toml");
    std::fs::write(&path, "this is not : valid toml [[[").unwrap();
    let cfg = monkeycode_config::Config::load_or_default(&path);
    assert_eq!(cfg.font_family, "monospace");
    std::fs::remove_file(&path).ok();
}

#[test]
fn invalid_color_value_in_otherwise_valid_toml_returns_default_instead_of_panicking() {
    let cases = [
        // Wrong length.
        "font_family = \"x\"\n[colors]\nbackground = \"#abc\"\nforeground = \"#cdd6f4\"\n",
        // Non-hex digits, right length.
        "font_family = \"x\"\n[colors]\nbackground = \"#gggggg\"\nforeground = \"#cdd6f4\"\n",
        // Non-ASCII char: 6 bytes but 5 chars, would slice through the
        // middle of 'é' if byte-length were trusted without an ASCII check.
        "font_family = \"x\"\n[colors]\nbackground = \"#a\u{e9}bcd\"\nforeground = \"#cdd6f4\"\n",
        // Missing '#' prefix.
        "font_family = \"x\"\n[colors]\nbackground = \"1e1e2e\"\nforeground = \"#cdd6f4\"\n",
    ];

    for (i, toml) in cases.iter().enumerate() {
        let path = std::env::temp_dir().join(format!("monkeycode_config_bad_color_{i}.toml"));
        std::fs::write(&path, toml).unwrap();
        let cfg = monkeycode_config::Config::load_or_default(&path);
        assert_eq!(
            cfg,
            monkeycode_config::Config::default(),
            "case {i} ({toml:?}) should fall back to Config::default(), not panic or partially apply"
        );
        std::fs::remove_file(&path).ok();
    }
}
