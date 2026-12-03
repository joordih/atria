mod image;

use a2ui_core::ResolvedNode;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon as GpuiIcon;
use gpui_kit::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, div, px,
};

pub use image::ImageComponent;

use crate::a11y::{is_node_hidden, maybe_live_region};
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::catalogs::basic::icons::{icon_from_svg_path, map_basic_icon_name};
use crate::markdown::{TextVariant, parse_restricted_markdown};
use crate::tokens::{GAP_2XS, GAP_ROOMY, ICON_SIZE, PADDING_COMPACT, RADIUS_PANEL};

const FALLBACK_ICON_NAME: &str = "info";

pub struct TextComponent;

impl RenderComponent for TextComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let text = node.prop_str("text").unwrap_or_default();
        let variant = TextVariant::from(node.prop_str("variant").as_deref().unwrap_or_default());
        let rendered = parse_restricted_markdown(&text).render_variant(variant, ctx.app);
        let live = maybe_live_region(
            SharedString::from(format!("a2ui-live:{}", node.instance_id)),
            node,
            None,
        );

        let mut wrapper = div()
            .id(SharedString::from(format!(
                "a2ui-text:{}",
                node.instance_id
            )))
            .child(rendered);
        if let Some(w) = node.weight {
            wrapper = wrapper.flex_grow(w).flex_shrink(1.0).flex_basis(px(0.));
        }
        if let Some(region) = live {
            wrapper = wrapper.child(region);
        }
        wrapper.into_any_element()
    }
}

pub struct IconComponent;

impl RenderComponent for IconComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let icon: GpuiIcon = if let Some(obj) = node.prop_value("name").and_then(|v| v.as_object())
        {
            let svg_path = obj.get("svgPath").and_then(|v| v.as_str()).unwrap_or("");
            icon_from_svg_path(svg_path)
        } else {
            let name = node
                .prop_str("name")
                .unwrap_or_else(|| FALLBACK_ICON_NAME.to_string());
            GpuiIcon::new(map_basic_icon_name(&name))
        };

        div()
            .id(SharedString::from(format!(
                "a2ui-icon:{}",
                node.instance_id
            )))
            .flex()
            .items_center()
            .justify_center()
            .text_color(ctx.theme().foreground)
            .child(icon.size(ICON_SIZE))
            .into_any_element()
    }
}

pub struct VideoComponent;

impl RenderComponent for VideoComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let url = node.prop_str("url").unwrap_or_default();
        let allowed = ctx.resource_loader.check_policy(&url).is_ok();
        render_media_placeholder(
            &MediaPlaceholder {
                instance_id: &node.instance_id,
                title: "Video (external playback)",
                url: &url,
                policy_ok: allowed,
                icon: IconName::Play,
            },
            ctx,
        )
    }
}

pub struct AudioPlayerComponent;

impl RenderComponent for AudioPlayerComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let url = node.prop_str("url").unwrap_or_default();
        let label = node.prop_str("description").map_or_else(
            || "Audio (external playback)".to_string(),
            |d| format!("Audio: {d}"),
        );
        let allowed = ctx.resource_loader.check_policy(&url).is_ok();
        render_media_placeholder(
            &MediaPlaceholder {
                instance_id: &node.instance_id,
                title: &label,
                url: &url,
                policy_ok: allowed,
                icon: IconName::Volume2,
            },
            ctx,
        )
    }
}

struct MediaPlaceholder<'a> {
    instance_id: &'a str,
    title: &'a str,
    url: &'a str,
    policy_ok: bool,
    icon: IconName,
}

fn render_media_placeholder(
    placeholder: &MediaPlaceholder<'_>,
    ctx: &RenderContext<'_, '_>,
) -> AnyElement {
    let border = ctx.theme().border;
    let bg = ctx.theme().muted;
    let fg = ctx.theme().foreground;
    let muted_fg = ctx.theme().muted_foreground;
    let url = placeholder.url;
    let subtitle = if placeholder.policy_ok {
        format!("Open externally: {url}")
    } else {
        format!("Blocked by security policy: {url}")
    };

    div()
        .id(SharedString::from(format!(
            "a2ui-media:{}",
            placeholder.instance_id
        )))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(GAP_ROOMY)
        .p(PADDING_COMPACT)
        .rounded(RADIUS_PANEL)
        .border_1()
        .border_color(border)
        .bg(bg)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(GAP_ROOMY)
                .child(
                    GpuiIcon::new(placeholder.icon)
                        .size(ICON_SIZE)
                        .text_color(fg),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(GAP_2XS)
                        .child(
                            div()
                                .text_sm()
                                .text_color(fg)
                                .child(placeholder.title.to_string()),
                        )
                        .child(div().text_xs().text_color(muted_fg).child(subtitle)),
                ),
        )
        .into_any_element()
}
