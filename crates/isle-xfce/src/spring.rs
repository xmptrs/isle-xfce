// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

/// Stiffness and damping for damped spring animations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub stiffness: f64,
    pub damping: f64,
}

/// Smooth, non-overshooting spring for the island's bounds and corners.
pub const GENTLE: Config = Config {
    stiffness: 155.0,
    damping: 25.0,
};

/// Returns `GENTLE` scaled by `pace` without introducing overshoot.
pub fn gentle(pace: f64) -> Config {
    let pace = pace.clamp(0.4, 2.5);
    Config {
        stiffness: GENTLE.stiffness * pace * pace,
        damping: GENTLE.damping * pace,
    }
}

const MAX_STEP: f64 = 1.0 / 240.0;
const MAX_FRAME: f64 = 0.25;
const REST_DISTANCE: f64 = 0.25;
const REST_SPEED: f64 = 2.0;

/// One value pulled toward its target by a damped spring.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub value: f64,
    pub target: f64,
    pub velocity: f64,
    pub config: Config,
}

impl Spring {
    pub fn new(value: f64, config: Config) -> Self {
        let value = if value.is_finite() { value } else { 0.0 };
        Self {
            value,
            target: value,
            velocity: 0.0,
            config,
        }
    }

    pub fn set_target(&mut self, target: f64) {
        if target.is_finite() {
            self.target = target;
        }
    }

    pub fn set_pace(&mut self, config: Config) {
        if config != self.config {
            self.velocity *= config.damping / self.config.damping;
            self.config = config;
        }
    }

    pub fn settled(&self) -> bool {
        (self.value - self.target).abs() < REST_DISTANCE && self.velocity.abs() < REST_SPEED
    }

    /// Advances the spring by `dt` seconds. Returns `true` when settled.
    pub fn step(&mut self, dt: f64) -> bool {
        let mut left = dt.clamp(0.0, MAX_FRAME);
        while left > 0.0 && !self.settled() {
            let h = left.min(MAX_STEP);
            let force = -self.config.stiffness * (self.value - self.target);
            let drag = -self.config.damping * self.velocity;
            let accel = force + drag;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            left -= h;
        }
        if self.settled() {
            self.value = self.target;
            self.velocity = 0.0;
            true
        } else {
            false
        }
    }
}
