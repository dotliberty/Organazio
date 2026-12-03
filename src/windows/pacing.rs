//! Нативное ожидание кадра и сообщений. Не меняет режим монитора или системные таймеры.
use super::*;

#[repr(C)]
struct MonitorInfoEx {
    info: MonitorInfo,
    device: [u16; 32],
}

#[repr(C)]
#[derive(Default)]
struct DisplayMode {
    device: [u16; 32],
    specification: u16,
    driver: u16,
    size: u16,
    extra: u16,
    fields: u32,
    position: [i32; 2],
    orientation: u32,
    fixed_output: u32,
    color: i16,
    duplex: i16,
    y_resolution: i16,
    tt_option: i16,
    collate: i16,
    form: [u16; 32],
    log_pixels: u16,
    bits_per_pixel: u32,
    width: u32,
    height: u32,
    flags: u32,
    frequency: u32,
    remaining: [u32; 8],
}

#[link(name = "user32")]
extern "system" {
    fn EnumDisplaySettingsW(device: *const u16, mode: u32, settings: *mut DisplayMode) -> i32;
    fn MsgWaitForMultipleObjectsEx(
        count: u32,
        handles: *const Handle,
        milliseconds: u32,
        wake_mask: u32,
        flags: u32,
    ) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateWaitableTimerExW(
        attributes: *const c_void,
        name: *const u16,
        flags: u32,
        access: u32,
    ) -> Handle;
    fn SetWaitableTimer(
        timer: Handle,
        due: *const i64,
        period: i32,
        callback: *const c_void,
        argument: *const c_void,
        resume: i32,
    ) -> i32;
    fn CancelWaitableTimer(timer: Handle) -> i32;
}

pub(super) fn monitor_refresh_hz(monitor: isize) -> u32 {
    let mut info = MonitorInfoEx {
        info: MonitorInfo {
            size: size_of::<MonitorInfoEx>() as u32,
            monitor: Rect::default(),
            work: Rect::default(),
            flags: 0,
        },
        device: [0; 32],
    };
    let mut mode = DisplayMode {
        size: size_of::<DisplayMode>() as u16,
        ..DisplayMode::default()
    };
    // SAFETY: MONITORINFOEXW расширяет MONITORINFO; оба выходных буфера имеют размер ABI.
    let valid = unsafe {
        GetMonitorInfoW(monitor as Handle, (&mut info as *mut MonitorInfoEx).cast()) != 0
            && EnumDisplaySettingsW(info.device.as_ptr(), u32::MAX, &mut mode) != 0
    };
    if valid && (24..=1000).contains(&mode.frequency) {
        mode.frequency
    } else {
        eprintln!("Organazio: частота монитора недоступна, resize target=60 Hz");
        60
    }
}

pub(super) enum Wake {
    Message,
    Frame,
    Quit,
}

pub(super) struct FrameTimer {
    handle: Handle,
    armed: bool,
    pub high_resolution: bool,
}

impl FrameTimer {
    pub fn new() -> Result<Self, String> {
        // SAFETY: безымянный auto-reset timer, только MODIFY_STATE | SYNCHRONIZE.
        let mut handle = unsafe { CreateWaitableTimerExW(null(), null(), 2, 0x0010_0002) };
        let high_resolution = !handle.is_null();
        if handle.is_null() {
            // SAFETY: fallback для среды без high-resolution timer, не spin-wait.
            handle = unsafe { CreateWaitableTimerExW(null(), null(), 0, 0x0010_0002) };
        }
        if handle.is_null() {
            return Err(last_error("could not create frame timer"));
        }
        Ok(Self {
            handle,
            armed: false,
            high_resolution,
        })
    }

    pub fn wait_message(
        &mut self,
        msg: &mut Msg,
        remaining_ns: Option<u64>,
    ) -> Result<Wake, String> {
        let Some(remaining_ns) = remaining_ns else {
            self.cancel()?;
            // SAFETY: стандартное блокирующее ожидание в idle.
            return match unsafe { GetMessageW(msg, null_mut(), 0, 0) } {
                -1 => Err(last_error("message queue failed")),
                0 => Ok(Wake::Quit),
                _ => Ok(Wake::Message),
            };
        };
        if remaining_ns == 0 {
            return Ok(Wake::Frame);
        }
        // Отрицательное значение — относительный срок в 100 нс с округлением вверх.
        let ticks = remaining_ns.div_ceil(100).clamp(1, i64::MAX as u64) as i64;
        let due = -ticks;
        // SAFETY: одноразовый таймер, callback/APC не используется.
        if unsafe { SetWaitableTimer(self.handle, &due, 0, null(), null(), 0) } == 0 {
            return Err(last_error("could not arm frame timer"));
        }
        self.armed = true;
        // SAFETY: очередь и таймер ожидаются одним UI-потоком; INFINITE, QS_ALLINPUT,
        // MWMO_INPUTAVAILABLE. Сообщения COM/WinEvent продолжают обслуживаться.
        match unsafe { MsgWaitForMultipleObjectsEx(1, &self.handle, u32::MAX, 0x04ff, 0x0004) } {
            0 => {
                self.armed = false;
                Ok(Wake::Frame)
            }
            1 => {
                // SAFETY: PM_REMOVE; чужие очереди и HWND не затрагиваются.
                if unsafe { PeekMessageW(msg, null_mut(), 0, 0, 1) } == 0 {
                    return Ok(Wake::Frame);
                }
                if msg.message == 0x0012 {
                    Ok(Wake::Quit)
                } else {
                    Ok(Wake::Message)
                }
            }
            _ => Err(last_error("frame/message wait failed")),
        }
    }

    fn cancel(&mut self) -> Result<(), String> {
        if self.armed {
            // SAFETY: принадлежит только этому объекту; отмена не создаёт пробуждений.
            if unsafe { CancelWaitableTimer(self.handle) } == 0 {
                return Err(last_error("could not cancel frame timer"));
            }
            self.armed = false;
        }
        Ok(())
    }
}

impl Drop for FrameTimer {
    fn drop(&mut self) {
        let _ = self.cancel();
        // SAFETY: единственный владелец handle.
        unsafe { CloseHandle(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn thread_cpu_100ns() -> u64 {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetThreadTimes(
                thread: Handle,
                creation: *mut u32,
                exit: *mut u32,
                kernel: *mut u32,
                user: *mut u32,
            ) -> i32;
        }
        let (mut creation, mut exit, mut kernel, mut user) = ([0; 2], [0; 2], [0; 2], [0; 2]);
        // SAFETY: pseudo-handle текущего потока; четыре выходных FILETIME.
        assert_ne!(
            unsafe {
                GetThreadTimes(
                    -2isize as Handle,
                    creation.as_mut_ptr(),
                    exit.as_mut_ptr(),
                    kernel.as_mut_ptr(),
                    user.as_mut_ptr(),
                )
            },
            0
        );
        let decode = |t: [u32; 2]| u64::from(t[0]) | (u64::from(t[1]) << 32);
        decode(kernel) + decode(user)
    }

    #[test]
    fn display_mode_abi_matches_win32() {
        assert_eq!(size_of::<MonitorInfoEx>(), 104);
        assert_eq!(size_of::<DisplayMode>(), 220);
        assert_eq!(std::mem::offset_of!(DisplayMode, frequency), 184);
    }

    #[test]
    fn native_frame_timer_waits_messages_and_cancels_without_user_windows() {
        let mut timer = FrameTimer::new().unwrap();
        // SAFETY: только очередь текущего тестового потока.
        let mut msg: Msg = unsafe { std::mem::zeroed() };
        unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, 0) };
        assert!(unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_WAKE, 67, 0) } != 0);
        assert!(matches!(
            timer.wait_message(&mut msg, Some(1_000_000_000)).unwrap(),
            Wake::Message
        ));
        assert_eq!(msg.message, WM_WAKE);
        assert_eq!(msg.wparam, 67);
        timer.cancel().unwrap();
        assert!(!timer.armed);
        let start = Instant::now();
        assert!(matches!(
            timer.wait_message(&mut msg, Some(2_000_000)).unwrap(),
            Wake::Frame
        ));
        assert!(start.elapsed() >= Duration::from_millis(1));
        assert!(!timer.armed);
    }

    #[test]
    #[ignore = "read-only monitor mode and isolated scheduler timing; no user windows modified"]
    fn native_monitor_pacing_observes_cadence_without_a_busy_loop() {
        let mut point = Point::default();
        // SAFETY: только чтение расположения курсора и режима его монитора.
        assert_ne!(unsafe { GetCursorPos(&mut point) }, 0);
        let monitor = unsafe { MonitorFromPoint(point, 2) };
        assert!(!monitor.is_null());
        let hz = monitor_refresh_hz(monitor as isize);
        assert!((24..=1000).contains(&hz));
        let mut timer = FrameTimer::new().unwrap();
        // SAFETY: нулевая POD-структура; только сообщения тестового потока.
        let mut msg: Msg = unsafe { std::mem::zeroed() };
        for target in [hz, 144, 240] {
            let mut pacer = crate::model::pacing::FramePacer::new(target, 0);
            let cpu_before = thread_cpu_100ns();
            let start = Instant::now();
            let mut frames = 0;
            while start.elapsed() < Duration::from_millis(500) {
                let now = start.elapsed().as_nanos() as u64;
                if pacer.remaining(now) == 0 {
                    frames += 1;
                    pacer.complete(now, 0);
                }
                match timer
                    .wait_message(
                        &mut msg,
                        Some(pacer.remaining(start.elapsed().as_nanos() as u64)),
                    )
                    .unwrap()
                {
                    Wake::Message => unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    },
                    Wake::Frame => {}
                    Wake::Quit => panic!("unexpected WM_QUIT in isolated test"),
                }
            }
            let elapsed = start.elapsed().as_secs_f64();
            let cpu_ms = (thread_cpu_100ns() - cpu_before) as f64 / 10_000.0;
            let step_hz = f64::from(frames) / elapsed;
            println!(
                "monitor={hz} Hz, target={target}, scheduler={step_hz:.1} steps/s, frames={frames}, thread_cpu_ms={cpu_ms:.3}, high_resolution={}",
                timer.high_resolution
            );
            assert!(frames > 0);
            assert!(step_hz <= f64::from(target) * 1.1);
            timer.cancel().unwrap();
        }
    }

    #[test]
    #[ignore = "isolated callback queue test; no hook registration or user window changes"]
    fn native_location_events_coalesce_but_destroy_and_end_are_preserved() {
        let mut msg: Msg = unsafe { std::mem::zeroed() };
        // SAFETY: только очередь текущего потока, callback не разыменовывает fake HWND.
        unsafe {
            PeekMessageW(&mut msg, null_mut(), 0, 0, 0);
            THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
            for _ in 0..1000 {
                event_callback(null_mut(), 0x800b, 1isize as Hwnd, 0, 0, 0, 0);
            }
            event_callback(null_mut(), 0x8001, 1isize as Hwnd, 0, 0, 0, 0);
            event_callback(null_mut(), 0x000b, 1isize as Hwnd, 0, 0, 0, 0);
        }
        let mut events = Vec::new();
        while unsafe { PeekMessageW(&mut msg, null_mut(), WM_WAKE, WM_WAKE, 1) } != 0 {
            events.push(msg.wparam);
        }
        THREAD.store(0, Ordering::Relaxed);
        LOCATION_WAKE_PENDING.store(false, Ordering::Relaxed);
        assert_eq!(events, vec![0x800b, 0x8001, 0x000b]);
    }
}
