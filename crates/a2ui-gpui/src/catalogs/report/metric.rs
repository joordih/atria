use a2ui_core::ResolvedNode;
use gpui_kit::component::chart::LineChart;
use gpui_kit::component::tag::Tag;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use serde_json::Value;

use crate::a11y::is_node_hidden;
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::tokens::{GAP_SM, PADDING_CARD, RADIUS_CARD};

const SPARKLINE_HEIGHT: f32 = 38.;
const MIN_SPARKLINE_POINTS: usize = 2;
const MISSING_VALUE: &str = "—";

const DELTA_TINT_ALPHA: f32 = 0.16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DeltaTone {
    Positive,
    Negative,
    #[default]
    Neutral,
}

impl From<&str> for DeltaTone {
    fn from(name: &str) -> Self {
        match name {
            "positive" => Self::Positive,
            "negative" => Self::Negative,
            _ => Self::Neutral,
        }
    }
}

#[derive(Clone)]
struct SparkPoint {
    ix: SharedString,
    y: f64,
}

pub struct MetricComponent;

impl RenderComponent for MetricComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let label = node.prop_str("label").unwrap_or_default();
        let value_str = format_metric_value(node.prop_value("value"));
        let unit = node.prop_str("unit");
        let delta = node.prop_str("delta");
        let delta_tone = DeltaTone::from(node.prop_str("deltaTone").as_deref().unwrap_or_default());

        let spark_points: Vec<SparkPoint> = node
            .prop_value("sparkline")
            .and_then(Value::as_array)
            .map_or_default(|arr| {
                arr.iter()
                    .enumerate()
                    .filter_map(|(i, v)| {
                        v.as_f64().map(|y| SparkPoint {
                            ix: format!("{i}").into(),
                            y,
                        })
                    })
                    .collect()
            });

        let theme = ctx.theme();
        let bg = theme.background;
        let border = theme.border;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let spark_color = match delta_tone {
            DeltaTone::Positive => theme.success,
            DeltaTone::Negative => theme.danger,
            DeltaTone::Neutral => theme.chart_1,
        };

        let mut card = div()
            .id(SharedString::from(format!(
                "a2ui-metric:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_SM)
            .p(PADDING_CARD)
            .min_w(px(0.))
            .rounded(RADIUS_CARD)
            .border_1()
            .border_color(border)
            .bg(bg);
        if node.weight.is_some() {
            card = card.flex_1();
        }

        card = card.child(div().text_xs().text_color(muted).child(label));

        let mut val_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_baseline()
            .gap(GAP_SM);
        val_row = val_row.child(
            div()
                .text_2xl()
                .font_weight(FontWeight::BOLD)
                .text_color(fg)
                .child(value_str),
        );
        if let Some(u) = unit {
            val_row = val_row.child(div().text_xs().text_color(muted).child(u));
        }
        card = card.child(val_row);

        if let Some(d) = delta {
            let tag = match delta_tone {
                DeltaTone::Positive | DeltaTone::Negative => Tag::custom(
                    spark_color.alpha(DELTA_TINT_ALPHA),
                    spark_color,
                    spark_color.alpha(0.),
                ),
                DeltaTone::Neutral => Tag::secondary(),
            };
            let shrinkable_delta_pill = tag.min_w(px(0.)).child(div().min_w(px(0.)).child(d));
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .min_w(px(0.))
                    .child(shrinkable_delta_pill),
            );
        }

        if spark_points.len() >= MIN_SPARKLINE_POINTS {
            let chart = LineChart::new(spark_points)
                .id(SharedString::from(format!(
                    "a2ui-metric-spark:{}",
                    node.instance_id
                )))
                .x(|p| p.ix.clone())
                .y(|p| p.y)
                .stroke(spark_color)
                .x_axis(false)
                .y_axis(false)
                .grid(false)
                .interactive(false)
                .appear(false);
            card = card.child(div().w_full().h(px(SPARKLINE_HEIGHT)).child(chart));
        }

        card.into_any_element()
    }
}

fn format_metric_value(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(f) = n.as_f64() {
                if (f.fract()).abs() < f64::EPSILON {
                    format!("{f:.0}")
                } else {
                    format!("{f:.2}")
                }
            } else {
                n.to_string()
            }
        }
        Some(Value::Bool(b)) => b.to_string(),
        _ => MISSING_VALUE.to_string(),
    }
}
