//! Отдельный ACK активного окна не подтверждает соседскую раскладку.
use super::resize::PendingStatus;
use super::Rect;

#[derive(Default)]
pub(super) struct ActiveResize {
    pending: Option<(Rect, u64)>,
    unobserved_target: Option<Rect>,
    disabled: bool,
    pub requests: u64,
    pub confirmed: u64,
    pub unobserved: u64,
    pub late_observed: u64,
}

impl ActiveResize {
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn disabled(&self) -> bool {
        self.disabled
    }

    pub fn submit(&mut self, target: Rect, now_ns: u64) {
        debug_assert!(self.pending.is_none() && !self.disabled);
        self.pending = Some((target, now_ns));
        self.requests += 1;
    }

    pub fn observe(&mut self, actual: Rect, now_ns: u64) -> PendingStatus {
        let Some((step, sent_ns)) = self.pending else {
            if self.unobserved_target == Some(actual) {
                self.unobserved_target = None;
                self.late_observed += 1;
            }
            return PendingStatus::Ready;
        };
        if actual == step {
            self.pending = None;
            self.confirmed += 1;
            PendingStatus::Ready
        } else if now_ns.saturating_sub(sent_ns) >= 250_000_000 {
            // Прекращаем точное ожидание, не утверждая отмену принятой ОС команды.
            self.pending = None;
            self.unobserved_target = Some(step);
            self.unobserved += 1;
            self.disabled = true;
            PendingStatus::Stalled
        } else {
            PendingStatus::Waiting
        }
    }

    pub fn reject(&mut self) {
        debug_assert!(self.pending.is_none());
        self.disabled = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_ack_is_separate_and_only_one_request_is_pending() {
        let step = Rect {
            left: 0,
            top: 0,
            right: 200,
            bottom: 200,
        };
        let goal = Rect { left: 100, ..step };
        let mut active = ActiveResize::default();
        active.submit(step, 0);
        assert_eq!(active.observe(goal, 1), PendingStatus::Waiting);
        assert!(active.pending());
        assert_eq!(active.observe(step, 2), PendingStatus::Ready);
        assert!(!active.pending());
        active.submit(goal, 3);
        assert_eq!(active.observe(goal, 4), PendingStatus::Ready);
        assert!(!active.pending());
        assert_eq!(active.confirmed, 2);
        assert!(!active.disabled());
    }

    #[test]
    fn mouse_overwrite_disables_only_physical_guard_without_claiming_ack_or_cancellation() {
        let step = Rect {
            left: 0,
            top: 0,
            right: 200,
            bottom: 200,
        };
        let goal = Rect { left: 100, ..step };
        let mut active = ActiveResize::default();
        active.submit(step, 0);
        assert_eq!(active.observe(goal, 250_000_000), PendingStatus::Stalled);
        assert!(!active.pending());
        assert!(active.disabled());
        assert_eq!(active.confirmed, 0);
        assert_eq!(active.unobserved, 1);
        assert_eq!(active.requests, 1);
        assert_eq!(active.observe(step, 250_000_001), PendingStatus::Ready);
        assert!(!active.pending());
        assert!(active.disabled());
        assert_eq!(active.late_observed, 1);
        assert_eq!(active.confirmed, 0);
    }
}
