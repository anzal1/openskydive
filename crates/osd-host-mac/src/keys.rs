//! Key combos such as `cmd+shift+s` into a macOS virtual key code plus modifier bits.
//! Pure data, so it is tested everywhere.

pub const CMD: u64 = 0x0010_0000;
pub const SHIFT: u64 = 0x0002_0000;
pub const ALT: u64 = 0x0008_0000;
pub const CTRL: u64 = 0x0004_0000;
pub const FN: u64 = 0x0080_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Combo {
    pub code: u16,
    /// `CGEventFlags` bits.
    pub flags: u64,
}

/// ANSI layout key codes.
pub fn key_code(name: &str) -> Option<u16> {
    let k = match name {
        "a" => 0,
        "s" => 1,
        "d" => 2,
        "f" => 3,
        "h" => 4,
        "g" => 5,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        "v" => 9,
        "b" => 11,
        "q" => 12,
        "w" => 13,
        "e" => 14,
        "r" => 15,
        "y" => 16,
        "t" => 17,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "=" | "equal" | "plus" => 24,
        "9" => 25,
        "7" => 26,
        "-" | "minus" => 27,
        "8" => 28,
        "0" => 29,
        "]" => 30,
        "o" => 31,
        "u" => 32,
        "[" => 33,
        "i" => 34,
        "p" => 35,
        "return" | "enter" => 36,
        "l" => 37,
        "j" => 38,
        "'" => 39,
        "k" => 40,
        ";" => 41,
        "\\" => 42,
        "," | "comma" => 43,
        "/" | "slash" => 44,
        "n" => 45,
        "m" => 46,
        "." | "period" => 47,
        "tab" => 48,
        "space" => 49,
        "`" => 50,
        "delete" | "backspace" => 51,
        "escape" | "esc" => 53,
        "forwarddelete" | "del" => 117,
        "home" => 115,
        "end" => 119,
        "pageup" => 116,
        "pagedown" => 121,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        _ => return None,
    };
    Some(k)
}

/// Parse `cmd+shift+s`, `Return`, `ctrl+alt+left`. Case-insensitive; `+` itself is written `plus`.
pub fn parse_combo(s: &str) -> Result<Combo, String> {
    let mut flags = 0;
    let mut code = None;
    for part in s.split('+').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()) {
        match part.as_str() {
            "cmd" | "command" | "meta" | "super" => flags |= CMD,
            "shift" => flags |= SHIFT,
            "alt" | "option" | "opt" => flags |= ALT,
            "ctrl" | "control" => flags |= CTRL,
            "fn" => flags |= FN,
            other => {
                if code.replace(key_code(other).ok_or_else(|| format!("unknown key `{other}` in `{s}`"))?).is_some() {
                    return Err(format!("more than one key in `{s}`"));
                }
            }
        }
    }
    code.map(|code| Combo { code, flags }).ok_or_else(|| format!("no key in `{s}`"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modifiers_and_key() {
        assert_eq!(parse_combo("cmd+shift+S").unwrap(), Combo { code: 1, flags: CMD | SHIFT });
        assert_eq!(parse_combo("Return").unwrap(), Combo { code: 36, flags: 0 });
        assert_eq!(parse_combo("ctrl + alt + left").unwrap(), Combo { code: 123, flags: CTRL | ALT });
    }

    #[test]
    fn rejects_bad_combos() {
        assert!(parse_combo("cmd+").is_err());
        assert!(parse_combo("cmd+a+b").is_err());
        assert!(parse_combo("cmd+banana").is_err());
    }
}
