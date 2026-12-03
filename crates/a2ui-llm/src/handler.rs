use std::sync::Arc;

use a2ui_core::catalog::{BASIC_CATALOG_ID, CatalogRegistry};
use a2ui_core::error::{ErrorCode, StructuredError};
use a2ui_core::functions::FunctionRegistry;
use a2ui_core::limits::{Limits, ValidationConfig};
use a2ui_core::processor::MessageProcessor;
use a2ui_core::snapshot::{snapshot_canonical_bytes, snapshot_hash};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::handler::rewrite::{enrich_report_errors, rewrite_messages_surface_id};
use crate::store::{ArtifactStore, ArtifactVersion, StoreError};
use crate::tools::{CreateArtifactInput, ReadArtifactInput, UpdateArtifactInput};

mod rewrite;
mod update;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ToolOutcome {
    Err {
        ok: bool,
        errors: Vec<StructuredError>,
    },
    Ok(Value),
}

impl ToolOutcome {
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| {
            json!({
                "ok": false,
                "errors": [{
                    "code": ErrorCode::ValidationFailed,
                    "message": "Failed to serialize tool outcome"
                }]
            })
        })
    }

    fn failure(errors: Vec<StructuredError>) -> Self {
        Self::Err { ok: false, errors }
    }
}

pub struct ToolHandler {
    catalogs: CatalogRegistry,
    limits: Limits,
    store: Arc<dyn ArtifactStore>,
}

impl ToolHandler {
    #[must_use]
    pub fn new(catalogs: CatalogRegistry, limits: Limits, store: Arc<dyn ArtifactStore>) -> Self {
        Self {
            catalogs,
            limits,
            store,
        }
    }

    #[must_use]
    pub fn store(&self) -> &Arc<dyn ArtifactStore> {
        &self.store
    }

    #[must_use]
    pub fn handle_tool_call(&self, name: &str, input: Value) -> ToolOutcome {
        match name {
            "create_artifact" => match serde_json::from_value::<CreateArtifactInput>(input) {
                Ok(parsed) => self.create_artifact(parsed),
                Err(e) => ToolOutcome::failure(vec![
                    StructuredError::new(ErrorCode::ValidationFailed, e.to_string())
                        .with_hint("Expected {title: string, messages: [...]}"),
                ]),
            },
            "update_artifact" => match serde_json::from_value::<UpdateArtifactInput>(input) {
                Ok(parsed) => self.update_artifact(&parsed),
                Err(e) => ToolOutcome::failure(vec![
                    StructuredError::new(ErrorCode::ValidationFailed, e.to_string()).with_hint(
                        "Expected {artifact_id: string, base_version: integer, messages: [...]}",
                    ),
                ]),
            },
            "read_artifact" => match serde_json::from_value::<ReadArtifactInput>(input) {
                Ok(parsed) => self.read_artifact(&parsed),
                Err(e) => ToolOutcome::failure(vec![
                    StructuredError::new(ErrorCode::ValidationFailed, e.to_string())
                        .with_hint("Expected {artifact_id: string}"),
                ]),
            },
            other => ToolOutcome::failure(vec![StructuredError::new(
                ErrorCode::ValidationFailed,
                format!("Unknown tool '{other}'"),
            )]),
        }
    }

    #[must_use]
    pub fn create_artifact(&self, input: CreateArtifactInput) -> ToolOutcome {
        if input.messages.is_empty() {
            return ToolOutcome::failure(vec![
                StructuredError::new(
                    ErrorCode::ValidationFailed,
                    "create_artifact.messages cannot be empty",
                )
                .with_path("/messages")
                .with_hint("Include at least one createSurface message with a root component."),
            ]);
        }

        let artifact_id = match self.store.next_artifact_id() {
            Ok(id) => id,
            Err(err) => return store_failure(&err),
        };
        let default_catalog = input.catalog_id.as_deref().unwrap_or(BASIC_CATALOG_ID);

        let rewritten =
            rewrite_messages_surface_id(&input.messages, &artifact_id, Some(default_catalog), true);

        let mut proc = self.new_strict_processor();
        if let Err(errors) = proc.apply_batch(&rewritten) {
            return ToolOutcome::failure(enrich_report_errors(errors));
        }

        let snapshot = match proc.snapshot(&artifact_id) {
            Ok(s) => s,
            Err(e) => return ToolOutcome::failure(vec![e.to_structured()]),
        };

        let bytes = match snapshot_canonical_bytes(&snapshot) {
            Ok(b) => b,
            Err(e) => return ToolOutcome::failure(vec![e.to_structured()]),
        };
        if bytes.len() > self.limits.max_snapshot_bytes {
            return ToolOutcome::failure(vec![
                StructuredError::new(
                    ErrorCode::LimitExceeded,
                    format!(
                        "Artifact snapshot size {} bytes exceeds limit {} bytes",
                        bytes.len(),
                        self.limits.max_snapshot_bytes
                    ),
                )
                .with_hint("Reduce inline data size, paginate table rows, or split into smaller artifacts."),
            ]);
        }

        let hash = match snapshot_hash(&snapshot) {
            Ok(h) => h,
            Err(e) => return ToolOutcome::failure(vec![e.to_structured()]),
        };
        let entry = ArtifactVersion {
            artifact_id: artifact_id.clone(),
            title: input.title,
            description: input.description,
            version: 1,
            hash: hash.clone(),
            snapshot,
        };
        if let Err(err) = self.store.put_version(entry) {
            return store_failure(&err);
        }

        ToolOutcome::Ok(json!({
            "artifact_id": artifact_id,
            "version": 1,
            "hash": hash
        }))
    }

    #[must_use]
    pub fn read_artifact(&self, input: &ReadArtifactInput) -> ToolOutcome {
        let found = match input.version {
            Some(v) => self.store.get_version(&input.artifact_id, v),
            None => self.store.get_latest(&input.artifact_id),
        };
        let found = match found {
            Ok(found) => found,
            Err(err) => return store_failure(&err),
        };
        let Some(entry) = found else {
            return ToolOutcome::failure(vec![
                StructuredError::new(
                    ErrorCode::UnknownComponentId,
                    format!(
                        "Artifact '{}' (version {:?}) not found",
                        input.artifact_id, input.version
                    ),
                )
                .with_hint("Verify artifact_id returned by create_artifact."),
            ]);
        };

        ToolOutcome::Ok(json!({
            "artifact_id": entry.artifact_id,
            "version": entry.version,
            "title": entry.title,
            "description": entry.description,
            "hash": entry.hash,
            "snapshot": entry.snapshot
        }))
    }

    fn new_strict_processor(&self) -> MessageProcessor {
        MessageProcessor::new(
            self.catalogs.clone(),
            FunctionRegistry::with_defaults(),
            self.limits.clone(),
            ValidationConfig::default(),
        )
    }
}

fn store_failure(err: &StoreError) -> ToolOutcome {
    let structured = match err {
        StoreError::VersionConflict { latest, .. } => StructuredError::new(
            ErrorCode::VersionConflict,
            err.to_string(),
        )
        .with_expectation(latest.to_string(), "an older version")
        .with_hint(
            "Another update landed first. Call read_artifact and retry with the current version.",
        ),
        StoreError::Unavailable(_) => {
            StructuredError::new(ErrorCode::StoreUnavailable, err.to_string())
        }
    };
    ToolOutcome::failure(vec![structured])
}
