//! Local backdrop classification. No screen access, storage, or platform APIs.
use crate::model::Rect;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Halo,
    Shadow,
    #[default]
    Mixed,
}

#[derive(Default)]
pub struct Contrast {
    mode: Mode,
    candidate: Mode,
    confirmations: u8,
}

/// Approximate display brightness from a Windows COLORREF (not RGB byte order).
pub fn brightness(color: u32) -> u32 {
    ((color & 255) * 54 + ((color >> 8) & 255) * 183 + ((color >> 16) & 255) * 19) / 256
}

impl Contrast {
    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn observe(&mut self, colors: &[u32]) -> bool {
        let mut values: Vec<_> = colors
            .iter()
            .copied()
            .filter(|&c| c != u32::MAX)
            .map(brightness)
            .collect();
        if values.len() < 6 {
            self.confirmations = 0;
            return false;
        }
        values.sort_unstable();
        let low = values[values.len() / 5];
        let high = values[values.len() * 4 / 5];
        let median = values[values.len() / 2];
        let next = if high - low > 100 {
            Mode::Mixed
        } else if median < if self.mode == Mode::Halo { 128 } else { 100 } {
            Mode::Halo
        } else if median > if self.mode == Mode::Shadow { 128 } else { 160 } {
            Mode::Shadow
        } else {
            Mode::Mixed
        };
        if next == self.mode {
            self.confirmations = 0;
            return false;
        }
        if self.candidate == next {
            self.confirmations = self.confirmations.saturating_add(1);
        } else {
            self.candidate = next;
            self.confirmations = 1;
        }
        if self.confirmations < 3 {
            return false;
        }
        self.mode = next;
        self.confirmations = 0;
        true
    }
}

fn contains(rect: Rect, x: i32, y: i32, margin: i32) -> bool {
    x >= rect.left - margin
        && x < rect.right + margin
        && y >= rect.top - margin
        && y < rect.bottom + margin
}

/// At most 16 points, outside every own element and its decoration margin.
pub fn sample_points(rect: Rect, own: &[Rect], bounds: Rect, clearance: i32) -> Vec<(i32, i32)> {
    let gap = clearance + 8;
    let mut candidates = Vec::with_capacity(16);
    for fraction in [1, 2, 3] {
        let x = rect.left + rect.width() * fraction / 4;
        let y = rect.top + rect.height() * fraction / 4;
        candidates.extend([
            (x, rect.top - gap),
            (x, rect.bottom + gap),
            (rect.left - gap, y),
            (rect.right + gap, y),
        ]);
    }
    candidates.extend([
        (rect.left - gap, rect.top - gap),
        (rect.right + gap, rect.top - gap),
        (rect.left - gap, rect.bottom + gap),
        (rect.right + gap, rect.bottom + gap),
    ]);
    candidates
        .into_iter()
        .filter(|&(x, y)| {
            contains(bounds, x, y, 0) && !own.iter().any(|&r| contains(r, x, y, clearance + 4))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(state: &mut Contrast, colors: &[u32]) {
        for _ in 0..3 {
            state.observe(colors);
        }
    }
    #[test]
    fn black_white_and_mixed_backgrounds_choose_opposite_edges() {
        let mut state = Contrast::default();
        settle(&mut state, &[0; 16]);
        assert_eq!(state.mode(), Mode::Halo);
        settle(&mut state, &[0xffffff; 16]);
        assert_eq!(state.mode(), Mode::Shadow);
        settle(
            &mut state,
            &[0, 0xffffff, 0, 0xffffff, 0, 0xffffff, 0, 0xffffff],
        );
        assert_eq!(state.mode(), Mode::Mixed);
    }
    #[test]
    fn noise_and_missing_pixels_do_not_flicker() {
        let mut state = Contrast::default();
        settle(&mut state, &[0; 16]);
        assert!(!state.observe(&[0xffffff; 16]));
        assert!(!state.observe(&[u32::MAX; 16]));
        assert_eq!(state.mode(), Mode::Halo);
        for _ in 0..10 {
            state.observe(&[0xffffff; 16]);
            state.observe(&[0; 16]);
        }
        assert_eq!(state.mode(), Mode::Halo);
        let mut bright = [0xffffff; 16];
        bright[0] = 0;
        settle(&mut state, &bright);
        assert_eq!(state.mode(), Mode::Shadow);
    }
    #[test]
    fn points_avoid_own_pixels_and_support_negative_monitors() {
        let rect = Rect {
            left: -800,
            top: 100,
            right: -600,
            bottom: 200,
        };
        let neighbor = Rect {
            left: -590,
            top: 90,
            right: -300,
            bottom: 250,
        };
        let bounds = Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let points = sample_points(rect, &[rect, neighbor], bounds, 16);
        assert!(points.len() >= 6 && points.len() <= 16);
        for (x, y) in points {
            assert!(contains(bounds, x, y, 0));
            assert!(!contains(rect, x, y, 20));
            assert!(!contains(neighbor, x, y, 20));
        }
        assert!(sample_points(rect, &[bounds], bounds, 16).is_empty());
    }
}
