//! Состояние одного жеста и сводные замеры, без покадрового вывода.
use super::resize_active::ActiveResize;
use super::resize_profile::ResizeProfile;
use super::resize_trace::{ResizeTrace, TargetTrace, Transition};
use super::*;
use crate::model::pacing::{diagnostic_target_hz, FramePacer};
use crate::model::resize_bounds::{
    contain_translation, limit_pending_progress, Containment, ResizeLimit,
};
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
    corrective: bool,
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
            corrective: false,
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
            if matches && !target.confirmed && !target.corrective {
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
    pub interaction_before: Rect,
    pub initial: GridLayout,
    pub preview: Vec<Rect>,
    pub promotion: Option<Direction>,
    pub last_bounds: Option<Rect>,
    pub validation: ResizeValidation,
    pub metrics: ResizeMetrics,
    pub profile: ResizeProfile,
    pub pacer: FramePacer,
    pub target_hz: u32,
    pub monitor_hz: u32,
    pub pending: PendingBatch,
    active_resize: ActiveResize,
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
    pub boundary_stop: bool,
    pub boundary_failed: bool,
    boundary_attempted: BTreeSet<WindowId>,
    boundary_input: Option<Rect>,
    boundary_restoring: bool,
    manual_restore: bool,
    intermediate_layout: Option<(GridLayout, Option<Rect>)>,
    final_stage: Option<(GridLayout, bool)>,
    boundary_tightened: bool,
    boundary_rebase: bool,
    rollback_pending: bool,
    rebase_windows: BTreeSet<WindowId>,
    limit: ResizeLimit,
    stalled_limit: Option<ResizeLimit>,
    pub final_submitted: bool,
    pub final_fallback: bool,
    pub context_available: bool,
    context_wait_reason: Option<&'static str>,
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
            interaction_before: before,
            preview,
            promotion: None,
            last_bounds: None,
            validation: ResizeValidation::default(),
            metrics: ResizeMetrics::default(),
            profile: ResizeProfile::default(),
            pacer: FramePacer::new(target_hz, 0),
            target_hz,
            monitor_hz,
            pending: PendingBatch::default(),
            active_resize: ActiveResize::default(),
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
            boundary_stop: false,
            boundary_failed: false,
            boundary_attempted: BTreeSet::new(),
            boundary_input: None,
            boundary_restoring: false,
            manual_restore: false,
            intermediate_layout: None,
            final_stage: None,
            boundary_tightened: false,
            boundary_rebase: false,
            rollback_pending: false,
            rebase_windows: BTreeSet::new(),
            limit: ResizeLimit::default(),
            stalled_limit: None,
            final_submitted: false,
            final_fallback: false,
            context_available: true,
            context_wait_reason: None,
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
            && !self.active_resize.pending()
    }

    pub fn observe_pending(
        &mut self,
        now_ns: u64,
        bounds: impl FnMut(WindowId) -> Option<Rect>,
    ) -> PendingStatus {
        let watched = self.boundary_stop
            || self.recovery.is_some()
            || self.pending_status == PendingStatus::Stalled;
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
        if !self.boundary_stop
            && self.pending.targets.iter().any(|target| {
                target.actual.is_some_and(|actual| {
                    actual.left < self.area.left
                        || actual.top < self.area.top
                        || actual.right > self.area.right
                        || actual.bottom > self.area.bottom
                })
            })
        {
            self.boundary_stop = true;
            let failed = self.last_bounds.unwrap_or(self.before);
            self.boundary_input = Some(failed);
            self.boundary_tightened = self.limit.remember(failed, self.confirmed_input);
            self.recovery = Some(RecoveryGate::new(failed, self.confirmed_input));
            self.record_transition(
                now_ns,
                "boundary-escaped",
                "active",
                "boundary-stop",
                self.target_trace(),
            );
        }
        let intermediate = self.intermediate_layout.is_some() || self.final_stage.is_some();
        if status != self.pending_status
            && (matches!(status, PendingStatus::Stalled | PendingStatus::Missing)
                || (status == PendingStatus::Ready && watched))
        {
            self.record_transition(
                now_ns,
                match status {
                    PendingStatus::Ready if intermediate => "intermediate-confirmed",
                    PendingStatus::Ready if self.boundary_restoring => "boundary-grid-restored",
                    PendingStatus::Ready
                        if self.recovery.as_ref().is_some_and(RecoveryGate::attempted) =>
                    {
                        "recovery-confirmed"
                    }
                    PendingStatus::Ready if self.boundary_stop => "boundary-return-confirmed",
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
        if status == PendingStatus::Ready && self.rollback_pending && !intermediate {
            self.rollback_pending = false;
            self.rebase_windows.clear();
        }
        if status == PendingStatus::Ready && self.boundary_restoring && !intermediate {
            self.boundary_stop = false;
            self.boundary_restoring = false;
            self.recovery = None;
            self.last_bounds = None;
            self.validation.invalidate();
        }
        if status == PendingStatus::Ready && !self.boundary_stop {
            if self.submitted_layout.is_some() || self.intermediate_layout.is_some() {
                if let Some(previous) = self.stalled_limit.take() {
                    self.limit = previous;
                }
            }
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

    pub fn has_pending(&self) -> bool {
        !self.pending.targets.is_empty()
    }

    pub fn pending_count(&self) -> usize {
        self.pending.targets.len() + usize::from(self.active_resize.pending())
    }

    pub fn pending_status(&self) -> PendingStatus {
        self.pending_status
    }

    /// Использует уже наблюдавшиеся границы; callback повторно проверяет ОС перед отправкой.
    pub fn protect_bounds(
        &mut self,
        now_ns: u64,
        mut correct: impl FnMut(WindowId) -> Option<Rect>,
    ) {
        if !self.boundary_stop || self.boundary_failed || self.boundary_rebase {
            return;
        }
        if self.rollback_pending {
            if self.pending_status == PendingStatus::Stalled {
                self.boundary_failed = true;
                self.record_transition(
                    now_ns,
                    "boundary-rollback-failed",
                    "rollback",
                    "blocked",
                    self.target_trace(),
                );
            }
            return;
        }
        let mut sent = false;
        for target in &mut self.pending.targets {
            let Some(actual) = target.actual else {
                self.boundary_failed = true;
                break;
            };
            if target.corrective {
                if actual != target.target && now_ns.saturating_sub(target.sent_ns) >= 250_000_000 {
                    self.boundary_failed = true;
                }
                continue;
            }
            match contain_translation(self.area, actual) {
                Containment::Inside => {}
                Containment::CannotFit => self.boundary_failed = true,
                Containment::Move(_) => {
                    if !self.boundary_attempted.insert(target.id) {
                        if self.boundary_tightened
                            && !self.boundary_restoring
                            && !(self.final_submitted && self.final_fallback)
                        {
                            self.boundary_rebase = true;
                            self.rebase_windows.insert(target.id);
                        } else {
                            self.boundary_failed = true;
                        }
                        continue;
                    }
                    let Some(safe) = correct(target.id) else {
                        self.boundary_failed = true;
                        continue;
                    };
                    if contain_translation(self.area, safe) != Containment::Inside {
                        self.boundary_failed = true;
                        continue;
                    }
                    target.target = safe;
                    target.sent_ns = now_ns;
                    target.confirmed = false;
                    target.corrective = true;
                    self.pending.since_ns = now_ns;
                    sent = true;
                }
            }
        }
        if !sent && !self.boundary_rebase && self.pending_status == PendingStatus::Stalled {
            self.boundary_failed = true;
        }
        if sent || self.boundary_failed || self.boundary_rebase {
            if sent {
                self.pending_status = PendingStatus::Waiting;
                // После коррекции финальная раскладка тоже должна быть отправлена и проверена заново.
                self.final_submitted = false;
                if self.boundary_restoring {
                    // Возврат другого соседа не подтверждает прежнюю восстановительную раскладку.
                    self.boundary_restoring = false;
                    self.submitted_layout = None;
                    self.recovery = Some(RecoveryGate::new(
                        self.boundary_input.unwrap_or(self.before),
                        self.confirmed_input,
                    ));
                }
            }
            self.record_transition(
                now_ns,
                if self.boundary_failed {
                    "boundary-return-failed"
                } else if self.boundary_rebase {
                    "boundary-rebase-required"
                } else {
                    "boundary-return-submitted"
                },
                "boundary-stop",
                if self.boundary_failed {
                    "blocked"
                } else if self.boundary_rebase {
                    "confirmed-rebase"
                } else {
                    "boundary-return"
                },
                self.target_trace(),
            );
        }
    }

    pub fn confirmed(&self) -> GridLayout {
        self.confirmed_layout.clone()
    }

    pub fn request_baseline_restore(&mut self) {
        self.manual_restore = true;
        self.boundary_stop = true;
        self.boundary_rebase = true;
        self.record_transition(
            self.now_ns(),
            "manual-baseline-restore",
            "new-gesture",
            "confirmed-rebase",
            Vec::new(),
        );
    }

    pub fn awaiting_manual_resize(&self, input: Rect) -> bool {
        self.manual_restore && !self.active_is_resizing(input)
    }

    pub fn needs_rebase(&self) -> bool {
        self.boundary_rebase
    }

    pub fn blocks_on_cancel(&self) -> bool {
        self.boundary_failed || self.active_resize.pending()
    }

    pub fn had_boundary(&self) -> bool {
        self.boundary_input.is_some()
    }

    pub fn wait_context(&mut self, reason: &'static str) {
        self.context_available = false;
        self.validation.invalidate();
        if self.context_wait_reason != Some(reason) {
            self.context_wait_reason = Some(reason);
            self.record_transition(self.now_ns(), reason, "active", "context-wait", Vec::new());
        }
    }

    pub fn context_ready(&mut self) {
        self.context_available = true;
        self.context_wait_reason = None;
    }

    pub fn active_is_resizing(&self, after: Rect) -> bool {
        (i64::from(after.right)
            - i64::from(after.left)
            - (i64::from(self.interaction_before.right) - i64::from(self.interaction_before.left)))
        .abs()
            > 1
            || (i64::from(after.bottom)
                - i64::from(after.top)
                - (i64::from(self.interaction_before.bottom)
                    - i64::from(self.interaction_before.top)))
            .abs()
                > 1
    }

    pub fn begin_final(&mut self, fallback: bool) {
        self.stalled_limit = None;
        debug_assert!(!self.active_resize.pending());
        self.manual_restore = false;
        self.intermediate_layout = None;
        if self.boundary_rebase {
            self.rollback_pending = true;
        }
        self.boundary_rebase = false;
        self.boundary_tightened = false;
        // Финальная партия заменяет ожидание старой, но не отменяет команды в Windows.
        self.pending.targets.clear();
        self.submitted_layout = None;
        self.recovery = None;
        self.boundary_restoring = false;
        self.pending_status = PendingStatus::Ready;
        self.final_submitted = true;
        self.final_fallback = fallback;
    }

    pub fn completion_result(&self) -> &'static str {
        if self.boundary_input.is_some() {
            "finished-confirmed-boundary-return"
        } else if self.final_fallback {
            "finished-confirmed-fallback"
        } else {
            "finished"
        }
    }

    pub fn stalled(&mut self) {
        if self.recovery.is_none() {
            self.stalled_limit = Some(self.limit.clone());
            self.limit.remember(
                self.last_bounds.unwrap_or(self.before),
                self.confirmed_input,
            );
            self.recovery = Some(RecoveryGate::new(
                self.last_bounds.unwrap_or(self.before),
                self.confirmed_input,
            ));
            self.metrics.stalls += 1;
        }
    }

    pub fn active_resize_pending(&self) -> bool {
        self.active_resize.pending()
    }

    pub fn observe_active_resize(&mut self, actual: Rect) -> PendingStatus {
        let pending = self.active_resize.pending();
        let status = self.active_resize.observe(actual, self.now_ns());
        if status == PendingStatus::Stalled {
            self.record_transition(
                self.now_ns(),
                "active-limit-unobserved",
                "active-limit-wait",
                "logical-limit-only",
                Vec::new(),
            );
        } else if pending && status == PendingStatus::Ready {
            self.record_transition(
                self.now_ns(),
                "active-limit-confirmed",
                "active-limit-wait",
                "active",
                Vec::new(),
            );
        }
        status
    }

    pub fn active_resize_target(&self, after: Rect) -> Option<Rect> {
        if self.boundary_failed || self.active_resize.pending() || self.active_resize.disabled() {
            return None;
        }
        if !self.active_is_resizing(after) {
            return None;
        }
        let mut target = self.limit.apply(after);
        if self.has_pending() {
            if let Some(requested) = self.last_bounds {
                target = limit_pending_progress(target, self.confirmed_input, requested);
            }
        }
        if target == after {
            return None;
        }
        Some(match contain_translation(self.area, target) {
            Containment::Move(contained) => contained,
            _ => target,
        })
    }

    pub fn submitted_active_resize(&mut self, target: Rect) {
        self.active_resize.submit(target, self.now_ns());
        self.metrics.requests += 1;
        self.record_transition(
            self.now_ns(),
            "active-limit-submitted",
            "active",
            "active-limit-wait",
            vec![TargetTrace {
                id: self.id,
                target,
                actual: Some(self.observed_input),
            }],
        );
    }

    pub fn active_resize_rejected(&mut self) {
        self.active_resize.reject();
        self.record_transition(
            self.now_ns(),
            "active-limit-rejected",
            "active",
            "logical-limit-only",
            Vec::new(),
        );
    }

    pub fn prepare_recovery(&mut self, after: Rect) -> Option<GridLayout> {
        self.observed_input = after;
        if self.awaiting_manual_resize(after) {
            return None;
        }
        if self.boundary_stop {
            if self.boundary_failed
                || (self.has_pending() && !self.boundary_rebase)
                || self.boundary_restoring
            {
                return None;
            }
            let returned = self
                .recovery
                .as_ref()
                .is_some_and(|gate| gate.can_recover(after))
                || (self.boundary_input == Some(self.confirmed_input)
                    && after == self.confirmed_input);
            if !returned && !self.boundary_rebase {
                return None;
            }
            if self.boundary_rebase {
                self.record_transition(
                    self.now_ns(),
                    "boundary-rebase-prepared",
                    "confirmed-rebase",
                    "boundary-restoring",
                    self.target_trace(),
                );
                self.pending.targets.clear();
                self.pending_status = PendingStatus::Ready;
                self.boundary_rebase = false;
                self.boundary_tightened = false;
                self.rollback_pending = true;
            }
            if let Some(gate) = &mut self.recovery {
                gate.mark_attempted();
            }
            self.boundary_restoring = true;
            self.stalled_limit = None;
            self.manual_restore = false;
            self.intermediate_layout = None;
            self.submitted_layout = None;
            self.promotion = self.confirmed_promotion;
            self.preview.clear();
            self.last_bounds = None;
            self.record_transition(
                self.now_ns(),
                "boundary-grid-restore-prepared",
                "boundary-returned",
                "boundary-restoring",
                Vec::new(),
            );
            return Some(self.confirmed_layout.clone());
        }
        let gate = self.recovery.as_mut()?;
        if !gate.can_recover(after) {
            return None;
        }
        gate.mark_attempted();
        self.stalled_limit = None;
        self.intermediate_layout = None;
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
            after.map_or(self.confirmed_input, |input| self.limit.apply(input)),
        ));
        self.pending_status = if self.pending.targets.is_empty() {
            PendingStatus::Ready
        } else {
            PendingStatus::Waiting
        };
        if after.is_none() {
            self.record_transition(
                self.now_ns(),
                if self.boundary_restoring {
                    "boundary-grid-restore-submitted"
                } else {
                    "recovery-submitted"
                },
                "recovering",
                Self::status_name(self.pending_status),
                self.target_trace(),
            );
        }
    }

    pub fn submitted_intermediate(&mut self, layout: GridLayout, after: Option<Rect>) {
        self.last_bounds = after;
        self.preview.clear();
        self.submitted_layout = None;
        self.intermediate_layout = Some((layout, after));
        self.pending_status = PendingStatus::Waiting;
        self.record_transition(
            self.now_ns(),
            "intermediate-submitted",
            "active",
            "waiting",
            self.target_trace(),
        );
    }

    pub fn take_intermediate(&mut self) -> Option<(GridLayout, Option<Rect>)> {
        if self.has_pending() || self.boundary_rebase || self.boundary_failed {
            return None;
        }
        self.intermediate_layout.take()
    }

    pub fn stage_final(&mut self, layout: GridLayout, fallback: bool) {
        self.final_submitted = false;
        self.final_stage = Some((layout, fallback));
        self.record_transition(
            self.now_ns(),
            "final-intermediate-submitted",
            "final",
            "waiting",
            self.target_trace(),
        );
    }

    pub fn can_replace_final_wait(&self, status: PendingStatus) -> bool {
        self.needs_rebase()
            || (status == PendingStatus::Stalled
                && !self.boundary_stop
                && self.final_stage.is_none()
                && !self.final_submitted)
    }

    pub fn final_layout(
        &mut self,
        after: Rect,
        mut bounds: impl FnMut(WindowId) -> Option<Rect>,
    ) -> (GridLayout, bool) {
        if let Some(staged) = self.final_stage.take() {
            return staged;
        }
        self.observed_input = after;
        let reason = if self.boundary_stop {
            "final-boundary-stop"
        } else if !self.pending.targets.is_empty() {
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
            m.missed_intervals, m.waiting_frames, self.pending_count(),
            m.full_scans, m.integrity_queries, m.layouts, m.requests, m.unchanged,
            m.stalls, m.recoveries, self.trace.borrow().id
        );
        eprintln!(
            "Organazio: resize-active-limit gesture={} requests={} confirmed={} unobserved={} late_observed={} disabled={} pending={}",
            self.trace.borrow().id,
            self.active_resize.requests,
            self.active_resize.confirmed,
            self.active_resize.unobserved,
            self.active_resize.late_observed,
            self.active_resize.disabled(),
            self.active_resize.pending()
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
        let gesture = self.trace.borrow().id;
        self.profile.report(gesture, self.order.len());
        eprintln!(
            "Organazio: resize-profile-shape gesture={gesture} monitor={} area={:?} participants={:?} initial_cells={:?}",
            self.monitor, self.area, self.order, self.initial.cells(self.area, GAP)
        );
        self.trace.borrow_mut().report(self.id);
    }

    pub fn layout_at(&mut self, after: Rect) -> GridLayout {
        let after = self.limit.apply(after);
        let mut layout = self.initial.clone();
        if let Some(index) = self.order.iter().position(|&id| id == self.id) {
            if self.promotion.is_none() && !self.had_boundary() {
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
        if self.boundary_stop && !self.boundary_restoring {
            return Vec::new();
        }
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

    pub fn matches_resize(&self, current: &Snapshot, group: &Group, after: Rect) -> bool {
        if !self.active_is_resizing(after) && !self.boundary_stop {
            return self.matches(current, group);
        }
        self.order == group.order
            && current.desktop == self.snapshot.desktop
            && current.elevated == self.snapshot.elevated
            && current.inaccessible == self.snapshot.inaccessible
            && current.windows.len() == self.snapshot.windows.len()
            && current
                .windows
                .iter()
                .zip(&self.snapshot.windows)
                .all(|(now, old)| {
                    if self.monitor_may_differ(old.id, after) {
                        now.id == old.id && (now.monitor != old.monitor || now.area == old.area)
                    } else {
                        now == old
                    }
                })
    }

    pub fn monitor_may_differ(&self, id: WindowId, after: Rect) -> bool {
        (id == self.id && self.active_is_resizing(after))
            || (self.boundary_stop
                && self.pending.targets.iter().any(|target| {
                    target.id == id && (target.corrective || self.rebase_windows.contains(&id))
                }))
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
    fn active_wait_ceiling_is_not_a_rejection_and_late_neighbor_ack_releases_it() {
        let mut candidate = session(2);
        let safe = candidate.before;
        let requested = Rect {
            right: safe.right + 40,
            ..safe
        };
        let beyond = Rect {
            right: safe.right + 80,
            ..safe
        };
        let cells = submit(&mut candidate, requested, 0);
        let original = candidate.confirmed().cells(candidate.area, GAP);
        assert_eq!(
            candidate.observe_pending(1, |id| original.get(id.hwnd as usize - 1).copied()),
            PendingStatus::Waiting
        );
        assert_eq!(candidate.active_resize_target(beyond), Some(requested));
        let retreat = Rect {
            right: safe.right - 20,
            ..safe
        };
        assert_eq!(candidate.active_resize_target(retreat), None);
        assert_eq!(acknowledge(&mut candidate, 2, &cells), PendingStatus::Ready);
        assert_eq!(candidate.active_resize_target(beyond), None);
    }

    #[test]
    fn late_original_ack_after_timeout_removes_only_the_provisional_stall_limit() {
        let mut candidate = session(2);
        let safe = candidate.before;
        let earlier_rejected = Rect {
            top: safe.top - 10,
            ..safe
        };
        candidate.limit.remember(earlier_rejected, safe);
        let requested = Rect {
            right: safe.right + 40,
            ..safe
        };
        let beyond = Rect {
            right: safe.right + 80,
            ..safe
        };
        let original = candidate.confirmed().cells(candidate.area, GAP);
        let cells = submit(&mut candidate, requested, 0);
        candidate.observe_pending(300_000_000, |id| {
            original.get(id.hwnd as usize - 1).copied()
        });
        candidate.stalled();
        assert_eq!(candidate.active_resize_target(beyond), Some(safe));
        acknowledge(&mut candidate, 300_000_001, &cells);
        assert_eq!(candidate.active_resize_target(beyond), None);
        assert_eq!(candidate.confirmed().cells(candidate.area, GAP), cells);
        assert_eq!(candidate.limit.apply(earlier_rejected), safe);
    }

    #[test]
    fn late_intermediate_ack_releases_stall_cap_without_confirming_full_layout() {
        let mut candidate = session(2);
        let safe = candidate.before;
        let requested = Rect {
            right: safe.right + 40,
            ..safe
        };
        let original = candidate.confirmed().cells(candidate.area, GAP);
        let layout = candidate.layout_at(requested);
        let cells = layout.cells(candidate.area, GAP);
        let step = Rect {
            right: original[1].right - 40,
            ..original[1]
        };
        candidate.pending.push(candidate.order[1], step, 0);
        candidate.submitted_intermediate(layout, Some(requested));
        candidate.observe_pending(300_000_000, |_| Some(original[1]));
        candidate.stalled();
        assert_eq!(candidate.active_resize_target(requested), Some(safe));
        candidate.observe_pending(300_000_001, |_| Some(step));
        assert_eq!(candidate.active_resize_target(requested), None);
        assert_eq!(candidate.confirmed().cells(candidate.area, GAP), original);
        let (layout, input) = candidate.take_intermediate().unwrap();
        for (id, cell) in candidate.neighbor_updates(&cells) {
            candidate.pending.push(id, cell, 300_000_002);
        }
        candidate.submitted(layout, input);
        acknowledge(&mut candidate, 300_000_003, &cells);
        assert_eq!(candidate.confirmed_input, requested);
        assert_eq!(candidate.confirmed().cells(candidate.area, GAP), cells);
    }

    #[test]
    fn rejected_neighbor_caps_active_without_learning_from_its_own_ack_and_allows_retreat() {
        let mut candidate = session(2);
        let safe = candidate.before;
        let requested = Rect {
            right: safe.right + 100,
            ..safe
        };
        let original = candidate.confirmed().cells(candidate.area, GAP);
        submit(&mut candidate, requested, 0);
        candidate.observe_pending(300_000_000, |id| {
            original.get(id.hwnd as usize - 1).copied()
        });
        candidate.stalled();
        assert_eq!(candidate.active_resize_target(requested), Some(safe));
        candidate.submitted_active_resize(safe);
        assert!(candidate.active_resize_pending());
        assert_eq!(candidate.active_resize_target(requested), None);
        assert_eq!(candidate.confirmed().cells(candidate.area, GAP), original);
        assert_eq!(candidate.observe_active_resize(safe), PendingStatus::Ready);
        assert!(
            candidate.has_pending(),
            "active ACK не подтверждает соседей"
        );
        assert_eq!(candidate.confirmed().cells(candidate.area, GAP), original);
        let restore = candidate.prepare_recovery(safe).unwrap();
        for (id, cell) in candidate.neighbor_updates(&original) {
            candidate.pending.push(id, cell, 300_000_001);
        }
        candidate.submitted(restore, None);
        acknowledge(&mut candidate, 300_000_002, &original);
        assert_eq!(candidate.active_resize_target(requested), Some(safe));
        let retreat = Rect {
            right: safe.right - 20,
            ..safe
        };
        assert_eq!(candidate.active_resize_target(retreat), None);
        let moved = Rect {
            left: safe.left + 20,
            right: safe.right + 20,
            ..safe
        };
        assert_eq!(candidate.active_resize_target(moved), None);
        assert_eq!(session(2).active_resize_target(requested), None);
    }

    #[test]
    fn release_waits_boundedly_but_unobserved_active_correction_does_not_stop_attempt() {
        let mut candidate = session(2);
        let safe = candidate.before;
        let beyond = Rect {
            right: safe.right + 100,
            ..safe
        };
        candidate.submitted_active_resize(safe);
        assert_eq!(
            candidate.observe_active_resize(beyond),
            PendingStatus::Waiting
        );
        assert!(candidate.active_resize_pending());
        assert!(!candidate.final_submitted);
        assert_eq!(candidate.observe_active_resize(safe), PendingStatus::Ready);
        candidate.begin_final(true);
        assert!(candidate.final_submitted);
        let mut refused = session(2);
        refused.active_resize.submit(safe, 0);
        refused.started = Instant::now() - Duration::from_secs(1);
        assert_eq!(
            refused.observe_active_resize(beyond),
            PendingStatus::Stalled
        );
        assert!(!refused.blocks_on_cancel());
        assert!(!refused.boundary_failed);
        assert_eq!(refused.active_resize_target(beyond), None);
        let original = refused.confirmed().cells(refused.area, GAP);
        let (_, fallback) =
            refused.final_layout(beyond, |id| original.get(id.hwnd as usize - 1).copied());
        assert!(fallback);
        refused.begin_final(fallback);
        for (&id, &cell) in refused.order.clone().iter().zip(&original) {
            refused.pending.push(id, cell, 1_000_000_001);
        }
        acknowledge(&mut refused, 1_000_000_002, &original);
        let mut state = State::new();
        state.complete_resize(&refused);
        assert!(
            state.boundary_blocks.is_empty(),
            "следующий захват не должен перестраивать сетку"
        );
        assert!(!session(2).blocks_on_cancel());
    }

    #[test]
    fn mouse_retreat_recovers_neighbors_while_own_target_is_unobserved_in_same_gesture() {
        let mut candidate = session(2);
        let safe = candidate.before;
        let requested = Rect {
            right: safe.right + 80,
            ..safe
        };
        let original = candidate.confirmed().cells(candidate.area, GAP);
        submit(&mut candidate, requested, 0);
        candidate.submitted_active_resize(requested);
        candidate.observe_pending(300_000_000, |id| {
            original.get(id.hwnd as usize - 1).copied()
        });
        candidate.stalled();
        assert_eq!(
            candidate.observe_active_resize(safe),
            PendingStatus::Waiting
        );
        let restore = candidate
            .prepare_recovery(safe)
            .expect("собственная ASYNC-коррекция не должна блокировать отступление");
        for (id, cell) in candidate.neighbor_updates(&original) {
            candidate.pending.push(id, cell, 300_000_001);
        }
        candidate.submitted(restore, None);
        acknowledge(&mut candidate, 300_000_002, &original);
        assert!(candidate.resume_if_safe(safe));
        candidate.started = Instant::now() - Duration::from_secs(1);
        assert_eq!(
            candidate.observe_active_resize(safe),
            PendingStatus::Stalled
        );
        assert!(!candidate.boundary_failed);
        let retreat = Rect {
            right: safe.right - 20,
            ..safe
        };
        assert_eq!(candidate.active_resize_target(requested), None);
        let cells = submit(&mut candidate, retreat, 1_000_000_000);
        acknowledge(&mut candidate, 1_000_000_001, &cells);
        assert_eq!(candidate.confirmed_input, retreat);
        let (_, fallback) =
            candidate.final_layout(retreat, |id| cells.get(id.hwnd as usize - 1).copied());
        assert!(!fallback);
        candidate.begin_final(fallback);
        let mut state = State::new();
        state.complete_resize(&candidate);
        assert!(state.boundary_blocks.is_empty());
        assert_eq!(candidate.active_resize.requests, 1);
    }

    #[test]
    fn rejected_active_command_disables_only_physical_feedback() {
        let mut candidate = session(2);
        candidate.active_resize_rejected();
        assert!(!candidate.boundary_failed);
        assert!(!candidate.blocks_on_cancel());
        assert_eq!(
            candidate.active_resize_target(Rect {
                right: candidate.before.right + 100,
                ..candidate.before
            }),
            None
        );
        let retreat = Rect {
            right: candidate.before.right - 20,
            ..candidate.before
        };
        assert_ne!(candidate.layout_at(retreat), candidate.initial);
    }

    #[test]
    fn stopped_attempt_holds_idle_but_next_manual_gesture_restores_and_continues() {
        let mut state = State::new();
        let mut failed = session(2);
        failed.boundary_failed = true;
        state.retire_resize(failed, "synthetic-failure");
        let mut retry = session(2);
        let window = Observed {
            id: retry.id,
            monitor: retry.monitor,
            area: retry.area,
        };
        let cells = retry.confirmed().cells(retry.area, GAP);
        let mismatched = Rect {
            bottom: cells[1].bottom - 10,
            ..cells[1]
        };
        assert!(state.boundary_blocked(retry.snapshot.desktop, retry.monitor, &retry.order));
        assert_eq!(
            state.resize_start_restore(
                retry.snapshot.desktop,
                &window,
                &retry.order,
                &cells,
                |_| Some(mismatched)
            ),
            Some(true)
        );
        assert_eq!(
            state.resize_start_restore(
                retry.snapshot.desktop,
                &window,
                &retry.order,
                &cells,
                |_| None
            ),
            None
        );
        assert_eq!(
            State::new().resize_start_restore(
                retry.snapshot.desktop,
                &window,
                &retry.order,
                &cells,
                |_| Some(mismatched)
            ),
            None
        );
        retry.request_baseline_restore();
        let moved = Rect {
            left: retry.before.left + 20,
            right: retry.before.right + 20,
            ..retry.before
        };
        assert!(retry.awaiting_manual_resize(moved));
        assert!(retry.prepare_recovery(moved).is_none());
        let input = Rect {
            right: retry.before.right + 200,
            ..retry.before
        };
        let restore = retry
            .prepare_recovery(input)
            .expect("новый жест допускает одну попытку без Tile");
        assert!(retry.prepare_recovery(input).is_none());
        for (id, cell) in retry.neighbor_updates(&cells) {
            retry.pending.push(id, cell, 10);
        }
        retry.submitted(restore, None);
        assert!(retry.prepare_recovery(input).is_none());
        acknowledge(&mut retry, 11, &cells);
        assert!(!retry.boundary_stop);
        assert!(!retry.blocks_on_cancel());
        assert!(retry.resume_if_safe(input));
        // Hold снимается не при старте и не при промежуточном ACK, а после успешного финала.
        assert!(!state.boundary_blocks.is_empty());
        retry.begin_final(true);
        for (&id, &cell) in retry.order.clone().iter().zip(&cells) {
            retry.pending.push(id, cell, 12);
        }
        assert!(!state.boundary_blocks.is_empty());
        acknowledge(&mut retry, 13, &cells);
        state.complete_resize(&retry);
        assert!(state.boundary_blocks.is_empty());
    }

    #[test]
    fn refused_manual_baseline_stops_only_that_attempt_and_never_resubmits() {
        let mut retry = session(2);
        retry.request_baseline_restore();
        let input = Rect {
            right: retry.before.right + 10,
            ..retry.before
        };
        let cells = retry.confirmed().cells(retry.area, GAP);
        let restore = retry.prepare_recovery(input).unwrap();
        let refused = Rect {
            bottom: cells[1].bottom - 10,
            ..cells[1]
        };
        for (id, cell) in retry.neighbor_updates(&cells) {
            retry.pending.push(id, cell, 0);
        }
        retry.submitted(restore, None);
        retry.observe_pending(300_000_000, |_| Some(refused));
        retry.protect_bounds(300_000_000, |_| {
            panic!("нет коррекций или повторов baseline")
        });
        assert!(retry.blocks_on_cancel());
        assert!(retry.prepare_recovery(input).is_none());
        let mut state = State::new();
        state.retire_resize(retry, "synthetic-baseline-refused");
        let next = session(2);
        let window = Observed {
            id: next.id,
            monitor: next.monitor,
            area: next.area,
        };
        assert_eq!(
            state.resize_start_restore(next.snapshot.desktop, &window, &next.order, &cells, |_| {
                Some(refused)
            }),
            Some(true)
        );
    }

    fn repeated_boundary() -> (ResizeSession, Rect, Vec<Rect>, Rect, Rect) {
        let mut candidate = session(2);
        let safe = candidate.before;
        let first = Rect {
            right: safe.right + 400,
            ..safe
        };
        let first_cells = submit(&mut candidate, first, 0);
        let outside = Rect {
            right: first_cells[1].left + 450,
            ..first_cells[1]
        };
        let Containment::Move(returned) = contain_translation(candidate.area, outside) else {
            unreachable!()
        };
        candidate.observe_pending(1, |_| Some(outside));
        candidate.protect_bounds(1, |_| Some(returned));
        candidate.observe_pending(2, |_| Some(returned));
        let restore = candidate.prepare_recovery(safe).unwrap();
        let original = restore.cells(candidate.area, GAP);
        for (id, cell) in candidate.neighbor_updates(&original) {
            candidate.pending.push(id, cell, 3);
        }
        candidate.submitted(restore, None);
        acknowledge(&mut candidate, 4, &original);
        let new_safe = Rect {
            right: safe.right - 100,
            ..safe
        };
        let good = submit(&mut candidate, new_safe, 5);
        acknowledge(&mut candidate, 6, &good);
        let second = Rect {
            right: safe.right - 20,
            ..safe
        };
        let targets = submit(&mut candidate, second, 7);
        let second_outside = Rect {
            right: targets[1].left + 650,
            ..targets[1]
        };
        candidate.observe_pending(8, |_| Some(second_outside));
        candidate.protect_bounds(8, |_| panic!("вторая translation запрещена"));
        (candidate, new_safe, good, second, second_outside)
    }

    #[test]
    fn stricter_second_failure_restores_confirmed_grid_without_second_translation() {
        let (mut candidate, new_safe, good, second, _) = repeated_boundary();
        assert!(
            !candidate.boundary_failed,
            "новое сужение должно разрешать возврат к подтверждённой сетке, не блокировать группу"
        );
        let restore = candidate
            .prepare_recovery(new_safe)
            .expect("rollback после строгого сужения");
        for (id, cell) in candidate.neighbor_updates(&good) {
            candidate.pending.push(id, cell, 9);
        }
        candidate.submitted(restore, None);
        acknowledge(&mut candidate, 10, &good);
        assert!(!candidate.boundary_stop);
        assert!(!candidate.blocks_on_cancel());
        assert_eq!(candidate.boundary_attempted.len(), 1);
        assert_eq!(candidate.layout_at(second).cells(candidate.area, GAP), good);
        assert!(candidate.neighbor_updates(&good).is_empty());
    }

    #[test]
    fn rebase_does_not_wait_for_mouse_sends_once_and_failed_baseline_cannot_loop() {
        let (mut candidate, safe, good, unsafe_input, outside) = repeated_boundary();
        assert!(candidate.needs_rebase());
        let restore = candidate.prepare_recovery(unsafe_input).unwrap();
        assert!(!candidate.needs_rebase());
        assert!(candidate.prepare_recovery(safe).is_none());
        for (id, cell) in candidate.neighbor_updates(&good) {
            candidate.pending.push(id, cell, 700_000_000);
        }
        candidate.submitted(restore, None);
        candidate.observe_pending(710_000_000, |_| Some(outside));
        candidate.protect_bounds(710_000_000, |_| panic!("ожидаем отправленный baseline"));
        assert!(!candidate.boundary_failed);
        candidate.observe_pending(1_000_000_000, |_| Some(outside));
        candidate.protect_bounds(1_000_000_000, |_| panic!("baseline не повторяется"));
        assert!(candidate.blocks_on_cancel());
        assert!(candidate.prepare_recovery(safe).is_none());
        assert_eq!(candidate.boundary_attempted.len(), 1);
    }

    #[test]
    fn intermediate_ack_is_not_a_confirmed_grid_or_completed_rollback() {
        let (mut candidate, _, good, unsafe_input, _) = repeated_boundary();
        let restore = candidate.prepare_recovery(unsafe_input).unwrap();
        let original = candidate.confirmed().cells(candidate.area, GAP);
        let id = candidate.order[1];
        let step = Rect {
            right: good[1].right - 10,
            ..good[1]
        };
        candidate.pending.push(id, step, 10);
        candidate.submitted_intermediate(restore, None);
        assert!(candidate.take_intermediate().is_none());
        candidate.observe_pending(11, |_| Some(step));
        assert!(candidate.boundary_stop);
        assert!(candidate.rollback_pending);
        assert_eq!(candidate.confirmed().cells(candidate.area, GAP), original);
        let (layout, input) = candidate.take_intermediate().unwrap();
        assert!(input.is_none());
        assert!(!candidate.neighbor_updates(&good).is_empty());
        for (id, cell) in candidate.neighbor_updates(&good) {
            candidate.pending.push(id, cell, 12);
        }
        candidate.submitted(layout, input);
        acknowledge(&mut candidate, 13, &good);
        assert!(!candidate.boundary_stop);
        assert!(!candidate.rollback_pending);
    }

    #[test]
    fn release_between_stages_keeps_exact_final_layout_until_full_ack() {
        let mut candidate = session(2);
        let layout = candidate.layout_at(Rect {
            right: candidate.before.right + 30,
            ..candidate.before
        });
        let cells = layout.cells(candidate.area, GAP);
        candidate.begin_final(false);
        candidate.pending.push(candidate.order[1], cells[1], 10);
        candidate.stage_final(layout, false);
        assert!(!candidate.final_submitted);
        assert!(
            !candidate.can_replace_final_wait(PendingStatus::Stalled),
            "отказ промежуточного финала не разрешает бесконечные повторы"
        );
        acknowledge(&mut candidate, 11, &cells);
        assert!(!candidate.final_submitted);
        let (layout, fallback) =
            candidate.final_layout(candidate.before, |_| panic!("сохранена конечная цель"));
        assert_eq!(layout.cells(candidate.area, GAP), cells);
        assert!(!fallback);
        candidate.begin_final(fallback);
        assert!(candidate.final_submitted);
    }

    #[test]
    fn release_and_late_reply_consume_rebase_without_old_wait_blocking_finalization() {
        for late_reply in [false, true] {
            let (mut candidate, _, good, unsafe_input, outside) = repeated_boundary();
            if late_reply {
                let accepted = candidate.pending.targets[0].target;
                candidate.observe_pending(9, |_| Some(accepted));
                assert!(!candidate.has_pending());
            }
            assert!(candidate.needs_rebase());
            let (layout, fallback) = candidate.final_layout(unsafe_input, |_| Some(outside));
            assert!(fallback);
            assert_eq!(layout.cells(candidate.area, GAP), good);
            candidate.begin_final(fallback);
            assert!(!candidate.needs_rebase());
            for (&id, &cell) in candidate.order.clone().iter().zip(&good) {
                candidate.pending.push(id, cell, 10);
            }
            acknowledge(&mut candidate, 11, &good);
            assert!(!candidate.rollback_pending);
            assert!(!candidate.blocks_on_cancel());
            assert!(candidate.final_submitted);
            let mut state = State::new();
            state.retire_resize(candidate, "synthetic-end");
            assert!(state.boundary_blocks.is_empty());
        }
    }

    #[test]
    fn monitor_exception_for_returning_neighbor_expires_with_its_pending_command() {
        let mut candidate = session(3);
        candidate.snapshot.windows = candidate
            .order
            .iter()
            .map(|&id| Observed {
                id,
                monitor: candidate.monitor,
                area: candidate.area,
            })
            .collect();
        let group = Group {
            order: candidate.order.clone(),
            layout: candidate.initial.clone(),
        };
        let id = candidate.order[1];
        let target = Rect {
            left: 1170,
            top: 6,
            right: 1194,
            bottom: 394,
        };
        let actual = Rect {
            right: 1450,
            ..target
        };
        candidate.pending.push(id, target, 0);
        let mut moved = candidate.snapshot.clone();
        moved.windows[1].monitor = 20;
        assert!(!candidate.matches_resize(&moved, &group, candidate.before));
        candidate.observe_pending(1, |_| Some(actual));
        let Containment::Move(returned) = contain_translation(candidate.area, actual) else {
            unreachable!()
        };
        candidate.protect_bounds(1, |_| Some(returned));
        assert!(candidate.matches_resize(&moved, &group, candidate.before));
        moved.windows[2].monitor = 20;
        assert!(!candidate.matches_resize(&moved, &group, candidate.before));
        moved.windows[2].monitor = candidate.monitor;
        candidate.observe_pending(2, |_| Some(returned));
        assert!(!candidate.matches_resize(&moved, &group, candidate.before));
        assert!(!candidate.blocks_on_cancel());
    }

    #[test]
    fn boundary_cycle_covers_four_directions_release_and_new_gesture_without_manual_retry() {
        for edge in 0..4 {
            let mut candidate = session(4);
            let original = candidate.initial.cells(candidate.area, GAP);
            let index = match edge {
                0 => 1,
                1 => 2,
                _ => 0,
            };
            candidate.id = candidate.order[index];
            candidate.before = original[index];
            candidate.interaction_before = candidate.before;
            candidate.confirmed_input = candidate.before;
            let safe = candidate.before;
            let mut failed = safe;
            match edge {
                0 => failed.left -= 450,
                1 => failed.top -= 250,
                2 => failed.right += 450,
                _ => failed.bottom += 250,
            }
            let requested = submit(&mut candidate, failed, 0);
            let neighbor = requested
                .iter()
                .zip(&original)
                .enumerate()
                .find(|(i, (now, old))| {
                    *i != index
                        && if edge % 2 == 0 {
                            now.width() < old.width()
                        } else {
                            now.height() < old.height()
                        }
                })
                .map(|(i, _)| i)
                .expect("должен сжиматься сосед");
            let mut actual = requested.clone();
            match edge {
                0 => actual[neighbor].left = actual[neighbor].right - 700,
                1 => actual[neighbor].top = actual[neighbor].bottom - 600,
                2 => actual[neighbor].right = actual[neighbor].left + 700,
                _ => actual[neighbor].bottom = actual[neighbor].top + 600,
            }
            let Containment::Move(returned) = contain_translation(candidate.area, actual[neighbor])
            else {
                panic!("нужен выход по выбранному краю")
            };
            acknowledge(&mut candidate, 1, &actual);
            candidate.protect_bounds(1, |_| Some(returned));
            actual[neighbor] = returned;
            assert_eq!(
                acknowledge(&mut candidate, 2, &actual),
                PendingStatus::Ready
            );
            assert!(
                !candidate.blocks_on_cancel(),
                "подтверждённый возврат не блокирует группу"
            );
            let restored = candidate.prepare_recovery(safe).unwrap();
            for (id, cell) in candidate.neighbor_updates(&original) {
                candidate.pending.push(id, cell, 3);
            }
            candidate.submitted(restored, None);
            acknowledge(&mut candidate, 4, &original);
            assert!(!candidate.boundary_stop);
            let limited = candidate.layout_at(failed).cells(candidate.area, GAP);
            assert_eq!(limited, original);
            let (finished, _) =
                candidate.final_layout(failed, |id| original.get(id.hwnd as usize - 1).copied());
            candidate.begin_final(true);
            assert_eq!(finished.cells(candidate.area, GAP), original);
            assert!(!candidate.blocks_on_cancel());

            let mut state = State::new();
            state.groups.insert(
                (candidate.snapshot.desktop, candidate.monitor),
                Group {
                    order: candidate.order.clone(),
                    layout: finished,
                },
            );
            state.retire_resize(candidate, "synthetic-context-cancel-after-success");
            assert!(state.boundary_blocks.is_empty());
            let mut next = session(4);
            next.id = next.order[index];
            next.before = safe;
            next.interaction_before = safe;
            next.confirmed_input = safe;
            assert_ne!(
                next.layout_at(failed).cells(next.area, GAP),
                original,
                "ограничение не переносится в следующий жест"
            );
        }
    }

    #[test]
    fn temporary_unknown_context_and_successful_cancellation_do_not_latch_group_block() {
        let mut candidate = session(2);
        candidate.boundary_stop = true;
        candidate.wait_context("desktop-unavailable");
        candidate.wait_context("desktop-unavailable");
        assert!(!candidate.context_available);
        assert!(!candidate.blocks_on_cancel());
        assert_eq!(
            candidate.trace.borrow().events(),
            vec!["desktop-unavailable"]
        );
        candidate.context_ready();
        assert!(candidate.context_available);
        let mut state = State::new();
        state.retire_resize(candidate, "desktop-changed");
        assert!(state.boundary_blocks.is_empty());

        let mut refused = session(2);
        refused.boundary_failed = true;
        state.retire_resize(refused, "boundary-return-failed");
        assert_eq!(state.boundary_blocks.len(), 1);
    }

    #[test]
    fn another_correction_cannot_be_mistaken_for_restored_or_final_grid() {
        for finalizing in [false, true] {
            let mut candidate = session(3);
            let original = candidate.initial.cells(candidate.area, GAP);
            let first = candidate.order[1];
            let second = candidate.order[2];
            let target = Rect {
                left: 1170,
                top: 6,
                right: 1194,
                bottom: 394,
            };
            let outside = Rect {
                right: 1450,
                ..target
            };
            candidate.last_bounds = Some(Rect {
                right: candidate.before.right + 80,
                ..candidate.before
            });
            candidate.pending.push(first, target, 0);
            candidate.observe_pending(1, |_| Some(outside));
            let Containment::Move(returned) = contain_translation(candidate.area, outside) else {
                unreachable!()
            };
            candidate.protect_bounds(1, |_| Some(returned));
            candidate.observe_pending(2, |_| Some(returned));
            let layout = if finalizing {
                candidate.begin_final(true);
                candidate.confirmed()
            } else {
                candidate.prepare_recovery(candidate.before).unwrap()
            };
            for (id, cell) in candidate.neighbor_updates(&original) {
                candidate.pending.push(id, cell, 3);
            }
            if finalizing {
                // Финальная отправка не использует neighbor_updates и включает всех участников.
                for (&id, &cell) in candidate.order.iter().zip(&original) {
                    candidate.pending.push(id, cell, 3);
                }
            } else {
                candidate.submitted(layout, None);
            }
            let second_outside = Rect {
                left: 6,
                top: 770,
                right: 1194,
                bottom: 1000,
            };
            let Containment::Move(second_returned) =
                contain_translation(candidate.area, second_outside)
            else {
                unreachable!()
            };
            candidate.observe_pending(4, |id| {
                Some(if id == second {
                    second_outside
                } else {
                    original[id.hwnd as usize - 1]
                })
            });
            candidate.protect_bounds(4, |id| {
                assert_eq!(id, second);
                Some(second_returned)
            });
            assert!(
                !candidate.final_submitted,
                "коррекция не завершает финальную раскладку"
            );
            candidate.observe_pending(5, |id| {
                Some(if id == second {
                    second_returned
                } else {
                    original[id.hwnd as usize - 1]
                })
            });
            assert!(candidate.boundary_stop);
            assert!(!candidate.boundary_restoring);
            assert!(candidate.submitted_layout.is_none());
            assert!(!candidate.blocks_on_cancel());
            assert!(!candidate
                .trace
                .borrow()
                .events()
                .contains(&"boundary-grid-restored"));
        }
    }

    #[test]
    fn release_at_each_boundary_stage_keeps_confirmed_layout_without_manual_block() {
        for stage in 0..4 {
            let mut candidate = session(2);
            let original = candidate.initial.cells(candidate.area, GAP);
            let safe = candidate.before;
            let failed = Rect {
                right: safe.right + 400,
                ..safe
            };
            let targets = submit(&mut candidate, failed, 0);
            let outside = Rect {
                right: targets[1].left + 450,
                ..targets[1]
            };
            let Containment::Move(returned) = contain_translation(candidate.area, outside) else {
                unreachable!()
            };
            candidate.observe_pending(1, |_| Some(outside));
            candidate.protect_bounds(1, |_| Some(returned));
            if stage > 0 {
                candidate.observe_pending(2, |_| Some(returned));
            }
            if stage > 1 {
                let restore = candidate.prepare_recovery(safe).unwrap();
                for (id, cell) in candidate.neighbor_updates(&original) {
                    candidate.pending.push(id, cell, 3);
                }
                candidate.submitted(restore, None);
            }
            if stage > 2 {
                acknowledge(&mut candidate, 4, &original);
            }
            let had_pending = candidate.has_pending();
            let (finished, fallback) =
                candidate.final_layout(failed, |id| original.get(id.hwnd as usize - 1).copied());
            assert_eq!(finished.cells(candidate.area, GAP), original);
            assert_eq!(fallback, stage < 3);
            assert_eq!(
                candidate.has_pending(),
                had_pending,
                "выбор финала не отменяет ожидание и не выдаёт команды"
            );
            assert!(!candidate.blocks_on_cancel());
        }
    }

    #[test]
    fn boundary_return_restores_grid_resumes_and_remembers_limit_until_release() {
        let mut session = session(2);
        let safe = session.before;
        let failed = Rect {
            right: safe.right + 400,
            ..safe
        };
        let rejected_cells = submit(&mut session, failed, 0);
        let neighbor = session.order[1];
        let target = rejected_cells[1];
        let actual = Rect {
            right: target.left + 450,
            ..target
        };
        let Containment::Move(returned) = contain_translation(session.area, actual) else {
            panic!("нужно воспроизвести реальный выход")
        };
        session.observe_pending(1, |_| Some(actual));
        session.protect_bounds(1, |_| Some(returned));
        assert_eq!(
            session.observe_pending(2, |_| Some(returned)),
            PendingStatus::Ready
        );
        let restored = session
            .prepare_recovery(safe)
            .expect("подтверждённый возврат должен разрешать восстановление сетки");
        let restored_cells = restored.cells(session.area, GAP);
        let updates = session.neighbor_updates(&restored_cells);
        assert!(
            !updates.is_empty(),
            "восстановление не должно подавляться boundary_stop"
        );
        for (id, cell) in updates {
            session.pending.push(id, cell, 3);
        }
        session.submitted(restored, None);
        assert_eq!(
            acknowledge(&mut session, 4, &restored_cells),
            PendingStatus::Ready
        );
        assert!(session.resume_if_safe(safe));
        assert!(
            !session.boundary_stop,
            "возврат не выключает весь оставшийся жест"
        );
        let requests = session.pending.neighbors[&neighbor].requests;
        for delta in [400, 401, 600, 400] {
            let repeated = Rect {
                right: safe.right + delta,
                ..safe
            };
            let bounded = session.layout_at(repeated);
            assert_eq!(bounded.cells(session.area, GAP), restored_cells);
            assert!(session.neighbor_updates(&restored_cells).is_empty());
        }
        assert_eq!(session.pending.neighbors[&neighbor].requests, requests);
        let allowed = Rect {
            right: safe.right - 50,
            ..safe
        };
        let next_cells = submit(&mut session, allowed, 5);
        assert_ne!(
            next_cells, restored_cells,
            "допустимое движение должно продолжаться"
        );
        assert_eq!(
            acknowledge(&mut session, 6, &next_cells),
            PendingStatus::Ready
        );
        let (finished, fallback) =
            session.final_layout(allowed, |id| next_cells.get(id.hwnd as usize - 1).copied());
        assert!(!fallback);
        assert_eq!(finished.cells(session.area, GAP), next_cells);
    }

    #[test]
    fn boundary_return_is_size_preserving_once_and_does_not_train_rejected_layout() {
        for vertical in [false, true] {
            let mut session = session(2);
            let id = session.order[1];
            let confirmed = session.confirmed();
            let target = if vertical {
                Rect {
                    left: 6,
                    top: 770,
                    right: 594,
                    bottom: 794,
                }
            } else {
                Rect {
                    left: 1170,
                    top: 6,
                    right: 1194,
                    bottom: 794,
                }
            };
            let rejected = if vertical {
                Rect {
                    bottom: 1000,
                    ..target
                }
            } else {
                Rect {
                    right: 1500,
                    ..target
                }
            };
            let Containment::Move(safe) = contain_translation(session.area, rejected) else {
                panic!("тест должен требовать возврат")
            };
            session.pending.push(id, target, 0);
            session.submitted_layout = Some((GridLayout::new(1), None, target));
            assert_eq!(
                session.observe_pending(1, |_| Some(rejected)),
                PendingStatus::Waiting
            );
            assert!(session.boundary_stop);
            let mut corrections = 0;
            session.protect_bounds(1, |window| {
                assert_eq!(window, id);
                corrections += 1;
                Some(safe)
            });
            for now in [2, 50_000_000, 200_000_000] {
                session.observe_pending(now, |_| Some(rejected));
                session.protect_bounds(now, |_| panic!("вторая коррекция запрещена"));
            }
            assert!(!session.boundary_failed);
            assert_eq!(
                session.observe_pending(210_000_000, |_| Some(safe)),
                PendingStatus::Ready
            );
            session.protect_bounds(210_000_000, |_| panic!("уже подтверждено"));
            assert_eq!(corrections, 1);
            assert_eq!(session.confirmed(), confirmed);
            assert!(session.neighbor_updates(&session.preview).is_empty());
            let (layout, fallback) = session.final_layout(session.before, |_| Some(safe));
            assert!(fallback);
            assert_eq!(layout, confirmed);
            assert_eq!(
                session.pending.neighbors[&id].confirmed, 0,
                "коррекция не подтверждает отвергнутый resize"
            );

            // Даже финальная подстройка не получает второй корректирующей попытки.
            session.begin_final(true);
            assert_eq!(
                session.completion_result(),
                "finished-confirmed-boundary-return"
            );
            session.pending.push(id, target, 220_000_000);
            session.observe_pending(220_000_001, |_| Some(rejected));
            session.protect_bounds(220_000_001, |_| panic!("бюджет жеста исчерпан"));
            assert!(session.boundary_failed);
        }
    }

    #[test]
    fn failed_impossible_or_missing_boundary_return_never_retries() {
        for outcome in 0..4 {
            let mut session = session(2);
            let id = session.order[1];
            let target = Rect {
                left: 1170,
                top: 6,
                right: 1194,
                bottom: 794,
            };
            let actual = Rect {
                right: if outcome == 0 { 2500 } else { 1500 },
                ..target
            };
            session.pending.push(id, target, 0);
            session.observe_pending(1, |_| Some(actual));
            let area = session.area;
            session.protect_bounds(1, |_| {
                if outcome == 0 {
                    panic!("невозможно вместить")
                }
                if outcome == 1 {
                    None
                } else {
                    let Containment::Move(safe) = contain_translation(area, actual) else {
                        unreachable!()
                    };
                    Some(safe)
                }
            });
            if outcome >= 2 {
                session.observe_pending(300_000_000, |_| {
                    if outcome == 2 {
                        Some(actual)
                    } else {
                        None
                    }
                });
                session.protect_bounds(300_000_000, |_| panic!("нет повторных отправок"));
            }
            assert!(session.boundary_failed);
            session.protect_bounds(400_000_000, |_| panic!("отказ окончательный"));
        }
    }

    #[test]
    fn boundary_detection_handles_multiple_neighbors_and_never_touches_unrequested_windows() {
        let mut session = session(4);
        let ids = session.order[1..3].to_vec();
        let target = Rect {
            left: 1170,
            top: 6,
            right: 1194,
            bottom: 394,
        };
        let actual = Rect {
            right: 1400,
            ..target
        };
        for &id in &ids {
            session.pending.push(id, target, 0);
        }
        let mut reads = Vec::new();
        session.observe_pending(1, |id| {
            reads.push(id);
            Some(actual)
        });
        assert_eq!(reads, ids);
        let mut corrected = Vec::new();
        let area = session.area;
        session.protect_bounds(1, |id| {
            corrected.push(id);
            let Containment::Move(safe) = contain_translation(area, actual) else {
                unreachable!()
            };
            Some(safe)
        });
        assert_eq!(corrected, ids);
        assert_eq!(session.boundary_attempted.len(), 2);
        assert!(!session.boundary_failed);
    }

    #[test]
    fn release_replaces_old_wait_without_accepting_unconfirmed_proportions() {
        let mut session = session(2);
        let confirmed = session.confirmed();
        let failed = Rect {
            right: session.before.right + 200,
            ..session.before
        };
        submit(&mut session, failed, 0);
        let (fallback, used_fallback) = session.final_layout(failed, |_| {
            panic!("незавершённая партия запрещает обучение")
        });
        assert!(used_fallback);
        assert_eq!(fallback, confirmed);
        session.begin_final(used_fallback);
        assert!(!session.has_pending());
        assert!(session.final_submitted);
        assert_eq!(session.confirmed(), confirmed);
        assert_eq!(session.completion_result(), "finished-confirmed-fallback");
        let cells = fallback.cells(session.area, GAP);
        for (&id, &cell) in session.order.clone().iter().zip(&cells) {
            session.pending.push(id, cell, 300_000_000);
        }
        assert_eq!(
            acknowledge(&mut session, 300_000_001, &cells),
            PendingStatus::Ready
        );
        assert_eq!(session.confirmed(), confirmed);
    }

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
    fn repeated_same_and_nearby_rejections_stay_limited_after_one_recovery() {
        for count in [2, 4] {
            let mut session = session(count);
            let safe = session.before;
            let good_cells = session.initial.cells(session.area, GAP);
            let mut now = 0;
            for (attempt, delta) in [80, 80, 81].into_iter().enumerate() {
                let failed = Rect {
                    right: safe.right + delta,
                    ..safe
                };
                submit(&mut session, failed, now);
                now += 300_000_000;
                if attempt > 0 {
                    assert_eq!(session.active_resize_target(failed), Some(safe));
                    assert_eq!(
                        acknowledge(&mut session, now, &good_cells),
                        PendingStatus::Ready
                    );
                    continue;
                }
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
            assert_eq!(session.metrics.stalls, 1);
            assert_eq!(session.metrics.recoveries, 1);
            let events = session.trace.borrow().events();
            for name in [
                "target-timeout",
                "recovery-prepared",
                "recovery-submitted",
                "recovery-confirmed",
                "safe-resume",
            ] {
                assert_eq!(events.iter().filter(|&&event| event == name).count(), 1);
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
