use a2ui_core::ResolvedNode;
use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::Icon;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, px,
};

use crate::a11y::is_node_hidden;
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::markdown::{TextVariant, parse_restricted_markdown};
use crate::tokens::{GAP_LG, GAP_XS, PADDING_CARD, PADDING_PANEL, RADIUS_CARD};

const BORDER_TINT_ALPHA: f32 = 0.45;
const BACKGROUND_TINT_ALPHA: f32 = 0.08;
const CALLOUT_ICON_SIZE: f32 = 16.;
const ICON_BASELINE_NUDGE: f32 = 2.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CalloutTone {
    #[default]
    Info,
    Warn,
    Error,
    Success,
}

impl From<&str> for CalloutTone {
    fn from(name: &str) -> Self {
        match name {
            "warn" => Self::Warn,
            "error" => Self::Error,
            "success" => Self::Success,
            _ => Self::Info,
        }
    }
}

pub struct CalloutComponent;

impl RenderComponent for CalloutComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let tone = CalloutTone::from(node.prop_str("tone").as_deref().unwrap_or_default());
        let title = node.prop_str("title");
        let body = node.prop_str("body").unwrap_or_default();

        let theme = ctx.theme();
        let (accent, icon_name) = match tone {
            CalloutTone::Warn => (theme.warning, LucideIcon::TriangleAlert),
            CalloutTone::Error => (theme.danger, LucideIcon::CircleAlert),
            CalloutTone::Success => (theme.success, LucideIcon::Check),
            CalloutTone::Info => (theme.info, LucideIcon::Info),
        };
        let fg = theme.foreground;

        let rendered_body =
            parse_restricted_markdown(&body).render_variant(TextVariant::Body, ctx.app);

        let mut text_col = div().flex().flex_col().gap(GAP_XS).flex_1().min_w(px(0.));
        if let Some(t) = title {
            text_col = text_col.child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(t),
            );
        }
        text_col = text_col.child(rendered_body);

        let mut card = div()
            .id(SharedString::from(format!(
                "a2ui-callout:{}",
                node.instance_id
            )))
            .flex()
            .flex_row()
            .items_start()
            .gap(GAP_LG)
            .px(PADDING_CARD)
            .py(PADDING_PANEL)
            .rounded(RADIUS_CARD)
            .border_1()
            .border_color(accent.alpha(BORDER_TINT_ALPHA))
            .bg(accent.alpha(BACKGROUND_TINT_ALPHA))
            .w_full()
            .child(
                div().pt(px(ICON_BASELINE_NUDGE)).child(
                    Icon::new(icon_name)
                        .size(px(CALLOUT_ICON_SIZE))
                        .text_color(accent),
                ),
            )
            .child(text_col);

        if node.weight.is_some() {
            card = card.flex_1();
        }
        card.into_any_element()
    }
}
