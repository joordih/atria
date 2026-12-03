use serde_json::{Map, Value};

use crate::error::A2uiError;
use crate::expressions::{
    ExpressionPart, coerce_to_bool, coerce_to_number, coerce_to_string, parse_expression_template,
    resolve_data_binding,
};
use crate::functions::{EvalContext, FunctionRegistry, get_arg};

const MAX_FRACTION_DIGITS: usize = 20;
const DEFAULT_CURRENCY_FRACTION_DIGITS: usize = 2;
const DEFAULT_CURRENCY: &str = "USD";
const DIGITS_PER_GROUP: usize = 3;

fn clamp_fraction_digits(requested: u64) -> usize {
    usize::try_from(requested).map_or(MAX_FRACTION_DIGITS, |d| d.min(MAX_FRACTION_DIGITS))
}

pub(super) fn fn_format_string(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    let template = coerce_to_string(&val);
    let parts = parse_expression_template(&template).map_err(|e| A2uiError::Expression {
        message: e.to_string(),
        function_call_id: None,
    })?;
    let mut out = String::new();
    let tpl_ctx = EvalContext {
        in_template_expr: true,
        ..*ctx
    };
    for part in parts {
        match part {
            ExpressionPart::Literal(s) => out.push_str(&s),
            ExpressionPart::Value(v) => out.push_str(&coerce_to_string(&v)),
            ExpressionPart::Path(p) => {
                if let Some(v) = resolve_data_binding(&p, ctx.data_model, ctx.data_context)? {
                    out.push_str(&coerce_to_string(&v));
                }
            }
            ExpressionPart::Call { name, args } => {
                let res = reg.call_function(&name, None, &args, &tpl_ctx)?;
                out.push_str(&coerce_to_string(&res));
            }
        }
    }
    Ok(Value::String(out))
}

pub(super) fn fn_format_number(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    let num = coerce_to_number(&val);
    let decimals = get_arg(args, "decimals", ctx, reg)?
        .and_then(|v| v.as_u64())
        .map(clamp_fraction_digits);
    let grouping = get_arg(args, "grouping", ctx, reg)?.is_none_or(|v| coerce_to_bool(&v));
    Ok(Value::String(format_number_str(num, decimals, grouping)))
}

pub(super) fn fn_format_currency(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    let num = coerce_to_number(&val);
    let currency = get_arg(args, "currency", ctx, reg)?
        .map_or_else(|| DEFAULT_CURRENCY.to_string(), |v| coerce_to_string(&v));
    let decimals = get_arg(args, "decimals", ctx, reg)?
        .and_then(|v| v.as_u64())
        .map_or(DEFAULT_CURRENCY_FRACTION_DIGITS, clamp_fraction_digits);
    let grouping = get_arg(args, "grouping", ctx, reg)?.is_none_or(|v| coerce_to_bool(&v));

    let symbol = match currency.to_ascii_uppercase().as_str() {
        "USD" => "$",
        "EUR" => "€",
        "GBP" => "£",
        "JPY" => "¥",
        _ => "",
    };
    let abs_fmt = format_number_str(num.abs(), Some(decimals), grouping);
    let prefix = if num < 0.0 { "-" } else { "" };
    if symbol.is_empty() {
        Ok(Value::String(format!("{prefix}{currency} {abs_fmt}")))
    } else {
        Ok(Value::String(format!("{prefix}{symbol}{abs_fmt}")))
    }
}

fn format_number_str(num: f64, decimals: Option<usize>, grouping: bool) -> String {
    if !num.is_finite() {
        return "0".to_string();
    }
    let clean_num = if num == 0.0 { 0.0 } else { num };
    let formatted = match decimals {
        Some(d) => format!("{clean_num:.d$}"),
        None => {
            if clean_num.fract() == 0.0 && clean_num.abs() < 1e15 {
                format!("{clean_num:.0}")
            } else {
                format!("{clean_num}")
            }
        }
    };
    if !grouping {
        return formatted;
    }
    let (sign, rest) = if let Some(r) = formatted.strip_prefix('-') {
        ("-", r)
    } else {
        ("", formatted.as_str())
    };
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    let grouped_int = insert_thousands_commas(int_part);
    match frac_part {
        Some(f) => format!("{sign}{grouped_int}.{f}"),
        None => format!("{sign}{grouped_int}"),
    }
}

fn insert_thousands_commas(digits: &str) -> String {
    let bytes = digits.as_bytes();
    if bytes.len() <= DIGITS_PER_GROUP {
        return digits.to_string();
    }
    let mut out = String::with_capacity(bytes.len() + bytes.len() / DIGITS_PER_GROUP);
    for (idx, &b) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx).is_multiple_of(DIGITS_PER_GROUP) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

pub(super) fn fn_pluralize(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let val = get_arg(args, "value", ctx, reg)?.unwrap_or(Value::Null);
    let n = coerce_to_number(&val);
    let key = if n == 0.0 && args.contains_key("zero") {
        "zero"
    } else if (n - 1.0).abs() < f64::EPSILON && args.contains_key("one") {
        "one"
    } else if (n - 2.0).abs() < f64::EPSILON && args.contains_key("two") {
        "two"
    } else {
        "other"
    };
    let chosen = match get_arg(args, key, ctx, reg)? {
        Some(value) => value,
        None => get_arg(args, "other", ctx, reg)?.unwrap_or(Value::Null),
    };
    Ok(Value::String(coerce_to_string(&chosen)))
}
