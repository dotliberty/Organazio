//! Резервы MagicPlace и их собственные Win32-панели.
use super::magic_apps::{self, App};
use super::*;
use crate::model::magic_place as geometry;
use std::sync::mpsc::Receiver;

#[path = "magic_empty.rs"]
mod empty;

const WM_MAGIC: u32 = 0x8005;
const CLASS: &str = "Organazio.MagicPlace.1";
const RESTORE: usize = 1;
const ADD: usize = 4;
const BLANK: usize = 5;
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
    restore_requested: Option<WindowId>,
}

struct Placement {
    at: Instant,
    target: Rect,
    final_step: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum BoardKey {
    Owner(WindowId),
    Empty(Guid, isize),
}

impl BoardKey {
    fn owner(self) -> Option<WindowId> {
        match self {
            Self::Owner(id) => Some(id),
            Self::Empty(..) => None,
        }
    }
}

struct Reservation {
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

impl Reservation {
    fn holds(&self, id: WindowId) -> bool {
        self.guest == Some(id)
            || self
                .pending
                .as_ref()
                .is_some_and(|p| p.launch.pid == id.pid && !p.before.contains(&id))
    }
}

#[derive(Default)]
pub(super) struct MagicPlaces {
    places: BTreeMap<BoardKey, Reservation>,
    gesture: Option<Gesture>,
    catalog: Option<Receiver<Vec<App>>>,
    apps: Vec<App>,
    personal: Vec<App>,
    loaded: bool,
}

impl MagicPlaces {
    fn held_boards(&self) -> BTreeSet<BoardKey> {
        self.places
            .iter()
            .filter(|(_, r)| r.guest.is_some() || r.pending.is_some())
            .map(|(&key, _)| key)
            .collect()
    }

    pub(super) fn excludes(&self, id: WindowId) -> bool {
        self.places.values().any(|r| r.holds(id))
    }

    pub(super) fn cancel_gesture(&mut self) {
        self.gesture = None;
    }

    pub(super) fn release_window(&mut self, hwnd: isize) -> bool {
        let old = self.places.len();
        self.places.retain(|key, r| {
            !key.owner().is_some_and(|id| id.hwnd == hwnd)
                && !r.guest.is_some_and(|id| id.hwnd == hwnd)
        });
        self.places.len() != old
    }

    pub(super) fn target(&self, id: WindowId, cell: Rect) -> Rect {
        self.places
            .get(&BoardKey::Owner(id))
            .filter(|r| r.slot == cell)
            .map_or(cell, |r| r.owner_rect)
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
        if let Some(reservation) = self.magic.places.get(&BoardKey::Owner(window.id)) {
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
            id != window.id
                && !visible_bounds(id)
                    .is_some_and(|actual| bounds_match(actual, self.magic.target(id, cell)))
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
        let key = BoardKey::Owner(gesture.owner);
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
            self.magic.places.remove(&key);
            return true;
        }
        // Полный свежий снимок, а не только сохранённый порядок State.
        let Some(current) = snapshot(desktops) else {
            self.magic.places.remove(&key);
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
            self.magic.places.remove(&key);
            return true;
        }
        let group = &self.groups[&(gesture.desktop, gesture.monitor)];
        if group
            .order
            .iter()
            .zip(group.layout.cells(gesture.area, GAP))
            .any(|(&id, cell)| {
                id != gesture.owner
                    && !visible_bounds(id)
                        .is_some_and(|actual| bounds_match(actual, self.magic.target(id, cell)))
            })
        {
            self.magic.places.remove(&key);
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
            self.magic.places.remove(&key);
            return true;
        };
        if !bounds_match(owner_rect, after) {
            return true;
        }
        self.magic.ensure_catalog();
        // Повторный resize снимает гостя с резерва, но не закрывает его окно.
        self.magic.places.remove(&key);
        match MagicPanel::new(place, &self.magic.personal) {
            Ok(panel) => {
                self.magic.places.insert(
                    key,
                    Reservation {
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
                self.magic.catalog = None;
            }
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
        let before = self.magic.held_boards();
        let free = self.magic.sync_empty(desktops, current.desktop);
        if before != self.magic.held_boards() {
            self.dirty = true;
            self.pending = None;
        }
        let base: BTreeSet<_> = current
            .windows
            .iter()
            .filter(|w| !self.magic.excludes(w.id))
            .map(|w| w.id)
            .collect();
        let mut released = Vec::new();
        for (&key, r) in &mut self.magic.places {
            if current.desktop != r.desktop {
                r.panel.show(false);
                continue;
            }
            if matches!(key, BoardKey::Empty(..))
                && free
                    .as_ref()
                    .is_none_or(|monitors| !monitors.contains(&r.monitor))
            {
                r.panel.show(false);
                continue;
            }
            let ids: BTreeSet<_> = current
                .windows
                .iter()
                .filter(|w| {
                    w.monitor == r.monitor && !self.floating.contains(&w.id) && base.contains(&w.id)
                })
                .map(|w| w.id)
                .collect();
            if monitor_area(r.monitor) != Some(r.area)
                || key.owner().is_some_and(|owner| {
                    !owner.live()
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
                                    && group.order.iter().position(|&id| id == owner).and_then(
                                        |i| group.layout.cells(r.area, GAP).get(i).copied(),
                                    ) == Some(r.slot)
                            })
                        || !visible_bounds(owner)
                            .is_some_and(|actual| bounds_match(actual, r.owner_rect))
                })
            {
                released.push(key);
                continue;
            }
            if r.guest.is_some_and(|id| {
                !current
                    .windows
                    .iter()
                    .any(|w| w.id == id && (w.monitor == r.monitor || r.submitted.is_some()))
                    || self.floating.contains(&id)
            }) {
                r.guest = None;
                r.submitted = None;
                r.panel.status("");
                self.dirty = true;
            }
            // Во время ожидания запуска новый PID ещё не является изменением базовой группы.
            let baseline: BTreeSet<_> = r.order.iter().copied().collect();
            if let Some(pending) = &mut r.pending {
                let extras: Vec<_> = magic_apps::existing_windows()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|id| id.pid == pending.launch.pid && !pending.before.contains(id))
                    .filter(|id| {
                        observable(id.handle())
                            && tile_style(id.handle())
                            && desktops.contains(id.handle()) == Some(true)
                            && desktops.desktop(id.handle()) == Some(r.desktop)
                    })
                    .map(|id| (id, id.pid))
                    .collect();
                if ids.is_superset(&baseline) {
                    if let Some(id) =
                        geometry::launched_window(pending.launch.pid, &pending.before, &extras)
                    {
                        if desktops.current() == Some(r.desktop)
                            && desktops.contains(id.handle()) == Some(true)
                            && desktops.desktop(id.handle()) == Some(r.desktop)
                            && access::can_manage(id)
                        {
                            if unsafe { IsZoomed(id.handle()) } != 0 {
                                if pending.restore_requested.is_none() {
                                    pending.restore_requested = Some(id);
                                    unsafe {
                                        ShowWindowAsync(id.handle(), 9);
                                    }
                                    eprintln!("Organazio: MagicPlace restoring new window before placement");
                                }
                            } else {
                                let mut frame = access::FrameAccess::new();
                                let Some((_, target)) =
                                    position_launched(id, r.place, r.area, &mut frame)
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
                    w.monitor == r.monitor && !self.floating.contains(&w.id) && base.contains(&w.id)
                })
                .map(|w| w.id)
                .collect();
            if r.pending.is_none() && expected != baseline {
                released.push(key);
                continue;
            }
            if let Some(guest) = r.guest {
                if visible_bounds(guest).is_some_and(|actual| bounds_match(actual, r.place)) {
                    if r.submitted.is_some() {
                        eprintln!(
                            "Organazio: MagicPlace placement verified guest={guest:?} place={:?}",
                            r.place
                        );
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
                    match position_launched(guest, r.place, r.area, &mut frame) {
                        Some((_, target)) if target == r.place => {
                            r.submitted = Some(Placement {
                                at: Instant::now(),
                                target,
                                final_step: true,
                            });
                        }
                        _ => {
                            released.push(key);
                            continue;
                        }
                    }
                } else if r
                    .submitted
                    .as_ref()
                    .is_none_or(|p| p.at.elapsed().as_secs() >= 2)
                {
                    // Ни циклов отвергнутого размера, ни удержания вручную перемещённого гостя.
                    released.push(key);
                    eprintln!("Organazio: MagicPlace guest rejected bounds; actual={:?} place={:?}; releasing reservation", visible_bounds(guest), r.place);
                    continue;
                }
                r.panel.show(false);
            } else {
                r.panel.show(r.pending.is_none());
            }
            r.panel.tick();
            r.panel.refresh_shadow();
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
        let Some(key) = self
            .magic
            .places
            .iter()
            .find(|(_, r)| r.panel.hwnd == msg.hwnd)
            .map(|(&id, _)| id)
        else {
            return true;
        };
        let Some(r) = self.magic.places.get(&key) else {
            return true;
        };
        if r.panel.is_blank() || !r.panel.visible.get() {
            return true;
        }
        let command = msg.wparam;
        eprintln!(
            "Organazio: MagicPlace command={command} alternate={}",
            msg.lparam == 1
        );
        if self.paused || self.dragging.is_some() || desktops.current() != Some(r.desktop) {
            eprintln!(
                "Organazio: MagicPlace command ignored: paused={}, dragging={}, same_desktop={}",
                self.paused,
                self.dragging.is_some(),
                desktops.current() == Some(r.desktop)
            );
            return true;
        }
        if command == BLANK || (command == RESTORE && key.owner().is_none()) {
            self.magic.places.get_mut(&key).unwrap().panel.blank();
            return true;
        }
        if command == RESTORE {
            self.magic.places.remove(&key);
            self.dirty = true;
            self.pending = None;
            return true;
        }
        if command == ADD {
            let hwnd = r.panel.hwnd;
            match magic_apps::choose(hwnd, &self.magic.apps) {
                Ok(Some(app)) => {
                    let mut personal = self.magic.personal.clone();
                    if !personal.iter().any(|a| a.path == app.path) {
                        personal.push(app);
                    }
                    match magic_apps::save_personal(&personal) {
                        Ok(()) => {
                            self.magic.personal = personal;
                            for r in self.magic.places.values_mut() {
                                r.panel.set_personal(&self.magic.personal);
                                r.panel.status("");
                            }
                        }
                        Err(error) => self
                            .magic
                            .places
                            .get_mut(&key)
                            .unwrap()
                            .panel
                            .status(&error),
                    }
                }
                Ok(None) => {}
                Err(error) => self
                    .magic
                    .places
                    .get_mut(&key)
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
                            r.panel.set_personal(&self.magic.personal);
                            r.panel.status("");
                        }
                    }
                    Err(error) => self
                        .magic
                        .places
                        .get_mut(&key)
                        .unwrap()
                        .panel
                        .status(&error),
                }
            }
            return true;
        }
        let app = personal_index
            .and_then(|index| self.magic.personal.get(index))
            .cloned();
        let Some(app) = app else {
            return true;
        };
        let Some(current) = snapshot(desktops) else {
            return true;
        };
        if key.owner().is_none()
            && empty::is_free(desktops, current.desktop, r.monitor, &self.magic) != Some(true)
        {
            return true;
        }
        let r = self.magic.places.get_mut(&key).unwrap();
        if r.pending.is_some()
            || r.guest.is_some()
            || current.desktop != r.desktop
            || monitor_area(r.monitor) != Some(r.area)
            || key.owner().is_some_and(|owner| {
                !current
                    .windows
                    .iter()
                    .any(|w| w.id == owner && w.monitor == r.monitor)
            })
        {
            return true;
        }
        let before = match magic_apps::existing_windows() {
            Ok(before) => before,
            Err(error) => {
                r.panel.status(&error);
                return true;
            }
        };
        match magic_apps::launch(&app, r.panel.hwnd) {
            Ok(launch) if launch.pid != 0 => {
                r.pending = Some(PendingLaunch {
                    launch,
                    before,
                    started: Instant::now(),
                    restore_requested: None,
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

fn position_launched(
    id: WindowId,
    place: Rect,
    area: Rect,
    frame: &mut access::FrameAccess,
) -> Option<(bool, Rect)> {
    if crate::model::resize_bounds::contain_translation(area, place)
        != crate::model::resize_bounds::Containment::Inside
    {
        return None;
    }
    let target = geometry::launch_step(visible_bounds(id)?, place)?;
    let sent = position_with_access(id, target, frame)?;
    eprintln!(
        "Organazio: MagicPlace placement final={} target={target:?} place={place:?}",
        target == place
    );
    Some((sent, target))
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
#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(time: *mut LocalTime);
}

fn date_label(time: &LocalTime, language: Language) -> String {
    let days = if language == Language::Russian {
        [
            "воскресенье",
            "понедельник",
            "вторник",
            "среда",
            "четверг",
            "пятница",
            "суббота",
        ]
    } else {
        [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ]
    };
    format!(
        "{} · {:02}.{:02}.{}",
        days[usize::from(time.weekday).min(6)],
        time.day,
        time.month,
        time.year
    )
}
#[link(name = "user32")]
extern "system" {
    fn BeginPaint(hwnd: Hwnd, paint: *mut PaintStruct) -> Handle;
    fn EndPaint(hwnd: Hwnd, paint: *const PaintStruct) -> i32;
}

struct Tile {
    id: usize,
    rect: Rect,
}

struct PanelData {
    dpi: u32,
    personal: Vec<App>,
    icons: Vec<magic_apps::Icon>,
    personal_page: usize,
    status: String,
    date: String,
    blank: bool,
    tiles: Vec<Tile>,
    colors: Palette,
    font: Handle,
    focused: usize,
    pressed: Option<usize>,
    shadow: RefCell<shadow::NativeShadow>,
    shadow_enabled: bool,
}

struct MagicPanel {
    hwnd: Hwnd,
    visible: Cell<bool>,
    data: Box<RefCell<PanelData>>,
    next_date_check: Instant,
}

impl MagicPanel {
    fn new(area: Rect, personal: &[App]) -> Result<Self, String> {
        let class = wide(CLASS);
        let instance = register_ui_class(&class, procedure)?;
        let font = ui_font("Segoe UI", 13, 500, 96);
        let (appearance, colors) = system_appearance();
        let mut result = Self {
            hwnd: null_mut(),
            visible: Cell::new(false),
            data: Box::new(RefCell::new(PanelData {
                dpi: 96,
                personal: personal.to_vec(),
                icons: personal.iter().map(magic_apps::Icon::load).collect(),
                personal_page: 0,
                status: String::new(),
                date: String::new(),
                blank: false,
                tiles: Vec::new(),
                colors,
                font,
                focused: 0,
                pressed: None,
                shadow: RefCell::new(shadow::NativeShadow::default()),
                shadow_enabled: appearance != Theme::System,
            })),
            next_date_check: Instant::now(),
        };
        if font.is_null() {
            return Err(last_error("MagicPlace fonts"));
        }
        // SAFETY: адрес Box стабилен до DestroyWindow; своё TOOLWINDOW исключено из сетки.
        result.hwnd = unsafe {
            CreateWindowExW(
                0x80 | 0x08000000 | 0x80000,
                class.as_ptr(),
                wide("Magic Board · Organazio PI Edition").as_ptr(),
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
            if SetLayeredWindowAttributes(
                result.hwnd,
                result.data.borrow().colors.transparency_key(),
                255,
                1,
            ) == 0
            {
                return Err(last_error("Прозрачность MagicPlace"));
            }
        }
        result.data.borrow_mut().dpi = unsafe { GetDpiForWindow(result.hwnd) }.max(96);
        result.tick();
        result.rebuild();
        result.show(true);
        Ok(result)
    }

    fn show(&self, visible: bool) {
        let actual = unsafe { IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0 };
        if self.visible.replace(visible) == visible && actual == visible {
            return;
        }
        if visible {
            refresh_panel_shadow(self.hwnd, &self.data);
        }
        // SAFETY: собственное окно, SW_SHOWNOACTIVATE не крадёт фокус.
        unsafe {
            ShowWindow(self.hwnd, if visible { 4 } else { 0 });
        }
        let d = self.data.borrow();
        if visible {
            d.shadow.borrow().follow(self.hwnd);
        } else {
            d.shadow.borrow().hide();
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
        self.refresh_shadow();
    }

    fn set_personal(&mut self, personal: &[App]) {
        {
            let mut d = self.data.borrow_mut();
            if d.personal != personal {
                d.personal = personal.to_vec();
                d.icons = personal.iter().map(magic_apps::Icon::load).collect();
            }
        }
        self.rebuild();
    }

    fn status(&mut self, text: &str) {
        {
            let mut d = self.data.borrow_mut();
            if d.status != text {
                d.status = text.to_owned();
                d.shadow.get_mut().invalidate();
            }
        }
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
        self.refresh_shadow();
    }

    fn is_blank(&self) -> bool {
        self.data.borrow().blank
    }

    fn blank(&mut self) {
        {
            let mut d = self.data.borrow_mut();
            d.blank = true;
            d.pressed = None;
            d.tiles.clear();
            d.shadow.get_mut().invalidate();
        }
        self.data.borrow().shadow.borrow().hide();
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if now < self.next_date_check && !self.data.borrow().date.is_empty() {
            return;
        }
        self.next_date_check = now + std::time::Duration::from_secs(30);
        let mut time = LocalTime::default();
        unsafe {
            GetLocalTime(&mut time);
        }
        let date = date_label(
            &time,
            Language::from_langid(unsafe { GetUserDefaultUILanguage() }),
        );
        let changed = {
            let mut d = self.data.borrow_mut();
            if d.date == date {
                false
            } else {
                d.date = date;
                d.shadow.get_mut().invalidate();
                true
            }
        };
        if changed {
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
            self.refresh_shadow();
        }
    }

    fn refresh_shadow(&self) {
        refresh_visible_panel_shadow(self.hwnd, &self.data);
    }
}

impl Drop for MagicPanel {
    fn drop(&mut self) {
        let old_shadow = {
            let mut d = self.data.borrow_mut();
            std::mem::take(d.shadow.get_mut())
        };
        drop(old_shadow);
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            let d = self.data.borrow();
            if !d.font.is_null() {
                DeleteObject(d.font);
            }
        }
    }
}

impl PanelData {
    fn shadow_region(&self, client: Rect) -> Rect {
        let (layout, _, _) = self.layout(logical(client, self.dpi));
        let mut region = Rect {
            left: layout
                .logo
                .left
                .min(layout.sheet.left)
                .min(layout.date.left),
            top: layout.logo.top,
            right: layout
                .logo
                .right
                .max(layout.add.right)
                .max(layout.date.right),
            bottom: layout.date.bottom,
        };
        if !self.status.is_empty() {
            region.bottom += 40;
        }
        let scale = |v: i32| (i64::from(v) * i64::from(self.dpi) / 96) as i32;
        Rect {
            left: (scale(region.left) - 2).clamp(0, client.right),
            top: (scale(region.top) - 2).clamp(0, client.bottom),
            right: (scale(region.right) + 2).clamp(0, client.right),
            bottom: (scale(region.bottom) + 2).clamp(0, client.bottom),
        }
    }

    fn layout(&self, rect: Rect) -> (geometry::PanelLayout, usize, usize) {
        let capacity =
            geometry::PanelLayout::new(rect.width(), rect.height(), 1, self.personal.len())
                .capacity()
                .max(1);
        let page = self
            .personal_page
            .min(self.personal.len().div_ceil(capacity).max(1) - 1);
        let offset = page * capacity;
        let visible = self.personal.len().saturating_sub(offset).min(capacity);
        (
            geometry::PanelLayout::new(rect.width(), rect.height(), 1, visible),
            page,
            offset,
        )
    }

    fn hit(&self, l: isize) -> Option<usize> {
        let x = (l as i16 as i32) * 96 / self.dpi as i32;
        let y = ((l >> 16) as i16 as i32) * 96 / self.dpi as i32;
        self.tiles.iter().position(|t| {
            x >= t.rect.left && x < t.rect.right && y >= t.rect.top && y < t.rect.bottom
        })
    }

    fn rebuild(&mut self, rect: Rect) {
        self.shadow.get_mut().invalidate();
        self.tiles.clear();
        if self.blank {
            return;
        }
        let (layout, page, offset) = self.layout(rect);
        self.personal_page = page;
        self.tiles.push(Tile {
            id: RESTORE,
            rect: layout.logo,
        });
        self.tiles.push(Tile {
            id: BLANK,
            rect: layout.sheet,
        });
        for (index, _) in self
            .personal
            .iter()
            .enumerate()
            .skip(offset)
            .take(layout.capacity())
        {
            self.tiles.push(Tile {
                id: PERSONAL + index,
                rect: layout.cell(index - offset),
            });
        }
        self.tiles.push(Tile {
            id: ADD,
            rect: layout.add,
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
            SetDCBrushColor(dc, self.colors.transparency_key());
            FillRect(dc, &rect, GetStockObject(18));
            if self.blank {
                RestoreDC(dc, saved);
                return;
            }
            let (layout, _, _) = self.layout(rect);
            paint_wordmark(dc, layout.logo, 96, self.colors.text);
            for (index, tile) in self.tiles.iter().enumerate() {
                if tile.id == RESTORE {
                    continue;
                }
                SetDCBrushColor(dc, self.colors.header);
                FillRect(dc, &tile.rect, GetStockObject(18));
                let mut icon = tile.rect;
                icon.left += 2;
                icon.right -= 2;
                icon.top += 2;
                icon.bottom -= 2;
                let drawn = tile
                    .id
                    .checked_sub(PERSONAL)
                    .and_then(|i| self.icons.get(i))
                    .is_some_and(|image| image.draw(dc, icon));
                if tile.id == BLANK {
                    paint_sheet(dc, tile.rect, self.colors.text);
                } else if !drawn {
                    paint_text(
                        dc,
                        if tile.id == ADD { "+" } else { "◇" },
                        tile.rect,
                        self.font,
                        self.colors.text,
                        0x1 | 0x4,
                    );
                }
                if index == self.focused && self.focused != 0 {
                    rounded_frame(dc, tile.rect, self.colors.outline(), 4);
                }
            }
            paint_text(dc, &self.date, layout.date, self.font, 0xffffff, 0x1 | 0x4);
            if !self.status.is_empty() {
                paint_text(
                    dc,
                    &self.status,
                    Rect {
                        left: 12,
                        top: layout.date.bottom + 8,
                        right: rect.right - 12,
                        bottom: (layout.date.bottom + 40).min(rect.bottom),
                    },
                    self.font,
                    self.colors.secondary(),
                    0x1 | 0x8000,
                );
            }
            RestoreDC(dc, saved);
        }
    }
}

fn refresh_visible_panel_shadow(hwnd: Hwnd, data: &RefCell<PanelData>) {
    if unsafe { IsWindowVisible(hwnd) } != 0 {
        refresh_panel_shadow(hwnd, data);
    }
}

fn refresh_panel_shadow(hwnd: Hwnd, data: &RefCell<PanelData>) {
    let Ok(d) = data.try_borrow() else {
        return;
    };
    let Ok(mut shadow) = d.shadow.try_borrow_mut() else {
        return;
    };
    let mut client = Rect::default();
    unsafe {
        GetClientRect(hwnd, &mut client);
    }
    if shadow.prepare_region(
        hwnd,
        d.shadow_enabled && !d.blank,
        Some(d.shadow_region(client)),
    ) {
        shadow.follow(hwnd);
    }
}

unsafe fn paint_sheet(dc: Handle, rect: Rect, color: u32) {
    // SAFETY: заимствованный DC, только stock-объекты и собственная область плитки.
    unsafe {
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        SelectObject(dc, GetStockObject(19));
        SetDCPenColor(dc, color);
        let x = rect.left + 6;
        let y = rect.top + 4;
        MoveToEx(dc, x, y, null_mut());
        for (x, y) in [
            (x + 11, y),
            (x + 16, y + 5),
            (x + 16, y + 20),
            (x, y + 20),
            (x, y),
        ] {
            LineTo(dc, x, y);
        }
        MoveToEx(dc, x + 11, y, null_mut());
        LineTo(dc, x + 11, y + 5);
        LineTo(dc, x + 16, y + 5);
        RestoreDC(dc, saved);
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
            0x0047 | 0x0018 => {
                if let Ok(d) = (*pointer).try_borrow() {
                    if let Ok(shadow) = d.shadow.try_borrow() {
                        if message == 0x0018 && w == 0 {
                            shadow.hide();
                        } else {
                            shadow.follow(hwnd);
                        }
                    }
                }
                DefWindowProcW(hwnd, message, w, l)
            }
            0x0317 | 0x0318 => {
                if w != 0 {
                    let mut rect = Rect::default();
                    GetClientRect(hwnd, &mut rect);
                    if let Ok(data) = (*pointer).try_borrow() {
                        data.paint(w as Handle, rect);
                    }
                }
                0
            }
            0x0021 => 3, // MA_NOACTIVATE: клик не меняет foreground и не теряется.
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
                let key = if let Ok(mut d) = (*pointer).try_borrow_mut() {
                    let (appearance, colors) = system_appearance();
                    d.colors = colors;
                    d.shadow_enabled = appearance != Theme::System;
                    d.shadow.get_mut().invalidate();
                    let mut time = LocalTime::default();
                    GetLocalTime(&mut time);
                    d.date = date_label(&time, Language::from_langid(GetUserDefaultUILanguage()));
                    Some(d.colors.transparency_key())
                } else {
                    None
                };
                if let Some(key) = key {
                    SetLayeredWindowAttributes(hwnd, key, 255, 1);
                }
                InvalidateRect(hwnd, null(), 0);
                refresh_visible_panel_shadow(hwnd, &*pointer);
                0
            }
            0x0201 | 0x0204 => {
                let hit = if let Ok(mut d) = (*pointer).try_borrow_mut() {
                    d.pressed = d.hit(l).map(|i| d.tiles[i].id);
                    if let Some(i) = d.hit(l) {
                        d.focused = i;
                        d.shadow.get_mut().invalidate();
                    }
                    d.pressed.is_some()
                } else {
                    false
                };
                if hit {
                    SetCapture(hwnd);
                }
                InvalidateRect(hwnd, null(), 0);
                refresh_visible_panel_shadow(hwnd, &*pointer);
                0
            }
            0x0202 | 0x0205 => {
                let command = if let Ok(mut d) = (*pointer).try_borrow_mut() {
                    let pressed = d.pressed.take();
                    d.hit(l)
                        .map(|i| d.tiles[i].id)
                        .filter(|id| Some(*id) == pressed)
                } else {
                    None
                };
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                if let Some(command) = command {
                    PostMessageW(
                        hwnd,
                        WM_MAGIC,
                        command,
                        if message == 0x0205 { 1 } else { 0 },
                    );
                }
                0
            }
            0x0215 | 0x001f => {
                if let Ok(mut d) = (*pointer).try_borrow_mut() {
                    d.pressed = None;
                }
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                0
            }
            0x0005 | 0x02e0 => {
                let dpi = GetDpiForWindow(hwnd).max(96);
                let mut rect = Rect::default();
                GetClientRect(hwnd, &mut rect);
                if let Ok(mut d) = (*pointer).try_borrow_mut() {
                    d.dpi = dpi;
                    d.rebuild(logical(rect, dpi));
                }
                InvalidateRect(hwnd, null(), 0);
                refresh_visible_panel_shadow(hwnd, &*pointer);
                0
            }
            0x020a => {
                if let Ok(mut d) = (*pointer).try_borrow_mut() {
                    let mut rect = Rect::default();
                    GetClientRect(hwnd, &mut rect);
                    let rect = logical(rect, d.dpi);
                    let back = (w >> 16) as i16 > 0;
                    d.personal_page = if back {
                        d.personal_page.saturating_sub(1)
                    } else {
                        d.personal_page.saturating_add(1)
                    };
                    d.rebuild(rect);
                }
                InvalidateRect(hwnd, null(), 0);
                refresh_visible_panel_shadow(hwnd, &*pointer);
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
                    d.shadow.get_mut().invalidate();
                }
                InvalidateRect(hwnd, null(), 0);
                refresh_visible_panel_shadow(hwnd, &*pointer);
                0
            }
            _ => DefWindowProcW(hwnd, message, w, l),
        }
    }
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
    #[test]
    fn date_keeps_day_and_calendar_date_without_clock() {
        let time = LocalTime {
            year: 2026,
            month: 12,
            day: 8,
            weekday: 2,
            ..LocalTime::default()
        };
        assert_eq!(date_label(&time, Language::Russian), "вторник · 08.12.2026");
        assert_eq!(date_label(&time, Language::English), "Tuesday · 08.12.2026");
    }

    fn data() -> PanelData {
        PanelData {
            dpi: 96,
            personal: Vec::new(),
            icons: Vec::new(),
            personal_page: 0,
            status: String::new(),
            date: "вторник · 08.12.2026".into(),
            blank: false,
            tiles: Vec::new(),
            colors: Palette::default(),
            font: null_mut(),
            focused: 0,
            pressed: None,
            shadow: RefCell::new(shadow::NativeShadow::default()),
            shadow_enabled: true,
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
                next_date_check: Instant::now(),
            },
        }
    }

    #[test]
    fn reservation_changes_only_its_owner_and_exact_slot() {
        let mut places = MagicPlaces::default();
        let r = reservation();
        let owner = WindowId { hwnd: 10, pid: 1 };
        let (slot, target) = (r.slot, r.owner_rect);
        places.places.insert(BoardKey::Owner(owner), r);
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
            restore_requested: None,
        });
        places
            .places
            .insert(BoardKey::Owner(WindowId { hwnd: 10, pid: 1 }), r);
        assert!(places.excludes(new));
        assert!(!places.excludes(old));
        assert!(!places.excludes(WindowId { hwnd: 22, pid: 4 }));
    }

    #[test]
    fn multiple_owners_keep_independent_targets_and_guests() {
        let a = WindowId { hwnd: 10, pid: 1 };
        let b = WindowId { hwnd: 11, pid: 1 };
        let guest_a = WindowId { hwnd: 20, pid: 3 };
        let guest_b = WindowId { hwnd: 21, pid: 4 };
        let mut first = reservation();
        let mut second = reservation();
        second.slot.left += 1000;
        second.slot.right += 1000;
        second.owner_rect.left += 1000;
        second.owner_rect.right += 1000;
        first.guest = Some(guest_a);
        second.guest = Some(guest_b);
        let (slot_a, target_a) = (first.slot, first.owner_rect);
        let (slot_b, target_b) = (second.slot, second.owner_rect);
        let mut places = MagicPlaces::default();
        places.places.insert(BoardKey::Owner(a), first);
        places.places.insert(BoardKey::Owner(b), second);
        assert_eq!(places.places.len(), 2);
        assert_eq!(places.target(a, slot_a), target_a);
        assert_eq!(places.target(b, slot_b), target_b);
        assert!(places.excludes(guest_a) && places.excludes(guest_b));
        assert!(places.release_window(a.hwnd));
        assert_eq!(places.target(b, slot_b), target_b);
        assert!(!places.excludes(guest_a) && places.excludes(guest_b));
    }

    #[test]
    fn empty_board_ignores_only_its_own_guest_on_its_own_monitor() {
        let id = WindowId { hwnd: 20, pid: 3 };
        let mut r = reservation();
        r.guest = Some(id);
        let mut places = MagicPlaces::default();
        places
            .places
            .insert(BoardKey::Owner(WindowId { hwnd: 10, pid: 1 }), r);
        assert!(!places.empty_owns(Guid::default(), 1, id));
        let mut r = reservation();
        r.guest = Some(id);
        places.places.insert(BoardKey::Empty(Guid::default(), 1), r);
        assert!(places.empty_owns(Guid::default(), 1, id));
        assert!(!places.empty_owns(Guid::default(), 2, id));
        assert!(!places.empty_owns(Guid::default(), 1, WindowId { pid: 4, ..id }));
    }

    #[test]
    fn blank_board_keeps_saved_apps_and_has_no_hidden_actions() {
        let mut d = data();
        d.personal = (0..3).map(app).collect();
        d.blank = true;
        d.rebuild(Rect {
            left: 0,
            top: 0,
            right: 400,
            bottom: 600,
        });
        assert_eq!(d.personal.len(), 3);
        assert!(d.tiles.is_empty());
        assert_eq!(d.hit(0), None);
        d.rebuild(Rect {
            left: 0,
            top: 0,
            right: 600,
            bottom: 800,
        });
        assert!(d.blank && d.tiles.is_empty());
    }

    #[test]
    fn minimal_panel_has_only_logo_sheet_add_and_personal_icons() {
        for (w, h) in [(180, 220), (300, 800), (1200, 240)] {
            let mut d = data();
            d.personal = (0..32).map(app).collect();
            d.personal_page = usize::MAX;
            d.rebuild(Rect {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            });
            assert!(d.tiles.iter().any(|t| t.id >= PERSONAL));
            assert!(d
                .tiles
                .iter()
                .all(|t| t.id == RESTORE || t.id == ADD || t.id == BLANK || t.id >= PERSONAL));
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
            &[app(99)],
        )
        .unwrap();
        panel.show(false);
        assert_ne!(unsafe { window_style(panel.hwnd, -20) } & 0x80000, 0);
        assert_eq!(
            unsafe { window_style(panel.hwnd, -20) } & 0x20,
            0,
            "interactive elements must not be globally click-through"
        );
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
            let capture = super::super::tests::Capture::owned(dc, bitmap, old, 600, 900);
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
                assert_eq!(GetPixel(dc, 0, 0), d.colors.transparency_key());
                let cell = d.tiles.iter().find(|t| t.id == ADD).unwrap().rect;
                let x = (cell.left + 2) * dpi as i32 / 96;
                let y = (cell.top + 2) * dpi as i32 / 96;
                assert_ne!(GetPixel(dc, x, y), d.colors.transparency_key());
                let (layout, _, _) = d.layout(logical(rect, dpi));
                let white = (layout.date.top..layout.date.bottom)
                    .flat_map(|y| (layout.date.left..layout.date.right).map(move |x| (x, y)))
                    .filter(|&(x, y)| {
                        GetPixel(dc, x * dpi as i32 / 96, y * dpi as i32 / 96) == 0xffffff
                    })
                    .count();
                assert!(white > 5, "date uses white ink, not secondary grey");
                capture.export(&format!("magic-place-{dpi}.bmp"));
                d.blank = true;
                d.paint(dc, rect);
                assert_eq!(GetPixel(dc, x, y), d.colors.transparency_key());
                d.blank = false;
            }
            drop(capture);
            ReleaseDC(panel.hwnd, compatible);
        }
        panel.status("Проверка");
        unsafe {
            SendMessageW(panel.hwnd, 0x020a, (-120i16 as u16 as usize) << 16, 0);
        }
    }

    #[test]
    #[ignore = "own off-screen HWND only; synthetic mouse messages, no user input or app launch"]
    fn native_magic_click_delivery_at_multiple_dpi() {
        let foreground = unsafe { GetForegroundWindow() };
        let mut panel = MagicPanel::new(
            Rect {
                left: -25000,
                top: -25000,
                right: -24600,
                bottom: -24400,
            },
            &[app(0)],
        )
        .unwrap();
        panel.show(false);
        assert!(
            magic_apps::existing_windows()
                .unwrap()
                .iter()
                .any(|id| id.hwnd == panel.hwnd as isize),
            "hidden windows must be recorded before launch, not mistaken for new ones"
        );
        assert_eq!(unsafe { SendMessageW(panel.hwnd, 0x0021, 0, 0) }, 3);
        for dpi in [96, 144, 192] {
            {
                let mut d = panel.data.borrow_mut();
                d.dpi = dpi;
                d.rebuild(Rect {
                    left: 0,
                    top: 0,
                    right: 400,
                    bottom: 600,
                });
            }
            for id in [RESTORE, BLANK, ADD, PERSONAL] {
                let l = {
                    let d = panel.data.borrow();
                    let tile = d.tiles.iter().find(|t| t.id == id).unwrap();
                    let x = (tile.rect.left + tile.rect.width() / 2) * dpi as i32 / 96;
                    let y = (tile.rect.top + tile.rect.height() / 2) * dpi as i32 / 96;
                    (x as u16 as isize) | ((y as u16 as isize) << 16)
                };
                for (down, up, alternate) in [(0x0201, 0x0202, 0), (0x0204, 0x0205, 1)] {
                    unsafe {
                        SendMessageW(panel.hwnd, down, 0, l);
                        SendMessageW(panel.hwnd, up, 0, l);
                        let mut msg: Msg = std::mem::zeroed();
                        assert_ne!(PeekMessageW(&mut msg, panel.hwnd, WM_MAGIC, WM_MAGIC, 1), 0);
                        assert_eq!((msg.wparam, msg.lparam), (id, alternate));
                        assert_eq!(PeekMessageW(&mut msg, panel.hwnd, WM_MAGIC, WM_MAGIC, 1), 0);
                    }
                }
                unsafe {
                    SendMessageW(panel.hwnd, 0x0201, 0, l);
                    SendMessageW(panel.hwnd, 0x001f, 0, 0);
                    SendMessageW(panel.hwnd, 0x0202, 0, l);
                    let mut msg: Msg = std::mem::zeroed();
                    assert_eq!(PeekMessageW(&mut msg, panel.hwnd, WM_MAGIC, WM_MAGIC, 1), 0);
                }
            }
        }
        panel.blank();
        assert!(panel.is_blank());
        assert!(panel.data.borrow().tiles.is_empty());
        panel.rebuild();
        assert!(
            panel.data.borrow().tiles.is_empty(),
            "blank survives layout refresh"
        );
        assert_eq!(panel.data.borrow().personal.len(), 1);
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
    }

    #[test]
    #[ignore = "only own hidden off-screen window; synthetic source and target areas, no user apps"]
    fn native_launched_window_fills_entire_magic_place_after_confirmed_shrink() {
        let foreground = unsafe { GetForegroundWindow() };
        let panel = MagicPanel::new(
            Rect {
                left: -25000,
                top: -25000,
                right: -23000,
                bottom: -23800,
            },
            &[],
        )
        .unwrap();
        panel.show(false);
        let id = WindowId {
            hwnd: panel.hwnd as isize,
            pid: unsafe { GetCurrentProcessId() },
        };
        let area = Rect {
            left: -30000,
            top: -30000,
            right: -28800,
            bottom: -29200,
        };
        let place = Rect {
            left: -29800,
            top: -29900,
            right: -29400,
            bottom: -29300,
        };
        let before = visible_bounds(id).unwrap();
        let mut frame = access::FrameAccess::new();
        let (_, first) = position_launched(id, place, area, &mut frame).unwrap();
        assert_eq!((first.left, first.top), (before.left, before.top));
        assert_eq!(
            (first.width(), first.height()),
            (place.width(), place.height())
        );
        assert!(bounds_match(visible_bounds(id).unwrap(), first));
        let (_, final_target) = position_launched(id, place, area, &mut frame).unwrap();
        assert_eq!(final_target, place);
        assert!(bounds_match(visible_bounds(id).unwrap(), place));
        assert_eq!(
            position_launched(id, place, area, &mut frame),
            Some((false, place))
        );
        assert!(position_launched(
            WindowId {
                pid: id.pid + 1,
                ..id
            },
            place,
            area,
            &mut access::FrameAccess::new()
        )
        .is_none());
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
    }

    #[test]
    #[ignore = "only own off-screen UI and alpha shadow; no desktop capture, user input or activation"]
    fn native_magic_shadow_uses_printed_shape_and_never_intercepts_clicks() {
        let foreground = unsafe { GetForegroundWindow() };
        let started = Instant::now();
        let panel = MagicPanel::new(
            Rect {
                left: -25000,
                top: -25000,
                right: -21160,
                bottom: -22840,
            },
            &[],
        )
        .unwrap();
        let cold = started.elapsed();
        panel.data.borrow_mut().shadow_enabled = true;
        panel.refresh_shadow();
        let (hwnd, work) = {
            let d = panel.data.borrow();
            let shadow = d.shadow.borrow();
            (shadow.ready_for_test(), shadow.work_for_test())
        };
        let started = Instant::now();
        panel.refresh_shadow();
        assert_eq!(
            panel.data.borrow().shadow.borrow().work_for_test(),
            work,
            "cached show has no capture or build"
        );
        eprintln!(
            "shadow MagicBoard 3840x2160 cold_create_us={} cached_us={}",
            cold.as_micros(),
            started.elapsed().as_micros()
        );
        assert_ne!(unsafe { IsWindowVisible(hwnd) }, 0);
        assert_ne!(unsafe { window_style(hwnd, -20) } & 0x20, 0);
        assert_eq!(unsafe { SendMessageW(hwnd, 0x0084, 0, 0) }, -1);
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        unsafe {
            ShowWindow(panel.hwnd, 0);
        }
        assert_eq!(unsafe { IsWindowVisible(panel.hwnd) }, 0);
        panel.show(true);
        assert_ne!(
            unsafe { IsWindowVisible(panel.hwnd) },
            0,
            "shell hiding must not defeat the desired board visibility"
        );
        panel.show(false);
        assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
        drop(panel);
        assert_eq!(unsafe { IsWindow(hwnd) }, 0);
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
    }
}
