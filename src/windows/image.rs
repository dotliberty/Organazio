//! Setup-only decoding of the embedded README mascot through system GDI+.
use super::*;

#[repr(C)]
struct StartupInput {
    version: u32,
    callback: *const c_void,
    suppress_thread: i32,
    suppress_external_codecs: i32,
}
#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const StartupInput, output: Handle) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipCreateBitmapFromStream(stream: Handle, image: *mut Handle) -> i32;
    fn GdipDisposeImage(image: Handle) -> i32;
    fn GdipGetImageWidth(image: Handle, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: Handle, height: *mut u32) -> i32;
    fn GdipCreateFromHDC(dc: Handle, graphics: *mut Handle) -> i32;
    fn GdipDeleteGraphics(graphics: Handle) -> i32;
    fn GdipSetInterpolationMode(graphics: Handle, mode: i32) -> i32;
    fn GdipSetPixelOffsetMode(graphics: Handle, mode: i32) -> i32;
    fn GdipDrawImageRectI(
        graphics: Handle,
        image: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> i32;
}
#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(bytes: *const u8, length: u32) -> Handle;
}

#[repr(C)]
struct Stream {
    vtable: *const StreamVtable,
}
#[repr(C)]
struct StreamVtable {
    query: unsafe extern "system" fn(Handle, *const Guid, *mut Handle) -> i32,
    add_ref: unsafe extern "system" fn(Handle) -> u32,
    release: unsafe extern "system" fn(Handle) -> u32,
}

#[derive(Default)]
pub(super) struct PngImage {
    token: usize,
    stream: Handle,
    image: Handle,
    width: u32,
    height: u32,
}

impl PngImage {
    pub(super) fn mascot() -> Result<Self, String> {
        Self::from_bytes(include_bytes!("../../assets/organazio-readme.png"))
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > 4 * 1024 * 1024 {
            return Err("Invalid embedded mascot size".into());
        }
        let mut result = Self::default();
        let input = StartupInput {
            version: 1,
            callback: null(),
            suppress_thread: 0,
            suppress_external_codecs: 1,
        };
        // SAFETY: all native resources are owned by result and released on every
        // error path. The stream stays alive until after GdipDisposeImage.
        unsafe {
            if GdiplusStartup(&mut result.token, &input, null_mut()) != 0 {
                return Err("Could not initialize mascot graphics".into());
            }
            result.stream = SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32);
            if result.stream.is_null()
                || GdipCreateBitmapFromStream(result.stream, &mut result.image) != 0
                || result.image.is_null()
                || GdipGetImageWidth(result.image, &mut result.width) != 0
                || GdipGetImageHeight(result.image, &mut result.height) != 0
                || result.width == 0
                || result.height == 0
                || result.width > 4096
                || result.height > 4096
            {
                return Err("Could not decode the embedded README mascot".into());
            }
        }
        Ok(result)
    }

    pub(super) fn draw(&self, dc: Handle, rect: Rect) -> bool {
        let scale = (f64::from(rect.width()) / f64::from(self.width))
            .min(f64::from(rect.height()) / f64::from(self.height));
        if scale <= 0.0 {
            return false;
        }
        let width = (f64::from(self.width) * scale).round() as i32;
        let height = (f64::from(self.height) * scale).round() as i32;
        let mut graphics = null_mut();
        // SAFETY: drawing is synchronous on the setup thread into its borrowed
        // control DC; no screen pixels are read and no external files are opened.
        unsafe {
            if GdipCreateFromHDC(dc, &mut graphics) != 0 {
                return false;
            }
            GdipSetInterpolationMode(graphics, 7); // HighQualityBicubic.
            GdipSetPixelOffsetMode(graphics, 4); // Half pixel.
            let status = GdipDrawImageRectI(
                graphics,
                self.image,
                rect.left + (rect.width() - width) / 2,
                rect.top + (rect.height() - height) / 2,
                width,
                height,
            );
            GdipDeleteGraphics(graphics);
            status == 0
        }
    }
}

impl Drop for PngImage {
    fn drop(&mut self) {
        unsafe {
            if !self.image.is_null() {
                GdipDisposeImage(self.image);
            }
            if !self.stream.is_null() {
                let stream = self.stream as *mut Stream;
                ((*(*stream).vtable).release)(self.stream);
            }
            if self.token != 0 {
                GdiplusShutdown(self.token);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    #[test]
    #[ignore = "native embedded PNG decoding, no windows or screen access"]
    fn native_readme_mascot_decode() {
        let mascot = PngImage::mascot().unwrap();
        let png = include_bytes!("../../assets/organazio-readme.png");
        let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
        assert_eq!((mascot.width, mascot.height), (width, height));
        assert!(
            width > 512 && height > 512,
            "use the full README illustration, not the EXE icon"
        );
        assert!(PngImage::from_bytes(b"not an image").is_err());
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut info = [0u32; 11];
            info[0] = 40;
            info[1] = 180;
            info[2] = (-180i32) as u32;
            info[3] = 1 | (32 << 16);
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(dc, info.as_ptr(), 0, &mut pixels, null_mut(), 0);
            assert!(!dc.is_null() && !bitmap.is_null());
            let previous = SelectObject(dc, bitmap);
            let brush = CreateSolidBrush(0x030201);
            FillRect(
                dc,
                &Rect {
                    left: 0,
                    top: 0,
                    right: 180,
                    bottom: 180,
                },
                brush,
            );
            DeleteObject(brush);
            assert!(mascot.draw(
                dc,
                Rect {
                    left: 0,
                    top: 0,
                    right: 180,
                    bottom: 180
                }
            ));
            GdiFlush();
            let result = std::slice::from_raw_parts(pixels.cast::<u32>(), 180 * 180);
            assert!(result.iter().filter(|&&p| p & 0xffffff != 0x010203).count() > 10000);
            SelectObject(dc, previous);
            DeleteObject(bitmap);
            DeleteDC(dc);
        }
    }
}
