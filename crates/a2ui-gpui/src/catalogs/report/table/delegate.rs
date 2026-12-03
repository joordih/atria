use std::cmp::Ordering;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::tag::Tag;
use gpui_kit::{
    App, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use serde_json::{Map, Value};

const MIN_COLUMN_WIDTH: f32 = 40.;
const MISSING_CELL: &str = "—";
const PERCENT_SCALE: f64 = 100.;
const POSITIVE_BADGE_MARKERS: [&str; 5] = ["ok", "pass", "active", "success", "up"];
const WARNING_BADGE_MARKERS: [&str; 2] = ["warn", "pending"];
const NEGATIVE_BADGE_MARKERS: [&str; 3] = ["fail", "err", "down"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ColumnKind {
    #[default]
    Text,
    Number,
    Currency,
    Percent,
    Badge,
}

impl From<&str> for ColumnKind {
    fn from(name: &str) -> Self {
        match name {
            "number" => Self::Number,
            "currency" => Self::Currency,
            "percent" => Self::Percent,
            "badge" => Self::Badge,
            _ => Self::Text,
        }
    }
}

impl ColumnKind {
    fn is_numeric(self) -> bool {
        matches!(self, Self::Number | Self::Currency | Self::Percent)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ColumnAlign {
    Left,
    Center,
    Right,
}

impl From<&str> for ColumnAlign {
    fn from(name: &str) -> Self {
        match name {
            "center" => Self::Center,
            "right" => Self::Right,
            _ => Self::Left,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ReportColumnSpec {
    pub key: String,
    pub label: String,
    pub kind: ColumnKind,
    pub sortable: bool,
    pub align: Option<ColumnAlign>,
    pub width: Option<f32>,
}

pub struct ReportTableDelegate {
    columns: Vec<ReportColumnSpec>,
    all_rows: Vec<Map<String, Value>>,
    visible_indices: Vec<usize>,
    search_query: String,
    active_sort: Option<(String, ColumnSort)>,
}

impl ReportTableDelegate {
    pub(super) fn new(
        columns: Vec<ReportColumnSpec>,
        all_rows: Vec<Map<String, Value>>,
        default_sort: Option<(String, ColumnSort)>,
    ) -> Self {
        let visible_indices = (0..all_rows.len()).collect();
        let mut this = Self {
            columns,
            all_rows,
            visible_indices,
            search_query: String::new(),
            active_sort: default_sort,
        };
        this.recompute_visible();
        this
    }

    pub(super) fn update_data(
        &mut self,
        columns: Vec<ReportColumnSpec>,
        all_rows: Vec<Map<String, Value>>,
    ) -> bool {
        if self.columns == columns && self.all_rows == all_rows {
            return false;
        }
        self.columns = columns;
        self.all_rows = all_rows;
        self.recompute_visible();
        true
    }

    pub(super) fn set_search_query(&mut self, query: String) {
        self.search_query = query;
        self.recompute_visible();
    }

    #[must_use]
    pub fn active_sort(&self) -> Option<(String, ColumnSort)> {
        self.active_sort.clone()
    }

    #[must_use]
    pub fn visible_row_count(&self) -> usize {
        self.visible_indices.len()
    }

    fn recompute_visible(&mut self) {
        let q = self.search_query.trim().to_lowercase();
        let mut indices: Vec<usize> = (0..self.all_rows.len())
            .filter(|&ix| {
                if q.is_empty() {
                    return true;
                }
                let row = &self.all_rows[ix];
                self.columns.iter().any(|col| {
                    row.get(&col.key)
                        .is_some_and(|v| format_cell(v, col.kind).to_lowercase().contains(&q))
                })
            })
            .collect();

        if let Some((sort_key, sort_dir)) = &self.active_sort
            && *sort_dir != ColumnSort::Default
        {
            let kind = self
                .columns
                .iter()
                .find(|c| c.key == *sort_key)
                .map_or(ColumnKind::Text, |c| c.kind);
            indices.sort_by(|&a, &b| {
                let va = self.all_rows[a].get(sort_key);
                let vb = self.all_rows[b].get(sort_key);
                let ord = compare_cell_values(va, vb, kind);
                if *sort_dir == ColumnSort::Descending {
                    ord.reverse()
                } else {
                    ord
                }
            });
        }
        self.visible_indices = indices;
    }
}

impl TableDelegate for ReportTableDelegate {
    fn columns_count(&self, _cx: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _cx: &App) -> usize {
        self.visible_indices.len()
    }

    fn column(&self, col_ix: usize, _cx: &App) -> Column {
        let spec = &self.columns[col_ix];
        let mut col = Column::new(spec.key.clone(), spec.label.clone());
        if spec.sortable {
            col = col.sortable();
        }
        if let Some((active_key, dir)) = &self.active_sort
            && active_key == &spec.key
        {
            col = col.sort(*dir);
        }
        if let Some(w) = spec.width {
            col = col.width(px(w.max(MIN_COLUMN_WIDTH)));
        }
        let default_align = if spec.kind.is_numeric() {
            ColumnAlign::Right
        } else {
            ColumnAlign::Left
        };
        match spec.align.unwrap_or(default_align) {
            ColumnAlign::Center => col.text_center(),
            ColumnAlign::Right => col.text_right(),
            ColumnAlign::Left => col,
        }
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        if let Some(spec) = self.columns.get(col_ix) {
            self.active_sort = Some((spec.key.clone(), sort));
            self.recompute_visible();
            cx.notify();
        }
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(&real_row_ix) = self.visible_indices.get(row_ix) else {
            return div().into_any_element();
        };
        let spec = &self.columns[col_ix];
        let text = self
            .all_rows
            .get(real_row_ix)
            .and_then(|r| r.get(&spec.key))
            .map_or_default(|v| format_cell(v, spec.kind));
        if spec.kind == ColumnKind::Badge {
            return div()
                .flex()
                .items_center()
                .child(badge_tag(&text).child(text))
                .into_any_element();
        }
        div()
            .text_sm()
            .text_color(cx.theme().foreground)
            .child(text)
            .into_any_element()
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _cx: &App) -> Option<SharedString> {
        let real_row_ix = *self.visible_indices.get(row_ix)?;
        let spec = self.columns.get(col_ix)?;
        let val = self.all_rows.get(real_row_ix)?.get(&spec.key)?;
        Some(format_cell(val, spec.kind).into())
    }
}

fn badge_tag(text: &str) -> Tag {
    let tone = text.to_lowercase();
    let mentions_any = |markers: &[&str]| markers.iter().any(|m| tone.contains(m));
    if mentions_any(&POSITIVE_BADGE_MARKERS) {
        Tag::success()
    } else if mentions_any(&WARNING_BADGE_MARKERS) {
        Tag::warning()
    } else if mentions_any(&NEGATIVE_BADGE_MARKERS) {
        Tag::danger()
    } else {
        Tag::secondary()
    }
}

fn compare_cell_values(a: Option<&Value>, b: Option<&Value>, kind: ColumnKind) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(va), Some(vb)) => {
            if kind.is_numeric()
                && let (Some(na), Some(nb)) = (va.as_f64(), vb.as_f64())
            {
                return na.partial_cmp(&nb).unwrap_or(Ordering::Equal);
            }
            format_cell(va, kind).cmp(&format_cell(vb, kind))
        }
    }
}

pub(super) fn format_cell(value: &Value, kind: ColumnKind) -> String {
    match value {
        Value::Null => MISSING_CELL.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            match kind {
                ColumnKind::Currency => format!("${f:.2}"),
                ColumnKind::Percent => format!("{:.1}%", f * PERCENT_SCALE),
                ColumnKind::Text | ColumnKind::Number | ColumnKind::Badge => n
                    .as_i64()
                    .map_or_else(|| format!("{f:.2}"), |i| i.to_string()),
            }
        }
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}
