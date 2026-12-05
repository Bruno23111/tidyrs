pub mod containers;
pub mod dev;
pub mod system;

use crate::config::AppConfig;
use crate::model::{CleanAction, JunkItem, SafetyLevel};
use rayon::prelude::*;

/// Executa todos os scanners de lixo e caches em paralelo, filtrando caminhos ignorados no config.
pub fn scan_all_junk(config: &AppConfig) -> Vec<JunkItem> {
    let scanners: Vec<Box<dyn Fn() -> Vec<JunkItem> + Send + Sync>> = vec![
        Box::new(system::scan_system_junk),
        Box::new(dev::scan_dev_caches),
        Box::new(containers::scan_containers_and_flatpak_unused),
    ];

    let mut items: Vec<JunkItem> = scanners
        .par_iter()
        .flat_map(|s| s())
        .filter(|item| !is_item_ignored(item, config))
        .collect();

    items.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.id.cmp(&b.id))
    });
    items
}

fn is_item_ignored(item: &JunkItem, config: &AppConfig) -> bool {
    if config.ignore_paths.is_empty() {
        return false;
    }
    match &item.action {
        CleanAction::RemovePath(p) | CleanAction::RemoveContents(p) => config.is_ignored(p),
        CleanAction::RemovePaths(ps) | CleanAction::RemoveContentsMany(ps) => {
            !ps.is_empty() && ps.iter().all(|p| config.is_ignored(p))
        }
        CleanAction::RunCommand { .. } => false,
    }
}

pub fn filter_by_safety(items: &[JunkItem], max_level: SafetyLevel) -> Vec<JunkItem> {
    items
        .iter()
        .filter(|i| i.safety <= max_level)
        .cloned()
        .collect()
}
