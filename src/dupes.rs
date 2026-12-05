use crate::config::AppConfig;
use crate::fs_utils::modified_unix_secs;
use crate::model::{DuplicateFile, DuplicateGroup};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

const PARTIAL_CHUNK: usize = 4096;
const SKIP_DIRS: &[&str] = &[".git", ".hg", ".svn", "proc", "sys", "dev"];

/// Diretórios que nunca devem ter arquivos removidos isoladamente ao buscar duplicados a partir de `~` ou `/`.
fn default_protected_dupe_dirs() -> HashSet<PathBuf> {
    let mut dirs = HashSet::new();

    // Todas as pastas do $PATH (binários instalados como ~/.cargo/bin, ~/.local/bin, /usr/bin, etc.)
    if let Ok(path_var) = std::env::var("PATH") {
        for p in std::env::split_paths(&path_var) {
            dirs.insert(p);
        }
    }

    if let Some(home) = dirs::home_dir() {
        for rel in [
            ".cargo/bin",
            ".local/bin",
            "bin",
            ".rustup",
            ".ssh",
            ".gnupg",
            ".config",
            ".cache",
            ".var",
            ".local/share/flatpak",
            ".local/share/containers",
            ".local/share/Steam",
            ".local/share/Trash",
        ] {
            dirs.insert(home.join(rel));
        }
    }

    dirs
}

/// Pipeline de 3 estágios para detecção ultrarrápida de arquivos duplicados:
/// 1) Agrupamento por tamanho exato (`len()`)
/// 2) Hash parcial (`blake3` dos primeiros 4 KiB + últimos 4 KiB) em paralelo
/// 3) Hash completo (`blake3` em streaming) em paralelo
pub fn find_duplicates(
    root: &Path,
    min_size_bytes: u64,
    config: &AppConfig,
) -> Vec<DuplicateGroup> {
    if !root.exists() {
        return Vec::new();
    }

    let protected_dirs = default_protected_dupe_dirs();

    #[cfg(unix)]
    let root_dev = fs::symlink_metadata(root).ok().map(|m| m.dev());
    #[cfg(not(unix))]
    let root_dev: Option<u64> = None;

    // Estágio 1: Agrupar por tamanho lógico exato (ignorando hardlinks para o mesmo inode)
    let mut by_size: HashMap<u64, Vec<(PathBuf, u64)>> = HashMap::new();
    #[cfg(unix)]
    let mut seen_inodes: HashSet<(u64, u64)> = HashSet::new();
    let mut it = WalkDir::new(root).follow_links(false).into_iter();

    while let Some(entry_res) = it.next() {
        let Ok(entry) = entry_res else {
            continue;
        };
        let path = entry.path();

        if config.is_ignored(path) {
            if entry.file_type().is_dir() {
                it.skip_current_dir();
            }
            continue;
        }

        if entry.file_type().is_dir() && entry.depth() > 0 {
            if protected_dirs.contains(path) {
                it.skip_current_dir();
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if SKIP_DIRS.contains(&name.as_ref()) {
                it.skip_current_dir();
                continue;
            }
            #[cfg(unix)]
            if let (Some(dev), Ok(meta)) = (root_dev, fs::symlink_metadata(path)) {
                if meta.dev() != dev {
                    it.skip_current_dir();
                    continue;
                }
            }
            continue;
        }

        if !entry.file_type().is_file() {
            continue;
        }

        let Ok(meta) = fs::symlink_metadata(path) else {
            continue;
        };

        #[cfg(unix)]
        if let Some(dev) = root_dev {
            if meta.dev() != dev {
                continue;
            }
        }

        // Hardlinks para o mesmo (dev, ino) compartilham os mesmos blocos em disco e não são duplicatas
        #[cfg(unix)]
        if !seen_inodes.insert((meta.dev(), meta.ino())) {
            continue;
        }

        let len = meta.len();
        if len < min_size_bytes || len == 0 {
            continue;
        }

        by_size
            .entry(len)
            .or_default()
            .push((path.to_path_buf(), modified_unix_secs(&meta)));
    }

    let size_candidates: Vec<(u64, PathBuf, u64)> = by_size
        .into_iter()
        .filter(|(_, files)| files.len() >= 2)
        .flat_map(|(len, files)| files.into_iter().map(move |(p, m)| (len, p, m)))
        .collect();

    if size_candidates.is_empty() {
        return Vec::new();
    }

    // Estágio 2: Hash parcial (início + fim) em paralelo
    let partial_hashed: Vec<((u64, [u8; 32]), PathBuf, u64)> = size_candidates
        .into_par_iter()
        .filter_map(|(len, path, mtime)| {
            let ph = partial_blake3(&path, len).ok()?;
            Some(((len, ph), path, mtime))
        })
        .collect();

    let mut by_partial: HashMap<(u64, [u8; 32]), Vec<(PathBuf, u64)>> = HashMap::new();
    for (key, path, mtime) in partial_hashed {
        by_partial.entry(key).or_default().push((path, mtime));
    }

    let full_candidates: Vec<(u64, PathBuf, u64)> = by_partial
        .into_iter()
        .filter(|(_, files)| files.len() >= 2)
        .flat_map(|((len, _), files)| files.into_iter().map(move |(p, m)| (len, p, m)))
        .collect();

    if full_candidates.is_empty() {
        return Vec::new();
    }

    // Estágio 3: Hash completo `blake3` em paralelo
    let full_hashed: Vec<((u64, String), PathBuf, u64)> = full_candidates
        .into_par_iter()
        .filter_map(|(len, path, mtime)| {
            let fh = full_blake3(&path).ok()?;
            Some(((len, fh), path, mtime))
        })
        .collect();

    let mut by_full: HashMap<(u64, String), Vec<DuplicateFile>> = HashMap::new();
    for ((len, hash), path, modified_secs) in full_hashed {
        by_full
            .entry((len, hash))
            .or_default()
            .push(DuplicateFile {
                path,
                modified_secs,
                selected: false,
            });
    }

    let mut groups: Vec<DuplicateGroup> = by_full
        .into_iter()
        .filter(|(_, files)| files.len() >= 2)
        .map(|((file_size, hash), mut files)| {
            // Mais antigo primeiro (original sugerido) e desempate pelo caminho
            files.sort_by(|a, b| {
                a.modified_secs
                    .cmp(&b.modified_secs)
                    .then_with(|| a.path.cmp(&b.path))
            });
            DuplicateGroup {
                hash,
                file_size,
                files,
            }
        })
        .collect();

    // Ordena pelo espaço recuperável decrescente
    groups.sort_by(|a, b| {
        b.reclaimable_bytes()
            .cmp(&a.reclaimable_bytes())
            .then_with(|| a.hash.cmp(&b.hash))
    });

    groups
}

fn partial_blake3(path: &Path, file_len: u64) -> std::io::Result<[u8; 32]> {
    let mut f = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; PARTIAL_CHUNK];

    let n1 = f.read(&mut buf)?;
    hasher.update(&buf[..n1]);

    if file_len > (PARTIAL_CHUNK as u64) * 2 {
        f.seek(SeekFrom::End(-(PARTIAL_CHUNK as i64)))?;
        let n2 = f.read(&mut buf)?;
        hasher.update(&buf[..n2]);
    }

    Ok(*hasher.finalize().as_bytes())
}

fn full_blake3(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 65536];

    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }

    Ok(hasher.finalize().to_hex().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_find_duplicates_three_stage_accuracy() {
        let tmp = tempdir().unwrap();

        // Dois arquivos realmente idênticos (32 KiB)
        let mut data_a = vec![0xAAu8; 32_768];
        data_a[16_000] = 0x11;
        fs::write(tmp.path().join("copy1.bin"), &data_a).unwrap();
        fs::write(tmp.path().join("copy2.bin"), &data_a).unwrap();

        // Mesmo tamanho + mesmo início + mesmo fim, mas byte diferente NO MEIO (não deve ser duplicado!)
        let mut data_b = data_a.clone();
        data_b[16_000] = 0x22;
        fs::write(tmp.path().join("almost_same.bin"), &data_b).unwrap();

        // Arquivo menor que min_size (deve ser ignorado)
        fs::write(tmp.path().join("tiny1.txt"), b"hello").unwrap();
        fs::write(tmp.path().join("tiny2.txt"), b"hello").unwrap();

        let cfg = AppConfig::default();
        let groups = find_duplicates(tmp.path(), 1024, &cfg);

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].files.len(), 2);
        assert_eq!(groups[0].file_size, 32_768);
        assert_eq!(groups[0].reclaimable_bytes(), 32_768);
    }

    #[cfg(unix)]
    #[test]
    fn test_find_duplicates_ignores_hardlinks() {
        let tmp = tempdir().unwrap();
        let orig = tmp.path().join("orig.bin");
        let link = tmp.path().join("hardlink.bin");
        fs::write(&orig, vec![0x55u8; 16_384]).unwrap();
        fs::hard_link(&orig, &link).unwrap();

        let cfg = AppConfig::default();
        let groups = find_duplicates(tmp.path(), 1024, &cfg);
        assert!(groups.is_empty(), "hardlinks do mesmo inode não devem ser reportados como duplicados");
    }

    #[test]
    fn test_protected_dupe_dirs_includes_cargo_bin() {
        let protected = default_protected_dupe_dirs();
        if let Some(home) = dirs::home_dir() {
            assert!(protected.contains(&home.join(".cargo/bin")));
            assert!(protected.contains(&home.join(".local/bin")));
            assert!(protected.contains(&home.join(".rustup")));
        }
    }
}
