use std::collections::BTreeMap;

use a2ui_core::{NodeStatus, ResolvedNode};
use serde_json::Value;

use super::A2uiRuntime;

#[derive(Debug, Clone, PartialEq)]
pub struct ViewTreeNode {
    pub id: String,
    pub instance_id: String,
    pub component_type: String,
    pub state: &'static str,
    pub text: Option<String>,
    pub value: Option<String>,
    pub is_valid: bool,
    pub validation_errors: Vec<String>,
    pub validation_results: Vec<a2ui_core::ValidationResult>,
    pub props: BTreeMap<String, Value>,
    pub identity_token: u64,
    pub children: Vec<ViewTreeNode>,
}

fn status_label(status: NodeStatus) -> &'static str {
    match status {
        NodeStatus::Resolved => "resolved",
        NodeStatus::Pending => "pending",
        NodeStatus::UnknownType => "unknown-type",
        NodeStatus::Cyclic => "cyclic",
        NodeStatus::Truncated => "truncated",
    }
}

impl A2uiRuntime {
    pub(super) fn build_view_tree(&self, surface_id: &str, node: &ResolvedNode) -> ViewTreeNode {
        let mut children: Vec<ViewTreeNode> = node
            .children
            .iter()
            .map(|c| self.build_view_tree(surface_id, c))
            .collect();
        match node.component_type.as_str() {
            "Tabs" => {
                let selected = *self
                    .cache
                    .selected_tabs
                    .get(&(surface_id.to_string(), node.instance_id.clone()))
                    .unwrap_or(&0);
                if let Some(tab_node) = node.named_slots.get(&format!("tabs/{selected}")) {
                    children.push(self.build_view_tree(surface_id, tab_node));
                }
            }
            "Modal" => {
                if let Some(trig) = node.named_slots.get("trigger") {
                    children.push(self.build_view_tree(surface_id, trig));
                }
                let is_open = *self
                    .cache
                    .open_modals
                    .get(&(surface_id.to_string(), node.instance_id.clone()))
                    .unwrap_or(&false);
                if is_open && let Some(content) = node.named_slots.get("content") {
                    children.push(self.build_view_tree(surface_id, content));
                }
            }
            _ => {
                for (slot_name, slot) in &node.named_slots {
                    if slot_name != "child" {
                        children.push(self.build_view_tree(surface_id, slot));
                    }
                }
            }
        }
        let props: BTreeMap<String, Value> = node
            .props
            .iter()
            .map(|(k, p)| (k.clone(), p.value.clone()))
            .collect();
        ViewTreeNode {
            id: node.component_id.clone(),
            instance_id: node.instance_id.clone(),
            component_type: node.component_type.clone(),
            state: status_label(node.status),
            text: node.prop_str("text"),
            value: node.prop_str("value"),
            is_valid: node.is_valid,
            validation_errors: node.validation_errors.clone(),
            validation_results: node.validation_results.clone(),
            props,
            identity_token: self.identity_for(surface_id, &node.instance_id),
            children,
        }
    }
}
