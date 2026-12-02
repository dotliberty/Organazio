//! Read-only local probes and coordination of the soft alpha-only shadow.
use super::*;
use crate::backdrop::{sample_points, Contrast, Mode};

#[link(name = "user32")]
extern "system" {
    fn GetDC(hwnd: Hwnd) -> Handle;
    fn ReleaseDC(hwnd: Hwnd, dc: Handle) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
}
#[link(name = "gdi32")]
extern "system" {
    fn GetPixel(dc: Handle, x: i32, y: i32) -> u32;
}

#[derive(Default)]
pub(super) struct NativeBackdrop {
    states: BTreeMap<usize, Contrast>,
    last: Option<Instant>,
    cursor: usize,
    shadow: shadow::NativeShadow,
    active: bool,
}

impl NativeBackdrop {
    pub(super) fn sync(&self, root: Hwnd) {
        if self.active {
            self.shadow.follow(root);
        } else {
            self.shadow.hide();
        }
    }
    pub(super) fn hide(&mut self) {
        self.active = false;
        self.shadow.hide();
    }

    pub(super) fn sample(&mut self, root: Hwnd, targets: &[Hwnd], enabled: bool) {
        unsafe {
            if !enabled || root.is_null() || IsWindowVisible(root) == 0 {
                self.hide();
                return;
            }
            self.active = true;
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
                    let mut rect = Rect::default();
                    (IsWindowVisible(hwnd) != 0
                        && GetWindowRect(hwnd, &mut rect) != 0
                        && rect.width() > 0
                        && rect.height() > 0)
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
            if !dc.is_null() {
                let started = Instant::now();
                let clearance = shadow::padding(root) as i32;
                for index in 0..rects.len() {
                    let offset = (self.cursor + index) % rects.len();
                    let (hwnd, rect) = rects[offset];
                    let colors: Vec<_> = sample_points(rect, &own, bounds, clearance)
                        .into_iter()
                        .take(8)
                        .map(|(x, y)| GetPixel(dc, x, y))
                        .collect();
                    self.states
                        .entry(hwnd as usize)
                        .or_default()
                        .observe(&colors);
                    if started.elapsed() > std::time::Duration::from_millis(12) {
                        self.cursor = (offset + 1) % rects.len();
                        break;
                    }
                }
                ReleaseDC(null_mut(), dc);
            }
            self.states
                .retain(|h, _| rects.iter().any(|(hwnd, _)| *hwnd as usize == *h));
            let elements: Vec<_> = rects
                .iter()
                .map(|(hwnd, r)| {
                    (
                        *r,
                        self.states
                            .get(&(*hwnd as usize))
                            .map_or(Mode::Mixed, Contrast::mode),
                    )
                })
                .collect();
            self.shadow.refresh(root, &elements);
        }
    }
}
