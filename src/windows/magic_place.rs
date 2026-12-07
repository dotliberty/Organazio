//! Резервы MagicPlace и их собственные Win32-панели.
use super::magic_apps::{self, App};
use super::*;
use crate::model::magic_place as geometry;
use std::sync::mpsc::Receiver;

const WM_MAGIC: u32 = 0x8005;
const CLASS: &str = "Organazio.MagicPlace.1";
const RESTORE: usize = 1;
const PREVIOUS: usize = 2;
const NEXT: usize = 3;
const ADD: usize = 4;
const APP: usize = 100;
const PERSONAL: usize = 10000;

struct Gesture {
    owner: WindowId,
    desktop: Guid,
    monitor: isize,
    area: Rect,
    slot: Rect,
    before: Rect,
    order: Vec<WindowId>,
    peers: Vec<Rect>,
    existing: Option<Direction>,
    latched: bool,
}

struct PendingLaunch {
    launch: magic_apps::Launch,
    before: Vec<WindowId>,
    started: Instant,
}

struct Placement {
    at: Instant,
    target: Rect,
    final_step: bool,
}

struct Reservation {
    owner: WindowId,
    desktop: Guid,
    monitor: isize,
    area: Rect,
    slot: Rect,
    owner_rect: Rect,
    place: Rect,
    side: Direction,
    order: Vec<WindowId>,
    guest: Option<WindowId>,
    pending: Option<PendingLaunch>,
    submitted: Option<Placement>,
    panel: MagicPanel,
}

#[derive(Default)]
pub(super) struct MagicPlaces {
    places: BTreeMap<WindowId, Reservation>,
    gesture: Option<Gesture>,
    catalog: Option<Receiver<Vec<App>>>,
    apps: Vec<App>,
    personal: Vec<App>,
    loaded: bool,
    catalog_ready: bool,
}

impl MagicPlaces {
    pub(super) fn excludes(&self, id: WindowId) -> bool {
        self.places.values().any(|r| {
            r.guest == Some(id)
                || r.pending
                    .as_ref()
                    .is_some_and(|p| p.launch.pid == id.pid && !p.before.contains(&id))
        })
    }

    pub(super) fn cancel_gesture(&mut self) {
        self.gesture = None;
    }

    pub(super) fn release_window(&mut self, hwnd: isize) -> bool {
        let old = self.places.len();
        self.places
            .retain(|_, r| r.owner.hwnd != hwnd && !r.guest.is_some_and(|id| id.hwnd == hwnd));
        self.places.len() != old
    }

    pub(super) fn target(&self, id: WindowId, cell: Rect) -> Rect {
        self.places
            .get(&id)
            .filter(|r| r.slot == cell)
            .map_or(cell, |r| r.owner_rect)
    }

    fn release_group(&mut self, desktop: Guid, monitor: isize) {
        self.places
            .retain(|_, r| r.desktop != desktop || r.monitor != monitor);
    }

    fn ensure_catalog(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        match magic_apps::load_personal() {
            Ok(apps) => self.personal = apps,
            Err(error) => eprintln!("Organazio: MagicPlace: {error}"),
        }
        self.catalog = Some(magic_apps::scan());
    }
}

impl State {
    /// Вызывается до создания обычной resize-сессии.
    pub(super) fn magic_begin(
        &mut self,
        window: &Observed,
        current: &Snapshot,
        before: Rect,
    ) -> bool {
        let key = (current.desktop, window.monitor);
        let Some(group) = self.groups.get(&key) else {
            return false;
        };
        let cells = group.layout.cells(window.area, GAP);
        if self.boundary_blocked(current.desktop, window.monitor, &group.order) {
            return false;
        }
        if let Some(reservation) = self.magic.places.get(&window.id) {
            self.magic.gesture = Some(Gesture {
                owner: window.id,
                desktop: current.desktop,
                monitor: window.monitor,
                area: window.area,
                slot: reservation.slot,
                before,
                order: group.order.clone(),
                peers: cells
                    .iter()
                    .copied()
                    .filter(|r| *r != reservation.slot)
                    .collect(),
                existing: Some(reservation.side),
                latched: true,
            });
            return true;
        }
        if self
            .magic
            .places
            .values()
            .any(|r| r.desktop == key.0 && r.monitor == key.1)
        {
            // Сложную смену швов не смешиваем с сохранённым резервом.
            self.magic.release_group(key.0, key.1);
            self.dirty = true;
            return true;
        }
        let Some(index) = group.order.iter().position(|&id| id == window.id) else {
            return false;
        };
        let Some(&slot) = cells.get(index) else {
            return false;
        };
        if !bounds_match(slot, before) {
            return false;
        }
        if group.order.iter().zip(&cells).any(|(&id, &cell)| {
            id != window.id && !visible_bounds(id).is_some_and(|actual| bounds_match(actual, cell))
        }) {
            return false;
        }
        self.magic.gesture = Some(Gesture {
            owner: window.id,
            desktop: current.desktop,
            monitor: window.monitor,
            area: window.area,
            slot,
            before,
            order: group.order.clone(),
            peers: cells
                .into_iter()
                .enumerate()
                .filter_map(|(i, r)| (i != index).then_some(r))
                .collect(),
            existing: None,
            latched: false,
        });
        false
    }

    fn magic_context(&self, gesture: &Gesture, desktops: &DesktopManager) -> bool {
        !self.paused
            && gesture.owner.live()
            && access::can_manage(gesture.owner)
            && desktops.current() == Some(gesture.desktop)
            && desktops.contains(gesture.owner.handle()) == Some(true)
            && desktops.desktop(gesture.owner.handle()) == Some(gesture.desktop)
            && monitor_area(gesture.monitor) == Some(gesture.area)
            && unsafe {
                IsZoomed(gesture.owner.handle()) == 0 && IsIconic(gesture.owner.handle()) == 0
            }
            && self
                .groups
                .get(&(gesture.desktop, gesture.monitor))
                .is_some_and(|g| g.order == gesture.order)
    }

    pub(super) fn magic_intercept(
        &mut self,
        candidate: &ResizeSession,
        desktops: &DesktopManager,
    ) -> bool {
        let Some(gesture) = self.magic.gesture.as_ref() else {
            return false;
        };
        if gesture.owner != candidate.id || !self.magic_context(gesture, desktops) {
            self.magic.gesture = None;
            return false;
        }
        if candidate.metrics.requests != 0 || candidate.has_pending() {
            self.magic.gesture = None;
            return false;
        }
        if gesture.latched {
            return true;
        }
        let Some(after) = visible_bounds(gesture.owner) else {
            return false;
        };
        if geometry::outer_shrink(gesture.slot, gesture.before, after, &gesture.peers, 12).is_some()
        {
            self.magic.gesture.as_mut().unwrap().latched = true;
            return true;
        }
        false
    }

    /// true: жест принадлежит MagicPlace, обычная финализация его не переигрывает.
    pub(super) fn magic_finish(&mut self, hwnd: isize, desktops: &DesktopManager) -> bool {
        let Some(gesture) = self.magic.gesture.take() else {
            return false;
        };
        if gesture.owner.hwnd != hwnd {
            return false;
        }
        let Some(after) = visible_bounds(gesture.owner) else {
            return gesture.latched;
        };
        let detected =
            geometry::outer_shrink(gesture.slot, gesture.before, after, &gesture.peers, 12);
        if !gesture.latched && detected.is_none() {
            return false;
        }
        if self
            .resize
            .as_ref()
            .is_some_and(|session| session.metrics.requests != 0 || session.has_pending())
        {
            return false;
        }
        if !self.magic_context(&gesture, desktops) {
            self.magic.places.remove(&gesture.owner);
            return true;
        }
        // Полный свежий снимок, а не только сохранённый порядок State.
        let Some(current) = snapshot(desktops) else {
            self.magic.places.remove(&gesture.owner);
            return true;
        };
        let ids: BTreeSet<_> = current
            .windows
            .iter()
            .filter(|w| {
                w.monitor == gesture.monitor
                    && !self.is_floating(w.id)
                    && !self.magic.excludes(w.id)
            })
            .map(|w| w.id)
            .collect();
        if current.desktop != gesture.desktop || ids != gesture.order.iter().copied().collect() {
            self.magic.places.remove(&gesture.owner);
            return true;
        }
        let group = &self.groups[&(gesture.desktop, gesture.monitor)];
        if group
            .order
            .iter()
            .zip(group.layout.cells(gesture.area, GAP))
            .any(|(&id, cell)| {
                id != gesture.owner
                    && !visible_bounds(id).is_some_and(|actual| bounds_match(actual, cell))
            })
        {
            self.magic.places.remove(&gesture.owner);
            return true;
        }
        let side_extent = if let Some(side) = gesture.existing {
            // Сохранённая панель допускает только движение своей общей с владельцем кромки.
            let extent = geometry::extent(gesture.slot, side, after);
            geometry::split(gesture.slot, side, extent, GAP)
                .filter(|(owner, _)| bounds_match(*owner, after))
                .map(|_| (side, extent))
        } else {
            detected
        };
        let dpi = unsafe { GetDpiForWindow(gesture.owner.handle()) }.max(96);
        let split = side_extent.and_then(|(side, extent)| {
            geometry::split(gesture.slot, side, extent, GAP)
                .filter(|(_, place)| geometry::usable(*place, dpi))
                .map(|(owner, place)| (side, owner, place))
        });
        let Some((side, owner_rect, place)) = split else {
            self.magic.places.remove(&gesture.owner);
            return true;
        };
        if !bounds_match(owner_rect, after) {
            return true;
        }
        self.magic.ensure_catalog();
        // Повторный resize снимает гостя с резерва, но не закрывает его окно.
        self.magic.places.remove(&gesture.owner);
        match MagicPanel::new(
            place,
            &self.magic.apps,
            &self.magic.personal,
            self.magic.catalog_ready,
        ) {
            Ok(panel) => {
                self.magic.places.insert(
                    gesture.owner,
                    Reservation {
                        owner: gesture.owner,
                        desktop: gesture.desktop,
                        monitor: gesture.monitor,
                        area: gesture.area,
                        slot: gesture.slot,
                        owner_rect,
                        place,
                        side,
                        order: gesture.order,
                        guest: None,
                        pending: None,
                        submitted: None,
                        panel,
                    },
                );
                eprintln!(
                    "Organazio: MagicPlace created owner={:?} area={place:?}",
                    gesture.owner
                );
            }
            Err(error) => eprintln!("Organazio: MagicPlace: {error}"),
        }
        true
    }

    pub(super) fn magic_service(&mut self, desktops: &DesktopManager) {
        if let Some(receiver) = &self.magic.catalog {
            if let Ok(apps) = receiver.try_recv() {
                self.magic.apps = apps;
                self.magic.catalog_ready = true;
                self.magic.catalog = None;
                for r in self.magic.places.values_mut() {
                    r.panel
                        .set_apps(&self.magic.apps, &self.magic.personal, true);
                }
            }
        }
        if self.magic.places.is_empty() {
            return;
        }
        if self.paused || self.dragging.is_some() {
            for r in self.magic.places.values() {
                r.panel.show(false);
            }
            return;
        }
        let Some(current) = snapshot(desktops) else {
            for r in self.magic.places.values() {
                r.panel.show(false);
            }
            return;
        };
        let mut released = Vec::new();
        for (&owner, r) in &mut self.magic.places {
            if current.desktop != r.desktop {
                r.panel.show(false);
                continue;
            }
            let ids: BTreeSet<_> = current
                .windows
                .iter()
                .filter(|w| {
                    w.monitor == r.monitor
                        && !self.floating.contains(&w.id)
                        && Some(w.id) != r.guest
                })
                .map(|w| w.id)
                .collect();
            if !owner.live()
                || monitor_area(r.monitor) != Some(r.area)
                || !current
                    .windows
                    .iter()
                    .any(|w| w.id == owner && w.monitor == r.monitor)
                || self.floating.contains(&owner)
                || !self
                    .groups
                    .get(&(r.desktop, r.monitor))
                    .is_some_and(|group| {
                        group.order == r.order
                            && group
                                .order
                                .iter()
                                .position(|&id| id == owner)
                                .and_then(|i| group.layout.cells(r.area, GAP).get(i).copied())
                                == Some(r.slot)
                    })
                || !visible_bounds(owner).is_some_and(|actual| bounds_match(actual, r.owner_rect))
            {
                released.push(owner);
                continue;
            }
            if r.guest.is_some_and(|id| {
                !current
                    .windows
                    .iter()
                    .any(|w| w.id == id && w.monitor == r.monitor)
                    || self.floating.contains(&id)
            }) {
                r.guest = None;
                r.submitted = None;
                r.panel.status("");
                self.dirty = true;
            }
            // Во время ожидания запуска новый PID ещё не является изменением базовой группы.
            let baseline: BTreeSet<_> = r.order.iter().copied().collect();
            let extras: Vec<_> = current
                .windows
                .iter()
                .filter(|w| {
                    w.monitor == r.monitor
                        && !baseline.contains(&w.id)
                        && !self.floating.contains(&w.id)
                })
                .map(|w| (w.id, w.id.pid))
                .collect();
            if let Some(pending) = &r.pending {
                if ids.is_superset(&baseline) {
                    if let Some(id) =
                        geometry::launched_window(pending.launch.pid, &pending.before, &extras)
                    {
                        if desktops.current() == Some(r.desktop)
                            && desktops.contains(id.handle()) == Some(true)
                            && desktops.desktop(id.handle()) == Some(r.desktop)
                            && access::can_manage(id)
                        {
                            let mut frame = access::FrameAccess::new();
                            let Some((_, target)) =
                                position_resize_with_access(id, r.place, r.area, &mut frame)
                            else {
                                r.pending = None;
                                r.panel.status("Windows отклонила размещение окна.");
                                continue;
                            };
                            r.guest = Some(id);
                            r.submitted = Some(Placement {
                                at: Instant::now(),
                                target,
                                final_step: target == r.place,
                            });
                            r.pending = None;
                            r.panel.status("Ожидаем размер окна…");
                            self.dirty = true;
                            self.pending = None;
                        }
                    }
                }
                if r.pending
                    .as_ref()
                    .is_some_and(|p| p.started.elapsed().as_secs() >= 12)
                {
                    r.pending = None;
                    r.panel
                        .status("Окно не найдено. Старые окна не перехватываются.");
                }
            }
            let expected: BTreeSet<_> = current
                .windows
                .iter()
                .filter(|w| {
                    w.monitor == r.monitor
                        && !self.floating.contains(&w.id)
                        && Some(w.id) != r.guest
                })
                .map(|w| w.id)
                .collect();
            if r.pending.is_none() && expected != baseline {
                released.push(owner);
                continue;
            }
            if let Some(guest) = r.guest {
                if visible_bounds(guest).is_some_and(|actual| bounds_match(actual, r.place)) {
                    if r.submitted.is_some() {
                        r.panel.status("");
                    }
                    r.submitted = None;
                } else if r.submitted.as_ref().is_some_and(|p| {
                    !p.final_step
                        && visible_bounds(guest)
                            .is_some_and(|actual| bounds_match(actual, p.target))
                }) {
                    let mut frame = access::FrameAccess::new();
                    if desktops.current() != Some(r.desktop)
                        || desktops.contains(guest.handle()) != Some(true)
                        || desktops.desktop(guest.handle()) != Some(r.desktop)
                        || monitor_area(r.monitor) != Some(r.area)
                    {
                        r.panel.show(false);
                        continue;
                    }
                    match position_resize_with_access(guest, r.place, r.area, &mut frame) {
                        Some((_, target)) if target == r.place => {
                            r.submitted = Some(Placement {
                                at: Instant::now(),
                                target,
                                final_step: true,
                            });
                        }
                        _ => {
                            released.push(owner);
                            continue;
                        }
                    }
                } else if r
                    .submitted
                    .as_ref()
                    .is_none_or(|p| p.at.elapsed().as_secs() >= 2)
                {
                    // Ни циклов отвергнутого размера, ни удержания вручную перемещённого гостя.
                    released.push(owner);
                    eprintln!("Organazio: MagicPlace guest rejected bounds; releasing reservation");
                    continue;
                }
                r.panel.show(false);
            } else {
                r.panel.show(r.pending.is_none());
            }
            r.panel.tick();
        }
        if !released.is_empty() {
            for id in released {
                self.magic.places.remove(&id);
            }
            self.dirty = true;
            self.pending = None;
        }
    }

    pub(super) fn magic_message(&mut self, msg: &Msg, desktops: &DesktopManager) -> bool {
        if msg.message != WM_MAGIC {
            return false;
        }
        let Some(owner) = self
            .magic
            .places
            .iter()
            .find(|(_, r)| r.panel.hwnd == msg.hwnd)
            .map(|(&id, _)| id)
        else {
            return true;
        };
        let Some(r) = self.magic.places.get(&owner) else {
            return true;
        };
        if self.paused || self.dragging.is_some() || desktops.current() != Some(r.desktop) {
            return true;
        }
        let command = msg.wparam;
        if command == RESTORE {
            self.magic.places.remove(&owner);
            self.dirty = true;
            self.pending = None;
            return true;
        }
        if command == NEXT || command == PREVIOUS {
            let r = self.magic.places.get_mut(&owner).unwrap();
            r.panel.page(command == NEXT);
            return true;
        }
        if command == ADD {
            let hwnd = r.panel.hwnd;
            match magic_apps::choose(hwnd) {
                Ok(Some(app)) => {
                    let mut personal = self.magic.personal.clone();
                    if !personal.iter().any(|a| a.path == app.path) {
                        personal.push(app);
                    }
                    match magic_apps::save_personal(&personal) {
                        Ok(()) => {
                            self.magic.personal = personal;
                            for r in self.magic.places.values_mut() {
                                r.panel.set_apps(
                                    &self.magic.apps,
                                    &self.magic.personal,
                                    self.magic.catalog_ready,
                                );
                            }
                        }
                        Err(error) => self
                            .magic
                            .places
                            .get_mut(&owner)
                            .unwrap()
                            .panel
                            .status(&error),
                    }
                }
                Ok(None) => {}
                Err(error) => self
                    .magic
                    .places
                    .get_mut(&owner)
                    .unwrap()
                    .panel
                    .status(&error),
            }
            return true;
        }
        let personal_index = command
            .checked_sub(PERSONAL)
            .filter(|&i| i < self.magic.personal.len());
        if msg.lparam == 1 {
            if let Some(index) = personal_index {
                let mut personal = self.magic.personal.clone();
                personal.remove(index);
                match magic_apps::save_personal(&personal) {
                    Ok(()) => {
                        self.magic.personal = personal;
                        for r in self.magic.places.values_mut() {
                            r.panel.set_apps(
                                &self.magic.apps,
                                &self.magic.personal,
                                self.magic.catalog_ready,
                            );
                        }
                    }
                    Err(error) => self
                        .magic
                        .places
                        .get_mut(&owner)
                        .unwrap()
                        .panel
                        .status(&error),
                }
            }
            return true;
        }
        let app = if let Some(index) = personal_index {
            self.magic.personal.get(index)
        } else {
            command
                .checked_sub(APP)
                .and_then(|i| self.magic.apps.get(i))
        }
        .cloned();
        let Some(app) = app else {
            return true;
        };
        let Some(current) = snapshot(desktops) else {
            return true;
        };
        let r = self.magic.places.get_mut(&owner).unwrap();
        if r.pending.is_some()
            || r.guest.is_some()
            || current.desktop != r.desktop
            || monitor_area(r.monitor) != Some(r.area)
            || !current
                .windows
                .iter()
                .any(|w| w.id == owner && w.monitor == r.monitor)
        {
            return true;
        }
        match magic_apps::launch(&app, r.panel.hwnd) {
            Ok(launch) if launch.pid != 0 => {
                r.pending = Some(PendingLaunch {
                    launch,
                    before: current.windows.iter().map(|w| w.id).collect(),
                    started: Instant::now(),
                });
                r.panel.status("Запуск приложения…");
            }
            Ok(_) => r
                .panel
                .status("Запущено; Windows не выдала PID. Окно не перехватываем."),
            Err(error) => r.panel.status(&error),
        }
        true
    }
}

#[repr(C)]
struct PaintStruct {
    dc: Handle,
    erase: i32,
    paint: Rect,
    restore: i32,
    incremental: i32,
    reserved: [u8; 32],
}
#[repr(C)]
#[derive(Default)]
struct LocalTime {
    year: u16,
    month: u16,
    weekday: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    millis: u16,
}
#[link(name = "user32")]
extern "system" {
    fn BeginPaint(hwnd: Hwnd, paint: *mut PaintStruct) -> Handle;
    fn EndPaint(hwnd: Hwnd, paint: *const PaintStruct) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(time: *mut LocalTime);
}

struct Tile {
    id: usize,
    rect: Rect,
    label: String,
}

struct PanelData {
    dpi: u32,
    apps: Vec<App>,
    personal: Vec<App>,
    page: usize,
    personal_page: usize,
    ready: bool,
    status: String,
    tiles: Vec<Tile>,
    colors: Palette,
    font: Handle,
    clock_font: Handle,
    focused: usize,
    minute: (u16, u16, u16),
}

struct MagicPanel {
    hwnd: Hwnd,
    visible: Cell<bool>,
    data: Box<RefCell<PanelData>>,
}

impl MagicPanel {
    fn new(area: Rect, apps: &[App], personal: &[App], ready: bool) -> Result<Self, String> {
        let class = wide(CLASS);
        let instance = register_ui_class(&class, procedure)?;
        let font = ui_font("Segoe UI", 13, 500, 96);
        let clock_font = ui_font("Segoe UI", 34, 600, 96);
        let mut result = Self {
            hwnd: null_mut(),
            visible: Cell::new(false),
            data: Box::new(RefCell::new(PanelData {
                dpi: 96,
                apps: apps.to_vec(),
                personal: personal.to_vec(),
                page: 0,
                personal_page: 0,
                ready,
                status: String::new(),
                tiles: Vec::new(),
                colors: system_appearance().1,
                font,
                clock_font,
                focused: 0,
                minute: (0, 0, 0),
            })),
        };
        if font.is_null() || clock_font.is_null() {
            return Err(last_error("MagicPlace fonts"));
        }
        // SAFETY: адрес Box стабилен до DestroyWindow; своё TOOLWINDOW исключено из сетки.
        result.hwnd = unsafe {
            CreateWindowExW(
                0x80,
                class.as_ptr(),
                wide("MagicPlace · Organazio PI Edition").as_ptr(),
                0x80000000 | 0x02000000,
                area.left,
                area.top,
                area.width(),
                area.height(),
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            )
        };
        if result.hwnd.is_null() {
            return Err(last_error("MagicPlace panel"));
        }
        unsafe {
            SetWindowLongPtrW(
                result.hwnd,
                -21,
                (&*result.data as *const RefCell<PanelData>) as isize,
            );
        }
        result.data.borrow_mut().dpi = unsafe { GetDpiForWindow(result.hwnd) }.max(96);
        result.rebuild();
        result.show(true);
        Ok(result)
    }

    fn show(&self, visible: bool) {
        if self.visible.replace(visible) == visible {
            return;
        }
        // SAFETY: собственное окно, SW_SHOWNOACTIVATE не крадёт фокус.
        unsafe {
            ShowWindow(self.hwnd, if visible { 4 } else { 0 });
        }
    }

    fn rebuild(&mut self) {
        let mut rect = Rect::default();
        unsafe {
            GetClientRect(self.hwnd, &mut rect);
        }
        let dpi = self.data.borrow().dpi;
        self.data.borrow_mut().rebuild(logical(rect, dpi));
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn set_apps(&mut self, apps: &[App], personal: &[App], ready: bool) {
        {
            let mut d = self.data.borrow_mut();
            d.apps = apps.to_vec();
            d.personal = personal.to_vec();
            d.ready = ready;
        }
        self.rebuild();
    }

    fn status(&mut self, text: &str) {
        self.data.borrow_mut().status = text.to_owned();
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn page(&mut self, next: bool) {
        let mut d = self.data.borrow_mut();
        d.page = if next {
            d.page.saturating_add(1)
        } else {
            d.page.saturating_sub(1)
        };
        d.focused = 0;
        drop(d);
        self.rebuild();
    }

    fn tick(&mut self) {
        let mut time = LocalTime::default();
        unsafe {
            GetLocalTime(&mut time);
        }
        let minute = (time.day, time.hour, time.minute);
        let mut d = self.data.borrow_mut();
        if d.minute != minute {
            d.minute = minute;
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }
}

impl Drop for MagicPanel {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            let d = self.data.borrow();
            if !d.font.is_null() {
                DeleteObject(d.font);
            }
            if !d.clock_font.is_null() {
                DeleteObject(d.clock_font);
            }
        }
    }
}

impl PanelData {
    fn rebuild(&mut self, rect: Rect) {
        self.tiles.clear();
        let layout = geometry::PanelLayout::new(rect.width(), rect.height(), 1);
        let capacity = layout.capacity().max(1);
        let pages = self.apps.len().div_ceil(capacity).max(1);
        self.page = self.page.min(pages - 1);
        for (index, app) in self
            .apps
            .iter()
            .enumerate()
            .skip(self.page * capacity)
            .take(layout.capacity())
        {
            self.tiles.push(Tile {
                id: APP + index,
                rect: layout.cell(index % capacity),
                label: app.name.clone(),
            });
        }
        let nav = layout.personal.top - 30;
        self.tiles.push(Tile {
            id: PREVIOUS,
            rect: Rect {
                left: 12,
                top: nav,
                right: 48,
                bottom: nav + 26,
            },
            label: "‹".into(),
        });
        self.tiles.push(Tile {
            id: NEXT,
            rect: Rect {
                left: 52,
                top: nav,
                right: 88,
                bottom: nav + 26,
            },
            label: "›".into(),
        });
        self.tiles.push(Tile {
            id: RESTORE,
            rect: Rect {
                left: (rect.right - 116).max(92),
                top: nav,
                right: rect.right - 12,
                bottom: nav + 26,
            },
            label: "В сетку".into(),
        });
        let width = (layout.personal.width() - 42).max(1);
        let count = (width / 84).max(1) as usize;
        let pages = self.personal.len().div_ceil(count).max(1);
        self.personal_page = self.personal_page.min(pages - 1);
        for (index, app) in self
            .personal
            .iter()
            .enumerate()
            .skip(self.personal_page * count)
            .take(count)
        {
            let x = layout.personal.left + (index % count) as i32 * (width / count as i32);
            self.tiles.push(Tile {
                id: PERSONAL + index,
                rect: Rect {
                    left: x,
                    top: layout.personal.top + 14,
                    right: x + width / count as i32 - 4,
                    bottom: layout.personal.bottom,
                },
                label: app.name.clone(),
            });
        }
        self.tiles.push(Tile {
            id: ADD,
            rect: Rect {
                left: layout.personal.right - 36,
                top: layout.personal.top + 14,
                right: layout.personal.right,
                bottom: layout.personal.bottom,
            },
            label: "+".into(),
        });
        self.focused = self.focused.min(self.tiles.len().saturating_sub(1));
    }

    unsafe fn paint(&self, dc: Handle, rect: Rect) {
        // SAFETY: DC получен BeginPaint; stock objects не освобождаются.
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            SetMapMode(dc, 8);
            SetWindowExtEx(dc, 96, 96, null_mut());
            SetViewportExtEx(dc, self.dpi as i32, self.dpi as i32, null_mut());
            let rect = logical(rect, self.dpi);
            SetDCBrushColor(dc, self.colors.background);
            FillRect(dc, &rect, GetStockObject(18));
            let accent = self.colors.text;
            // Особый геометрический знак PI Edition: плитка + π + свободная ячейка.
            let logo = Rect {
                left: 12,
                top: 10,
                right: 48,
                bottom: 46,
            };
            SetDCBrushColor(dc, self.colors.header);
            FillRect(dc, &logo, GetStockObject(18));
            SetDCBrushColor(dc, accent);
            for bar in [
                Rect {
                    left: 16,
                    top: 14,
                    right: 36,
                    bottom: 16,
                },
                Rect {
                    left: 16,
                    top: 14,
                    right: 18,
                    bottom: 40,
                },
                Rect {
                    left: 16,
                    top: 38,
                    right: 28,
                    bottom: 40,
                },
                Rect {
                    left: 34,
                    top: 38,
                    right: 43,
                    bottom: 43,
                },
            ] {
                FillRect(dc, &bar, GetStockObject(18));
            }
            paint_text(
                dc,
                "π",
                Rect {
                    left: 21,
                    top: 16,
                    right: 44,
                    bottom: 37,
                },
                self.font,
                accent,
                0x1 | 0x4 | 0x20,
            );
            paint_text(
                dc,
                "organazio · PI",
                Rect {
                    left: 58,
                    top: 10,
                    right: rect.right - 10,
                    bottom: 28,
                },
                self.font,
                self.colors.text,
                0x20 | 0x8000,
            );
            paint_text(
                dc,
                if !self.status.is_empty() {
                    &self.status
                } else if !self.ready {
                    "Читаем «Пуск»…"
                } else if self.apps.is_empty() {
                    "Добавь своё приложение ↓"
                } else {
                    "MagicPlace"
                },
                Rect {
                    left: 58,
                    top: 28,
                    right: rect.right - 10,
                    bottom: 48,
                },
                self.font,
                self.colors.secondary(),
                0x20 | 0x8000,
            );
            let mut time = LocalTime::default();
            GetLocalTime(&mut time);
            let compact = rect.height() < 340;
            paint_text(
                dc,
                &format!("{:02}:{:02}", time.hour, time.minute),
                Rect {
                    left: 12,
                    top: if compact { 48 } else { 54 },
                    right: rect.right - 12,
                    bottom: if compact { 82 } else { 96 },
                },
                if compact { self.font } else { self.clock_font },
                self.colors.text,
                0x20 | 0x4,
            );
            let days = [
                "воскресенье",
                "понедельник",
                "вторник",
                "среда",
                "четверг",
                "пятница",
                "суббота",
            ];
            paint_text(
                dc,
                &format!(
                    "{} · {:02}.{:02}.{}",
                    days[usize::from(time.weekday).min(6)],
                    time.day,
                    time.month,
                    time.year
                ),
                Rect {
                    left: if compact { 72 } else { 12 },
                    top: if compact { 50 } else { 100 },
                    right: rect.right - 12,
                    bottom: if compact { 82 } else { 122 },
                },
                self.font,
                self.colors.secondary(),
                0x20 | 0x8000,
            );
            for (index, tile) in self.tiles.iter().enumerate() {
                SetDCBrushColor(
                    dc,
                    if index == self.focused {
                        self.colors.outline()
                    } else {
                        self.colors.header
                    },
                );
                FillRect(dc, &tile.rect, GetStockObject(18));
                let mut text = tile.rect;
                text.left += 6;
                text.right -= 6;
                paint_text(
                    dc,
                    &tile.label,
                    text,
                    self.font,
                    self.colors.text,
                    0x1 | 0x4 | 0x20 | 0x8000,
                );
            }
            let layout = geometry::PanelLayout::new(rect.width(), rect.height(), 1);
            paint_text(
                dc,
                "Своё · ПКМ убрать · колесо листает",
                Rect {
                    left: 12,
                    top: layout.personal.top - 2,
                    right: rect.right - 12,
                    bottom: layout.personal.top + 14,
                },
                self.font,
                self.colors.secondary(),
                0x20 | 0x8000,
            );
            RestoreDC(dc, saved);
        }
    }
}

unsafe extern "system" fn procedure(hwnd: Hwnd, message: u32, w: usize, l: isize) -> isize {
    // SAFETY: пользовательские данные устанавливаются владельцем после CreateWindow,
    // Box жив до DestroyWindow. Никаких ссылок через отправку синхронных команд State.
    unsafe {
        let pointer = GetWindowLongPtrW(hwnd, -21) as *const RefCell<PanelData>;
        if pointer.is_null() {
            return DefWindowProcW(hwnd, message, w, l);
        }
        match message {
            0x000f => {
                let mut paint: PaintStruct = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut rect = Rect::default();
                GetClientRect(hwnd, &mut rect);
                if !dc.is_null() {
                    if let Ok(data) = (*pointer).try_borrow() {
                        data.paint(dc, rect);
                    }
                }
                EndPaint(hwnd, &paint);
                0
            }
            0x0014 => 1,
            0x0010 => {
                PostMessageW(hwnd, WM_MAGIC, RESTORE, 0);
                0
            }
            0x001a | 0x0015 | 0x031a => {
                if let Ok(mut d) = (*pointer).try_borrow_mut() {
                    d.colors = system_appearance().1;
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            0x0202 | 0x0205 => {
                if let Ok(d) = (*pointer).try_borrow() {
                    let x = (l as i16 as i32) * 96 / d.dpi as i32;
                    let y = ((l >> 16) as i16 as i32) * 96 / d.dpi as i32;
                    if let Some(tile) = d.tiles.iter().find(|t| {
                        x >= t.rect.left && x < t.rect.right && y >= t.rect.top && y < t.rect.bottom
                    }) {
                        PostMessageW(
                            hwnd,
                            WM_MAGIC,
                            tile.id,
                            if message == 0x0205 { 1 } else { 0 },
                        );
                    }
                }
                0
            }
            0x020a => {
                if let Ok(mut d) = (*pointer).try_borrow_mut() {
                    let mut rect = Rect::default();
                    GetClientRect(hwnd, &mut rect);
                    let rect = logical(rect, d.dpi);
                    let layout = geometry::PanelLayout::new(rect.width(), rect.height(), 1);
                    let mut point = Point {
                        x: l as i16 as i32,
                        y: (l >> 16) as i16 as i32,
                    };
                    ScreenToClient(hwnd, &mut point);
                    point.y = point.y * 96 / d.dpi as i32;
                    let back = (w >> 16) as i16 > 0;
                    if point.y >= layout.personal.top {
                        d.personal_page = if back {
                            d.personal_page.saturating_sub(1)
                        } else {
                            d.personal_page.saturating_add(1)
                        };
                    } else {
                        d.page = if back {
                            d.page.saturating_sub(1)
                        } else {
                            d.page.saturating_add(1)
                        };
                    }
                    d.rebuild(rect);
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            0x0100 => {
                if let Ok(mut d) = (*pointer).try_borrow_mut() {
                    if w == 0x09 || w == 0x27 || w == 0x28 {
                        d.focused = (d.focused + 1) % d.tiles.len().max(1);
                    } else if w == 0x25 || w == 0x26 {
                        d.focused = d
                            .focused
                            .checked_sub(1)
                            .unwrap_or(d.tiles.len().saturating_sub(1));
                    } else if w == 0x0d || w == 0x20 || w == 0x2e {
                        if let Some(tile) = d.tiles.get(d.focused) {
                            PostMessageW(hwnd, WM_MAGIC, tile.id, if w == 0x2e { 1 } else { 0 });
                        }
                    }
                }
                InvalidateRect(hwnd, null(), 0);
                0
            }
            _ => DefWindowProcW(hwnd, message, w, l),
        }
    }
}

#[link(name = "user32")]
extern "system" {
    fn ScreenToClient(hwnd: Hwnd, point: *mut Point) -> i32;
}

fn logical(rect: Rect, dpi: u32) -> Rect {
    let scale = |v: i32| (i64::from(v) * 96 / i64::from(dpi.max(96))) as i32;
    Rect {
        left: scale(rect.left),
        top: scale(rect.top),
        right: scale(rect.right),
        bottom: scale(rect.bottom),
    }
}

#[link(name = "gdi32")]
extern "system" {
    fn SetMapMode(dc: Handle, mode: i32) -> i32;
    fn SetWindowExtEx(dc: Handle, x: i32, y: i32, old: *mut Point) -> i32;
    fn SetViewportExtEx(dc: Handle, x: i32, y: i32, old: *mut Point) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> PanelData {
        PanelData {
            dpi: 96,
            apps: Vec::new(),
            personal: Vec::new(),
            page: 0,
            personal_page: 0,
            ready: true,
            status: String::new(),
            tiles: Vec::new(),
            colors: Palette::default(),
            font: null_mut(),
            clock_font: null_mut(),
            focused: 0,
            minute: (0, 0, 0),
        }
    }

    fn app(i: usize) -> App {
        App {
            name: format!("Приложение {i}"),
            path: format!("C:\\Apps\\app{i}.exe").into(),
        }
    }

    fn reservation() -> Reservation {
        let slot = Rect {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 800,
        };
        let (owner_rect, place) = geometry::split(slot, Direction::Right, 300, GAP).unwrap();
        Reservation {
            owner: WindowId { hwnd: 10, pid: 1 },
            desktop: Guid::default(),
            monitor: 1,
            area: slot,
            slot,
            owner_rect,
            place,
            side: Direction::Right,
            order: vec![WindowId { hwnd: 10, pid: 1 }],
            guest: None,
            pending: None,
            submitted: None,
            panel: MagicPanel {
                hwnd: null_mut(),
                visible: Cell::new(false),
                data: Box::new(RefCell::new(data())),
            },
        }
    }

    #[test]
    fn reservation_changes_only_its_owner_and_exact_slot() {
        let mut places = MagicPlaces::default();
        let r = reservation();
        let (owner, slot, target) = (r.owner, r.slot, r.owner_rect);
        places.places.insert(owner, r);
        assert_eq!(places.target(owner, slot), target);
        assert_eq!(places.target(WindowId { hwnd: 11, pid: 1 }, slot), slot);
        assert_eq!(places.target(WindowId { hwnd: 10, pid: 2 }, slot), slot);
        let shifted = Rect { left: 1, ..slot };
        assert_eq!(places.target(owner, shifted), shifted);
        assert!(!places.excludes(owner));
        assert!(places.release_window(owner.hwnd));
        assert_eq!(places.target(owner, slot), slot);
    }

    #[test]
    fn pending_launch_never_excludes_old_or_unrelated_windows() {
        let mut places = MagicPlaces::default();
        let mut r = reservation();
        let old = WindowId { hwnd: 20, pid: 3 };
        let new = WindowId { hwnd: 21, pid: 3 };
        r.pending = Some(PendingLaunch {
            launch: magic_apps::Launch::for_test(3),
            before: vec![old],
            started: Instant::now(),
        });
        places.places.insert(r.owner, r);
        assert!(places.excludes(new));
        assert!(!places.excludes(old));
        assert!(!places.excludes(WindowId { hwnd: 22, pid: 4 }));
    }

    #[test]
    fn panel_pagination_and_personal_strip_do_not_overlap() {
        for (w, h) in [(180, 220), (300, 800), (1200, 240)] {
            let mut d = data();
            d.apps = (0..200).map(app).collect();
            d.personal = (0..32).map(app).collect();
            d.page = usize::MAX;
            d.personal_page = usize::MAX;
            d.rebuild(Rect {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            });
            assert!(d.tiles.iter().any(|t| t.id >= APP && t.id < PERSONAL));
            assert!(d.tiles.iter().any(|t| t.id >= PERSONAL));
            for tile in &d.tiles {
                assert!(tile.rect.left >= 0 && tile.rect.right <= w);
                assert!(tile.rect.top >= 0 && tile.rect.bottom <= h);
                for other in d.tiles.iter().filter(|o| o.id != tile.id) {
                    assert!(
                        !(tile.rect.left < other.rect.right
                            && tile.rect.right > other.rect.left
                            && tile.rect.top < other.rect.bottom
                            && tile.rect.bottom > other.rect.top),
                        "{} vs {} at {w}x{h}",
                        tile.id,
                        other.id
                    );
                }
            }
        }
        assert_eq!(
            logical(
                Rect {
                    left: 0,
                    top: 0,
                    right: 600,
                    bottom: 900
                },
                144
            ),
            Rect {
                left: 0,
                top: 0,
                right: 400,
                bottom: 600
            }
        );
    }

    #[test]
    #[ignore = "own off-screen TOOLWINDOW and memory bitmap only; no user window changes"]
    fn native_magic_panel_surface() {
        #[link(name = "user32")]
        extern "system" {
            fn GetDC(hwnd: Hwnd) -> Handle;
            fn ReleaseDC(hwnd: Hwnd, dc: Handle) -> i32;
        }
        #[link(name = "gdi32")]
        extern "system" {
            fn CreateCompatibleDC(dc: Handle) -> Handle;
            fn CreateCompatibleBitmap(dc: Handle, w: i32, h: i32) -> Handle;
            fn DeleteDC(dc: Handle) -> i32;
            fn GetPixel(dc: Handle, x: i32, y: i32) -> u32;
        }
        let foreground = unsafe { GetForegroundWindow() };
        let mut panel = MagicPanel::new(
            Rect {
                left: -25000,
                top: -25000,
                right: -24600,
                bottom: -24400,
            },
            &(0..12).map(app).collect::<Vec<_>>(),
            &[app(99)],
            true,
        )
        .unwrap();
        panel.show(false);
        assert!(!observable(panel.hwnd));
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        // Рисование исключительно собственного UI в память, без чтения экрана.
        unsafe {
            let compatible = GetDC(panel.hwnd);
            assert!(!compatible.is_null());
            let dc = CreateCompatibleDC(compatible);
            let bitmap = CreateCompatibleBitmap(compatible, 600, 900);
            assert!(!dc.is_null() && !bitmap.is_null());
            let old = SelectObject(dc, bitmap);
            for (dpi, w, h) in [(96, 400, 600), (144, 600, 900)] {
                let mut d = panel.data.borrow_mut();
                d.dpi = dpi;
                let rect = Rect {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                };
                d.rebuild(logical(rect, dpi));
                d.paint(dc, rect);
                assert_eq!(GetPixel(dc, 0, 0), d.colors.background);
                let cell = d.tiles.iter().find(|t| t.id == APP).unwrap().rect;
                let x = (cell.left + 2) * dpi as i32 / 96;
                let y = (cell.top + 2) * dpi as i32 / 96;
                assert_ne!(GetPixel(dc, x, y), d.colors.background);
            }
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            ReleaseDC(panel.hwnd, compatible);
        }
        panel.status("Проверка");
        panel.page(true);
    }
}
