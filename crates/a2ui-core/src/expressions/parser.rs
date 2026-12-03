use serde_json::{Map, Value};
use unicode_ident::is_xid_start;

use crate::error::A2uiError;
use crate::expressions::{ExpressionPart, MAX_EXPRESSION_DEPTH};

mod tokens;

pub(super) fn parse_template_chars(chars: &[char]) -> Result<Vec<ExpressionPart>, A2uiError> {
    let mut parser = ExprParser { chars, pos: 0 };
    parser.parse_template(0)
}

struct ExprParser<'a> {
    chars: &'a [char],
    pos: usize,
}

impl ExprParser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_template(&mut self, depth: usize) -> Result<Vec<ExpressionPart>, A2uiError> {
        let mut raw_parts = Vec::new();
        let mut lit = String::new();

        while let Some(ch) = self.peek() {
            if ch == '\\' && self.peek_at(1) == Some('$') && self.peek_at(2) == Some('{') {
                lit.push_str("${");
                self.pos += 3;
                continue;
            }
            if ch == '$' && self.peek_at(1) == Some('{') {
                if !lit.is_empty() {
                    raw_parts.push(ExpressionPart::Literal(std::mem::take(&mut lit)));
                }
                self.pos += 2;
                if let Some(expr_part) = self.parse_interpolated_expr(depth + 1)? {
                    raw_parts.push(expr_part);
                }
                continue;
            }
            lit.push(ch);
            self.pos += 1;
        }
        if !lit.is_empty() {
            raw_parts.push(ExpressionPart::Literal(lit));
        }

        let mut out: Vec<ExpressionPart> = Vec::with_capacity(raw_parts.len());
        for part in raw_parts {
            match part {
                ExpressionPart::Literal(s) => {
                    if s.is_empty() {
                        continue;
                    }
                    if let Some(ExpressionPart::Literal(prev)) = out.last_mut() {
                        prev.push_str(&s);
                    } else {
                        out.push(ExpressionPart::Literal(s));
                    }
                }
                other => out.push(other),
            }
        }
        Ok(out)
    }

    fn parse_interpolated_expr(
        &mut self,
        depth: usize,
    ) -> Result<Option<ExpressionPart>, A2uiError> {
        if depth > MAX_EXPRESSION_DEPTH {
            return Err(A2uiError::Parse {
                message: "Max recursion depth exceeded".to_string(),
            });
        }
        self.skip_ws();
        let part_opt = if self.peek() == Some('$') && self.peek_at(1) == Some('{') {
            self.pos += 2;
            self.parse_interpolated_expr(depth + 1)?
        } else {
            let expr_val = self.parse_expr_value(depth, true)?;
            match expr_val {
                Value::Null => None,
                Value::Object(ref obj) if obj.contains_key("@path") => obj
                    .get("@path")
                    .and_then(Value::as_str)
                    .map(|p| ExpressionPart::Path(p.to_string())),
                Value::Object(ref obj) if obj.contains_key("@call") => {
                    let name = obj
                        .get("@call")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let args = obj
                        .get("args")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    Some(ExpressionPart::Call { name, args })
                }
                Value::String(s) => Some(ExpressionPart::Literal(s)),
                other => Some(ExpressionPart::Value(other)),
            }
        };

        self.skip_ws();
        if self.peek() != Some('}') {
            let msg = if self.peek().is_none() {
                "Unclosed interpolation: expected '}'".to_string()
            } else {
                let found = self
                    .peek()
                    .map_or_else(|| "end of input".to_string(), |c| format!("'{c}'"));
                format!("Unexpected characters {found} in expression; expected '}}'")
            };
            return Err(A2uiError::Parse { message: msg });
        }
        self.pos += 1;
        Ok(part_opt)
    }

    fn parse_expr_value(
        &mut self,
        depth: usize,
        allow_nested_template: bool,
    ) -> Result<Value, A2uiError> {
        if depth > MAX_EXPRESSION_DEPTH {
            return Err(A2uiError::Parse {
                message: "Max recursion depth exceeded".to_string(),
            });
        }
        self.skip_ws();
        let Some(ch) = self.peek() else {
            return Err(A2uiError::Parse {
                message: "Unclosed interpolation: unexpected end of expression".to_string(),
            });
        };

        if ch == '$' && self.peek_at(1) == Some('{') {
            self.pos += 2;
            let inner = self.parse_interpolated_expr(depth + 1)?;
            return Ok(match inner {
                None => Value::String(String::new()),
                Some(ExpressionPart::Literal(s)) => Value::String(s),
                Some(ExpressionPart::Value(v)) => v,
                Some(ExpressionPart::Path(p)) => {
                    let mut m = Map::new();
                    m.insert("@path".to_string(), Value::String(p));
                    Value::Object(m)
                }
                Some(ExpressionPart::Call { name, args }) => {
                    let mut m = Map::new();
                    m.insert("@call".to_string(), Value::String(name));
                    m.insert("args".to_string(), Value::Object(args));
                    Value::Object(m)
                }
            });
        }

        if ch == '\'' || ch == '"' {
            let raw = self.parse_quoted_string(ch)?;
            if allow_nested_template && raw.contains("${") {
                let chars: Vec<char> = raw.chars().collect();
                let mut sub = ExprParser {
                    chars: &chars,
                    pos: 0,
                };
                let parts = sub.parse_template(depth)?;
                if parts.is_empty() {
                    return Ok(Value::String(String::new()));
                }
                if parts.len() == 1 {
                    match &parts[0] {
                        ExpressionPart::Literal(s) => return Ok(Value::String(s.clone())),
                        ExpressionPart::Value(v) => return Ok(v.clone()),
                        ExpressionPart::Path(p) => {
                            let mut m = Map::new();
                            m.insert("@path".to_string(), Value::String(p.clone()));
                            return Ok(Value::Object(m));
                        }
                        ExpressionPart::Call { name, args } => {
                            let mut m = Map::new();
                            m.insert("@call".to_string(), Value::String(name.clone()));
                            m.insert("args".to_string(), Value::Object(args.clone()));
                            return Ok(Value::Object(m));
                        }
                    }
                }
                let mut args = Map::new();
                args.insert("value".to_string(), Value::String(raw));
                let mut call = Map::new();
                call.insert(
                    "@call".to_string(),
                    Value::String("formatString".to_string()),
                );
                call.insert("args".to_string(), Value::Object(args));
                return Ok(Value::Object(call));
            }
            return Ok(Value::String(raw));
        }

        if ch.is_ascii_digit()
            || ((ch == '+' || ch == '-')
                && self.peek_at(1).is_some_and(|n| {
                    n.is_ascii_digit()
                        || (n == '.' && self.peek_at(2).is_some_and(|d| d.is_ascii_digit()))
                }))
            || (ch == '.' && self.peek_at(1).is_some_and(|n| n.is_ascii_digit()))
        {
            return self.parse_number();
        }

        if ch == '/' {
            let path = self.parse_path_token(true)?;
            let mut m = Map::new();
            m.insert("@path".to_string(), Value::String(path));
            return Ok(Value::Object(m));
        }

        if ch == '.' || ch == '-' {
            let path = self.parse_dot_relative_path()?;
            let mut m = Map::new();
            m.insert("@path".to_string(), Value::String(path));
            return Ok(Value::Object(m));
        }

        if ch == '@' {
            self.pos += 1;
            let ident = self.parse_uax31_ident()?;
            let fn_name = format!("@{ident}");
            self.skip_ws();
            if self.peek() != Some('(') {
                return Err(A2uiError::Parse {
                    message: format!("Expected '(' after system function '{fn_name}'"),
                });
            }
            let args = self.parse_call_args(depth + 1)?;
            let mut m = Map::new();
            m.insert("@call".to_string(), Value::String(fn_name));
            m.insert("args".to_string(), Value::Object(args));
            return Ok(Value::Object(m));
        }

        if ch == '_' || is_xid_start(ch) {
            let save = self.pos;
            let ident = self.parse_uax31_ident()?;
            self.skip_ws();
            if self.peek() == Some('(') {
                let args = self.parse_call_args(depth + 1)?;
                let mut m = Map::new();
                m.insert("@call".to_string(), Value::String(ident));
                m.insert("args".to_string(), Value::Object(args));
                return Ok(Value::Object(m));
            }
            if ident == "true" && !matches!(self.peek(), Some('/' | '.' | '-')) {
                return Ok(Value::Bool(true));
            }
            if ident == "false" && !matches!(self.peek(), Some('/' | '.' | '-')) {
                return Ok(Value::Bool(false));
            }
            if ident == "null" && !matches!(self.peek(), Some('/' | '.' | '-')) {
                return Ok(Value::Null);
            }
            self.pos = save;
            let path = self.parse_path_token(false)?;
            let mut m = Map::new();
            m.insert("@path".to_string(), Value::String(path));
            return Ok(Value::Object(m));
        }

        if self.looks_like_invalid_function_call() {
            return Err(A2uiError::Parse {
                message: format!("Invalid function name starting at '{ch}'"),
            });
        }

        Err(A2uiError::Parse {
            message: format!("Unexpected characters '{ch}' in expression"),
        })
    }

    fn parse_call_args(&mut self, depth: usize) -> Result<Map<String, Value>, A2uiError> {
        if depth > MAX_EXPRESSION_DEPTH {
            return Err(A2uiError::Parse {
                message: "Max recursion depth exceeded".to_string(),
            });
        }
        self.pos += 1;
        let mut args = Map::new();
        self.skip_ws();
        if self.peek() == Some(')') {
            self.pos += 1;
            return Ok(args);
        }
        loop {
            self.skip_ws();
            if self.peek() == Some(':') {
                return Err(A2uiError::Parse {
                    message: "Expected argument name before ':'".to_string(),
                });
            }
            if self.peek().is_none_or(|c| c != '_' && !is_xid_start(c)) {
                return Err(A2uiError::Parse {
                    message:
                        "Expected ':' after argument name; positional arguments are not allowed"
                            .to_string(),
                });
            }
            let arg_name = self.parse_uax31_ident()?;
            self.skip_ws();
            if self.peek() != Some(':') {
                return Err(A2uiError::Parse {
                    message: format!(
                        "Expected ':' after argument name '{arg_name}'; positional arguments are not allowed"
                    ),
                });
            }
            self.pos += 1;
            let raw_val = self.parse_expr_value(depth, true)?;
            let arg_val = if raw_val.is_null() {
                Value::String(String::new())
            } else {
                raw_val
            };
            args.insert(arg_name, arg_val);
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(')') {
                        self.pos += 1;
                        break;
                    }
                }
                Some(')') => {
                    self.pos += 1;
                    break;
                }
                _ => {
                    return Err(A2uiError::Parse {
                        message: "Expected ',' or ')' after function arguments".to_string(),
                    });
                }
            }
        }
        Ok(args)
    }
}
