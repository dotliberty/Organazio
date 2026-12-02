//! Small, read-only screen probes and shared, non-blurred contrast decoration.
use super::*;
use crate::backdrop::{sample_points, Contrast, Mode};

#[derive(Clone, Copy)]
pub(super) struct Style {
    pub mode: Mode,
    pub system: bool,
}

#[link(name = "user32")]
extern "system" {
    fn GetDC(hwnd: Hwnd) -> Handle;
    fn ReleaseDC(hwnd: Hwnd, dc: Handle) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    #[cfg(feature = "setup")]
    fn DrawStateW(
        dc: Handle,
        brush: Handle,
        callback: *const c_void,
        data: isize,
        parameter: usize,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    #[cfg(feature = "setup")]
    fn DrawIconEx(
        dc: Handle,
        x: i32,
        y: i32,
        icon: Handle,
        w: i32,
        h: i32,
        step: u32,
        brush: Handle,
        flags: u32,
    ) -> i32;
}
#[link(name = "gdi32")]
extern "system" {
    fn GetPixel(dc: Handle, x: i32, y: i32) -> u32;
    #[cfg(feature = "setup")]
    fn OffsetRgn(region: Handle, x: i32, y: i32) -> i32;
    #[cfg(feature = "setup")]
    fn FillRgn(dc: Handle, region: Handle, brush: Handle) -> i32;
    #[cfg(feature = "setup")]
    fn FrameRgn(dc: Handle, region: Handle, brush: Handle, w: i32, h: i32) -> i32;
}

#[derive(Default)]
pub(super) struct NativeBackdrop {
    states: BTreeMap<usize, Contrast>,
    last: Option<Instant>,
    cursor: usize,
}

impl NativeBackdrop {
    pub(super) fn mode(&self, hwnd: Hwnd) -> Mode {
        self.states
            .get(&(hwnd as usize))
            .map_or(Mode::Mixed, Contrast::mode)
    }

    pub(super) fn sample(&mut self, root: Hwnd, targets: &[Hwnd], enabled: bool) {
        // SAFETY: all HWND queries are read-only; only caller-owned targets are
        // invalidated. No pixels or screenshots are persisted or transmitted.
        unsafe {
            if !enabled || root.is_null() || IsWindowVisible(root) == 0 {
                return;
            }
            if self
                .last
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(250))
            {
                return;
            }
            self.last = Some(Instant::now());
            let rects: Vec<_> = targets
                .iter()
                .filter_map(|&hwnd| {
                    if IsWindowVisible(hwnd) == 0 {
                        return None;
                    }
                    let mut rect = Rect::default();
                    (GetWindowRect(hwnd, &mut rect) != 0 && rect.width() > 0 && rect.height() > 0)
                        .then_some((hwnd, rect))
                })
                .collect();
            let own: Vec<_> = rects.iter().map(|(_, r)| *r).collect();
            let bounds = Rect {
                left: GetSystemMetrics(76),
                top: GetSystemMetrics(77),
                right: GetSystemMetrics(76) + GetSystemMetrics(78),
                bottom: GetSystemMetrics(77) + GetSystemMetrics(79),
            };
            let dc = GetDC(null_mut());
            if dc.is_null() {
                return;
            }
            let started = Instant::now();
            for index in 0..rects.len() {
                let offset = (self.cursor + index) % rects.len();
                let (hwnd, rect) = rects[offset];
                let colors: Vec<_> = sample_points(rect, &own, bounds)
                    .into_iter()
                    .take(8)
                    .map(|(x, y)| GetPixel(dc, x, y))
                    .collect();
                if self
                    .states
                    .entry(hwnd as usize)
                    .or_default()
                    .observe(&colors)
                {
                    InvalidateRect(hwnd, null(), 1);
                    InvalidateRect(root, null(), 1);
                }
                if started.elapsed() > std::time::Duration::from_millis(12) {
                    self.cursor = (offset + 1) % rects.len();
                    break;
                }
            }
            self.states
                .retain(|hwnd, _| rects.iter().any(|(h, _)| *h as usize == *hwnd));
            ReleaseDC(null_mut(), dc);
        }
    }
}

#[cfg(feature = "setup")]
pub(super) unsafe fn region(dc: Handle, shape: Handle, fill: u32, border: u32, style: Style) {
    unsafe {
        let body = CreateSolidBrush(fill);
        let edge = CreateSolidBrush(border);
        if !body.is_null() && !edge.is_null() {
            if !style.system && style.mode != Mode::Halo {
                let shadow = CreateSolidBrush(0);
                if !shadow.is_null() {
                    OffsetRgn(shape, 2, 2);
                    FillRgn(dc, shape, shadow);
                    OffsetRgn(shape, -2, -2);
                    DeleteObject(shadow);
                }
            }
            FillRgn(dc, shape, body);
            if !style.system && style.mode != Mode::Shadow {
                let outer = CreateSolidBrush(if style.mode == Mode::Mixed {
                    0
                } else {
                    0xffffff
                });
                let inner = CreateSolidBrush(if style.mode == Mode::Mixed {
                    0xffffff
                } else {
                    border
                });
                if !outer.is_null() && !inner.is_null() {
                    FrameRgn(dc, shape, outer, 3, 3);
                    FrameRgn(dc, shape, inner, 1, 1);
                }
                for brush in [outer, inner] {
                    if !brush.is_null() {
                        DeleteObject(brush);
                    }
                }
            } else {
                FrameRgn(dc, shape, edge, 1, 1);
            }
        }
        for brush in [body, edge] {
            if !brush.is_null() {
                DeleteObject(brush);
            }
        }
    }
}

pub(super) unsafe fn frame(dc: Handle, rect: Rect, radius: i32, color: u32, style: Style) {
    unsafe {
        let saved = SaveDC(dc);
        if !style.system {
            for (margin, ink) in layers(style.mode) {
                let expanded = Rect {
                    left: rect.left - margin,
                    top: rect.top - margin,
                    right: rect.right + margin,
                    bottom: rect.bottom + margin,
                };
                rounded_frame(dc, expanded, ink, radius);
            }
        }
        rounded_frame(dc, rect, color, radius);
        RestoreDC(dc, saved);
    }
}

pub(super) fn layers(mode: Mode) -> [(i32, u32); 2] {
    match mode {
        Mode::Halo => [(2, 0xffffff), (1, 0)],
        Mode::Shadow => [(2, 0), (1, 0xffffff)],
        Mode::Mixed => [(3, 0), (1, 0xffffff)],
    }
}

unsafe fn round(dc: Handle, rect: Rect, radius: i32, fill: u32, border: u32) {
    unsafe {
        SelectObject(dc, GetStockObject(18));
        SelectObject(dc, GetStockObject(19));
        SetDCBrushColor(dc, fill);
        SetDCPenColor(dc, border);
        RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            radius,
            radius,
        );
    }
}

pub(super) unsafe fn rounded(
    dc: Handle,
    rect: Rect,
    radius: i32,
    fill: u32,
    border: u32,
    style: Style,
) {
    unsafe {
        let saved = SaveDC(dc);
        let mode = style.mode;
        if style.system {
            round(dc, rect, radius, fill, border);
        } else {
            let margin = 3.min((rect.width().min(rect.height()) / 8).max(1));
            let body = Rect {
                left: rect.left + margin,
                top: rect.top + margin,
                right: rect.right - margin,
                bottom: rect.bottom - margin,
            };
            if mode != Mode::Halo {
                let shadow = Rect {
                    left: body.left + 2,
                    top: body.top + 2,
                    right: body.right + 2,
                    bottom: body.bottom + 2,
                };
                round(dc, shadow, radius, 0, 0);
            }
            if mode != Mode::Shadow {
                let halo = Rect {
                    left: body.left - 2,
                    top: body.top - 2,
                    right: body.right + 2,
                    bottom: body.bottom + 2,
                };
                round(dc, halo, radius, 0xffffff, 0xffffff);
            }
            round(dc, body, radius, fill, border);
        }
        RestoreDC(dc, saved);
    }
}

#[cfg(feature = "setup")]
pub(super) unsafe fn text(
    dc: Handle,
    title: &str,
    rect: Rect,
    font: Handle,
    color: u32,
    flags: u32,
    style: Style,
) {
    unsafe {
        let mode = style.mode;
        if !style.system {
            // Text already supplies one contrast color. A single opposite
            // stroke keeps small glyphs readable instead of making them hollow.
            let bright = crate::backdrop::brightness(color) >= 128;
            let ink = if bright { 0 } else { 0xffffff };
            let radius = if (mode == Mode::Halo && bright) || (mode == Mode::Shadow && !bright) {
                1
            } else {
                2
            };
            {
                let bias = i32::from(mode == Mode::Shadow && bright);
                for (dx, dy) in [
                    (-radius, 0),
                    (radius, 0),
                    (0, -radius),
                    (0, radius),
                    (-radius, -radius),
                    (radius, -radius),
                    (-radius, radius),
                    (radius, radius),
                ] {
                    let shifted = Rect {
                        left: rect.left + dx + bias,
                        top: rect.top + dy + bias,
                        right: rect.right + dx + bias,
                        bottom: rect.bottom + dy + bias,
                    };
                    paint_text(dc, title, shifted, font, ink, flags);
                }
            }
        }
        paint_text(dc, title, rect, font, color, flags);
    }
}

#[cfg(feature = "setup")]
pub(super) unsafe fn icon(dc: Handle, icon: Handle, rect: Rect, style: Style) {
    unsafe {
        let saved = SaveDC(dc);
        let side = rect.width().min(rect.height()) - 8;
        if side > 0 {
            let x = rect.left + (rect.width() - side) / 2;
            let y = rect.top + (rect.height() - side) / 2;
            if !style.system {
                for (radius, color) in layers(style.mode) {
                    let brush = CreateSolidBrush(color);
                    if brush.is_null() {
                        continue;
                    }
                    for (dx, dy) in [
                        (-radius, 0),
                        (radius, 0),
                        (0, -radius),
                        (0, radius),
                        (-radius, -radius),
                        (radius, -radius),
                        (-radius, radius),
                        (radius, radius),
                    ] {
                        DrawStateW(
                            dc,
                            brush,
                            null(),
                            icon as isize,
                            0,
                            x + dx,
                            y + dy,
                            side,
                            side,
                            0x83,
                        );
                    }
                    DeleteObject(brush);
                }
            }
            DrawIconEx(dc, x, y, icon, side, side, 0, null_mut(), 3);
        }
        RestoreDC(dc, saved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(dc: Handle) -> Handle;
        fn CreateDIBSection(
            dc: Handle,
            info: *const u32,
            usage: u32,
            pixels: *mut Handle,
            section: Handle,
            offset: u32,
        ) -> Handle;
        fn DeleteDC(dc: Handle) -> i32;
    }

    struct Surface {
        dc: Handle,
        bitmap: Handle,
        previous: Handle,
    }

    #[test]
    fn disabled_or_absent_ui_never_starts_screen_sampling() {
        let mut sampler = NativeBackdrop::default();
        sampler.sample(null_mut(), &[], true);
        sampler.sample(null_mut(), &[], false);
        assert!(sampler.last.is_none());
        assert!(sampler.states.is_empty());
        assert_eq!(sampler.mode(null_mut()), Mode::Mixed);
    }
    impl Drop for Surface {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.dc, self.previous);
                DeleteObject(self.bitmap);
                DeleteDC(self.dc);
            }
        }
    }
    #[test]
    #[ignore = "native in-memory decoration, no screen capture or system changes"]
    fn native_backdrop_decoration() {
        // SAFETY: this test paints only its owned bitmap using synthetic colors.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut info = [0u32; 11];
            info[0] = 40;
            info[1] = 160;
            info[2] = 90;
            info[3] = 1 | (32 << 16);
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, info.as_ptr(), 0, &mut bits, null_mut(), 0);
            assert!(!dc.is_null() && !bitmap.is_null());
            let surface = Surface {
                dc,
                bitmap,
                previous: SelectObject(dc, bitmap),
            };
            let canvas = Rect {
                left: 0,
                top: 0,
                right: 160,
                bottom: 90,
            };
            let shape = Rect {
                left: 10,
                top: 10,
                right: 150,
                bottom: 80,
            };
            for mode in [Mode::Halo, Mode::Shadow, Mode::Mixed] {
                let brush = CreateSolidBrush(if mode == Mode::Shadow { 0xffffff } else { 0 });
                FillRect(dc, &canvas, brush);
                DeleteObject(brush);
                rounded(
                    dc,
                    shape,
                    10,
                    0x303030,
                    0x808080,
                    Style {
                        mode,
                        system: false,
                    },
                );
                assert_eq!(GetPixel(dc, 80, 40), 0x303030);
                if mode == Mode::Shadow {
                    assert_eq!(GetPixel(dc, 80, 78), 0);
                } else {
                    assert_eq!(GetPixel(dc, 80, 11), 0xffffff);
                }
            }
            rounded(
                dc,
                shape,
                10,
                0,
                0xffffff,
                Style {
                    mode: Mode::Halo,
                    system: true,
                },
            );
            assert_eq!(GetPixel(dc, 80, 10), 0xffffff);
            assert_eq!(GetPixel(dc, 80, 40), 0);
            #[cfg(feature = "setup")]
            {
                let font = ui_font("Segoe UI", 19, 400, 96);
                for mode in [Mode::Halo, Mode::Shadow, Mode::Mixed] {
                    let brush = CreateSolidBrush(if mode == Mode::Shadow { 0xffffff } else { 0 });
                    FillRect(dc, &canvas, brush);
                    DeleteObject(brush);
                    text(
                        dc,
                        "Aa",
                        Rect {
                            left: 20,
                            top: 15,
                            right: 140,
                            bottom: 75,
                        },
                        font,
                        0xffffff,
                        0x4,
                        Style {
                            mode,
                            system: false,
                        },
                    );
                    let mut monochrome_ink = 0;
                    for y in 15..75 {
                        for x in 15..145 {
                            let pixel = GetPixel(dc, x, y);
                            assert_eq!(
                                pixel & 255,
                                (pixel >> 8) & 255,
                                "no ClearType color fringes"
                            );
                            assert_eq!(
                                pixel & 255,
                                (pixel >> 16) & 255,
                                "no ClearType color fringes"
                            );
                            if pixel != 0 && pixel != 0xffffff {
                                monochrome_ink += 1;
                            }
                        }
                    }
                    assert!(monochrome_ink > 10);
                }
                SelectObject(dc, GetStockObject(13));
                DeleteObject(font);
            }
            drop(surface);
        }
    }
}
