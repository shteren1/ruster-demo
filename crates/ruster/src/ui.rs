//! Flat boxes and text over the picture, drawn at the end of the same render pass.

use std::collections::HashMap;

use anyhow::{anyhow, Result};
use bytemuck::{Pod, Zeroable};

pub(crate) const ATLAS: u32 = 1024;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub(crate) struct UiVertex {
    pub position: [f32; 2],
    pub uv: [f32; 2],
    pub colour: [u8; 4],
    pub shape: [f32; 4],
    pub radius: f32,
}

#[derive(Clone, Copy)]
struct Letter {
    /// In the atlas.
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    left: f32,
    /// From the baseline to the top of the letter.
    top: f32,
    advance: f32,
}

pub struct Ui {
    font: fontdue::Font,
    letters: HashMap<(char, u32), Letter>,
    pub(crate) atlas: Vec<u8>,
    pub(crate) atlas_changed: bool,
    pen: (u32, u32),
    row: u32,
    pub(crate) vertices: Vec<UiVertex>,
}

impl Ui {
    pub fn new(font: &[u8]) -> Result<Ui> {
        Ok(Ui {
            font: fontdue::Font::from_bytes(font, fontdue::FontSettings::default())
                .map_err(|e| anyhow!("font: {e}"))?,
            letters: HashMap::new(),
            atlas: vec![0; (ATLAS * ATLAS) as usize],
            atlas_changed: true,
            pen: (1, 1),
            row: 0,
            vertices: Vec::new(),
        })
    }

    pub fn clear(&mut self) {
        self.vertices.clear();
    }

    fn letter(&mut self, c: char, size: u32) -> Letter {
        if let Some(letter) = self.letters.get(&(c, size)) {
            return *letter;
        }
        let (m, pixels) = self.font.rasterize(c, size as f32);
        let (width, height) = (m.width as u32, m.height as u32);
        if self.pen.0 + width + 1 > ATLAS {
            self.pen = (1, self.pen.1 + self.row + 1);
            self.row = 0;
        }
        let fits = self.pen.1 + height < ATLAS;
        if fits {
            for y in 0..height {
                let to = ((self.pen.1 + y) * ATLAS + self.pen.0) as usize;
                let from = (y * width) as usize;
                self.atlas[to..to + width as usize].copy_from_slice(&pixels[from..from + width as usize]);
            }
            self.atlas_changed = true;
        } else {
            log::warn!("the letter atlas is full");
        }
        let letter = Letter {
            x: self.pen.0,
            y: self.pen.1,
            width: if fits { width } else { 0 },
            height,
            left: m.xmin as f32,
            top: m.ymin as f32 + m.height as f32,
            advance: m.advance_width,
        };
        self.pen.0 += width + 1;
        self.row = self.row.max(height);
        self.letters.insert((c, size), letter);
        letter
    }

    pub fn text_width(&mut self, text: &str, size: f32) -> f32 {
        text.chars().map(|c| self.letter(c, size.round() as u32).advance).sum()
    }

    /// `y` is the top of the line.
    pub fn text(&mut self, x: f32, y: f32, size: f32, colour: [u8; 4], text: &str) {
        let baseline = (y + size * 0.8).round();
        let mut pen = x.round();
        for c in text.chars() {
            let l = self.letter(c, size.round() as u32);
            if l.width > 0 {
                let (left, top) = ((pen + l.left).round(), baseline - l.top);
                let uv = [l.x, l.y, l.x + l.width, l.y + l.height].map(|v| v as f32 / ATLAS as f32);
                let to = [left, top, left + l.width as f32, top + l.height as f32];
                self.quad(to, uv, colour, [0.0; 2], -1.0);
            }
            pen += l.advance;
        }
    }

    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, radius: f32, colour: [u8; 4]) {
        let half = [width * 0.5, height * 0.5];
        self.quad([x, y, x + width, y + height], [0.0; 4], colour, half, radius.min(half[0]).min(half[1]).max(0.0));
    }

    fn quad(&mut self, at: [f32; 4], uv: [f32; 4], colour: [u8; 4], half: [f32; 2], radius: f32) {
        let corner = |right: bool, down: bool| UiVertex {
            position: [if right { at[2] } else { at[0] }, if down { at[3] } else { at[1] }],
            uv: [if right { uv[2] } else { uv[0] }, if down { uv[3] } else { uv[1] }],
            colour,
            shape: [if right { half[0] } else { -half[0] }, if down { half[1] } else { -half[1] }, half[0], half[1]],
            radius,
        };
        let (a, b, c, d) = (corner(false, false), corner(true, false), corner(false, true), corner(true, true));
        self.vertices.extend([a, b, c, c, b, d]);
    }
}
