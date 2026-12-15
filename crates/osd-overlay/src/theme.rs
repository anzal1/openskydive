//! Design tokens from `docs/design/README.md`. Geist for words, Geist Mono only for numbers.

use rune::{Color, Easing, TextStyle};

pub const GEIST: &[u8] = include_bytes!("../assets/fonts/Geist-Variable.ttf");
pub const GEIST_MONO: &[u8] = include_bytes!("../assets/fonts/GeistMono-Variable.ttf");
/// Geist and Geist Mono, SIL Open Font License 1.1 (`assets/fonts/OFL.txt`).
pub const FONTS: &[&[u8]] = &[GEIST, GEIST_MONO];
pub const FAMILIES: (&str, &str) = ("Geist", "Geist Mono");

pub fn hex(rgb: u32) -> Color {
    Color::srgb(rgb)
}

pub fn island_bg() -> Color {
    hex(0x0a0a0a).alpha(0.84)
}
/// Reduce Transparency: the same surface, solid.
pub fn island_bg_solid() -> Color {
    hex(0x0a0a0a)
}
pub fn white(a: f32) -> Color {
    hex(0xffffff).alpha(a)
}
pub fn black(a: f32) -> Color {
    hex(0x000000).alpha(a)
}
pub fn fg() -> Color {
    hex(0xededed)
}
pub fn fg2() -> Color {
    hex(0xa1a1a1)
}
pub fn fg3() -> Color {
    hex(0x7c7c7c)
}
pub fn blue() -> Color {
    hex(0x3d8bff)
}
pub fn amber() -> Color {
    hex(0xffb224)
}
pub fn green() -> Color {
    hex(0x45d483)
}
pub fn ink() -> Color {
    hex(0x0a0a0a)
}

/// `cubic-bezier(0.23, 1, 0.32, 1)`.
pub const EASE_OUT: Easing = Easing::cubic(0.23, 1.0, 0.32, 1.0);
pub const ENTER_S: f32 = 0.18;
pub const EXIT_S: f32 = 0.12;
pub const PRESS_S: f32 = 0.16;
pub const PRESS_SCALE: f32 = 0.97;
pub const ENTER_SCALE: f32 = 0.96;
/// The island sits this far above the bottom of the screen.
pub const BOTTOM_GAP: f32 = 40.0;

pub const ROW_H: f32 = 44.0;
pub const WIDE_W: f32 = 392.0;
pub const R_COMPACT: f32 = 22.0;
pub const R_WIDE: f32 = 20.0;

/// Geist, 14 / 20, medium, tracking -0.005em.
pub const T_TITLE: TextStyle = TextStyle::new(14.0, 500.0).lh(20.0).tracking(-0.07);
pub const T_BODY: TextStyle = TextStyle::new(14.0, 400.0).lh(20.0);
pub const T_SMALL: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
pub const T_SMALL_MED: TextStyle = TextStyle::new(13.0, 500.0).lh(18.0);
pub const T_HEAD: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0);
pub const T_HEAD_R: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
pub const T_KBD: TextStyle = TextStyle::new(11.0, 500.0).lh(14.0);
pub const T_AVATAR: TextStyle = TextStyle::new(13.0, 600.0).lh(16.0);
/// Mono, tabular, numbers only.
pub const T_NUM: TextStyle = TextStyle::new(12.0, 400.0).mono().lh(16.0).features("'tnum' 1");
pub const T_LABEL: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0);
