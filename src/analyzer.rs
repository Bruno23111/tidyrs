use crate::fs_utils::{file_disk_size, modified_unix_secs};
use crate::model::{DiskAnalysis, DiskNode, LargeFileEntry};
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

const DEFAULT_MAX_TREE_DEPTH: usize = 4;
const TOP_LARGEST_FILES_LIMIT: usize = 100;

/// Constrói árvore de uso de disco + ranking dos top 100 maiores arquivos individuais.
pub fn analyze_directory_full(root: &Path) -> DiskAnalysis {
    #[cfg(unix)]
    let root_dev = fs::symlink_metadata(root).ok().map(|m| m.dev());
    #[cfg(not(unix))]
    let root_dev: Option<u64> = None;

    let (node, mut largest) = scan_node(root, 0, DEFAULT_MAX_TREE_DEPTH, root_dev);
    largest.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    largest.truncate(TOP_LARGEST_FILES_LIMIT);

    DiskAnalysis {
        root: node,
        largest_files: largest,
    }
}

/// Constrói apenas a árvore de uso de disco a partir de `root`.
pub fn analyze_directory(root: &Path) -> DiskNode {
    analyze_directory_full(root).root
}

fn scan_node(
    path: &Path,
    depth: usize,
    max_tree_depth: usize,
    root_dev: Option<u64>,
) -> (DiskNode, Vec<LargeFileEntry>) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    let Ok(meta) = fs::symlink_metadata(path) else {
        return (
            DiskNode {
                name,
                path: path.to_path_buf(),
                size_bytes: 0,
                is_dir: false,
                file_count: 0,
                modified_secs: 0,
                children: Vec::new(),
            },
            Vec::new(),
        );
    };

    if meta.file_type().is_symlink() {
        return (
            DiskNode {
                name,
                path: path.to_path_buf(),
                size_bytes: 0,
                is_dir: false,
                file_count: 0,
                modified_secs: 0,
                children: Vec::new(),
            },
            Vec::new(),
        );
    }

    #[cfg(unix)]
    if let Some(dev) = root_dev {
        if meta.dev() != dev {
            return (
                DiskNode {
                    name,
                    path: path.to_path_buf(),
                    size_bytes: 0,
                    is_dir: meta.is_dir(),
                    file_count: 0,
                    modified_secs: 0,
                    children: Vec::new(),
                },
                Vec::new(),
            );
        }
    }

    let mtime = modified_unix_secs(&meta);

    if !meta.is_dir() {
        let size = file_disk_size(&meta);
        let largest = if size > 0 {
            vec![LargeFileEntry {
                path: path.to_path_buf(),
                size_bytes: size,
                modified_secs: mtime,
            }]
        } else {
            Vec::new()
        };
        return (
            DiskNode {
                name,
                path: path.to_path_buf(),
                size_bytes: size,
                is_dir: false,
                file_count: 1,
                modified_secs: mtime,
                children: Vec::new(),
            },
            largest,
        );
    }

    if depth >= max_tree_depth {
        let (size, count, latest_mtime, top_files) = fast_sum_dir(path, root_dev);
        return (
            DiskNode {
                name,
                path: path.to_path_buf(),
                size_bytes: size,
                is_dir: true,
                file_count: count,
                modified_secs: mtime.max(latest_mtime),
                children: Vec::new(),
            },
            top_files,
        );
    }

    let Ok(rd) = fs::read_dir(path) else {
        return (
            DiskNode {
                name,
                path: path.to_path_buf(),
                size_bytes: 0,
                is_dir: true,
                file_count: 0,
                modified_secs: mtime,
                children: Vec::new(),
            },
            Vec::new(),
        );
    };

    let entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|entry| entry.path())).collect();

    let results: Vec<(DiskNode, Vec<LargeFileEntry>)> = if depth <= 1 {
        entries
            .par_iter()
            .map(|p| scan_node(p, depth + 1, max_tree_depth, root_dev))
            .collect()
    } else {
        entries
            .iter()
            .map(|p| scan_node(p, depth + 1, max_tree_depth, root_dev))
            .collect()
    };

    let mut children = Vec::with_capacity(results.len());
    let mut largest = Vec::new();
    let mut latest_mtime = mtime;

    for (child, mut child_largest) in results {
        if child.modified_secs > latest_mtime {
            latest_mtime = child.modified_secs;
        }
        children.push(child);
        largest.append(&mut child_largest);
    }

    children.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    if largest.len() > TOP_LARGEST_FILES_LIMIT * 2 {
        largest.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
        largest.truncate(TOP_LARGEST_FILES_LIMIT);
    }

    let total_size: u64 = children.iter().map(|c| c.size_bytes).sum();
    let total_files: u64 = children.iter().map(|c| c.file_count).sum();

    (
        DiskNode {
            name,
            path: path.to_path_buf(),
            size_bytes: total_size,
            is_dir: true,
            file_count: total_files,
            modified_secs: latest_mtime,
            children,
        },
        largest,
    )
}

fn fast_sum_dir(path: &Path, root_dev: Option<u64>) -> (u64, u64, u64, Vec<LargeFileEntry>) {
    let mut size = 0u64;
    let mut count = 0u64;
    let mut latest_mtime = 0u64;
    let mut top_files: Vec<LargeFileEntry> = Vec::new();
    let mut min_top_size = 0u64;

    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            #[cfg(unix)]
            if let Some(dev) = root_dev {
                if meta.dev() != dev {
                    continue;
                }
            }
            let mt = modified_unix_secs(&meta);
            if mt > latest_mtime {
                latest_mtime = mt;
            }
            if meta.is_dir() {
                stack.push(p);
            } else {
                let sz = file_disk_size(&meta);
                size = size.saturating_add(sz);
                count += 1;

                if sz > 0 && (top_files.len() < TOP_LARGEST_FILES_LIMIT || sz > min_top_size) {
                    top_files.push(LargeFileEntry {
                        path: p,
                        size_bytes: sz,
                        modified_secs: mt,
                    });
                    if top_files.len() > TOP_LARGEST_FILES_LIMIT * 2 {
                        top_files.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
                        top_files.truncate(TOP_LARGEST_FILES_LIMIT);
                        min_top_size = top_files.last().map(|f| f.size_bytes).unwrap_or(0);
                    }
                }
            }
        }
    }

    top_files.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    top_files.truncate(TOP_LARGEST_FILES_LIMIT);
    (size, count, latest_mtime, top_files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_analyze_directory_sorts_largest_first_and_collects_files() {
        let tmp = tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("small")).unwrap();
        fs::create_dir_all(tmp.path().join("big/nested")).unwrap();
        fs::write(tmp.path().join("small/a.bin"), vec![1u8; 4096]).unwrap();
        fs::write(tmp.path().join("big/nested/b.bin"), vec![2u8; 65536]).unwrap();

        let analysis = analyze_directory_full(tmp.path());
        assert!(analysis.root.is_dir);
        assert_eq!(analysis.root.file_count, 2);
        assert_eq!(analysis.root.children.len(), 2);
        assert_eq!(analysis.root.children[0].name, "big");
        assert_eq!(analysis.largest_files.len(), 2);
        assert!(analysis.largest_files[0].path.ends_with("b.bin"));
    }
}
