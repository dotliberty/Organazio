//! Cached soft shadow masks; no platform calls and no source image storage.
use crate::{backdrop::Mode, model::Rect};

pub struct Raster {
    pub width: usize,
    pub height: usize,
    alpha: Vec<u8>,
    owners: Vec<usize>,
    offset: usize,
}

fn spread(input: &[u8], width: usize, height: usize, radius: usize) -> Vec<u8> {
    let mut horizontal = vec![0; input.len()];
    let mut output = vec![0; input.len()];
    for y in 0..height {
        for x in 0..width {
            horizontal[y * width + x] = (x.saturating_sub(radius)..=(x + radius).min(width - 1))
                .map(|a| input[y * width + a])
                .max()
                .unwrap_or(0);
        }
    }
    for y in 0..height {
        for x in 0..width {
            output[y * width + x] = (y.saturating_sub(radius)..=(y + radius).min(height - 1))
                .map(|a| horizontal[a * width + x])
                .max()
                .unwrap_or(0);
        }
    }
    output
}

fn blur(input: &[u8], width: usize, height: usize, radius: usize) -> Vec<u8> {
    let mut horizontal = vec![0; input.len()];
    let mut output = vec![0; input.len()];
    let divisor = (radius * 2 + 1) as u32;
    for y in 0..height {
        let row = y * width;
        let mut sum: u32 = input[row..row + (radius + 1).min(width)]
            .iter()
            .map(|&v| u32::from(v))
            .sum();
        for x in 0..width {
            horizontal[row + x] = (sum / divisor) as u8;
            if x >= radius {
                sum -= u32::from(input[row + x - radius]);
            }
            if x + radius + 1 < width {
                sum += u32::from(input[row + x + radius + 1]);
            }
        }
    }
    for x in 0..width {
        let mut sum: u32 = (0..(radius + 1).min(height))
            .map(|y| u32::from(horizontal[y * width + x]))
            .sum();
        for y in 0..height {
            output[y * width + x] = (sum / divisor) as u8;
            if y >= radius {
                sum -= u32::from(horizontal[(y - radius) * width + x]);
            }
            if y + radius + 1 < height {
                sum += u32::from(horizontal[(y + radius + 1) * width + x]);
            }
        }
    }
    output
}

impl Raster {
    pub fn build(
        mask: Vec<u8>,
        width: usize,
        height: usize,
        pad: usize,
        scale: usize,
        targets: Vec<Rect>,
    ) -> Self {
        assert_eq!(mask.len(), width * height);
        let scale = scale.clamp(1, 4);
        let w = width + 2 * pad;
        let h = height + 2 * pad;
        let mut padded = vec![0; w * h];
        for y in 0..height {
            padded[(y + pad) * w + pad..(y + pad) * w + pad + width]
                .copy_from_slice(&mask[y * width..(y + 1) * width]);
        }
        let mut alpha = spread(&padded, w, h, scale * 2);
        for _ in 0..3 {
            alpha = blur(&alpha, w, h, scale * 3);
        }
        let mut owners = vec![0; w * h];
        for y in 0..h {
            for x in 0..w {
                if alpha[y * w + x] == 0 {
                    continue;
                }
                let px = x as i32 - pad as i32;
                let py = y as i32 - pad as i32;
                owners[y * w + x] = targets
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, r)| {
                        let dx = (r.left - px).max(0).max(px - r.right) as i64;
                        let dy = (r.top - py).max(0).max(py - r.bottom) as i64;
                        dx * dx + dy * dy
                    })
                    .map_or(0, |(i, _)| i);
            }
        }
        Self {
            width: w,
            height: h,
            alpha,
            owners,
            offset: scale * 3,
        }
    }

    pub fn compose(&self, modes: &[Mode]) -> Vec<u32> {
        let mut pixels = vec![0; self.alpha.len()];
        for y in 0..self.height {
            for x in 0..self.width {
                let i = y * self.width + x;
                let mode = modes.get(self.owners[i]).copied().unwrap_or(Mode::Mixed);
                let centered = u32::from(self.alpha[i]);
                let shifted = if y >= self.offset && x >= self.offset {
                    u32::from(self.alpha[(y - self.offset) * self.width + x - self.offset])
                } else {
                    0
                };
                let (white, black) = match mode {
                    Mode::Halo => (centered * 215 / 255, 0),
                    Mode::Shadow => (0, shifted * 215 / 255),
                    Mode::Mixed => (centered * 120 / 255, shifted * 170 / 255),
                };
                let white = white * (255 - black) / 255;
                let alpha = black + white;
                pixels[i] = (alpha << 24) | (white << 16) | (white << 8) | white;
            }
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shadow_is_soft_outside_shape_and_has_clear_padding() {
        let mut mask = vec![0; 64 * 48];
        for y in 16..32 {
            for x in 20..44 {
                mask[y * 64 + x] = 255;
            }
        }
        let raster = Raster::build(mask, 64, 48, 16, 1, vec![]);
        let y = 16 + 24;
        let near = raster.alpha[y * raster.width + 16 + 45];
        let farther = raster.alpha[y * raster.width + 16 + 49];
        assert!(near > farther && farther > 0);
        assert_eq!(raster.alpha[0], 0);
        assert!(raster.alpha.iter().any(|&a| a > 0 && a < 255));
    }
    #[test]
    fn composition_is_premultiplied_and_never_opaque() {
        let raster = Raster::build(vec![255; 16 * 16], 16, 16, 16, 1, vec![]);
        for mode in [Mode::Halo, Mode::Shadow, Mode::Mixed] {
            for p in raster.compose(&[mode]) {
                let a = p >> 24;
                assert!(a < 255);
                for shift in [0, 8, 16] {
                    assert!(((p >> shift) & 255) <= a);
                }
            }
        }
        let empty = Raster::build(vec![0; 16 * 16], 16, 16, 16, 1, vec![]);
        assert!(empty.compose(&[Mode::Halo]).iter().all(|&p| p == 0));
    }
}
