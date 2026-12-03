use serde_json::{Map, Number, Value};

use crate::data_model::{DataContext, DataModel};
use crate::error::A2uiError;
use crate::expressions::parser::parse_template_chars;

mod parser;

pub const MAX_TEMPLATE_CHARS: usize = 10_000;

pub const MAX_TEMPLATE_PARTS: usize = 1_000;

pub const MAX_EXPRESSION_DEPTH: usize = 100;

#[derive(Debug, Clone, PartialEq)]
pub enum ExpressionPart {
    Literal(String),
    Value(Value),
    Path(String),
    Call {
        name: String,
        args: Map<String, Value>,
    },
}

#[must_use]
pub fn coerce_to_bool(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => s.eq_ignore_ascii_case("true"),
        Value::Object(map) => map.get("valid").and_then(Value::as_bool).unwrap_or(false),
        Value::Null | Value::Array(_) => false,
    }
}

#[must_use]
pub fn coerce_to_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            if let Some(f) = n.as_f64()
                && f == 0.0
            {
                return "0".to_string();
            }
            n.to_string()
        }
        Value::Array(_) | Value::Object(_) => serde_json::to_string(value).unwrap_or_default(),
    }
}

#[must_use]
pub fn coerce_to_number(value: &Value) -> f64 {
    match value {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(true) => 1.0,
        Value::Bool(false) | Value::Null | Value::Array(_) | Value::Object(_) => 0.0,
        Value::String(s) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .unwrap_or(0.0),
    }
}

pub fn parse_expression_template(input: &str) -> Result<Vec<ExpressionPart>, A2uiError> {
    if input.chars().count() > MAX_TEMPLATE_CHARS {
        return Err(A2uiError::Parse {
            message: format!("Template exceeds maximum length of {MAX_TEMPLATE_CHARS} characters"),
        });
    }
    let chars: Vec<char> = input.chars().collect();
    let parts = parse_template_chars(&chars)?;
    if parts.len() > MAX_TEMPLATE_PARTS {
        return Err(A2uiError::Parse {
            message: format!("Template exceeds maximum limit of {MAX_TEMPLATE_PARTS} parts"),
        });
    }
    Ok(parts)
}

pub fn eval_index_function(
    args: &Map<String, Value>,
    template_index: Option<usize>,
    resolve_dyn: &dyn Fn(&Value) -> Result<Value, A2uiError>,
) -> Result<Value, A2uiError> {
    let Some(idx) = template_index else {
        return Err(A2uiError::Expression {
            message:
                "@index function can only be evaluated inside a collection template iteration scope."
                    .to_string(),
            function_call_id: None,
        });
    };
    let offset = match args.get("offset") {
        Some(v) => {
            let resolved = resolve_dyn(v)?;
            coerce_to_number(&resolved)
        }
        None => 0.0,
    };
    let result = (idx as f64) + offset;
    if result.fract() == 0.0 && result >= (i64::MIN as f64) && result <= (i64::MAX as f64) {
        #[allow(clippy::cast_possible_truncation)]
        let i = result as i64;
        return Ok(Value::Number(Number::from(i)));
    }
    Ok(Number::from_f64(result).map_or(Value::Null, Value::Number))
}

pub fn resolve_data_binding(
    path: &str,
    data_model: &DataModel,
    context: &DataContext,
) -> Result<Option<Value>, A2uiError> {
    let abs = context.resolve_path(path)?;
    data_model.get(&abs)
}
