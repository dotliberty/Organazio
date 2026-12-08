//! Автоматические доски только на полностью свободных мониторах.
use super::*;

#[link(name = "user32")]
extern "system" {
    fn EnumDisplayMonitors(
        dc: Handle,
        clip: *const Rect,
        callback: unsafe extern "system" fn(Handle, Handle, *mut Rect, isize) -> i32,
        data: isize,
    ) -> i32;
}

fn monitors() -> Option<Vec<(isize, Rect)>> {
    struct Context {
        values: Vec<(isize, Rect)>,
        failed: bool,
    }
    unsafe extern "system" fn visit(monitor: Handle, _: Handle, _: *mut Rect, data: isize) -> i32 {
        // SAFETY: синхронное перечисление, только чтение рабочей области.
        let context = unsafe { &mut *(data as *mut Context) };
        if let Some(area) = monitor_area(monitor as isize) {
            context.values.push((monitor as isize, area));
        } else {
            context.failed = true;
        }
        1
    }
    let mut context = Context {
        values: Vec::new(),
        failed: false,
    };
    if unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            visit,
            (&mut context as *mut Context) as isize,
        )
    } == 0
        || context.failed
        || context.values.is_empty()
    {
        return None;
    }
    Some(context.values)
}

fn free_monitors(
    desktops: &DesktopManager,
    desktop: Guid,
    magic: &MagicPlaces,
) -> Option<Vec<(isize, Rect)>> {
    let mut free = monitors()?;
    for id in magic_apps::existing_windows().ok()? {
        if !observable(id.handle()) {
            continue;
        }
        if desktop::shell_surface(id.handle())? {
            continue;
        }
        match desktops.contains(id.handle()) {
            Some(false) => continue,
            Some(true) => {}
            None => return None,
        }
        let mut cloaked = 0u32;
        if unsafe { DwmGetWindowAttribute(id.handle(), 14, (&mut cloaked as *mut u32).cast(), 4) }
            < 0
        {
            return None;
        }
        if cloaked != 0 {
            continue;
        }
        let bounds = visible_bounds(id)?;
        free.retain(|(monitor, area)| {
            magic.empty_owns(desktop, *monitor, id) || !geometry::overlaps(*area, bounds)
        });
    }
    (desktops.current() == Some(desktop)).then_some(free)
}

pub(super) fn is_free(
    desktops: &DesktopManager,
    desktop: Guid,
    monitor: isize,
    magic: &MagicPlaces,
) -> Option<bool> {
    free_monitors(desktops, desktop, magic).map(|free| free.iter().any(|&(id, _)| id == monitor))
}

impl MagicPlaces {
    pub(super) fn empty_owns(&self, desktop: Guid, monitor: isize, id: WindowId) -> bool {
        self.places
            .get(&BoardKey::Empty(desktop, monitor))
            .is_some_and(|r| r.holds(id))
    }

    pub(super) fn sync_empty(
        &mut self,
        desktops: &DesktopManager,
        desktop: Guid,
    ) -> Option<BTreeSet<isize>> {
        let free = free_monitors(desktops, desktop, self)?;
        let monitors: BTreeSet<_> = free.iter().map(|(monitor, _)| *monitor).collect();
        self.places.retain(|key, r| {
            !matches!(key, BoardKey::Empty(id, _) if *id == desktop)
                || free
                    .iter()
                    .any(|&(monitor, area)| monitor == r.monitor && area == r.area)
        });
        for (monitor, area) in free {
            let key = BoardKey::Empty(desktop, monitor);
            if self.places.contains_key(&key) {
                continue;
            }
            self.ensure_catalog();
            match MagicPanel::new(area, &self.personal) {
                Ok(panel) => {
                    self.places.insert(
                        key,
                        Reservation {
                            desktop,
                            monitor,
                            area,
                            slot: area,
                            owner_rect: area,
                            place: area,
                            side: Direction::Right,
                            order: Vec::new(),
                            guest: None,
                            pending: None,
                            submitted: None,
                            panel,
                        },
                    );
                    eprintln!("Organazio: MagicBoard empty-monitor created monitor={monitor} area={area:?}");
                }
                Err(error) => eprintln!("Organazio: MagicBoard empty monitor: {error}"),
            }
        }
        Some(monitors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "read-only monitor enumeration; no desktop capture or user window changes"]
    fn native_empty_board_monitor_areas() {
        let monitors = monitors().unwrap();
        assert!(monitors
            .iter()
            .all(|(_, r)| r.width() > 0 && r.height() > 0));
    }
}
