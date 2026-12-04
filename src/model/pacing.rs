//! Чистые сроки кадров: без таймеров ОС, очередей догоняющих кадров и busy-loop.

const SECOND_NS: u64 = 1_000_000_000;

pub fn parse_diagnostic_hz(value: Option<&str>) -> Result<Option<u32>, &'static str> {
    match value {
        None => Ok(None),
        Some("60") => Ok(Some(60)),
        Some("45") => Ok(Some(45)),
        Some("30") => Ok(Some(30)),
        _ => Err("ORGANAZIO_RESIZE_COMMAND_HZ: допустимы только 60, 45 или 30"),
    }
}

pub fn diagnostic_target_hz(monitor_hz: u32, cap: Option<u32>) -> u32 {
    let monitor_hz = if (24..=1000).contains(&monitor_hz) {
        monitor_hz
    } else {
        60
    };
    cap.map_or(monitor_hz, |cap| monitor_hz.min(cap))
}

pub fn refresh_period_ns(hz: u32) -> u64 {
    let hz = diagnostic_target_hz(hz, None);
    SECOND_NS / u64::from(hz)
}

pub struct FramePacer {
    target_ns: u64,
    period_ns: u64,
    next_ns: u64,
    work_average_ns: u64,
}

impl FramePacer {
    pub fn new(hz: u32, now_ns: u64) -> Self {
        let period = refresh_period_ns(hz);
        Self {
            target_ns: period,
            period_ns: period,
            next_ns: now_ns.saturating_add(period),
            work_average_ns: 0,
        }
    }

    pub fn remaining(&self, now_ns: u64) -> u64 {
        self.next_ns.saturating_sub(now_ns)
    }

    pub fn period_ns(&self) -> u64 {
        self.period_ns
    }

    /// Стоимость шага целится не более чем в четверть периода одного ядра.
    /// Это обратная связь, а не гарантия CPU или скорости чужого приложения.
    pub fn complete(&mut self, now_ns: u64, work_ns: u64) -> u64 {
        let missed = now_ns.saturating_sub(self.next_ns) / self.period_ns;
        self.work_average_ns =
            ((u128::from(self.work_average_ns) * 7 + u128::from(work_ns)) / 8) as u64;
        self.period_ns = self
            .work_average_ns
            .saturating_mul(4)
            .clamp(self.target_ns, 100_000_000);
        let next = self.next_ns.saturating_add(self.period_ns);
        self.next_ns = if next > now_ns {
            next
        } else {
            now_ns.saturating_add(self.period_ns)
        };
        missed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_cap_is_explicit_and_never_raises_monitor_frequency() {
        assert_eq!(parse_diagnostic_hz(None), Ok(None));
        for cap in [30, 45, 60] {
            assert_eq!(parse_diagnostic_hz(Some(&cap.to_string())), Ok(Some(cap)));
            assert_eq!(diagnostic_target_hz(144, Some(cap)), cap);
        }
        for invalid in ["", "0", "59", "144", " 45", "45 ", "045", "off"] {
            assert!(parse_diagnostic_hz(Some(invalid)).is_err());
        }
        assert_eq!(diagnostic_target_hz(59, Some(60)), 59);
        assert_eq!(diagnostic_target_hz(30, Some(45)), 30);
        assert_eq!(diagnostic_target_hz(144, None), 144);
        assert_eq!(diagnostic_target_hz(0, None), 60);
        assert_eq!(diagnostic_target_hz(1001, Some(45)), 45);
    }

    #[test]
    fn monitor_periods_and_fallback_are_bounded() {
        for hz in [24, 60, 120, 144, 240, 1000] {
            assert_eq!(refresh_period_ns(hz), SECOND_NS / u64::from(hz));
        }
        for invalid in [0, 1, 23, 1001, u32::MAX] {
            assert_eq!(refresh_period_ns(invalid), refresh_period_ns(60));
        }
    }

    #[test]
    fn cadence_tracks_monitor_without_accumulating_handler_time() {
        for hz in [30, 45, 59, 60, 120, 144, 240] {
            let mut pacer = FramePacer::new(hz, 0);
            let period = refresh_period_ns(hz);
            for index in 1..=1000 {
                let due = index * period;
                assert_eq!(pacer.remaining(due - 1), 1);
                assert_eq!(pacer.remaining(due), 0);
                assert_eq!(pacer.complete(due + 50_000, 50_000), 0);
                assert_eq!(pacer.remaining(due + 50_000), period - 50_000);
            }
        }
    }

    #[test]
    fn stalled_loop_skips_old_frames_instead_of_catching_up() {
        let mut pacer = FramePacer::new(240, 0);
        assert!(pacer.complete(SECOND_NS, 100_000) > 200);
        assert_eq!(pacer.remaining(SECOND_NS), pacer.period_ns());
        assert!(pacer.remaining(SECOND_NS) > 0);
    }

    #[test]
    fn sustained_cost_reduces_frequency_then_recovers() {
        let mut pacer = FramePacer::new(240, 0);
        let mut now = 0;
        for _ in 0..100 {
            now += pacer.remaining(now) + 10_000_000;
            pacer.complete(now, 10_000_000);
        }
        assert!(pacer.period_ns() >= 39_000_000);
        for _ in 0..150 {
            now += pacer.remaining(now) + 10_000;
            pacer.complete(now, 10_000);
        }
        assert_eq!(pacer.period_ns(), refresh_period_ns(240));
    }

    #[test]
    fn overload_is_capped_and_restart_does_not_inherit_old_deadlines() {
        let mut pacer = FramePacer::new(144, 0);
        pacer.complete(SECOND_NS, SECOND_NS);
        assert_eq!(pacer.period_ns(), 100_000_000);
        let restarted = FramePacer::new(144, SECOND_NS * 2);
        assert_eq!(restarted.remaining(SECOND_NS * 2), refresh_period_ns(144));
    }
}
