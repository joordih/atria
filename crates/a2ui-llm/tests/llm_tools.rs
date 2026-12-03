use std::sync::Arc;

use a2ui_core::catalog::{BASIC_CATALOG_ID, Catalog, CatalogRegistry, REPORT_CATALOG_ID};
use a2ui_core::error::ErrorCode;
use a2ui_core::limits::Limits;
use a2ui_llm::{
    ArtifactStore, ArtifactToolDefinitions, CatalogPromptGenerator, CreateArtifactInput,
    InMemoryArtifactStore, LlmAttemptDriver, ReadArtifactInput, ToolHandler, ToolOutcome,
    UpdateArtifactInput, ValidationRetryRunner,
};
use serde_json::{Value, json};

fn make_handler() -> (ToolHandler, Arc<InMemoryArtifactStore>) {
    let store = Arc::new(InMemoryArtifactStore::new());
    let catalogs =
        CatalogRegistry::with_defaults().unwrap_or_else(|e| panic!("default catalogs: {e}"));
    let handler = ToolHandler::new(
        catalogs,
        Limits::default(),
        Arc::clone(&store) as Arc<dyn ArtifactStore>,
    );
    (handler, store)
}

#[test]
fn prompt_and_claude_tools_stay_in_single_source_sync() {
    let mut reg = CatalogRegistry::with_defaults().expect("defaults");
    let custom = Catalog::from_json(
        json!({
            "catalogId": "https://example.com/custom/v1",
            "protocolVersion": "1.0",
            "instructions": "Use CustomWidget carefully.",
            "components": {
                "CustomWidget": {
                    "type": "object",
                    "description": "Custom badge element.",
                    "properties": {
                        "component": { "const": "CustomWidget" },
                        "label": { "type": "string" }
                    },
                    "required": ["component", "label"]
                }
            }
        }),
        None,
    )
    .expect("custom catalog");
    reg.register(custom);

    let prompt = CatalogPromptGenerator::build_system_prompt(
        &reg,
        &[
            BASIC_CATALOG_ID,
            REPORT_CATALOG_ID,
            "https://example.com/custom/v1",
        ],
    );
    assert!(prompt.contains("Chart"));
    assert!(prompt.contains("CodeBlock"));
    assert!(prompt.contains("CustomWidget"));
    assert!(prompt.contains("Use CustomWidget carefully."));
    assert!(prompt.contains("multiple overlapping series") && prompt.contains("area"));

    let tools = ArtifactToolDefinitions::claude_tools(&reg);
    let arr = tools.as_array().expect("tools array");
    assert_eq!(arr.len(), 3);
    for t in arr {
        assert_eq!(t.get("strict"), Some(&Value::Bool(false)));
    }
    let create_desc = arr[0]["description"].as_str().expect("desc");
    assert!(create_desc.contains("https://example.com/custom/v1"));
    assert!(create_desc.contains(REPORT_CATALOG_ID));
}

#[test]
fn create_read_update_version_conflict_atomic_rollback_and_unchanged_noop() {
    let (handler, store) = make_handler();

    let create_out = handler.create_artifact(CreateArtifactInput {
        title: "Q1 Sales".to_string(),
        description: Some("Quarterly revenue breakdown".to_string()),
        catalog_id: Some(BASIC_CATALOG_ID.to_string()),
        messages: vec![json!({
            "version": "1.0",
            "createSurface": {
                "surfaceId": "victim_surface",
                "catalogId": BASIC_CATALOG_ID,
                "components": [
                    { "id": "root", "component": "Column", "children": ["headline"] },
                    { "id": "headline", "component": "Text", "text": { "@path": "/title" } }
                ],
                "dataModel": { "title": "Q1 Revenue" }
            }
        })],
    });
    let ToolOutcome::Ok(create_val) = create_out else {
        panic!("expected Ok, got {create_out:?}");
    };
    let art_id = create_val["artifact_id"]
        .as_str()
        .expect("artifact_id")
        .to_string();
    assert_ne!(art_id, "victim_surface");
    assert_eq!(create_val["version"], 1);

    let read_out = handler.read_artifact(&ReadArtifactInput {
        artifact_id: art_id.clone(),
        version: None,
    });
    let ToolOutcome::Ok(read_val) = read_out else {
        panic!("read failed: {read_out:?}");
    };
    assert_eq!(read_val["snapshot"]["createSurface"]["surfaceId"], art_id);
    assert_eq!(read_val["version"], 1);

    let conflict = handler.update_artifact(&UpdateArtifactInput {
        artifact_id: art_id.clone(),
        base_version: 99,
        messages: vec![json!({
            "version": "1.0",
            "updateDataModel": { "surfaceId": art_id, "path": "/title", "value": "Changed" }
        })],
    });
    let ToolOutcome::Err { ok, errors } = conflict else {
        panic!("expected version conflict");
    };
    assert!(!ok);
    assert_eq!(errors[0].code, ErrorCode::VersionConflict.as_str());

    let unknown_id = handler.update_artifact(&UpdateArtifactInput {
        artifact_id: art_id.clone(),
        base_version: 1,
        messages: vec![json!({
            "version": "1.0",
            "updateComponents": {
                "surfaceId": art_id,
                "components": [
                    { "id": "missing_panel", "component": "Text", "text": "Oops" }
                ]
            }
        })],
    });
    let ToolOutcome::Err {
        errors: uk_errs, ..
    } = unknown_id
    else {
        panic!("expected UNKNOWN_COMPONENT_ID");
    };
    assert_eq!(uk_errs[0].code, ErrorCode::UnknownComponentId.as_str());

    let bad_batch = handler.update_artifact(&UpdateArtifactInput {
        artifact_id: art_id.clone(),
        base_version: 1,
        messages: vec![
            json!({
                "version": "1.0",
                "updateDataModel": { "surfaceId": art_id, "path": "/title", "value": "SHOULD ROLL BACK" }
            }),
            json!({
                "version": "1.0",
                "updateComponents": {
                    "surfaceId": art_id,
                    "components": [
                        { "id": "headline", "component": "Text", "text": "Broken", "bogusProp": 123 }
                    ]
                }
            }),
        ],
    });
    assert!(!bad_batch.is_ok());
    let still_v1 = store
        .get_latest(&art_id)
        .expect("store readable")
        .expect("still v1");
    assert_eq!(still_v1.version, 1);
    assert_eq!(
        still_v1
            .snapshot
            .create_surface
            .data_model
            .as_ref()
            .and_then(|d| d.get("title")),
        Some(&Value::String("Q1 Revenue".to_string()))
    );

    let noop = handler.update_artifact(&UpdateArtifactInput {
        artifact_id: art_id.clone(),
        base_version: 1,
        messages: vec![json!({
            "version": "1.0",
            "updateDataModel": { "surfaceId": art_id, "path": "/title", "value": "Q1 Revenue" }
        })],
    });
    let ToolOutcome::Ok(noop_val) = noop else {
        panic!("expected ok noop");
    };
    assert_eq!(noop_val["version"], 1);
    assert_eq!(noop_val["unchanged"], true);

    let updated = handler.update_artifact(&UpdateArtifactInput {
        artifact_id: art_id.clone(),
        base_version: 1,
        messages: vec![json!({
            "version": "1.0",
            "updateDataModel": { "surfaceId": art_id, "path": "/title", "value": "Q1 Final" }
        })],
    });
    let ToolOutcome::Ok(up_val) = updated else {
        panic!("expected v2 ok");
    };
    assert_eq!(up_val["version"], 2);
}

struct MultiSeriesFixDriver;

impl LlmAttemptDriver for MultiSeriesFixDriver {
    fn next_tool_call(
        &mut self,
        attempt: usize,
        last_error: Option<&Value>,
    ) -> Result<(String, Value), String> {
        let kind = if attempt == 0 {
            "bar"
        } else {
            let err_str = last_error.map_or_else(String::new, Value::to_string);
            assert!(err_str.contains(ErrorCode::UnsupportedInV1.as_str()));
            assert!(err_str.contains("multiserie no soportado en v1"));
            "area"
        };
        Ok((
            "create_artifact".to_string(),
            json!({
                "title": "Revenue vs Costs",
                "catalog_id": REPORT_CATALOG_ID,
                "messages": [{
                    "version": "1.0",
                    "createSurface": {
                        "surfaceId": "ignored",
                        "catalogId": REPORT_CATALOG_ID,
                        "components": [
                            {
                                "id": "root",
                                "component": "Chart",
                                "kind": kind,
                                "series": [
                                    { "name": "Revenue", "data": [{"x": "Jan", "y": 100}, {"x": "Feb", "y": 120}] },
                                    { "name": "Costs", "data": [{"x": "Jan", "y": 60}, {"x": "Feb", "y": 70}] }
                                ]
                            }
                        ]
                    }
                }]
            }),
        ))
    }
}

#[test]
fn retry_runner_converges_from_unsupported_bar_multiseries_to_area() {
    let (handler, _) = make_handler();
    let runner = ValidationRetryRunner::new(3);
    let mut driver = MultiSeriesFixDriver;
    let res = runner.run(&handler, &mut driver).expect("runner finishes");
    assert_eq!(res.attempts, 2);
    assert!(res.outcome.is_ok());
}

struct AlwaysInvalidDriver;

impl LlmAttemptDriver for AlwaysInvalidDriver {
    fn next_tool_call(
        &mut self,
        _attempt: usize,
        _last_error: Option<&Value>,
    ) -> Result<(String, Value), String> {
        Ok((
            "create_artifact".to_string(),
            json!({ "title": "Broken", "catalog_id": REPORT_CATALOG_ID, "messages": [] }),
        ))
    }
}

#[test]
fn retry_runner_reports_failure_when_every_attempt_is_invalid() {
    let (handler, _) = make_handler();
    let res = ValidationRetryRunner::new(1)
        .run(&handler, &mut AlwaysInvalidDriver)
        .expect("runner finishes");
    assert_eq!(res.attempts, 2);
    assert!(
        !res.outcome.is_ok(),
        "a failed run must not report success: {:?}",
        res.outcome
    );
}

#[test]
fn failure_envelope_deserializes_as_failure() {
    let envelope = json!({ "ok": false, "errors": [] });
    let outcome: ToolOutcome = serde_json::from_value(envelope).expect("envelope parses");
    assert!(!outcome.is_ok());
}
