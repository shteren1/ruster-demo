//! Where they fight: a walled court put together from a few pieces.

use anyhow::Result;
use glam::{Mat4, Quat, Vec3};
use ruster::{Files, Glow, GlowKind, Lamp, Placed, Prop, Renderer};

use crate::battle::Rng;

/// Of a floor tile and a piece of wall, in metres.
const TILE: f32 = 4.0;
/// Tiles along one side.
const TILES: i32 = 14;

pub struct Arena {
    torches: Vec<Vec3>,
}

impl Arena {
    pub fn build(files: &dyn Files, renderer: &mut Renderer) -> Result<Arena> {
        Arena::lay_out(files, |placed| renderer.set_scenery(placed))
    }

    /// Puts the pieces together and hands them to `take`.
    pub fn lay_out(files: &dyn Files, take: impl FnOnce(&[Placed]) -> Result<()>) -> Result<Arena> {
        let load = |name: &str| Prop::load(files, &format!("dungeon/{name}.glb"));
        let (floor, rocks) = (load("floor_tile_large")?, load("floor_tile_large_rocks")?);
        let (wall, arched, pillar, corner) =
            (load("wall")?, load("wall_arched")?, load("wall_pillar")?, load("wall_corner")?);
        let (torch, column) = (load("torch_mounted")?, load("pillar_decorated")?);
        let (red, blue) = (load("banner_red")?, load("banner_blue")?);
        let (barrel, boxes) = (load("barrel_large")?, load("box_stacked")?);

        let half = TILES as f32 * TILE * 0.5;
        let mut rng = Rng::new(3);
        let mut placed = Vec::new();
        let mut torches = Vec::new();
        for x in 0..TILES {
            for z in 0..TILES {
                let at = Vec3::new((x as f32 + 0.5) * TILE - half, 0.0, (z as f32 + 0.5) * TILE - half);
                let edge = x == 0 || z == 0 || x == TILES - 1 || z == TILES - 1;
                let turn = Quat::from_rotation_y((rng.part() * 4.0).floor() * std::f32::consts::FRAC_PI_2);
                let prop = if edge && rng.part() < 0.35 { &rocks } else { &floor };
                // The walking surface of a tile is a little above its origin.
                placed.push(Placed {
                    prop,
                    place: Mat4::from_rotation_translation(turn, at - Vec3::Y * 0.05),
                    casts_shadow: false,
                });
            }
        }
        for side in 0..4 {
            let turn = Quat::from_rotation_y(side as f32 * std::f32::consts::FRAC_PI_2);
            let mut put = |prop, along: f32, height: f32, inward: f32, spin: f32| {
                let at = turn * Vec3::new(along, height, -half + inward);
                let place = Mat4::from_rotation_translation(turn * Quat::from_rotation_y(spin), at);
                placed.push(Placed { prop, place, casts_shadow: true });
                at
            };
            put(&corner, -half, 0.0, 0.0, 0.0);
            for i in 1..TILES - 1 {
                let along = (i as f32 + 0.5) * TILE - half;
                let prop = match i % 4 {
                    1 => &pillar,
                    3 => &arched,
                    _ => &wall,
                };
                put(prop, along, 0.0, 0.0, 0.0);
                if i % 4 == 1 {
                    let at = put(&torch, along, 2.4, 0.75, 0.0);
                    torches.push(at + turn * Vec3::new(0.0, 0.75, 0.42));
                }
                if i % 4 == 2 {
                    put(if side % 2 == 0 { &red } else { &blue }, along, 0.0, 0.15, 0.0);
                }
            }
            put(&column, -half + 5.0, 0.0, 5.0, 0.0);
            put(&barrel, half - 3.0, 0.0, 2.2, 0.4);
            put(&barrel, half - 5.2, 0.0, 1.9, 1.7);
            put(&boxes, half - 9.0, 0.0, 2.8, 0.3);
        }
        take(&placed)?;
        Ok(Arena { torches })
    }

    /// Flames, and the light of the `lit` torches nearest to `eye`.
    pub fn show(&self, time: f32, eye: Vec3, lit: usize, glows: &mut Vec<Glow>, lamps: &mut Vec<Lamp>) {
        let mut near: Vec<(f32, Lamp)> = Vec::new();
        for (i, place) in self.torches.iter().enumerate() {
            let phase = i as f32 * 1.7;
            let flicker = 0.85 + 0.1 * (time * 11.0 + phase).sin() + 0.05 * (time * 23.0 + phase * 3.0).sin();
            glows.push(Glow {
                place: *place,
                radius: 1.1,
                colour: Vec3::new(1.1, 0.45, 0.12) * (0.55 * flicker),
                kind: GlowKind::Disc,
            });
            for tongue in 0..3 {
                let rise = (time * 1.6 + phase + tongue as f32 / 3.0).fract();
                glows.push(Glow {
                    place: *place + Vec3::new((time * 7.0 + phase).sin() * 0.03, rise * 0.45 - 0.1, 0.0),
                    radius: 0.26 * (1.0 - rise * 0.7),
                    colour: Vec3::new(1.6, 0.75, 0.2) * (1.0 - rise),
                    kind: GlowKind::Disc,
                });
            }
            let lamp = Lamp { place: *place, reach: 9.0, colour: Vec3::new(1.5, 0.7, 0.28) * flicker };
            near.push((place.distance(eye), lamp));
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Dark by the time the next one takes over, so that the change does not show.
        let edge = near.get(lit).map_or(f32::MAX, |(distance, _)| *distance);
        lamps.extend(near.into_iter().take(lit).map(|(distance, lamp)| {
            let strength = ((edge - distance) / 5.0).clamp(0.0, 1.0);
            Lamp { colour: lamp.colour * strength, ..lamp }
        }));
    }
}
