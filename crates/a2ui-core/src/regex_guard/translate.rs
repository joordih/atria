use crate::error::A2uiError;
use crate::regex_guard::unsupported;

const UNICODE_WHITESPACE_CLASS: &str =
    r"\t\n\x0B\f\r \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000\uFEFF";

pub(super) fn translate_pattern(pattern: &str) -> Result<String, A2uiError> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() * 2);
    let mut in_class = false;
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' {
            i += 1;
            let Some(&esc) = chars.get(i) else {
                return Err(unsupported("trailing '\\'"));
            };
            i += 1;
            match esc {
                'd' => out.push_str(if in_class { "0-9" } else { "[0-9]" }),
                'D' => out.push_str("[^0-9]"),
                'w' => out.push_str(if in_class {
                    "A-Za-z0-9_"
                } else {
                    "[A-Za-z0-9_]"
                }),
                'W' => out.push_str("[^A-Za-z0-9_]"),
                's' => {
                    if in_class {
                        out.push_str(UNICODE_WHITESPACE_CLASS);
                    } else {
                        out.push('[');
                        out.push_str(UNICODE_WHITESPACE_CLASS);
                        out.push(']');
                    }
                }
                'S' => {
                    out.push_str("[^");
                    out.push_str(UNICODE_WHITESPACE_CLASS);
                    out.push(']');
                }
                'b' if !in_class => {
                    out.push_str(
                        "(?:(?<![A-Za-z0-9_])(?=[A-Za-z0-9_])|(?<=[A-Za-z0-9_])(?![A-Za-z0-9_]))",
                    );
                }
                'B' if !in_class => {
                    out.push_str(
                        "(?:(?<![A-Za-z0-9_])(?![A-Za-z0-9_])|(?<=[A-Za-z0-9_])(?=[A-Za-z0-9_]))",
                    );
                }
                'b' => out.push_str(r"\x08"),
                'v' => out.push_str(r"\x0B"),
                '0' => out.push_str(r"\x00"),
                '/' => out.push('/'),
                '-' if !in_class => out.push('-'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            continue;
        }
        if in_class {
            if ch == ']' {
                in_class = false;
            }
            out.push(ch);
            i += 1;
            continue;
        }
        match ch {
            '[' => {
                in_class = true;
                out.push('[');
            }
            '$' => out.push_str(r"\z"),
            '^' => out.push_str(r"\A"),
            '.' => out.push_str(r"[^\n\r\u2028\u2029]"),
            other => out.push(other),
        }
        i += 1;
    }
    Ok(out)
}
