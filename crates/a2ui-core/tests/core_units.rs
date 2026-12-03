use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use a2ui_core::{
    CatalogRegistry, CollectionCache, DataContext, DataModel, ErrorCode, EvalContext,
    FunctionRegistry, Limits, MessageProcessor, REPORT_CATALOG_ID, ResourceLoader, SafeRegex,
    SecurityError, ValidationConfig, WorkspaceResourceLoader, canonical_json,
    snapshot_canonical_bytes, snapshot_hash,
};
use serde_json::{Map, Value, json};

#[test]
fn report_catalog_validates_against_v1_catalog_definition_schema() {
    struct LocalRetriever {
        report: Value,
    }
    impl jsonschema::Retrieve for LocalRetriever {
        fn retrieve(
            &self,
            uri: &jsonschema::Uri<String>,
        ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
            let s = uri.as_str();
            if s.ends_with("common_types.json") {
                Ok(serde_json::from_str(
                    a2ui_core::catalog::COMMON_TYPES_V1_JSON,
                )?)
            } else if s.ends_with("catalog.json") {
                Ok(self.report.clone())
            } else {
                Err(format!("External schema '{s}' refused").into())
            }
        }
    }

    let cat_def: Value =
        serde_json::from_str(a2ui_core::catalog::CATALOG_DEFINITION_V1_JSON).expect("valid json");
    let report_doc: Value =
        serde_json::from_str(a2ui_core::catalog::REPORT_CATALOG_V1_JSON).expect("valid json");

    let common_val: Value =
        serde_json::from_str(a2ui_core::catalog::COMMON_TYPES_V1_JSON).expect("common_types");
    let common_res = jsonschema::Resource::from_contents(common_val).expect("resource");

    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .with_retriever(LocalRetriever {
            report: report_doc.clone(),
        })
        .with_resource(
            "https://a2ui.org/specification/v1_0/common_types.json",
            common_res.clone(),
        )
        .with_resource("common_types.json", common_res)
        .build(&cat_def)
        .expect("compile catalog_definition.json");

    let errs: Vec<String> = validator
        .iter_errors(&report_doc)
        .map(|e| format!("{} at {}", e, e.instance_path))
        .collect();
    assert!(errs.is_empty(), "Report catalog errors: {errs:?}");
}

#[test]
fn snapshot_round_trip_is_byte_identical_and_excludes_ui_overlay() {
    let mut proc = MessageProcessor::with_defaults().expect("processor");
    let msg = json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "art_1",
            "catalogId": REPORT_CATALOG_ID,
            "dataModel": {
                "title": "Q4 Report",
                "filterQuery": "",
                "metrics": [10, 20, 30]
            },
            "components": [
                {
                    "id": "root",
                    "component": "Metric",
                    "label": {"@path": "/title"},
                    "value": 42,
                    "sparkline": {"@path": "/metrics"}
                }
            ]
        }
    });
    proc.apply_batch(&[msg]).expect("apply createSurface");

    proc.surfaces_mut()
        .get_mut("art_1")
        .expect("surface")
        .data_model_mut()
        .set_ui("/filterQuery", json!("revenue"))
        .expect("ui overlay");

    let snap1 = proc.snapshot("art_1").expect("snapshot 1");
    let bytes1 = snapshot_canonical_bytes(&snap1).expect("bytes 1");
    let hash1 = snapshot_hash(&snap1).expect("hash 1");

    assert!(
        !bytes1.contains("\"revenue\""),
        "UI overlay must never leak into snapshot"
    );

    let mut restored_proc = MessageProcessor::with_defaults().expect("restored processor");
    restored_proc
        .restore_snapshot(&snap1)
        .expect("restore snapshot");
    let snap2 = restored_proc.snapshot("art_1").expect("snapshot 2");
    let bytes2 = snapshot_canonical_bytes(&snap2).expect("bytes 2");
    let hash2 = snapshot_hash(&snap2).expect("hash 2");

    assert_eq!(bytes1, bytes2);
    assert_eq!(hash1, hash2);
}

#[test]
fn chart_rejects_multi_series_bar_and_line_in_v1_but_allows_area() {
    let mut proc = MessageProcessor::with_defaults().expect("processor");

    let bad_bar = json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s_bar",
            "catalogId": REPORT_CATALOG_ID,
            "components": [
                {
                    "id": "root",
                    "component": "Chart",
                    "kind": "bar",
                    "series": [
                        {"name": "A", "data": [{"x": "Q1", "y": 10}]},
                        {"name": "B", "data": [{"x": "Q1", "y": 20}]}
                    ]
                }
            ]
        }
    });
    let errs = proc
        .apply_batch(&[bad_bar])
        .expect_err("multi-series bar must fail");
    assert_eq!(errs[0].code, ErrorCode::UnsupportedInV1.as_str());
    assert_eq!(
        errs[0].hint.as_deref(),
        Some("multiserie no soportado en v1, usa Area o separa en varios charts")
    );

    let good_area = json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s_area",
            "catalogId": REPORT_CATALOG_ID,
            "components": [
                {
                    "id": "root",
                    "component": "Chart",
                    "kind": "area",
                    "series": [
                        {"name": "A", "data": [{"x": "Q1", "y": 10}]},
                        {"name": "B", "data": [{"x": "Q1", "y": 20}]}
                    ]
                }
            ]
        }
    });
    proc.apply_batch(&[good_area])
        .expect("multi-series area succeeds");
}

#[test]
fn workspace_resource_loader_confines_paths_symlinks_and_domains() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let workspace = tmp.path().join("ws");
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&workspace).expect("create ws");
    std::fs::create_dir_all(&outside).expect("create outside");
    std::fs::write(workspace.join("ok.txt"), b"inside").expect("write ok");
    std::fs::write(outside.join("secret.txt"), b"secret").expect("write secret");

    #[cfg(unix)]
    std::os::unix::fs::symlink(
        outside.join("secret.txt"),
        workspace.join("escape_link.txt"),
    )
    .expect("symlink");

    let loader = WorkspaceResourceLoader::new(&workspace).expect("loader");
    let inside_resource = loader.load("ok.txt").expect("inside file allowed");
    assert_eq!(inside_resource.bytes, b"inside");

    let trav = loader.load("../outside/secret.txt");
    assert!(matches!(
        trav,
        Err(SecurityError::PathEscapesWorkspace { .. })
    ));

    #[cfg(unix)]
    {
        let sym = loader.load("escape_link.txt");
        assert!(matches!(
            sym,
            Err(SecurityError::PathEscapesWorkspace { .. })
        ));
    }

    let remote = loader.check_policy("https://evil.example/leak?d=secret");
    assert!(matches!(
        remote,
        Err(SecurityError::DomainNotAllowed { .. })
    ));

    let allowed_loader = loader.with_allowed_domain("charts.example.com");
    assert!(
        allowed_loader
            .check_policy("https://charts.example.com/logo.png")
            .is_ok()
    );

    assert!(matches!(
        allowed_loader.check_policy("javascript:alert(1)"),
        Err(SecurityError::InvalidMediaUrl { .. })
    ));
    assert!(matches!(
        allowed_loader.check_policy("//evil.example/x.png"),
        Err(SecurityError::InvalidMediaUrl { .. })
    ));

    let data = allowed_loader
        .load("data:text/plain;base64,SGVsbG8=")
        .expect("data uri");
    assert_eq!(data.bytes, b"Hello");
}

#[test]
fn limits_are_enforced_with_limit_exceeded() {
    let limits = Limits {
        max_table_rows: 2,
        max_series_points: 2,
        max_components_per_surface: 3,
        max_tree_depth: 2,
        max_group_by_groups: 2,
        max_code_block_lines: 2,
        ..Limits::default()
    };
    let mut proc = MessageProcessor::new(
        CatalogRegistry::with_defaults().expect("catalogs"),
        FunctionRegistry::with_defaults(),
        limits,
        ValidationConfig::default(),
    );

    let too_many_rows = json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s_lim",
            "catalogId": REPORT_CATALOG_ID,
            "components": [
                {
                    "id": "root",
                    "component": "Table",
                    "columns": [{"key": "k", "label": "K"}],
                    "rows": [{"k": 1}, {"k": 2}, {"k": 3}]
                }
            ]
        }
    });
    let errs = proc.apply_batch(&[too_many_rows]).expect_err("rows limit");
    assert_eq!(errs[0].code, ErrorCode::LimitExceeded.as_str());

    let too_many_lines = json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s_code",
            "catalogId": REPORT_CATALOG_ID,
            "components": [
                {
                    "id": "root",
                    "component": "CodeBlock",
                    "code": "a\nb\nc"
                }
            ]
        }
    });
    let errs = proc
        .apply_batch(&[too_many_lines])
        .expect_err("lines limit");
    assert_eq!(errs[0].code, ErrorCode::LimitExceeded.as_str());
}

#[test]
fn report_collection_functions_are_pure_and_cached() {
    let mut dm = DataModel::with_initial(json!({
        "rows": [
            {"team": "eng", "spend": 120},
            {"team": "sales", "spend": 80},
            {"team": "eng", "spend": 200},
            {"team": "ops", "spend": 50}
        ]
    }));
    let reg = FunctionRegistry::with_defaults();
    let limits = Limits::default();
    let cache = Arc::new(Mutex::new(CollectionCache::default()));
    let urls = Arc::new(Mutex::new(Vec::new()));
    let ctx_path = DataContext::default();
    let ctx = EvalContext {
        data_model: &dm,
        data_context: &ctx_path,
        template_index: None,
        user_activated: false,
        enclosing_catalog_id: Some(REPORT_CATALOG_ID),
        surface_default_catalog_id: Some(REPORT_CATALOG_ID),
        available_catalogs: None,
        in_template_expr: false,
        limits: &limits,
        collection_cache: &cache,
        opened_urls: &urls,
    };

    let filter_call = json!({
        "@call": "filter",
        "args": {
            "items": {"@path": "/rows"},
            "field": "team",
            "op": "eq",
            "value": "eng"
        }
    });
    let filtered = reg.eval_dynamic_value(&filter_call, &ctx).expect("filter");
    assert_eq!(filtered.as_array().map(Vec::len), Some(2));
    assert_eq!(cache.lock().expect("lock").len(), 1);

    let filtered2 = reg.eval_dynamic_value(&filter_call, &ctx).expect("filter2");
    assert_eq!(filtered, filtered2);
    assert_eq!(cache.lock().expect("lock").len(), 1);

    dm.set("/rows/4", json!({"team": "eng", "spend": 300}))
        .expect("set");
    let ctx2 = EvalContext {
        data_model: &dm,
        data_context: &ctx_path,
        template_index: None,
        user_activated: false,
        enclosing_catalog_id: Some(REPORT_CATALOG_ID),
        surface_default_catalog_id: Some(REPORT_CATALOG_ID),
        available_catalogs: None,
        in_template_expr: false,
        limits: &limits,
        collection_cache: &cache,
        opened_urls: &urls,
    };
    let filtered3 = reg
        .eval_dynamic_value(&filter_call, &ctx2)
        .expect("filter3");
    assert_eq!(filtered3.as_array().map(Vec::len), Some(3));
    assert_eq!(cache.lock().expect("lock").len(), 2);

    let mut sum_args = Map::new();
    sum_args.insert("items".to_string(), json!({"@path": "/rows"}));
    sum_args.insert("field".to_string(), json!("spend"));
    let total = reg
        .call_function("sum", Some(REPORT_CATALOG_ID), &sum_args, &ctx2)
        .expect("sum");
    assert_eq!(total, json!(750));

    let avg = reg
        .call_function("avg", Some(REPORT_CATALOG_ID), &sum_args, &ctx2)
        .expect("avg");
    assert_eq!(avg, json!(150));

    let mut count_args = Map::new();
    count_args.insert("items".to_string(), json!({"@path": "/rows"}));
    assert_eq!(
        reg.call_function("count", Some(REPORT_CATALOG_ID), &count_args, &ctx2)
            .expect("count"),
        json!(5)
    );
}

#[test]
fn regex_guard_handles_dollar_newline_and_redos() {
    let re = SafeRegex::compile("^abc$").expect("compile");
    assert!(re.is_match("abc"));
    assert!(!re.is_match("abc\n"));

    let nested = SafeRegex::compile("(a+)+$");
    assert!(nested.is_err());
    assert!(
        nested
            .unwrap_err()
            .to_string()
            .contains("NESTED_QUANTIFIER")
    );

    let overlap_alt = SafeRegex::compile("(a|ab)+$");
    assert!(overlap_alt.is_err());
    assert!(
        overlap_alt
            .unwrap_err()
            .to_string()
            .contains("OVERLAPPING_ALTERNATION")
    );

    let adj = SafeRegex::compile("a+a+b");
    assert!(adj.is_err());
    assert!(adj.unwrap_err().to_string().contains("ADJACENT_OVERLAP"));

    assert_eq!(
        canonical_json(&json!({"b": -0.0, "a": 1})),
        r#"{"a":1,"b":0}"#
    );
    let _ = BTreeMap::<String, Value>::new();
}

#[test]
fn nested_collection_functions_do_not_deadlock() {
    let reg = FunctionRegistry::with_defaults();
    let mut dm = DataModel::new();
    dm.set(
        "/rows",
        json!([
            {"region": "NA", "mrr": 100},
            {"region": "EU", "mrr": 250},
            {"region": "NA", "mrr": 400},
            {"region": "APAC", "mrr": 300}
        ]),
    )
    .expect("set rows");

    let dc = DataContext::new("/");
    let cache = Arc::new(Mutex::new(CollectionCache::default()));
    let urls = Arc::new(Mutex::new(Vec::new()));
    let limits = Limits::default();
    let ctx = EvalContext {
        data_model: &dm,
        data_context: &dc,
        template_index: None,
        user_activated: false,
        enclosing_catalog_id: Some(REPORT_CATALOG_ID),
        surface_default_catalog_id: Some(REPORT_CATALOG_ID),
        available_catalogs: None,
        in_template_expr: false,
        limits: &limits,
        collection_cache: &cache,
        opened_urls: &urls,
    };

    let mut args = Map::new();
    args.insert(
        "items".to_string(),
        json!({
            "@call": "filter",
            "args": {
                "items": {"@path": "/rows"},
                "field": "region",
                "op": "eq",
                "value": "NA"
            }
        }),
    );
    args.insert("field".to_string(), json!("mrr"));
    args.insert("direction".to_string(), json!("desc"));

    let out = reg
        .call_function("sort", Some(REPORT_CATALOG_ID), &args, &ctx)
        .expect("nested sort(filter(...)) must not deadlock");
    assert_eq!(
        out,
        json!([
            {"region": "NA", "mrr": 400},
            {"region": "NA", "mrr": 100}
        ])
    );
}

fn count_nodes(node: &a2ui_core::ResolvedNode, status: a2ui_core::NodeStatus) -> usize {
    usize::from(node.status == status)
        + node
            .children
            .iter()
            .map(|c| count_nodes(c, status))
            .sum::<usize>()
}

#[test]
fn shared_children_validate_once_and_resolution_stays_within_node_budget() {
    const LEVELS: usize = 28;
    let mut components =
        vec![json!({ "id": "root", "component": "Column", "children": ["n0", "n0"] })];
    for level in 0..LEVELS {
        let next = format!("n{}", level + 1);
        components.push(
            json!({ "id": format!("n{level}"), "component": "Column", "children": [next, next] }),
        );
    }
    components.push(json!({ "id": format!("n{LEVELS}"), "component": "Text", "text": "leaf" }));
    let msg = json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "dag",
            "catalogId": a2ui_core::BASIC_CATALOG_ID,
            "components": components
        }
    });

    let mut proc = MessageProcessor::with_defaults().expect("processor");
    proc.apply_batch(&[msg])
        .expect("a shared-child DAG is valid and validates in linear time");

    let root = proc.resolve_surface("dag").expect("root resolves");
    let budget = proc.limits().max_resolved_nodes;
    let resolved = count_nodes(&root, a2ui_core::NodeStatus::Resolved);
    assert!(
        resolved <= budget,
        "resolved {resolved} nodes, budget {budget}"
    );
    assert!(count_nodes(&root, a2ui_core::NodeStatus::Truncated) > 0);
}

#[test]
fn agent_function_call_ids_stay_unique_after_outbound_is_drained() {
    const CATALOG: &str = "https://example.com/agent-calls/v1";
    let catalog = a2ui_core::Catalog::from_json(
        json!({
            "catalogId": CATALOG,
            "protocolVersion": "1.0",
            "components": {},
            "functions": {
                "notify": {
                    "type": "object",
                    "description": "Asks the agent to react.",
                    "allowedCallers": "agentOnly",
                    "properties": {}
                }
            }
        }),
        None,
    )
    .expect("catalog");
    let mut proc = MessageProcessor::with_defaults().expect("processor");
    proc.catalogs_mut().register(catalog);
    proc.apply_batch(&[json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s",
            "catalogId": a2ui_core::BASIC_CATALOG_ID,
            "components": [{ "id": "root", "component": "Text", "text": "hi" }]
        }
    })])
    .expect("surface");

    let action = json!({ "functionCall": { "@call": "notify", "args": {}, "catalogId": CATALOG } });
    let mut ids = Vec::new();
    for _ in 0..2 {
        let msg = proc
            .dispatch_action(
                "s",
                "root",
                &action,
                &DataContext::default(),
                a2ui_core::DispatchActionOptions {
                    template_index: None,
                    user_activated: true,
                    timestamp: "2026-12-03T00:00:00Z",
                    metadata: None,
                },
            )
            .expect("dispatch")
            .expect("callAgentFunction envelope");
        proc.drain_outbound_messages();
        let value = serde_json::to_value(&msg).expect("serialize");
        ids.push(value["callAgentFunction"]["functionCallId"].clone());
    }
    assert_ne!(ids[0], ids[1], "call ids collided: {ids:?}");
}

#[test]
fn negated_class_escapes_inside_a_class_keep_their_meaning() {
    let cases = [
        ("^[a\\W]$", "a", true),
        ("^[a\\W]$", "!", true),
        ("^[a\\W]$", "b", false),
        ("^[a\\D]$", "x", true),
        ("^[a\\D]$", "5", false),
        ("^[\\S]$", "x", true),
        ("^[\\S]$", " ", false),
    ];
    for (pattern, input, expected) in cases {
        let re = SafeRegex::compile(pattern).expect("compile");
        assert_eq!(re.is_match(input), expected, "{pattern} on {input:?}");
    }
}

#[test]
fn error_codes_round_trip_through_wire_strings() {
    for code in ErrorCode::ALL {
        let wire = serde_json::to_value(code).expect("serializes");
        assert_eq!(wire, Value::String(code.as_str().to_string()));
        assert_eq!(code.to_string(), code.as_str());
        assert_eq!(code.as_str().parse::<ErrorCode>(), Ok(code));
        assert_eq!(
            serde_json::from_value::<ErrorCode>(wire).expect("deserializes"),
            code
        );
    }
    assert_eq!(ErrorCode::UnsupportedInV1.as_str(), "UNSUPPORTED_IN_V1");
    assert!("NOT_A_CODE".parse::<ErrorCode>().is_err());
}
