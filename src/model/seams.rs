//! Axis-independent local resize geometry. Coordinates exclude the visible gap.
use super::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    X,
    Y,
}

impl Axis {
    fn other(self) -> Self {
        match self {
            Self::X => Self::Y,
            Self::Y => Self::X,
        }
    }

    fn bounds(self, rect: Rect) -> [i32; 2] {
        match self {
            Self::X => [rect.left, rect.right],
            Self::Y => [rect.top, rect.bottom],
        }
    }

    fn set(self, rect: &mut Rect, edge: usize, value: i32) {
        match (self, edge) {
            (Self::X, 0) => rect.left = value,
            (Self::X, _) => rect.right = value,
            (Self::Y, 0) => rect.top = value,
            (Self::Y, _) => rect.bottom = value,
        }
    }

    fn length(self, rect: Rect) -> i32 {
        let [a, b] = self.bounds(rect);
        b - a
    }

    fn movement(self, before: Rect, after: Rect) -> Option<(usize, i64)> {
        if (i64::from(self.length(after)) - i64::from(self.length(before))).abs() <= 1 {
            return None;
        }
        let a = self.bounds(before);
        let b = self.bounds(after);
        let delta = [
            i64::from(b[0]) - i64::from(a[0]),
            i64::from(b[1]) - i64::from(a[1]),
        ];
        let edge = usize::from(delta[1].abs() >= delta[0].abs());
        Some((edge, delta[edge]))
    }
}

/// Two neighbors across the edge actually being resized, with matching cross edges.
pub(super) fn pair(
    cells: &[Rect],
    index: usize,
    before: Rect,
    after: Rect,
    gap: i32,
    axis: Axis,
) -> Option<(usize, usize)> {
    let active = *cells.get(index)?;
    let (edge, _) = axis.movement(before, after)?;
    let cross = axis.other();
    let a = cross.bounds(active);
    cells.iter().enumerate().find_map(|(other, &cell)| {
        let b = cross.bounds(cell);
        let tolerance = i64::from(12.max(cross.length(active).min(cross.length(cell)) / 20));
        if other == index
            || (0..2).any(|side| (i64::from(a[side]) - i64::from(b[side])).abs() > tolerance)
        {
            return None;
        }
        let distance = if edge == 0 {
            i64::from(axis.bounds(active)[0]) - i64::from(axis.bounds(cell)[1])
        } else {
            i64::from(axis.bounds(cell)[0]) - i64::from(axis.bounds(active)[1])
        };
        ((distance - 2 * i64::from(gap.max(0))).abs() <= 2).then_some(if edge == 0 {
            (other, index)
        } else {
            (index, other)
        })
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Link {
    axis: Axis,
    first: usize,
    second: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LocalLayout {
    area: Rect,
    cells: Vec<Rect>,
    links: Vec<Link>,
}

fn root(roots: &[usize], mut node: usize) -> usize {
    while roots[node] != node {
        node = roots[node];
    }
    node
}

fn join(roots: &mut [usize], a: usize, b: usize) {
    let a = root(roots, a);
    let b = root(roots, b);
    roots[b] = a;
}

impl LocalLayout {
    pub(super) fn new(area: Rect, cells: Vec<Rect>) -> Self {
        Self {
            area,
            cells,
            links: Vec::new(),
        }
    }

    pub(super) fn cells(&self, area: Rect, gap: i32) -> Vec<Rect> {
        if self.area.width() <= 0
            || self.area.height() <= 0
            || area.width() <= 0
            || area.height() <= 0
        {
            return Vec::new();
        }
        let mut cells = self.cells.clone();
        for cell in &mut cells {
            for axis in [Axis::X, Axis::Y] {
                for (edge, value) in axis.bounds(*cell).into_iter().enumerate() {
                    let scaled = i64::from(axis.bounds(area)[0])
                        + (i64::from(value) - i64::from(axis.bounds(self.area)[0]))
                            * i64::from(axis.length(area))
                            / i64::from(axis.length(self.area));
                    axis.set(cell, edge, scaled as i32);
                }
            }
        }
        let Some(minimum) = cells.iter().map(|c| c.width().min(c.height())).min() else {
            return Vec::new();
        };
        if minimum <= 0 {
            return Vec::new();
        }
        let gap = gap.max(0).min((minimum - 1) / 2);
        for cell in &mut cells {
            cell.left += gap;
            cell.right -= gap;
            cell.top += gap;
            cell.bottom -= gap;
        }
        cells
    }

    /// Only edges sharing a segment, not merely a coordinate, are coupled.
    fn components(&self, axis: Axis) -> Vec<usize> {
        let mut roots: Vec<_> = (0..self.cells.len() * 2).collect();
        for (i, &a) in self.cells.iter().enumerate() {
            for (j, &b) in self.cells.iter().enumerate().skip(i + 1) {
                let ac = axis.other().bounds(a);
                let bc = axis.other().bounds(b);
                if ac[0] >= bc[1] || bc[0] >= ac[1] {
                    continue;
                }
                let ab = axis.bounds(a);
                let bb = axis.bounds(b);
                if ab[1] == bb[0] {
                    join(&mut roots, i * 2 + 1, j * 2);
                }
                if bb[1] == ab[0] {
                    join(&mut roots, i * 2, j * 2 + 1);
                }
            }
        }
        for link in &self.links {
            if link.axis != axis {
                for edge in [0, 1] {
                    join(&mut roots, link.first * 2 + edge, link.second * 2 + edge);
                }
            }
        }
        roots
    }

    fn snap(&mut self, axis: Axis, preferred: Option<usize>) {
        let roots = self.components(axis);
        let mut sums = vec![(0i64, 0i64); roots.len()];
        let mut priorities = vec![None; roots.len()];
        let bounds = axis.bounds(self.area);
        for node in 0..roots.len() {
            let component = root(&roots, node);
            let value = axis.bounds(self.cells[node / 2])[node % 2];
            sums[component].0 += i64::from(value);
            sums[component].1 += 1;
            if preferred == Some(node / 2) {
                priorities[component] = Some(value);
            }
        }
        // External edges override any preferred internal edge.
        for node in 0..roots.len() {
            let value = axis.bounds(self.cells[node / 2])[node % 2];
            if bounds.contains(&value) {
                priorities[root(&roots, node)] = Some(value);
            }
        }
        for node in 0..roots.len() {
            let component = root(&roots, node);
            let value =
                priorities[component].unwrap_or((sums[component].0 / sums[component].1) as i32);
            axis.set(&mut self.cells[node / 2], node % 2, value);
        }
    }

    fn move_edge(&mut self, axis: Axis, index: usize, edge: usize, delta: i64, gap: i32) -> bool {
        let roots = self.components(axis);
        let component = root(&roots, index * 2 + edge);
        let bounds = axis.bounds(self.area);
        let old = axis.bounds(self.cells[index])[edge];
        let mut low = i64::from(bounds[0]);
        let mut high = i64::from(bounds[1]);
        for node in 0..roots.len() {
            if root(&roots, node) != component {
                continue;
            }
            let cell = self.cells[node / 2];
            let positions = axis.bounds(cell);
            if bounds.contains(&positions[node % 2]) {
                return false;
            }
            let minimum = i64::from(axis.length(cell)).min(64 + 2 * i64::from(gap));
            if node % 2 == 0 {
                high = high.min(i64::from(positions[1]) - minimum);
            } else {
                low = low.max(i64::from(positions[0]) + minimum);
            }
        }
        if low > high {
            return false;
        }
        let position = (i64::from(old) + delta).clamp(low, high) as i32;
        if position == old {
            return false;
        }
        for node in 0..roots.len() {
            if root(&roots, node) == component {
                axis.set(&mut self.cells[node / 2], node % 2, position);
            }
        }
        true
    }

    fn valid(&self, before: &[Rect], gap: i32) -> bool {
        let mut total = 0i64;
        for (i, &cell) in self.cells.iter().enumerate() {
            if cell.left < self.area.left
                || cell.right > self.area.right
                || cell.top < self.area.top
                || cell.bottom > self.area.bottom
                || [Axis::X, Axis::Y].into_iter().any(|axis| {
                    i64::from(axis.length(cell))
                        < i64::from(axis.length(before[i])).min(64 + 2 * i64::from(gap))
                })
            {
                return false;
            }
            total += i64::from(cell.width()) * i64::from(cell.height());
            for other in &self.cells[i + 1..] {
                if cell.left < other.right
                    && other.left < cell.right
                    && cell.top < other.bottom
                    && other.top < cell.bottom
                {
                    return false;
                }
            }
        }
        total == i64::from(self.area.width()) * i64::from(self.area.height())
    }

    /// Transactional: rejected geometry leaves the stored proportions untouched.
    pub(super) fn resize(
        &mut self,
        area: Rect,
        index: usize,
        before: Rect,
        after: Rect,
        gap: i32,
    ) -> bool {
        if index >= self.cells.len() {
            return false;
        }
        let rendered = self.cells(area, gap);
        let raw = self.cells(area, 0);
        if rendered.len() != self.cells.len() || raw.len() != self.cells.len() {
            return false;
        }
        let gap = rendered[0].left - raw[0].left;
        let mut next = Self {
            area,
            cells: raw.clone(),
            links: self.links.clone(),
        };
        let x = pair(&rendered, index, before, after, gap, Axis::X);
        let y = pair(&rendered, index, before, after, gap, Axis::Y);
        let primary = match (x, y) {
            (Some(pair), None) => Some((Axis::X, pair)),
            (None, Some(pair)) => Some((Axis::Y, pair)),
            (Some(x), Some(y)) => {
                let dx = Axis::X.movement(before, after).unwrap().1.abs();
                let dy = Axis::Y.movement(before, after).unwrap().1.abs();
                if dx * i64::from(before.height()) > dy * i64::from(before.width()) {
                    Some((Axis::X, x))
                } else {
                    Some((Axis::Y, y))
                }
            }
            (None, None) => None,
        };
        if let Some((axis, (first, second))) = primary {
            next.links.retain(|link| {
                link.axis == axis
                    || ![link.first, link.second]
                        .iter()
                        .any(|&id| id == first || id == second)
            });
        }
        let axes = if let Some((axis, _)) = primary {
            [axis.other(), axis]
        } else {
            [Axis::X, Axis::Y]
        };
        let mut changed = false;
        for axis in axes {
            let Some((edge, delta)) = axis.movement(before, after) else {
                continue;
            };
            if let Some((main, (first, second))) = primary {
                if axis == main {
                    if !next.links.iter().any(|link| {
                        link.axis == axis && link.first == first && link.second == second
                    }) {
                        next.links.push(Link {
                            axis,
                            first,
                            second,
                        });
                    }
                    let preferred = changed.then_some(index);
                    next.snap(axis.other(), preferred);
                }
            }
            changed |= next.move_edge(axis, index, edge, delta, gap);
        }
        if !changed || !next.valid(&raw, gap) {
            return false;
        }
        *self = next;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transpose(r: Rect) -> Rect {
        Rect {
            left: r.top,
            top: r.left,
            right: r.bottom,
            bottom: r.right,
        }
    }

    #[test]
    fn approximate_pair_tolerance_has_the_same_inclusive_limits_on_both_axes() {
        for (height, tolerance) in [(100, 12), (400, 20)] {
            let active = Rect {
                left: 0,
                top: 0,
                right: 100,
                bottom: height,
            };
            let after = Rect {
                right: 180,
                ..active
            };
            for offset in [tolerance, tolerance + 1] {
                let other = Rect {
                    left: 112,
                    top: offset,
                    right: 212,
                    bottom: height + offset,
                };
                let expected = (offset == tolerance).then_some((0, 1));
                assert_eq!(
                    pair(&[active, other], 0, active, after, 6, Axis::X),
                    expected
                );
                assert_eq!(
                    pair(
                        &[transpose(active), transpose(other)],
                        0,
                        transpose(active),
                        transpose(after),
                        6,
                        Axis::Y
                    ),
                    expected
                );
            }
        }
    }

    #[test]
    fn equal_coordinates_do_not_couple_disjoint_seam_segments() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 400,
            bottom: 400,
        };
        let local = LocalLayout::new(
            area,
            vec![
                Rect {
                    left: 0,
                    top: 0,
                    right: 200,
                    bottom: 200,
                },
                Rect {
                    left: 200,
                    top: 0,
                    right: 400,
                    bottom: 200,
                },
                Rect {
                    left: 0,
                    top: 200,
                    right: 200,
                    bottom: 400,
                },
                Rect {
                    left: 200,
                    top: 200,
                    right: 400,
                    bottom: 400,
                },
            ],
        );
        let x = local.components(Axis::X);
        assert_eq!(root(&x, 1), root(&x, 2));
        assert_ne!(root(&x, 1), root(&x, 5));
        let y = local.components(Axis::Y);
        assert_eq!(root(&y, 1), root(&y, 4));
        assert_ne!(root(&y, 1), root(&y, 3));
    }

    #[test]
    fn external_edges_and_translation_are_noops_and_minimum_is_symmetric() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 400,
            bottom: 200,
        };
        let cells = [
            Rect {
                left: 0,
                top: 0,
                right: 200,
                bottom: 200,
            },
            Rect {
                left: 200,
                top: 0,
                right: 400,
                bottom: 200,
            },
        ];
        for rotated in [false, true] {
            let t = |r| if rotated { transpose(r) } else { r };
            let mut local = LocalLayout::new(t(area), cells.iter().copied().map(t).collect());
            let original = local.clone();
            let before = Rect {
                left: 6,
                top: 6,
                right: 194,
                bottom: 194,
            };
            for after in [
                Rect {
                    left: -100,
                    ..before
                },
                Rect {
                    left: 16,
                    right: 204,
                    ..before
                },
            ] {
                assert!(!local.resize(t(area), 0, t(before), t(after), 6));
                assert_eq!(local, original);
            }
            assert!(local.resize(
                t(area),
                0,
                t(before),
                t(Rect {
                    right: 10_000,
                    ..before
                }),
                6
            ));
            let next: Vec<_> = local.cells(t(area), 6).into_iter().map(t).collect();
            assert_eq!(next[1].width(), 64);
            assert_eq!(next[1].left - next[0].right, 12);
        }
    }
}
