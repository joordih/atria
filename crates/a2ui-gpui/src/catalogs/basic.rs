pub mod display;
pub mod icons;
pub mod inputs;
pub mod layout;

use a2ui_core::{BASIC_CATALOG_ALT_ID, BASIC_CATALOG_ID};

use crate::catalog_api::{CatalogBuilder, RegisteredCatalog};

#[must_use]
pub fn build_basic_catalog() -> RegisteredCatalog {
    CatalogBuilder::new(BASIC_CATALOG_ID)
        .with_alias(BASIC_CATALOG_ALT_ID)
        .with_alias("basic")
        .component("Column", layout::ColumnComponent)
        .component("Row", layout::RowComponent)
        .component("List", layout::ListComponent)
        .component("Card", layout::CardComponent)
        .component("Divider", layout::DividerComponent)
        .component("Tabs", layout::TabsComponent)
        .component("Modal", layout::ModalComponent)
        .component("Text", display::TextComponent)
        .component("Image", display::ImageComponent)
        .component("Icon", display::IconComponent)
        .component("Video", display::VideoComponent)
        .component("AudioPlayer", display::AudioPlayerComponent)
        .component("Button", inputs::ButtonComponent)
        .component("TextField", inputs::TextFieldComponent)
        .component("CheckBox", inputs::CheckBoxComponent)
        .component("ChoicePicker", inputs::ChoicePickerComponent)
        .component("Slider", inputs::SliderComponent)
        .component("DateTimeInput", inputs::DateTimeInputComponent)
        .build()
}
