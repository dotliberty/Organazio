//! Per-pixel alpha surface containing only the blurred shadow, below our UI.
use super::*;
use crate::shadow::Raster;
use std::sync::mpsc::{self, Receiver};

#[repr(C)]
struct Size {
    x: i32,
    y: i32,
}
#[repr(C)]
struct Blend {
    operation: u8,
    flags: u8,
    opacity: u8,
    format: u8,
}
#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: Hwnd, dc: Handle, flags: u32) -> i32;
    fn GetLayeredWindowAttributes(
        hwnd: Hwnd,
        key: *mut u32,
        alpha: *mut u8,
        flags: *mut u32,
    ) -> i32;
    fn UpdateLayeredWindow(
        hwnd: Hwnd,
        destination: Handle,
        position: *const Point,
        size: *const Size,
        source: Handle,
        origin: *const Point,
        key: u32,
        blend: *const Blend,
        flags: u32,
    ) -> i32;
}
#[link(name = "gdi32")]
extern "system" {
    fn GdiFlush() -> i32;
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
    pixels: *mut u32,
    count: usize,
}
impl Surface {
    fn new(width: usize, height: usize) -> Option<Self> {
        if width == 0 || height == 0 || width.checked_mul(height)? > 4_000_000 {
            return None;
        }
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info = [0u32; 11];
            info[0] = 40;
            info[1] = width as u32;
            info[2] = (-(height as i32)) as u32;
            info[3] = 1 | (32 << 16);
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(dc, info.as_ptr(), 0, &mut pixels, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                previous: SelectObject(dc, bitmap),
                pixels: pixels.cast(),
                count: width * height,
            })
        }
    }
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

pub(super) fn padding(root: Hwnd) -> usize {
    let scale = ((unsafe { GetDpiForWindow(root) }.max(96) as usize + 48) / 96).clamp(1, 4);
    scale * 16
}

#[derive(Clone, PartialEq, Eq)]
struct Geometry {
    width: usize,
    height: usize,
    pad: usize,
}
#[derive(Default)]
pub(super) struct NativeShadow {
    hwnd: Hwnd,
    geometry: Option<Geometry>,
    raster: Option<Raster>,
    pending: Option<Receiver<(Geometry, Raster)>>,
    last_refresh: Option<Instant>,
    hash: Option<u64>,
    uploaded: bool,
    enabled: bool,
    capture_dirty: bool,
    paint_dirty: bool,
}

unsafe extern "system" fn procedure(hwnd: Hwnd, message: u32, w: usize, l: isize) -> isize {
    if message == 0x84 {
        return -1;
    } // Never intercept pointer input.
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

impl NativeShadow {
    #[cfg(test)]
    pub(super) fn finish_pending_for_test(&mut self, root: Hwnd) -> Hwnd {
        let (geometry, raster) = self
            .pending
            .take()
            .expect("ожидается расчёт маски")
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("маска рассчитана без polling");
        assert!(self.geometry.as_ref() == Some(&geometry));
        let pixels = raster.compose();
        let covered = pixels.iter().filter(|&&p| p >> 24 != 0).count();
        assert!(covered > 0, "тень не должна быть пустой");
        assert!(
            covered < pixels.len() / 2,
            "тень следует содержимому, а не всему прямоугольнику MagicPlace"
        );
        assert_eq!(pixels[0] >> 24, 0);
        self.raster = Some(raster);
        self.paint_dirty = true;
        self.last_refresh = None;
        self.refresh(root, true);
        assert!(self.uploaded && !self.hwnd.is_null());
        self.hwnd
    }

    pub(super) fn invalidate(&mut self) {
        self.capture_dirty = true;
    }

    pub(super) fn disable(&mut self) {
        self.enabled = false;
        self.hide();
    }
    pub(super) fn hide(&self) {
        if !self.hwnd.is_null() {
            unsafe {
                ShowWindow(self.hwnd, 0);
            }
        }
    }

    pub(super) fn follow(&self, root: Hwnd) {
        if self.hwnd.is_null() {
            return;
        }
        if !self.enabled || self.raster.is_none() || !self.uploaded {
            self.hide();
            return;
        }
        unsafe {
            if root.is_null() || IsWindowVisible(root) == 0 {
                self.hide();
                return;
            }
            let mut rect = Rect::default();
            if GetWindowRect(root, &mut rect) == 0 {
                self.hide();
                return;
            }
            if self.geometry.as_ref().is_none_or(|g| {
                g.width != rect.width() as usize || g.height != rect.height() as usize
            }) {
                self.hide();
                return;
            }
            let pad = padding(root) as i32;
            let topmost = window_style(root, -20) & 8 != 0;
            if (window_style(self.hwnd, -20) & 8 != 0) != topmost {
                SetWindowPos(
                    self.hwnd,
                    if topmost {
                        -1isize as Handle
                    } else {
                        -2isize as Handle
                    },
                    0,
                    0,
                    0,
                    0,
                    0x13,
                );
            }
            // Only our shadow is repositioned. It stays immediately below the UI.
            SetWindowPos(
                self.hwnd,
                root,
                rect.left - pad,
                rect.top - pad,
                rect.width() + 2 * pad,
                rect.height() + 2 * pad,
                0x10 | 0x40,
            );
        }
    }

    pub(super) fn refresh(&mut self, root: Hwnd, enabled: bool) {
        unsafe {
            self.enabled = enabled;
            if !enabled || root.is_null() || IsWindowVisible(root) == 0 {
                self.hide();
                return;
            }
            if self
                .last_refresh
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(250))
            {
                return;
            }
            self.last_refresh = Some(Instant::now());
            let mut rect = Rect::default();
            if GetWindowRect(root, &mut rect) == 0 || rect.width() <= 0 || rect.height() <= 0 {
                self.hide();
                return;
            }
            let geometry = Geometry {
                width: rect.width() as usize,
                height: rect.height() as usize,
                pad: padding(root),
            };
            if self.geometry.as_ref() != Some(&geometry) {
                self.geometry = Some(geometry.clone());
                self.raster = None;
                self.hash = None;
                self.capture_dirty = true;
                self.uploaded = false;
                self.hide();
            }
            let result = self.pending.as_ref().map(|rx| rx.try_recv());
            if matches!(result, Some(Err(mpsc::TryRecvError::Disconnected))) {
                self.pending = None;
                self.hash = None;
                self.capture_dirty = true;
            }
            if let Some(Ok(result)) = result {
                self.pending = None;
                if result.0 == geometry {
                    self.raster = Some(result.1);
                    self.paint_dirty = true;
                }
            }
            if self.pending.is_none() && self.capture_dirty {
                if let Some(surface) = Surface::new(geometry.width, geometry.height) {
                    let mut key = 0;
                    let mut opacity = 0;
                    let mut flags = 0;
                    if PrintWindow(root, surface.dc, 0) != 0 {
                        GdiFlush();
                        let transparent =
                            GetLayeredWindowAttributes(root, &mut key, &mut opacity, &mut flags)
                                != 0
                                && flags & 1 != 0;
                        if window_style(root, -20) & 0x80000 != 0 && !transparent {
                            self.hide();
                            return;
                        }
                        let rgb = ((key & 255) << 16) | (key & 0xff00) | ((key >> 16) & 255);
                        let source = std::slice::from_raw_parts(surface.pixels, surface.count);
                        let mask: Vec<_> = source
                            .iter()
                            .map(|p| u8::from(!transparent || p & 0xffffff != rgb) * 255)
                            .collect();
                        let hash = mask.iter().fold(0xcbf29ce484222325u64, |h, &p| {
                            (h ^ u64::from(p)).wrapping_mul(0x100000001b3)
                        });
                        self.capture_dirty = false;
                        if self.hash != Some(hash) {
                            let (tx, rx) = mpsc::channel();
                            let work = geometry.clone();
                            if std::thread::Builder::new()
                                .name("organazio-shadow".into())
                                .spawn(move || {
                                    let raster = Raster::build(
                                        mask,
                                        work.width,
                                        work.height,
                                        work.pad,
                                        work.pad / 16,
                                    );
                                    let _ = tx.send((work, raster));
                                })
                                .is_ok()
                            {
                                self.pending = Some(rx);
                                self.hash = Some(hash);
                            } else {
                                self.capture_dirty = true;
                            }
                        }
                    }
                }
            }
            if let Some(raster) = &self.raster {
                if self.paint_dirty || !self.uploaded {
                    if self.hwnd.is_null() {
                        let name = wide("Organazio.SoftShadow");
                        if let Ok(instance) = register_ui_class(&name, procedure) {
                            self.hwnd = CreateWindowExW(
                                0x80000 | 0x20 | 0x80 | 0x08000000,
                                name.as_ptr(),
                                wide("").as_ptr(),
                                0x80000000,
                                0,
                                0,
                                1,
                                1,
                                null_mut(),
                                null_mut(),
                                instance,
                                null_mut(),
                            );
                        }
                    }
                    if !self.hwnd.is_null() {
                        if let Some(surface) = Surface::new(raster.width, raster.height) {
                            let pixels = raster.compose();
                            std::ptr::copy_nonoverlapping(
                                pixels.as_ptr(),
                                surface.pixels,
                                pixels.len(),
                            );
                            let position = Point {
                                x: rect.left - geometry.pad as i32,
                                y: rect.top - geometry.pad as i32,
                            };
                            let size = Size {
                                x: raster.width as i32,
                                y: raster.height as i32,
                            };
                            let blend = Blend {
                                operation: 0,
                                flags: 0,
                                opacity: 255,
                                format: 1,
                            };
                            if UpdateLayeredWindow(
                                self.hwnd,
                                null_mut(),
                                &position,
                                &size,
                                surface.dc,
                                &Point::default(),
                                0,
                                &blend,
                                2,
                            ) != 0
                            {
                                self.paint_dirty = false;
                                self.uploaded = true;
                            }
                        }
                    }
                }
                self.follow(root);
            }
        }
    }
}
impl Drop for NativeShadow {
    fn drop(&mut self) {
        if !self.hwnd.is_null() {
            unsafe {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shadow_cache_is_event_driven_and_disabled_ui_is_not_captured() {
        let mut shadow = NativeShadow::default();
        assert!(!shadow.capture_dirty);
        shadow.invalidate();
        assert!(shadow.capture_dirty);
        shadow.refresh(null_mut(), false);
        assert!(shadow.last_refresh.is_none());
        assert!(shadow.pending.is_none());
        assert!(!shadow.enabled);
    }
    #[test]
    #[ignore = "native hidden alpha upload, no desktop capture or activation"]
    fn native_soft_shadow_alpha_upload() {
        unsafe {
            let foreground = GetForegroundWindow();
            let name = wide("Organazio.SoftShadow.Test");
            let instance = register_ui_class(&name, procedure).unwrap();
            let mut window = NativeShadow::default();
            let hwnd = CreateWindowExW(
                0x80000 | 0x20 | 0x80 | 0x08000000,
                name.as_ptr(),
                wide("").as_ptr(),
                0x80000000,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            window.hwnd = hwnd;
            assert!(!window.hwnd.is_null());
            let raster = Raster::build(vec![255; 16 * 16], 16, 16, 16, 1);
            let surface = Surface::new(raster.width, raster.height).unwrap();
            let pixels = raster.compose();
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), surface.pixels, pixels.len());
            let size = Size {
                x: raster.width as i32,
                y: raster.height as i32,
            };
            let blend = Blend {
                operation: 0,
                flags: 0,
                opacity: 255,
                format: 1,
            };
            assert_ne!(
                UpdateLayeredWindow(
                    window.hwnd,
                    null_mut(),
                    &Point::default(),
                    &size,
                    surface.dc,
                    &Point::default(),
                    0,
                    &blend,
                    2
                ),
                0
            );
            assert_eq!(
                window_style(window.hwnd, -20) & (0x80000 | 0x20 | 0x80 | 0x08000000),
                0x80000 | 0x20 | 0x80 | 0x08000000
            );
            assert_eq!(IsWindowVisible(window.hwnd), 0);
            assert_eq!(GetForegroundWindow(), foreground);
        }
    }
}
