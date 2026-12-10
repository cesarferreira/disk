// Numbers that move toward a target over frames, in frame time (milliseconds).

// The longest step a spring takes at once, and the most time one frame moves it: a frame that
// comes late doesn't make it jump.
const STEP: f64 = 4.0;
const MOST: f64 = 64.0;
const PRECISION: f64 = 0.01;

/// A number that springs toward a target, keeping its speed when the target changes on the way.
#[derive(Clone, Debug)]
pub struct Spring {
    pub value: f64,
    target: f64,
    velocity: f64,
    moving: bool,
    stiffness: f64,
    damping: f64,
    // The frame time it was last moved to, or negative when it starts again from the next frame.
    last: f64,
}

impl Spring {
    pub fn new(value: f64, stiffness: f64, damping: f64) -> Self {
        Self {
            value,
            target: value,
            velocity: 0.0,
            moving: false,
            stiffness,
            damping,
            last: -1.0,
        }
    }

    pub fn to(&mut self, target: f64) {
        if target == self.target {
            return;
        }
        self.target = target;
        if !self.moving {
            self.moving = true;
            self.last = -1.0;
        }
    }

    pub fn set(&mut self, value: f64) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
        self.moving = false;
    }

    pub fn update(&mut self, now: f64) -> f64 {
        if !self.moving {
            return self.value;
        }
        let mut left = if self.last < 0.0 {
            0.0
        } else {
            (now - self.last).clamp(0.0, MOST)
        };
        self.last = now;
        while left > 0.0 {
            let step = STEP.min(left) / 1000.0;
            let force = -self.stiffness * (self.value - self.target) - self.damping * self.velocity;
            self.velocity += force * step;
            self.value += self.velocity * step;
            left -= STEP;
        }
        if self.velocity.abs() < PRECISION && (self.value - self.target).abs() < PRECISION {
            self.value = self.target;
            self.velocity = 0.0;
            self.moving = false;
        }
        self.value
    }
}
