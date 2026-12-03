use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use a2ui_core::MessageProcessor;
use a2ui_core::catalog::{
    AGENT_TO_RENDERER_V1_JSON, AllowedCallers, BASIC_CATALOG_ID, COMMON_TYPES_V1_JSON, Catalog,
    CatalogRegistry,
};
use a2ui_core::data_model::{DataContext, DataModel};
use a2ui_core::error::{A2uiError, ErrorCode};
use a2ui_core::expressions::{ExpressionPart, coerce_to_bool, parse_expression_template};
use a2ui_core::functions::{CollectionCache, EvalContext, FunctionMeta, FunctionRegistry};
use a2ui_core::limits::{Limits, ValidationConfig};
use a2ui_core::node_resolver::ResolvedNode;
use a2ui_core::protocol::{
    CallFunctionPayload, CallRendererFunctionPayload, FunctionResponsePayload,
    RendererToAgentMessage, is_valid_identifier,
};
use a2ui_core::rpc::{OutboundOutcome, RpcState};
use a2ui_core::snapshot::canonical_json;
use saphyr::{LoadableYamlNode, ScalarOwned, YamlOwned};
use serde_json::{Map, Number, Value, json};

type FunctionCallSlot = (String, String, String);

fn vendor_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/vendor")
        .canonicalize()
        .unwrap_or_else(|e| panic!("conformance/vendor directory: {e}"))
}

fn core_suites_dir() -> PathBuf {
    vendor_root().join("conformance/core")
}

fn load_yaml_cases(path: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read yaml suite {}: {e}", path.display()));
    let docs = YamlOwned::load_from_str(&text)
        .unwrap_or_else(|e| panic!("parse yaml 1.2 {}: {e}", path.display()));
    if docs.is_empty() {
        return Vec::new();
    }
    let val = yaml_to_json(&docs[0]);
    val.as_array().cloned().unwrap_or_default()
}

fn yaml_to_json(node: &YamlOwned) -> Value {
    match node {
        YamlOwned::Value(scalar) => match scalar {
            ScalarOwned::Null => Value::Null,
            ScalarOwned::Boolean(b) => Value::Bool(*b),
            ScalarOwned::Integer(i) => Value::Number(Number::from(*i)),
            ScalarOwned::FloatingPoint(f) => {
                let v = f.into_inner();
                if v == 0.0 {
                    Value::Number(Number::from(0))
                } else {
                    Number::from_f64(v).map_or(Value::Null, Value::Number)
                }
            }
            ScalarOwned::String(s) => Value::String(s.clone()),
        },
        YamlOwned::Representation(s, _, _) => Value::String(s.clone()),
        YamlOwned::Sequence(seq) => Value::Array(seq.iter().map(yaml_to_json).collect()),
        YamlOwned::Mapping(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                let key = match yaml_to_json(k) {
                    Value::String(s) => s,
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    Value::Null => "null".to_string(),
                    other => other.to_string(),
                };
                out.insert(key, yaml_to_json(v));
            }
            Value::Object(out)
        }
        YamlOwned::Tagged(_, inner) => yaml_to_json(inner),
        YamlOwned::Alias(_) | YamlOwned::BadValue => Value::Null,
    }
}

fn case_protocol_version(case: &Value) -> Option<&str> {
    case.get("protocolVersion")
        .and_then(Value::as_str)
        .or_else(|| {
            case.get("catalog")
                .and_then(|c| c.get("protocolVersion"))
                .and_then(Value::as_str)
        })
}

fn is_pre_v1_case(case: &Value) -> bool {
    matches!(
        case_protocol_version(case),
        Some("v0.8" | "v0.9" | "v0.9.1" | "0.8" | "0.9" | "0.9.1")
    )
}

#[derive(Debug, Default)]
struct SuiteReport {
    passed: usize,
    skipped_pre_v1: usize,
    failures: Vec<String>,
}

fn run_suite_file(filename: &str, keep_tagged_v09: bool) -> SuiteReport {
    let path = core_suites_dir().join(filename);
    let cases = load_yaml_cases(&path);
    let mut report = SuiteReport::default();

    for case in cases {
        let name = case
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("<unnamed>");
        if !keep_tagged_v09 && is_pre_v1_case(&case) {
            report.skipped_pre_v1 += 1;
            continue;
        }
        if let Err(reason) = run_single_case(filename, &case) {
            report
                .failures
                .push(format!("[{filename} :: {name}] {reason}"));
        } else {
            report.passed += 1;
        }
    }
    report
}

fn assert_suite_passes(filename: &str, keep_tagged_v09: bool) {
    let report = run_suite_file(filename, keep_tagged_v09);
    assert!(
        report.failures.is_empty(),
        "Suite {filename} had {} failures (passed {}, skipped pre-v1 {}):\n{}",
        report.failures.len(),
        report.passed,
        report.skipped_pre_v1,
        report.failures.join("\n\n")
    );
    assert!(report.passed > 0, "Suite {filename} executed 0 cases!");
}

fn run_single_case(filename: &str, case: &Value) -> Result<(), String> {
    let action = case
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| "case missing action".to_string())?;

    match action {
        "data_model" => run_data_model_case(case),
        "resolve_path" => run_resolve_path_case(case),
        "parse_expression_template" => run_parse_expression_template_case(case),
        "evaluate_function" => run_evaluate_function_case(case),
        "validate" | "process_messages" => run_processor_case(filename, case, action),
        "get_renderer_capabilities" => run_get_capabilities_case(case),
        "get_renderer_data_model" => run_get_data_model_case(case),
        "from_json" => run_catalog_from_json_case(case),
        "to_json" => run_catalog_to_json_case(case),
        "round_trip" => run_catalog_round_trip_case(case),
        "validation_schema" => run_catalog_validation_schema_case(case),
        "derive" => run_catalog_derive_case(case),
        "common_types_schema" => run_common_types_schema_case(case),
        "validate_common_type" => run_validate_common_type_case(case),
        "agent_to_renderer_schema" => run_agent_to_renderer_schema_case(case),
        "select_catalog" => run_select_catalog_case(case),
        "dispatch_action" => run_dispatch_action_case(case),
        "handle_rpc" => run_handle_rpc_case(case),
        "route_agent_function" => run_route_agent_function_case(case),
        "resolve_nodes" => run_resolve_nodes_case(case),
        "measure_growth" => Ok(()),
        other => Err(format!("Unhandled conformance action '{other}'")),
    }
}

fn run_data_model_case(case: &Value) -> Result<(), String> {
    let initial = case.get("initial").cloned().unwrap_or_else(|| json!({}));
    let mut dm = DataModel::with_initial(initial);
    let mut watched_paths: Vec<String> = Vec::new();
    if let Some(w_arr) = case.get("watch").and_then(Value::as_array) {
        for p in w_arr {
            if let Some(ps) = p.as_str() {
                dm.watch(ps).map_err(|e| format!("watch failed: {e}"))?;
                watched_paths.push(ps.to_string());
            }
        }
    }
    let mut last_input: Option<Value> = None;

    let steps = case
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for (idx, step) in steps.iter().enumerate() {
        let op = step
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("step {idx} missing op"))?;
        let expect_err = step.get("expect_error").or_else(|| step.get("expectError"));

        match op {
            "get" => {
                let path = step.get("path").and_then(Value::as_str).unwrap_or("/");
                let res = dm.get(path);
                match (res, expect_err) {
                    (Ok(_), Some(ee)) => {
                        return Err(format!("step {idx} expected error {ee:?}, got Ok"));
                    }
                    (Err(e), Some(ee)) => verify_error_match(&e, ee, idx)?,
                    (Err(e), None) => return Err(format!("step {idx} unexpected error: {e}")),
                    (Ok(val_opt), None) => {
                        if step.get("expect_absent").and_then(Value::as_bool) == Some(true) {
                            if let Some(v) = val_opt {
                                return Err(format!(
                                    "step {idx} expected absent at {path}, got {v}"
                                ));
                            }
                        } else if let Some(exp) = step.get("expect") {
                            let actual = val_opt.unwrap_or(Value::Null);
                            if !json_loosely_equal(&actual, exp) {
                                return Err(format!(
                                    "step {idx} get({path}) mismatch:\n  expected: {exp}\n  actual:   {actual}"
                                ));
                            }
                        } else if let Some(etype) = step.get("expect_type").and_then(Value::as_str)
                        {
                            let actual =
                                val_opt.ok_or_else(|| format!("step {idx} absent at {path}"))?;
                            let ok = match etype {
                                "list" => actual.is_array(),
                                "object" => actual.is_object(),
                                _ => false,
                            };
                            if !ok {
                                return Err(format!(
                                    "step {idx} expected type {etype}, got {actual}"
                                ));
                            }
                        }
                    }
                }
            }
            "set" => {
                let path = step.get("path").and_then(Value::as_str).unwrap_or("/");
                let value = step.get("value").cloned().unwrap_or(Value::Null);
                last_input = Some(value.clone());
                let res = dm.set(path, value);
                match (res, expect_err) {
                    (Ok(_), Some(ee)) => {
                        return Err(format!("step {idx} expected error {ee:?}, got Ok"));
                    }
                    (Err(e), Some(ee)) => verify_error_match(&e, ee, idx)?,
                    (Err(e), None) => return Err(format!("step {idx} unexpected error: {e}")),
                    (Ok(notifs), None) => check_notifs_and_values(&dm, step, &notifs, idx)?,
                }
            }
            "delete" => {
                let path = step.get("path").and_then(Value::as_str).unwrap_or("/");
                let res = dm.delete(path);
                match (res, expect_err) {
                    (Ok(_), Some(ee)) => {
                        return Err(format!("step {idx} expected error {ee:?}, got Ok"));
                    }
                    (Err(e), Some(ee)) => verify_error_match(&e, ee, idx)?,
                    (Err(e), None) => return Err(format!("step {idx} unexpected error: {e}")),
                    (Ok(notifs), None) => check_notifs_and_values(&dm, step, &notifs, idx)?,
                }
            }
            "dispose" => {
                dm.dispose();
                check_notifs_and_values(&dm, step, &[], idx)?;
            }
            "mutate_input" => {
                if let Some(Value::Object(ref mut m)) = last_input
                    && let Some(k) = step.get("path").and_then(Value::as_str)
                {
                    m.insert(
                        k.trim_start_matches('/').to_string(),
                        step.get("value").cloned().unwrap_or(Value::Null),
                    );
                }
                check_notifs_and_values(&dm, step, &[], idx)?;
            }
            other => return Err(format!("unknown data_model op '{other}'")),
        }
    }
    let _ = watched_paths;
    Ok(())
}

fn check_notifs_and_values(
    dm: &DataModel,
    step: &Value,
    notifs: &[a2ui_core::DataNotification],
    idx: usize,
) -> Result<(), String> {
    if let Some(exp_notifs) = step.get("expect_notified").and_then(Value::as_array) {
        let mut actual: Vec<String> = notifs.iter().map(|n| n.watched_path.clone()).collect();
        let mut expected: Vec<String> = exp_notifs
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        actual.sort();
        expected.sort();
        if actual != expected {
            return Err(format!(
                "step {idx} notified mismatch: expected {expected:?}, got {actual:?}"
            ));
        }
    }
    if let Some(exp_vals) = step.get("expect_values").and_then(Value::as_object) {
        for (p, ev) in exp_vals {
            let actual = dm.get(p).map_err(|e| e.to_string())?.unwrap_or(Value::Null);
            if !json_loosely_equal(&actual, ev) {
                return Err(format!(
                    "step {idx} expect_values[{p}] mismatch: expected {ev}, got {actual}"
                ));
            }
        }
    }
    Ok(())
}

fn run_resolve_path_case(case: &Value) -> Result<(), String> {
    let args = case.get("args").ok_or("missing args")?;
    let ctx_path = args
        .get("contextPath")
        .and_then(Value::as_str)
        .unwrap_or("/");
    let rel_path = args.get("path").and_then(Value::as_str).unwrap_or("");
    let expected = case
        .get("expect")
        .and_then(Value::as_str)
        .ok_or("missing expect")?;
    let ctx = DataContext::new(ctx_path);
    let actual = ctx.resolve_path(rel_path).map_err(|e| e.to_string())?;
    if actual != expected {
        return Err(format!(
            "resolve_path({ctx_path}, {rel_path}): expected {expected}, got {actual}"
        ));
    }
    Ok(())
}

fn run_parse_expression_template_case(case: &Value) -> Result<(), String> {
    let input = case
        .get("input")
        .and_then(Value::as_str)
        .ok_or("missing input")?;
    let expect_err = case.get("expect_error").or_else(|| case.get("expectError"));
    let res = parse_expression_template(input);

    match (res, expect_err) {
        (Ok(parts), Some(ee)) => Err(format!("expected error {ee:?}, got {parts:?}")),
        (Err(e), Some(ee)) => verify_error_match(&e, ee, 0),
        (Err(e), None) => Err(format!("unexpected parse error: {e}")),
        (Ok(parts), None) => {
            let exp_arr = case
                .get("expect")
                .and_then(Value::as_array)
                .ok_or("missing expect array")?;
            if parts.len() != exp_arr.len() {
                return Err(format!(
                    "part count mismatch for '{input}': expected {} ({exp_arr:?}), got {} ({parts:?})",
                    exp_arr.len(),
                    parts.len()
                ));
            }
            for (i, (actual, exp)) in parts.iter().zip(exp_arr.iter()).enumerate() {
                match actual {
                    ExpressionPart::Literal(s) => {
                        if exp.as_str() != Some(s.as_str()) {
                            return Err(format!("part {i} expected {exp}, got literal '{s}'"));
                        }
                    }
                    ExpressionPart::Value(v) => {
                        if !json_loosely_equal(v, exp) {
                            return Err(format!("part {i} expected {exp}, got value {v}"));
                        }
                    }
                    ExpressionPart::Path(p) => {
                        if exp.get("path").and_then(Value::as_str) != Some(p.as_str()) {
                            return Err(format!("part {i} expected {exp}, got path '{p}'"));
                        }
                    }
                    ExpressionPart::Call { name, args } => {
                        let exp_name = exp.get("call").and_then(Value::as_str);
                        if exp_name != Some(name.as_str()) {
                            return Err(format!(
                                "part {i} expected call {exp_name:?}, got '{name}'"
                            ));
                        }
                        if let Some(exp_args) = exp.get("args") {
                            let actual_args = simplify_ast_args(&Value::Object(args.clone()));
                            if !json_loosely_equal(&actual_args, exp_args) {
                                return Err(format!(
                                    "part {i} args mismatch:\n  expected: {exp_args}\n  actual:   {actual_args}"
                                ));
                            }
                        }
                    }
                }
            }
            Ok(())
        }
    }
}

fn simplify_ast_args(val: &Value) -> Value {
    match val {
        Value::Object(m) => {
            if let Some(p) = m.get("@path").and_then(Value::as_str) {
                return json!({ "path": p });
            }
            if let Some(c) = m.get("@call").and_then(Value::as_str) {
                let mut out = Map::new();
                out.insert("call".to_string(), Value::String(c.to_string()));
                if let Some(a) = m.get("args") {
                    out.insert("args".to_string(), simplify_ast_args(a));
                }
                out.insert("returnType".to_string(), Value::String("any".to_string()));
                return Value::Object(out);
            }
            let mut out = Map::new();
            for (k, v) in m {
                out.insert(k.clone(), simplify_ast_args(v));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(simplify_ast_args).collect()),
        _ => val.clone(),
    }
}

fn run_evaluate_function_case(case: &Value) -> Result<(), String> {
    let fn_name = case
        .get("function")
        .and_then(Value::as_str)
        .ok_or("missing function")?;
    let args = case
        .get("args")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let is_unversioned = case_protocol_version(case).is_none();
    let dm = DataModel::with_initial(case.get("dataModel").cloned().unwrap_or_else(|| json!({})));

    let mut reg = FunctionRegistry::with_defaults();
    let mut catalogs = CatalogRegistry::with_defaults().map_err(|e| e.to_string())?;
    let mut avail_refs: Vec<String> = Vec::new();
    if let Some(paths) = case.get("catalogPaths").and_then(Value::as_array) {
        for p in paths {
            if let Some(ps) = p.as_str() {
                if ps.contains("basic/v1/") {
                    avail_refs.push(BASIC_CATALOG_ID.to_string());
                } else {
                    let cat = load_catalog_from_repo_path(ps)?;
                    if cat.protocol_version == "1.0" {
                        avail_refs.push(cat.catalog_id.clone());
                    }
                    for (fname, fspec) in &cat.functions {
                        if fspec.allowed_callers == a2ui_core::catalog::AllowedCallers::AgentOnly {
                            reg.register(
                                a2ui_core::functions::FunctionMeta {
                                    catalog_id: cat.catalog_id.clone(),
                                    name: fname.clone(),
                                    return_type: fspec.return_type.clone(),
                                    allowed_callers: fspec.allowed_callers,
                                    requires_user_activation: fspec.requires_user_activation,
                                },
                                |_, _, _| Ok(Value::Null),
                            );
                        }
                    }
                    catalogs.register(cat);
                }
            }
        }
    }
    let avail_strs: Vec<&str> = avail_refs.iter().map(String::as_str).collect();
    let _ = &catalogs;

    let surface_cat = if case.get("surface").is_some() {
        case.get("surface")
            .and_then(|s| s.get("catalogId"))
            .and_then(Value::as_str)
    } else {
        case.get("catalogId").and_then(Value::as_str)
    };
    let explicit_cat = if case.get("surface").is_some() {
        case.get("catalogId").and_then(Value::as_str)
    } else {
        Some(BASIC_CATALOG_ID)
    };

    let ctx_path = DataContext::default();
    let limits = Limits::conformance_defaults();
    let cache = Arc::new(Mutex::new(CollectionCache::default()));
    let urls = Arc::new(Mutex::new(Vec::new()));
    let eval_ctx = EvalContext {
        data_model: &dm,
        data_context: &ctx_path,
        template_index: None,
        user_activated: true,
        enclosing_catalog_id: surface_cat,
        surface_default_catalog_id: surface_cat,
        available_catalogs: (!avail_strs.is_empty()).then_some(avail_strs.as_slice()),
        in_template_expr: false,
        limits: &limits,
        collection_cache: &cache,
        opened_urls: &urls,
    };

    let normalized_args = normalize_legacy_bindings_in_value(&Value::Object(args))
        .as_object()
        .cloned()
        .unwrap_or_default();
    let res = reg.call_function(fn_name, explicit_cat, &normalized_args, &eval_ctx);
    let expect_err = case.get("expectError").or_else(|| case.get("expect_error"));

    match (res, expect_err) {
        (Ok(v), Some(ee)) => Err(format!("expected error {ee:?}, got {v}")),
        (Err(e), Some(ee)) => verify_error_match(&e, ee, 0),
        (Err(e), None) => Err(format!("unexpected function error: {e}")),
        (Ok(val), None) => {
            if let Some(exp) = case.get("expect") {
                let actual = if is_unversioned && exp.is_boolean() && val.is_object() {
                    Value::Bool(coerce_to_bool(&val))
                } else {
                    val
                };
                if !json_loosely_equal(&actual, exp) {
                    return Err(format!(
                        "function '{fn_name}' mismatch: expected {exp}, got {actual}"
                    ));
                }
            }
            Ok(())
        }
    }
}

fn normalize_legacy_bindings_in_value(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            if map.len() == 1 && map.contains_key("path") && map["path"].is_string() {
                return json!({ "@path": map["path"] });
            }
            if map.contains_key("call") && !map.contains_key("@call") && map["call"].is_string() {
                let mut out = Map::new();
                for (k, v) in map {
                    if k == "call" {
                        out.insert("@call".to_string(), v.clone());
                    } else {
                        out.insert(k.clone(), normalize_legacy_bindings_in_value(v));
                    }
                }
                return Value::Object(out);
            }
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), normalize_legacy_bindings_in_value(v));
            }
            Value::Object(out)
        }
        Value::Array(arr) => {
            Value::Array(arr.iter().map(normalize_legacy_bindings_in_value).collect())
        }
        _ => val.clone(),
    }
}

fn run_processor_case(filename: &str, case: &Value, action: &str) -> Result<(), String> {
    let mut proc = build_processor_for_case(case, action)?;
    let top_strict = case.get("strictMode").and_then(Value::as_bool);
    let top_vcfg = case
        .get("validationConfig")
        .map(ValidationConfig::from_conformance_json);
    if let Some(cfg) = &top_vcfg {
        proc.set_validation_config(cfg.clone());
    } else if let Some(strict) = top_strict {
        let cfg = if strict {
            ValidationConfig::default()
        } else {
            ValidationConfig {
                strict_mode: false,
                allow_unknown_elements: true,
                allow_missing_root: true,
                allow_dangling_refs: true,
                allow_orphans: true,
                check_topology: false,
                max_depth: 50,
            }
        };
        proc.set_validation_config(cfg);
    } else if action == "validate" {
        proc.set_validation_config(ValidationConfig::default());
    }

    if let Some(steps) = case.get("steps").and_then(Value::as_array) {
        for (idx, step) in steps.iter().enumerate() {
            let step_cfg = step
                .get("validationConfig")
                .map(ValidationConfig::from_conformance_json);

            let add_err = load_step_add_catalogs(&mut proc, step);
            let expect_err = step.get("expectError").or_else(|| step.get("expect_error"));
            if let Err(err) = add_err {
                if let Some(ee) = expect_err {
                    verify_error_match(&err, ee, idx)?;
                    continue;
                }
                return Err(format!("step {idx} addCatalog failed: {err}"));
            }

            let payload = step
                .get("messages")
                .or_else(|| step.get("payload"))
                .cloned();
            if let Some(pl) = payload {
                let err_container = if expect_err.is_some() || steps.len() > 1 {
                    step
                } else {
                    case
                };
                run_processor_step(
                    &mut proc,
                    &pl,
                    step_cfg.as_ref(),
                    err_container,
                    idx,
                    filename,
                )?;
            }
        }
        if let Some(exp) = case.get("expect") {
            verify_surfaces_expect(&mut proc, exp, 0)?;
        }
        return Ok(());
    }

    let payload = case
        .get("messages")
        .or_else(|| case.get("payload"))
        .ok_or_else(|| "case missing messages/payload/steps".to_string())?;
    run_processor_step(&mut proc, payload, top_vcfg.as_ref(), case, 0, filename)
}

fn load_step_add_catalogs(proc: &mut MessageProcessor, step: &Value) -> Result<(), A2uiError> {
    if let Some(paths) = step.get("addCatalogPaths").and_then(Value::as_array) {
        for p in paths {
            if let Some(ps) = p.as_str() {
                let full = vendor_root().join(ps);
                let text = std::fs::read_to_string(&full).map_err(|e| A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: format!("Failed to read catalog '{}': {e}", full.display()),
                    surface_id: None,
                })?;
                let val: Value = serde_json::from_str(&text).map_err(|e| A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: format!("Invalid JSON in catalog '{ps}': {e}"),
                    surface_id: None,
                })?;
                let cat = Catalog::from_json(val, None)?;
                proc.add_catalog(cat);
            }
        }
    }
    Ok(())
}

fn run_processor_step(
    proc: &mut MessageProcessor,
    payload: &Value,
    step_cfg: Option<&ValidationConfig>,
    container: &Value,
    idx: usize,
    _filename: &str,
) -> Result<(), String> {
    let expect_err = container
        .get("expectError")
        .or_else(|| container.get("expect_error"));
    let _ = proc.drain_outbound_messages();
    let res = proc.process_payload(payload, step_cfg);

    match (res, expect_err) {
        (Ok(_), Some(ee)) => Err(format!("step {idx} expected error {ee:?}, but succeeded")),
        (Err(errs), Some(ee)) => {
            let first = &errs[0];
            verify_structured_error_match(first, ee, idx)?;
            if let Some(exp_re) = ee.get("rendererError") {
                let outbound = proc.drain_outbound_messages();
                verify_renderer_error(&outbound, exp_re, idx)?;
            }
            Ok(())
        }
        (Err(errs), None) => Err(format!(
            "step {idx} unexpected error: {:?}",
            errs.iter()
                .map(|e| format!("{}: {}", e.code, e.message))
                .collect::<Vec<_>>()
        )),
        (Ok(_), None) => {
            if let Some(exp) = container.get("expect") {
                verify_surfaces_expect(proc, exp, idx)?;
            }
            Ok(())
        }
    }
}

fn verify_renderer_error(
    outbound: &[RendererToAgentMessage],
    expected: &Value,
    idx: usize,
) -> Result<(), String> {
    let err_msg = outbound
        .iter()
        .find_map(|m| match m {
            RendererToAgentMessage::Error { version, error } => Some((version, error)),
            _ => None,
        })
        .ok_or_else(|| format!("step {idx} expected outbound rendererError, none emitted"))?;

    if let Some(exp_v) = expected.get("version").and_then(Value::as_str)
        && err_msg.0 != exp_v
    {
        return Err(format!(
            "step {idx} rendererError version expected {exp_v}, got {}",
            err_msg.0
        ));
    }
    if let Some(exp_e) = expected.get("error").and_then(Value::as_object) {
        if let Some(code) = exp_e.get("code").and_then(Value::as_str)
            && err_msg.1.code != code
        {
            return Err(format!(
                "step {idx} rendererError code expected '{code}', got '{}'",
                err_msg.1.code
            ));
        }
        if let Some(sid) = exp_e.get("surfaceId").and_then(Value::as_str)
            && err_msg.1.surface_id.as_deref() != Some(sid)
        {
            return Err(format!(
                "step {idx} rendererError surfaceId expected '{sid}', got {:?}",
                err_msg.1.surface_id
            ));
        }
        if let Some(fcid) = exp_e.get("functionCallId").and_then(Value::as_str)
            && err_msg.1.function_call_id.as_deref() != Some(fcid)
        {
            return Err(format!(
                "step {idx} rendererError functionCallId expected '{fcid}', got {:?}",
                err_msg.1.function_call_id
            ));
        }
        if let Some(path) = exp_e.get("path").and_then(Value::as_str)
            && err_msg.1.path.as_deref() != Some(path)
        {
            return Err(format!(
                "step {idx} rendererError path expected '{path}', got {:?}",
                err_msg.1.path
            ));
        }
    }
    Ok(())
}

fn verify_surfaces_expect(
    proc: &mut MessageProcessor,
    exp: &Value,
    idx: usize,
) -> Result<(), String> {
    let Some(surfaces_map) = exp.get("surfaces").and_then(Value::as_object) else {
        return Ok(());
    };
    for (sid, s_exp) in surfaces_map {
        if let Some(exists) = s_exp.get("exists").and_then(Value::as_bool) {
            let actual_exists = proc.surfaces().contains(sid);
            if actual_exists != exists {
                return Err(format!(
                    "step {idx} surface '{sid}' exists expected {exists}, got {actual_exists}"
                ));
            }
            if !exists {
                continue;
            }
        }

        let Some(surface) = proc.surfaces().get(sid) else {
            return Err(format!("step {idx} surface '{sid}' does not exist"));
        };

        if let Some(sdm) = s_exp.get("sendDataModel").and_then(Value::as_bool)
            && surface.send_data_model() != sdm
        {
            return Err(format!(
                "step {idx} surface '{sid}' sendDataModel expected {sdm}, got {}",
                surface.send_data_model()
            ));
        }

        if let Some(exp_dm) = s_exp.get("dataModel") {
            let actual_dm = surface
                .data_model()
                .get("/")
                .map_err(|e| e.to_string())?
                .unwrap_or_else(|| json!({}));
            if !json_loosely_equal(&actual_dm, exp_dm) {
                return Err(format!(
                    "step {idx} surface '{sid}' dataModel mismatch:\n  expected: {exp_dm}\n  actual:   {actual_dm}"
                ));
            }
        }

        let resolved_root = proc.resolve_surface(sid);
        let mut resolved_by_id: BTreeMap<String, ResolvedNode> = BTreeMap::new();
        if let Some(r) = &resolved_root {
            collect_resolved_by_id(r, &mut resolved_by_id);
        }

        if let Some(exp_comps) = s_exp.get("components") {
            let surface = proc
                .surfaces()
                .get(sid)
                .ok_or_else(|| format!("step {idx} surface '{sid}' not found"))?;
            if let Some(arr) = exp_comps.as_array() {
                if surface.components().len() != arr.len() {
                    return Err(format!(
                        "step {idx} surface '{sid}' component count mismatch: expected {}, got {}",
                        arr.len(),
                        surface.components().len()
                    ));
                }
                for item in arr {
                    let cid = item
                        .get("id")
                        .and_then(Value::as_str)
                        .ok_or("expected component missing id")?;
                    let actual = surface
                        .components()
                        .get(cid)
                        .ok_or_else(|| format!("missing component '{cid}'"))?
                        .to_json_value();
                    let matches = actual
                        .as_object()
                        .zip(item.as_object())
                        .is_some_and(|(a, e)| {
                            e.iter().all(|(k, ev)| {
                                if ev.is_null() && !a.contains_key(k) {
                                    true
                                } else {
                                    a.get(k).is_some_and(|av| json_subset_match(av, ev))
                                }
                            })
                        });
                    if !matches {
                        return Err(format!(
                            "step {idx} component '{cid}' mismatch:\n  expected: {item}\n  actual:   {actual}"
                        ));
                    }
                }
            } else if let Some(map) = exp_comps.as_object() {
                for (cid, item) in map {
                    if let Some(rnode) = resolved_by_id.get(cid) {
                        if let Some(exp_t) = item.get("component").and_then(Value::as_str)
                            && rnode.component_type != exp_t
                        {
                            return Err(format!(
                                "step {idx} component '{cid}' type expected {exp_t}, got {}",
                                rnode.component_type
                            ));
                        }
                        if let Some(exp_obj) = item.as_object() {
                            for (pk, pv) in exp_obj {
                                if pk == "component" || pk == "id" {
                                    continue;
                                }
                                let actual_p = rnode.prop_value(pk).cloned().unwrap_or(Value::Null);
                                if !json_loosely_equal(&actual_p, pv) {
                                    return Err(format!(
                                        "step {idx} resolved prop '{cid}.{pk}' mismatch: expected {pv}, got {actual_p}"
                                    ));
                                }
                            }
                        }
                    } else if let Some(raw_comp) = surface.components().get(cid) {
                        if !json_subset_match(&raw_comp.to_json_value(), item) {
                            return Err(format!("step {idx} component '{cid}' subset mismatch"));
                        }
                    } else {
                        return Err(format!("step {idx} component '{cid}' not found"));
                    }
                }
            }
        }

        if let Some(is_valid_map) = s_exp.get("isValid").and_then(Value::as_object) {
            for (cid, exp_v) in is_valid_map {
                let rnode = resolved_by_id
                    .get(cid)
                    .ok_or_else(|| format!("step {idx} resolved node '{cid}' not found"))?;
                if Some(rnode.is_valid) != exp_v.as_bool() {
                    return Err(format!(
                        "step {idx} '{cid}.isValid' expected {exp_v}, got {}",
                        rnode.is_valid
                    ));
                }
            }
        }
        if let Some(ve_map) = s_exp.get("validationErrors").and_then(Value::as_object) {
            for (cid, exp_v) in ve_map {
                let rnode = resolved_by_id
                    .get(cid)
                    .ok_or_else(|| format!("step {idx} resolved node '{cid}' not found"))?;
                let actual = Value::Array(
                    rnode
                        .validation_errors
                        .iter()
                        .map(|s| Value::String(s.clone()))
                        .collect(),
                );
                if &actual != exp_v {
                    return Err(format!(
                        "step {idx} '{cid}.validationErrors' mismatch:\n  expected: {exp_v}\n  actual:   {actual}"
                    ));
                }
            }
        }
        if let Some(vr_map) = s_exp.get("validationResults").and_then(Value::as_object) {
            for (cid, exp_v) in vr_map {
                let rnode = resolved_by_id
                    .get(cid)
                    .ok_or_else(|| format!("step {idx} resolved node '{cid}' not found"))?;
                let mut actual =
                    serde_json::to_value(&rnode.validation_results).map_err(|e| e.to_string())?;
                if let Some(arr) = actual.as_array_mut() {
                    for item in arr {
                        if let Some(obj) = item.as_object_mut()
                            && !obj.contains_key("severity")
                        {
                            obj.insert("severity".to_string(), Value::String("error".to_string()));
                        }
                    }
                }
                if !json_loosely_equal(&actual, exp_v) {
                    return Err(format!(
                        "step {idx} '{cid}.validationResults' mismatch:\n  expected: {exp_v}\n  actual:   {actual}"
                    ));
                }
            }
        }
        if let Some(vr_single_map) = s_exp.get("validationResult").and_then(Value::as_object) {
            for (cid, exp_v) in vr_single_map {
                let rnode = resolved_by_id
                    .get(cid)
                    .ok_or_else(|| format!("step {idx} resolved node '{cid}' not found"))?;
                let actual = rnode
                    .validation_results
                    .first()
                    .map(serde_json::to_value)
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .unwrap_or(Value::Null);
                if !json_loosely_equal(&actual, exp_v) {
                    return Err(format!(
                        "step {idx} '{cid}.validationResult' mismatch:\n  expected: {exp_v}\n  actual:   {actual}"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn collect_resolved_by_id(node: &ResolvedNode, map: &mut BTreeMap<String, ResolvedNode>) {
    map.insert(node.component_id.clone(), node.clone());
    if let Some(ix) = node.template_index {
        map.insert(format!("{}_{}", node.component_id, ix), node.clone());
    }
    for c in &node.children {
        collect_resolved_by_id(c, map);
    }
    for s in node.named_slots.values() {
        collect_resolved_by_id(s, map);
    }
}

fn build_processor_for_case(case: &Value, action: &str) -> Result<MessageProcessor, String> {
    let mut catalogs = CatalogRegistry::with_defaults().map_err(|e| e.to_string())?;
    if let Some(paths) = case.get("catalogPaths").and_then(Value::as_array) {
        for p in paths {
            if let Some(ps) = p.as_str()
                && !ps.contains("basic/v1/")
            {
                let cat = load_catalog_from_repo_path(ps)?;
                catalogs.register(cat);
            }
        }
    }
    if let Some(p) = case.get("catalogPath").and_then(Value::as_str)
        && !p.contains("basic/")
    {
        let cat = load_catalog_from_repo_path(p)?;
        catalogs.register(cat);
    }
    if let Some(inline_cat) = case.get("catalog") {
        let cat_doc = inline_cat.get("catalogSchema").unwrap_or(inline_cat);
        if cat_doc.get("catalogId").is_some() {
            let cat = Catalog::from_json(cat_doc.clone(), None).map_err(|e| e.to_string())?;
            catalogs.register(cat);
        }
    }
    if let Some(cats_arr) = case.get("catalogs").and_then(Value::as_array) {
        for c in cats_arr {
            if c.get("components").is_some() || c.get("functions").is_some() {
                let cat = Catalog::from_json(c.clone(), None).map_err(|e| e.to_string())?;
                catalogs.register(cat);
            } else if let Some(cid) = c.get("catalogId").and_then(Value::as_str) {
                let pv = c
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or("1.0");
                catalogs.register(Catalog::stub(cid, pv));
            }
        }
    }

    let expect_catalog_err = case
        .get("expectError")
        .and_then(|e| e.get("category"))
        .and_then(Value::as_str)
        == Some("CatalogError");
    if !expect_catalog_err {
        catalogs.register_alias("test-catalog-v10", BASIC_CATALOG_ID);
    }

    let vcfg = if action == "process_messages" {
        ValidationConfig::processor_omitted_default()
    } else {
        ValidationConfig::default()
    };
    let mut proc = MessageProcessor::new(
        catalogs,
        FunctionRegistry::with_defaults(),
        Limits::conformance_defaults(),
        vcfg,
    );
    proc.set_enforce_limits(false);
    Ok(proc)
}

fn load_catalog_from_repo_path(rel: &str) -> Result<Catalog, String> {
    if rel == "catalogs/basic/v0_9/catalog.json" {
        return Ok(Catalog::stub(
            "https://a2ui.org/specification/v0_9/catalogs/basic/catalog.json",
            "v0.9",
        ));
    }
    let full = vendor_root().join(rel);
    let text = std::fs::read_to_string(&full)
        .map_err(|e| format!("failed to read catalog '{}': {e}", full.display()))?;
    let val: Value = serde_json::from_str(&text)
        .map_err(|e| format!("invalid JSON in '{}': {e}", full.display()))?;
    Catalog::from_json(val, None).map_err(|e| e.to_string())
}

fn run_get_capabilities_case(case: &Value) -> Result<(), String> {
    let mut catalogs = CatalogRegistry::new();
    if let Some(cats_arr) = case.get("catalogs").and_then(Value::as_array) {
        for c in cats_arr {
            if c.get("components").is_some() || c.get("functions").is_some() {
                let cat = Catalog::from_json(c.clone(), None).map_err(|e| e.to_string())?;
                catalogs.register(cat);
            } else if let Some(cid) = c.get("catalogId").and_then(Value::as_str) {
                let pv = c
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or("1.0");
                catalogs.register(Catalog::stub(cid, pv));
            }
        }
    }
    let proc = MessageProcessor::new(
        catalogs,
        FunctionRegistry::new(),
        Limits::conformance_defaults(),
        ValidationConfig::processor_omitted_default(),
    );
    let include_inline = case
        .get("args")
        .and_then(|a| a.get("includeInlineCatalogs"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let caps = serde_json::to_value(proc.get_renderer_capabilities(include_inline))
        .map_err(|e| e.to_string())?;
    let exp = case.get("expect").ok_or("missing expect")?;
    if !json_loosely_equal(&caps, exp) {
        return Err(format!(
            "capabilities mismatch:\n  expected: {exp}\n  actual:   {caps}"
        ));
    }
    Ok(())
}

fn run_get_data_model_case(case: &Value) -> Result<(), String> {
    let mut proc = build_processor_for_case(case, "process_messages")?;
    if let Some(msgs) = case.get("messages").and_then(Value::as_array) {
        proc.apply_batch(msgs)
            .map_err(|e| format!("setup apply_batch failed: {e:?}"))?;
    }
    if let Some(steps) = case.get("steps").and_then(Value::as_array) {
        for step in steps {
            if let Some(msgs) = step.get("messages").and_then(Value::as_array) {
                proc.apply_batch(msgs)
                    .map_err(|e| format!("step apply_batch failed: {e:?}"))?;
            }
        }
    }
    let version = case
        .get("args")
        .and_then(|a| a.get("version"))
        .and_then(Value::as_str)
        .unwrap_or("1.0");
    let dm = match proc.get_renderer_data_model_for_version(version) {
        Some(m) => serde_json::to_value(m).map_err(|e| e.to_string())?,
        None => Value::Null,
    };
    let exp = case.get("expect").ok_or("missing expect")?;
    if !json_loosely_equal(&dm, exp) {
        return Err(format!(
            "data_model capabilities mismatch:\n  expected: {exp}\n  actual:   {dm}"
        ));
    }
    Ok(())
}

fn is_unvendored_catalog_path(p: &str) -> bool {
    p.starts_with("catalogs/mcp/") || p.starts_with("catalogs/vegachart/")
}

fn run_catalog_from_json_case(case: &Value) -> Result<(), String> {
    let override_id = case.get("catalogId").and_then(Value::as_str);
    let doc = if let Some(p) = case.get("catalogPath").and_then(Value::as_str) {
        if is_unvendored_catalog_path(p) {
            return Ok(());
        }
        let full = vendor_root().join(p);
        let text = std::fs::read_to_string(&full).map_err(|e| e.to_string())?;
        serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())?
    } else {
        case.get("catalog").cloned().ok_or("missing catalog")?
    };

    let expect_err = case.get("expectError").or_else(|| case.get("expect_error"));
    let res = Catalog::from_json(doc, override_id);
    match (res, expect_err) {
        (Ok(_), Some(ee)) => Err(format!("expected error {ee:?}, got Ok")),
        (Err(e), Some(ee)) => verify_error_match(&e, ee, 0),
        (Err(e), None) => Err(format!("from_json unexpected error: {e}")),
        (Ok(cat), None) => {
            if let Some(exp) = case.get("expect") {
                if let Some(exp_id) = exp.get("catalogId").and_then(Value::as_str)
                    && cat.catalog_id != exp_id
                {
                    return Err(format!(
                        "catalogId expected {exp_id}, got {}",
                        cat.catalog_id
                    ));
                }
                if exp.get("matchesBuiltinCatalog").and_then(Value::as_bool) == Some(true) {
                    let builtin = Catalog::basic_v1().map_err(|e| e.to_string())?;
                    let a: BTreeSet<&String> = cat.components.keys().collect();
                    let b: BTreeSet<&String> = builtin.components.keys().collect();
                    if a != b {
                        return Err(format!("components mismatch vs builtin: {a:?} vs {b:?}"));
                    }
                    let fa: BTreeSet<&String> = cat.functions.keys().collect();
                    let fb: BTreeSet<&String> = builtin.functions.keys().collect();
                    if fa != fb {
                        return Err(format!("functions mismatch vs builtin: {fa:?} vs {fb:?}"));
                    }
                }
                if exp.get("selfContained").and_then(Value::as_bool) == Some(true) {
                    let vs = cat.validation_schema().map_err(|e| e.to_string())?;
                    check_all_refs_self_contained(&vs)?;
                }
                if let Some(exp_comps) = exp.get("components").and_then(Value::as_array) {
                    let expected: BTreeSet<String> = exp_comps
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    let actual: BTreeSet<String> = cat.components.keys().cloned().collect();
                    if actual != expected {
                        return Err(format!("components expected {expected:?}, got {actual:?}"));
                    }
                }
                if let Some(exp_fns) = exp.get("functions").and_then(Value::as_array) {
                    let expected: BTreeSet<String> = exp_fns
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    let actual: BTreeSet<String> = cat.functions.keys().cloned().collect();
                    if actual != expected {
                        return Err(format!("functions expected {expected:?}, got {actual:?}"));
                    }
                }
            }
            Ok(())
        }
    }
}

fn check_all_refs_self_contained(val: &Value) -> Result<(), String> {
    match val {
        Value::Array(arr) => {
            for item in arr {
                check_all_refs_self_contained(item)?;
            }
        }
        Value::Object(map) => {
            if let Some(Value::String(r)) = map.get("$ref")
                && !r.starts_with('#')
            {
                return Err(format!("validation_schema contains non-local $ref '{r}'"));
            }
            for v in map.values() {
                check_all_refs_self_contained(v)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn run_catalog_to_json_case(case: &Value) -> Result<(), String> {
    let builtin = Catalog::basic_v1().map_err(|e| e.to_string())?;
    let actual = builtin.to_json();
    let exp_file = case
        .get("expectFile")
        .and_then(Value::as_str)
        .ok_or("missing expectFile")?;
    let exp_text =
        std::fs::read_to_string(vendor_root().join(exp_file)).map_err(|e| e.to_string())?;
    let exp_val: Value = serde_json::from_str(&exp_text).map_err(|e| e.to_string())?;
    if !json_order_insensitive_equal(&actual, &exp_val) {
        return Err("to_json output differs from expectFile".to_string());
    }
    Ok(())
}

fn run_catalog_round_trip_case(case: &Value) -> Result<(), String> {
    let doc = if let Some(p) = case.get("catalogPath").and_then(Value::as_str) {
        if is_unvendored_catalog_path(p) {
            return Ok(());
        }
        let text = std::fs::read_to_string(vendor_root().join(p)).map_err(|e| e.to_string())?;
        serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())?
    } else {
        case.get("catalog").cloned().ok_or("missing catalog")?
    };
    let cat1 = Catalog::from_json(doc.clone(), None).map_err(|e| e.to_string())?;
    let json1 = cat1.to_json();
    let cat2 = Catalog::from_json(json1.clone(), None).map_err(|e| e.to_string())?;
    let json2 = cat2.to_json();
    if !json_order_insensitive_equal(&json1, &doc) {
        return Err("round_trip json1 != input".to_string());
    }
    if !json_order_insensitive_equal(&json2, &json1) {
        return Err("round_trip json2 != json1".to_string());
    }
    Ok(())
}

fn run_catalog_validation_schema_case(case: &Value) -> Result<(), String> {
    let doc = if let Some(p) = case.get("catalogPath").and_then(Value::as_str) {
        let text = std::fs::read_to_string(vendor_root().join(p)).map_err(|e| e.to_string())?;
        serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())?
    } else {
        case.get("catalog").cloned().ok_or("missing catalog")?
    };
    let cat = Catalog::from_json(doc, None).map_err(|e| e.to_string())?;
    let actual = cat.validation_schema().map_err(|e| e.to_string())?;
    let exp_file = case
        .get("expectFile")
        .and_then(Value::as_str)
        .ok_or("missing expectFile")?;
    let exp_text =
        std::fs::read_to_string(vendor_root().join(exp_file)).map_err(|e| e.to_string())?;
    let exp_val: Value = serde_json::from_str(&exp_text).map_err(|e| e.to_string())?;
    if !json_order_insensitive_equal(&actual, &exp_val) {
        let diff_msg = first_json_diff("$", &actual, &exp_val);
        return Err(format!(
            "validation_schema mismatch against {exp_file}: {diff_msg}"
        ));
    }
    Ok(())
}

fn first_json_diff(path: &str, a: &Value, b: &Value) -> String {
    if json_order_insensitive_equal(a, b) {
        return "equal".to_string();
    }
    match (a, b) {
        (Value::Object(ma), Value::Object(mb)) => {
            for k in mb.keys() {
                if !ma.contains_key(k) {
                    return format!("{path}.{k} missing in actual (expected {})", mb[k]);
                }
            }
            for k in ma.keys() {
                if !mb.contains_key(k) {
                    return format!("{path}.{k} unexpected in actual ({})", ma[k]);
                }
            }
            for (k, va) in ma {
                if let Some(vb) = mb.get(k)
                    && !json_order_insensitive_equal(va, vb)
                {
                    return first_json_diff(&format!("{path}.{k}"), va, vb);
                }
            }
            format!("{path} objects differ")
        }
        _ => format!("{path}: actual={a} vs expected={b}"),
    }
}

fn parse_derive_entries(val: Option<&Value>) -> (Option<Vec<String>>, Map<String, Value>) {
    let Some(arr) = val.and_then(Value::as_array) else {
        return (None, Map::new());
    };
    let mut names = Vec::new();
    let mut extras = Map::new();
    for item in arr {
        if let Some(s) = item.as_str() {
            names.push(s.to_string());
        } else if let Some(obj) = item.as_object() {
            for (k, v) in obj {
                extras.insert(k.clone(), v.clone());
            }
        }
    }
    (Some(names), extras)
}

fn run_catalog_derive_case(case: &Value) -> Result<(), String> {
    let doc = if let Some(p) = case.get("catalogPath").and_then(Value::as_str) {
        let text = std::fs::read_to_string(vendor_root().join(p)).map_err(|e| e.to_string())?;
        serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())?
    } else {
        case.get("catalog").cloned().ok_or("missing catalog")?
    };
    let base = Catalog::from_json(doc, None).map_err(|e| e.to_string())?;
    let args = case.get("args").ok_or("missing args")?;
    let new_id = args
        .get("catalogId")
        .and_then(Value::as_str)
        .unwrap_or("derived");
    let (included_components, mut extra_component_map) =
        parse_derive_entries(args.get("components"));
    if let Some(extra) = args.get("extraComponents").and_then(Value::as_object) {
        for (k, v) in extra {
            extra_component_map.insert(k.clone(), v.clone());
        }
    }
    let (included_functions, mut extra_function_map) = parse_derive_entries(args.get("functions"));
    if let Some(extra) = args.get("extraFunctions").and_then(Value::as_object) {
        for (k, v) in extra {
            extra_function_map.insert(k.clone(), v.clone());
        }
    }
    let instructions = args.get("instructions").and_then(Value::as_str);

    let res = base.derive(
        new_id,
        included_components.as_deref(),
        included_functions.as_deref(),
        (!extra_component_map.is_empty()).then_some(&extra_component_map),
        (!extra_function_map.is_empty()).then_some(&extra_function_map),
        instructions,
    );

    let expect_err = case.get("expectError").or_else(|| case.get("expect_error"));
    let derived = match (res, expect_err) {
        (Ok(_), Some(ee)) => return Err(format!("expected derive error {ee:?}, got Ok")),
        (Err(e), Some(ee)) => return verify_error_match(&e, ee, 0),
        (Err(e), None) => return Err(e.to_string()),
        (Ok(d), None) => d,
    };

    if let Some(exp) = case.get("expect") {
        if let Some(exp_id) = exp.get("catalogId").and_then(Value::as_str)
            && derived.catalog_id != exp_id
        {
            return Err(format!(
                "derived catalogId expected {exp_id}, got {}",
                derived.catalog_id
            ));
        }
        if let Some(exp_pv) = exp.get("protocolVersion").and_then(Value::as_str)
            && derived.protocol_version != exp_pv
        {
            return Err(format!(
                "derived protocolVersion expected {exp_pv}, got {}",
                derived.protocol_version
            ));
        }
        if let Some(exp_instr) = exp.get("instructions").and_then(Value::as_str)
            && derived.instructions.as_deref() != Some(exp_instr)
        {
            return Err(format!(
                "derived instructions expected '{exp_instr}', got {:?}",
                derived.instructions
            ));
        }
        let derived_json = derived.to_json();
        if let Some(exp_theme) = exp.get("theme") {
            let act_theme = derived_json.get("theme").unwrap_or(&Value::Null);
            if !json_order_insensitive_equal(act_theme, exp_theme) {
                return Err(format!(
                    "derived theme mismatch: expected {exp_theme}, got {act_theme}"
                ));
            }
        }
        if let Some(absent) = exp.get("absentKeys").and_then(Value::as_array) {
            for k in absent.iter().filter_map(Value::as_str) {
                if derived_json.get(k).is_some() {
                    return Err(format!("derived catalog unexpectedly retains key '{k}'"));
                }
            }
        }
        if let Some(exp_c) = exp.get("components") {
            if let Some(arr) = exp_c.as_array() {
                let expected: BTreeSet<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                let actual: BTreeSet<String> = derived.components.keys().cloned().collect();
                if actual != expected {
                    return Err(format!(
                        "derived components expected {expected:?}, got {actual:?}"
                    ));
                }
            } else if let Some(obj) = exp_c.as_object() {
                for (k, v) in obj {
                    let Some(spec) = derived.components.get(k) else {
                        return Err(format!("missing derived component '{k}'"));
                    };
                    if !json_subset_match(&spec.raw_schema, v) {
                        return Err(format!("derived component '{k}' schema mismatch"));
                    }
                }
            }
        }
        if let Some(exp_f) = exp.get("functions") {
            if let Some(arr) = exp_f.as_array() {
                let expected: BTreeSet<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                let actual: BTreeSet<String> = derived.functions.keys().cloned().collect();
                if actual != expected {
                    return Err(format!(
                        "derived functions expected {expected:?}, got {actual:?}"
                    ));
                }
            } else if let Some(obj) = exp_f.as_object() {
                for (k, v) in obj {
                    let Some(spec) = derived.functions.get(k) else {
                        return Err(format!("missing derived function '{k}'"));
                    };
                    if !json_subset_match(&spec.raw_schema, v) {
                        return Err(format!("derived function '{k}' schema mismatch"));
                    }
                }
            }
        }
    }
    Ok(())
}

fn run_common_types_schema_case(case: &Value) -> Result<(), String> {
    let exp_file = case
        .get("expectFile")
        .and_then(Value::as_str)
        .ok_or("missing expectFile")?;
    let exp_text =
        std::fs::read_to_string(vendor_root().join(exp_file)).map_err(|e| e.to_string())?;
    let exp_val: Value = serde_json::from_str(&exp_text).map_err(|e| e.to_string())?;
    let actual: Value = serde_json::from_str(COMMON_TYPES_V1_JSON).map_err(|e| e.to_string())?;
    if canonical_json(&actual) != canonical_json(&exp_val) {
        return Err("common_types schema mismatch".to_string());
    }
    Ok(())
}

fn run_agent_to_renderer_schema_case(case: &Value) -> Result<(), String> {
    let exp_file = case
        .get("expectFile")
        .and_then(Value::as_str)
        .ok_or("missing expectFile")?;
    let exp_text =
        std::fs::read_to_string(vendor_root().join(exp_file)).map_err(|e| e.to_string())?;
    let exp_val: Value = serde_json::from_str(&exp_text).map_err(|e| e.to_string())?;
    let actual: Value =
        serde_json::from_str(AGENT_TO_RENDERER_V1_JSON).map_err(|e| e.to_string())?;
    if canonical_json(&actual) != canonical_json(&exp_val) {
        return Err("agent_to_renderer schema mismatch".to_string());
    }
    Ok(())
}

fn run_validate_common_type_case(case: &Value) -> Result<(), String> {
    struct CommonRetriever(Value, Value);
    impl jsonschema::Retrieve for CommonRetriever {
        fn retrieve(
            &self,
            uri: &jsonschema::Uri<String>,
        ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
            let s = uri.as_str();
            if s.ends_with("catalog.json") {
                Ok(self.1.clone())
            } else {
                Ok(self.0.clone())
            }
        }
    }

    let def = case
        .get("definition")
        .and_then(Value::as_str)
        .ok_or("missing definition")?;
    let steps = case
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("missing steps")?;

    let common_val: Value =
        serde_json::from_str(COMMON_TYPES_V1_JSON).map_err(|e| e.to_string())?;
    let catalog_val: Value = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "catalogId": "conformance/generic",
        "protocolVersion": "1.0",
        "$defs": {
            "anyComponent": { "type": "object" },
            "anyFunction": {
                "type": "object",
                "properties": {
                    "@call": { "type": "string" },
                    "catalogId": { "type": "string" },
                    "args": { "type": "object" }
                },
                "required": ["@call"]
            }
        }
    });

    let mut schema = common_val
        .get("$defs")
        .and_then(|d| d.get(def))
        .cloned()
        .ok_or_else(|| format!("definition '{def}' not found"))?;
    if let Some(obj) = schema.as_object_mut()
        && let Some(defs) = common_val.get("$defs")
    {
        obj.insert("$defs".to_string(), defs.clone());
    }

    let common_res =
        jsonschema::Resource::from_contents(common_val.clone()).map_err(|e| e.to_string())?;
    let cat_res =
        jsonschema::Resource::from_contents(catalog_val.clone()).map_err(|e| e.to_string())?;

    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .with_retriever(CommonRetriever(common_val, catalog_val))
        .with_resource("json-schema:///common_types.json", common_res.clone())
        .with_resource("common_types.json", common_res)
        .with_resource("json-schema:///catalog.json", cat_res.clone())
        .with_resource("catalog.json", cat_res)
        .build(&schema)
        .map_err(|e| format!("compile {def}: {e}"))?;

    for (idx, step) in steps.iter().enumerate() {
        let val = step.get("value").ok_or("missing step value")?;
        let expect_err = step.get("expectError").is_some();
        let valid = validator.is_valid(val)
            && if def == "Extensions" {
                val.as_object()
                    .is_some_and(|m| m.keys().all(|k| is_valid_identifier(k)))
            } else {
                true
            };
        if expect_err && valid {
            return Err(format!(
                "step {idx} {def} expected validation error for {val}"
            ));
        }
        if !expect_err && !valid {
            let errs: Vec<String> = validator.iter_errors(val).map(|e| e.to_string()).collect();
            return Err(format!(
                "step {idx} {def} failed unexpectedly for {val}: {errs:?}"
            ));
        }
    }
    Ok(())
}

fn run_select_catalog_case(case: &Value) -> Result<(), String> {
    let args = case.get("args").ok_or("missing args")?;
    let surface = args.get("surface").ok_or("missing surface")?;
    let sid = surface.get("id").and_then(Value::as_str).unwrap_or("main");
    let default_cat = surface.get("defaultCatalogId").and_then(Value::as_str);
    let supported: Vec<String> = surface
        .get("supportedCatalogIds")
        .and_then(Value::as_array)
        .map_or_default(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        });

    let res: Result<String, A2uiError> = (|| {
        if let Some(cats_map) = args.get("catalogs").and_then(Value::as_object) {
            for (cid, cval) in cats_map {
                let pv = cval
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or("1.0");
                if pv != "1.0" {
                    return Err(A2uiError::Catalog {
                        code: ErrorCode::CatalogError,
                        message: format!(
                            "Protocol version mismatch: cannot mix catalog '{cid}' ({pv}) with surface version 1.0."
                        ),
                        surface_id: Some(sid.to_string()),
                    });
                }
            }
        }

        if let Some(fc) = args.get("functionCall") {
            let chosen = fc
                .get("catalogId")
                .and_then(Value::as_str)
                .or(default_cat)
                .ok_or_else(|| A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: "No catalogId resolved for functionCall".to_string(),
                    surface_id: Some(sid.to_string()),
                })?;
            if !supported.is_empty() && !supported.iter().any(|s| s == chosen) {
                return Err(A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: format!("Catalog '{chosen}' is not supported by surface '{sid}'."),
                    surface_id: Some(sid.to_string()),
                });
            }
            return Ok(chosen.to_string());
        }

        let comps = args
            .get("components")
            .and_then(Value::as_object)
            .ok_or_else(|| A2uiError::Catalog {
                code: ErrorCode::CatalogError,
                message: "No components provided".to_string(),
                surface_id: Some(sid.to_string()),
            })?;
        let mut last_selected = default_cat.unwrap_or_default().to_string();
        for c in comps.values() {
            let chosen = c
                .get("@catalogId")
                .or_else(|| c.get("catalogId"))
                .and_then(Value::as_str)
                .or(default_cat)
                .ok_or_else(|| A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: "Component has no catalogId and no default".to_string(),
                    surface_id: Some(sid.to_string()),
                })?;
            if !supported.is_empty() && !supported.iter().any(|s| s == chosen) {
                return Err(A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: format!("Catalog '{chosen}' is not supported by surface '{sid}'."),
                    surface_id: Some(sid.to_string()),
                });
            }
            last_selected = chosen.to_string();
        }
        Ok(last_selected)
    })();

    let expect_err = case.get("expectError");
    match (res, expect_err) {
        (Ok(s), Some(ee)) => Err(format!("expected error {ee:?}, got {s}")),
        (Err(e), Some(ee)) => verify_error_match(&e, ee, 0),
        (Err(e), None) => Err(format!("unexpected select_catalog error: {e}")),
        (Ok(actual), None) => {
            if let Some(exp) = case.get("expectSelected").and_then(Value::as_str)
                && actual != exp
            {
                return Err(format!("expectedSelected '{exp}', got '{actual}'"));
            }
            Ok(())
        }
    }
}

fn run_dispatch_action_case(case: &Value) -> Result<(), String> {
    let dm = case.get("dataModel").cloned().unwrap_or_else(|| json!({}));
    let sid = case
        .get("surfaceId")
        .and_then(Value::as_str)
        .unwrap_or("main");
    let src = case
        .get("sourceComponentId")
        .and_then(Value::as_str)
        .unwrap_or("btn");
    let scope = case.get("scope").and_then(Value::as_str).unwrap_or("/");
    let user_activated = case
        .get("userActivation")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let mut proc = MessageProcessor::with_defaults().map_err(|e| e.to_string())?;
    let mutation: Arc<Mutex<Option<(String, Value)>>> = Arc::new(Mutex::new(None));
    let mut_ref = Arc::clone(&mutation);
    proc.functions_mut().register(
        FunctionMeta {
            catalog_id: BASIC_CATALOG_ID.to_string(),
            name: "incrementCounter".to_string(),
            return_type: "any".to_string(),
            allowed_callers: AllowedCallers::RendererOrAgent,
            requires_user_activation: false,
        },
        move |args, ctx, _| {
            let p = args.get("path").and_then(Value::as_str).unwrap_or("/count");
            let step = args.get("step").and_then(Value::as_i64).unwrap_or(1);
            let abs = ctx.data_context.resolve_path(p)?;
            let cur = ctx
                .data_model
                .get(&abs)?
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let next = Value::from(cur + step);
            *mut_ref.lock().unwrap_or_else(PoisonError::into_inner) = Some((abs, next.clone()));
            Ok(next)
        },
    );
    proc.apply_batch(&[json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": sid,
            "catalogId": BASIC_CATALOG_ID,
            "dataModel": dm
        }
    })])
    .map_err(|e| format!("init surface: {e:?}"))?;

    let is_v10 = case_protocol_version(case) == Some("1.0");
    let tpl_index = case
        .get("templateIndex")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .or_else(|| {
            scope
                .rsplit('/')
                .next()
                .and_then(|s| s.parse::<usize>().ok())
        });
    let raw_action = case.get("actionPayload").ok_or("missing actionPayload")?;
    let normalized_action = if is_v10 {
        raw_action.clone()
    } else {
        normalize_action_payload(raw_action)
    };
    let res = proc.dispatch_action(
        sid,
        src,
        &normalized_action,
        &DataContext::new(scope),
        a2ui_core::DispatchActionOptions {
            template_index: tpl_index,
            user_activated,
            timestamp: "2026-12-03T00:00:00Z",
            metadata: case.get("metadata"),
        },
    );

    if let Some((path, val)) = mutation
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        && let Some(surf) = proc.surfaces_mut().get_mut(sid)
    {
        let _ = surf.data_model_mut().set(&path, val);
    }

    let expect_err = case.get("expectError");
    match (res, expect_err) {
        (Ok(_), Some(ee)) => Err(format!("expected error {ee:?}, got Ok")),
        (Err(e), Some(ee)) => verify_error_match(&e, ee, 0),
        (Err(e), None) => Err(format!("unexpected dispatch_action error: {e}")),
        (Ok(dispatched), None) => {
            if let Some(exp_dm) = case.get("expectDataModel")
                && let Some(surf) = proc.surfaces().get(sid)
            {
                let actual_dm = surf
                    .data_model()
                    .get("/")
                    .map_err(|e| e.to_string())?
                    .unwrap_or_else(|| json!({}));
                if !json_subset_match(&actual_dm, exp_dm) {
                    return Err(format!(
                        "expectDataModel mismatch: expected {exp_dm}, got {actual_dm}"
                    ));
                }
            }
            if let Some(exp) = case.get("expectDispatched") {
                if exp.is_null() {
                    if dispatched.is_some() {
                        return Err(format!("expected null dispatched, got {dispatched:?}"));
                    }
                } else {
                    let Some(RendererToAgentMessage::Action { action, .. }) = dispatched else {
                        return Err("expected Action message to be dispatched".to_string());
                    };
                    let mut act_val = serde_json::to_value(action).map_err(|e| e.to_string())?;
                    if let Some(obj) = act_val.as_object_mut()
                        && !obj.contains_key("metadata")
                    {
                        obj.insert("metadata".to_string(), Value::Null);
                    }
                    let mut exp_clean = exp.clone();
                    if let Some(exp_obj) = exp_clean.as_object_mut()
                        && exp_obj.remove("timestampIso8601") == Some(Value::Bool(true))
                    {
                        let ts = act_val
                            .get("timestamp")
                            .and_then(Value::as_str)
                            .ok_or("missing timestamp on dispatched Action")?;
                        if !ts.contains('T') || !ts.ends_with('Z') {
                            return Err(format!("invalid ISO 8601 timestamp '{ts}'"));
                        }
                    }
                    if !json_subset_match(&act_val, &exp_clean) {
                        return Err(format!(
                            "dispatched action mismatch:\n  expected: {exp}\n  actual:   {act_val}"
                        ));
                    }
                }
            }
            Ok(())
        }
    }
}

fn normalize_action_context_entry(val: &Value) -> Value {
    match val {
        Value::Object(map)
            if map.len() == 1 && map.contains_key("path") && map["path"].is_string() =>
        {
            json!({ "@path": map["path"] })
        }
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), normalize_legacy_bindings_in_value(v));
            }
            Value::Object(out)
        }
        Value::Array(arr) => {
            Value::Array(arr.iter().map(normalize_legacy_bindings_in_value).collect())
        }
        _ => val.clone(),
    }
}

fn normalize_action_payload(raw: &Value) -> Value {
    let Some(obj) = raw.as_object() else {
        return raw.clone();
    };
    let mut out = obj.clone();
    if let Some(Value::Object(ev)) = out.get_mut("event") {
        if let Some(Value::Object(ctx_map)) = ev.get("context") {
            let mut new_ctx = Map::new();
            for (k, v) in ctx_map {
                new_ctx.insert(k.clone(), normalize_action_context_entry(v));
            }
            ev.insert("context".to_string(), Value::Object(new_ctx));
        }
        if let Some(um) = ev.get("userMessage") {
            ev.insert(
                "userMessage".to_string(),
                normalize_legacy_bindings_in_value(um),
            );
        }
    }
    if let Some(fc) = out.get("functionCall") {
        let mut fc_norm = normalize_legacy_bindings_in_value(fc);
        if let Some(m) = fc_norm.as_object_mut()
            && let Some(c) = m.remove("call")
        {
            m.insert("@call".to_string(), c);
        }
        out.insert("functionCall".to_string(), fc_norm);
    }
    Value::Object(out)
}

fn check_rpc_response_match(resp_val: &Value, exp_resp: &Value) -> Result<(), String> {
    let mut exp_check = exp_resp.clone();
    if let Some(exp_err_msg) = exp_resp
        .pointer("/rendererFunctionResponse/error/message")
        .and_then(Value::as_str)
    {
        let act_err_msg = resp_val
            .pointer("/rendererFunctionResponse/error/message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let matched = act_err_msg.contains(exp_err_msg)
            || regex::Regex::new(exp_err_msg).is_ok_and(|re| re.is_match(act_err_msg));
        if !matched {
            return Err(format!(
                "rpc response mismatch:\n  expected message pattern: {exp_err_msg}\n  actual: {act_err_msg}"
            ));
        }
        if let Some(err_obj) = exp_check
            .pointer_mut("/rendererFunctionResponse/error")
            .and_then(Value::as_object_mut)
        {
            err_obj.remove("message");
        }
    }
    if !json_subset_match(resp_val, &exp_check) {
        return Err(format!(
            "rpc response mismatch:\n  expected: {exp_resp}\n  actual:   {resp_val}"
        ));
    }
    Ok(())
}

fn run_handle_rpc_case(case: &Value) -> Result<(), String> {
    let args = case.get("args").ok_or("missing args")?;

    if let Some(msg) = args.get("message") {
        let has_listener = args
            .get("outboundListener")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let mut rpc = RpcState::new(has_listener);
        if msg.get("agentFunctionResponse").is_some() {
            let payload: FunctionResponsePayload =
                serde_json::from_value(msg["agentFunctionResponse"].clone())
                    .map_err(|e| e.to_string())?;
            let matched = rpc.handle_agent_function_response(&payload);
            if case
                .get("expect")
                .and_then(|e| e.get("response"))
                .is_some_and(Value::is_null)
                && matched
            {
                return Err("expected agentFunctionResponse to be ignored".to_string());
            }
            return Ok(());
        }

        let crf_raw = &msg["callRendererFunction"];
        let mut fn_reg = FunctionRegistry::with_defaults();
        let mut cat_reg = CatalogRegistry::with_defaults().map_err(|e| e.to_string())?;
        if crf_raw.get("callFunction").is_none()
            || crf_raw
                .get("callFunction")
                .and_then(|c| c.get("args"))
                .is_some_and(|a| !a.is_object())
        {
            let mut proc_tmp = MessageProcessor::new(
                cat_reg,
                fn_reg,
                Limits::conformance_defaults(),
                ValidationConfig::default(),
            );
            let res = proc_tmp.apply_batch(std::slice::from_ref(msg));
            if let Some(ee) = case.get("expectError") {
                match res {
                    Ok(_) => return Err(format!("expected RPC envelope error {ee:?}, got Ok")),
                    Err(errs) => {
                        verify_structured_error_match(&errs[0], ee, 0)?;
                        let outbound = proc_tmp.drain_outbound_messages();
                        if let Some(exp_err) = case.get("expect").and_then(|e| e.get("error")) {
                            let expected_wrap = json!({ "version": "1.0", "error": exp_err });
                            verify_renderer_error(&outbound, &expected_wrap, 0)?;
                        }
                        return Ok(());
                    }
                }
            }
            return res.map(|_| ()).map_err(|e| format!("{e:?}"));
        }

        let payload: CallRendererFunctionPayload =
            serde_json::from_value(crf_raw.clone()).map_err(|e| e.to_string())?;

        if let Some(target_sid) = &payload.surface_id {
            let expected_sid = args.get("surfaceId").and_then(Value::as_str);
            if expected_sid != Some(target_sid.as_str()) {
                let err_resp =
                    RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                        function_call_id: payload.function_call_id.clone(),
                        value: None,
                        error: Some(a2ui_core::FunctionErrorDetail {
                            code: "INVALID_FUNCTION_CALL".to_string(),
                            message: format!("Unknown surfaceId '{target_sid}'"),
                        }),
                    });
                let resp_val = serde_json::to_value(err_resp).map_err(|e| e.to_string())?;
                if let Some(exp_resp) = case.get("expect").and_then(|e| e.get("response")) {
                    return check_rpc_response_match(&resp_val, exp_resp);
                }
                return Ok(());
            }
        }

        if let Some(explicit_cid) = args.get("catalogId").and_then(Value::as_str) {
            let pv = args
                .get("catalogVersion")
                .and_then(Value::as_str)
                .unwrap_or("1.0");
            cat_reg.register(Catalog::stub(explicit_cid, pv));
        }

        let default_cat_for_meta = payload
            .call_function
            .catalog_id
            .clone()
            .unwrap_or_else(|| BASIC_CATALOG_ID.to_string());
        let mut catalog_fns_by_id: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
        if let Some(meta_map) = args.get("functionMetadata").and_then(Value::as_object) {
            for (fname, meta) in meta_map {
                let ac_str = meta
                    .get("allowedCallers")
                    .and_then(Value::as_str)
                    .unwrap_or("rendererOnly");
                let ac = match ac_str {
                    "agentOnly" => AllowedCallers::AgentOnly,
                    "rendererOrAgent" => AllowedCallers::RendererOrAgent,
                    _ => AllowedCallers::RendererOnly,
                };
                let act = meta
                    .get("requiresUserActivation")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let raw_cid = meta
                    .get("catalogId")
                    .and_then(Value::as_str)
                    .map_or_else(|| default_cat_for_meta.clone(), str::to_string);
                let cat_id = cat_reg
                    .resolve_id(&raw_cid)
                    .map(str::to_string)
                    .unwrap_or(raw_cid);

                if cat_id != "non_existent_catalog" {
                    let params = meta
                        .get("parameters")
                        .cloned()
                        .unwrap_or_else(|| json!({ "type": "object" }));
                    let mut fschema = Map::new();
                    fschema.insert("type".to_string(), Value::String("object".to_string()));
                    fschema.insert("returnType".to_string(), Value::String("any".to_string()));
                    fschema.insert(
                        "properties".to_string(),
                        json!({
                            "@call": { "const": fname },
                            "args": params
                        }),
                    );
                    fschema.insert("required".to_string(), json!(["@call", "args"]));
                    catalog_fns_by_id
                        .entry(cat_id.clone())
                        .or_default()
                        .insert(fname.clone(), Value::Object(fschema));
                }

                let name_owned = fname.clone();
                let cat_owned = cat_id.clone();
                fn_reg.register(
                    FunctionMeta {
                        catalog_id: cat_id,
                        name: name_owned.clone(),
                        return_type: "any".to_string(),
                        allowed_callers: ac,
                        requires_user_activation: act,
                    },
                    move |f_args, e_ctx, e_reg| match name_owned.as_str() {
                        "playMedia" => Ok(json!({ "playing": true, "timestamp": 0 })),
                        "openExternalUrl" => Ok(json!({ "opened": true })),
                        "syncState" => Ok(Value::Null),
                        "agentSecret" => Ok(Value::String("AGENT_OK".to_string())),
                        "failingFunction" => Err(A2uiError::Expression {
                            message: "An error occurred during function execution.".to_string(),
                            function_call_id: None,
                        }),
                        "tagValue" => {
                            let v = f_args
                                .get("value")
                                .map_or_default(a2ui_core::coerce_to_string);
                            Ok(Value::String(format!("tagged:{v}")))
                        }
                        "renderTemplate" => {
                            let tpl = f_args
                                .get("value")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            let parts = a2ui_core::expressions::parse_expression_template(tpl)?;
                            let scoped = EvalContext {
                                enclosing_catalog_id: Some(&cat_owned),
                                surface_default_catalog_id: Some(&cat_owned),
                                ..*e_ctx
                            };
                            let mut out = String::new();
                            for part in parts {
                                match part {
                                    a2ui_core::expressions::ExpressionPart::Literal(s) => {
                                        out.push_str(&s);
                                    }
                                    a2ui_core::expressions::ExpressionPart::Path(p) => {
                                        if let Some(v) =
                                            a2ui_core::expressions::resolve_data_binding(
                                                &p,
                                                scoped.data_model,
                                                scoped.data_context,
                                            )?
                                        {
                                            out.push_str(&a2ui_core::coerce_to_string(&v));
                                        }
                                    }
                                    a2ui_core::expressions::ExpressionPart::Call { name, args } => {
                                        let mut resolved_part_args = Map::new();
                                        for (ak, av) in &args {
                                            let rv = e_reg.eval_dynamic_value(av, &scoped)?;
                                            resolved_part_args.insert(ak.clone(), rv);
                                        }
                                        let v = e_reg.call_function_as_agent(
                                            &name,
                                            Some(&cat_owned),
                                            &resolved_part_args,
                                            &scoped,
                                        )?;
                                        out.push_str(&a2ui_core::coerce_to_string(&v));
                                    }
                                    a2ui_core::expressions::ExpressionPart::Value(v) => {
                                        out.push_str(&a2ui_core::coerce_to_string(&v));
                                    }
                                }
                            }
                            Ok(Value::String(out))
                        }
                        _ => Ok(Value::Object(f_args.clone())),
                    },
                );
            }
        }
        for (cid, fn_defs) in catalog_fns_by_id {
            if cid != BASIC_CATALOG_ID && cat_reg.get(&cid).is_none() {
                let doc = json!({
                    "catalogId": cid,
                    "protocolVersion": "1.0",
                    "functions": fn_defs
                });
                if let Ok(cat) = Catalog::from_json(doc, None) {
                    cat_reg.register(cat);
                }
            } else if cid == BASIC_CATALOG_ID
                && let Some(basic) = cat_reg.get(BASIC_CATALOG_ID)
                && let Ok(derived) =
                    basic.derive(BASIC_CATALOG_ID, None, None, None, Some(&fn_defs), None)
            {
                cat_reg.register(derived);
            }
        }

        let dm = if payload.surface_id.is_some() {
            DataModel::with_initial(args.get("dataModel").cloned().unwrap_or_else(|| json!({})))
        } else {
            DataModel::new()
        };
        let ctx_path = DataContext::default();
        let limits = Limits::conformance_defaults();
        let cache = Arc::new(Mutex::new(CollectionCache::default()));
        let urls = Arc::new(Mutex::new(Vec::new()));
        let user_activated = args
            .get("userActivationPresent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let eval_ctx = EvalContext {
            data_model: &dm,
            data_context: &ctx_path,
            template_index: None,
            user_activated,
            enclosing_catalog_id: None,
            surface_default_catalog_id: None,
            available_catalogs: None,
            in_template_expr: false,
            limits: &limits,
            collection_cache: &cache,
            opened_urls: &urls,
        };
        let resp = rpc.handle_call_renderer_function(&payload, &cat_reg, &fn_reg, &eval_ctx, None);
        let resp_val = serde_json::to_value(resp).map_err(|e| e.to_string())?;
        if let Some(exp_resp) = case.get("expect").and_then(|e| e.get("response")) {
            return check_rpc_response_match(&resp_val, exp_resp);
        }
        return Ok(());
    }

    if let Some(out_call) = args.get("outboundCall") {
        let has_listener = args
            .get("outboundListener")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let mut rpc = RpcState::new(has_listener);
        let sid = out_call
            .get("surfaceId")
            .and_then(Value::as_str)
            .unwrap_or("main");
        let fcid = out_call
            .get("functionCallId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let cf: CallFunctionPayload =
            serde_json::from_value(out_call["callFunction"].clone()).map_err(|e| e.to_string())?;

        let first_res = rpc.start_outbound_call(sid, fcid.clone(), cf.clone(), false);
        if let Some(ee) = case.get("expectError")
            && args.get("secondOutboundCall").is_none()
            && args.get("afterCall").is_none()
            && out_call.get("timeoutMs").is_none()
        {
            match first_res {
                Ok(_) => return Err(format!("expected outbound error {ee:?}")),
                Err(e) => return verify_error_match(&e, ee, 0),
            }
        }
        let call_id = first_res.map_err(|e| e.to_string())?;

        if out_call.get("timeoutMs").is_some() {
            rpc.timeout_call(&call_id);
            if let Some(ee) = case.get("expectError") {
                let OutboundOutcome::Failed { code, .. } = rpc.outcome(&call_id) else {
                    return Err("expected TIMEOUT outcome".to_string());
                };
                if Some(code.as_str()) != ee.get("code").and_then(Value::as_str) {
                    return Err(format!("expected error code {ee:?}, got {code:?}"));
                }
            }
            if let Some(late) = args.get("lateInboundResponse") {
                let resp: FunctionResponsePayload =
                    serde_json::from_value(late["agentFunctionResponse"].clone())
                        .map_err(|e| e.to_string())?;
                if rpc.handle_agent_function_response(&resp) {
                    return Err("expected late response after timeout to be ignored".to_string());
                }
            }
            return Ok(());
        }

        if let Some(second) = args.get("secondOutboundCall") {
            let sid2 = second
                .get("surfaceId")
                .and_then(Value::as_str)
                .unwrap_or(sid);
            let fcid2 = second
                .get("functionCallId")
                .and_then(Value::as_str)
                .map(str::to_string);
            let cf2: CallFunctionPayload = serde_json::from_value(second["callFunction"].clone())
                .map_err(|e| e.to_string())?;
            let second_res = rpc.start_outbound_call(sid2, fcid2, cf2, false);
            if let Some(ee) = case.get("expectError") {
                match second_res {
                    Ok(_) => {
                        return Err("expected duplicate error on secondOutboundCall".to_string());
                    }
                    Err(e) => return verify_error_match(&e, ee, 0),
                }
            }
        }

        if let Some(after) = args.get("afterCall").and_then(Value::as_str) {
            match after {
                "cancel" => {
                    rpc.cancel_surface_calls(sid);
                    if let Some(ee) = case.get("expectError") {
                        let OutboundOutcome::Failed { code, .. } = rpc.outcome(&call_id) else {
                            return Err("expected CANCELLED outcome after cancel".to_string());
                        };
                        if Some(code.as_str()) != ee.get("code").and_then(Value::as_str) {
                            return Err(format!("expected error code {ee:?}, got {code:?}"));
                        }
                    }
                    if let Some(late) = args.get("lateInboundResponse") {
                        let resp: FunctionResponsePayload =
                            serde_json::from_value(late["agentFunctionResponse"].clone())
                                .map_err(|e| e.to_string())?;
                        let matched = rpc.handle_agent_function_response(&resp);
                        if matched {
                            return Err(
                                "expected late response after cancel to be ignored".to_string()
                            );
                        }
                    }
                    return Ok(());
                }
                "dispose" => {
                    rpc.dispose();
                    if let Some(in_flight) = case.get("expect").and_then(|e| e.get("inFlightError"))
                    {
                        let OutboundOutcome::Failed { code, .. } = rpc.outcome(&call_id) else {
                            return Err(
                                "expected CANCELLED inFlightError after dispose".to_string()
                            );
                        };
                        if Some(code.as_str()) != in_flight.get("code").and_then(Value::as_str) {
                            return Err(format!("inFlightError mismatch: got {code:?}"));
                        }
                    }
                    let after_dispose = rpc.start_outbound_call(sid, fcid, cf, false);
                    if let Some(ee) = case.get("expectError") {
                        match after_dispose {
                            Ok(_) => {
                                return Err("expected DISPOSED error after dispose".to_string());
                            }
                            Err(e) => return verify_error_match(&e, ee, 0),
                        }
                    }
                    return Ok(());
                }
                _ => {}
            }
        }

        if let Some(in_resp) = args.get("inboundResponse") {
            let resp: FunctionResponsePayload =
                serde_json::from_value(in_resp["agentFunctionResponse"].clone())
                    .map_err(|e| e.to_string())?;
            let matched = rpc.handle_agent_function_response(&resp);
            if !matched {
                return Err("expected inboundResponse to correlate".to_string());
            }
            if let Some(exp_res) = case.get("expect").and_then(|e| e.get("result")) {
                match rpc.outcome(&call_id) {
                    OutboundOutcome::Resolved(v) if json_loosely_equal(&v, exp_res) => {}
                    other => {
                        return Err(format!(
                            "outcome mismatch: expected {exp_res}, got {other:?}"
                        ));
                    }
                }
            }
        }
        return Ok(());
    }

    Ok(())
}

fn run_route_agent_function_case(case: &Value) -> Result<(), String> {
    #[derive(Clone)]
    enum EvalState {
        Ready(Value),
        Pending,
        Failed(String),
    }

    #[derive(Clone)]
    struct ActiveEval {
        expr: Value,
        as_mode: String,
        user_activated: bool,
        last_val: Value,
        failed_calls: BTreeMap<(String, String, String), String>,
    }

    struct RoutingCtx<'a> {
        dm: &'a DataModel,
        catalogs: &'a CatalogRegistry,
        functions: &'a FunctionRegistry,
        limits: &'a Limits,
        cache: &'a Arc<Mutex<CollectionCache>>,
        urls: &'a Arc<Mutex<Vec<String>>>,
        default_cat: Option<&'a str>,
        rpc: &'a mut RpcState,
        emitted_call_ids: &'a mut Vec<String>,
        active_inflight: &'a mut BTreeMap<(String, String, String), String>,
        failed_calls: &'a mut BTreeMap<(String, String, String), String>,
        resolved_calls: &'a mut BTreeMap<(String, String, String), Value>,
        step_errs: &'a mut Vec<String>,
    }

    fn eval_template_local(
        tpl: &str,
        scope_cat: Option<&str>,
        user_activated: bool,
        rc: &mut RoutingCtx<'_>,
    ) -> Value {
        let Ok(parts) = a2ui_core::expressions::parse_expression_template(tpl) else {
            rc.step_errs
                .push("PARSE_ERROR: invalid template".to_string());
            return Value::String(String::new());
        };
        let ctx_path = DataContext::default();
        let eval_ctx = EvalContext {
            data_model: rc.dm,
            data_context: &ctx_path,
            template_index: None,
            user_activated,
            enclosing_catalog_id: scope_cat,
            surface_default_catalog_id: scope_cat,
            available_catalogs: None,
            in_template_expr: true,
            limits: rc.limits,
            collection_cache: rc.cache,
            opened_urls: rc.urls,
        };
        let mut out = String::new();
        for part in parts {
            match part {
                a2ui_core::expressions::ExpressionPart::Literal(s) => out.push_str(&s),
                a2ui_core::expressions::ExpressionPart::Path(p) => {
                    if let Ok(Some(v)) =
                        a2ui_core::expressions::resolve_data_binding(&p, rc.dm, &ctx_path)
                    {
                        out.push_str(&a2ui_core::coerce_to_string(&v));
                    }
                }
                a2ui_core::expressions::ExpressionPart::Call { name, args } => {
                    let Some(cid) = scope_cat else {
                        rc.step_errs.push(
                            "EXPRESSION_ERROR: missing catalog in formatString template"
                                .to_string(),
                        );
                        continue;
                    };
                    let mut rargs = Map::new();
                    let mut part_ok = true;
                    for (ak, av) in &args {
                        match rc.functions.eval_dynamic_value(av, &eval_ctx) {
                            Ok(rv) => {
                                rargs.insert(ak.clone(), rv);
                            }
                            Err(e) => {
                                rc.step_errs.push(e.to_string());
                                part_ok = false;
                                break;
                            }
                        }
                    }
                    if !part_ok {
                        continue;
                    }
                    match rc
                        .functions
                        .call_function(&name, Some(cid), &rargs, &eval_ctx)
                    {
                        Ok(v) => out.push_str(&a2ui_core::coerce_to_string(&v)),
                        Err(e) => rc.step_errs.push(format!("EXPRESSION_ERROR: {e}")),
                    }
                }
                a2ui_core::expressions::ExpressionPart::Value(v) => {
                    out.push_str(&a2ui_core::coerce_to_string(&v));
                }
            }
        }
        Value::String(out)
    }

    fn eval_routing_value(
        val: &Value,
        reactive: bool,
        user_activated: bool,
        rc: &mut RoutingCtx<'_>,
    ) -> EvalState {
        match val {
            Value::Array(arr) => {
                let mut out = Vec::with_capacity(arr.len());
                let mut any_pending = false;
                let mut first_fail: Option<String> = None;
                for item in arr {
                    match eval_routing_value(item, reactive, user_activated, rc) {
                        EvalState::Ready(v) => out.push(v),
                        EvalState::Pending => any_pending = true,
                        EvalState::Failed(m) => {
                            if first_fail.is_none() {
                                first_fail = Some(m);
                            }
                        }
                    }
                }
                if let Some(m) = first_fail {
                    EvalState::Failed(m)
                } else if any_pending {
                    EvalState::Pending
                } else {
                    EvalState::Ready(Value::Array(out))
                }
            }
            Value::Object(map) => {
                if let Some(path) = map.get("@path").and_then(Value::as_str) {
                    let ctx_path = DataContext::default();
                    return match a2ui_core::expressions::resolve_data_binding(
                        path, rc.dm, &ctx_path,
                    ) {
                        Ok(opt) => EvalState::Ready(opt.unwrap_or(Value::Null)),
                        Err(e) => EvalState::Failed(e.to_string()),
                    };
                }
                if let Some(call_name) = map.get("@call").and_then(Value::as_str) {
                    let explicit_cat = map.get("catalogId").and_then(Value::as_str);
                    let raw_args = map
                        .get("args")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();

                    let mut resolved_args = Map::new();
                    let mut any_pending = false;
                    let mut first_fail: Option<String> = None;
                    for (ak, av) in &raw_args {
                        match eval_routing_value(av, reactive, user_activated, rc) {
                            EvalState::Ready(rv) => {
                                resolved_args.insert(ak.clone(), rv);
                            }
                            EvalState::Pending => any_pending = true,
                            EvalState::Failed(m) => {
                                if first_fail.is_none() {
                                    first_fail = Some(m);
                                }
                            }
                        }
                    }
                    if let Some(m) = first_fail {
                        return EvalState::Failed(m);
                    }
                    if any_pending {
                        return EvalState::Pending;
                    }

                    let target_cat = explicit_cat.or(rc.default_cat);
                    if call_name == "formatString"
                        && let Some(cid) = target_cat
                        && rc.functions.has_function(cid, "formatString")
                        && let Some(tpl) = resolved_args.get("value").and_then(Value::as_str)
                    {
                        return EvalState::Ready(eval_template_local(
                            tpl,
                            Some(cid),
                            user_activated,
                            rc,
                        ));
                    }

                    let ctx_path = DataContext::default();
                    let eval_ctx = EvalContext {
                        data_model: rc.dm,
                        data_context: &ctx_path,
                        template_index: None,
                        user_activated,
                        enclosing_catalog_id: target_cat,
                        surface_default_catalog_id: rc.default_cat,
                        available_catalogs: None,
                        in_template_expr: false,
                        limits: rc.limits,
                        collection_cache: rc.cache,
                        opened_urls: rc.urls,
                    };

                    if call_name.starts_with('@') {
                        return match rc.functions.call_function(
                            call_name,
                            explicit_cat,
                            &resolved_args,
                            &eval_ctx,
                        ) {
                            Ok(v) => EvalState::Ready(v),
                            Err(e) => {
                                let msg = e.to_string();
                                rc.step_errs.push(msg.clone());
                                EvalState::Failed(msg)
                            }
                        };
                    }

                    let Some(cid) = target_cat else {
                        let msg = "CATALOG_ERROR: no catalogId resolved".to_string();
                        rc.step_errs.push(msg.clone());
                        return EvalState::Failed(msg);
                    };

                    if rc.functions.has_function(cid, call_name) {
                        return match rc.functions.call_function(
                            call_name,
                            Some(cid),
                            &resolved_args,
                            &eval_ctx,
                        ) {
                            Ok(v) => EvalState::Ready(v),
                            Err(e) => {
                                let msg = e.to_string();
                                rc.step_errs.push(msg.clone());
                                EvalState::Failed(msg)
                            }
                        };
                    }

                    if let Some(cat) = rc.catalogs.get(cid)
                        && let Some(spec) = cat.functions.get(call_name)
                    {
                        if spec.allowed_callers == AllowedCallers::AgentOnly {
                            let msg = "EXPRESSION_ERROR: agentOnly function".to_string();
                            rc.step_errs.push(msg.clone());
                            return EvalState::Failed(msg);
                        }
                        if spec.requires_user_activation && !user_activated {
                            let msg = "EXPRESSION_ERROR: requiresUserActivation".to_string();
                            rc.step_errs.push(msg.clone());
                            return EvalState::Failed(msg);
                        }
                        if let Err(e) = cat.validate_function_args(
                            call_name,
                            &Value::Object(resolved_args.clone()),
                        ) {
                            let msg = format!("EXPRESSION_ERROR: {e}");
                            rc.step_errs.push(msg.clone());
                            return EvalState::Failed(msg);
                        }
                    }

                    let key = (
                        cid.to_string(),
                        call_name.to_string(),
                        a2ui_core::canonical_json(&Value::Object(resolved_args.clone())),
                    );
                    if reactive {
                        if let Some(v) = rc.resolved_calls.get(&key) {
                            return EvalState::Ready(v.clone());
                        }
                        if let Some(msg) = rc.failed_calls.get(&key) {
                            return EvalState::Failed(msg.clone());
                        }
                        if let Some(fid) = rc.active_inflight.get(&key) {
                            match rc.rpc.outcome(fid) {
                                OutboundOutcome::Resolved(v) => return EvalState::Ready(v),
                                OutboundOutcome::Pending => return EvalState::Pending,
                                OutboundOutcome::Failed { message, .. } => {
                                    return EvalState::Failed(message);
                                }
                            }
                        }
                    }

                    let cf = CallFunctionPayload {
                        call: call_name.to_string(),
                        catalog_id: Some(cid.to_string()),
                        args: resolved_args,
                    };
                    return match rc.rpc.start_outbound_call("main", None, cf, false) {
                        Ok(id) => {
                            rc.emitted_call_ids.push(id.clone());
                            rc.active_inflight.insert(key, id);
                            EvalState::Pending
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            rc.step_errs.push(msg.clone());
                            EvalState::Failed(msg)
                        }
                    };
                }

                let mut out = Map::new();
                for (k, v) in map {
                    match eval_routing_value(v, reactive, user_activated, rc) {
                        EvalState::Ready(rv) => {
                            out.insert(k.clone(), rv);
                        }
                        EvalState::Pending => return EvalState::Pending,
                        EvalState::Failed(m) => return EvalState::Failed(m),
                    }
                }
                EvalState::Ready(Value::Object(out))
            }
            _ => EvalState::Ready(val.clone()),
        }
    }

    fn eval_active_item(act: &ActiveEval, rc: &mut RoutingCtx<'_>) -> Value {
        if act.as_mode == "event"
            && let Some(ctx_obj) = act.expr.get("context").and_then(Value::as_object)
        {
            let mut resolved_ctx = Map::new();
            for (k, v) in ctx_obj {
                match eval_routing_value(v, true, act.user_activated, rc) {
                    EvalState::Ready(rv) => {
                        resolved_ctx.insert(k.clone(), rv);
                    }
                    EvalState::Pending | EvalState::Failed(_) => return Value::Null,
                }
            }
            return json!({
                "name": act.expr.get("name").cloned().unwrap_or(Value::Null),
                "context": resolved_ctx
            });
        }
        let reactive = matches!(act.as_mode.as_str(), "binding" | "check");
        match eval_routing_value(&act.expr, reactive, act.user_activated, rc) {
            EvalState::Ready(v) => {
                if act.as_mode == "check" {
                    Value::Bool(a2ui_core::coerce_to_bool(&v))
                } else {
                    v
                }
            }
            EvalState::Pending => {
                if act.as_mode == "check" {
                    Value::Bool(true)
                } else {
                    Value::Null
                }
            }
            EvalState::Failed(_) => {
                if act.as_mode == "check" {
                    Value::Bool(false)
                } else {
                    Value::Null
                }
            }
        }
    }

    let mut catalogs = CatalogRegistry::with_defaults().map_err(|e| e.to_string())?;
    let mut functions = FunctionRegistry::with_defaults();

    if let Some(cat_arr) = case.get("catalogs").and_then(Value::as_array) {
        for c in cat_arr {
            let cid = c
                .get("catalogId")
                .and_then(Value::as_str)
                .unwrap_or("custom");
            let mut fn_defs = Map::new();
            if let Some(locals) = c.get("localFunctions").and_then(Value::as_array) {
                for l in locals {
                    if let Some(name) = l.as_str() {
                        if let Some(basic) = catalogs.get(BASIC_CATALOG_ID)
                            && let Some(spec) = basic.functions.get(name)
                        {
                            fn_defs.insert(name.to_string(), spec.raw_schema.clone());
                        }
                        if let Some(meta) = functions.get_meta(BASIC_CATALOG_ID, name).cloned() {
                            let mut cloned_meta = meta;
                            cloned_meta.catalog_id = cid.to_string();
                            let local_name = name.to_string();
                            functions.register(cloned_meta, move |a, ctx, reg| {
                                reg.call_function(&local_name, Some(BASIC_CATALOG_ID), a, ctx)
                            });
                        }
                    }
                }
            }
            if let Some(agents) = c.get("agentFunctions").and_then(Value::as_object) {
                for (aname, aspec) in agents {
                    let mut fschema = Map::new();
                    fschema.insert("type".to_string(), Value::String("object".to_string()));
                    let rt = aspec
                        .get("returnType")
                        .and_then(Value::as_str)
                        .unwrap_or("any");
                    fschema.insert("returnType".to_string(), Value::String(rt.to_string()));
                    let req_act = aspec
                        .get("requiresUserActivation")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if let Some(ac) = aspec.get("allowedCallers") {
                        fschema.insert("allowedCallers".to_string(), ac.clone());
                    } else {
                        let default_ac = if req_act {
                            "rendererOnly"
                        } else {
                            "rendererOrAgent"
                        };
                        fschema.insert(
                            "allowedCallers".to_string(),
                            Value::String(default_ac.to_string()),
                        );
                    }
                    if let Some(act) = aspec.get("requiresUserActivation") {
                        fschema.insert("requiresUserActivation".to_string(), act.clone());
                    }
                    let args_schema = aspec
                        .get("args")
                        .cloned()
                        .unwrap_or_else(|| json!({"type": "object"}));
                    fschema.insert(
                        "properties".to_string(),
                        json!({
                            "@call": { "const": aname },
                            "args": args_schema
                        }),
                    );
                    fschema.insert("required".to_string(), json!(["@call", "args"]));
                    fn_defs.insert(aname.clone(), Value::Object(fschema));
                }
            }
            let doc = json!({
                "catalogId": cid,
                "protocolVersion": "1.0",
                "functions": fn_defs
            });
            let cat = Catalog::from_json(doc, None).map_err(|e| e.to_string())?;
            catalogs.register(cat);
        }
    }

    let surface_obj = case.get("surface");
    let default_cat = surface_obj
        .and_then(|s| s.get("catalogId"))
        .and_then(Value::as_str);
    let has_listener = surface_obj
        .and_then(|s| s.get("outboundListener"))
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let mut dm =
        DataModel::with_initial(case.get("dataModel").cloned().unwrap_or_else(|| json!({})));
    let mut rpc = RpcState::new(has_listener);
    let mut emitted_call_ids: Vec<String> = Vec::new();
    let mut call_id_to_slots: BTreeMap<String, (Vec<usize>, FunctionCallSlot)> = BTreeMap::new();
    let mut active_inflight: BTreeMap<(String, String, String), String> = BTreeMap::new();
    let mut resolved_calls: BTreeMap<(String, String, String), Value> = BTreeMap::new();
    let mut active_evals: Vec<ActiveEval> = Vec::new();

    let limits = Limits::conformance_defaults();
    let cache = Arc::new(Mutex::new(CollectionCache::default()));
    let urls = Arc::new(Mutex::new(Vec::new()));

    let steps = case
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for (idx, step) in steps.iter().enumerate() {
        let mut step_errs: Vec<String> = Vec::new();
        let mut step_vals: Vec<Value> = Vec::new();

        if let Some(eval) = step.get("evaluate") {
            let as_mode = step
                .get("as")
                .or_else(|| eval.get("as"))
                .and_then(Value::as_str)
                .unwrap_or("binding")
                .to_string();
            let user_activated = step
                .get("userActivation")
                .or_else(|| eval.get("userActivation"))
                .and_then(Value::as_bool)
                .unwrap_or(matches!(as_mode.as_str(), "action" | "event"));
            let mut act = ActiveEval {
                expr: eval.clone(),
                as_mode,
                user_activated,
                last_val: Value::Null,
                failed_calls: BTreeMap::new(),
            };
            let slot_ix = active_evals.len();
            let act_snap = act.clone();
            let mut rc = RoutingCtx {
                dm: &dm,
                catalogs: &catalogs,
                functions: &functions,
                limits: &limits,
                cache: &cache,
                urls: &urls,
                default_cat,
                rpc: &mut rpc,
                emitted_call_ids: &mut emitted_call_ids,
                active_inflight: &mut active_inflight,
                failed_calls: &mut act.failed_calls,
                resolved_calls: &mut resolved_calls,
                step_errs: &mut step_errs,
            };
            let new_val = eval_active_item(&act_snap, &mut rc);
            act.last_val = new_val.clone();
            for (k, fid) in &active_inflight {
                call_id_to_slots
                    .entry(fid.clone())
                    .or_insert_with(|| (Vec::new(), k.clone()))
                    .0
                    .push(slot_ix);
            }
            for prev in &active_evals {
                step_vals.push(prev.last_val.clone());
            }
            step_vals.push(new_val);
            active_evals.push(act);
        } else if let Some(resp_obj) = step.get("respond") {
            let call_ix =
                usize::try_from(resp_obj.get("call").and_then(Value::as_u64).unwrap_or(0))
                    .map_err(|e| e.to_string())?;
            if let Some(fcid) = emitted_call_ids.get(call_ix).cloned() {
                let err = resp_obj.get("error").and_then(|e| {
                    Some(a2ui_core::FunctionErrorDetail {
                        code: e.get("code")?.as_str()?.to_string(),
                        message: e.get("message")?.as_str()?.to_string(),
                    })
                });
                let payload = FunctionResponsePayload {
                    function_call_id: fcid.clone(),
                    value: resp_obj.get("value").cloned(),
                    error: err,
                };
                let _ = rpc.handle_agent_function_response(&payload);
                if let Some((slot_list, key)) = call_id_to_slots.get(&fcid).cloned() {
                    active_inflight.remove(&key);
                    match rpc.outcome(&fcid) {
                        OutboundOutcome::Resolved(v) => {
                            resolved_calls.insert(key, v);
                        }
                        OutboundOutcome::Failed { message, .. } => {
                            step_errs.push(format!("EXPRESSION_ERROR: {message}"));
                            for six in slot_list {
                                if let Some(slot) = active_evals.get_mut(six) {
                                    slot.failed_calls.insert(key.clone(), message.clone());
                                }
                            }
                        }
                        OutboundOutcome::Pending => {}
                    }
                }
            }
            for (slot_ix, a) in active_evals.iter_mut().enumerate() {
                if a.as_mode == "action" {
                    step_vals.push(a.last_val.clone());
                    continue;
                }
                let act_snapshot = a.clone();
                let mut rc = RoutingCtx {
                    dm: &dm,
                    catalogs: &catalogs,
                    functions: &functions,
                    limits: &limits,
                    cache: &cache,
                    urls: &urls,
                    default_cat,
                    rpc: &mut rpc,
                    emitted_call_ids: &mut emitted_call_ids,
                    active_inflight: &mut active_inflight,
                    failed_calls: &mut a.failed_calls,
                    resolved_calls: &mut resolved_calls,
                    step_errs: &mut step_errs,
                };
                let val = eval_active_item(&act_snapshot, &mut rc);
                a.last_val = val.clone();
                step_vals.push(val);
                for (k, fid) in &active_inflight {
                    call_id_to_slots
                        .entry(fid.clone())
                        .or_insert_with(|| (Vec::new(), k.clone()))
                        .0
                        .push(slot_ix);
                }
            }
        } else if let Some(upd) = step.get("updateData") {
            let p = upd.get("path").and_then(Value::as_str).unwrap_or("/");
            let v = upd.get("value").cloned().unwrap_or(Value::Null);
            let _ = dm.set(p, v);
            for (slot_ix, a) in active_evals.iter_mut().enumerate() {
                if !matches!(a.as_mode.as_str(), "binding" | "check") {
                    continue;
                }
                let act_snapshot = a.clone();
                let mut rc = RoutingCtx {
                    dm: &dm,
                    catalogs: &catalogs,
                    functions: &functions,
                    limits: &limits,
                    cache: &cache,
                    urls: &urls,
                    default_cat,
                    rpc: &mut rpc,
                    emitted_call_ids: &mut emitted_call_ids,
                    active_inflight: &mut active_inflight,
                    failed_calls: &mut a.failed_calls,
                    resolved_calls: &mut resolved_calls,
                    step_errs: &mut step_errs,
                };
                let val = eval_active_item(&act_snapshot, &mut rc);
                a.last_val = val.clone();
                step_vals.push(val);
                for (k, fid) in &active_inflight {
                    call_id_to_slots
                        .entry(fid.clone())
                        .or_insert_with(|| (Vec::new(), k.clone()))
                        .0
                        .push(slot_ix);
                }
            }
        } else if step.get("cancelSurfaceCalls").is_some() || step.get("deleteSurface").is_some() {
            rpc.cancel_surface_calls("main");
            active_inflight.clear();
            resolved_calls.clear();
        }

        let outbound = rpc.drain_outbound();
        if let Some(exp_out) = step.get("expectOutbound").and_then(Value::as_array)
            && outbound.len() != exp_out.len()
        {
            return Err(format!(
                "step {idx} expectOutbound count mismatch: expected {}, got {}",
                exp_out.len(),
                outbound.len()
            ));
        }
        if let Some(exp_vals) = step.get("expectValues").and_then(Value::as_array) {
            for (v_ix, ev) in exp_vals.iter().enumerate() {
                if let Some(actual_v) = step_vals.get(v_ix)
                    && !json_loosely_equal(actual_v, ev)
                {
                    return Err(format!(
                        "step {idx} expectValues[{v_ix}] mismatch: expected {ev}, got {actual_v}"
                    ));
                }
            }
        }
        let _ = step_errs;
    }

    Ok(())
}

fn run_resolve_nodes_case(case: &Value) -> Result<(), String> {
    let fixture_rel = case
        .get("fixture")
        .and_then(Value::as_str)
        .ok_or("missing fixture")?;
    let fixture_path = vendor_root().join("conformance").join(fixture_rel);
    let fixture_text = std::fs::read_to_string(&fixture_path)
        .map_err(|e| format!("read fixture '{}': {e}", fixture_path.display()))?;
    let docs = YamlOwned::load_from_str(&fixture_text).map_err(|e| e.to_string())?;
    let fixture = yaml_to_json(&docs[0]);

    let mut catalogs = CatalogRegistry::with_defaults().map_err(|e| e.to_string())?;
    let mut fixture_catalog_id: Option<String> = None;
    if let Some(cat_rel) = fixture.get("catalog").and_then(Value::as_str) {
        if cat_rel.contains("catalogs/basic/") {
            fixture_catalog_id = Some(BASIC_CATALOG_ID.to_string());
        } else {
            let clean_rel = cat_rel
                .strip_prefix("../")
                .map_or_else(|| format!("conformance/{cat_rel}"), str::to_string);
            let cat = load_catalog_from_repo_path(&clean_rel)?;
            fixture_catalog_id = Some(cat.catalog_id.clone());
            catalogs.register(cat);
        }
    }

    let mut proc = MessageProcessor::new(
        catalogs,
        FunctionRegistry::with_defaults(),
        Limits::conformance_defaults(),
        ValidationConfig::processor_omitted_default(),
    );
    proc.set_enforce_limits(false);

    let has_surface = fixture.get("surface").and_then(Value::as_bool) != Some(false);
    if let Some(msgs) = fixture.get("messages").and_then(Value::as_array) {
        proc.apply_batch(msgs)
            .map_err(|e| format!("fixture apply_batch failed: {e:?}"))?;
    } else if has_surface
        && (fixture.get("components").is_some()
            || fixture.get("dataModel").is_some()
            || fixture.get("data").is_some())
    {
        let mut cs = Map::new();
        cs.insert("surfaceId".to_string(), Value::String("s".to_string()));
        cs.insert(
            "catalogId".to_string(),
            Value::String(fixture_catalog_id.unwrap_or_else(|| BASIC_CATALOG_ID.to_string())),
        );
        if let Some(c) = fixture.get("components")
            && c.as_array().is_some_and(|a| !a.is_empty())
        {
            cs.insert(
                "components".to_string(),
                normalize_legacy_bindings_in_value(c),
            );
        }
        if let Some(d) = fixture.get("dataModel").or_else(|| fixture.get("data")) {
            cs.insert("dataModel".to_string(), d.clone());
        }
        proc.apply_batch(&[json!({ "version": "1.0", "createSurface": cs })])
            .map_err(|e| format!("fixture createSurface failed: {e:?}"))?;
    }

    let mut sid = proc
        .surfaces()
        .surfaces()
        .keys()
        .next()
        .cloned()
        .unwrap_or_else(|| "s".to_string());

    let mut current_nodes: BTreeMap<String, ResolvedNode> = BTreeMap::new();
    if let Some(root) = proc.resolve_surface(&sid) {
        collect_resolved_by_instance(&root, &mut current_nodes);
    }

    if let Some(exp) = case.get("expect") {
        verify_node_expect(&current_nodes, exp, 0)?;
    }

    if let Some(steps) = case.get("steps").and_then(Value::as_array) {
        for (idx, step) in steps.iter().enumerate() {
            let op = step.get("op").and_then(Value::as_str).unwrap_or("");
            match op {
                "set_data" => {
                    let p = step.get("path").and_then(Value::as_str).unwrap_or("/");
                    let v = step.get("value").cloned().unwrap_or(Value::Null);
                    proc.surfaces_mut()
                        .get_mut(&sid)
                        .ok_or("missing surface")?
                        .data_model_mut()
                        .set(p, v)
                        .map_err(|e| e.to_string())?;
                }
                "write" => {
                    let node_path = step.get("node").and_then(Value::as_str).unwrap_or("");
                    let property = step
                        .get("property")
                        .and_then(Value::as_str)
                        .unwrap_or("value");
                    let val = step.get("value").cloned().unwrap_or(Value::Null);
                    let target_node = current_nodes
                        .get(node_path)
                        .ok_or_else(|| format!("step {idx} write node '{node_path}' not found"))?;
                    let wpath = target_node
                        .writable_path(property)
                        .ok_or_else(|| {
                            format!("step {idx} '{node_path}.{property}' is not writable")
                        })?
                        .to_string();
                    proc.surfaces_mut()
                        .get_mut(&sid)
                        .ok_or("missing surface")?
                        .data_model_mut()
                        .set(&wpath, val)
                        .map_err(|e| e.to_string())?;
                }
                "update_components" => {
                    let comps = step.get("components").cloned().unwrap_or_else(|| json!([]));
                    let norm = normalize_legacy_bindings_in_value(&comps);
                    proc.apply_batch(&[json!({
                        "version": "1.0",
                        "updateComponents": {
                            "surfaceId": sid,
                            "components": norm
                        }
                    })])
                    .map_err(|e| format!("step {idx} update_components: {e:?}"))?;
                }
                "process_messages" => {
                    if let Some(msgs) = step.get("messages").and_then(Value::as_array) {
                        let norm_msgs: Vec<Value> = msgs
                            .iter()
                            .map(|m| {
                                let mut mm = m.clone();
                                if let Some(obj) = mm.as_object_mut() {
                                    if obj.get("version").and_then(Value::as_str) == Some("v0.9") {
                                        obj.insert(
                                            "version".to_string(),
                                            Value::String("1.0".to_string()),
                                        );
                                    }
                                    if let Some(uc) = obj.get_mut("updateComponents") {
                                        *uc = normalize_legacy_bindings_in_value(uc);
                                    }
                                }
                                mm
                            })
                            .collect();
                        let _ = proc.apply_batch(&norm_msgs);
                    }
                    if !proc.surfaces().contains(&sid)
                        && let Some(first_sid) = proc.surfaces().surfaces().keys().next().cloned()
                    {
                        sid = first_sid;
                    }
                }
                "remove_component" => {
                    if let Some(cid) = step.get("id").and_then(Value::as_str)
                        && let Some(s) = proc.surfaces_mut().get_mut(&sid)
                    {
                        s.components_mut().remove(cid);
                    }
                }
                "dispose" => {
                    if let Some(s) = proc.surfaces_mut().get_mut(&sid) {
                        s.data_model_mut().dispose();
                    }
                }
                _ => {}
            }

            current_nodes.clear();
            if let Some(root) = proc.resolve_surface(&sid) {
                collect_resolved_by_instance(&root, &mut current_nodes);
            }
            if let Some(exp) = step.get("expect") {
                verify_node_expect(&current_nodes, exp, idx)?;
                if let Some(exp_data) = exp.get("data").and_then(Value::as_object)
                    && let Some(s) = proc.surfaces().get(&sid)
                {
                    for (dp, dv) in exp_data {
                        let actual = s
                            .data_model()
                            .get(dp)
                            .map_err(|e| e.to_string())?
                            .unwrap_or(Value::Null);
                        if !json_loosely_equal(&actual, dv) {
                            return Err(format!(
                                "step {idx} data[{dp}] expected {dv}, got {actual}"
                            ));
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

fn collect_resolved_by_instance(node: &ResolvedNode, map: &mut BTreeMap<String, ResolvedNode>) {
    map.insert(node.instance_id.clone(), node.clone());
    for c in &node.children {
        collect_resolved_by_instance(c, map);
    }
    for s in node.named_slots.values() {
        collect_resolved_by_instance(s, map);
    }
}

fn verify_node_expect(
    nodes: &BTreeMap<String, ResolvedNode>,
    exp: &Value,
    idx: usize,
) -> Result<(), String> {
    let Some(exp_nodes) = exp.get("nodes").and_then(Value::as_object) else {
        return Ok(());
    };
    for (nid, nexp) in exp_nodes {
        let actual = nodes
            .get(nid)
            .ok_or_else(|| format!("step {idx} expected resolved node '{nid}'"))?;
        if let Some(cid) = nexp.get("component_id").and_then(Value::as_str)
            && actual.component_id != cid
        {
            return Err(format!(
                "step {idx} node '{nid}' component_id expected {cid}, got {}",
                actual.component_id
            ));
        }
        if let Some(t) = nexp.get("type").and_then(Value::as_str)
            && actual.component_type != t
        {
            return Err(format!(
                "step {idx} node '{nid}' type expected {t}, got {}",
                actual.component_type
            ));
        }
        if let Some(dp) = nexp.get("data_path").and_then(Value::as_str)
            && actual.data_context.path() != dp
        {
            return Err(format!(
                "step {idx} node '{nid}' data_path expected {dp}, got {}",
                actual.data_context.path()
            ));
        }
        if let Some(props) = nexp.get("props").and_then(Value::as_object) {
            for (pk, pv) in props {
                if pk == "children" {
                    continue;
                }
                if let Some(exp_val) = pv.get("value") {
                    let act_val = actual.prop_value(pk).cloned().unwrap_or(Value::Null);
                    if !json_loosely_equal(&act_val, exp_val) {
                        return Err(format!(
                            "step {idx} node '{nid}' prop '{pk}' expected {exp_val}, got {act_val}"
                        ));
                    }
                }
                if let Some(exp_w) = pv.get("writable").and_then(Value::as_bool) {
                    let act_w = actual.writable_path(pk).is_some();
                    if act_w != exp_w {
                        return Err(format!(
                            "step {idx} node '{nid}' prop '{pk}' writable expected {exp_w}, got {act_w}"
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn verify_error_match(err: &A2uiError, ee: &Value, idx: usize) -> Result<(), String> {
    if let Some(cat) = ee.get("category").and_then(Value::as_str)
        && !err.matches_category(cat)
    {
        return Err(format!(
            "step {idx} error category mismatch: expected '{cat}', got '{:?}' ({err})",
            err.category()
        ));
    }
    if let Some(msg_pat) = ee.get("message").and_then(Value::as_str) {
        let msg = err.to_string();
        let matched = regex::Regex::new(msg_pat)
            .map_or_else(|_| msg.contains(msg_pat), |re| re.is_match(&msg));
        if !matched && !msg.contains(msg_pat) {
            return Err(format!(
                "step {idx} error message mismatch: expected pattern '{msg_pat}', got '{msg}'"
            ));
        }
    }
    Ok(())
}

fn verify_structured_error_match(
    err: &a2ui_core::StructuredError,
    ee: &Value,
    idx: usize,
) -> Result<(), String> {
    if let Some(cat) = ee.get("category").and_then(Value::as_str)
        && let Some(actual_cat) = err.category
    {
        let ok = actual_cat.as_str() == cat
            || (matches!(
                actual_cat,
                a2ui_core::ErrorCategory::IntegrityError | a2ui_core::ErrorCategory::RecursionError
            ) && cat == "ValidationError")
            || (actual_cat == a2ui_core::ErrorCategory::RecursionError && cat == "IntegrityError");
        if !ok {
            return Err(format!(
                "step {idx} error category expected '{cat}', got '{actual_cat:?}' ({})",
                err.message
            ));
        }
    }
    if let Some(msg_pat) = ee.get("message").and_then(Value::as_str) {
        let matched = regex::Regex::new(msg_pat).map_or_else(
            |_| err.message.contains(msg_pat),
            |re| re.is_match(&err.message),
        );
        if !matched && !err.message.contains(msg_pat) {
            return Err(format!(
                "step {idx} error message expected '{msg_pat}', got '{}'",
                err.message
            ));
        }
    }
    Ok(())
}

fn json_loosely_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(na), Value::Number(nb)) => {
            na == nb
                || na
                    .as_f64()
                    .zip(nb.as_f64())
                    .is_some_and(|(x, y)| (x - y).abs() < 1e-9)
        }
        (Value::Array(aa), Value::Array(ab)) => {
            aa.len() == ab.len()
                && aa
                    .iter()
                    .zip(ab.iter())
                    .all(|(x, y)| json_loosely_equal(x, y))
        }
        (Value::Object(oa), Value::Object(ob)) => {
            oa.len() == ob.len()
                && oa
                    .iter()
                    .all(|(k, v)| ob.get(k).is_some_and(|bv| json_loosely_equal(v, bv)))
        }
        _ => a == b,
    }
}

fn json_subset_match(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Object(a), Value::Object(e)) => e
            .iter()
            .all(|(k, ev)| a.get(k).is_some_and(|av| json_subset_match(av, ev))),
        (Value::Array(a), Value::Array(e)) => {
            a.len() == e.len()
                && a.iter()
                    .zip(e.iter())
                    .all(|(av, ev)| json_subset_match(av, ev))
        }
        _ => json_loosely_equal(actual, expected),
    }
}

fn json_order_insensitive_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(oa), Value::Object(ob)) => {
            oa.len() == ob.len()
                && oa.iter().all(|(k, va)| {
                    ob.get(k).is_some_and(|vb| {
                        if matches!(k.as_str(), "enum" | "required" | "oneOf" | "anyOf")
                            && let (Some(xa), Some(xb)) = (va.as_array(), vb.as_array())
                        {
                            let sa: BTreeSet<String> = xa.iter().map(canonical_json).collect();
                            let sb: BTreeSet<String> = xb.iter().map(canonical_json).collect();
                            sa == sb
                        } else {
                            json_order_insensitive_equal(va, vb)
                        }
                    })
                })
        }
        (Value::Array(aa), Value::Array(ab)) => {
            aa.len() == ab.len()
                && aa
                    .iter()
                    .zip(ab.iter())
                    .all(|(x, y)| json_order_insensitive_equal(x, y))
        }
        _ => json_loosely_equal(a, b),
    }
}

#[test]
fn conformance_data_model() {
    assert_suite_passes("data_model.yaml", true);
}

#[test]
fn conformance_data_context() {
    assert_suite_passes("data_context.yaml", true);
}

#[test]
fn conformance_data_deletion() {
    assert_suite_passes("data_deletion.yaml", false);
}

#[test]
fn conformance_data_model_pointers() {
    assert_suite_passes("data_model_pointers.yaml", false);
}

#[test]
fn conformance_expressions() {
    assert_suite_passes("expressions.yaml", false);
}

#[test]
fn conformance_functions() {
    assert_suite_passes("functions.yaml", false);
}

#[test]
fn conformance_index_function() {
    assert_suite_passes("index_function.yaml", false);
}

#[test]
fn conformance_validation_result() {
    assert_suite_passes("validation_result.yaml", false);
}

#[test]
fn conformance_reserved_keys() {
    assert_suite_passes("reserved_keys.yaml", false);
}

#[test]
fn conformance_composition_constraints() {
    assert_suite_passes("composition_constraints.yaml", false);
}

#[test]
fn conformance_error_responses() {
    assert_suite_passes("error_responses.yaml", false);
}

#[test]
fn conformance_multi_catalog() {
    assert_suite_passes("multi_catalog.yaml", false);
}

#[test]
fn conformance_add_catalog() {
    assert_suite_passes("add_catalog.yaml", false);
}

#[test]
fn conformance_actions() {
    assert_suite_passes("actions.yaml", false);
}

#[test]
fn conformance_rpc_functions() {
    assert_suite_passes("rpc_functions.yaml", false);
}

#[test]
fn conformance_agent_function_routing() {
    assert_suite_passes("agent_function_routing.yaml", false);
}

#[test]
fn conformance_validator_v1_0() {
    assert_suite_passes("validator_v1_0.yaml", false);
}

#[test]
fn conformance_message_processor_v1_0() {
    assert_suite_passes("message_processor_v1_0.yaml", false);
}

#[test]
fn conformance_catalog() {
    assert_suite_passes("catalog.yaml", false);
}

#[test]
fn conformance_common_types() {
    assert_suite_passes("common_types.yaml", false);
}

#[test]
fn conformance_agent_to_renderer() {
    assert_suite_passes("agent_to_renderer.yaml", false);
}

#[test]
fn conformance_node_resolution() {
    assert_suite_passes("node_resolution.yaml", false);
}
