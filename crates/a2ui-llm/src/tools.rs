use a2ui_core::catalog::CatalogRegistry;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub struct ArtifactToolDefinitions;

impl ArtifactToolDefinitions {
    #[must_use]
    pub fn claude_tools(catalogs: &CatalogRegistry) -> Value {
        let catalog_ids = catalogs.catalog_ids();
        let cat_summary = if catalog_ids.is_empty() {
            "none registered".to_string()
        } else {
            catalog_ids.join(", ")
        };
        let comp_count: usize = catalogs.iter().map(|c| c.components.len()).sum();

        json!([
            {
                "name": "create_artifact",
                "description": format!(
                    "Creates a brand-new A2UI v1.0 artifact surface validated against active catalogs ({cat_summary}; {comp_count} components total). The host assigns and injects the canonical artifact_id/surfaceId into every message. Pass an initial createSurface message (plus optional updateComponents / updateDataModel messages) with root id='root'."
                ),
                "strict": false,
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "title": {
                            "type": "string",
                            "description": "Concise human-readable title for the artifact card."
                        },
                        "description": {
                            "type": "string",
                            "description": "Short summary of what this artifact displays or computes."
                        },
                        "catalog_id": {
                            "type": "string",
                            "description": format!("Optional default catalogId when omitted in createSurface (available: {cat_summary}).")
                        },
                        "messages": {
                            "type": "array",
                            "description": "Non-empty array of A2UI v1.0 messages (`version: \"1.0\"` with `createSurface`, `updateComponents`, or `updateDataModel`).",
                            "minItems": 1,
                            "items": { "type": "object" }
                        }
                    },
                    "required": ["title", "messages"]
                }
            },
            {
                "name": "update_artifact",
                "description": format!(
                    "Atomically validates and applies A2UI v1.0 incremental updates (`updateComponents`, `updateDataModel`) or a replacement `createSurface` to an existing artifact against catalogs ({cat_summary}). Requires `base_version` matching the current stored version; returns VERSION_CONFLICT or UNKNOWN_COMPONENT_ID if stale, or {{unchanged: true}} if canonical snapshot hash matches."
                ),
                "strict": false,
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "artifact_id": {
                            "type": "string",
                            "description": "Host-assigned artifact/surface identifier returned by create_artifact."
                        },
                        "base_version": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "Expected current artifact version number for optimistic concurrency control."
                        },
                        "messages": {
                            "type": "array",
                            "description": "Ordered array of A2UI v1.0 messages (`updateComponents`, `updateDataModel`, or replacement `createSurface`).",
                            "minItems": 1,
                            "items": { "type": "object" }
                        }
                    },
                    "required": ["artifact_id", "base_version", "messages"]
                }
            },
            {
                "name": "read_artifact",
                "description": "Reads the current (or specific historical) canonical snapshot, version number, title, and SHA-256 hash of an artifact.",
                "strict": false,
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "artifact_id": {
                            "type": "string",
                            "description": "Host-assigned artifact identifier."
                        },
                        "version": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "Optional specific version number to inspect; defaults to latest."
                        }
                    },
                    "required": ["artifact_id"]
                }
            }
        ])
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateArtifactInput {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub catalog_id: Option<String>,
    pub messages: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateArtifactInput {
    pub artifact_id: String,
    pub base_version: u64,
    pub messages: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadArtifactInput {
    pub artifact_id: String,
    #[serde(default)]
    pub version: Option<u64>,
}
