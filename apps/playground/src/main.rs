mod app;
mod fixtures;
mod view;
mod workspace;

use gpui_kit::assets::AllAssets;
use gpui_kit::{AppContext as _, WindowOptions};

use crate::app::PlaygroundApp;

const DARK_FLAG: &str = "--dark";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dark_mode = args.iter().any(|arg| arg == DARK_FLAG);
    let initial_file = args.into_iter().find(|arg| !arg.starts_with("--"));
    gpui_kit::application()
        .with_assets(AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if let Err(err) = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| PlaygroundApp::new(window, initial_file, dark_mode, cx))
            }) {
                tracing::error!(error = %err, "playground window could not be opened");
            }
        });
}
