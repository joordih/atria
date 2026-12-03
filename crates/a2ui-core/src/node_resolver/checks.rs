use std::collections::BTreeMap;

use serde_json::Value;

use crate::expressions::{coerce_to_bool, coerce_to_string, resolve_data_binding};
use crate::functions::{EvalContext, FunctionRegistry, ValidationResult};
use crate::node_resolver::props::eval_prop_recursive;
use crate::node_resolver::{ResolvedAccessibility, ResolvedNode, ResolvedProp};
use crate::protocol::ComponentData;

pub(super) fn evaluate_checks(
    comp: &ComponentData,
    functions: &FunctionRegistry,
    ctx: &EvalContext<'_>,
) -> (bool, Vec<String>, Vec<ValidationResult>) {
    let Some(rules) = &comp.checks else {
        return (true, Vec::new(), Vec::new());
    };

    let mut is_valid = true;
    let mut errors = Vec::new();
    let mut results = Vec::new();

    for rule in rules {
        let is_path_bound = rule
            .condition
            .as_object()
            .is_some_and(|m| m.contains_key("@path"));

        let eval_res = if is_path_bound {
            let p = rule
                .condition
                .get("@path")
                .and_then(Value::as_str)
                .unwrap_or_default();
            resolve_data_binding(p, ctx.data_model, ctx.data_context)
                .map(|opt| opt.unwrap_or(Value::Null))
        } else {
            functions.eval_dynamic_value(&rule.condition, ctx)
        };

        let normalized: ValidationResult = match eval_res {
            Err(e) => ValidationResult {
                valid: false,
                code: None,
                message: Some(rule.message.clone().unwrap_or_else(|| e.to_string())),
                severity: Some("error".to_string()),
            },
            Ok(Value::Bool(true)) => continue,
            Ok(Value::Bool(false)) => ValidationResult {
                valid: false,
                code: None,
                message: rule.message.clone(),
                severity: None,
            },
            Ok(Value::Object(obj)) if obj.contains_key("valid") => {
                let valid = obj.get("valid").and_then(Value::as_bool).unwrap_or(false);
                if valid {
                    continue;
                }
                let code = obj.get("code").and_then(Value::as_str).map(str::to_string);
                let cond_msg = obj
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let severity = obj
                    .get("severity")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let message = if is_path_bound {
                    cond_msg.or_else(|| rule.message.clone())
                } else {
                    rule.message.clone().or(cond_msg)
                };
                ValidationResult {
                    valid: false,
                    code,
                    message,
                    severity,
                }
            }
            Ok(other) => {
                if coerce_to_bool(&other) {
                    continue;
                }
                ValidationResult {
                    valid: false,
                    code: None,
                    message: rule.message.clone(),
                    severity: None,
                }
            }
        };

        let sev = normalized.severity.as_deref().unwrap_or("error");
        if sev == "error" {
            is_valid = false;
            if let Some(msg) = &normalized.message {
                errors.push(msg.clone());
            }
        }
        results.push(normalized);
    }

    (is_valid, errors, results)
}

pub(super) fn resolve_accessibility(
    comp: &ComponentData,
    props: &BTreeMap<String, ResolvedProp>,
    children: &[ResolvedNode],
    functions: &FunctionRegistry,
    ctx: &EvalContext<'_>,
) -> ResolvedAccessibility {
    let mut out = ResolvedAccessibility::default();

    if let Some(acc) = &comp.accessibility {
        if let Some(lbl) = &acc.label {
            let v = eval_prop_recursive(lbl, functions, ctx);
            if !v.is_null() {
                out.label = Some(coerce_to_string(&v));
            }
        }
        if let Some(desc) = &acc.description {
            let v = eval_prop_recursive(desc, functions, ctx);
            if !v.is_null() {
                out.description = Some(coerce_to_string(&v));
            }
        }
        if let Some(live) = acc.live {
            out.live = live;
        }
        if let Some(hid) = &acc.hidden {
            let v = eval_prop_recursive(hid, functions, ctx);
            out.hidden = coerce_to_bool(&v);
        }
    }

    if out.label.is_none() {
        out.label = infer_accessible_label(comp, props, children);
    }

    out
}

fn infer_accessible_label(
    comp: &ComponentData,
    props: &BTreeMap<String, ResolvedProp>,
    children: &[ResolvedNode],
) -> Option<String> {
    match comp.component.as_str() {
        "Text" => props.get("text").map(|p| coerce_to_string(&p.value)),
        "Image" => props.get("description").map(|p| coerce_to_string(&p.value)),
        "TextField" | "CheckBox" | "ChoicePicker" | "Slider" | "DateTimeInput" | "Metric" => {
            props.get("label").map(|p| coerce_to_string(&p.value))
        }
        "Button" => children
            .iter()
            .find_map(|c| c.accessibility.label.clone().or_else(|| c.prop_str("text"))),
        "Chart" | "Table" | "Callout" | "CodeBlock" => {
            props.get("title").map(|p| coerce_to_string(&p.value))
        }
        _ => None,
    }
}
