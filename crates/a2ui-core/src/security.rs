use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;
use url::Url;

pub const MAX_SVG_PATH_LEN: usize = 16 * 1024;

pub const MAX_DATA_URI_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaUrlKind {
    Http { host: String },
    Data,
    Relative,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SecurityError {
    #[error("invalid media URL '{url}': {reason}")]
    InvalidMediaUrl { url: String, reason: String },

    #[error("invalid SVG path: {reason}")]
    InvalidSvgPath { reason: String },

    #[error("remote domain '{host}' is not in the host allowlist")]
    DomainNotAllowed { host: String },

    #[error("local path '{path}' escapes the confined workspace root")]
    PathEscapesWorkspace { path: String },

    #[error("resource I/O error for '{uri}': {reason}")]
    IoError { uri: String, reason: String },

    #[error("invalid data URI: {reason}")]
    InvalidDataUri { reason: String },
}

pub fn validate_media_url(raw: &str) -> Result<MediaUrlKind, SecurityError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SecurityError::InvalidMediaUrl {
            url: raw.to_string(),
            reason: "URL cannot be empty".to_string(),
        });
    }
    if trimmed.starts_with("//") {
        return Err(SecurityError::InvalidMediaUrl {
            url: raw.to_string(),
            reason: "protocol-relative URLs ('//host') are rejected".to_string(),
        });
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("data:") {
        return Ok(MediaUrlKind::Data);
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let parsed = Url::parse(trimmed).map_err(|e| SecurityError::InvalidMediaUrl {
            url: raw.to_string(),
            reason: e.to_string(),
        })?;
        let Some(host) = parsed.host_str() else {
            return Err(SecurityError::InvalidMediaUrl {
                url: raw.to_string(),
                reason: "HTTP(S) URL must specify a non-empty host".to_string(),
            });
        };
        if host.is_empty() {
            return Err(SecurityError::InvalidMediaUrl {
                url: raw.to_string(),
                reason: "HTTP(S) URL must specify a non-empty host".to_string(),
            });
        }
        return Ok(MediaUrlKind::Http {
            host: host.to_ascii_lowercase(),
        });
    }

    if let Some(colon_idx) = trimmed.find(':') {
        let before_colon = &trimmed[..colon_idx];
        let looks_like_scheme = !before_colon.is_empty()
            && !before_colon.contains(['/', '?', '#'])
            && before_colon
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if looks_like_scheme {
            return Err(SecurityError::InvalidMediaUrl {
                url: raw.to_string(),
                reason: format!("disallowed URI scheme '{before_colon}:'"),
            });
        }
    }

    Ok(MediaUrlKind::Relative)
}

pub fn validate_svg_path(d: &str) -> Result<(), SecurityError> {
    if d.len() > MAX_SVG_PATH_LEN {
        return Err(SecurityError::InvalidSvgPath {
            reason: format!("SVG path exceeds maximum length of {MAX_SVG_PATH_LEN} bytes"),
        });
    }
    if d.trim().is_empty() {
        return Err(SecurityError::InvalidSvgPath {
            reason: "SVG path cannot be empty".to_string(),
        });
    }
    for ch in d.chars() {
        let allowed = matches!(
            ch,
            'M' | 'm'
                | 'L'
                | 'l'
                | 'H'
                | 'h'
                | 'V'
                | 'v'
                | 'C'
                | 'c'
                | 'S'
                | 's'
                | 'Q'
                | 'q'
                | 'T'
                | 't'
                | 'A'
                | 'a'
                | 'Z'
                | 'z'
                | '0'..='9' | '.' | ',' | 'e' | 'E' | '+' | '-'
        ) || ch.is_ascii_whitespace();
        if !allowed {
            return Err(SecurityError::InvalidSvgPath {
                reason: format!("disallowed character '{ch}' in SVG path"),
            });
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedResource {
    pub mime_type: Option<String>,
    pub bytes: Vec<u8>,
}

pub trait ResourceLoader: Send + Sync {
    fn check_policy(&self, uri: &str) -> Result<MediaUrlKind, SecurityError>;

    fn load(&self, uri: &str) -> Result<LoadedResource, SecurityError>;
}

#[derive(Debug, Clone)]
pub struct WorkspaceResourceLoader {
    workspace_root: PathBuf,
    allowed_domains: HashSet<String>,
}

impl WorkspaceResourceLoader {
    pub fn new(workspace_root: impl AsRef<Path>) -> Result<Self, SecurityError> {
        let canonical =
            fs::canonicalize(workspace_root.as_ref()).map_err(|e| SecurityError::IoError {
                uri: workspace_root.as_ref().display().to_string(),
                reason: e.to_string(),
            })?;
        Ok(Self {
            workspace_root: canonical,
            allowed_domains: HashSet::new(),
        })
    }

    #[must_use]
    pub fn with_allowed_domain(mut self, host: impl Into<String>) -> Self {
        self.allowed_domains
            .insert(host.into().trim().to_ascii_lowercase());
        self
    }

    #[must_use]
    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    pub fn resolve_local_path(&self, rel: &str) -> Result<PathBuf, SecurityError> {
        let rel_path = Path::new(rel);
        if rel_path.is_absolute() {
            return Err(SecurityError::PathEscapesWorkspace {
                path: rel.to_string(),
            });
        }
        let joined = self.workspace_root.join(rel_path);
        let canonical = fs::canonicalize(&joined).map_err(|e| SecurityError::IoError {
            uri: rel.to_string(),
            reason: e.to_string(),
        })?;
        if !canonical.starts_with(&self.workspace_root) {
            return Err(SecurityError::PathEscapesWorkspace {
                path: rel.to_string(),
            });
        }
        Ok(canonical)
    }

    #[must_use]
    pub fn is_domain_allowed(&self, host: &str) -> bool {
        self.allowed_domains.contains(&host.to_ascii_lowercase())
    }
}

impl ResourceLoader for WorkspaceResourceLoader {
    fn check_policy(&self, uri: &str) -> Result<MediaUrlKind, SecurityError> {
        let kind = validate_media_url(uri)?;
        match &kind {
            MediaUrlKind::Http { host } => {
                if !self.is_domain_allowed(host) {
                    return Err(SecurityError::DomainNotAllowed { host: host.clone() });
                }
            }
            MediaUrlKind::Relative => {
                let rel_path = Path::new(uri);
                if rel_path.is_absolute() {
                    return Err(SecurityError::PathEscapesWorkspace {
                        path: uri.to_string(),
                    });
                }
                let joined = self.workspace_root.join(rel_path);
                if joined.exists() {
                    let canonical =
                        fs::canonicalize(&joined).map_err(|e| SecurityError::IoError {
                            uri: uri.to_string(),
                            reason: e.to_string(),
                        })?;
                    if !canonical.starts_with(&self.workspace_root) {
                        return Err(SecurityError::PathEscapesWorkspace {
                            path: uri.to_string(),
                        });
                    }
                } else {
                    let mut depth: i32 = 0;
                    for comp in rel_path.components() {
                        match comp {
                            std::path::Component::ParentDir => {
                                depth -= 1;
                                if depth < 0 {
                                    return Err(SecurityError::PathEscapesWorkspace {
                                        path: uri.to_string(),
                                    });
                                }
                            }
                            std::path::Component::Normal(_) => depth += 1,
                            std::path::Component::CurDir => {}
                            std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                                return Err(SecurityError::PathEscapesWorkspace {
                                    path: uri.to_string(),
                                });
                            }
                        }
                    }
                }
            }
            MediaUrlKind::Data => {}
        }
        Ok(kind)
    }

    fn load(&self, uri: &str) -> Result<LoadedResource, SecurityError> {
        let kind = self.check_policy(uri)?;
        match kind {
            MediaUrlKind::Data => decode_data_uri(uri),
            MediaUrlKind::Relative => {
                let path = self.resolve_local_path(uri)?;
                let bytes = fs::read(&path).map_err(|e| SecurityError::IoError {
                    uri: uri.to_string(),
                    reason: e.to_string(),
                })?;
                let mime_type = guess_mime(&path);
                Ok(LoadedResource { mime_type, bytes })
            }
            MediaUrlKind::Http { host } => Err(SecurityError::IoError {
                uri: uri.to_string(),
                reason: format!(
                    "HTTP fetch for allowlisted domain '{host}' must be supplied by the ADE network adapter"
                ),
            }),
        }
    }
}

fn guess_mime(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        "txt" | "md" => "text/plain",
        _ => return None,
    };
    Some(mime.to_string())
}

fn decode_data_uri(uri: &str) -> Result<LoadedResource, SecurityError> {
    let rest = uri
        .trim()
        .strip_prefix("data:")
        .or_else(|| uri.trim().strip_prefix("DATA:"))
        .ok_or_else(|| SecurityError::InvalidDataUri {
            reason: "missing 'data:' prefix".to_string(),
        })?;
    let (meta, payload) = rest
        .split_once(',')
        .ok_or_else(|| SecurityError::InvalidDataUri {
            reason: "missing ',' separator in data URI".to_string(),
        })?;
    let mut is_base64 = false;
    let mut mime_type = None;
    for part in meta.split(';').filter(|s| !s.is_empty()) {
        if part.eq_ignore_ascii_case("base64") {
            is_base64 = true;
        } else if mime_type.is_none() {
            mime_type = Some(part.to_string());
        }
    }
    let bytes = if is_base64 {
        decode_base64(payload.trim())?
    } else {
        percent_decode(payload)?
    };
    if bytes.len() > MAX_DATA_URI_BYTES {
        return Err(SecurityError::InvalidDataUri {
            reason: format!("decoded data URI exceeds {MAX_DATA_URI_BYTES} bytes"),
        });
    }
    Ok(LoadedResource { mime_type, bytes })
}

fn decode_base64(input: &str) -> Result<Vec<u8>, SecurityError> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(4) {
        return Err(SecurityError::InvalidDataUri {
            reason: "invalid base64 length".to_string(),
        });
    }
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.as_chunks::<4>().0 {
        let mut vals = [0u8; 4];
        let mut pad = 0usize;
        for (i, &b) in chunk.iter().enumerate() {
            if b == b'=' {
                pad += 1;
                vals[i] = 0;
            } else if pad > 0 {
                return Err(SecurityError::InvalidDataUri {
                    reason: "unexpected data after base64 padding".to_string(),
                });
            } else {
                vals[i] = match b {
                    b'A'..=b'Z' => b - b'A',
                    b'a'..=b'z' => b - b'a' + 26,
                    b'0'..=b'9' => b - b'0' + 52,
                    b'+' => 62,
                    b'/' => 63,
                    _ => {
                        return Err(SecurityError::InvalidDataUri {
                            reason: "invalid base64 character".to_string(),
                        });
                    }
                };
            }
        }
        let triple = (u32::from(vals[0]) << 18)
            | (u32::from(vals[1]) << 12)
            | (u32::from(vals[2]) << 6)
            | u32::from(vals[3]);
        out.push(((triple >> 16) & 0xFF) as u8);
        if pad < 2 {
            out.push(((triple >> 8) & 0xFF) as u8);
        }
        if pad == 0 {
            out.push((triple & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn percent_decode(input: &str) -> Result<Vec<u8>, SecurityError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(SecurityError::InvalidDataUri {
                    reason: "truncated percent-escape in data URI".to_string(),
                });
            }
            let hi = hex_val(bytes[i + 1]).ok_or_else(|| SecurityError::InvalidDataUri {
                reason: "invalid hex digit in data URI".to_string(),
            })?;
            let lo = hex_val(bytes[i + 2]).ok_or_else(|| SecurityError::InvalidDataUri {
                reason: "invalid hex digit in data URI".to_string(),
            })?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Ok(out)
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
