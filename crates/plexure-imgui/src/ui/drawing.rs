//! What a Dear ImGui view draws (see [`crate::model`]), painted as egui meshes, so
//! with whatever renderer egui has.

use crate::model::{INDEX_BYTES, ImGuiFrame, TextureVersion, VERTEX_BYTES};
use egui::epaint::{Mesh, Vertex};
use egui::{
    Color32, ColorImage, Context, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2, pos2,
};
use plexure_ui::FrameDrawing;
use serde_json::Value as Json;
use std::collections::BTreeMap;

/// The textures and the triangles last received.
#[derive(Default)]
pub struct Drawing {
    /// By number, with the version.
    textures: BTreeMap<u64, (TextureHandle, u64)>,
    /// Received and not made into the above yet, in order.
    pending: Vec<(ImGuiFrame, Vec<u8>)>,
    /// With their clipping, relative to the view.
    meshes: Vec<(Rect, Mesh)>,
}

impl Drawing {
    fn push(&mut self, frame: ImGuiFrame, data: Vec<u8>) {
        self.pending.push((frame, data));
    }

    /// The textures there are, to be told when asking for the next frame.
    fn textures(&self) -> Vec<TextureVersion> {
        self.textures
            .iter()
            .map(|(&id, &(_, version))| TextureVersion { id, version })
            .collect()
    }

    fn is_empty_now(&self) -> bool {
        self.meshes.is_empty()
    }

    /// Takes what was received.
    fn make(&mut self, ctx: &Context) {
        for (frame, data) in std::mem::take(&mut self.pending) {
            // Its length was checked when it arrived.
            if data.len() as u64 != frame.byte_len() {
                continue;
            }
            let mut rest = data.as_slice();
            let mut take = |n: usize| {
                let (taken, after) = rest.split_at(n);
                rest = after;
                taken
            };
            let max = ctx.input(|i| i.max_texture_side);
            for texture in &frame.textures {
                let size = [texture.width as usize, texture.height as usize];
                let pixels = take(size[0] * size[1] * 4);
                if size[0] == 0 || size[1] == 0 || size[0] > max || size[1] > max {
                    continue;
                }
                let image = ColorImage::from_rgba_unmultiplied(size, pixels);
                let options = match texture.nearest {
                    true => TextureOptions {
                        magnification: egui::TextureFilter::Nearest,
                        ..TextureOptions::LINEAR
                    },
                    false => TextureOptions::LINEAR,
                };
                match self.textures.get_mut(&texture.id) {
                    Some((handle, version)) => {
                        handle.set(image, options);
                        *version = texture.version;
                    }
                    None => {
                        let handle = ctx.load_texture("plexure-imgui", image, options);
                        self.textures.insert(texture.id, (handle, texture.version));
                    }
                }
            }
            self.textures.retain(|id, _| frame.alive.contains(id));
            self.meshes.clear();
            for list in &frame.lists {
                let vertices: Vec<Vertex> = take(list.vertices as usize * VERTEX_BYTES)
                    .as_chunks::<VERTEX_BYTES>()
                    .0
                    .iter()
                    .map(vertex)
                    .collect();
                let indices: Vec<u32> = take(list.indices as usize * INDEX_BYTES)
                    .as_chunks::<INDEX_BYTES>()
                    .0
                    .iter()
                    .map(|&b| u32::from_le_bytes(b))
                    .collect();
                for command in &list.commands {
                    let Some((texture, _)) = self.textures.get(&command.texture) else {
                        continue;
                    };
                    let first = command.first_index as usize;
                    let Some(used) = indices.get(first..first + command.indices as usize) else {
                        continue;
                    };
                    let base = command.first_vertex;
                    // Only the vertices it uses, numbered from the first.
                    let at = |i: &u32| i.saturating_add(base) as usize;
                    let Some(low) = used.iter().map(at).min() else {
                        continue;
                    };
                    let high = used.iter().map(at).max().unwrap_or(low);
                    let Some(range) = vertices.get(low..=high) else {
                        continue;
                    };
                    let mut mesh = Mesh::with_texture(texture.id());
                    mesh.vertices = range.to_vec();
                    mesh.indices = used.iter().map(|i| (at(i) - low) as u32).collect();
                    let [left, top, right, bottom] = command.clip;
                    let clip = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
                    self.meshes.push((clip, mesh));
                }
            }
        }
    }

    /// Paints it with its top left at the one of `area`.
    fn paint_meshes(&self, painter: &Painter, area: Rect) {
        let offset: Vec2 = area.min.to_vec2();
        for (clip, mesh) in &self.meshes {
            let clip = clip.translate(offset).intersect(area);
            if !clip.is_positive() {
                continue;
            }
            let mut mesh = mesh.clone();
            mesh.translate(offset);
            painter
                .with_clip_rect(clip.intersect(painter.clip_rect()))
                .add(mesh);
        }
    }
}

/// An `ImDrawVert`, of [`VERTEX_BYTES`].
fn vertex(b: &[u8; VERTEX_BYTES]) -> Vertex {
    let float = |i: usize| f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Vertex {
        pos: Pos2::new(float(0), float(4)),
        uv: Pos2::new(float(8), float(12)),
        color: Color32::from_rgba_unmultiplied(b[16], b[17], b[18], b[19]),
    }
}

impl FrameDrawing for Drawing {
    fn receive(&mut self, content: Json, data: Vec<u8>) {
        // What does not parse was not sent by the worker of this plexure.
        if let Ok(frame) = serde_json::from_value(content) {
            self.push(frame, data);
        }
    }

    fn held(&self) -> Json {
        serde_json::to_value(self.textures()).unwrap_or_default()
    }

    fn is_empty(&self) -> bool {
        self.is_empty_now()
    }

    fn update(&mut self, ctx: &Context) {
        self.make(ctx);
    }

    fn paint(&self, painter: &Painter, area: Rect) {
        self.paint_meshes(painter, area);
    }
}
