//! Состояние одного жеста и сводные замеры, без покадрового вывода.
use super::*;
use crate::model::pacing::FramePacer;
use crate::model::ResizeValidation;
use std::time::Duration;

#[derive(Default)]
pub(super) struct ResizeMetrics {
    pub frames: u64,
    pub full_scans: u64,
    pub integrity_queries: u64,
    pub layouts: u64,
    pub requests: u64,
    pub unchanged: u64,
    elapsed_us: u128,
    max_us: u128,
    slow_frames: u64,
    pub missed_intervals: u64,
    pub waiting_frames: u64,
}

impl ResizeMetrics {
    pub fn record(&mut self, elapsed: Duration, budget_ns: u64) {
        self.frames += 1;
        self.elapsed_us += elapsed.as_micros();
        self.max_us = self.max_us.max(elapsed.as_micros());
        self.slow_frames += u64::from(elapsed.as_nanos() > u128::from(budget_ns));
    }
}

/// Не более одной принятой, но ещё не подтверждённой партии ASYNC-команд.
#[derive(Default)]
pub(super) struct PendingBatch {
    targets: Vec<(WindowId, Rect)>,
    since_ms: u64,
}

impl PendingBatch {
    pub fn push(&mut self, id: WindowId, target: Rect, now_ms: u64) {
        if self.targets.is_empty() {
            self.since_ms = now_ms;
        }
        self.targets.push((id, target));
    }

    pub fn ready(
        &mut self,
        now_ms: u64,
        mut bounds: impl FnMut(WindowId) -> Option<Rect>,
    ) -> Option<bool> {
        if self.targets.is_empty() {
            return Some(true);
        }
        let mut complete = true;
        for &(id, target) in &self.targets {
            complete &= bounds(id)? == target;
        }
        if complete {
            self.targets.clear();
            Some(true)
        } else if now_ms.saturating_sub(self.since_ms) >= 250 {
            None
        } else {
            Some(false)
        }
    }
}

pub(super) struct ResizeSession {
    pub id: WindowId,
    pub snapshot: Snapshot,
    pub monitor: isize,
    pub area: Rect,
    pub order: Vec<WindowId>,
    pub before: Rect,
    pub initial: GridLayout,
    pub preview: Vec<Rect>,
    pub promotion: Option<Direction>,
    pub last_bounds: Option<Rect>,
    pub validation: ResizeValidation,
    pub metrics: ResizeMetrics,
    pub pacer: FramePacer,
    pub target_hz: u32,
    pub pending: PendingBatch,
    pub cancel_reason: &'static str,
    started: Instant,
    reported: Cell<bool>,
}

impl ResizeSession {
    pub fn new(
        window: Observed,
        snapshot: Snapshot,
        order: Vec<WindowId>,
        initial: GridLayout,
        before: Rect,
        preview: Vec<Rect>,
    ) -> Self {
        let target_hz = super::pacing::monitor_refresh_hz(window.monitor);
        Self {
            id: window.id,
            monitor: window.monitor,
            area: window.area,
            snapshot,
            order,
            initial,
            before,
            preview,
            promotion: None,
            last_bounds: None,
            validation: ResizeValidation::default(),
            metrics: ResizeMetrics::default(),
            pacer: FramePacer::new(target_hz, 0),
            target_hz,
            pending: PendingBatch::default(),
            cancel_reason: "cancelled-context",
            started: Instant::now(),
            reported: Cell::new(false),
        }
    }

    pub fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    pub fn now_ns(&self) -> u64 {
        self.started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
    }

    pub fn remaining_ns(&self) -> u64 {
        self.pacer.remaining(self.now_ns())
    }

    pub fn report(&self, result: &str) {
        if self.reported.replace(true) {
            return;
        }
        let m = &self.metrics;
        eprintln!(
            "Organazio: resize HWND={} PID={} result={} target_hz={} step_hz={:.1} period_us={} frames={} avg_us={} max_us={} over_budget={} missed_intervals={} waiting={} outstanding={} full_scans={} integrity_queries={} layouts={} requests={} unchanged={}",
            self.id.hwnd, self.id.pid, result,
            self.target_hz,
            m.frames as f64 / self.started.elapsed().as_secs_f64().max(0.001),
            self.pacer.period_ns() / 1000, m.frames,
            m.elapsed_us / u128::from(m.frames.max(1)), m.max_us, m.slow_frames,
            m.missed_intervals, m.waiting_frames, self.pending.targets.len(),
            m.full_scans, m.integrity_queries, m.layouts, m.requests, m.unchanged
        );
    }

    pub fn layout_at(&mut self, after: Rect) -> GridLayout {
        let mut layout = self.initial.clone();
        if let Some(index) = self.order.iter().position(|&id| id == self.id) {
            if self.promotion.is_none() {
                self.promotion =
                    self.initial
                        .promotion_direction(self.area, index, self.before, after, GAP);
            }
            if let Some(side) = self.promotion {
                if layout.promote(self.area, index, side, after, GAP) {
                    return layout;
                }
            }
            layout.resize(self.area, index, self.before, after, GAP);
        }
        layout
    }

    pub fn neighbor_updates(&self, cells: &[Rect]) -> Vec<(WindowId, Rect)> {
        self.order
            .iter()
            .zip(cells)
            .enumerate()
            .filter(|(index, (id, cell))| {
                **id != self.id && self.preview.get(*index) != Some(*cell)
            })
            .map(|(_, (&id, &cell))| (id, cell))
            .collect()
    }

    pub fn matches(&self, current: &Snapshot, group: &Group) -> bool {
        self.snapshot == *current
            && self.order == group.order
            && current.windows.iter().any(|window| {
                window.id == self.id && window.monitor == self.monitor && window.area == self.area
            })
    }
}

impl Drop for ResizeSession {
    fn drop(&mut self) {
        self.report("dropped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_metrics_count_handler_time_not_gesture_or_browser_render_time() {
        let mut metrics = ResizeMetrics::default();
        for milliseconds in [1, 35, 5] {
            metrics.record(Duration::from_millis(milliseconds), 33_000_000);
        }
        assert_eq!(metrics.frames, 3);
        assert_eq!(metrics.elapsed_us, 41000);
        assert_eq!(metrics.max_us, 35000);
        assert_eq!(metrics.slow_frames, 1);
        assert_eq!(metrics.elapsed_us / u128::from(metrics.frames), 13666);
    }

    #[test]
    fn pending_batch_waits_for_all_targets_without_queuing_more_commands() {
        let id = WindowId { hwnd: 1, pid: 1 };
        let target = Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        };
        let mut batch = PendingBatch::default();
        assert_eq!(batch.ready(0, |_| None), Some(true));
        batch.push(id, target, 10);
        for now in 11..250 {
            assert_eq!(batch.ready(now, |_| Some(Rect::default())), Some(false));
            assert_eq!(batch.targets.len(), 1);
        }
        assert_eq!(batch.ready(250, |_| Some(target)), Some(true));
        assert!(batch.targets.is_empty());
    }

    #[test]
    fn rejected_or_destroyed_target_cancels_instead_of_resubmitting_forever() {
        let id = WindowId { hwnd: 1, pid: 1 };
        let mut batch = PendingBatch::default();
        batch.push(id, Rect::default(), 0);
        assert_eq!(batch.ready(1, |_| None), None);
        assert_eq!(
            batch.ready(250, |_| Some(Rect {
                right: 100,
                ..Rect::default()
            })),
            None
        );
    }
}
