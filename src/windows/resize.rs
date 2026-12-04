//! Состояние одного жеста и сводные замеры, без покадрового вывода.
use super::*;
use crate::model::pacing::{diagnostic_target_hz, FramePacer};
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
    targets: Vec<PendingTarget>,
    since_ns: u64,
    neighbors: BTreeMap<WindowId, NeighborMetrics>,
}

struct PendingTarget {
    id: WindowId,
    target: Rect,
    sent_ns: u64,
    confirmed: bool,
}

#[derive(Default)]
struct NeighborMetrics {
    requests: u64,
    confirmed: u64,
    total_ns: u128,
    max_ns: u64,
}

impl PendingBatch {
    pub fn push(&mut self, id: WindowId, target: Rect, now_ns: u64) {
        if self.targets.is_empty() {
            self.since_ns = now_ns;
        }
        self.targets.push(PendingTarget {
            id,
            target,
            sent_ns: now_ns,
            confirmed: false,
        });
        self.neighbors.entry(id).or_default().requests += 1;
    }

    pub fn ready(
        &mut self,
        now_ns: u64,
        mut bounds: impl FnMut(WindowId) -> Option<Rect>,
    ) -> Option<bool> {
        if self.targets.is_empty() {
            return Some(true);
        }
        let mut complete = true;
        for target in &mut self.targets {
            let matches = bounds(target.id)? == target.target;
            complete &= matches;
            if matches && !target.confirmed {
                target.confirmed = true;
                let elapsed = now_ns.saturating_sub(target.sent_ns);
                let metrics = self.neighbors.entry(target.id).or_default();
                metrics.confirmed += 1;
                metrics.total_ns += u128::from(elapsed);
                metrics.max_ns = metrics.max_ns.max(elapsed);
            }
        }
        if complete {
            self.targets.clear();
            Some(true)
        } else if now_ns.saturating_sub(self.since_ns) >= 250_000_000 {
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
    pub monitor_hz: u32,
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
        diagnostic_hz: Option<u32>,
    ) -> Self {
        let monitor_hz = super::pacing::monitor_refresh_hz(window.monitor);
        let target_hz = diagnostic_target_hz(monitor_hz, diagnostic_hz);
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
            monitor_hz,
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
        let seconds = self.started.elapsed().as_secs_f64().max(0.001);
        eprintln!(
            "Organazio: resize HWND={} PID={} result={} monitor_hz={} target_hz={} step_hz={:.1} period_us={} frames={} avg_us={} max_us={} over_budget={} missed_intervals={} waiting={} outstanding={} full_scans={} integrity_queries={} layouts={} requests={} unchanged={}",
            self.id.hwnd, self.id.pid, result,
            self.monitor_hz, self.target_hz,
            m.frames as f64 / seconds,
            self.pacer.period_ns() / 1000, m.frames,
            m.elapsed_us / u128::from(m.frames.max(1)), m.max_us, m.slow_frames,
            m.missed_intervals, m.waiting_frames, self.pending.targets.len(),
            m.full_scans, m.integrity_queries, m.layouts, m.requests, m.unchanged
        );
        for (id, metrics) in &self.pending.neighbors {
            eprintln!(
                "Organazio: resize-neighbor active_HWND={} active_PID={} HWND={} PID={} requests={} command_hz={:.1} confirmed={} unobserved={} detect_avg_us={} detect_max_us={}",
                self.id.hwnd, self.id.pid, id.hwnd, id.pid, metrics.requests,
                metrics.requests as f64 / seconds,
                metrics.confirmed, metrics.requests - metrics.confirmed,
                metrics.total_ns / u128::from(metrics.confirmed.max(1)) / 1000,
                metrics.max_ns / 1000
            );
        }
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
        batch.push(id, target, 10_000_000);
        for now in 11..250 {
            assert_eq!(
                batch.ready(now * 1_000_000, |_| Some(Rect::default())),
                Some(false)
            );
            assert_eq!(batch.targets.len(), 1);
        }
        assert_eq!(batch.ready(250_000_000, |_| Some(target)), Some(true));
        assert!(batch.targets.is_empty());
    }

    #[test]
    fn rejected_or_destroyed_target_cancels_instead_of_resubmitting_forever() {
        let id = WindowId { hwnd: 1, pid: 1 };
        let mut batch = PendingBatch::default();
        batch.push(id, Rect::default(), 0);
        assert_eq!(batch.ready(1, |_| None), None);
        assert_eq!(
            batch.ready(250_000_000, |_| Some(Rect {
                right: 100,
                ..Rect::default()
            })),
            None
        );
        assert_eq!(batch.neighbors[&id].requests, 1);
        assert_eq!(batch.neighbors[&id].confirmed, 0);
        assert_eq!(batch.neighbors[&id].total_ns, 0);
        assert_eq!(batch.targets.len(), 1);
    }

    #[test]
    fn neighbor_detection_is_independent_but_batch_barrier_is_not() {
        let fast = WindowId { hwnd: 1, pid: 1 };
        let slow = WindowId { hwnd: 2, pid: 2 };
        let target = Rect {
            right: 100,
            ..Rect::default()
        };
        let mut batch = PendingBatch::default();
        batch.push(fast, target, 1_000_000);
        batch.push(slow, target, 2_000_000);
        for now in [10_000_000, 20_000_000] {
            assert_eq!(
                batch.ready(now, |id| Some(if id == fast {
                    target
                } else {
                    Rect::default()
                })),
                Some(false)
            );
        }
        assert_eq!(batch.neighbors[&fast].confirmed, 1);
        assert_eq!(batch.neighbors[&fast].total_ns, 9_000_000);
        assert_eq!(batch.neighbors[&slow].confirmed, 0);
        assert_eq!(batch.ready(30_000_000, |_| Some(target)), Some(true));
        assert_eq!(batch.neighbors[&slow].total_ns, 28_000_000);
        assert!(batch.targets.is_empty());
        batch.push(fast, target, 40_000_000);
        assert_eq!(batch.ready(60_000_000, |_| Some(target)), Some(true));
        assert_eq!(batch.neighbors[&fast].requests, 2);
        assert_eq!(batch.neighbors[&fast].confirmed, 2);
        assert_eq!(batch.neighbors[&fast].total_ns, 29_000_000);
        assert_eq!(batch.neighbors[&fast].max_ns, 20_000_000);
    }

    #[test]
    fn detected_target_moving_away_does_not_release_barrier_or_count_twice() {
        let a = WindowId { hwnd: 1, pid: 1 };
        let b = WindowId { hwnd: 2, pid: 2 };
        let target = Rect {
            right: 100,
            ..Rect::default()
        };
        let mut batch = PendingBatch::default();
        batch.push(a, target, 0);
        batch.push(b, target, 0);
        assert_eq!(
            batch.ready(10, |id| Some(if id == a {
                target
            } else {
                Rect::default()
            })),
            Some(false)
        );
        assert_eq!(
            batch.ready(20, |id| Some(if id == b {
                target
            } else {
                Rect::default()
            })),
            Some(false)
        );
        assert_eq!(batch.ready(30, |_| Some(target)), Some(true));
        assert_eq!(batch.neighbors[&a].confirmed, 1);
        assert_eq!(batch.neighbors[&b].confirmed, 1);
        assert_eq!(batch.neighbors[&a].total_ns, 10);
        assert_eq!(batch.neighbors[&b].total_ns, 20);
    }
}
