use std::collections::BTreeMap;

use a2ui_core::{LiveMode, NodeStatus, ResolvedNode};
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::{AnyElement, ElementId, IntoElement as _, ParentElement as _, Styled as _, div};

use crate::markdown::parse_restricted_markdown;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessibilityNodeInfo {
    pub id: String,
    pub component_type: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub role: Option<String>,
    pub live: Option<String>,
    pub hidden: bool,
    pub interactive: bool,
    pub value_summary: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AccessibilityTreeSnapshot {
    pub nodes: BTreeMap<String, AccessibilityNodeInfo>,
}

impl AccessibilityTreeSnapshot {
    #[must_use]
    pub fn from_resolved(root: &ResolvedNode) -> Self {
        let mut nodes = BTreeMap::new();
        collect_node(root, false, &mut nodes);
        Self { nodes }
    }

    #[must_use]
    pub fn check_axe_rules(&self, rules: &[String]) -> Vec<String> {
        let mut violations = Vec::new();
        for rule in rules {
            match rule.as_str() {
                "button-name" => {
                    for node in self.nodes.values() {
                        if !node.hidden
                            && node.component_type == "Button"
                            && node.label.as_deref().is_none_or(|l| l.trim().is_empty())
                        {
                            violations.push(format!(
                                "button-name: Button '{}' has no accessible label",
                                node.id
                            ));
                        }
                    }
                }
                "aria-valid-attr-value" => {
                    for node in self.nodes.values() {
                        if let Some(live) = &node.live
                            && !matches!(live.as_str(), "off" | "polite" | "assertive")
                        {
                            violations.push(format!(
                                "aria-valid-attr-value: invalid live '{}' on '{}'",
                                live, node.id
                            ));
                        }
                    }
                }
                "aria-hidden-focus" => {
                    for node in self.nodes.values() {
                        if node.hidden && node.interactive {
                            violations.push(format!(
                                "aria-hidden-focus: hidden node '{}' remained focusable",
                                node.id
                            ));
                        }
                    }
                }
                "label" => {
                    for node in self.nodes.values() {
                        if !node.hidden
                            && matches!(
                                node.component_type.as_str(),
                                "TextField" | "CheckBox" | "Slider"
                            )
                            && node.label.as_deref().is_none_or(|l| l.trim().is_empty())
                        {
                            violations.push(format!(
                                "label: control '{}' ({}) missing label",
                                node.id, node.component_type
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        violations
    }
}

fn collect_node(
    node: &ResolvedNode,
    ancestor_hidden: bool,
    out: &mut BTreeMap<String, AccessibilityNodeInfo>,
) {
    if node.status != NodeStatus::Resolved {
        return;
    }

    let hidden = ancestor_hidden || node.accessibility.hidden;

    let explicit_label = node
        .accessibility
        .label
        .clone()
        .filter(|s| !s.trim().is_empty());
    let label = explicit_label.or_else(|| infer_implicit_label(node));

    let description = node.accessibility.description.clone();
    let role = default_role(&node.component_type).map(str::to_string);
    let live = match node.accessibility.live {
        LiveMode::Off => None,
        LiveMode::Polite => Some("polite".to_string()),
        LiveMode::Assertive => Some("assertive".to_string()),
    };

    let is_control = matches!(
        node.component_type.as_str(),
        "Button" | "TextField" | "CheckBox" | "ChoicePicker" | "Slider" | "DateTimeInput"
    );
    let reachable_by_assistive_focus = !hidden && is_control;

    let value_summary = node
        .prop_str("text")
        .or_else(|| node.prop_str("value"))
        .or_else(|| node.prop_bool("value").map(|b| b.to_string()));

    out.entry(node.component_id.clone())
        .or_insert(AccessibilityNodeInfo {
            id: node.component_id.clone(),
            component_type: node.component_type.clone(),
            label,
            description,
            role,
            live,
            hidden,
            interactive: reachable_by_assistive_focus,
            value_summary,
        });

    for child in &node.children {
        collect_node(child, hidden, out);
    }
    for slot_child in node.named_slots.values() {
        collect_node(slot_child, hidden, out);
    }
}

fn default_role(component_type: &str) -> Option<&'static str> {
    match component_type {
        "Button" => Some("button"),
        "TextField" => Some("textbox"),
        "CheckBox" => Some("checkbox"),
        "ChoicePicker" => Some("radiogroup"),
        "Slider" => Some("slider"),
        "Tabs" => Some("tablist"),
        "Modal" => Some("dialog"),
        "Table" => Some("table"),
        _ => None,
    }
}

#[must_use]
pub fn effective_accessible_label(node: &ResolvedNode) -> Option<String> {
    node.accessibility
        .label
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| infer_implicit_label(node))
}

fn infer_implicit_label(node: &ResolvedNode) -> Option<String> {
    if let Some(lbl) = node.prop_str("label")
        && !lbl.trim().is_empty()
    {
        return Some(lbl);
    }
    if let Some(desc) = node.prop_str("description")
        && !desc.trim().is_empty()
    {
        return Some(desc);
    }
    if let Some(txt) = node.prop_str("text") {
        let visible = parse_restricted_markdown(&txt).visible_text();
        if !visible.trim().is_empty() {
            return Some(visible);
        }
    }
    if let Some(title) = node.prop_str("title")
        && !title.trim().is_empty()
    {
        return Some(title);
    }
    if matches!(node.component_type.as_str(), "Button" | "Card") {
        let mut collected = Vec::new();
        collect_visible_text(node, &mut collected);
        let joined = collected.join(" ");
        if !joined.trim().is_empty() {
            return Some(joined);
        }
    }
    None
}

fn collect_visible_text(node: &ResolvedNode, out: &mut Vec<String>) {
    if let Some(txt) = node.prop_str("text") {
        let visible = parse_restricted_markdown(&txt).visible_text();
        if !visible.trim().is_empty() {
            out.push(visible);
        }
    }
    for child in &node.children {
        collect_visible_text(child, out);
    }
}

#[must_use]
pub fn is_node_hidden(node: &ResolvedNode) -> bool {
    node.accessibility.hidden
}

#[must_use]
pub fn maybe_live_region(
    id: impl Into<ElementId>,
    node: &ResolvedNode,
    announcement_override: Option<String>,
) -> Option<AnyElement> {
    let mode = node.accessibility.live;
    if mode == LiveMode::Off {
        return None;
    }
    let text = announcement_override
        .or_else(|| effective_accessible_label(node))
        .unwrap_or_default();
    if text.is_empty() {
        return None;
    }
    let mut region = LiveRegion::new(id, text);
    if mode == LiveMode::Assertive {
        region = region.assertive();
    }
    Some(
        div()
            .child(region.absolute().size_0().overflow_hidden())
            .into_any_element(),
    )
}
