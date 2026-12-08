#![cfg_attr(not(windows), allow(dead_code))]

pub mod brand;
pub mod magic_place;
pub mod pacing;
pub mod resize_bounds;
pub mod resize_feedback;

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

/// Логические слои не зависят от геометрии, HWND и фактического Z-порядка.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerPlan<W> {
    pub foreground: Option<W>,
    pub active: Option<W>,
    pub elevated: Vec<W>,
    pub floating: Vec<W>,
    pub tiled: Vec<W>,
}

impl<W: Ord + Copy> LayerPlan<W> {
    pub fn new(elevated: &[W], floating: &[W], tiled: &[W], foreground: Option<W>) -> Self {
        fn unique<W: Ord + Copy>(items: &[W]) -> Vec<W> {
            let mut items = items.to_vec();
            items.sort();
            items.dedup();
            items
        }
        let elevated = unique(elevated);
        let mut floating = unique(floating);
        floating.retain(|id| !elevated.contains(id));
        let mut tiled = unique(tiled);
        tiled.retain(|id| !elevated.contains(id) && !floating.contains(id));
        let active = foreground.filter(|id| floating.contains(id) || tiled.contains(id));
        floating.retain(|id| Some(*id) != active);
        tiled.retain(|id| Some(*id) != active);
        Self {
            foreground,
            active,
            elevated,
            floating,
            tiled,
        }
    }

    pub fn lower_order(&self, z_order: &[W]) -> Vec<W> {
        z_order
            .iter()
            .filter(|id| self.floating.contains(id))
            .chain(z_order.iter().filter(|id| self.tiled.contains(id)))
            .copied()
            .collect()
    }

    pub fn order_matches(&self, z_order: &[W]) -> bool {
        let groups: [&[W]; 4] = [
            self.active.as_slice(),
            &self.elevated,
            &self.floating,
            &self.tiled,
        ];
        for (index, group) in groups.iter().enumerate() {
            for id in *group {
                let Some(rank) = z_order.iter().position(|other| other == id) else {
                    return false;
                };
                for lower in &groups[index + 1..] {
                    if lower.iter().any(|id| {
                        z_order
                            .iter()
                            .position(|other| other == id)
                            .is_none_or(|other| other <= rank)
                    }) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

#[derive(Debug)]
pub struct LayerPolicy<C, W> {
    attempted: Option<(C, LayerPlan<W>)>,
}

impl<C, W> Default for LayerPolicy<C, W> {
    fn default() -> Self {
        Self { attempted: None }
    }
}

impl<C: Eq, W: Eq> LayerPolicy<C, W> {
    pub fn reset(&mut self) {
        self.attempted = None;
    }

    pub fn forget(&mut self, mut removed: impl FnMut(&W) -> bool) {
        let changed = self.attempted.as_ref().is_some_and(|(_, plan)| {
            plan.foreground.as_ref().is_some_and(&mut removed)
                || plan
                    .elevated
                    .iter()
                    .chain(&plan.floating)
                    .chain(&plan.tiled)
                    .any(&mut removed)
        });
        if changed {
            self.reset();
        }
    }

    pub fn observe(&mut self, context: C, plan: LayerPlan<W>) -> bool {
        if self
            .attempted
            .as_ref()
            .is_some_and(|(old, last)| old == &context && last == &plan)
        {
            return false;
        }
        self.attempted = Some((context, plan));
        true
    }
}

/// Equal-height rows; an incomplete last row fills the available width.
pub fn grid(area: Rect, count: usize, gap: i32) -> Vec<Rect> {
    GridLayout::new(count).cells(area, gap)
}

mod seams;
use seams::{Axis, LocalLayout};

/// Slot proportions, independent of HWNDs and absolute monitor coordinates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GridLayout {
    rows: Vec<u32>,
    columns: Vec<Vec<u32>>,
    strip: Option<Box<StripLayout>>,
    local: Option<LocalLayout>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StripLayout {
    index: usize,
    side: Direction,
    weights: Vec<u32>,
    remainder: GridLayout,
}

impl StripLayout {
    fn vertical(&self) -> bool {
        matches!(self.side, Direction::Left | Direction::Right)
    }

    fn areas(&self, area: Rect) -> Option<(Rect, Rect)> {
        let length = if self.vertical() {
            area.width()
        } else {
            area.height()
        };
        let bounds = partitions(length, &self.weights);
        let seam = *bounds.get(1)?;
        let (first, second) = if self.vertical() {
            (
                Rect {
                    right: area.left + seam,
                    ..area
                },
                Rect {
                    left: area.left + seam,
                    ..area
                },
            )
        } else {
            (
                Rect {
                    bottom: area.top + seam,
                    ..area
                },
                Rect {
                    top: area.top + seam,
                    ..area
                },
            )
        };
        Some(if matches!(self.side, Direction::Left | Direction::Up) {
            (first, second)
        } else {
            (second, first)
        })
    }
}

fn partitions(length: i32, weights: &[u32]) -> Vec<i32> {
    if length <= 0 || weights.is_empty() || weights.contains(&0) {
        return Vec::new();
    }
    let total: u64 = weights.iter().map(|&w| u64::from(w)).sum();
    let mut sum = 0u64;
    std::iter::once(0)
        .chain(weights.iter().map(|&weight| {
            sum += u64::from(weight);
            (i128::from(length) * i128::from(sum) / i128::from(total)) as i32
        }))
        .collect()
}

impl GridLayout {
    pub fn new(count: usize) -> Self {
        if count == 0 {
            return Self::default();
        }
        let mut cols = 1usize;
        while cols.saturating_mul(cols) < count {
            cols += 1;
        }
        let rows = count.div_ceil(cols);
        Self {
            rows: vec![1; rows],
            columns: (0..rows)
                .map(|row| vec![1; cols.min(count - row * cols)])
                .collect(),
            strip: None,
            local: None,
        }
    }

    fn count(&self) -> usize {
        self.columns.iter().map(Vec::len).sum()
    }

    /// Give a slot a full strip while preserving the other slots' order.
    pub fn promote(
        &mut self,
        area: Rect,
        index: usize,
        side: Direction,
        after: Rect,
        gap: i32,
    ) -> bool {
        let count = self.count();
        if count < 2 || index >= count || after.width() <= 0 || after.height() <= 0 {
            return false;
        }
        let vertical = matches!(side, Direction::Left | Direction::Right);
        let length = if vertical {
            area.width()
        } else {
            area.height()
        };
        let gap = gap.max(0);
        let minimum = (64i64 + 2 * i64::from(gap)).min(i64::from(length / 2));
        if minimum <= 2 * i64::from(gap) {
            return false;
        }
        let size = i64::from(if vertical {
            after.width()
        } else {
            after.height()
        });
        let primary =
            (size + 2 * i64::from(gap)).clamp(minimum, i64::from(length) - minimum) as u32;
        let rest = length as u32 - primary;
        let remainder = if vertical {
            Self {
                rows: vec![1; count - 1],
                columns: vec![vec![1]; count - 1],
                strip: None,
                local: None,
            }
        } else {
            Self {
                rows: vec![1],
                columns: vec![vec![1; count - 1]],
                strip: None,
                local: None,
            }
        };
        let mut next = self.clone();
        next.local = None;
        next.strip = Some(Box::new(StripLayout {
            index,
            side,
            remainder,
            weights: if matches!(side, Direction::Left | Direction::Up) {
                vec![primary, rest]
            } else {
                vec![rest, primary]
            },
        }));
        if next.cells(area, gap).len() != count {
            return false;
        }
        *self = next;
        true
    }

    /// Translation and small resizes leave the topology unchanged.
    pub fn promotion_direction(
        &self,
        area: Rect,
        index: usize,
        before: Rect,
        after: Rect,
        gap: i32,
    ) -> Option<Direction> {
        if before.width() <= 0 || before.height() <= 0 || after.width() <= 0 || after.height() <= 0
        {
            return None;
        }
        let cells = self.cells(area, gap);
        cells.get(index)?;
        let local_horizontal = seams::pair(&cells, index, before, after, gap, Axis::Y).is_some();
        let local_vertical = seams::pair(&cells, index, before, after, gap, Axis::X).is_some();
        let mut best: Option<(i64, Direction)> = None;
        let mut consider = |excess: i64, size: i64, side| {
            if excess > 0 && size > 0 {
                let score = excess * 1_000_000 / size;
                if best.is_none_or(|(old, _)| score > old) {
                    best = Some((score, side));
                }
            }
        };
        for (other, cell) in cells.iter().enumerate() {
            if other == index {
                continue;
            }
            let (cx, cy) = cell.center();
            if !local_horizontal
                && i64::from(after.height()) > i64::from(before.height()) + 1
                && i64::from(before.width()) < i64::from(area.width()) - 2 * i64::from(gap.max(0))
                && cell.left < before.right
                && cell.right > before.left
            {
                let side = if before.center().0 <= area.center().0 {
                    Direction::Left
                } else {
                    Direction::Right
                };
                if cell.top >= before.bottom && after.bottom > before.bottom {
                    consider(
                        2 * i64::from(after.bottom) - cy,
                        2 * i64::from(cell.height()),
                        side,
                    );
                }
                if cell.bottom <= before.top && after.top < before.top {
                    consider(
                        cy - 2 * i64::from(after.top),
                        2 * i64::from(cell.height()),
                        side,
                    );
                }
            }
            if !local_vertical
                && i64::from(after.width()) > i64::from(before.width()) + 1
                && i64::from(before.height()) < i64::from(area.height()) - 2 * i64::from(gap.max(0))
                && cell.top < before.bottom
                && cell.bottom > before.top
            {
                let side = if before.center().1 <= area.center().1 {
                    Direction::Up
                } else {
                    Direction::Down
                };
                if cell.left >= before.right && after.right > before.right {
                    consider(
                        2 * i64::from(after.right) - cx,
                        2 * i64::from(cell.width()),
                        side,
                    );
                }
                if cell.right <= before.left && after.left < before.left {
                    consider(
                        cx - 2 * i64::from(after.left),
                        2 * i64::from(cell.width()),
                        side,
                    );
                }
            }
        }
        best.map(|(_, side)| side)
    }

    fn gap(&self, area: Rect, requested: i32) -> Option<i32> {
        if area.width() <= 0 || area.height() <= 0 || self.rows.is_empty() {
            return None;
        }
        let minimum = partitions(area.height(), &self.rows)
            .windows(2)
            .map(|p| p[1] - p[0])
            .chain(self.columns.iter().flat_map(|row| {
                partitions(area.width(), row)
                    .windows(2)
                    .map(|p| p[1] - p[0])
                    .collect::<Vec<_>>()
            }))
            .min()?;
        (minimum > 0).then(|| requested.max(0).min((minimum - 1) / 2))
    }

    pub fn cells(&self, area: Rect, gap: i32) -> Vec<Rect> {
        if let Some(local) = &self.local {
            return local.cells(area, gap);
        }
        if let Some(strip) = &self.strip {
            let Some((primary, remaining)) = strip.areas(area) else {
                return Vec::new();
            };
            let mut cells = strip.remainder.cells(remaining, gap);
            let Some(&primary) = grid(primary, 1, gap).first() else {
                return Vec::new();
            };
            if cells.len() + 1 != self.count() || strip.index > cells.len() {
                return Vec::new();
            }
            cells.insert(strip.index, primary);
            return cells;
        }
        let Some(gap) = self.gap(area, gap) else {
            return Vec::new();
        };
        let y = partitions(area.height(), &self.rows);
        self.columns
            .iter()
            .enumerate()
            .flat_map(|(row, weights)| {
                partitions(area.width(), weights)
                    .windows(2)
                    .map(|x| Rect {
                        left: area.left + x[0] + gap,
                        right: area.left + x[1] - gap,
                        top: area.top + y[row] + gap,
                        bottom: area.top + y[row + 1] - gap,
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Adopt internal seams only; translation and external edges change nothing.
    pub fn resize(
        &mut self,
        area: Rect,
        index: usize,
        before: Rect,
        after: Rect,
        gap: i32,
    ) -> bool {
        if before.width() <= 0 || before.height() <= 0 || after.width() <= 0 || after.height() <= 0
        {
            return false;
        }
        if let Some(strip) = &mut self.strip {
            let Some((_, remaining)) = strip.areas(area) else {
                return false;
            };
            if index != strip.index {
                let local = if index > strip.index {
                    index - 1
                } else {
                    index
                };
                let cells = strip.remainder.cells(remaining, gap);
                let Some(cell) = cells.get(local) else {
                    return false;
                };
                let (touches, length, delta, opposite, changed) = match strip.side {
                    Direction::Left => (
                        cell.left == remaining.left + gap,
                        area.width(),
                        i64::from(after.left) - i64::from(before.left),
                        i64::from(after.right) - i64::from(before.right),
                        (i64::from(after.width()) - i64::from(before.width())).abs() > 1,
                    ),
                    Direction::Right => (
                        cell.right == remaining.right - gap,
                        area.width(),
                        i64::from(after.right) - i64::from(before.right),
                        i64::from(after.left) - i64::from(before.left),
                        (i64::from(after.width()) - i64::from(before.width())).abs() > 1,
                    ),
                    Direction::Up => (
                        cell.top == remaining.top + gap,
                        area.height(),
                        i64::from(after.top) - i64::from(before.top),
                        i64::from(after.bottom) - i64::from(before.bottom),
                        (i64::from(after.height()) - i64::from(before.height())).abs() > 1,
                    ),
                    Direction::Down => (
                        cell.bottom == remaining.bottom - gap,
                        area.height(),
                        i64::from(after.bottom) - i64::from(before.bottom),
                        i64::from(after.top) - i64::from(before.top),
                        (i64::from(after.height()) - i64::from(before.height())).abs() > 1,
                    ),
                };
                if touches && changed && delta.abs() > opposite.abs() {
                    return move_seam(&mut strip.weights, length, 1, delta, gap);
                }
                return strip.remainder.resize(remaining, local, before, after, gap);
            }
            let (length, delta) = match strip.side {
                Direction::Left
                    if (i64::from(after.width()) - i64::from(before.width())).abs() > 1 =>
                {
                    (
                        area.width(),
                        i64::from(after.right) - i64::from(before.right),
                    )
                }
                Direction::Right
                    if (i64::from(after.width()) - i64::from(before.width())).abs() > 1 =>
                {
                    (area.width(), i64::from(after.left) - i64::from(before.left))
                }
                Direction::Up
                    if (i64::from(after.height()) - i64::from(before.height())).abs() > 1 =>
                {
                    (
                        area.height(),
                        i64::from(after.bottom) - i64::from(before.bottom),
                    )
                }
                Direction::Down
                    if (i64::from(after.height()) - i64::from(before.height())).abs() > 1 =>
                {
                    (area.height(), i64::from(after.top) - i64::from(before.top))
                }
                _ => return false,
            };
            return move_seam(&mut strip.weights, length, 1, delta, gap);
        }
        let mut local = self
            .local
            .clone()
            .unwrap_or_else(|| LocalLayout::new(area, self.cells(area, 0)));
        if !local.resize(area, index, before, after, gap) {
            return false;
        }
        self.local = Some(local);
        true
    }
}

fn move_seam(weights: &mut Vec<u32>, length: i32, seam: usize, delta: i64, gap: i32) -> bool {
    if seam == 0 || seam >= weights.len() || delta == 0 {
        return false;
    }
    let mut bounds = partitions(length, weights);
    if bounds.is_empty() {
        return false;
    }
    let pair = bounds[seam + 1] - bounds[seam - 1];
    let minimum = (64i64 + 2 * i64::from(gap)).min(i64::from(pair / 2));
    if minimum <= 2 * i64::from(gap) {
        return false;
    }
    let position = (i64::from(bounds[seam]) + delta).clamp(
        i64::from(bounds[seam - 1]) + minimum,
        i64::from(bounds[seam + 1]) - minimum,
    ) as i32;
    if position == bounds[seam] {
        return false;
    }
    bounds[seam] = position;
    *weights = bounds.windows(2).map(|p| (p[1] - p[0]) as u32).collect();
    true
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

/// Center the floating window within the work area without enlarging it.
pub fn floating_rect(work: Rect, current: Rect) -> Option<Rect> {
    if current.width() <= 0 || current.height() <= 0 {
        return None;
    }
    let width = (i64::from(work.width()) * 7 / 10).max(1) as i32;
    let height = (i64::from(work.height()) * 7 / 10).max(1) as i32;
    centered_rect(
        work,
        (current.width().min(width), current.height().min(height)),
    )
}

#[derive(Default)]
pub struct StartupGate {
    since: Option<u64>,
    previous: Option<u64>,
}

/// Полный контекст resize проверяется по событию и не реже раза в 250 мс.
#[derive(Default)]
pub struct ResizeValidation {
    last_full_ms: u64,
    invalidated: bool,
}

impl ResizeValidation {
    pub fn invalidate(&mut self) {
        self.invalidated = true;
    }
    pub fn needs_full(&self, now_ms: u64) -> bool {
        self.invalidated || now_ms < self.last_full_ms || now_ms - self.last_full_ms >= 250
    }
    pub fn validated(&mut self, now_ms: u64) {
        self.last_full_ms = now_ms;
        self.invalidated = false;
    }
}

impl StartupGate {
    /// Require one second of successful checks; gaps do not count as success.
    pub fn observe(&mut self, now_ms: u64, successful: bool) -> bool {
        let interrupted = self
            .previous
            .is_some_and(|last| now_ms < last || now_ms - last > 500);
        self.previous = Some(now_ms);
        if !successful || interrupted {
            self.since = None;
        }
        if !successful {
            return false;
        }
        let since = *self.since.get_or_insert(now_ms);
        now_ms.saturating_sub(since) >= 1000
    }
}

pub fn bounds_match(expected: Rect, actual: Rect) -> bool {
    [
        (expected.left, actual.left),
        (expected.top, actual.top),
        (expected.right, actual.right),
        (expected.bottom, actual.bottom),
    ]
    .iter()
    .all(|&(a, b)| (i64::from(a) - i64::from(b)).abs() <= 2)
}

/// Fit a window at a requested position without leaving the work area.
pub fn rect_at(work: Rect, position: (i32, i32), size: (i32, i32)) -> Option<Rect> {
    if work.width() <= 0 || work.height() <= 0 || size.0 <= 0 || size.1 <= 0 {
        return None;
    }
    let width = size.0.min(work.width());
    let height = size.1.min(work.height());
    let left = position.0.clamp(work.left, work.right - width);
    let top = position.1.clamp(work.top, work.bottom - height);
    Some(Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
}

/// Center the fitted menu on the cursor, then clamp to the work area.
pub fn popup_rect(work: Rect, cursor: (i32, i32), size: (i32, i32)) -> Option<Rect> {
    let fitted = rect_at(work, cursor, size)?;
    rect_at(
        work,
        (
            cursor.0.saturating_sub(fitted.width() / 2),
            cursor.1.saturating_sub(fitted.height() / 2),
        ),
        size,
    )
}

pub fn centered_rect(work: Rect, size: (i32, i32)) -> Option<Rect> {
    let fitted = rect_at(work, (work.left, work.top), size)?;
    rect_at(
        work,
        (
            work.left + (work.width() - fitted.width()) / 2,
            work.top + (work.height() - fitted.height()) / 2,
        ),
        size,
    )
}

pub fn drag_position(origin: (i32, i32), pressed: (i32, i32), cursor: (i32, i32)) -> (i32, i32) {
    let axis = |origin: i32, pressed: i32, cursor: i32| {
        (i64::from(origin) + i64::from(cursor) - i64::from(pressed))
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    };
    (
        axis(origin.0, pressed.0, cursor.0),
        axis(origin.1, pressed.1, cursor.1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_full_validation_is_periodic_event_driven_and_not_cleared_on_failure() {
        let mut policy = ResizeValidation::default();
        for now in [0, 33, 66, 99, 132, 165, 198, 231] {
            assert!(!policy.needs_full(now));
        }
        assert!(policy.needs_full(250));
        assert!(policy.needs_full(300)); // Неуспешная попытка ничего не подтверждает.
        policy.validated(300);
        assert!(!policy.needs_full(301));
        policy.invalidate();
        assert!(policy.needs_full(301));
        policy.validated(301);
        assert!(!policy.needs_full(550));
        assert!(policy.needs_full(551));
        assert!(policy.needs_full(100)); // Обратный ход времени — консервативная проверка.
    }

    #[test]
    fn resize_validation_reduces_full_scans_for_ten_seconds_of_stable_context() {
        let mut policy = ResizeValidation::default();
        let mut full_scans = 0;
        for now in (33..=9900).step_by(33) {
            if policy.needs_full(now) {
                full_scans += 1;
                policy.validated(now);
            }
        }
        assert_eq!(full_scans, 37); // Раньше каждый из 300 шагов требовал snapshot.
    }

    #[test]
    fn layers_return_previous_active_to_its_group_on_each_focus_change() {
        let a = LayerPlan::new(&[90], &[30], &[10, 20], Some(10));
        assert_eq!(a.active, Some(10));
        assert_eq!(a.lower_order(&[10, 20, 90, 30]), vec![30, 20]);
        let b = LayerPlan::new(&[90], &[30], &[10, 20], Some(20));
        assert_eq!(b.active, Some(20));
        assert_eq!(b.lower_order(&[20, 10, 90, 30]), vec![30, 10]);
        assert!(b.order_matches(&[20, 90, 30, 10]));
        assert!(!b.order_matches(&[20, 10, 90, 30]));
    }

    #[test]
    fn active_floating_is_an_exception_but_returns_to_middle_on_focus_loss() {
        let floating = LayerPlan::new(&[90], &[30], &[10], Some(30));
        assert!(floating.floating.is_empty());
        assert!(floating.order_matches(&[30, 90, 10]));
        let elevated = LayerPlan::new(&[90], &[30], &[10], Some(90));
        assert_eq!(elevated.active, None);
        assert!(elevated.order_matches(&[90, 30, 10]));
        assert!(!elevated.order_matches(&[30, 90, 10]));
    }

    #[test]
    fn layers_work_without_elevated_windows_and_preserve_order_inside_groups() {
        let plan = LayerPlan::new(&[], &[30, 40], &[10, 20], None);
        assert_eq!(plan.lower_order(&[20, 40, 10, 30]), vec![40, 30, 20, 10]);
        assert!(plan.order_matches(&[40, 30, 20, 10]));
        assert!(LayerPlan::<u32>::new(&[], &[], &[], None).order_matches(&[]));
    }

    #[test]
    fn layer_attempts_change_for_focus_desktop_pause_and_membership_not_feedback() {
        let plan = LayerPlan::new(&[90], &[30], &[10, 20], Some(10));
        let mut policy = LayerPolicy::default();
        assert!(policy.observe(1, plan.clone()));
        assert!(!policy.observe(1, plan.clone()));
        assert!(policy.observe(2, plan.clone()));
        policy.reset();
        assert!(policy.observe(2, plan.clone()));
        assert!(policy.observe(2, LayerPlan::new(&[90], &[30], &[10, 20], Some(20))));
        assert!(policy.observe(2, LayerPlan::new(&[90], &[30], &[10, 20, 50], Some(20))));
        assert!(!policy.observe(2, LayerPlan::new(&[90], &[30], &[10, 20, 50], Some(20))));
        let plan = LayerPlan::new(&[90], &[30], &[10, 20, 50], Some(20));
        policy.forget(|id| *id == 999);
        assert!(!policy.observe(2, plan.clone()));
        policy.forget(|id| *id == 20);
        assert!(policy.observe(2, plan));
    }

    #[test]
    fn elevated_ids_are_never_operation_targets_even_with_overlapping_inputs() {
        let plan = LayerPlan::new(&[90], &[90, 30, 30], &[90, 30, 10, 10], Some(90));
        assert_eq!(plan.active, None);
        assert_eq!(plan.lower_order(&[10, 90, 30]), vec![30, 10]);
        assert!(!plan.order_matches(&[90, 30]));
    }

    #[test]
    fn layer_signature_is_canonical_and_includes_pid_and_unmanaged_foreground() {
        let mut policy = LayerPolicy::default();
        assert!(policy.observe(
            1,
            LayerPlan::new(&[(90, 1), (91, 1)], &[], &[(10, 1)], None)
        ));
        assert!(!policy.observe(
            1,
            LayerPlan::new(&[(91, 1), (90, 1)], &[], &[(10, 1)], None)
        ));
        assert!(policy.observe(
            1,
            LayerPlan::new(&[(90, 1), (91, 1)], &[], &[(10, 2)], None)
        ));
        assert!(policy.observe(
            1,
            LayerPlan::new(&[(90, 1), (91, 1)], &[], &[(10, 2)], Some((50, 1)))
        ));
    }

    #[test]
    fn startup_waits_for_a_full_second_and_resets_on_failure_or_missing_checks() {
        let mut gate = StartupGate::default();
        for now in [0, 250, 500, 750, 999] {
            assert!(!gate.observe(now, true));
        }
        assert!(gate.observe(1000, true));
        assert!(!gate.observe(1100, false));
        for now in [1200, 1450, 1700, 1950, 2199] {
            assert!(!gate.observe(now, true));
        }
        assert!(gate.observe(2200, true));
        assert!(
            !gate.observe(3200, true),
            "long gaps do not prove continuous success"
        );
        assert!(
            !gate.observe(100, true),
            "a backwards clock cannot confirm readiness"
        );
    }

    #[test]
    fn startup_bounds_require_all_four_edges_within_two_pixels() {
        let expected = Rect {
            left: -1000,
            top: -200,
            right: -400,
            bottom: 600,
        };
        assert!(bounds_match(expected, expected));
        for delta in [-3i32, -2, 2, 3] {
            for edge in 0..4 {
                let mut actual = expected;
                match edge {
                    0 => actual.left += delta,
                    1 => actual.top += delta,
                    2 => actual.right += delta,
                    _ => actual.bottom += delta,
                }
                assert_eq!(bounds_match(expected, actual), delta.abs() <= 2);
            }
        }
    }

    #[test]
    fn screenshot_resize_keeps_lower_window_bottom_left_and_browser_full_height_right() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let mut layout = GridLayout::new(3);
        let before = layout.cells(area, 6);
        let after = Rect {
            bottom: 700,
            ..before[1]
        };
        let side = layout
            .promotion_direction(area, 1, before[1], after, 6)
            .unwrap();
        assert_eq!(side, Direction::Right);
        assert!(layout.promote(area, 1, side, after, 6));
        let cells = layout.cells(area, 6);
        assert_eq!(cells[0], before[0]);
        assert_eq!(
            cells[1],
            Rect {
                top: 6,
                bottom: 794,
                ..before[1]
            }
        );
        assert_eq!(
            cells[2],
            Rect {
                right: 594,
                ..before[2]
            }
        );
        assert_eq!(neighbor(&cells, 2, Direction::Up), Some(0));
        assert_eq!(neighbor(&cells, 2, Direction::Right), Some(1));
    }

    #[test]
    fn promotion_supports_mirrored_edges_and_has_a_strict_half_neighbor_threshold() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let mut layout = GridLayout::new(4);
        let lower = layout.cells(area, 6)[2];
        layout.resize(
            area,
            2,
            lower,
            Rect {
                right: lower.right + 150,
                ..lower
            },
            6,
        );
        let cells = layout.cells(area, 6);
        for (index, after, expected) in [
            (
                0,
                Rect {
                    bottom: 700,
                    ..cells[0]
                },
                Some(Direction::Left),
            ),
            (
                1,
                Rect {
                    bottom: 700,
                    ..cells[1]
                },
                Some(Direction::Right),
            ),
            (
                2,
                Rect {
                    top: 100,
                    ..cells[2]
                },
                Some(Direction::Left),
            ),
            (
                3,
                Rect {
                    top: 100,
                    ..cells[3]
                },
                Some(Direction::Right),
            ),
            (
                0,
                Rect {
                    right: 1000,
                    ..cells[0]
                },
                None,
            ),
            (
                1,
                Rect {
                    left: 100,
                    ..cells[1]
                },
                None,
            ),
            (
                2,
                Rect {
                    right: 1000,
                    ..cells[2]
                },
                None,
            ),
            (
                3,
                Rect {
                    left: 100,
                    ..cells[3]
                },
                None,
            ),
        ] {
            assert_eq!(
                layout.promotion_direction(area, index, cells[index], after, 6),
                expected
            );
        }
        assert_eq!(
            layout.promotion_direction(
                area,
                0,
                cells[0],
                Rect {
                    bottom: 600,
                    ..cells[0]
                },
                6
            ),
            None
        );
        assert_eq!(
            layout.promotion_direction(
                area,
                0,
                cells[0],
                Rect {
                    bottom: 601,
                    ..cells[0]
                },
                6
            ),
            Some(Direction::Left)
        );
        let moved = Rect {
            left: 506,
            right: 1094,
            top: 506,
            bottom: 894,
        };
        assert_eq!(
            layout.promotion_direction(area, 0, cells[0], moved, 6),
            None
        );
        assert_eq!(
            layout.promotion_direction(
                area,
                0,
                cells[0],
                Rect {
                    left: -500,
                    ..cells[0]
                },
                6
            ),
            None
        );
        assert_eq!(
            layout.promotion_direction(area, 99, cells[0], moved, 6),
            None
        );
    }

    #[test]
    fn remainder_moves_strip_boundary_from_every_side() {
        let area = Rect {
            left: -1200,
            top: -900,
            right: 0,
            bottom: 0,
        };
        for side in [
            Direction::Left,
            Direction::Right,
            Direction::Up,
            Direction::Down,
        ] {
            let mut initial = GridLayout::new(3);
            let original = initial.cells(area, 6);
            assert!(initial.promote(area, 0, side, original[0], 6));
            let cells = initial.cells(area, 6);
            for index in [1, 2] {
                for delta in [-40, 40] {
                    let mut after = cells[index];
                    match side {
                        Direction::Left => after.left += delta,
                        Direction::Right => after.right += delta,
                        Direction::Up => after.top += delta,
                        Direction::Down => after.bottom += delta,
                    }
                    assert_eq!(
                        initial.promotion_direction(area, index, cells[index], after, 6),
                        None
                    );
                    let mut resized = initial.clone();
                    assert!(resized.resize(area, index, cells[index], after, 6));
                    let result = resized.cells(area, 6);
                    assert_ne!(result[0], cells[0], "{side:?}, slot {index}");
                    match side {
                        Direction::Left => assert_eq!(result[0].right, cells[0].right + delta),
                        Direction::Right => assert_eq!(result[0].left, cells[0].left + delta),
                        Direction::Up => assert_eq!(result[0].bottom, cells[0].bottom + delta),
                        Direction::Down => assert_eq!(result[0].top, cells[0].top + delta),
                    }
                }
                let mut moved = cells[index];
                moved.left += 20;
                moved.right += 20;
                assert!(!initial.clone().resize(area, index, cells[index], moved, 6));
            }
        }
    }

    #[test]
    fn promoted_layout_supports_subsequent_primary_and_remainder_resizes() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let mut layout = GridLayout::new(3);
        let before = layout.cells(area, 6)[1];
        assert!(layout.promote(area, 1, Direction::Right, before, 6));
        let cells = layout.cells(area, 6);
        let wider = Rect {
            left: cells[1].left - 100,
            ..cells[1]
        };
        assert!(layout.resize(area, 1, cells[1], wider, 6));
        let cells = layout.cells(area, 6);
        assert_eq!(cells[1], wider);
        assert_eq!(cells[0].right, wider.left - 12);
        assert_eq!(cells[2].right, cells[0].right);
        let taller = Rect {
            bottom: cells[0].bottom + 50,
            ..cells[0]
        };
        assert_eq!(
            layout.promotion_direction(
                area,
                0,
                cells[0],
                Rect {
                    bottom: 700,
                    ..cells[0]
                },
                6
            ),
            None
        );
        assert!(layout.resize(area, 0, cells[0], taller, 6));
        let next = layout.cells(area, 6);
        assert_eq!(next[0], taller);
        assert_eq!(next[2].top, cells[2].top + 50);
        assert_eq!(next[1], wider);
        assert!(!layout.resize(area, 99, taller, taller, 6));
    }

    #[test]
    fn corner_promotion_chooses_the_larger_relative_intrusion() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let mut layout = GridLayout::new(5);
        layout.local = Some(LocalLayout::new(
            area,
            vec![
                Rect {
                    left: 0,
                    top: 0,
                    right: 600,
                    bottom: 400,
                },
                Rect {
                    left: 600,
                    top: 0,
                    right: 1200,
                    bottom: 300,
                },
                Rect {
                    left: 0,
                    top: 400,
                    right: 500,
                    bottom: 800,
                },
                Rect {
                    left: 500,
                    top: 400,
                    right: 600,
                    bottom: 800,
                },
                Rect {
                    left: 600,
                    top: 300,
                    right: 1200,
                    bottom: 800,
                },
            ],
        ));
        let before = layout.cells(area, 6)[0];
        assert_eq!(
            layout.promotion_direction(
                area,
                0,
                before,
                Rect {
                    right: 1000,
                    bottom: 700,
                    ..before
                },
                6
            ),
            Some(Direction::Left)
        );
        assert_eq!(
            layout.promotion_direction(
                area,
                0,
                before,
                Rect {
                    right: 1150,
                    bottom: 650,
                    ..before
                },
                6
            ),
            Some(Direction::Up)
        );
    }

    #[test]
    fn promoted_grids_preserve_slot_count_bounds_and_non_overlap() {
        let area = Rect {
            left: -1600,
            top: -200,
            right: 0,
            bottom: 1000,
        };
        for count in 2..20 {
            for index in 0..count {
                for side in [
                    Direction::Left,
                    Direction::Right,
                    Direction::Up,
                    Direction::Down,
                ] {
                    let mut layout = GridLayout::new(count);
                    let before = layout.cells(area, 6)[index];
                    assert!(layout.promote(area, index, side, before, 6));
                    for delta in [-100_000, -100, 100, 100_000] {
                        let before = layout.cells(area, 6)[index];
                        let after = match side {
                            Direction::Left => Rect {
                                right: before.right + delta,
                                ..before
                            },
                            Direction::Right => Rect {
                                left: before.left - delta,
                                ..before
                            },
                            Direction::Up => Rect {
                                bottom: before.bottom + delta,
                                ..before
                            },
                            Direction::Down => Rect {
                                top: before.top - delta,
                                ..before
                            },
                        };
                        layout.resize(area, index, before, after, 6);
                        let cells = layout.cells(area, 6);
                        assert_eq!(cells.len(), count);
                        for (i, cell) in cells.iter().enumerate() {
                            assert!(cell.width() > 0 && cell.height() > 0);
                            assert!(cell.left >= area.left && cell.right <= area.right);
                            assert!(cell.top >= area.top && cell.bottom <= area.bottom);
                            for other in &cells[i + 1..] {
                                assert!(
                                    cell.right <= other.left
                                        || other.right <= cell.left
                                        || cell.bottom <= other.top
                                        || other.bottom <= cell.top
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn floating_geometry_centers_caps_and_never_enlarges() {
        let work = Rect {
            left: -1600,
            top: 40,
            right: 0,
            bottom: 1040,
        };
        let large = Rect {
            left: 0,
            top: 0,
            right: 2000,
            bottom: 1200,
        };
        let rect = floating_rect(work, large).unwrap();
        assert_eq!((rect.width(), rect.height()), (1120, 700));
        assert_eq!(rect.center(), work.center());
        let small = Rect {
            right: 320,
            bottom: 200,
            ..Rect::default()
        };
        let rect = floating_rect(work, small).unwrap();
        assert_eq!((rect.width(), rect.height()), (320, 200));
        assert_eq!(rect.center(), work.center());
        assert_eq!(floating_rect(Rect::default(), small), None);
        assert_eq!(floating_rect(work, Rect::default()), None);
    }

    const AREA: Rect = Rect {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };

    fn transposed(rect: Rect) -> Rect {
        Rect {
            left: rect.top,
            top: rect.left,
            right: rect.bottom,
            bottom: rect.right,
        }
    }

    fn transposed_layout(layout: &GridLayout, area: Rect) -> GridLayout {
        let mut result = GridLayout::new(layout.count());
        result.local = Some(LocalLayout::new(
            transposed(area),
            layout.cells(area, 0).into_iter().map(transposed).collect(),
        ));
        result
    }

    #[test]
    #[ignore = "opt-in pure geometry timing; no HWND, OS queries, or user windows"]
    fn benchmark_resize_geometry_topologies() {
        use std::hint::black_box;
        use std::time::Instant;
        const ITERATIONS: usize = 4000;
        const SERIES: usize = 5;
        for (name, counts) in [
            ("2+2", vec![2, 2]),
            ("3+1", vec![3, 1]),
            ("2+1", vec![2, 1]),
        ] {
            let count: usize = counts.iter().sum();
            let mut rows = GridLayout {
                rows: vec![1; counts.len()],
                columns: counts.iter().map(|&n| vec![1; n]).collect(),
                strip: None,
                local: None,
            };
            rows.local = Some(LocalLayout::new(AREA, rows.cells(AREA, 0)));
            let normal_before = rows.cells(AREA, 6)[0];
            for rotate in [false, true] {
                let area = if rotate { transposed(AREA) } else { AREA };
                let initial = if rotate {
                    transposed_layout(&rows, AREA)
                } else {
                    rows.clone()
                };
                let before = initial.cells(area, 6)[0];
                for promote in [false, true] {
                    if promote && name != "2+1" {
                        continue;
                    }
                    let mut samples = Vec::new();
                    let mut changed = 0usize;
                    let mut promoted = 0usize;
                    for _ in 0..SERIES {
                        let mut previous = initial.cells(area, 6);
                        let mut promotion = None;
                        let started = Instant::now();
                        for step in 0..ITERATIONS {
                            let delta = (step % 97) as i32 - 48;
                            let mut after = Rect {
                                bottom: normal_before.bottom
                                    + if promote {
                                        AREA.height() / 4 + 80 + delta / 2
                                    } else {
                                        delta
                                    },
                                ..normal_before
                            };
                            if promote {
                                after.right += delta;
                            }
                            if rotate {
                                after = transposed(after);
                            }
                            let mut layout = black_box(&initial).clone();
                            if promotion.is_none() {
                                promotion = initial.promotion_direction(area, 0, before, after, 6);
                            }
                            let promoted_now = promotion
                                .is_some_and(|side| layout.promote(area, 0, side, after, 6));
                            if !promoted_now {
                                layout.resize(area, 0, before, after, 6);
                            }
                            let cells = layout.cells(area, 6);
                            changed += cells
                                .iter()
                                .enumerate()
                                .filter(|(index, cell)| {
                                    *index != 0 && previous.get(*index) != Some(*cell)
                                })
                                .count();
                            promoted += usize::from(promoted_now);
                            black_box(&cells);
                            previous = cells;
                        }
                        samples.push(started.elapsed().as_nanos() as f64 / ITERATIONS as f64);
                        assert_eq!(previous.len(), count);
                    }
                    samples.sort_by(f64::total_cmp);
                    println!(
                        "geometry-bench topology={name} orientation={} mode={} representation=local windows={count} median_ns={:.1} changed_neighbors_per_step={:.3} promotion_steps={} iterations={ITERATIONS} series={SERIES}",
                        if rotate { "columns" } else { "rows" },
                        if promote { "promotion" } else { "seam" },
                        samples[SERIES / 2], changed as f64 / (ITERATIONS * SERIES) as f64, promoted
                    );
                }
            }
        }
    }

    #[test]
    fn vertical_boundary_is_local_from_both_sides_past_old_promotion_threshold() {
        for index in 0..4 {
            let mut layout = GridLayout::new(4);
            let before = layout.cells(AREA, 8);
            let after = if index % 2 == 0 {
                Rect {
                    right: before[index].right + 600,
                    ..before[index]
                }
            } else {
                Rect {
                    left: before[index].left - 600,
                    ..before[index]
                }
            };
            assert_eq!(
                layout.promotion_direction(AREA, index, before[index], after, 8),
                None
            );
            assert!(layout.resize(AREA, index, before[index], after, 8));
            let next = layout.cells(AREA, 8);
            assert_eq!(next[index], after);
            for other in 0..4 {
                if other / 2 != index / 2 {
                    assert_eq!(next[other], before[other]);
                }
            }
            assert_eq!(
                next[(index / 2) * 2 + 1].left - next[(index / 2) * 2].right,
                16
            );
        }
    }

    #[test]
    fn approximate_pair_alignment_is_symmetric_and_can_change_orientation() {
        let original = GridLayout::new(4);
        for rotate in [false, true] {
            let mut layout = if rotate {
                transposed_layout(&original, AREA)
            } else {
                original.clone()
            };
            let area = if rotate { transposed(AREA) } else { AREA };
            let before = layout.cells(area, 8)[2];
            let after = if rotate {
                Rect {
                    bottom: before.bottom + 30,
                    ..before
                }
            } else {
                Rect {
                    right: before.right + 30,
                    ..before
                }
            };
            assert!(layout.resize(area, 2, before, after, 8));
            let before = layout.cells(area, 8);
            let after = if rotate {
                Rect {
                    right: before[0].right + 200,
                    ..before[0]
                }
            } else {
                Rect {
                    bottom: before[0].bottom + 200,
                    ..before[0]
                }
            };
            assert_eq!(
                layout.promotion_direction(area, 0, before[0], after, 8),
                None
            );
            assert!(layout.resize(area, 0, before[0], after, 8));
            let next = layout.cells(area, 8);
            let normalized: Vec<_> = next
                .into_iter()
                .map(|r| if rotate { transposed(r) } else { r })
                .collect();
            let before: Vec<_> = before
                .into_iter()
                .map(|r| if rotate { transposed(r) } else { r })
                .collect();
            assert_eq!(normalized[0].bottom, before[0].bottom + 200);
            assert_eq!(normalized[0].right, before[0].right + 15);
            assert_eq!(normalized[2].top, normalized[0].bottom + 16);
            assert_eq!(normalized[1].bottom, before[1].bottom);
            assert_eq!(normalized[3].top, before[3].top);
        }
    }

    #[test]
    fn sequential_resizes_have_identical_geometry_when_axes_are_transposed() {
        for count in 2..20 {
            let mut normal = GridLayout::new(count);
            let mut rotated = transposed_layout(&normal, AREA);
            for step in 0..100 {
                let index = (step * 7 + step / 5) % count;
                let before = normal.cells(AREA, 8)[index];
                let delta = if step % 7 == 0 { 900 } else { 23 };
                let after = match step % 4 {
                    0 => Rect {
                        bottom: before.bottom + delta,
                        ..before
                    },
                    1 => Rect {
                        right: before.right + delta,
                        ..before
                    },
                    2 => Rect {
                        top: before.top - delta,
                        ..before
                    },
                    _ => Rect {
                        left: before.left - delta,
                        ..before
                    },
                };
                assert_eq!(
                    normal.resize(AREA, index, before, after, 8),
                    rotated.resize(
                        transposed(AREA),
                        index,
                        transposed(before),
                        transposed(after),
                        8
                    ),
                    "count={count} step={step}",
                );
                assert_eq!(
                    normal
                        .cells(AREA, 8)
                        .into_iter()
                        .map(transposed)
                        .collect::<Vec<_>>(),
                    rotated.cells(transposed(AREA), 8),
                    "count={count} step={step}"
                );
            }
        }
    }

    #[test]
    fn promotion_for_unmatched_neighbors_remains_symmetric_with_the_same_threshold() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let normal = GridLayout::new(3);
        let rotated = transposed_layout(&normal, area);
        let before = normal.cells(area, 6)[1];
        for (bottom, expected) in [(600, None), (601, Some(Direction::Right))] {
            let after = Rect { bottom, ..before };
            assert_eq!(
                normal.promotion_direction(area, 1, before, after, 6),
                expected
            );
            assert_eq!(
                rotated.promotion_direction(
                    transposed(area),
                    1,
                    transposed(before),
                    transposed(after),
                    6
                ),
                expected.map(|_| Direction::Down)
            );
        }
    }

    #[test]
    fn column_horizontal_seam_moves_from_either_window_without_touching_other_column() {
        for index in 0..4 {
            let mut layout = GridLayout::new(4);
            let before = layout.cells(AREA, 8);
            let after = if index < 2 {
                Rect {
                    bottom: before[index].bottom + 350,
                    ..before[index]
                }
            } else {
                Rect {
                    top: before[index].top - 350,
                    ..before[index]
                }
            };
            assert_eq!(
                layout.promotion_direction(AREA, index, before[index], after, 8),
                None
            );
            assert!(layout.resize(AREA, index, before[index], after, 8));
            let next = layout.cells(AREA, 8);
            assert_eq!(next[index], after);
            for other in 0..4 {
                if other % 2 != index % 2 {
                    assert_eq!(next[other], before[other]);
                }
            }
            assert_eq!(next[index % 2 + 2].top - next[index % 2].bottom, 16);
        }
    }

    #[test]
    fn approximately_aligned_columns_snap_edges_without_overlap_and_remain_linked() {
        let mut layout = GridLayout::new(4);
        let lower = layout.cells(AREA, 8)[2];
        assert!(layout.resize(
            AREA,
            2,
            lower,
            Rect {
                right: lower.right + 30,
                ..lower
            },
            8
        ));
        let before = layout.cells(AREA, 8);
        let after = Rect {
            bottom: before[0].bottom + 200,
            ..before[0]
        };
        assert_eq!(
            layout.promotion_direction(AREA, 0, before[0], after, 8),
            None
        );
        assert!(layout.resize(AREA, 0, before[0], after, 8));
        let next = layout.cells(AREA, 8);
        assert_eq!(next[0].right, before[0].right + 15);
        assert_eq!(next[2].right, next[0].right);
        assert_eq!(next[1].left, next[3].left);
        assert_eq!(next[1].top, before[1].top);
        assert_eq!(next[3].top, before[3].top);
        let wider = Rect {
            right: next[0].right + 120,
            ..next[0]
        };
        assert!(layout.resize(AREA, 0, next[0], wider, 8));
        let last = layout.cells(AREA, 8);
        assert_eq!(last[0], wider);
        assert_eq!(last[2].right, wider.right);
        assert_eq!(last[1].left - last[0].right, 16);
        assert_eq!(last[3].left - last[2].right, 16);
    }

    #[test]
    fn column_pair_requires_both_edges_adjacency_and_a_real_height_resize() {
        let active = Rect {
            left: 10,
            right: 410,
            top: 10,
            bottom: 300,
        };
        let after = Rect {
            bottom: 390,
            ..active
        };
        let neighbor = Rect {
            top: 312,
            bottom: 600,
            ..active
        };
        assert_eq!(
            seams::pair(&[active, neighbor], 0, active, after, 6, Axis::Y),
            Some((0, 1))
        );
        for shifted in [
            Rect {
                left: 450,
                right: 850,
                ..neighbor
            },
            Rect {
                left: 40,
                right: 440,
                ..neighbor
            },
            Rect {
                top: 400,
                ..neighbor
            },
        ] {
            assert_eq!(
                seams::pair(&[active, shifted], 0, active, after, 6, Axis::Y),
                None
            );
        }
        let moved = Rect {
            top: active.top + 10,
            bottom: active.bottom + 10,
            ..active
        };
        assert_eq!(
            seams::pair(&[active, neighbor], 0, active, moved, 6, Axis::Y),
            None
        );
        assert_eq!(
            seams::pair(
                &[active, neighbor],
                0,
                active,
                Rect { top: -50, ..active },
                6,
                Axis::Y
            ),
            None
        );
    }

    #[test]
    fn three_window_column_keeps_two_independent_seams_and_scales_proportions() {
        let mut layout = GridLayout::new(9);
        let before = layout.cells(AREA, 8);
        assert!(layout.resize(
            AREA,
            0,
            before[0],
            Rect {
                bottom: before[0].bottom + 50,
                ..before[0]
            },
            8
        ));
        let cells = layout.cells(AREA, 8);
        assert!(layout.resize(
            AREA,
            3,
            cells[3],
            Rect {
                bottom: cells[3].bottom + 80,
                ..cells[3]
            },
            8
        ));
        let next = layout.cells(AREA, 8);
        assert_eq!(next[0], cells[0]);
        assert_eq!(next[3].top, cells[3].top);
        assert_eq!(next[6].top, before[6].top + 80);
        for i in [1, 2, 4, 5, 7, 8] {
            assert_eq!(next[i], before[i]);
        }
        let doubled = Rect {
            left: AREA.left * 2,
            bottom: AREA.bottom * 2,
            ..AREA
        };
        let scaled = layout.cells(doubled, 8);
        assert_eq!(scaled[0].bottom + 8, (next[0].bottom + 8) * 2);
        assert_eq!(scaled[6].top - 8, (next[6].top - 8) * 2);
        assert!(layout.resize(
            AREA,
            3,
            next[3],
            Rect {
                top: -100_000,
                ..next[3]
            },
            8
        ));
        let limited = layout.cells(AREA, 8);
        assert_eq!(limited[0].height(), 64);
        assert_eq!(limited[3].bottom, next[3].bottom);
    }

    #[test]
    fn mixed_local_seams_preserve_count_bounds_gaps_and_non_overlap() {
        for count in 2..20 {
            let mut layout = GridLayout::new(count);
            for step in 0..160 {
                let cells = layout.cells(AREA, 8);
                assert_eq!(cells.len(), count, "count={count} step={step}");
                let index = (step * 7 + step / 5) % count;
                let before = cells[index];
                let delta = if step % 7 == 0 { 900 } else { 23 };
                let after = match step % 4 {
                    0 => Rect {
                        bottom: before.bottom + delta,
                        ..before
                    },
                    1 => Rect {
                        right: before.right + delta,
                        ..before
                    },
                    2 => Rect {
                        top: before.top - delta,
                        ..before
                    },
                    _ => Rect {
                        left: before.left - delta,
                        ..before
                    },
                };
                layout.resize(AREA, index, before, after, 8);
                let next = layout.cells(AREA, 8);
                assert_eq!(next.len(), count, "count={count} step={step}");
                for (i, a) in next.iter().enumerate() {
                    assert!(
                        a.width() >= 64 && a.height() >= 64,
                        "count={count} step={step} {a:?}"
                    );
                    assert!(a.left >= AREA.left && a.right <= AREA.right);
                    assert!(a.top >= AREA.top && a.bottom <= AREA.bottom);
                    for b in &next[i + 1..] {
                        assert!(
                            a.right <= b.left
                                || b.right <= a.left
                                || a.bottom <= b.top
                                || b.bottom <= a.top,
                            "count={count} step={step} {a:?} overlaps {b:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn resizing_horizontal_seams_transfers_space_between_neighbors() {
        let mut layout = GridLayout::new(2);
        let before = layout.cells(AREA, 8);
        let mut after = before[0];
        after.right += 240;
        assert!(layout.resize(AREA, 0, before[0], after, 8));
        let cells = layout.cells(AREA, 8);
        assert_eq!(cells[0].right, before[0].right + 240);
        assert_eq!(cells[1].left, before[1].left + 240);
        assert_eq!(cells[1].left - cells[0].right, 16);
        let mut after = cells[1];
        after.left -= 120;
        assert!(layout.resize(AREA, 1, cells[1], after, 8));
        assert_eq!(layout.cells(AREA, 8)[0].right, before[0].right + 120);
    }

    #[test]
    fn corner_resize_keeps_column_edges_linked_but_heights_independent() {
        let mut layout = GridLayout::new(4);
        let before = layout.cells(AREA, 8);
        let mut after = before[0];
        after.right += 180;
        after.bottom += 100;
        assert!(layout.resize(AREA, 0, before[0], after, 8));
        let cells = layout.cells(AREA, 8);
        assert_eq!(cells[0].right, after.right);
        assert_eq!(cells[1].bottom, before[1].bottom);
        assert_eq!(cells[2].top, before[2].top + 100);
        assert_eq!(cells[2].right, after.right);
        let mut after = cells[2];
        after.top -= 60;
        assert!(layout.resize(AREA, 2, cells[2], after, 8));
        assert_eq!(layout.cells(AREA, 8)[0].bottom, before[0].bottom + 40);
    }

    #[test]
    fn all_four_internal_corners_preserve_the_requested_visible_bounds() {
        for left in [false, true] {
            for top in [false, true] {
                let mut layout = GridLayout::new(9);
                let before = layout.cells(AREA, 8)[4];
                let mut after = before;
                if left {
                    after.left -= 40;
                } else {
                    after.right += 40;
                }
                if top {
                    after.top -= 30;
                } else {
                    after.bottom += 30;
                }
                assert!(layout.resize(AREA, 4, before, after, 8));
                let cells = layout.cells(AREA, 8);
                assert_eq!(cells[4], after);
                assert!(neighbor(&cells, 4, Direction::Left).is_some());
                assert!(neighbor(&cells, 4, Direction::Down).is_some());
            }
        }
    }

    #[test]
    fn movement_unchanged_size_and_external_edges_do_not_train_proportions() {
        let mut layout = GridLayout::new(4);
        let original = layout.clone();
        let cells = layout.cells(AREA, 8);
        let before = cells[0];
        let moved = Rect {
            left: before.left + 400,
            right: before.right + 400,
            top: before.top + 300,
            bottom: before.bottom + 300,
        };
        assert!(!layout.resize(AREA, 0, before, moved, 8));
        assert!(!layout.resize(AREA, 0, before, before, 8));
        let external = Rect {
            left: before.left - 100,
            top: before.top - 100,
            ..before
        };
        assert!(!layout.resize(AREA, 0, before, external, 8));
        let last = cells[3];
        assert!(!layout.resize(
            AREA,
            3,
            last,
            Rect {
                right: last.right + 200,
                bottom: last.bottom + 200,
                ..last
            },
            8
        ));
        assert!(!layout.resize(AREA, 99, before, moved, 8));
        assert!(!layout.resize(Rect::default(), 0, before, moved, 8));
        assert!(!layout.resize(AREA, 0, before, Rect::default(), 8));
        assert_eq!(layout, original);
    }

    #[test]
    fn seam_clamping_keeps_neighbors_usable_and_proportions_scale() {
        let mut layout = GridLayout::new(2);
        let before = layout.cells(AREA, 8)[0];
        assert!(layout.resize(
            AREA,
            0,
            before,
            Rect {
                right: before.right + 100_000,
                ..before
            },
            8
        ));
        let cells = layout.cells(AREA, 8);
        assert_eq!(cells[1].width(), 64);
        let doubled = layout.cells(
            Rect {
                left: -3840,
                top: 0,
                right: 0,
                bottom: 2160,
            },
            8,
        );
        assert_eq!(doubled[1].width() + 16, 2 * (cells[1].width() + 16));
        let tiny = layout.cells(
            Rect {
                left: 0,
                top: 0,
                right: 10,
                bottom: 10,
            },
            8,
        );
        assert!(tiny
            .iter()
            .all(|cell| cell.width() > 0 && cell.height() > 0));
        assert!(layout.resize(
            AREA,
            0,
            cells[0],
            Rect {
                right: cells[0].left + 1,
                ..cells[0]
            },
            8
        ));
        assert_eq!(layout.cells(AREA, 8)[0].width(), 64);
    }

    #[test]
    fn adapted_grids_remain_inside_work_area_without_overlaps() {
        for count in 2..40 {
            let mut layout = GridLayout::new(count);
            for index in 0..count {
                for delta in [-100_000, -100, 200, 100_000] {
                    let before = layout.cells(AREA, 8)[index];
                    let after = Rect {
                        right: before.right + delta,
                        bottom: before.bottom + delta,
                        ..before
                    };
                    layout.resize(AREA, index, before, after, 8);
                    let cells = layout.cells(AREA, 8);
                    assert_eq!(cells.len(), count);
                    for (i, a) in cells.iter().enumerate() {
                        assert!(a.width() > 0 && a.height() > 0);
                        assert!(a.left >= AREA.left && a.right <= AREA.right);
                        assert!(a.top >= AREA.top && a.bottom <= AREA.bottom);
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
        }
    }

    #[test]
    fn incomplete_rows_resize_independently_and_preserve_full_width() {
        let mut layout = GridLayout::new(5);
        let cells = layout.cells(AREA, 8);
        let after = Rect {
            right: cells[3].right + 120,
            ..cells[3]
        };
        assert!(layout.resize(AREA, 3, cells[3], after, 8));
        let resized = layout.cells(AREA, 8);
        assert_eq!(&resized[..3], &cells[..3]);
        assert_eq!(resized[3].left, AREA.left + 8);
        assert_eq!(resized[4].right, AREA.right - 8);
        assert_eq!(resized[3].right, after.right);
        assert!(GridLayout::default().cells(AREA, 8).is_empty());
        assert!(layout.cells(Rect::default(), 8).is_empty());
    }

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
    fn two_compact_buttons_share_one_full_width_row() {
        let row = grid(
            Rect {
                left: 6,
                top: 66,
                right: 362,
                bottom: 104,
            },
            2,
            1,
        );
        assert_eq!(
            row,
            [
                Rect {
                    left: 7,
                    top: 67,
                    right: 183,
                    bottom: 103
                },
                Rect {
                    left: 185,
                    top: 67,
                    right: 361,
                    bottom: 103
                },
            ]
        );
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
    fn popup_centers_on_cursor_and_clamps_at_monitor_edges() {
        let middle = popup_rect(AREA, (-1000, 500), (368, 260)).unwrap();
        assert_eq!((middle.left, middle.top), (-1184, 370));
        let edge = popup_rect(AREA, (-5, 1070), (368, 260)).unwrap();
        assert_eq!(edge.right, AREA.right);
        assert_eq!(edge.bottom, AREA.bottom);
        let oversized = popup_rect(AREA, (-5000, -5000), (5000, 5000)).unwrap();
        assert_eq!(oversized, AREA);
        assert!(popup_rect(Rect::default(), (0, 0), (368, 260)).is_none());
        for cursor in [(i32::MIN, i32::MIN), (i32::MAX, i32::MAX), (-1920, 0)] {
            let rect = popup_rect(AREA, cursor, (369, 267)).unwrap();
            assert!(rect.left >= AREA.left && rect.top >= AREA.top);
            assert!(rect.right <= AREA.right && rect.bottom <= AREA.bottom);
        }
        let odd = popup_rect(AREA, (-1000, 500), (369, 267)).unwrap();
        assert_eq!(
            (odd.left + odd.width() / 2, odd.top + odd.height() / 2),
            (-1000, 500)
        );
        assert!(popup_rect(AREA, (0, 0), (0, 260)).is_none());
    }

    #[test]
    fn help_centering_is_independent_of_cursor_or_previous_position() {
        let center = centered_rect(AREA, (640, 520)).unwrap();
        assert_eq!(
            center,
            Rect {
                left: -1280,
                top: 280,
                right: -640,
                bottom: 800
            }
        );
        assert_eq!(centered_rect(AREA, (5000, 5000)), Some(AREA));
        assert!(centered_rect(Rect::default(), (640, 520)).is_none());
    }

    #[test]
    fn dragging_preserves_the_grab_offset_and_supports_negative_monitors() {
        assert_eq!(
            drag_position((-1800, 100), (-1700, 120), (-1500, 350)),
            (-1600, 330)
        );
        assert_eq!(drag_position((20, 40), (30, 50), (30, 50)), (20, 40));
        assert_eq!(
            drag_position((i32::MAX, 0), (0, 0), (100, 0)),
            (i32::MAX, 0)
        );
    }
}
