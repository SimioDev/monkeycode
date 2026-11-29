use std::path::Path;

#[test]
fn loads_valid_toml() {
    let cfg = monkeyshell_config::Config::load_or_default(Path::new("tests/fixtures/sample.toml"));
    assert_eq!(cfg.font_family, "JetBrains Mono");
    assert_eq!(cfg.font_size, 14.0);
    assert_eq!(
        cfg.colors.background,
        monkeyshell_vt::Rgb {
            r: 0x1e,
            g: 0x1e,
            b: 0x2e
        }
    );
    assert_eq!(
        cfg.colors.foreground,
        monkeyshell_vt::Rgb {
            r: 0xcd,
            g: 0xd6,
            b: 0xf4
        }
    );
}

#[test]
fn missing_file_returns_default() {
    let cfg =
        monkeyshell_config::Config::load_or_default(Path::new("tests/fixtures/does-not-exist.toml"));
    assert_eq!(cfg.font_family, "JetBrainsMono Nerd Font Mono");
    assert_eq!(cfg.font_size, 13.0);
}

#[test]
fn loads_valid_background_opacity_from_toml() {
    let path = std::env::temp_dir().join("monkeyshell_config_valid_opacity_test.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\nbackground_opacity = 0.85\n",
    )
    .unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
    assert_eq!(cfg.colors.background_opacity, 0.85);
    std::fs::remove_file(&path).ok();
}

#[test]
fn missing_background_opacity_key_defaults_to_fully_opaque() {
    let cfg = monkeyshell_config::Config::load_or_default(Path::new("tests/fixtures/sample.toml"));
    assert_eq!(cfg.colors.background_opacity, 1.0);
}

#[test]
fn nan_background_opacity_falls_back_to_default_not_nan() {
    let path = std::env::temp_dir().join("monkeyshell_config_opacity_nan.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\nbackground_opacity = nan\n",
    )
    .unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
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
        let path = std::env::temp_dir().join(format!("monkeyshell_config_opacity_clamp_{i}.toml"));
        std::fs::write(
            &path,
            format!(
                "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\nbackground_opacity = {input}\n"
            ),
        )
        .unwrap();
        let cfg = monkeyshell_config::Config::load_or_default(&path);
        assert_eq!(
            cfg.colors.background_opacity, *expected,
            "case {i}: input {input} should clamp to {expected}"
        );
        std::fs::remove_file(&path).ok();
    }
}

#[test]
fn zero_font_size_falls_back_to_a_sane_minimum() {
    let path = std::env::temp_dir().join("monkeyshell_config_font_size_zero.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\nfont_size = 0.0\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\n",
    )
    .unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
    assert!(cfg.font_size.is_finite());
    assert!(
        (4.0..=200.0).contains(&cfg.font_size),
        "font_size {} would still panic cosmic-text's Metrics (line_height == 0.0)",
        cfg.font_size
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn tiny_font_size_is_clamped_instead_of_blowing_up_the_grid() {
    let path = std::env::temp_dir().join("monkeyshell_config_font_size_tiny.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\nfont_size = 0.01\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\n",
    )
    .unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
    assert!(cfg.font_size.is_finite());
    assert!(
        cfg.font_size >= 4.0,
        "font_size {} would still saturate size_to_grid's row/col count to u16::MAX",
        cfg.font_size
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn nan_font_size_falls_back_to_default_not_nan() {
    let path = std::env::temp_dir().join("monkeyshell_config_font_size_nan.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\nfont_size = nan\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\n",
    )
    .unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
    assert!(!cfg.font_size.is_nan());
    assert_eq!(cfg.font_size, 13.0);
    std::fs::remove_file(&path).ok();
}

#[test]
fn sane_font_size_passes_through_unchanged() {
    let path = std::env::temp_dir().join("monkeyshell_config_font_size_sane.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\nfont_size = 18.0\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\n",
    )
    .unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
    assert_eq!(cfg.font_size, 18.0);
    std::fs::remove_file(&path).ok();
}

#[test]
fn malformed_toml_returns_default_instead_of_panicking() {
    let path = std::env::temp_dir().join("monkeyshell_config_malformed_test.toml");
    std::fs::write(&path, "this is not : valid toml [[[").unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
    assert_eq!(cfg.font_family, "JetBrainsMono Nerd Font Mono");
    std::fs::remove_file(&path).ok();
}

#[test]
fn default_theme_matches_the_ghostty_palette_cited_in_the_plan() {
    let cfg = monkeyshell_config::Config::default();
    assert_eq!(
        cfg.colors.background,
        monkeyshell_vt::Rgb {
            r: 0x28,
            g: 0x2c,
            b: 0x34
        }
    );
    assert_eq!(
        cfg.colors.foreground,
        monkeyshell_vt::Rgb {
            r: 0xff,
            g: 0xff,
            b: 0xff
        }
    );
    assert_eq!(cfg.colors.selection_background, None);
    assert_eq!(cfg.font_family, "JetBrainsMono Nerd Font Mono");
}

#[test]
fn default_divider_color_is_a_subtle_gray() {
    let cfg = monkeyshell_config::Config::default();
    assert_eq!(
        cfg.colors.divider_color,
        monkeyshell_vt::Rgb {
            r: 0x3a,
            g: 0x3a,
            b: 0x3a
        }
    );
}

#[test]
fn missing_divider_color_key_falls_back_to_the_default() {
    let cfg = monkeyshell_config::Config::load_or_default(Path::new("tests/fixtures/sample.toml"));
    assert_eq!(cfg.colors.divider_color, monkeyshell_config::Config::default().colors.divider_color);
}

#[test]
fn custom_divider_color_round_trips_from_toml() {
    let path = std::env::temp_dir().join("monkeyshell_config_divider_color_test.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\ndivider_color = \"#808080\"\n",
    )
    .unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
    assert_eq!(
        cfg.colors.divider_color,
        monkeyshell_vt::Rgb {
            r: 0x80,
            g: 0x80,
            b: 0x80
        }
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn default_focus_border_color_has_real_contrast_against_the_divider_color() {
    let cfg = monkeyshell_config::Config::default();
    assert_eq!(
        cfg.colors.focus_border_color,
        monkeyshell_vt::Rgb {
            r: 0x5e,
            g: 0x9e,
            b: 0xff
        }
    );
    assert_ne!(cfg.colors.focus_border_color, cfg.colors.divider_color);
}

#[test]
fn missing_focus_border_color_key_falls_back_to_the_default() {
    let cfg = monkeyshell_config::Config::load_or_default(Path::new("tests/fixtures/sample.toml"));
    assert_eq!(
        cfg.colors.focus_border_color,
        monkeyshell_config::Config::default().colors.focus_border_color
    );
}

#[test]
fn custom_focus_border_color_round_trips_from_toml() {
    let path = std::env::temp_dir().join("monkeyshell_config_focus_border_color_test.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\nfocus_border_color = \"#ff8000\"\n",
    )
    .unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
    assert_eq!(
        cfg.colors.focus_border_color,
        monkeyshell_vt::Rgb {
            r: 0xff,
            g: 0x80,
            b: 0x00
        }
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn selection_background_round_trips_through_toml_when_set() {
    let path = std::env::temp_dir().join("monkeyshell_config_selection_bg_set.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\nselection_background = \"#44475a\"\n",
    )
    .unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
    assert_eq!(
        cfg.colors.selection_background,
        Some(monkeyshell_vt::Rgb {
            r: 0x44,
            g: 0x47,
            b: 0x5a
        })
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn missing_selection_background_defaults_to_none() {
    let cfg = monkeyshell_config::Config::load_or_default(Path::new("tests/fixtures/sample.toml"));
    assert_eq!(cfg.colors.selection_background, None);
}

#[test]
fn invalid_selection_background_falls_back_to_default_instead_of_panicking() {
    let path = std::env::temp_dir().join("monkeyshell_config_selection_bg_invalid.toml");
    std::fs::write(
        &path,
        "font_family = \"x\"\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\nselection_background = \"nope\"\n",
    )
    .unwrap();
    let cfg = monkeyshell_config::Config::load_or_default(&path);
    assert_eq!(cfg, monkeyshell_config::Config::default());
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
        let path = std::env::temp_dir().join(format!("monkeyshell_config_bad_color_{i}.toml"));
        std::fs::write(&path, toml).unwrap();
        let cfg = monkeyshell_config::Config::load_or_default(&path);
        assert_eq!(
            cfg,
            monkeyshell_config::Config::default(),
            "case {i} ({toml:?}) should fall back to Config::default(), not panic or partially apply"
        );
        std::fs::remove_file(&path).ok();
    }
}
