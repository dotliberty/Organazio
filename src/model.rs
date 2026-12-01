#![cfg_attr(not(windows), allow(dead_code))]

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(self) -> i32 {
        self.right - self.left
    }

    pub fn height(self) -> i32 {
        self.bottom - self.top
    }

    fn center(self) -> (i64, i64) {
        (
            i64::from(self.left) + i64::from(self.right),
            i64::from(self.top) + i64::from(self.bottom),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Down,
    Up,
    Right,
}

/// Equal-height rows; an incomplete last row fills the available width.
pub fn grid(area: Rect, count: usize, gap: i32) -> Vec<Rect> {
    if count == 0 || area.width() <= 0 || area.height() <= 0 {
        return Vec::new();
    }
    let mut cols = 1usize;
    while cols.saturating_mul(cols) < count {
        cols += 1;
    }
    let rows = count.div_ceil(cols);
    // Reject impossible density rather than creating zero-sized or negative windows.
    if cols > area.width() as usize || rows > area.height() as usize {
        return Vec::new();
    }
    let gap = gap.max(0).min(
        (area.width() / cols as i32)
            .min(area.height() / rows as i32)
            .saturating_sub(1)
            / 2,
    );
    (0..count)
        .map(|index| {
            let row = index / cols;
            let col = index % cols;
            let in_row = cols.min(count - row * cols);
            let x =
                |n: usize| area.left + (i64::from(area.width()) * n as i64 / in_row as i64) as i32;
            let y =
                |n: usize| area.top + (i64::from(area.height()) * n as i64 / rows as i64) as i32;
            Rect {
                left: x(col) + gap,
                right: x(col + 1) - gap,
                top: y(row) + gap,
                bottom: y(row + 1) - gap,
            }
        })
        .collect()
}

pub fn neighbor(rects: &[Rect], index: usize, direction: Direction) -> Option<usize> {
    let (x, y) = rects.get(index)?.center();
    rects
        .iter()
        .enumerate()
        .filter_map(|(i, rect)| {
            let (cx, cy) = rect.center();
            let (forward, side) = match direction {
                Direction::Left => (x - cx, (y - cy).abs()),
                Direction::Right => (cx - x, (y - cy).abs()),
                Direction::Up => (y - cy, (x - cx).abs()),
                Direction::Down => (cy - y, (x - cx).abs()),
            };
            (forward > 0).then_some((i, forward + side * 3))
        })
        .min_by_key(|&(i, distance)| (distance, i))
        .map(|(i, _)| i)
}

pub fn reconcile<T: Copy + Eq>(order: &mut Vec<T>, observed: &[T]) {
    order.retain(|id| observed.contains(id));
    for id in observed {
        if !order.contains(id) {
            order.push(*id);
        }
    }
}

/// Place below the cursor, flip above near the bottom, and clamp to the work area.
pub fn popup_rect(work: Rect, cursor: (i32, i32), size: (i32, i32), gap: i32) -> Option<Rect> {
    if work.width() <= 0 || work.height() <= 0 || size.0 <= 0 || size.1 <= 0 {
        return None;
    }
    let width = size.0.min(work.width());
    let height = size.1.min(work.height());
    let left = cursor.0.clamp(work.left, work.right - width);
    let below = cursor.1.saturating_add(gap.max(0));
    let top = if below.saturating_add(height) <= work.bottom {
        below
    } else {
        cursor.1.saturating_sub(gap.max(0)).saturating_sub(height)
    }
    .clamp(work.top, work.bottom - height);
    Some(Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };

    #[test]
    fn grid_stays_inside_work_area_without_overlaps() {
        for count in 0..100 {
            let cells = grid(AREA, count, 8);
            assert_eq!(cells.len(), count);
            for (i, a) in cells.iter().enumerate() {
                assert!(a.left >= AREA.left && a.right <= AREA.right);
                assert!(a.top >= AREA.top && a.bottom <= AREA.bottom);
                assert!(a.width() > 0 && a.height() > 0);
                for b in &cells[i + 1..] {
                    assert!(
                        a.right <= b.left
                            || b.right <= a.left
                            || a.bottom <= b.top
                            || b.bottom <= a.top
                    );
                }
            }
        }
    }

    #[test]
    fn last_row_uses_full_width() {
        let cells = grid(AREA, 5, 0);
        assert_eq!(cells[3].left, AREA.left);
        assert_eq!(cells[4].right, AREA.right);
        assert_eq!(cells[3].right, cells[4].left);
    }

    #[test]
    fn tiny_area_clamps_gap_and_rejects_impossible_density() {
        let tiny = Rect {
            left: 0,
            top: 0,
            right: 2,
            bottom: 2,
        };
        assert_eq!(grid(tiny, 4, 100).len(), 4);
        assert!(grid(tiny, 5, 100).is_empty());
        assert!(grid(Rect::default(), 1, 0).is_empty());
    }

    #[test]
    fn focus_and_swap_share_directional_neighbors() {
        let cells = grid(AREA, 4, 0);
        assert_eq!(neighbor(&cells, 0, Direction::Right), Some(1));
        assert_eq!(neighbor(&cells, 0, Direction::Down), Some(2));
        assert_eq!(neighbor(&cells, 0, Direction::Left), None);
        assert_eq!(neighbor(&cells, 3, Direction::Up), Some(1));
        assert_eq!(neighbor(&cells, 9, Direction::Up), None);
    }

    #[test]
    fn reconcile_preserves_swaps_and_deduplicates() {
        let mut order = vec![3, 1, 2];
        reconcile(&mut order, &[1, 3, 4, 4]);
        assert_eq!(order, [3, 1, 4]);
        reconcile(&mut order, &[]);
        assert!(order.is_empty());
    }

    #[test]
    fn popup_uses_cursor_and_flips_at_bottom_without_leaving_monitor() {
        let below = popup_rect(AREA, (-1000, 100), (368, 260), 12).unwrap();
        assert_eq!((below.left, below.top), (-1000, 112));
        let edge = popup_rect(AREA, (-5, 1070), (368, 260), 12).unwrap();
        assert_eq!(edge.right, AREA.right);
        assert_eq!(edge.bottom, 1058);
        let oversized = popup_rect(AREA, (-5000, -5000), (5000, 5000), 12).unwrap();
        assert_eq!(oversized, AREA);
        assert!(popup_rect(Rect::default(), (0, 0), (368, 260), 12).is_none());
    }
}
