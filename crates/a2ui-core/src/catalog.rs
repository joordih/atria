use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use jsonschema::Validator;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::{A2uiError, ErrorCode};

mod derive;
mod parse;
mod refs;
mod schema;
mod validators;

pub const COMMON_TYPES_V1_JSON: &str =
    include_str!("../../../conformance/vendor/specification/v1_0/json/common_types.json");

pub const CATALOG_DEFINITION_V1_JSON: &str =
    include_str!("../../../conformance/vendor/specification/v1_0/json/catalog_definition.json");

pub const AGENT_TO_RENDERER_V1_JSON: &str =
    include_str!("../../../conformance/vendor/specification/v1_0/json/agent_to_renderer.json");

pub const RENDERER_TO_AGENT_V1_JSON: &str =
    include_str!("../../../conformance/vendor/specification/v1_0/json/renderer_to_agent.json");

pub const BASIC_CATALOG_V1_JSON: &str =
    include_str!("../../../conformance/vendor/catalogs/basic/v1/catalog.json");

pub const REPORT_CATALOG_V1_JSON: &str = include_str!("../../../catalogs/report/v1/catalog.json");

pub const BASIC_CATALOG_ID: &str =
    "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";

pub const BASIC_CATALOG_ALT_ID: &str = "https://a2ui.org/catalogs/basic/v1/catalog.json";

pub const REPORT_CATALOG_ID: &str = "https://github.com/joordih/atria/catalogs/report/v1";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AllowedCallers {
    #[default]
    RendererOnly,
    AgentOnly,
    RendererOrAgent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatalogFunctionSpec {
    pub name: String,
    pub description: Option<String>,
    pub return_type: String,
    pub allowed_callers: AllowedCallers,
    pub requires_user_activation: bool,
    pub raw_schema: Value,
    pub args_schema: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatalogComponentSpec {
    pub name: String,
    pub description: Option<String>,
    pub allowed_parents: Option<Vec<String>>,
    pub allowed_children: Option<Vec<String>>,
    pub raw_schema: Value,
    pub declared_properties: BTreeSet<String>,
    pub has_checkable: bool,
}

impl CatalogComponentSpec {
    #[must_use]
    pub fn child_id_props(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        collect_child_id_prop_names(&self.raw_schema, &mut out);
        out
    }
}

fn schema_refs_component_id(val: &Value) -> bool {
    if let Some(r) = val.get("$ref").and_then(Value::as_str)
        && (r.ends_with("#/$defs/ComponentId")
            || r.ends_with("#/$defs/Child")
            || r.ends_with("#/$defs/ChildList"))
    {
        return true;
    }
    if let Some(items) = val.get("items")
        && schema_refs_component_id(items)
    {
        return true;
    }
    for comb in ["oneOf", "anyOf", "allOf"] {
        if let Some(arr) = val.get(comb).and_then(Value::as_array)
            && arr.iter().any(schema_refs_component_id)
        {
            return true;
        }
    }
    false
}

fn collect_child_id_prop_names(schema: &Value, out: &mut BTreeSet<String>) {
    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        for (k, v) in props {
            if k != "id" && k != "component" && schema_refs_component_id(v) {
                out.insert(k.clone());
            }
        }
    }
    for comb in ["allOf", "oneOf", "anyOf"] {
        if let Some(arr) = schema.get(comb).and_then(Value::as_array) {
            for branch in arr {
                collect_child_id_prop_names(branch, out);
            }
        }
    }
}

#[derive(Clone)]
pub struct Catalog {
    pub catalog_id: String,
    pub protocol_version: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub instructions: Option<String>,
    pub metadata: Option<Value>,
    pub components: BTreeMap<String, CatalogComponentSpec>,
    pub functions: BTreeMap<String, CatalogFunctionSpec>,
    pub defs: Map<String, Value>,
    raw_document: Value,
    component_validators: BTreeMap<String, Arc<Validator>>,
    function_args_validators: BTreeMap<String, Arc<Validator>>,
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog")
            .field("catalog_id", &self.catalog_id)
            .field("protocol_version", &self.protocol_version)
            .field("components", &self.components.keys().collect::<Vec<_>>())
            .field("functions", &self.functions.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

static BASIC_V1_CACHE: OnceLock<Catalog> = OnceLock::new();
static REPORT_V1_CACHE: OnceLock<Catalog> = OnceLock::new();

fn load_embedded(
    cache: &OnceLock<Catalog>,
    document: &str,
    label: &str,
) -> Result<Catalog, A2uiError> {
    if let Some(cached) = cache.get() {
        return Ok(cached.clone());
    }
    let val: Value = serde_json::from_str(document).map_err(|e| A2uiError::Catalog {
        code: ErrorCode::CatalogError,
        message: format!("Failed to parse embedded {label} catalog: {e}"),
        surface_id: None,
    })?;
    let parsed = Catalog::from_json(val, None)?;
    Ok(cache.get_or_init(|| parsed).clone())
}

impl Catalog {
    pub fn basic_v1() -> Result<Self, A2uiError> {
        load_embedded(&BASIC_V1_CACHE, BASIC_CATALOG_V1_JSON, "basic")
    }

    pub fn report_v1() -> Result<Self, A2uiError> {
        load_embedded(&REPORT_V1_CACHE, REPORT_CATALOG_V1_JSON, "report")
    }

    #[must_use]
    pub fn stub(catalog_id: impl Into<String>, protocol_version: impl Into<String>) -> Self {
        let cid = catalog_id.into();
        let pv = protocol_version.into();
        let raw_document = json!({
            "catalogId": cid,
            "protocolVersion": pv,
        });
        Self {
            catalog_id: cid,
            protocol_version: pv,
            title: None,
            description: None,
            instructions: None,
            metadata: None,
            components: BTreeMap::new(),
            functions: BTreeMap::new(),
            defs: Map::new(),
            raw_document,
            component_validators: BTreeMap::new(),
            function_args_validators: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        self.raw_document.clone()
    }
}

#[derive(Debug, Clone, Default)]
pub struct CatalogRegistry {
    catalogs: BTreeMap<String, Arc<Catalog>>,
    aliases: BTreeMap<String, String>,
}

impl CatalogRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_defaults() -> Result<Self, A2uiError> {
        let mut reg = Self::new();
        let basic = Catalog::basic_v1()?;
        let report = Catalog::report_v1()?;
        reg.register(basic);
        reg.register(report);
        reg.register_alias(BASIC_CATALOG_ALT_ID, BASIC_CATALOG_ID);
        reg.register_alias("basic", BASIC_CATALOG_ID);
        reg.register_alias("report", REPORT_CATALOG_ID);
        Ok(reg)
    }

    pub fn register(&mut self, catalog: Catalog) {
        self.catalogs
            .insert(catalog.catalog_id.clone(), Arc::new(catalog));
    }

    pub fn register_alias(
        &mut self,
        alias: impl Into<String>,
        target_catalog_id: impl Into<String>,
    ) {
        self.aliases.insert(alias.into(), target_catalog_id.into());
    }

    #[must_use]
    pub fn resolve_id<'a>(&'a self, catalog_id: &'a str) -> Option<&'a str> {
        if self.catalogs.contains_key(catalog_id) {
            return Some(catalog_id);
        }
        let target = self.aliases.get(catalog_id)?;
        if self.catalogs.contains_key(target) {
            Some(target.as_str())
        } else {
            None
        }
    }

    #[must_use]
    pub fn get(&self, catalog_id: &str) -> Option<&Arc<Catalog>> {
        if let Some(cat) = self.catalogs.get(catalog_id) {
            return Some(cat);
        }
        let target = self.aliases.get(catalog_id)?;
        self.catalogs.get(target)
    }

    #[must_use]
    pub fn catalog_ids(&self) -> Vec<String> {
        self.catalogs.keys().cloned().collect()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<Catalog>> {
        self.catalogs.values()
    }
}
