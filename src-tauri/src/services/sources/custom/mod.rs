pub mod arena_scans;
pub mod asura_scans;
pub mod demonic_scans;

use crate::services::sources::types::MangaSource;
use std::sync::Arc;

pub fn trusted_source_adapters() -> Vec<Arc<dyn MangaSource>> {
    vec![
        Arc::new(demonic_scans::DemonicScansSource),
        Arc::new(asura_scans::AsuraScansSource),
        Arc::new(arena_scans::ArenaScansSource),
    ]
}
