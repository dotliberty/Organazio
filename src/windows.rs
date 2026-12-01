//! All FFI and unsafe boundaries live here; COM stays on the message-loop thread.
use crate::model::{grid, neighbor, reconcile, Direction, Rect};
use std::collections::{BTreeMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};

type Handle = *mut c_void;
type Hwnd = Handle;
type Hresult = i32;

const WM_TIMER: u32 = 0x0113;
const WM_HOTKEY: u32 = 0x0312;
const WM_WAKE: u32 = 0x8001;
const GAP: i32 = 6;
static THREAD: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy)]
enum Action {
    Focus(Direction),
    Swap(Direction),
    ToggleFloating,
    Tile,
    ToggleMaximize,
    Minimize,
    TogglePause,
    Close,
    Exit,
}

const ALT: u32 = 1;
const SHIFT: u32 = 4;
const BINDINGS: &[(u32, u32, Action)] = &[
    (ALT, b'H' as u32, Action::Focus(Direction::Left)),
    (ALT, b'J' as u32, Action::Focus(Direction::Down)),
    (ALT, b'K' as u32, Action::Focus(Direction::Up)),
    (ALT, b'L' as u32, Action::Focus(Direction::Right)),
    (ALT | SHIFT, b'H' as u32, Action::Swap(Direction::Left)),
    (ALT | SHIFT, b'J' as u32, Action::Swap(Direction::Down)),
    (ALT | SHIFT, b'K' as u32, Action::Swap(Direction::Up)),
    (ALT | SHIFT, b'L' as u32, Action::Swap(Direction::Right)),
    (ALT, 0x25, Action::Focus(Direction::Left)),
    (ALT, 0x28, Action::Focus(Direction::Down)),
    (ALT, 0x26, Action::Focus(Direction::Up)),
    (ALT, 0x27, Action::Focus(Direction::Right)),
    (ALT | SHIFT, 0x25, Action::Swap(Direction::Left)),
    (ALT | SHIFT, 0x28, Action::Swap(Direction::Down)),
    (ALT | SHIFT, 0x26, Action::Swap(Direction::Up)),
    (ALT | SHIFT, 0x27, Action::Swap(Direction::Right)),
    (ALT | SHIFT, 0x20, Action::ToggleFloating),
    (ALT, b'T' as u32, Action::Tile),
    (ALT, b'F' as u32, Action::ToggleMaximize),
    (ALT, b'M' as u32, Action::Minimize),
    (ALT | SHIFT, b'P' as u32, Action::TogglePause),
    (ALT | SHIFT, b'Q' as u32, Action::Close),
    (ALT | SHIFT, b'E' as u32, Action::Exit),
];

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
    #[cfg(target_pointer_width = "32")]
    fn GetWindowLongW(hwnd: Hwnd, index: i32) -> i32;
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
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcessId() -> u32;
    fn CreateMutexW(attributes: *const c_void, owner: i32, name: *const u16) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetLastError() -> u32;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmGetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *mut c_void, size: u32) -> Hresult;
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
    eprintln!("Organazio: running. Alt+Shift+P to pause, Alt+Shift+E to exit.");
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
        match msg.message {
            WM_HOTKEY => {
                if let Some(&(_, _, action)) = BINDINGS.get(msg.wparam) {
                    if matches!(action, Action::Exit) {
                        break;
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
            WM_TIMER if msg.wparam == resources.timer => state.refresh(&desktops),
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
    fn hotkeys_have_unique_combinations_and_emergency_controls() {
        let mut combinations = HashSet::new();
        for &(modifiers, key, _) in BINDINGS {
            assert!(combinations.insert((modifiers, key)));
        }
        assert!(BINDINGS
            .iter()
            .any(|&(m, k, a)| m == (ALT | SHIFT) && k == b'E' as u32 && matches!(a, Action::Exit)));
        assert!(BINDINGS.iter().any(|&(m, k, a)| m == (ALT | SHIFT)
            && k == b'P' as u32
            && matches!(a, Action::TogglePause)));
    }

    #[test]
    fn ffi_structures_match_windows_abi() {
        assert_eq!(size_of::<Guid>(), 16);
        assert_eq!(size_of::<Rect>(), 16);
        assert_eq!(size_of::<MonitorInfo>(), 40);
        assert_eq!(size_of::<DesktopVtable>(), 6 * size_of::<usize>());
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
