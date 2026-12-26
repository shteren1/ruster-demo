//! Skeletal animation on the CPU: sample one or two clips, blend them, walk the skeleton once and write the palette.
//!
//! A palette is three `vec4` rows per bone in model space. Where the character stands is not part of it, so one that is
//! far away can keep a pose for a few frames and still move smoothly.

use crate::model::SkinVertex;
use glam::{Mat4, Quat, Vec3, Vec3A, Vec4};

/// Clips are stored as whole poses at this rate, so sampling is two array reads instead of a search per bone.
pub const SAMPLE_RATE: f32 = 30.0;
/// Bones per character after the ones that move nothing are dropped.
pub const MAX_JOINTS: usize = 32;
/// `vec4`s one character takes in the palette texture.
pub const PALETTE_TEXELS: usize = MAX_JOINTS * 3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointPose {
    pub t: Vec3A,
    pub r: Quat,
    pub s: Vec3A,
}

impl JointPose {
    fn mix(&self, other: &JointPose, part: f32) -> JointPose {
        JointPose { t: self.t.lerp(other.t, part), r: self.r.lerp(other.r, part), s: self.s.lerp(other.s, part) }
    }
}

pub struct Clip {
    pub frames: usize,
    pub joints: usize,
    /// In seconds.
    pub length: f32,
    pub poses: Vec<JointPose>,
}

/// Two neighbouring poses of a clip and how far the moment lies between them.
struct Moment<'a> {
    first: &'a [JointPose],
    next: &'a [JointPose],
    part: f32,
}

impl Clip {
    fn at(&self, time: f32, looping: bool) -> Moment<'_> {
        let wraps = looping && self.length > 0.0;
        let time = if wraps { time.rem_euclid(self.length) } else { time.clamp(0.0, self.length) };
        let at = time * SAMPLE_RATE;
        let first = (at as usize).min(self.frames - 1);
        let next = (first + 1).min(self.frames - 1);
        let pose = |frame: usize| &self.poses[frame * self.joints..(frame + 1) * self.joints];
        Moment { first: pose(first), next: pose(next), part: at - first as f32 }
    }
}

impl Moment<'_> {
    fn joint(&self, joint: usize) -> JointPose {
        self.first[joint].mix(&self.next[joint], self.part)
    }
}

/// What a character is playing: a clip, and the one it is coming from while they blend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playback {
    pub clip: u8,
    pub looping: bool,
    pub time: f32,
    pub from: u8,
    pub from_looping: bool,
    pub from_time: f32,
    /// 0: all of `from`. 1: all of `clip`.
    pub blend: f32,
}

impl Playback {
    pub fn new(clip: u8, looping: bool) -> Playback {
        Playback { clip, looping, time: 0.0, from: clip, from_looping: looping, from_time: 0.0, blend: 1.0 }
    }

    /// Blends over to another clip. In the middle of a blend it starts from the clip that shows more.
    pub fn play(&mut self, clip: u8, looping: bool) {
        if self.blend >= 0.5 {
            (self.from, self.from_looping, self.from_time) = (self.clip, self.looping, self.time);
        }
        (self.clip, self.looping, self.time, self.blend) = (clip, looping, 0.0, 0.0);
    }

    pub fn advance(&mut self, dt: f32, blend_seconds: f32) {
        self.time += dt;
        self.from_time += dt;
        self.blend = (self.blend + dt / blend_seconds).min(1.0);
    }
}

pub struct Rig {
    pub above_root: Mat4,
    /// Parents come before their children; only the first has none.
    pub parents: Vec<Option<u8>>,
    pub inverse_bind: Vec<Mat4>,
    pub clips: Vec<Clip>,
}

impl Rig {
    /// The greatest distance from `middle` that a part of the body gets to in any clip.
    pub fn reach(&self, vertices: &[SkinVertex], middle: Vec3) -> f32 {
        // Around every bone, the vertices that follow it.
        let mut around = [0.0f32; MAX_JOINTS];
        for v in vertices {
            for (joint, weight) in v.joints.iter().zip(v.weights) {
                if weight > 0 {
                    let place = self.inverse_bind[*joint as usize].transform_point3(v.position.into());
                    around[*joint as usize] = around[*joint as usize].max(place.length());
                }
            }
        }
        let mut reach = 0.0f32;
        for clip in &self.clips {
            for poses in clip.poses.chunks(clip.joints) {
                let mut world = [Mat4::IDENTITY; MAX_JOINTS];
                for (joint, (parent, pose)) in self.parents.iter().zip(poses).enumerate() {
                    let above = parent.map_or(self.above_root, |p| world[p as usize]);
                    world[joint] = above * Mat4::from_scale_rotation_translation(pose.s.into(), pose.r, pose.t.into());
                    reach = reach.max(world[joint].w_axis.truncate().distance(middle) + around[joint]);
                }
            }
        }
        reach
    }

    /// Writes the palette of one character: three rows per bone.
    pub fn evaluate(&self, play: &Playback, out: &mut [Vec4]) {
        let clip = self.clips[play.clip as usize].at(play.time, play.looping);
        let from = (play.blend < 1.0).then(|| self.clips[play.from as usize].at(play.from_time, play.from_looping));
        // Ease in and out, so a change of clip has no visible corner.
        let part = play.blend * play.blend * (3.0 - 2.0 * play.blend);
        let mut world = [Mat4::IDENTITY; MAX_JOINTS];
        for (joint, parent) in self.parents.iter().enumerate() {
            let mut pose = clip.joint(joint);
            if let Some(from) = &from {
                pose = from.joint(joint).mix(&pose, part);
            }
            let above = parent.map_or(self.above_root, |p| world[p as usize]);
            world[joint] = above * Mat4::from_scale_rotation_translation(pose.s.into(), pose.r, pose.t.into());
            let skin = (world[joint] * self.inverse_bind[joint]).transpose();
            out[joint * 3] = skin.x_axis;
            out[joint * 3 + 1] = skin.y_axis;
            out[joint * 3 + 2] = skin.z_axis;
        }
    }
}
