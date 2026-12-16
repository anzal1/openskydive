//! Key combos such as `ctrl+shift+s` into a Windows virtual-key code plus modifiers.
//! Pure data, so it is tested everywhere.
//!
//! `cmd` and `command` map to Ctrl, because the shortcut a brain means by `cmd+s` or `cmd+c` is the
//! Ctrl shortcut on Windows (the Linux host does the same). `win`, `super` and `meta` are the
//! Windows key. `alt` and `option` are Alt.

pub const CTRL: u8 = 1;
pub const SHIFT: u8 = 2;
pub const ALT: u8 = 4;
pub const WIN: u8 = 8;

pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_LWIN: u16 = 0x5B;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Combo {
    /// Windows virtual-key code of the main key.
    pub vk: u16,
    /// OR of [`CTRL`], [`SHIFT`], [`ALT`], [`WIN`].
    pub mods: u8,
    /// Needs `KEYEVENTF_EXTENDEDKEY` (arrows, Home, End, Insert, Delete, Page keys).
    pub extended: bool,
}

impl Combo {
    /// Modifier virtual keys in press order.
    pub fn modifier_keys(&self) -> Vec<u16> {
        [(CTRL, VK_CONTROL), (SHIFT, VK_SHIFT), (ALT, VK_MENU), (WIN, VK_LWIN)]
            .into_iter()
            .filter(|(bit, _)| self.mods & bit != 0)
            .map(|(_, vk)| vk)
            .collect()
    }
}

/// Virtual-key code of a key name, and whether it is an extended key.
pub fn key_code(name: &str) -> Option<(u16, bool)> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        match c {
            'a'..='z' => return Some((c.to_ascii_uppercase() as u16, false)),
            '0'..='9' => return Some((c as u16, false)),
            _ => {}
        }
    }
    let k = match name {
        "return" | "enter" => (0x0D, false),
        "tab" => (0x09, false),
        "space" => (0x20, false),
        "delete" | "backspace" => (0x08, false),
        "escape" | "esc" => (0x1B, false),
        "forwarddelete" | "del" => (0x2E, true),
        "insert" | "ins" => (0x2D, true),
        "home" => (0x24, true),
        "end" => (0x23, true),
        "pageup" | "pgup" => (0x21, true),
        "pagedown" | "pgdn" => (0x22, true),
        "left" => (0x25, true),
        "up" => (0x26, true),
        "right" => (0x27, true),
        "down" => (0x28, true),
        "=" | "equal" | "plus" => (0xBB, false),
        "," | "comma" => (0xBC, false),
        "-" | "minus" => (0xBD, false),
        "." | "period" => (0xBE, false),
        "/" | "slash" => (0xBF, false),
        "`" => (0xC0, false),
        "[" => (0xDB, false),
        "\\" => (0xDC, false),
        "]" => (0xDD, false),
        "'" => (0xDE, false),
        ";" => (0xBA, false),
        "printscreen" | "prtsc" => (0x2C, false),
        n if n.starts_with('f') && n.len() <= 3 => match n[1..].parse::<u16>() {
            Ok(i) if (1..=24).contains(&i) => (0x6F + i, false),
            _ => return None,
        },
        _ => return None,
    };
    Some(k)
}

/// Parse `ctrl+shift+s`, `Return`, `alt+left`. Case-insensitive; `+` itself is written `plus`.
pub fn parse_combo(s: &str) -> Result<Combo, String> {
    let mut mods = 0;
    let mut key = None;
    for part in s.split('+').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()) {
        match part.as_str() {
            "ctrl" | "control" | "cmd" | "command" => mods |= CTRL,
            "shift" => mods |= SHIFT,
            "alt" | "option" | "opt" => mods |= ALT,
            "win" | "super" | "meta" | "windows" => mods |= WIN,
            other => {
                if key.replace(key_code(other).ok_or_else(|| format!("unknown key `{other}` in `{s}`"))?).is_some() {
                    return Err(format!("more than one key in `{s}`"));
                }
            }
        }
    }
    key.map(|(vk, extended)| Combo { vk, mods, extended }).ok_or_else(|| format!("no key in `{s}`"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmd_is_ctrl_and_letters_are_vk_codes() {
        let c = parse_combo("cmd+shift+S").unwrap();
        assert_eq!(c, Combo { vk: b'S' as u16, mods: CTRL | SHIFT, extended: false });
        assert_eq!(c.modifier_keys(), [VK_CONTROL, VK_SHIFT]);
    }

    #[test]
    fn win_key_and_extended_keys() {
        assert_eq!(parse_combo("win+d").unwrap().modifier_keys(), [VK_LWIN]);
        assert_eq!(parse_combo("alt + left").unwrap(), Combo { vk: 0x25, mods: ALT, extended: true });
        assert_eq!(parse_combo("Return").unwrap(), Combo { vk: 0x0D, mods: 0, extended: false });
        assert_eq!(parse_combo("f12").unwrap().vk, 0x7B);
        assert_eq!(parse_combo("f1").unwrap().vk, 0x70);
    }

    #[test]
    fn rejects_bad_combos() {
        assert!(parse_combo("ctrl+").is_err());
        assert!(parse_combo("ctrl+a+b").is_err());
        assert!(parse_combo("ctrl+banana").is_err());
        assert!(parse_combo("f25").is_err());
    }
}
