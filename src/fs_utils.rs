use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveMode {
    Permanent,
    Trash,
}

impl RemoveMode {
    pub fn label(self) -> &'static str {
        match self {
            RemoveMode::Permanent => "PERMANENTE",
            RemoveMode::Trash => "LIXEIRA (desfazível)",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            RemoveMode::Permanent => RemoveMode::Trash,
            RemoveMode::Trash => RemoveMode::Permanent,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DiskSpaceInfo {
    pub filesystem: String,
    pub mount_point: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub avail_bytes: u64,
}

impl DiskSpaceInfo {
    pub fn used_ratio(&self) -> f64 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.used_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0)
        }
    }
}

/// Obtém o uso real de disco da partição que contém `path` usando `df -B1`.
pub fn disk_usage_for(path: &Path) -> Option<DiskSpaceInfo> {
    let probe = if path.exists() {
        path
    } else {
        Path::new("/")
    };

    let output = Command::new("df")
        .args(["-B1", "--output=source,size,used,avail,target"])
        .arg(probe)
        .stderr(Stdio::null())
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.lines().nth(1)?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() < 5 {
        return None;
    }

    let filesystem = cols[0].to_string();
    let total_bytes = cols[1].parse::<u64>().ok()?;
    let used_bytes = cols[2].parse::<u64>().ok()?;
    let avail_bytes = cols[3].parse::<u64>().ok()?;
    let mount_point = cols[4..].join(" ");

    Some(DiskSpaceInfo {
        filesystem,
        mount_point,
        total_bytes,
        used_bytes,
        avail_bytes,
    })
}

/// Retorna o timestamp de modificação em segundos UNIX.
pub fn modified_unix_secs(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Retorna o tamanho real em disco de um arquivo a partir do metadata.
#[cfg(unix)]
pub fn file_disk_size(meta: &fs::Metadata) -> u64 {
    let blocks = meta.blocks();
    if blocks > 0 {
        blocks.saturating_mul(512)
    } else {
        meta.len()
    }
}

#[cfg(not(unix))]
pub fn file_disk_size(meta: &fs::Metadata) -> u64 {
    meta.len()
}

/// Calcula o tamanho total de um arquivo ou diretório sem seguir symlinks.
pub fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return file_disk_size(&meta);
    }

    WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| file_disk_size(&m))
        .sum()
}

/// Versão paralela para diretórios grandes (paraleliza os filhos imediatos com rayon).
pub fn dir_size_parallel(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return file_disk_size(&meta);
    }

    let Ok(read_dir) = fs::read_dir(path) else {
        return 0;
    };

    let entries: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .collect();

    entries.par_iter().map(|p| dir_size(p)).sum()
}

/// Obtém o UID do usuário atual sem depender de libc.
#[cfg(unix)]
pub fn current_uid() -> Option<u32> {
    if let Some(home) = dirs::home_dir() {
        if let Ok(meta) = fs::metadata(home) {
            return Some(meta.uid());
        }
    }
    None
}

#[cfg(unix)]
pub fn is_owned_by_current_user(path: &Path) -> bool {
    let Some(my_uid) = current_uid() else {
        return false;
    };
    fs::symlink_metadata(path)
        .map(|m| m.uid() == my_uid)
        .unwrap_or(false)
}

#[cfg(not(unix))]
pub fn is_owned_by_current_user(_path: &Path) -> bool {
    true
}

/// Proteção rígida contra remoção acidental de caminhos críticos do sistema ou do usuário.
pub fn is_protected_path(path: &Path) -> bool {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

    let system_protected = [
        "/",
        "/bin",
        "/boot",
        "/dev",
        "/etc",
        "/home",
        "/lib",
        "/lib64",
        "/media",
        "/mnt",
        "/opt",
        "/proc",
        "/root",
        "/run",
        "/sbin",
        "/srv",
        "/sys",
        "/tmp",
        "/usr",
        "/var",
        "/var/cache",
        "/var/lib",
        "/var/log",
    ];

    if system_protected
        .iter()
        .any(|p| canonical == Path::new(p))
    {
        return true;
    }

    if let Some(home) = dirs::home_dir() {
        let home_canon = fs::canonicalize(&home).unwrap_or(home);
        let user_protected = [
            home_canon.clone(),
            home_canon.join(".config"),
            home_canon.join(".local"),
            home_canon.join(".local/share"),
            home_canon.join(".var"),
            home_canon.join(".var/app"),
            home_canon.join(".ssh"),
            home_canon.join(".gnupg"),
            home_canon.join(".cargo/bin"),
            home_canon.join(".local/bin"),
            home_canon.join("bin"),
            home_canon.join("Desktop"),
            home_canon.join("Documents"),
            home_canon.join("Documentos"),
            home_canon.join("Downloads"),
            home_canon.join("Pictures"),
            home_canon.join("Imagens"),
            home_canon.join("Videos"),
            home_canon.join("Vídeos"),
            home_canon.join("Music"),
            home_canon.join("Música"),
            home_canon.join("Projetos"),
            home_canon.join("Projects"),
            home_canon.join("Games"),
        ];

        if user_protected.iter().any(|p| canonical == *p) {
            return true;
        }
    }

    false
}

/// Remove um arquivo ou diretório de forma segura (respeitando proteção, modo Lixeira/Permanente e dry_run).
pub fn safe_remove_path_with_mode(path: &Path, mode: RemoveMode, dry_run: bool) -> Result<u64> {
    if is_protected_path(path) {
        bail!(
            "Caminho protegido bloqueado contra remoção: {}",
            path.display()
        );
    }

    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(0);
    };

    let size = if meta.file_type().is_symlink() {
        0
    } else if meta.is_file() {
        file_disk_size(&meta)
    } else {
        dir_size_parallel(path)
    };

    if dry_run {
        return Ok(size);
    }

    match mode {
        RemoveMode::Trash => {
            trash::delete(path)
                .with_context(|| format!("Falha ao mover {} para a Lixeira", path.display()))?;
        }
        RemoveMode::Permanent => {
            if meta.is_dir() && !meta.file_type().is_symlink() {
                fs::remove_dir_all(path)
                    .with_context(|| format!("Falha ao remover diretório {}", path.display()))?;
            } else {
                fs::remove_file(path)
                    .with_context(|| format!("Falha ao remover arquivo {}", path.display()))?;
            }
        }
    }

    Ok(size)
}

/// Remove todos os itens dentro de um diretório mantendo o diretório raiz intacto.
pub fn safe_remove_contents_with_mode(dir: &Path, mode: RemoveMode, dry_run: bool) -> Result<u64> {
    if is_protected_path(dir) {
        bail!(
            "Diretório protegido bloqueado contra limpeza: {}",
            dir.display()
        );
    }
    if !dir.exists() || !dir.is_dir() {
        return Ok(0);
    }

    let mut total_freed = 0u64;
    let entries = fs::read_dir(dir)
        .with_context(|| format!("Falha ao ler diretório {}", dir.display()))?;

    for entry in entries.flatten() {
        let entry_path = entry.path();
        if is_protected_path(&entry_path) {
            continue;
        }
        total_freed =
            total_freed.saturating_add(safe_remove_path_with_mode(&entry_path, mode, dry_run)?);
    }

    Ok(total_freed)
}

/// Abre um arquivo ou pasta no gerenciador padrão do desktop via `xdg-open`.
pub fn open_in_file_manager(path: &Path) -> Result<()> {
    let target = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("Falha ao abrir {} com xdg-open", target.display()))?;
    Ok(())
}

/// Garante que um comando existe no PATH.
pub fn command_exists(program: &str) -> bool {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(program);
            if candidate.is_file() {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_protected_paths() {
        assert!(is_protected_path(Path::new("/")));
        assert!(is_protected_path(Path::new("/home")));
        assert!(is_protected_path(Path::new("/etc")));
        assert!(is_protected_path(Path::new("/tmp")));
        if let Some(home) = dirs::home_dir() {
            assert!(is_protected_path(&home));
            assert!(is_protected_path(&home.join(".config")));
        }
    }

    #[test]
    fn test_safe_remove_dry_run_and_real() {
        let tmp = tempdir().unwrap();
        let target = tmp.path().join("cache_dir");
        fs::create_dir_all(&target).unwrap();
        let file = target.join("blob.bin");
        fs::write(&file, vec![42u8; 8192]).unwrap();

        let freed_dry = safe_remove_path_with_mode(&target, RemoveMode::Permanent, true).unwrap();
        assert!(freed_dry > 0);
        assert!(file.exists(), "dry_run não deve apagar arquivos");

        let freed_real = safe_remove_path_with_mode(&target, RemoveMode::Permanent, false).unwrap();
        assert!(freed_real > 0);
        assert!(!target.exists(), "remoção real deve apagar o diretório");
    }

    #[test]
    fn test_safe_remove_contents_keeps_root() {
        let tmp = tempdir().unwrap();
        let target = tmp.path().join("my_cache");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("a.txt"), vec![1u8; 4096]).unwrap();
        fs::write(target.join("b.txt"), vec![2u8; 4096]).unwrap();

        let freed = safe_remove_contents_with_mode(&target, RemoveMode::Permanent, false).unwrap();
        assert!(freed > 0);
        assert!(target.exists(), "diretório raiz deve permanecer");
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    }

    #[test]
    fn test_disk_usage_for_root() {
        let info = disk_usage_for(Path::new("/"));
        assert!(info.is_some());
        let info = info.unwrap();
        assert!(info.total_bytes > 0);
    }
}
