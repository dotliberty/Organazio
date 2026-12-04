//! Ограниченная восстановительная проба без догадок о минимуме приложения.
use super::Rect;

pub struct RecoveryGate {
    failed: Rect,
    safe: Rect,
    attempted: bool,
}

impl RecoveryGate {
    pub fn new(failed: Rect, safe: Rect) -> Self {
        Self {
            failed,
            safe,
            attempted: false,
        }
    }

    pub fn attempted(&self) -> bool {
        self.attempted
    }

    pub fn returned_to_safe(&self, current: Rect) -> bool {
        self.failed != self.safe
            && [
                (self.failed.left, self.safe.left, current.left),
                (self.failed.top, self.safe.top, current.top),
                (self.failed.right, self.safe.right, current.right),
                (self.failed.bottom, self.safe.bottom, current.bottom),
            ]
            .into_iter()
            .all(|(failed, safe, current)| match failed.cmp(&safe) {
                std::cmp::Ordering::Greater => current <= safe,
                std::cmp::Ordering::Less => current >= safe,
                std::cmp::Ordering::Equal => true,
            })
    }

    pub fn can_recover(&self, current: Rect) -> bool {
        !self.attempted && self.returned_to_safe(current)
    }

    pub fn mark_attempted(&mut self) {
        self.attempted = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_requires_crossing_safe_edge_in_all_mirrored_directions() {
        let safe = Rect {
            left: -100,
            top: -50,
            right: 100,
            bottom: 150,
        };
        for edge in 0..4 {
            for delta in [-40, 40] {
                let change = |delta| {
                    let mut rect = safe;
                    match edge {
                        0 => rect.left += delta,
                        1 => rect.top += delta,
                        2 => rect.right += delta,
                        _ => rect.bottom += delta,
                    }
                    rect
                };
                let mut gate = RecoveryGate::new(change(delta), safe);
                assert!(!gate.can_recover(change(delta)));
                assert!(!gate.can_recover(change(delta / 2)));
                assert!(gate.can_recover(safe));
                assert!(gate.can_recover(change(-delta)));
                gate.mark_attempted();
                for _ in 0..1000 {
                    assert!(!gate.can_recover(safe));
                }
                assert!(gate.returned_to_safe(safe));
            }
        }
    }

    #[test]
    fn corner_needs_both_edges_and_equal_geometry_does_not_invent_a_direction() {
        let safe = Rect {
            left: 0,
            top: 0,
            right: 500,
            bottom: 500,
        };
        let failed = Rect {
            right: 600,
            bottom: 600,
            ..safe
        };
        let gate = RecoveryGate::new(failed, safe);
        assert!(!gate.can_recover(Rect {
            right: 500,
            ..failed
        }));
        assert!(!gate.can_recover(Rect {
            bottom: 500,
            ..failed
        }));
        assert!(gate.can_recover(safe));
        let unchanged = RecoveryGate::new(safe, safe);
        assert!(!unchanged.can_recover(safe));
        assert!(!unchanged.can_recover(failed));
    }
}
