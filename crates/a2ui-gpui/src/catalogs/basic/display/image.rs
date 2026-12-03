use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::path::Path;
use std::sync::Arc;

use a2ui_core::security::MAX_DATA_URI_BYTES;
use a2ui_core::{MediaUrlKind, ResolvedNode, ResourceLoader, SecurityError};
use gpui_kit::{
    AnyElement, Hsla, Image, ImageFormat, ImageSource, InteractiveElement as _, IntoElement as _,
    ObjectFit, ParentElement as _, Pixels, SharedString, SharedUri, Styled as _, StyledImage as _,
    div, img, px,
};

use crate::a11y::is_node_hidden;
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::state_cache::WidgetStateCache;
use crate::tokens::{GAP_2XS, RADIUS_MEDIA};

const PERCENT_ENCODING_EXPANSION: usize = 3;
const DATA_URI_HEADER_ALLOWANCE: usize = 256;
const MAX_DATA_URI_ENCODED_LEN: usize =
    MAX_DATA_URI_BYTES * PERCENT_ENCODING_EXPANSION + DATA_URI_HEADER_ALLOWANCE;
const BLOCKED_PLACEHOLDER_PADDING: Pixels = px(10.);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ImageVariant {
    Icon,
    Avatar,
    SmallFeature,
    #[default]
    MediumFeature,
    LargeFeature,
    Header,
}

impl From<&str> for ImageVariant {
    fn from(name: &str) -> Self {
        match name {
            "icon" => Self::Icon,
            "avatar" => Self::Avatar,
            "smallFeature" => Self::SmallFeature,
            "largeFeature" => Self::LargeFeature,
            "header" => Self::Header,
            _ => Self::MediumFeature,
        }
    }
}

impl ImageVariant {
    fn height(self) -> Pixels {
        match self {
            Self::Icon => px(24.),
            Self::Avatar => px(40.),
            Self::SmallFeature => px(96.),
            Self::MediumFeature => px(180.),
            Self::LargeFeature => px(280.),
            Self::Header => px(220.),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ImageFit {
    Contain,
    Cover,
    None,
    #[default]
    Fill,
}

impl From<&str> for ImageFit {
    fn from(name: &str) -> Self {
        match name {
            "contain" | "scaleDown" => Self::Contain,
            "cover" => Self::Cover,
            "none" => Self::None,
            _ => Self::Fill,
        }
    }
}

impl From<ImageFit> for ObjectFit {
    fn from(fit: ImageFit) -> Self {
        match fit {
            ImageFit::Contain => Self::Contain,
            ImageFit::Cover => Self::Cover,
            ImageFit::None => Self::None,
            ImageFit::Fill => Self::Fill,
        }
    }
}

#[derive(Debug, Clone)]
enum ResolvedImage {
    AllowlistedRemote(SharedUri),
    DataUri(Arc<Image>),
    WorkspaceFile(Arc<Image>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ImageError {
    Blocked(SecurityError),
    LoadFailed(SecurityError),
}

impl ImageError {
    fn title(&self) -> &'static str {
        match self {
            Self::Blocked(_) => "Image blocked by security policy",
            Self::LoadFailed(_) => "Image load blocked",
        }
    }

    fn reason(&self) -> String {
        match self {
            Self::Blocked(err) | Self::LoadFailed(err) => err.to_string(),
        }
    }
}

fn resolve_image(
    loader: &dyn ResourceLoader,
    cache: &mut WidgetStateCache,
    surface_id: &str,
    raw_url: &str,
) -> Result<ResolvedImage, ImageError> {
    match loader.check_policy(raw_url).map_err(ImageError::Blocked)? {
        MediaUrlKind::Http { .. } => Ok(ResolvedImage::AllowlistedRemote(SharedUri::from(
            raw_url.to_string(),
        ))),
        MediaUrlKind::Data => {
            if raw_url.len() > MAX_DATA_URI_ENCODED_LEN {
                return Err(ImageError::Blocked(oversized_data_uri()));
            }
            let request = LoadRequest {
                surface_id,
                cache_key: format!("a2ui-image-data:{:016x}", hash_of(raw_url)),
                raw_url,
                byte_limit: Some(MAX_DATA_URI_BYTES),
            };
            load_cached(loader, cache, &request, |mime| {
                mime.and_then(ImageFormat::from_mime_type)
                    .unwrap_or(ImageFormat::Png)
            })
            .map(ResolvedImage::DataUri)
        }
        MediaUrlKind::Relative => {
            let request = LoadRequest {
                surface_id,
                cache_key: format!("a2ui-image-file:{raw_url}"),
                raw_url,
                byte_limit: None,
            };
            load_cached(loader, cache, &request, |_| image_format_for_path(raw_url))
                .map(ResolvedImage::WorkspaceFile)
        }
    }
}

struct LoadRequest<'a> {
    surface_id: &'a str,
    cache_key: String,
    raw_url: &'a str,
    byte_limit: Option<usize>,
}

fn load_cached(
    loader: &dyn ResourceLoader,
    cache: &mut WidgetStateCache,
    request: &LoadRequest<'_>,
    format_for: impl FnOnce(Option<&str>) -> ImageFormat,
) -> Result<Arc<Image>, ImageError> {
    if let Some(cached) = cache.get_custom::<Arc<Image>>(request.surface_id, &request.cache_key) {
        return Ok(Arc::clone(cached));
    }
    let resource = loader
        .load(request.raw_url)
        .map_err(ImageError::LoadFailed)?;
    if request
        .byte_limit
        .is_some_and(|limit| resource.bytes.len() > limit)
    {
        return Err(ImageError::Blocked(oversized_data_uri()));
    }
    let format = format_for(resource.mime_type.as_deref());
    let image = Arc::new(Image::from_bytes(format, resource.bytes));
    cache.get_or_insert_custom(request.surface_id, &request.cache_key, || {
        Arc::clone(&image)
    });
    Ok(image)
}

fn oversized_data_uri() -> SecurityError {
    SecurityError::InvalidDataUri {
        reason: format!("data URI exceeds {MAX_DATA_URI_BYTES} bytes"),
    }
}

fn hash_of(value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn image_format_for_path(path: &str) -> ImageFormat {
    let extension = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("svg") => ImageFormat::Svg,
        Some("jpg" | "jpeg") => ImageFormat::Jpeg,
        Some("webp") => ImageFormat::Webp,
        _ => ImageFormat::Png,
    }
}

pub struct ImageComponent;

impl RenderComponent for ImageComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let raw_url = node.prop_str("url").unwrap_or_default();
        let height =
            ImageVariant::from(node.prop_str("variant").as_deref().unwrap_or_default()).height();
        let fit = ImageFit::from(node.prop_str("fit").as_deref().unwrap_or_default());

        let loader = ctx.runtime.read(ctx.app).resource_loader();
        let surface_id = ctx.surface_id.clone();
        let resolved = ctx
            .with_cache(|cache, _, _| resolve_image(loader.as_ref(), cache, &surface_id, &raw_url));

        let (source, object_fit): (ImageSource, ObjectFit) = match resolved {
            Ok(ResolvedImage::AllowlistedRemote(uri)) => (uri.into(), ObjectFit::Contain),
            Ok(ResolvedImage::DataUri(image)) => (image.into(), fit.into()),
            Ok(ResolvedImage::WorkspaceFile(image)) => (image.into(), ObjectFit::Contain),
            Err(err) => {
                let theme = ctx.theme();
                return render_blocked_placeholder(
                    &node.instance_id,
                    err.title(),
                    &err.reason(),
                    BlockedColors {
                        border: theme.border,
                        bg: theme.muted,
                        fg: theme.muted_foreground,
                    },
                );
            }
        };

        div()
            .id(SharedString::from(format!(
                "a2ui-image:{}",
                node.instance_id
            )))
            .overflow_hidden()
            .rounded(RADIUS_MEDIA)
            .child(img(source).h(height).w_full().object_fit(object_fit))
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
struct BlockedColors {
    border: Hsla,
    bg: Hsla,
    fg: Hsla,
}

fn render_blocked_placeholder(
    instance_id: &str,
    title: &str,
    reason: &str,
    colors: BlockedColors,
) -> AnyElement {
    div()
        .id(SharedString::from(format!(
            "a2ui-media-blocked:{instance_id}"
        )))
        .flex()
        .flex_col()
        .gap(GAP_2XS)
        .p(BLOCKED_PLACEHOLDER_PADDING)
        .rounded(RADIUS_MEDIA)
        .border_1()
        .border_color(colors.border)
        .bg(colors.bg)
        .child(
            div()
                .text_xs()
                .text_color(colors.fg)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(colors.fg)
                .child(reason.to_string()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use a2ui_core::WorkspaceResourceLoader;

    use super::*;

    fn base64(bytes: &[u8]) -> String {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                chunk.get(1).copied().unwrap_or(0),
                chunk.get(2).copied().unwrap_or(0),
            ];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            for (ix, shift) in [18, 12, 6, 0].into_iter().enumerate() {
                if ix <= chunk.len() {
                    out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    #[test]
    fn remote_image_outside_allowlist_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let loader = WorkspaceResourceLoader::new(dir.path()).unwrap();
        let mut cache = WidgetStateCache::new();

        let result = resolve_image(&loader, &mut cache, "s", "https://evil.example/pixel.png");

        assert!(matches!(
            result,
            Err(ImageError::Blocked(SecurityError::DomainNotAllowed { host })) if host == "evil.example"
        ));
    }

    #[test]
    fn remote_image_on_allowlist_is_handed_to_gpui() {
        let dir = tempfile::tempdir().unwrap();
        let loader = WorkspaceResourceLoader::new(dir.path())
            .unwrap()
            .with_allowed_domain("cdn.example");
        let mut cache = WidgetStateCache::new();

        let result = resolve_image(&loader, &mut cache, "s", "https://cdn.example/logo.png");

        assert!(matches!(result, Ok(ResolvedImage::AllowlistedRemote(_))));
    }

    #[test]
    fn oversized_data_uri_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let loader = WorkspaceResourceLoader::new(dir.path()).unwrap();
        let mut cache = WidgetStateCache::new();
        let payload = vec![0u8; MAX_DATA_URI_BYTES + 3];
        let uri = format!("data:image/png;base64,{}", base64(&payload));

        let result = resolve_image(&loader, &mut cache, "s", &uri);

        assert!(matches!(
            result,
            Err(ImageError::Blocked(SecurityError::InvalidDataUri { .. })
                | ImageError::LoadFailed(SecurityError::InvalidDataUri { .. }))
        ));
    }

    #[test]
    fn data_uri_beyond_encoded_limit_is_rejected_before_decoding() {
        let dir = tempfile::tempdir().unwrap();
        let loader = WorkspaceResourceLoader::new(dir.path()).unwrap();
        let mut cache = WidgetStateCache::new();
        let uri = format!("data:text/plain,{}", "a".repeat(MAX_DATA_URI_ENCODED_LEN));

        let result = resolve_image(&loader, &mut cache, "s", &uri);

        assert!(matches!(
            result,
            Err(ImageError::Blocked(SecurityError::InvalidDataUri { .. })
                | ImageError::LoadFailed(SecurityError::InvalidDataUri { .. }))
        ));
    }

    #[test]
    fn small_data_uri_decodes_with_its_mime_format() {
        let dir = tempfile::tempdir().unwrap();
        let loader = WorkspaceResourceLoader::new(dir.path()).unwrap();
        let mut cache = WidgetStateCache::new();
        let uri = format!("data:image/jpeg;base64,{}", base64(b"jpeg"));

        let result = resolve_image(&loader, &mut cache, "s", &uri);

        let Ok(ResolvedImage::DataUri(image)) = result else {
            panic!("expected inline image, got {result:?}");
        };
        assert_eq!(image.format, ImageFormat::Jpeg);
    }

    #[test]
    fn uppercase_extension_is_accepted() {
        assert_eq!(image_format_for_path("assets/LOGO.SVG"), ImageFormat::Svg);
        assert_eq!(image_format_for_path("photo.JPG"), ImageFormat::Jpeg);
        assert_eq!(image_format_for_path("photo.Jpeg"), ImageFormat::Jpeg);
        assert_eq!(image_format_for_path("still.WEBP"), ImageFormat::Webp);
        assert_eq!(image_format_for_path("shot.PNG"), ImageFormat::Png);

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("LOGO.SVG"), "<svg/>").unwrap();
        let loader = WorkspaceResourceLoader::new(dir.path()).unwrap();
        let mut cache = WidgetStateCache::new();

        let result = resolve_image(&loader, &mut cache, "s", "LOGO.SVG");

        let Ok(ResolvedImage::WorkspaceFile(image)) = result else {
            panic!("expected local image, got {result:?}");
        };
        assert_eq!(image.format, ImageFormat::Svg);
    }

    #[test]
    fn local_image_is_read_once_and_served_from_cache() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("chart.png");
        std::fs::write(&file, b"png-bytes").unwrap();
        let loader = WorkspaceResourceLoader::new(dir.path()).unwrap();
        let mut cache = WidgetStateCache::new();

        let first = resolve_image(&loader, &mut cache, "s", "chart.png");
        std::fs::write(&file, b"changed-on-disk").unwrap();
        let second = resolve_image(&loader, &mut cache, "s", "chart.png");

        let (Ok(ResolvedImage::WorkspaceFile(a)), Ok(ResolvedImage::WorkspaceFile(b))) =
            (first, second)
        else {
            panic!("expected two local images");
        };
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(b.bytes, b"png-bytes");
    }

    #[test]
    fn workspace_escape_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let loader = WorkspaceResourceLoader::new(dir.path()).unwrap();
        let mut cache = WidgetStateCache::new();

        let result = resolve_image(&loader, &mut cache, "s", "../outside.png");

        assert!(matches!(
            result,
            Err(ImageError::Blocked(
                SecurityError::PathEscapesWorkspace { .. }
            ))
        ));
    }
}
