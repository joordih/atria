use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog::CatalogRegistry;
use crate::data_model::{DataContext, DataModel};
use crate::expressions::{coerce_to_bool, coerce_to_string};
use crate::functions::{CollectionCache, FunctionRegistry, ValidationResult};
use crate::limits::Limits;
use crate::protocol::{ComponentData, LiveMode, ROOT_COMPONENT_ID};

mod actions;
mod checks;
mod children;
mod component;
mod props;

pub use actions::eval_action_value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NodeStatus {
    Resolved,
    Pending,
    UnknownType,
    Cyclic,
    Truncated,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedAccessibility {
    pub label: Option<String>,
    pub description: Option<String>,
    pub live: LiveMode,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedProp {
    pub value: Value,
    pub writable_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedNode {
    pub instance_id: String,
    pub component_id: String,
    pub component_type: String,
    pub catalog_id: String,
    pub status: NodeStatus,
    pub props: BTreeMap<String, ResolvedProp>,
    pub children: Vec<ResolvedNode>,
    pub named_slots: BTreeMap<String, ResolvedNode>,
    pub accessibility: ResolvedAccessibility,
    pub is_valid: bool,
    pub validation_errors: Vec<String>,
    pub validation_results: Vec<ValidationResult>,
    pub data_context: DataContext,
    pub template_index: Option<usize>,
    pub weight: Option<f32>,
}

impl ResolvedNode {
    #[must_use]
    pub fn prop_value(&self, name: &str) -> Option<&Value> {
        self.props.get(name).map(|p| &p.value)
    }

    #[must_use]
    pub fn prop_str(&self, name: &str) -> Option<String> {
        self.prop_value(name).map(coerce_to_string)
    }

    #[must_use]
    pub fn prop_bool(&self, name: &str) -> Option<bool> {
        self.prop_value(name).map(coerce_to_bool)
    }

    #[must_use]
    pub fn prop_f64(&self, name: &str) -> Option<f64> {
        self.prop_value(name).and_then(Value::as_f64)
    }

    #[must_use]
    pub fn writable_path(&self, name: &str) -> Option<&str> {
        self.props
            .get(name)
            .and_then(|p| p.writable_path.as_deref())
    }
}

#[derive(Debug, Clone, Default)]
pub struct ResolutionDiff {
    pub live_instances: BTreeSet<String>,
    pub emissions: BTreeMap<String, usize>,
    pub created: Vec<String>,
    pub destroyed: Vec<String>,
}

#[derive(Debug, Default)]
pub struct NodeResolver {
    previous_snapshots: BTreeMap<String, (String, Value)>,
    collection_cache: Arc<Mutex<CollectionCache>>,
    opened_urls: Arc<Mutex<Vec<String>>>,
}

impl NodeResolver {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn take_opened_urls(&self) -> Vec<String> {
        self.opened_urls
            .lock()
            .map_or_default(|mut g| std::mem::take(&mut *g))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn resolve(
        &mut self,
        components: &BTreeMap<String, ComponentData>,
        surface_catalog_id: Option<&str>,
        data_model: &DataModel,
        catalogs: &CatalogRegistry,
        functions: &FunctionRegistry,
        limits: &Limits,
    ) -> (Option<ResolvedNode>, ResolutionDiff) {
        let mut diff = ResolutionDiff::default();
        if !components.contains_key(ROOT_COMPONENT_ID) {
            let destroyed: Vec<String> = self.previous_snapshots.keys().cloned().collect();
            self.previous_snapshots.clear();
            diff.destroyed = destroyed;
            return (None, diff);
        }

        let mut active_stack = BTreeSet::new();
        let mut new_snapshots = BTreeMap::new();
        let mut budget = limits.max_resolved_nodes;
        let root_ctx = DataContext::default();

        let root_node = self.resolve_component(
            ROOT_COMPONENT_ID,
            ROOT_COMPONENT_ID,
            components,
            surface_catalog_id,
            data_model,
            &root_ctx,
            None,
            catalogs,
            functions,
            limits,
            &mut active_stack,
            &mut new_snapshots,
            &mut diff,
            &mut budget,
            0,
        );

        for old_id in self.previous_snapshots.keys() {
            if !new_snapshots.contains_key(old_id) {
                diff.destroyed.push(old_id.clone());
            }
        }
        diff.live_instances = new_snapshots.keys().cloned().collect();
        self.previous_snapshots = new_snapshots;

        (Some(root_node), diff)
    }
}
