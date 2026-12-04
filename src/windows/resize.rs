//! Состояние одного жеста и сводные замеры, без покадрового вывода.
use super::resize_trace::{ResizeTrace, TargetTrace, Transition};
use super::*;
use crate::model::pacing::{diagnostic_target_hz, FramePacer};
use crate::model::resize_feedback::RecoveryGate;
use crate::model::ResizeValidation;
use std::cell::RefCell;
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
    pub stalls: u64,
    pub recoveries: u64,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PendingStatus {
    Ready,
    Waiting,
    Stalled,
    Missing,
}

struct PendingTarget {
    id: WindowId,
    target: Rect,
    sent_ns: u64,
    confirmed: bool,
    actual: Option<Rect>,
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
            actual: None,
        });
        self.neighbors.entry(id).or_default().requests += 1;
    }

    #[cfg(test)]
    pub fn ready(
        &mut self,
        now_ns: u64,
        bounds: impl FnMut(WindowId) -> Option<Rect>,
    ) -> PendingStatus {
        self.observe(now_ns, bounds, |_, _| {})
    }

    fn observe(
        &mut self,
        now_ns: u64,
        mut bounds: impl FnMut(WindowId) -> Option<Rect>,
        mut observed: impl FnMut(PendingStatus, &[PendingTarget]),
    ) -> PendingStatus {
        if self.targets.is_empty() {
            return PendingStatus::Ready;
        }
        let mut complete = true;
        for target in &mut self.targets {
            target.actual = bounds(target.id);
            let Some(actual) = target.actual else {
                observed(PendingStatus::Missing, &self.targets);
                return PendingStatus::Missing;
            };
            let matches = actual == target.target;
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
        let status = if complete {
            PendingStatus::Ready
        } else if now_ns.saturating_sub(self.since_ns) >= 250_000_000 {
            PendingStatus::Stalled
        } else {
            PendingStatus::Waiting
        };
        observed(status, &self.targets);
        if complete {
            self.targets.clear();
        }
        status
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
    confirmed_layout: GridLayout,
    confirmed_input: Rect,
    confirmed_promotion: Option<Direction>,
    submitted_layout: Option<(GridLayout, Option<Direction>, Rect)>,
    recovery: Option<RecoveryGate>,
    started: Instant,
    reported: Cell<bool>,
    trace: RefCell<ResizeTrace>,
    pending_status: PendingStatus,
    observed_input: Rect,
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
            initial: initial.clone(),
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
            confirmed_layout: initial,
            confirmed_input: before,
            confirmed_promotion: None,
            submitted_layout: None,
            recovery: None,
            started: Instant::now(),
            reported: Cell::new(false),
            trace: RefCell::new(ResizeTrace::new()),
            pending_status: PendingStatus::Ready,
            observed_input: before,
        }
    }

    pub fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    pub fn observe_input(&mut self, input: Rect) {
        self.observed_input = input;
    }

    pub fn now_ns(&self) -> u64 {
        self.started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
    }

    pub fn remaining_ns(&self) -> u64 {
        self.pacer.remaining(self.now_ns())
    }

    pub fn unchanged_at(&self, after: Rect) -> bool {
        self.last_bounds == Some(after)
            && self.pending.targets.is_empty()
            && self.submitted_layout.is_none()
            && self.recovery.is_none()
    }

    pub fn observe_pending(
        &mut self,
        now_ns: u64,
        bounds: impl FnMut(WindowId) -> Option<Rect>,
    ) -> PendingStatus {
        let watched = self.recovery.is_some() || self.pending_status == PendingStatus::Stalled;
        let previous = self.pending_status;
        let mut targets = Vec::new();
        let status = self.pending.observe(now_ns, bounds, |status, pending| {
            if status != previous
                && (matches!(status, PendingStatus::Stalled | PendingStatus::Missing)
                    || (status == PendingStatus::Ready && watched))
            {
                targets = pending
                    .iter()
                    .map(|target| TargetTrace {
                        id: target.id,
                        target: target.target,
                        actual: target.actual,
                    })
                    .collect();
            }
        });
        if status != self.pending_status
            && (matches!(status, PendingStatus::Stalled | PendingStatus::Missing)
                || (status == PendingStatus::Ready && watched))
        {
            self.record_transition(
                now_ns,
                match status {
                    PendingStatus::Ready
                        if self.recovery.as_ref().is_some_and(RecoveryGate::attempted) =>
                    {
                        "recovery-confirmed"
                    }
                    PendingStatus::Ready => "late-original-confirmed",
                    PendingStatus::Stalled => "target-timeout",
                    _ => "target-missing",
                },
                Self::status_name(self.pending_status),
                Self::status_name(status),
                targets,
            );
        }
        self.pending_status = status;
        if status == PendingStatus::Ready {
            if let Some((layout, promotion, input)) = self.submitted_layout.take() {
                self.confirmed_layout = layout;
                self.confirmed_promotion = promotion;
                self.confirmed_input = input;
            }
            if self.recovery.as_ref().is_some_and(|gate| !gate.attempted()) {
                // Поздний ответ исходной партии: проба больше не нужна.
                self.recovery = None;
            }
        }
        status
    }

    pub fn stalled(&mut self) {
        if self.recovery.is_none() {
            self.recovery = Some(RecoveryGate::new(
                self.last_bounds.unwrap_or(self.before),
                self.confirmed_input,
            ));
            self.metrics.stalls += 1;
        }
    }

    pub fn prepare_recovery(&mut self, after: Rect) -> Option<GridLayout> {
        self.observed_input = after;
        let gate = self.recovery.as_mut()?;
        if !gate.can_recover(after) {
            return None;
        }
        gate.mark_attempted();
        self.record_transition(
            self.now_ns(),
            "recovery-prepared",
            "stalled",
            "recovering",
            self.target_trace(),
        );
        // Это прекращает ожидание старой цели, а не отменяет ASYNC-команду в ОС.
        self.pending.targets.clear();
        self.submitted_layout = None;
        self.promotion = self.confirmed_promotion;
        self.preview.clear();
        self.last_bounds = None;
        self.metrics.recoveries += 1;
        Some(self.confirmed_layout.clone())
    }

    pub fn resume_if_safe(&mut self, after: Rect) -> bool {
        self.observed_input = after;
        if let Some(gate) = &self.recovery {
            if !gate.attempted() || !gate.returned_to_safe(after) {
                return false;
            }
            self.recovery = None;
            self.record_transition(
                self.now_ns(),
                "safe-resume",
                "recovering",
                "ready",
                Vec::new(),
            );
        }
        true
    }

    pub fn submitted(&mut self, layout: GridLayout, after: Option<Rect>) {
        self.preview = layout.cells(self.area, GAP);
        self.last_bounds = after;
        if let Some(after) = after {
            self.observed_input = after;
        }
        self.submitted_layout = Some((
            layout,
            self.promotion,
            after.unwrap_or(self.confirmed_input),
        ));
        self.pending_status = if self.pending.targets.is_empty() {
            PendingStatus::Ready
        } else {
            PendingStatus::Waiting
        };
        if after.is_none() {
            self.record_transition(
                self.now_ns(),
                "recovery-submitted",
                "recovering",
                Self::status_name(self.pending_status),
                self.target_trace(),
            );
        }
    }

    pub fn final_layout(
        &mut self,
        after: Rect,
        mut bounds: impl FnMut(WindowId) -> Option<Rect>,
    ) -> (GridLayout, bool) {
        self.observed_input = after;
        let reason = if !self.pending.targets.is_empty() {
            "final-pending"
        } else if !self.resume_if_safe(after) {
            "final-unsafe-return"
        } else {
            let layout = self.layout_at(after);
            let cells = layout.cells(self.area, GAP);
            if cells.len() != self.order.len() {
                self.record_transition(
                    self.now_ns(),
                    "final-cell-count-mismatch",
                    "active",
                    "confirmed-fallback",
                    Vec::new(),
                );
                return (self.confirmed_layout.clone(), true);
            }
            let mut mismatch = Vec::new();
            let matches = self.order.iter().zip(&cells).all(|(&id, &cell)| {
                if id == self.id {
                    return true;
                }
                let actual = bounds(id);
                if actual != Some(cell) {
                    mismatch.push(TargetTrace {
                        id,
                        target: cell,
                        actual,
                    });
                    return false;
                }
                true
            });
            if matches {
                self.record_transition(
                    self.now_ns(),
                    "final-current",
                    "active",
                    "finished",
                    Vec::new(),
                );
                return (layout, false);
            }
            self.record_transition(
                self.now_ns(),
                "final-neighbor-mismatch",
                "active",
                "confirmed-fallback",
                mismatch,
            );
            return (self.confirmed_layout.clone(), true);
        };
        self.record_transition(
            self.now_ns(),
            reason,
            "active",
            "confirmed-fallback",
            self.target_trace(),
        );
        (self.confirmed_layout.clone(), true)
    }

    fn status_name(status: PendingStatus) -> &'static str {
        match status {
            PendingStatus::Ready => "ready",
            PendingStatus::Waiting => "waiting",
            PendingStatus::Stalled => "stalled",
            PendingStatus::Missing => "missing",
        }
    }

    fn target_trace(&self) -> Vec<TargetTrace> {
        self.pending
            .targets
            .iter()
            .map(|target| TargetTrace {
                id: target.id,
                target: target.target,
                actual: target.actual,
            })
            .collect()
    }

    fn record_transition(
        &mut self,
        at_ns: u64,
        event: &'static str,
        from: &'static str,
        to: &'static str,
        targets: Vec<TargetTrace>,
    ) {
        let recovery_command = event != "recovery-prepared"
            && self.recovery.as_ref().is_some_and(RecoveryGate::attempted);
        self.trace.get_mut().record(Transition {
            at_ns,
            event,
            from,
            to,
            input: self.observed_input,
            requested_input: self.last_bounds,
            safe_input: self.confirmed_input,
            confirmed: self
                .order
                .iter()
                .copied()
                .zip(self.confirmed_layout.cells(self.area, GAP))
                .collect(),
            promotion: self.promotion,
            recovery_command,
            targets,
        });
    }

    pub fn report(&self, result: &str) {
        if self.reported.replace(true) {
            return;
        }
        let m = &self.metrics;
        let seconds = self.started.elapsed().as_secs_f64().max(0.001);
        eprintln!(
            "Organazio: resize HWND={} PID={} result={} monitor_hz={} target_hz={} step_hz={:.1} period_us={} frames={} avg_us={} max_us={} over_budget={} missed_intervals={} waiting={} outstanding={} full_scans={} integrity_queries={} layouts={} requests={} unchanged={} stalls={} recoveries={} gesture={}",
            self.id.hwnd, self.id.pid, result,
            self.monitor_hz, self.target_hz,
            m.frames as f64 / seconds,
            self.pacer.period_ns() / 1000, m.frames,
            m.elapsed_us / u128::from(m.frames.max(1)), m.max_us, m.slow_frames,
            m.missed_intervals, m.waiting_frames, self.pending.targets.len(),
            m.full_scans, m.integrity_queries, m.layouts, m.requests, m.unchanged,
            m.stalls, m.recoveries, self.trace.borrow().id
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
        self.trace.borrow_mut().report(self.id);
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
    fn trace_keeps_each_neighbors_actual_bounds_before_ready_clears_batch() {
        let mut session = session(3);
        let target = Rect {
            right: 100,
            bottom: 200,
            ..Rect::default()
        };
        let neighbors = session.order[1..].to_vec();
        for &id in &neighbors {
            session.pending.push(id, target, 0);
        }
        let mut reads = 0;
        assert_eq!(
            session.observe_pending(300_000_000, |id| {
                reads += 1;
                Some(if id == neighbors[0] {
                    target
                } else {
                    Rect::default()
                })
            }),
            PendingStatus::Stalled
        );
        assert_eq!(reads, 2);
        {
            let trace = session.trace.borrow();
            assert_eq!(trace.last().targets.len(), 2);
            assert_eq!(trace.last().targets[0].actual, Some(target));
            assert_eq!(trace.last().targets[1].actual, Some(Rect::default()));
        }
        session.stalled();
        assert_eq!(
            session.observe_pending(400_000_000, |_| Some(target)),
            PendingStatus::Ready
        );
        assert!(session.pending.targets.is_empty());
        let trace = session.trace.borrow();
        assert_eq!(trace.last().event, "late-original-confirmed");
        assert!(trace
            .last()
            .targets
            .iter()
            .all(|target_trace| target_trace.actual == Some(target)));
        assert_eq!(trace.last().targets.len(), 2);
    }

    #[test]
    fn characterizes_repeated_same_and_nearby_rejections_in_one_gesture() {
        for count in [2, 4] {
            let mut session = session(count);
            let safe = session.before;
            let good_cells = session.initial.cells(session.area, GAP);
            let mut now = 0;
            for delta in [80, 80, 81] {
                let failed = Rect {
                    right: safe.right + delta,
                    ..safe
                };
                submit(&mut session, failed, now);
                now += 300_000_000;
                assert_eq!(
                    acknowledge(&mut session, now, &good_cells),
                    PendingStatus::Stalled
                );
                session.stalled();
                let logged = session.trace.borrow().events().len();
                for offset in [1, 2, 1, 0] {
                    assert_eq!(
                        acknowledge(&mut session, now + 1, &good_cells),
                        PendingStatus::Stalled
                    );
                    assert!(session
                        .prepare_recovery(Rect {
                            right: safe.right + 1 + offset,
                            ..safe
                        })
                        .is_none());
                }
                assert_eq!(session.trace.borrow().events().len(), logged);
                let layout = session.prepare_recovery(safe).unwrap();
                for (id, cell) in session.neighbor_updates(&good_cells) {
                    session.pending.push(id, cell, now);
                }
                session.submitted(layout, None);
                assert_eq!(
                    acknowledge(&mut session, now + 10, &good_cells),
                    PendingStatus::Ready
                );
                assert!(session.resume_if_safe(safe));
                now += 20;
            }
            // Характеристика дефекта: бюджет сбрасывается после каждого восстановления.
            assert_eq!(session.metrics.stalls, 3);
            assert_eq!(session.metrics.recoveries, 3);
            let events = session.trace.borrow().events();
            for name in [
                "target-timeout",
                "recovery-prepared",
                "recovery-submitted",
                "recovery-confirmed",
                "safe-resume",
            ] {
                assert_eq!(events.iter().filter(|&&event| event == name).count(), 3);
            }
            let (layout, fallback) =
                session.final_layout(safe, |id| good_cells.get(id.hwnd as usize - 1).copied());
            assert!(!fallback);
            assert_eq!(layout, session.initial);
        }
    }

    #[test]
    fn trace_distinguishes_final_fallback_reasons_without_extra_bounds_reads() {
        let mut pending = session(2);
        let failed = Rect {
            right: pending.before.right + 80,
            ..pending.before
        };
        submit(&mut pending, failed, 0);
        pending.final_layout(failed, |_| {
            panic!("pending finalization must not query bounds")
        });
        assert_eq!(
            pending.trace.borrow().events().last(),
            Some(&"final-pending")
        );

        let mut mismatch = session(2);
        let mut reads = 0;
        mismatch.final_layout(mismatch.before, |_| {
            reads += 1;
            Some(Rect::default())
        });
        assert_eq!(reads, 1);
        assert_eq!(
            mismatch.trace.borrow().events().last(),
            Some(&"final-neighbor-mismatch")
        );
        let mut malformed = session(2);
        malformed.order.push(WindowId { hwnd: 3, pid: 7 });
        malformed.final_layout(malformed.before, |_| panic!("invalid cell count"));
        assert_eq!(
            malformed.trace.borrow().events().last(),
            Some(&"final-cell-count-mismatch")
        );
    }

    fn session(count: usize) -> ResizeSession {
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let initial = GridLayout::new(count);
        let cells = initial.cells(area, GAP);
        let order: Vec<_> = (1..=count)
            .map(|hwnd| WindowId {
                hwnd: hwnd as isize,
                pid: 7,
            })
            .collect();
        ResizeSession::new(
            Observed {
                id: order[0],
                monitor: 10,
                area,
            },
            Snapshot {
                desktop: Guid::default(),
                windows: Vec::new(),
                elevated: Vec::new(),
                inaccessible: Vec::new(),
            },
            order,
            initial,
            cells[0],
            cells,
            None,
        )
    }

    fn submit(session: &mut ResizeSession, after: Rect, now: u64) -> Vec<Rect> {
        let layout = session.layout_at(after);
        let cells = layout.cells(session.area, GAP);
        for (id, cell) in session.neighbor_updates(&cells) {
            session.pending.push(id, cell, now);
        }
        session.submitted(layout, Some(after));
        cells
    }

    fn acknowledge(session: &mut ResizeSession, now: u64, cells: &[Rect]) -> PendingStatus {
        session.observe_pending(now, |id| cells.get(id.hwnd as usize - 1).copied())
    }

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
        assert_eq!(batch.ready(0, |_| None), PendingStatus::Ready);
        batch.push(id, target, 10_000_000);
        for now in 11..250 {
            assert_eq!(
                batch.ready(now * 1_000_000, |_| Some(Rect::default())),
                PendingStatus::Waiting
            );
            assert_eq!(batch.targets.len(), 1);
        }
        assert_eq!(
            batch.ready(250_000_000, |_| Some(target)),
            PendingStatus::Ready
        );
        assert!(batch.targets.is_empty());
    }

    #[test]
    fn stalled_and_missing_targets_are_distinct_and_neither_resubmits() {
        let id = WindowId { hwnd: 1, pid: 1 };
        let mut batch = PendingBatch::default();
        batch.push(id, Rect::default(), 0);
        assert_eq!(batch.ready(1, |_| None), PendingStatus::Missing);
        assert_eq!(
            batch.ready(250_000_000, |_| Some(Rect {
                right: 100,
                ..Rect::default()
            })),
            PendingStatus::Stalled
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
                PendingStatus::Waiting
            );
        }
        assert_eq!(batch.neighbors[&fast].confirmed, 1);
        assert_eq!(batch.neighbors[&fast].total_ns, 9_000_000);
        assert_eq!(batch.neighbors[&slow].confirmed, 0);
        assert_eq!(
            batch.ready(30_000_000, |_| Some(target)),
            PendingStatus::Ready
        );
        assert_eq!(batch.neighbors[&slow].total_ns, 28_000_000);
        assert!(batch.targets.is_empty());
        batch.push(fast, target, 40_000_000);
        assert_eq!(
            batch.ready(60_000_000, |_| Some(target)),
            PendingStatus::Ready
        );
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
            PendingStatus::Waiting
        );
        assert_eq!(
            batch.ready(20, |id| Some(if id == b {
                target
            } else {
                Rect::default()
            })),
            PendingStatus::Waiting
        );
        assert_eq!(batch.ready(30, |_| Some(target)), PendingStatus::Ready);
        assert_eq!(batch.neighbors[&a].confirmed, 1);
        assert_eq!(batch.neighbors[&b].confirmed, 1);
        assert_eq!(batch.neighbors[&a].total_ns, 10);
        assert_eq!(batch.neighbors[&b].total_ns, 20);
    }

    #[test]
    fn stalled_resize_gets_only_one_recovery_and_resumes_after_ack_and_safe_return() {
        let mut session = session(2);
        let first_good = Rect {
            right: session.before.right + 50,
            ..session.before
        };
        let good_cells = submit(&mut session, first_good, 0);
        assert_eq!(
            acknowledge(&mut session, 10, &good_cells),
            PendingStatus::Ready
        );
        let good_layout = session.confirmed_layout.clone();
        let safe = good_cells[0];
        let failed = Rect {
            right: safe.right + 100,
            ..safe
        };
        let failed_cells = submit(&mut session, failed, 100);
        assert_ne!(failed_cells, good_cells);
        let rejected = vec![Rect::default(); 2];
        assert_eq!(
            acknowledge(&mut session, 300_000_100, &rejected),
            PendingStatus::Stalled
        );
        session.stalled();
        for _ in 0..1000 {
            assert!(session.prepare_recovery(failed).is_none());
            assert!(session
                .prepare_recovery(Rect {
                    right: safe.right + 1,
                    ..safe
                })
                .is_none());
        }
        assert_eq!(session.pending.neighbors[&session.order[1]].requests, 2);
        let recovery = session.prepare_recovery(safe).unwrap();
        assert_eq!(recovery, good_layout);
        for (id, cell) in session.neighbor_updates(&good_cells) {
            session.pending.push(id, cell, 400_000_000);
        }
        session.submitted(recovery, None);
        for now in [700_000_000, 900_000_000, 2_000_000_000] {
            assert_eq!(
                acknowledge(&mut session, now, &rejected),
                PendingStatus::Stalled
            );
            session.stalled();
            assert!(session.prepare_recovery(safe).is_none());
        }
        assert_eq!(session.pending.neighbors[&session.order[1]].requests, 3);
        assert_eq!(session.metrics.stalls, 1);
        assert_eq!(session.metrics.recoveries, 1);
        assert_eq!(
            acknowledge(&mut session, 3_000_000_000, &good_cells),
            PendingStatus::Ready
        );
        let (finished, fallback) =
            session.final_layout(failed, |id| good_cells.get(id.hwnd as usize - 1).copied());
        assert!(fallback);
        assert_eq!(finished, good_layout);
        assert_eq!(
            session.trace.borrow().events().last(),
            Some(&"final-unsafe-return")
        );
        assert!(!session.resume_if_safe(failed));
        assert!(session.resume_if_safe(safe));
        assert!(session.recovery.is_none());
        assert_eq!(session.confirmed_layout, good_layout);
        assert!(!session.unchanged_at(safe));
    }

    #[test]
    fn late_original_ack_resumes_without_a_recovery_probe() {
        let mut session = session(2);
        let failed = Rect {
            right: session.before.right + 100,
            ..session.before
        };
        let cells = submit(&mut session, failed, 0);
        assert_eq!(
            session.observe_pending(300_000_000, |_| Some(Rect::default())),
            PendingStatus::Stalled
        );
        session.stalled();
        assert!(session.recovery.is_some());
        assert_eq!(
            acknowledge(&mut session, 500_000_000, &cells),
            PendingStatus::Ready
        );
        assert!(session.recovery.is_none());
        assert!(session.resume_if_safe(failed));
        assert_eq!(session.confirmed_layout.cells(session.area, GAP), cells);
        assert_eq!(session.metrics.recoveries, 0);
        assert_eq!(
            session.trace.borrow().events(),
            vec!["target-timeout", "late-original-confirmed"]
        );
    }

    #[test]
    fn release_saves_last_confirmed_not_last_requested_proportions() {
        let mut session = session(2);
        let good = Rect {
            right: session.before.right + 50,
            ..session.before
        };
        let cells = submit(&mut session, good, 0);
        assert_eq!(acknowledge(&mut session, 10, &cells), PendingStatus::Ready);
        let confirmed = session.confirmed_layout.clone();
        let failed = Rect {
            right: good.right + 100,
            ..good
        };
        submit(&mut session, failed, 20);
        let (layout, fallback) = session.final_layout(failed, |_| Some(Rect::default()));
        assert!(fallback);
        assert_eq!(layout, confirmed);
        assert_eq!(session.confirmed_layout, confirmed);
        let cells = session.preview.clone();
        assert_eq!(acknowledge(&mut session, 30, &cells), PendingStatus::Ready);
        let (layout, fallback) =
            session.final_layout(failed, |id| cells.get(id.hwnd as usize - 1).copied());
        assert!(!fallback);
        assert_eq!(layout.cells(session.area, GAP), cells);
    }

    #[test]
    fn release_without_pending_still_checks_actual_neighbor_geometry() {
        let mut session = session(2);
        let after = Rect {
            right: session.before.right + 100,
            ..session.before
        };
        let initial = session.initial.clone();
        let (layout, fallback) = session.final_layout(after, |_| Some(Rect::default()));
        assert!(fallback);
        assert_eq!(layout, initial);
    }

    #[test]
    fn recovery_discards_unconfirmed_promotion_but_keeps_confirmed_one() {
        for accept_promotion in [false, true] {
            let mut session = session(3);
            let promoted = Rect {
                bottom: 700,
                ..session.before
            };
            let cells = submit(&mut session, promoted, 0);
            assert_eq!(session.promotion, Some(Direction::Left));
            if accept_promotion {
                assert_eq!(acknowledge(&mut session, 10, &cells), PendingStatus::Ready);
                assert_eq!(session.confirmed_input, promoted);
                assert_ne!(session.confirmed_input, cells[0]);
                let failed = Rect {
                    right: cells[0].right + 100,
                    ..cells[0]
                };
                submit(&mut session, failed, 20);
            }
            assert_eq!(
                session.observe_pending(300_000_000, |_| Some(Rect::default())),
                PendingStatus::Stalled
            );
            session.stalled();
            let safe = session.confirmed_input;
            let restored = session.prepare_recovery(safe).unwrap();
            assert_eq!(restored, session.confirmed_layout);
            assert_eq!(
                session.promotion,
                if accept_promotion {
                    Some(Direction::Left)
                } else {
                    None
                }
            );
        }
    }
}
