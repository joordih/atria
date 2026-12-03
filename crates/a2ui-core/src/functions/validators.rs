use serde_json::{Map, Value, json};

use crate::error::A2uiError;
use crate::expressions::coerce_to_string;
use crate::functions::{EvalContext, FunctionRegistry, ValidationResult, get_arg};
use crate::regex_guard::SafeRegex;

const INVALID_EMAIL_CODE: &str = "INVALID_EMAIL";

pub(super) fn fn_required(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    let valid = match &val {
        Value::Null => false,
        Value::String(s) => !s.is_empty(),
        Value::Array(arr) => !arr.is_empty(),
        Value::Bool(b) => *b,
        Value::Number(_) | Value::Object(_) => true,
    };
    Ok(json!({ "valid": valid }))
}

pub(super) fn fn_regex(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let pattern_val = get_arg(args, "pattern", ctx, reg)?.ok_or_else(|| A2uiError::Expression {
        message: "regex requires 'pattern' argument".to_string(),
        function_call_id: None,
    })?;
    let pattern = pattern_val.as_str().ok_or_else(|| A2uiError::Expression {
        message: "regex 'pattern' must be a string".to_string(),
        function_call_id: None,
    })?;
    let safe_re = SafeRegex::compile(pattern)?;
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    let input = match val {
        Value::Null => String::new(),
        other => coerce_to_string(&other),
    };
    Ok(json!({ "valid": safe_re.is_match(&input) }))
}

pub(super) fn fn_length(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let min = get_arg(args, "min", ctx, reg)?
        .and_then(|v| v.as_u64())
        .map(|n| usize::try_from(n).unwrap_or(usize::MAX));
    let max = get_arg(args, "max", ctx, reg)?
        .and_then(|v| v.as_u64())
        .map(|n| usize::try_from(n).unwrap_or(usize::MAX));
    if min.is_none() && max.is_none() {
        return Err(A2uiError::Expression {
            message: "length requires at least one of 'min' or 'max'".to_string(),
            function_call_id: None,
        });
    }
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    let len = match &val {
        Value::String(s) => s.chars().count(),
        Value::Array(arr) => arr.len(),
        Value::Null => 0,
        other => coerce_to_string(other).chars().count(),
    };
    let ok = min.is_none_or(|m| len >= m) && max.is_none_or(|m| len <= m);
    Ok(json!({ "valid": ok }))
}

pub(super) fn fn_numeric(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    let num_opt = match &val {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|f| f.is_finite()),
        _ => None,
    };
    let Some(num) = num_opt else {
        return Ok(json!({ "valid": false }));
    };
    let min = get_arg(args, "min", ctx, reg)?.and_then(|v| v.as_f64());
    let max = get_arg(args, "max", ctx, reg)?.and_then(|v| v.as_f64());
    let ok = min.is_none_or(|m| num >= m) && max.is_none_or(|m| num <= m);
    Ok(json!({ "valid": ok }))
}

pub(super) fn fn_email(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    let s = coerce_to_string(&val);
    let valid = is_valid_email(&s);
    if valid {
        Ok(ValidationResult::ok().to_value())
    } else {
        Ok(ValidationResult::err(
            INVALID_EMAIL_CODE,
            "Please enter a valid email address (e.g. user@example.com).",
        )
        .to_value())
    }
}

fn is_valid_email(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = trimmed.split_once('@') else {
        return false;
    };
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return false;
    }
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return false;
    }
    let Some((_, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    domain
        .split('.')
        .all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-'))
}
