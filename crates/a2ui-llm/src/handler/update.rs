use std::collections::BTreeSet;

use a2ui_core::error::{ErrorCode, StructuredError};
use a2ui_core::snapshot::{snapshot_canonical_bytes, snapshot_hash};
use serde_json::{Value, json};

use crate::handler::rewrite::{enrich_report_errors, rewrite_messages_surface_id};
use crate::handler::{ToolHandler, ToolOutcome, store_failure};
use crate::store::ArtifactVersion;
use crate::tools::UpdateArtifactInput;

impl ToolHandler {
    #[must_use]
    pub fn update_artifact(&self, input: &UpdateArtifactInput) -> ToolOutcome {
        let latest = match self.store.get_latest(&input.artifact_id) {
            Ok(latest) => latest,
            Err(err) => return store_failure(&err),
        };
        let Some(latest) = latest else {
            return ToolOutcome::failure(vec![
                StructuredError::new(
                    ErrorCode::UnknownComponentId,
                    format!("Unknown artifact_id '{}'", input.artifact_id),
                )
                .with_hint(
                    "Use create_artifact to create a new artifact or read_artifact to verify IDs.",
                ),
            ]);
        };

        if input.base_version != latest.version {
            return ToolOutcome::failure(vec![
                StructuredError::new(
                    ErrorCode::VersionConflict,
                    format!(
                        "Version conflict for '{}': expected latest version {}, got base_version {}",
                        input.artifact_id, latest.version, input.base_version
                    ),
                )
                .with_expectation(latest.version.to_string(), input.base_version.to_string())
                .with_hint("Call read_artifact to inspect the current snapshot and retry with the current version."),
            ]);
        }

        if input.messages.is_empty() {
            return ToolOutcome::failure(vec![
                StructuredError::new(
                    ErrorCode::ValidationFailed,
                    "update_artifact.messages cannot be empty",
                )
                .with_path("/messages"),
            ]);
        }

        let mut candidate = self.new_strict_processor();
        if let Err(errs) = candidate.restore_snapshot(&latest.snapshot) {
            return ToolOutcome::failure(errs);
        }

        let pre_ids: BTreeSet<String> = candidate
            .surfaces()
            .get(&input.artifact_id)
            .map_or_default(|s| s.components().keys().cloned().collect());

        let has_replacement_create = input.messages.iter().any(|m| {
            m.as_object()
                .is_some_and(|o| o.contains_key("createSurface"))
        });

        let rewritten = rewrite_messages_surface_id(
            &input.messages,
            &input.artifact_id,
            latest.snapshot.create_surface.catalog_id.as_deref(),
            false,
        );

        if let Err(errors) = candidate.apply_batch(&rewritten) {
            let enriched = if has_replacement_create {
                errors
            } else {
                remap_orphan_to_unknown_id_if_new(&rewritten, &pre_ids, errors)
            };
            return ToolOutcome::failure(enrich_report_errors(enriched));
        }

        let new_snapshot = match candidate.snapshot(&input.artifact_id) {
            Ok(s) => s,
            Err(e) => return ToolOutcome::failure(vec![e.to_structured()]),
        };

        let bytes = match snapshot_canonical_bytes(&new_snapshot) {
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
                .with_hint("Paginate, aggregate, or split content into multiple artifacts."),
            ]);
        }

        let new_hash = match snapshot_hash(&new_snapshot) {
            Ok(h) => h,
            Err(e) => return ToolOutcome::failure(vec![e.to_structured()]),
        };
        if new_hash == latest.hash {
            return ToolOutcome::Ok(json!({
                "artifact_id": input.artifact_id,
                "version": latest.version,
                "unchanged": true
            }));
        }

        let next_version = latest.version + 1;
        let entry = ArtifactVersion {
            artifact_id: input.artifact_id.clone(),
            title: latest.title,
            description: latest.description,
            version: next_version,
            hash: new_hash.clone(),
            snapshot: new_snapshot,
        };
        if let Err(err) = self.store.put_version(entry) {
            return store_failure(&err);
        }

        ToolOutcome::Ok(json!({
            "artifact_id": input.artifact_id,
            "version": next_version,
            "hash": new_hash
        }))
    }
}

fn remap_orphan_to_unknown_id_if_new(
    messages: &[Value],
    pre_existing_ids: &BTreeSet<String>,
    errors: Vec<StructuredError>,
) -> Vec<StructuredError> {
    let mut updated_ids = BTreeSet::new();
    for msg in messages {
        if let Some(comps) = msg
            .get("updateComponents")
            .and_then(|u| u.get("components"))
            .and_then(Value::as_array)
        {
            for c in comps {
                if let Some(id) = c.get("id").and_then(Value::as_str) {
                    updated_ids.insert(id.to_string());
                }
            }
        }
    }

    errors
        .into_iter()
        .map(|mut err| {
            if err.code == ErrorCode::IntegrityError.as_str()
                && err.message.contains("not reachable from 'root'")
            {
                for id in &updated_ids {
                    if !pre_existing_ids.contains(id)
                        && err.message.contains(&format!("'{id}'"))
                    {
                        err.code = ErrorCode::UnknownComponentId.to_string();
                        err.component_id = Some(id.clone());
                        err.hint = Some(
                            "Diff targets an unknown component id; call read_artifact to inspect valid ids."
                                .to_string(),
                        );
                        break;
                    }
                }
            }
            err
        })
        .collect()
}
