//! All FFI and unsafe boundaries live here; COM stays on the message-loop thread.
use crate::model::{
    centered_rect, drag_position, floating_rect, grid, neighbor, popup_rect, reconcile, Direction,
    GridLayout, Rect,
};
use crate::shortcuts::{
    help_columns, help_rows, Action, ActionSource, Language, BINDINGS, MENU_ACTIONS,
};
use crate::theme::{Palette, Theme, WORDMARK};
use std::cell::Cell;
use std::collections::BTreeMap;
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
const WM_PANEL_COMMAND: u32 = 0x8003;
const WM_PANEL_LAYOUT: u32 = 0x8004;
const MENU_ID: usize = 100;
const BACK_ID: usize = MENU_ID + MENU_ACTIONS.len();
const DISMISS_ID: usize = BACK_ID + 1;
const HOME_SIZE: (i32, i32) = (368, 170);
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
    fn FrameRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn DrawTextW(dc: Handle, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
}

#[link(name = "comctl32")]
extern "system" {
    fn InitCommonControlsEx(controls: *const CommonControls) -> i32;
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
                // SAFETY: читается стиль проверенного текущего окна.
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
    // SAFETY: HWND/PID проверяется перед изменением только Z-порядка.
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
    dark: Cell<bool>,
    glyph_font: Cell<Handle>,
    layout_pending: Cell<bool>,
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

/// Paint original terminal-block lettering in the existing draggable heading.
unsafe fn draw_wordmark(item: &DrawItem, theme: &PanelTheme) {
    // SAFETY: the owner-draw DC is borrowed; stock brushes require no allocation.
    unsafe {
        let saved = SaveDC(item.dc);
        if saved == 0 {
            return;
        }
        FillRect(item.dc, &item.rect, theme.background.get());
        let dpi = GetDpiForWindow(item.hwnd).max(96) as i32;
        let columns = WORDMARK.len() as i32 * 5 - 1;
        let shadow = (dpi / 96).max(1);
        let cx = (7 * dpi / 96)
            .min((item.rect.width() - shadow) / columns)
            .max(1);
        let cy = (6 * dpi / 96).min((item.rect.height() - shadow) / 7).max(1);
        let left = item.rect.left + (item.rect.width() - columns * cx - shadow) / 2;
        let top = item.rect.top + (item.rect.height() - 7 * cy - shadow) / 2;
        for (offset, color) in [
            (shadow, theme.colors.get().header),
            (0, theme.colors.get().text),
        ] {
            SetDCBrushColor(item.dc, color);
            for (index, glyph) in WORDMARK.iter().enumerate() {
                for (row, bits) in glyph.iter().enumerate() {
                    for column in 0..4 {
                        if bits & (1 << (3 - column)) == 0 {
                            continue;
                        }
                        let x = left + (index as i32 * 5 + column) * cx + offset;
                        let y = top + row as i32 * cy + offset;
                        let rect = Rect {
                            left: x,
                            top: y,
                            right: x + cx,
                            bottom: y + cy,
                        };
                        FillRect(item.dc, &rect, GetStockObject(18));
                    }
                }
            }
        }
        RestoreDC(item.dc, saved);
    }
}

/// Draw all menu tiles with the same fonts, palette, and native focus state.
unsafe fn draw_tile(item: &DrawItem, theme: &PanelTheme) {
    // SAFETY: WM_DRAWITEM borrows this DC; SaveDC/RestoreDC preserve its state.
    unsafe {
        let saved = SaveDC(item.dc);
        if saved == 0 {
            return;
        }
        let colors = theme.colors.get();
        let active = item.state & (1 | 0x10 | 0x40) != 0;
        let back = item.control_id as usize == BACK_ID;
        let dismiss = item.control_id as usize == DISMISS_ID;
        let corner = back || dismiss;
        FillRect(
            item.dc,
            &item.rect,
            if active {
                theme.header.get()
            } else {
                theme.background.get()
            },
        );
        SetDCBrushColor(
            item.dc,
            if active || colors.header == colors.background {
                colors.text
            } else {
                colors.header
            },
        );
        if !corner || active {
            FrameRect(item.dc, &item.rect, GetStockObject(18));
        }
        SetTextColor(item.dc, colors.text);
        SetBkMode(item.dc, 1);
        let font = SendMessageW(item.hwnd, 0x0031, 0, 0) as Handle;
        if !font.is_null() {
            SelectObject(item.dc, font);
        }
        let mut text = [0u16; 64];
        let length = if corner {
            text[0] = if dismiss { '×' } else { '←' } as u16;
            1
        } else {
            GetWindowTextW(item.hwnd, text.as_mut_ptr(), text.len() as i32)
        };
        let dpi = GetDpiForWindow(item.hwnd).max(96) as i32;
        let mut label = item.rect;
        if !corner {
            label.left += 34 * dpi / 96;
            label.right -= 6 * dpi / 96;
        }
        DrawTextW(
            item.dc,
            text.as_ptr(),
            length,
            &mut label,
            0x0001 | 0x0004 | 0x0020 | 0x0800,
        );
        if !corner {
            if let Some(action) = (item.control_id as usize)
                .checked_sub(MENU_ID)
                .and_then(|i| MENU_ACTIONS.get(i))
            {
                SelectObject(item.dc, theme.glyph_font.get());
                let language = Language::from_langid(GetUserDefaultUILanguage());
                let glyph = wide(action.caption(language).0);
                let mut icon = item.rect;
                icon.left += 6 * dpi / 96;
                icon.right = icon.left + 24 * dpi / 96;
                DrawTextW(
                    item.dc,
                    glyph.as_ptr(),
                    (glyph.len() - 1) as i32,
                    &mut icon,
                    0x0001 | 0x0004 | 0x0020,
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
                        draw_wordmark(item, theme);
                        return 1;
                    }
                }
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
    children: [Hwnd; 3], // Heading, report list, dismissal hint.
    fonts: [Handle; 2],
    font_dpi: u32,
    buttons: [Hwnd; 5],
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

impl PanelWindow {
    fn create(&mut self, area: Rect) -> Result<(), String> {
        self.area = area;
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
            let name = wide("Organazio.Panel");
            let class = WindowClass {
                style: 0,
                procedure: panel_procedure,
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
                0x80 | 0x10000, // Tool window with native child keyboard navigation.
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
                    0x0001 | 0x0004 | 0x0008 | 0x8000 | 0x4000 | 0x10000 // No redundant header.
                } else if index == 0 {
                    0x000d // SS_OWNERDRAW; native accessible text is retained.
                } else {
                    2 // Right-aligned Esc hint.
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
            SetWindowTheme(self.children[1], wide("Explorer").as_ptr(), null());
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
            let list = self.children[1];
            SendMessageW(list, 0x1001, 0, colors.background as isize);
            SendMessageW(list, 0x1024, 0, colors.text as isize);
            SendMessageW(list, 0x1026, 0, colors.background as isize);
            if changed {
                let dark = i32::from(appearance == Theme::Dark);
                DwmSetWindowAttribute(self.hwnd, 20, (&dark as *const i32).cast(), 4);
            }
            for child in [self.hwnd, self.children[0], list, self.children[2]]
                .into_iter()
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
                ui_font("Consolas", 13, 400, dpi),
                ui_font("Segoe UI Emoji", 20, 400, dpi),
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
                theme.glyph_font.set(fonts[1]);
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
        let scale = |value: i32| (value * dpi as i32 / 96).max(1);
        // SAFETY: children are live and copy supplied UTF-16 text synchronously.
        unsafe {
            SetWindowTextW(self.children[0], wide("Organazio").as_ptr());
            SetWindowTextW(self.children[2], wide("Esc").as_ptr());
            let mut client = Rect::default();
            if GetClientRect(self.hwnd, &mut client) == 0 {
                return Err(last_error("could not measure the shortcut panel"));
            }
            let padding = scale(16);
            let width = (client.width() - 2 * padding).max(1);
            let table_top = scale(76);
            let table_height = (client.height() - table_top - scale(34)).max(1);
            let heading_padding = scale(if self.page == Page::Home { 40 } else { 56 });
            if MoveWindow(
                self.children[0],
                heading_padding,
                scale(8),
                (client.width() - 2 * heading_padding).max(1),
                scale(48),
                1,
            ) == 0
                || MoveWindow(self.children[1], padding, table_top, width, table_height, 1) == 0
                || MoveWindow(
                    self.children[2],
                    padding,
                    client.height() - scale(26),
                    width,
                    scale(20),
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
                self.buttons[3],
                wide(language.text("Back", "Назад")).as_ptr(),
            );
            SetWindowTextW(
                self.buttons[4],
                wide(language.text("Close panel", "Закрыть панель")).as_ptr(),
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
            let dpi = GetDpiForWindow(self.hwnd).max(96);
            let scale = |n: i32| (n * dpi as i32 / 96).max(1);
            let size = if page == Page::Home {
                (scale(HOME_SIZE.0), scale(HOME_SIZE.1))
            } else {
                (scale(640), scale(520))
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
                0x0014,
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
            let dpi = GetDpiForWindow(self.hwnd).max(96);
            let scale = |n: i32| (n * dpi as i32 / 96).max(1);
            let page = self.page;
            self.populate(Language::from_langid(GetUserDefaultUILanguage()), dpi)?;
            self.update_paused(paused);
            let mut client = Rect::default();
            GetClientRect(self.hwnd, &mut client);
            let tiles = grid(
                Rect {
                    left: scale(6),
                    top: scale(66),
                    right: client.right - scale(6),
                    bottom: scale(142).min(client.bottom - scale(26)),
                },
                MENU_ACTIONS.len(),
                scale(1),
            );
            if tiles.len() != MENU_ACTIONS.len() {
                return Err("work area is too small for menu tiles".into());
            }
            MoveWindow(
                self.buttons[4],
                client.right - scale(32),
                scale(8),
                scale(24),
                scale(24),
                1,
            );
            ShowWindow(self.buttons[4], 8);
            for (index, rect) in tiles.iter().enumerate() {
                MoveWindow(
                    self.buttons[index],
                    rect.left,
                    rect.top,
                    rect.width(),
                    rect.height(),
                    1,
                );
                ShowWindow(self.buttons[index], if page == Page::Home { 8 } else { 0 });
            }
            MoveWindow(
                self.buttons[3],
                scale(16),
                scale(22),
                scale(32),
                scale(32),
                1,
            );
            ShowWindow(self.buttons[3], if page == Page::Shortcuts { 8 } else { 0 });
            ShowWindow(
                self.children[1],
                if page == Page::Shortcuts { 8 } else { 0 },
            );
            self.refresh_theme()?;
            if IsWindowVisible(self.hwnd) != 0 {
                SetFocus(if page == Page::Home {
                    self.buttons[0]
                } else {
                    self.children[1]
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

    fn dismiss_key(&mut self, message: &Msg, desktops: &DesktopManager, paused: bool) -> bool {
        if !self.owns(message) || message.message != 0x0100 {
            return false;
        }
        if message.wparam == 0x1b {
            if self.page == Page::Shortcuts {
                if let Err(error) = self.open_home(paused) {
                    eprintln!("Organazio: {error}");
                    self.hide(desktops, true);
                }
            } else {
                self.hide(desktops, true);
            }
            return true;
        }
        if message.wparam == 0x0d {
            // SAFETY: only native buttons owned by this panel dispatch menu commands.
            let id = unsafe { GetDlgCtrlID(GetFocus()) } as usize;
            if (MENU_ID..=BACK_ID).contains(&id) {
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
        self.fonts = [null_mut(); 2];
        self.font_dpi = 0;
        self.buttons = [null_mut(); 5];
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
                if msg.wparam == DISMISS_ID {
                    panel.hide(&desktops, true);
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
                state.refresh(&desktops)
            }
            WM_APPEARANCE if !msg.hwnd.is_null() && msg.hwnd == panel.hwnd => {
                if let Err(error) = panel.refresh_theme() {
                    eprintln!("Organazio: {error}");
                }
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
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_ne!(DISMISS_ID, BACK_ID);
        assert!(DISMISS_ID - MENU_ID >= MENU_ACTIONS.len());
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
            let mut pixels = vec![0u8; 720 * 600 * 3];
            let mut info = [0u32; 10];
            info[0] = 40;
            info[1] = 720;
            info[2] = 600;
            info[3] = 1 | (24 << 16);
            info[5] = pixels.len() as u32;
            // SAFETY: deselect the owned bitmap before reading its 24-bit DIB.
            unsafe {
                SelectObject(self.dc, self.old);
                let lines = GetDIBits(
                    self.dc,
                    self.bitmap,
                    0,
                    600,
                    pixels.as_mut_ptr().cast(),
                    info.as_mut_ptr().cast(),
                    0,
                );
                SelectObject(self.dc, self.bitmap);
                assert_eq!(lines, 600);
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
            let mut panel = PanelWindow::default();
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
            assert!(set_topmost(id, false));
            panel.populate(Language::English, 96).unwrap();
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
            let bitmap = CreateCompatibleBitmap(screen, 720, 600);
            ReleaseDC(null_mut(), screen);
            assert!(!dc.is_null() && !bitmap.is_null());
            let capture = Capture {
                dc,
                bitmap,
                old: SelectObject(dc, bitmap),
            };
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
                        if index == 4 {
                            true
                        } else if index < 3 {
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
                    (640 * dpi / 96, 520 * dpi / 96)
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
                GetWindowRect(panel.buttons[4], &mut exit);
                GetWindowRect(panel.children[0], &mut heading);
                assert!(
                    exit.left >= heading.right,
                    "Close panel must not overlap the heading"
                );
                assert_eq!(exit.right - origin.x, client.width() - 8 * dpi / 96);
                assert_eq!(exit.top - origin.y, 8 * dpi / 96);
                assert_eq!(exit.width(), 24 * dpi / 96);
                let mut exit_text = [0u16; 64];
                let length = GetWindowTextW(panel.buttons[4], exit_text.as_mut_ptr(), 64) as usize;
                assert_eq!(
                    String::from_utf16_lossy(&exit_text[..length]),
                    Language::from_langid(GetUserDefaultUILanguage())
                        .text("Close panel", "Закрыть панель")
                );
                if page == Page::Home {
                    let mut first = Rect::default();
                    let mut second = Rect::default();
                    GetWindowRect(panel.buttons[0], &mut first);
                    GetWindowRect(panel.buttons[1], &mut second);
                    assert!((first.width() - second.width()).abs() <= 1);
                    assert_eq!((first.top, first.bottom), (second.top, second.bottom));
                    assert_eq!(
                        first.height(),
                        (142 * dpi / 96 - 66 * dpi / 96) / 2 - 2 * (dpi / 96)
                    );
                    let margin = 6 * dpi / 96 + dpi / 96;
                    assert_eq!(first.left - origin.x, margin);
                    assert_eq!(origin.x + client.right - second.right, margin);
                    assert_eq!(second.left - first.right, 2 * (dpi / 96));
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
                    let mut heading = Rect::default();
                    GetWindowRect(panel.children[0], &mut heading);
                    let ink = (heading.top - actual.top..heading.bottom - actual.top)
                        .flat_map(|y| {
                            (heading.left - actual.left..heading.right - actual.left)
                                .map(move |x| (x, y))
                        })
                        .filter(|&(x, y)| GetPixel(dc, x, y) == colors.text)
                        .count();
                    assert!(ink > 500, "{mode:?} block wordmark must render");
                    assert_eq!(
                        GetPixel(dc, 6, 6),
                        colors.background,
                        "{mode:?} panel background"
                    );
                    let samples: &[(i32, i32)] = if page == Page::Shortcuts {
                        &[(600, 30), (600, 470), (580, 500)]
                    } else {
                        &[(6, 70), (6, 110)]
                    };
                    for &(x, y) in samples {
                        assert_eq!(
                            GetPixel(dc, x, y),
                            colors.background,
                            "{mode:?} title/table/footer background at {x},{y}"
                        );
                    }
                    if page == Page::Home {
                        let mut root = Rect::default();
                        let mut tile = Rect::default();
                        GetWindowRect(panel.hwnd, &mut root);
                        GetWindowRect(panel.buttons[0], &mut tile);
                        let border = if colors.header == colors.background {
                            colors.text
                        } else {
                            colors.header
                        };
                        assert_eq!(
                            GetPixel(dc, tile.left - root.left, tile.top - root.top),
                            border,
                            "{mode:?} tile border"
                        );
                        assert_eq!(
                            GetPixel(dc, tile.left - root.left + 3, tile.top - root.top + 3),
                            colors.background,
                            "{mode:?} tile surface"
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
                centered_rect(panel.area, (640, 520)).unwrap(),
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
            for id in MENU_ID..=DISMISS_ID {
                SendMessageW(panel.hwnd, 0x0111, id, panel.buttons[id - MENU_ID] as isize);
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
