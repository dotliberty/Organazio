//! Отдельный ACK активного окна не подтверждает соседскую раскладку.
use super::resize::PendingStatus;
use super::Rect;

#[derive(Default)]
pub(super) struct ActiveResize {
    pending: Option<(Rect, u64)>,
    goal: Option<Rect>,
    pub requests: u64,
    pub confirmed: u64,
}

impl ActiveResize {
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn has_work(&self) -> bool {
        self.pending.is_some() || self.goal.is_some()
    }

    pub fn goal(&self) -> Option<Rect> {
        self.goal
    }

    pub fn submit(&mut self, step: Rect, goal: Rect, now_ns: u64) {
        debug_assert!(self.pending.is_none());
        self.pending = Some((step, now_ns));
        self.goal = Some(goal);
        self.requests += 1;
    }

    pub fn observe(&mut self, actual: Rect, now_ns: u64) -> PendingStatus {
        let Some((step, sent_ns)) = self.pending else {
            if self.goal == Some(actual) {
                self.goal = None;
            }
            return PendingStatus::Ready;
        };
        if actual == step {
            self.pending = None;
            self.confirmed += 1;
            if self.goal == Some(step) {
                self.goal = None;
            }
            PendingStatus::Ready
        } else if now_ns.saturating_sub(sent_ns) >= 250_000_000 {
            PendingStatus::Stalled
        } else {
            PendingStatus::Waiting
        }
    }

    /// Только неотправленная вторая фаза; принятую ОС команду не отменяет.
    pub fn discard_goal(&mut self) {
        debug_assert!(self.pending.is_none());
        self.goal = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_ack_waits_and_intermediate_does_not_finish_the_goal() {
        let step = Rect {
            left: 0,
            top: 0,
            right: 200,
            bottom: 200,
        };
        let goal = Rect { left: 100, ..step };
        let mut active = ActiveResize::default();
        active.submit(step, goal, 0);
        assert_eq!(active.observe(goal, 1), PendingStatus::Waiting);
        assert!(active.pending());
        assert_eq!(active.observe(step, 2), PendingStatus::Ready);
        assert!(!active.pending());
        assert_eq!(active.goal(), Some(goal));
        active.submit(goal, goal, 3);
        assert_eq!(active.observe(goal, 4), PendingStatus::Ready);
        assert!(!active.has_work());
        assert_eq!(active.confirmed, 2);
        active.submit(step, goal, 5);
        assert_eq!(active.observe(step, 6), PendingStatus::Ready);
        assert_eq!(active.observe(goal, 7), PendingStatus::Ready);
        assert!(
            !active.has_work(),
            "неотправленная вторая фаза не нужна, если цель уже достигнута"
        );
    }

    #[test]
    fn timeout_is_not_ack_or_cancellation_and_release_discards_only_unsent_phase() {
        let step = Rect {
            left: 0,
            top: 0,
            right: 200,
            bottom: 200,
        };
        let goal = Rect { left: 100, ..step };
        let mut active = ActiveResize::default();
        active.submit(step, goal, 0);
        assert_eq!(active.observe(goal, 250_000_000), PendingStatus::Stalled);
        assert!(active.pending());
        assert_eq!(active.requests, 1);
        assert_eq!(active.observe(step, 250_000_001), PendingStatus::Ready);
        active.discard_goal();
        assert!(!active.has_work());
    }
}
