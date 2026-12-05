use crate::format::shorten_home;
use crate::fs_utils::{command_exists, dir_size_parallel, is_owned_by_current_user};
use crate::model::{Category, CleanAction, JunkItem, SafetyLevel};
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const MIN_ITEM_BYTES: u64 = 1024 * 1024; // 1 MiB
const MIN_CACHE_INDIVIDUAL_BYTES: u64 = 15 * 1024 * 1024; // 15 MiB

pub fn scan_system_junk() -> Vec<JunkItem> {
    let tasks: Vec<Box<dyn Fn() -> Vec<JunkItem> + Send + Sync>> = vec![
        Box::new(scan_trash),
        Box::new(scan_user_cache),
        Box::new(scan_config_app_caches),
        Box::new(scan_flatpak_app_caches),
        Box::new(scan_tmp_user_files),
        Box::new(scan_system_pkg_caches),
        Box::new(scan_journal_and_coredumps),
    ];

    tasks
        .par_iter()
        .flat_map(|task| task())
        .collect()
}

fn scan_trash() -> Vec<JunkItem> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let trash_root = home.join(".local/share/Trash");
    let trash_files = trash_root.join("files");
    let trash_info = trash_root.join("info");

    if !trash_files.exists() {
        return Vec::new();
    }

    let item_count = fs::read_dir(&trash_files)
        .map(|rd| rd.count())
        .unwrap_or(0);
    let size = dir_size_parallel(&trash_root);

    if item_count == 0 && size == 0 {
        return Vec::new();
    }

    let mut dirs_to_empty = vec![trash_files];
    if trash_info.exists() {
        dirs_to_empty.push(trash_info);
    }

    vec![JunkItem {
        id: "trash".to_string(),
        name: format!("Lixeira ({} itens)", item_count),
        category: Category::Trash,
        safety: SafetyLevel::Safe,
        size_bytes: size,
        description: "Arquivos excluídos aguardando esvaziamento definitivo.".to_string(),
        path_display: shorten_home(&trash_root),
        action: CleanAction::RemoveContentsMany(dirs_to_empty),
        requires_sudo: false,
        selected: false,
    }]
}

fn scan_user_cache() -> Vec<JunkItem> {
    let Some(cache_dir) = dirs::cache_dir() else {
        return Vec::new();
    };
    if !cache_dir.exists() {
        return Vec::new();
    }

    let Ok(rd) = fs::read_dir(&cache_dir) else {
        return Vec::new();
    };

    let entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|entry| entry.path())).collect();

    let sized: Vec<(PathBuf, u64)> = entries
        .par_iter()
        .map(|p| (p.clone(), dir_size_parallel(p)))
        .filter(|(_, s)| *s > 0)
        .collect();

    let mut items = Vec::new();
    let mut small_paths = Vec::new();
    let mut small_total = 0u64;

    for (path, size) in sized {
        if size >= MIN_CACHE_INDIVIDUAL_BYTES {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "cache".to_string());

            let action = if path.is_dir() {
                CleanAction::RemoveContents(path.clone())
            } else {
                CleanAction::RemovePath(path.clone())
            };

            items.push(JunkItem {
                id: format!("cache-{}", name),
                name: format!("Cache: {}", name),
                category: Category::UserCache,
                safety: SafetyLevel::Safe,
                size_bytes: size,
                description: "Cache XDG do usuário, recriado automaticamente pelo aplicativo."
                    .to_string(),
                path_display: shorten_home(&path),
                action,
                requires_sudo: false,
                selected: false,
            });
        } else {
            small_total = small_total.saturating_add(size);
            small_paths.push(path);
        }
    }

    if small_total >= MIN_ITEM_BYTES && !small_paths.is_empty() {
        items.push(JunkItem {
            id: "cache-others".to_string(),
            name: format!("Outros caches menores ({} pastas)", small_paths.len()),
            category: Category::UserCache,
            safety: SafetyLevel::Safe,
            size_bytes: small_total,
            description: "Caches menores em ~/.cache (thumbnails, shaders, fontes, etc.)."
                .to_string(),
            path_display: shorten_home(&cache_dir),
            action: CleanAction::RemovePaths(small_paths),
            requires_sudo: false,
            selected: false,
        });
    }

    items
}

fn scan_config_app_caches() -> Vec<JunkItem> {
    let Some(config_dir) = dirs::config_dir() else {
        return Vec::new();
    };
    if !config_dir.exists() {
        return Vec::new();
    }

    let Ok(rd) = fs::read_dir(&config_dir) else {
        return Vec::new();
    };

    let app_dirs: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| p.is_dir() && !p.is_symlink())
        .collect();

    const SAFE_SUBDIRS: &[&str] = &[
        "Cache",
        "Code Cache",
        "GPUCache",
        "CachedData",
        "CachedExtensionVSIXs",
        "DawnCache",
        "DawnGraphiteCache",
        "DawnWebGPUCache",
        "Crash Reports",
        "logs",
        "Default/Cache",
        "Default/Code Cache",
        "Default/GPUCache",
        "Default/Service Worker",
        "Profile 1/Cache",
        "Profile 1/Code Cache",
        "Profile 1/GPUCache",
        "Profile 1/Service Worker",
    ];

    app_dirs
        .par_iter()
        .filter_map(|app_dir| {
            let mut sub_paths = Vec::new();
            let mut total = 0u64;

            for rel in SAFE_SUBDIRS {
                let candidate = app_dir.join(rel);
                if candidate.is_dir() && !candidate.is_symlink() {
                    let s = dir_size_parallel(&candidate);
                    if s >= MIN_ITEM_BYTES {
                        total = total.saturating_add(s);
                        sub_paths.push(candidate);
                    }
                }
            }

            if total < 5 * 1024 * 1024 || sub_paths.is_empty() {
                return None;
            }

            let app_name = app_dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "app".to_string());

            let labels: Vec<String> = sub_paths
                .iter()
                .filter_map(|p| p.strip_prefix(app_dir).ok())
                .map(|p| p.display().to_string())
                .collect();

            Some(JunkItem {
                id: format!("config-cache-{}", app_name),
                name: format!("Cache interno: {}", app_name),
                category: Category::AppCache,
                safety: SafetyLevel::Safe,
                size_bytes: total,
                description: format!(
                    "Subpastas de cache/logs ({}) sem alterar configurações ou login.",
                    labels.join(", ")
                ),
                path_display: shorten_home(app_dir),
                action: CleanAction::RemoveContentsMany(sub_paths),
                requires_sudo: false,
                selected: false,
            })
        })
        .collect()
}

fn scan_flatpak_app_caches() -> Vec<JunkItem> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let var_app = home.join(".var/app");
    if !var_app.exists() {
        return Vec::new();
    }

    let Ok(rd) = fs::read_dir(&var_app) else {
        return Vec::new();
    };

    let entries: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| p.is_dir() && !p.is_symlink())
        .collect();

    entries
        .par_iter()
        .filter_map(|app_dir| {
            let name = app_dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())?;

            // Detecta backups antigos criados manualmente ou por migrações (ex: com.spotify.Client.backup-20261121)
            if name.contains(".backup") || name.ends_with(".bak") || name.ends_with(".old") {
                let size = dir_size_parallel(app_dir);
                if size >= 5 * 1024 * 1024 {
                    return Some(JunkItem {
                        id: format!("flatpak-backup-{}", name),
                        name: format!("Backup Flatpak: {}", name),
                        category: Category::Flatpak,
                        safety: SafetyLevel::Moderate,
                        size_bytes: size,
                        description:
                            "Pasta de backup antiga em ~/.var/app (verifique se não precisa restaurar)."
                                .to_string(),
                        path_display: shorten_home(app_dir),
                        action: CleanAction::RemovePath(app_dir.clone()),
                        requires_sudo: false,
                        selected: false,
                    });
                }
                return None;
            }

            let cache_path = app_dir.join("cache");
            if !cache_path.is_dir() || cache_path.is_symlink() {
                return None;
            }

            let size = dir_size_parallel(&cache_path);
            if size < 5 * 1024 * 1024 {
                return None;
            }

            Some(JunkItem {
                id: format!("flatpak-cache-{}", name),
                name: format!("Cache Flatpak: {}", name),
                category: Category::Flatpak,
                safety: SafetyLevel::Safe,
                size_bytes: size,
                description: "Cache interno de aplicativo Flatpak (recriado automaticamente)."
                    .to_string(),
                path_display: shorten_home(&cache_path),
                action: CleanAction::RemoveContents(cache_path),
                requires_sudo: false,
                selected: false,
            })
        })
        .collect()
}

fn scan_tmp_user_files() -> Vec<JunkItem> {
    let tmp = Path::new("/tmp");
    let Ok(rd) = fs::read_dir(tmp) else {
        return Vec::new();
    };

    const SKIP_PREFIXES: &[&str] = &[
        ".X",
        ".ICE",
        ".font",
        "ssh-",
        "systemd-",
        "pulse-",
        "tmux-",
        "dbus-",
        "runtime-",
        "wayland",
        "flatpak-",
        "org.chromium.",
    ];

    let candidates: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if SKIP_PREFIXES.iter().any(|pref| name.starts_with(pref)) {
                return false;
            }
            is_owned_by_current_user(p)
        })
        .collect();

    let sized: Vec<(PathBuf, u64)> = candidates
        .par_iter()
        .map(|p| (p.clone(), dir_size_parallel(p)))
        .filter(|(_, s)| *s >= MIN_ITEM_BYTES)
        .collect();

    if sized.is_empty() {
        return Vec::new();
    }

    let total: u64 = sized.iter().map(|(_, s)| *s).sum();
    let paths: Vec<PathBuf> = sized.iter().map(|(p, _)| p.clone()).collect();
    let sample: Vec<String> = sized
        .iter()
        .take(4)
        .filter_map(|(p, _)| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();

    let suffix = if sized.len() > 4 {
        format!(" e mais {}", sized.len() - 4)
    } else {
        String::new()
    };

    vec![JunkItem {
        id: "tmp-user".to_string(),
        name: format!("Temporários do usuário em /tmp ({} itens)", sized.len()),
        category: Category::Temp,
        safety: SafetyLevel::Safe,
        size_bytes: total,
        description: format!(
            "Arquivos/pastas seus em /tmp ({}{}). Em tmpfs, libera memória RAM.",
            sample.join(", "),
            suffix
        ),
        path_display: "/tmp".to_string(),
        action: CleanAction::RemovePaths(paths),
        requires_sudo: false,
        selected: false,
    }]
}

fn scan_system_pkg_caches() -> Vec<JunkItem> {
    let mut items = Vec::new();

    // Fedora libdnf5 / dnf
    let libdnf5 = Path::new("/var/cache/libdnf5");
    let dnf_old = Path::new("/var/cache/dnf");
    let dnf_size = dir_size_parallel(libdnf5) + dir_size_parallel(dnf_old);
    if dnf_size >= 10 * 1024 * 1024 && command_exists("dnf") {
        items.push(JunkItem {
            id: "sys-dnf".to_string(),
            name: "Cache de pacotes DNF".to_string(),
            category: Category::SystemPkg,
            safety: SafetyLevel::Safe,
            size_bytes: dnf_size,
            description: "Metadados e RPMs em cache do Fedora (executa `sudo dnf clean all`)."
                .to_string(),
            path_display: "/var/cache/libdnf5".to_string(),
            action: CleanAction::RunCommand {
                program: "dnf".to_string(),
                args: vec!["clean".to_string(), "all".to_string()],
                requires_sudo: true,
            },
            requires_sudo: true,
            selected: false,
        });
    }

    // PackageKit (GNOME Software)
    let pk_dir = Path::new("/var/cache/PackageKit");
    let pk_size = dir_size_parallel(pk_dir);
    if pk_size >= 10 * 1024 * 1024 {
        items.push(JunkItem {
            id: "sys-packagekit".to_string(),
            name: "Cache do PackageKit (GNOME Software)".to_string(),
            category: Category::SystemPkg,
            safety: SafetyLevel::Safe,
            size_bytes: pk_size,
            description: "Cache de atualizações baixadas pelo PackageKit.".to_string(),
            path_display: "/var/cache/PackageKit".to_string(),
            action: if command_exists("pkcon") {
                CleanAction::RunCommand {
                    program: "pkcon".to_string(),
                    args: vec![
                        "refresh".to_string(),
                        "force".to_string(),
                        "-c".to_string(),
                        "-1".to_string(),
                    ],
                    requires_sudo: true,
                }
            } else {
                CleanAction::RunCommand {
                    program: "rm".to_string(),
                    args: vec!["-rf".to_string(), "/var/cache/PackageKit/*".to_string()],
                    requires_sudo: true,
                }
            },
            requires_sudo: true,
            selected: false,
        });
    }

    // APT (Debian/Ubuntu)
    let apt_dir = Path::new("/var/cache/apt/archives");
    let apt_size = dir_size_parallel(apt_dir);
    if apt_size >= 10 * 1024 * 1024 && command_exists("apt-get") {
        items.push(JunkItem {
            id: "sys-apt".to_string(),
            name: "Cache de pacotes APT".to_string(),
            category: Category::SystemPkg,
            safety: SafetyLevel::Safe,
            size_bytes: apt_size,
            description: "Pacotes .deb baixados pelo APT (`sudo apt-get clean`).".to_string(),
            path_display: "/var/cache/apt/archives".to_string(),
            action: CleanAction::RunCommand {
                program: "apt-get".to_string(),
                args: vec!["clean".to_string()],
                requires_sudo: true,
            },
            requires_sudo: true,
            selected: false,
        });
    }

    // Pacman (Arch)
    let pacman_dir = Path::new("/var/cache/pacman/pkg");
    let pacman_size = dir_size_parallel(pacman_dir);
    if pacman_size >= 50 * 1024 * 1024 && command_exists("pacman") {
        items.push(JunkItem {
            id: "sys-pacman".to_string(),
            name: "Cache de pacotes Pacman".to_string(),
            category: Category::SystemPkg,
            safety: SafetyLevel::Moderate,
            size_bytes: pacman_size,
            description: "Pacotes antigos em cache do Pacman (`sudo pacman -Sc --noconfirm`)."
                .to_string(),
            path_display: "/var/cache/pacman/pkg".to_string(),
            action: CleanAction::RunCommand {
                program: "pacman".to_string(),
                args: vec!["-Sc".to_string(), "--noconfirm".to_string()],
                requires_sudo: true,
            },
            requires_sudo: true,
            selected: false,
        });
    }

    items
}

fn scan_journal_and_coredumps() -> Vec<JunkItem> {
    let mut items = Vec::new();

    // Coredumps do systemd
    let coredump_dir = Path::new("/var/lib/systemd/coredump");
    let cd_size = dir_size_parallel(coredump_dir);
    if cd_size >= 5 * 1024 * 1024 {
        items.push(JunkItem {
            id: "sys-coredump".to_string(),
            name: "Core dumps do sistema".to_string(),
            category: Category::Temp,
            safety: SafetyLevel::Safe,
            size_bytes: cd_size,
            description: "Dumps de memória de programas que travaram.".to_string(),
            path_display: "/var/lib/systemd/coredump".to_string(),
            action: CleanAction::RunCommand {
                program: "find".to_string(),
                args: vec![
                    "/var/lib/systemd/coredump".to_string(),
                    "-mindepth".to_string(),
                    "1".to_string(),
                    "-delete".to_string(),
                ],
                requires_sudo: true,
            },
            requires_sudo: true,
            selected: false,
        });
    }

    // Journald apenas quando passar de 200 MiB
    if command_exists("journalctl") {
        if let Ok(output) = Command::new("journalctl").arg("--disk-usage").output() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Some(size) = parse_journal_usage(&stdout) {
                if size >= 200 * 1024 * 1024 {
                    let reclaimable = size.saturating_sub(100 * 1024 * 1024);
                    items.push(JunkItem {
                        id: "sys-journal".to_string(),
                        name: "Logs antigos do systemd (journalctl)".to_string(),
                        category: Category::SystemPkg,
                        safety: SafetyLevel::Safe,
                        size_bytes: reclaimable,
                        description:
                            "Reduz os logs do systemd para 100 MiB (`journalctl --vacuum-size=100M`)."
                                .to_string(),
                        path_display: "/var/log/journal".to_string(),
                        action: CleanAction::RunCommand {
                            program: "journalctl".to_string(),
                            args: vec!["--vacuum-size=100M".to_string()],
                            requires_sudo: true,
                        },
                        requires_sudo: true,
                        selected: false,
                    });
                }
            }
        }
    }

    items
}

fn parse_journal_usage(text: &str) -> Option<u64> {
    // Ex: "Archived and active journals take up 420.5M in the file system."
    for token in text.split_whitespace() {
        let trimmed = token.trim_end_matches('.');
        if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            if let Some(bytes) = crate::format::parse_human_size_loose(trimmed) {
                return Some(bytes);
            }
        }
    }
    None
}
