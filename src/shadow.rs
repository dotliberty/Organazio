//! Cached soft shadow masks; no platform calls and no source image storage.

pub struct Raster {
    pub width: usize,
    pub height: usize,
    alpha: Vec<u8>,
    offset: usize,
}

fn spread(input: &[u8], width: usize, height: usize, radius: usize) -> Vec<u8> {
    let mut horizontal = vec![0; input.len()];
    let mut output = vec![0; input.len()];
    let mut queue = vec![0usize; width.max(height)];
    for y in 0..height {
        let (mut head, mut tail, mut next) = (0, 0, 0);
        for x in 0..width {
            while next < (x + radius + 1).min(width) {
                while tail > head && input[y * width + queue[tail - 1]] <= input[y * width + next] {
                    tail -= 1;
                }
                queue[tail] = next;
                tail += 1;
                next += 1;
            }
            while head < tail && queue[head] < x.saturating_sub(radius) {
                head += 1;
            }
            horizontal[y * width + x] = input[y * width + queue[head]];
        }
    }
    for x in 0..width {
        let (mut head, mut tail, mut next) = (0, 0, 0);
        for y in 0..height {
            while next < (y + radius + 1).min(height) {
                while tail > head
                    && horizontal[queue[tail - 1] * width + x] <= horizontal[next * width + x]
                {
                    tail -= 1;
                }
                queue[tail] = next;
                tail += 1;
                next += 1;
            }
            while head < tail && queue[head] < y.saturating_sub(radius) {
                head += 1;
            }
            output[y * width + x] = horizontal[queue[head] * width + x];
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

pub struct Crop {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
    pub mask: Vec<u8>,
}

/// Пустые поля не участвуют ни в размытии, ни в размере alpha-поверхности.
pub fn crop_pixels(pixels: &[u32], width: usize, height: usize, key: u32) -> Option<Crop> {
    if width == 0 || height == 0 || width.checked_mul(height)? != pixels.len() {
        return None;
    }
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for (i, &pixel) in pixels.iter().enumerate() {
        if pixel & 0xffffff != key {
            let (x, y) = (i % width, i / width);
            left = left.min(x);
            right = right.max(x + 1);
            top = top.min(y);
            bottom = bottom.max(y + 1);
        }
    }
    if left == width {
        return None;
    }
    let mut mask = Vec::with_capacity((right - left) * (bottom - top));
    for y in top..bottom {
        mask.extend(
            pixels[y * width + left..y * width + right]
                .iter()
                .map(|p| u8::from(p & 0xffffff != key) * 255),
        );
    }
    Some(Crop {
        left,
        top,
        width: right - left,
        height: bottom - top,
        mask,
    })
}

impl Raster {
    /// Тот же blur на небольшом эталоне краёв; неизменная середина копируется.
    pub fn solid_rectangle(width: usize, height: usize, pad: usize, scale: usize) -> Self {
        let scale = scale.clamp(1, 4);
        let span = (2 * pad + 1).max(24 * scale + 1);
        let (sw, sh) = (width.min(span), height.min(span));
        let sample = Self::build(vec![255; sw * sh], sw, sh, pad, scale);
        let (w, h) = (width + 2 * pad, height + 2 * pad);
        let map = |i: usize, full: usize, small: usize| {
            let half = small / 2;
            if i < half {
                i
            } else if i >= full - (small - half) {
                small - (full - i)
            } else {
                half
            }
        };
        let columns: Vec<_> = (0..w).map(|x| map(x, w, sample.width)).collect();
        let mut alpha = Vec::with_capacity(w * h);
        let mut previous = None;
        let mut row = Vec::new();
        for y in 0..h {
            let sy = map(y, h, sample.height);
            if previous != Some(sy) {
                row = columns
                    .iter()
                    .map(|&x| sample.alpha[sy * sample.width + x])
                    .collect();
                previous = Some(sy);
            }
            alpha.extend_from_slice(&row);
        }
        Self {
            width: w,
            height: h,
            alpha,
            offset: scale * 3,
        }
    }

    pub fn build(mask: Vec<u8>, width: usize, height: usize, pad: usize, scale: usize) -> Self {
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
        Self {
            width: w,
            height: h,
            alpha,
            offset: scale * 3,
        }
    }

    pub fn compose(&self) -> Vec<u32> {
        let mut pixels = vec![0; self.alpha.len()];
        let colors: Vec<_> = (0..=255u32).map(|a| (a * 215 / 255) << 24).collect();
        let mut cached = vec![0; self.width];
        let mut previous: Option<&[u8]> = None;
        if self.width <= self.offset {
            return pixels;
        }
        for y in self.offset..self.height {
            let start = (y - self.offset) * self.width;
            let row = &self.alpha[start..start + self.width - self.offset];
            if previous != Some(row) {
                for (out, &a) in cached[self.offset..].iter_mut().zip(row) {
                    *out = colors[a as usize];
                }
                previous = Some(row);
            }
            pixels[y * self.width..(y + 1) * self.width].copy_from_slice(&cached);
        }
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sliding_maximum_matches_reference_for_edges_and_large_radius() {
        for w in [1usize, 2, 7, 17] {
            for h in [1usize, 3, 13] {
                let mask: Vec<_> = (0..w * h).map(|i| ((i * 73 + 19) % 256) as u8).collect();
                for radius in [0, 1, 2, 7] {
                    let mut expected = Vec::new();
                    for y in 0..h {
                        for x in 0..w {
                            let mut value = 0;
                            for sy in y.saturating_sub(radius)..=(y + radius).min(h - 1) {
                                for sx in x.saturating_sub(radius)..=(x + radius).min(w - 1) {
                                    value = value.max(mask[sy * w + sx]);
                                }
                            }
                            expected.push(value);
                        }
                    }
                    assert_eq!(spread(&mask, w, h, radius), expected);
                }
            }
        }
    }

    fn reference_compose(raster: &Raster) -> Vec<u32> {
        (0..raster.height)
            .flat_map(|y| {
                (0..raster.width).map(move |x| {
                    if x < raster.offset || y < raster.offset {
                        0
                    } else {
                        (u32::from(
                            raster.alpha[(y - raster.offset) * raster.width + x - raster.offset],
                        ) * 215
                            / 255)
                            << 24
                    }
                })
            })
            .collect()
    }

    #[test]
    fn solid_edges_and_row_composition_are_bit_exact() {
        for scale in [1, 2, 4] {
            for (w, h) in [(1, 1), (17, 9), (90, 70), (210, 85)] {
                for pad in [0, 16 * scale] {
                    let expected = Raster::build(vec![255; w * h], w, h, pad, scale);
                    let fast = Raster::solid_rectangle(w, h, pad, scale);
                    assert_eq!(
                        fast.alpha, expected.alpha,
                        "{w}x{h} scale={scale} pad={pad}"
                    );
                    assert_eq!(fast.compose(), reference_compose(&expected));
                }
            }
        }
    }

    #[test]
    fn cropped_shadow_has_identical_global_pixels_and_empty_field_is_skipped() {
        let (w, h, key) = (96, 70, 0x010203);
        let mut pixels = vec![key; w * h];
        for y in 30..45 {
            for x in 40..60 {
                if (x + y) % 3 != 0 {
                    pixels[y * w + x] = 0xeeeeee;
                }
            }
        }
        let crop = crop_pixels(&pixels, w, h, key).unwrap();
        assert!(crop.width < w && crop.height < h);
        let mask: Vec<_> = pixels.iter().map(|&p| u8::from(p != key) * 255).collect();
        for scale in [1, 2, 4] {
            let full = Raster::build(mask.clone(), w, h, 16 * scale, scale);
            let small = Raster::build(
                crop.mask.clone(),
                crop.width,
                crop.height,
                16 * scale,
                scale,
            );
            let a = full.compose();
            let b = small.compose();
            for y in 0..full.height {
                for x in 0..full.width {
                    let expected = if x >= crop.left
                        && y >= crop.top
                        && x - crop.left < small.width
                        && y - crop.top < small.height
                    {
                        b[(y - crop.top) * small.width + x - crop.left]
                    } else {
                        0
                    };
                    assert_eq!(a[y * full.width + x], expected);
                }
            }
        }
        assert!(crop_pixels(&vec![key; w * h], w, h, key).is_none());
    }

    #[test]
    fn shadow_is_soft_outside_shape_and_has_clear_padding() {
        let mut mask = vec![0; 64 * 48];
        for y in 16..32 {
            for x in 20..44 {
                mask[y * 64 + x] = 255;
            }
        }
        let raster = Raster::build(mask, 64, 48, 16, 1);
        let y = 16 + 24;
        let near = raster.alpha[y * raster.width + 16 + 45];
        let farther = raster.alpha[y * raster.width + 16 + 49];
        assert!(near > farther && farther > 0);
        assert_eq!(raster.alpha[0], 0);
        assert!(raster.alpha.iter().any(|&a| a > 0 && a < 255));
    }
    #[test]
    fn composition_is_premultiplied_and_never_opaque() {
        let raster = Raster::build(vec![255; 16 * 16], 16, 16, 16, 1);
        for p in raster.compose() {
            let a = p >> 24;
            assert!(a < 255);
            assert_eq!(
                p & 0x00ffffff,
                0,
                "only black shadow, no white or colored light"
            );
        }
        let empty = Raster::build(vec![0; 16 * 16], 16, 16, 16, 1);
        assert!(empty.compose().iter().all(|&p| p == 0));
    }
}
