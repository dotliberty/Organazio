use super::*;
const CAPTURE_WIDTH: i32 = 1200;
const CAPTURE_HEIGHT: i32 = 800;

#[test]
fn idle_hold_follows_participants_across_monitors_until_explicit_retry() {
    let mut state = State::new();
    let desktop = Guid::default();
    let other_desktop = Guid { a: 1, ..desktop };
    let active = WindowId { hwnd: 1, pid: 7 };
    let escaped = WindowId { hwnd: 2, pid: 7 };
    let other = WindowId { hwnd: 3, pid: 7 };
    state
        .boundary_blocks
        .insert((desktop, 10), [active, escaped].into_iter().collect());
    assert!(state.boundary_blocked(desktop, 10, &[other]));
    assert!(state.boundary_blocked(desktop, 20, &[escaped, other]));
    assert!(!state.boundary_blocked(desktop, 20, &[other]));
    assert!(!state.boundary_blocked(other_desktop, 10, &[escaped]));
    assert!(!state.boundary_blocked(desktop, 20, &[WindowId { pid: 8, ..escaped }]));
    assert!(!state.retry_boundary(other_desktop, 10, escaped));
    assert!(!state.retry_boundary(desktop, 20, other));
    assert!(state.retry_boundary(desktop, 20, escaped));
    assert!(!state.boundary_blocked(desktop, 10, &[active]));
    assert!(!state.boundary_blocked(desktop, 20, &[escaped]));
}

#[test]
fn resize_monitor_exception_is_only_for_active_size_change_not_neighbor_or_translation() {
    let area = Rect {
        left: 0,
        top: 0,
        right: 1200,
        bottom: 800,
    };
    let ids = [WindowId { hwnd: 1, pid: 7 }, WindowId { hwnd: 2, pid: 7 }];
    let initial = GridLayout::new(2);
    let cells = initial.cells(area, GAP);
    let snapshot = Snapshot {
        desktop: Guid::default(),
        windows: ids
            .iter()
            .map(|&id| Observed {
                id,
                monitor: 10,
                area,
            })
            .collect(),
        elevated: Vec::new(),
        inaccessible: Vec::new(),
    };
    let group = Group {
        order: ids.to_vec(),
        layout: initial.clone(),
    };
    let mut candidate = ResizeSession::new(
        snapshot.windows[0].clone(),
        snapshot.clone(),
        ids.to_vec(),
        initial,
        cells[0],
        cells.clone(),
        None,
    );
    let mut current = snapshot.clone();
    current.windows[0].monitor = 20;
    current.windows[0].area.top += 800;
    current.windows[0].area.bottom += 800;
    let stretched = Rect {
        bottom: cells[0].bottom + 1500,
        ..cells[0]
    };
    assert!(candidate.matches_resize(&current, &group, stretched));
    let translated = Rect {
        top: cells[0].top + 1500,
        bottom: cells[0].bottom + 1500,
        ..cells[0]
    };
    assert!(!candidate.matches_resize(&current, &group, translated));
    current.windows[1].monitor = 20;
    assert!(!candidate.matches_resize(&current, &group, stretched));
    current = snapshot.clone();
    current.desktop.a += 1;
    assert!(!candidate.matches_resize(&current, &group, stretched));
    // Определение resize опирается на реальный старт, не на ожидаемую ячейку.
    candidate.interaction_before = Rect {
        right: cells[0].right + 20,
        ..cells[0]
    };
    let same_actual_size = Rect {
        left: candidate.interaction_before.left + 100,
        right: candidate.interaction_before.right + 100,
        ..candidate.interaction_before
    };
    assert!(!candidate.active_is_resizing(same_actual_size));
}

#[repr(C)]
struct BoundaryWindowPos {
    hwnd: Hwnd,
    after: Hwnd,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    flags: u32,
}

static BOUNDARY_DYNAMIC_HWND: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);
static BOUNDARY_MIN_WIDTH: AtomicU32 = AtomicU32::new(480);
static BOUNDARY_MIN_HEIGHT: AtomicU32 = AtomicU32::new(360);

unsafe extern "system" fn boundary_test_proc(
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == 0x0046 {
        // SAFETY: WM_WINDOWPOSCHANGING предоставляет изменяемый WINDOWPOS.
        let position = unsafe { &mut *(lparam as *mut BoundaryWindowPos) };
        if position.flags & 0x0001 == 0 {
            let dynamic = BOUNDARY_DYNAMIC_HWND.load(Ordering::Acquire) == hwnd as isize;
            let width = if dynamic {
                BOUNDARY_MIN_WIDTH.load(Ordering::Relaxed) as i32
            } else {
                480
            };
            let height = if dynamic {
                BOUNDARY_MIN_HEIGHT.load(Ordering::Relaxed) as i32
            } else {
                360
            };
            position.width = position.width.max(width);
            position.height = position.height.max(height);
        }
        return 0;
    }
    // SAFETY: стандартная обработка сообщения собственного тестового окна.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[test]
#[ignore = "only own hidden TOOLWINDOW/NOACTIVATE windows; synthetic off-screen work area"]
fn native_resize_boundary_restores_and_continues_on_both_axes_without_activation() {
    struct OwnWindow(WindowId);
    impl Drop for OwnWindow {
        fn drop(&mut self) {
            // SAFETY: уничтожается только собственное тестовое окно.
            unsafe { DestroyWindow(self.0.handle()) };
        }
    }
    let name = wide("OrganazioBoundaryTest");
    // SAFETY: регистрация собственного класса и создание скрытых неактивируемых окон.
    let instance = unsafe { GetModuleHandleW(null()) };
    let class = WindowClass {
        style: 0,
        procedure: boundary_test_proc,
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: null_mut(),
        menu: null(),
        name: name.as_ptr(),
    };
    assert_ne!(unsafe { RegisterClassW(&class) }, 0);
    let area = Rect {
        left: -30000,
        top: -30000,
        right: -28000,
        bottom: -28800,
    };
    let create = || {
        let hwnd = unsafe {
            CreateWindowExW(
                0x08000080,
                name.as_ptr(),
                wide("").as_ptr(),
                0x80000000,
                area.left,
                area.top,
                600,
                400,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            )
        };
        assert!(!hwnd.is_null());
        OwnWindow(WindowId {
            hwnd: hwnd as isize,
            pid: unsafe { GetCurrentProcessId() },
        })
    };
    let active = create();
    let neighbor = create();
    struct ResetDynamic;
    impl Drop for ResetDynamic {
        fn drop(&mut self) {
            BOUNDARY_DYNAMIC_HWND.store(0, Ordering::Release);
        }
    }
    let _reset = ResetDynamic;
    let foreground = unsafe { GetForegroundWindow() };
    for vertical in [false, true] {
        BOUNDARY_DYNAMIC_HWND.store(0, Ordering::Release);
        let mut initial = GridLayout::new(2);
        if vertical {
            let top_half = Rect {
                left: area.left + GAP,
                top: area.top + GAP,
                right: area.right - GAP,
                bottom: area.top + 600 - GAP,
            };
            assert!(initial.promote(area, 0, Direction::Up, top_half, GAP));
        }
        let cells = initial.cells(area, GAP);
        let safe_input = cells[0];
        let mut failed = safe_input;
        if vertical {
            failed.bottom += 400;
        } else {
            failed.right += 800;
        }
        let mut session = ResizeSession::new(
            Observed {
                id: active.0,
                monitor: 0,
                area,
            },
            Snapshot {
                desktop: Guid::default(),
                windows: Vec::new(),
                elevated: Vec::new(),
                inaccessible: Vec::new(),
            },
            vec![active.0, neighbor.0],
            initial,
            cells[0],
            cells,
            None,
        );
        let mut frame = access::FrameAccess::new();
        for (&id, cell) in session.order.iter().zip(session.preview.iter().copied()) {
            assert!(position_with_access(id, cell, &mut frame).is_some());
        }
        assert!(position_with_access(active.0, failed, &mut frame).is_some());
        let failed_layout = session.layout_at(failed);
        let targets = failed_layout.cells(area, GAP);
        for (id, cell) in session.neighbor_updates(&targets) {
            if position_with_access(id, cell, &mut frame) == Some(true) {
                session.pending.push(id, cell, 0);
            }
        }
        session.submitted(failed_layout, Some(failed));
        let actual = visible_bounds(neighbor.0).unwrap();
        assert_ne!(
            contain_translation(area, actual),
            Containment::Inside,
            "принятый SetWindowPos не означает принятия размера"
        );
        session.observe_pending(1, visible_bounds);
        assert!(session.boundary_stop);
        let mut corrections = 0;
        session.protect_bounds(1, |id| {
            corrections += 1;
            contain_window_with_access(id, area, &mut frame)
        });
        assert!(!session.boundary_failed);
        assert_eq!(
            session.observe_pending(2, visible_bounds),
            PendingStatus::Ready
        );
        let safe = visible_bounds(neighbor.0).unwrap();
        assert_eq!(contain_translation(area, safe), Containment::Inside);
        assert_eq!(
            (safe.width(), safe.height()),
            (actual.width(), actual.height())
        );
        session.protect_bounds(3, |_| panic!("нет повторной команды"));
        assert_eq!(corrections, 1);
        assert!(position_with_access(active.0, safe_input, &mut frame).is_some());
        let restored = session
            .prepare_recovery(safe_input)
            .expect("сетка должна восстанавливаться");
        let restored_cells = restored.cells(area, GAP);
        for (id, cell) in session.neighbor_updates(&restored_cells) {
            if position_with_access(id, cell, &mut frame) == Some(true) {
                session.pending.push(id, cell, 4);
            }
        }
        session.submitted(restored, None);
        assert_eq!(
            session.observe_pending(5, visible_bounds),
            PendingStatus::Ready
        );
        assert!(!session.boundary_stop);
        for _ in 0..3 {
            let limited = session.layout_at(failed).cells(area, GAP);
            assert_eq!(limited, restored_cells);
            assert!(session.neighbor_updates(&limited).is_empty());
        }
        let mut allowed = safe_input;
        if vertical {
            allowed.bottom -= 100;
        } else {
            allowed.right -= 100;
        }
        assert!(position_with_access(active.0, allowed, &mut frame).is_some());
        let continued = session.layout_at(allowed);
        let continued_cells = continued.cells(area, GAP);
        assert_ne!(continued_cells, restored_cells);
        for (id, cell) in session.neighbor_updates(&continued_cells) {
            if position_with_access(id, cell, &mut frame) == Some(true) {
                session.pending.push(id, cell, 6);
            }
        }
        session.submitted(continued, Some(allowed));
        assert_eq!(
            session.observe_pending(7, visible_bounds),
            PendingStatus::Ready
        );
        // Минимум этого собственного соседа меняется: старая безопасная область уже недостаточна.
        BOUNDARY_MIN_WIDTH.store(
            if vertical {
                480
            } else {
                (continued_cells[1].width() - 20) as u32
            },
            Ordering::Relaxed,
        );
        BOUNDARY_MIN_HEIGHT.store(
            if vertical {
                (continued_cells[1].height() - 20) as u32
            } else {
                360
            },
            Ordering::Relaxed,
        );
        BOUNDARY_DYNAMIC_HWND.store(neighbor.0.hwnd, Ordering::Release);
        let mut second_failed = safe_input;
        if vertical {
            second_failed.bottom -= 20;
        } else {
            second_failed.right -= 20;
        }
        assert!(position_with_access(active.0, second_failed, &mut frame).is_some());
        let second_layout = session.layout_at(second_failed);
        let second_cells = second_layout.cells(area, GAP);
        for (id, cell) in session.neighbor_updates(&second_cells) {
            if position_with_access(id, cell, &mut frame) == Some(true) {
                session.pending.push(id, cell, 8);
            }
        }
        session.submitted(second_layout, Some(second_failed));
        session.observe_pending(9, visible_bounds);
        session.protect_bounds(9, |_| panic!("вторая translation не разрешена"));
        assert!(session.needs_rebase());
        assert!(!session.boundary_failed);
        assert!(position_with_access(active.0, allowed, &mut frame).is_some());
        let restore = session.prepare_recovery(allowed).unwrap();
        for (id, cell) in session.neighbor_updates(&continued_cells) {
            if position_with_access(id, cell, &mut frame) == Some(true) {
                session.pending.push(id, cell, 10);
            }
        }
        session.submitted(restore, None);
        assert_eq!(
            session.observe_pending(11, visible_bounds),
            PendingStatus::Ready
        );
        assert!(!session.boundary_stop);
        assert_eq!(corrections, 1, "бюджет translation не увеличен");
        assert_eq!(
            session.layout_at(second_failed).cells(area, GAP),
            continued_cells
        );
        let (finished, fallback) = session.final_layout(allowed, visible_bounds);
        assert!(!fallback);
        session.begin_final(fallback);
        for (&id, cell) in session.order.iter().zip(finished.cells(area, GAP)) {
            assert!(position_with_access(id, cell, &mut frame).is_some());
            assert_eq!(visible_bounds(id), Some(cell));
        }
        assert!(!session.blocks_on_cancel());
        let next_cells = finished.cells(area, GAP);
        let mut next = ResizeSession::new(
            Observed {
                id: active.0,
                monitor: 0,
                area,
            },
            session.snapshot.clone(),
            session.order.clone(),
            finished,
            next_cells[0],
            next_cells,
            None,
        );
        assert_ne!(next.layout_at(failed).cells(area, GAP), session.preview);
        // Guard проверяется на реальном собственном HWND: отказ размера не переносит его к краю.
        BOUNDARY_DYNAMIC_HWND.store(0, Ordering::Release);
        let current = Rect {
            left: area.left + GAP,
            top: area.top + GAP,
            right: area.left + GAP + 1000,
            bottom: area.top + GAP + 800,
        };
        assert!(position_with_access(neighbor.0, current, &mut frame).is_some());
        for accepted in [false, true] {
            assert!(position_with_access(neighbor.0, current, &mut frame).is_some());
            let mut target = current;
            if vertical {
                target.bottom = area.bottom - GAP;
                target.top = target.bottom - if accepted { 400 } else { 200 };
            } else {
                target.right = area.right - GAP;
                target.left = target.right - if accepted { 500 } else { 300 };
            }
            let (sent, step) =
                position_resize_with_access(neighbor.0, target, area, &mut frame).unwrap();
            assert!(sent);
            assert_ne!(step, target);
            let actual = visible_bounds(neighbor.0).unwrap();
            assert_eq!(
                crate::model::resize_bounds::contain_translation(area, actual),
                Containment::Inside
            );
            if accepted {
                assert_eq!(actual, step);
                let (_, final_step) =
                    position_resize_with_access(neighbor.0, target, area, &mut frame).unwrap();
                assert_eq!(final_step, target);
                assert_eq!(visible_bounds(neighbor.0), Some(target));
            } else {
                assert_ne!(actual, step);
                session.pending.push(neighbor.0, step, 0);
                assert_eq!(
                    session.observe_pending(300_000_000, visible_bounds),
                    PendingStatus::Stalled
                );
            }
        }
        // Уже вышедшее окно тоже допускает возврат; отказ уменьшения не оставляет его снаружи.
        let outside = if vertical {
            let delta = area.bottom + 100 - current.bottom;
            Rect {
                top: current.top + delta,
                bottom: current.bottom + delta,
                ..current
            }
        } else {
            let delta = area.right + 100 - current.right;
            Rect {
                left: current.left + delta,
                right: current.right + delta,
                ..current
            }
        };
        for accepted in [false, true] {
            assert!(position_with_access(neighbor.0, outside, &mut frame).is_some());
            assert_eq!(visible_bounds(neighbor.0), Some(outside));
            let mut target = current;
            if vertical {
                target.bottom = area.bottom - GAP;
                target.top = target.bottom - if accepted { 400 } else { 200 };
            } else {
                target.right = area.right - GAP;
                target.left = target.right - if accepted { 500 } else { 300 };
            }
            let (sent, step) =
                position_resize_with_access(neighbor.0, target, area, &mut frame).unwrap();
            assert!(sent);
            assert_ne!(step, target);
            let actual = visible_bounds(neighbor.0).unwrap();
            assert_eq!(contain_translation(area, actual), Containment::Inside);
            if accepted {
                assert_eq!(actual, step);
                let (_, final_step) =
                    position_resize_with_access(neighbor.0, target, area, &mut frame).unwrap();
                assert_eq!(final_step, target);
                assert_eq!(visible_bounds(neighbor.0), Some(target));
            } else {
                assert_ne!(actual, step);
            }
        }
        // Активный HWND: реальная SetWindowPos-коррекция и отдельное подтверждение.
        for accepted in [false, true] {
            assert!(position_with_access(active.0, current, &mut frame).is_some());
            let mut goal = current;
            if vertical {
                goal.top = goal.bottom - if accepted { 500 } else { 200 };
            } else {
                goal.left = goal.right - if accepted { 700 } else { 300 };
            }
            let sent =
                position_active_resize_with_access(active.0, goal, area, &mut frame).unwrap();
            assert!(sent);
            let mut active_ack = resize_active::ActiveResize::default();
            active_ack.submit(goal, 0);
            let actual = visible_bounds(active.0).unwrap();
            assert_eq!(contain_translation(area, actual), Containment::Inside);
            assert_eq!(
                active_ack.observe(actual, 300_000_000),
                if accepted {
                    PendingStatus::Ready
                } else {
                    PendingStatus::Stalled
                }
            );
            assert!(!active_ack.pending());
            assert_eq!(active_ack.disabled(), !accepted);
            if accepted {
                assert_eq!(actual, goal);
                assert_eq!(actual.bottom, current.bottom);
                assert_eq!(actual.right, current.right);
            }
        }
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        assert_eq!(unsafe { IsWindowVisible(neighbor.0.handle()) }, 0);
    }
}

#[test]
#[ignore = "read-only snapshot of current desktop; optionally requires ORGANAZIO_TEST_ELEVATED_PID"]
fn native_access_snapshot_excludes_higher_integrity_from_grid() {
    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            // SAFETY: освобождается только COM-инициализация этого тестового потока.
            unsafe { CoUninitialize() };
        }
    }
    // SAFETY: тестовый поток не создаёт и не переставляет рабочие окна.
    assert!(unsafe { CoInitializeEx(null(), 2) } >= 0);
    let _com = ComGuard;
    let desktops = DesktopManager::new().unwrap();
    let mut frame = access::FrameAccess::new();
    let current = snapshot_with_access(&desktops, &mut frame)
        .expect("нужен определённый текущий рабочий стол");
    let snapshot_queries = frame.queries();
    for window in &current.windows {
        assert!(frame.can_manage(window.id));
        assert!(!current.elevated.contains(&window.id));
        assert!(!current.inaccessible.iter().any(|&(id, _)| id == window.id));
    }
    assert_eq!(
        frame.queries(),
        snapshot_queries,
        "проверка участников уже проверенного снимка не перечитывает токены"
    );
    if let Ok(pid) = std::env::var("ORGANAZIO_TEST_ELEVATED_PID") {
        let pid: u32 = pid.parse().unwrap();
        assert!(current.elevated.iter().any(|id| id.pid == pid));
        assert!(current.windows.iter().all(|window| window.id.pid != pid));
    }
    let mut groups: BTreeMap<isize, Group> = BTreeMap::new();
    for window in &current.windows {
        groups
            .entry(window.monitor)
            .or_default()
            .order
            .push(window.id);
    }
    assert_eq!(
        groups
            .values()
            .map(|group| group.order.len())
            .sum::<usize>(),
        current.windows.len()
    );
    println!(
        "snapshot: managed={}, elevated={:?}, unknown={}",
        current.windows.len(),
        current.elevated,
        current.inaccessible.len()
    );
}

#[test]
#[ignore = "opt-in Z-order checks; only own off-screen tool windows are modified"]
fn native_four_layers_and_original_flags_restore_without_focus_or_geometry_changes() {
    struct TestWindow(WindowId);
    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: тест уничтожает только созданные им HWND.
            unsafe { DestroyWindow(self.0.handle()) };
        }
    }
    fn create(owner: Hwnd) -> TestWindow {
        // SAFETY: стандартный класс STATIC, без активации и вне видимой области.
        let hwnd = unsafe {
            CreateWindowExW(
                0x08000080, // NOACTIVATE | TOOLWINDOW: работающий менеджер их не трогает.
                wide("STATIC").as_ptr(),
                wide("Organazio native Z-order test").as_ptr(),
                0x10000000 | 0x00cf0000, // VISIBLE | OVERLAPPEDWINDOW
                -30000,
                -30000,
                240,
                160,
                owner,
                null_mut(),
                GetModuleHandleW(null()),
                null_mut(),
            )
        };
        assert!(!hwnd.is_null());
        TestWindow(WindowId {
            hwnd: hwnd as isize,
            // SAFETY: только чтение PID.
            pid: unsafe { GetCurrentProcessId() },
        })
    }
    let first = create(null_mut());
    let second = create(null_mut());
    let anchor = create(null_mut());
    let floating = create(null_mut());
    assert!(set_topmost(floating.0, true));
    {
        let mut frame = access::FrameAccess::new();
        let foreground = unsafe { GetForegroundWindow() };
        for id in [first.0, second.0, floating.0] {
            let bounds = visible_bounds(id).unwrap();
            assert_eq!(position_with_access(id, bounds, &mut frame), Some(false));
            let target = Rect {
                left: bounds.left + 8,
                right: bounds.right + 8,
                ..bounds
            };
            assert_eq!(position_with_access(id, target, &mut frame), Some(true));
            let mut pending = resize::PendingBatch::default();
            pending.push(id, target, 0);
            let started = Instant::now();
            loop {
                match pending.ready(started.elapsed().as_nanos() as u64, visible_bounds) {
                    PendingStatus::Ready => break,
                    PendingStatus::Waiting => {
                        std::thread::sleep(std::time::Duration::from_millis(1))
                    }
                    PendingStatus::Stalled | PendingStatus::Missing => {
                        panic!("own test window did not acknowledge accepted geometry");
                    }
                }
            }
        }
        assert_eq!(frame.queries(), 1, "один PID читается один раз на шаг");
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
    }
    let mut manager = layers::NativeLayers::default();
    let foreground = unsafe { GetForegroundWindow() };
    let mut anchor_bounds = Rect::default();
    unsafe { GetWindowRect(anchor.0.handle(), &mut anchor_bounds) };
    for selected in [first.0, second.0, floating.0, anchor.0, first.0] {
        let plan = crate::model::LayerPlan::new(
            &[anchor.0],
            &[floating.0],
            &[first.0, second.0],
            Some(selected),
        );
        let report = manager.apply(&plan, |id| id.pid == first.0.pid && id.live());
        assert_eq!(report.failed, 0, "{report:?}");
        assert!(report.verified, "{report:?}");
        assert!(plan.order_matches(&layers::z_order().unwrap()));
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        let mut bounds = Rect::default();
        unsafe { GetWindowRect(anchor.0.handle(), &mut bounds) };
        assert_eq!(bounds, anchor_bounds);
        assert_eq!(unsafe { window_style(anchor.0.handle(), -20) } & 8, 0);
    }
    let owned = create(first.0.handle());
    let plan = crate::model::LayerPlan::new(
        &[anchor.0],
        &[floating.0],
        &[first.0, second.0],
        Some(second.0),
    );
    assert!(!manager.apply(&plan, |_| true).verified);
    unsafe { ShowWindow(owned.0.handle(), 0) };
    assert!(set_topmost(owned.0, true));
    let nested = create(owned.0.handle());
    unsafe { ShowWindow(nested.0.handle(), 0) };
    assert!(set_topmost(nested.0, true));
    assert!(manager.apply(&plan, |_| true).verified);
    assert_eq!(unsafe { IsWindowVisible(owned.0.handle()) }, 0);
    // PseudoConsoleWindow у Windows Terminal видим по флагу, но имеет нулевой размер.
    let zero = unsafe {
        CreateWindowExW(
            0x08000080,
            wide("STATIC").as_ptr(),
            wide("Organazio zero-size service window").as_ptr(),
            0x90000000, // VISIBLE | POPUP
            -30000,
            -30000,
            0,
            0,
            first.0.handle(),
            null_mut(),
            GetModuleHandleW(null()),
            null_mut(),
        )
    };
    assert!(!zero.is_null());
    let _zero = TestWindow(WindowId {
        hwnd: zero as isize,
        pid: first.0.pid,
    });
    assert_ne!(unsafe { IsWindowVisible(zero) }, 0);
    assert!(manager.apply(&plan, |_| true).verified);
    assert!(manager.remember(WindowId { pid: 0, ..second.0 }).is_err());
    manager.restore();
    assert_ne!(unsafe { window_style(floating.0.handle(), -20) } & 8, 0);
    assert_ne!(unsafe { window_style(owned.0.handle(), -20) } & 8, 0);
    assert_ne!(unsafe { window_style(nested.0.handle(), -20) } & 8, 0);
    assert_eq!(unsafe { window_style(first.0.handle(), -20) } & 8, 0);
    assert_eq!(unsafe { window_style(second.0.handle(), -20) } & 8, 0);
    let stale = second.0;
    drop(second);
    assert!(manager.remember(stale).is_err());
    assert_eq!(unsafe { GetForegroundWindow() }, foreground);
}

#[test]
fn resize_start_ignores_queued_location_dirtiness_but_not_changed_context() {
    let current = Snapshot {
        desktop: Guid::default(),
        windows: Vec::new(),
        elevated: Vec::new(),
        inaccessible: Vec::new(),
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
fn resize_invalidates_on_membership_and_state_not_every_location_or_focus_event() {
    for event in [0x8000, 0x8001, 0x8002, 0x8003, 0x800a, 0x0016, 0x0017] {
        assert!(resize_context_event(event));
    }
    for event in [3, 0x800b, 0x000a, 0x000b] {
        assert!(!resize_context_event(event));
    }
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
    let mut session = ResizeSession::new(
        Observed {
            id,
            monitor: 10,
            area,
        },
        Snapshot {
            desktop: Guid::default(),
            windows: Vec::new(),
            elevated: Vec::new(),
            inaccessible: Vec::new(),
        },
        (1..=4).map(|hwnd| WindowId { hwnd, pid: 7 }).collect(),
        initial.clone(),
        before,
        initial.cells(area, GAP),
        None,
    );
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
fn column_boundary_preview_stays_local_past_old_promotion_threshold_and_is_reversible() {
    let area = Rect {
        left: 0,
        top: 0,
        right: 1200,
        bottom: 800,
    };
    let initial = GridLayout::new(4);
    let cells = initial.cells(area, GAP);
    let order: Vec<_> = (1..=4).map(|hwnd| WindowId { hwnd, pid: 7 }).collect();
    let mut session = ResizeSession::new(
        Observed {
            id: order[0],
            monitor: 10,
            area,
        },
        Snapshot {
            desktop: Guid::default(),
            windows: Vec::new(),
            elevated: Vec::new(),
            inaccessible: Vec::new(),
        },
        order.clone(),
        initial.clone(),
        cells[0],
        cells.clone(),
        None,
    );
    for bottom in [450, 700, 500] {
        let after = Rect { bottom, ..cells[0] };
        let layout = session.layout_at(after);
        let preview = layout.cells(area, GAP);
        assert_eq!(preview[0], after);
        assert_eq!(preview[1], cells[1]);
        assert_eq!(preview[3], cells[3]);
        assert_eq!(session.promotion, None);
        assert_eq!(
            session.neighbor_updates(&preview),
            vec![(order[2], preview[2])]
        );
        assert_eq!(layout, session.layout_at(after));
        session.preview = preview;
    }
    let restored = session.layout_at(cells[0]);
    assert_eq!(restored, initial);
    assert_eq!(
        session.neighbor_updates(&restored.cells(area, GAP)),
        vec![(order[2], cells[2])]
    );
    assert_eq!(session.initial, initial);
    assert_eq!(session.order, order);
}

#[test]
fn vertical_boundary_preview_stays_local_past_old_threshold_and_is_reversible() {
    let area = Rect {
        left: 0,
        top: 0,
        right: 1200,
        bottom: 800,
    };
    let initial = GridLayout::new(4);
    let cells = initial.cells(area, GAP);
    let order: Vec<_> = (1..=4).map(|hwnd| WindowId { hwnd, pid: 7 }).collect();
    let mut session = ResizeSession::new(
        Observed {
            id: order[0],
            monitor: 10,
            area,
        },
        Snapshot {
            desktop: Guid::default(),
            windows: Vec::new(),
            elevated: Vec::new(),
            inaccessible: Vec::new(),
        },
        order.clone(),
        initial.clone(),
        cells[0],
        cells.clone(),
        None,
    );
    for right in [700, 1000, 800] {
        let after = Rect { right, ..cells[0] };
        let layout = session.layout_at(after);
        let preview = layout.cells(area, GAP);
        assert_eq!(preview[0], after);
        assert_eq!(preview[2], cells[2]);
        assert_eq!(preview[3], cells[3]);
        assert_eq!(session.promotion, None);
        assert_eq!(
            session.neighbor_updates(&preview),
            vec![(order[1], preview[1])]
        );
        assert_eq!(layout, session.layout_at(after));
        session.preview = preview;
    }
    let restored = session.layout_at(cells[0]);
    assert_eq!(restored, initial);
    assert_eq!(
        session.neighbor_updates(&restored.cells(area, GAP)),
        vec![(order[1], cells[1])]
    );
    assert_eq!(session.initial, initial);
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
    let mut session = ResizeSession::new(
        Observed {
            id: order[1],
            monitor: 10,
            area,
        },
        Snapshot {
            desktop: Guid::default(),
            windows: Vec::new(),
            elevated: Vec::new(),
            inaccessible: Vec::new(),
        },
        order.clone(),
        initial.clone(),
        before,
        initial.cells(area, GAP),
        None,
    );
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
        elevated: Vec::new(),
        inaccessible: Vec::new(),
    };
    let candidate = ResizeSession::new(
        Observed {
            id,
            monitor: 10,
            area,
        },
        current.clone(),
        vec![id],
        GridLayout::new(1),
        area,
        vec![area],
        None,
    );
    let mut group = Group::default();
    group.reconcile(&[id]);
    assert!(candidate.matches(&current, &group));
    let mut other = current.clone();
    other.desktop.a = 2;
    assert!(!candidate.matches(&other, &group));
    other = current.clone();
    other.windows[0].monitor = 11;
    assert!(!candidate.matches(&other, &group));
    let stretched = Rect {
        bottom: area.bottom + 500,
        ..area
    };
    assert!(
        candidate.matches_resize(&other, &group, stretched),
        "центр растягиваемого активного окна не означает перенос"
    );
    let translated = Rect {
        top: area.top + 500,
        bottom: area.bottom + 500,
        ..area
    };
    assert!(
        !candidate.matches_resize(&other, &group, translated),
        "обычный перенос по-прежнему меняет монитор"
    );
    other = current.clone();
    other.windows[0].area.right += 1;
    assert!(!candidate.matches(&other, &group));
    assert!(!candidate.matches_resize(&other, &group, stretched));
    other = current.clone();
    other.windows[0].id.pid = 8;
    assert!(!candidate.matches(&other, &group));
    assert!(!candidate.matches_resize(&other, &group, stretched));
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

pub(super) struct Capture {
    dc: Handle,
    bitmap: Handle,
    old: Handle,
    width: i32,
    height: i32,
}
impl Capture {
    pub(super) fn owned(dc: Handle, bitmap: Handle, old: Handle, width: i32, height: i32) -> Self {
        Self {
            dc,
            bitmap,
            old,
            width,
            height,
        }
    }

    pub(super) fn export(&self, name: &str) {
        let Some(directory) = std::env::var_os("ORGANAZIO_TEST_ARTIFACTS") else {
            return;
        };
        let stride = (self.width as usize * 3).div_ceil(4) * 4;
        let mut pixels = vec![0u8; stride * self.height as usize];
        let mut info = [0u32; 10];
        info[0] = 40;
        info[1] = self.width as u32;
        info[2] = self.height as u32;
        info[3] = 1 | (24 << 16);
        info[5] = pixels.len() as u32;
        // SAFETY: deselect the owned bitmap before reading its 24-bit DIB.
        unsafe {
            SelectObject(self.dc, self.old);
            let lines = GetDIBits(
                self.dc,
                self.bitmap,
                0,
                self.height as u32,
                pixels.as_mut_ptr().cast(),
                info.as_mut_ptr().cast(),
                0,
            );
            SelectObject(self.dc, self.bitmap);
            assert_eq!(lines, self.height);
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
            state.layers.remember(id).unwrap();
            state.floating.insert(id);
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
        let capture = Capture::owned(
            dc,
            bitmap,
            SelectObject(dc, bitmap),
            CAPTURE_WIDTH,
            CAPTURE_HEIGHT,
        );
        assert_eq!(
            window_style(panel.children[2], -16) & 0x1f,
            0x0d,
            "keys title is owner-drawn, not a system-font STATIC"
        );
        for language in [Language::Russian, Language::English] {
            panel.populate(language, 96).unwrap();
            let colors = Palette::for_theme(Theme::Dark, Palette::default());
            panel.apply_theme(Theme::Dark, colors).unwrap();
            let mut label = [0u16; 32];
            let length = GetWindowTextW(panel.children[2], label.as_mut_ptr(), 32) as usize;
            assert_eq!(
                String::from_utf16_lossy(&label[..length]),
                language.text("Keys", "Клавиши")
            );
            let item = DrawItem {
                control_type: 5,
                control_id: (STATIC_ID + 2) as u32,
                item_id: 0,
                action: 1,
                state: 0,
                hwnd: panel.children[2],
                dc,
                rect: Rect {
                    left: 0,
                    top: 0,
                    right: 240,
                    bottom: 44,
                },
                data: 0,
            };
            assert_eq!(
                SendMessageW(
                    panel.hwnd,
                    0x002b,
                    STATIC_ID + 2,
                    (&item as *const DrawItem) as isize
                ),
                1
            );
            let glyphs: &[[u8; 7]] = if language == Language::Russian {
                &crate::theme::KEYS_RU
            } else {
                &crate::theme::KEYS_EN
            };
            let dpi = GetDpiForWindow(panel.children[2]).max(96) as i32;
            let stroke = (dpi / 96).max(1);
            let cx = (7 * dpi / 96)
                .min((240 - 2 * stroke) / (glyphs.len() as i32 * 6 - 1))
                .max(1);
            let cy = (6 * dpi / 96).min((44 - 2 * stroke) / 7).max(1);
            let expected = glyphs
                .iter()
                .flatten()
                .map(|row| row.count_ones() as usize)
                .sum::<usize>()
                * (cx * cy) as usize;
            let ink = (0..44)
                .flat_map(|y| (0..240).map(move |x| (x, y)))
                .filter(|&(x, y)| GetPixel(dc, x, y) == colors.text)
                .count();
            assert_eq!(
                ink, expected,
                "title uses exact block glyphs without system font substitution"
            );
            capture.export(&format!("keys-title-{language:?}.bmp"));
        }
        for dpi in [96, 144, 192] {
            let rect = Rect {
                left: 0,
                top: 0,
                right: 360 * dpi / 96,
                bottom: 72 * dpi / 96,
            };
            SetDCBrushColor(dc, crate::theme::rgb(1, 2, 3));
            FillRect(dc, &rect, GetStockObject(18));
            assert_eq!(
                WORDMARK.len() as i32 * 5 - 1,
                crate::model::brand::WORDMARK_COLUMNS
            );
            let metrics = paint_bitmap_word(dc, rect, dpi as u32, 0xdddddd, &WORDMARK, 4);
            let badge =
                crate::model::brand::pi_overlay(metrics, crate::model::brand::WORDMARK_COLUMNS);
            assert!(
                (metrics.left * 2 + crate::model::brand::WORDMARK_COLUMNS * metrics.cx
                    - (rect.left + rect.right))
                    .abs()
                    <= 1,
                "word is centered by its own width; PI has no reserved columns"
            );
            let original: Vec<_> = (0..rect.bottom)
                .flat_map(|y| (0..rect.right).map(move |x| GetPixel(dc, x, y)))
                .collect();
            paint_wordmark(dc, rect, dpi as u32, 0xdddddd);
            let loop_ink = (badge.top..badge.bottom)
                .flat_map(|y| (badge.left + badge.width() / 2..badge.right).map(move |x| (x, y)))
                .filter(|&(x, y)| GetPixel(dc, x, y) == 0xffffff)
                .count();
            assert!(
                loop_ink > 2,
                "new PI drawing includes the right-hand loop from the owner's sketch"
            );
            for x in [60, 65, 70, 75, 80] {
                for y in [35, 45, 55, 65, 75] {
                    let color = GetPixel(
                        dc,
                        badge.left + badge.width() * x / 100,
                        badge.top + badge.height() * y / 100,
                    );
                    assert!(
                        color == crate::theme::rgb(0, 76, 255) || color == 0xffffff,
                        "badge interior is filled blue or white ink, never a transparent hole"
                    );
                }
            }
            for y in 0..rect.bottom {
                for x in 0..rect.right {
                    if x < badge.left || x >= badge.right || y < badge.top || y >= badge.bottom {
                        assert_eq!(GetPixel(dc,x,y), original[(y * rect.right + x) as usize],
                            "PI overlay must not shift, resize or repaint the letters outside its own bounds");
                    }
                }
            }
            capture.export(&format!("wordmark-overlay-{dpi}.bmp"));
        }
        for mode in [Theme::Light, Theme::Dark] {
            let startup = StartupWindow::create(false).unwrap();
            let colors = Palette::for_theme(mode, Palette::default());
            startup.apply_theme(mode, colors).unwrap();
            let prepared = startup.theme.shadow.borrow().ready_for_test();
            assert_eq!(
                IsWindowVisible(prepared),
                0,
                "startup shadow is ready while root is still hidden"
            );
            SendMessageW(startup.hwnd, 0x0317, dc as usize, 0x001e);
            assert_eq!(GetPixel(dc, 6, 6), colors.transparency_key());
            let ink = (0..112)
                .flat_map(|y| (0..420).map(move |x| (x, y)))
                .filter(|&(x, y)| GetPixel(dc, x, y) == colors.text)
                .count();
            assert!(ink > 500, "startup wordmark must render");
            let stroke = (0..112)
                .flat_map(|y| (0..210).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    GetPixel(dc, x, y) == if mode == Theme::Light { 0xffffff } else { 0 }
                })
                .count();
            assert_eq!(
                stroke, 0,
                "letters have no hard outline; the separate PI sign deliberately uses white"
            );
            let blue = (0..112)
                .flat_map(|y| (0..420).map(move |x| (x, y)))
                .filter(|&(x, y)| GetPixel(dc, x, y) == crate::theme::rgb(0, 76, 255))
                .count();
            assert!(
                blue > 20,
                "shared wordmark includes the owner's blue PI sign"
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
            assert_eq!(
                (heading.width(), heading.height()),
                (360 * dpi / 96, 72 * dpi / 96),
                "main menu and keys page keep the same physical wordmark size at the same DPI"
            );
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
                if mode != Theme::System {
                    let prepared = panel
                        .theme
                        .as_ref()
                        .unwrap()
                        .shadow
                        .borrow()
                        .ready_for_test();
                    assert_eq!(
                        IsWindowVisible(prepared),
                        0,
                        "page shadow is ready before first show"
                    );
                }
                let transparent = page == Page::Home;
                assert_eq!(window_style(panel.hwnd, -20) & 0x80000 != 0, transparent);
                assert_eq!(window_style(panel.hwnd, -16) & 0x00800000 == 0, transparent);
                if transparent {
                    let (mut color, mut alpha, mut flags) = (0, 0, 0);
                    assert_ne!(
                        GetLayeredWindowAttributes(panel.hwnd, &mut color, &mut alpha, &mut flags),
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
                        GetPixel(dc, tile.left - root.left + 12, tile.top - root.top + 12),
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
            Action::TogglePause.menu_label(Language::from_langid(GetUserDefaultUILanguage()), true)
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
