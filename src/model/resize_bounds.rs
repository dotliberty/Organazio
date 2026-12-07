//! Проверка фактических границ без предположений о минимуме приложения.
use super::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Containment {
    Inside,
    Move(Rect),
    CannotFit,
}

/// Пока ответ ожидается, разрешает отступление, но не дальнейшее продвижение за цель.
pub fn limit_pending_progress(actual: Rect, safe: Rect, requested: Rect) -> Rect {
    let start = [safe.left, safe.top, safe.right, safe.bottom];
    let goal = [
        requested.left,
        requested.top,
        requested.right,
        requested.bottom,
    ];
    let mut edges = [actual.left, actual.top, actual.right, actual.bottom];
    for i in 0..4 {
        if goal[i] > start[i] {
            edges[i] = edges[i].min(goal[i]);
        } else if goal[i] < start[i] {
            edges[i] = edges[i].max(goal[i]);
        }
    }
    if edges[0] >= edges[2] || edges[1] >= edges[3] {
        return safe;
    }
    Rect {
        left: edges[0],
        top: edges[1],
        right: edges[2],
        bottom: edges[3],
    }
}

/// Не переносить ещё не подтверждённое сжатие к внешнему краю.
pub fn guarded_resize_step(area: Rect, current: Rect, target: Rect) -> Option<Rect> {
    let dimensions = |r: Rect| {
        [
            i64::from(r.right) - i64::from(r.left),
            i64::from(r.bottom) - i64::from(r.top),
        ]
    };
    if dimensions(current)
        .into_iter()
        .chain(dimensions(target))
        .any(|size| size <= 0 || size > i64::from(i32::MAX))
        || contain_translation(area, target) != Containment::Inside
    {
        return None;
    }
    let fits = i64::from(target.left) + i64::from(current.width().max(target.width()))
        <= i64::from(area.right)
        && i64::from(target.top) + i64::from(current.height().max(target.height()))
            <= i64::from(area.bottom);
    if fits {
        return Some(target);
    }
    let anchor = match contain_translation(area, current) {
        Containment::Inside => current,
        Containment::Move(contained) => contained,
        Containment::CannotFit => return None,
    };
    let step = Rect {
        right: anchor.left + current.width().min(target.width()),
        bottom: anchor.top + current.height().min(target.height()),
        ..anchor
    };
    (step != current).then_some(step)
}

/// Консервативная память неподтверждённой области только на текущий жест.
#[derive(Clone, Default)]
pub struct ResizeLimit {
    lower: [Option<i32>; 4],
    upper: [Option<i32>; 4],
    safe: Option<Rect>,
}

impl ResizeLimit {
    pub fn remember(&mut self, failed: Rect, safe: Rect) -> bool {
        let previous = (self.lower, self.upper);
        let failed = [failed.left, failed.top, failed.right, failed.bottom];
        let edges = [safe.left, safe.top, safe.right, safe.bottom];
        for i in 0..4 {
            if failed[i] > edges[i] {
                self.upper[i] = Some(self.upper[i].map_or(edges[i], |old| old.min(edges[i])));
            } else if failed[i] < edges[i] {
                self.lower[i] = Some(self.lower[i].map_or(edges[i], |old| old.max(edges[i])));
            }
        }
        self.safe = Some(safe);
        previous != (self.lower, self.upper)
    }

    pub fn apply(&self, input: Rect) -> Rect {
        let mut edges = [input.left, input.top, input.right, input.bottom];
        for (i, edge) in edges.iter_mut().enumerate() {
            let low = self.lower[i].unwrap_or(i32::MIN);
            let high = self.upper[i].unwrap_or(i32::MAX);
            if low > high {
                return self.safe.unwrap_or(input);
            }
            *edge = (*edge).clamp(low, high);
        }
        if edges[0] >= edges[2] || edges[1] >= edges[3] {
            return self.safe.unwrap_or(input);
        }
        Rect {
            left: edges[0],
            top: edges[1],
            right: edges[2],
            bottom: edges[3],
        }
    }
}

pub fn contain_translation(area: Rect, actual: Rect) -> Containment {
    let width = i64::from(actual.right) - i64::from(actual.left);
    let height = i64::from(actual.bottom) - i64::from(actual.top);
    let available_width = i64::from(area.right) - i64::from(area.left);
    let available_height = i64::from(area.bottom) - i64::from(area.top);
    if width <= 0 || height <= 0 || width > available_width || height > available_height {
        return Containment::CannotFit;
    }
    let left = i64::from(actual.left).clamp(i64::from(area.left), i64::from(area.right) - width);
    let top = i64::from(actual.top).clamp(i64::from(area.top), i64::from(area.bottom) - height);
    let contained = Rect {
        left: left as i32,
        top: top as i32,
        right: (left + width) as i32,
        bottom: (top + height) as i32,
    };
    if contained == actual {
        Containment::Inside
    } else {
        Containment::Move(contained)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_progress_caps_all_edges_both_directions_but_allows_retreat() {
        let safe = Rect {
            left: -500,
            top: -400,
            right: 500,
            bottom: 400,
        };
        for edge in 0..4 {
            for delta in [-80, 80] {
                let change = |delta| {
                    let mut r = safe;
                    match edge {
                        0 => r.left += delta,
                        1 => r.top += delta,
                        2 => r.right += delta,
                        _ => r.bottom += delta,
                    }
                    r
                };
                let requested = change(delta);
                assert_eq!(
                    limit_pending_progress(change(delta * 2), safe, requested),
                    requested
                );
                for retreat in [change(delta / 2), safe, change(-delta)] {
                    assert_eq!(limit_pending_progress(retreat, safe, requested), retreat);
                }
            }
        }
        let requested = Rect {
            right: 550,
            bottom: 450,
            ..safe
        };
        let actual = Rect {
            right: 650,
            bottom: 550,
            ..safe
        };
        assert_eq!(limit_pending_progress(actual, safe, requested), requested);
    }

    #[test]
    fn final_return_of_outside_active_uses_a_safe_intermediate_anchor() {
        let area = Rect {
            left: 0,
            top: 32,
            right: 2560,
            bottom: 1440,
        };
        let current = Rect {
            left: 6,
            top: 162,
            right: 1274,
            bottom: 1552,
        };
        let target = Rect {
            left: 6,
            top: 847,
            right: 1274,
            bottom: 1434,
        };
        let step = guarded_resize_step(area, current, target)
            .expect("помещающееся окно должно допускать безопасное восстановление");
        assert_ne!(step, target);
        assert_eq!(step.top, 50);
        assert_eq!(step.height(), target.height());
        let rejected = Rect {
            right: step.left + current.width(),
            bottom: step.top + current.height(),
            ..step
        };
        assert_eq!(contain_translation(area, rejected), Containment::Inside);
        assert_eq!(guarded_resize_step(area, step, target), Some(target));
    }

    #[test]
    fn outside_recovery_covers_four_edges_and_keeps_impossible_sizes_rejected() {
        let area = Rect {
            left: -1000,
            top: -800,
            right: 0,
            bottom: 0,
        };
        let target = Rect {
            left: -200,
            top: -200,
            right: 0,
            bottom: 0,
        };
        for current in [
            Rect {
                left: -1100,
                top: -700,
                right: -300,
                bottom: -100,
            },
            Rect {
                left: -700,
                top: -700,
                right: 100,
                bottom: -100,
            },
            Rect {
                left: -900,
                top: -900,
                right: -100,
                bottom: -300,
            },
            Rect {
                left: -900,
                top: -500,
                right: -100,
                bottom: 100,
            },
        ] {
            let step = guarded_resize_step(area, current, target).unwrap();
            let rejected = Rect {
                right: step.left + current.width(),
                bottom: step.top + current.height(),
                ..step
            };
            assert_eq!(contain_translation(area, step), Containment::Inside);
            assert_eq!(contain_translation(area, rejected), Containment::Inside);
            assert_eq!(guarded_resize_step(area, step, target), Some(target));
        }
        let too_wide = Rect {
            left: -1001,
            ..area
        };
        let too_tall = Rect { top: -801, ..area };
        for current in [too_wide, too_tall] {
            assert!(guarded_resize_step(area, current, target).is_none());
        }
    }

    #[test]
    fn risky_shrink_is_confirmed_before_translation_on_both_axes() {
        let area = Rect {
            left: -1000,
            top: -800,
            right: 0,
            bottom: 0,
        };
        let current = Rect {
            left: -1000,
            top: -800,
            right: -200,
            bottom: -200,
        };
        for target in [
            Rect {
                left: -400,
                right: 0,
                ..current
            },
            Rect {
                top: -300,
                bottom: 0,
                ..current
            },
            Rect {
                left: -400,
                top: -300,
                right: 0,
                bottom: 0,
            },
        ] {
            let step = guarded_resize_step(area, current, target).unwrap();
            assert_ne!(step, target);
            assert_eq!(step.left, current.left);
            assert_eq!(step.top, current.top);
            assert_eq!(contain_translation(area, step), Containment::Inside);
            // Приложение может отвергнуть размер, но старое положение не выносит его наружу.
            assert_eq!(contain_translation(area, current), Containment::Inside);
            assert_eq!(guarded_resize_step(area, step, target), Some(target));
            assert_eq!(guarded_resize_step(area, current, target), Some(step));
        }
        let outside = Rect { right: 1, ..area };
        assert!(guarded_resize_step(area, current, outside).is_none());
    }

    #[test]
    fn gesture_limit_mirrors_all_edges_remembers_nearby_rejections_and_resets() {
        let safe = Rect {
            left: -100,
            top: -50,
            right: 500,
            bottom: 450,
        };
        for edge in 0..4 {
            for delta in [-80, 80] {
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
                let mut limit = ResizeLimit::default();
                assert!(limit.remember(change(delta), safe));
                for further in [delta / 2, delta, delta * 2] {
                    assert_eq!(limit.apply(change(further)), safe);
                }
                assert_eq!(limit.apply(change(-delta)), change(-delta));
                assert!(!limit.remember(change(delta + delta.signum()), safe));
                assert_eq!(limit.apply(change(delta)), safe);
                assert_eq!(ResizeLimit::default().apply(change(delta)), change(delta));
            }
        }
    }

    #[test]
    fn corner_limit_keeps_both_restrictions_and_handles_invalid_combination() {
        let safe = Rect {
            left: 0,
            top: 0,
            right: 600,
            bottom: 400,
        };
        let mut limit = ResizeLimit::default();
        limit.remember(
            Rect {
                right: 700,
                bottom: 500,
                ..safe
            },
            safe,
        );
        assert_eq!(
            limit.apply(Rect {
                right: 650,
                bottom: 450,
                ..safe
            }),
            safe
        );
        let allowed = Rect {
            right: 550,
            bottom: 350,
            ..safe
        };
        assert_eq!(limit.apply(allowed), allowed);
        assert_eq!(
            limit.apply(Rect {
                left: 650,
                right: 700,
                ..safe
            }),
            safe
        );
        limit.remember(Rect { right: 650, ..safe }, allowed);
        assert_eq!(limit.apply(safe), allowed);
    }

    #[test]
    fn four_edges_and_corners_preserve_size_on_negative_coordinates() {
        let area = Rect {
            left: -1200,
            top: -800,
            right: 0,
            bottom: 0,
        };
        for left in [-1300, -1200, -600, -100, 100] {
            for top in [-900, -800, -400, -100, 100] {
                let actual = Rect {
                    left,
                    top,
                    right: left + 480,
                    bottom: top + 360,
                };
                let result = contain_translation(area, actual);
                let safe = match result {
                    Containment::Inside => actual,
                    Containment::Move(rect) => rect,
                    Containment::CannotFit => panic!("размер помещается"),
                };
                assert_eq!(safe.width(), actual.width());
                assert_eq!(safe.height(), actual.height());
                assert_eq!(contain_translation(area, safe), Containment::Inside);
            }
        }
    }

    #[test]
    fn impossible_and_invalid_sizes_are_not_blindly_shrunk() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 480,
            bottom: 360,
        };
        assert_eq!(contain_translation(area, area), Containment::Inside);
        for actual in [
            Rect { right: 481, ..area },
            Rect {
                bottom: 361,
                ..area
            },
            Rect { right: 0, ..area },
            Rect { bottom: -1, ..area },
        ] {
            assert_eq!(contain_translation(area, actual), Containment::CannotFit);
        }
        assert_eq!(
            contain_translation(Rect::default(), area),
            Containment::CannotFit
        );
    }

    #[test]
    fn extreme_coordinates_do_not_overflow_before_validation() {
        let area = Rect {
            left: i32::MIN,
            top: i32::MIN,
            right: i32::MAX,
            bottom: i32::MAX,
        };
        assert_eq!(contain_translation(area, area), Containment::Inside);
        let actual = Rect {
            left: i32::MAX - 10,
            top: i32::MIN,
            right: i32::MAX,
            bottom: 0,
        };
        assert_eq!(contain_translation(area, actual), Containment::Inside);
    }
}
