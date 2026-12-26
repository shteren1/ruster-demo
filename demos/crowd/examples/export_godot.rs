//! Writes everything the Godot version of the demo needs, so both engines draw the same thing.
//!
//! The characters come out as this engine has them after loading: one mesh with the weapons in it, only the bones that
//! move something, only the clips that are used, and no animation tracks that never change. The battle comes out as a
//! recording, so the other engine does not have to run it.
//!
//!     cargo run --release -p crowd-demo --example export_godot -- comparison/godot/data 100 200 400

use std::path::{Path, PathBuf};

use anyhow::Result;
use crowd::arena::Arena;
use crowd::battle::{Battle, STEP};
use crowd::cast::{Lengths, ARMIES};
use crowd::world::{flight, TORCH_LAMPS};
use glam::Vec3;
use ruster::anim::{JointPose, SAMPLE_RATE};
use ruster::{join, Character, Files, GlowKind, Image};
use serde_json::{json, Value};

const LAMPS: usize = 8;

struct Folder(PathBuf);

impl Files for Folder {
    fn read(&self, path: &str) -> Result<Vec<u8>> {
        Ok(std::fs::read(self.0.join(path))?)
    }
}

/// A binary glTF file in the making.
#[derive(Default)]
struct Glb {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Glb {
    fn view(&mut self, bytes: &[u8]) -> usize {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        self.views.push(json!({"buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len()}));
        self.bin.extend_from_slice(bytes);
        self.views.len() - 1
    }

    fn accessor(&mut self, bytes: &[u8], count: usize, component: u32, kind: &str, normalized: bool) -> usize {
        let view = self.view(bytes);
        self.accessors.push(json!({
            "bufferView": view, "componentType": component, "count": count, "type": kind, "normalized": normalized
        }));
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, data: &[[f32; N]]) -> usize {
        let bytes: Vec<u8> = data.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let kind = ["", "SCALAR", "VEC2", "VEC3", "VEC4"][N];
        let index = self.accessor(&bytes, data.len(), 5126, kind, false);
        let edge = |f: fn(f32, f32) -> f32, from: f32| -> Vec<f32> {
            (0..N).map(|i| data.iter().map(|v| v[i]).fold(from, f)).collect()
        };
        self.accessors[index]["min"] = json!(edge(f32::min, f32::MAX));
        self.accessors[index]["max"] = json!(edge(f32::max, f32::MIN));
        index
    }

    fn bytes4(&mut self, data: &[[u8; 4]], normalized: bool) -> usize {
        self.accessor(data.as_flattened(), data.len(), 5121, "VEC4", normalized)
    }

    fn indices(&mut self, data: &[u32]) -> usize {
        let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.accessor(&bytes, data.len(), 5125, "SCALAR", false)
    }

    fn image(&mut self, image: &Image) -> Result<usize> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&image.rgba)?;
        Ok(self.view(&file))
    }

    fn save(mut self, path: &Path, picture: usize, mut json: Value) -> Result<()> {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        json["asset"] = json!({"version": "2.0"});
        json["buffers"] = json!([{"byteLength": self.bin.len()}]);
        json["bufferViews"] = json!(self.views);
        json["accessors"] = json!(self.accessors);
        json["images"] = json!([{"bufferView": picture, "mimeType": "image/png", "name": "picture"}]);
        json["textures"] = json!([{"source": 0}]);
        json["materials"] = json!([{"name": "all", "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}]);
        json["scene"] = json!(0);
        let mut text = serde_json::to_vec(&json)?;
        text.resize(text.len().next_multiple_of(4), b' ');
        let mut file = Vec::new();
        for word in
            [0x4654_6C67u32, 2, (12 + 8 + text.len() + 8 + self.bin.len()) as u32, text.len() as u32, 0x4E4F_534A]
        {
            file.extend(word.to_le_bytes());
        }
        file.extend(text);
        file.extend((self.bin.len() as u32).to_le_bytes());
        file.extend(0x004E_4942u32.to_le_bytes());
        file.extend(self.bin);
        std::fs::write(path, file)?;
        Ok(())
    }
}

fn unpack(n: [i8; 4]) -> [f32; 3] {
    Vec3::new(n[0] as f32, n[1] as f32, n[2] as f32).normalize_or(Vec3::Y).to_array()
}

/// How the shader is told that the surface glows by itself: u of the second set.
fn glows(n: [i8; 4]) -> [f32; 2] {
    [(n[3] > 0) as u32 as f32, 0.0]
}

fn write_character(c: &Character, path: &Path) -> Result<()> {
    let mut glb = Glb::default();
    let v = &c.vertices;
    let attributes = json!({
        "POSITION": glb.floats(&v.iter().map(|v| v.position).collect::<Vec<_>>()),
        "NORMAL": glb.floats(&v.iter().map(|v| unpack(v.normal)).collect::<Vec<_>>()),
        "TEXCOORD_0": glb.floats(&v.iter().map(|v| v.uv).collect::<Vec<_>>()),
        "TEXCOORD_1": glb.floats(&v.iter().map(|v| glows(v.normal)).collect::<Vec<_>>()),
        "JOINTS_0": glb.bytes4(&v.iter().map(|v| v.joints).collect::<Vec<_>>(), false),
        "WEIGHTS_0": glb.bytes4(&v.iter().map(|v| v.weights).collect::<Vec<_>>(), true),
    });
    let indices = glb.indices(&c.indices[c.lods[0].start as usize..c.lods[0].end as usize]);
    let rig = &c.rig;
    let binds: Vec<u8> =
        rig.inverse_bind.iter().flat_map(|m| m.to_cols_array()).flat_map(|v| v.to_le_bytes()).collect();
    let binds = glb.accessor(&binds, rig.inverse_bind.len(), 5126, "MAT4", false);

    // Node 0 holds everything, 1 the skeleton, 2 the mesh; the bones follow.
    let rest = &rig.clips[0].poses[..rig.parents.len()];
    let mut nodes = vec![
        json!({"name": "Character", "children": [1, 2]}),
        json!({"name": "Rig", "children": [3], "matrix": rig.above_root.to_cols_array()}),
        json!({"name": "Body", "mesh": 0, "skin": 0}),
    ];
    for (joint, pose) in rest.iter().enumerate() {
        let children: Vec<usize> =
            (0..rest.len()).filter(|c| rig.parents[*c] == Some(joint as u8)).map(|c| c + 3).collect();
        let (t, s) = (Vec3::from(pose.t), Vec3::from(pose.s));
        let mut node = json!({
            "name": format!("bone{joint:02}"),
            "translation": t.to_array(), "rotation": pose.r.to_array(), "scale": s.to_array()
        });
        if !children.is_empty() {
            node["children"] = json!(children);
        }
        nodes.push(node);
    }

    // A track that has the value of the skeleton at rest in every clip is left out of all of them.
    let changes = |joint: usize, differs: &dyn Fn(&JointPose, &JointPose) -> bool| {
        rig.clips.iter().any(|clip| clip.poses.chunks(clip.joints).any(|p| differs(&p[joint], &rest[joint])))
    };
    let moves: Vec<[bool; 3]> = (0..rest.len())
        .map(|joint| {
            [
                changes(joint, &|a, b| a.t.distance(b.t) > 1e-4),
                changes(joint, &|a, b| a.r.dot(b.r).abs() < 0.999_999),
                changes(joint, &|a, b| a.s.distance(b.s) > 1e-3),
            ]
        })
        .collect();
    let mut animations = Vec::new();
    for (number, clip) in rig.clips.iter().enumerate() {
        let times: Vec<[f32; 1]> = (0..clip.frames).map(|f| [(f as f32 / SAMPLE_RATE).min(clip.length)]).collect();
        let input = glb.floats(&times);
        let (mut samplers, mut channels) = (Vec::new(), Vec::new());
        for (joint, [translates, turns, scales]) in moves.iter().copied().enumerate() {
            let poses = || clip.poses.iter().skip(joint).step_by(clip.joints);
            let mut add = |path: &str, output: usize| {
                samplers.push(json!({"input": input, "output": output, "interpolation": "LINEAR"}));
                channels.push(json!({"sampler": samplers.len() - 1, "target": {"node": joint + 3, "path": path}}));
            };
            if translates {
                add("translation", glb.floats(&poses().map(|p| Vec3::from(p.t).to_array()).collect::<Vec<_>>()));
            }
            if turns {
                add("rotation", glb.floats(&poses().map(|p| p.r.normalize().to_array()).collect::<Vec<_>>()));
            }
            if scales {
                add("scale", glb.floats(&poses().map(|p| Vec3::from(p.s).to_array()).collect::<Vec<_>>()));
            }
        }
        animations.push(json!({"name": format!("move{number}"), "samplers": samplers, "channels": channels}));
    }
    let tracks: usize = moves.iter().flatten().filter(|m| **m).count();
    println!("{}: {} vertices, {} bones, {tracks} tracks", path.display(), v.len(), rest.len());
    let picture = glb.image(&c.image)?;
    let joints: Vec<usize> = (3..3 + rest.len()).collect();
    let json = json!({
        "nodes": nodes,
        "scenes": [{"nodes": [0]}],
        "skins": [{"joints": joints, "inverseBindMatrices": binds, "skeleton": 3}],
        "meshes": [{"primitives": [{"attributes": attributes, "indices": indices, "material": 0}]}],
        "animations": animations,
    });
    glb.save(path, picture, json)
}

fn write_arena(files: &dyn Files, path: &Path) -> Result<Arena> {
    Arena::lay_out(files, |placed| {
        let joined = join(placed)?;
        let mut glb = Glb::default();
        let (mut meshes, mut nodes) = (Vec::new(), Vec::new());
        for (number, chunk) in joined.chunks.iter().enumerate() {
            let all = &joined.indices[chunk.indices.start as usize..chunk.indices.end as usize];
            let first = *all.iter().min().unwrap_or(&0);
            let last = *all.iter().max().unwrap_or(&0);
            let v = &joined.vertices[first as usize..=last as usize];
            let attributes = json!({
                "POSITION": glb.floats(&v.iter().map(|v| v.position).collect::<Vec<_>>()),
                "NORMAL": glb.floats(&v.iter().map(|v| unpack(v.normal)).collect::<Vec<_>>()),
                "TEXCOORD_0": glb.floats(&v.iter().map(|v| v.uv).collect::<Vec<_>>()),
                "TEXCOORD_1": glb.floats(&v.iter().map(|v| glows(v.normal)).collect::<Vec<_>>()),
            });
            let indices = glb.indices(&all.iter().map(|i| i - first).collect::<Vec<_>>());
            meshes.push(json!({"primitives": [{"attributes": attributes, "indices": indices, "material": 0}]}));
            let name = if chunk.casts_shadow { "casts" } else { "flat" };
            nodes.push(json!({"name": format!("{name}{number:02}"), "mesh": number}));
        }
        println!("{}: {} pieces", path.display(), nodes.len());
        let picture = glb.image(&placed[0].prop.image)?;
        let all: Vec<usize> = (0..nodes.len()).collect();
        glb.save(path, picture, json!({"nodes": nodes, "scenes": [{"nodes": all}], "meshes": meshes}))
    })
}

/// All numbers are 32-bit floats: steps, characters, most glows, seconds per step, reach; model and size of every
/// character; the length of every step; then the steps: camera, lamps, characters, number of glows, glows.
fn write_battle(arena: &Arena, lengths: Lengths, count: usize, path: &Path) -> Result<()> {
    let mut battle = Battle::new(lengths, count);
    // Enough for a benchmark of a minute; shorter where the file would get large.
    let seconds = if count > 200 { 40.0 } else { 66.0 };
    let steps = (seconds / STEP) as usize;
    let (mut lengths_of, mut body, mut most) = (Vec::new(), Vec::<f32>::new(), 0);
    let mut before: Vec<(u8, f32, u32)> = vec![(255, 0.0, 0); count];
    let mut head = Vec::new();
    for step in 0..steps {
        let time = step as f32 * STEP;
        let eye = flight(time, battle.radius(), 0.0, 0.0, 1.0).eye;
        let (mut characters, mut glows, mut lamps) = (Vec::new(), Vec::new(), Vec::new());
        arena.show(time, eye, TORCH_LAMPS, &mut glows, &mut lamps);
        battle.show(1.0, &mut characters, &mut glows, &mut lamps);
        if step == 0 {
            head = characters.iter().flat_map(|c| [c.model as f32, c.size]).collect();
        }
        let start = body.len();
        body.extend(eye.to_array());
        for i in 0..LAMPS {
            let lamp = lamps.get(i);
            body.extend(lamp.map_or([0.0, 0.0, 0.0, 1.0], |l| l.place.extend(l.reach).to_array()));
            body.extend(lamp.map_or([0.0; 4], |l| l.colour.extend(0.0).to_array()));
        }
        for (c, (clip, at, started)) in characters.iter().zip(&mut before) {
            // Another number whenever a clip starts, the same one again included.
            if c.playback.clip != *clip || c.playback.time < *at {
                *started += 1;
            }
            (*clip, *at) = (c.playback.clip, c.playback.time);
            body.extend([c.place.x, c.place.y, c.place.z, c.yaw, c.flash, *clip as f32, *started as f32]);
        }
        body.push(glows.len() as f32);
        most = most.max(glows.len());
        for glow in &glows {
            let (kind, along) = match glow.kind {
                GlowKind::Disc => (0.0, Vec3::ZERO),
                GlowKind::Streak(along) => (1.0, along),
                GlowKind::Ring => (2.0, Vec3::ZERO),
            };
            body.extend(glow.place.extend(glow.radius).to_array());
            body.extend(glow.colour.extend(kind).to_array());
            body.extend(along.extend(0.0).to_array());
        }
        lengths_of.push((body.len() - start) as f32);
        battle.step();
    }
    let mut all = vec![steps as f32, count as f32, most as f32, STEP, battle.radius()];
    all.extend(head);
    all.extend(lengths_of);
    all.extend(body);
    std::fs::write(path, all.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())?;
    println!("{}: {steps} steps, at most {most} glows, {:.1} MB", path.display(), all.len() as f32 * 4e-6);
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let to = PathBuf::from(args.next().unwrap_or_else(|| "comparison/godot/data".into()));
    let mut counts: Vec<usize> = args.map(|a| a.parse()).collect::<Result<_, _>>()?;
    if counts.is_empty() {
        counts = vec![crowd::bench::CROWD];
    }
    std::fs::create_dir_all(&to)?;
    let files = Folder(PathBuf::from("assets"));
    let mut lengths = Lengths::default();
    for (i, kind) in ARMIES.iter().flatten().enumerate() {
        let character = Character::load(&files, &kind.file)?;
        for (slot, clip) in lengths[i / 4][i % 4].iter_mut().zip(&character.rig.clips) {
            *slot = clip.length;
        }
        write_character(&character, &to.join(format!("character{i}.glb")))?;
    }
    let arena = write_arena(&files, &to.join("arena.glb"))?;
    for count in counts {
        write_battle(&arena, lengths, count, &to.join(format!("battle{count}.bin")))?;
    }
    Ok(())
}
