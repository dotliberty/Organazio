#![cfg_attr(not(windows), allow(dead_code))]

use crate::model::Direction;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Help,
    Shortcuts,
    Focus(Direction),
    Swap(Direction),
    ToggleFloating,
    Tile,
    ToggleMaximize,
    Minimize,
    TogglePause,
    Close,
    Exit,
    CheckUpdates,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionSource {
    Hotkey,
    Menu,
}

pub const ALT: u32 = 1;
pub const SHIFT: u32 = 4;
pub const MENU_ACTIONS: [Action; 4] = [
    Action::Shortcuts,
    Action::TogglePause,
    Action::Exit,
    Action::CheckUpdates,
];
pub const BINDINGS: &[(u32, u32, Action)] = &[
    (ALT, b'H' as u32, Action::Help),
    (ALT, 0x25, Action::Focus(Direction::Left)),
    (ALT, b'J' as u32, Action::Focus(Direction::Down)),
    (ALT, b'K' as u32, Action::Focus(Direction::Up)),
    (ALT, b'L' as u32, Action::Focus(Direction::Right)),
    (ALT | SHIFT, b'H' as u32, Action::Swap(Direction::Left)),
    (ALT | SHIFT, b'J' as u32, Action::Swap(Direction::Down)),
    (ALT | SHIFT, b'K' as u32, Action::Swap(Direction::Up)),
    (ALT | SHIFT, b'L' as u32, Action::Swap(Direction::Right)),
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

#[derive(Clone)]
pub struct HelpRow {
    pub keys: String,
    pub description: &'static str,
    pub section: HelpSection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpSection {
    Navigation,
    Layout,
    Window,
    Management,
}

impl HelpSection {
    pub fn title(self, language: Language) -> &'static str {
        match self {
            Self::Navigation => language.text("NAVIGATION", "НАВИГАЦИЯ"),
            Self::Layout => language.text("LAYOUT", "РАСПОЛОЖЕНИЕ"),
            Self::Window => language.text("WINDOW", "ОКНО"),
            Self::Management => language.text("MANAGEMENT", "УПРАВЛЕНИЕ"),
        }
    }
}

pub fn help_sections(language: Language) -> [(HelpSection, Vec<HelpRow>); 4] {
    let rows = help_rows(language);
    [
        HelpSection::Navigation,
        HelpSection::Layout,
        HelpSection::Window,
        HelpSection::Management,
    ]
    .map(|section| {
        (
            section,
            rows.iter()
                .filter(|row| row.section == section)
                .cloned()
                .collect(),
        )
    })
}

impl Action {
    pub fn dismisses_panel(self, source: ActionSource) -> bool {
        source == ActionSource::Menu && !matches!(self, Self::Help | Self::Shortcuts)
    }

    pub fn caption(self, language: Language) -> (&'static str, &'static str) {
        let (emoji, english, russian) = match self {
            Self::Help => ("🐉", "Menu", "Меню"),
            Self::Shortcuts => ("⌨️", "Keys", "Клавиши"),
            Self::Focus(Direction::Left) => ("⬅️", "Focus left", "Фокус влево"),
            Self::Focus(Direction::Down) => ("⬇️", "Focus down", "Фокус вниз"),
            Self::Focus(Direction::Up) => ("⬆️", "Focus up", "Фокус вверх"),
            Self::Focus(Direction::Right) => ("➡️", "Focus right", "Фокус вправо"),
            Self::Swap(Direction::Left) => ("🔀", "Swap left", "Обмен влево"),
            Self::Swap(Direction::Down) => ("🔀", "Swap down", "Обмен вниз"),
            Self::Swap(Direction::Up) => ("🔀", "Swap up", "Обмен вверх"),
            Self::Swap(Direction::Right) => ("🔀", "Swap right", "Обмен вправо"),
            Self::ToggleFloating => ("🪶", "Float", "Плавающее"),
            Self::Tile => ("🧩", "Grid", "Сетка"),
            Self::ToggleMaximize => ("🔲", "Maximize", "Развернуть"),
            Self::Minimize => ("📥", "Minimize", "Свернуть"),
            Self::TogglePause => ("⏯️", "Pause", "Пауза"),
            Self::Close => ("✖️", "Close window", "Закрыть окно"),
            Self::Exit => ("🚪", "Exit", "Выход"),
            Self::CheckUpdates => ("↓", "Check updates", "Обновления"),
        };
        (emoji, language.text(english, russian))
    }

    pub fn menu_label(self, language: Language, paused: bool) -> &'static str {
        if self == Self::TogglePause && paused {
            language.text("Resume", "Продолжить")
        } else {
            self.caption(language).1
        }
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
            let (_, description) = action.caption(language);
            HelpRow {
                keys,
                description,
                section: match action {
                    Action::Focus(_) => HelpSection::Navigation,
                    Action::Swap(_) | Action::ToggleFloating | Action::Tile => HelpSection::Layout,
                    Action::ToggleMaximize | Action::Minimize | Action::Close => {
                        HelpSection::Window
                    }
                    _ => HelpSection::Management,
                },
            }
        })
        .collect();
    rows.push(HelpRow {
        keys: "Win+Ctrl+← / →".into(),
        description: language.text("Desktops", "Рабочие столы"),
        section: HelpSection::Navigation,
    });
    rows.push(HelpRow {
        keys: "Win+Tab".into(),
        description: language.text("Overview", "Обзор"),
        section: HelpSection::Navigation,
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn help_has_four_complete_nonduplicated_localized_sections() {
        for language in [Language::Russian, Language::English] {
            let sections = help_sections(language);
            assert_eq!(
                sections
                    .iter()
                    .map(|(_, rows)| rows.len())
                    .collect::<Vec<_>>(),
                vec![6, 6, 3, 3]
            );
            let mut keys = HashSet::new();
            for (section, rows) in sections {
                assert!(!section.title(language).is_empty());
                for row in rows {
                    assert_eq!(row.section, section);
                    assert!(keys.insert(row.keys));
                }
            }
            assert_eq!(keys.len(), help_rows(language).len());
        }
    }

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
        assert!(rows.iter().all(|row| !row.description.is_empty()));
        assert_eq!(rows.len(), 18);
    }

    #[test]
    fn menu_reuses_real_actions_and_pause_has_a_resume_label() {
        assert_eq!(
            MENU_ACTIONS,
            [
                Action::Shortcuts,
                Action::TogglePause,
                Action::Exit,
                Action::CheckUpdates
            ]
        );
        for language in [Language::English, Language::Russian] {
            assert_ne!(
                Action::TogglePause.menu_label(language, false),
                Action::TogglePause.menu_label(language, true)
            );
            for action in [Action::Shortcuts, Action::Exit] {
                assert_eq!(
                    action.menu_label(language, false),
                    action.menu_label(language, true)
                );
            }
        }
    }

    #[test]
    fn immediate_menu_actions_dismiss_but_navigation_and_hotkeys_do_not() {
        for action in MENU_ACTIONS {
            assert_eq!(
                action.dismisses_panel(ActionSource::Menu),
                action != Action::Shortcuts
            );
            assert!(!action.dismisses_panel(ActionSource::Hotkey));
        }
        assert!(!Action::Help.dismisses_panel(ActionSource::Menu));
    }

    #[test]
    fn translations_preserve_keys_and_localize_all_descriptions() {
        let english = help_rows(Language::English);
        let russian = help_rows(Language::Russian);
        for (en, ru) in english.iter().zip(&russian) {
            assert_eq!(en.keys, ru.keys);
            assert_eq!(en.section, ru.section);
            assert_ne!(en.description, ru.description);
        }
    }
}
