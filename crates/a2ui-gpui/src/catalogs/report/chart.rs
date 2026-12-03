use std::collections::BTreeMap;

use a2ui_core::ResolvedNode;
use gpui_kit::component::chart::{AreaChart, BarChart, LineChart};
use gpui_kit::{
    AnyElement, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, div, px, rgb,
};
use serde_json::Value;

use crate::a11y::is_node_hidden;
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::tokens::{
    GAP_MD, GAP_ROOMY, GAP_XS, PADDING_COMPACT, PADDING_PANEL, RADIUS_PANEL, RADIUS_SWATCH,
};

const DEFAULT_CHART_HEIGHT: f64 = 260.;
const MIN_CHART_HEIGHT: f64 = 80.;
const AREA_FILL_ALPHA: f32 = 0.25;
const LEGEND_SWATCH_SIZE: f32 = 8.;
const DEFAULT_X_KEY: &str = "x";
const DEFAULT_Y_KEY: &str = "y";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ChartKind {
    #[default]
    Line,
    Bar,
    Area,
}

impl From<&str> for ChartKind {
    fn from(name: &str) -> Self {
        match name {
            "bar" => Self::Bar,
            "area" => Self::Area,
            _ => Self::Line,
        }
    }
}

#[derive(Clone)]
struct ChartPoint {
    x: SharedString,
    y: f64,
}

#[derive(Clone)]
struct MultiPoint {
    x: SharedString,
    ys: Vec<f64>,
}

struct ParsedSeries {
    name: String,
    color: Option<Hsla>,
    points: Vec<ChartPoint>,
}

pub struct ChartComponent;

impl RenderComponent for ChartComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }

        let kind = ChartKind::from(node.prop_str("kind").as_deref().unwrap_or_default());
        let title = node.prop_str("title");
        let x_label = node.prop_str("xLabel");
        let y_label = node.prop_str("yLabel");
        let height = node
            .prop_f64("height")
            .unwrap_or(DEFAULT_CHART_HEIGHT)
            .max(MIN_CHART_HEIGHT) as f32;
        let show_grid = node.prop_bool("showGrid").unwrap_or(true);
        let show_legend = node.prop_bool("showLegend").unwrap_or(true);

        let series_list = parse_series_list(node);
        let theme = ctx.theme();
        let palette = [
            theme.chart_1,
            theme.chart_2,
            theme.chart_3,
            theme.chart_4,
            theme.chart_5,
        ];
        let bg = theme.background;
        let border = theme.border;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;

        if series_list.is_empty() {
            return div()
                .id(SharedString::from(format!(
                    "a2ui-chart-empty:{}",
                    node.instance_id
                )))
                .p(PADDING_COMPACT)
                .rounded(RADIUS_PANEL)
                .border_1()
                .border_color(border)
                .text_xs()
                .text_color(muted)
                .child("No chart series data")
                .into_any_element();
        }

        let chart_el: AnyElement = match kind {
            ChartKind::Bar => {
                let first = &series_list[0];
                let color = first.color.unwrap_or(palette[0]);
                BarChart::new(first.points.clone())
                    .id(SharedString::from(format!(
                        "a2ui-bar-chart:{}",
                        node.instance_id
                    )))
                    .name(first.name.clone())
                    .band(|p| p.x.clone())
                    .value(|p| p.y)
                    .fill(move |_, _, _, _| color)
                    .grid(show_grid)
                    .into_any_element()
            }
            ChartKind::Area => {
                let aligned = align_multi_series(&series_list);
                let mut chart = AreaChart::new(aligned)
                    .id(SharedString::from(format!(
                        "a2ui-area-chart:{}",
                        node.instance_id
                    )))
                    .x(|p| p.x.clone())
                    .grid(show_grid)
                    .linear();
                for (ix, s) in series_list.iter().enumerate() {
                    let c = s.color.unwrap_or(palette[ix % palette.len()]);
                    chart = chart
                        .name(s.name.clone())
                        .y(move |p| p.ys.get(ix).copied().unwrap_or(0.0))
                        .stroke(c)
                        .fill(c.alpha(AREA_FILL_ALPHA));
                }
                chart.into_any_element()
            }
            ChartKind::Line => {
                let first = &series_list[0];
                let color = first.color.unwrap_or(palette[0]);
                LineChart::new(first.points.clone())
                    .id(SharedString::from(format!(
                        "a2ui-line-chart:{}",
                        node.instance_id
                    )))
                    .name(first.name.clone())
                    .x(|p| p.x.clone())
                    .y(|p| p.y)
                    .stroke(color)
                    .dot()
                    .grid(show_grid)
                    .into_any_element()
            }
        };

        let mut card = div()
            .id(SharedString::from(format!(
                "a2ui-chart:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_MD)
            .p(PADDING_PANEL)
            .rounded(RADIUS_PANEL)
            .border_1()
            .border_color(border)
            .bg(bg)
            .w_full();

        if title.is_some() || show_legend {
            let mut top = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(GAP_MD);
            if let Some(t) = title {
                top = top.child(div().text_sm().text_color(fg).child(t));
            }
            if show_legend {
                let mut legend = div().flex().flex_row().flex_wrap().gap(GAP_ROOMY);
                for (ix, s) in series_list.iter().enumerate() {
                    let c = s.color.unwrap_or(palette[ix % palette.len()]);
                    legend = legend.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(GAP_XS)
                            .child(
                                div()
                                    .size(px(LEGEND_SWATCH_SIZE))
                                    .rounded(RADIUS_SWATCH)
                                    .bg(c),
                            )
                            .child(div().text_xs().text_color(muted).child(s.name.clone())),
                    );
                }
                top = top.child(legend);
            }
            card = card.child(top);
        }

        if let Some(yl) = y_label {
            card = card.child(div().text_xs().text_color(muted).child(yl));
        }

        card = card.child(div().w_full().h(px(height)).child(chart_el));

        if let Some(xl) = x_label {
            card = card.child(
                div()
                    .flex()
                    .justify_center()
                    .text_xs()
                    .text_color(muted)
                    .child(xl),
            );
        }

        if node.weight.is_some() {
            card = card.flex_1();
        }
        card.into_any_element()
    }
}

fn parse_series_list(node: &ResolvedNode) -> Vec<ParsedSeries> {
    let Some(arr) = node.prop_value("series").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .map_or_else(|| format!("Series {}", idx + 1), str::to_string);
        let x_key = obj
            .get("xKey")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_X_KEY);
        let y_key = obj
            .get("yKey")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_Y_KEY);
        let color = obj
            .get("color")
            .and_then(Value::as_str)
            .and_then(parse_hex_color);
        let points = parse_points(obj.get("data"), x_key, y_key);
        out.push(ParsedSeries {
            name,
            color,
            points,
        });
    }
    out
}

fn parse_points(data: Option<&Value>, x_key: &str, y_key: &str) -> Vec<ChartPoint> {
    let Some(arr) = data.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        if let Some(num) = item.as_f64() {
            out.push(ChartPoint {
                x: format!("{}", idx + 1).into(),
                y: num,
            });
        } else if let Some(obj) = item.as_object() {
            let x_val = obj
                .get(x_key)
                .or_else(|| obj.get("label"))
                .or_else(|| obj.get("name"));
            let x_str = match x_val {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => format!("{}", idx + 1),
            };
            let y_val = obj
                .get(y_key)
                .or_else(|| obj.get("val"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            out.push(ChartPoint {
                x: x_str.into(),
                y: y_val,
            });
        }
    }
    out
}

fn align_multi_series(series: &[ParsedSeries]) -> Vec<MultiPoint> {
    let mut order: Vec<SharedString> = Vec::new();
    let mut by_x: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let count = series.len();
    for (s_ix, s) in series.iter().enumerate() {
        for pt in &s.points {
            let key = pt.x.to_string();
            if !by_x.contains_key(&key) {
                order.push(pt.x.clone());
                by_x.insert(key.clone(), vec![0.0; count]);
            }
            if let Some(row) = by_x.get_mut(&key) {
                row[s_ix] = pt.y;
            }
        }
    }
    order
        .into_iter()
        .map(|x| {
            let ys = by_x
                .remove(&x.to_string())
                .unwrap_or_else(|| vec![0.0; count]);
            MultiPoint { x, ys }
        })
        .collect()
}

fn parse_hex_color(hex: &str) -> Option<Hsla> {
    let trimmed = hex.trim().strip_prefix('#')?;
    if trimmed.len() == 6
        && let Ok(val) = u32::from_str_radix(trimmed, 16)
    {
        return Some(rgb(val).into());
    }
    None
}
