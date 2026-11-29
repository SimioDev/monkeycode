use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use monkeyshell_vt::{
    KITTY_FLAG_REPORT_ALL_KEYS, KITTY_FLAG_REPORT_ALTERNATE_KEYS, KITTY_FLAG_REPORT_ASSOCIATED_TEXT,
    KITTY_FLAG_REPORT_EVENT_TYPES,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KittyEventType {
    Press,
    Repeat,
    Release,
}

impl KittyEventType {
    fn code(self) -> u8 {
        match self {
            KittyEventType::Press => 1,
            KittyEventType::Repeat => 2,
            KittyEventType::Release => 3,
        }
    }
}

enum KittyNavForm {
    Letter(u8),
    Tilde(u16),
}

fn kitty_special_key_code(named: &NamedKey) -> Option<u32> {
    match named {
        NamedKey::Escape => Some(27),
        NamedKey::Enter => Some(13),
        NamedKey::Tab => Some(9),
        NamedKey::Backspace => Some(127),
        _ => None,
    }
}

fn kitty_nav_form(named: &NamedKey) -> Option<KittyNavForm> {
    match named {
        NamedKey::ArrowUp => Some(KittyNavForm::Letter(b'A')),
        NamedKey::ArrowDown => Some(KittyNavForm::Letter(b'B')),
        NamedKey::ArrowRight => Some(KittyNavForm::Letter(b'C')),
        NamedKey::ArrowLeft => Some(KittyNavForm::Letter(b'D')),
        NamedKey::Home => Some(KittyNavForm::Letter(b'H')),
        NamedKey::End => Some(KittyNavForm::Letter(b'F')),
        NamedKey::Delete => Some(KittyNavForm::Tilde(3)),
        NamedKey::PageUp => Some(KittyNavForm::Tilde(5)),
        NamedKey::PageDown => Some(KittyNavForm::Tilde(6)),
        _ => None,
    }
}

fn kitty_modifier_value(modifiers: ModifiersState) -> u16 {
    let mut bits: u16 = 0;
    if modifiers.shift_key() {
        bits |= 1;
    }
    if modifiers.alt_key() {
        bits |= 2;
    }
    if modifiers.control_key() {
        bits |= 4;
    }
    if modifiers.super_key() {
        bits |= 8;
    }
    1 + bits
}

fn kitty_codepoint_without_modifiers(event: &winit::event::KeyEvent) -> Option<u32> {
    match event.key_without_modifiers() {
        Key::Character(s) => s.chars().next().map(|c| c as u32),
        _ => None,
    }
}

// Maps a physical key to the codepoint it produces on a reference US/ANSI
// QWERTY layout, independent of the keyboard's actual active layout. This is
// the "base layout key" the kitty keyboard protocol's alternate-key reporting
// (flag 4) asks for. The protocol's other alternate field, the layout's
// actual shifted-key, is deliberately left unset: winit exposes no API to
// query what the *active* layout produces for Shift+<physical key> without
// that modifier currently held, and guessing via a hardcoded US-layout shift
// table would be actively wrong on non-US layouts, not just incomplete.
fn kitty_base_layout_codepoint(physical_key: PhysicalKey) -> Option<u32> {
    let PhysicalKey::Code(code) = physical_key else {
        return None;
    };
    let c = match code {
        KeyCode::KeyA => 'a',
        KeyCode::KeyB => 'b',
        KeyCode::KeyC => 'c',
        KeyCode::KeyD => 'd',
        KeyCode::KeyE => 'e',
        KeyCode::KeyF => 'f',
        KeyCode::KeyG => 'g',
        KeyCode::KeyH => 'h',
        KeyCode::KeyI => 'i',
        KeyCode::KeyJ => 'j',
        KeyCode::KeyK => 'k',
        KeyCode::KeyL => 'l',
        KeyCode::KeyM => 'm',
        KeyCode::KeyN => 'n',
        KeyCode::KeyO => 'o',
        KeyCode::KeyP => 'p',
        KeyCode::KeyQ => 'q',
        KeyCode::KeyR => 'r',
        KeyCode::KeyS => 's',
        KeyCode::KeyT => 't',
        KeyCode::KeyU => 'u',
        KeyCode::KeyV => 'v',
        KeyCode::KeyW => 'w',
        KeyCode::KeyX => 'x',
        KeyCode::KeyY => 'y',
        KeyCode::KeyZ => 'z',
        KeyCode::Digit0 => '0',
        KeyCode::Digit1 => '1',
        KeyCode::Digit2 => '2',
        KeyCode::Digit3 => '3',
        KeyCode::Digit4 => '4',
        KeyCode::Digit5 => '5',
        KeyCode::Digit6 => '6',
        KeyCode::Digit7 => '7',
        KeyCode::Digit8 => '8',
        KeyCode::Digit9 => '9',
        KeyCode::Backquote => '`',
        KeyCode::Minus => '-',
        KeyCode::Equal => '=',
        KeyCode::BracketLeft => '[',
        KeyCode::BracketRight => ']',
        KeyCode::Backslash => '\\',
        KeyCode::Semicolon => ';',
        KeyCode::Quote => '\'',
        KeyCode::Comma => ',',
        KeyCode::Period => '.',
        KeyCode::Slash => '/',
        _ => return None,
    };
    Some(c as u32)
}

fn kitty_text_codepoints_param(text: &str) -> String {
    text.chars().map(|c| (c as u32).to_string()).collect::<Vec<_>>().join(":")
}

#[allow(clippy::too_many_arguments)]
fn kitty_u_sequence(
    code: u32,
    base_layout_code: Option<u32>,
    mods_value: u16,
    report_events: bool,
    event_type: KittyEventType,
    needs_params: bool,
    associated_text: Option<&str>,
) -> Vec<u8> {
    let code_param = match base_layout_code {
        Some(base) => format!("{code}::{base}"),
        None => code.to_string(),
    };
    let text_param = associated_text
        .filter(|t| !t.is_empty())
        .map(|t| format!(";{}", kitty_text_codepoints_param(t)))
        .unwrap_or_default();

    if !needs_params && text_param.is_empty() {
        return format!("\x1b[{code_param}u").into_bytes();
    }
    if report_events {
        format!("\x1b[{code_param};{mods_value}:{}{text_param}u", event_type.code()).into_bytes()
    } else {
        format!("\x1b[{code_param};{mods_value}{text_param}u").into_bytes()
    }
}

fn kitty_nav_sequence(
    form: KittyNavForm,
    mods_value: u16,
    report_events: bool,
    event_type: KittyEventType,
    needs_params: bool,
) -> Vec<u8> {
    match form {
        KittyNavForm::Letter(final_byte) => {
            if !needs_params {
                return vec![0x1b, b'[', final_byte];
            }
            let params = if report_events {
                format!("1;{mods_value}:{}", event_type.code())
            } else {
                format!("1;{mods_value}")
            };
            format!("\x1b[{params}{}", final_byte as char).into_bytes()
        }
        KittyNavForm::Tilde(number) => {
            if !needs_params {
                return format!("\x1b[{number}~").into_bytes();
            }
            let params = if report_events {
                format!("{number};{mods_value}:{}", event_type.code())
            } else {
                format!("{number};{mods_value}")
            };
            format!("\x1b[{params}~").into_bytes()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn kitty_encode_key(
    key: &Key,
    physical_key: PhysicalKey,
    codepoint_without_modifiers: Option<u32>,
    text: Option<&str>,
    modifiers: ModifiersState,
    flags: u8,
    event_type: KittyEventType,
) -> Option<Vec<u8>> {
    let report_events = flags & KITTY_FLAG_REPORT_EVENT_TYPES != 0;
    let escalate_special = flags != 0;
    let mods_value = kitty_modifier_value(modifiers);
    let needs_params = mods_value != 1 || report_events;

    if let Key::Named(named) = key {
        if let Some(code) = kitty_special_key_code(named) {
            if !escalate_special {
                return None;
            }
            return Some(kitty_u_sequence(code, None, mods_value, report_events, event_type, needs_params, None));
        }
        if let Some(form) = kitty_nav_form(named) {
            if !escalate_special {
                return None;
            }
            return Some(kitty_nav_sequence(form, mods_value, report_events, event_type, needs_params));
        }
    }

    if flags & KITTY_FLAG_REPORT_ALL_KEYS == 0 {
        return None;
    }
    let codepoint = codepoint_without_modifiers?;
    let base_layout_code = (flags & KITTY_FLAG_REPORT_ALTERNATE_KEYS != 0)
        .then(|| kitty_base_layout_codepoint(physical_key))
        .flatten()
        .filter(|&base| base != codepoint);
    let associated_text = (flags & KITTY_FLAG_REPORT_ASSOCIATED_TEXT != 0
        && event_type != KittyEventType::Release)
        .then_some(text)
        .flatten();
    Some(kitty_u_sequence(
        codepoint,
        base_layout_code,
        mods_value,
        report_events,
        event_type,
        needs_params,
        associated_text,
    ))
}

pub(crate) fn kitty_key_event_to_bytes(
    event: &winit::event::KeyEvent,
    modifiers: ModifiersState,
    flags: u8,
    event_type: KittyEventType,
) -> Option<Vec<u8>> {
    kitty_encode_key(
        &event.logical_key,
        event.physical_key,
        kitty_codepoint_without_modifiers(event),
        event.text.as_deref(),
        modifiers,
        flags,
        event_type,
    )
}

#[cfg(test)]
mod kitty_keyboard_tests {
    use super::*;
    use monkeyshell_vt::KITTY_FLAG_DISAMBIGUATE;

    fn character(c: char) -> Key {
        Key::Character(winit::keyboard::SmolStr::new(c.to_string()))
    }

    #[test]
    fn modifier_value_with_no_modifiers_is_one() {
        assert_eq!(kitty_modifier_value(ModifiersState::empty()), 1);
    }

    #[test]
    fn modifier_value_matches_the_one_plus_bitmask_formula() {
        assert_eq!(kitty_modifier_value(ModifiersState::SHIFT), 2);
        assert_eq!(kitty_modifier_value(ModifiersState::ALT), 3);
        assert_eq!(kitty_modifier_value(ModifiersState::CONTROL), 5);
        assert_eq!(kitty_modifier_value(ModifiersState::SUPER), 9);
        assert_eq!(
            kitty_modifier_value(ModifiersState::SHIFT | ModifiersState::CONTROL),
            6
        );
    }

    #[test]
    fn flags_zero_never_escalates_any_key_regardless_of_modifiers() {
        assert_eq!(
            kitty_encode_key(
                &Key::Named(NamedKey::Escape), PhysicalKey::Code(KeyCode::KeyA),
                None, None,
                ModifiersState::empty(),
                0,
                KittyEventType::Press
            ),
            None
        );
        assert_eq!(
            kitty_encode_key(
                &Key::Named(NamedKey::Enter), PhysicalKey::Code(KeyCode::KeyA),
                None, None,
                ModifiersState::CONTROL,
                0,
                KittyEventType::Press
            ),
            None
        );
        assert_eq!(
            kitty_encode_key(
                &Key::Named(NamedKey::ArrowUp), PhysicalKey::Code(KeyCode::KeyA),
                None, None,
                ModifiersState::SHIFT,
                0,
                KittyEventType::Press
            ),
            None
        );
        assert_eq!(
            kitty_encode_key(&character('a'), PhysicalKey::Code(KeyCode::KeyA), Some('a' as u32), None, ModifiersState::empty(), 0, KittyEventType::Press),
            None
        );
    }

    #[test]
    fn disambiguate_flag_escalates_escape_enter_tab_backspace_even_unmodified() {
        let flags = KITTY_FLAG_DISAMBIGUATE;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Escape), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[27u".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Enter), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[13u".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Tab), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[9u".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Backspace), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[127u".to_vec())
        );
    }

    #[test]
    fn disambiguate_flag_adds_modifiers_to_special_keys() {
        let flags = KITTY_FLAG_DISAMBIGUATE;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Enter), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::CONTROL, flags, KittyEventType::Press),
            Some(b"\x1b[13;5u".to_vec())
        );
    }

    #[test]
    fn nav_keys_stay_bare_legacy_bytes_when_unmodified_even_with_flags_active() {
        let flags = KITTY_FLAG_DISAMBIGUATE;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowUp), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Home), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[H".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Delete), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[3~".to_vec())
        );
    }

    #[test]
    fn nav_keys_gain_a_modifier_parameter_when_modified() {
        let flags = KITTY_FLAG_DISAMBIGUATE;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowUp), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::CONTROL, flags, KittyEventType::Press),
            Some(b"\x1b[1;5A".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowLeft), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::SHIFT, flags, KittyEventType::Press),
            Some(b"\x1b[1;2D".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Delete), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::SHIFT, flags, KittyEventType::Press),
            Some(b"\x1b[3;2~".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::PageDown), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::ALT, flags, KittyEventType::Press),
            Some(b"\x1b[6;3~".to_vec())
        );
    }

    #[test]
    fn report_event_types_always_shows_the_modifier_field_even_unmodified() {
        let flags = KITTY_FLAG_DISAMBIGUATE | KITTY_FLAG_REPORT_EVENT_TYPES;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::Enter), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[13;1:1u".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowUp), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Release),
            Some(b"\x1b[1;1:3A".to_vec())
        );
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowUp), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Repeat),
            Some(b"\x1b[1;1:2A".to_vec())
        );
    }

    #[test]
    fn report_event_types_alone_escalates_nav_and_special_keys_without_disambiguate() {
        let flags = KITTY_FLAG_REPORT_EVENT_TYPES;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::ArrowDown), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Release),
            Some(b"\x1b[1;1:3B".to_vec())
        );
    }

    #[test]
    fn plain_characters_stay_legacy_unless_report_all_keys_is_set() {
        assert_eq!(
            kitty_encode_key(&character('a'), PhysicalKey::Code(KeyCode::KeyA), Some('a' as u32), None, ModifiersState::empty(), KITTY_FLAG_DISAMBIGUATE, KittyEventType::Press),
            None
        );
        assert_eq!(
            kitty_encode_key(&character('a'), PhysicalKey::Code(KeyCode::KeyA), Some('a' as u32), None, ModifiersState::empty(), KITTY_FLAG_REPORT_EVENT_TYPES, KittyEventType::Press),
            None
        );
    }

    #[test]
    fn report_all_keys_encodes_plain_characters_as_csi_u() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(&character('a'), PhysicalKey::Code(KeyCode::KeyA), Some('a' as u32), None, ModifiersState::empty(), flags, KittyEventType::Press),
            Some(b"\x1b[97u".to_vec())
        );
    }

    #[test]
    fn report_all_keys_uses_the_unshifted_lowercase_codepoint() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                None,
                ModifiersState::SHIFT | ModifiersState::CONTROL,
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[97;6u".to_vec())
        );
    }

    #[test]
    fn kitty_base_layout_codepoint_maps_the_main_cluster_to_us_qwerty() {
        assert_eq!(kitty_base_layout_codepoint(PhysicalKey::Code(KeyCode::KeyA)), Some('a' as u32));
        assert_eq!(kitty_base_layout_codepoint(PhysicalKey::Code(KeyCode::KeyZ)), Some('z' as u32));
        assert_eq!(kitty_base_layout_codepoint(PhysicalKey::Code(KeyCode::Digit1)), Some('1' as u32));
        assert_eq!(kitty_base_layout_codepoint(PhysicalKey::Code(KeyCode::Semicolon)), Some(';' as u32));
        assert_eq!(kitty_base_layout_codepoint(PhysicalKey::Code(KeyCode::F1)), None);
        assert_eq!(
            kitty_base_layout_codepoint(PhysicalKey::Unidentified(
                winit::keyboard::NativeKeyCode::Unidentified
            )),
            None
        );
    }

    #[test]
    fn report_alternate_keys_includes_the_base_layout_code_when_it_differs() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS | KITTY_FLAG_REPORT_ALTERNATE_KEYS;
        // A non-US layout where the physical "E" key produces 'é' (233):
        // base layout key (US QWERTY) for that physical key is 'e' (101).
        assert_eq!(
            kitty_encode_key(
                &character('é'),
                PhysicalKey::Code(KeyCode::KeyE),
                Some(233),
                None,
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[233::101u".to_vec())
        );
    }

    #[test]
    fn report_alternate_keys_omits_the_base_layout_code_when_it_matches_the_codepoint() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS | KITTY_FLAG_REPORT_ALTERNATE_KEYS;
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                None,
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[97u".to_vec()),
            "no point reporting a base-layout code identical to the actual codepoint"
        );
    }

    #[test]
    fn without_report_alternate_keys_flag_the_base_layout_code_is_never_sent() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(
                &character('é'),
                PhysicalKey::Code(KeyCode::KeyE),
                Some(233),
                None,
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[233u".to_vec())
        );
    }

    #[test]
    fn report_associated_text_appends_the_text_codepoints() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS | KITTY_FLAG_REPORT_ASSOCIATED_TEXT;
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                Some("a"),
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[97;1;97u".to_vec())
        );
    }

    #[test]
    fn report_associated_text_joins_multiple_codepoints_with_a_colon() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS | KITTY_FLAG_REPORT_ASSOCIATED_TEXT;
        // Simulates a dead-key composition producing two characters, as
        // winit's own KeyEvent::text docs describe can happen on Windows.
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                Some("áa"),
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(format!("\x1b[97;1;{}:97u", 'á' as u32).into_bytes())
        );
    }

    #[test]
    fn report_associated_text_is_never_sent_on_key_release() {
        let flags =
            KITTY_FLAG_REPORT_ALL_KEYS | KITTY_FLAG_REPORT_ASSOCIATED_TEXT | KITTY_FLAG_REPORT_EVENT_TYPES;
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                Some("a"),
                ModifiersState::empty(),
                flags,
                KittyEventType::Release
            ),
            Some(b"\x1b[97;1:3u".to_vec()),
            "release events must never carry associated text, only the event-type marker"
        );
    }

    #[test]
    fn without_report_associated_text_flag_no_text_is_ever_sent() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(
                &character('a'),
                PhysicalKey::Code(KeyCode::KeyA),
                Some('a' as u32),
                Some("a"),
                ModifiersState::empty(),
                flags,
                KittyEventType::Press
            ),
            Some(b"\x1b[97u".to_vec())
        );
    }

    #[test]
    fn report_all_keys_without_a_resolvable_codepoint_returns_none() {
        let flags = KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::F1), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            None
        );
    }

    #[test]
    fn unrelated_named_keys_are_never_escalated() {
        let flags = KITTY_FLAG_DISAMBIGUATE | KITTY_FLAG_REPORT_EVENT_TYPES | KITTY_FLAG_REPORT_ALL_KEYS;
        assert_eq!(
            kitty_encode_key(&Key::Named(NamedKey::F1), PhysicalKey::Code(KeyCode::KeyA), None, None, ModifiersState::empty(), flags, KittyEventType::Press),
            None
        );
    }
}
