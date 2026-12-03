use std::borrow::Cow;

use gpui_kit::{App, Global};

pub const ARTIFACT_FONT_FAMILY: &str = "Geist";

const GEIST_FACES: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Geist-Regular.ttf"),
    include_bytes!("../assets/fonts/Geist-Medium.ttf"),
    include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Geist-Bold.ttf"),
];

struct ArtifactFontsRegistered;

impl Global for ArtifactFontsRegistered {}

pub fn register_artifact_fonts(cx: &mut App) {
    if cx.has_global::<ArtifactFontsRegistered>() {
        return;
    }
    let faces = GEIST_FACES
        .iter()
        .map(|face| Cow::Borrowed(*face))
        .collect();
    if let Err(err) = cx.text_system().add_fonts(faces) {
        tracing::warn!(error = %err, "artifact font could not be registered; using the system font");
    }
    cx.set_global(ArtifactFontsRegistered);
}
