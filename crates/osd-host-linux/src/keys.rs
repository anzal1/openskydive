//! Key combos such as `ctrl+shift+s` into X11 keysyms. Pure data, so it is tested everywhere.
//!
//! `cmd` and `command` map to Ctrl, because the shortcuts a brain means by `cmd+s` or `cmd+c` are
//! Ctrl shortcuts on Linux. `super`, `win` and `meta` are the Super key.

pub const SHIFT_L: u32 = 0xffe1;
pub const CONTROL_L: u32 = 0xffe3;
pub const ALT_L: u32 = 0xffe9;
pub const SUPER_L: u32 = 0xffeb;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combo {
    /// Modifier keysyms, pressed in order and released in reverse.
    pub modifiers: Vec<u32>,
    pub key: u32,
}

fn modifier(name: &str) -> Option<u32> {
    Some(match name {
        "ctrl" | "control" | "cmd" | "command" => CONTROL_L,
        "shift" => SHIFT_L,
        "alt" | "opt" | "option" => ALT_L,
        "super" | "win" | "meta" => SUPER_L,
        _ => return None,
    })
}

/// X11 keysym for a key name. Single characters map to their Unicode keysym.
pub fn keysym(name: &str) -> Option<u32> {
    let lower = name.to_lowercase();
    let named = match lower.as_str() {
        "return" | "enter" => 0xff0d,
        "tab" => 0xff09,
        "space" => 0x0020,
        "escape" | "esc" => 0xff1b,
        "backspace" | "delete" => 0xff08,
        "forwarddelete" | "del" => 0xffff,
        "home" => 0xff50,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "end" => 0xff57,
        "insert" => 0xff63,
        "f1" => 0xffbe,
        "f2" => 0xffbf,
        "f3" => 0xffc0,
        "f4" => 0xffc1,
        "f5" => 0xffc2,
        "f6" => 0xffc3,
        "f7" => 0xffc4,
        "f8" => 0xffc5,
        "f9" => 0xffc6,
        "f10" => 0xffc7,
        "f11" => 0xffc8,
        "f12" => 0xffc9,
        "plus" => '+' as u32,
        "minus" => '-' as u32,
        "equal" => '=' as u32,
        _ => 0,
    };
    if named != 0 {
        return Some(named);
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(char_keysym(c.to_ascii_lowercase())),
        _ => None,
    }
}

/// Keysym of one character: Latin-1 maps to itself, everything else to `0x01000000 + code point`.
pub fn char_keysym(c: char) -> u32 {
    match c {
        '\n' => 0xff0d,
        '\t' => 0xff09,
        c if (c as u32) < 0x100 && (c as u32) >= 0x20 => c as u32,
        c => 0x0100_0000 + c as u32,
    }
}

/// Parse `ctrl+shift+s`. The last part is the key; the rest must be modifiers.
pub fn parse_combo(s: &str) -> Result<Combo, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("empty key combo".into());
    }
    // A trailing `+` is the plus key: `ctrl++`.
    let (head, last) = match s.strip_suffix('+') {
        Some(h) if h.ends_with('+') => (h.trim_end_matches('+'), "plus"),
        Some("") => ("", "plus"),
        _ => match s.rsplit_once('+') {
            Some((h, l)) => (h, l),
            None => ("", s),
        },
    };
    let mut modifiers = Vec::new();
    for part in head.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        modifiers.push(modifier(&part.to_lowercase()).ok_or_else(|| format!("unknown modifier \"{part}\" in \"{s}\""))?);
    }
    let last = last.trim();
    let key = match modifier(&last.to_lowercase()) {
        Some(m) if head.is_empty() => m,
        _ => keysym(last).ok_or_else(|| format!("unknown key \"{last}\" in \"{s}\""))?,
    };
    Ok(Combo { modifiers, key })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modifiers_and_key() {
        let c = parse_combo("cmd+shift+S").unwrap();
        assert_eq!(c, Combo { modifiers: vec![CONTROL_L, SHIFT_L], key: 's' as u32 });
    }

    #[test]
    fn named_keys_and_plain_keys() {
        assert_eq!(parse_combo("return").unwrap(), Combo { modifiers: vec![], key: 0xff0d });
        assert_eq!(parse_combo("alt+F4").unwrap().key, 0xffc1);
        assert_eq!(parse_combo("ctrl+left").unwrap().key, 0xff51);
    }

    #[test]
    fn plus_key() {
        assert_eq!(parse_combo("ctrl++").unwrap(), Combo { modifiers: vec![CONTROL_L], key: '+' as u32 });
        assert_eq!(parse_combo("ctrl+plus").unwrap().key, '+' as u32);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_combo("").is_err());
        assert!(parse_combo("hyper+s").is_err());
        assert!(parse_combo("ctrl+nonsense").is_err());
    }

    #[test]
    fn unicode_keysyms() {
        assert_eq!(char_keysym('a'), 0x61);
        assert_eq!(char_keysym('é'), 0xe9);
        assert_eq!(char_keysym('€'), 0x0100_20ac);
        assert_eq!(char_keysym('\n'), 0xff0d);
    }
}
