//! Четыре слоя: активное → повышенные → floating → grid, без смены фокуса.
use super::*;
use crate::model::{LayerPlan, LayerPolicy};

pub(super) fn z_order() -> Option<Vec<WindowId>> {
    unsafe extern "system" fn collect(hwnd: Hwnd, data: isize) -> i32 {
        // SAFETY: синхронное перечисление заимствует наш Vec.
        let windows = unsafe { &mut *(data as *mut Vec<WindowId>) };
        let mut pid = 0;
        if unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } != 0 {
            windows.push(WindowId {
                hwnd: hwnd as isize,
                pid,
            });
        }
        1
    }
    let mut windows = Vec::new();
    // SAFETY: Vec живёт дольше callback.
    (unsafe { EnumWindows(collect, (&mut windows as *mut Vec<WindowId>) as isize) } != 0)
        .then_some(windows)
}

fn family(root: WindowId, order: &[WindowId]) -> Vec<WindowId> {
    let mut result = vec![root];
    loop {
        let count = result.len();
        for &id in order {
            // SAFETY: чтение владельца; результат используется только как идентификатор.
            if !result.contains(&id)
                && result
                    .iter()
                    .any(|owner| unsafe { GetWindow(id.handle(), 4) } == owner.handle())
            {
                result.push(id);
            }
        }
        if count == result.len() {
            return result;
        }
    }
}

fn topmost(id: WindowId) -> bool {
    // SAFETY: только чтение extended style.
    unsafe { window_style(id.handle(), -20) & 8 != 0 }
}

fn position_layer(id: WindowId, after: Hwnd) -> Result<(), String> {
    if !access::can_manage(id) {
        return Err("нет подтверждённого доступа к окну".into());
    }
    let mut before = Rect::default();
    let mut after_bounds = Rect::default();
    // SAFETY: передаём проверенный HWND; геометрия, видимость и активация не меняются.
    unsafe {
        let foreground = GetForegroundWindow();
        if GetWindowRect(id.handle(), &mut before) == 0 {
            return Err(last_error("границы перед сменой слоя"));
        }
        if SetWindowPos(id.handle(), after, 0, 0, 0, 0, 0x0213) == 0 {
            return Err(last_error("смена слоя"));
        }
        if GetWindowRect(id.handle(), &mut after_bounds) == 0
            || before != after_bounds
            || GetForegroundWindow() != foreground
        {
            return Err("во время смены слоя изменились геометрия или foreground".into());
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
pub(super) struct LayerReport {
    pub accepted: usize,
    pub failed: usize,
    pub verified: bool,
}

#[derive(Default)]
pub(super) struct NativeLayers {
    policy: LayerPolicy<Guid, WindowId>,
    originals: BTreeMap<WindowId, bool>,
    sequence: u64,
}

impl NativeLayers {
    pub(super) fn reset(&mut self) {
        self.policy.reset();
    }

    pub(super) fn forget(&mut self, hwnd: isize) {
        self.originals.retain(|id, _| id.hwnd != hwnd);
        self.policy.forget(|id| id.hwnd == hwnd);
    }

    pub(super) fn remember(&mut self, id: WindowId) -> Result<(), String> {
        let order = z_order().ok_or("не удалось прочитать Z-порядок")?;
        let family = family(id, &order);
        if family.iter().any(|id| !access::can_manage(*id)) {
            return Err("недоступное окно в связанном семействе".into());
        }
        // Сначала собираем все значения: собственная операция не становится baseline.
        for member in family {
            self.originals
                .entry(member)
                .or_insert_with(|| topmost(member));
        }
        Ok(())
    }

    fn prepare(
        &mut self,
        id: WindowId,
        plan: &LayerPlan<WindowId>,
        order: &[WindowId],
    ) -> Result<(), String> {
        // SAFETY: чтение состояния доступного top-level HWND.
        unsafe {
            if !id.live()
                || IsWindowVisible(id.handle()) == 0
                || IsIconic(id.handle()) != 0
                || IsZoomed(id.handle()) != 0
                || !tile_style(id.handle())
            {
                return Err("окно больше не подходит для управления".into());
            }
        }
        let family = family(id, order);
        for &member in &family {
            if plan.elevated.contains(&member) || !access::can_manage(member) {
                return Err("повышенное или недоступное связанное окно".into());
            }
            if member != id {
                // Нельзя опустить root активного диалога или затронуть видимую поверхность.
                if plan.foreground == Some(member) {
                    return Err("активен связанный диалог".into());
                }
                let mut bounds = Rect::default();
                // SAFETY: только чтение; скрытые IME и zero-size proxy допустимы.
                unsafe {
                    if IsWindowVisible(member.handle()) != 0
                        && (GetWindowRect(member.handle(), &mut bounds) == 0
                            || (bounds.width() > 0 && bounds.height() > 0))
                    {
                        return Err("видимое связанное окно требует отдельного управления".into());
                    }
                }
            }
        }
        self.remember(id)
    }

    /// Validate вызывается перед каждой операцией; в приложении проверяет desktop/foreground.
    pub(super) fn apply(
        &mut self,
        plan: &LayerPlan<WindowId>,
        mut validate: impl FnMut(WindowId) -> bool,
    ) -> LayerReport {
        let mut report = LayerReport::default();
        let Some(order) = z_order() else {
            report.failed = 1;
            return report;
        };
        let mut targets = plan.lower_order(&order);
        if let Some(active) = plan.active {
            targets.push(active);
        }
        let mut prepared = Vec::new();
        // Все исходные флаги фиксируются до изменения первого root.
        for &id in &targets {
            if !validate(id) {
                report.failed += 1;
                continue;
            }
            match self.prepare(id, plan, &order) {
                Ok(()) => prepared.push(id),
                Err(error) => {
                    report.failed += 1;
                    eprintln!("Organazio: слои: PID {} HWND {}: {error}", id.pid, id.hwnd);
                }
            }
        }
        let foreground = unsafe { GetForegroundWindow() };
        for &id in &targets {
            if !prepared.contains(&id) {
                continue;
            }
            if unsafe { GetForegroundWindow() } != foreground || !validate(id) {
                report.failed += 1;
                break;
            }
            let after = if plan.active == Some(id) {
                -1isize as Hwnd // Выбранное — исключение даже над elevated topmost.
            } else {
                1isize as Hwnd // Снимает назначенный topmost и опускает неактивное окно.
            };
            match position_layer(id, after) {
                Ok(()) => report.accepted += 1,
                Err(error) => {
                    report.failed += 1;
                    eprintln!("Organazio: слои: PID {} HWND {}: {error}", id.pid, id.hwnd);
                }
            }
        }
        if let Some(after) = z_order() {
            report.verified = report.failed == 0
                && plan.order_matches(&after)
                && targets
                    .iter()
                    .all(|id| topmost(*id) == (Some(*id) == plan.active))
                && unsafe { GetForegroundWindow() } == foreground;
        }
        report
    }

    pub(super) fn refresh(
        &mut self,
        desktops: &DesktopManager,
        current: &Snapshot,
        floating: &BTreeSet<WindowId>,
    ) {
        let hwnd = unsafe { GetForegroundWindow() };
        let mut pid = 0;
        if hwnd.is_null() || unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0 {
            return;
        }
        let foreground = WindowId {
            hwnd: hwnd as isize,
            pid,
        };
        let (floating, tiled): (Vec<_>, Vec<_>) = current
            .windows
            .iter()
            .map(|w| w.id)
            .partition(|id| floating.contains(id));
        let plan = LayerPlan::new(&current.elevated, &floating, &tiled, Some(foreground));
        if !self.policy.observe(current.desktop, plan.clone()) {
            return;
        }
        self.originals.retain(|id, _| id.live());
        let report = self.apply(&plan, |id| {
            (unsafe { GetForegroundWindow() }) == hwnd
                && desktops.current() == Some(current.desktop)
                && desktops.contains(id.handle()) == Some(true)
                && desktops.desktop(id.handle()) == Some(current.desktop)
        });
        self.sequence += 1;
        eprintln!(
            "Organazio: слои #{} desktop={:?} foreground={foreground:?}: {report:?}",
            self.sequence, current.desktop
        );
        for window in &current.windows {
            eprintln!(
                "Organazio: слой HWND={} PID={} monitor={} work={:?} bounds={:?} role={}",
                window.id.hwnd,
                window.id.pid,
                window.monitor,
                window.area,
                visible_bounds(window.id),
                if plan.active == Some(window.id) {
                    "active"
                } else if floating.contains(&window.id) {
                    "floating"
                } else {
                    "grid"
                }
            );
        }
        for id in &current.elevated {
            eprintln!(
                "Organazio: слой elevated={id:?} bounds={:?}",
                visible_bounds(*id)
            );
        }
    }

    pub(super) fn restore(&mut self) {
        let originals: Vec<_> = self
            .originals
            .iter()
            .map(|(&id, &value)| (id, value))
            .collect();
        // Демотирование owner может затронуть owned: затем возвращаем все исходные true.
        for &(id, _) in &originals {
            if id.live() && position_layer(id, -2isize as Hwnd).is_err() {
                eprintln!(
                    "Organazio: не удалось снять временный слой HWND {}",
                    id.hwnd
                );
            }
        }
        for &(id, original) in &originals {
            if original && id.live() && position_layer(id, -1isize as Hwnd).is_err() {
                eprintln!(
                    "Organazio: не удалось вернуть исходный topmost HWND {}",
                    id.hwnd
                );
            }
        }
        self.originals
            .retain(|id, original| id.live() && topmost(*id) != *original);
        self.reset();
    }
}

impl Drop for NativeLayers {
    fn drop(&mut self) {
        self.restore();
    }
}
