//! Проверка фактических границ без предположений о минимуме приложения.
use super::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Containment {
    Inside,
    Move(Rect),
    CannotFit,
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
