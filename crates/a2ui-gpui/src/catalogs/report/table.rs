mod delegate;

use a2ui_core::ResolvedNode;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::table::{ColumnSort, DataTable, TableState};
use gpui_kit::{
    AnyElement, AppContext as _, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Subscription, div, px,
};
use serde_json::{Map, Value};

pub use delegate::ReportTableDelegate;

use crate::a11y::{effective_accessible_label, is_node_hidden};
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::tokens::{GAP_MD, PADDING_COMPACT, RADIUS_PANEL};
use delegate::{ColumnAlign, ColumnKind, ReportColumnSpec, format_cell};

const MAX_AUTO_TABLE_HEIGHT: f64 = 320.;
const MIN_TABLE_HEIGHT: f64 = 64.;
const TABLE_ROW_HEIGHT: f64 = 32.;
const TABLE_BORDER_ALLOWANCE: f64 = 2.;
const AVERAGE_GLYPH_WIDTH: f32 = 7.4;
const CELL_HORIZONTAL_PADDING: f32 = 24.;
const SORT_INDICATOR_WIDTH: f32 = 20.;
const MIN_AUTO_COLUMN_WIDTH: f32 = 72.;
const MAX_AUTO_COLUMN_WIDTH: f32 = 420.;
const SEARCH_INPUT_WIDTH: f32 = 220.;

struct CachedTableWidget {
    table: Entity<TableState<ReportTableDelegate>>,
    search_input: Option<Entity<InputState>>,
    _search_sub: Option<Subscription>,
}

pub struct TableComponent;

impl RenderComponent for TableComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let title = node.prop_str("title");
        let searchable = node.prop_bool("searchable").unwrap_or(false);
        let striped = node.prop_bool("striped").unwrap_or(true);
        let rows = parse_rows(node);
        let columns = fit_column_widths(parse_columns(node), &rows);
        let height = table_height(node.prop_f64("height"), rows.len());
        let default_sort = parse_default_sort(node);
        let a11y_label = effective_accessible_label(node).or_else(|| title.clone());

        if columns.is_empty() {
            return div().into_any_element();
        }

        let node_key = RenderContext::node_key(node);
        let surface_id = ctx.surface_id.clone();

        let (table_entity, search_entity) = ctx.with_cache(|cache, window, cx| {
            let key = (surface_id.clone(), node_key.clone());
            if let Some(existing) = cache
                .custom
                .get_mut(&key)
                .and_then(|b| b.downcast_mut::<CachedTableWidget>())
            {
                let cols_clone = columns.clone();
                let rows_clone = rows.clone();
                existing.table.update(cx, |ts, cx| {
                    if ts.delegate_mut().update_data(cols_clone, rows_clone) {
                        ts.refresh(cx);
                    }
                });
                (existing.table.clone(), existing.search_input.clone())
            } else {
                let delegate = ReportTableDelegate::new(columns, rows, default_sort);
                let table = cx.new(|cx| TableState::new(delegate, window, cx).sortable(true));

                let (search_input, search_sub) = if searchable {
                    let s_state =
                        cx.new(|cx| InputState::new(window, cx).placeholder("Filter rows..."));
                    let table_weak = table.downgrade();
                    let s_weak = s_state.downgrade();
                    let sub = cx.subscribe(&s_state, move |_, event, cx| {
                        if matches!(event, InputEvent::Change)
                            && let Some(s) = s_weak.upgrade()
                            && let Some(t) = table_weak.upgrade()
                        {
                            let q = s.read(cx).value().to_string();
                            t.update(cx, |ts, cx| {
                                ts.delegate_mut().set_search_query(q);
                                ts.refresh(cx);
                            });
                        }
                    });
                    (Some(s_state), Some(sub))
                } else {
                    (None, None)
                };

                let cached = CachedTableWidget {
                    table: table.clone(),
                    search_input: search_input.clone(),
                    _search_sub: search_sub,
                };
                cache.custom.insert(key, Box::new(cached));
                (table, search_input)
            }
        });

        let theme = ctx.theme();
        let bg = theme.background;
        let border = theme.border;
        let fg = theme.foreground;

        let mut card = div()
            .id(SharedString::from(format!(
                "a2ui-table:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_MD)
            .p(PADDING_COMPACT)
            .rounded(RADIUS_PANEL)
            .border_1()
            .border_color(border)
            .bg(bg)
            .w_full();

        if title.is_some() || search_entity.is_some() {
            let mut top = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(GAP_MD);
            if let Some(t) = title {
                top = top.child(div().text_sm().text_color(fg).child(t));
            }
            if let Some(s_ent) = search_entity {
                top = top.child(div().w(px(SEARCH_INPUT_WIDTH)).child(Input::new(&s_ent)));
            }
            card = card.child(top);
        }

        let mut dt = DataTable::new(&table_entity).stripe(striped).bordered(true);
        if let Some(lbl) = a11y_label {
            dt = dt.accessibility_label(lbl);
        }

        card = card.child(div().w_full().h(px(height)).child(dt));
        if node.weight.is_some() {
            card = card.flex_1();
        }
        card.into_any_element()
    }
}

fn parse_columns(node: &ResolvedNode) -> Vec<ReportColumnSpec> {
    let Some(arr) = node.prop_value("columns").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let key = obj.get("key")?.as_str()?.to_string();
            let label = obj
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or(&key)
                .to_string();
            let kind =
                ColumnKind::from(obj.get("kind").and_then(Value::as_str).unwrap_or_default());
            let sortable = obj.get("sortable").and_then(Value::as_bool).unwrap_or(true);
            let align = obj
                .get("align")
                .and_then(Value::as_str)
                .map(ColumnAlign::from);
            let width = obj.get("width").and_then(Value::as_f64).map(|w| w as f32);
            Some(ReportColumnSpec {
                key,
                label,
                kind,
                sortable,
                align,
                width,
            })
        })
        .collect()
}

fn table_height(requested: Option<f64>, row_count: usize) -> f32 {
    let rows = f64::from(u32::try_from(row_count).unwrap_or(u32::MAX));
    let natural = (rows + 1.) * TABLE_ROW_HEIGHT + TABLE_BORDER_ALLOWANCE;
    let cap = requested
        .unwrap_or(MAX_AUTO_TABLE_HEIGHT)
        .max(MIN_TABLE_HEIGHT);
    natural.clamp(MIN_TABLE_HEIGHT, cap) as f32
}

fn fit_column_widths(
    columns: Vec<ReportColumnSpec>,
    rows: &[Map<String, Value>],
) -> Vec<ReportColumnSpec> {
    columns
        .into_iter()
        .map(|mut column| {
            if column.width.is_none() {
                let longest_cell = rows
                    .iter()
                    .filter_map(|row| row.get(&column.key))
                    .map(|value| format_cell(value, column.kind).chars().count())
                    .max()
                    .unwrap_or(0);
                let longest = longest_cell.max(column.label.chars().count());
                let glyphs = f32::from(u16::try_from(longest).unwrap_or(u16::MAX));
                let sort_space = if column.sortable {
                    SORT_INDICATOR_WIDTH
                } else {
                    0.
                };
                column.width = Some(
                    (glyphs * AVERAGE_GLYPH_WIDTH + CELL_HORIZONTAL_PADDING + sort_space)
                        .clamp(MIN_AUTO_COLUMN_WIDTH, MAX_AUTO_COLUMN_WIDTH),
                );
            }
            column
        })
        .collect()
}

fn parse_rows(node: &ResolvedNode) -> Vec<Map<String, Value>> {
    node.prop_value("rows")
        .and_then(Value::as_array)
        .map_or_default(|arr| arr.iter().filter_map(|v| v.as_object().cloned()).collect())
}

fn parse_default_sort(node: &ResolvedNode) -> Option<(String, ColumnSort)> {
    let obj = node.prop_value("defaultSort")?.as_object()?;
    let key = obj.get("key")?.as_str()?.to_string();
    let dir = match obj.get("direction").and_then(Value::as_str) {
        Some("desc") => ColumnSort::Descending,
        _ => ColumnSort::Ascending,
    };
    Some((key, dir))
}

#[must_use]
pub fn format_cell_text(value: &Value, kind: &str) -> String {
    format_cell(value, ColumnKind::from(kind))
}
