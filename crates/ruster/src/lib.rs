//! A small renderer for large animated crowds.
//!
//! What it is built around:
//! * a character is one skinned mesh, and all characters of one model and level of detail are one instanced draw;
//! * the bone palettes of the whole crowd are one texture, which every GPU since OpenGL ES 3.0 can read;
//! * poses are computed on all cores, and characters that are small on the screen compute theirs less often;
//! * the picture is drawn in one render pass (after one for the shadow map), with depth and samples never stored, because
//!   on a phone the memory traffic costs more than the shading.

pub mod anim;
mod gpu;
mod model;
mod renderer;
mod ui;

pub use anim::Playback;
pub use gpu::Gpu;
pub use model::{Attachment, Character, CharacterFile, Files, Image, Prop, SkinVertex, StaticVertex};
pub use renderer::{
    join, Camera, Chunk, Frame, Glow, GlowKind, Instance, Joined, Lamp, Placed, Renderer, Settings, Stats,
};
pub use ui::Ui;
