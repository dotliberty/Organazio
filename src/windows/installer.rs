use super::*;

#[link(name = "user32")]
extern "system" {
    fn EnableWindow(hwnd: Hwnd, enable: i32) -> i32;
    fn PostQuitMessage(code: i32);
    fn GetDC(hwnd: Hwnd) -> Handle;
    fn ReleaseDC(hwnd: Hwnd, dc: Handle) -> i32;
}
#[link(name = "shell32")]
extern "system" {
    fn SHBrowseForFolderW(info: *mut BrowseInfo) -> Handle;
    fn SHGetPathFromIDListW(item: Handle, path: *mut u16) -> i32;
}

#[repr(C)]
struct TextExtent {
    width: i32,
    height: i32,
}

fn font_height(hwnd: Hwnd, font: Handle, scale: i32) -> i32 {
    // This DC belongs only to our setup window, never to the desktop.
    unsafe {
        let dc = GetDC(hwnd);
        if dc.is_null() {
            return 22 * scale / 96;
        }
        let old = SelectObject(dc, font);
        let mut size = TextExtent {
            width: 0,
            height: 0,
        };
        let ok = GetTextExtentPoint32W(dc, wide("Mg").as_ptr(), 2, &mut size);
        SelectObject(dc, old);
        ReleaseDC(hwnd, dc);
        if ok != 0 {
            size.height
        } else {
            22 * scale / 96
        }
    }
}
#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(pointer: Handle);
}
#[link(name = "gdi32")]
extern "system" {
    fn GetTextExtentPoint32W(
        dc: Handle,
        text: *const u16,
        count: i32,
        size: *mut TextExtent,
    ) -> i32;
    fn CreateRoundRectRgn(left: i32, top: i32, right: i32, bottom: i32, w: i32, h: i32) -> Handle;
    fn CreatePolygonRgn(points: *const Point, count: i32, mode: i32) -> Handle;
    fn CombineRgn(destination: Handle, first: Handle, second: Handle, mode: i32) -> i32;
    fn FillRgn(dc: Handle, region: Handle, brush: Handle) -> i32;
    fn FrameRgn(dc: Handle, region: Handle, brush: Handle, w: i32, h: i32) -> i32;
}

unsafe fn speech_surface(dc: Handle, rect: Rect, state: &SetupWindow) {
    unsafe {
        let s = |n| n * state.scale / 96;
        let body = CreateRoundRectRgn(s(24), 1, rect.right - 1, rect.bottom - 1, s(18), s(18));
        let points = [
            Point {
                x: 1,
                y: rect.bottom * 3 / 4,
            },
            Point {
                x: s(28),
                y: rect.bottom / 2,
            },
            Point {
                x: s(28),
                y: rect.bottom * 3 / 4,
            },
        ];
        let tail = CreatePolygonRgn(points.as_ptr(), 3, 1);
        let stroke = CreateSolidBrush(state.palette.outline());
        if !body.is_null() && !tail.is_null() && !stroke.is_null() {
            CombineRgn(body, body, tail, 2);
            FillRgn(dc, body, state.brush);
            FrameRgn(dc, body, stroke, s(1).max(1), s(1).max(1));
        }
        for object in [body, tail, stroke] {
            if !object.is_null() {
                DeleteObject(object);
            }
        }
    }
}

#[repr(C)]
struct BrowseInfo {
    owner: Hwnd,
    root: Handle,
    display: *mut u16,
    title: *const u16,
    flags: u32,
    callback: *const c_void,
    parameter: isize,
    image: i32,
}

fn browse_folder(owner: Hwnd) -> Option<String> {
    // SAFETY: COM is initialized on the setup thread; shell owns returned PIDL.
    unsafe {
        let mut display = [0u16; 260];
        let title = wide("Выбери папку установки Organazio");
        let mut info = BrowseInfo {
            owner,
            root: null_mut(),
            display: display.as_mut_ptr(),
            title: title.as_ptr(),
            flags: 0x41,
            callback: null(),
            parameter: 0,
            image: 0,
        };
        let item = SHBrowseForFolderW(&mut info);
        if item.is_null() {
            return None;
        }
        let mut path = [0u16; 260];
        let ok = SHGetPathFromIDListW(item, path.as_mut_ptr());
        CoTaskMemFree(item);
        (ok != 0).then(|| {
            String::from_utf16_lossy(&path[..path.iter().position(|&c| c == 0).unwrap_or(260)])
        })
    }
}

const SETUP_BASE: (i32, i32) = (1000, 632);
const WM_SETUP_SHADOW: u32 = 0x8006;
const SETUP_FIRST: usize = 500;
const MASCOT: usize = 0;
const WORDMARK: usize = 1;
const VERSION: usize = 2;
const HEADING: usize = 3;
const PATH_LABEL: usize = 4;
const PATH_EDIT: usize = 5;
const BROWSE: usize = 6;
const STARTUP: usize = 7;
const LAUNCH: usize = 8;
const UPDATE_HINT: usize = 9;
const STATUS: usize = 10;
const CANCEL: usize = 11;
const INSTALL: usize = 12;
const CONTROL_COUNT: usize = 13;

fn setup_palette() -> (Theme, Palette) {
    let (appearance, mut palette) = system_appearance();
    if appearance == Theme::Dark {
        palette.background = crate::theme::rgb(29, 38, 48);
        palette.text = crate::theme::rgb(240, 244, 247);
    }
    (appearance, palette)
}

struct SetupWindow {
    hwnd: Hwnd,
    controls: Vec<Hwnd>,
    fonts: [Handle; 3],
    palette: Palette,
    theme: Rc<PanelTheme>,
    brush: Handle,
    preview: bool,
    installing: bool,
    result: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    scale: i32,
    checked: [bool; 2],
    mascot: image::PngImage,
}

/// IDs are stable and drawing/input share the same logical rectangles.
fn setup_layout() -> [(i32, i32, i32, i32); CONTROL_COUNT] {
    [
        (30, 160, 280, 220), // Mascot.
        (10, 404, 320, 64),  // Wordmark.
        (390, 584, 586, 24), // Version footer.
        (366, 24, 610, 104), // Header bubble: 20px vertical padding.
        (390, 152, 586, 28), // Path label.
        (390, 192, 440, 44), // Path slot, with inset native EDIT.
        (846, 192, 130, 44), // Browse.
        (390, 260, 586, 32), // Startup checkbox.
        (390, 308, 586, 32), // Launch checkbox.
        (366, 364, 610, 80), // Update bubble: 16px vertical padding.
        (390, 468, 586, 28), // Status.
        (390, 520, 281, 48), // Cancel.
        (695, 520, 281, 48), // Install.
    ]
}

fn setup_rect(state: &SetupWindow, index: usize) -> Rect {
    let (x, y, w, h) = setup_layout()[index];
    let s = |n| n * state.scale / 96;
    Rect {
        left: s(x),
        top: s(y),
        right: s(x + w),
        bottom: s(y + h),
    }
}

fn setup_label(index: usize, state: &SetupWindow) -> String {
    match index {
        MASCOT => "Дракон Organazio".into(),
        WORDMARK => "organazio".into(),
        VERSION => format!("{} · Windows x64", env!("CARGO_PKG_VERSION")),
        HEADING => "Установка Organazio\nВыбери папку и параметры запуска".into(),
        PATH_LABEL => "Папка установки".into(),
        BROWSE => "Обзор…".into(),
        STARTUP => "Запускать при входе в Windows".into(),
        LAUNCH => "Запустить после установки".into(),
        UPDATE_HINT => "Обновления проверяются вручную\nиз меню программы".into(),
        STATUS if state.installing => "Установка… Не закрывай установщик".into(),
        STATUS if state.preview => "Предпросмотр — установка отключена".into(),
        STATUS => "Всё готово к установке".into(),
        CANCEL => "Отмена".into(),
        INSTALL => "Установить".into(),
        _ => String::new(),
    }
}

fn bubble_lines(rect: Rect, heading: bool, scale: i32) -> [Rect; 2] {
    let s = |n| n * scale / 96;
    let (padding, line, gap) = if heading { (20, 28, 8) } else { (16, 24, 0) };
    let first = Rect {
        left: rect.left + s(44),
        right: rect.right - s(20),
        top: rect.top + s(padding),
        bottom: rect.top + s(padding + line),
    };
    let second = Rect {
        top: first.bottom + s(gap),
        bottom: first.bottom + s(gap + line),
        ..first
    };
    [first, second]
}

fn path_content_rect(slot: Rect, text_height: i32, scale: i32) -> Rect {
    let s = |n| n * scale / 96;
    let height = (text_height + 2).clamp(1, (slot.height() - s(16)).max(1));
    let top = slot.top + (slot.height() - height) / 2;
    Rect {
        left: slot.left + s(12),
        right: slot.right - s(12),
        top,
        bottom: top + height,
    }
}

unsafe fn draw_setup_item(item: &DrawItem, state: &SetupWindow) {
    unsafe {
        let saved = SaveDC(item.dc);
        let index = item.control_id as usize - SETUP_FIRST;
        let p = state.palette;
        let accent = if state.theme.system_colors.get() {
            p.text
        } else {
            crate::theme::rgb(0, 218, 196)
        };
        FillRect(item.dc, &item.rect, state.theme.cutout.get());
        SelectObject(item.dc, state.fonts[0]);
        SetBkMode(item.dc, 1);
        if index == MASCOT {
            state.mascot.draw(item.dc, item.rect);
        } else if index == WORDMARK {
            draw_wordmark(item, &state.theme);
        } else {
            let primary = index == INSTALL;
            let surface = matches!(index, HEADING | BROWSE | UPDATE_HINT | CANCEL | INSTALL);
            if surface {
                SelectObject(item.dc, GetStockObject(18));
                SelectObject(item.dc, GetStockObject(19));
                SetDCBrushColor(item.dc, if primary { accent } else { p.background });
                SetDCPenColor(item.dc, if primary { accent } else { p.outline() });
                let r = 16 * state.scale / 96;
                if index == HEADING || index == UPDATE_HINT {
                    speech_surface(item.dc, item.rect, state);
                } else {
                    RoundRect(
                        item.dc,
                        1,
                        1,
                        item.rect.right - 1,
                        item.rect.bottom - 1,
                        r,
                        r,
                    );
                }
            }
            let title = setup_label(index, state);
            let mut rect = item.rect;
            let mut flags = 0x0004 | 0x0020 | 0x0800;
            if [BROWSE, CANCEL, INSTALL].contains(&index) {
                flags |= 1;
            }
            if index == HEADING || index == UPDATE_HINT {
                let [first, second] = bubble_lines(rect, index == HEADING, state.scale);
                let mut lines = title.lines();
                paint_text(
                    item.dc,
                    lines.next().unwrap_or(""),
                    first,
                    state.fonts[usize::from(index == HEADING)],
                    p.text,
                    4,
                );
                paint_text(
                    item.dc,
                    lines.next().unwrap_or(""),
                    second,
                    state.fonts[0],
                    p.text,
                    4,
                );
                RestoreDC(item.dc, saved);
                return;
            }
            if index == STARTUP || index == LAUNCH {
                let checked = state.checked[index - STARTUP];
                let side = 28 * state.scale / 96;
                let top = (item.rect.height() - side) / 2;
                SelectObject(item.dc, GetStockObject(18));
                SelectObject(item.dc, GetStockObject(19));
                SetDCBrushColor(item.dc, if checked { accent } else { p.background });
                SetDCPenColor(item.dc, accent);
                RoundRect(item.dc, 0, top, side, top + side, 6, 6);
                if checked {
                    SetDCPenColor(item.dc, p.background);
                    MoveToEx(item.dc, side / 5, top + side / 2, null_mut());
                    LineTo(item.dc, side * 2 / 5, top + side * 3 / 4);
                    LineTo(item.dc, side * 4 / 5, top + side / 4);
                }
                rect.left += 40 * state.scale / 96;
            }
            if index == VERSION {
                flags |= 2;
            }
            let color = if primary {
                p.background
            } else if index == VERSION {
                p.secondary()
            } else {
                p.text
            };
            paint_text(
                item.dc,
                &title,
                rect,
                if [PATH_LABEL, STATUS, INSTALL].contains(&index) {
                    state.fonts[1]
                } else if index == VERSION {
                    state.fonts[2]
                } else {
                    state.fonts[0]
                },
                color,
                flags,
            );
            if item.state & 0x10 != 0 {
                // Native focus remains visible even with owner-drawn controls.
                let mut focus = item.rect;
                focus.left += 5;
                focus.top += 5;
                focus.right -= 5;
                focus.bottom -= 5;
                SetDCPenColor(item.dc, p.text);
                SelectObject(item.dc, GetStockObject(5));
                RoundRect(
                    item.dc,
                    focus.left,
                    focus.top,
                    focus.right,
                    focus.bottom,
                    6,
                    6,
                );
            }
        }
        RestoreDC(item.dc, saved);
    }
}

unsafe extern "system" fn setup_proc(hwnd: Hwnd, message: u32, w: usize, l: isize) -> isize {
    unsafe {
        let pointer = GetWindowLongPtrW(hwnd, -21) as *mut SetupWindow;
        if pointer.is_null() {
            return DefWindowProcW(hwnd, message, w, l);
        }
        if message == WM_SETUP_SHADOW {
            let theme = Rc::clone(&(*pointer).theme);
            let mut shadow = theme.shadow.borrow_mut();
            if shadow.prepare(hwnd, !theme.system_colors.get()) {
                shadow.follow(hwnd);
            }
            return 0;
        }
        let state = &mut *pointer;
        if matches!(message, 0x0047 | 0x0018 | 0x0002) {
            if let Ok(shadow) = state.theme.shadow.try_borrow_mut() {
                if message == 0x0002 || (message == 0x0018 && w == 0) {
                    shadow.hide();
                } else {
                    shadow.follow(hwnd);
                }
            }
        }
        match message {
            0x001a | 0x0015 | 0x031a => {
                let (appearance, palette) = setup_palette();
                if let Ok(true) = state.theme.update(appearance, palette) {
                    state.palette = palette;
                    state.brush = state.theme.background.get();
                    if appearance == Theme::System {
                        state.theme.shadow.borrow_mut().disable();
                    }
                    SetLayeredWindowAttributes(hwnd, palette.transparency_key(), 255, 1);
                    InvalidateRect(hwnd, null(), 1);
                    for &control in &state.controls {
                        InvalidateRect(control, null(), 1);
                    }
                    PostMessageW(hwnd, WM_SETUP_SHADOW, 0, 0);
                }
                0
            }
            0x0014 => {
                let mut client = Rect::default();
                GetClientRect(hwnd, &mut client);
                FillRect(w as Handle, &client, state.theme.cutout.get());
                let slot = setup_rect(state, PATH_EDIT);
                let saved = SaveDC(w as Handle);
                SelectObject(w as Handle, GetStockObject(18));
                SelectObject(w as Handle, GetStockObject(19));
                SetDCBrushColor(w as Handle, state.palette.background);
                SetDCPenColor(w as Handle, state.theme.outline());
                let radius = 10 * state.scale / 96;
                RoundRect(
                    w as Handle,
                    slot.left,
                    slot.top,
                    slot.right,
                    slot.bottom,
                    radius,
                    radius,
                );
                RestoreDC(w as Handle, saved);
                1
            }
            0x002b => {
                let item = &*(l as *const DrawItem);
                draw_setup_item(item, state);
                1
            }
            0x0133 | 0x0138 => {
                SetBkColor(w as Handle, state.palette.background);
                SetTextColor(w as Handle, state.palette.text);
                state.brush as isize
            }
            0x0084 => {
                let mut point = Point {
                    x: l as i16 as i32,
                    y: (l >> 16) as i16 as i32,
                };
                let mut origin = Point::default();
                ClientToScreen(hwnd, &mut origin);
                point.x -= origin.x;
                point.y -= origin.y;
                let field = setup_rect(state, PATH_EDIT);
                if point.x >= field.left
                    && point.x < field.right
                    && point.y >= field.top
                    && point.y < field.bottom
                {
                    return 1; // Field padding remains clickable, not a drag region.
                }
                let inside = (0..state.controls.len()).any(|i| {
                    let mut r = Rect::default();
                    GetWindowRect(state.controls[i], &mut r);
                    point.x + origin.x >= r.left
                        && point.x + origin.x < r.right
                        && point.y + origin.y >= r.top
                        && point.y + origin.y < r.bottom
                });
                if inside {
                    2
                } else {
                    -1
                } // Caption drag on artwork; gaps pass through.
            }
            0x0201 => {
                let x = l as i16 as i32;
                let y = (l >> 16) as i16 as i32;
                let field = setup_rect(state, PATH_EDIT);
                if x >= field.left && x < field.right && y >= field.top && y < field.bottom {
                    SetFocus(state.controls[PATH_EDIT]);
                }
                0
            }
            0x0111 => {
                let id = w & 0xffff;
                if state.installing {
                    return 0;
                }
                if id == SETUP_FIRST + BROWSE {
                    if let Some(path) = browse_folder(hwnd) {
                        SetWindowTextW(state.controls[PATH_EDIT], wide(&path).as_ptr());
                    }
                } else if id == SETUP_FIRST + STARTUP || id == SETUP_FIRST + LAUNCH {
                    let control = state.controls[id - SETUP_FIRST];
                    let index = id - SETUP_FIRST - STARTUP;
                    state.checked[index] = !state.checked[index];
                    InvalidateRect(control, null(), 1);
                } else if id == SETUP_FIRST + CANCEL {
                    DestroyWindow(hwnd);
                } else if id == SETUP_FIRST + INSTALL {
                    if state.preview {
                        distribution_message(
                            "Это предпросмотр. Файлы, реестр и автозагрузка не изменяются.",
                            false,
                        );
                        return 0;
                    }
                    let mut path = [0u16; 1024];
                    let len = GetWindowTextW(
                        state.controls[PATH_EDIT],
                        path.as_mut_ptr(),
                        path.len() as i32,
                    );
                    let options = crate::setup::Options {
                        directory: String::from_utf16_lossy(&path[..len as usize]).into(),
                        startup: state.checked[0],
                        launch: state.checked[1],
                    };
                    if let Err(e) = crate::distribution::validate_directory(&options.directory) {
                        distribution_message(&e, false);
                        return 0;
                    }
                    let (tx, rx) = std::sync::mpsc::channel();
                    match std::thread::Builder::new()
                        .name("organazio-install".into())
                        .spawn(move || {
                            let _ = tx.send(crate::setup::install(options));
                        }) {
                        Ok(_) => {
                            state.installing = true;
                            state.theme.shadow.borrow_mut().invalidate();
                            state.result = Some(rx);
                            for &control in &state.controls {
                                EnableWindow(control, 0);
                            }
                            InvalidateRect(state.controls[STATUS], null(), 1);
                            PostMessageW(hwnd, WM_SETUP_SHADOW, 0, 0);
                        }
                        Err(e) => {
                            distribution_message(&e.to_string(), false);
                        }
                    }
                }
                0
            }
            WM_TIMER => {
                PostMessageW(hwnd, WM_SETUP_SHADOW, 0, 0);
                let result = state.result.as_ref().and_then(|r| match r.try_recv() {
                    Ok(result) => Some(result),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        Some(Err("Installation worker stopped unexpectedly".into()))
                    }
                    Err(_) => None,
                });
                if let Some(result) = result {
                    state.installing = false;
                    state.theme.shadow.borrow_mut().invalidate();
                    state.result = None;
                    match result {
                        Ok(()) => {
                            DestroyWindow(hwnd);
                        }
                        Err(error) => {
                            for &control in &state.controls {
                                EnableWindow(control, 1);
                            }
                            distribution_message(&error, false);
                            InvalidateRect(state.controls[STATUS], null(), 1);
                        }
                    }
                }
                0
            }
            0x0010 => {
                if !state.installing {
                    DestroyWindow(hwnd);
                }
                0
            }
            0x0002 => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, message, w, l),
        }
    }
}

pub fn setup_ui(preview: bool) -> Result<(), String> {
    let mut resources = Resources::default();
    resources.mutex = unsafe {
        CreateMutexW(
            null(),
            0,
            wide("Local\\Organazio.Setup.SingleInstance").as_ptr(),
        )
    };
    if resources.mutex.is_null() {
        return Err(last_error("setup instance guard"));
    }
    if unsafe { GetLastError() } == 183 {
        return Err("Установщик Organazio уже открыт.".into());
    }
    // SAFETY: separate setup process; native UI and COM all stay on this thread.
    unsafe {
        if SetProcessDpiAwarenessContext(-4isize as Handle) == 0 {
            return Err(last_error("setup DPI initialization"));
        }
        if CoInitializeEx(null(), 2) < 0 {
            return Err("Setup COM initialization failed".into());
        }
    }
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    let _com = Com;
    let mascot = image::PngImage::mascot()?;
    let options = installed_options()?.unwrap_or(crate::setup::Options {
        directory: crate::setup::default_directory()?,
        startup: true,
        launch: true,
    });
    let (appearance, palette) = setup_palette();
    let theme = Rc::new(PanelTheme::default());
    theme.update(appearance, palette)?;
    theme.transparent.set(true);
    let class = wide("Organazio.Setup");
    let instance = register_ui_class(&class, setup_proc)?;
    let mut point = Point::default();
    let mut monitor: MonitorInfo = unsafe { std::mem::zeroed() };
    monitor.size = size_of::<MonitorInfo>() as u32;
    unsafe {
        GetCursorPos(&mut point);
        if GetMonitorInfoW(MonitorFromPoint(point, 2), &mut monitor) == 0 {
            return Err(last_error("setup monitor"));
        }
    }
    let hwnd = unsafe {
        CreateWindowExW(
            0x80000 | 0x10000,
            class.as_ptr(),
            wide("Установка Organazio").as_ptr(),
            0x80000000,
            0,
            0,
            SETUP_BASE.0,
            SETUP_BASE.1,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        )
    };
    if hwnd.is_null() {
        return Err(last_error("create setup window"));
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    let scale = dpi
        .min((monitor.work.width() - 40) * 96 / SETUP_BASE.0)
        .min((monitor.work.height() - 40) * 96 / SETUP_BASE.1)
        .max(48);
    let fonts = [
        ui_font("Segoe UI", 19, 400, scale as u32),
        ui_font("Segoe UI", 22, 600, scale as u32),
        ui_font("Consolas", 16, 400, scale as u32),
    ];
    let mut state = Box::new(SetupWindow {
        hwnd,
        controls: Vec::new(),
        fonts,
        palette,
        brush: theme.background.get(),
        theme,
        preview,
        installing: false,
        result: None,
        scale,
        checked: [options.startup, options.launch],
        mascot,
    });
    struct Cleanup(*mut SetupWindow);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            unsafe {
                let state = &mut *self.0;
                if IsWindow(state.hwnd) != 0 {
                    SetWindowLongPtrW(state.hwnd, -21, 0);
                    DestroyWindow(state.hwnd);
                }
                for &font in &state.fonts {
                    if !font.is_null() {
                        DeleteObject(font);
                    }
                }
            }
        }
    }
    let _cleanup = Cleanup(&mut *state);
    unsafe {
        SetWindowLongPtrW(hwnd, -21, (&mut *state as *mut SetupWindow) as isize);
        if SetLayeredWindowAttributes(hwnd, palette.transparency_key(), 255, 1) == 0 {
            return Err(last_error("setup transparency"));
        }
        let text_height = font_height(hwnd, state.fonts[2], scale);
        for i in 0..CONTROL_COUNT {
            let edit = i == PATH_EDIT;
            let slot = setup_rect(&state, i);
            let rect = if edit {
                path_content_rect(slot, text_height, scale)
            } else {
                slot
            };
            let button = [BROWSE, STARTUP, LAUNCH, CANCEL, INSTALL].contains(&i);
            let class = if edit {
                "EDIT"
            } else if button {
                "BUTTON"
            } else {
                "STATIC"
            };
            let style = 0x40000000
                | 0x10000000
                | if edit {
                    0x10000 | 0x80
                } else if button {
                    0xb | 0x10000
                } else {
                    0xd
                };
            let title = if edit {
                options.directory.to_string_lossy().to_string()
            } else {
                setup_label(i, &state)
            };
            let control = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(&title).as_ptr(),
                style,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                hwnd,
                (SETUP_FIRST + i) as Handle,
                instance,
                null_mut(),
            );
            if control.is_null() {
                return Err(last_error("setup control"));
            }
            SendMessageW(
                control,
                0x30,
                state.fonts[if edit { 2 } else { 0 }] as usize,
                0,
            );
            if edit {
                SendMessageW(control, 0xc5, 180, 0);
                SendMessageW(control, 0xd3, 3, 0); // EM_SETMARGINS: padding belongs to the slot.
            } // EM_LIMITTEXT.
            state.controls.push(control);
        }
        let size = (SETUP_BASE.0 * scale / 96, SETUP_BASE.1 * scale / 96);
        let rect = centered_rect(monitor.work, size).ok_or("No room for setup")?;
        if SetWindowPos(
            hwnd,
            null_mut(),
            rect.left,
            rect.top,
            rect.width(),
            rect.height(),
            0x14,
        ) == 0
        {
            return Err(last_error("setup placement"));
        }
        SetTimer(hwnd, 1, 100, null());
        let theme = Rc::clone(&state.theme);
        theme
            .shadow
            .borrow_mut()
            .prepare(hwnd, !theme.system_colors.get());
        ShowWindow(hwnd, 5);
        theme.shadow.borrow().follow(hwnd);
        SetForegroundWindow(hwnd);
        let mut msg: Msg = std::mem::zeroed();
        loop {
            let status = GetMessageW(&mut msg, null_mut(), 0, 0);
            if status < 0 {
                return Err(last_error("setup message loop"));
            }
            if status == 0 {
                break;
            }
            if msg.message == 0x100 && msg.wparam == 27 && !state.installing {
                DestroyWindow(hwnd);
                continue;
            }
            if !panel_keyboard_message(msg.message) || IsDialogMessageW(hwnd, &mut msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    Ok(())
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
        fn GetPixel(dc: Handle, x: i32, y: i32) -> u32;
    }

    #[test]
    fn setup_has_separate_panels_and_no_overlapping_controls() {
        let layout = setup_layout();
        for (i, &(x, y, w, h)) in layout.iter().enumerate() {
            assert!(x >= 0 && y >= 0 && w > 0 && h > 0);
            assert!(x + w <= SETUP_BASE.0 && y + h <= SETUP_BASE.1);
            for &(a, b, c, d) in &layout[i + 1..] {
                assert!(x + w <= a || a + c <= x || y + h <= b || b + d <= y);
            }
        }
    }

    #[test]
    fn setup_spacing_uses_one_grid_and_balanced_actions() {
        let l = setup_layout();
        assert_eq!(l[PATH_EDIT].1, l[BROWSE].1);
        assert_eq!(l[PATH_EDIT].3, l[BROWSE].3);
        assert_eq!(l[BROWSE].0 - l[PATH_EDIT].0 - l[PATH_EDIT].2, 16);
        assert_eq!(l[LAUNCH].1 - l[STARTUP].1 - l[STARTUP].3, 16);
        assert_eq!(l[UPDATE_HINT].1 - l[LAUNCH].1 - l[LAUNCH].3, 24);
        assert_eq!(l[STATUS].1 - l[UPDATE_HINT].1 - l[UPDATE_HINT].3, 24);
        assert_eq!(l[CANCEL].1 - l[STATUS].1 - l[STATUS].3, 24);
        assert_eq!(l[CANCEL].2, l[INSTALL].2);
        assert_eq!(l[INSTALL].0 - l[CANCEL].0 - l[CANCEL].2, 24);
        assert_eq!(l[VERSION].1 - l[INSTALL].1 - l[INSTALL].3, 16);
        assert_eq!(l[WORDMARK].1 - l[MASCOT].1 - l[MASCOT].3, 24);
        assert!(
            l[VERSION].0 >= 390,
            "metadata belongs to the form footer, not the logo"
        );
    }

    #[test]
    fn text_padding_scales_and_path_is_vertically_centered() {
        for scale in [96, 120, 144, 192] {
            let s = |n| n * scale / 96;
            let slot = Rect {
                left: 0,
                top: 0,
                right: s(440),
                bottom: s(44),
            };
            let edit = path_content_rect(slot, s(19), scale);
            assert_eq!(edit.left, s(12));
            assert_eq!(slot.right - edit.right, s(12));
            assert!((edit.top - (slot.bottom - edit.bottom)).abs() <= 1);
            assert!(edit.top >= s(8) && slot.bottom - edit.bottom >= s(8));
            for heading in [false, true] {
                let area = Rect {
                    left: 0,
                    top: 0,
                    right: s(610),
                    bottom: s(if heading { 104 } else { 80 }),
                };
                let [first, second] = bubble_lines(area, heading, scale);
                assert_eq!(first.left - s(24), s(20));
                assert_eq!(area.right - first.right, s(20));
                assert_eq!(first.top, area.bottom - second.bottom);
                assert!(first.bottom <= second.top);
            }
        }
    }

    #[test]
    #[ignore = "native offscreen setup painting, no installation or system changes"]
    fn native_setup_surfaces() {
        // SAFETY: all drawing uses our own memory bitmap; no desktop pixels,
        // registry writes, process launch, hotkeys, or user HWND operations.
        unsafe {
            for appearance in [Theme::Light, Theme::Dark, Theme::System] {
                let palette = Palette::for_theme(
                    appearance,
                    Palette {
                        background: 0,
                        text: 0xffffff,
                        header: 0,
                        header_text: 0xffffff,
                    },
                );
                let theme = Rc::new(PanelTheme::default());
                theme.update(appearance, palette).unwrap();
                theme.transparent.set(true);
                let mut state = SetupWindow {
                    hwnd: null_mut(),
                    controls: Vec::new(),
                    fonts: [
                        ui_font("Segoe UI", 19, 400, 96),
                        ui_font("Segoe UI", 22, 600, 96),
                        ui_font("Consolas", 16, 400, 96),
                    ],
                    palette,
                    brush: theme.background.get(),
                    theme,
                    preview: true,
                    installing: false,
                    result: None,
                    scale: 96,
                    checked: [true, true],
                    mascot: image::PngImage::mascot().unwrap(),
                };
                let dc = CreateCompatibleDC(null_mut());
                let mut info = [0u32; 11];
                info[0] = 40;
                info[1] = 640;
                info[2] = 120;
                info[3] = 1 | (32 << 16);
                let mut bits = null_mut();
                let bitmap = CreateDIBSection(dc, info.as_ptr(), 0, &mut bits, null_mut(), 0);
                assert!(!dc.is_null() && !bitmap.is_null());
                let previous = SelectObject(dc, bitmap);
                let mut item = DrawItem {
                    control_type: 5,
                    control_id: (SETUP_FIRST + HEADING) as u32,
                    item_id: 0,
                    action: 1,
                    state: 0,
                    hwnd: null_mut(),
                    dc,
                    rect: Rect {
                        left: 0,
                        top: 0,
                        right: 610,
                        bottom: 104,
                    },
                    data: 0,
                };
                draw_setup_item(&item, &state);
                assert_eq!(GetPixel(dc, 0, 0), palette.transparency_key());
                assert_eq!(GetPixel(dc, 600, 90), palette.background);
                assert_eq!(GetPixel(dc, 15, 70), palette.background);
                item.control_id = (SETUP_FIRST + STARTUP) as u32;
                item.rect.right = 586;
                item.rect.bottom = 32;
                draw_setup_item(&item, &state);
                let checked = GetPixel(dc, 10, 10);
                state.checked[0] = false;
                draw_setup_item(&item, &state);
                assert_ne!(checked, GetPixel(dc, 10, 10));
                for index in [BROWSE, STARTUP, LAUNCH, CANCEL, INSTALL] {
                    assert!(!setup_label(index, &state).is_empty());
                }
                if appearance != Theme::System {
                    let foreground = GetForegroundWindow();
                    let class = wide("Organazio.Setup.Shadow.Test");
                    let instance = register_ui_class(&class, setup_proc).unwrap();
                    let root = CreateWindowExW(
                        0x80000 | 0x80 | 0x08000000,
                        class.as_ptr(),
                        wide("").as_ptr(),
                        0x80000000,
                        -25000,
                        -25000,
                        SETUP_BASE.0,
                        SETUP_BASE.1,
                        null_mut(),
                        null_mut(),
                        instance,
                        null_mut(),
                    );
                    assert!(!root.is_null());
                    state.hwnd = root;
                    SetWindowLongPtrW(root, -21, (&mut state as *mut SetupWindow) as isize);
                    SetLayeredWindowAttributes(root, palette.transparency_key(), 255, 1);
                    for index in 0..CONTROL_COUNT {
                        let r = setup_rect(&state, index);
                        let edit = index == PATH_EDIT;
                        let child = CreateWindowExW(
                            0,
                            wide(if edit { "EDIT" } else { "STATIC" }).as_ptr(),
                            wide(&setup_label(index, &state)).as_ptr(),
                            0x40000000 | 0x10000000 | if edit { 0x80 } else { 0x0d },
                            r.left,
                            r.top,
                            r.width(),
                            r.height(),
                            root,
                            (SETUP_FIRST + index) as Handle,
                            instance,
                            null_mut(),
                        );
                        assert!(!child.is_null());
                        SendMessageW(child, 0x30, state.fonts[0] as usize, 0);
                        state.controls.push(child);
                    }
                    let theme = Rc::clone(&state.theme);
                    let started = Instant::now();
                    SendMessageW(root, WM_SETUP_SHADOW, 0, 0);
                    let cold = started.elapsed();
                    let shadow_hwnd = theme.shadow.borrow().ready_for_test();
                    let work = theme.shadow.borrow().work_for_test();
                    let started = Instant::now();
                    SendMessageW(root, WM_SETUP_SHADOW, 0, 0);
                    assert_eq!(theme.shadow.borrow().work_for_test(), work);
                    eprintln!(
                        "shadow setup {appearance:?} cold_us={} cached_us={}",
                        cold.as_micros(),
                        started.elapsed().as_micros()
                    );
                    assert_eq!(IsWindowVisible(root), 0);
                    assert_eq!(IsWindowVisible(shadow_hwnd), 0);
                    assert_eq!(GetForegroundWindow(), foreground);
                    *theme.shadow.borrow_mut() = shadow::NativeShadow::default();
                    SetWindowLongPtrW(root, -21, 0);
                    DestroyWindow(root);
                    state.controls.clear();
                    state.hwnd = null_mut();
                }
                SelectObject(dc, previous);
                DeleteObject(bitmap);
                DeleteDC(dc);
                for font in state.fonts {
                    DeleteObject(font);
                }
            }
        }
    }
}
