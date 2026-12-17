//! Nodes which are disabled (see [`UiAction::SetDisabled`]): the entry of their
//! menu, and why a node, or a parameter only such nodes take, is shown faded.

use plexure_core::{ContextId, NodeId, NodeState, ParamKey, UiAction};

use crate::PlexureApp;

/// How much of what is disabled shows.
pub(crate) const DISABLED_OPACITY: f32 = 0.45;

/// The entry of a node's menu which disables or enables it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Switch {
    /// Whether it says "Disable"; else "Enable".
    pub disable: bool,
    /// Not of a node disabled in the code.
    pub enabled: bool,
}

impl Switch {
    pub(crate) fn text(&self) -> &'static str {
        match self.disable {
            true => "Disable",
            false => "Enable",
        }
    }

    pub(crate) fn hint(&self) -> &'static str {
        match (self.disable, self.enabled) {
            (true, _) => "Disable: neither this node nor what takes its result is computed",
            (false, true) => "Enable: compute this node and what takes its result again",
            (false, false) => "Disabled in the code (`@node(disable=True)`)",
        }
    }
}

impl PlexureApp {
    /// What the menu of node `id` offers.
    pub(crate) fn switch_of(&self, id: NodeId) -> Switch {
        let node = self.snapshot.graph.node(id);
        let code = node.is_some_and(|n| n.disabled);
        let named = node.is_some_and(|n| self.snapshot.disabled_nodes.contains(&n.name));
        Switch {
            disable: !code && !named,
            enabled: !code && self.connected(),
        }
    }

    /// Does what [`Self::switch_of`] says.
    pub(crate) fn switch_node(&mut self, ctx: &egui::Context, id: NodeId) {
        let switch = self.switch_of(id);
        let Some(node) = self.snapshot.graph.node(id) else {
            return;
        };
        let action = UiAction::SetDisabled {
            node: node.name.clone(),
            disabled: switch.disable,
        };
        if let Some(backend) = &mut self.backend
            && switch.enabled
        {
            backend.send(ctx, action);
            ctx.request_repaint();
        }
    }

    /// Whether `id` is disabled as `context` of the app has it (`None` for the
    /// root): by itself, or by what is upstream of it.
    pub(crate) fn is_disabled(&self, id: NodeId, context: Option<ContextId>) -> bool {
        matches!(self.state_in(id, context), Some(NodeState::Disabled { .. }))
    }

    /// Why `id` is shown faded there: it is disabled, or lacks the value of a
    /// parameter, which keeps it from being computed in the same way.
    pub(crate) fn faded(&self, id: NodeId, context: Option<ContextId>) -> Option<String> {
        let graph = &self.snapshot.graph;
        match self.state_in(id, context)? {
            NodeState::Disabled { node } => {
                let by = graph.node(*node)?;
                Some(match (*node == id, by.unconnected()) {
                    (true, Some(input)) => format!("`{input}` is not connected"),
                    (true, None) if by.disabled => "Disabled in the code".to_owned(),
                    (true, None) => "Disabled".to_owned(),
                    (false, Some(_)) => format!("Disabled as `{}` is not connected", by.name),
                    (false, None) => format!("Disabled as `{}` is", by.name),
                })
            }
            NodeState::Waiting => Some("Disabled until every parameter has a value".to_owned()),
            _ => None,
        }
    }

    /// Whether only disabled nodes take the parameter `key`.
    pub(crate) fn only_disabled_take(&self, key: ParamKey, context: Option<ContextId>) -> bool {
        let nodes = self.snapshot.graph.downstream_set(key);
        !nodes.is_empty() && nodes.iter().all(|&n| self.is_disabled(n, context))
    }
}
