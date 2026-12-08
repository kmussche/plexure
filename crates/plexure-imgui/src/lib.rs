//! Views drawn with Dear ImGui as results of nodes (a plugin of Plexure, see
//! `docs/plugins.md`): `plexure.ext.imgui.ImGui`. The node's function runs in
//! the Python worker (`plexure/ext/imgui`), which has no window: it sends what
//! Dear ImGui wants drawn as triangles, and the UI paints them. This goes the way
//! of interactive plots, with what the plugin draws instead of a picture.
//!
//! This is the half without UI: the types of what is drawn. The painting is in
//! [`ui`], behind the feature of that name.

pub mod model;
#[cfg(feature = "ui")]
pub mod ui;

use plexure_core::{Claim, Plugin};

/// What the plugin is called, by the graph, the worker and the UI.
pub const NAME: &str = "imgui";

/// How a return annotation of a `plexure.ext.imgui.ImGui` appears in the graph.
pub const IMGUI: &str = "plexure.ImGui";

/// The plugin, to be registered (see `plexure-ext`).
pub static IMGUI_PLUGIN: Imgui = Imgui;

pub struct Imgui;

const CLAIMS: &[Claim] = &[Claim {
    annotation: IMGUI,
    class: "ImGui",
    module_root: "plexure",
    module_suffix: "",
    plot: true,
}];

impl Plugin for Imgui {
    fn name(&self) -> &'static str {
        NAME
    }

    fn claims(&self) -> &'static [Claim] {
        CLAIMS
    }

    /// A view shows what the setters of its node set: they are not upstream of it.
    fn feedback(&self, returns: &str) -> bool {
        returns == IMGUI
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::NodeId;
    use plexure_core::graph::{Binding, GraphBuilder, Input};

    #[test]
    fn imgui_views_may_set_what_they_show() {
        plexure_core::plugin::register(&[&IMGUI_PLUGIN]);
        let input = |name: &str, binding| Input {
            name: name.into(),
            ty: "int".into(),
            binding,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        };
        let mut graph = GraphBuilder::new();
        let parameter = graph.add_parameter("int", None);
        let inputs = vec![
            input("value", Binding::Parameter { parameter }),
            input("set", Binding::Setter { parameter }),
        ];
        graph.add_node("view", None, inputs.clone(), IMGUI).unwrap();
        let built = graph.clone().build().unwrap();
        assert_eq!(built.layers(), [1]);
        assert_eq!(built.parameter_layer(parameter, &built.layers()), 0);
        assert_eq!(built.set_by(NodeId(0)), [parameter].into());
        // Any other node may not.
        graph.nodes[0].returns = "int".into();
        assert!(graph.build().is_err());
    }
}
