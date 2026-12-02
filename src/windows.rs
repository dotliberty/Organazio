//! All FFI and unsafe boundaries live here; COM stays on the message-loop thread.
use crate::model::{
    bounds_match, centered_rect, drag_position, floating_rect, neighbor, popup_rect, reconcile,
    Direction, GridLayout, Rect, StartupGate,
};
use crate::shortcuts::{help_sections, Action, ActionSource, Language, BINDINGS, MENU_ACTIONS};
use crate::theme::{Palette, Theme, WORDMARK};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

type Handle = *mut c_void;
type Hwnd = Handle;
type Hresult = i32;

const WM_TIMER: u32 = 0x0113;
const WM_HOTKEY: u32 = 0x0312;
const WM_WAKE: u32 = 0x8001;
const WM_APPEARANCE: u32 = 0x8002;
const WM_PANEL_COMMAND: u32 = 0x8003;
const WM_PANEL_LAYOUT: u32 = 0x8004;
const MENU_ID: usize = 100;
const BACK_ID: usize = MENU_ID + MENU_ACTIONS.len();
const ESC_ID: usize = BACK_ID + 1;
const HOME_SIZE: (i32, i32) = (640, 420);
const KEYS_SIZE: (i32, i32) = (1100, 720);
const STATIC_ID: usize = 200;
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

#[derive(Clone, Copy, Default)]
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
struct HighContrast {
    size: u32,
    flags: u32,
    scheme: *mut u16,
}

#[repr(C)]
struct DrawItem {
    control_type: u32,
    control_id: u32,
    item_id: u32,
    action: u32,
    state: u32,
    hwnd: Hwnd,
    dc: Handle,
    rect: Rect,
    data: usize,
}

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
    fn MonitorFromPoint(point: Point, flags: u32) -> Handle;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn ClientToScreen(hwnd: Hwnd, point: *mut Point) -> i32;
    fn SetCapture(hwnd: Hwnd) -> Hwnd;
    fn GetCapture() -> Hwnd;
    fn ReleaseCapture() -> i32;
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
    fn GetWindowTextW(hwnd: Hwnd, text: *mut u16, count: i32) -> i32;
    fn SendMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    fn GetAncestor(hwnd: Hwnd, flags: u32) -> Hwnd;
    fn GetDpiForWindow(hwnd: Hwnd) -> u32;
    fn SetFocus(hwnd: Hwnd) -> Hwnd;
    fn GetFocus() -> Hwnd;
    fn GetDlgCtrlID(hwnd: Hwnd) -> i32;
    fn IsDialogMessageW(hwnd: Hwnd, message: *mut Msg) -> i32;
    fn MoveWindow(hwnd: Hwnd, x: i32, y: i32, width: i32, height: i32, repaint: i32) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    fn LoadIconW(instance: Handle, name: *const u16) -> Handle;
    fn SystemParametersInfoW(action: u32, parameter: u32, data: Handle, flags: u32) -> i32;
    fn GetSysColor(index: i32) -> u32;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn DrawTextW(dc: Handle, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
    fn SetLayeredWindowAttributes(hwnd: Hwnd, color: u32, alpha: u8, flags: u32) -> i32;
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
    fn SetDCPenColor(dc: Handle, color: u32) -> u32;
    fn RoundRect(
        dc: Handle,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn MoveToEx(dc: Handle, x: i32, y: i32, previous: *mut Point) -> i32;
    fn LineTo(dc: Handle, x: i32, y: i32) -> i32;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
    fn SetBkColor(dc: Handle, color: u32) -> u32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn SaveDC(dc: Handle) -> i32;
    fn RestoreDC(dc: Handle, saved: i32) -> i32;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn GetStockObject(index: i32) -> Handle;
    fn SetDCBrushColor(dc: Handle, color: u32) -> u32;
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

unsafe fn set_window_style(hwnd: Hwnd, index: i32, value: u32) -> bool {
    // SAFETY: our HWNDs have nonzero style/ex-style values, so zero reports failure.
    #[cfg(target_pointer_width = "64")]
    unsafe {
        SetWindowLongPtrW(hwnd, index, value as isize) != 0
    }
    #[cfg(target_pointer_width = "32")]
    unsafe {
        SetWindowLongW(hwnd, index, value as i32) != 0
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

#[derive(Default)]
struct Group {
    order: Vec<WindowId>,
    layout: GridLayout,
}

impl Group {
    fn reconcile(&mut self, observed: &[WindowId]) {
        let changed = self.order.len() != observed.len()
            || self.order.iter().any(|id| !observed.contains(id));
        reconcile(&mut self.order, observed);
        if changed {
            self.layout = GridLayout::new(self.order.len());
        }
    }

    fn retain(&mut self, mut keep: impl FnMut(&WindowId) -> bool) -> bool {
        let old = self.order.len();
        self.order.retain(|id| keep(id));
        if self.order.len() != old {
            self.layout = GridLayout::new(self.order.len());
        }
        !self.order.is_empty()
    }
}

struct ResizeSession {
    id: WindowId,
    snapshot: Snapshot,
    monitor: isize,
    area: Rect,
    order: Vec<WindowId>,
    before: Rect,
    initial: GridLayout,
    preview: Vec<Rect>,
    promotion: Option<Direction>,
}

impl ResizeSession {
    fn layout_at(&mut self, after: Rect) -> GridLayout {
        let mut layout = self.initial.clone();
        if let Some(index) = self.order.iter().position(|&id| id == self.id) {
            if self.promotion.is_none() {
                self.promotion =
                    self.initial
                        .promotion_direction(self.area, index, self.before, after, GAP);
            }
            if let Some(side) = self.promotion {
                if layout.promote(self.area, index, side, after, GAP) {
                    return layout;
                }
            }
            layout.resize(self.area, index, self.before, after, GAP);
        }
        layout
    }

    fn neighbor_updates(&self, cells: &[Rect]) -> Vec<(WindowId, Rect)> {
        self.order
            .iter()
            .zip(cells)
            .enumerate()
            .filter(|(index, (id, cell))| {
                **id != self.id && self.preview.get(*index) != Some(*cell)
            })
            .map(|(_, (&id, &cell))| (id, cell))
            .collect()
    }

    fn matches(&self, current: &Snapshot, group: &Group) -> bool {
        self.snapshot == *current
            && self.order == group.order
            && current.windows.iter().any(|window| {
                window.id == self.id && window.monitor == self.monitor && window.area == self.area
            })
    }
}

struct State {
    groups: BTreeMap<(Guid, isize), Group>,
    floating: BTreeMap<WindowId, bool>,
    pending: Option<Snapshot>,
    applied: Option<Snapshot>,
    paused: bool,
    dragging: Option<isize>,
    resize: Option<ResizeSession>,
    dirty: bool,
}

impl State {
    fn new() -> Self {
        Self {
            groups: BTreeMap::new(),
            floating: BTreeMap::new(),
            pending: None,
            applied: None,
            paused: false,
            dragging: None,
            resize: None,
            dirty: true,
        }
    }

    fn is_floating(&self, id: WindowId) -> bool {
        self.floating.contains_key(&id)
    }

    fn can_begin_resize(&self, current: &Snapshot) -> bool {
        !self.paused && self.applied.as_ref() == Some(current)
    }

    fn layout_verified(&self, desktops: &DesktopManager) -> bool {
        if self.paused || self.dragging.is_some() || self.dirty {
            return false;
        }
        let Some(current) = snapshot(desktops) else {
            return false;
        };
        if self.applied.as_ref() != Some(&current) || self.pending.as_ref() != Some(&current) {
            return false;
        }
        for window in current.windows.iter().filter(|w| !self.is_floating(w.id)) {
            let Some(group) = self.groups.get(&(current.desktop, window.monitor)) else {
                return false;
            };
            let Some(index) = group.order.iter().position(|&id| id == window.id) else {
                return false;
            };
            let cells = group.layout.cells(window.area, GAP);
            let Some(&expected) = cells.get(index) else {
                return false;
            };
            let Some(actual) = visible_bounds(window.id) else {
                return false;
            };
            if !bounds_match(expected, actual) || desktops.current() != Some(current.desktop) {
                return false;
            }
        }
        desktops.current() == Some(current.desktop)
    }

    fn begin_interaction(&mut self, hwnd: isize, desktops: &DesktopManager) {
        self.dragging = Some(hwnd);
        self.resize = None;
        if self.paused {
            return;
        }
        let Some(current) = snapshot(desktops) else {
            return;
        };
        if !self.can_begin_resize(&current) {
            return;
        }
        let Some(window) = current.windows.iter().find(|w| w.id.hwnd == hwnd) else {
            return;
        };
        if self.is_floating(window.id) {
            return;
        }
        let Some(group) = self.groups.get(&(current.desktop, window.monitor)) else {
            return;
        };
        let Some(index) = group.order.iter().position(|&id| id == window.id) else {
            return;
        };
        let cells = group.layout.cells(window.area, GAP);
        let Some(&before) = cells.get(index) else {
            return;
        };
        self.resize = Some(ResizeSession {
            id: window.id,
            monitor: window.monitor,
            area: window.area,
            order: group.order.clone(),
            before,
            initial: group.layout.clone(),
            preview: cells,
            promotion: None,
            snapshot: current,
        });
    }

    fn finish_interaction(&mut self, hwnd: isize, desktops: &DesktopManager) {
        if self.dragging != Some(hwnd) {
            return;
        }
        self.dragging = None;
        let candidate = self.resize.take();
        self.dirty = true;
        self.pending = None;
        let Some(mut candidate) = candidate else {
            return;
        };
        if self.paused || !candidate.id.live() || self.is_floating(candidate.id) {
            return;
        }
        let Some(current) = snapshot(desktops) else {
            return;
        };
        let Some(group) = self.groups.get_mut(&(current.desktop, candidate.monitor)) else {
            return;
        };
        if !candidate.matches(&current, group) {
            return;
        }
        let Some(after) = visible_bounds(candidate.id) else {
            return;
        };
        group.layout = candidate.layout_at(after);
    }

    fn update_resize(&mut self, desktops: &DesktopManager) {
        let Some(mut candidate) = self.resize.take() else {
            return;
        };
        if self.paused || !candidate.id.live() || self.is_floating(candidate.id) {
            return;
        }
        let Some(current) = snapshot(desktops) else {
            return;
        };
        let Some(group) = self.groups.get(&(current.desktop, candidate.monitor)) else {
            return;
        };
        if !candidate.matches(&current, group) {
            return;
        }
        let Some(after) = visible_bounds(candidate.id) else {
            return;
        };
        let cells = candidate.layout_at(after).cells(candidate.area, GAP);
        if cells.len() != candidate.order.len() {
            return;
        }
        for (id, cell) in candidate.neighbor_updates(&cells) {
            if !id.live()
                || desktops.current() != Some(current.desktop)
                || desktops.contains(id.handle()) != Some(true)
                || !position(id, cell)
            {
                self.dirty = true;
                return;
            }
        }
        candidate.preview = cells;
        self.resize = Some(candidate);
    }

    fn refresh(&mut self, desktops: &DesktopManager) {
        if self.resize.as_ref().is_some_and(|candidate| {
            desktops.current() != Some(candidate.snapshot.desktop)
                || monitor_area(candidate.monitor) != Some(candidate.area)
        }) {
            self.resize = None;
        }
        if let Some(hwnd) = self.dragging {
            // SAFETY: check whether the window being dragged still exists.
            if unsafe { IsWindow(hwnd as Hwnd) } == 0 {
                self.dragging = None;
                self.resize = None;
            }
        }
        if self.paused || self.dragging.is_some() {
            if self.dragging.is_some() {
                self.update_resize(desktops);
            }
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
        self.floating.retain(|id, _| id.live());
        // Preserve other desktops' order without accumulating dead handles.
        self.groups.retain(|_, group| group.retain(|id| id.live()));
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
        self.groups.retain(|&(desktop, monitor), _| {
            desktop != current.desktop || groups.contains_key(&monitor)
        });
        let mut success = true;
        for (&monitor, (area, observed)) in &groups {
            let group = self.groups.entry((current.desktop, monitor)).or_default();
            group.reconcile(observed);
            let cells = group.layout.cells(*area, GAP);
            if cells.len() != group.order.len() {
                success = false;
                continue;
            }
            for (&id, cell) in group.order.iter().zip(cells) {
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
            self.resize = None;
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
            if let Some(&original_topmost) = self.floating.get(&window.id) {
                if set_topmost(window.id, original_topmost) {
                    self.floating.remove(&window.id);
                } else {
                    eprintln!("Organazio: could not restore the window's original layer");
                }
            } else if matches!(action, Action::ToggleFloating) {
                let Some(before) = visible_bounds(window.id) else {
                    return;
                };
                let Some(target) = floating_rect(window.area, before) else {
                    return;
                };
                // SAFETY: read the style of the validated current window.
                let original_topmost = unsafe { window_style(foreground, -20) } & 8 != 0;
                if position_with_layer(window.id, target, Some(true)) {
                    self.floating.insert(window.id, original_topmost);
                } else {
                    eprintln!("Organazio: could not move the window to the floating layer");
                }
            }
            self.dirty = true;
            return;
        }
        let Some(group) = self.groups.get_mut(&(current.desktop, window.monitor)) else {
            return;
        };
        let Some(index) = group.order.iter().position(|&id| id == window.id) else {
            return;
        };
        let (direction, swap) = match action {
            Action::Focus(direction) => (direction, false),
            Action::Swap(direction) => (direction, true),
            _ => return,
        };
        let cells = group.layout.cells(window.area, GAP);
        let Some(target) = neighbor(&cells, index, direction) else {
            return;
        };
        if !swap {
            if desktops.current() == Some(current.desktop)
                && desktops.contains(group.order[target].handle()) == Some(true)
                && group.order[target].live()
            {
                // SAFETY: a live current-desktop window; Windows restrictions are respected.
                if unsafe { SetForegroundWindow(group.order[target].handle()) } == 0 {
                    eprintln!("Organazio: Windows rejected the focus request");
                }
            }
        } else {
            group.order.swap(index, target);
            self.dirty = true;
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        for (&id, &original_topmost) in &self.floating {
            if id.live() && !set_topmost(id, original_topmost) {
                eprintln!("Organazio: could not restore a floating window's original layer");
            }
        }
    }
}

fn set_topmost(id: WindowId, topmost: bool) -> bool {
    // SAFETY: validate HWND/PID before changing only the window's Z-order.
    id.live()
        && unsafe {
            SetWindowPos(
                id.handle(),
                if topmost {
                    -1isize as Hwnd
                } else {
                    -2isize as Hwnd
                },
                0,
                0,
                0,
                0,
                0x0001 | 0x0002 | 0x0010 | 0x0200 | 0x4000,
            ) != 0
        }
}

fn visible_bounds(id: WindowId) -> Option<Rect> {
    if !id.live() {
        return None;
    }
    let mut rect = Rect::default();
    // SAFETY: a validated HWND and correctly sized writable DWM RECT.
    let result = unsafe {
        DwmGetWindowAttribute(
            id.handle(),
            9,
            (&mut rect as *mut Rect).cast(),
            size_of::<Rect>() as u32,
        )
    };
    (result >= 0 && rect.width() > 0 && rect.height() > 0).then_some(rect)
}

fn position(id: WindowId, cell: Rect) -> bool {
    position_with_layer(id, cell, None)
}

fn position_with_layer(id: WindowId, cell: Rect, topmost: Option<bool>) -> bool {
    if !id.live() {
        return false;
    }
    // SAFETY: validated HWND; output RECTs are valid stack variables.
    unsafe {
        if IsIconic(id.handle()) != 0 || IsZoomed(id.handle()) != 0 {
            return false;
        }
        let mut outer = Rect::default();
        let Some(visible) = visible_bounds(id) else {
            return false;
        };
        if GetWindowRect(id.handle(), &mut outer) == 0 {
            return false;
        }
        if visible == cell && topmost.is_none() {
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
            match topmost {
                Some(true) => -1isize as Hwnd,
                Some(false) => -2isize as Hwnd,
                None => null_mut(),
            },
            target.left,
            target.top,
            target.width(),
            target.height(),
            0x0010 | 0x0200 | 0x4000 | if topmost.is_none() { 0x0004 } else { 0 },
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

fn pointer_screen(message: &Msg) -> Option<Point> {
    let mut point = Point {
        x: message.lparam as i16 as i32,
        y: (message.lparam >> 16) as i16 as i32,
    };
    // SAFETY: mouse messages carry signed client coordinates for their HWND.
    (unsafe { ClientToScreen(message.hwnd, &mut point) } != 0).then_some(point)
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
    cutout: Cell<Handle>,
    transparent: Cell<bool>,
    dark: Cell<bool>,
    system_colors: Cell<bool>,
    key_font: Cell<Handle>,
    section_font: Cell<Handle>,
    shortcut_page: Cell<bool>,
    layout_pending: Cell<bool>,
}

impl PanelTheme {
    fn surface(&self) -> Handle {
        if self.transparent.get() {
            self.cutout.get()
        } else {
            self.background.get()
        }
    }

    fn outline(&self) -> u32 {
        if self.system_colors.get() {
            self.colors.get().text
        } else {
            self.colors.get().outline()
        }
    }

    fn update(&self, theme: Theme, colors: Palette) -> Result<bool, String> {
        let dark = theme == Theme::Dark;
        if !self.background.get().is_null()
            && self.colors.get() == colors
            && self.dark.get() == dark
            && self.system_colors.get() == (theme == Theme::System)
        {
            return Ok(false);
        }
        // SAFETY: create owned GDI brushes; replace only when not inside a paint callback.
        unsafe {
            let background = CreateSolidBrush(colors.background);
            let header = CreateSolidBrush(colors.header);
            let cutout = CreateSolidBrush(colors.transparency_key());
            if background.is_null() || header.is_null() || cutout.is_null() {
                let error = last_error("could not create appearance brushes");
                if !background.is_null() {
                    DeleteObject(background);
                }
                if !header.is_null() {
                    DeleteObject(header);
                }
                if !cutout.is_null() {
                    DeleteObject(cutout);
                }
                return Err(error);
            }
            self.colors.set(colors);
            self.dark.set(dark);
            self.system_colors.set(theme == Theme::System);
            for old in [
                self.background.replace(background),
                self.header.replace(header),
                self.cutout.replace(cutout),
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
            for brush in [self.background.get(), self.header.get(), self.cutout.get()] {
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

/// Paint original terminal-block lettering in the existing draggable heading.
unsafe fn draw_wordmark(item: &DrawItem, theme: &PanelTheme) {
    // SAFETY: the owner-draw DC is borrowed; stock brushes require no allocation.
    unsafe {
        let saved = SaveDC(item.dc);
        if saved == 0 {
            return;
        }
        FillRect(item.dc, &item.rect, theme.surface());
        let dpi = GetDpiForWindow(item.hwnd).max(96) as i32;
        let columns = WORDMARK.len() as i32 * 5 - 1;
        let stroke = (dpi / 96).max(1);
        let cx = (7 * dpi / 96)
            .min((item.rect.width() - 2 * stroke) / columns)
            .max(1);
        let cy = (6 * dpi / 96)
            .min((item.rect.height() - 2 * stroke) / 7)
            .max(1);
        let left = item.rect.left + (item.rect.width() - columns * cx) / 2;
        let top = item.rect.top + (item.rect.height() - 7 * cy) / 2;
        for (outline, color) in [
            (stroke, theme.colors.get().wordmark_outline()),
            (0, theme.colors.get().text),
        ] {
            SetDCBrushColor(item.dc, color);
            for (index, glyph) in WORDMARK.iter().enumerate() {
                for (row, bits) in glyph.iter().enumerate() {
                    for column in 0..4 {
                        if bits & (1 << (3 - column)) == 0 {
                            continue;
                        }
                        let x = left + (index as i32 * 5 + column) * cx;
                        let y = top + row as i32 * cy;
                        let rect = Rect {
                            left: x - outline,
                            top: y - outline,
                            right: x + cx + outline,
                            bottom: y + cy + outline,
                        };
                        FillRect(item.dc, &rect, GetStockObject(18));
                    }
                }
            }
        }
        RestoreDC(item.dc, saved);
    }
}

unsafe fn paint_text(dc: Handle, text: &str, mut rect: Rect, font: Handle, color: u32, flags: u32) {
    // SAFETY: the DC and font are borrowed for this native drawing operation.
    unsafe {
        SelectObject(dc, font);
        SetTextColor(dc, color);
        SetBkMode(dc, 1);
        let text = wide(text);
        DrawTextW(
            dc,
            text.as_ptr(),
            (text.len() - 1) as i32,
            &mut rect,
            flags | 0x0020 | 0x0800,
        );
    }
}

unsafe fn rounded_frame(dc: Handle, rect: Rect, color: u32, radius: i32) {
    // SAFETY: stock pens and brushes are not owned by the painter.
    unsafe {
        SelectObject(dc, GetStockObject(19));
        SelectObject(dc, GetStockObject(5)); // NULL_BRUSH
        SetDCPenColor(dc, color);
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

unsafe fn draw_key(dc: Handle, keys: &str, mut rect: Rect, theme: &PanelTheme, scale: i32) {
    unsafe {
        let text = wide(keys);
        SelectObject(dc, theme.key_font.get());
        let mut measured = Rect::default();
        DrawTextW(
            dc,
            text.as_ptr(),
            (text.len() - 1) as i32,
            &mut measured,
            0x0400 | 0x0020 | 0x0800,
        );
        rect.right = rect
            .right
            .min(rect.left + measured.width() + 16 * scale / 96);
        rounded_frame(dc, rect, theme.outline(), (6 * scale / 96).max(2));
        paint_text(
            dc,
            keys,
            rect,
            theme.key_font.get(),
            theme.colors.get().text,
            0x0001 | 0x0004,
        );
    }
}

unsafe fn draw_shortcuts(item: &DrawItem, theme: &PanelTheme) {
    unsafe {
        let saved = SaveDC(item.dc);
        if saved == 0 {
            return;
        }
        FillRect(item.dc, &item.rect, theme.background.get());
        let scale = (item.rect.width() * 96 / 1052)
            .min(item.rect.height() * 96 / 510)
            .max(1);
        let s = |n| n * scale / 96;
        let language = Language::from_langid(GetUserDefaultUILanguage());
        let font = SendMessageW(item.hwnd, 0x0031, 0, 0) as Handle;
        for (index, (section, rows)) in help_sections(language).iter().enumerate() {
            let x = s((index as i32 % 2) * 542);
            let y = s((index as i32 / 2) * 300);
            paint_text(
                item.dc,
                section.title(language),
                Rect {
                    left: x,
                    top: y,
                    right: x + s(510),
                    bottom: y + s(26),
                },
                theme.section_font.get(),
                if theme.system_colors.get() {
                    theme.colors.get().text
                } else {
                    theme.colors.get().secondary()
                },
                0x0004,
            );
            for (row_index, row) in rows.iter().enumerate() {
                let top = y + s(36 + row_index as i32 * 38);
                paint_text(
                    item.dc,
                    row.description,
                    Rect {
                        left: x,
                        top,
                        right: x + s(192),
                        bottom: top + s(30),
                    },
                    font,
                    theme.colors.get().text,
                    0x0004,
                );
                draw_key(
                    item.dc,
                    &row.keys,
                    Rect {
                        left: x + s(206),
                        top,
                        right: x + s(510),
                        bottom: top + s(30),
                    },
                    theme,
                    scale,
                );
            }
        }
        RestoreDC(item.dc, saved);
    }
}

unsafe fn button_surface(item: &DrawItem, theme: &PanelTheme) {
    unsafe {
        FillRect(item.dc, &item.rect, theme.surface());
        let active = item.state & (1 | 0x10 | 0x40) != 0;
        SelectObject(
            item.dc,
            if active {
                theme.header.get()
            } else {
                theme.background.get()
            },
        );
        SelectObject(item.dc, GetStockObject(19));
        SetDCPenColor(
            item.dc,
            if active {
                theme.colors.get().text
            } else {
                theme.outline()
            },
        );
        let radius = (10 * GetDpiForWindow(item.hwnd).max(96) as i32 / 96).max(2);
        RoundRect(
            item.dc,
            item.rect.left,
            item.rect.top,
            item.rect.right,
            item.rect.bottom,
            radius,
            radius,
        );
    }
}

unsafe fn draw_escape(item: &DrawItem, theme: &PanelTheme) {
    unsafe {
        let saved = SaveDC(item.dc);
        if saved == 0 {
            return;
        }
        button_surface(item, theme);
        let mut text = [0u16; 64];
        let length = GetWindowTextW(item.hwnd, text.as_mut_ptr(), 64) as usize;
        let scale = (item.rect.height() * 96 / 40).max(1);
        let s = |n| n * scale / 96;
        let key = Rect {
            left: item.rect.left + s(12),
            top: item.rect.top + s(8),
            right: item.rect.left + s(64),
            bottom: item.rect.bottom - s(8),
        };
        draw_key(item.dc, "Esc", key, theme, scale);
        let label = Rect {
            left: item.rect.left + s(76),
            ..item.rect
        };
        let caption = String::from_utf16_lossy(&text[..length]);
        paint_text(
            item.dc,
            caption.strip_prefix("Esc — ").unwrap_or(&caption),
            label,
            SendMessageW(item.hwnd, 0x0031, 0, 0) as Handle,
            theme.colors.get().text,
            0x0004,
        );
        RestoreDC(item.dc, saved);
    }
}

unsafe fn draw_menu_icon(dc: Handle, rect: Rect, action: Action, resumed: bool, color: u32) {
    unsafe {
        let x = |n| rect.left + n * rect.width() / 32;
        let y = |n| rect.top + n * rect.height() / 32;
        SelectObject(dc, GetStockObject(19));
        SelectObject(dc, GetStockObject(5));
        SetDCPenColor(dc, color);
        let line = |points: &[(i32, i32)]| {
            if let Some(&(a, b)) = points.first() {
                MoveToEx(dc, x(a), y(b), null_mut());
                for &(a, b) in &points[1..] {
                    LineTo(dc, x(a), y(b));
                }
            }
        };
        match action {
            Action::Shortcuts => {
                RoundRect(dc, x(1), y(6), x(31), y(26), x(4) - x(0), y(4) - y(0));
                for row in [11, 16] {
                    for column in [6, 11, 16, 21, 26] {
                        line(&[(column, row), (column + 2, row)]);
                    }
                }
                line(&[(8, 21), (24, 21)]);
            }
            Action::TogglePause => {
                RoundRect(dc, x(5), y(2), x(27), y(30), x(5) - x(0), y(5) - y(0));
                if resumed {
                    line(&[(12, 9), (22, 16), (12, 23), (12, 9)]);
                } else {
                    line(&[(12, 9), (12, 23)]);
                    line(&[(20, 9), (20, 23)]);
                }
            }
            Action::Exit => {
                line(&[(5, 4), (22, 1), (22, 31), (5, 28), (5, 4)]);
                line(&[(23, 6), (29, 6), (29, 27), (23, 27)]);
                line(&[(18, 16), (19, 16)]);
            }
            Action::CheckUpdates => {
                line(&[(16, 3), (16, 23), (8, 15)]);
                line(&[(16, 23), (24, 15)]);
                line(&[(5, 24), (5, 29), (27, 29), (27, 24)]);
            }
            _ => {}
        }
    }
}

/// Draw all menu tiles with the same fonts, palette, and native focus state.
unsafe fn draw_tile(item: &DrawItem, theme: &PanelTheme) {
    // SAFETY: WM_DRAWITEM borrows this DC; SaveDC/RestoreDC preserve its state.
    unsafe {
        if item.control_id as usize == ESC_ID {
            draw_escape(item, theme);
            return;
        }
        let saved = SaveDC(item.dc);
        if saved == 0 {
            return;
        }
        let colors = theme.colors.get();
        let back = item.control_id as usize == BACK_ID;
        button_surface(item, theme);
        SetTextColor(item.dc, colors.text);
        SetBkMode(item.dc, 1);
        let font = SendMessageW(item.hwnd, 0x0031, 0, 0) as Handle;
        if !font.is_null() {
            SelectObject(item.dc, font);
        }
        let mut text = [0u16; 64];
        let length = if back {
            text[0] = '←' as u16;
            1
        } else {
            GetWindowTextW(item.hwnd, text.as_mut_ptr(), text.len() as i32)
        };
        let dpi = GetDpiForWindow(item.hwnd).max(96) as i32;
        let mut label = item.rect;
        if !back {
            label.left += 64 * dpi / 96;
            label.right -= 12 * dpi / 96;
        }
        DrawTextW(
            item.dc,
            text.as_ptr(),
            length,
            &mut label,
            0x0001 | 0x0004 | 0x0020 | 0x0800,
        );
        if !back {
            if let Some(action) = (item.control_id as usize)
                .checked_sub(MENU_ID)
                .and_then(|i| MENU_ACTIONS.get(i))
            {
                let mut icon = item.rect;
                let size = (32 * dpi / 96).min(item.rect.height() - 8).max(1);
                icon.left += 20 * dpi / 96;
                icon.right = icon.left + size;
                icon.top += (item.rect.height() - size) / 2;
                icon.bottom = icon.top + size;
                let label = String::from_utf16_lossy(&text[..length as usize]);
                draw_menu_icon(
                    item.dc,
                    icon,
                    *action,
                    label == "Resume" || label == "Продолжить",
                    colors.text,
                );
            }
        }
        RestoreDC(item.dc, saved);
    }
}

unsafe extern "system" fn panel_procedure(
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
        if message == 0x0111 && lparam != 0 && wparam >> 16 == 0 {
            PostMessageW(hwnd, WM_PANEL_COMMAND, wparam & 0xffff, 0);
            return 0;
        }
        let theme = panel_theme_pointer(hwnd);
        if message == 0x02e0 && lparam != 0 {
            let rect = &*(lparam as *const Rect);
            SetWindowPos(
                hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                0x0014,
            );
            if !theme.is_null() {
                (*theme).layout_pending.set(true);
            }
            PostMessageW(hwnd, WM_PANEL_LAYOUT, 0, 0);
            return 0;
        }
        if matches!(message, 0x001f | 0x0215) {
            if message == 0x001f && GetCapture() == hwnd {
                ReleaseCapture();
            }
            PostMessageW(hwnd, WM_PANEL_LAYOUT, 0, 0);
        }
        if !theme.is_null() {
            let theme = &*theme;
            if !theme.background.get().is_null() {
                if message == 0x002b && lparam != 0 {
                    let item = &*(lparam as *const DrawItem);
                    if item.control_type == 4 {
                        draw_tile(item, theme);
                        return 1;
                    }
                    if item.control_type == 5 {
                        match item.control_id as usize - STATIC_ID {
                            1 => draw_shortcuts(item, theme),
                            _ => draw_wordmark(item, theme),
                        }
                        return 1;
                    }
                }
                if message == 0x0014 {
                    let mut rect = Rect::default();
                    GetClientRect(hwnd, &mut rect);
                    FillRect(wparam as Handle, &rect, theme.surface());
                    if theme.shortcut_page.get() {
                        let dc = wparam as Handle;
                        let saved = SaveDC(dc);
                        if saved != 0 {
                            let s = |n| n * rect.width() / KEYS_SIZE.0;
                            SelectObject(dc, GetStockObject(19));
                            SetDCPenColor(dc, theme.outline());
                            MoveToEx(dc, s(24), rect.bottom - s(64), null_mut());
                            LineTo(dc, rect.right - s(24), rect.bottom - s(64));
                            RestoreDC(dc, saved);
                        }
                    }
                    return 1;
                }
                if message == 0x0138 {
                    SetTextColor(wparam as Handle, theme.colors.get().text);
                    SetBkColor(
                        wparam as Handle,
                        if theme.transparent.get() {
                            theme.colors.get().transparency_key()
                        } else {
                            theme.colors.get().background
                        },
                    );
                    SetBkMode(wparam as Handle, 1);
                    return theme.surface() as isize;
                }
            }
        }
    }
    if message == 0x0010 // WM_CLOSE: never quit the manager when the panel closes.
        || (message == 0x0006 && wparam & 0xffff == 0)
    // WA_INACTIVE
    {
        // SAFETY: this callback receives our live window; hiding is non-destructive.
        unsafe {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            ShowWindow(hwnd, 0);
        }
        return 0;
    }
    // SAFETY: forward unhandled messages using the original Win32 arguments.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[derive(Default)]
struct PanelWindow {
    hwnd: Hwnd,
    children: [Hwnd; 3], // Wordmark, shortcuts, title.
    fonts: [Handle; 3],
    font_dpi: u32,
    buttons: [Hwnd; MENU_ACTIONS.len() + 2],
    page: Page,
    anchor: Point,
    area: Rect,
    drag: Option<PanelDrag>,
    previous: Option<WindowId>,
    theme: Option<Rc<PanelTheme>>,
}

#[derive(Clone, Copy)]
struct PanelDrag {
    origin: Point,
    pressed: Point,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Home,
    Shortcuts,
}

fn ui_font(face: &str, size: i32, weight: i32, dpi: u32) -> Handle {
    // SAFETY: face is null-terminated and CreateFont copies it.
    unsafe {
        CreateFontW(
            -(size * dpi as i32 / 96).max(1),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            wide(face).as_ptr(),
        )
    }
}

fn register_ui_class(
    name: &[u16],
    procedure: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
) -> Result<Handle, String> {
    // SAFETY: the native class uses a static procedure and copies its name.
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WindowClass {
            style: 0,
            procedure,
            class_extra: 0,
            window_extra: 0,
            instance,
            icon: LoadIconW(instance, std::ptr::without_provenance::<u16>(1)),
            cursor: LoadCursorW(null_mut(), 32512usize as *const u16),
            background: null_mut(),
            menu: null(),
            name: name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 && GetLastError() != 1410 {
            return Err(last_error("could not register a UI window class"));
        }
        Ok(instance)
    }
}

unsafe extern "system" fn startup_procedure(
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    unsafe {
        if matches!(message, 0x001a | 0x0015 | 0x031a) {
            PostMessageW(hwnd, WM_APPEARANCE, 0, 0);
        }
        if message == 0x0010 {
            return 0;
        } // Only readiness confirmation or manager exit closes this window.
        if message == 0x0021 {
            return 3;
        } // MA_NOACTIVATE
        if message == 0x0084 {
            return -1;
        } // HTTRANSPARENT
        let theme = panel_theme_pointer(hwnd);
        if !theme.is_null() {
            if message == 0x002b && lparam != 0 {
                draw_wordmark(&*(lparam as *const DrawItem), &*theme);
                return 1;
            }
            if message == 0x0014 {
                let mut rect = Rect::default();
                GetClientRect(hwnd, &mut rect);
                FillRect(wparam as Handle, &rect, (*theme).surface());
                return 1;
            }
        }
        if message == 0x02e0 && lparam != 0 {
            let rect = &*(lparam as *const Rect);
            SetWindowPos(
                hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                0x0014,
            );
            let mut client = Rect::default();
            GetClientRect(hwnd, &mut client);
            let margin = 16 * GetDpiForWindow(hwnd).max(96) as i32 / 96;
            MoveWindow(
                GetWindow(hwnd, 5),
                margin,
                margin,
                (client.width() - 2 * margin).max(1),
                (client.height() - 2 * margin).max(1),
                1,
            );
            return 0;
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

struct StartupWindow {
    hwnd: Hwnd,
    wordmark: Hwnd,
    theme: Rc<PanelTheme>,
    gate: StartupGate,
    clock: Instant,
}

impl StartupWindow {
    fn create(show: bool) -> Result<Self, String> {
        let mut window = Self {
            hwnd: null_mut(),
            wordmark: null_mut(),
            theme: Rc::new(PanelTheme::default()),
            gate: StartupGate::default(),
            clock: Instant::now(),
        };
        let (appearance, colors) = system_appearance();
        window.theme.transparent.set(true);
        window.theme.update(appearance, colors)?;
        let name = wide("Organazio.Startup");
        let instance = register_ui_class(&name, startup_procedure)?;
        unsafe {
            let mut cursor = Point::default();
            if GetCursorPos(&mut cursor) == 0 {
                return Err(last_error("could not locate the cursor"));
            }
            let area =
                monitor_area(MonitorFromPoint(cursor, 2) as isize).ok_or("no startup monitor")?;
            window.hwnd = CreateWindowExW(
                0x80 | 8 | 0x08000000 | 0x20 | 0x80000,
                name.as_ptr(),
                wide("Organazio").as_ptr(),
                0x80000000,
                area.left,
                area.top,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if window.hwnd.is_null() {
                return Err(last_error("could not create the startup logo"));
            }
            #[cfg(target_pointer_width = "64")]
            SetWindowLongPtrW(window.hwnd, -21, Rc::as_ptr(&window.theme) as isize);
            #[cfg(target_pointer_width = "32")]
            SetWindowLongW(window.hwnd, -21, Rc::as_ptr(&window.theme) as i32);
            if SetLayeredWindowAttributes(window.hwnd, colors.transparency_key(), 255, 1) == 0 {
                return Err(last_error("could not enable startup transparency"));
            }
            let dpi = GetDpiForWindow(window.hwnd).max(96) as i32;
            let rect = centered_rect(area, (420 * dpi / 96, 112 * dpi / 96))
                .ok_or("no startup work area")?;
            if SetWindowPos(
                window.hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                0x0014,
            ) == 0
            {
                return Err(last_error("could not position the startup logo"));
            }
            let margin = 16 * dpi / 96;
            window.wordmark = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Organazio").as_ptr(),
                0x40000000 | 0x10000000 | 0x000d,
                margin,
                margin,
                (rect.width() - 2 * margin).max(1),
                (rect.height() - 2 * margin).max(1),
                window.hwnd,
                STATIC_ID as Handle,
                instance,
                null_mut(),
            );
            if window.wordmark.is_null() {
                return Err(last_error("could not create the startup wordmark"));
            }
            if show {
                ShowWindow(window.hwnd, 8);
            }
        }
        Ok(window)
    }

    fn refresh_theme(&self) -> Result<(), String> {
        let (appearance, colors) = system_appearance();
        self.apply_theme(appearance, colors)
    }

    fn apply_theme(&self, appearance: Theme, colors: Palette) -> Result<(), String> {
        let changed = self.theme.update(appearance, colors)?;
        if unsafe { SetLayeredWindowAttributes(self.hwnd, colors.transparency_key(), 255, 1) } == 0
        {
            return Err(last_error("could not update startup transparency"));
        }
        if changed {
            unsafe {
                InvalidateRect(self.hwnd, null(), 1);
                InvalidateRect(self.wordmark, null(), 1);
            }
        }
        Ok(())
    }

    fn update(&mut self, successful: bool) {
        if self.hwnd.is_null() {
            return;
        }
        self.observe_at(
            self.clock.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
            successful,
        );
    }

    fn observe_at(&mut self, now_ms: u64, successful: bool) {
        if self.gate.observe(now_ms, successful) {
            self.close();
        }
    }

    fn close(&mut self) {
        if !self.hwnd.is_null() {
            unsafe {
                DestroyWindow(self.hwnd);
            }
            self.hwnd = null_mut();
            self.wordmark = null_mut();
        }
    }
}

impl Drop for StartupWindow {
    fn drop(&mut self) {
        self.close();
    }
}

impl PanelWindow {
    fn create(&mut self, area: Rect) -> Result<(), String> {
        self.area = area;
        if !self.hwnd.is_null() {
            return Ok(());
        }
        // SAFETY: all pointers are null-terminated strings or valid stack structures.
        // The class callback is static; child controls are owned by our HWND.
        unsafe {
            let name = wide("Organazio.Panel");
            let instance = register_ui_class(&name, panel_procedure)?;
            self.hwnd = CreateWindowExW(
                0x80 | 0x10000 | 8, // Tool window, topmost, native child navigation.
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
            for index in 0..self.children.len() {
                let extra = if index < 2 { 0x000d } else { 0 };
                self.children[index] = CreateWindowExW(
                    0,
                    wide("STATIC").as_ptr(),
                    null(),
                    0x40000000 | 0x10000000 | extra, // WS_CHILD | WS_VISIBLE
                    0,
                    0,
                    1,
                    1,
                    self.hwnd,
                    (STATIC_ID + index) as Handle,
                    instance,
                    null_mut(),
                );
                if self.children[index].is_null() {
                    let error = last_error("could not create a shortcut panel control");
                    self.destroy();
                    return Err(error);
                }
            }
            for index in 0..self.buttons.len() {
                self.buttons[index] = CreateWindowExW(
                    0,
                    wide("BUTTON").as_ptr(),
                    null(),
                    0x40000000 | 0x10000 | 0x000b | if index == 0 { 0x20000 } else { 0 },
                    0,
                    0,
                    1,
                    1,
                    self.hwnd,
                    (MENU_ID + index) as Handle,
                    instance,
                    null_mut(),
                );
                if self.buttons[index].is_null() {
                    let error = last_error("could not create a menu tile");
                    self.destroy();
                    return Err(error);
                }
            }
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
            if theme.transparent.get()
                && SetLayeredWindowAttributes(self.hwnd, colors.transparency_key(), 255, 1) == 0
            {
                return Err(last_error("could not update menu transparency"));
            }
            if changed {
                let dark = i32::from(appearance == Theme::Dark);
                DwmSetWindowAttribute(self.hwnd, 20, (&dark as *const i32).cast(), 4);
            }
            for child in [self.hwnd]
                .into_iter()
                .chain(self.children)
                .chain(self.buttons)
            {
                InvalidateRect(child, null(), 1);
            }
        }
        Ok(())
    }

    fn ensure_fonts(&mut self, dpi: u32) -> Result<(), String> {
        if self.font_dpi == dpi && !self.fonts[0].is_null() {
            return Ok(());
        }
        // SAFETY: children are live and receive owned font handles.
        // Fonts are replaced only after all controls stop referring to the old ones.
        unsafe {
            let fonts = [
                ui_font("Segoe UI", 22, 400, dpi),
                ui_font("Consolas", 18, 400, dpi),
                ui_font("Segoe UI", 15, 600, dpi),
            ];
            if fonts.iter().any(|font| font.is_null()) {
                let error = last_error("could not create panel fonts");
                for font in fonts {
                    if !font.is_null() {
                        DeleteObject(font);
                    }
                }
                return Err(error);
            }
            for &child in &self.children {
                SendMessageW(child, 0x0030, fonts[0] as usize, 1);
            }
            for button in self.buttons {
                SendMessageW(button, 0x0030, fonts[0] as usize, 1);
            }
            if let Some(theme) = &self.theme {
                theme.key_font.set(fonts[1]);
                theme.section_font.set(fonts[2]);
            }
            for old in std::mem::replace(&mut self.fonts, fonts) {
                if !old.is_null() {
                    DeleteObject(old);
                }
            }
            self.font_dpi = dpi;
        }
        Ok(())
    }

    fn populate(&mut self, language: Language, dpi: u32) -> Result<(), String> {
        self.ensure_fonts(dpi)?;
        // SAFETY: Windows copies the native labels and exposes them to accessibility tools.
        unsafe {
            SetWindowTextW(self.children[0], wide("Organazio").as_ptr());
            SetWindowTextW(
                self.children[2],
                wide(language.text("Keys", "Клавиши")).as_ptr(),
            );
            let text = help_sections(language)
                .iter()
                .map(|(section, rows)| {
                    let mut text = format!("{}\r\n", section.title(language));
                    for row in rows {
                        text.push_str(&format!("{}: {}\r\n", row.description, row.keys));
                    }
                    text
                })
                .collect::<Vec<_>>()
                .join("\r\n");
            SetWindowTextW(self.children[1], wide(&text).as_ptr());
        }
        Ok(())
    }

    fn update_paused(&self, paused: bool) {
        if self.hwnd.is_null() {
            return;
        }
        // SAFETY: labels are copied by our live native buttons.
        unsafe {
            let language = Language::from_langid(GetUserDefaultUILanguage());
            for (index, action) in MENU_ACTIONS.iter().enumerate() {
                SetWindowTextW(
                    self.buttons[index],
                    wide(action.menu_label(language, paused)).as_ptr(),
                );
                InvalidateRect(self.buttons[index], null(), 1);
            }
            SetWindowTextW(
                self.buttons[MENU_ACTIONS.len()],
                wide(language.text("Back", "Назад")).as_ptr(),
            );
            SetWindowTextW(
                self.buttons[MENU_ACTIONS.len() + 1],
                wide(if self.page == Page::Home {
                    language.text("Esc — Close", "Esc — Закрыть")
                } else {
                    language.text("Esc — Back", "Esc — Назад")
                })
                .as_ptr(),
            );
        }
    }

    fn show_page(&mut self, page: Page, paused: bool) -> Result<(), String> {
        if self.hwnd.is_null() {
            return Err("panel has not been created".into());
        }
        self.finish_drag(false);
        self.page = page;
        // SAFETY: move only our own panel; controls remain owned by it.
        unsafe {
            let transparent = page == Page::Home;
            let style = window_style(self.hwnd, -16) & !0x00800000;
            let extended = window_style(self.hwnd, -20) & !0x80000;
            if !set_window_style(
                self.hwnd,
                -16,
                style | if transparent { 0 } else { 0x00800000 },
            ) || !set_window_style(
                self.hwnd,
                -20,
                extended | if transparent { 0x80000 } else { 0 },
            ) {
                return Err(last_error("could not switch panel surface"));
            }
            if let Some(theme) = &self.theme {
                theme.transparent.set(transparent);
            }
            let dpi = GetDpiForWindow(self.hwnd).max(96);
            let scale = |n: i32| (n * dpi as i32 / 96).max(1);
            let size = if page == Page::Home {
                (scale(HOME_SIZE.0), scale(HOME_SIZE.1))
            } else {
                (scale(KEYS_SIZE.0), scale(KEYS_SIZE.1))
            };
            let rect = match page {
                Page::Shortcuts => centered_rect(self.area, size),
                Page::Home => popup_rect(self.area, (self.anchor.x, self.anchor.y), size),
            }
            .ok_or("no work area for the panel")?;
            if SetWindowPos(
                self.hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                0x0034, // NOZORDER | NOACTIVATE | FRAMECHANGED
            ) == 0
            {
                return Err(last_error("could not position the panel"));
            }
        }
        self.layout(paused)
    }

    fn layout(&mut self, paused: bool) -> Result<(), String> {
        // SAFETY: child layout never repositions or activates the root window.
        unsafe {
            let page = self.page;
            if let Some(theme) = &self.theme {
                theme.shortcut_page.set(page == Page::Shortcuts);
            }
            let mut client = Rect::default();
            GetClientRect(self.hwnd, &mut client);
            let base = if page == Page::Home {
                HOME_SIZE
            } else {
                KEYS_SIZE
            };
            let unit = (client.width() * 96 / base.0)
                .min(client.height() * 96 / base.1)
                .max(1);
            let s = |n: i32| (n * unit / 96).max(1);
            let ox = (client.width() - base.0 * unit / 96) / 2;
            let oy = (client.height() - base.1 * unit / 96) / 2;
            self.populate(
                Language::from_langid(GetUserDefaultUILanguage()),
                unit as u32,
            )?;
            self.update_paused(paused);
            let place = |hwnd, x, y, w, h| {
                if MoveWindow(hwnd, ox + s(x), oy + s(y), s(w), s(h), 1) == 0 {
                    Err(last_error("could not position a panel control"))
                } else {
                    Ok(())
                }
            };
            if page == Page::Home {
                place(self.children[0], 140, 32, 360, 72)?;
                place(self.buttons[MENU_ACTIONS.len() + 1], 220, 370, 200, 40)?;
            } else {
                place(self.children[0], 800, 22, 240, 48)?;
                place(self.children[1], 24, 108, 1052, 510)?;
                place(self.buttons[MENU_ACTIONS.len() + 1], 876, 668, 200, 40)?;
                place(self.children[2], 88, 24, 240, 44)?;
            }
            for (index, (x, y)) in [(64, 152), (352, 152), (352, 256), (64, 256)]
                .iter()
                .enumerate()
            {
                place(self.buttons[index], *x, *y, 224, 64)?;
                ShowWindow(self.buttons[index], if page == Page::Home { 8 } else { 0 });
            }
            place(self.buttons[MENU_ACTIONS.len()], 24, 24, 44, 36)?;
            ShowWindow(self.buttons[MENU_ACTIONS.len() + 1], 8);
            for control in [
                self.buttons[MENU_ACTIONS.len()],
                self.children[1],
                self.children[2],
            ] {
                ShowWindow(control, if page == Page::Shortcuts { 8 } else { 0 });
            }
            self.refresh_theme()?;
            if IsWindowVisible(self.hwnd) != 0 {
                SetFocus(if page == Page::Home {
                    self.buttons[0]
                } else {
                    self.buttons[MENU_ACTIONS.len()]
                });
            }
            if let Some(theme) = &self.theme {
                theme.layout_pending.set(false);
            }
        }
        Ok(())
    }

    fn open_shortcuts(&mut self, paused: bool) -> Result<(), String> {
        self.finish_drag(false);
        // SAFETY: choose the monitor containing our menu, including after a drag.
        let monitor = unsafe { MonitorFromWindow(self.hwnd, 2) };
        self.area = monitor_area(monitor as isize).ok_or("could not locate the menu's monitor")?;
        self.show_page(Page::Shortcuts, paused)
    }

    fn service_layout(&mut self, paused: bool) -> Result<(), String> {
        if self
            .theme
            .as_ref()
            .is_some_and(|theme| theme.layout_pending.replace(false))
        {
            self.layout(paused)?;
        }
        Ok(())
    }

    fn open_home(&mut self, paused: bool) -> Result<(), String> {
        self.finish_drag(false);
        let mut cursor = Point::default();
        // SAFETY: sample the current physical cursor without moving it.
        if unsafe { GetCursorPos(&mut cursor) } == 0 {
            return Err(last_error("could not locate the cursor"));
        }
        let monitor = unsafe { MonitorFromPoint(cursor, 2) };
        let area = monitor_area(monitor as isize).ok_or("could not locate the active monitor")?;
        self.create(area)?;
        self.area = area;
        self.anchor = cursor;
        // SAFETY: move only our panel to the target monitor before querying DPI.
        unsafe {
            SetWindowPos(self.hwnd, null_mut(), area.left, area.top, 0, 0, 0x0015);
        }
        self.show_page(Page::Home, paused)
    }

    fn toggle(&mut self, desktops: &DesktopManager, paused: bool) -> Result<(), String> {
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
        self.open_home(paused)?;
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
            SetFocus(self.buttons[0]);
        }
        Ok(())
    }

    fn escape(&mut self, desktops: &DesktopManager, paused: bool) {
        if self.page == Page::Shortcuts {
            if let Err(error) = self.open_home(paused) {
                eprintln!("Organazio: {error}");
                self.hide(desktops, true);
            }
        } else {
            self.hide(desktops, true);
        }
    }

    fn dismiss_key(&mut self, message: &Msg, desktops: &DesktopManager, paused: bool) -> bool {
        if !self.owns(message) || message.message != 0x0100 {
            return false;
        }
        if message.wparam == 0x1b {
            self.escape(desktops, paused);
            return true;
        }
        if message.wparam == 0x0d {
            // SAFETY: only native buttons owned by this panel dispatch menu commands.
            let id = unsafe { GetDlgCtrlID(GetFocus()) } as usize;
            if (MENU_ID..=ESC_ID).contains(&id) {
                unsafe {
                    PostMessageW(self.hwnd, WM_PANEL_COMMAND, id, 0);
                }
                return true;
            }
        }
        false
    }

    fn owns(&self, message: &Msg) -> bool {
        // SAFETY: GetAncestor validates the HWND; null thread messages cannot match.
        !self.hwnd.is_null()
            && !message.hwnd.is_null()
            && unsafe { IsWindowVisible(self.hwnd) } != 0
            && unsafe { GetAncestor(message.hwnd, 2) } == self.hwnd
    }

    fn drag_target(&self, hwnd: Hwnd) -> bool {
        !hwnd.is_null() && [self.hwnd, self.children[0], self.children[2]].contains(&hwnd)
    }

    fn handle_pointer(&mut self, message: &Msg) -> bool {
        // SAFETY: capture queries and movement affect only our own root HWND.
        unsafe {
            if self.drag.is_some() && GetCapture() != self.hwnd {
                self.finish_drag(false);
            }
            if message.message == 0x0201 && self.owns(message) && self.drag_target(message.hwnd) {
                let Some(pressed) = pointer_screen(message) else {
                    return false;
                };
                let mut rect = Rect::default();
                if GetWindowRect(self.hwnd, &mut rect) == 0 {
                    return false;
                }
                SetCapture(self.hwnd);
                if GetCapture() == self.hwnd {
                    self.drag = Some(PanelDrag {
                        origin: Point {
                            x: rect.left,
                            y: rect.top,
                        },
                        pressed,
                    });
                    return true;
                }
            }
            let Some(drag) = self.drag else { return false };
            if message.message == 0x0100 && message.wparam == 0x1b {
                self.finish_drag(true);
                return true;
            }
            if message.message == 0x0202 {
                if let Some(released) = pointer_screen(message) {
                    let (x, y) = drag_position(
                        (drag.origin.x, drag.origin.y),
                        (drag.pressed.x, drag.pressed.y),
                        (released.x, released.y),
                    );
                    SetWindowPos(self.hwnd, null_mut(), x, y, 0, 0, 0x0015);
                }
                self.finish_drag(false);
                return true;
            }
            if message.message == 0x0200 && message.hwnd == self.hwnd {
                let mut cursor = Point::default();
                if GetCursorPos(&mut cursor) != 0 {
                    let (x, y) = drag_position(
                        (drag.origin.x, drag.origin.y),
                        (drag.pressed.x, drag.pressed.y),
                        (cursor.x, cursor.y),
                    );
                    if SetWindowPos(self.hwnd, null_mut(), x, y, 0, 0, 0x0015) == 0 {
                        self.finish_drag(false);
                    }
                }
                return true;
            }
        }
        false
    }

    fn finish_drag(&mut self, restore: bool) {
        // SAFETY: release capture only when it belongs to our HWND; never another app.
        unsafe {
            if !self.hwnd.is_null() && GetCapture() == self.hwnd {
                ReleaseCapture();
            }
            let Some(drag) = self.drag.take() else { return };
            if restore {
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    drag.origin.x,
                    drag.origin.y,
                    0,
                    0,
                    0x0015,
                );
            }
        }
    }

    fn hide(&mut self, desktops: &DesktopManager, restore: bool) {
        if self.hwnd.is_null() {
            return;
        }
        self.finish_drag(false);
        // Do not steal focus if activation already moved to another application.
        let restore = restore && unsafe { GetForegroundWindow() } == self.hwnd;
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
        self.finish_drag(false);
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
        self.fonts = [null_mut(); 3];
        self.font_dpi = 0;
        self.buttons = [null_mut(); MENU_ACTIONS.len() + 2];
        self.previous = None;
        self.theme = None;
        self.drag = None;
    }
}

impl Drop for PanelWindow {
    fn drop(&mut self) {
        self.destroy();
    }
}

/// One dispatch path for global bindings and dashboard buttons.
fn dispatch_action(
    action: Action,
    source: ActionSource,
    state: &mut State,
    panel: &mut PanelWindow,
    desktops: &DesktopManager,
) -> Result<bool, String> {
    if action.dismisses_panel(source) {
        panel.hide(desktops, true);
    }
    match action {
        Action::Exit => return Ok(true),
        Action::Help => panel.toggle(desktops, state.paused)?,
        Action::Shortcuts => panel.open_shortcuts(state.paused)?,
        Action::CheckUpdates => crate::update::start_check(),
        _ => {
            state.command(action, desktops);
            panel.update_paused(state.paused);
        }
    }
    Ok(false)
}

fn panel_keyboard_message(message: u32) -> bool {
    (0x0100..=0x0109).contains(&message)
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
    let _broker = DistributionBroker::new()?;
    let mut panel = PanelWindow::default();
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
        // SAFETY: OUTOFCONTEXT | SKIPOWNPROCESS; our popup never triggers retiling.
        let hook = unsafe { SetWinEventHook(min, max, null_mut(), event_callback, 0, 0, 2) };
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
    let mut startup = StartupWindow::create(true)?;
    eprintln!(
        "Organazio v{}: running. Alt+Shift+P to pause, Alt+Shift+E to exit.",
        env!("CARGO_PKG_VERSION")
    );
    let mut state = State::new();
    let mut timer_interval = 250;
    loop {
        let interval = if state.resize.is_some() { 33 } else { 250 };
        if interval != timer_interval {
            // SAFETY: replace the interval of our existing thread timer, not a second timer.
            if unsafe { SetTimer(null_mut(), resources.timer, interval, null()) } == 0 {
                return Err(last_error("could not update the timer"));
            }
            timer_interval = interval;
        }
        // SAFETY: msg is a valid output structure; no HWND filter is applied.
        let result = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if result == -1 {
            return Err(last_error("message queue failed"));
        }
        if result == 0 {
            break;
        }
        if let Err(error) = panel.service_layout(state.paused) {
            eprintln!("Organazio: {error}");
        }
        if panel.handle_pointer(&msg) {
            continue;
        }
        if panel.dismiss_key(&msg, &desktops, state.paused) {
            continue;
        }
        // SAFETY: native dialog navigation is limited to this visible panel's children.
        if panel_keyboard_message(msg.message)
            && panel.owns(&msg)
            && unsafe { IsDialogMessageW(panel.hwnd, &mut msg) } != 0
        {
            continue;
        }
        match msg.message {
            WM_HOTKEY if msg.hwnd.is_null() => {
                if let Some(&(_, _, action)) = BINDINGS.get(msg.wparam) {
                    match dispatch_action(
                        action,
                        ActionSource::Hotkey,
                        &mut state,
                        &mut panel,
                        &desktops,
                    ) {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(error) => eprintln!("Organazio: {error}"),
                    }
                }
            }
            WM_PANEL_COMMAND if !msg.hwnd.is_null() && msg.hwnd == panel.hwnd => {
                if msg.wparam == ESC_ID {
                    panel.escape(&desktops, state.paused);
                } else if msg.wparam == BACK_ID {
                    if let Err(error) = panel.open_home(state.paused) {
                        eprintln!("Organazio: {error}");
                    }
                } else if let Some(action) = msg
                    .wparam
                    .checked_sub(MENU_ID)
                    .and_then(|i| MENU_ACTIONS.get(i))
                {
                    match dispatch_action(
                        *action,
                        ActionSource::Menu,
                        &mut state,
                        &mut panel,
                        &desktops,
                    ) {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(error) => eprintln!("Organazio: {error}"),
                    }
                }
            }
            WM_WAKE => {
                match msg.wparam as u32 {
                    0x000a => state.begin_interaction(msg.lparam, &desktops),
                    0x000b => state.finish_interaction(msg.lparam, &desktops),
                    0x8001 => {
                        state.floating.retain(|id, _| id.hwnd != msg.lparam);
                        state
                            .groups
                            .retain(|_, group| group.retain(|id| id.hwnd != msg.lparam));
                        if state
                            .resize
                            .as_ref()
                            .is_some_and(|candidate| candidate.id.hwnd == msg.lparam)
                        {
                            state.resize = None;
                        }
                        if state.dragging == Some(msg.lparam) {
                            state.dragging = None;
                        }
                    }
                    0x0016 => state.resize = None,
                    0x800b
                        if state.resize.as_ref().is_some_and(|candidate| {
                            // SAFETY: read-only eligibility checks do not change the target.
                            unsafe {
                                IsZoomed(candidate.id.handle()) != 0
                                    || IsIconic(candidate.id.handle()) != 0
                                    || MonitorFromWindow(candidate.id.handle(), 2) as isize
                                        != candidate.monitor
                            }
                        }) =>
                    {
                        state.resize = None;
                    }
                    _ => {}
                }
                // Focus may change due to our own commands; it needs no new layout.
                if msg.wparam != 3 {
                    state.dirty = true;
                }
            }
            WM_TIMER if msg.hwnd.is_null() && msg.wparam == resources.timer => {
                state.refresh(&desktops);
                if !startup.hwnd.is_null() {
                    startup.update(state.layout_verified(&desktops));
                }
            }
            WM_APPEARANCE if !msg.hwnd.is_null() && msg.hwnd == panel.hwnd => {
                if let Err(error) = panel.refresh_theme() {
                    eprintln!("Organazio: {error}");
                }
            }
            WM_APPEARANCE if !msg.hwnd.is_null() && msg.hwnd == startup.hwnd => {
                startup.refresh_theme()?;
            }
            WM_PANEL_LAYOUT if !msg.hwnd.is_null() && msg.hwnd == panel.hwnd => {}
            _ => {
                // SAFETY: standard dispatch, including internal COM messages.
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        if !startup.hwnd.is_null() && (state.paused || state.dragging.is_some() || state.dirty) {
            startup.gate = StartupGate::default();
        }
    }
    Ok(())
}

// Distribution boundaries: setup, registry, graceful upgrade, and bounded HTTPS.

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: Hwnd, text: *const u16, title: *const u16, kind: u32) -> i32;
    fn GetClassNameW(hwnd: Hwnd, text: *mut u16, capacity: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn QueryFullProcessImageNameW(
        process: Handle,
        flags: u32,
        path: *mut u16,
        size: *mut u32,
    ) -> i32;
}

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access: u32,
        proxy: *const u16,
        bypass: *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
    fn WinHttpOpenRequest(
        connection: Handle,
        verb: *const u16,
        object: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept: *const *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpSetTimeouts(
        session: Handle,
        resolve: i32,
        connect: i32,
        send: i32,
        receive: i32,
    ) -> i32;
    fn WinHttpSetOption(session: Handle, option: u32, buffer: *const c_void, length: u32) -> i32;
    fn WinHttpSendRequest(
        request: Handle,
        headers: *const u16,
        length: u32,
        optional: Handle,
        optional_length: u32,
        total: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: Handle, reserved: Handle) -> i32;
    fn WinHttpQueryHeaders(
        request: Handle,
        info: u32,
        name: *const u16,
        buffer: Handle,
        length: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpReadData(request: Handle, buffer: Handle, count: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(handle: Handle) -> i32;
}

struct HttpHandle(Handle);
impl Drop for HttpHandle {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns only WinHTTP handles, never kernel handles.
        unsafe {
            if !self.0.is_null() {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

pub fn http_get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let tail = url.strip_prefix("https://").ok_or("HTTPS is required")?;
    let (host, path) = tail.split_once('/').ok_or("Invalid HTTPS URL")?;
    if !["api.github.com", "github.com"].contains(&host)
        || path.contains(['\r', '\n', '\0', '\\', '#'])
    {
        return Err("Unexpected update host or URL".into());
    }
    // SAFETY: all strings are terminated; handles and buffers remain alive for
    // synchronous calls. TLS certificate validation is never disabled.
    unsafe {
        let session = HttpHandle(WinHttpOpen(
            wide("Organazio/1.3.4").as_ptr(),
            4,
            null(),
            null(),
            0,
        ));
        if session.0.is_null() {
            return Err(last_error("WinHTTP session"));
        }
        if WinHttpSetTimeouts(session.0, 10000, 10000, 15000, 15000) == 0 {
            return Err(last_error("WinHTTP timeouts"));
        }
        let connection = HttpHandle(WinHttpConnect(session.0, wide(host).as_ptr(), 443, 0));
        if connection.0.is_null() {
            return Err(last_error("WinHTTP connection"));
        }
        let request = HttpHandle(WinHttpOpenRequest(
            connection.0,
            wide("GET").as_ptr(),
            wide(&format!("/{path}")).as_ptr(),
            null(),
            null(),
            null(),
            0x00800000,
        ));
        if request.0.is_null() {
            return Err(last_error("WinHTTP request"));
        }
        let policy: u32 = 1; // Never redirect from HTTPS to HTTP.
        if WinHttpSetOption(request.0, 88, (&policy as *const u32).cast(), 4) == 0
            || WinHttpSendRequest(
                request.0,
                wide("Accept: application/vnd.github+json\r\n").as_ptr(),
                u32::MAX,
                null_mut(),
                0,
                0,
                0,
            ) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(last_error("HTTPS update request"));
        }
        let mut status = 0u32;
        let mut length = 4;
        if WinHttpQueryHeaders(
            request.0,
            19 | 0x20000000,
            null(),
            (&mut status as *mut u32).cast(),
            &mut length,
            null_mut(),
        ) == 0
            || status != 200
        {
            return Err(format!("GitHub returned HTTP {status}; try again later"));
        }
        let mut output = Vec::new();
        let mut buffer = [0u8; 16384];
        let started = Instant::now();
        loop {
            if started.elapsed().as_secs() > 120 {
                return Err("Update download exceeded its time limit".into());
            }
            let mut count = 0;
            if WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut count,
            ) == 0
            {
                return Err(last_error("HTTPS response read"));
            }
            if count == 0 {
                break;
            }
            if output.len() + count as usize > limit {
                return Err("Update response exceeds allowed size".into());
            }
            output.extend_from_slice(&buffer[..count as usize]);
        }
        Ok(output)
    }
}

pub fn distribution_message(text: &str, confirm: bool) -> bool {
    // SAFETY: modal native dialog owns no borrowed state beyond this call.
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            wide("Organazio").as_ptr(),
            if confirm { 0x24 } else { 0x40 },
        ) == 6
    }
}

fn registry_string(subkey: &str, name: &str) -> Result<Option<String>, String> {
    let mut buffer = vec![0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: predefined HKCU key and a bounded writable UTF-16 buffer.
    let code = unsafe {
        RegGetValueW(
            0x80000001u32 as i32 as isize as Handle,
            wide(subkey).as_ptr(),
            wide(name).as_ptr(),
            2,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if code == 2 {
        return Ok(None);
    }
    if code != 0 {
        return Err(format!("Could not read installation settings: {code}"));
    }
    let end = buffer.iter().position(|&n| n == 0).unwrap_or(buffer.len());
    String::from_utf16(&buffer[..end])
        .map(Some)
        .map_err(|e| e.to_string())
}

pub fn installed_options() -> Result<Option<crate::setup::Options>, String> {
    let Some(directory) = registry_string("Software\\Organazio", "InstallDir")? else {
        return Ok(None);
    };
    let directory = std::path::PathBuf::from(directory);
    crate::distribution::validate_directory(&directory)?;
    let mut startup = 0u32;
    let mut size = 4;
    // SAFETY: bounded DWORD output, only HKCU is read.
    let code = unsafe {
        RegGetValueW(
            0x80000001u32 as i32 as isize as Handle,
            wide("Software\\Organazio").as_ptr(),
            wide("Startup").as_ptr(),
            0x10,
            null_mut(),
            (&mut startup as *mut u32).cast(),
            &mut size,
        )
    };
    if code != 0 && code != 2 {
        return Err(format!("Could not read startup preference: {code}"));
    }
    Ok(Some(crate::setup::Options {
        directory,
        startup: startup != 0,
        launch: true,
    }))
}

const BROKER_CLASS: &str = "Organazio.DistributionControl.1";
const EXIT_REQUEST: u32 = 0x8000 + 42;
struct DistributionBroker(Hwnd);

unsafe extern "system" fn broker_proc(hwnd: Hwnd, message: u32, w: usize, l: isize) -> isize {
    if message == EXIT_REQUEST {
        let id = BINDINGS
            .iter()
            .position(|b| b.2 == Action::Exit)
            .expect("Exit binding");
        // SAFETY: post the same normal Exit action as the registered shortcut.
        unsafe {
            PostThreadMessageW(THREAD.load(Ordering::Relaxed), WM_HOTKEY, id, 0);
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

impl DistributionBroker {
    fn new() -> Result<Self, String> {
        let class = wide(BROKER_CLASS);
        let instance = register_ui_class(&class, broker_proc)?;
        // SAFETY: invisible tool window; never activates or participates in tiling.
        let hwnd = unsafe {
            CreateWindowExW(
                0x80,
                class.as_ptr(),
                wide("Organazio control").as_ptr(),
                0x80000000,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            )
        };
        if hwnd.is_null() {
            Err(last_error("update control window"))
        } else {
            Ok(Self(hwnd))
        }
    }
}

impl Drop for DistributionBroker {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

pub fn prepare_install(directory: &std::path::Path) -> Result<(), String> {
    crate::distribution::validate_directory(directory)?;
    struct Search {
        expected: std::path::PathBuf,
        found: bool,
    }
    unsafe extern "system" fn visit(hwnd: Hwnd, data: isize) -> i32 {
        unsafe {
            let search = &mut *(data as *mut Search);
            let mut class = [0u16; 128];
            let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if length <= 0 || String::from_utf16_lossy(&class[..length as usize]) != BROKER_CLASS {
                return 1;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let process = OpenProcess(0x1000, 0, pid);
            if process.is_null() {
                return 1;
            }
            let mut path = vec![0u16; 32768];
            let mut length = path.len() as u32;
            let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length);
            CloseHandle(process);
            if ok != 0
                && std::path::Path::new(&String::from_utf16_lossy(&path[..length as usize]))
                    == search.expected
            {
                search.found = true;
                PostMessageW(hwnd, EXIT_REQUEST, 0, 0);
            }
            1
        }
    }
    let mut search = Search {
        expected: directory.join("organazio.exe"),
        found: false,
    };
    // SAFETY: enumeration is synchronous; callback borrows the stack search only.
    unsafe {
        EnumWindows(visit, (&mut search as *mut Search) as isize);
    }
    let deadline =
        Instant::now() + std::time::Duration::from_secs(if search.found { 10 } else { 0 });
    loop {
        let mutex =
            unsafe { CreateMutexW(null(), 0, wide("Local\\Organazio.SingleInstance").as_ptr()) };
        if mutex.is_null() {
            return Err(last_error("installation process guard"));
        }
        let exists = unsafe { GetLastError() } == 183;
        unsafe {
            CloseHandle(mutex);
        }
        if !exists {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("Закрой работающий Organazio через «Выход» и повтори установку. Принудительное завершение не выполнялось.".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(feature = "setup")]
pub use installer_ui::setup_ui;

#[cfg(feature = "setup")]
mod installer_ui {
    use super::*;

    #[link(name = "user32")]
    extern "system" {
        fn EnableWindow(hwnd: Hwnd, enable: i32) -> i32;
        fn PostQuitMessage(code: i32);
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
        fn CreateRoundRectRgn(
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
            w: i32,
            h: i32,
        ) -> Handle;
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

    const SETUP_BASE: (i32, i32) = (1000, 600);
    const SETUP_FIRST: usize = 500;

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
                DrawIconEx(
                    item.dc,
                    (item.rect.width() - side) / 2,
                    0,
                    icon,
                    side,
                    side,
                    0,
                    null_mut(),
                    3,
                );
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
                    RoundRect(
                        item.dc,
                        s(x + 1),
                        s(y + 1),
                        s(x + w),
                        s(y + h),
                        s(10),
                        s(10),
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
                    RoundRect(item.dc, 1, 3, side, side + 3, 6, 6);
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
                paint_text(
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
            let state = &mut *pointer;
            match message {
                0x0014 => {
                    let mut client = Rect::default();
                    GetClientRect(hwnd, &mut client);
                    FillRect(w as Handle, &client, state.theme.cutout.get());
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
                        if let Err(e) = crate::distribution::validate_directory(&options.directory)
                        {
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
        let (appearance, mut palette) = system_appearance();
        if appearance == Theme::Dark {
            palette.background = crate::theme::rgb(29, 38, 48);
            palette.text = crate::theme::rgb(240, 244, 247);
        }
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
}

#[cfg(test)]
mod tests {
    use super::*;
    const CAPTURE_WIDTH: i32 = 1200;
    const CAPTURE_HEIGHT: i32 = 800;

    #[test]
    fn resize_start_ignores_queued_location_dirtiness_but_not_changed_context() {
        let current = Snapshot {
            desktop: Guid::default(),
            windows: Vec::new(),
        };
        let mut state = State::new();
        state.applied = Some(current.clone());
        state.pending = None;
        state.dirty = true;
        assert!(state.can_begin_resize(&current));
        state.paused = true;
        assert!(!state.can_begin_resize(&current));
        state.paused = false;
        let mut changed = current.clone();
        changed.desktop.a = 1;
        assert!(!state.can_begin_resize(&changed));
        state.applied = None;
        assert!(!state.can_begin_resize(&current));
    }

    #[test]
    fn resize_preview_is_absolute_reversible_and_does_not_mutate_initial_layout() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let initial = GridLayout::new(4);
        let before = initial.cells(area, GAP)[0];
        let id = WindowId { hwnd: 1, pid: 7 };
        let mut session = ResizeSession {
            id,
            snapshot: Snapshot {
                desktop: Guid::default(),
                windows: Vec::new(),
            },
            monitor: 10,
            area,
            order: (1..=4).map(|hwnd| WindowId { hwnd, pid: 7 }).collect(),
            before,
            preview: initial.cells(area, GAP),
            promotion: None,
            initial: initial.clone(),
        };
        let after = Rect {
            right: before.right + 100,
            bottom: before.bottom + 50,
            ..before
        };
        let preview = session.layout_at(after);
        let cells = preview.cells(area, GAP);
        let updates = session.neighbor_updates(&cells);
        assert_eq!(updates.len(), 3);
        assert!(updates.iter().all(|(neighbor, _)| *neighbor != id));
        session.preview = cells.clone();
        assert!(session.neighbor_updates(&cells).is_empty());
        assert_eq!(session.neighbor_updates(&initial.cells(area, GAP)).len(), 3);
        assert_eq!(preview, session.layout_at(after));
        assert_eq!(preview.cells(area, GAP)[0], after);
        assert_eq!(session.initial, initial);
        assert_eq!(session.layout_at(before), initial);
        let moved = Rect {
            left: before.left + 40,
            right: before.right + 40,
            top: before.top + 20,
            bottom: before.bottom + 20,
        };
        assert_eq!(session.layout_at(moved), initial);
    }

    #[test]
    fn panel_dismissal_is_not_a_manager_action() {
        assert_eq!(MENU_ACTIONS[2], Action::Exit);
        assert_ne!(ESC_ID, BACK_ID);
        assert!(ESC_ID - MENU_ID >= MENU_ACTIONS.len());
        assert!(BACK_ID - MENU_ID >= MENU_ACTIONS.len());
    }

    #[test]
    fn resize_promotion_latches_for_one_gesture_without_changing_slot_order() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let initial = GridLayout::new(3);
        let before = initial.cells(area, GAP)[1];
        let order: Vec<_> = (1..=3).map(|hwnd| WindowId { hwnd, pid: 7 }).collect();
        let mut session = ResizeSession {
            id: order[1],
            snapshot: Snapshot {
                desktop: Guid::default(),
                windows: Vec::new(),
            },
            monitor: 10,
            area,
            before,
            order: order.clone(),
            preview: initial.cells(area, GAP),
            initial: initial.clone(),
            promotion: None,
        };
        let below = Rect {
            bottom: 590,
            ..before
        };
        session.layout_at(below);
        assert_eq!(session.promotion, None);
        let after = Rect {
            bottom: 700,
            ..before
        };
        let promoted = session.layout_at(after);
        assert_eq!(session.promotion, Some(Direction::Right));
        assert_eq!(promoted, session.layout_at(after));
        let reversed = session.layout_at(below).cells(area, GAP);
        assert_eq!((reversed[1].top, reversed[1].bottom), (6, 794));
        assert_eq!(session.order, order);
        assert_eq!(session.initial, initial);
        assert!(session
            .neighbor_updates(&reversed)
            .iter()
            .all(|(id, _)| *id != session.id));
    }

    #[test]
    fn group_membership_resets_proportions_but_reordering_and_swaps_do_not() {
        let ids = [WindowId { hwnd: 1, pid: 7 }, WindowId { hwnd: 2, pid: 7 }];
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let mut group = Group::default();
        group.reconcile(&ids);
        let before = group.layout.cells(area, GAP)[0];
        group.layout.resize(
            area,
            0,
            before,
            Rect {
                right: before.right + 100,
                ..before
            },
            GAP,
        );
        let adapted = group.layout.clone();
        group.reconcile(&[ids[1], ids[0]]);
        assert_eq!(group.order, ids);
        assert_eq!(group.layout, adapted);
        group.order.swap(0, 1);
        group.reconcile(&ids);
        assert_eq!(group.layout, adapted);
        group.reconcile(&[ids[1], WindowId { hwnd: 3, pid: 7 }]);
        assert_eq!(group.layout, GridLayout::new(2));
        assert!(group.retain(|id| id.hwnd == 3));
        assert_eq!(group.layout, GridLayout::new(1));
        assert!(!group.retain(|_| false));
    }

    #[test]
    fn resize_context_rejects_desktop_monitor_membership_pid_and_order_changes() {
        let id = WindowId { hwnd: 1, pid: 7 };
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let current = Snapshot {
            desktop: Guid {
                a: 1,
                ..Guid::default()
            },
            windows: vec![Observed {
                id,
                monitor: 10,
                area,
            }],
        };
        let candidate = ResizeSession {
            id,
            monitor: 10,
            area,
            order: vec![id],
            before: area,
            initial: GridLayout::new(1),
            preview: vec![area],
            promotion: None,
            snapshot: current.clone(),
        };
        let mut group = Group::default();
        group.reconcile(&[id]);
        assert!(candidate.matches(&current, &group));
        let mut other = current.clone();
        other.desktop.a = 2;
        assert!(!candidate.matches(&other, &group));
        other = current.clone();
        other.windows[0].monitor = 11;
        assert!(!candidate.matches(&other, &group));
        other = current.clone();
        other.windows[0].area.right += 1;
        assert!(!candidate.matches(&other, &group));
        other = current.clone();
        other.windows[0].id.pid = 8;
        assert!(!candidate.matches(&other, &group));
        other = current.clone();
        other.windows.clear();
        assert!(!candidate.matches(&other, &group));
        group.order.clear();
        assert!(!candidate.matches(&current, &group));
    }

    #[test]
    fn group_keeps_promoted_geometry_on_swap_and_resets_it_on_membership_change() {
        let ids: Vec<_> = (1..=3).map(|hwnd| WindowId { hwnd, pid: 7 }).collect();
        let mut group = Group::default();
        group.reconcile(&ids);
        let area = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 800,
        };
        let before = group.layout.cells(area, GAP)[1];
        assert!(group.layout.promote(area, 1, Direction::Right, before, GAP));
        let promoted = group.layout.clone();
        group.order.swap(0, 1);
        group.reconcile(&ids);
        assert_eq!(group.layout, promoted);
        group.reconcile(&ids[..2]);
        assert_eq!(group.layout, GridLayout::new(2));
    }

    #[test]
    fn dialog_navigation_must_not_consume_application_commands() {
        for key_message in 0x0100..=0x0109 {
            assert!(panel_keyboard_message(key_message));
        }
        for message in [
            WM_PANEL_COMMAND,
            WM_PANEL_LAYOUT,
            WM_APPEARANCE,
            WM_WAKE,
            WM_TIMER,
            WM_HOTKEY,
            0x0111,
            0x0201,
        ] {
            assert!(!panel_keyboard_message(message));
        }
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetDC(hwnd: Hwnd) -> Handle;
        fn ReleaseDC(hwnd: Hwnd, dc: Handle) -> i32;
        fn SetThreadDpiAwarenessContext(context: Handle) -> Handle;
        fn GetLayeredWindowAttributes(
            hwnd: Hwnd,
            color: *mut u32,
            alpha: *mut u8,
            flags: *mut u32,
        ) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(dc: Handle) -> Handle;
        fn CreateCompatibleBitmap(dc: Handle, width: i32, height: i32) -> Handle;
        fn DeleteDC(dc: Handle) -> i32;
        fn GetPixel(dc: Handle, x: i32, y: i32) -> u32;
        fn GetDIBits(
            dc: Handle,
            bitmap: Handle,
            first: u32,
            lines: u32,
            pixels: Handle,
            info: Handle,
            colors: u32,
        ) -> i32;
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
    impl Capture {
        fn export(&self, name: &str) {
            let Some(directory) = std::env::var_os("ORGANAZIO_TEST_ARTIFACTS") else {
                return;
            };
            let mut pixels = vec![0u8; (CAPTURE_WIDTH * CAPTURE_HEIGHT * 3) as usize];
            let mut info = [0u32; 10];
            info[0] = 40;
            info[1] = CAPTURE_WIDTH as u32;
            info[2] = CAPTURE_HEIGHT as u32;
            info[3] = 1 | (24 << 16);
            info[5] = pixels.len() as u32;
            // SAFETY: deselect the owned bitmap before reading its 24-bit DIB.
            unsafe {
                SelectObject(self.dc, self.old);
                let lines = GetDIBits(
                    self.dc,
                    self.bitmap,
                    0,
                    CAPTURE_HEIGHT as u32,
                    pixels.as_mut_ptr().cast(),
                    info.as_mut_ptr().cast(),
                    0,
                );
                SelectObject(self.dc, self.bitmap);
                assert_eq!(lines, CAPTURE_HEIGHT);
            }
            let mut bmp = b"BM".to_vec();
            for value in [54 + pixels.len() as u32, 0, 54] {
                bmp.extend_from_slice(&value.to_le_bytes());
            }
            for value in info {
                bmp.extend_from_slice(&value.to_le_bytes());
            }
            bmp.extend_from_slice(&pixels);
            let directory = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join(name), bmp).unwrap();
        }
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
            let foreground_before_logo = GetForegroundWindow();
            let mut startup = StartupWindow::create(false).unwrap();
            let startup_hwnd = startup.hwnd;
            let startup_style = window_style(startup.hwnd, -20);
            assert_eq!(
                startup_style & (0x80 | 8 | 0x08000000 | 0x20 | 0x80000),
                0x80 | 8 | 0x08000000 | 0x20 | 0x80000
            );
            assert_eq!(IsWindowVisible(startup_hwnd), 0);
            assert_eq!(GetForegroundWindow(), foreground_before_logo);
            let mut logo_bounds = Rect::default();
            GetWindowRect(startup_hwnd, &mut logo_bounds);
            let work = monitor_area(MonitorFromWindow(startup_hwnd, 2) as isize).unwrap();
            let dpi = GetDpiForWindow(startup_hwnd).max(96) as i32;
            assert_eq!(
                Some(logo_bounds),
                centered_rect(work, (420 * dpi / 96, 112 * dpi / 96))
            );
            let (mut color, mut alpha, mut flags) = (0, 0, 0);
            assert_ne!(
                GetLayeredWindowAttributes(startup_hwnd, &mut color, &mut alpha, &mut flags),
                0
            );
            assert_eq!(flags, 1, "only exact background-key pixels are transparent");
            assert_eq!(color, startup.theme.colors.get().transparency_key());
            SendMessageW(startup_hwnd, 0x001a, 0, 0);
            let mut appearance: Msg = std::mem::zeroed();
            assert_ne!(
                PeekMessageW(
                    &mut appearance,
                    startup_hwnd,
                    WM_APPEARANCE,
                    WM_APPEARANCE,
                    1
                ),
                0
            );
            startup.refresh_theme().unwrap();
            SendMessageW(startup_hwnd, 0x0010, 0, 0);
            assert_ne!(
                IsWindow(startup_hwnd),
                0,
                "WM_CLOSE is not a readiness signal"
            );
            startup.update(false);
            for now in [0, 250, 500, 750, 999] {
                startup.observe_at(now, true);
                assert_ne!(IsWindow(startup_hwnd), 0);
            }
            startup.observe_at(1000, true);
            assert_eq!(IsWindow(startup_hwnd), 0);
            let startup = StartupWindow::create(false).unwrap();
            let startup_hwnd = startup.hwnd;
            drop(startup);
            assert_eq!(
                IsWindow(startup_hwnd),
                0,
                "normal cleanup destroys the logo"
            );
            let mut panel = PanelWindow::default();
            panel
                .create(Rect {
                    left: 0,
                    top: 0,
                    right: CAPTURE_WIDTH,
                    bottom: CAPTURE_HEIGHT,
                })
                .unwrap();
            assert_ne!(
                SetWindowPos(
                    panel.hwnd,
                    null_mut(),
                    0,
                    0,
                    CAPTURE_WIDTH,
                    CAPTURE_HEIGHT,
                    0x0014
                ),
                0
            );
            let id = WindowId {
                hwnd: panel.hwnd as isize,
                pid: GetCurrentProcessId(),
            };
            let foreground = GetForegroundWindow();
            let mut original_bounds = Rect::default();
            GetWindowRect(panel.hwnd, &mut original_bounds);
            for original_topmost in [false, true] {
                assert!(set_topmost(id, original_topmost));
                let mut state = State::new();
                state.floating.insert(id, original_topmost);
                assert!(set_topmost(id, true));
                assert_ne!(window_style(panel.hwnd, -20) & 8, 0);
                drop(state);
                assert_eq!(window_style(panel.hwnd, -20) & 8 != 0, original_topmost);
                let mut bounds = Rect::default();
                GetWindowRect(panel.hwnd, &mut bounds);
                assert_eq!(bounds, original_bounds);
                assert_eq!(IsWindowVisible(panel.hwnd), 0);
                assert_eq!(GetForegroundWindow(), foreground);
            }
            let wrong_pid = WindowId {
                pid: id.pid + 1,
                ..id
            };
            assert!(!set_topmost(wrong_pid, false));
            assert!(set_topmost(id, true));
            panel.populate(Language::English, 96).unwrap();
            let mut accessible = [0u16; 4096];
            let length = GetWindowTextW(panel.children[1], accessible.as_mut_ptr(), 4096) as usize;
            let accessible = String::from_utf16_lossy(&accessible[..length]);
            for (section, rows) in help_sections(Language::English) {
                assert!(accessible.contains(section.title(Language::English)));
                for row in rows {
                    assert!(accessible.contains(row.description));
                    assert!(accessible.contains(&row.keys));
                }
            }
            for child in panel.children.into_iter().chain(panel.buttons) {
                assert_eq!(
                    SendMessageW(child, 0x0031, 0, 0) as Handle,
                    panel.fonts[0],
                    "all text controls must share the cached terminal font"
                );
            }
            for target in [panel.hwnd, panel.children[0], panel.children[2]] {
                assert!(panel.drag_target(target));
            }
            for target in panel
                .buttons
                .into_iter()
                .chain([panel.children[1], null_mut()])
            {
                assert!(
                    !panel.drag_target(target),
                    "interactive controls must never initiate dragging"
                );
            }
            let screen = GetDC(null_mut());
            let dc = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, CAPTURE_WIDTH, CAPTURE_HEIGHT);
            ReleaseDC(null_mut(), screen);
            assert!(!dc.is_null() && !bitmap.is_null());
            let capture = Capture {
                dc,
                bitmap,
                old: SelectObject(dc, bitmap),
            };
            for mode in [Theme::Light, Theme::Dark] {
                let startup = StartupWindow::create(false).unwrap();
                let colors = Palette::for_theme(mode, Palette::default());
                startup.apply_theme(mode, colors).unwrap();
                SendMessageW(startup.hwnd, 0x0317, dc as usize, 0x001e);
                assert_eq!(GetPixel(dc, 6, 6), colors.transparency_key());
                let ink = (0..112)
                    .flat_map(|y| (0..420).map(move |x| (x, y)))
                    .filter(|&(x, y)| GetPixel(dc, x, y) == colors.text)
                    .count();
                assert!(ink > 500, "startup wordmark must render");
                let stroke = (0..112)
                    .flat_map(|y| (0..420).map(move |x| (x, y)))
                    .filter(|&(x, y)| GetPixel(dc, x, y) == colors.wordmark_outline())
                    .count();
                assert!(
                    stroke > 100,
                    "outline must follow the actual wordmark blocks"
                );
                assert_eq!(IsWindowVisible(startup.hwnd), 0);
                capture.export(&format!("startup-{mode:?}.bmp"));
            }
            for page in [Page::Home, Page::Shortcuts] {
                panel.show_page(page, false).unwrap();
                let fonts = panel.fonts;
                panel.show_page(page, false).unwrap();
                assert_eq!(fonts, panel.fonts, "page layout must reuse cached fonts");
                assert_eq!(
                    window_style(panel.children[1], -16) & 0x10000000 != 0,
                    page == Page::Shortcuts
                );
                for (index, button) in panel.buttons.iter().enumerate() {
                    assert_eq!(
                        window_style(*button, -16) & 0x10000000 != 0,
                        if index == MENU_ACTIONS.len() + 1 {
                            true
                        } else if index < MENU_ACTIONS.len() {
                            page == Page::Home
                        } else {
                            page == Page::Shortcuts
                        }
                    );
                }
                let dpi = GetDpiForWindow(panel.hwnd).max(96) as i32;
                let size = if page == Page::Home {
                    (HOME_SIZE.0 * dpi / 96, HOME_SIZE.1 * dpi / 96)
                } else {
                    (KEYS_SIZE.0 * dpi / 96, KEYS_SIZE.1 * dpi / 96)
                };
                let expected = if page == Page::Shortcuts {
                    centered_rect(panel.area, size)
                } else {
                    popup_rect(panel.area, (panel.anchor.x, panel.anchor.y), size)
                }
                .unwrap();
                let mut actual = Rect::default();
                assert_ne!(GetWindowRect(panel.hwnd, &mut actual), 0);
                assert_eq!(
                    actual, expected,
                    "native placement must follow the page's placement policy"
                );
                let mut exit = Rect::default();
                let mut heading = Rect::default();
                let mut client = Rect::default();
                let mut origin = Point::default();
                GetClientRect(panel.hwnd, &mut client);
                ClientToScreen(panel.hwnd, &mut origin);
                GetWindowRect(panel.buttons[MENU_ACTIONS.len() + 1], &mut exit);
                GetWindowRect(panel.children[0], &mut heading);
                assert!(
                    exit.top >= heading.bottom,
                    "Esc footer is below the content"
                );
                assert!(exit.right - origin.x <= client.width());
                assert!(exit.top - origin.y > 0);
                assert!(exit.width() >= 160);
                assert!(exit.height() >= 30);
                assert_eq!(
                    GetDlgCtrlID(panel.buttons[MENU_ACTIONS.len() + 1]) as usize,
                    ESC_ID
                );
                let mut exit_text = [0u16; 64];
                let length = GetWindowTextW(
                    panel.buttons[MENU_ACTIONS.len() + 1],
                    exit_text.as_mut_ptr(),
                    64,
                ) as usize;
                assert_eq!(
                    String::from_utf16_lossy(&exit_text[..length]),
                    if page == Page::Home {
                        Language::from_langid(GetUserDefaultUILanguage())
                            .text("Esc — Close", "Esc — Закрыть")
                    } else {
                        Language::from_langid(GetUserDefaultUILanguage())
                            .text("Esc — Back", "Esc — Назад")
                    }
                );
                if page == Page::Home {
                    let mut first = Rect::default();
                    let mut second = Rect::default();
                    let mut third = Rect::default();
                    GetWindowRect(panel.buttons[0], &mut first);
                    GetWindowRect(panel.buttons[1], &mut second);
                    GetWindowRect(panel.buttons[2], &mut third);
                    assert!((first.width() - second.width()).abs() <= 1);
                    assert_eq!((first.top, first.bottom), (second.top, second.bottom));
                    assert!(first.height() >= 48);
                    assert!(third.top > first.bottom);
                    assert!((third.width() - first.width()).abs() <= 1);
                    assert_eq!((third.left, third.right), (second.left, second.right));
                    assert!(first.top >= heading.bottom);
                }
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
                    let transparent = page == Page::Home;
                    assert_eq!(window_style(panel.hwnd, -20) & 0x80000 != 0, transparent);
                    assert_eq!(window_style(panel.hwnd, -16) & 0x00800000 == 0, transparent);
                    if transparent {
                        let (mut color, mut alpha, mut flags) = (0, 0, 0);
                        assert_ne!(
                            GetLayeredWindowAttributes(
                                panel.hwnd, &mut color, &mut alpha, &mut flags
                            ),
                            0
                        );
                        assert_eq!((color, flags), (colors.transparency_key(), 1));
                        assert_eq!(
                            window_style(panel.hwnd, -20) & 0x20,
                            0,
                            "menu buttons must not inherit whole-window mouse passthrough"
                        );
                    }
                    let brush = panel.theme.as_ref().unwrap().background.get();
                    panel.apply_theme(mode, colors).unwrap();
                    assert_eq!(
                        brush,
                        panel.theme.as_ref().unwrap().background.get(),
                        "unchanged colors must reuse brushes"
                    );
                    assert_eq!(panel.theme.as_ref().unwrap().colors.get(), colors);
                    // WM_PRINT without PRF_CHECKVISIBLE renders our hidden native controls.
                    SendMessageW(panel.hwnd, 0x0317, dc as usize, 0x001e);
                    let mut heading = Rect::default();
                    GetWindowRect(panel.children[0], &mut heading);
                    let ink = (heading.top - actual.top..heading.bottom - actual.top)
                        .flat_map(|y| {
                            (heading.left - actual.left..heading.right - actual.left)
                                .map(move |x| (x, y))
                        })
                        .filter(|&(x, y)| GetPixel(dc, x, y) == colors.text)
                        .count();
                    assert!(ink > 250, "{mode:?} block wordmark must render");
                    assert_eq!(
                        GetPixel(dc, 6, 6),
                        if transparent {
                            colors.transparency_key()
                        } else {
                            colors.background
                        },
                        "{mode:?} panel background"
                    );
                    let samples: &[(i32, i32)] = if page == Page::Shortcuts {
                        &[(10, 100), (10, 470), (10, 500)]
                    } else {
                        &[(6, 70), (6, 110)]
                    };
                    for &(x, y) in samples {
                        assert_eq!(
                            GetPixel(dc, x, y),
                            if transparent {
                                colors.transparency_key()
                            } else {
                                colors.background
                            },
                            "{mode:?} title/table/footer background at {x},{y}"
                        );
                    }
                    if page == Page::Home {
                        let mut root = Rect::default();
                        let mut tile = Rect::default();
                        GetWindowRect(panel.hwnd, &mut root);
                        GetWindowRect(panel.buttons[0], &mut tile);
                        let border = panel.theme.as_ref().unwrap().outline();
                        assert_eq!(
                            GetPixel(
                                dc,
                                tile.left - root.left + tile.width() / 2,
                                tile.top - root.top
                            ),
                            border,
                            "{mode:?} tile border"
                        );
                        assert_eq!(
                            GetPixel(dc, tile.left - root.left + 3, tile.top - root.top + 3),
                            colors.background,
                            "{mode:?} tile surface"
                        );
                        assert_eq!(
                            GetPixel(dc, tile.left - root.left, tile.top - root.top),
                            colors.transparency_key(),
                            "{mode:?} rounded tile corner must be cut out"
                        );
                        assert_eq!(
                            GetPixel(
                                dc,
                                tile.left - root.left + 60 * dpi / 96,
                                tile.top - root.top + tile.height() / 2
                            ),
                            colors.background,
                            "button interior must remain clickable, not color-keyed"
                        );
                    }
                    capture.export(&format!(
                        "{}-{mode:?}.bmp",
                        if page == Page::Home { "home" } else { "keys" }
                    ));
                }
            }
            // A DPI layout refresh must keep a manual position, not recenter or hide.
            let suggested = Rect {
                left: 96,
                top: 120,
                right: 736,
                bottom: 640,
            };
            SendMessageW(
                panel.hwnd,
                0x02e0,
                144 | (144 << 16),
                (&suggested as *const Rect) as isize,
            );
            assert!(panel.theme.as_ref().unwrap().layout_pending.get());
            panel.service_layout(false).unwrap();
            let mut actual = Rect::default();
            GetWindowRect(panel.hwnd, &mut actual);
            assert_eq!(
                actual, suggested,
                "child layout must not reposition a dragged root"
            );
            let capture_before = GetCapture();
            panel.drag = Some(PanelDrag {
                origin: Point { x: 40, y: 40 },
                pressed: Point::default(),
            });
            panel.finish_drag(true);
            assert!(panel.drag.is_none());
            assert_eq!(
                GetCapture(),
                capture_before,
                "do not release anyone else's capture"
            );
            panel.anchor = Point { x: -9999, y: 9999 };
            panel.show_page(Page::Shortcuts, false).unwrap();
            GetWindowRect(panel.hwnd, &mut actual);
            assert_eq!(
                actual,
                centered_rect(
                    panel.area,
                    (
                        KEYS_SIZE.0 * GetDpiForWindow(panel.hwnd).max(96) as i32 / 96,
                        KEYS_SIZE.1 * GetDpiForWindow(panel.hwnd).max(96) as i32 / 96,
                    )
                )
                .unwrap(),
                "every help opening must reset a manual position to the center"
            );
            panel.open_home(false).unwrap();
            GetWindowRect(panel.hwnd, &mut actual);
            assert_eq!(
                actual,
                popup_rect(
                    panel.area,
                    (panel.anchor.x, panel.anchor.y),
                    (
                        HOME_SIZE.0 * GetDpiForWindow(panel.hwnd).max(96) as i32 / 96,
                        HOME_SIZE.1 * GetDpiForWindow(panel.hwnd).max(96) as i32 / 96
                    ),
                )
                .unwrap(),
                "Back must use a freshly sampled cursor instead of the stale anchor"
            );
            assert_ne!((panel.anchor.x, panel.anchor.y), (-9999, 9999));
            panel.update_paused(true);
            let mut caption = [0u16; 64];
            let length = GetWindowTextW(panel.buttons[1], caption.as_mut_ptr(), 64) as usize;
            assert_eq!(
                String::from_utf16_lossy(&caption[..length]),
                Action::TogglePause
                    .menu_label(Language::from_langid(GetUserDefaultUILanguage()), true)
            );
            for id in MENU_ID..=ESC_ID {
                SendMessageW(panel.buttons[id - MENU_ID], 0x00f5, 0, 0); // BM_CLICK
                let mut command: Msg = std::mem::zeroed();
                assert_ne!(
                    PeekMessageW(
                        &mut command,
                        panel.hwnd,
                        WM_PANEL_COMMAND,
                        WM_PANEL_COMMAND,
                        1
                    ),
                    0
                );
                assert_eq!(command.wparam, id);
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
            size_of::<DrawItem>(),
            if cfg!(target_pointer_width = "64") {
                64
            } else {
                48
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
