#![cfg_attr(not(windows), allow(dead_code))]

use crate::model::Direction;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Help,
    Focus(Direction),
    Swap(Direction),
    ToggleFloating,
    Tile,
    ToggleMaximize,
    Minimize,
    TogglePause,
    Close,
    Exit,
}

pub const ALT: u32 = 1;
pub const SHIFT: u32 = 4;
pub const BINDINGS: &[(u32, u32, Action)] = &[
    (ALT, b'H' as u32, Action::Help),
    (ALT, b'J' as u32, Action::Focus(Direction::Down)),
    (ALT, b'K' as u32, Action::Focus(Direction::Up)),
    (ALT, b'L' as u32, Action::Focus(Direction::Right)),
    (ALT | SHIFT, b'H' as u32, Action::Swap(Direction::Left)),
    (ALT | SHIFT, b'J' as u32, Action::Swap(Direction::Down)),
    (ALT | SHIFT, b'K' as u32, Action::Swap(Direction::Up)),
    (ALT | SHIFT, b'L' as u32, Action::Swap(Direction::Right)),
    (ALT, 0x25, Action::Focus(Direction::Left)),
    (ALT, 0x28, Action::Focus(Direction::Down)),
    (ALT, 0x26, Action::Focus(Direction::Up)),
    (ALT, 0x27, Action::Focus(Direction::Right)),
    (ALT | SHIFT, 0x25, Action::Swap(Direction::Left)),
    (ALT | SHIFT, 0x28, Action::Swap(Direction::Down)),
    (ALT | SHIFT, 0x26, Action::Swap(Direction::Up)),
    (ALT | SHIFT, 0x27, Action::Swap(Direction::Right)),
    (ALT | SHIFT, 0x20, Action::ToggleFloating),
    (ALT, b'T' as u32, Action::Tile),
    (ALT, b'F' as u32, Action::ToggleMaximize),
    (ALT, b'M' as u32, Action::Minimize),
    (ALT | SHIFT, b'P' as u32, Action::TogglePause),
    (ALT | SHIFT, b'Q' as u32, Action::Close),
    (ALT | SHIFT, b'E' as u32, Action::Exit),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    Russian,
}

impl Language {
    pub fn from_langid(id: u16) -> Self {
        if id & 0x03ff == 0x19 {
            Self::Russian
        } else {
            Self::English
        }
    }

    pub fn text(self, english: &'static str, russian: &'static str) -> &'static str {
        match self {
            Self::English => english,
            Self::Russian => russian,
        }
    }
}

pub struct HelpRow {
    pub emoji: &'static str,
    pub keys: String,
    pub description: &'static str,
}

pub fn help_columns(language: Language) -> [&'static str; 3] {
    [
        "",
        language.text("Shortcut", "Клавиши"),
        language.text("Action", "Действие"),
    ]
}

impl Action {
    fn caption(self, language: Language) -> (&'static str, &'static str) {
        let (emoji, english, russian) = match self {
            Self::Help => (
                "🐉",
                "Show / hide shortcuts",
                "Показать / скрыть сочетания клавиш",
            ),
            Self::Focus(Direction::Left) => ("⬅️", "Focus left", "Фокус влево"),
            Self::Focus(Direction::Down) => ("⬇️", "Focus down", "Фокус вниз"),
            Self::Focus(Direction::Up) => ("⬆️", "Focus up", "Фокус вверх"),
            Self::Focus(Direction::Right) => ("➡️", "Focus right", "Фокус вправо"),
            Self::Swap(Direction::Left) => ("🔀", "Swap left", "Обмен с окном слева"),
            Self::Swap(Direction::Down) => ("🔀", "Swap down", "Обмен с окном снизу"),
            Self::Swap(Direction::Up) => ("🔀", "Swap up", "Обмен с окном сверху"),
            Self::Swap(Direction::Right) => ("🔀", "Swap right", "Обмен с окном справа"),
            Self::ToggleFloating => ("🪶", "Toggle floating", "Плавающее окно / сетка"),
            Self::Tile => ("🧩", "Return to grid", "Вернуть окно в сетку"),
            Self::ToggleMaximize => ("🔲", "Maximize / restore", "Развернуть / восстановить"),
            Self::Minimize => ("📥", "Minimize window", "Свернуть окно"),
            Self::TogglePause => (
                "⏯️",
                "Pause / resume tiling",
                "Пауза / продолжение раскладки",
            ),
            Self::Close => ("✖️", "Close window", "Закрыть окно"),
            Self::Exit => ("🚪", "Exit Organazio", "Выйти из Organazio"),
        };
        (emoji, language.text(english, russian))
    }
}

fn binding_label(modifiers: u32, key: u32) -> String {
    let name = match key {
        0x20 => "Space".into(),
        0x25 => "←".into(),
        0x26 => "↑".into(),
        0x27 => "→".into(),
        0x28 => "↓".into(),
        _ => char::from_u32(key)
            .expect("binding must have a printable key")
            .to_string(),
    };
    format!(
        "Alt+{}{name}",
        if modifiers & SHIFT != 0 { "Shift+" } else { "" }
    )
}

pub fn help_rows(language: Language) -> Vec<HelpRow> {
    let mut groups: Vec<(Action, String)> = Vec::new();
    for &(modifiers, key, action) in BINDINGS {
        let label = binding_label(modifiers, key);
        if let Some((_, keys)) = groups.iter_mut().find(|(existing, _)| *existing == action) {
            keys.push_str(" / ");
            keys.push_str(&label);
        } else {
            groups.push((action, label));
        }
    }
    let mut rows: Vec<_> = groups
        .into_iter()
        .map(|(action, keys)| {
            let (emoji, description) = action.caption(language);
            HelpRow {
                emoji,
                keys,
                description,
            }
        })
        .collect();
    rows.push(HelpRow {
        emoji: "🖥️",
        keys: "Win+Ctrl+← / →".into(),
        description: language.text("Switch Windows desktop", "Переключить рабочий стол Windows"),
    });
    rows.push(HelpRow {
        emoji: "🗂️",
        keys: "Win+Tab".into(),
        description: language.text("Windows Task View", "Обзор рабочих столов Windows"),
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn hotkeys_are_unique_with_help_and_emergency_controls() {
        let mut combinations = HashSet::new();
        for &(modifiers, key, _) in BINDINGS {
            assert!(combinations.insert((modifiers, key)));
        }
        for (modifiers, key, action) in [
            (ALT, b'H' as u32, Action::Help),
            (ALT, 0x25, Action::Focus(Direction::Left)),
            (ALT | SHIFT, b'E' as u32, Action::Exit),
            (ALT | SHIFT, b'P' as u32, Action::TogglePause),
        ] {
            assert!(BINDINGS.contains(&(modifiers, key, action)));
        }
    }

    #[test]
    fn language_uses_primary_ui_language_with_english_fallback() {
        assert_eq!(Language::from_langid(0x0419), Language::Russian);
        assert_eq!(Language::from_langid(0x0819), Language::Russian);
        for id in [0x0409, 0x0809, 0x0407, 0x0000] {
            assert_eq!(Language::from_langid(id), Language::English);
        }
    }

    #[test]
    fn every_binding_is_in_help_and_aliases_are_grouped() {
        let rows = help_rows(Language::English);
        for &(modifiers, key, action) in BINDINGS {
            let (_, caption) = action.caption(Language::English);
            assert!(rows.iter().any(|row| row.description == caption
                && row.keys.contains(&binding_label(modifiers, key))));
        }
        assert_eq!(
            rows.iter()
                .filter(|row| row.description == "Focus down")
                .count(),
            1
        );
        assert!(rows.iter().all(|row| !row.emoji.is_empty()));
        assert_eq!(rows.len(), 18);
    }

    #[test]
    fn translations_preserve_keys_and_localize_all_descriptions() {
        let english = help_rows(Language::English);
        let russian = help_rows(Language::Russian);
        for (en, ru) in english.iter().zip(&russian) {
            assert_eq!(en.keys, ru.keys);
            assert_eq!(en.emoji, ru.emoji);
            assert_ne!(en.description, ru.description);
        }
    }
}
