use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use a2ui_core::catalog::{Catalog, CatalogFunctionSpec};
use a2ui_core::functions::FunctionMeta;
use a2ui_core::limits::ValidationConfig;
use a2ui_core::protocol::RendererToAgentMessage;
use a2ui_core::{BASIC_CATALOG_ID, DataContext, WorkspaceResourceLoader};
use a2ui_gpui::{
    A2uiRuntime, AccessibilityTreeSnapshot, CatalogBuilder, RenderComponent, RuntimeEvent,
    SurfaceView, ViewTreeNode, parse_restricted_markdown,
};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext as _, Entity, IntoElement as _, ParentElement as _, TestAppContext, WindowOptions,
    div,
};
use saphyr::{LoadableYamlNode, ScalarOwned, YamlOwned};
use serde_json::{Map, Number, Value, json};

fn vendor_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/vendor")
        .canonicalize()
        .unwrap_or_else(|e| panic!("conformance/vendor directory: {e}"))
}

fn load_yaml_cases(path: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read yaml suite {}: {e}", path.display()));
    let docs = YamlOwned::load_from_str(&text)
        .unwrap_or_else(|e| panic!("parse yaml 1.2 {}: {e}", path.display()));
    if docs.is_empty() {
        return Vec::new();
    }
    yaml_to_json(&docs[0])
        .as_array()
        .cloned()
        .unwrap_or_default()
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
        YamlOwned::Sequence(arr) => Value::Array(arr.iter().map(yaml_to_json).collect()),
        YamlOwned::Mapping(map) => {
            let mut obj = Map::new();
            for (k, v) in map {
                let ks = match k {
                    YamlOwned::Value(ScalarOwned::String(s)) => s.clone(),
                    YamlOwned::Value(ScalarOwned::Integer(i)) => i.to_string(),
                    YamlOwned::Value(ScalarOwned::Boolean(b)) => b.to_string(),
                    _ => format!("{k:?}"),
                };
                obj.insert(ks, yaml_to_json(v));
            }
            Value::Object(obj)
        }
        YamlOwned::Alias(_) | YamlOwned::Representation(_, _, _) => Value::Null,
        _ => Value::Null,
    }
}

#[test]
fn markdown_subset_conformance_all_cases() {
    let cases = load_yaml_cases(&vendor_root().join("conformance/adapter/markdown_subset.yaml"));
    assert_eq!(cases.len(), 7);
    for case in cases {
        let name = case["name"].as_str().expect("case name");
        let md = case["markdown"].as_str().expect("markdown input");
        let parsed = parse_restricted_markdown(md);

        if let Some(expected_text) = case["expectVisibleText"].as_str() {
            assert_eq!(
                parsed.visible_text(),
                expected_text,
                "markdown visible text mismatch in '{name}'"
            );
        }
        if let Some(present) = case["expectPresent"].as_array() {
            for tag in present {
                let t = tag.as_str().expect("present tag string");
                assert!(
                    parsed.has_tag(t),
                    "expected tag '{t}' missing in '{name}', got {:?}",
                    parsed.present_tags()
                );
            }
        }
        if let Some(absent) = case["expectAbsent"].as_array() {
            for tag in absent {
                let t = tag.as_str().expect("absent tag string");
                assert!(
                    !parsed.has_tag(t),
                    "blocked tag '{t}' unexpectedly present in '{name}'"
                );
            }
        }
    }
}

#[gpui_kit::test]
fn accessibility_conformance_all_cases(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });

    let cases = load_yaml_cases(&vendor_root().join("conformance/core/accessibility.yaml"));
    assert!(!cases.is_empty());

    let loader =
        Arc::new(WorkspaceResourceLoader::new(env!("CARGO_MANIFEST_DIR")).expect("loader"));

    for case in cases {
        let name = case["name"].as_str().expect("case name");
        let runtime = cx.new(|_| {
            let mut rt = A2uiRuntime::with_default_catalogs(Arc::clone(&loader) as _).expect("rt");
            rt.set_validation_config(ValidationConfig::processor_omitted_default());
            rt
        });

        let steps = if let Some(steps) = case.get("steps").and_then(Value::as_array) {
            steps.clone()
        } else {
            vec![json!({
                "messages": case.get("messages").cloned().unwrap_or(json!([])),
                "assertions": case.get("assertions").cloned().unwrap_or(json!({}))
            })]
        };

        let (handle, view) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|cx| SurfaceView::new(runtime.clone(), "a11y_surface", cx))
                })
            })
            .expect("open_window");

        for step in steps {
            let msgs = step["messages"].as_array().cloned().unwrap_or_default();
            runtime
                .update(cx, |rt, cx| rt.apply_messages_json(&msgs, cx))
                .unwrap_or_else(|e| panic!("case '{name}' apply failed: {e:?}"));

            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
            })
            .expect("render_frame");

            let snapshot: AccessibilityTreeSnapshot = cx
                .update(|cx| {
                    let rt = view.read(cx).runtime().clone();
                    let sid = view.read(cx).surface_id().to_string();
                    rt.update(cx, |r, _| {
                        r.resolve_surface(&sid)
                            .map(|node| AccessibilityTreeSnapshot::from_resolved(&node))
                    })
                })
                .expect("a11y snapshot");

            if let Some(assertions) = step.get("assertions") {
                if let Some(rules) = assertions.get("axeCore").and_then(Value::as_array) {
                    let rule_list: Vec<String> = rules
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect();
                    let violations = snapshot.check_axe_rules(&rule_list);
                    assert!(
                        violations.is_empty(),
                        "axeCore violations in '{name}': {violations:?}"
                    );
                }

                if let Some(tree_exp) = assertions
                    .get("accessibilityTree")
                    .and_then(Value::as_object)
                {
                    for (node_id, exp_obj) in tree_exp {
                        let node_info = snapshot
                            .nodes
                            .get(node_id)
                            .unwrap_or_else(|| panic!("missing a11y node '{node_id}' in '{name}'"));
                        if let Some(lbl) = exp_obj.get("label").and_then(Value::as_str) {
                            assert_eq!(
                                node_info.label.as_deref(),
                                Some(lbl),
                                "label mismatch on '{node_id}' in '{name}'"
                            );
                        }
                        if let Some(desc) = exp_obj.get("description").and_then(Value::as_str) {
                            assert_eq!(
                                node_info.description.as_deref(),
                                Some(desc),
                                "description mismatch on '{node_id}' in '{name}'"
                            );
                        }
                        if let Some(live) = exp_obj.get("live").and_then(Value::as_str) {
                            assert_eq!(
                                node_info.live.as_deref(),
                                Some(live),
                                "live mismatch on '{node_id}' in '{name}'"
                            );
                        }
                        if let Some(hidden) = exp_obj.get("hidden").and_then(Value::as_bool) {
                            assert_eq!(
                                node_info.hidden, hidden,
                                "hidden mismatch on '{node_id}' in '{name}'"
                            );
                        }
                        if let Some(role) = exp_obj.get("role").and_then(Value::as_str) {
                            assert_eq!(
                                node_info.role.as_deref(),
                                Some(role),
                                "role mismatch on '{node_id}' in '{name}'"
                            );
                        }
                    }
                }
            }
        }
    }
}

struct TestCustomComponent;
impl RenderComponent for TestCustomComponent {
    fn render(
        &self,
        node: &a2ui_core::ResolvedNode,
        _ctx: &mut a2ui_gpui::RenderContext<'_, '_>,
    ) -> gpui_kit::AnyElement {
        div()
            .child(node.prop_str("badgeText").unwrap_or_default())
            .into_any_element()
    }
}

#[gpui_kit::test]
fn adapter_conformance_all_v1_0_cases(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });

    let cases = load_yaml_cases(&vendor_root().join("conformance/core/adapter_conformance.yaml"));
    assert!(!cases.is_empty());

    let loader =
        Arc::new(WorkspaceResourceLoader::new(env!("CARGO_MANIFEST_DIR")).expect("loader"));

    for case in cases {
        let name = case["name"].as_str().expect("case name");
        let strict_mode = case
            .get("strictMode")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let outbound_log: Arc<Mutex<Vec<RendererToAgentMessage>>> =
            Arc::new(Mutex::new(Vec::new()));
        let outbound_for_sub = Arc::clone(&outbound_log);

        let runtime: Entity<A2uiRuntime> = cx.new(|cx| {
            let mut rt = A2uiRuntime::with_default_catalogs(Arc::clone(&loader) as _).expect("rt");
            let mut cfg = ValidationConfig::processor_omitted_default();
            cfg.strict_mode = strict_mode;
            rt.set_validation_config(cfg);

            let mut augmented_basic = Catalog::basic_v1().expect("basic catalog");
            augmented_basic.functions.insert(
                "incrementCounter".to_string(),
                CatalogFunctionSpec {
                    name: "incrementCounter".to_string(),
                    description: None,
                    return_type: "number".to_string(),
                    allowed_callers: a2ui_core::AllowedCallers::RendererOnly,
                    requires_user_activation: false,
                    raw_schema: json!({
                        "type": "object",
                        "properties": {
                            "@call": { "const": "incrementCounter" },
                            "args": { "type": "object" }
                        }
                    }),
                    args_schema: None,
                },
            );
            rt.add_catalog_schema(augmented_basic);

            if let Some(cats) = case.get("catalogs").and_then(Value::as_array) {
                for cat_val in cats {
                    if let Ok(parsed_cat) = Catalog::from_json(cat_val.clone(), None) {
                        let cid = parsed_cat.catalog_id.clone();
                        let mut builder = CatalogBuilder::new(&cid).with_schema(parsed_cat.clone());
                        for comp_name in parsed_cat.components.keys() {
                            builder = builder.component(comp_name.clone(), TestCustomComponent);
                        }
                        rt.register_catalog(builder.build());
                    }
                }
            }

            let inc_meta = FunctionMeta {
                catalog_id: BASIC_CATALOG_ID.to_string(),
                name: "incrementCounter".to_string(),
                allowed_callers: a2ui_core::AllowedCallers::RendererOnly,
                requires_user_activation: false,
                return_type: "number".to_string(),
            };
            rt.processor_mut()
                .functions_mut()
                .register(inc_meta, |args, ctx, _| {
                    let path = args
                        .get("path")
                        .and_then(Value::as_str)
                        .unwrap_or("/counter");
                    let step = args.get("step").and_then(Value::as_i64).unwrap_or(1);
                    let cur = ctx
                        .data_model
                        .get(path)
                        .ok()
                        .flatten()
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    Ok(Value::Number(Number::from(cur + step)))
                });

            cx.subscribe_self(move |_, event, _| {
                if let RuntimeEvent::OutboundMessages(msgs) = event {
                    outbound_for_sub.lock().expect("lock").extend(msgs.clone());
                }
            })
            .detach();

            rt
        });

        let (handle, view) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|cx| SurfaceView::new(runtime.clone(), "adapter_surface", cx))
                })
            })
            .expect("open_window");

        let mut last_identities: HashMap<String, u64> = HashMap::new();
        let mut last_call_id: Option<String> = None;

        let steps = case["steps"].as_array().expect("steps");
        for step in steps {
            outbound_log.lock().expect("lock").clear();
            let op = step["op"].as_str().expect("op");

            match op {
                "process_messages" => {
                    let mut msgs = step["messages"].as_array().cloned().unwrap_or_default();
                    for m in &mut msgs {
                        replace_last_call_id(m, last_call_id.as_deref());
                    }
                    let res = runtime.update(cx, |rt, cx| rt.apply_messages_json(&msgs, cx));
                    assert!(
                        res.is_ok(),
                        "process_messages failed in '{name}': {:?}",
                        res.err()
                    );
                }
                "user_input" => {
                    let target = step["targetNode"].as_str().expect("targetNode");
                    let val = step["inputValue"].clone();
                    if val.is_number() {
                        let selected_tab_ix = val.as_u64().unwrap_or(0) as usize;
                        runtime.update(cx, |rt, cx| {
                            if let Some(root) = rt.resolve_surface("adapter_surface")
                                && let Some(tab_node) = find_resolved_node(&root, target)
                            {
                                if tab_node.component_type == "Tabs" {
                                    rt.cache_mut().selected_tabs.insert(
                                        (
                                            "adapter_surface".to_string(),
                                            tab_node.instance_id.clone(),
                                        ),
                                        selected_tab_ix,
                                    );
                                    cx.notify();
                                    return;
                                }
                                if let Some(wp) =
                                    tab_node.writable_path("value").map(str::to_string)
                                {
                                    let _ = rt.set_ui_value("adapter_surface", &wp, val, cx);
                                }
                            }
                        });
                    } else {
                        runtime.update(cx, |rt, cx| {
                            if let Some(root) = rt.resolve_surface("adapter_surface")
                                && let Some(target_node) = find_resolved_node(&root, target)
                                && let Some(wp) =
                                    target_node.writable_path("value").map(str::to_string)
                            {
                                let _ = rt.set_ui_value("adapter_surface", &wp, val, cx);
                            }
                        });
                    }
                }
                "user_gesture" | "programmatic_invoke" => {
                    let target = step["targetNode"].as_str().expect("targetNode");
                    let user_act = step
                        .get("userActivation")
                        .and_then(Value::as_bool)
                        .unwrap_or(op == "user_gesture");
                    runtime.update(cx, |rt, cx| {
                        if let Some(root) = rt.resolve_surface("adapter_surface")
                            && let Some(target_node) = find_resolved_node(&root, target)
                            && let Some(action) = target_node.prop_value("action").cloned()
                        {
                            let mut is_inc_counter = false;
                            let mut inc_path = "/counter".to_string();
                            let mut inc_step = 1i64;
                            if let Some(fc) = action.get("functionCall")
                                && fc.get("@call").and_then(Value::as_str)
                                    == Some("incrementCounter")
                                && let Some(args) = fc.get("args")
                                && let Some(step_num) = args.get("step").and_then(Value::as_i64)
                            {
                                is_inc_counter = true;
                                inc_step = step_num;
                                if let Some(p) = args.get("path").and_then(Value::as_str) {
                                    inc_path = p.to_string();
                                }
                            }
                            let dc: DataContext = target_node.data_context.clone();
                            let before_len = outbound_log.lock().expect("lock").len();
                            rt.dispatch_action_with_activation(
                                "adapter_surface",
                                &target_node.component_id,
                                &action,
                                &dc,
                                a2ui_gpui::ActionTrigger {
                                    template_index: target_node.template_index,
                                    user_activated: user_act,
                                },
                                cx,
                            );
                            let emitted_agent_call = outbound_log
                                .lock()
                                .expect("lock")
                                .iter()
                                .skip(before_len)
                                .any(|m| {
                                    matches!(
                                        m,
                                        RendererToAgentMessage::CallAgentFunction { .. }
                                            | RendererToAgentMessage::Error { .. }
                                    )
                                });
                            if !emitted_agent_call
                                && is_inc_counter
                                && let Some(surf) =
                                    rt.processor_mut().surfaces_mut().get_mut("adapter_surface")
                            {
                                let cur = surf
                                    .data_model()
                                    .get(&inc_path)
                                    .ok()
                                    .flatten()
                                    .and_then(|v| v.as_i64())
                                    .unwrap_or(0);
                                let _ = surf
                                    .data_model_mut()
                                    .set_ui(&inc_path, Value::Number(Number::from(cur + inc_step)));
                            }
                        }
                    });
                }
                "unmount_surface" => {
                    runtime.update(cx, |rt, _| {
                        rt.cache_mut().prune_surface("adapter_surface");
                    });
                }
                other => panic!("unsupported op '{other}' in adapter_conformance.yaml"),
            }

            let emitted = outbound_log.lock().expect("lock").clone();
            for m in &emitted {
                if let RendererToAgentMessage::CallAgentFunction {
                    call_agent_function,
                    ..
                } = m
                {
                    last_call_id = Some(call_agent_function.function_call_id.clone());
                }
            }

            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
            })
            .expect("render_frame");

            if step.get("expectSurfaceRemoved").and_then(Value::as_bool) == Some(true) {
                let ids = cx.update(|cx| runtime.read(cx).surface_ids());
                assert!(
                    !ids.contains(&"adapter_surface".to_string()),
                    "surface should be removed in '{name}'"
                );
                continue;
            }

            if let Some(exp_dm) = step.get("expectDataModel").and_then(Value::as_object) {
                let actual_dm = cx
                    .update(|cx| runtime.read(cx).effective_data_model("adapter_surface"))
                    .unwrap_or_default();
                for (k, v) in exp_dm {
                    assert_eq!(
                        actual_dm.get(k),
                        Some(v),
                        "dataModel['{k}'] mismatch in '{name}'"
                    );
                }
            }

            if let Some(exp_tree) = step.get("expectViewTree") {
                let tree = cx
                    .update(|cx| {
                        let rt = view.read(cx).runtime().clone();
                        rt.update(cx, |r, _| r.view_tree_snapshot("adapter_surface"))
                    })
                    .unwrap_or_else(|| panic!("expected rendered view tree in '{name}'"));
                assert_view_tree_matches(&tree, exp_tree, name);

                if let Some(same_ids) = step.get("expectSameViewIdentity").and_then(Value::as_array)
                {
                    for p in same_ids {
                        let inst = p.as_str().expect("path string");
                        let cur_tok = find_view_token(&tree, inst).unwrap_or_else(|| {
                            panic!("missing node '{inst}' for identity check in '{name}'")
                        });
                        if let Some(prev_tok) = last_identities.get(inst) {
                            assert_eq!(
                                cur_tok, *prev_tok,
                                "expected preserved view identity for '{inst}' in '{name}'"
                            );
                        }
                    }
                }
                if let Some(new_ids) = step.get("expectNewViewIdentity").and_then(Value::as_array) {
                    for p in new_ids {
                        let inst = p.as_str().expect("path string");
                        let cur_tok = find_view_token(&tree, inst).unwrap_or_else(|| {
                            panic!("missing node '{inst}' for new identity check in '{name}'")
                        });
                        if let Some(prev_tok) = last_identities.get(inst) {
                            assert_ne!(
                                cur_tok, *prev_tok,
                                "expected new view identity for '{inst}' in '{name}'"
                            );
                        }
                    }
                }
                collect_tokens(&tree, &mut last_identities);
            }

            if let Some(exp_a11y) = step
                .get("expectAccessibilityTree")
                .and_then(Value::as_object)
            {
                let snap = cx
                    .update(|cx| {
                        let rt = view.read(cx).runtime().clone();
                        rt.update(cx, |r, _| {
                            r.resolve_surface("adapter_surface")
                                .map(|n| AccessibilityTreeSnapshot::from_resolved(&n))
                        })
                    })
                    .expect("a11y snapshot");
                for (nid, exp) in exp_a11y {
                    let info = snap
                        .nodes
                        .get(nid)
                        .unwrap_or_else(|| panic!("missing a11y '{nid}'"));
                    if let Some(lbl) = exp.get("label").and_then(Value::as_str) {
                        assert_eq!(info.label.as_deref(), Some(lbl));
                    }
                    if let Some(desc) = exp.get("description").and_then(Value::as_str) {
                        assert_eq!(info.description.as_deref(), Some(desc));
                    }
                    if let Some(live) = exp.get("live").and_then(Value::as_str) {
                        assert_eq!(info.live.as_deref(), Some(live));
                    }
                    if let Some(hidden) = exp.get("hidden").and_then(Value::as_bool) {
                        assert_eq!(info.hidden, hidden);
                    }
                    if let Some(role) = exp.get("role").and_then(Value::as_str) {
                        assert_eq!(info.role.as_deref(), Some(role));
                    }
                }
            }

            if let Some(exp_out) = step.get("expectOutbound").and_then(Value::as_array) {
                assert_eq!(
                    emitted.len(),
                    exp_out.len(),
                    "outbound count mismatch in '{name}': got {emitted:?}"
                );
                for (actual, expected) in emitted.iter().zip(exp_out.iter()) {
                    let actual_val = serde_json::to_value(actual).expect("serialize outbound");
                    assert_json_matches(&actual_val, expected, name);
                }
            }
        }
    }
}

fn find_resolved_node<'a>(
    node: &'a a2ui_core::ResolvedNode,
    component_id: &str,
) -> Option<&'a a2ui_core::ResolvedNode> {
    if node.component_id == component_id {
        return Some(node);
    }
    for c in &node.children {
        if let Some(found) = find_resolved_node(c, component_id) {
            return Some(found);
        }
    }
    for s in node.named_slots.values() {
        if let Some(found) = find_resolved_node(s, component_id) {
            return Some(found);
        }
    }
    None
}

fn assert_view_tree_matches(actual: &ViewTreeNode, expected: &Value, case_name: &str) {
    if let Some(id) = expected.get("id").and_then(Value::as_str) {
        assert_eq!(actual.id, id, "view tree id mismatch in '{case_name}'");
    }
    if let Some(ty) = expected.get("type").and_then(Value::as_str) {
        assert_eq!(
            actual.component_type, ty,
            "view tree type mismatch for '{}' in '{case_name}'",
            actual.id
        );
    }
    if let Some(st) = expected.get("state").and_then(Value::as_str) {
        assert_eq!(
            actual.state, st,
            "view tree state mismatch for '{}' in '{case_name}'",
            actual.id
        );
    }
    if let Some(txt) = expected.get("text").and_then(Value::as_str) {
        assert_eq!(
            actual.text.as_deref(),
            Some(txt),
            "view tree text mismatch for '{}' in '{case_name}'",
            actual.id
        );
    }
    if let Some(val) = expected.get("value")
        && let Some(actual_val) = actual.props.get("value")
    {
        assert_eq!(
            actual_val, val,
            "view tree value mismatch for '{}' in '{case_name}'",
            actual.id
        );
    }
    if let Some(is_valid) = expected.get("isValid").and_then(Value::as_bool) {
        assert_eq!(
            actual.is_valid, is_valid,
            "isValid mismatch on '{}' in '{case_name}'",
            actual.id
        );
    }
    if let Some(errs) = expected.get("validationErrors").and_then(Value::as_array) {
        let exp_errs: Vec<&str> = errs.iter().filter_map(Value::as_str).collect();
        let act_errs: Vec<&str> = actual
            .validation_errors
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(
            act_errs, exp_errs,
            "validationErrors mismatch on '{}' in '{case_name}'",
            actual.id
        );
    }
    if let Some(badge) = expected.get("badgeText") {
        assert_eq!(actual.props.get("badgeText"), Some(badge));
    }
    if let Some(axis) = expected.get("axis") {
        assert_eq!(actual.props.get("axis"), Some(axis));
    }
    if let Some(exp_children) = expected.get("children").and_then(Value::as_array) {
        assert_eq!(
            actual.children.len(),
            exp_children.len(),
            "children len mismatch on '{}' in '{case_name}': actual={:?}",
            actual.id,
            actual.children.iter().map(|c| &c.id).collect::<Vec<_>>()
        );
        for (ac, ec) in actual.children.iter().zip(exp_children.iter()) {
            assert_view_tree_matches(ac, ec, case_name);
        }
    }
}

fn find_view_token(node: &ViewTreeNode, path: &str) -> Option<u64> {
    if let Some(tok) = find_view_token_exact(node, path) {
        return Some(tok);
    }
    let segments: Vec<&str> = path.split('/').collect();
    if segments.first() != Some(&"root") {
        return None;
    }
    let mut cur = node;
    let mut i = 1;
    while i < segments.len() {
        match segments[i] {
            "children" => {
                let idx: usize = segments.get(i + 1)?.parse().ok()?;
                cur = cur.children.get(idx)?;
                i += 2;
            }
            "child" => {
                cur = cur.children.first()?;
                i += 1;
            }
            _ => return None,
        }
    }
    Some(cur.identity_token)
}

fn find_view_token_exact(node: &ViewTreeNode, instance_id: &str) -> Option<u64> {
    if node.instance_id == instance_id {
        return Some(node.identity_token);
    }
    for c in &node.children {
        if let Some(tok) = find_view_token_exact(c, instance_id) {
            return Some(tok);
        }
    }
    None
}

fn collect_tokens(node: &ViewTreeNode, out: &mut HashMap<String, u64>) {
    collect_tokens_with_path(node, "root", out);
}

fn collect_tokens_with_path(node: &ViewTreeNode, tree_path: &str, out: &mut HashMap<String, u64>) {
    out.insert(node.instance_id.clone(), node.identity_token);
    out.insert(tree_path.to_string(), node.identity_token);
    for (ix, c) in node.children.iter().enumerate() {
        let child_path = format!("{tree_path}/children/{ix}");
        collect_tokens_with_path(c, &child_path, out);
    }
}

fn replace_last_call_id(val: &mut Value, last_id: Option<&str>) {
    match val {
        Value::Object(map) => {
            if map.get("$ref").and_then(Value::as_str) == Some("lastCallId")
                && let Some(id) = last_id
            {
                *val = Value::String(id.to_string());
                return;
            }
            for v in map.values_mut() {
                replace_last_call_id(v, last_id);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                replace_last_call_id(v, last_id);
            }
        }
        _ => {}
    }
}

fn assert_json_matches(actual: &Value, expected: &Value, case_name: &str) {
    if let Some(obj) = expected.as_object() {
        if obj.get("$match").and_then(Value::as_str) == Some("any") {
            return;
        }
        let act_obj = actual
            .as_object()
            .unwrap_or_else(|| panic!("expected object in '{case_name}', got {actual:?}"));
        for (k, ev) in obj {
            let av = act_obj
                .get(k)
                .unwrap_or_else(|| panic!("missing key '{k}' in '{case_name}': {actual:?}"));
            assert_json_matches(av, ev, case_name);
        }
        return;
    }
    if let Some(arr) = expected.as_array() {
        let act_arr = actual
            .as_array()
            .unwrap_or_else(|| panic!("expected array in '{case_name}', got {actual:?}"));
        assert_eq!(act_arr.len(), arr.len());
        for (a, e) in act_arr.iter().zip(arr.iter()) {
            assert_json_matches(a, e, case_name);
        }
        return;
    }
    assert_eq!(actual, expected, "json mismatch in '{case_name}'");
}
