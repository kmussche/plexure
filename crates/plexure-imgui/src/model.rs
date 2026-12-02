//! Views drawn with Dear ImGui (`plexure.ImGui`). The node's function runs in the
//! Python worker, which has no window: it sends what Dear ImGui wants drawn as
//! triangles, and the UI paints them. This goes the way of interactive plots (see
//! `plexure_core::interact`), with an [`ImGuiFrame`] as what the frame draws
//! (`Frame::drawn`) instead of a picture.

use serde::{Deserialize, Serialize};

/// How a return annotation of a `plexure.ImGui` appears in the graph.
pub const IMGUI: &str = "plexure.ImGui";

/// Bytes of a vertex (`ImDrawVert`): position and texture coordinates as two
/// `f32` each, and the color as unmultiplied RGBA.
pub const VERTEX_BYTES: usize = 20;
/// Bytes of an index, a `u32`.
pub const INDEX_BYTES: usize = 4;

/// A texture a UI has: its number and which of its versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureVersion {
    pub id: u64,
    pub version: u64,
}

/// A whole texture, as unmultiplied RGBA.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Texture {
    pub id: u64,
    pub version: u64,
    pub width: u32,
    pub height: u32,
    /// Magnified without smoothing.
    #[serde(default)]
    pub nearest: bool,
}

/// Triangles with the same texture and clipping.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrawCommand {
    /// Left, top, right and bottom, in points.
    pub clip: [f32; 4],
    pub texture: u64,
    /// Added to every index.
    pub first_vertex: u32,
    pub first_index: u32,
    pub indices: u32,
}

/// Vertices and indices, and what to draw of them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrawList {
    pub vertices: u32,
    pub indices: u32,
    pub commands: Vec<DrawCommand>,
}

/// What to draw. The bytes which come along are the pixels of each texture, then
/// for each list its vertices and its indices, all little endian. Positions are
/// in points from the top left of the view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImGuiFrame {
    /// Those the UI does not have yet.
    pub textures: Vec<Texture>,
    /// Every texture there is now: others can be dropped.
    pub alive: Vec<u64>,
    pub lists: Vec<DrawList>,
}

impl ImGuiFrame {
    /// How many bytes come with it.
    pub fn byte_len(&self) -> u64 {
        let textures = self
            .textures
            .iter()
            .map(|t| u64::from(t.width) * u64::from(t.height) * 4);
        let lists = self.lists.iter().map(|l| {
            u64::from(l.vertices) * VERTEX_BYTES as u64 + u64::from(l.indices) * INDEX_BYTES as u64
        });
        textures.chain(lists).fold(0, u64::saturating_add)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::{Drawn, Frame};

    #[test]
    fn draw_data_has_to_be_as_long_as_said() {
        let imgui = ImGuiFrame {
            textures: vec![Texture {
                id: 1,
                version: 1,
                width: 2,
                height: 3,
                nearest: false,
            }],
            alive: vec![1],
            lists: vec![DrawList {
                vertices: 4,
                indices: 6,
                commands: Vec::new(),
            }],
        };
        assert_eq!(imgui.byte_len(), 24 + 80 + 24);
        let mut frame = Frame {
            width: 100,
            height: 100,
            drawn: Some(Drawn {
                bytes: imgui.byte_len(),
                content: serde_json::to_value(&imgui).unwrap(),
            }),
            ..Frame::default()
        };
        assert!(frame.set_data(vec![0; 127]).is_err());
        assert!(frame.set_data(Vec::new()).is_err());
        assert!(frame.set_data(vec![0; 128]).is_ok());
    }
}
