//! All FFI and unsafe boundaries live here; COM stays on the message-loop thread.
use crate::model::{grid, neighbor, reconcile, Rect};
use crate::shortcuts::{help_columns, help_rows, Action, Language, BINDINGS};
use crate::theme::{Palette, Theme};
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

type Handle = *mut c_void;
type Hwnd = Handle;
type Hresult = i32;

const WM_TIMER: u32 = 0x0113;
const WM_HOTKEY: u32 = 0x0312;
const WM_WAKE: u32 = 0x8001;
const WM_APPEARANCE: u32 = 0x8002;
const GAP: i32 = 6;
static THREAD: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(C)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: Point,
    private: u32,
}

#[repr(C)]
struct MonitorInfo {
    size: u32,
    monitor: Rect,
    work: Rect,
    flags: u32,
}

#[repr(C)]
struct WindowClass {
    style: u32,
    procedure: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
    class_extra: i32,
    window_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu: *const u16,
    name: *const u16,
}

#[repr(C)]
struct ListColumn {
    mask: u32,
    format: i32,
    width: i32,
    text: *mut u16,
    text_capacity: i32,
    subitem: i32,
    image: i32,
    order: i32,
    min_width: i32,
    default_width: i32,
    ideal_width: i32,
}

#[repr(C)]
struct ListItem {
    mask: u32,
    item: i32,
    subitem: i32,
    state: u32,
    state_mask: u32,
    text: *mut u16,
    text_capacity: i32,
    image: i32,
    data: isize,
    indent: i32,
    group_id: i32,
    column_count: u32,
    columns: *mut u32,
    column_formats: *mut i32,
    group: i32,
}

#[repr(C)]
struct CommonControls {
    size: u32,
    classes: u32,
}

#[repr(C)]
struct HighContrast {
    size: u32,
    flags: u32,
    scheme: *mut u16,
}

#[repr(C)]
struct Notification {
    from: Hwnd,
    id: usize,
    code: u32,
}

#[repr(C)]
struct CustomDraw {
    notification: Notification,
    stage: u32,
    dc: Handle,
    rect: Rect,
    item: usize,
    state: u32,
    data: isize,
}

type SubclassCallback = unsafe extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize;
type EventCallback = unsafe extern "system" fn(Handle, u32, Hwnd, i32, i32, u32, u32);

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(callback: unsafe extern "system" fn(Hwnd, isize) -> i32, data: isize) -> i32;
    fn IsWindow(hwnd: Hwnd) -> i32;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn IsIconic(hwnd: Hwnd) -> i32;
    fn IsZoomed(hwnd: Hwnd) -> i32;
    fn GetWindow(hwnd: Hwnd, command: u32) -> Hwnd;
    #[cfg(target_pointer_width = "64")]
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    #[cfg(target_pointer_width = "64")]
    fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
    #[cfg(target_pointer_width = "32")]
    fn GetWindowLongW(hwnd: Hwnd, index: i32) -> i32;
    #[cfg(target_pointer_width = "32")]
    fn SetWindowLongW(hwnd: Hwnd, index: i32, value: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn GetForegroundWindow() -> Hwnd;
    fn GetShellWindow() -> Hwnd;
    fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn MonitorFromWindow(hwnd: Hwnd, flags: u32) -> Handle;
    fn GetMonitorInfoW(monitor: Handle, info: *mut MonitorInfo) -> i32;
    fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn ShowWindowAsync(hwnd: Hwnd, command: i32) -> i32;
    fn RegisterHotKey(hwnd: Hwnd, id: i32, modifiers: u32, key: u32) -> i32;
    fn UnregisterHotKey(hwnd: Hwnd, id: i32) -> i32;
    fn SetWinEventHook(
        min: u32,
        max: u32,
        module: Handle,
        callback: EventCallback,
        pid: u32,
        tid: u32,
        flags: u32,
    ) -> Handle;
    fn UnhookWinEvent(hook: Handle) -> i32;
    fn SetTimer(hwnd: Hwnd, id: usize, milliseconds: u32, callback: *const c_void) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
    fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32, remove: u32) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostThreadMessageW(thread: u32, message: u32, wparam: usize, lparam: isize) -> i32;
    fn PostMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> i32;
    fn SetProcessDpiAwarenessContext(context: Handle) -> i32;
    fn RegisterClassW(class: *const WindowClass) -> u16;
    fn CreateWindowExW(
        extended: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: Handle,
        instance: Handle,
        data: Handle,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn ShowWindow(hwnd: Hwnd, command: i32) -> i32;
    fn SetWindowTextW(hwnd: Hwnd, text: *const u16) -> i32;
    fn SendMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    fn GetAncestor(hwnd: Hwnd, flags: u32) -> Hwnd;
    fn GetDpiForWindow(hwnd: Hwnd) -> u32;
    fn SetFocus(hwnd: Hwnd) -> Hwnd;
    fn MoveWindow(hwnd: Hwnd, x: i32, y: i32, width: i32, height: i32, repaint: i32) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    fn LoadIconW(instance: Handle, name: *const u16) -> Handle;
    fn SystemParametersInfoW(action: u32, parameter: u32, data: Handle, flags: u32) -> i32;
    fn GetSysColor(index: i32) -> u32;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn DrawTextW(dc: Handle, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
}

#[link(name = "comctl32")]
extern "system" {
    fn InitCommonControlsEx(controls: *const CommonControls) -> i32;
    fn SetWindowSubclass(hwnd: Hwnd, callback: SubclassCallback, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(hwnd: Hwnd, callback: SubclassCallback, id: usize) -> i32;
    fn DefSubclassProc(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
}

#[link(name = "uxtheme")]
extern "system" {
    fn SetWindowTheme(hwnd: Hwnd, app: *const u16, id: *const u16) -> Hresult;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        key: Handle,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: Handle,
        size: *mut u32,
    ) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strikeout: u32,
        charset: u32,
        output_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
    fn CreateSolidBrush(color: u32) -> Handle;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
    fn SetBkColor(dc: Handle, color: u32) -> u32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn SaveDC(dc: Handle) -> i32;
    fn RestoreDC(dc: Handle, saved: i32) -> i32;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcessId() -> u32;
    fn CreateMutexW(attributes: *const c_void, owner: i32, name: *const u16) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetLastError() -> u32;
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetUserDefaultUILanguage() -> u16;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmGetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *mut c_void, size: u32) -> Hresult;
    fn DwmSetWindowAttribute(
        hwnd: Hwnd,
        attribute: u32,
        value: *const c_void,
        size: u32,
    ) -> Hresult;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *const c_void, flags: u32) -> Hresult;
    fn CoUninitialize();
    fn CoCreateInstance(
        class: *const Guid,
        outer: Handle,
        context: u32,
        interface: *const Guid,
        result: *mut *mut DesktopInterface,
    ) -> Hresult;
}

#[repr(C)]
struct DesktopInterface {
    vtable: *const DesktopVtable,
}

#[repr(C)]
struct DesktopVtable {
    query: unsafe extern "system" fn(*mut DesktopInterface, *const Guid, *mut Handle) -> Hresult,
    add_ref: unsafe extern "system" fn(*mut DesktopInterface) -> u32,
    release: unsafe extern "system" fn(*mut DesktopInterface) -> u32,
    contains: unsafe extern "system" fn(*mut DesktopInterface, Hwnd, *mut i32) -> Hresult,
    desktop: unsafe extern "system" fn(*mut DesktopInterface, Hwnd, *mut Guid) -> Hresult,
    move_window: unsafe extern "system" fn(*mut DesktopInterface, Hwnd, *const Guid) -> Hresult,
}

struct DesktopManager(*mut DesktopInterface);

impl DesktopManager {
    fn new() -> Result<Self, String> {
        let class = Guid {
            a: 0xaa509086,
            b: 0x5ca9,
            c: 0x4c25,
            d: [0x8f, 0x95, 0x58, 0x9d, 0x3c, 0x07, 0xb4, 0x8a],
        };
        let interface = Guid {
            a: 0xa5cd92ff,
            b: 0x29be,
            c: 0x454c,
            d: [0x8d, 0x04, 0xd8, 0x28, 0x79, 0xfb, 0x3f, 0x1b],
        };
        let mut pointer = null_mut();
        // SAFETY: COM is initialized; the GUIDs identify the documented interface.
        let hr = unsafe { CoCreateInstance(&class, null_mut(), 1, &interface, &mut pointer) };
        if hr < 0 || pointer.is_null() {
            return Err(format!("IVirtualDesktopManager unavailable: {hr:#x}"));
        }
        Ok(Self(pointer))
    }

    fn contains(&self, hwnd: Hwnd) -> Option<bool> {
        let mut value = 0;
        // SAFETY: the interface belongs to this COM thread; the output BOOL is valid.
        let hr = unsafe { ((*(*self.0).vtable).contains)(self.0, hwnd, &mut value) };
        (hr >= 0).then_some(value != 0)
    }

    fn current(&self) -> Option<Guid> {
        // SAFETY: retrieving an HWND does not transfer ownership.
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() || self.contains(hwnd) != Some(true) {
            return None;
        }
        self.desktop(hwnd)
    }

    fn desktop(&self, hwnd: Hwnd) -> Option<Guid> {
        let mut id = Guid::default();
        // SAFETY: valid interface pointer and writable output GUID.
        let hr = unsafe { ((*(*self.0).vtable).desktop)(self.0, hwnd, &mut id) };
        (hr >= 0 && id != Guid::default()).then_some(id)
    }
}

impl Drop for DesktopManager {
    fn drop(&mut self) {
        // SAFETY: release our sole owned reference before CoUninitialize.
        unsafe { ((*(*self.0).vtable).release)(self.0) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct WindowId {
    hwnd: isize,
    pid: u32,
}

impl WindowId {
    fn handle(self) -> Hwnd {
        self.hwnd as Hwnd
    }

    fn live(self) -> bool {
        let mut pid = 0;
        // SAFETY: Win32 validates the handle and writes the PID into a local variable.
        unsafe {
            IsWindow(self.handle()) != 0
                && GetWindowThreadProcessId(self.handle(), &mut pid) != 0
                && pid == self.pid
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Observed {
    id: WindowId,
    monitor: isize,
    area: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    desktop: Guid,
    windows: Vec<Observed>,
}

struct Enumeration<'a> {
    desktops: &'a DesktopManager,
    desktop: Guid,
    windows: Vec<Observed>,
    failed: bool,
}

unsafe fn window_style(hwnd: Hwnd, index: i32) -> u32 {
    #[cfg(target_pointer_width = "64")]
    // SAFETY: index is GWL_STYLE or GWL_EXSTYLE; the HWND is not dereferenced.
    unsafe {
        GetWindowLongPtrW(hwnd, index) as u32
    }
    #[cfg(target_pointer_width = "32")]
    // SAFETY: use the corresponding 32-bit function on x86.
    unsafe {
        GetWindowLongW(hwnd, index) as u32
    }
}

fn manageable(hwnd: Hwnd) -> bool {
    // SAFETY: these queries accept invalid handles and report failure.
    unsafe {
        let style = window_style(hwnd, -16);
        let extended = window_style(hwnd, -20);
        let mut pid = 0;
        !hwnd.is_null()
            && hwnd != GetShellWindow()
            && IsWindowVisible(hwnd) != 0
            && IsIconic(hwnd) == 0
            && GetWindow(hwnd, 4).is_null()
            && style & 0x00040000 != 0 // WS_THICKFRAME
            && style & 0x40000000 == 0 // WS_CHILD
            && extended & (0x80 | 0x08000000) == 0 // TOOLWINDOW, NOACTIVATE
            && GetWindowThreadProcessId(hwnd, &mut pid) != 0
            && pid != GetCurrentProcessId()
    }
}

unsafe extern "system" fn enumerate(hwnd: Hwnd, data: isize) -> i32 {
    // SAFETY: EnumWindows synchronously forwards the original Enumeration pointer.
    let context = unsafe { &mut *(data as *mut Enumeration<'_>) };
    // SAFETY: these Win32 queries accept HWNDs supplied by EnumWindows.
    unsafe {
        if !manageable(hwnd) || IsZoomed(hwnd) != 0 {
            return 1;
        }
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 {
            context.failed = true;
            return 0;
        }
        match context.desktops.contains(hwnd) {
            Some(false) => return 1,
            None => {
                context.failed = true;
                return 0;
            }
            Some(true) => {}
        }
        match context.desktops.desktop(hwnd) {
            Some(id) if id == context.desktop => {}
            Some(_) => return 1, // Includes pinned windows with a different original GUID.
            None => {
                context.failed = true;
                return 0;
            }
        }
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(hwnd, 14, (&mut cloaked as *mut u32).cast(), 4) < 0 {
            context.failed = true;
            return 0;
        }
        if cloaked != 0 {
            return 1;
        }
        let monitor = MonitorFromWindow(hwnd, 2);
        let mut info = MonitorInfo {
            size: size_of::<MonitorInfo>() as u32,
            monitor: Rect::default(),
            work: Rect::default(),
            flags: 0,
        };
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            context.failed = true;
            return 0;
        }
        context.windows.push(Observed {
            id: WindowId {
                hwnd: hwnd as isize,
                pid,
            },
            monitor: monitor as isize,
            area: info.work,
        });
    }
    1
}

fn snapshot(desktops: &DesktopManager) -> Option<Snapshot> {
    let desktop = desktops.current()?;
    let mut context = Enumeration {
        desktops,
        desktop,
        windows: Vec::new(),
        failed: false,
    };
    // SAFETY: context outlives the synchronous EnumWindows call.
    let ok = unsafe { EnumWindows(enumerate, (&mut context as *mut Enumeration<'_>) as isize) };
    if ok == 0 || context.failed || desktops.current()? != desktop {
        return None;
    }
    context.windows.sort_by_key(|window| window.id);
    Some(Snapshot {
        desktop,
        windows: context.windows,
    })
}

struct State {
    orders: BTreeMap<(Guid, isize), Vec<WindowId>>,
    floating: HashSet<(isize, u32)>,
    pending: Option<Snapshot>,
    applied: Option<Snapshot>,
    paused: bool,
    dragging: Option<isize>,
    dirty: bool,
}

impl State {
    fn new() -> Self {
        Self {
            orders: BTreeMap::new(),
            floating: HashSet::new(),
            pending: None,
            applied: None,
            paused: false,
            dragging: None,
            dirty: true,
        }
    }

    fn is_floating(&self, id: WindowId) -> bool {
        self.floating.contains(&(id.hwnd, id.pid))
    }

    fn refresh(&mut self, desktops: &DesktopManager) {
        if let Some(hwnd) = self.dragging {
            // SAFETY: check whether the window being dragged still exists.
            if unsafe { IsWindow(hwnd as Hwnd) } == 0 {
                self.dragging = None;
            }
        }
        if self.paused || self.dragging.is_some() {
            return;
        }
        // At idle, check only the desktop GUID and work areas without enumeration.
        if !self.dirty {
            if let Some(applied) = &self.applied {
                if desktops.current() == Some(applied.desktop)
                    && applied
                        .windows
                        .iter()
                        .all(|w| monitor_area(w.monitor) == Some(w.area))
                {
                    return;
                }
            }
        }
        let Some(current) = snapshot(desktops) else {
            self.pending = None;
            self.dirty = true;
            return;
        };
        if self.pending.as_ref() != Some(&current) {
            self.pending = Some(current);
            return;
        }
        if !self.dirty && self.applied.as_ref() == Some(&current) {
            return;
        }
        self.floating
            .retain(|&(hwnd, pid)| WindowId { hwnd, pid }.live());
        // Preserve other desktops' order without accumulating dead handles.
        self.orders.retain(|_, order| {
            order.retain(|id| id.live());
            !order.is_empty()
        });
        let mut groups: BTreeMap<isize, (Rect, Vec<WindowId>)> = BTreeMap::new();
        for window in &current.windows {
            if !self.is_floating(window.id) {
                groups
                    .entry(window.monitor)
                    .or_insert_with(|| (window.area, Vec::new()))
                    .1
                    .push(window.id);
            }
        }
        // Remove stale groups only on the current desktop.
        self.orders.retain(|&(desktop, monitor), _| {
            desktop != current.desktop || groups.contains_key(&monitor)
        });
        let mut success = true;
        for (&monitor, (area, observed)) in &groups {
            let order = self.orders.entry((current.desktop, monitor)).or_default();
            reconcile(order, observed);
            let cells = grid(*area, order.len(), GAP);
            if cells.len() != order.len() {
                success = false;
                continue;
            }
            for (&id, cell) in order.iter().zip(cells) {
                if desktops.current() != Some(current.desktop)
                    || desktops.contains(id.handle()) != Some(true)
                {
                    self.pending = None;
                    self.dirty = true;
                    return;
                }
                success &= position(id, cell);
            }
        }
        self.dirty = !success;
        self.applied = Some(current);
    }

    fn command(&mut self, action: Action, desktops: &DesktopManager) {
        if matches!(action, Action::TogglePause) {
            self.paused = !self.paused;
            eprintln!(
                "Organazio: {}",
                if self.paused {
                    "paused"
                } else {
                    "tiling enabled"
                }
            );
            self.dirty = true;
            self.pending = None;
            return;
        }
        if self.paused || self.dragging.is_some() {
            return;
        }
        // Commands must not use a previous desktop's cached state.
        let Some(current) = snapshot(desktops) else {
            return;
        };
        if self.applied.as_ref() != Some(&current) || self.pending.as_ref() != Some(&current) {
            self.dirty = true;
            return;
        }
        // SAFETY: the HWND is only passed to Win32 queries.
        let foreground = unsafe { GetForegroundWindow() };
        if !manageable(foreground)
            || desktops.contains(foreground) != Some(true)
            || desktops.desktop(foreground) != Some(current.desktop)
        {
            return;
        }
        match action {
            Action::ToggleMaximize => {
                // SAFETY: an eligible foreground window; the operation is asynchronous.
                unsafe {
                    ShowWindowAsync(foreground, if IsZoomed(foreground) != 0 { 9 } else { 3 });
                }
                self.dirty = true;
                return;
            }
            Action::Minimize => {
                // SAFETY: exclude other desktops and shell windows; SW_MINIMIZE.
                unsafe {
                    ShowWindowAsync(foreground, 6);
                }
                self.dirty = true;
                return;
            }
            Action::Close => {
                // SAFETY: normal close request; the application may prompt to save.
                if unsafe { PostMessageW(foreground, 0x0010, 0, 0) } == 0 {
                    eprintln!("Organazio: Windows rejected the close request");
                }
                return;
            }
            _ => {}
        }
        let Some(window) = current.windows.iter().find(|w| w.id.handle() == foreground) else {
            return;
        };
        if matches!(action, Action::ToggleFloating | Action::Tile) {
            let key = (window.id.hwnd, window.id.pid);
            if !self.floating.remove(&key) && matches!(action, Action::ToggleFloating) {
                self.floating.insert(key);
            }
            self.dirty = true;
            return;
        }
        let Some(order) = self.orders.get_mut(&(current.desktop, window.monitor)) else {
            return;
        };
        let Some(index) = order.iter().position(|&id| id == window.id) else {
            return;
        };
        let (direction, swap) = match action {
            Action::Focus(direction) => (direction, false),
            Action::Swap(direction) => (direction, true),
            _ => return,
        };
        let cells = grid(window.area, order.len(), GAP);
        let Some(target) = neighbor(&cells, index, direction) else {
            return;
        };
        if !swap {
            if desktops.current() == Some(current.desktop)
                && desktops.contains(order[target].handle()) == Some(true)
                && order[target].live()
            {
                // SAFETY: a live current-desktop window; Windows restrictions are respected.
                if unsafe { SetForegroundWindow(order[target].handle()) } == 0 {
                    eprintln!("Organazio: Windows rejected the focus request");
                }
            }
        } else {
            order.swap(index, target);
            self.dirty = true;
        }
    }
}

fn position(id: WindowId, cell: Rect) -> bool {
    if !id.live() {
        return false;
    }
    // SAFETY: validated HWND; output RECTs are valid stack variables.
    unsafe {
        if IsIconic(id.handle()) != 0 || IsZoomed(id.handle()) != 0 {
            return false;
        }
        let mut outer = Rect::default();
        let mut visible = Rect::default();
        if GetWindowRect(id.handle(), &mut outer) == 0
            || DwmGetWindowAttribute(
                id.handle(),
                9,
                (&mut visible as *mut Rect).cast(),
                size_of::<Rect>() as u32,
            ) < 0
        {
            return false;
        }
        if visible == cell {
            return true;
        }
        // DWM bounds exclude the invisible border; SetWindowPos includes it.
        let target = Rect {
            left: cell.left + outer.left - visible.left,
            top: cell.top + outer.top - visible.top,
            right: cell.right + outer.right - visible.right,
            bottom: cell.bottom + outer.bottom - visible.bottom,
        };
        SetWindowPos(
            id.handle(),
            null_mut(),
            target.left,
            target.top,
            target.width(),
            target.height(),
            0x0004 | 0x0010 | 0x0200 | 0x4000, // NOZORDER, NOACTIVATE, NOOWNERZORDER, ASYNC
        ) != 0
    }
}

fn monitor_area(monitor: isize) -> Option<Rect> {
    let mut info = MonitorInfo {
        size: size_of::<MonitorInfo>() as u32,
        monitor: Rect::default(),
        work: Rect::default(),
        flags: 0,
    };
    // SAFETY: the API validates HMONITOR; the structure carries its correct size.
    (unsafe { GetMonitorInfoW(monitor as Handle, &mut info) } != 0).then_some(info.work)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn system_appearance() -> (Theme, Palette) {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let mut contrast = HighContrast {
        size: size_of::<HighContrast>() as u32,
        flags: 0,
        scheme: null_mut(),
    };
    // SAFETY: read-only registry and SPI queries use valid output buffers.
    unsafe {
        let preference = RegGetValueW(
            (0x80000001u32 as i32 as isize) as Handle, // HKEY_CURRENT_USER
            wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            0x10, // RRF_RT_REG_DWORD; reject other registry types.
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        );
        let contrast_ok = SystemParametersInfoW(
            0x0042,
            contrast.size,
            (&mut contrast as *mut HighContrast).cast(),
            0,
        ) != 0;
        let theme = Theme::from_settings(
            (preference == 0 && size == 4).then_some(value),
            !contrast_ok || contrast.flags & 1 != 0,
        );
        let system = Palette {
            background: GetSysColor(5),
            text: GetSysColor(8),
            header: GetSysColor(15),
            header_text: GetSysColor(18),
        };
        (theme, Palette::for_theme(theme, system))
    }
}

#[derive(Default)]
struct PanelTheme {
    colors: Cell<Palette>,
    background: Cell<Handle>,
    header: Cell<Handle>,
    dark: Cell<bool>,
}

impl PanelTheme {
    fn update(&self, theme: Theme, colors: Palette) -> Result<bool, String> {
        let dark = theme == Theme::Dark;
        if !self.background.get().is_null()
            && self.colors.get() == colors
            && self.dark.get() == dark
        {
            return Ok(false);
        }
        // SAFETY: create owned GDI brushes; replace only when not inside a paint callback.
        unsafe {
            let background = CreateSolidBrush(colors.background);
            let header = CreateSolidBrush(colors.header);
            if background.is_null() || header.is_null() {
                let error = last_error("could not create appearance brushes");
                if !background.is_null() {
                    DeleteObject(background);
                }
                if !header.is_null() {
                    DeleteObject(header);
                }
                return Err(error);
            }
            self.colors.set(colors);
            self.dark.set(dark);
            for old in [
                self.background.replace(background),
                self.header.replace(header),
            ] {
                if !old.is_null() {
                    DeleteObject(old);
                }
            }
        }
        Ok(true)
    }
}

impl Drop for PanelTheme {
    fn drop(&mut self) {
        // SAFETY: the owner destroys all HWNDs before releasing the last Rc.
        unsafe {
            for brush in [self.background.get(), self.header.get()] {
                if !brush.is_null() {
                    DeleteObject(brush);
                }
            }
        }
    }
}

/// Read only during native callbacks while the owner's Rc is alive.
unsafe fn panel_theme_pointer(hwnd: Hwnd) -> *const PanelTheme {
    #[cfg(target_pointer_width = "64")]
    unsafe {
        GetWindowLongPtrW(hwnd, -21) as *const PanelTheme
    }
    #[cfg(target_pointer_width = "32")]
    unsafe {
        GetWindowLongW(hwnd, -21) as *const PanelTheme
    }
}

unsafe extern "system" fn themed_list_procedure(
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    id: usize,
    parent: usize,
) -> isize {
    // SAFETY: the subclass reference is our parent HWND; WM_NOTIFY data is borrowed
    // only for this call. The Rc outlives both parent and child destruction.
    unsafe {
        if message == 0x0082 {
            RemoveWindowSubclass(hwnd, themed_list_procedure, id);
        }
        if message == 0x004e && lparam != 0 {
            let notification = &*(lparam as *const Notification);
            let header = SendMessageW(hwnd, 0x101f, 0, 0) as Hwnd;
            let theme = panel_theme_pointer(parent as Hwnd);
            if notification.from == header && notification.code as i32 == -12 && !theme.is_null() {
                let theme = &*theme;
                let draw = &*(lparam as *const CustomDraw);
                if !theme.header.get().is_null() && draw.stage == 1 {
                    // Paint the entire header, including the unused trailing strip.
                    let saved = SaveDC(draw.dc);
                    if saved != 0 {
                        FillRect(draw.dc, &draw.rect, theme.header.get());
                        SetTextColor(draw.dc, theme.colors.get().header_text);
                        SetBkMode(draw.dc, 1);
                        let font = SendMessageW(header, 0x0031, 0, 0) as Handle;
                        if !font.is_null() {
                            SelectObject(draw.dc, font);
                        }
                        let language = Language::from_langid(GetUserDefaultUILanguage());
                        let captions = help_columns(language);
                        for (index, caption) in captions.iter().enumerate() {
                            let mut rect = Rect::default();
                            if SendMessageW(
                                header,
                                0x1207,
                                index,
                                (&mut rect as *mut Rect) as isize,
                            ) == 0
                            {
                                continue;
                            }
                            rect.left += (8 * GetDpiForWindow(header).max(96) / 96) as i32;
                            let caption = wide(caption);
                            DrawTextW(
                                draw.dc,
                                caption.as_ptr(),
                                (caption.len() - 1) as i32,
                                &mut rect,
                                0x0004 | 0x0020 | 0x0800 | 0x8000,
                            );
                        }
                        RestoreDC(draw.dc, saved);
                        return 4; // CDRF_SKIPDEFAULT
                    }
                }
            }
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

unsafe extern "system" fn help_procedure(
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    // SAFETY: the pointer is attached before creating children and remains alive
    // through DestroyWindow. Painting uses shared references and Cell values.
    unsafe {
        if matches!(message, 0x001a | 0x0015 | 0x031a) {
            PostMessageW(hwnd, WM_APPEARANCE, 0, 0);
        }
        let theme = panel_theme_pointer(hwnd);
        if !theme.is_null() {
            let theme = &*theme;
            if !theme.background.get().is_null() {
                if message == 0x0014 {
                    let mut rect = Rect::default();
                    GetClientRect(hwnd, &mut rect);
                    FillRect(wparam as Handle, &rect, theme.background.get());
                    return 1;
                }
                if message == 0x0138 {
                    SetTextColor(wparam as Handle, theme.colors.get().text);
                    SetBkColor(wparam as Handle, theme.colors.get().background);
                    SetBkMode(wparam as Handle, 1);
                    return theme.background.get() as isize;
                }
            }
        }
    }
    if message == 0x0010 // WM_CLOSE: never quit the manager when the panel closes.
        || message == 0x02e0 // WM_DPICHANGED: recompute fonts/layout on the next opening.
        || (message == 0x0006 && wparam & 0xffff == 0)
    // WA_INACTIVE
    {
        // SAFETY: this callback receives our live window; hiding is non-destructive.
        unsafe {
            ShowWindow(hwnd, 0);
        }
        return 0;
    }
    // SAFETY: forward unhandled messages using the original Win32 arguments.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[derive(Default)]
struct HelpWindow {
    hwnd: Hwnd,
    children: [Hwnd; 3], // Heading, report list, dismissal hint.
    fonts: [Handle; 2],
    previous: Option<WindowId>,
    theme: Option<Rc<PanelTheme>>,
}

impl HelpWindow {
    fn create(&mut self, area: Rect) -> Result<(), String> {
        if !self.hwnd.is_null() {
            return Ok(());
        }
        // SAFETY: all pointers are null-terminated strings or valid stack structures.
        // The class callback is static; child controls are owned by our HWND.
        unsafe {
            let controls = CommonControls {
                size: size_of::<CommonControls>() as u32,
                classes: 1,
            };
            if InitCommonControlsEx(&controls) == 0 {
                return Err(last_error("could not initialize native list controls"));
            }
            let instance = GetModuleHandleW(null());
            let name = wide("Organazio.Shortcuts");
            let class = WindowClass {
                style: 0,
                procedure: help_procedure,
                class_extra: 0,
                window_extra: 0,
                instance,
                // MAKEINTRESOURCE: Win32 interprets this value as an ID, not an address.
                icon: LoadIconW(instance, std::ptr::without_provenance::<u16>(1)),
                cursor: LoadCursorW(null_mut(), 32512usize as *const u16),
                background: null_mut(), // Painted using the active palette.
                menu: null(),
                name: name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 && GetLastError() != 1410 {
                return Err(last_error("could not register the shortcut panel class"));
            }
            self.hwnd = CreateWindowExW(
                0x80,
                name.as_ptr(),
                wide("Organazio").as_ptr(),
                0x80000000 | 0x00800000, // WS_POPUP | WS_BORDER, initially hidden.
                area.left,
                area.top,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if self.hwnd.is_null() {
                return Err(last_error("could not create the shortcut panel"));
            }
            let theme = Rc::new(PanelTheme::default());
            #[cfg(target_pointer_width = "64")]
            SetWindowLongPtrW(self.hwnd, -21, Rc::as_ptr(&theme) as isize);
            #[cfg(target_pointer_width = "32")]
            SetWindowLongW(self.hwnd, -21, Rc::as_ptr(&theme) as i32);
            self.theme = Some(theme);
            for (index, control) in ["STATIC", "SysListView32", "STATIC"].iter().enumerate() {
                let extra = if index == 1 {
                    0x0001 | 0x0004 | 0x0008 | 0x8000
                } else {
                    0
                };
                self.children[index] = CreateWindowExW(
                    0,
                    wide(control).as_ptr(),
                    null(),
                    0x40000000 | 0x10000000 | extra, // WS_CHILD | WS_VISIBLE
                    0,
                    0,
                    1,
                    1,
                    self.hwnd,
                    null_mut(),
                    instance,
                    null_mut(),
                );
                if self.children[index].is_null() {
                    let error = last_error("could not create a shortcut panel control");
                    self.destroy();
                    return Err(error);
                }
            }
            SendMessageW(self.children[1], 0x1036, 0, 0x10000 | 0x0020 | 0x4000);
            if SetWindowSubclass(
                self.children[1],
                themed_list_procedure,
                1,
                self.hwnd as usize,
            ) == 0
            {
                let error = last_error("could not attach the themed table header");
                self.destroy();
                return Err(error);
            }
            SetWindowTheme(self.children[1], wide("Explorer").as_ptr(), null());
            let header = SendMessageW(self.children[1], 0x101f, 0, 0) as Hwnd;
            SetWindowTheme(header, wide("").as_ptr(), wide("").as_ptr());
        }
        Ok(())
    }

    fn refresh_theme(&self) -> Result<(), String> {
        let (appearance, colors) = system_appearance();
        self.apply_theme(appearance, colors)
    }

    fn apply_theme(&self, appearance: Theme, colors: Palette) -> Result<(), String> {
        let Some(theme) = &self.theme else {
            return Ok(());
        };
        let changed = theme.update(appearance, colors)?;
        // SAFETY: HWNDs remain owned; list messages carry COLORREF values, not pointers.
        unsafe {
            let list = self.children[1];
            SendMessageW(list, 0x1001, 0, colors.background as isize);
            SendMessageW(list, 0x1024, 0, colors.text as isize);
            SendMessageW(list, 0x1026, 0, colors.background as isize);
            if changed {
                let dark = i32::from(appearance == Theme::Dark);
                DwmSetWindowAttribute(self.hwnd, 20, (&dark as *const i32).cast(), 4);
            }
            for child in [
                self.hwnd,
                self.children[0],
                list,
                self.children[2],
                SendMessageW(list, 0x101f, 0, 0) as Hwnd,
            ] {
                InvalidateRect(child, null(), 1);
            }
        }
        Ok(())
    }

    fn populate(&mut self, language: Language, dpi: u32) -> Result<(), String> {
        let scale = |value: i32| (value * dpi as i32 / 96).max(1);
        // SAFETY: children are live, and SendMessage copies text synchronously.
        // Fonts are replaced only after all controls stop referring to the old ones.
        unsafe {
            let face = wide("Segoe UI Emoji");
            let fonts = [
                CreateFontW(
                    -scale(20),
                    0,
                    0,
                    0,
                    600,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    face.as_ptr(),
                ),
                CreateFontW(
                    -scale(14),
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    face.as_ptr(),
                ),
            ];
            if fonts.iter().any(|font| font.is_null()) {
                for font in fonts {
                    if !font.is_null() {
                        DeleteObject(font);
                    }
                }
                return Err(last_error("could not create shortcut panel fonts"));
            }
            for (index, &child) in self.children.iter().enumerate() {
                SendMessageW(child, 0x0030, fonts[usize::from(index != 0)] as usize, 1);
            }
            for old in std::mem::replace(&mut self.fonts, fonts) {
                if !old.is_null() {
                    DeleteObject(old);
                }
            }
            SetWindowTextW(
                self.children[0],
                wide(language.text(
                    "🐉 Organazio · Keyboard shortcuts",
                    "🐉 Organazio · Сочетания клавиш",
                ))
                .as_ptr(),
            );
            SetWindowTextW(
                self.children[2],
                wide(language.text(
                    "Esc / Alt+H / click outside to close",
                    "Esc / Alt+H / клик вне окна — закрыть",
                ))
                .as_ptr(),
            );
            let mut client = Rect::default();
            if GetClientRect(self.hwnd, &mut client) == 0 {
                return Err(last_error("could not measure the shortcut panel"));
            }
            let padding = scale(16);
            let width = (client.width() - 2 * padding).max(1);
            let table_top = scale(60);
            let table_height = (client.height() - table_top - scale(48)).max(1);
            if MoveWindow(self.children[0], padding, padding, width, scale(36), 1) == 0
                || MoveWindow(self.children[1], padding, table_top, width, table_height, 1) == 0
                || MoveWindow(
                    self.children[2],
                    padding,
                    client.height() - scale(32),
                    width,
                    scale(24),
                    1,
                ) == 0
            {
                return Err(last_error("could not position shortcut panel controls"));
            }
            let list = self.children[1];
            SendMessageW(list, 0x1009, 0, 0); // LVM_DELETEALLITEMS
            for _ in 0..3 {
                if SendMessageW(list, 0x101c, 0, 0) == 0 {
                    break;
                }
            }
            let icon_width = scale(44).min(width / 8);
            let key_width = scale(260).min(width / 2);
            let captions = help_columns(language);
            let columns = [
                (captions[0], icon_width),
                (captions[1], key_width),
                (
                    captions[2],
                    (width - icon_width - key_width - scale(20)).max(1),
                ),
            ];
            for (index, (caption, width)) in columns.iter().enumerate() {
                let mut text = wide(caption);
                let column = ListColumn {
                    mask: 0x000f,
                    format: 0,
                    width: *width,
                    text: text.as_mut_ptr(),
                    subitem: index as i32,
                    ..std::mem::zeroed()
                };
                if SendMessageW(list, 0x1061, index, (&column as *const ListColumn) as isize) == -1
                {
                    return Err("could not insert a shortcut table column".into());
                }
            }
            for (row_index, row) in help_rows(language).iter().enumerate() {
                for (column, text) in [row.emoji, row.keys.as_str(), row.description]
                    .iter()
                    .enumerate()
                {
                    let mut text = wide(text);
                    let item = ListItem {
                        mask: 1,
                        item: row_index as i32,
                        subitem: column as i32,
                        text: text.as_mut_ptr(),
                        ..std::mem::zeroed()
                    };
                    let message = if column == 0 { 0x104d } else { 0x1074 };
                    let result = SendMessageW(
                        list,
                        message,
                        row_index,
                        (&item as *const ListItem) as isize,
                    );
                    if (column == 0 && result == -1) || (column != 0 && result == 0) {
                        return Err("could not insert a shortcut table cell".into());
                    }
                }
            }
        }
        Ok(())
    }

    fn toggle(&mut self, desktops: &DesktopManager) -> Result<(), String> {
        // SAFETY: window queries do not transfer ownership or dereference the HWND.
        let foreground = unsafe { GetForegroundWindow() };
        if !self.hwnd.is_null() {
            match desktops.contains(self.hwnd) {
                Some(false) => self.destroy(),
                None => {
                    self.hide(desktops, false);
                    return Err("could not determine the panel's desktop".into());
                }
                Some(true) => {
                    if unsafe { IsWindowVisible(self.hwnd) } != 0 {
                        self.hide(desktops, true);
                        return Ok(());
                    }
                }
            }
        }
        // SAFETY: get the foreground monitor; Win32 validates the handle.
        let monitor = unsafe { MonitorFromWindow(foreground, 2) };
        let area = monitor_area(monitor as isize).ok_or("could not locate the active monitor")?;
        self.create(area)?;
        // SAFETY: move only our hidden panel to the target monitor before querying DPI.
        unsafe {
            SetWindowPos(
                self.hwnd,
                null_mut(),
                area.left,
                area.top,
                1,
                1,
                0x0004 | 0x0010,
            );
        }
        let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96);
        let scale = |value: i32| value * dpi as i32 / 96;
        let width = scale(720).min((area.width() - scale(32)).max(1));
        let height = scale(600).min((area.height() - scale(32)).max(1));
        // SAFETY: size and center our own still-hidden window.
        if unsafe {
            SetWindowPos(
                self.hwnd,
                null_mut(),
                area.left + (area.width() - width) / 2,
                area.top + (area.height() - height) / 2,
                width,
                height,
                0x0004 | 0x0010,
            )
        } == 0
        {
            return Err(last_error("could not position the shortcut panel"));
        }
        // SAFETY: returns the current user's display-language identifier.
        self.populate(
            Language::from_langid(unsafe { GetUserDefaultUILanguage() }),
            dpi,
        )?;
        self.refresh_theme()?;
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(foreground, &mut pid);
        }
        self.previous = (!foreground.is_null()).then_some(WindowId {
            hwnd: foreground as isize,
            pid,
        });
        // SAFETY: explicit hotkey invocation permits activating our own tool window.
        unsafe {
            ShowWindow(self.hwnd, 5);
            if SetForegroundWindow(self.hwnd) == 0 {
                ShowWindow(self.hwnd, 0);
                return Err("Windows rejected activation of the shortcut panel".into());
            }
            SetFocus(self.children[1]);
        }
        Ok(())
    }

    fn dismiss_key(&mut self, message: &Msg, desktops: &DesktopManager) -> bool {
        if self.hwnd.is_null() || message.message != 0x0100 || message.wparam != 0x1b {
            return false;
        }
        // SAFETY: GetAncestor validates the message HWND; GA_ROOT includes children.
        if unsafe { GetAncestor(message.hwnd, 2) } != self.hwnd {
            return false;
        }
        self.hide(desktops, true);
        true
    }

    fn hide(&mut self, desktops: &DesktopManager, restore: bool) {
        if self.hwnd.is_null() {
            return;
        }
        // SAFETY: we own the panel; hiding it never affects managed application windows.
        unsafe {
            ShowWindow(self.hwnd, 0);
        }
        if let Some(previous) = self
            .previous
            .take()
            .filter(|id| restore && id.live() && desktops.contains(id.handle()) == Some(true))
        {
            // SAFETY: an explicit dismissal restores only a live current-desktop window.
            unsafe {
                SetForegroundWindow(previous.handle());
            }
        }
    }

    fn destroy(&mut self) {
        // SAFETY: destroying the parent destroys its children; fonts are released afterwards.
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            for font in self.fonts {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
        }
        self.hwnd = null_mut();
        self.children = [null_mut(); 3];
        self.fonts = [null_mut(); 2];
        self.previous = None;
        self.theme = None;
    }
}

impl Drop for HelpWindow {
    fn drop(&mut self) {
        self.destroy();
    }
}

unsafe extern "system" fn event_callback(
    _hook: Handle,
    event: u32,
    hwnd: Hwnd,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    let relevant = match event {
        3 | 0x000a | 0x000b | 0x0016 | 0x0017 => true,
        0x8000..=0x8003 | 0x800b => object == 0 && child == 0,
        _ => false,
    };
    if relevant && !hwnd.is_null() {
        // SAFETY: the queue exists before hook registration; the callback only posts events.
        unsafe {
            PostThreadMessageW(
                THREAD.load(Ordering::Relaxed),
                WM_WAKE,
                event as usize,
                hwnd as isize,
            );
        }
    }
}

#[derive(Default)]
struct Resources {
    mutex: Handle,
    hooks: Vec<Handle>,
    hotkeys: Vec<i32>,
    timer: usize,
    com: bool,
}

impl Drop for Resources {
    fn drop(&mut self) {
        // SAFETY: this thread acquired these resources; null resources are skipped.
        unsafe {
            if self.timer != 0 {
                KillTimer(null_mut(), self.timer);
            }
            for &id in &self.hotkeys {
                UnregisterHotKey(null_mut(), id);
            }
            for &hook in &self.hooks {
                UnhookWinEvent(hook);
            }
            if !self.mutex.is_null() {
                CloseHandle(self.mutex);
            }
            if self.com {
                CoUninitialize();
            }
        }
        THREAD.store(0, Ordering::Relaxed);
    }
}

fn last_error(context: &str) -> String {
    format!("{context}: {}", std::io::Error::last_os_error())
}

pub fn run() -> Result<(), String> {
    let mut resources = Resources::default();
    let mutex_name: Vec<u16> = "Local\\Organazio.SingleInstance"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: the name is null-terminated; pointer ownership is not transferred.
    resources.mutex = unsafe { CreateMutexW(null(), 0, mutex_name.as_ptr()) };
    if resources.mutex.is_null() {
        return Err(last_error("could not create the single-instance mutex"));
    }
    // SAFETY: read the error immediately after CreateMutexW.
    if unsafe { GetLastError() } == 183 {
        return Err("Organazio is already running".into());
    }
    // SAFETY: called once before window operations; PER_MONITOR_AWARE_V2.
    if unsafe { SetProcessDpiAwarenessContext(-4isize as Handle) } == 0 {
        return Err(last_error("could not enable per-monitor DPI awareness"));
    }
    // SAFETY: COM STA is initialized and released on the same thread.
    unsafe {
        let hr = CoInitializeEx(null(), 2); // STA
        if hr < 0 {
            return Err(format!("could not initialize COM: {hr:#x}"));
        }
        resources.com = true;
    }
    // Declared after resources so the interface is released before COM teardown.
    let desktops = DesktopManager::new()?;
    let mut help = HelpWindow::default();
    // SAFETY: Msg is a Win32 POD; PeekMessage creates this thread's message queue.
    let mut msg: Msg = unsafe { std::mem::zeroed() };
    unsafe {
        PeekMessageW(&mut msg, null_mut(), 0, 0, 0);
        THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
    }
    for (id, &(modifiers, key, _)) in BINDINGS.iter().enumerate() {
        // SAFETY: thread hotkey with a unique ID; registration is checked.
        if unsafe { RegisterHotKey(null_mut(), id as i32, modifiers | 0x4000, key) } == 0 {
            return Err(last_error(&format!("could not register hotkey #{id}")));
        }
        resources.hotkeys.push(id as i32);
    }
    for (min, max) in [(3, 3), (0x000a, 0x0017), (0x8000, 0x800b)] {
        // SAFETY: callback uses the WinEvent ABI and lives for the process; OUTOFCONTEXT.
        let hook = unsafe { SetWinEventHook(min, max, null_mut(), event_callback, 0, 0, 0) };
        if hook.is_null() {
            return Err(last_error("could not subscribe to window events"));
        }
        resources.hooks.push(hook);
    }
    // SAFETY: thread timer; its messages are handled below.
    resources.timer = unsafe { SetTimer(null_mut(), 0, 250, null()) };
    if resources.timer == 0 {
        return Err(last_error("could not create the timer"));
    }
    eprintln!(
        "Organazio v{}: running. Alt+Shift+P to pause, Alt+Shift+E to exit.",
        env!("CARGO_PKG_VERSION")
    );
    let mut state = State::new();
    loop {
        // SAFETY: msg is a valid output structure; no HWND filter is applied.
        let result = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if result == -1 {
            return Err(last_error("message queue failed"));
        }
        if result == 0 {
            break;
        }
        if help.dismiss_key(&msg, &desktops) {
            continue;
        }
        match msg.message {
            WM_HOTKEY if msg.hwnd.is_null() => {
                if let Some(&(_, _, action)) = BINDINGS.get(msg.wparam) {
                    if matches!(action, Action::Exit) {
                        break;
                    }
                    if matches!(action, Action::Help) {
                        if let Err(error) = help.toggle(&desktops) {
                            eprintln!("Organazio: {error}");
                        }
                        continue;
                    }
                    state.command(action, &desktops);
                }
            }
            WM_WAKE => {
                match msg.wparam as u32 {
                    0x000a => state.dragging = Some(msg.lparam),
                    0x000b => state.dragging = None,
                    0x8001 => {
                        state.floating.retain(|&(hwnd, _)| hwnd != msg.lparam);
                        state.orders.retain(|_, order| {
                            order.retain(|id| id.hwnd != msg.lparam);
                            !order.is_empty()
                        });
                        if state.dragging == Some(msg.lparam) {
                            state.dragging = None;
                        }
                    }
                    _ => {}
                }
                // Focus may change due to our own commands; it needs no new layout.
                if msg.wparam != 3 {
                    state.dirty = true;
                }
            }
            WM_TIMER if msg.hwnd.is_null() && msg.wparam == resources.timer => {
                state.refresh(&desktops)
            }
            WM_APPEARANCE if !msg.hwnd.is_null() && msg.hwnd == help.hwnd => {
                if let Err(error) = help.refresh_theme() {
                    eprintln!("Organazio: {error}");
                }
            }
            _ => {
                // SAFETY: standard dispatch, including internal COM messages.
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[link(name = "user32")]
    extern "system" {
        fn GetDC(hwnd: Hwnd) -> Handle;
        fn ReleaseDC(hwnd: Hwnd, dc: Handle) -> i32;
        fn SetThreadDpiAwarenessContext(context: Handle) -> Handle;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(dc: Handle) -> Handle;
        fn CreateCompatibleBitmap(dc: Handle, width: i32, height: i32) -> Handle;
        fn DeleteDC(dc: Handle) -> i32;
        fn GetPixel(dc: Handle, x: i32, y: i32) -> u32;
    }

    struct DpiGuard(Handle);
    impl Drop for DpiGuard {
        fn drop(&mut self) {
            // SAFETY: restore only this test thread's previous awareness context.
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }

    struct Capture {
        dc: Handle,
        bitmap: Handle,
        old: Handle,
    }
    impl Drop for Capture {
        fn drop(&mut self) {
            // SAFETY: restore the DC's old bitmap before deleting owned GDI resources.
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bitmap);
                DeleteDC(self.dc);
            }
        }
    }

    #[test]
    #[ignore = "opt-in native hidden-window rendering; no system preference changes"]
    fn native_panel_palettes() {
        // SAFETY: all HWNDs, buffers, and drawing resources below belong to this test.
        // No COM desktop manager, hooks, global hotkeys, or other application HWNDs.
        unsafe {
            let _dpi = DpiGuard(SetThreadDpiAwarenessContext(-4isize as Handle));
            let mut panel = HelpWindow::default();
            panel
                .create(Rect {
                    left: 0,
                    top: 0,
                    right: 720,
                    bottom: 600,
                })
                .unwrap();
            assert_ne!(
                SetWindowPos(panel.hwnd, null_mut(), 0, 0, 720, 600, 0x0014),
                0
            );
            panel.populate(Language::English, 96).unwrap();
            let screen = GetDC(null_mut());
            let dc = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, 720, 600);
            ReleaseDC(null_mut(), screen);
            assert!(!dc.is_null() && !bitmap.is_null());
            let _capture = Capture {
                dc,
                bitmap,
                old: SelectObject(dc, bitmap),
            };
            let header = SendMessageW(panel.children[1], 0x101f, 0, 0) as Hwnd;
            let mut root_rect = Rect::default();
            let mut header_rect = Rect::default();
            assert_ne!(GetWindowRect(panel.hwnd, &mut root_rect), 0);
            assert_ne!(GetWindowRect(header, &mut header_rect), 0);
            for mode in [Theme::Light, Theme::Dark, Theme::System] {
                let colors = Palette::for_theme(
                    mode,
                    Palette {
                        background: 0,
                        text: 0xffffff,
                        header: 0,
                        header_text: 0xffffff,
                    },
                );
                panel.apply_theme(mode, colors).unwrap();
                let brush = panel.theme.as_ref().unwrap().background.get();
                panel.apply_theme(mode, colors).unwrap();
                assert_eq!(
                    brush,
                    panel.theme.as_ref().unwrap().background.get(),
                    "unchanged colors must reuse brushes"
                );
                assert_eq!(
                    SendMessageW(panel.children[1], 0x1000, 0, 0) as u32,
                    colors.background
                );
                assert_eq!(
                    SendMessageW(panel.children[1], 0x1023, 0, 0) as u32,
                    colors.text
                );
                // WM_PRINT without PRF_CHECKVISIBLE renders our hidden native controls.
                SendMessageW(panel.hwnd, 0x0317, dc as usize, 0x001e);
                assert_eq!(
                    GetPixel(dc, 6, 6),
                    colors.background,
                    "{mode:?} panel background"
                );
                for (x, y) in [(650, 30), (650, 530), (650, 580)] {
                    assert_eq!(
                        GetPixel(dc, x, y),
                        colors.background,
                        "{mode:?} title/table/footer background at {x},{y}"
                    );
                }
                assert_eq!(
                    GetPixel(
                        dc,
                        header_rect.right - root_rect.left - 30,
                        header_rect.top - root_rect.top + 3
                    ),
                    colors.header,
                    "{mode:?} header background"
                );
            }
            // A real WM_SETTINGCHANGE must queue the same update consumed by run().
            SendMessageW(panel.hwnd, 0x001a, 0, 0);
            let mut message: Msg = std::mem::zeroed();
            assert_ne!(
                PeekMessageW(&mut message, panel.hwnd, WM_APPEARANCE, WM_APPEARANCE, 1),
                0
            );
            panel.refresh_theme().unwrap();
            assert_eq!(
                panel.theme.as_ref().unwrap().colors.get(),
                system_appearance().1
            );
            assert_eq!(
                IsWindowVisible(panel.hwnd),
                0,
                "test window must stay hidden"
            );
        }
    }

    #[test]
    fn ffi_structures_match_windows_abi() {
        assert_eq!(size_of::<Guid>(), 16);
        assert_eq!(size_of::<Rect>(), 16);
        assert_eq!(size_of::<MonitorInfo>(), 40);
        assert_eq!(size_of::<DesktopVtable>(), 6 * size_of::<usize>());
        assert_eq!(
            size_of::<HighContrast>(),
            if cfg!(target_pointer_width = "64") {
                16
            } else {
                12
            }
        );
        assert_eq!(
            size_of::<Notification>(),
            if cfg!(target_pointer_width = "64") {
                24
            } else {
                12
            }
        );
        assert_eq!(
            size_of::<CustomDraw>(),
            if cfg!(target_pointer_width = "64") {
                80
            } else {
                48
            }
        );
        assert_eq!(
            size_of::<ListColumn>(),
            if cfg!(target_pointer_width = "64") {
                56
            } else {
                44
            }
        );
        assert_eq!(
            size_of::<ListItem>(),
            if cfg!(target_pointer_width = "64") {
                88
            } else {
                60
            }
        );
        assert_eq!(
            size_of::<WindowClass>(),
            if cfg!(target_pointer_width = "64") {
                72
            } else {
                40
            }
        );
        assert_eq!(
            size_of::<Msg>(),
            if cfg!(target_pointer_width = "64") {
                48
            } else {
                32
            }
        );
    }
}
