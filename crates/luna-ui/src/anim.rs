//! Interpolacao suave (ease-out cubico, 200 ms) para abertura/fechamento de sidebars.

use std::time::{Duration, Instant};

const SLIDE_DURATION: Duration = Duration::from_millis(200);

pub struct SlideAnim {
    from: f32,
    to: f32,
    current: f32,
    started: Option<Instant>,
}

impl SlideAnim {
    pub fn new(initial: f32) -> Self {
        Self {
            from: initial,
            to: initial,
            current: initial,
            started: None,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        if (self.to - target).abs() > 0.25 {
            self.from = self.current;
            self.to = target;
            self.started = Some(Instant::now());
        }
    }

    pub fn snap_to(&mut self, value: f32) {
        self.from = value;
        self.to = value;
        self.current = value;
        self.started = None;
    }

    pub fn step(&mut self) -> (f32, bool) {
        let Some(started) = self.started else {
            return (self.current, false);
        };
        self.step_at(started.elapsed())
    }

    pub fn step_at(&mut self, elapsed: Duration) -> (f32, bool) {
        let t = (elapsed.as_secs_f32() / SLIDE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - t).powi(3);
        self.current = self.from + (self.to - self.from) * ease;
        if t >= 1.0 {
            self.current = self.to;
            self.started = None;
            (self.current, false)
        } else {
            (self.current, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_cubico_progride_e_encerra_no_alvo() {
        let mut anim = SlideAnim::new(0.0);
        anim.set_target(320.0);
        let (mid, busy_mid) = anim.step_at(Duration::from_millis(100));
        assert!(busy_mid);
        assert!(mid > 160.0 && mid < 320.0);

        let (end, busy_end) = anim.step_at(Duration::from_millis(220));
        assert!(!busy_end);
        assert!((end - 320.0).abs() < 0.01);
    }
}
