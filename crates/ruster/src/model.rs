//! glTF loading.
//!
//! A character file becomes one mesh: its skinned parts, the rigid parts that hang on a bone (weapons, hats, capes) and
//! any extra attachment are joined into one vertex buffer with one bone palette, so a character is one draw per level of
//! detail however many parts it was modelled from. Bones that move no vertex (IK targets, control bones) are dropped.

use std::collections::HashMap;
use std::ops::Range;

use anyhow::{anyhow, bail, Context, Result};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3, Vec3A};
use gltf::animation::util::ReadOutputs;
use gltf::buffer::Source as BufferSource;
use gltf::image::Source as ImageSource;
use meshopt::{SimplifyOptions, VertexDataAdapter};

use crate::anim::{Clip, JointPose, Rig, MAX_JOINTS, SAMPLE_RATE};

/// Where the files come from: a folder on a PC, the package on a phone.
pub trait Files: Sync {
    fn read(&self, path: &str) -> Result<Vec<u8>>;
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, Pod, Zeroable)]
pub struct SkinVertex {
    pub position: [f32; 3],
    /// xyz: the normal. w: 127 where the surface glows by itself, else 0.
    pub normal: [i8; 4],
    pub uv: [f32; 2],
    pub joints: [u8; 4],
    pub weights: [u8; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, Pod, Zeroable)]
pub struct StaticVertex {
    pub position: [f32; 3],
    pub normal: [i8; 4],
    pub uv: [f32; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// sRGB, 4 bytes per texel.
    pub rgba: Vec<u8>,
}

/// Something to put into the hand (or on any other bone) of a character.
#[derive(Debug, Clone, Copy)]
pub struct Attachment<'a> {
    pub file: &'a str,
    pub joint: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct CharacterFile<'a> {
    pub file: &'a str,
    /// Parts of the file that this character does not carry.
    pub without: &'a [&'a str],
    pub with: &'a [Attachment<'a>],
    /// The clips to keep, in the order the game refers to them.
    pub clips: &'a [&'a str],
}

/// Triangles kept by each level of detail, as a share of the full mesh.
const LOD_SHARES: [f32; 3] = [0.45, 0.2, 0.08];
/// How far a level may stray from the full shape, as a share of the character's size.
const LOD_ERRORS: [f32; 3] = [0.01, 0.03, 0.08];

pub struct Character {
    pub vertices: Vec<SkinVertex>,
    pub indices: Vec<u32>,
    /// Ranges of `indices`, from the full mesh to the coarsest.
    pub lods: Vec<Range<u32>>,
    pub image: Image,
    pub rig: Rig,
    pub height: f32,
    /// How far from the middle of the standing body any clip takes a part of it.
    pub reach: f32,
}

pub struct Prop {
    pub vertices: Vec<StaticVertex>,
    pub indices: Vec<u32>,
    pub image: Image,
}

struct File {
    document: gltf::Document,
    buffers: Vec<Vec<u8>>,
    folder: String,
}

impl File {
    fn open(files: &dyn Files, path: &str) -> Result<File> {
        let gltf = gltf::Gltf::from_slice(&files.read(path)?).with_context(|| format!("{path} is not glTF"))?;
        let folder = path.rfind('/').map_or(String::new(), |i| path[..=i].to_string());
        let mut blob = gltf.blob;
        let mut buffers = Vec::new();
        for buffer in gltf.document.buffers() {
            buffers.push(match buffer.source() {
                BufferSource::Bin => blob.take().ok_or_else(|| anyhow!("{path} has no binary part"))?,
                BufferSource::Uri(uri) => files.read(&format!("{folder}{uri}"))?,
            });
        }
        Ok(File { document: gltf.document, buffers, folder })
    }

    fn image(&self, files: &dyn Files) -> Result<Image> {
        let image = self.document.images().next().ok_or_else(|| anyhow!("no texture"))?;
        match image.source() {
            ImageSource::View { view, .. } => {
                decode_png(&self.buffers[view.buffer().index()][view.offset()..view.offset() + view.length()])
            }
            ImageSource::Uri { uri, .. } => decode_png(&files.read(&format!("{}{uri}", self.folder))?),
        }
    }

    /// World matrix of every node and the parent of each.
    fn nodes(&self) -> (Vec<Mat4>, Vec<Option<usize>>) {
        let count = self.document.nodes().len();
        let (mut world, mut parent) = (vec![Mat4::IDENTITY; count], vec![None; count]);
        let mut open: Vec<(gltf::Node, Mat4)> =
            self.document.scenes().flat_map(|s| s.nodes()).map(|n| (n, Mat4::IDENTITY)).collect();
        while let Some((node, above)) = open.pop() {
            let here = above * Mat4::from_cols_array_2d(&node.transform().matrix());
            world[node.index()] = here;
            for child in node.children() {
                parent[child.index()] = Some(node.index());
                open.push((child, here));
            }
        }
        (world, parent)
    }
}

/// The geometry of one primitive as the file has it.
struct Part {
    /// Of a part that has no texture.
    colour: Option<[u8; 4]>,
    vertices: Vec<StaticVertex>,
    indices: Vec<u32>,
    joints: Vec<[u16; 4]>,
    weights: Vec<[f32; 4]>,
}

fn read_part(file: &File, primitive: &gltf::Primitive) -> Result<Part> {
    let reader = primitive.reader(|b| file.buffers.get(b.index()).map(Vec::as_slice));
    let positions: Vec<[f32; 3]> = reader.read_positions().ok_or_else(|| anyhow!("no positions"))?.collect();
    let normals: Vec<[f32; 3]> = reader.read_normals().ok_or_else(|| anyhow!("no normals"))?.collect();
    let uvs: Vec<[f32; 2]> = match reader.read_tex_coords(0) {
        Some(uvs) => uvs.into_f32().collect(),
        None => vec![[0.0; 2]; positions.len()],
    };
    let material = primitive.material();
    let surface = material.pbr_metallic_roughness();
    let textured = surface.base_color_texture().is_some();
    let emissive = Vec3::from(material.emissive_factor());
    let glows = emissive.max_element() > 0.0;
    let colour = if glows { emissive } else { Vec3::from_slice(&surface.base_color_factor()[..3]) };
    if textured && colour != Vec3::ONE {
        log::warn!("material {:?}: a colour on top of a texture is not supported", material.name().unwrap_or(""));
    }
    let vertices = (0..positions.len())
        .map(|i| StaticVertex {
            position: positions[i],
            normal: pack_normal(Vec3::from(normals[i]), glows),
            uv: uvs[i],
        })
        .collect();
    Ok(Part {
        colour: (!textured).then(|| [unorm(colour.x), unorm(colour.y), unorm(colour.z), 255]),
        vertices,
        indices: match reader.read_indices() {
            Some(indices) => indices.into_u32().collect(),
            None => (0..positions.len() as u32).collect(),
        },
        joints: reader.read_joints(0).map_or(Vec::new(), |j| j.into_u16().collect()),
        weights: reader.read_weights(0).map_or(Vec::new(), |w| w.into_f32().collect()),
    })
}

fn unorm(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn pack_normal(n: Vec3, glows: bool) -> [i8; 4] {
    let n = n.normalize_or_zero() * 127.0;
    [n.x.round() as i8, n.y.round() as i8, n.z.round() as i8, if glows { 127 } else { 0 }]
}

fn unpack_normal(n: [i8; 4]) -> Vec3 {
    Vec3::new(n[0] as f32, n[1] as f32, n[2] as f32) / 127.0
}

pub(crate) fn move_vertex(v: StaticVertex, by: Mat4) -> StaticVertex {
    let normal = by.inverse().transpose().transform_vector3(unpack_normal(v.normal));
    StaticVertex {
        position: by.transform_point3(v.position.into()).into(),
        normal: pack_normal(normal, v.normal[3] != 0),
        ..v
    }
}

/// The influences of a vertex, strongest first, as bytes that add up to 255. The shader stops reading at the first zero.
fn pack_influences(joints: [u16; 4], weights: [f32; 4], slots: &HashMap<usize, u8>) -> ([u8; 4], [u8; 4]) {
    let mut pairs: Vec<(u8, f32)> =
        (0..4).filter(|&i| weights[i] > 0.0).map(|i| (slots[&(joints[i] as usize)], weights[i])).collect();
    pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
    let total: f32 = pairs.iter().map(|p| p.1).sum();
    let (mut j, mut w) = ([0u8; 4], [0u8; 4]);
    let mut left = 255i32;
    for (i, (joint, weight)) in pairs.iter().enumerate() {
        let byte = ((weight / total * 255.0).round() as i32).min(left);
        j[i] = *joint;
        w[i] = byte as u8;
        left -= byte;
    }
    w[0] = (w[0] as i32 + left).clamp(0, 255) as u8;
    (j, w)
}

impl Character {
    pub fn load(files: &dyn Files, what: &CharacterFile) -> Result<Character> {
        Self::load_inner(files, what).with_context(|| format!("loading {}", what.file))
    }

    fn load_inner(files: &dyn Files, what: &CharacterFile) -> Result<Character> {
        let file = File::open(files, what.file)?;
        let (world, parent) = file.nodes();
        let skin = file.document.skins().next().ok_or_else(|| anyhow!("no skeleton"))?;
        let joint_nodes: Vec<usize> = skin.joints().map(|n| n.index()).collect();
        let joint_names: Vec<String> = skin.joints().map(|n| n.name().unwrap_or("").to_string()).collect();
        let joint_of_node: HashMap<usize, usize> = joint_nodes.iter().enumerate().map(|(j, &n)| (n, j)).collect();
        let inverse_bind: Vec<Mat4> = skin
            .reader(|b| file.buffers.get(b.index()).map(Vec::as_slice))
            .read_inverse_bind_matrices()
            .ok_or_else(|| anyhow!("no bind pose"))?
            .map(|m| Mat4::from_cols_array_2d(&m))
            .collect();

        // Gather the parts. A rigid one is moved into the bind pose of its bone and follows that bone alone.
        let mut parts: Vec<Part> = Vec::new();
        for node in file.document.nodes() {
            let Some(mesh) = node.mesh() else { continue };
            if what.without.contains(&node.name().unwrap_or("")) {
                continue;
            }
            for primitive in mesh.primitives() {
                let mut part = read_part(&file, &primitive)?;
                if node.skin().is_none() {
                    let mut up = parent[node.index()];
                    while let Some(n) = up.filter(|n| !joint_of_node.contains_key(n)) {
                        up = parent[n];
                    }
                    let bone = up.ok_or_else(|| anyhow!("{:?} hangs on no bone", node.name()))?;
                    let to_bone = world[bone].inverse() * world[node.index()];
                    let joint = joint_of_node[&bone];
                    part = hang(part, joint, inverse_bind[joint].inverse() * to_bone);
                }
                parts.push(part);
            }
        }
        for extra in what.with {
            let joint = joint_names
                .iter()
                .position(|n| n == extra.joint)
                .ok_or_else(|| anyhow!("no bone named {}", extra.joint))?;
            let thing = File::open(files, extra.file)?;
            let (places, _) = thing.nodes();
            for node in thing.document.nodes() {
                let Some(mesh) = node.mesh() else { continue };
                for primitive in mesh.primitives() {
                    let part = read_part(&thing, &primitive).with_context(|| extra.file.to_string())?;
                    parts.push(hang(part, joint, inverse_bind[joint].inverse() * places[node.index()]));
                }
            }
        }

        // Keep the bones that move something, and everything above them, parents before children.
        let mut wanted = vec![false; joint_nodes.len()];
        for part in &parts {
            for (joints, weights) in part.joints.iter().zip(&part.weights) {
                for i in 0..4 {
                    if weights[i] > 0.0 {
                        wanted[joints[i] as usize] = true;
                    }
                }
            }
        }
        for j in 0..wanted.len() {
            let mut up = if wanted[j] { parent[joint_nodes[j]] } else { None };
            while let Some(&above) = up.and_then(|n| joint_of_node.get(&n)) {
                wanted[above] = true;
                up = parent[joint_nodes[above]];
            }
        }
        let depth = |j: usize| std::iter::successors(parent[joint_nodes[j]], |&n| parent[n]).count();
        let mut kept: Vec<usize> = (0..wanted.len()).filter(|&j| wanted[j]).collect();
        kept.sort_by_key(|&j| depth(j));
        if kept.is_empty() || kept.len() > MAX_JOINTS {
            bail!("{} bones move the mesh; 1 to {MAX_JOINTS} are supported", kept.len());
        }
        let mut image = file.image(files)?;
        paint(&mut parts, &mut image)?;
        let slots: HashMap<usize, u8> = kept.iter().enumerate().map(|(slot, &j)| (j, slot as u8)).collect();

        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for part in &parts {
            if part.joints.len() != part.vertices.len() || part.weights.len() != part.vertices.len() {
                bail!("a skinned part has no bone weights");
            }
            let first = vertices.len() as u32;
            indices.extend(part.indices.iter().map(|i| i + first));
            for (i, v) in part.vertices.iter().enumerate() {
                let (joints, weights) = pack_influences(part.joints[i], part.weights[i], &slots);
                vertices.push(SkinVertex { position: v.position, normal: v.normal, uv: v.uv, joints, weights });
            }
        }

        // The skeleton, and the clips sampled at a fixed rate.
        let mut parents = Vec::new();
        for &j in &kept {
            let above = parent[joint_nodes[j]].and_then(|n| joint_of_node.get(&n)).map(|p| slots[p]);
            if above.is_none() && !parents.is_empty() {
                bail!("the skeleton has more than one root");
            }
            parents.push(above);
        }
        let nodes: Vec<gltf::Node> = file.document.nodes().collect();
        let rest: Vec<JointPose> = kept
            .iter()
            .map(|&j| {
                let (t, r, s) = nodes[joint_nodes[j]].transform().decomposed();
                JointPose { t: t.into(), r: Quat::from_array(r), s: s.into() }
            })
            .collect();
        let slot_of_node: HashMap<usize, usize> =
            kept.iter().enumerate().map(|(slot, &j)| (joint_nodes[j], slot)).collect();
        let mut clips = Vec::new();
        for name in what.clips {
            let animation = file
                .document
                .animations()
                .find(|a| a.name() == Some(name))
                .ok_or_else(|| anyhow!("no clip named {name}"))?;
            clips.push(read_clip(&file, &animation, &rest, &slot_of_node));
        }
        let rig = Rig {
            above_root: parent[joint_nodes[kept[0]]].map_or(Mat4::IDENTITY, |n| world[n]),
            parents,
            inverse_bind: kept.iter().map(|&j| inverse_bind[j]).collect(),
            clips,
        };

        let height = vertices.iter().map(|v| v.position[1]).fold(0.0, f32::max);
        let reach = rig.reach(&vertices, Vec3::Y * (height * 0.5));
        let (vertices, indices, lods) = build_lods(vertices, indices)?;
        Ok(Character { vertices, indices, lods, image, rig, height, reach })
    }
}

/// Gives the parts without a texture a patch of their colour below the texture of the others. So a vertex has no colour, and
/// nothing has to carry one to every pixel: on a phone each such value costs more than the light it is for.
fn paint(parts: &mut [Part], image: &mut Image) -> Result<()> {
    /// Edge of a patch in texels: the coarsest of the four levels of the texture still has two of them.
    const PATCH: u32 = 16;
    let mut colours: Vec<[u8; 4]> = parts.iter().filter_map(|p| p.colour).collect();
    colours.sort();
    colours.dedup();
    if colours.is_empty() {
        return Ok(());
    }
    if colours.len() as u32 > image.width / PATCH {
        bail!("{} plain colours are more than fit below the texture", colours.len());
    }
    let above = image.height;
    image.height += PATCH;
    for _ in 0..PATCH {
        // What is left of the row repeats the last colour.
        let of = |x: u32| colours[((x / PATCH) as usize).min(colours.len() - 1)];
        image.rgba.extend((0..image.width).flat_map(of));
    }
    for part in parts {
        let patch = part.colour.and_then(|c| colours.iter().position(|o| *o == c));
        for v in &mut part.vertices {
            v.uv = match patch {
                Some(i) => [
                    (i as f32 + 0.5) * PATCH as f32 / image.width as f32,
                    (above as f32 + 0.5 * PATCH as f32) / image.height as f32,
                ],
                None => [v.uv[0], v.uv[1] * above as f32 / image.height as f32],
            };
        }
    }
    Ok(())
}

fn hang(part: Part, joint: usize, to_bind: Mat4) -> Part {
    let count = part.vertices.len();
    Part {
        colour: part.colour,
        vertices: part.vertices.into_iter().map(|v| move_vertex(v, to_bind)).collect(),
        indices: part.indices,
        joints: vec![[joint as u16, 0, 0, 0]; count],
        weights: vec![[1.0, 0.0, 0.0, 0.0]; count],
    }
}

fn read_clip(file: &File, animation: &gltf::Animation, rest: &[JointPose], slots: &HashMap<usize, usize>) -> Clip {
    enum Track {
        Move(Vec<Vec3A>),
        Turn(Vec<Quat>),
        Scale(Vec<Vec3A>),
    }
    let mut tracks = Vec::new();
    let mut length = 0.0f32;
    for channel in animation.channels() {
        let reader = channel.reader(|b| file.buffers.get(b.index()).map(Vec::as_slice));
        let (Some(times), Some(values)) = (reader.read_inputs(), reader.read_outputs()) else { continue };
        let times: Vec<f32> = times.collect();
        length = length.max(times.last().copied().unwrap_or(0.0));
        let Some(&slot) = slots.get(&channel.target().node().index()) else { continue };
        let track = match values {
            ReadOutputs::Translations(v) => Track::Move(v.map(Vec3A::from).collect()),
            ReadOutputs::Rotations(v) => Track::Turn(v.into_f32().map(Quat::from_array).collect()),
            ReadOutputs::Scales(v) => Track::Scale(v.map(Vec3A::from).collect()),
            ReadOutputs::MorphTargetWeights(_) => continue,
        };
        tracks.push((slot, times, track));
    }
    let frames = (length * SAMPLE_RATE).round() as usize + 1;
    let mut poses = Vec::with_capacity(frames * rest.len());
    for frame in 0..frames {
        let first = poses.len();
        poses.extend_from_slice(rest);
        let time = (frame as f32 / SAMPLE_RATE).min(length);
        for (slot, times, track) in &tracks {
            let next = times.partition_point(|t| *t < time).min(times.len() - 1);
            let last = next.saturating_sub(1);
            let span = times[next] - times[last];
            let part = if span > 0.0 { ((time - times[last]) / span).clamp(0.0, 1.0) } else { 0.0 };
            let pose = &mut poses[first + slot];
            match track {
                Track::Move(v) => pose.t = v[last].lerp(v[next], part),
                Track::Turn(v) => pose.r = v[last].slerp(v[next], part),
                Track::Scale(v) => pose.s = v[last].lerp(v[next], part),
            }
        }
    }
    Clip { frames, joints: rest.len(), length: (frames - 1) as f32 / SAMPLE_RATE, poses }
}

type Mesh = (Vec<SkinVertex>, Vec<u32>, Vec<Range<u32>>);

/// Coarser index lists over the same vertices, so every level shares one vertex buffer and the skin stays untouched.
fn build_lods(vertices: Vec<SkinVertex>, full: Vec<u32>) -> Result<Mesh> {
    let (mut vertices, full) = weld(&vertices, &full);
    if vertices.len() > 1 << 16 {
        bail!("{} vertices are more than a 16-bit index reaches", vertices.len());
    }
    let mut levels = vec![meshopt::optimize_vertex_cache(&full, vertices.len())];
    let attributes: Vec<f32> = vertices
        .iter()
        .flat_map(|v| {
            let n = unpack_normal(v.normal);
            [n.x, n.y, n.z, v.uv[0], v.uv[1]]
        })
        .collect();
    let free = vec![false; vertices.len()];
    for (share, error) in LOD_SHARES.iter().zip(LOD_ERRORS) {
        let target = (full.len() as f32 * share) as usize / 3 * 3;
        let positions = VertexDataAdapter::new(bytemuck::cast_slice(&vertices), std::mem::size_of::<SkinVertex>(), 0)
            .map_err(|e| anyhow!("{e:?}"))?;
        let level = meshopt::simplify_with_attributes_and_locks(
            &full,
            &positions,
            &attributes,
            &[0.15, 0.15, 0.15, 0.6, 0.6],
            5 * 4,
            &free,
            target,
            error,
            SimplifyOptions::Permissive | SimplifyOptions::Prune,
            None,
        );
        if level.is_empty() || level.len() >= levels[levels.len() - 1].len() {
            break;
        }
        levels.push(meshopt::optimize_vertex_cache(&level, vertices.len()));
    }
    let mut lods = Vec::new();
    let mut indices = Vec::new();
    for level in &levels {
        lods.push(indices.len() as u32..(indices.len() + level.len()) as u32);
        indices.extend_from_slice(level);
    }
    pack(&mut vertices, &mut indices, &lods);
    Ok((vertices, indices, lods))
}

/// Vertices that are the same become one.
pub(crate) fn weld<V: Pod + Default>(vertices: &[V], indices: &[u32]) -> (Vec<V>, Vec<u32>) {
    let (count, remap) = meshopt::generate_vertex_remap(vertices, Some(indices));
    (
        meshopt::remap_vertex_buffer(vertices, count, &remap),
        meshopt::remap_index_buffer(Some(indices), indices.len(), &remap),
    )
}

/// Puts the vertices in the order in which the levels read them, the coarsest first: its few vertices then lie side by side
/// instead of scattered among those that only the finer levels have.
pub(crate) fn pack<V: Pod + Default>(vertices: &mut Vec<V>, indices: &mut [u32], levels: &[Range<u32>]) {
    let mut place = vec![u32::MAX; vertices.len()];
    let mut packed = Vec::with_capacity(vertices.len());
    for level in levels.iter().rev() {
        for index in &mut indices[level.start as usize..level.end as usize] {
            let old = *index as usize;
            if place[old] == u32::MAX {
                place[old] = packed.len() as u32;
                packed.push(vertices[old]);
            }
            *index = place[old];
        }
    }
    *vertices = packed;
}

impl Prop {
    pub fn load(files: &dyn Files, path: &str) -> Result<Prop> {
        let file = File::open(files, path)?;
        let (world, _) = file.nodes();
        let (mut parts, mut places) = (Vec::new(), Vec::new());
        for node in file.document.nodes() {
            let Some(mesh) = node.mesh() else { continue };
            for primitive in mesh.primitives() {
                parts.push(read_part(&file, &primitive).with_context(|| path.to_string())?);
                places.push(world[node.index()]);
            }
        }
        let mut image = file.image(files)?;
        paint(&mut parts, &mut image).with_context(|| path.to_string())?;
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for (part, place) in parts.into_iter().zip(places) {
            let first = vertices.len() as u32;
            indices.extend(part.indices.iter().map(|i| i + first));
            vertices.extend(part.vertices.into_iter().map(|v| move_vertex(v, place)));
        }
        Ok(Prop { vertices, indices, image })
    }
}

fn decode_png(bytes: &[u8]) -> Result<Image> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info()?;
    let mut data = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut data)?;
    data.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => data,
        png::ColorType::GrayscaleAlpha => {
            data.as_chunks::<2>().0.iter().flat_map(|[grey, a]| [*grey, *grey, *grey, *a]).collect()
        }
        other => bail!("unsupported PNG colours: {other:?}"),
    };
    Ok(Image { width: info.width, height: info.height, rgba })
}
