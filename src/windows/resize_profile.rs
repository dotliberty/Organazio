//! Ограниченный wall-clock профиль активного resize без покадрового вывода.
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
#[repr(usize)]
pub(super) enum Stage {
    Input,
    Context,
    Pending,
    FullScan,
    LocalCheck,
    Geometry,
    PreSend,
    Position,
    Safety,
    Other,
}

const STAGES: [(Stage, &str); 10] = [
    (Stage::Input, "input"),
    (Stage::Context, "context"),
    (Stage::Pending, "pending_poll"),
    (Stage::FullScan, "full_scan"),
    (Stage::LocalCheck, "local_check"),
    (Stage::Geometry, "geometry"),
    (Stage::PreSend, "pre_send"),
    (Stage::Position, "position"),
    (Stage::Safety, "safety"),
    (Stage::Other, "other"),
];

#[derive(Clone, Copy, Default)]
struct Sample {
    calls: u64,
    total_ns: u128,
    max_ns: u128,
}

impl Sample {
    fn add(&mut self, ns: u128) {
        self.calls += 1;
        self.total_ns += ns;
        self.max_ns = self.max_ns.max(ns);
    }

    fn merge(&mut self, other: Self) {
        self.calls += other.calls;
        self.total_ns += other.total_ns;
        self.max_ns = self.max_ns.max(other.max_ns);
    }
}

#[derive(Default)]
pub(super) struct ProfileStep {
    samples: RefCell<[Sample; STAGES.len()]>,
    pub planned: Cell<usize>,
    pub promotion_latched: Cell<bool>,
    pub promotion_changed: Cell<bool>,
    pub recovery: Cell<bool>,
    pub membership_hits: Cell<u64>,
    pub membership_queries: Cell<u64>,
}

impl ProfileStep {
    pub fn scope(&self, stage: Stage) -> Scope<'_> {
        Scope {
            profile: self,
            stage,
            started: Instant::now(),
        }
    }
}

pub(super) struct Scope<'a> {
    profile: &'a ProfileStep,
    stage: Stage,
    started: Instant,
}

impl Drop for Scope<'_> {
    fn drop(&mut self) {
        self.profile.samples.borrow_mut()[self.stage as usize]
            .add(self.started.elapsed().as_nanos());
    }
}

#[derive(Default)]
pub(super) struct ResizeProfile {
    samples: [Sample; STAGES.len()],
    steps: u64,
    max_planned: usize,
    max_accepted: u64,
    max_pending: usize,
    multi_command_steps: u64,
    promotion_steps: u64,
    promotion_changes: u64,
    recovery_steps: u64,
    membership_hits: u64,
    membership_queries: u64,
}

impl ResizeProfile {
    pub fn record(&mut self, step: ProfileStep, elapsed: Duration, accepted: u64, pending: usize) {
        let mut samples = step.samples.into_inner();
        let accounted: u128 = samples.iter().map(|sample| sample.total_ns).sum();
        samples[Stage::Other as usize].add(elapsed.as_nanos().saturating_sub(accounted));
        for (total, sample) in self.samples.iter_mut().zip(samples) {
            total.merge(sample);
        }
        self.steps += 1;
        self.max_planned = self.max_planned.max(step.planned.get());
        self.max_accepted = self.max_accepted.max(accepted);
        self.max_pending = self.max_pending.max(pending);
        self.multi_command_steps += u64::from(accepted > 1);
        self.promotion_steps += u64::from(step.promotion_latched.get());
        self.promotion_changes += u64::from(step.promotion_changed.get());
        self.recovery_steps += u64::from(step.recovery.get());
        self.membership_hits += step.membership_hits.get();
        self.membership_queries += step.membership_queries.get();
    }

    pub fn report(&self, gesture: u64, windows: usize) {
        eprintln!(
            "Organazio: resize-profile gesture={gesture} phase=active steps={} windows={windows} max_planned={} max_accepted={} max_pending={} multi_command_steps={} promotion_latched_steps={} promotion_changes={} recovery_steps={} readonly_membership_hits={} readonly_membership_queries={}",
            self.steps, self.max_planned, self.max_accepted, self.max_pending, self.multi_command_steps,
            self.promotion_steps, self.promotion_changes, self.recovery_steps,
            self.membership_hits, self.membership_queries
        );
        for (stage, name) in STAGES {
            let sample = self.samples[stage as usize];
            eprintln!(
                "Organazio: resize-profile-stage gesture={gesture} stage={name} calls={} total_us={} call_avg_us={:.2} step_avg_us={:.2} max_us={}",
                sample.calls, sample.total_ns / 1000,
                sample.total_ns as f64 / sample.calls.max(1) as f64 / 1000.0,
                sample.total_ns as f64 / self.steps.max(1) as f64 / 1000.0,
                sample.max_ns / 1000
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_stage_costs_and_workload_are_accumulated_without_double_counting_other() {
        let mut profile = ResizeProfile::default();
        let first = ProfileStep::default();
        first.planned.set(3);
        first.promotion_latched.set(true);
        first.promotion_changed.set(true);
        first.recovery.set(true);
        first.samples.borrow_mut()[Stage::Geometry as usize].add(20_000);
        profile.record(first, Duration::from_micros(100), 2, 3);
        let second = ProfileStep::default();
        second.samples.borrow_mut()[Stage::Geometry as usize].add(50_000);
        profile.record(second, Duration::from_micros(60), 0, 1);
        assert_eq!(profile.steps, 2);
        assert_eq!(profile.samples[Stage::Geometry as usize].total_ns, 70_000);
        assert_eq!(profile.samples[Stage::Geometry as usize].max_ns, 50_000);
        assert_eq!(profile.samples[Stage::Other as usize].total_ns, 90_000);
        assert_eq!(profile.max_planned, 3);
        assert_eq!(profile.max_accepted, 2);
        assert_eq!(profile.max_pending, 3);
        assert_eq!(profile.multi_command_steps, 1);
        assert_eq!(profile.promotion_steps, 1);
        assert_eq!(profile.promotion_changes, 1);
        assert_eq!(profile.recovery_steps, 1);
    }

    #[test]
    fn raii_scope_records_early_return_once() {
        fn early(step: &ProfileStep) {
            let _scope = step.scope(Stage::Context);
        }
        let step = ProfileStep::default();
        early(&step);
        assert_eq!(step.samples.borrow()[Stage::Context as usize].calls, 1);
        assert!(step
            .samples
            .borrow()
            .iter()
            .enumerate()
            .all(|(index, sample)| index == Stage::Context as usize || sample.calls == 0));
    }
}
