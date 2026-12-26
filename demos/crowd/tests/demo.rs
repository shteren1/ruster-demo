//! Checks that need no GPU: the battle, and what is loaded from the asset files.

use std::path::PathBuf;

use anyhow::Result;
use crowd::battle::{Battle, MOST, STEP};
use crowd::cast::{Lengths, ARMIES};
use glam::Vec4;
use ruster::anim::{MAX_JOINTS, PALETTE_TEXELS};
use ruster::{Character, Files, Playback};

struct Assets;

impl Files for Assets {
    fn read(&self, path: &str) -> Result<Vec<u8>> {
        Ok(std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets").join(path))?)
    }
}

const LENGTHS: Lengths = [[[1.0, 0.8, 1.0, 1.1, 1.0, 0.7, 0.9, 1.5]; 4]; 2];

fn after(steps: usize, count: usize) -> Battle {
    let mut battle = Battle::new(LENGTHS, count);
    for _ in 0..steps {
        battle.step();
    }
    battle
}

#[test]
fn the_same_battle_every_time() {
    let (a, b) = (after(1800, 100), after(1800, 100));
    assert_eq!(a.fingerprint(), b.fingerprint());
    assert_ne!(a.fingerprint(), after(1801, 100).fingerprint());
    // The same number on every system. A change to the fight changes it.
    assert_eq!(a.fingerprint(), 3_612_812_926_790_639_101);
}

#[test]
fn everyone_stays_in_the_arena_at_any_size() {
    let mut battle = Battle::new(LENGTHS, 2);
    for count in [2, 400, 10, 1000, 150, 0, 60] {
        battle.set_count(count);
        assert_eq!(battle.count(), count.clamp(2, MOST));
        for _ in 0..(6.0 / STEP) as usize {
            battle.step();
        }
        let (mut characters, mut glows, mut lamps) = (Vec::new(), Vec::new(), Vec::new());
        battle.show(0.5, &mut characters, &mut glows, &mut lamps);
        assert_eq!(characters.len(), battle.count());
        for c in &characters {
            assert!(c.place.is_finite() && c.yaw.is_finite());
            assert!(c.place.x.abs() < 28.0 && c.place.z.abs() < 28.0, "outside the walls at {}", c.place);
        }
    }
}

#[test]
fn they_fight_and_fall_and_return() {
    let mut battle = Battle::new(LENGTHS, 40);
    let (mut fell, mut rose) = (0, 0);
    let mut before: Vec<u8> = vec![0; 40];
    for _ in 0..(60.0 / STEP) as usize {
        battle.step();
        let mut characters = Vec::new();
        battle.show(1.0, &mut characters, &mut Vec::new(), &mut Vec::new());
        for (was, c) in before.iter_mut().zip(&characters) {
            let now = c.playback.clip;
            fell += (now == 6 && *was != 6) as u32;
            rose += (now == 7 && *was != 7) as u32;
            *was = now;
        }
    }
    assert!(fell > 20, "{fell} fell in a minute");
    assert!(rose > 15, "{rose} came back in a minute");
}

#[test]
fn every_character_loads_whole() {
    for kind in ARMIES.iter().flatten() {
        let name = kind.file.file;
        let c = Character::load(&Assets, &kind.file).unwrap_or_else(|e| panic!("{e:#}"));
        assert!(c.rig.parents.len() <= MAX_JOINTS);
        assert!(
            c.rig.parents.iter().enumerate().all(|(i, p)| p.is_none_or(|p| (p as usize) < i)),
            "{name}: bone order"
        );
        assert_eq!(c.lods.len(), 4, "{name}");
        assert!(c.lods.windows(2).all(|l| l[1].len() * 10 < l[0].len() * 7), "{name}: levels of detail");
        assert!(c.indices.iter().all(|i| (*i as usize) < c.vertices.len()));
        for v in &c.vertices {
            assert_eq!(v.weights.iter().map(|w| *w as u32).sum::<u32>(), 255, "{name}: weights");
            assert!(v.joints.iter().all(|j| (*j as usize) < c.rig.parents.len()));
        }
        assert_eq!(c.rig.clips.len(), 8);
        for clip in 0..8 {
            let mut play = Playback::new(clip, clip < 2);
            assert!(c.rig.clips[clip as usize].length > 0.1, "{name}: clip {clip}");
            for step in 0..40 {
                play.time = step as f32 * 0.07;
                let mut palette = [Vec4::ZERO; PALETTE_TEXELS];
                c.rig.evaluate(&play, &mut palette);
                // Skinned the way the shader does it, the body stays near where it stands.
                for v in c.vertices.iter().step_by(37) {
                    let p = Vec4::new(v.position[0], v.position[1], v.position[2], 1.0);
                    let at = |row: usize| -> f32 {
                        (0..4)
                            .map(|i| palette[v.joints[i] as usize * 3 + row].dot(p) * v.weights[i] as f32 / 255.0)
                            .sum()
                    };
                    let (x, y, z) = (at(0), at(1), at(2));
                    assert!(
                        x.abs() < 5.0 && z.abs() < 5.0 && (-1.5..6.0).contains(&y),
                        "{name}, clip {clip}: {x} {y} {z}"
                    );
                }
            }
        }
    }
}

/// Between two steps of the battle nothing may run backwards, or everybody trembles.
#[test]
fn poses_only_move_forward() {
    let mut battle = Battle::new(LENGTHS, 60);
    let mut before: Vec<ruster::Instance> = Vec::new();
    for frame in 0..60 * 120 {
        if frame % 4 == 0 {
            battle.step();
        }
        let mut now = Vec::new();
        battle.show((frame % 4) as f32 / 4.0, &mut now, &mut Vec::new(), &mut Vec::new());
        for (i, (a, b)) in before.iter().zip(&now).enumerate() {
            let (p, q) = (a.playback, b.playback);
            if p.clip == q.clip && p.from == q.from && q.time >= 0.05 {
                assert!(q.time >= p.time - 1e-4 && q.blend >= p.blend - 1e-4, "{i} at frame {frame}: {p:?} then {q:?}");
            }
            assert!(b.place.y <= 0.0 && (b.place.y - a.place.y).abs() < 0.03 || b.place.y == 0.0, "{i} sinks in jumps");
        }
        before = now;
    }
}

/// A light that goes out or jumps from one frame to the next flickers.
#[test]
fn lights_fade() {
    let mut battle = Battle::new(LENGTHS, 200);
    let mut before: Vec<ruster::Lamp> = Vec::new();
    let mut seen = 0;
    for frame in 0..30 * 120 {
        if frame % 4 == 0 {
            battle.step();
        }
        let mut now = Vec::new();
        battle.show((frame % 4) as f32 / 4.0, &mut Vec::new(), &mut Vec::new(), &mut now);
        for (a, others) in before.iter().map(|a| (a, &now)).chain(now.iter().map(|b| (b, &before))) {
            seen += 1;
            let follows = others.iter().any(|b| b.place.distance(a.place) < 0.2 && b.colour.distance(a.colour) < 0.12);
            assert!(follows || a.colour.max_element() < 0.12, "frame {frame}: {a:?} against {others:?}");
        }
        before = now;
    }
    assert!(seen > 1000);
}
