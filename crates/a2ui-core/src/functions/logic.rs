use serde_json::{Map, Value};

use crate::error::A2uiError;
use crate::expressions::coerce_to_bool;
use crate::functions::{EvalContext, FunctionRegistry, get_arg};

pub(super) fn fn_and(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let values = args
        .get("values")
        .and_then(Value::as_array)
        .ok_or_else(|| A2uiError::Expression {
            message: "and requires 'values' array".to_string(),
            function_call_id: None,
        })?;
    if values.len() < 2 {
        return Err(A2uiError::Expression {
            message: "and requires at least 2 values".to_string(),
            function_call_id: None,
        });
    }
    for item in values {
        let resolved = reg.eval_dynamic_value(item, ctx)?;
        if !coerce_to_bool(&resolved) {
            return Ok(Value::Bool(false));
        }
    }
    Ok(Value::Bool(true))
}

pub(super) fn fn_or(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let values = args
        .get("values")
        .and_then(Value::as_array)
        .ok_or_else(|| A2uiError::Expression {
            message: "or requires 'values' array".to_string(),
            function_call_id: None,
        })?;
    if values.len() < 2 {
        return Err(A2uiError::Expression {
            message: "or requires at least 2 values".to_string(),
            function_call_id: None,
        });
    }
    for item in values {
        let resolved = reg.eval_dynamic_value(item, ctx)?;
        if coerce_to_bool(&resolved) {
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

pub(super) fn fn_not(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    Ok(Value::Bool(!coerce_to_bool(&val)))
}
