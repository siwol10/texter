//! 애니메이션 상태 머신 (PLAN.md §5.3).
//!
//! ```text
//!  [대기] ──셀 키──▶ [재생] ──0.6초 무입력──▶ [마무리] ──첫 프레임 도달──▶ [대기]
//!                      ▲                         │
//!                      └──────── 셀 키 ──────────┘
//!  마무리에 들어갈 때 첫 프레임까지 1초 넘게 남았으면 바로 첫 프레임으로.
//! ```
//!
//! 대기 중에는 다음 프레임 시각이 없으므로 OS 계층은 타이머를 걸지 않는다 (CPU 0%).

use std::time::Duration;

use super::rate::Time;

/// 마지막 셀 키 이후 이 시간 동안은 계속 재생한다 (결정 #5, 고정값).
pub const GRACE: Duration = Duration::from_millis(600);
/// 마무리에 들어갈 때 첫 프레임까지 이보다 오래 남았으면 바로 첫 프레임으로 돌아간다.
pub const FINISH_CAP: Duration = Duration::from_millis(1000);
/// 프레임 간격 하한 (약 60fps).
pub const MIN_FRAME: Duration = Duration::from_millis(16);

/// 타속을 재생 배율로 바꾸는 설정.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeedParams {
    /// 이 타속(타/초)일 때 원래 속도(1배)로 재생.
    pub base_rate: f64,
    pub min_mult: f64,
    pub max_mult: f64,
}

impl Default for SpeedParams {
    fn default() -> Self {
        Self {
            // 확인 B 피드백: 전체 속도 2배 (기준 5 → 2.5타/초, 범위 0.5~3 → 1~6배)
            base_rate: 2.5,
            min_mult: 1.0,
            max_mult: 6.0,
        }
    }
}

impl SpeedParams {
    pub fn multiplier(&self, rate: f64) -> f64 {
        (rate / self.base_rate).clamp(self.min_mult, self.max_mult)
    }
}

/// GIF 등에서 0이나 10ms 이하로 적힌 프레임 지연은 100ms로 본다 (브라우저와 같은 관례).
pub fn normalize_delay(d: Duration) -> Duration {
    if d <= Duration::from_millis(10) {
        Duration::from_millis(100)
    } else {
        d
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// 첫 프레임에 멈춰 있음. 타이머 없음.
    Idle,
    /// 타이핑 중 (또는 마지막 키 후 0.6초 이내).
    Playing,
    /// 입력이 멈춰서 첫 프레임까지 마저 도는 중.
    Finishing,
}

#[derive(Debug, Clone)]
pub struct Animator {
    delays: Vec<Duration>,
    phase: Phase,
    frame: usize,
    next_at: Option<Time>,
    last_key: Option<Time>,
}

impl Animator {
    /// 프레임별 지연 목록으로 만든다. 지연은 [`normalize_delay`]로 정리된다.
    pub fn new(delays: Vec<Duration>) -> Self {
        Self {
            delays: delays.into_iter().map(normalize_delay).collect(),
            phase: Phase::Idle,
            frame: 0,
            next_at: None,
            last_key: None,
        }
    }

    /// 지금 보여줄 프레임 번호.
    pub fn frame(&self) -> usize {
        self.frame
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// 다음에 깨워야 할 시각. `None` 이면 타이머를 걸지 않는다.
    pub fn next_deadline(&self) -> Option<Time> {
        self.next_at
    }

    /// 움직일 수 있는 애니메이션인지 (프레임 2개 이상).
    pub fn is_animated(&self) -> bool {
        self.delays.len() > 1
    }

    /// 셀 키 입력. `mult` 는 [`SpeedParams::multiplier`] 결과. 표시할 프레임이 바뀌면 `true`.
    ///
    /// 대기 중이면 첫 프레임(이미 화면에 있는 멈춘 모습) 다음 프레임을 바로 보여줘서
    /// 키를 누르자마자 반응한다 (확인 B 피드백).
    pub fn on_key(&mut self, now: Time, mult: f64) -> bool {
        self.last_key = Some(now);
        if !self.is_animated() {
            return false;
        }
        match self.phase {
            Phase::Idle => {
                self.phase = Phase::Playing;
                self.frame = 1;
                self.next_at = Some(now + self.scaled(1, mult));
                true
            }
            Phase::Finishing => {
                self.phase = Phase::Playing;
                false
            }
            Phase::Playing => false,
        }
    }

    /// 타이머가 울림. 표시할 프레임이 바뀌면 `true`.
    pub fn on_timer(&mut self, now: Time, mult: f64) -> bool {
        let Some(at) = self.next_at else {
            return false;
        };
        if now < at {
            return false;
        }
        let n = self.delays.len();
        self.frame = (self.frame + 1) % n;

        if self.phase == Phase::Playing {
            let idle = self.last_key.map_or(GRACE, |k| now.saturating_sub(k));
            if idle >= GRACE {
                self.phase = Phase::Finishing;
                if self.frame != 0 && self.remaining_to_first(mult) > FINISH_CAP {
                    return self.go_idle();
                }
            }
        }
        if self.phase == Phase::Finishing && self.frame == 0 {
            return self.go_idle();
        }
        self.next_at = Some(now + self.scaled(self.frame, mult));
        true
    }

    /// 즉시 첫 프레임으로 멈춘다 (일시정지 등). 프레임이 바뀌면 `true`.
    pub fn stop(&mut self) -> bool {
        let changed = self.frame != 0;
        self.go_idle();
        changed
    }

    fn go_idle(&mut self) -> bool {
        self.phase = Phase::Idle;
        self.frame = 0;
        self.next_at = None;
        true
    }

    fn scaled(&self, frame: usize, mult: f64) -> Duration {
        self.delays[frame].div_f64(mult.max(0.01)).max(MIN_FRAME)
    }

    /// 지금 프레임부터 마지막 프레임까지 재생하는 데 걸리는 시간 (= 첫 프레임까지 남은 시간).
    fn remaining_to_first(&self, mult: f64) -> Duration {
        (self.frame..self.delays.len())
            .map(|i| self.scaled(i, mult))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Time {
        Duration::from_millis(v)
    }

    /// 100ms 프레임 n개.
    fn anim(n: usize) -> Animator {
        Animator::new(vec![ms(100); n])
    }

    /// `until` 까지 타이머를 정확한 시각마다 울린다.
    fn run_until(a: &mut Animator, until: Time, mult: f64) {
        while let Some(at) = a.next_deadline() {
            if at > until {
                break;
            }
            a.on_timer(at, mult);
        }
    }

    #[test]
    fn idle_has_no_timer() {
        let a = anim(8);
        assert_eq!(a.phase(), Phase::Idle);
        assert_eq!(a.frame(), 0);
        assert_eq!(a.next_deadline(), None);
    }

    #[test]
    fn key_responds_immediately_with_next_frame() {
        let mut a = anim(8);
        assert!(a.on_key(ms(1000), 1.0)); // 바로 프레임이 바뀜
        assert_eq!(a.phase(), Phase::Playing);
        assert_eq!(a.frame(), 1);
        assert_eq!(a.next_deadline(), Some(ms(1100)));
        a.on_timer(ms(1100), 1.0);
        assert_eq!(a.frame(), 2);
        assert!(!a.on_key(ms(1150), 1.0)); // 재생 중 키는 프레임을 바꾸지 않음
    }

    #[test]
    fn early_timer_does_nothing() {
        let mut a = anim(8);
        a.on_key(ms(0), 1.0);
        assert!(!a.on_timer(ms(50), 1.0));
        assert_eq!(a.frame(), 1);
    }

    #[test]
    fn multiplier_changes_frame_interval() {
        let mut a = anim(8);
        a.on_key(ms(0), 2.0);
        assert_eq!(a.next_deadline(), Some(ms(50)));
        a.on_timer(ms(50), 0.5);
        assert_eq!(a.next_deadline(), Some(ms(250)));
    }

    #[test]
    fn keeps_looping_while_typing() {
        let mut a = anim(4); // 한 바퀴 400ms
        let mut t = 0;
        while t <= 2000 {
            a.on_key(ms(t), 1.0);
            run_until(&mut a, ms(t + 200), 1.0);
            t += 200;
        }
        assert_eq!(a.phase(), Phase::Playing);
    }

    #[test]
    fn stops_on_first_frame_after_grace() {
        let mut a = anim(8); // 한 바퀴 800ms
        a.on_key(ms(0), 1.0);
        // 0.6초 뒤 마무리 → 0.8초에 첫 프레임 도달 → 대기
        run_until(&mut a, ms(5000), 1.0);
        assert_eq!(a.phase(), Phase::Idle);
        assert_eq!(a.frame(), 0);
        assert_eq!(a.next_deadline(), None);
    }

    #[test]
    fn plays_through_grace_before_finishing() {
        let mut a = anim(20); // 한 바퀴 2초
        a.on_key(ms(0), 1.0);
        run_until(&mut a, ms(500), 1.0);
        assert_eq!(a.phase(), Phase::Playing);
        assert_eq!(a.frame(), 6);
    }

    #[test]
    fn long_remaining_loop_jumps_to_first_frame() {
        let mut a = anim(20); // 한 바퀴 2초
        a.on_key(ms(0), 1.0);
        // 0.6초에 마무리 진입: 남은 1.4초 > 1초 → 바로 첫 프레임
        run_until(&mut a, ms(700), 1.0);
        assert_eq!(a.phase(), Phase::Idle);
        assert_eq!(a.frame(), 0);
    }

    #[test]
    fn short_remaining_loop_finishes_naturally() {
        let mut a = anim(12); // 한 바퀴 1.2초
        a.on_key(ms(0), 1.0);
        run_until(&mut a, ms(700), 1.0);
        // 0.6초에 마무리 진입, 남은 0.6초 ≤ 1초 → 이어서 재생
        assert_eq!(a.phase(), Phase::Finishing);
        run_until(&mut a, ms(5000), 1.0);
        assert_eq!(a.phase(), Phase::Idle);
        assert_eq!(a.frame(), 0);
    }

    #[test]
    fn key_during_finishing_resumes_playing() {
        let mut a = anim(12);
        a.on_key(ms(0), 1.0);
        run_until(&mut a, ms(700), 1.0);
        assert_eq!(a.phase(), Phase::Finishing);
        let frame = a.frame();
        a.on_key(ms(750), 1.0);
        assert_eq!(a.phase(), Phase::Playing);
        assert_eq!(a.frame(), frame); // 처음부터 다시가 아니라 이어서
    }

    #[test]
    fn single_frame_never_plays() {
        let mut a = anim(1);
        assert!(!a.is_animated());
        a.on_key(ms(0), 1.0);
        assert_eq!(a.phase(), Phase::Idle);
        assert_eq!(a.next_deadline(), None);
    }

    #[test]
    fn stop_returns_to_first_frame() {
        let mut a = anim(8);
        a.on_key(ms(0), 1.0);
        run_until(&mut a, ms(300), 1.0);
        assert!(a.stop());
        assert_eq!(
            (a.phase(), a.frame(), a.next_deadline()),
            (Phase::Idle, 0, None)
        );
    }

    #[test]
    fn tiny_delays_are_normalized_and_frames_have_floor() {
        let a = Animator::new(vec![ms(0), ms(10), ms(20)]);
        assert_eq!(a.delays, vec![ms(100), ms(100), ms(20)]);
        let mut a = anim(4);
        a.on_key(ms(0), 1000.0);
        assert_eq!(a.next_deadline(), Some(MIN_FRAME));
    }

    #[test]
    fn multiplier_is_clamped() {
        let p = SpeedParams::default();
        assert_eq!(p.multiplier(0.0), 1.0);
        assert_eq!(p.multiplier(2.5), 1.0);
        assert_eq!(p.multiplier(5.0), 2.0);
        assert_eq!(p.multiplier(10.0), 4.0);
        assert_eq!(p.multiplier(100.0), 6.0);
    }
}
