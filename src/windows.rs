//! Native coordination. Unsafe boundaries stay in this module and its children.
use crate::model::resize_bounds::{contain_translation, Containment};
use crate::model::{
    bounds_match, centered_rect, drag_position, floating_rect, neighbor, popup_rect, reconcile,
    Direction, GridLayout, Rect, StartupGate,
};
use crate::shortcuts::{help_sections, Action, ActionSource, Language, BINDINGS, MENU_ACTIONS};
use crate::theme::{Palette, Theme, WORDMARK};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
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
static LOCATION_WAKE_PENDING: AtomicBool = AtomicBool::new(false);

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
        let foreground = if !hwnd.is_null()
            && desktop::shell_surface(hwnd) != Some(true)
            && self.contains(hwnd) == Some(true)
        {
            self.desktop(hwnd)
        } else {
            None
        };
        foreground.or_else(desktop::current_hint)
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
    elevated: Vec<WindowId>,
    inaccessible: Vec<(WindowId, access::AccessError)>,
}

struct Enumeration<'a> {
    desktops: &'a DesktopManager,
    desktop: Guid,
    windows: Vec<Observed>,
    elevated: Vec<WindowId>,
    inaccessible: Vec<(WindowId, access::AccessError)>,
    access: &'a mut access::FrameAccess,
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

fn observable(hwnd: Hwnd) -> bool {
    // SAFETY: these queries accept invalid handles and report failure.
    unsafe {
        let style = window_style(hwnd, -16);
        let extended = window_style(hwnd, -20);
        let mut pid = 0;
        !hwnd.is_null()
            && hwnd != GetShellWindow()
            && IsWindowVisible(hwnd) != 0
            && IsIconic(hwnd) == 0
            && style & 0x40000000 == 0 // WS_CHILD
            && extended & (0x80 | 0x08000000) == 0 // TOOLWINDOW, NOACTIVATE
            && GetWindowThreadProcessId(hwnd, &mut pid) != 0
            && pid != GetCurrentProcessId()
    }
}

fn tile_style(hwnd: Hwnd) -> bool {
    // SAFETY: чтение стилей и владельца не меняет окно.
    unsafe { GetWindow(hwnd, 4).is_null() && window_style(hwnd, -16) & 0x00040000 != 0 }
}

fn manageable(hwnd: Hwnd) -> bool {
    if !observable(hwnd) || !tile_style(hwnd) {
        return false;
    }
    let mut pid = 0;
    // SAFETY: локальный выходной PID; HWND проверяется повторно в classify.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    access::can_manage(WindowId {
        hwnd: hwnd as isize,
        pid,
    })
}

unsafe extern "system" fn enumerate(hwnd: Hwnd, data: isize) -> i32 {
    // SAFETY: EnumWindows synchronously forwards the original Enumeration pointer.
    let context = unsafe { &mut *(data as *mut Enumeration<'_>) };
    // SAFETY: these Win32 queries accept HWNDs supplied by EnumWindows.
    unsafe {
        if !observable(hwnd) {
            return 1;
        }
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 {
            context.failed = true;
            return 0;
        }
        let id = WindowId {
            hwnd: hwnd as isize,
            pid,
        };
        // Cloaked shell surfaces (for example empty ApplicationFrameWindow
        // ghosts) may have no virtual-desktop GUID; skip them before asking.
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(hwnd, 14, (&mut cloaked as *mut u32).cast(), 4) < 0 {
            context.failed = true;
            return 0;
        }
        if cloaked != 0 {
            return 1;
        }
        let access = context.access.classify(id);
        if access != access::WindowAccess::HigherIntegrity
            && (!tile_style(hwnd) || IsZoomed(hwnd) != 0)
        {
            return 1;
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
            // A window without its own desktop GUID is not ours to tile; one
            // such window must not invalidate the whole snapshot.
            None => return 1,
        }
        match access {
            access::WindowAccess::HigherIntegrity => {
                context.elevated.push(id);
                return 1;
            }
            access::WindowAccess::Unknown(error) => {
                context.inaccessible.push((id, error));
                return 1;
            }
            access::WindowAccess::Manageable => {}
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
            id,
            monitor: monitor as isize,
            area: info.work,
        });
    }
    1
}

fn snapshot(desktops: &DesktopManager) -> Option<Snapshot> {
    snapshot_with_access(desktops, &mut access::FrameAccess::new())
}

fn snapshot_with_access(
    desktops: &DesktopManager,
    access: &mut access::FrameAccess,
) -> Option<Snapshot> {
    let desktop = desktops.current()?;
    let mut context = Enumeration {
        desktops,
        desktop,
        windows: Vec::new(),
        elevated: Vec::new(),
        inaccessible: Vec::new(),
        access,
        failed: false,
    };
    // SAFETY: context outlives the synchronous EnumWindows call.
    let ok = unsafe { EnumWindows(enumerate, (&mut context as *mut Enumeration<'_>) as isize) };
    if ok == 0 || context.failed || desktops.current()? != desktop {
        return None;
    }
    context.windows.sort_by_key(|window| window.id);
    context.elevated.sort();
    context.inaccessible.sort_by_key(|&(id, _)| id);
    Some(Snapshot {
        desktop,
        windows: context.windows,
        elevated: context.elevated,
        inaccessible: context.inaccessible,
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

struct State {
    groups: BTreeMap<(Guid, isize), Group>,
    floating: BTreeSet<WindowId>,
    pending: Option<Snapshot>,
    applied: Option<Snapshot>,
    paused: bool,
    dragging: Option<isize>,
    resize: Option<ResizeSession>,
    finishing_resize: Option<ResizeSession>,
    // Удерживает только автоматическую раскладку после отказа, не новые ручные жесты.
    boundary_blocks: BTreeMap<(Guid, isize), BTreeSet<WindowId>>,
    dirty: bool,
    layers: layers::NativeLayers,
    layers_dirty: bool,
    diagnostic_hz: Option<u32>,
    magic: magic_place::MagicPlaces,
}

impl State {
    fn new() -> Self {
        Self {
            groups: BTreeMap::new(),
            floating: BTreeSet::new(),
            pending: None,
            applied: None,
            paused: false,
            dragging: None,
            resize: None,
            finishing_resize: None,
            boundary_blocks: BTreeMap::new(),
            dirty: true,
            layers: layers::NativeLayers::default(),
            layers_dirty: true,
            diagnostic_hz: None,
            magic: magic_place::MagicPlaces::default(),
        }
    }

    fn is_floating(&self, id: WindowId) -> bool {
        self.floating.contains(&id)
    }

    fn can_begin_resize(&self, current: &Snapshot) -> bool {
        !self.paused && self.finishing_resize.is_none() && self.applied.as_ref() == Some(current)
    }

    fn layout_verified(&self, desktops: &DesktopManager) -> bool {
        if self.paused || self.dragging.is_some() || self.finishing_resize.is_some() || self.dirty {
            return false;
        }
        let Some(current) = snapshot(desktops) else {
            return false;
        };
        if self.applied.as_ref() != Some(&current) || self.pending.as_ref() != Some(&current) {
            return false;
        }
        for window in current
            .windows
            .iter()
            .filter(|w| !self.is_floating(w.id) && !self.magic.excludes(w.id))
        {
            let Some(group) = self.groups.get(&(current.desktop, window.monitor)) else {
                return false;
            };
            let Some(index) = group.order.iter().position(|&id| id == window.id) else {
                return false;
            };
            let cells = group.layout.cells(window.area, GAP);
            let Some(&cell) = cells.get(index) else {
                return false;
            };
            let expected = self.magic.target(window.id, cell);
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
        self.cancel_resize("replaced");
        if self.paused {
            return;
        }
        let mut frame = access::FrameAccess::new();
        let Some(current) = snapshot_with_access(desktops, &mut frame) else {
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
        let Some(interaction_before) = visible_bounds(window.id) else {
            return;
        };
        if self.magic_begin(window, &current, interaction_before) {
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
        // Начальная раскладка не становится «подтверждённой» только по факту
        // принятия SetWindowPos: соседи должны действительно занимать ячейки.
        let Some(restore) = self.resize_start_restore(
            current.desktop,
            window,
            &group.order,
            &cells,
            visible_bounds,
        ) else {
            return;
        };
        let mut session = ResizeSession::new(
            window.clone(),
            current,
            group.order.clone(),
            group.layout.clone(),
            before,
            cells,
            self.diagnostic_hz,
        );
        session.metrics.full_scans = 1;
        session.interaction_before = interaction_before;
        if restore {
            session.request_baseline_restore();
        }
        session.metrics.integrity_queries = frame.queries();
        self.resize = Some(session);
    }

    fn cancel_resize(&mut self, reason: &str) {
        self.magic.cancel_gesture();
        for session in [self.resize.take(), self.finishing_resize.take()]
            .into_iter()
            .flatten()
        {
            self.retire_resize(session, reason);
        }
    }

    fn retire_resize(&mut self, candidate: ResizeSession, reason: &str) {
        if candidate.blocks_on_cancel() {
            self.block_resize(&candidate, reason);
        } else if candidate.had_boundary() {
            if let Some(group) = self
                .groups
                .get_mut(&(candidate.snapshot.desktop, candidate.monitor))
            {
                group.layout = candidate.confirmed();
            }
        }
        candidate.report(reason);
        self.dirty = true;
        self.pending = None;
    }

    fn boundary_blocked(&self, desktop: Guid, monitor: isize, ids: &[WindowId]) -> bool {
        self.boundary_blocks
            .iter()
            .any(|(&(source_desktop, source_monitor), participants)| {
                desktop == source_desktop
                    && (monitor == source_monitor || ids.iter().any(|id| participants.contains(id)))
            })
    }

    fn resize_start_restore(
        &self,
        desktop: Guid,
        window: &Observed,
        order: &[WindowId],
        cells: &[Rect],
        mut bounds: impl FnMut(WindowId) -> Option<Rect>,
    ) -> Option<bool> {
        if order.len() != cells.len() {
            return None;
        }
        let retry = self.boundary_blocked(desktop, window.monitor, order);
        let mut restore = false;
        for (&id, &cell) in order.iter().zip(cells).filter(|(id, _)| **id != window.id) {
            let Some(actual) = bounds(id) else {
                eprintln!("Organazio: resize-not-started active={:?} reason=initial-neighbor-unavailable id={id:?}", window.id);
                return None;
            };
            if actual != cell {
                if !retry {
                    eprintln!("Organazio: resize-not-started active={:?} reason=initial-neighbor-mismatch id={id:?} target={cell:?} actual={actual:?}", window.id);
                    return None;
                }
                restore = true;
            }
        }
        Some(restore)
    }

    fn block_resize(&mut self, candidate: &ResizeSession, reason: &str) {
        self.boundary_blocks
            .entry((candidate.snapshot.desktop, candidate.monitor))
            .or_default()
            .extend(candidate.order.iter().copied());
        if let Some(group) = self
            .groups
            .get_mut(&(candidate.snapshot.desktop, candidate.monitor))
        {
            group.layout = candidate.confirmed();
        }
        eprintln!(
            "Organazio: resize-attempt-stopped monitor={} reason={reason}; automatic layout held, next manual gesture or Tile may retry",
            candidate.monitor
        );
    }

    fn retry_boundary(&mut self, desktop: Guid, monitor: isize, id: WindowId) -> bool {
        let old = self.boundary_blocks.len();
        self.boundary_blocks
            .retain(|&(source_desktop, source_monitor), ids| {
                source_desktop != desktop || (source_monitor != monitor && !ids.contains(&id))
            });
        self.boundary_blocks.len() != old
    }

    fn complete_resize(&mut self, candidate: &ResizeSession) {
        debug_assert!(candidate.final_submitted && candidate.pending_count() == 0);
        self.retry_boundary(candidate.snapshot.desktop, candidate.monitor, candidate.id);
        candidate.report(candidate.completion_result());
    }

    fn observe_resize(
        &self,
        candidate: &mut ResizeSession,
        desktops: &DesktopManager,
        frame: &mut access::FrameAccess,
        profile: &ProfileStep,
        membership: &mut FrameMembership,
    ) -> Option<PendingStatus> {
        let context_scope = profile.scope(Stage::Context);
        let desktop = candidate.snapshot.desktop;
        candidate.context_available = true;
        if self.paused {
            candidate.cancel_reason = "paused";
            return None;
        }
        let Some(current_desktop) = desktops.current() else {
            candidate.wait_context("desktop-unavailable");
            return Some(PendingStatus::Waiting);
        };
        if current_desktop != desktop {
            candidate.cancel_reason = "desktop-changed";
            return None;
        }
        if monitor_area(candidate.monitor) != Some(candidate.area) {
            candidate.cancel_reason = "work-area-changed";
            return None;
        }
        if !candidate.has_pending() && !candidate.active_resize_pending() {
            return Some(candidate.observe_pending(candidate.now_ns(), visible_bounds));
        }
        for &id in &candidate.order {
            if !id.live() {
                candidate.cancel_reason = "participant-destroyed-or-pid-changed";
                return None;
            }
            if self.is_floating(id)
                || !observable(id.handle())
                || !tile_style(id.handle())
                || unsafe { IsZoomed(id.handle()) } != 0
            {
                candidate.cancel_reason = "participant-ineligible";
                return None;
            }
            if !frame.can_manage(id) {
                candidate.cancel_reason = "participant-access-changed";
                return None;
            }
            match membership.check(id, || {
                (
                    desktops.contains(id.handle()),
                    desktops.desktop(id.handle()),
                )
            }) {
                Membership::Here => {}
                Membership::Unknown => {
                    candidate.wait_context("participant-desktop-unavailable");
                    return Some(PendingStatus::Waiting);
                }
                _ => {
                    candidate.cancel_reason = "participant-desktop-changed";
                    return None;
                }
            }
        }
        drop(context_scope);
        let now_ns = candidate.now_ns();
        let status = {
            let _scope = profile.scope(Stage::Pending);
            candidate.observe_pending(now_ns, visible_bounds)
        };
        if status == PendingStatus::Missing {
            candidate.cancel_reason = "pending-target-missing";
            return None;
        }
        let area = candidate.area;
        let monitor = candidate.monitor;
        let _scope = profile.scope(Stage::Safety);
        candidate.protect_bounds(now_ns, |id| {
            if desktops.current() != Some(desktop)
                || desktops.contains(id.handle()) != Some(true)
                || desktops.desktop(id.handle()) != Some(desktop)
                || monitor_area(monitor) != Some(area)
            {
                return None;
            }
            contain_window_with_access(id, area, frame)
        });
        Some(candidate.pending_status())
    }

    fn finish_interaction(&mut self, hwnd: isize, desktops: &DesktopManager) {
        if self.dragging != Some(hwnd) {
            return;
        }
        self.dragging = None;
        self.dirty = true;
        self.pending = None;
        if self.magic_finish(hwnd, desktops) {
            if let Some(session) = self.resize.take() {
                session.report("finished-magic-place");
            }
            return;
        }
        self.finishing_resize = self.resize.take();
        self.finish_resize(desktops);
    }

    fn finish_resize(&mut self, desktops: &DesktopManager) {
        let Some(mut candidate) = self.finishing_resize.take() else {
            return;
        };
        let mut frame = access::FrameAccess::new();
        let final_profile = ProfileStep::default();
        let mut membership = FrameMembership::new(candidate.snapshot.desktop);
        let Some(status) = self.observe_resize(
            &mut candidate,
            desktops,
            &mut frame,
            &final_profile,
            &mut membership,
        ) else {
            let reason = candidate.cancel_reason;
            self.retire_resize(candidate, reason);
            return;
        };
        if !candidate.context_available {
            self.finishing_resize = Some(candidate);
            return;
        }
        if candidate.active_resize_pending() {
            let Some(actual) = visible_bounds(candidate.id) else {
                self.retire_resize(candidate, "active-limit-bounds-unavailable-at-end");
                return;
            };
            if candidate.observe_active_resize(actual) == PendingStatus::Waiting {
                self.finishing_resize = Some(candidate);
                return;
            }
        }
        let stalled_original = candidate.can_replace_final_wait(status);
        if candidate.boundary_failed || (status == PendingStatus::Stalled && !stalled_original) {
            self.block_resize(&candidate, "final-target-not-confirmed");
            candidate.report("finished-attempt-stopped");
            return;
        }
        if candidate.has_pending() && !stalled_original {
            self.finishing_resize = Some(candidate);
            return;
        }
        candidate.metrics.full_scans += 1;
        let Some(current) = snapshot_with_access(desktops, &mut frame) else {
            candidate.wait_context("final-snapshot-unavailable");
            self.finishing_resize = Some(candidate);
            return;
        };
        let Some(group) = self.groups.get_mut(&(current.desktop, candidate.monitor)) else {
            candidate.report("cancelled-at-end");
            return;
        };
        let Some(after) = visible_bounds(candidate.id) else {
            self.retire_resize(candidate, "active-bounds-unavailable-at-end");
            return;
        };
        if candidate.awaiting_manual_resize(after) {
            self.retire_resize(candidate, "move-without-resize-held");
            return;
        }
        if !candidate.matches_resize(&current, group, after) {
            self.retire_resize(candidate, "final-context-changed");
            return;
        }
        candidate.context_ready();
        if candidate.final_submitted {
            self.complete_resize(&candidate);
            return;
        }
        let (layout, fallback) = candidate.final_layout(after, visible_bounds);
        let cells = layout.cells(candidate.area, GAP);
        if cells.len() != candidate.order.len() {
            self.block_resize(&candidate, "final-cell-count-mismatch");
            candidate.report("finished-attempt-stopped");
            return;
        }
        group.layout = layout.clone();
        candidate.begin_final(fallback);
        let mut intermediate = false;
        for (&id, cell) in candidate.order.iter().zip(cells) {
            if desktops.current() != Some(current.desktop)
                || desktops.contains(id.handle()) != Some(true)
                || desktops.desktop(id.handle()) != Some(current.desktop)
                || monitor_area(candidate.monitor) != Some(candidate.area)
            {
                self.retire_resize(candidate, "final-context-changed-before-command");
                return;
            }
            match position_resize_with_access(id, cell, candidate.area, &mut frame) {
                Some((true, step)) => {
                    intermediate |= step != cell;
                    let now_ns = candidate.now_ns();
                    candidate.pending.push(id, step, now_ns);
                }
                Some((false, _)) => {}
                None => {
                    self.block_resize(&candidate, "final-command-rejected");
                    candidate.report("finished-attempt-stopped");
                    return;
                }
            }
        }
        if intermediate {
            candidate.stage_final(layout, fallback);
        }
        candidate.metrics.integrity_queries += frame.queries();
        if candidate.has_pending() {
            self.finishing_resize = Some(candidate);
        } else {
            self.complete_resize(&candidate);
        }
    }

    fn update_resize(&mut self, desktops: &DesktopManager) {
        let Some(mut candidate) = self.resize.take() else {
            return;
        };
        if self.magic_intercept(&candidate, desktops) {
            candidate.pacer.complete(candidate.now_ns(), 0);
            self.resize = Some(candidate);
            return;
        }
        let started = Instant::now();
        let budget = candidate.pacer.period_ns();
        let profile = ProfileStep::default();
        let mut membership = FrameMembership::new(candidate.snapshot.desktop);
        let requests_before = candidate.metrics.requests;
        let pending_before = candidate.pending_count();
        let promotion_before = candidate.promotion;
        let keep = self.resize_frame(&mut candidate, desktops, &profile, &mut membership);
        let elapsed = started.elapsed();
        let (hits, queries) = membership.counters();
        profile.membership_hits.set(hits);
        profile.membership_queries.set(queries);
        profile.promotion_latched.set(candidate.promotion.is_some());
        profile
            .promotion_changed
            .set(candidate.promotion != promotion_before);
        let accepted = candidate.metrics.requests.saturating_sub(requests_before);
        let pending = pending_before.max(candidate.pending_count());
        candidate
            .profile
            .record(profile, elapsed, accepted, pending);
        candidate.metrics.record(elapsed, budget);
        candidate.metrics.missed_intervals += candidate.pacer.complete(
            candidate.now_ns(),
            elapsed.as_nanos().min(u128::from(u64::MAX)) as u64,
        );
        if keep {
            self.resize = Some(candidate);
        } else {
            let reason = candidate.cancel_reason;
            self.retire_resize(candidate, reason);
        }
    }

    fn resize_frame(
        &self,
        candidate: &mut ResizeSession,
        desktops: &DesktopManager,
        profile: &ProfileStep,
        membership: &mut FrameMembership,
    ) -> bool {
        let context_scope = profile.scope(Stage::Context);
        let desktop = candidate.snapshot.desktop;
        if !candidate.id.live() {
            candidate.cancel_reason = "active-destroyed-or-pid-changed";
            return false;
        }
        if self.is_floating(candidate.id) {
            candidate.cancel_reason = "active-became-floating";
            return false;
        }
        let Some(group) = self.groups.get(&(desktop, candidate.monitor)) else {
            candidate.cancel_reason = "source-group-missing";
            return false;
        };
        if group.order != candidate.order {
            candidate.cancel_reason = "group-membership-or-order-changed";
            return false;
        }
        drop(context_scope);
        let input_scope = profile.scope(Stage::Input);
        let Some(after) = visible_bounds(candidate.id) else {
            candidate.cancel_reason = "active-bounds-unavailable";
            return false;
        };
        drop(input_scope);
        candidate.observe_input(after);
        let mut frame = access::FrameAccess::new();
        // Наблюдение собственных команд предшествует проверке смены монитора.
        let Some(pending_status) =
            self.observe_resize(candidate, desktops, &mut frame, profile, membership)
        else {
            return false;
        };
        if candidate.context_available {
            candidate.observe_active_resize(after);
        }
        if !candidate.context_available || candidate.boundary_failed {
            candidate.metrics.integrity_queries += frame.queries();
            candidate.metrics.waiting_frames += u64::from(candidate.has_pending());
            return true;
        }
        let now = candidate.now_ms();
        let full = candidate.validation.needs_full(now);
        if candidate.unchanged_at(after) && !full {
            candidate.metrics.unchanged += 1;
            return true;
        }
        let keep = (|| {
            if full {
                let _scope = profile.scope(Stage::FullScan);
                candidate.metrics.full_scans += 1;
                let Some(current) = snapshot_with_access(desktops, &mut frame) else {
                    candidate.wait_context("snapshot-unavailable");
                    return true;
                };
                if !candidate.matches_resize(&current, group, after) {
                    candidate.cancel_reason = "snapshot-context-changed";
                    return false;
                }
                candidate.context_ready();
                candidate.validation.validated(now);
            } else {
                let _scope = profile.scope(Stage::LocalCheck);
                for &id in &candidate.order {
                    if !id.live()
                        || !observable(id.handle())
                        || !tile_style(id.handle())
                        || unsafe { IsZoomed(id.handle()) } != 0
                        || (unsafe { MonitorFromWindow(id.handle(), 2) } as isize
                            != candidate.monitor
                            && !candidate.monitor_may_differ(id, after))
                        || !frame.can_manage(id)
                    {
                        candidate.cancel_reason = "participant-context-changed";
                        return false;
                    }
                    match membership.check(id, || {
                        (
                            desktops.contains(id.handle()),
                            desktops.desktop(id.handle()),
                        )
                    }) {
                        Membership::Here => {}
                        Membership::Unknown => {
                            candidate.wait_context("participant-desktop-unavailable");
                            return true;
                        }
                        _ => {
                            candidate.cancel_reason = "participant-desktop-changed";
                            return false;
                        }
                    }
                }
            }
            if pending_status == PendingStatus::Stalled && !candidate.boundary_stop {
                candidate.stalled();
            }
            if let Some(target) = candidate.active_resize_target(after) {
                let pre_send_scope = profile.scope(Stage::PreSend);
                if desktops.current() != Some(desktop)
                    || desktops.contains(candidate.id.handle()) != Some(true)
                    || desktops.desktop(candidate.id.handle()) != Some(desktop)
                    || monitor_area(candidate.monitor) != Some(candidate.area)
                {
                    candidate.cancel_reason = "context-changed-before-active-limit";
                    return false;
                }
                drop(pre_send_scope);
                let _scope = profile.scope(Stage::Position);
                match position_active_resize_with_access(
                    candidate.id,
                    target,
                    candidate.area,
                    &mut frame,
                ) {
                    Some(true) => candidate.submitted_active_resize(target),
                    Some(false) => {}
                    None => candidate.active_resize_rejected(),
                }
                return true;
            }
            let staged = candidate.take_intermediate();
            let recovery_layout = if let Some((layout, _)) = &staged {
                Some(layout.clone())
            } else if candidate.boundary_stop {
                let Some(layout) = candidate.prepare_recovery(after) else {
                    candidate.metrics.waiting_frames += 1;
                    return true;
                };
                Some(layout)
            } else {
                match pending_status {
                    PendingStatus::Missing => {
                        candidate.cancel_reason = "pending-target-missing";
                        return false;
                    }
                    PendingStatus::Waiting => {
                        candidate.metrics.waiting_frames += 1;
                        return true;
                    }
                    PendingStatus::Stalled => {
                        candidate.stalled();
                        let Some(layout) = candidate.prepare_recovery(after) else {
                            candidate.metrics.waiting_frames += 1;
                            return true;
                        };
                        Some(layout)
                    }
                    PendingStatus::Ready => {
                        if !candidate.resume_if_safe(after) {
                            candidate.metrics.waiting_frames += 1;
                            return true;
                        }
                        None
                    }
                }
            };
            let recovering = recovery_layout.is_some();
            profile.recovery.set(recovering);
            if !recovering && candidate.last_bounds == Some(after) {
                candidate.metrics.unchanged += 1;
                return true;
            }
            let geometry_scope = profile.scope(Stage::Geometry);
            let layout = recovery_layout.unwrap_or_else(|| candidate.layout_at(after));
            let cells = layout.cells(candidate.area, GAP);
            candidate.metrics.layouts += 1;
            if cells.len() != candidate.order.len() {
                candidate.cancel_reason = "cell-count-mismatch";
                return false;
            }
            let updates = candidate.neighbor_updates(&cells);
            profile.planned.set(updates.len());
            drop(geometry_scope);
            let mut intermediate = false;
            for (id, cell) in updates {
                let pre_send_scope = profile.scope(Stage::PreSend);
                if desktops.current() != Some(desktop)
                    || desktops.contains(id.handle()) != Some(true)
                    || desktops.desktop(id.handle()) != Some(desktop)
                {
                    candidate.cancel_reason = "context-changed-before-neighbor-command";
                    return false;
                }
                drop(pre_send_scope);
                let sent_ns = candidate.now_ns();
                let positioned = {
                    let _scope = profile.scope(Stage::Position);
                    position_resize_with_access(id, cell, candidate.area, &mut frame)
                };
                match positioned {
                    Some((sent, step)) => {
                        intermediate |= step != cell;
                        candidate.metrics.requests += u64::from(sent);
                        if sent {
                            candidate.pending.push(id, step, sent_ns);
                        }
                    }
                    None => {
                        candidate.cancel_reason = "neighbor-command-rejected";
                        return false;
                    }
                }
            }
            let _scope = profile.scope(Stage::Geometry);
            let input = staged.map_or_else(|| (!recovering).then_some(after), |(_, input)| input);
            if intermediate {
                candidate.submitted_intermediate(layout, input);
            } else {
                candidate.submitted(layout, input);
            }
            true
        })();
        candidate.metrics.integrity_queries += frame.queries();
        keep
    }

    fn refresh(&mut self, desktops: &DesktopManager) {
        if self.finishing_resize.is_some() {
            self.finish_resize(desktops);
            if self.finishing_resize.is_some() {
                return;
            }
        }
        if let Some(hwnd) = self.dragging {
            // SAFETY: check whether the window being dragged still exists.
            if unsafe { IsWindow(hwnd as Hwnd) } == 0 {
                self.dragging = None;
                self.cancel_resize("window-destroyed");
            }
        }
        if self.paused || self.dragging.is_some() {
            return;
        }
        // At idle, check only the desktop GUID and work areas without enumeration.
        if !self.dirty && !self.layers_dirty {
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
            self.layers.refresh(desktops, &current, &self.floating);
            self.layers_dirty = false;
            return;
        }
        self.floating.retain(|id| id.live());
        for &(id, error) in &current.inaccessible {
            if !self
                .applied
                .as_ref()
                .is_some_and(|old| old.inaccessible.contains(&(id, error)))
            {
                eprintln!("Organazio: окно PID {} исключено: {error:?}", id.pid);
            }
        }
        // Preserve other desktops' order without accumulating dead handles.
        self.boundary_blocks.retain(|_, ids| {
            ids.retain(|id| id.live());
            !ids.is_empty()
        });
        self.groups.retain(|_, group| group.retain(|id| id.live()));
        let mut groups: BTreeMap<isize, (Rect, Vec<WindowId>)> = BTreeMap::new();
        for window in &current.windows {
            if !self.is_floating(window.id) && !self.magic.excludes(window.id) {
                groups
                    .entry(window.monitor)
                    .or_insert_with(|| (window.area, Vec::new()))
                    .1
                    .push(window.id);
            }
        }
        // Remove stale groups only on the current desktop.
        self.groups.retain(|&(desktop, monitor), _| {
            desktop != current.desktop
                || groups.contains_key(&monitor)
                || self.boundary_blocks.contains_key(&(desktop, monitor))
        });
        let mut success = true;
        for (&monitor, (area, observed)) in &groups {
            if self.boundary_blocked(current.desktop, monitor, observed) {
                continue;
            }
            let group = self.groups.entry((current.desktop, monitor)).or_default();
            group.reconcile(observed);
            let cells = group.layout.cells(*area, GAP);
            if cells.len() != group.order.len() {
                success = false;
                continue;
            }
            for (&id, cell) in group.order.iter().zip(cells) {
                let cell = self.magic.target(id, cell);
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
        self.layers.refresh(desktops, &current, &self.floating);
        self.layers_dirty = false;
        self.applied = Some(current);
    }

    fn command(&mut self, action: Action, desktops: &DesktopManager) {
        if matches!(action, Action::TogglePause) {
            self.paused = !self.paused;
            self.cancel_resize("pause-toggle");
            if self.paused {
                self.layers.restore();
            } else {
                self.layers.reset();
            }
            self.layers_dirty = true;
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
        if self.paused || self.dragging.is_some() || self.finishing_resize.is_some() {
            return;
        }
        // Commands must not use a previous desktop's cached state.
        let Some(current) = snapshot(desktops) else {
            return;
        };
        // Tile остаётся доступен при блокировке, даже когда applied уже не совпадает.
        if matches!(action, Action::Tile) {
            let foreground = unsafe { GetForegroundWindow() };
            if self.magic.release_window(foreground as isize) {
                self.dirty = true;
                self.pending = None;
                return;
            }
            if let Some(window) = current
                .windows
                .iter()
                .find(|window| window.id.handle() == foreground && access::can_manage(window.id))
            {
                if self.retry_boundary(current.desktop, window.monitor, window.id) {
                    self.dirty = true;
                    self.pending = None;
                    eprintln!("Organazio: resize-boundary-retry requested by Tile");
                    return;
                }
            }
        }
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
        if self.boundary_blocked(current.desktop, window.monitor, &[window.id])
            && !matches!(action, Action::Focus(_))
        {
            return;
        }
        if matches!(action, Action::ToggleFloating | Action::Tile) {
            if self.floating.remove(&window.id) {
                // Слой назначит общая политика; возвращается только участие в геометрии.
            } else if matches!(action, Action::ToggleFloating) {
                let Some(before) = visible_bounds(window.id) else {
                    return;
                };
                let Some(target) = floating_rect(window.area, before) else {
                    return;
                };
                if position(window.id, target) {
                    self.floating.insert(window.id);
                } else {
                    eprintln!("Organazio: could not move the window to the floating layer");
                }
            }
            self.dirty = true;
            self.layers_dirty = true;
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

#[cfg(test)]
fn set_topmost(id: WindowId, topmost: bool) -> bool {
    // SAFETY: validate HWND/PID before changing only the window's Z-order.
    access::can_manage(id)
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
    position_with_access(id, cell, &mut access::FrameAccess::new()).is_some()
}

/// Возврат фактического окна без попытки повторно навязать отвергнутый размер.
fn contain_window_with_access(
    id: WindowId,
    area: Rect,
    frame: &mut access::FrameAccess,
) -> Option<Rect> {
    if !frame.can_manage(id) {
        return None;
    }
    // SAFETY: HWND+PID и доступ проверены; изменяется только позиция.
    unsafe {
        if IsIconic(id.handle()) != 0 || IsZoomed(id.handle()) != 0 {
            return None;
        }
        let visible = visible_bounds(id)?;
        let safe = match contain_translation(area, visible) {
            Containment::Inside => return Some(visible),
            Containment::CannotFit => return None,
            Containment::Move(safe) => safe,
        };
        let mut outer = Rect::default();
        if GetWindowRect(id.handle(), &mut outer) == 0 {
            return None;
        }
        let x =
            i32::try_from(i64::from(safe.left) + i64::from(outer.left) - i64::from(visible.left))
                .ok()?;
        let y = i32::try_from(i64::from(safe.top) + i64::from(outer.top) - i64::from(visible.top))
            .ok()?;
        (SetWindowPos(
            id.handle(),
            null_mut(),
            x,
            y,
            0,
            0,
            0x0001 | 0x0010 | 0x0200 | 0x4000 | 0x0004,
        ) != 0)
            .then_some(safe)
    }
}

/// Some(false) — размеры уже совпали, Some(true) — команда принята, None — отказ.
fn position_with_access(id: WindowId, cell: Rect, frame: &mut access::FrameAccess) -> Option<bool> {
    position_command(id, cell, None, frame).map(|(sent, _)| sent)
}

fn position_resize_with_access(
    id: WindowId,
    cell: Rect,
    area: Rect,
    frame: &mut access::FrameAccess,
) -> Option<(bool, Rect)> {
    position_command(id, cell, Some(area), frame)
}

/// У активного системно растягиваемого окна нельзя менять неподвижную кромку
/// промежуточным сжатием: посылаем целевой прямоугольник целиком.
fn position_active_resize_with_access(
    id: WindowId,
    cell: Rect,
    area: Rect,
    frame: &mut access::FrameAccess,
) -> Option<bool> {
    if contain_translation(area, cell) != Containment::Inside {
        return None;
    }
    position_with_access(id, cell, frame)
}

fn position_command(
    id: WindowId,
    cell: Rect,
    area: Option<Rect>,
    frame: &mut access::FrameAccess,
) -> Option<(bool, Rect)> {
    if !frame.can_manage(id) {
        return None;
    }
    // SAFETY: validated HWND; output RECTs are valid stack variables.
    unsafe {
        if IsIconic(id.handle()) != 0 || IsZoomed(id.handle()) != 0 {
            return None;
        }
        let mut outer = Rect::default();
        let visible = visible_bounds(id)?;
        if GetWindowRect(id.handle(), &mut outer) == 0 {
            return None;
        }
        let cell = match area {
            Some(area) => crate::model::resize_bounds::guarded_resize_step(area, visible, cell)?,
            None => cell,
        };
        if visible == cell {
            return Some((false, cell));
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
            0x0010 | 0x0200 | 0x4000 | 0x0004, // NOACTIVATE | NOOWNERZORDER | ASYNC | NOZORDER
        )
        .ne(&0)
        .then_some((true, cell))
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
    shadow: RefCell<shadow::NativeShadow>,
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
            self.shadow.borrow_mut().invalidate();
            if theme == Theme::System {
                self.shadow.borrow_mut().disable();
            }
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
        paint_wordmark(
            item.dc,
            item.rect,
            GetDpiForWindow(item.hwnd).max(96),
            theme.colors.get().text,
        );
        RestoreDC(item.dc, saved);
    }
}

unsafe fn paint_wordmark(dc: Handle, rect: Rect, dpi: u32, color: u32) {
    // SAFETY: заимствованный DC, тот же bitmap-wordmark для всех собственных панелей.
    unsafe {
        let metrics = paint_bitmap_word(dc, rect, dpi, color, &WORDMARK, 4);
        paint_pi_sign(
            dc,
            crate::model::brand::pi_overlay(metrics, crate::model::brand::WORDMARK_COLUMNS),
        );
    }
}

unsafe fn paint_bitmap_word(
    dc: Handle,
    rect: Rect,
    dpi: u32,
    color: u32,
    glyphs: &[[u8; 7]],
    glyph_width: i32,
) -> crate::model::brand::BitmapMetrics {
    // SAFETY: bitmap-массивы содержат 4/5-колоночные glyph, DC заимствован.
    unsafe {
        let advance = glyph_width + 1;
        let columns = (glyphs.len() as i32 * advance - 1).max(1);
        let metrics = crate::model::brand::bitmap_metrics(rect, dpi, columns);
        let crate::model::brand::BitmapMetrics { left, top, cx, cy } = metrics;
        SetDCBrushColor(dc, color);
        for (index, glyph) in glyphs.iter().enumerate() {
            for (row, bits) in glyph.iter().enumerate() {
                for column in 0..glyph_width {
                    if bits & (1 << (glyph_width - 1 - column)) == 0 {
                        continue;
                    }
                    let x = left + (index as i32 * advance + column) * cx;
                    let y = top + row as i32 * cy;
                    let rect = Rect {
                        left: x,
                        top: y,
                        right: x + cx,
                        bottom: y + cy,
                    };
                    FillRect(dc, &rect, GetStockObject(18));
                }
            }
        }
        metrics
    }
}

unsafe fn draw_keys_title(item: &DrawItem, theme: &PanelTheme) {
    // SAFETY: owner-draw DC и подпись принадлежат собственному STATIC.
    unsafe {
        let saved = SaveDC(item.dc);
        if saved == 0 {
            return;
        }
        FillRect(item.dc, &item.rect, theme.surface());
        let mut label = [0u16; 32];
        GetWindowTextW(item.hwnd, label.as_mut_ptr(), label.len() as i32);
        let glyphs: &[[u8; 7]] = if label[0] == 'K' as u16 {
            &crate::theme::KEYS_EN
        } else {
            &crate::theme::KEYS_RU
        };
        paint_bitmap_word(
            item.dc,
            item.rect,
            GetDpiForWindow(item.hwnd).max(96),
            theme.colors.get().text,
            glyphs,
            5,
        );
        RestoreDC(item.dc, saved);
    }
}

unsafe fn paint_pi_sign(dc: Handle, rect: Rect) {
    #[link(name = "gdi32")]
    extern "system" {
        fn CreatePen(style: i32, width: i32, color: u32) -> Handle;
        fn PolyBezier(dc: Handle, points: *const Point, count: u32) -> i32;
        fn BeginPath(dc: Handle) -> i32;
        fn EndPath(dc: Handle) -> i32;
        fn CloseFigure(dc: Handle) -> i32;
        fn StrokeAndFillPath(dc: Handle) -> i32;
    }
    // SAFETY: собственные перья освобождаются после восстановления прежнего объекта DC.
    unsafe {
        let size = rect.width().min(rect.height());
        let Some(rect) = centered_rect(rect, (size, size)) else {
            return;
        };
        for (color, paths) in [
            (
                crate::theme::rgb(0, 76, 255),
                &[&[
                    (7, 94),
                    (9, 64),
                    (9, 28),
                    (16, 12),
                    (30, 3),
                    (66, 4),
                    (89, 15),
                    (99, 32),
                    (94, 66),
                    (93, 88),
                    (69, 98),
                    (29, 92),
                    (7, 94),
                ][..]][..],
            ),
            (
                crate::theme::rgb(255, 255, 255),
                &[
                    &[
                        (7, 30),
                        (10, 22),
                        (25, 16),
                        (32, 12),
                        (37, 10),
                        (40, 8),
                        (43, 6),
                    ][..],
                    &[(14, 27), (14, 44), (10, 64), (12, 79)][..],
                    &[
                        (27, 22),
                        (26, 45),
                        (27, 60),
                        (33, 65),
                        (37, 67),
                        (42, 67),
                        (45, 61),
                    ][..],
                    &[
                        (49, 71),
                        (54, 64),
                        (66, 43),
                        (64, 41),
                        (60, 39),
                        (53, 59),
                        (53, 66),
                        (52, 82),
                        (66, 64),
                        (72, 57),
                        (77, 48),
                        (77, 25),
                        (77, 12),
                        (79, 24),
                        (81, 50),
                        (77, 75),
                        (75, 73),
                        (72, 74),
                        (72, 70),
                        (70, 58),
                        (75, 46),
                        (79, 42),
                        (83, 38),
                        (85, 34),
                        (86, 31),
                    ][..],
                ][..],
            ),
        ] {
            let pen = CreatePen(
                0,
                ((rect.width().min(rect.height()) + 10) / 22).max(1),
                color,
            );
            if pen.is_null() {
                continue;
            }
            let old = SelectObject(dc, pen);
            for path in paths {
                let points: Vec<Point> = path
                    .iter()
                    .map(|&(x, y)| Point {
                        x: rect.left + x * rect.width() / 100,
                        y: rect.top + y * rect.height() / 100,
                    })
                    .collect();
                if color == crate::theme::rgb(0, 76, 255) {
                    let old_brush = SelectObject(dc, GetStockObject(18));
                    SetDCBrushColor(dc, color);
                    if BeginPath(dc) != 0 {
                        PolyBezier(dc, points.as_ptr(), points.len() as u32);
                        CloseFigure(dc);
                        if EndPath(dc) != 0 {
                            StrokeAndFillPath(dc);
                        }
                    }
                    SelectObject(dc, old_brush);
                } else {
                    PolyBezier(dc, points.as_ptr(), points.len() as u32);
                }
            }
            SelectObject(dc, old);
            DeleteObject(pen);
        }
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
        if !theme.is_null() && matches!(message, 0x0047 | 0x0018 | 0x0002) {
            if let Ok(shadow) = (*theme).shadow.try_borrow_mut() {
                if message == 0x0002 || (message == 0x0018 && wparam == 0) {
                    shadow.hide();
                } else {
                    shadow.follow(hwnd);
                }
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
                            2 => draw_keys_title(item, theme),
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
            4, // Grayscale antialiasing avoids ClearType fringes on transparent outlines.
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
        if !theme.is_null() && matches!(message, 0x0047 | 0x0018 | 0x0002) {
            if let Ok(shadow) = (*theme).shadow.try_borrow_mut() {
                if message == 0x0002 || (message == 0x0018 && wparam == 0) {
                    shadow.hide();
                } else {
                    shadow.follow(hwnd);
                }
            }
        }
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
            PostMessageW(hwnd, WM_APPEARANCE, 0, 0);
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
                window
                    .theme
                    .shadow
                    .borrow_mut()
                    .prepare(window.hwnd, !window.theme.system_colors.get());
                ShowWindow(window.hwnd, 8);
                window.theme.shadow.borrow().follow(window.hwnd);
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
        let mut shadow = self.theme.shadow.borrow_mut();
        if shadow.prepare(self.hwnd, !self.theme.system_colors.get()) {
            shadow.follow(self.hwnd);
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
        *self.theme.shadow.borrow_mut() = shadow::NativeShadow::default();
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
    fn prepare_shadow(&self) {
        if let Some(theme) = &self.theme {
            let mut shadow = theme.shadow.borrow_mut();
            if shadow.prepare(self.hwnd, !theme.system_colors.get()) {
                shadow.follow(self.hwnd);
            }
        }
    }

    fn refresh_shadow(&self) {
        if let Some(theme) = &self.theme {
            theme
                .shadow
                .borrow_mut()
                .refresh(self.hwnd, !theme.system_colors.get());
        }
    }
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
                let extra = 0x000d; // Все три STATIC рисуются общим пиксельным оформлением.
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
        self.prepare_shadow();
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
        if let Some(theme) = &self.theme {
            theme.shadow.borrow_mut().invalidate();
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
                theme.shadow.borrow_mut().invalidate();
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
            let dpi = GetDpiForWindow(self.hwnd).max(96) as i32;
            let logo_width = 360 * dpi / 96;
            let logo_height = 72 * dpi / 96;
            let logo_x = if page == Page::Home {
                (client.width() - logo_width) / 2
            } else {
                client.width() - logo_width - 24 * dpi / 96
            };
            if MoveWindow(
                self.children[0],
                logo_x,
                if page == Page::Home {
                    32 * dpi / 96
                } else {
                    16 * dpi / 96
                },
                logo_width,
                logo_height,
                1,
            ) == 0
            {
                return Err(last_error("Размер общего логотипа"));
            }
            if page == Page::Home {
                place(self.buttons[MENU_ACTIONS.len() + 1], 220, 370, 200, 40)?;
            } else {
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
        self.refresh_shadow();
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
            panel.prepare_shadow();
        }
    }
    Ok(false)
}

fn panel_keyboard_message(message: u32) -> bool {
    (0x0100..=0x0109).contains(&message)
}

fn resize_context_event(event: u32) -> bool {
    matches!(event, 0x8000..=0x8003 | 0x800a | 0x0016 | 0x0017)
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
        0x8000..=0x8003 | 0x800a | 0x800b => object == 0 && child == 0,
        _ => false,
    };
    if relevant && !hwnd.is_null() {
        // Координаты всё равно читаются актуальными на очередном кадре.
        // События create/destroy/состава и конца жеста никогда не объединяются.
        if event == 0x800b && LOCATION_WAKE_PENDING.swap(true, Ordering::Relaxed) {
            return;
        }
        // SAFETY: the queue exists before hook registration; the callback only posts events.
        let posted = unsafe {
            PostThreadMessageW(
                THREAD.load(Ordering::Relaxed),
                WM_WAKE,
                event as usize,
                hwnd as isize,
            )
        };
        if posted == 0 && event == 0x800b {
            LOCATION_WAKE_PENDING.store(false, Ordering::Relaxed);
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
        LOCATION_WAKE_PENDING.store(false, Ordering::Relaxed);
    }
}

fn last_error(context: &str) -> String {
    format!("{context}: {}", std::io::Error::last_os_error())
}

pub fn run() -> Result<(), String> {
    let diagnostic_value = std::env::var("ORGANAZIO_RESIZE_COMMAND_HZ");
    let diagnostic_hz = match diagnostic_value {
        Ok(ref value) => crate::model::pacing::parse_diagnostic_hz(Some(value)),
        Err(std::env::VarError::NotPresent) => crate::model::pacing::parse_diagnostic_hz(None),
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err("ORGANAZIO_RESIZE_COMMAND_HZ: значение должно быть Unicode".into());
        }
    }?;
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
    state.diagnostic_hz = diagnostic_hz;
    let mut frame_timer = pacing::FrameTimer::new()?;
    eprintln!(
        "Organazio: resize pacing=monitor, diagnostic_cap_hz={}, high_resolution={}, idle=250ms",
        diagnostic_hz.map_or_else(|| "none".to_string(), |hz| hz.to_string()),
        frame_timer.high_resolution
    );
    loop {
        // Завершение ожидаемых команд обслуживается и сообщениями, без горячего таймера.
        if state.finishing_resize.is_some() {
            state.finish_resize(&desktops);
        }
        // Частый путь не обслуживает тени/панель/слои. Просроченные кадры не догоняются.
        if state
            .resize
            .as_ref()
            .is_some_and(|session| session.remaining_ns() == 0)
        {
            state.update_resize(&desktops);
        }
        let remaining = state.resize.as_ref().map(ResizeSession::remaining_ns);
        match frame_timer.wait_message(&mut msg, remaining)? {
            pacing::Wake::Quit => break,
            pacing::Wake::Frame => continue,
            pacing::Wake::Message => {}
        }
        if let Err(error) = panel.service_layout(state.paused) {
            eprintln!("Organazio: {error}");
        }
        if panel.handle_pointer(&msg) {
            continue;
        }
        if state.magic_message(&msg, &desktops) {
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
                if msg.wparam == 0x800b {
                    LOCATION_WAKE_PENDING.store(false, Ordering::Relaxed);
                }
                if resize_context_event(msg.wparam as u32) {
                    if let Some(session) = &mut state.resize {
                        session.validation.invalidate();
                    }
                }
                match msg.wparam as u32 {
                    0x000a => state.begin_interaction(msg.lparam, &desktops),
                    0x000b => state.finish_interaction(msg.lparam, &desktops),
                    0x8001 => {
                        state.layers.forget(msg.lparam);
                        state.floating.retain(|id| id.hwnd != msg.lparam);
                        state
                            .groups
                            .retain(|_, group| group.retain(|id| id.hwnd != msg.lparam));
                        if state
                            .resize
                            .as_ref()
                            .is_some_and(|candidate| candidate.id.hwnd == msg.lparam)
                        {
                            state.cancel_resize("window-destroyed");
                        }
                        if state.dragging == Some(msg.lparam) {
                            state.dragging = None;
                        }
                    }
                    0x0016 => state.cancel_resize("minimized"),
                    0x800b
                        if state.resize.as_ref().is_some_and(|candidate| {
                            // SAFETY: read-only eligibility checks do not change the target.
                            unsafe {
                                IsZoomed(candidate.id.handle()) != 0
                                    || IsIconic(candidate.id.handle()) != 0
                                    || (MonitorFromWindow(candidate.id.handle(), 2) as isize
                                        != candidate.monitor
                                        && !visible_bounds(candidate.id).is_some_and(|after| {
                                            candidate.active_is_resizing(after)
                                        }))
                            }
                        }) =>
                    {
                        state.cancel_resize("window-context");
                    }
                    _ => {}
                }
                // Фокус меняет только слои, но не геометрию сетки.
                state.layers_dirty = true;
                if msg.wparam != 3 {
                    state.dirty = true;
                }
            }
            WM_TIMER if msg.hwnd.is_null() && msg.wparam == resources.timer => {
                state.magic_service(&desktops);
                state.refresh(&desktops);
                panel.refresh_shadow();
                if !startup.hwnd.is_null() {
                    startup
                        .theme
                        .shadow
                        .borrow_mut()
                        .refresh(startup.hwnd, !startup.theme.system_colors.get());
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

#[path = "windows/access.rs"]
mod access;
#[path = "windows/desktop.rs"]
mod desktop;
#[path = "windows/distribution.rs"]
mod distribution;
#[path = "windows/layers.rs"]
mod layers;
#[path = "windows/magic_apps.rs"]
mod magic_apps;
#[path = "windows/magic_place.rs"]
mod magic_place;
#[path = "windows/resize.rs"]
mod resize;
mod resize_active;
mod resize_context;
mod resize_profile;
#[path = "windows/resize_trace.rs"]
mod resize_trace;
use resize::{PendingStatus, ResizeSession};
use resize_context::{FrameMembership, Membership};
use resize_profile::{ProfileStep, Stage};

mod pacing;
#[path = "windows/shadow.rs"]
mod shadow;
use distribution::DistributionBroker;
pub use distribution::{distribution_message, http_get, installed_options, prepare_install};

#[cfg(feature = "setup")]
#[path = "windows/image.rs"]
mod image;
#[cfg(feature = "setup")]
#[path = "windows/installer.rs"]
mod installer;
#[cfg(feature = "setup")]
pub use installer::setup_ui;

#[cfg(test)]
#[path = "windows/tests.rs"]
mod tests;
