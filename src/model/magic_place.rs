//! Геометрия MagicPlace, не зависящая от HWND и системных вызовов.
pub fn overlaps(a: Rect, b: Rect) -> bool {
    a.left < b.right
        && a.right > b.left
        && a.top < b.bottom
        && a.bottom > b.top
        && a.left < a.right
        && a.top < a.bottom
        && b.left < b.right
        && b.top < b.bottom
}
use super::{Direction, Rect};

const TOLERANCE: i32 = 8;

fn near(a: i32, b: i32) -> bool {
    (i64::from(a) - i64::from(b)).abs() <= i64::from(TOLERANCE)
}

fn overlap(a: i32, b: i32, c: i32, d: i32) -> bool {
    b.min(d) - a.max(c) > TOLERANCE
}

/// Только одна изменённая кромка, направленная внутрь, без соседа с этой стороны.
pub fn outer_shrink(
    slot: Rect,
    before: Rect,
    after: Rect,
    peers: &[Rect],
    minimum: i32,
) -> Option<(Direction, i32)> {
    if before.width() <= 0 || before.height() <= 0 || after.width() < 64 || after.height() < 64 {
        return None;
    }
    let unchanged = [
        near(before.left, after.left),
        near(before.top, after.top),
        near(before.right, after.right),
        near(before.bottom, after.bottom),
    ];
    if unchanged.iter().filter(|&&v| !v).count() != 1 {
        return None;
    }
    let (side, extent, inward) = if !unchanged[0] {
        (
            Direction::Left,
            after.left - slot.left,
            after.left > before.left,
        )
    } else if !unchanged[1] {
        (Direction::Up, after.top - slot.top, after.top > before.top)
    } else if !unchanged[2] {
        (
            Direction::Right,
            slot.right - after.right,
            after.right < before.right,
        )
    } else {
        (
            Direction::Down,
            slot.bottom - after.bottom,
            after.bottom < before.bottom,
        )
    };
    if !inward || extent < minimum || !external(slot, side, peers) {
        return None;
    }
    split(slot, side, extent, 6)?;
    Some((side, extent))
}

pub fn external(slot: Rect, side: Direction, peers: &[Rect]) -> bool {
    !peers.iter().any(|r| match side {
        Direction::Left => {
            r.right <= slot.left + TOLERANCE && overlap(slot.top, slot.bottom, r.top, r.bottom)
        }
        Direction::Right => {
            r.left >= slot.right - TOLERANCE && overlap(slot.top, slot.bottom, r.top, r.bottom)
        }
        Direction::Up => {
            r.bottom <= slot.top + TOLERANCE && overlap(slot.left, slot.right, r.left, r.right)
        }
        Direction::Down => {
            r.top >= slot.bottom - TOLERANCE && overlap(slot.left, slot.right, r.left, r.right)
        }
    })
}

pub fn extent(slot: Rect, side: Direction, actual: Rect) -> i32 {
    match side {
        Direction::Left => actual.left - slot.left,
        Direction::Right => slot.right - actual.right,
        Direction::Up => actual.top - slot.top,
        Direction::Down => slot.bottom - actual.bottom,
    }
}

/// extent включает зазор между владельцем и свободным местом.
pub fn split(slot: Rect, side: Direction, extent: i32, gap: i32) -> Option<(Rect, Rect)> {
    if gap < 0 || extent <= gap || slot.width() < 64 || slot.height() < 64 {
        return None;
    }
    let (owner, place) = match side {
        Direction::Left => (
            Rect {
                left: slot.left.checked_add(extent)?,
                ..slot
            },
            Rect {
                right: slot.left.checked_add(extent - gap)?,
                ..slot
            },
        ),
        Direction::Right => (
            Rect {
                right: slot.right.checked_sub(extent)?,
                ..slot
            },
            Rect {
                left: slot.right.checked_sub(extent - gap)?,
                ..slot
            },
        ),
        Direction::Up => (
            Rect {
                top: slot.top.checked_add(extent)?,
                ..slot
            },
            Rect {
                bottom: slot.top.checked_add(extent - gap)?,
                ..slot
            },
        ),
        Direction::Down => (
            Rect {
                bottom: slot.bottom.checked_sub(extent)?,
                ..slot
            },
            Rect {
                top: slot.bottom.checked_sub(extent - gap)?,
                ..slot
            },
        ),
    };
    (owner.width() >= 64 && owner.height() >= 64 && place.width() > 0 && place.height() > 0)
        .then_some((owner, place))
}

pub fn usable(place: Rect, dpi: u32) -> bool {
    let scale = i64::from(dpi.max(96));
    i64::from(place.width()) * 96 >= 180 * scale && i64::from(place.height()) * 96 >= 220 * scale
}

#[derive(Clone, Debug)]
pub struct PanelLayout {
    pub columns: usize,
    pub rows: usize,
    pub grid: Rect,
    pub logo: Rect,
    pub add: Rect,
    pub sheet: Rect,
    pub date: Rect,
}

impl PanelLayout {
    pub fn new(width: i32, height: i32, scale: i32, items: usize) -> Self {
        let s = scale.max(1);
        let width = width.max(0);
        let height = height.max(0);
        let available = (width - 24 * s).max(0);
        let capacity = ((available + 4 * s) / (32 * s)).saturating_sub(2).max(0) as usize;
        let visible = items.min(capacity);
        let strip_width = ((visible as i32 + 2) * 32 * s - 4 * s).min(width);
        let logo_width = available.min(360 * s);
        let logo_height = (logo_width * 7 / super::brand::WORDMARK_COLUMNS + 2 * s)
            .min(44 * s)
            .min((height - 64 * s).max(0));
        let top = ((height - logo_height - 64 * s) / 2).max(0);
        let logo = Rect {
            left: (width - logo_width) / 2,
            top,
            right: (width + logo_width) / 2,
            bottom: top + logo_height,
        };
        let strip = Rect {
            left: (width - strip_width) / 2,
            top: (logo.bottom + 8 * s).min(height),
            right: (width + strip_width) / 2,
            bottom: (logo.bottom + 36 * s).min(height),
        };
        Self {
            columns: visible.max(1),
            rows: usize::from(visible != 0 && strip.height() >= 28 * s),
            grid: Rect {
                left: (strip.left + 32 * s).min(strip.right),
                right: (strip.right - 32 * s).max((strip.left + 32 * s).min(strip.right)),
                ..strip
            },
            logo,
            add: Rect {
                left: (strip.right - 28 * s).max(strip.left),
                top: strip.top,
                right: strip.right,
                bottom: strip.bottom,
            },
            sheet: Rect {
                right: (strip.left + 28 * s).min(strip.right),
                ..strip
            },
            date: Rect {
                left: (12 * s).min(width / 2),
                top: (strip.bottom + 8 * s).min(height),
                right: (width - 12 * s).max(width / 2),
                bottom: (strip.bottom + 28 * s).min(height),
            },
        }
    }

    pub fn capacity(&self) -> usize {
        self.columns * self.rows
    }

    pub fn cell(&self, index: usize) -> Rect {
        let h = if self.rows == 0 {
            0
        } else {
            self.grid.height() / self.rows as i32
        };
        let w = h * 8 / 7;
        let left = self.grid.left + (index % self.columns) as i32 * w;
        let top = self.grid.top + (index / self.columns) as i32 * h;
        Rect {
            left,
            top,
            right: left + w.min(h),
            bottom: top + h,
        }
    }
}

/// Сначала подтверждаем сжатие на исходной позиции, затем переносим всё новое окно.
pub fn launch_step(current: Rect, place: Rect) -> Option<Rect> {
    let dimensions = |r: Rect| {
        (
            i64::from(r.right) - i64::from(r.left),
            i64::from(r.bottom) - i64::from(r.top),
        )
    };
    let (cw, ch) = dimensions(current);
    let (pw, ph) = dimensions(place);
    if [cw, ch, pw, ph]
        .iter()
        .any(|&v| v <= 0 || v > i64::from(i32::MAX))
    {
        return None;
    }
    if cw > pw || ch > ph {
        Some(Rect {
            right: current.left.checked_add(cw.min(pw) as i32)?,
            bottom: current.top.checked_add(ch.min(ph) as i32)?,
            ..current
        })
    } else {
        Some(place)
    }
}

/// Не перехватываем старые окна, чужой PID или неоднозначный результат запуска.
pub fn launched_window<W: Copy + Eq>(pid: u32, before: &[W], windows: &[(W, u32)]) -> Option<W> {
    if pid == 0 {
        return None;
    }
    let mut matching = windows
        .iter()
        .filter(|(id, p)| *p == pid && !before.contains(id));
    let id = matching.next()?.0;
    matching.next().is_none().then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_occupancy_covers_every_intersected_monitor_but_not_touching_edges() {
        let left = Rect {
            left: -1000,
            top: 0,
            right: 0,
            bottom: 800,
        };
        let right = Rect {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 800,
        };
        let spanning = Rect {
            left: -100,
            top: 100,
            right: 100,
            bottom: 500,
        };
        assert!(overlaps(left, spanning) && overlaps(right, spanning));
        assert!(!overlaps(left, right));
        assert!(!overlaps(
            left,
            Rect {
                right: left.left,
                ..left
            }
        ));
    }
    fn rect(l: i32, t: i32, r: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }
    #[test]
    fn all_external_edges_split_without_overlap() {
        let slot = rect(-1000, -600, 0, 200);
        for side in [
            Direction::Left,
            Direction::Right,
            Direction::Up,
            Direction::Down,
        ] {
            let (owner, place) = split(slot, side, 250, 6).unwrap();
            assert_eq!(outer_shrink(slot, slot, owner, &[], 12), Some((side, 250)));
            assert!(usable(place, 96));
            let shared = owner.right.min(place.right) > owner.left.max(place.left)
                && owner.bottom.min(place.bottom) > owner.top.max(place.top);
            assert!(!shared);
            assert_eq!(extent(slot, side, owner), 250);
        }
    }
    #[test]
    fn shared_edge_and_corners_are_not_magic() {
        let slot = rect(0, 0, 1000, 800);
        assert!(outer_shrink(
            slot,
            slot,
            rect(0, 0, 700, 800),
            &[rect(1006, 0, 1600, 800)],
            12
        )
        .is_none());
        assert!(outer_shrink(slot, slot, rect(0, 0, 700, 500), &[], 12).is_none());
        assert!(outer_shrink(slot, slot, rect(200, 0, 1200, 800), &[], 12).is_none());
        assert!(outer_shrink(slot, slot, rect(0, 0, 1200, 800), &[], 12).is_none());
        // Диагональный сосед не закрывает внешний край.
        assert!(outer_shrink(
            slot,
            slot,
            rect(0, 0, 700, 800),
            &[rect(1006, 806, 1600, 1200)],
            12
        )
        .is_some());
    }
    #[test]
    fn rejects_small_and_invalid_regions() {
        let slot = rect(0, 0, 1000, 800);
        assert!(split(slot, Direction::Left, 990, 6).is_none());
        assert!(split(slot, Direction::Left, 6, 6).is_none());
        assert!(!usable(rect(0, 0, 120, 800), 96));
        assert!(!usable(rect(0, 0, 200, 300), 144));
        assert!(outer_shrink(slot, slot, rect(0, 0, 995, 800), &[], 12).is_none());
    }
    #[test]
    fn launch_identity_is_conservative() {
        assert_eq!(launched_window(10, &[1], &[(1, 10), (2, 20)]), None);
        assert_eq!(launched_window(10, &[1], &[(1, 10), (2, 10)]), Some(2));
        assert_eq!(launched_window(10, &[1], &[(2, 10), (3, 10)]), None);
        assert_eq!(launched_window(0, &[], &[(2, 0)]), None);
    }
    #[test]
    fn icon_strip_stays_below_logo_and_before_add() {
        for (w, h) in [(180, 220), (400, 800), (1200, 250)] {
            let layout = PanelLayout::new(w, h, 1, 32);
            for i in 0..layout.capacity() {
                let cell = layout.cell(i);
                assert!(cell.left >= 0 && cell.right <= w);
                assert_eq!(cell.top, layout.logo.bottom + 8);
                assert!(cell.right <= layout.add.left);
                assert_eq!(cell.width(), cell.height());
                assert_eq!(cell.height(), 28);
                assert!(cell.bottom < layout.date.top);
            }
        }
        assert_eq!(PanelLayout::new(40, 40, 1, 32).capacity(), 0);
        let empty = PanelLayout::new(400, 800, 1, 0);
        assert_eq!(empty.add.width(), 28);
        assert_eq!(empty.capacity(), 0);
        let one = PanelLayout::new(400, 800, 1, 1);
        assert_eq!(one.capacity(), 1);
        assert_eq!(one.add.right - one.grid.left, 60);
        assert_eq!(one.date.top - one.add.bottom, 8);
    }

    #[test]
    fn new_window_shrinks_before_moving_to_entire_place_on_another_monitor() {
        let place = rect(-800, -500, -400, 100);
        let large = rect(2000, 1000, 4000, 2200);
        let first = launch_step(large, place).unwrap();
        assert_eq!(first, rect(2000, 1000, 2400, 1600));
        assert_eq!(launch_step(first, place), Some(place));
        assert_eq!(launch_step(place, place), Some(place));
        for place in [
            rect(-1200, 0, -900, 600),
            rect(3000, 0, 3300, 600),
            rect(0, -1200, 600, -900),
            rect(0, 2000, 600, 2300),
        ] {
            let first = launch_step(large, place).unwrap();
            assert_eq!(first.left, large.left);
            assert_eq!(first.top, large.top);
            assert_eq!(launch_step(first, place), Some(place));
        }
        assert_eq!(
            launch_step(rect(0, 0, 100, 100), rect(300, 400, 900, 1200)),
            Some(rect(300, 400, 900, 1200))
        );
        assert_eq!(launch_step(rect(0, 0, 0, 100), place), None);
        assert_eq!(launch_step(large, rect(0, 0, 0, 100)), None);
    }

    #[test]
    fn compact_content_block_scales_and_strip_is_only_as_wide_as_its_items() {
        for s in [1, 2, 3] {
            for items in [0, 1, 7, 32] {
                for (w, h) in [(180, 220), (300, 800), (1200, 240)] {
                    let layout = PanelLayout::new(w * s, h * s, s, items);
                    assert_eq!(layout.add.top - layout.logo.bottom, 8 * s);
                    assert_eq!(layout.date.top - layout.add.bottom, 8 * s);
                    let count = layout.capacity();
                    let strip_left = layout.sheet.left;
                    assert_eq!(
                        layout.add.right - strip_left,
                        count as i32 * 32 * s + 60 * s
                    );
                    for r in [layout.logo, layout.add, layout.date] {
                        assert!(r.left >= 0 && r.right <= w * s);
                        assert!(r.top >= 0 && r.bottom <= h * s);
                    }
                    for i in 0..count {
                        let cell = layout.cell(i);
                        assert_eq!((cell.width(), cell.height()), (28 * s, 28 * s));
                        assert!(cell.right <= layout.add.left - 4 * s);
                        assert!(cell.left >= layout.sheet.right + 4 * s);
                    }
                }
            }
        }
    }
}
