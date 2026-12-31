//! From gpui's keystrokes to the bytes a program reads.
//!
//! The key names and the control-key aliases are adapted from herdr-app's `terminal.rs`
//! (<https://github.com/herdrdev/herdr-app>, Apache-2.0).

use gpui_kit::Keystroke;
use libghostty_vt::{
    Terminal,
    error::Result,
    key::{Action, Encoder, Event, Key, KittyKeyFlags, Mods, OptionAsAlt},
};

/// What the Option key does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OptionKey {
    /// It is the Alt key of terminals: Option-B is Alt-B.
    Alt,
    /// It types the characters printed by the system: Option-B is "∫".
    Text,
}

impl OptionKey {
    /// Ghostty's default. On the US layouts Option only adds symbols that few people type, and programs have uses for
    /// Alt. Other layouts need Option for everyday characters such as "@" and "[".
    pub fn for_layout(id: &str) -> Self {
        match id {
            "com.apple.keylayout.US" | "com.apple.keylayout.USInternational" => Self::Alt,
            _ => Self::Text,
        }
    }
}

/// A key event as the engine's encoder wants it described.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeyInput {
    pub key: Key,
    pub mods: Mods,
    /// The modifiers that were used up to produce `text`.
    pub consumed: Mods,
    pub text: Option<String>,
    /// The character the key types without modifiers.
    pub unshifted: Option<char>,
    pub action: Action,
}

/// Where a pressed key goes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum KeyRoute {
    /// Straight to the program.
    Program(KeyInput),
    /// Through the system's text input, which can combine it with others into an accent or a composed character. What
    /// comes out belongs to this key, unless it composed something.
    TextInput(KeyInput),
    /// A Command shortcut. Not for the program, which could not tell it from the plain key.
    Host,
}

impl KeyRoute {
    pub fn new(keystroke: &Keystroke, is_held: bool, option: OptionKey) -> Self {
        if keystroke.modifiers.platform {
            return Self::Host;
        }
        let input = KeyInput::new(keystroke, if is_held { Action::Repeat } else { Action::Press }, option);
        if typed_text(keystroke, option).is_some() { Self::TextInput(input) } else { Self::Program(input) }
    }
}

impl KeyInput {
    pub fn new(keystroke: &Keystroke, action: Action, option: OptionKey) -> Self {
        let (key, unshifted, shifted) = identify(&keystroke.key);
        let modifiers = keystroke.modifiers;
        let mut mods = Mods::empty();
        mods.set(Mods::SHIFT, modifiers.shift || shifted);
        mods.set(Mods::ALT, modifiers.alt);
        mods.set(Mods::CTRL, modifiers.control);

        let typed = typed_text(keystroke, option);
        let mut consumed = Mods::empty();
        consumed.set(Mods::ALT, modifiers.alt && typed.is_some());
        // Control and Alt keep the system from saying which character the key types.
        let text = typed.map(str::to_owned).or_else(|| {
            let unshifted = unshifted?;
            Some(match keystroke.key.as_str() {
                "space" => " ".to_owned(),
                key if modifiers.shift => key.to_uppercase(),
                _ if shifted => keystroke.key.clone(),
                _ => unshifted.to_string(),
            })
        });
        consumed.set(Mods::SHIFT, mods.contains(Mods::SHIFT) && text.is_some());
        Self { key, mods, consumed, text, unshifted, action }
    }

    /// Text that no single key stands for: a composed character, a dictated sentence, an emoji from the picker.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            key: Key::Unidentified,
            mods: Mods::empty(),
            consumed: Mods::empty(),
            text: Some(text.into()),
            unshifted: None,
            action: Action::Press,
        }
    }

    /// A key that types nothing, without modifiers.
    pub fn plain(key: Key) -> Self {
        Self { key, text: None, ..Self::text("") }
    }

    pub fn control_v() -> Self {
        Self { mods: Mods::CTRL, unshifted: Some('v'), ..Self::plain(Key::V) }
    }
}

/// The text the system says a key types, if the program should get it as text.
fn typed_text(keystroke: &Keystroke, option: OptionKey) -> Option<&str> {
    let modifiers = keystroke.modifiers;
    if modifiers.control || modifiers.platform || (modifiers.alt && option == OptionKey::Alt) {
        return None;
    }
    let text = keystroke.key_char.as_deref()?;
    // Enter and Tab come with a control character as their text, but are keys to a program.
    (!text.is_empty() && !text.contains(char::is_control)).then_some(text)
}

/// Shifted characters and the keys that type them on a US keyboard. gpui names such a key after the shifted character.
const SHIFTED_KEYS: [(char, char); 21] = [
    ('~', '`'),
    ('!', '1'),
    ('@', '2'),
    ('#', '3'),
    ('$', '4'),
    ('%', '5'),
    ('^', '6'),
    ('&', '7'),
    ('*', '8'),
    ('(', '9'),
    (')', '0'),
    ('_', '-'),
    ('+', '='),
    ('{', '['),
    ('}', ']'),
    ('|', '\\'),
    (':', ';'),
    ('"', '\''),
    ('<', ','),
    ('>', '.'),
    ('?', '/'),
];

/// The key gpui calls `name`, the character it types without modifiers, and whether `name` says Shift was held.
fn identify(name: &str) -> (Key, Option<char>, bool) {
    let named = match name {
        "enter" => Key::Enter,
        "tab" => Key::Tab,
        "escape" => Key::Escape,
        "backspace" => Key::Backspace,
        "space" => return (Key::Space, Some(' '), false),
        "delete" => Key::Delete,
        "insert" => Key::Insert,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "up" => Key::ArrowUp,
        "down" => Key::ArrowDown,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        _ => Key::Unidentified,
    };
    if named != Key::Unidentified {
        return (named, None, false);
    }
    let mut characters = name.chars();
    let (Some(character), None) = (characters.next(), characters.next()) else {
        return (function_key(name).unwrap_or(Key::Unidentified), None, false);
    };
    match SHIFTED_KEYS.iter().find(|(shifted, _)| *shifted == character) {
        Some((_, base)) => (character_key(*base), Some(*base), true),
        None => (character_key(character), Some(character), false),
    }
}

fn function_key(name: &str) -> Option<Key> {
    let number: u32 = name.strip_prefix('f')?.parse().ok()?;
    (1..=25).contains(&number).then(|| nth_key(Key::F1, number - 1))
}

fn character_key(character: char) -> Key {
    match character {
        'a'..='z' => nth_key(Key::A, character as u32 - 'a' as u32),
        '0'..='9' => nth_key(Key::Digit0, character as u32 - '0' as u32),
        '`' => Key::Backquote,
        '\\' => Key::Backslash,
        '[' => Key::BracketLeft,
        ']' => Key::BracketRight,
        ',' => Key::Comma,
        '=' => Key::Equal,
        '-' => Key::Minus,
        '.' => Key::Period,
        '\'' => Key::Quote,
        ';' => Key::Semicolon,
        '/' => Key::Slash,
        _ => Key::Unidentified,
    }
}

/// The engine numbers letters, digits and function keys in order.
fn nth_key(first: Key, offset: u32) -> Key {
    Key::try_from(first as u32 + offset).unwrap_or(Key::Unidentified)
}

/// Encodes keys in whichever protocol the program asked for.
pub(crate) struct KeyEncoder {
    encoder: Encoder<'static>,
    event: Event<'static>,
}

impl KeyEncoder {
    pub fn new() -> Result<Self> {
        Ok(Self { encoder: Encoder::new()?, event: Event::new()? })
    }

    pub fn encode(&mut self, terminal: &Terminal<'_, '_>, input: &KeyInput, option: OptionKey) -> Result<Vec<u8>> {
        self.encoder.set_options_from_terminal(terminal).set_macos_option_as_alt(match option {
            OptionKey::Alt => OptionAsAlt::True,
            OptionKey::Text => OptionAsAlt::False,
        });
        self.event
            .set_action(input.action)
            .set_key(input.key)
            .set_mods(input.mods)
            .set_consumed_mods(input.consumed)
            .set_utf8(input.text.as_deref())
            .set_unshifted_codepoint(input.unshifted.unwrap_or('\0'));
        let mut bytes = Vec::new();
        self.encoder.encode_to_vec(&self.event, &mut bytes)?;

        let reads_plain_keys = terminal.kitty_keyboard_flags()? == KittyKeyFlags::empty();
        if reads_plain_keys
            && bytes.ends_with(b"u")
            && let Some(alias) = control_alias(input)
        {
            return Ok(vec![alias]);
        }
        Ok(bytes)
    }
}

/// The engine sends these keys as `CSI u` sequences to every program, to tell Control-I from Tab. Programs that did not
/// ask for that know them only by the control character terminals have always sent.
fn control_alias(input: &KeyInput) -> Option<u8> {
    if input.mods != Mods::CTRL {
        return None;
    }
    match input.key {
        Key::BracketLeft => Some(0x1b),
        Key::I => Some(b'\t'),
        Key::M => Some(b'\r'),
        Key::Minus => Some(0x1f),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use libghostty_vt::TerminalOptions;

    use super::*;

    /// A keystroke as macOS reports it, with the text it types.
    fn keystroke(keys: &'static str, text: Option<&str>) -> Keystroke {
        let mut keystroke = Keystroke::parse(keys).unwrap();
        keystroke.key_char = text.map(str::to_owned);
        keystroke
    }

    /// What a program that has written `setup` reads for a key press.
    fn encode_after(setup: &str, keystroke: &Keystroke, option: OptionKey) -> String {
        let mut terminal = Terminal::new(TerminalOptions { cols: 80, rows: 24, max_scrollback: 0 }).unwrap();
        terminal.vt_write(setup.as_bytes());
        let input = KeyInput::new(keystroke, Action::Press, option);
        let bytes = KeyEncoder::new().unwrap().encode(&terminal, &input, option).unwrap();
        String::from_utf8(bytes).unwrap()
    }

    fn encode(keys: &'static str, text: Option<&str>) -> String {
        encode_after("", &keystroke(keys, text), OptionKey::Alt)
    }

    #[test]
    fn plain_text_is_sent_as_typed() {
        assert_eq!(encode("a", Some("a")), "a");
        assert_eq!(encode("shift-a", Some("A")), "A");
        assert_eq!(encode("!", Some("!")), "!");
        assert_eq!(encode("space", Some(" ")), " ");
        assert_eq!(encode("é", Some("é")), "é");
    }

    #[test]
    fn editing_keys_send_what_terminals_always_sent() {
        assert_eq!(encode("enter", Some("\n")), "\r");
        assert_eq!(encode("tab", Some("\t")), "\t");
        assert_eq!(encode("shift-tab", Some("\t")), "\x1b[Z");
        assert_eq!(encode("escape", None), "\x1b");
        assert_eq!(encode("backspace", None), "\x7f");
        assert_eq!(encode("up", None), "\x1b[A");
        assert_eq!(encode("ctrl-right", None), "\x1b[1;5C");
        assert_eq!(encode("f5", None), "\x1b[15~");
    }

    #[test]
    fn application_cursor_mode_changes_the_arrow_keys() {
        assert_eq!(encode_after("\x1b[?1h", &keystroke("up", None), OptionKey::Alt), "\x1bOA");
    }

    #[test]
    fn control_keys_send_control_characters() {
        for (keys, expected) in [
            ("ctrl-c", "\x03"),
            ("ctrl-d", "\x04"),
            ("ctrl-space", "\0"),
            ("ctrl-[", "\x1b"),
            ("ctrl-i", "\t"),
            ("ctrl-m", "\r"),
            ("ctrl--", "\x1f"),
            ("ctrl-_", "\x1f"),
            ("ctrl-\\", "\x1c"),
        ] {
            assert_eq!(encode(keys, None), expected, "{keys}");
        }
    }

    #[test]
    fn option_as_alt_prefixes_the_plain_character_with_escape() {
        assert_eq!(encode("alt-b", Some("∫")), "\x1bb");
        assert_eq!(encode("alt-shift-b", Some("ı")), "\x1bB");
        assert_eq!(encode("alt-.", Some("≥")), "\x1b.");
        assert_eq!(encode("alt-backspace", None), "\x1b\x7f");
        assert_eq!(encode("alt-left", None), "\x1b[1;3D");
    }

    #[test]
    fn option_as_text_sends_the_character_the_layout_types() {
        let at_sign = keystroke("alt-l", Some("@"));
        assert_eq!(encode_after("", &at_sign, OptionKey::Text), "@");
        assert_eq!(encode_after("\x1b[>1u", &at_sign, OptionKey::Text), "@");
        assert_eq!(encode_after("", &keystroke("alt-left", None), OptionKey::Text), "\x1b[1;3D");
    }

    #[test]
    fn only_us_layouts_use_option_as_alt() {
        assert_eq!(OptionKey::for_layout("com.apple.keylayout.US"), OptionKey::Alt);
        assert_eq!(OptionKey::for_layout("com.apple.keylayout.German"), OptionKey::Text);
    }

    #[test]
    fn programs_that_ask_for_the_kitty_protocol_can_tell_keys_apart() {
        let kitty = "\x1b[>1u";
        assert_eq!(encode_after(kitty, &keystroke("ctrl-i", None), OptionKey::Alt), "\x1b[105;5u");
        assert_eq!(encode_after(kitty, &keystroke("shift-enter", Some("\n")), OptionKey::Alt), "\x1b[13;2u");
        assert_eq!(encode_after(kitty, &keystroke("escape", None), OptionKey::Alt), "\x1b[27u");
        assert_eq!(encode_after(kitty, &keystroke("a", Some("a")), OptionKey::Alt), "a");
        assert_eq!(encode_after(kitty, &keystroke("alt-b", Some("∫")), OptionKey::Alt), "\x1b[98;3u");
    }

    #[test]
    fn composed_text_is_sent_as_it_is() {
        let mut terminal = Terminal::new(TerminalOptions { cols: 80, rows: 24, max_scrollback: 0 }).unwrap();
        let mut encoder = KeyEncoder::new().unwrap();
        // Without and with every enhancement of the Kitty protocol.
        for setup in ["", "\x1b[>31u"] {
            terminal.vt_write(setup.as_bytes());
            let bytes = encoder.encode(&terminal, &KeyInput::text("日本語"), OptionKey::Alt).unwrap();
            assert_eq!(bytes, "日本語".as_bytes());
        }
    }

    #[test]
    fn typed_characters_pass_through_the_text_input_and_everything_else_does_not() {
        let route = |keys, text, option| KeyRoute::new(&keystroke(keys, text), false, option);
        assert!(matches!(route("a", Some("a"), OptionKey::Alt), KeyRoute::TextInput(_)));
        assert!(matches!(route("alt-e", Some("´"), OptionKey::Text), KeyRoute::TextInput(_)));
        assert!(matches!(route("alt-e", Some("´"), OptionKey::Alt), KeyRoute::Program(_)));
        assert!(matches!(route("enter", Some("\n"), OptionKey::Alt), KeyRoute::Program(_)));
        assert!(matches!(route("ctrl-a", None, OptionKey::Alt), KeyRoute::Program(_)));
        assert_eq!(route("cmd-k", None, OptionKey::Alt), KeyRoute::Host);
    }
}
