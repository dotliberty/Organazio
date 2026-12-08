//! Готовая alpha-тень до показа своего UI; без worker и ожидания service-таймера.
use super::*;
use crate::shadow::{crop_pixels, Raster};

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
    fn SetViewportOrgEx(dc: Handle, x: i32, y: i32, old: *mut Point) -> i32;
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
        // SAFETY: собственные DC/DIB; размеры проверены, lifetime ограничен RAII.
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
    width: i32,
    height: i32,
    region: Rect,
    pad: usize,
    key: Option<u32>,
}

#[derive(Default)]
pub(super) struct NativeShadow {
    hwnd: Hwnd,
    geometry: Option<Geometry>,
    raster: Option<Raster>,
    origin: (i32, i32),
    signature: Option<(u64, usize, usize, i32, i32)>,
    uploaded: bool,
    enabled: bool,
    capture_dirty: bool,
    #[cfg(test)]
    builds: usize,
    #[cfg(test)]
    captures: usize,
}

unsafe extern "system" fn procedure(hwnd: Hwnd, message: u32, w: usize, l: isize) -> isize {
    if message == 0x84 {
        return -1;
    }
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

impl NativeShadow {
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
        let Some(raster) = &self.raster else {
            self.hide();
            return;
        };
        if self.hwnd.is_null() || !self.enabled || !self.uploaded {
            self.hide();
            return;
        }
        unsafe {
            let mut rect = Rect::default();
            if root.is_null()
                || IsWindowVisible(root) == 0
                || GetWindowRect(root, &mut rect) == 0
                || self
                    .geometry
                    .as_ref()
                    .is_none_or(|g| g.width != rect.width() || g.height != rect.height())
            {
                self.hide();
                return;
            }
            let pad = self.geometry.as_ref().unwrap().pad as i32;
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
            SetWindowPos(
                self.hwnd,
                root,
                rect.left + self.origin.0 - pad,
                rect.top + self.origin.1 - pad,
                raster.width as i32,
                raster.height as i32,
                0x10 | 0x40,
            );
        }
    }

    pub(super) fn prepare(&mut self, root: Hwnd, enabled: bool) -> bool {
        self.prepare_region(root, enabled, None)
    }

    pub(super) fn prepare_region(
        &mut self,
        root: Hwnd,
        enabled: bool,
        region: Option<Rect>,
    ) -> bool {
        self.enabled = enabled;
        if !enabled || root.is_null() {
            self.hide();
            return false;
        }
        let started = Instant::now();
        // SAFETY: печать только собственного root; DC и маски принадлежат этому вызову.
        unsafe {
            let mut rect = Rect::default();
            if GetWindowRect(root, &mut rect) == 0 || rect.width() <= 0 || rect.height() <= 0 {
                self.hide();
                return false;
            }
            let (mut key, mut alpha, mut flags) = (0, 0, 0);
            let layered = window_style(root, -20) & 0x80000 != 0;
            let color_key = GetLayeredWindowAttributes(root, &mut key, &mut alpha, &mut flags) != 0
                && flags & 1 != 0;
            if layered && !color_key {
                self.hide();
                return false;
            }
            let whole = Rect {
                left: 0,
                top: 0,
                right: rect.width(),
                bottom: rect.height(),
            };
            let mut region = if color_key {
                region.unwrap_or(whole)
            } else {
                whole
            };
            region.left = region.left.clamp(0, whole.right);
            region.right = region.right.clamp(region.left, whole.right);
            region.top = region.top.clamp(0, whole.bottom);
            region.bottom = region.bottom.clamp(region.top, whole.bottom);
            let geometry = Geometry {
                width: whole.right,
                height: whole.bottom,
                region,
                pad: padding(root),
                key: color_key.then_some(key),
            };
            if self.geometry.as_ref() == Some(&geometry) && !self.capture_dirty && self.uploaded {
                return true;
            }
            if self.geometry.as_ref() != Some(&geometry) {
                self.geometry = Some(geometry.clone());
                self.signature = None;
                self.capture_dirty = true;
                self.uploaded = false;
                self.hide();
            }
            let (signature, raster) = if color_key {
                let Some(surface) = Surface::new(region.width() as usize, region.height() as usize)
                else {
                    self.hide();
                    return false;
                };
                #[cfg(test)]
                {
                    self.captures += 1;
                }
                SetDCBrushColor(surface.dc, key);
                FillRect(
                    surface.dc,
                    &Rect {
                        left: 0,
                        top: 0,
                        right: region.width(),
                        bottom: region.height(),
                    },
                    GetStockObject(18),
                );
                SetViewportOrgEx(surface.dc, -region.left, -region.top, null_mut());
                SendMessageW(root, 0x0317, surface.dc as usize, 0x001e);
                GdiFlush();
                let rgb = ((key & 255) << 16) | (key & 0xff00) | ((key >> 16) & 255);
                let pixels = std::slice::from_raw_parts(surface.pixels, surface.count);
                let Some(crop) = crop_pixels(
                    pixels,
                    region.width() as usize,
                    region.height() as usize,
                    rgb,
                ) else {
                    self.raster = None;
                    self.signature = None;
                    self.capture_dirty = false;
                    self.uploaded = true;
                    self.hide();
                    return true;
                };
                let x = region.left + crop.left as i32;
                let y = region.top + crop.top as i32;
                let hash = crop.mask.iter().fold(0xcbf29ce484222325u64, |h, &p| {
                    (h ^ u64::from(p)).wrapping_mul(0x100000001b3)
                });
                let signature = (hash, crop.width, crop.height, x, y);
                if self.signature == Some(signature) && self.uploaded {
                    self.capture_dirty = false;
                    return true;
                }
                (
                    signature,
                    Raster::build(
                        crop.mask,
                        crop.width,
                        crop.height,
                        geometry.pad,
                        geometry.pad / 16,
                    ),
                )
            } else {
                if (whole.right as usize + 2 * geometry.pad)
                    .checked_mul(whole.bottom as usize + 2 * geometry.pad)
                    .is_none_or(|pixels| pixels > 4_000_000)
                {
                    self.hide();
                    return false;
                }
                let signature = (u64::MAX, whole.right as usize, whole.bottom as usize, 0, 0);
                if self.signature == Some(signature) && self.uploaded {
                    self.capture_dirty = false;
                    return true;
                }
                (
                    signature,
                    Raster::solid_rectangle(
                        whole.right as usize,
                        whole.bottom as usize,
                        geometry.pad,
                        geometry.pad / 16,
                    ),
                )
            };
            #[cfg(test)]
            {
                self.builds += 1;
            }
            self.uploaded = false;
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
            let Some(surface) = Surface::new(raster.width, raster.height) else {
                self.hide();
                return false;
            };
            if self.hwnd.is_null() {
                return false;
            }
            let pixels = raster.compose();
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), surface.pixels, pixels.len());
            let position = Point {
                x: rect.left + signature.3 - geometry.pad as i32,
                y: rect.top + signature.4 - geometry.pad as i32,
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
            ) == 0
            {
                self.hide();
                return false;
            }
            self.origin = (signature.3, signature.4);
            self.signature = Some(signature);
            self.raster = Some(raster);
            self.uploaded = true;
            self.capture_dirty = false;
            #[cfg(debug_assertions)]
            eprintln!(
                "Organazio: shadow prepared us={} root={}x{} capture={}x{} raster={}x{}",
                started.elapsed().as_micros(),
                whole.right,
                whole.bottom,
                region.width(),
                region.height(),
                size.x,
                size.y
            );
            #[cfg(not(debug_assertions))]
            let _ = started;
            true
        }
    }

    pub(super) fn refresh(&mut self, root: Hwnd, enabled: bool) {
        if !enabled || root.is_null() || unsafe { IsWindowVisible(root) } == 0 {
            self.enabled = enabled;
            self.hide();
            return;
        }
        if self.prepare(root, enabled) {
            self.follow(root);
        }
    }

    #[cfg(test)]
    pub(super) fn work_for_test(&self) -> (usize, usize) {
        (self.captures, self.builds)
    }

    #[cfg(test)]
    pub(super) fn ready_for_test(&self) -> Hwnd {
        assert!(self.uploaded && !self.hwnd.is_null());
        let pixels = self.raster.as_ref().unwrap().compose();
        assert!(pixels.iter().any(|&p| p >> 24 != 0));
        assert!(pixels.iter().any(|&p| p >> 24 == 0));
        self.hwnd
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
        shadow.invalidate();
        shadow.refresh(null_mut(), false);
        assert!(shadow.geometry.is_none());
        assert_eq!((shadow.captures, shadow.builds), (0, 0));
        assert!(!shadow.enabled);
    }
    #[test]
    #[ignore = "native hidden alpha upload, no desktop capture or activation"]
    fn native_soft_shadow_alpha_upload() {
        struct Own(Hwnd);
        impl Drop for Own {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        unsafe {
            let foreground = GetForegroundWindow();
            let name = wide("Organazio.SoftShadow.Test");
            let instance = register_ui_class(&name, procedure).unwrap();
            let mut window = NativeShadow::default();
            let root = Own(CreateWindowExW(
                0x80 | 0x08000000,
                name.as_ptr(),
                wide("").as_ptr(),
                0x80000000,
                -25000,
                -25000,
                1100,
                720,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            ));
            assert!(!root.0.is_null());
            let started = Instant::now();
            assert!(window.prepare(root.0, true));
            let cold = started.elapsed();
            let (captures, builds) = (window.captures, window.builds);
            let started = Instant::now();
            assert!(window.prepare(root.0, true));
            assert_eq!((window.captures, window.builds), (captures, builds));
            eprintln!(
                "shadow opaque hidden cold_us={} cached_us={}",
                cold.as_micros(),
                started.elapsed().as_micros()
            );
            assert_eq!(IsWindowVisible(window.hwnd), 0);
            assert_eq!(IsWindowVisible(root.0), 0);
            assert_eq!(GetForegroundWindow(), foreground);
        }
    }
}
