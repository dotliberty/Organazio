//! Переиспользование readonly-результатов строго внутри одного шага.
//! Проверки перед командами не используют эту таблицу.
use super::{Guid, WindowId};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Membership {
    Here,
    Other,
    Unknown,
}

pub(super) struct FrameMembership {
    desktop: Guid,
    checked: BTreeMap<WindowId, Membership>,
    hits: u64,
    queries: u64,
}

impl FrameMembership {
    pub fn new(desktop: Guid) -> Self {
        Self {
            desktop,
            checked: BTreeMap::new(),
            hits: 0,
            queries: 0,
        }
    }

    pub fn check(
        &mut self,
        id: WindowId,
        query: impl FnOnce() -> (Option<bool>, Option<Guid>),
    ) -> Membership {
        if let Some(&known) = self.checked.get(&id) {
            self.hits += 1;
            return known;
        }
        self.queries += 1;
        let result = match query() {
            (Some(true), Some(found)) if found == self.desktop => Membership::Here,
            (None, _) | (_, None) => Membership::Unknown,
            _ => Membership::Other,
        };
        self.checked.insert(id, result);
        result
    }

    pub fn counters(&self) -> (u64, u64) {
        (self.hits, self.queries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readonly_pair_is_reused_but_new_frame_pid_and_desktop_are_fresh() {
        let desktop = Guid {
            a: 1,
            ..Guid::default()
        };
        let id = WindowId { hwnd: 1, pid: 7 };
        let mut frame = FrameMembership::new(desktop);
        assert_eq!(
            frame.check(id, || (Some(true), Some(desktop))),
            Membership::Here
        );
        assert_eq!(
            frame.check(id, || panic!("повторный readonly COM")),
            Membership::Here
        );
        assert_eq!(frame.counters(), (1, 1));
        let other = Guid { a: 2, ..desktop };
        assert_eq!(
            frame.check(WindowId { pid: 8, ..id }, || (Some(true), Some(other))),
            Membership::Other
        );
        let mut next = FrameMembership::new(desktop);
        assert_eq!(
            next.check(id, || (Some(true), Some(other))),
            Membership::Other
        );
        let mut changed_desktop = FrameMembership::new(other);
        assert_eq!(
            changed_desktop.check(id, || (Some(true), Some(desktop))),
            Membership::Other
        );
    }

    #[test]
    fn unknown_is_not_assumed_safe_and_cannot_poison_next_frame() {
        let id = WindowId { hwnd: 1, pid: 7 };
        let desktop = Guid {
            a: 1,
            ..Guid::default()
        };
        let mut frame = FrameMembership::new(desktop);
        assert_eq!(
            frame.check(id, || (None, Some(desktop))),
            Membership::Unknown
        );
        assert_eq!(
            frame.check(id, || panic!("Unknown тоже локален")),
            Membership::Unknown
        );
        let mut next = FrameMembership::new(desktop);
        assert_eq!(
            next.check(id, || (Some(true), Some(desktop))),
            Membership::Here
        );
    }

    #[test]
    fn cached_readonly_result_is_not_authority_for_command_after_context_change() {
        let id = WindowId { hwnd: 1, pid: 7 };
        let desktop = Guid {
            a: 1,
            ..Guid::default()
        };
        let mut frame = FrameMembership::new(desktop);
        frame.check(id, || (Some(true), Some(desktop)));
        let fresh_contains = Some(false);
        assert_eq!(frame.check(id, || panic!("readonly")), Membership::Here);
        assert_ne!(
            fresh_contains,
            Some(true),
            "проверка перед командой обязана отказать"
        );
    }
}
