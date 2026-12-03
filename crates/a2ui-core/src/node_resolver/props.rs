use serde_json::{Map, Value};

use crate::catalog::CatalogComponentSpec;
use crate::functions::{EvalContext, FunctionRegistry};

pub(super) fn eval_prop_recursive(
    raw: &Value,
    functions: &FunctionRegistry,
    ctx: &EvalContext<'_>,
) -> Value {
    match raw {
        Value::Object(map) => {
            if map.contains_key("@path") || map.contains_key("@call") {
                return functions
                    .eval_dynamic_value(raw, ctx)
                    .unwrap_or(Value::Null);
            }
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), eval_prop_recursive(v, functions, ctx));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| eval_prop_recursive(v, functions, ctx))
                .collect(),
        ),
        _ => raw.clone(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PropCoercion {
    None,
    Bool,
    String,
}

fn find_prop_schema<'a>(schema: &'a Value, prop_name: &str) -> Option<&'a Value> {
    if let Some(p) = schema
        .get("properties")
        .and_then(Value::as_object)
        .and_then(|m| m.get(prop_name))
    {
        return Some(p);
    }
    if let Some(arr) = schema.get("allOf").and_then(Value::as_array) {
        for item in arr {
            if let Some(found) = find_prop_schema(item, prop_name) {
                return Some(found);
            }
        }
    }
    None
}

fn classify_schema_coercion(prop_schema: &Value) -> PropCoercion {
    if let Some(r) = prop_schema.get("$ref").and_then(Value::as_str) {
        if r.ends_with("#/$defs/DynamicBoolean") {
            return PropCoercion::Bool;
        }
        if r.ends_with("#/$defs/DynamicString") {
            return PropCoercion::String;
        }
    }
    if let Some(t) = prop_schema.get("type").and_then(Value::as_str) {
        if t == "boolean" {
            return PropCoercion::Bool;
        }
        if t == "string" {
            return PropCoercion::String;
        }
    }
    if let Some(branches) = prop_schema
        .get("oneOf")
        .or_else(|| prop_schema.get("anyOf"))
        .and_then(Value::as_array)
    {
        let mut saw_bool = false;
        let mut saw_string = false;
        let mut saw_other_literal = false;
        for b in branches {
            if let Some(t) = b.get("type").and_then(Value::as_str) {
                match t {
                    "boolean" => saw_bool = true,
                    "string" => saw_string = true,
                    "number" | "integer" | "object" | "array" => saw_other_literal = true,
                    _ => {}
                }
            }
        }
        if saw_bool && !saw_string && !saw_other_literal {
            return PropCoercion::Bool;
        }
        if saw_string && !saw_bool && !saw_other_literal {
            return PropCoercion::String;
        }
    }
    PropCoercion::None
}

pub(super) fn expected_prop_coercion(
    spec: Option<&CatalogComponentSpec>,
    prop_name: &str,
) -> PropCoercion {
    let Some(spec) = spec else {
        return PropCoercion::None;
    };
    find_prop_schema(&spec.raw_schema, prop_name)
        .map_or(PropCoercion::None, classify_schema_coercion)
}
