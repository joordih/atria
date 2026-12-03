use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::catalog::CatalogRegistry;
use crate::data_model::DataModel;
use crate::functions::FunctionRegistry;
use crate::limits::Limits;
use crate::node_resolver::{NodeResolver, ResolutionDiff, ResolvedNode};
use crate::protocol::ComponentData;

#[derive(Debug)]
pub struct SurfaceModel {
    surface_id: String,
    catalog_id: Option<String>,
    protocol_version: String,
    send_data_model: bool,
    components: BTreeMap<String, ComponentData>,
    data_model: DataModel,
    metadata: Option<Value>,
    available_catalogs: Option<BTreeSet<String>>,
    resolver: NodeResolver,
}

impl Clone for SurfaceModel {
    fn clone(&self) -> Self {
        Self {
            surface_id: self.surface_id.clone(),
            catalog_id: self.catalog_id.clone(),
            protocol_version: self.protocol_version.clone(),
            send_data_model: self.send_data_model,
            components: self.components.clone(),
            data_model: self.data_model.clone(),
            metadata: self.metadata.clone(),
            available_catalogs: self.available_catalogs.clone(),
            resolver: NodeResolver::new(),
        }
    }
}

impl SurfaceModel {
    #[must_use]
    pub fn new(
        surface_id: impl Into<String>,
        catalog_id: Option<String>,
        send_data_model: bool,
        metadata: Option<Value>,
    ) -> Self {
        Self {
            surface_id: surface_id.into(),
            catalog_id,
            protocol_version: crate::protocol::PROTOCOL_VERSION.to_string(),
            send_data_model,
            components: BTreeMap::new(),
            data_model: DataModel::new(),
            metadata,
            available_catalogs: None,
            resolver: NodeResolver::new(),
        }
    }

    pub fn set_protocol_version(&mut self, version: impl Into<String>) {
        self.protocol_version = version.into();
    }

    #[must_use]
    pub fn protocol_version(&self) -> &str {
        &self.protocol_version
    }

    pub fn set_available_catalogs(&mut self, ids: BTreeSet<String>) {
        self.available_catalogs = Some(ids);
    }

    #[must_use]
    pub fn allows_catalog(&self, canonical_catalog_id: &str) -> bool {
        match &self.available_catalogs {
            None => true,
            Some(set) => set.contains(canonical_catalog_id),
        }
    }

    #[must_use]
    pub fn surface_id(&self) -> &str {
        &self.surface_id
    }

    #[must_use]
    pub fn catalog_id(&self) -> Option<&str> {
        self.catalog_id.as_deref()
    }

    #[must_use]
    pub const fn send_data_model(&self) -> bool {
        self.send_data_model
    }

    #[must_use]
    pub const fn metadata(&self) -> Option<&Value> {
        self.metadata.as_ref()
    }

    #[must_use]
    pub const fn components(&self) -> &BTreeMap<String, ComponentData> {
        &self.components
    }

    pub fn components_mut(&mut self) -> &mut BTreeMap<String, ComponentData> {
        &mut self.components
    }

    #[must_use]
    pub const fn data_model(&self) -> &DataModel {
        &self.data_model
    }

    pub fn data_model_mut(&mut self) -> &mut DataModel {
        &mut self.data_model
    }

    pub fn resolve(
        &mut self,
        catalogs: &CatalogRegistry,
        functions: &FunctionRegistry,
        limits: &Limits,
    ) -> (Option<ResolvedNode>, ResolutionDiff) {
        self.resolver.resolve(
            &self.components,
            self.catalog_id.as_deref(),
            &self.data_model,
            catalogs,
            functions,
            limits,
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct SurfaceRegistry {
    surfaces: BTreeMap<String, SurfaceModel>,
}

impl SurfaceRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn get(&self, surface_id: &str) -> Option<&SurfaceModel> {
        self.surfaces.get(surface_id)
    }

    pub fn get_mut(&mut self, surface_id: &str) -> Option<&mut SurfaceModel> {
        self.surfaces.get_mut(surface_id)
    }

    #[must_use]
    pub fn contains(&self, surface_id: &str) -> bool {
        self.surfaces.contains_key(surface_id)
    }

    pub fn insert(&mut self, surface: SurfaceModel) {
        self.surfaces
            .insert(surface.surface_id().to_string(), surface);
    }

    pub fn remove(&mut self, surface_id: &str) -> Option<SurfaceModel> {
        self.surfaces.remove(surface_id)
    }

    #[must_use]
    pub const fn surfaces(&self) -> &BTreeMap<String, SurfaceModel> {
        &self.surfaces
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.surfaces.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.surfaces.is_empty()
    }
}
