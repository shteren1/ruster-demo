//! The fight. It runs in fixed steps from a seed, and its sines come from a library and not from the system, whose last
//! digits differ: so every device plays the same battle.

use glam::{Vec2, Vec3};
use libm::{atan2f, cosf, sinf};
use ruster::{Glow, GlowKind, Instance, Lamp, Playback};

use crate::cast::{Lengths, Move, ARMIES};

pub const STEP: f32 = 1.0 / 30.0;
pub const MOST: usize = 400;
const BLEND: f32 = 0.14;
const SPEED: f32 = 3.6;
/// Seconds a fallen one lies there, and takes to sink into the ground.
const LIE: f32 = 1.6;
const SINK: f32 = 1.2;
/// How far below the ground nothing of it shows.
const DEPTH: f32 = 1.7;
/// Metres between two who stand side by side.
const APART: f32 = 1.25;

#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// 0 to 1.
    pub fn part(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.part()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    Idle,
    Run,
    /// Whether the blow has landed.
    Strike(bool),
    Hit,
    Dead,
    Rise,
}

#[derive(Debug, Clone)]
struct Unit {
    army: usize,
    kind: usize,
    at: Vec2,
    before: Vec2,
    yaw: f32,
    yaw_before: f32,
    /// Below the ground while sinking.
    height: f32,
    height_before: f32,
    health: f32,
    act: Act,
    /// Seconds since the act began.
    since: f32,
    rest: f32,
    target: Option<usize>,
    flash: f32,
    size: f32,
    play: Playback,
    play_before: Playback,
}

#[derive(Debug, Clone)]
struct Bolt {
    at: Vec3,
    before: Vec3,
    target: usize,
    army: usize,
    damage: f32,
    /// Which of the lights goes with it.
    light: Option<usize>,
}

/// The light of a bolt on its surroundings. There are only a few, so a bolt keeps the one it got, and it fades in and out:
/// a light that jumps or goes out at once looks like a fault.
#[derive(Debug, Clone, Copy, Default)]
struct Light {
    at: Vec3,
    before: Vec3,
    army: usize,
    held: bool,
    strength: f32,
    strength_before: f32,
}

#[derive(Debug, Clone)]
struct Spark {
    at: Vec3,
    speed: Vec3,
    age: f32,
    life: f32,
    size: f32,
    colour: Vec3,
    fall: f32,
    ring: bool,
}

pub struct Battle {
    units: Vec<Unit>,
    bolts: Vec<Bolt>,
    lights: [Light; 4],
    sparks: Vec<Spark>,
    rng: Rng,
    lengths: Lengths,
    pub time: f32,
}

fn reach_of(count: usize) -> f32 {
    4.0 + 0.95 * (count as f32).sqrt()
}

/// The colour of an army's magic.
fn magic(army: usize) -> Vec3 {
    [Vec3::new(0.25, 0.55, 1.6), Vec3::new(0.45, 1.5, 0.3)][army]
}

impl Battle {
    pub fn new(lengths: Lengths, count: usize) -> Battle {
        let mut battle = Battle {
            units: Vec::new(),
            bolts: Vec::new(),
            lights: Default::default(),
            sparks: Vec::new(),
            rng: Rng::new(7),
            lengths,
            time: 0.0,
        };
        battle.set_count(count);
        battle
    }

    pub fn count(&self) -> usize {
        self.units.len()
    }

    /// How far from the middle the battle reaches.
    pub fn radius(&self) -> f32 {
        reach_of(self.units.len())
    }

    pub fn set_count(&mut self, count: usize) {
        let count = count.clamp(2, MOST);
        self.units.truncate(count);
        for unit in &mut self.units {
            unit.target = unit.target.filter(|t| *t < count);
        }
        let lights = &mut self.lights;
        self.bolts.retain(|b| {
            if let (true, Some(light)) = (b.target >= count, b.light) {
                lights[light].held = false;
            }
            b.target < count
        });
        while self.units.len() < count {
            let index = self.units.len();
            let (army, kind) = (index % 2, index / 2 % 4);
            let reach = reach_of(count);
            let away = reach * self.rng.part().sqrt();
            let angle = self.rng.between(-1.4, 1.4);
            let side = if army == 0 { -1.0 } else { 1.0 };
            let at = Vec2::new(side * (away * cosf(angle)).max(0.8), away * sinf(angle));
            let yaw = if army == 0 { 1.57 } else { -1.57 };
            let mut play = Playback::new(Move::Idle as u8, true);
            play.time = self.rng.between(0.0, 3.0);
            self.units.push(Unit {
                army,
                kind,
                at,
                before: at,
                yaw,
                yaw_before: yaw,
                height: 0.0,
                height_before: 0.0,
                health: ARMIES[army][kind].health,
                act: Act::Idle,
                since: 0.0,
                rest: self.rng.between(0.0, 0.6),
                target: None,
                flash: 0.0,
                size: self.rng.between(0.94, 1.08),
                play,
                play_before: play,
            });
        }
    }

    fn length(&self, unit: usize, what: Move) -> f32 {
        let u = &self.units[unit];
        self.lengths[u.army][u.kind][what as usize]
    }

    fn begin(&mut self, unit: usize, act: Act, what: Move, looping: bool) {
        let u = &mut self.units[unit];
        u.act = act;
        u.since = 0.0;
        u.play.play(what as u8, looping);
    }

    pub fn step(&mut self) {
        self.time += STEP;
        for i in 0..self.units.len() {
            self.step_unit(i);
        }
        self.keep_apart();
        self.step_bolts();
        for s in &mut self.sparks {
            s.age += STEP;
            s.speed.y -= s.fall * STEP;
            s.at += s.speed * STEP;
            if s.at.y < 0.03 && !s.ring {
                s.at.y = 0.03;
                s.speed *= 0.3;
            }
        }
        self.sparks.retain(|s| s.age < s.life);
    }

    fn nearest_enemy(&self, unit: usize) -> Option<usize> {
        let u = &self.units[unit];
        let standing = |e: &Unit| e.army != u.army && !matches!(e.act, Act::Dead | Act::Rise);
        (0..self.units.len()).filter(|&e| standing(&self.units[e])).min_by(|&a, &b| {
            self.units[a].at.distance_squared(u.at).total_cmp(&self.units[b].at.distance_squared(u.at))
        })
    }

    fn step_unit(&mut self, i: usize) {
        let u = &mut self.units[i];
        u.before = u.at;
        u.yaw_before = u.yaw;
        u.since += STEP;
        u.rest -= STEP;
        u.flash = (u.flash - STEP * 6.0).max(0.0);
        u.play_before = u.play;
        u.height_before = u.height;
        u.play.advance(STEP, BLEND);
        let (act, since, army, kind) = (u.act, u.since, u.army, u.kind);
        let what = &ARMIES[army][kind];

        match act {
            Act::Dead => {
                let lying = since - self.length(i, Move::Death) - LIE;
                if lying > SINK {
                    self.come_back(i);
                } else if lying > 0.0 {
                    // Slowly at first.
                    self.units[i].height = -(lying / SINK).powi(2) * DEPTH;
                }
                return;
            }
            Act::Rise => {
                if since >= self.length(i, Move::Rise) {
                    self.begin(i, Act::Idle, Move::Idle, true);
                }
                return;
            }
            Act::Hit => {
                if since >= self.length(i, Move::Hit) * 0.8 {
                    self.begin(i, Act::Idle, Move::Idle, true);
                }
                return;
            }
            _ => {}
        }

        // Look again now and then, not all in the same step.
        let lost = self.units[i].target.is_none_or(|t| matches!(self.units[t].act, Act::Dead | Act::Rise));
        if !matches!(act, Act::Strike(_)) && (lost || ((self.time / STEP) as usize + i).is_multiple_of(20)) {
            self.units[i].target = self.nearest_enemy(i);
        }
        let Some(target) = self.units[i].target else {
            if act == Act::Run {
                self.begin(i, Act::Idle, Move::Idle, true);
            }
            return;
        };
        let to = self.units[target].at - self.units[i].at;
        let distance = to.length();
        let wish = atan2f(to.x, to.y);
        let u = &mut self.units[i];
        let turn = (wish - u.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        u.yaw += turn.clamp(-10.0 * STEP, 10.0 * STEP);

        let casts = what.ranged && distance > 2.5;
        let reach = if what.ranged { 9.0 } else { 1.9 };
        // Whoever stands does not run for a step or two.
        let patience = if act == Act::Run { 0.0 } else { 0.5 };
        match act {
            Act::Strike(landed) => {
                let strike = [Move::StrikeA, Move::StrikeB, Move::Cast]
                    [self.units[i].play.clip as usize - Move::StrikeA as usize];
                let length = self.length(i, strike);
                if !landed && since > length * 0.45 {
                    self.units[i].act = Act::Strike(true);
                    if strike == Move::Cast {
                        let hand = Vec3::new(self.units[i].at.x, 1.5, self.units[i].at.y) + self.facing(i) * 0.7;
                        let light =
                            self.lights.iter().position(|l| !l.held && l.strength <= 0.0 && l.strength_before <= 0.0);
                        if let Some(light) = light {
                            self.lights[light] =
                                Light { at: hand, before: hand, army, held: true, ..Default::default() };
                        }
                        self.bolts.push(Bolt { at: hand, before: hand, target, army, damage: what.damage, light });
                        self.burst(hand, magic(army), 5, 1.5, 0.35);
                    } else if distance < reach + 0.7 {
                        self.hurt(target, what.damage, army);
                    }
                }
                if since >= length {
                    self.units[i].rest = 0.15 + self.rng.part() * 0.5;
                    self.begin(i, Act::Idle, Move::Idle, true);
                }
            }
            _ if distance > reach + patience => {
                if act != Act::Run {
                    self.begin(i, Act::Run, Move::Run, true);
                }
                self.units[i].at += to / distance * SPEED * STEP;
            }
            _ => {
                if self.units[i].rest <= 0.0 {
                    let strike = match self.rng.part() {
                        _ if casts => Move::Cast,
                        r if r < 0.5 => Move::StrikeA,
                        _ => Move::StrikeB,
                    };
                    self.begin(i, Act::Strike(false), strike, false);
                } else if act == Act::Run {
                    self.begin(i, Act::Idle, Move::Idle, true);
                }
            }
        }
    }

    fn facing(&self, unit: usize) -> Vec3 {
        let yaw = self.units[unit].yaw;
        Vec3::new(sinf(yaw), 0.0, cosf(yaw))
    }

    fn come_back(&mut self, i: usize) {
        let reach = self.radius();
        let (away, angle) = (self.rng.between(0.75, 1.0) * reach, self.rng.between(-1.2, 1.2));
        let side = if self.units[i].army == 0 { -1.0 } else { 1.0 };
        let u = &mut self.units[i];
        u.at = Vec2::new(side * away * cosf(angle), away * sinf(angle));
        u.before = u.at;
        u.yaw = if u.army == 0 { 1.57 } else { -1.57 };
        u.yaw_before = u.yaw;
        u.height = 0.0;
        u.height_before = 0.0;
        u.health = ARMIES[u.army][u.kind].health;
        u.target = None;
        let (at, colour) = (Vec3::new(u.at.x, 0.06, u.at.y), magic(u.army));
        self.begin(i, Act::Rise, Move::Rise, false);
        // It appears lying down; there is no pose to blend from.
        self.units[i].play.blend = 1.0;
        self.units[i].play_before = self.units[i].play;
        self.ring(at, colour * 0.8, 1.3, 0.9);
    }

    fn hurt(&mut self, target: usize, damage: f32, by: usize) {
        if matches!(self.units[target].act, Act::Dead | Act::Rise) {
            return;
        }
        let u = &mut self.units[target];
        u.health -= damage * (0.8 + 0.4 * self.rng.part());
        u.flash = 0.7;
        let (at, act, alive) = (Vec3::new(u.at.x, 1.1, u.at.y), u.act, u.health > 0.0);
        self.burst(at, if by == 0 { Vec3::new(1.6, 1.1, 0.5) } else { Vec3::new(1.5, 0.6, 0.3) }, 7, 3.0, 0.4);
        if !alive {
            self.units[target].height = 0.0;
            self.begin(target, Act::Dead, Move::Death, false);
        } else if !matches!(act, Act::Strike(_)) && self.rng.part() < 0.5 {
            self.begin(target, Act::Hit, Move::Hit, false);
        }
    }

    /// Nobody stands inside another.
    fn keep_apart(&mut self) {
        let limit = self.radius() + 2.0;
        for a in 0..self.units.len() {
            if self.units[a].act == Act::Dead {
                continue;
            }
            for b in a + 1..self.units.len() {
                let apart = self.units[b].at - self.units[a].at;
                let d2 = apart.length_squared();
                if d2 < APART * APART && self.units[b].act != Act::Dead {
                    let d = d2.sqrt().max(0.01);
                    let push = apart / d * ((APART - d) * 0.15);
                    self.units[a].at -= push;
                    self.units[b].at += push;
                }
            }
            let u = &mut self.units[a];
            u.at = u.at.clamp_length_max(limit);
        }
    }

    fn step_bolts(&mut self) {
        let mut landed = Vec::new();
        for (i, bolt) in self.bolts.iter_mut().enumerate() {
            let target = self.units[bolt.target].at;
            let to = Vec3::new(target.x, 1.1, target.y) - bolt.at;
            bolt.before = bolt.at;
            let far = 13.0 * STEP;
            if to.length() <= far {
                landed.push(i);
            } else {
                bolt.at += to.normalize() * far;
            }
        }
        for i in 0..self.bolts.len() {
            if self.rng.part() < 0.7 {
                let (at, colour) = (self.bolts[i].at, magic(self.bolts[i].army));
                self.spark(at, Vec3::ZERO, 0.35, 0.16, colour * 0.6, 0.0);
            }
        }
        for light in &mut self.lights {
            light.before = light.at;
            light.strength_before = light.strength;
            light.strength = (light.strength + if light.held { 0.2 } else { -0.12 }).clamp(0.0, 1.0);
        }
        for bolt in &self.bolts {
            if let Some(light) = bolt.light {
                self.lights[light].at = bolt.at;
            }
        }
        for i in landed.into_iter().rev() {
            let bolt = self.bolts.swap_remove(i);
            if let Some(light) = bolt.light {
                self.lights[light].held = false;
            }
            let ground = Vec3::new(bolt.at.x, 0.06, bolt.at.z);
            self.ring(ground, magic(bolt.army), 1.9, 0.5);
            self.burst(bolt.at, magic(bolt.army), 14, 4.0, 0.55);
            self.hurt(bolt.target, bolt.damage, bolt.army);
        }
    }

    fn spark(&mut self, at: Vec3, speed: Vec3, life: f32, size: f32, colour: Vec3, fall: f32) {
        self.sparks.push(Spark { at, speed, age: 0.0, life, size, colour, fall, ring: false });
    }

    fn ring(&mut self, at: Vec3, colour: Vec3, size: f32, life: f32) {
        self.sparks.push(Spark { at, speed: Vec3::ZERO, age: 0.0, life, size, colour, fall: 0.0, ring: true });
    }

    fn burst(&mut self, at: Vec3, colour: Vec3, count: usize, speed: f32, life: f32) {
        for _ in 0..count {
            let way = Vec3::new(self.rng.between(-1.0, 1.0), self.rng.between(-0.3, 1.2), self.rng.between(-1.0, 1.0));
            let (speed, life) = (speed * self.rng.between(0.4, 1.0), life * self.rng.between(0.6, 1.0));
            self.spark(at, way * speed, life, 0.06, colour, 9.0);
        }
        self.spark(at, Vec3::ZERO, 0.12, 0.5, colour * 0.7, 0.0);
    }

    /// The battle `part` of a step after the last one.
    pub fn show(&self, part: f32, characters: &mut Vec<Instance>, glows: &mut Vec<Glow>, lamps: &mut Vec<Lamp>) {
        let ahead = part * STEP;
        characters.extend(self.units.iter().map(|u| {
            let at = u.before.lerp(u.at, part);
            // Forward from the last step, never back from this one: a finished blend would come undone.
            let mut playback = u.play_before;
            playback.advance(ahead, BLEND);
            Instance {
                model: u.army * 4 + u.kind,
                place: Vec3::new(at.x, u.height_before + (u.height - u.height_before) * part, at.y),
                yaw: u.yaw_before + (u.yaw - u.yaw_before) * part,
                size: u.size,
                flash: u.flash,
                playback,
            }
        }));
        for bolt in &self.bolts {
            let place = bolt.before.lerp(bolt.at, part);
            let colour = magic(bolt.army);
            glows.push(Glow { place, radius: 0.42, colour: colour * 1.3, kind: GlowKind::Disc });
        }
        for light in &self.lights {
            let strength = light.strength_before + (light.strength - light.strength_before) * part;
            if strength > 0.0 {
                let colour = magic(light.army) * (0.8 * strength);
                lamps.push(Lamp { place: light.before.lerp(light.at, part), reach: 4.0, colour });
            }
        }
        for s in &self.sparks {
            let left = 1.0 - ((s.age + ahead - STEP) / s.life).clamp(0.0, 1.0);
            let place = s.at + s.speed * (ahead - STEP);
            let speed = s.speed.length();
            let (radius, kind) = if s.ring {
                (s.size * (1.15 - left * 0.8), GlowKind::Ring)
            } else if speed > 1.0 {
                (s.size, GlowKind::Streak(s.speed / speed * (0.08 + speed * 0.045)))
            } else {
                (s.size, GlowKind::Disc)
            };
            glows.push(Glow { place, radius, colour: s.colour * left, kind });
        }
    }

    /// A number that differs when anything about the battle does.
    pub fn fingerprint(&self) -> u64 {
        self.units.iter().fold(self.sparks.len() as u64, |sum, u| {
            let parts =
                [u.at.x.to_bits(), u.at.y.to_bits(), u.yaw.to_bits(), u.health.to_bits(), u.play.time.to_bits()];
            parts.iter().fold(sum, |sum, p| (sum ^ *p as u64).wrapping_mul(0x100_0000_01B3))
        })
    }
}
