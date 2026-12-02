use super::*;

#[link(name = "user32")]
extern "system" {
    fn EnableWindow(hwnd: Hwnd, enable: i32) -> i32;
    fn PostQuitMessage(code: i32);
    fn LoadImageW(
        instance: Handle,
        name: *const u16,
        kind: u32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> Handle;
    fn DestroyIcon(icon: Handle) -> i32;
}
#[link(name = "shell32")]
extern "system" {
    fn SHBrowseForFolderW(info: *mut BrowseInfo) -> Handle;
    fn SHGetPathFromIDListW(item: Handle, path: *mut u16) -> i32;
}
#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(pointer: Handle);
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateRoundRectRgn(left: i32, top: i32, right: i32, bottom: i32, w: i32, h: i32) -> Handle;
    fn CreatePolygonRgn(points: *const Point, count: i32, mode: i32) -> Handle;
    fn CombineRgn(destination: Handle, first: Handle, second: Handle, mode: i32) -> i32;
}

unsafe fn speech_surface(dc: Handle, rect: Rect, state: &SetupWindow, style: backdrop::Style) {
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
        if !body.is_null() && !tail.is_null() {
            CombineRgn(body, body, tail, 2);
            backdrop::region(
                dc,
                body,
                state.palette.background,
                state.palette.outline(),
                style,
            );
        }
        for object in [body, tail] {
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

const SETUP_BASE: (i32, i32) = (1000, 600);
const SETUP_FIRST: usize = 500;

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
}

/// IDs are stable and drawing/input share the same logical rectangles.
fn setup_layout() -> [(i32, i32, i32, i32); 13] {
    [
        (20, 40, 300, 180),  // Mascot.
        (10, 230, 320, 70),  // Wordmark.
        (10, 306, 320, 40),  // Tagline.
        (55, 364, 230, 120), // Window grid.
        (10, 506, 320, 40),  // Version.
        (370, 34, 610, 100), // Header bubble.
        (390, 160, 560, 32), // Path label.
        (390, 204, 440, 42), // Path edit.
        (846, 204, 130, 42), // Browse.
        (390, 272, 570, 40), // Startup checkbox.
        (390, 322, 570, 40), // Launch checkbox.
        (370, 386, 610, 80), // Update bubble.
        (390, 478, 570, 40), // Status.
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
        0 => "Дракон Organazio".into(),
        1 => "organazio".into(),
        2 => "Порядок в каждом окне".into(),
        3 => "Плиточная раскладка окон".into(),
        4 => format!("{} · Windows x64", env!("CARGO_PKG_VERSION")),
        5 => "Установка Organazio\nВыбери папку и параметры запуска".into(),
        6 => "Папка установки".into(),
        8 => "Обзор…".into(),
        9 => "Запускать при входе в Windows".into(),
        10 => "Запустить после установки".into(),
        11 => "Обновления проверяются вручную\nиз меню программы".into(),
        12 if state.installing => "Установка… Не закрывай установщик".into(),
        12 if state.preview => "Предпросмотр — установка отключена".into(),
        12 => "Всё готово к установке".into(),
        13 => "Отмена".into(),
        14 => "Установить".into(),
        _ => String::new(),
    }
}

unsafe fn draw_setup_item(item: &DrawItem, state: &SetupWindow) {
    unsafe {
        let saved = SaveDC(item.dc);
        let index = item.control_id as usize - SETUP_FIRST;
        let p = state.palette;
        let style = state.theme.decoration(item.hwnd);
        let accent = if state.theme.system_colors.get() {
            p.text
        } else {
            crate::theme::rgb(0, 218, 196)
        };
        FillRect(item.dc, &item.rect, state.theme.cutout.get());
        SelectObject(item.dc, state.fonts[0]);
        SetBkMode(item.dc, 1);
        if index == 0 {
            let side = item.rect.height().min(item.rect.width());
            let icon = LoadImageW(
                GetModuleHandleW(null()),
                std::ptr::without_provenance::<u16>(1),
                1,
                side,
                side,
                0,
            );
            backdrop::icon(item.dc, icon, item.rect, style);
            if !icon.is_null() {
                DestroyIcon(icon);
            }
        } else if index == 1 {
            draw_wordmark(item, &state.theme);
        } else if index == 3 {
            SelectObject(item.dc, GetStockObject(19));
            SelectObject(item.dc, GetStockObject(5));
            for (x, y, w, h, color) in [
                (0, 0, 110, 116, accent),
                (122, 0, 106, 52, p.text),
                (122, 64, 106, 52, p.text),
            ] {
                let s = |n| n * item.rect.width() / 230;
                SetDCPenColor(item.dc, color);
                backdrop::frame(
                    item.dc,
                    Rect {
                        left: s(x + 4),
                        top: s(y + 4),
                        right: s(x + w - 3),
                        bottom: s(y + h - 3),
                    },
                    s(10),
                    color,
                    style,
                );
                MoveToEx(item.dc, s(x + 1), s(y + 20), null_mut());
                LineTo(item.dc, s(x + w), s(y + 20));
            }
        } else {
            let primary = index == 14;
            let surface = matches!(index, 5 | 8 | 11 | 13 | 14);
            if surface {
                SelectObject(item.dc, GetStockObject(18));
                SelectObject(item.dc, GetStockObject(19));
                SetDCBrushColor(item.dc, if primary { accent } else { p.background });
                SetDCPenColor(item.dc, if primary { accent } else { p.outline() });
                let r = 16 * state.scale / 96;
                if index == 5 || index == 11 {
                    speech_surface(item.dc, item.rect, state, style);
                } else {
                    backdrop::rounded(
                        item.dc,
                        item.rect,
                        r,
                        if primary { accent } else { p.background },
                        if primary { accent } else { p.outline() },
                        style,
                    );
                }
            }
            let title = setup_label(index, state);
            let mut rect = item.rect;
            let mut flags = 0x0004 | 0x0020 | 0x0800;
            if [2, 4, 8, 13, 14].contains(&index) {
                flags |= 1;
            }
            if index == 5 || index == 11 {
                rect.left += 44 * state.scale / 96;
                rect.top += 12 * state.scale / 96;
                rect.right -= 12 * state.scale / 96;
                let mut lines = title.lines();
                let mut first = rect;
                first.bottom = first.top + 32 * state.scale / 96;
                paint_text(
                    item.dc,
                    lines.next().unwrap_or(""),
                    first,
                    state.fonts[usize::from(index == 5)],
                    p.text,
                    0,
                );
                let mut second = rect;
                second.top += 38 * state.scale / 96;
                paint_text(
                    item.dc,
                    lines.next().unwrap_or(""),
                    second,
                    state.fonts[0],
                    p.text,
                    0,
                );
                RestoreDC(item.dc, saved);
                return;
            }
            if index == 9 || index == 10 {
                let checked = state.checked[index - 9];
                let side = 26 * state.scale / 96;
                SelectObject(item.dc, GetStockObject(18));
                SelectObject(item.dc, GetStockObject(19));
                SetDCBrushColor(item.dc, if checked { accent } else { p.background });
                SetDCPenColor(item.dc, accent);
                backdrop::rounded(
                    item.dc,
                    Rect {
                        left: 0,
                        top: 2,
                        right: side + 2,
                        bottom: side + 5,
                    },
                    6,
                    if checked { accent } else { p.background },
                    accent,
                    style,
                );
                if checked {
                    SetDCPenColor(item.dc, p.background);
                    MoveToEx(item.dc, side / 5, side / 2 + 3, null_mut());
                    LineTo(item.dc, side * 2 / 5, side * 3 / 4 + 3);
                    LineTo(item.dc, side * 4 / 5, side / 4 + 3);
                }
                rect.left += 42 * state.scale / 96;
            }
            if [6, 12, 14].contains(&index) {
                SelectObject(item.dc, state.fonts[1]);
            }
            let color = if primary { p.background } else { p.text };
            let font = if [6, 12, 14].contains(&index) {
                state.fonts[1]
            } else {
                state.fonts[0]
            };
            if surface {
                paint_text(item.dc, &title, rect, font, color, flags);
            } else {
                backdrop::text(
                    item.dc,
                    &title,
                    rect,
                    if [6, 12, 14].contains(&index) {
                        state.fonts[1]
                    } else {
                        state.fonts[0]
                    },
                    color,
                    flags,
                    style,
                );
            }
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
        let state = &mut *pointer;
        match message {
            0x001a | 0x0015 | 0x031a => {
                let (appearance, palette) = setup_palette();
                match state.theme.update(appearance, palette) {
                    Ok(true) => {
                        state.palette = palette;
                        state.brush = state.theme.background.get();
                        SetLayeredWindowAttributes(hwnd, palette.transparency_key(), 255, 1);
                        InvalidateRect(hwnd, null(), 1);
                        for &control in &state.controls {
                            InvalidateRect(control, null(), 1);
                        }
                    }
                    Ok(false) => {}
                    Err(error) => {
                        distribution_message(&error, false);
                    }
                }
                0
            }
            0x0014 => {
                let mut client = Rect::default();
                GetClientRect(hwnd, &mut client);
                FillRect(w as Handle, &client, state.theme.cutout.get());
                if let Some(&edit) = state.controls.get(7) {
                    let mut rect = Rect::default();
                    let mut origin = Point::default();
                    if GetWindowRect(edit, &mut rect) != 0 && ClientToScreen(hwnd, &mut origin) != 0
                    {
                        rect.left -= origin.x + 4;
                        rect.right -= origin.x - 4;
                        rect.top -= origin.y + 4;
                        rect.bottom -= origin.y - 4;
                        backdrop::rounded(
                            w as Handle,
                            rect,
                            8,
                            state.palette.background,
                            state.palette.outline(),
                            state.theme.decoration(edit),
                        );
                    }
                }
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
            0x0111 => {
                let id = w & 0xffff;
                if state.installing {
                    return 0;
                }
                if id == SETUP_FIRST + 8 {
                    if let Some(path) = browse_folder(hwnd) {
                        SetWindowTextW(state.controls[7], wide(&path).as_ptr());
                    }
                } else if id == SETUP_FIRST + 9 || id == SETUP_FIRST + 10 {
                    let control = state.controls[id - SETUP_FIRST];
                    let index = id - SETUP_FIRST - 9;
                    state.checked[index] = !state.checked[index];
                    InvalidateRect(control, null(), 1);
                } else if id == SETUP_FIRST + 13 {
                    DestroyWindow(hwnd);
                } else if id == SETUP_FIRST + 14 {
                    if state.preview {
                        distribution_message(
                            "Это предпросмотр. Файлы, реестр и автозагрузка не изменяются.",
                            false,
                        );
                        return 0;
                    }
                    let mut path = [0u16; 1024];
                    let len =
                        GetWindowTextW(state.controls[7], path.as_mut_ptr(), path.len() as i32);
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
                            state.result = Some(rx);
                            for &control in &state.controls {
                                EnableWindow(control, 0);
                            }
                            InvalidateRect(state.controls[12], null(), 1);
                        }
                        Err(e) => {
                            distribution_message(&e.to_string(), false);
                        }
                    }
                }
                0
            }
            WM_TIMER => {
                state.theme.backdrop.borrow_mut().sample(
                    hwnd,
                    &state.controls,
                    !state.theme.system_colors.get(),
                );
                let result = state.result.as_ref().and_then(|r| match r.try_recv() {
                    Ok(result) => Some(result),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        Some(Err("Installation worker stopped unexpectedly".into()))
                    }
                    Err(_) => None,
                });
                if let Some(result) = result {
                    state.installing = false;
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
                            InvalidateRect(state.controls[12], null(), 1);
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
        for i in 0..15 {
            let rect = if i < 13 {
                setup_rect(&state, i)
            } else {
                let (x, w) = if i == 13 { (390, 160) } else { (580, 290) };
                Rect {
                    left: x * scale / 96,
                    top: 534 * scale / 96,
                    right: (x + w) * scale / 96,
                    bottom: 586 * scale / 96,
                }
            };
            let edit = i == 7;
            let button = [8, 9, 10, 13, 14].contains(&i);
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
                    0x00800000 | 0x10000 | 0x80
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
            } // EM_LIMITTEXT.
            state.controls.push(control);
        }
        SendMessageW(state.controls[9], 0xf1, usize::from(options.startup), 0);
        SendMessageW(state.controls[10], 0xf1, usize::from(options.launch), 0);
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
        ShowWindow(hwnd, 5);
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
                    control_id: (SETUP_FIRST + 5) as u32,
                    item_id: 0,
                    action: 1,
                    state: 0,
                    hwnd: null_mut(),
                    dc,
                    rect: Rect {
                        left: 0,
                        top: 0,
                        right: 610,
                        bottom: 100,
                    },
                    data: 0,
                };
                draw_setup_item(&item, &state);
                assert_eq!(GetPixel(dc, 0, 0), palette.transparency_key());
                assert_eq!(GetPixel(dc, 600, 90), palette.background);
                assert_eq!(GetPixel(dc, 15, 70), palette.background);
                item.control_id = (SETUP_FIRST + 9) as u32;
                draw_setup_item(&item, &state);
                let checked = GetPixel(dc, 10, 10);
                state.checked[0] = false;
                draw_setup_item(&item, &state);
                assert_ne!(checked, GetPixel(dc, 10, 10));
                for index in [8, 9, 10, 13, 14] {
                    assert!(!setup_label(index, &state).is_empty());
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
