pub mod callout;
pub mod chart;
pub mod code_block;
pub mod editorial;
pub mod metric;
pub mod table;

use a2ui_core::REPORT_CATALOG_ID;

use crate::catalog_api::{CatalogBuilder, RegisteredCatalog};

#[must_use]
pub fn build_report_catalog() -> RegisteredCatalog {
    CatalogBuilder::new(REPORT_CATALOG_ID)
        .with_alias("report")
        .component("Chart", chart::ChartComponent)
        .component("Metric", metric::MetricComponent)
        .component("Table", table::TableComponent)
        .component("CodeBlock", code_block::CodeBlockComponent)
        .component("Callout", callout::CalloutComponent)
        .component("Page", editorial::PageComponent)
        .component("Hero", editorial::HeroComponent)
        .component("Section", editorial::SectionComponent)
        .component("Grid", editorial::GridComponent)
        .build()
}
