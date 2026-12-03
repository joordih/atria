use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};

const PROTOTYPE_POLLUTION_SEGMENTS: [&str; 3] = ["__proto__", "constructor", "prototype"];

#[must_use]
pub fn decode_pointer_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    let bytes = segment.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'~' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'1' => {
                    out.push('/');
                    i += 2;
                    continue;
                }
                b'0' => {
                    out.push('~');
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        if let Some(ch) = segment[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

#[must_use]
pub fn encode_pointer_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for ch in segment.chars() {
        match ch {
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            other => out.push(other),
        }
    }
    out
}

pub fn validate_pointer_syntax(path: &str, require_leading_slash: bool) -> Result<(), A2uiError> {
    if !path.is_empty() && require_leading_slash && !path.starts_with('/') {
        return Err(A2uiError::Validation(Box::new(
            ValidationErrorDetail::new(
                ErrorCode::ValidationFailed,
                format!("Invalid path syntax '{path}': must start with '/'"),
            )
            .with_path("/path"),
        )));
    }
    let bytes = path.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'~' {
            if !matches!(bytes.get(i + 1), Some(b'0' | b'1')) {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        format!("Invalid path syntax '{path}': bad '~' escape"),
                    )
                    .with_path("/path"),
                )));
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    Ok(())
}

pub fn parse_pointer_segments(path: &str) -> Result<Vec<String>, A2uiError> {
    let mut segments = Vec::new();
    for raw in path.split('/') {
        if raw.is_empty() {
            continue;
        }
        let decoded = decode_pointer_segment(raw);
        if PROTOTYPE_POLLUTION_SEGMENTS.contains(&decoded.as_str()) {
            return Err(A2uiError::Data {
                message: format!("Forbidden path segment '{decoded}' in '{path}'"),
            });
        }
        segments.push(decoded);
    }
    Ok(segments)
}

#[must_use]
pub fn format_pointer(segments: &[String]) -> String {
    if segments.is_empty() {
        return "/".to_string();
    }
    let mut out = String::new();
    for seg in segments {
        out.push('/');
        out.push_str(&encode_pointer_segment(seg));
    }
    out
}

#[must_use]
pub fn parse_rfc6901_array_index(seg: &str) -> Option<usize> {
    if seg == "0" {
        return Some(0);
    }
    let bytes = seg.as_bytes();
    if bytes.is_empty() || bytes[0] == b'0' || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    seg.parse::<usize>().ok()
}
