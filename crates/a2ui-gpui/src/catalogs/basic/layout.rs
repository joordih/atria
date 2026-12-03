mod modal;
mod tabs;

use a2ui_core::ResolvedNode;
use gpui_kit::component::separator::Separator;
use gpui_kit::{
    AnyElement, Div, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, div, px,
};

pub use modal::ModalComponent;
pub use tabs::TabsComponent;

use crate::a11y::{is_node_hidden, maybe_live_region};
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::tokens::{GAP_LG, GAP_MD, PADDING_CARD, RADIUS_CARD};

const COLUMN_GAP: f32 = 14.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum MainAxisJustify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
}

impl From<&str> for MainAxisJustify {
    fn from(name: &str) -> Self {
        match name {
            "center" => Self::Center,
            "end" => Self::End,
            "spaceBetween" => Self::SpaceBetween,
            "spaceAround" => Self::SpaceAround,
            _ => Self::Start,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CrossAxisAlign {
    Start,
    Center,
    End,
    #[default]
    Stretch,
}

impl From<&str> for CrossAxisAlign {
    fn from(name: &str) -> Self {
        match name {
            "start" => Self::Start,
            "center" => Self::Center,
            "end" => Self::End,
            _ => Self::Stretch,
        }
    }
}

fn apply_main_justify(d: Div, node: &ResolvedNode) -> Div {
    match MainAxisJustify::from(node.prop_str("justify").as_deref().unwrap_or_default()) {
        MainAxisJustify::Start => d.justify_start(),
        MainAxisJustify::Center => d.justify_center(),
        MainAxisJustify::End => d.justify_end(),
        MainAxisJustify::SpaceBetween => d.justify_between(),
        MainAxisJustify::SpaceAround => d.justify_around(),
    }
}

fn apply_cross_align(d: Div, node: &ResolvedNode) -> Div {
    match CrossAxisAlign::from(node.prop_str("align").as_deref().unwrap_or_default()) {
        CrossAxisAlign::Start => d.items_start(),
        CrossAxisAlign::Center => d.items_center(),
        CrossAxisAlign::End => d.items_end(),
        CrossAxisAlign::Stretch => d.items_stretch(),
    }
}

const ROW_SHARED_WIDTH_BLOCK_COMPONENTS: &[&str] = &[
    "Card",
    "Column",
    "List",
    "Tabs",
    "Metric",
    "Callout",
    "Chart",
    "Table",
    "CodeBlock",
    "Markdown",
];

const ROW_BLOCK_WRAP_BASIS: f32 = 200.;

fn shrinkable_row_item(child: &ResolvedNode, el: AnyElement) -> AnyElement {
    let mut item = div().flex().flex_col().min_w(px(0.)).flex_shrink(1.);
    if let Some(w) = child.weight {
        item = item.flex_grow(w).flex_basis(px(0.));
    } else if ROW_SHARED_WIDTH_BLOCK_COMPONENTS.contains(&child.component_type.as_str()) {
        item = item.flex_grow(1.).flex_basis(px(ROW_BLOCK_WRAP_BASIS));
    }
    item.child(el).into_any_element()
}

fn apply_weight(d: Div, weight: Option<f32>) -> Div {
    if weight.is_some() { d.flex_1() } else { d }
}

pub struct ColumnComponent;

impl RenderComponent for ColumnComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let children = ctx.render_children(node);

        let mut container = div()
            .flex()
            .flex_col()
            .gap(px(COLUMN_GAP))
            .w_full()
            .min_w(px(0.));
        container = apply_main_justify(container, node);
        container = apply_cross_align(container, node);
        container = apply_weight(container, node.weight);
        if let Some(region) = maybe_live_region(
            SharedString::from(format!("a2ui-live:{}", node.instance_id)),
            node,
            None,
        ) {
            container = container.child(region);
        }

        container
            .id(SharedString::from(format!(
                "a2ui-column:{}",
                node.instance_id
            )))
            .children(children)
            .into_any_element()
    }
}

pub struct RowComponent;

impl RenderComponent for RowComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let children: Vec<AnyElement> = ctx
            .render_children(node)
            .into_iter()
            .zip(&node.children)
            .map(|(el, child)| shrinkable_row_item(child, el))
            .collect();

        let mut container = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(GAP_LG)
            .w_full()
            .min_w(px(0.));
        container = apply_main_justify(container, node);
        container = apply_cross_align(container, node);
        container = apply_weight(container, node.weight);
        if let Some(region) = maybe_live_region(
            SharedString::from(format!("a2ui-live:{}", node.instance_id)),
            node,
            None,
        ) {
            container = container.child(region);
        }

        container
            .id(SharedString::from(format!("a2ui-row:{}", node.instance_id)))
            .children(children)
            .into_any_element()
    }
}

pub struct ListComponent;

impl RenderComponent for ListComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let children = ctx.render_children(node);
        let is_horizontal = node.prop_str("direction").as_deref() == Some("horizontal");

        let mut container = div().flex().gap(GAP_MD).w_full();
        container = if is_horizontal {
            container.flex_row().flex_wrap()
        } else {
            container.flex_col()
        };
        container = apply_cross_align(container, node);
        container = apply_weight(container, node.weight);

        container
            .id(SharedString::from(format!(
                "a2ui-list:{}",
                node.instance_id
            )))
            .children(children)
            .into_any_element()
    }
}

pub struct CardComponent;

impl RenderComponent for CardComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let child = ctx.render_single_child(node);
        let bg = ctx.theme().background;
        let border = ctx.theme().border;

        let mut card = div()
            .flex()
            .flex_col()
            .gap(GAP_MD)
            .p(PADDING_CARD)
            .min_w(px(0.))
            .rounded(RADIUS_CARD)
            .border_1()
            .border_color(border)
            .bg(bg);
        card = apply_weight(card, node.weight);
        if let Some(c) = child {
            card = card.child(c);
        }
        if let Some(region) = maybe_live_region(
            SharedString::from(format!("a2ui-live:{}", node.instance_id)),
            node,
            None,
        ) {
            card = card.child(region);
        }
        card.id(SharedString::from(format!(
            "a2ui-card:{}",
            node.instance_id
        )))
        .into_any_element()
    }
}

pub struct DividerComponent;

impl RenderComponent for DividerComponent {
    fn render(&self, node: &ResolvedNode, _ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let sep = if node.prop_str("axis").as_deref() == Some("vertical") {
            Separator::vertical()
        } else {
            Separator::horizontal()
        };
        div()
            .id(SharedString::from(format!(
                "a2ui-divider:{}",
                node.instance_id
            )))
            .w_full()
            .child(sep)
            .into_any_element()
    }
}
