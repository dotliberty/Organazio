#![cfg_attr(not(windows), allow(dead_code))]

/// Original lowercase "organazio", four columns per glyph, one column between.
/// A fixed bitmap gives terminal-block lettering without bundled font assets.
pub const WORDMARK: [[u8; 7]; 9] = [
    [0, 15, 9, 9, 9, 15, 0],  // o
    [0, 14, 9, 8, 8, 8, 0],   // r
    [0, 15, 9, 9, 15, 1, 14], // g
    [0, 14, 1, 15, 9, 15, 0], // a
    [0, 14, 9, 9, 9, 9, 0],   // n
    [0, 14, 1, 15, 9, 15, 0], // a
    [0, 15, 1, 2, 4, 15, 0],  // z
    [2, 0, 6, 2, 2, 7, 0],    // i
    [0, 15, 9, 9, 9, 15, 0],  // o
];

/// Пятиколоночные пиксельные заголовки: кириллическая «ш» сохраняет три штриха.
pub const KEYS_RU: [[u8; 7]; 7] = [
    [0, 17, 18, 28, 18, 17, 0], // к
    [0, 7, 9, 17, 17, 17, 0],   // л
    [0, 14, 1, 15, 17, 15, 0],  // а
    [0, 30, 17, 30, 17, 30, 0], // в
    [0, 17, 19, 21, 25, 17, 0], // и
    [0, 21, 21, 21, 21, 31, 0], // ш
    [0, 17, 19, 21, 25, 17, 0], // и
];
pub const KEYS_EN: [[u8; 7]; 4] = [
    [0, 17, 18, 28, 18, 17, 0], // k
    [0, 31, 17, 31, 16, 31, 0], // e
    [0, 17, 17, 15, 1, 14, 0],  // y
    [0, 15, 16, 14, 1, 30, 0],  // s
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
    System,
}

impl Theme {
    pub fn from_settings(apps_use_light: Option<u32>, high_contrast: bool) -> Self {
        match (apps_use_light, high_contrast) {
            (_, true) => Self::System,
            (Some(0), false) => Self::Dark,
            (Some(1), false) => Self::Light,
            _ => Self::System,
        }
    }
}

/// Windows COLORREF uses 0x00BBGGRR, not an RGB hex literal.
pub const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
    red as u32 | (green as u32) << 8 | (blue as u32) << 16
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Palette {
    pub background: u32,
    pub text: u32,
    pub header: u32,
    pub header_text: u32,
}

impl Palette {
    pub fn transparency_key(self) -> u32 {
        let used = [
            self.background,
            self.text,
            self.header,
            self.header_text,
            self.outline(),
            self.secondary(),
        ];
        (1..=7)
            .map(|n| rgb(n, n + 1, n + 2))
            .find(|color| !used.contains(color))
            .expect("seven distinct keys cannot all match six palette colors")
    }

    pub fn secondary(self) -> u32 {
        let channel = |shift: u32| {
            (2 * ((self.text >> shift) & 255u32) + ((self.background >> shift) & 255u32)) / 3
        };
        rgb(channel(0) as u8, channel(8) as u8, channel(16) as u8)
    }

    pub fn outline(self) -> u32 {
        let channel = |shift: u32| {
            (((self.text >> shift) & 255u32) + 2 * ((self.background >> shift) & 255u32)) / 3
        };
        rgb(channel(0) as u8, channel(8) as u8, channel(16) as u8)
    }

    pub fn for_theme(theme: Theme, system: Self) -> Self {
        match theme {
            Theme::Light => Self {
                background: rgb(250, 250, 250),
                text: rgb(37, 37, 37),
                header: rgb(222, 222, 222),
                header_text: rgb(37, 37, 37),
            },
            Theme::Dark => Self {
                background: rgb(21, 21, 21),
                text: rgb(225, 225, 225),
                header: rgb(49, 49, 49),
                header_text: rgb(225, 225, 225),
            },
            Theme::System => system,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pixel_titles_have_complete_bounded_localized_glyphs() {
        assert_eq!(super::KEYS_RU.len(), "клавиши".chars().count());
        assert_eq!(super::KEYS_EN.len(), "keys".len());
        for glyph in super::KEYS_RU.iter().chain(super::KEYS_EN.iter()) {
            assert!(glyph.iter().all(|&row| row < 32));
            assert!(glyph.iter().any(|&row| row != 0));
        }
        assert_eq!(super::KEYS_RU[5][1], 0b10101);
    }

    use super::*;

    #[test]
    fn transparent_key_does_not_remove_objects_or_wordmark_strokes() {
        let colliding = Palette {
            background: rgb(1, 2, 3),
            text: rgb(2, 3, 4),
            header: rgb(3, 4, 5),
            header_text: rgb(4, 5, 6),
        };
        for palette in [
            Palette::for_theme(Theme::Dark, Palette::default()),
            Palette::for_theme(Theme::Light, Palette::default()),
            colliding,
            Palette {
                text: rgb(255, 0, 255),
                ..Palette::default()
            },
        ] {
            let key = palette.transparency_key();
            assert!(![
                palette.background,
                palette.text,
                palette.header,
                palette.header_text,
                palette.outline(),
                palette.secondary()
            ]
            .contains(&key));
        }
    }

    #[test]
    fn follows_app_preference_with_high_contrast_priority() {
        assert_eq!(Theme::from_settings(Some(0), false), Theme::Dark);
        assert_eq!(Theme::from_settings(Some(1), false), Theme::Light);
        for value in [None, Some(0), Some(1), Some(99)] {
            assert_eq!(Theme::from_settings(value, true), Theme::System);
        }
    }

    #[test]
    fn unknown_or_missing_preference_preserves_system_colors() {
        for value in [None, Some(2), Some(u32::MAX)] {
            assert_eq!(Theme::from_settings(value, false), Theme::System);
        }
        let system = Palette {
            background: 1,
            text: 2,
            header: 3,
            header_text: 4,
        };
        assert_eq!(Palette::for_theme(Theme::System, system), system);
    }

    #[test]
    fn colorref_channel_order_is_explicit() {
        assert_eq!(rgb(0x12, 0x34, 0x56), 0x00563412);
    }

    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let value = f64::from((color >> shift) & 255u32) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        channel(0) * 0.2126 + channel(8) * 0.7152 + channel(16) * 0.0722
    }

    #[test]
    fn both_palettes_have_high_text_contrast() {
        for theme in [Theme::Light, Theme::Dark] {
            let palette = Palette::for_theme(theme, Palette::default());
            let a = luminance(palette.secondary());
            let b = luminance(palette.background);
            assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5);
            for (background, text) in [
                (palette.background, palette.text),
                (palette.header, palette.header_text),
            ] {
                let (a, b) = (luminance(background), luminance(text));
                assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 7.0);
            }
        }
    }
}
