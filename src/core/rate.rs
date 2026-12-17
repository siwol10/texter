//! 타속 추정 (PLAN.md §5.2).
//!
//! 셀 키가 들어올 때마다 직전 키와의 간격으로 순간 타속(1/dt)을 구하고,
//! 지수이동평균으로 부드럽게 만든다.
//!
//! 입력이 없는 동안에는 "지금까지 쉰 시간 동안 한 타도 안 쳤다면 타속은 많아야 1/쉰시간"
//! 이라는 상한으로 낮아진다. 그래서 일정하게 치는 동안에는 키 사이에 값이 출렁이지 않고,
//! 멈추면 자연스럽게 서서히 느려진다.

use std::time::Duration;

/// 평활 시간 상수. 클수록 부드럽고 느리게 반응한다. (확인 B 피드백으로 0.5 → 0.35)
pub const TAU_SECS: f64 = 0.35;
/// 쉬다가 치기 시작할 때의 시작 타속. 가장 느린 속도에서 출발하지 않도록 (확인 B 피드백).
pub const START_RATE: f64 = 4.0;
/// 이보다 오래 쉬었다가 친 키는 "새로 치기 시작"으로 본다.
const RESTART_GAP_SECS: f64 = 1.5;
/// 순간 타속 계산 시 간격의 하한 (동시에 눌린 키로 값이 튀는 것 방지).
const MIN_DT_SECS: f64 = 0.03;

/// 앱 시작 이후 경과 시간. OS 계층이 단조 시계로 만들어 넘긴다.
pub type Time = Duration;

#[derive(Debug, Default, Clone)]
pub struct RateEstimator {
    /// 마지막 키 시점의 추정 타속 (타/초).
    rate: f64,
    last: Option<Time>,
}

impl RateEstimator {
    pub fn new() -> Self {
        Self::default()
    }

    /// 셀 키 하나가 들어옴.
    pub fn on_key(&mut self, now: Time) {
        self.rate = match self.last {
            None => START_RATE,
            Some(last) if secs(now.saturating_sub(last)) > RESTART_GAP_SECS => START_RATE,
            Some(last) => {
                let gap = secs(now.saturating_sub(last));
                let dt = gap.max(MIN_DT_SECS);
                let decayed = idle_cap(self.rate, gap);
                let alpha = 1.0 - (-dt / TAU_SECS).exp();
                decayed + alpha * (1.0 / dt - decayed)
            }
        };
        self.last = Some(now);
    }

    /// 지금 시점의 타속 (마지막 키 이후 감쇠 반영).
    pub fn current(&self, now: Time) -> f64 {
        match self.last {
            None => 0.0,
            Some(last) => idle_cap(self.rate, secs(now.saturating_sub(last))),
        }
    }

    /// 마지막 셀 키 시각.
    pub fn last_key(&self) -> Option<Time> {
        self.last
    }
}

/// 쉰 시간이 `gap` 초일 때 타속의 상한 적용.
fn idle_cap(rate: f64, gap: f64) -> f64 {
    if gap * rate <= 1.0 {
        rate
    } else {
        1.0 / gap
    }
}

fn secs(d: Duration) -> f64 {
    d.as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Time {
        Duration::from_millis(v)
    }

    /// 일정한 간격으로 n타 친 뒤의 추정 타속.
    fn type_steady(interval_ms: u64, n: u64) -> (RateEstimator, Time) {
        let mut r = RateEstimator::new();
        let mut t = ms(1000);
        for _ in 0..n {
            r.on_key(t);
            t += ms(interval_ms);
        }
        (r, t - ms(interval_ms))
    }

    #[test]
    fn converges_to_steady_typing_speed() {
        // 초당 5타로 3초 동안
        let (r, t) = type_steady(200, 15);
        let v = r.current(t);
        assert!((v - 5.0).abs() < 0.3, "{v}");
        // 초당 10타
        let (r, t) = type_steady(100, 30);
        let v = r.current(t);
        assert!((v - 10.0).abs() < 0.5, "{v}");
    }

    #[test]
    fn faster_typing_gives_higher_rate() {
        let (slow, ts) = type_steady(300, 12);
        let (fast, tf) = type_steady(120, 12);
        assert!(fast.current(tf) > slow.current(ts) * 1.8);
    }

    #[test]
    fn decays_when_idle() {
        let (r, t) = type_steady(200, 15);
        let at_stop = r.current(t);
        // 키 사이 간격(0.2초) 안에서는 값이 그대로
        assert_eq!(r.current(t + ms(150)), at_stop);
        // 그 뒤로는 1/쉰시간 으로 낮아짐
        assert!((r.current(t + ms(1000)) - 1.0).abs() < 1e-9);
        assert!(r.current(t + ms(5000)) <= 0.2 + 1e-9);
    }

    #[test]
    fn first_key_and_long_pause_start_at_start_rate() {
        let mut r = RateEstimator::new();
        r.on_key(ms(0));
        assert_eq!(r.current(ms(0)), START_RATE);
        r.on_key(ms(10_000)); // 10초 쉬고 한 타
        assert_eq!(r.current(ms(10_000)), START_RATE);
    }

    #[test]
    fn simultaneous_keys_do_not_explode() {
        let mut r = RateEstimator::new();
        r.on_key(ms(1000));
        r.on_key(ms(1000)); // 같은 시각 두 키
        assert!(r.current(ms(1000)).is_finite());
        assert!(r.current(ms(1000)) < 1.0 / MIN_DT_SECS);
    }
}
