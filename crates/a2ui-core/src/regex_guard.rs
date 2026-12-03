use crate::error::A2uiError;
use crate::regex_guard::charset::CharSet;
use crate::regex_guard::parser::parse_pattern;
use crate::regex_guard::safety::check_safety;
use crate::regex_guard::translate::translate_pattern;

mod charset;
mod parser;
mod safety;
mod translate;

pub const MAX_REGEX_PATTERN_CODE_POINTS: usize = 256;

pub const MAX_REGEX_INPUT_CODE_POINTS: usize = 4_096;

#[derive(Debug, Clone)]
pub struct SafeRegex {
    compiled: fancy_regex::Regex,
}

impl SafeRegex {
    pub fn compile(pattern: &str) -> Result<Self, A2uiError> {
        if pattern.chars().count() > MAX_REGEX_PATTERN_CODE_POINTS {
            return Err(A2uiError::Expression {
                message: format!(
                    "PATTERN_TOO_LONG: regex pattern exceeds {MAX_REGEX_PATTERN_CODE_POINTS} code points"
                ),
                function_call_id: None,
            });
        }

        let chars: Vec<char> = pattern.chars().collect();
        let ast = parse_pattern(&chars)?;
        check_safety(&ast)?;

        let translated = translate_pattern(pattern)?;
        let compiled = fancy_regex::Regex::new(&translated).map_err(|e| A2uiError::Expression {
            message: format!("UNSUPPORTED_SYNTAX: failed to compile regex: {e}"),
            function_call_id: None,
        })?;

        Ok(Self { compiled })
    }

    #[must_use]
    pub fn is_match(&self, input: &str) -> bool {
        if input.chars().count() > MAX_REGEX_INPUT_CODE_POINTS {
            return false;
        }
        self.compiled.is_match(input).unwrap_or(false)
    }
}

fn unsupported(reason: impl Into<String>) -> A2uiError {
    A2uiError::Expression {
        message: format!("UNSUPPORTED_SYNTAX: {}", reason.into()),
        function_call_id: None,
    }
}

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Assertion,
    Atom(CharSet),
    Group(Box<Node>),
    Quantified {
        inner: Box<Node>,
        min: usize,
        max: Option<usize>,
    },
    Concat(Vec<Node>),
    Alt(Vec<Node>),
}
