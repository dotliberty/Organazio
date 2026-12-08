//! Геометрия MagicPlace, не зависящая от HWND и системных вызовов.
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
}

impl PanelLayout {
    pub fn new(width: i32, height: i32, scale: i32) -> Self {
        let s = scale.max(1);
        let width = width.max(0);
        let height = height.max(0);
        let left = (12 * s).min(width);
        let top = (height - 52 * s).max(0);
        let strip = Rect {
            left,
            top,
            right: (width - 56 * s).max(left),
            bottom: (height - 12 * s).max(top),
        };
        let logo_width = (width - 32 * s).clamp(0, 360 * s);
        let logo_height = (logo_width * 9 / 50).min((strip.top - 24 * s).max(0));
        let logo = Rect {
            left: (width - logo_width) / 2,
            top: (strip.top - logo_height) / 2,
            right: (width + logo_width) / 2,
            bottom: (strip.top + logo_height) / 2,
        };
        Self {
            columns: (strip.width() / (44 * s)).max(1) as usize,
            rows: usize::from(strip.width() >= 40 * s && strip.height() >= 40 * s),
            grid: strip,
            logo,
            add: Rect {
                left: (width - 52 * s).max(0),
                top: strip.top,
                right: (width - 12 * s).max(0),
                bottom: strip.bottom,
            },
        }
    }

    pub fn capacity(&self) -> usize {
        self.columns * self.rows
    }

    pub fn cell(&self, index: usize) -> Rect {
        let w = self.grid.width() / self.columns as i32;
        let h = if self.rows == 0 {
            0
        } else {
            self.grid.height() / self.rows as i32
        };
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
            let layout = PanelLayout::new(w, h, 1);
            for i in 0..layout.capacity() {
                let cell = layout.cell(i);
                assert!(cell.left >= 0 && cell.right <= w);
                assert!(cell.top > layout.logo.bottom);
                assert!(cell.right <= layout.add.left);
                assert_eq!(cell.width(), cell.height());
            }
        }
        assert_eq!(PanelLayout::new(40, 40, 1).capacity(), 0);
    }
}
