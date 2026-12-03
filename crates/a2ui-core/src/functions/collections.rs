use std::collections::BTreeMap;
use std::sync::Mutex;

use serde_json::{Map, Number, Value};

use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::expressions::{coerce_to_number, coerce_to_string, resolve_data_binding};
use crate::functions::{EvalContext, FunctionRegistry, get_arg};
use crate::snapshot::canonical_json;

#[derive(Debug, Default)]
pub struct CollectionCache {
    entries: BTreeMap<(String, u64, String), Value>,
}

impl CollectionCache {
    pub const MAX_ENTRIES: usize = 512;

    #[must_use]
    pub fn get(&self, data_path: &str, data_version: u64, criterion: &str) -> Option<Value> {
        let key = (data_path.to_string(), data_version, criterion.to_string());
        self.entries.get(&key).cloned()
    }

    pub fn insert(&mut self, data_path: &str, data_version: u64, criterion: &str, val: Value) {
        if self.entries.len() >= Self::MAX_ENTRIES {
            self.entries.clear();
        }
        let key = (data_path.to_string(), data_version, criterion.to_string());
        self.entries.insert(key, val);
    }

    pub fn get_or_compute(
        &mut self,
        data_path: &str,
        data_version: u64,
        criterion: &str,
        compute: impl FnOnce() -> Result<Value, A2uiError>,
    ) -> Result<Value, A2uiError> {
        if let Some(hit) = self.get(data_path, data_version, criterion) {
            return Ok(hit);
        }
        let val = compute()?;
        self.insert(data_path, data_version, criterion, val.clone());
        Ok(val)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn collection_cache_key(
    fn_name: &str,
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
) -> Result<(String, u64, String), A2uiError> {
    let items_path = args
        .get("items")
        .and_then(Value::as_object)
        .and_then(|o| o.get("@path"))
        .and_then(Value::as_str);
    let path = match items_path {
        Some(p) => ctx.data_context.resolve_path(p)?,
        None => ctx.data_context.path().to_string(),
    };
    let mut crit_map = Map::new();
    crit_map.insert("fn".to_string(), Value::String(fn_name.to_string()));
    for (k, v) in args {
        if k == "items" {
            continue;
        }
        let bound_path = v
            .as_object()
            .and_then(|o| o.get("@path"))
            .map(|p| p.as_str());
        let resolved = match bound_path {
            Some(Some(p)) => {
                resolve_data_binding(p, ctx.data_model, ctx.data_context)?.unwrap_or(Value::Null)
            }
            Some(None) => Value::Null,
            None => v.clone(),
        };
        crit_map.insert(k.clone(), resolved);
    }
    Ok((
        path,
        ctx.data_model.effective_version(),
        canonical_json(&Value::Object(crit_map)),
    ))
}

fn with_collection_cache(
    fn_name: &str,
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    compute: impl FnOnce() -> Result<Value, A2uiError>,
) -> Result<Value, A2uiError> {
    let (data_path, version, criterion) = collection_cache_key(fn_name, args, ctx)?;
    if let Some(hit) = lookup_releasing_lock(ctx.collection_cache, &data_path, version, &criterion)
    {
        return Ok(hit);
    }
    let val = compute()?;
    if let Ok(mut cache) = ctx.collection_cache.lock() {
        cache.insert(&data_path, version, &criterion, val.clone());
    }
    Ok(val)
}

fn lookup_releasing_lock(
    cache: &Mutex<CollectionCache>,
    data_path: &str,
    version: u64,
    criterion: &str,
) -> Option<Value> {
    let guard = cache.lock().ok()?;
    guard.get(data_path, version, criterion)
}

fn resolve_items_array(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Vec<Value>, A2uiError> {
    let val = get_arg(args, "items", ctx, reg)?.unwrap_or(Value::Null);
    match val {
        Value::Array(arr) => Ok(arr),
        Value::Null => Ok(Vec::new()),
        _ => Err(A2uiError::Expression {
            message: "Collection function 'items' must resolve to an array".to_string(),
            function_call_id: None,
        }),
    }
}

pub(super) fn fn_filter(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    with_collection_cache("filter", args, ctx, || {
        let items = resolve_items_array(args, ctx, reg)?;
        let field = get_arg(args, "field", ctx, reg)?
            .map(|v| coerce_to_string(&v))
            .ok_or_else(|| A2uiError::Expression {
                message: "filter requires 'field'".to_string(),
                function_call_id: None,
            })?;
        let op = get_arg(args, "op", ctx, reg)?
            .map(|v| coerce_to_string(&v))
            .ok_or_else(|| A2uiError::Expression {
                message: "filter requires 'op'".to_string(),
                function_call_id: None,
            })?;
        let target = get_arg(args, "value", ctx, reg)?;
        let min = get_arg(args, "min", ctx, reg)?.and_then(|v| v.as_f64());
        let max = get_arg(args, "max", ctx, reg)?.and_then(|v| v.as_f64());

        let mut out = Vec::new();
        for item in items {
            let candidate = item.as_object().and_then(|m| m.get(&field));
            let matched = match op.as_str() {
                "eq" => match (candidate, &target) {
                    (Some(c), Some(t)) => values_equal(c, t),
                    (None, Some(Value::Null) | None) => true,
                    _ => false,
                },
                "contains" => {
                    let needle = target
                        .as_ref()
                        .map_or_else(String::new, coerce_to_string)
                        .to_ascii_lowercase();
                    if needle.is_empty() {
                        true
                    } else {
                        candidate.is_some_and(|c| {
                            coerce_to_string(c).to_ascii_lowercase().contains(&needle)
                        })
                    }
                }
                "range" => candidate.and_then(Value::as_f64).is_some_and(|num| {
                    min.is_none_or(|m| num >= m) && max.is_none_or(|m| num <= m)
                }),
                "in" => match (candidate, &target) {
                    (Some(c), Some(Value::Array(list))) => {
                        list.iter().any(|entry| values_equal(c, entry))
                    }
                    _ => false,
                },
                other => {
                    return Err(A2uiError::Expression {
                        message: format!(
                            "Unsupported filter operator '{other}'. Allowed operators: eq, contains, range, in"
                        ),
                        function_call_id: None,
                    });
                }
            };
            if matched {
                out.push(item);
            }
        }
        Ok(Value::Array(out))
    })
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(na), Value::Number(nb)) => na
            .as_f64()
            .zip(nb.as_f64())
            .is_some_and(|(x, y)| (x - y).abs() < f64::EPSILON),
        _ => a == b,
    }
}

pub(super) fn fn_sort(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    with_collection_cache("sort", args, ctx, || {
        let mut items = resolve_items_array(args, ctx, reg)?;
        let field = get_arg(args, "field", ctx, reg)?.map(|v| coerce_to_string(&v));
        let desc = get_arg(args, "direction", ctx, reg)?
            .is_some_and(|v| coerce_to_string(&v).eq_ignore_ascii_case("desc"));

        items.sort_by(|a, b| {
            let va = match &field {
                Some(f) if !f.is_empty() => a.as_object().and_then(|m| m.get(f)),
                _ => Some(a),
            };
            let vb = match &field {
                Some(f) if !f.is_empty() => b.as_object().and_then(|m| m.get(f)),
                _ => Some(b),
            };
            let ord = compare_opt_values(va, vb);
            if desc { ord.reverse() } else { ord }
        });
        Ok(Value::Array(items))
    })
}

fn compare_opt_values(a: Option<&Value>, b: Option<&Value>) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (None | Some(Value::Null), None | Some(Value::Null)) => Ordering::Equal,
        (None | Some(Value::Null), _) => Ordering::Less,
        (_, None | Some(Value::Null)) => Ordering::Greater,
        (Some(Value::Number(na)), Some(Value::Number(nb))) => na
            .as_f64()
            .zip(nb.as_f64())
            .and_then(|(x, y)| x.partial_cmp(&y))
            .unwrap_or(Ordering::Equal),
        (Some(Value::Bool(ba)), Some(Value::Bool(bb))) => ba.cmp(bb),
        (Some(va), Some(vb)) => coerce_to_string(va).cmp(&coerce_to_string(vb)),
    }
}

pub(super) fn fn_group_by(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    with_collection_cache("groupBy", args, ctx, || {
        let items = resolve_items_array(args, ctx, reg)?;
        let field = get_arg(args, "field", ctx, reg)?
            .map(|v| coerce_to_string(&v))
            .ok_or_else(|| A2uiError::Expression {
                message: "groupBy requires 'field'".to_string(),
                function_call_id: None,
            })?;
        let mut groups: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for item in items {
            let key = item
                .as_object()
                .and_then(|m| m.get(&field))
                .map_or_else(String::new, coerce_to_string);
            if !groups.contains_key(&key) && groups.len() >= ctx.limits.max_group_by_groups {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::LimitExceeded,
                        format!(
                            "groupBy exceeded max_group_by_groups limit ({})",
                            ctx.limits.max_group_by_groups
                        ),
                    )
                    .with_hint(
                        "Group on a lower-cardinality field or pre-aggregate data.".to_string(),
                    ),
                )));
            }
            groups.entry(key).or_default().push(item);
        }
        let map: Map<String, Value> = groups
            .into_iter()
            .map(|(k, v)| (k, Value::Array(v)))
            .collect();
        Ok(Value::Object(map))
    })
}

pub(super) fn fn_sum(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    with_collection_cache("sum", args, ctx, || {
        let items = resolve_items_array(args, ctx, reg)?;
        let field = get_arg(args, "field", ctx, reg)?.map(|v| coerce_to_string(&v));
        let mut total = 0.0_f64;
        for item in items {
            let target = match &field {
                Some(f) if !f.is_empty() => item.as_object().and_then(|m| m.get(f)),
                _ => Some(&item),
            };
            if let Some(v) = target {
                total += coerce_to_number(v);
            }
        }
        Ok(number_to_json(total))
    })
}

pub(super) fn fn_avg(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    with_collection_cache("avg", args, ctx, || {
        let items = resolve_items_array(args, ctx, reg)?;
        if items.is_empty() {
            return Ok(Value::Number(Number::from(0)));
        }
        let field = get_arg(args, "field", ctx, reg)?.map(|v| coerce_to_string(&v));
        let mut total = 0.0_f64;
        let mut count = 0usize;
        for item in items {
            let target = match &field {
                Some(f) if !f.is_empty() => item.as_object().and_then(|m| m.get(f)),
                _ => Some(&item),
            };
            if let Some(v) = target
                && !v.is_null()
            {
                total += coerce_to_number(v);
                count += 1;
            }
        }
        if count == 0 {
            return Ok(Value::Number(Number::from(0)));
        }
        Ok(number_to_json(total / (count as f64)))
    })
}

pub(super) fn fn_count(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    with_collection_cache("count", args, ctx, || {
        let val = get_arg(args, "items", ctx, reg)?.unwrap_or(Value::Null);
        let n = match val {
            Value::Array(arr) => arr.len(),
            Value::Object(map) => map.len(),
            Value::Null => 0,
            _ => 1,
        };
        Ok(Value::Number(Number::from(n as u64)))
    })
}

pub(super) fn fn_slice(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    with_collection_cache("slice", args, ctx, || {
        let items = resolve_items_array(args, ctx, reg)?;
        let len = items.len();
        let start_raw = get_arg(args, "start", ctx, reg)?
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let end_raw = get_arg(args, "end", ctx, reg)?
            .and_then(|v| v.as_i64())
            .unwrap_or_else(|| i64::try_from(len).unwrap_or(i64::MAX));

        let clamp_idx = |raw: i64| -> usize {
            if raw < 0 {
                len.saturating_sub(usize::try_from(raw.unsigned_abs()).unwrap_or(usize::MAX))
            } else {
                usize::try_from(raw).map_or(len, |r| r.min(len))
            }
        };
        let start = clamp_idx(start_raw);
        let end = clamp_idx(end_raw);
        if start >= end {
            return Ok(Value::Array(Vec::new()));
        }
        Ok(Value::Array(items[start..end].to_vec()))
    })
}

fn number_to_json(v: f64) -> Value {
    if !v.is_finite() || v == 0.0 {
        return Value::Number(Number::from(0));
    }
    if v.fract() == 0.0 && v >= (i64::MIN as f64) && v <= (i64::MAX as f64) {
        #[allow(clippy::cast_possible_truncation)]
        return Value::Number(Number::from(v as i64));
    }
    Number::from_f64(v).map_or(Value::Null, Value::Number)
}
