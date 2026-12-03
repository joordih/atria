use std::any::Any;
use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::component::date_picker::DatePickerState;
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::slider::SliderState;
use gpui_kit::component::time_field::TimeFieldState;
use gpui_kit::{Entity, HighlightStyle, Subscription};

pub struct CachedInput {
    pub entity: Entity<InputState>,
    pub last_bound: String,
    pub _subscription: Subscription,
}

pub struct CachedTextarea {
    pub entity: Entity<TextareaState>,
    pub last_bound: String,
    pub _subscription: Subscription,
}

pub struct CachedSlider {
    pub entity: Entity<SliderState>,
    pub min: f32,
    pub max: f32,
    pub last_bound: f32,
    pub _subscription: Subscription,
}

pub struct CachedDatePicker {
    pub entity: Entity<DatePickerState>,
    pub last_bound: String,
    pub _subscription: Subscription,
}

pub struct CachedTimeField {
    pub entity: Entity<TimeFieldState>,
    pub last_bound: String,
    pub _subscription: Subscription,
}

#[derive(Clone, Debug)]
pub enum HighlightCacheState {
    Pending,
    Ready(Vec<(Range<usize>, HighlightStyle)>),
}

#[derive(Default)]
pub struct WidgetStateCache {
    pub inputs: HashMap<(String, String), CachedInput>,
    pub textareas: HashMap<(String, String), CachedTextarea>,
    pub sliders: HashMap<(String, String), CachedSlider>,
    pub date_pickers: HashMap<(String, String), CachedDatePicker>,
    pub time_fields: HashMap<(String, String), CachedTimeField>,
    pub selected_tabs: HashMap<(String, String), usize>,
    pub open_modals: HashMap<(String, String), bool>,
    pub custom: HashMap<(String, String), Box<dyn Any>>,
    pub code_highlights: HashMap<u64, HighlightCacheState>,
}

impl WidgetStateCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn prune_surface(&mut self, surface_id: &str) {
        self.inputs.retain(|(s, _), _| s != surface_id);
        self.textareas.retain(|(s, _), _| s != surface_id);
        self.sliders.retain(|(s, _), _| s != surface_id);
        self.date_pickers.retain(|(s, _), _| s != surface_id);
        self.time_fields.retain(|(s, _), _| s != surface_id);
        self.selected_tabs.retain(|(s, _), _| s != surface_id);
        self.open_modals.retain(|(s, _), _| s != surface_id);
        self.custom.retain(|(s, _), _| s != surface_id);
    }

    pub fn forget_node_widgets(&mut self, key: &(String, String)) {
        self.inputs.remove(key);
        self.textareas.remove(key);
        self.sliders.remove(key);
        self.date_pickers.remove(key);
        self.time_fields.remove(key);
        self.selected_tabs.remove(key);
        self.open_modals.remove(key);
        self.custom.remove(key);
    }

    pub fn get_or_insert_custom<T: 'static>(
        &mut self,
        surface_id: &str,
        key: &str,
        make: impl FnOnce() -> T,
    ) -> Option<&mut T> {
        let k = (surface_id.to_string(), key.to_string());
        let needs_init = match self.custom.get(&k) {
            Some(existing) => !existing.is::<T>(),
            None => true,
        };
        if needs_init {
            self.custom.insert(k.clone(), Box::new(make()));
        }
        self.custom.get_mut(&k).and_then(|b| b.downcast_mut::<T>())
    }

    #[must_use]
    pub fn get_custom<T: 'static>(&self, surface_id: &str, key: &str) -> Option<&T> {
        self.custom
            .get(&(surface_id.to_string(), key.to_string()))
            .and_then(|b| b.downcast_ref::<T>())
    }
}
