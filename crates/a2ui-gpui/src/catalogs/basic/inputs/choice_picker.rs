use std::collections::BTreeSet;
use std::rc::Rc;

use a2ui_core::ResolvedNode;
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::{
    AnyElement, App, AppContext as _, Div, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, WeakEntity, div,
};
use serde_json::Value;

use crate::a11y::is_node_hidden;
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::runtime::A2uiRuntime;
use crate::state_cache::CachedInput;
use crate::tokens::{GAP_SM, GAP_XS};

const FILTER_PLACEHOLDER: &str = "Filter options...";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SelectionMode {
    #[default]
    MutuallyExclusive,
    MultipleSelection,
}

impl From<&str> for SelectionMode {
    fn from(name: &str) -> Self {
        match name {
            "multipleSelection" => Self::MultipleSelection,
            _ => Self::MutuallyExclusive,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DisplayStyle {
    #[default]
    Checkbox,
    Chips,
}

impl From<&str> for DisplayStyle {
    fn from(name: &str) -> Self {
        match name {
            "chips" => Self::Chips,
            _ => Self::Checkbox,
        }
    }
}

struct ChoiceOption {
    label: String,
    value: String,
}

struct SelectionWriter {
    surface_id: String,
    path: String,
    runtime: WeakEntity<A2uiRuntime>,
}

impl SelectionWriter {
    fn write(&self, selection: impl IntoIterator<Item = String>, cx: &mut App) {
        let arr = Value::Array(selection.into_iter().map(Value::String).collect());
        if let Some(entity) = self.runtime.upgrade() {
            entity.update(cx, |rt, cx| {
                rt.write_ui_input(&self.surface_id, &self.path, arr, cx);
            });
        }
    }
}

struct ChoiceList<'a> {
    node_key: &'a str,
    options: &'a [ChoiceOption],
    selected: &'a BTreeSet<String>,
    writer: Option<Rc<SelectionWriter>>,
}

fn parse_selected(node: &ResolvedNode) -> BTreeSet<String> {
    node.prop_value("value")
        .and_then(|v| v.as_array())
        .map_or_default(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
}

fn parse_options(node: &ResolvedNode) -> Vec<ChoiceOption> {
    node.prop_value("options")
        .and_then(|v| v.as_array())
        .map_or_default(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let label = item.get("label").and_then(|v| v.as_str())?;
                    let value = item.get("value").and_then(|v| v.as_str())?;
                    Some(ChoiceOption {
                        label: label.to_string(),
                        value: value.to_string(),
                    })
                })
                .collect()
        })
}

fn cached_filter_input(
    ctx: &mut RenderContext<'_, '_>,
    surface_id: &str,
    node_key: &str,
) -> Entity<InputState> {
    let filter_key = (surface_id.to_string(), format!("{node_key}::filter"));
    let rt_weak = ctx.runtime.downgrade();
    ctx.with_cache(|cache, window, cx| {
        if let Some(existing) = cache.inputs.get(&filter_key) {
            return existing.entity.clone();
        }
        let state = cx.new(|cx| InputState::new(window, cx).placeholder(FILTER_PLACEHOLDER));
        let sub = cx.subscribe(&state, move |_, event, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(entity) = rt_weak.upgrade()
            {
                entity.update(cx, |_, cx| {
                    cx.notify();
                });
            }
        });
        cache.inputs.insert(
            filter_key,
            CachedInput {
                entity: state.clone(),
                last_bound: String::new(),
                _subscription: sub,
            },
        );
        state
    })
}

fn render_chips(list: &ChoiceList<'_>, mode: SelectionMode) -> Div {
    let mut row = div().flex().flex_row().flex_wrap().gap(GAP_SM);
    for (ix, option) in list.options.iter().enumerate() {
        let mut chip = KitButton::new(SharedString::from(format!(
            "a2ui-choice-chip:{}:{ix}",
            list.node_key
        )))
        .label(option.label.clone());
        chip = if list.selected.contains(&option.value) {
            chip.primary()
        } else {
            chip.outline()
        };
        if let Some(writer) = &list.writer {
            let writer = Rc::clone(writer);
            let value = option.value.clone();
            let previous = list.selected.clone();
            chip = chip.on_click(move |_, _, cx| {
                let mut next = previous.clone();
                match mode {
                    SelectionMode::MultipleSelection => {
                        if !next.remove(&value) {
                            next.insert(value.clone());
                        }
                    }
                    SelectionMode::MutuallyExclusive => {
                        next.clear();
                        next.insert(value.clone());
                    }
                }
                writer.write(next, cx);
            });
        }
        row = row.child(chip);
    }
    row
}

fn render_radio_group(list: &ChoiceList<'_>) -> RadioGroup {
    let selected_ix = list
        .options
        .iter()
        .position(|option| list.selected.contains(&option.value));
    let radios: Vec<Radio> = list
        .options
        .iter()
        .enumerate()
        .map(|(ix, option)| {
            Radio::new(SharedString::from(format!(
                "a2ui-radio-opt:{}:{ix}",
                list.node_key
            )))
            .label(option.label.clone())
        })
        .collect();

    let group = RadioGroup::vertical(SharedString::from(format!(
        "a2ui-radio-group:{}",
        list.node_key
    )))
    .selected_index(selected_ix)
    .children(radios);
    let Some(writer) = list.writer.clone() else {
        return group;
    };
    let values: Vec<String> = list.options.iter().map(|o| o.value.clone()).collect();
    group.on_change(move |ix, _, cx| {
        if let Some(value) = values.get(*ix) {
            writer.write([value.clone()], cx);
        }
    })
}

fn render_checkbox_list(list: &ChoiceList<'_>) -> Div {
    let mut column = div().flex().flex_col().gap(GAP_XS);
    for (ix, option) in list.options.iter().enumerate() {
        let mut cb = Checkbox::new(SharedString::from(format!(
            "a2ui-choice-cb:{}:{ix}",
            list.node_key
        )))
        .checked(list.selected.contains(&option.value))
        .label(option.label.clone());
        if let Some(writer) = &list.writer {
            let writer = Rc::clone(writer);
            let value = option.value.clone();
            let previous = list.selected.clone();
            cb = cb.on_change(move |is_checked, _, cx| {
                let mut next = previous.clone();
                if *is_checked {
                    next.insert(value.clone());
                } else {
                    next.remove(&value);
                }
                writer.write(next, cx);
            });
        }
        column = column.child(cb);
    }
    column
}

pub struct ChoicePickerComponent;

impl RenderComponent for ChoicePickerComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }

        let label = node.prop_str("label");
        let mode = SelectionMode::from(node.prop_str("variant").as_deref().unwrap_or_default());
        let display_style =
            DisplayStyle::from(node.prop_str("displayStyle").as_deref().unwrap_or_default());
        let filterable = node.prop_bool("filterable").unwrap_or(false);
        let selected = parse_selected(node);
        let options = parse_options(node);

        let node_key = RenderContext::node_key(node);
        let surface_id = ctx.surface_id.clone();

        let filter_input = filterable.then(|| cached_filter_input(ctx, &surface_id, &node_key));
        let filter_query = filter_input
            .as_ref()
            .map_or_default(|entity| entity.read(ctx.app).value().to_lowercase());

        let visible_options: Vec<ChoiceOption> = options
            .into_iter()
            .filter(|option| {
                filter_query.is_empty()
                    || option.label.to_lowercase().contains(&filter_query)
                    || option.value.to_lowercase().contains(&filter_query)
            })
            .collect();

        let fg = ctx.theme().foreground;
        let mut container = div()
            .id(SharedString::from(format!(
                "a2ui-choice-picker:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_SM)
            .w_full();
        if let Some(lbl) = label {
            container = container.child(div().text_xs().text_color(fg).child(lbl));
        }
        if let Some(filter_entity) = filter_input {
            container = container.child(Input::new(&filter_entity));
        }

        let writer = node.writable_path("value").map(|path| {
            Rc::new(SelectionWriter {
                surface_id,
                path: path.to_string(),
                runtime: ctx.runtime.downgrade(),
            })
        });
        let list = ChoiceList {
            node_key: &node_key,
            options: &visible_options,
            selected: &selected,
            writer,
        };
        container = match (display_style, mode) {
            (DisplayStyle::Chips, _) => container.child(render_chips(&list, mode)),
            (DisplayStyle::Checkbox, SelectionMode::MutuallyExclusive) => {
                container.child(render_radio_group(&list))
            }
            (DisplayStyle::Checkbox, SelectionMode::MultipleSelection) => {
                container.child(render_checkbox_list(&list))
            }
        };

        container.into_any_element()
    }
}
