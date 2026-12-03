use serde_json::{Number, Value};
use unicode_ident::{is_xid_continue, is_xid_start};

use crate::error::A2uiError;
use crate::expressions::parser::ExprParser;

impl ExprParser<'_> {
    pub(super) fn parse_uax31_ident(&mut self) -> Result<String, A2uiError> {
        let Some(first) = self.peek() else {
            return Err(A2uiError::Parse {
                message: "Expected identifier, found end of input".to_string(),
            });
        };
        if first != '_' && !is_xid_start(first) {
            return Err(A2uiError::Parse {
                message: format!("Unexpected characters '{first}' where identifier expected"),
            });
        }
        let mut ident = String::new();
        ident.push(first);
        self.pos += 1;
        while let Some(c) = self.peek() {
            if is_xid_continue(c) {
                ident.push(c);
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(ident)
    }

    pub(super) fn parse_dot_relative_path(&mut self) -> Result<String, A2uiError> {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c.is_whitespace() || matches!(c, '}' | ',' | ')' | ':') {
                break;
            }
            if c == '(' {
                return Err(A2uiError::Parse {
                    message: format!("Invalid function name '{out}'"),
                });
            }
            if is_xid_continue(c) || matches!(c, '.' | '/' | '-' | '~') {
                out.push(c);
                self.pos += 1;
            } else {
                return Err(A2uiError::Parse {
                    message: format!("Unexpected characters '{c}' in path"),
                });
            }
        }
        Ok(out)
    }

    pub(super) fn looks_like_invalid_function_call(&self) -> bool {
        let mut i = self.pos;
        while i < self.chars.len() {
            let c = self.chars[i];
            if c == '(' {
                return i > self.pos;
            }
            if c.is_whitespace() || matches!(c, '}' | ',' | ')' | ':') {
                return false;
            }
            i += 1;
        }
        false
    }

    pub(super) fn parse_path_token(&mut self, is_absolute: bool) -> Result<String, A2uiError> {
        let mut out = String::new();
        if is_absolute {
            out.push('/');
            self.pos += 1;
        }
        while let Some(c) = self.peek() {
            if c.is_whitespace() || matches!(c, '}' | ',' | ')' | ':') {
                break;
            }
            if c == '(' {
                return Err(A2uiError::Parse {
                    message: format!("Invalid function name '{out}'"),
                });
            }
            if c == '/' {
                out.push('/');
                self.pos += 1;
                continue;
            }
            if c == '~' {
                out.push('~');
                self.pos += 1;
                match self.peek() {
                    Some(d @ ('0' | '1')) => {
                        out.push(d);
                        self.pos += 1;
                    }
                    _ => {
                        return Err(A2uiError::Parse {
                            message: "Unexpected characters '~' escape in JSON pointer".to_string(),
                        });
                    }
                }
                continue;
            }
            if is_xid_continue(c) || c == '-' || c == '.' {
                out.push(c);
                self.pos += 1;
                continue;
            }
            return Err(A2uiError::Parse {
                message: format!("Unexpected characters '{c}' in path"),
            });
        }
        if out.is_empty() {
            return Err(A2uiError::Parse {
                message: "Empty path expression".to_string(),
            });
        }
        Ok(out)
    }

    pub(super) fn parse_quoted_string(&mut self, quote: char) -> Result<String, A2uiError> {
        self.pos += 1;
        let mut out = String::new();
        while let Some(c) = self.next() {
            if c == quote {
                return Ok(out);
            }
            if c == '\\' {
                let Some(esc) = self.next() else {
                    return Err(A2uiError::Parse {
                        message: "Unterminated escape in string literal".to_string(),
                    });
                };
                match esc {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    '\\' => out.push('\\'),
                    '\'' => out.push('\''),
                    '"' => out.push('"'),
                    other => out.push(other),
                }
            } else {
                out.push(c);
            }
        }
        Err(A2uiError::Parse {
            message: "Unterminated string literal in expression".to_string(),
        })
    }

    pub(super) fn parse_number(&mut self) -> Result<Value, A2uiError> {
        let start = self.pos;
        if matches!(self.peek(), Some('+' | '-')) {
            self.pos += 1;
        }
        let mut has_digits = false;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            has_digits = true;
            self.pos += 1;
        }
        if self.peek() == Some('.') {
            self.pos += 1;
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                has_digits = true;
                self.pos += 1;
            }
            if self.peek() == Some('.') {
                return Err(A2uiError::Parse {
                    message: "Invalid number literal: multiple decimal points".to_string(),
                });
            }
        }
        if !has_digits {
            return Err(A2uiError::Parse {
                message: "Invalid number literal".to_string(),
            });
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err(A2uiError::Parse {
                    message: "Invalid number literal: missing exponent digits".to_string(),
                });
            }
        }

        let raw: String = self.chars[start..self.pos].iter().collect();
        let clean = raw.strip_prefix('+').unwrap_or(&raw);
        let parsed: f64 = clean.parse().map_err(|_| A2uiError::Parse {
            message: format!("Invalid number literal '{raw}'"),
        })?;
        if !parsed.is_finite() {
            return Err(A2uiError::Parse {
                message: format!("Number literal '{raw}' out of range"),
            });
        }
        if parsed == 0.0 {
            return Ok(Value::Number(Number::from(0)));
        }
        if parsed.fract() == 0.0
            && !clean.contains('.')
            && !clean.contains(['e', 'E'])
            && let Ok(i) = clean.parse::<i64>()
        {
            return Ok(Value::Number(Number::from(i)));
        }
        if parsed.fract() == 0.0 && parsed >= (i64::MIN as f64) && parsed <= (i64::MAX as f64) {
            #[allow(clippy::cast_possible_truncation)]
            let i = parsed as i64;
            return Ok(Value::Number(Number::from(i)));
        }
        let num = Number::from_f64(parsed).ok_or_else(|| A2uiError::Parse {
            message: format!("Number literal '{raw}' out of range"),
        })?;
        Ok(Value::Number(num))
    }
}
