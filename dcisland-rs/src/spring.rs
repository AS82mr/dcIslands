//! Closed-form analytic damped springs for 240 Hz Dynamic Island fluid morphs.

use std::collections::HashMap;
use std::time::Instant;

const REST_DISTANCE: f64 = 4e-4;
const REST_SPEED: f64 = 4e-3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringSpec {
    pub omega: f64,
    pub zeta: f64,
}

impl SpringSpec {
    pub const fn new(omega: f64, zeta: f64) -> Self {
        Self { omega, zeta }
    }

    pub const fn critical(omega: f64) -> Self {
        Self { omega, zeta: 1.0 }
    }

    pub fn eval(self, x0: f64, v0: f64, target: f64, t: f64) -> (f64, f64) {
        let t = t.max(0.0);
        let a = x0 - target;
        let (w, z) = (self.omega.max(1e-6), self.zeta.max(1e-6));
        if (z - 1.0).abs() < 1e-6 {
            let b = v0 + w * a;
            let e = (-w * t).exp();
            return (target + (a + b * t) * e, (b - w * (a + b * t)) * e);
        }
        if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let k = z * w;
            let b = (v0 + k * a) / wd;
            let e = (-k * t).exp();
            let (s, c) = (wd * t).sin_cos();
            let x = target + e * (a * c + b * s);
            let v = e * ((b * wd - k * a) * c - (a * wd + k * b) * s);
            return (x, v);
        }
        let root = (z * z - 1.0).sqrt();
        let (r1, r2) = (-w * (z - root), -w * (z + root));
        let c2 = (v0 - r1 * a) / (r2 - r1);
        let c1 = a - c2;
        let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
        (target + c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Motion {
    spec: SpringSpec,
    from: f64,
    speed: f64,
    target: f64,
    start: f64,
    settled: bool,
}

impl Motion {
    pub fn at(spec: SpringSpec, value: f32) -> Self {
        let v = value as f64;
        Self { spec, from: v, speed: 0.0, target: v, start: 0.0, settled: true }
    }

    pub fn snap_and_animate(&mut self, from: f32, target: f32, spec: SpringSpec, now: f64, animate: bool) {
        if !animate {
            self.spec = spec;
            self.from = target as f64;
            self.speed = 0.0;
            self.target = target as f64;
            self.start = now;
            self.settled = true;
            return;
        }
        self.spec = spec;
        self.from = from as f64;
        self.speed = 0.0;
        self.target = target as f64;
        self.start = now;
        self.settled = false;
    }

    pub fn set_target_with(&mut self, target: f32, spec: SpringSpec, now: f64, animate: bool) {
        let tgt = target as f64;
        if !animate {
            self.spec = spec;
            self.from = tgt;
            self.speed = 0.0;
            self.target = tgt;
            self.start = now;
            self.settled = true;
            return;
        }
        if (tgt - self.target).abs() < 1e-6 && self.spec == spec {
            return;
        }
        let (cur, vel) = self.eval_raw(now);
        self.spec = spec;
        self.from = cur;
        self.speed = vel;
        self.target = tgt;
        self.start = now;
        self.settled = false;
    }

    pub fn set_target(&mut self, target: f32, now: f64, animate: bool) {
        self.set_target_with(target, self.spec, now, animate);
    }

    fn eval_raw(&self, now: f64) -> (f64, f64) {
        if self.settled {
            return (self.target, 0.0);
        }
        let t = (now - self.start).max(0.0);
        self.spec.eval(self.from, self.speed, self.target, t)
    }

    pub fn sample(&mut self, now: f64) -> f32 {
        if self.settled {
            return self.target as f32;
        }
        let (x, v) = self.eval_raw(now);
        if (x - self.target).abs() < REST_DISTANCE && v.abs() < REST_SPEED {
            self.from = self.target;
            self.speed = 0.0;
            self.settled = true;
            return self.target as f32;
        }
        x as f32
    }

    pub fn is_moving(&self) -> bool {
        !self.settled
    }

    pub fn target(&self) -> f32 {
        self.target as f32
    }

    pub fn remaining_delta(&self, now: f64) -> f32 {
        if self.settled {
            return 0.0;
        }
        (self.target - self.eval_raw(now).0).abs() as f32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionPreset {
    DynamicIsland,
    Snappy,
    Reduced,
}

impl MotionPreset {
    pub fn from_str(s: &str) -> Self {
        match s {
            "snappy" => Self::Snappy,
            "reduced" => Self::Reduced,
            _ => Self::DynamicIsland,
        }
    }
}

pub struct DcIslandRig {
    epoch: Instant,
    /// Continuous capsule morph springs (Idle ↔ Music ↔ Volume ↔ Notification ↔ Hub).
    pub cur_w: Motion,
    pub cur_h: Motion,
    pub cur_y_off: Motion,
    pub cur_radius: Motion,
    pub content: Motion,
    pub pill_pull: Motion,
    pub pill_reveal: Motion,
    pub orb_hover: Motion,
    pub vol_fill: Motion,
    pub bright_fill: Motion,
    pub kbd_fill: Motion,
    pub play_morph: Motion,

    pub tab_index: Motion,
    pub tab_fade: Motion,
    pub tab_dir: f32,

    pub top_style_idx: Motion,
    pub surface_idx: Motion,
    pub mode_idx: Motion,
    pub motion_idx: Motion,
    pub dock_idx: Motion,
    pub glass_opacity: Motion,
    pub glass_sheen: Motion,
    pub toggle_springs: HashMap<String, Motion>,
}

impl DcIslandRig {
    pub fn new(w: f32, h: f32, y_off: f32, radius: f32, expanded: bool) -> Self {
        Self {
            epoch: Instant::now(),
            cur_w: Motion::at(SpringSpec::new(26.0, 0.72), w),
            cur_h: Motion::at(SpringSpec::new(22.0, 0.78), h),
            cur_y_off: Motion::at(SpringSpec::new(28.0, 0.80), y_off),
            cur_radius: Motion::at(SpringSpec::new(28.0, 0.84), radius),
            content: Motion::at(SpringSpec::critical(34.0), if expanded { 1.0 } else { 0.0 }),
            pill_pull: Motion::at(SpringSpec::new(36.0, 0.78), 0.0),
            pill_reveal: Motion::at(SpringSpec::new(34.0, 0.80), 1.0),
            orb_hover: Motion::at(SpringSpec::new(34.0, 0.74), 0.0),
            vol_fill: Motion::at(SpringSpec::new(34.0, 0.86), 0.5),
            bright_fill: Motion::at(SpringSpec::new(28.0, 0.84), 0.7),
            kbd_fill: Motion::at(SpringSpec::new(28.0, 0.84), 0.0),
            play_morph: Motion::at(SpringSpec::new(22.0, 0.78), 0.0),
            tab_index: Motion::at(SpringSpec::new(34.0, 0.80), 0.0),
            tab_fade: Motion::at(SpringSpec::new(36.0, 0.94), 1.0),
            tab_dir: 1.0,
            top_style_idx: Motion::at(SpringSpec::new(34.0, 0.78), 0.0),
            surface_idx: Motion::at(SpringSpec::new(34.0, 0.78), 0.0),
            mode_idx: Motion::at(SpringSpec::new(34.0, 0.78), 0.0),
            motion_idx: Motion::at(SpringSpec::new(34.0, 0.78), 0.0),
            dock_idx: Motion::at(SpringSpec::new(34.0, 0.78), 0.0),
            glass_opacity: Motion::at(SpringSpec::new(40.0, 0.86), 0.84),
            glass_sheen: Motion::at(SpringSpec::new(40.0, 0.86), 0.72),
            toggle_springs: HashMap::new(),
        }
    }

    pub fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    pub fn set_capsule(&mut self, w: f32, h: f32, y_off: f32, radius: f32, expanded: bool, preset: MotionPreset) {
        let now = self.now();
        let (ws, hs, cs) = match preset {
            MotionPreset::DynamicIsland => (
                SpringSpec::new(26.0, 0.72),
                SpringSpec::new(22.0, 0.78),
                if expanded { SpringSpec::critical(24.0) } else { SpringSpec::critical(56.0) },
            ),
            MotionPreset::Snappy => (
                SpringSpec::new(38.0, 0.90),
                SpringSpec::new(34.0, 0.92),
                SpringSpec::critical(44.0),
            ),
            MotionPreset::Reduced => (
                SpringSpec::critical(90.0),
                SpringSpec::critical(90.0),
                SpringSpec::critical(90.0),
            ),
        };
        let anim = preset != MotionPreset::Reduced;
        self.cur_w.set_target_with(w, ws, now, anim);
        self.cur_h.set_target_with(h, hs, now, anim);
        self.cur_y_off.set_target_with(y_off, ws, now, anim);
        self.cur_radius.set_target_with(radius, ws, now, anim);
        self.content.set_target_with(if expanded { 1.0 } else { 0.0 }, cs, now, anim);
    }

    pub fn set_tab(&mut self, index: usize, preset: MotionPreset) {
        let now = self.now();
        let animate = preset != MotionPreset::Reduced;
        let prev = self.tab_index.target();
        let next = index as f32;
        if (next - prev).abs() > 0.01 {
            self.tab_dir = if next > prev { 1.0 } else { -1.0 };
            self.tab_index.set_target(next, now, animate);
            self.tab_fade.snap_and_animate(0.0, 1.0, SpringSpec::new(36.0, 0.94), now, animate);
        }
    }

    pub fn sample_toggle(&mut self, key: &str, checked: bool, preset: MotionPreset, now: f64) -> f32 {
        let target = if checked { 1.0 } else { 0.0 };
        let entry = self
            .toggle_springs
            .entry(key.to_string())
            .or_insert_with(|| Motion::at(SpringSpec::new(42.0, 0.78), target));
        if (entry.target() - target).abs() > 0.01 {
            entry.set_target(target, now, preset != MotionPreset::Reduced);
        }
        entry.sample(now)
    }

    pub fn snap_settings(&mut self, top_style: usize, surface: usize, mode: usize, motion: usize, dock: usize, op: f32, sh: f32) {
        let now = self.now();
        self.top_style_idx.set_target(top_style as f32, now, false);
        self.surface_idx.set_target(surface as f32, now, false);
        self.mode_idx.set_target(mode as f32, now, false);
        self.motion_idx.set_target(motion as f32, now, false);
        self.dock_idx.set_target(dock as f32, now, false);
        self.glass_opacity.set_target(op.clamp(0.55, 0.96), now, false);
        self.glass_sheen.set_target(sh.clamp(0.0, 1.0), now, false);
    }

    pub fn any_moving(&self) -> bool {
        self.cur_w.is_moving()
            || self.cur_h.is_moving()
            || self.cur_y_off.is_moving()
            || self.cur_radius.is_moving()
            || self.content.is_moving()
            || self.pill_pull.is_moving()
            || self.pill_reveal.is_moving()
            || self.orb_hover.is_moving()
            || self.vol_fill.is_moving()
            || self.bright_fill.is_moving()
            || self.kbd_fill.is_moving()
            || self.play_morph.is_moving()
            || self.tab_index.is_moving()
            || self.tab_fade.is_moving()
            || self.top_style_idx.is_moving()
            || self.surface_idx.is_moving()
            || self.mode_idx.is_moving()
            || self.motion_idx.is_moving()
            || self.dock_idx.is_moving()
            || self.glass_opacity.is_moving()
            || self.glass_sheen.is_moving()
            || self.toggle_springs.values().any(|m| m.is_moving())
    }
}
