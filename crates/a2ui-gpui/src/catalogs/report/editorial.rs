use a2ui_core::ResolvedNode;
use gpui_kit::{
    AnyElement, FontWeight, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, hsla, linear_color_stop, linear_gradient, px, relative,
};

use crate::a11y::is_node_hidden;
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::tokens::{GAP_MD, GAP_XL, PROSE_MAX_WIDTH, RADIUS_SWATCH};

const DEGREES_PER_TURN: f32 = 360.;

const PAGE_SECTION_GAP: f32 = 40.;
const PAGE_BOTTOM_PADDING: f32 = 24.;

const HERO_GAP: f32 = 14.;
const HERO_PADDING_X: f32 = 40.;
const HERO_PADDING_Y: f32 = 44.;
const HERO_RADIUS: f32 = 18.;
const HERO_WASH_ANGLE_DEGREES: f32 = 135.;
const HERO_WASH_START_ALPHA: f32 = 0.16;
const HERO_WASH_END_ALPHA: f32 = 0.03;
const HERO_TITLE_SIZE: f32 = 40.;
const HERO_TITLE_LEADING: f32 = 1.12;
const HERO_LEDE_SIZE: f32 = 18.;
const PROSE_LEADING: f32 = 1.55;

const SECTION_GAP: f32 = 20.;
const SECTION_MARKER_WIDTH: f32 = 32.;
const SECTION_MARKER_HEIGHT: f32 = 4.;
const SECTION_TITLE_SIZE: f32 = 24.;
const SECTION_TITLE_LEADING: f32 = 1.2;
const SECTION_DESCRIPTION_SIZE: f32 = 15.;

const DEFAULT_GRID_COLUMNS: u16 = 3;
const MIN_GRID_COLUMNS: u16 = 2;
const MAX_GRID_COLUMNS: u16 = 4;

fn whole_grid_columns(requested: f64) -> u16 {
    (MIN_GRID_COLUMNS..=MAX_GRID_COLUMNS)
        .rev()
        .find(|&columns| requested >= f64::from(columns))
        .unwrap_or(MIN_GRID_COLUMNS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum PageAccent {
    Blue,
    Teal,
    Emerald,
    Amber,
    Orange,
    Rose,
    Violet,
    Slate,
    #[default]
    Indigo,
}

impl From<&str> for PageAccent {
    fn from(name: &str) -> Self {
        match name {
            "blue" => Self::Blue,
            "teal" => Self::Teal,
            "emerald" => Self::Emerald,
            "amber" => Self::Amber,
            "orange" => Self::Orange,
            "rose" => Self::Rose,
            "violet" => Self::Violet,
            "slate" => Self::Slate,
            _ => Self::Indigo,
        }
    }
}

impl From<PageAccent> for Hsla {
    fn from(accent: PageAccent) -> Self {
        let (hue_degrees, saturation, lightness) = match accent {
            PageAccent::Blue => (217., 0.91, 0.55),
            PageAccent::Teal => (173., 0.80, 0.36),
            PageAccent::Emerald => (160., 0.84, 0.36),
            PageAccent::Amber => (35., 0.92, 0.45),
            PageAccent::Orange => (22., 0.90, 0.50),
            PageAccent::Rose => (350., 0.80, 0.55),
            PageAccent::Violet => (262., 0.75, 0.58),
            PageAccent::Slate => (215., 0.25, 0.35),
            PageAccent::Indigo => (239., 0.70, 0.58),
        };
        hsla(hue_degrees / DEGREES_PER_TURN, saturation, lightness, 1.)
    }
}

pub struct PageComponent;

impl RenderComponent for PageComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let accent: Hsla =
            PageAccent::from(node.prop_str("accent").as_deref().unwrap_or_default()).into();
        let children = ctx.render_children_with_accent(node, accent);
        div()
            .id(SharedString::from(format!(
                "a2ui-page:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(px(PAGE_SECTION_GAP))
            .w_full()
            .min_w(px(0.))
            .pb(px(PAGE_BOTTOM_PADDING))
            .children(children)
            .into_any_element()
    }
}

pub struct HeroComponent;

impl RenderComponent for HeroComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let accent = ctx.accent();
        let theme = ctx.theme();
        let fg = theme.foreground;
        let muted = theme.muted_foreground;

        let mut hero = div()
            .id(SharedString::from(format!(
                "a2ui-hero:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(px(HERO_GAP))
            .w_full()
            .min_w(px(0.))
            .px(px(HERO_PADDING_X))
            .py(px(HERO_PADDING_Y))
            .rounded(px(HERO_RADIUS))
            .border_1()
            .border_color(accent.alpha(HERO_WASH_START_ALPHA))
            .bg(linear_gradient(
                HERO_WASH_ANGLE_DEGREES,
                linear_color_stop(accent.alpha(HERO_WASH_START_ALPHA), 0.),
                linear_color_stop(accent.alpha(HERO_WASH_END_ALPHA), 1.),
            ));

        if let Some(eyebrow) = node.prop_str("eyebrow") {
            hero = hero.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(accent)
                    .child(eyebrow.to_uppercase()),
            );
        }
        hero = hero.child(
            div()
                .text_size(px(HERO_TITLE_SIZE))
                .line_height(relative(HERO_TITLE_LEADING))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .child(node.prop_str("title").unwrap_or_default()),
        );
        if let Some(lede) = node.prop_str("lede") {
            hero = hero.child(
                div()
                    .max_w(PROSE_MAX_WIDTH)
                    .text_size(px(HERO_LEDE_SIZE))
                    .line_height(relative(PROSE_LEADING))
                    .text_color(muted)
                    .child(lede),
            );
        }
        hero.into_any_element()
    }
}

pub struct SectionComponent;

impl RenderComponent for SectionComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let accent = ctx.accent();
        let fg = ctx.theme().foreground;
        let muted = ctx.theme().muted_foreground;
        let children = ctx.render_children(node);

        let mut header = div()
            .flex()
            .flex_col()
            .gap(GAP_MD)
            .child(
                div()
                    .w(px(SECTION_MARKER_WIDTH))
                    .h(px(SECTION_MARKER_HEIGHT))
                    .rounded(RADIUS_SWATCH)
                    .bg(accent),
            )
            .child(
                div()
                    .text_size(px(SECTION_TITLE_SIZE))
                    .line_height(relative(SECTION_TITLE_LEADING))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(node.prop_str("title").unwrap_or_default()),
            );
        if let Some(desc) = node.prop_str("description") {
            header = header.child(
                div()
                    .max_w(PROSE_MAX_WIDTH)
                    .text_size(px(SECTION_DESCRIPTION_SIZE))
                    .line_height(relative(PROSE_LEADING))
                    .text_color(muted)
                    .child(desc),
            );
        }

        div()
            .id(SharedString::from(format!(
                "a2ui-section:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(px(SECTION_GAP))
            .w_full()
            .min_w(px(0.))
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(GAP_XL)
                    .w_full()
                    .min_w(px(0.))
                    .children(children),
            )
            .into_any_element()
    }
}

pub struct GridComponent;

impl RenderComponent for GridComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let columns = node
            .prop_f64("columns")
            .map_or(DEFAULT_GRID_COLUMNS, whole_grid_columns);
        let children = ctx.render_children(node);
        div()
            .id(SharedString::from(format!(
                "a2ui-grid:{}",
                node.instance_id
            )))
            .grid()
            .grid_cols(columns)
            .gap(GAP_XL)
            .w_full()
            .min_w(px(0.))
            .children(children)
            .into_any_element()
    }
}
