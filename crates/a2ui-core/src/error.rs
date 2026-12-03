use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    ValidationFailed,
    UnallowedParent,
    UnallowedChild,
    IntegrityError,
    RecursionLimitExceeded,
    CatalogNotFound,
    CatalogError,
    DataError,
    InvalidFunctionCall,
    ExpressionError,
    ExecutionError,
    InvalidAction,
    UnknownFunction,
    UnknownComponentType,
    CyclicReference,
    InvalidReservedKey,
    VersionConflict,
    UnknownComponentId,
    LimitExceeded,
    UnsupportedInV1,
    StoreUnavailable,
}

impl ErrorCode {
    pub const ALL: [Self; 21] = [
        Self::ValidationFailed,
        Self::UnallowedParent,
        Self::UnallowedChild,
        Self::IntegrityError,
        Self::RecursionLimitExceeded,
        Self::CatalogNotFound,
        Self::CatalogError,
        Self::DataError,
        Self::InvalidFunctionCall,
        Self::ExpressionError,
        Self::ExecutionError,
        Self::InvalidAction,
        Self::UnknownFunction,
        Self::UnknownComponentType,
        Self::CyclicReference,
        Self::InvalidReservedKey,
        Self::VersionConflict,
        Self::UnknownComponentId,
        Self::LimitExceeded,
        Self::UnsupportedInV1,
        Self::StoreUnavailable,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ValidationFailed => "VALIDATION_FAILED",
            Self::UnallowedParent => "UNALLOWED_PARENT",
            Self::UnallowedChild => "UNALLOWED_CHILD",
            Self::IntegrityError => "INTEGRITY_ERROR",
            Self::RecursionLimitExceeded => "RECURSION_LIMIT_EXCEEDED",
            Self::CatalogNotFound => "CATALOG_NOT_FOUND",
            Self::CatalogError => "CATALOG_ERROR",
            Self::DataError => "DATA_ERROR",
            Self::InvalidFunctionCall => "INVALID_FUNCTION_CALL",
            Self::ExpressionError => "EXPRESSION_ERROR",
            Self::ExecutionError => "EXECUTION_ERROR",
            Self::InvalidAction => "INVALID_ACTION",
            Self::UnknownFunction => "UNKNOWN_FUNCTION",
            Self::UnknownComponentType => "UNKNOWN_COMPONENT_TYPE",
            Self::CyclicReference => "CYCLIC_REFERENCE",
            Self::InvalidReservedKey => "INVALID_RESERVED_KEY",
            Self::VersionConflict => "VERSION_CONFLICT",
            Self::UnknownComponentId => "UNKNOWN_COMPONENT_ID",
            Self::LimitExceeded => "LIMIT_EXCEEDED",
            Self::UnsupportedInV1 => "UNSUPPORTED_IN_V1",
            Self::StoreUnavailable => "STORE_UNAVAILABLE",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown error code '{0}'")]
pub struct UnknownErrorCode(pub String);

impl FromStr for ErrorCode {
    type Err = UnknownErrorCode;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|code| code.as_str() == s)
            .ok_or_else(|| UnknownErrorCode(s.to_string()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RpcErrorCode {
    #[serde(rename = "INVALID_FUNCTION_CALL")]
    InvalidFunctionCall,
    #[serde(rename = "EXECUTION_ERROR")]
    ExecutionError,
    #[serde(rename = "TIMEOUT")]
    Timeout,
    #[serde(rename = "CANCELLED")]
    Cancelled,
    #[serde(rename = "DISPOSED")]
    Disposed,
    #[serde(rename = "DUPLICATE")]
    Duplicate,
    #[serde(rename = "NO_LISTENER")]
    NoListener,
}

impl RpcErrorCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidFunctionCall => "INVALID_FUNCTION_CALL",
            Self::ExecutionError => "EXECUTION_ERROR",
            Self::Timeout => "TIMEOUT",
            Self::Cancelled => "CANCELLED",
            Self::Disposed => "DISPOSED",
            Self::Duplicate => "DUPLICATE",
            Self::NoListener => "NO_LISTENER",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorCategory {
    ParseError,
    ValidationError,
    IntegrityError,
    RecursionError,
    CatalogError,
    DataError,
    ExpressionError,
    StateError,
    RpcError,
}

impl ErrorCategory {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParseError => "ParseError",
            Self::ValidationError => "ValidationError",
            Self::IntegrityError => "IntegrityError",
            Self::RecursionError => "RecursionError",
            Self::CatalogError => "CatalogError",
            Self::DataError => "DataError",
            Self::ExpressionError => "ExpressionError",
            Self::StateError => "StateError",
            Self::RpcError => "RpcError",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredError {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub got: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    pub message: String,
    #[serde(skip)]
    pub category: Option<ErrorCategory>,
    #[serde(skip)]
    pub surface_id: Option<String>,
    #[serde(skip)]
    pub function_call_id: Option<String>,
}

impl StructuredError {
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::with_wire_code(code.as_str(), message)
    }

    fn with_wire_code(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message_index: None,
            path: None,
            component_id: None,
            component: None,
            expected: None,
            got: None,
            hint: None,
            message: message.into(),
            category: None,
            surface_id: None,
            function_call_id: None,
        }
    }

    #[must_use]
    pub fn with_category(mut self, category: ErrorCategory) -> Self {
        self.category = Some(category);
        self
    }

    #[must_use]
    pub fn with_message_index(mut self, index: usize) -> Self {
        self.message_index = Some(index);
        self
    }

    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    #[must_use]
    pub fn with_component(mut self, id: impl Into<String>, component: impl Into<String>) -> Self {
        self.component_id = Some(id.into());
        self.component = Some(component.into());
        self
    }

    #[must_use]
    pub fn with_expectation(mut self, expected: impl Into<String>, got: impl Into<String>) -> Self {
        self.expected = Some(expected.into());
        self.got = Some(got.into());
        self
    }

    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    #[must_use]
    pub fn with_surface_id(mut self, surface_id: impl Into<String>) -> Self {
        self.surface_id = Some(surface_id.into());
        self
    }

    #[must_use]
    pub fn with_function_call_id(mut self, function_call_id: impl Into<String>) -> Self {
        self.function_call_id = Some(function_call_id.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationErrorDetail {
    pub code: ErrorCode,
    pub message: String,
    pub path: Option<String>,
    pub surface_id: Option<String>,
    pub component_id: Option<String>,
    pub component: Option<String>,
    pub hint: Option<String>,
}

impl ValidationErrorDetail {
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            path: None,
            surface_id: None,
            component_id: None,
            component: None,
            hint: None,
        }
    }

    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    #[must_use]
    pub fn with_surface_id(mut self, surface_id: impl Into<String>) -> Self {
        self.surface_id = Some(surface_id.into());
        self
    }

    #[must_use]
    pub fn with_component_id(mut self, component_id: impl Into<String>) -> Self {
        self.component_id = Some(component_id.into());
        self
    }

    #[must_use]
    pub fn with_component(mut self, component: impl Into<String>) -> Self {
        self.component = Some(component.into());
        self
    }

    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl std::fmt::Display for ValidationErrorDetail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum A2uiError {
    #[error("{message}")]
    Parse { message: String },

    #[error("{0}")]
    Validation(Box<ValidationErrorDetail>),

    #[error("{message}")]
    Integrity {
        message: String,
        surface_id: Option<String>,
        path: Option<String>,
    },

    #[error("{message}")]
    Recursion {
        message: String,
        surface_id: Option<String>,
        path: Option<String>,
    },

    #[error("{message}")]
    Catalog {
        code: ErrorCode,
        message: String,
        surface_id: Option<String>,
    },

    #[error("{message}")]
    Data { message: String },

    #[error("{message}")]
    Expression {
        message: String,
        function_call_id: Option<String>,
    },

    #[error("{message}")]
    State { message: String },

    #[error("{code:?}: {message}")]
    Rpc {
        code: RpcErrorCode,
        message: String,
        function_call_id: Option<String>,
    },
}

impl A2uiError {
    #[must_use]
    pub const fn category(&self) -> ErrorCategory {
        match self {
            Self::Parse { .. } => ErrorCategory::ParseError,
            Self::Validation { .. } => ErrorCategory::ValidationError,
            Self::Integrity { .. } => ErrorCategory::IntegrityError,
            Self::Recursion { .. } => ErrorCategory::RecursionError,
            Self::Catalog { .. } => ErrorCategory::CatalogError,
            Self::Data { .. } => ErrorCategory::DataError,
            Self::Expression { .. } => ErrorCategory::ExpressionError,
            Self::State { .. } => ErrorCategory::StateError,
            Self::Rpc { .. } => ErrorCategory::RpcError,
        }
    }

    #[must_use]
    pub fn matches_category(&self, expected: &str) -> bool {
        let actual = self.category().as_str();
        if actual == expected {
            return true;
        }
        matches!(
            (self.category(), expected),
            (
                ErrorCategory::IntegrityError | ErrorCategory::RecursionError,
                "ValidationError"
            ) | (ErrorCategory::RecursionError, "IntegrityError")
        )
    }

    #[must_use]
    pub fn to_structured(&self) -> StructuredError {
        match self {
            Self::Parse { message } => StructuredError::new(ErrorCode::ValidationFailed, message)
                .with_category(ErrorCategory::ParseError),
            Self::Validation(detail) => {
                let ValidationErrorDetail {
                    code,
                    message,
                    path,
                    surface_id,
                    component_id,
                    component,
                    hint,
                } = detail.as_ref();
                let cat = if *code == ErrorCode::DataError {
                    ErrorCategory::DataError
                } else {
                    ErrorCategory::ValidationError
                };
                let mut err = StructuredError::new(*code, message).with_category(cat);
                err.path.clone_from(path);
                err.surface_id.clone_from(surface_id);
                err.component_id.clone_from(component_id);
                err.component.clone_from(component);
                err.hint.clone_from(hint);
                err
            }
            Self::Integrity {
                message,
                surface_id,
                path,
            } => {
                let mut err = StructuredError::new(ErrorCode::IntegrityError, message)
                    .with_category(ErrorCategory::IntegrityError);
                err.surface_id.clone_from(surface_id);
                err.path.clone_from(path);
                err
            }
            Self::Recursion {
                message,
                surface_id,
                path,
            } => {
                let mut err = StructuredError::new(ErrorCode::RecursionLimitExceeded, message)
                    .with_category(ErrorCategory::RecursionError);
                err.surface_id.clone_from(surface_id);
                err.path.clone_from(path);
                err
            }
            Self::Catalog {
                code,
                message,
                surface_id,
            } => {
                let mut err =
                    StructuredError::new(*code, message).with_category(ErrorCategory::CatalogError);
                err.surface_id.clone_from(surface_id);
                err
            }
            Self::Data { message } => StructuredError::new(ErrorCode::DataError, message)
                .with_category(ErrorCategory::DataError),
            Self::Expression {
                message,
                function_call_id,
            } => {
                let mut err = StructuredError::new(ErrorCode::ExpressionError, message)
                    .with_category(ErrorCategory::ExpressionError);
                err.function_call_id.clone_from(function_call_id);
                err
            }
            Self::State { message } => StructuredError::new(ErrorCode::IntegrityError, message)
                .with_category(ErrorCategory::StateError),
            Self::Rpc {
                code,
                message,
                function_call_id,
            } => {
                let mut err = StructuredError::with_wire_code(code.as_str(), message)
                    .with_category(ErrorCategory::RpcError);
                err.function_call_id.clone_from(function_call_id);
                err
            }
        }
    }
}
