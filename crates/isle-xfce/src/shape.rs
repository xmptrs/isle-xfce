// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::f64::consts::PI;

use gtk4::cairo;

/// Geometric outline of the island at a single animation frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outline {
    pub left: f64,
    pub right: f64,
    pub bottom: f64,
    pub radius: f64,
    pub shoulder: f64,
    /// When `Some((gap, crown))`, draws a floating pill `gap` px below the top with top radius `crown`.
    pub pill: Option<(f64, f64)>,
}

impl Outline {
    pub fn fitted(&self) -> Self {
        let width = (self.right - self.left).max(0.0);
        match self.pill {
            Some((gap, crown)) => {
                let height = (self.bottom - gap).max(0.0);
                let most = (height / 2.0).min(width / 2.0);
                Self {
                    radius: self.radius.clamp(0.0, most),
                    shoulder: 0.0,
                    pill: Some((gap, crown.clamp(0.0, most))),
                    ..*self
                }
            }
            None => {
                let height = self.bottom.max(0.0);
                let shoulder = self.shoulder.clamp(0.0, height / 2.0);
                let radius = self
                    .radius
                    .clamp(0.0, (height - shoulder).max(0.0).min(width / 2.0));
                Self {
                    radius,
                    shoulder,
                    ..*self
                }
            }
        }
    }

    /// Traces the island outline onto a Cairo context.
    pub fn trace(&self, cr: &cairo::Context) {
        let o = self.fitted();
        let (l, r, b, rad) = (o.left, o.right, o.bottom, o.radius);
        cr.new_path();
        match o.pill {
            Some((gap, crown)) => {
                // Floating rounded rectangle (pill).
                cr.move_to(l + crown, gap);
                cr.line_to(r - crown, gap);
                if crown > 0.0 {
                    cr.arc(r - crown, gap + crown, crown, -PI / 2.0, 0.0);
                } else {
                    cr.line_to(r, gap);
                }
                cr.line_to(r, b - rad);
                if rad > 0.0 {
                    cr.arc(r - rad, b - rad, rad, 0.0, PI / 2.0);
                } else {
                    cr.line_to(r, b);
                }
                cr.line_to(l + rad, b);
                if rad > 0.0 {
                    cr.arc(l + rad, b - rad, rad, PI / 2.0, PI);
                } else {
                    cr.line_to(l, b);
                }
                cr.line_to(l, gap + crown);
                if crown > 0.0 {
                    cr.arc(l + crown, gap + crown, crown, PI, 1.5 * PI);
                } else {
                    cr.line_to(l, gap);
                }
                cr.close_path();
            }
            None => {
                // Notch attached to y = 0 with concave shoulders flaring outward.
                let s = o.shoulder;
                cr.move_to(l - s, 0.0);
                cr.line_to(r + s, 0.0);
                if s > 0.0 {
                    // Right shoulder: concave quarter-circle curving down from (r + s, 0) to (r, s).
                    cr.arc_negative(r + s, s, s, -PI / 2.0, -PI);
                } else {
                    cr.line_to(r, 0.0);
                }
                cr.line_to(r, b - rad);
                if rad > 0.0 {
                    cr.arc(r - rad, b - rad, rad, 0.0, PI / 2.0);
                } else {
                    cr.line_to(r, b);
                }
                cr.line_to(l + rad, b);
                if rad > 0.0 {
                    cr.arc(l + rad, b - rad, rad, PI / 2.0, PI);
                } else {
                    cr.line_to(l, b);
                }
                cr.line_to(l, s);
                if s > 0.0 {
                    // Left shoulder: concave quarter-circle curving up from (l, s) to (l - s, 0).
                    cr.arc_negative(l - s, s, s, 0.0, -PI / 2.0);
                } else {
                    cr.line_to(l, 0.0);
                }
                cr.close_path();
            }
        }
    }
}
