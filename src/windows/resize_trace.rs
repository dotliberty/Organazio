//! Ограниченный журнал переходов, без опроса ОС и покадрового вывода.
use super::{Direction, Rect, WindowId};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_GESTURE: AtomicU64 = AtomicU64::new(1);
const CAPACITY: usize = 128;

#[derive(Debug)]
pub(super) struct TargetTrace {
    pub id: WindowId,
    pub target: Rect,
    pub actual: Option<Rect>,
}

#[derive(Debug)]
pub(super) struct Transition {
    pub at_ns: u64,
    pub event: &'static str,
    pub from: &'static str,
    pub to: &'static str,
    pub input: Rect,
    pub requested_input: Option<Rect>,
    pub safe_input: Rect,
    pub confirmed: Vec<(WindowId, Rect)>,
    pub promotion: Option<Direction>,
    pub recovery_command: bool,
    pub targets: Vec<TargetTrace>,
}

pub(super) struct ResizeTrace {
    pub id: u64,
    entries: VecDeque<Transition>,
    dropped: u64,
    reported: bool,
}

impl ResizeTrace {
    pub fn new() -> Self {
        Self {
            id: NEXT_GESTURE.fetch_add(1, Ordering::Relaxed),
            entries: VecDeque::new(),
            dropped: 0,
            reported: false,
        }
    }

    pub fn record(&mut self, event: Transition) {
        if self.entries.len() == CAPACITY {
            self.entries.remove(1);
            self.dropped += 1;
        }
        self.entries.push_back(event);
    }

    #[cfg(test)]
    pub fn events(&self) -> Vec<&'static str> {
        self.entries.iter().map(|entry| entry.event).collect()
    }

    #[cfg(test)]
    pub fn last(&self) -> &Transition {
        self.entries.back().expect("recorded transition")
    }

    pub fn report(&mut self, active: WindowId) {
        if self.reported {
            return;
        }
        self.reported = true;
        eprintln!(
            "Organazio: resize-trace gesture={} active={active:?} retained={} dropped={}",
            self.id,
            self.entries.len(),
            self.dropped
        );
        for entry in &self.entries {
            eprintln!(
                "Organazio: resize-transition gesture={} at_ns={} event={} from={} to={} input={:?} requested_input={:?} safe_input={:?} confirmed={:?} promotion={:?} recovery_command={}",
                self.id, entry.at_ns, entry.event, entry.from, entry.to,
                entry.input, entry.requested_input, entry.safe_input, entry.confirmed, entry.promotion,
                entry.recovery_command
            );
            for target in &entry.targets {
                eprintln!(
                    "Organazio: resize-transition-target gesture={} at_ns={} id={:?} target={:?} actual={:?}",
                    self.id, entry.at_ns, target.id, target.target, target.actual
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(at_ns: u64) -> Transition {
        Transition {
            at_ns,
            event: "test",
            from: "waiting",
            to: "stalled",
            input: Rect::default(),
            requested_input: None,
            safe_input: Rect::default(),
            confirmed: Vec::new(),
            promotion: None,
            recovery_command: false,
            targets: Vec::new(),
        }
    }

    #[test]
    fn bounded_trace_preserves_first_and_latest_in_order() {
        let mut trace = ResizeTrace::new();
        for now in 0..1000 {
            trace.record(event(now));
        }
        assert_eq!(trace.entries.len(), CAPACITY);
        assert_eq!(trace.dropped, 872);
        let times: Vec<_> = trace.entries.iter().map(|event| event.at_ns).collect();
        assert_eq!(times[0], 0);
        assert_eq!(times[1], 873);
        assert_eq!(times[127], 999);
    }

    #[test]
    fn report_is_once_and_gestures_have_distinct_ids() {
        let mut trace = ResizeTrace::new();
        assert_ne!(trace.id, ResizeTrace::new().id);
        trace.record(event(1));
        trace.report(WindowId { hwnd: 1, pid: 2 });
        assert!(trace.reported);
        trace.report(WindowId { hwnd: 1, pid: 2 });
        assert_eq!(trace.entries.len(), 1);
    }
}
