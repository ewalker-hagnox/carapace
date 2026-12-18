//! Terminal colors: the 16 ANSI colors per theme mode (the previous app's standard set), the
//! surface colors from the app theme, and the 256-color and truecolor resolution.

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui_kit::component::Theme;
use gpui_kit::{Hsla, rgb};

const DARK: [u32; 16] = [
    0x686e7a, 0xff6b68, 0x5cc77a, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8c8c8, 0x8b919c,
    0xff7b72, 0x7ee787, 0xf2cc60, 0x79c0ff, 0xd2a8ff, 0xa5d6ff, 0xffffff,
];

const LIGHT: [u32; 16] = [
    0x24292f, 0xcf222e, 0x116329, 0x7d4e00, 0x0550ae, 0x8250df, 0x17707a, 0x5f6873, 0x57606a,
    0xa40e26, 0x1a7f37, 0x633c01, 0x1866c4, 0x8a3fd1, 0x157a8c, 0x899099,
];

#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub ansi: [Hsla; 16],
    pub foreground: Hsla,
    pub background: Hsla,
    pub cursor: Hsla,
    pub cursor_accent: Hsla,
    pub selection: Hsla,
    /// Behind scrollback search matches, and behind the one jumped to.
    pub search_match: Hsla,
    pub search_current: Hsla,
}

impl Palette {
    pub fn from_theme(theme: &Theme) -> Self {
        let set = if theme.is_dark() { DARK } else { LIGHT };
        Self {
            ansi: set.map(|c| rgb(c).into()),
            foreground: theme.foreground,
            background: theme.background,
            cursor: theme.foreground,
            cursor_accent: theme.background,
            selection: theme.selection,
            search_match: theme.warning.opacity(0.3),
            search_current: theme.warning.opacity(0.65),
        }
    }

    /// The color of `color`, with the program's OSC 4/10/11 overrides in `overrides` first.
    pub fn resolve(&self, color: Color, overrides: &Colors) -> Hsla {
        match color {
            Color::Spec(c) => from_rgb(c),
            Color::Indexed(i) => match overrides[i as usize] {
                Some(c) => from_rgb(c),
                None => self.indexed(i),
            },
            Color::Named(named) => match overrides[named as usize] {
                Some(c) => from_rgb(c),
                None => self.named(named),
            },
        }
    }

    fn named(&self, named: NamedColor) -> Hsla {
        let index = named as usize;
        if index < 16 {
            return self.ansi[index];
        }
        match named {
            NamedColor::Background => self.background,
            NamedColor::Cursor => self.cursor,
            NamedColor::DimForeground => dim(self.foreground),
            NamedColor::Foreground | NamedColor::BrightForeground => self.foreground,
            NamedColor::DimBlack => dim(self.ansi[0]),
            NamedColor::DimRed => dim(self.ansi[1]),
            NamedColor::DimGreen => dim(self.ansi[2]),
            NamedColor::DimYellow => dim(self.ansi[3]),
            NamedColor::DimBlue => dim(self.ansi[4]),
            NamedColor::DimMagenta => dim(self.ansi[5]),
            NamedColor::DimCyan => dim(self.ansi[6]),
            NamedColor::DimWhite => dim(self.ansi[7]),
            _ => self.foreground,
        }
    }

    fn indexed(&self, i: u8) -> Hsla {
        if i < 16 {
            return self.ansi[i as usize];
        }
        from_rgb(xterm_256(i))
    }
}

/// The xterm color of index 16..=255: the 6x6x6 cube, then 24 grays.
pub fn xterm_256(i: u8) -> Rgb {
    if i >= 232 {
        let v = 8 + 10 * (i - 232);
        return Rgb { r: v, g: v, b: v };
    }
    let i = i.saturating_sub(16);
    let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
    Rgb {
        r: level(i / 36),
        g: level((i / 6) % 6),
        b: level(i % 6),
    }
}

/// The bright variant xterm draws bold text of the 8 base colors in.
pub fn brighten(color: Color) -> Color {
    match color {
        Color::Named(n) if (n as usize) < 8 => Color::Indexed(n as u8 + 8),
        Color::Indexed(i) if i < 8 => Color::Indexed(i + 8),
        other => other,
    }
}

pub fn dim(color: Hsla) -> Hsla {
    color.opacity(0.5)
}

fn from_rgb(c: Rgb) -> Hsla {
    rgb((u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xterm_cube_and_grays() {
        assert_eq!(xterm_256(16), Rgb { r: 0, g: 0, b: 0 });
        assert_eq!(xterm_256(196), Rgb { r: 255, g: 0, b: 0 });
        assert_eq!(xterm_256(21), Rgb { r: 0, g: 0, b: 255 });
        assert_eq!(
            xterm_256(110),
            Rgb {
                r: 135,
                g: 175,
                b: 215
            }
        );
        assert_eq!(xterm_256(232), Rgb { r: 8, g: 8, b: 8 });
        assert_eq!(
            xterm_256(255),
            Rgb {
                r: 238,
                g: 238,
                b: 238
            }
        );
    }

    #[test]
    fn bold_brightens_only_the_base_colors() {
        assert_eq!(brighten(Color::Named(NamedColor::Red)), Color::Indexed(9));
        assert_eq!(brighten(Color::Indexed(2)), Color::Indexed(10));
        assert_eq!(brighten(Color::Indexed(100)), Color::Indexed(100));
        assert_eq!(
            brighten(Color::Named(NamedColor::Foreground)),
            Color::Named(NamedColor::Foreground)
        );
    }
}
