use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::catalog::AllowedCallers;
use crate::data_model::{DataContext, DataModel};
use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::expressions::{coerce_to_string, eval_index_function, resolve_data_binding};
use crate::functions::collections::{
    fn_avg, fn_count, fn_filter, fn_group_by, fn_slice, fn_sort, fn_sum,
};
use crate::functions::date::fn_format_date;
use crate::functions::formatting::{
    fn_format_currency, fn_format_number, fn_format_string, fn_pluralize,
};
use crate::functions::logic::{fn_and, fn_not, fn_or};
use crate::functions::validators::{fn_email, fn_length, fn_numeric, fn_regex, fn_required};
use crate::limits::Limits;
use crate::security::validate_media_url;

mod collections;
mod date;
mod formatting;
mod logic;
mod validators;

pub use collections::CollectionCache;

const ERROR_SEVERITY: &str = "error";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidationResult {
    pub valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<String>,
}

impl ValidationResult {
    #[must_use]
    pub const fn ok() -> Self {
        Self {
            valid: true,
            code: None,
            message: None,
            severity: None,
        }
    }

    #[must_use]
    pub fn err(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            valid: false,
            code: Some(code.into()),
            message: Some(message.into()),
            severity: Some(ERROR_SEVERITY.to_string()),
        }
    }

    #[must_use]
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({ "valid": self.valid }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionMeta {
    pub catalog_id: String,
    pub name: String,
    pub return_type: String,
    pub allowed_callers: AllowedCallers,
    pub requires_user_activation: bool,
}

pub struct EvalContext<'a> {
    pub data_model: &'a DataModel,
    pub data_context: &'a DataContext,
    pub template_index: Option<usize>,
    pub user_activated: bool,
    pub enclosing_catalog_id: Option<&'a str>,
    pub surface_default_catalog_id: Option<&'a str>,
    pub available_catalogs: Option<&'a [&'a str]>,
    pub in_template_expr: bool,
    pub limits: &'a Limits,
    pub collection_cache: &'a Arc<Mutex<CollectionCache>>,
    pub opened_urls: &'a Arc<Mutex<Vec<String>>>,
}

impl<'a> EvalContext<'a> {
    #[must_use]
    pub const fn surface_default_catalog_id(&self) -> Option<&'a str> {
        self.surface_default_catalog_id
    }
}

pub type FunctionHandler = Arc<
    dyn Fn(&Map<String, Value>, &EvalContext<'_>, &FunctionRegistry) -> Result<Value, A2uiError>
        + Send
        + Sync,
>;

#[derive(Clone)]
struct RegisteredFunction {
    meta: FunctionMeta,
    handler: FunctionHandler,
}

#[derive(Clone, Default)]
pub struct FunctionRegistry {
    functions: BTreeMap<(String, String), RegisteredFunction>,
}

impl std::fmt::Debug for FunctionRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FunctionRegistry")
            .field("count", &self.functions.len())
            .finish()
    }
}

impl FunctionRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_defaults() -> Self {
        let mut reg = Self::new();
        register_basic_functions(&mut reg, crate::catalog::BASIC_CATALOG_ID);
        register_basic_functions(&mut reg, crate::catalog::BASIC_CATALOG_ALT_ID);
        register_basic_functions(&mut reg, "basic");
        register_report_functions(&mut reg, crate::catalog::REPORT_CATALOG_ID);
        register_report_functions(&mut reg, "report");
        reg
    }

    pub fn register(
        &mut self,
        meta: FunctionMeta,
        handler: impl Fn(
            &Map<String, Value>,
            &EvalContext<'_>,
            &FunctionRegistry,
        ) -> Result<Value, A2uiError>
        + Send
        + Sync
        + 'static,
    ) {
        let key = (meta.catalog_id.clone(), meta.name.clone());
        self.functions.insert(
            key,
            RegisteredFunction {
                meta,
                handler: Arc::new(handler),
            },
        );
    }

    #[must_use]
    pub fn get_meta(&self, catalog_id: &str, name: &str) -> Option<&FunctionMeta> {
        self.functions
            .get(&(catalog_id.to_string(), name.to_string()))
            .map(|r| &r.meta)
    }

    #[must_use]
    pub fn has_function(&self, catalog_id: &str, name: &str) -> bool {
        self.functions
            .contains_key(&(catalog_id.to_string(), name.to_string()))
    }

    pub fn eval_dynamic_value(
        &self,
        val: &Value,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, A2uiError> {
        let Some(obj) = val.as_object() else {
            return Ok(val.clone());
        };
        if let Some(path) = obj.get("@path").and_then(Value::as_str) {
            return Ok(
                resolve_data_binding(path, ctx.data_model, ctx.data_context)?
                    .unwrap_or(Value::Null),
            );
        }
        if let Some(call_name) = obj.get("@call").and_then(Value::as_str) {
            let args = obj
                .get("args")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let explicit_cat = obj.get("catalogId").and_then(Value::as_str);
            let nested_ctx = EvalContext {
                enclosing_catalog_id: if ctx.in_template_expr {
                    ctx.enclosing_catalog_id
                } else {
                    ctx.surface_default_catalog_id()
                },
                ..*ctx
            };
            return self.call_function(call_name, explicit_cat, &args, &nested_ctx);
        }
        Ok(val.clone())
    }

    pub fn call_function(
        &self,
        name: &str,
        explicit_catalog_id: Option<&str>,
        args: &Map<String, Value>,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, A2uiError> {
        self.call_function_inner(name, explicit_catalog_id, args, ctx, false)
    }

    pub fn call_function_as_agent(
        &self,
        name: &str,
        explicit_catalog_id: Option<&str>,
        args: &Map<String, Value>,
        ctx: &EvalContext<'_>,
    ) -> Result<Value, A2uiError> {
        self.call_function_inner(name, explicit_catalog_id, args, ctx, true)
    }

    fn call_function_inner(
        &self,
        name: &str,
        explicit_catalog_id: Option<&str>,
        args: &Map<String, Value>,
        ctx: &EvalContext<'_>,
        from_agent_rpc: bool,
    ) -> Result<Value, A2uiError> {
        if name == "@index" {
            if explicit_catalog_id.is_some() {
                return Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(
                    ErrorCode::InvalidFunctionCall,
                    "@index system function must not specify catalogId",
                ))));
            }
            return eval_index_function(args, ctx.template_index, &|v| {
                self.eval_dynamic_value(v, ctx)
            });
        }

        let catalog_id = explicit_catalog_id
            .or(ctx.enclosing_catalog_id)
            .ok_or_else(|| A2uiError::Catalog {
                code: ErrorCode::CatalogNotFound,
                message: format!(
                    "Surface has no default catalogId and function '{name}' specifies no catalogId"
                ),
                surface_id: None,
            })?;

        if let Some(avail) = ctx.available_catalogs
            && !avail.contains(&catalog_id)
        {
            return Err(A2uiError::Catalog {
                code: ErrorCode::CatalogNotFound,
                message: format!("Catalog not found: {catalog_id}"),
                surface_id: None,
            });
        }

        let entry = self
            .functions
            .get(&(catalog_id.to_string(), name.to_string()))
            .ok_or_else(|| A2uiError::Expression {
                message: format!("Unknown function '{name}' in catalog '{catalog_id}'"),
                function_call_id: None,
            })?;

        if !from_agent_rpc && entry.meta.allowed_callers == AllowedCallers::AgentOnly {
            return Err(A2uiError::Expression {
                message: format!(
                    "Function '{name}' cannot be called by renderer (allowedCallers is agentOnly)"
                ),
                function_call_id: None,
            });
        }
        if from_agent_rpc && entry.meta.allowed_callers == AllowedCallers::RendererOnly {
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(
                ErrorCode::InvalidFunctionCall,
                format!(
                    "Function '{name}' cannot be called by agent (allowedCallers is rendererOnly)."
                ),
            ))));
        }

        if entry.meta.requires_user_activation && !ctx.user_activated {
            return Err(A2uiError::Expression {
                message: format!("Function '{name}' requires user activation (user gesture)"),
                function_call_id: None,
            });
        }

        let child_ctx = EvalContext {
            enclosing_catalog_id: Some(catalog_id),
            ..*ctx
        };
        (entry.handler)(args, &child_ctx, self)
    }
}

type FnCallback =
    fn(&Map<String, Value>, &EvalContext<'_>, &FunctionRegistry) -> Result<Value, A2uiError>;

fn register_basic_functions(reg: &mut FunctionRegistry, catalog_id: &str) {
    let mut add =
        |name: &str, return_type: &str, requires_user_activation: bool, handler: FnCallback| {
            reg.register(
                FunctionMeta {
                    catalog_id: catalog_id.to_string(),
                    name: name.to_string(),
                    return_type: return_type.to_string(),
                    allowed_callers: AllowedCallers::RendererOnly,
                    requires_user_activation,
                },
                handler,
            );
        };

    add("required", "validationResult", false, fn_required);
    add("regex", "validationResult", false, fn_regex);
    add("length", "validationResult", false, fn_length);
    add("numeric", "validationResult", false, fn_numeric);
    add("email", "validationResult", false, fn_email);
    add("formatString", "string", false, fn_format_string);
    add("formatNumber", "string", false, fn_format_number);
    add("formatCurrency", "string", false, fn_format_currency);
    add("formatDate", "string", false, fn_format_date);
    add("pluralize", "string", false, fn_pluralize);
    add("openUrl", "void", true, fn_open_url);
    add("and", "boolean", false, fn_and);
    add("or", "boolean", false, fn_or);
    add("not", "boolean", false, fn_not);
}

fn register_report_functions(reg: &mut FunctionRegistry, catalog_id: &str) {
    let mut add = |name: &str, return_type: &str, handler: FnCallback| {
        reg.register(
            FunctionMeta {
                catalog_id: catalog_id.to_string(),
                name: name.to_string(),
                return_type: return_type.to_string(),
                allowed_callers: AllowedCallers::RendererOnly,
                requires_user_activation: false,
            },
            handler,
        );
    };

    add("filter", "array", fn_filter);
    add("sort", "array", fn_sort);
    add("groupBy", "object", fn_group_by);
    add("sum", "number", fn_sum);
    add("avg", "number", fn_avg);
    add("count", "number", fn_count);
    add("slice", "array", fn_slice);
}

fn get_arg(
    args: &Map<String, Value>,
    key: &str,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Option<Value>, A2uiError> {
    match args.get(key) {
        Some(v) => Ok(Some(reg.eval_dynamic_value(v, ctx)?)),
        None => Ok(None),
    }
}

fn fn_open_url(
    args: &Map<String, Value>,
    ctx: &EvalContext<'_>,
    reg: &FunctionRegistry,
) -> Result<Value, A2uiError> {
    let url_val = get_arg(args, "url", ctx, reg)?.ok_or_else(|| A2uiError::Expression {
        message: "openUrl requires 'url' argument".to_string(),
        function_call_id: None,
    })?;
    let url = coerce_to_string(&url_val);
    validate_media_url(&url).map_err(|e| A2uiError::Expression {
        message: e.to_string(),
        function_call_id: None,
    })?;
    if let Ok(mut guard) = ctx.opened_urls.lock() {
        guard.push(url);
    }
    Ok(Value::Null)
}
