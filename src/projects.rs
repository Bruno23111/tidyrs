use crate::config::AppConfig;
use crate::fs_utils::dir_size_parallel;
use crate::model::ProjectArtifact;
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use walkdir::WalkDir;

const ARTIFACT_NAMES: &[&str] = &[
    "target",
    "node_modules",
    "build",
    "bin",
    "obj",
    ".venv",
    "venv",
    ".next",
    ".nuxt",
    ".dart_tool",
    "dist",
    "__pycache__",
];

const SKIP_DIRS: &[&str] = &[".git", ".hg", ".svn", ".idea", ".vscode"];

pub fn default_project_roots() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    ["Projetos", "Projects", "dev", "workspace", "development"]
        .iter()
        .map(|name| home.join(name))
        .filter(|p| p.is_dir())
        .collect()
}

pub fn resolved_project_roots(config: &AppConfig) -> Vec<PathBuf> {
    let custom = config.expanded_project_roots();
    if !custom.is_empty() {
        return custom;
    }
    default_project_roots()
}

pub fn scan_projects(
    roots: &[PathBuf],
    min_size_bytes: u64,
    older_than_days: u64,
    config: &AppConfig,
) -> Vec<ProjectArtifact> {
    let mut candidates: Vec<(PathBuf, PathBuf, String)> = Vec::new();

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        let mut it = WalkDir::new(root)
            .follow_links(false)
            .max_depth(6)
            .into_iter();

        while let Some(entry_res) = it.next() {
            let Ok(entry) = entry_res else {
                continue;
            };
            if !entry.file_type().is_dir() || entry.depth() == 0 {
                continue;
            }

            let name = entry.file_name().to_string_lossy();
            if SKIP_DIRS.contains(&name.as_ref()) {
                it.skip_current_dir();
                continue;
            }

            if ARTIFACT_NAMES.contains(&name.as_ref()) {
                let artifact_path = entry.path().to_path_buf();
                if config.is_ignored(&artifact_path) {
                    it.skip_current_dir();
                    continue;
                }
                let Some(parent) = artifact_path.parent() else {
                    it.skip_current_dir();
                    continue;
                };

                if is_valid_artifact(parent, &name) {
                    candidates.push((
                        parent.to_path_buf(),
                        artifact_path,
                        name.into_owned(),
                    ));
                }
                // Não descer dentro de pastas de artefatos (ex: node_modules aninhado)
                it.skip_current_dir();
            }
        }
    }

    let now = SystemTime::now();

    let mut artifacts: Vec<ProjectArtifact> = candidates
        .into_par_iter()
        .filter_map(|(project_root, artifact_path, artifact_kind)| {
            let size = dir_size_parallel(&artifact_path);
            if size < min_size_bytes {
                return None;
            }

            let inactive_days = estimate_project_inactive_days(&project_root, &artifact_path, now);
            if inactive_days < older_than_days {
                return None;
            }

            let project_name = derive_project_name(&project_root);

            Some(ProjectArtifact {
                project_name,
                project_root,
                artifact_kind,
                artifact_path,
                size_bytes: size,
                inactive_days,
                selected: false,
            })
        })
        .collect();

    artifacts.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    artifacts
}

/// Valida se a pasta candidata é realmente um artefato de build (evita falsos positivos como `bin/` ou `build/` genéricos).
fn is_valid_artifact(parent: &Path, kind: &str) -> bool {
    match kind {
        "node_modules" | ".venv" | "venv" | ".next" | ".nuxt" | ".dart_tool" | "__pycache__" => {
            true
        }
        "target" => parent.join("Cargo.toml").exists() || parent.join("pom.xml").exists(),
        "bin" | "obj" => has_extension_in_dir(parent, &["csproj", "fsproj", "vbproj", "sln"]),
        "build" | "dist" => {
            parent.join("pubspec.yaml").exists()
                || parent.join("package.json").exists()
                || parent.join("CMakeLists.txt").exists()
                || parent.join("build.gradle").exists()
                || parent.join("build.gradle.kts").exists()
                || parent.join("Cargo.toml").exists()
                || parent.join("Makefile").exists()
                || parent.join("pyproject.toml").exists()
        }
        _ => false,
    }
}

fn has_extension_in_dir(dir: &Path, exts: &[&str]) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        if let Some(ext) = entry.path().extension().and_then(|e| e.to_str()) {
            if exts.iter().any(|wanted| ext.eq_ignore_ascii_case(wanted)) {
                return true;
            }
        }
    }
    false
}

fn derive_project_name(project_root: &Path) -> String {
    // Tenta mostrar `Repo/subpasta` se estiver dentro de ~/Projetos ou similar
    if let Some(parent) = project_root.parent() {
        let parent_name = parent.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let cur_name = project_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("projeto");
        if matches!(
            parent_name,
            "Projetos" | "Projects" | "dev" | "workspace" | "development"
        ) {
            return cur_name.to_string();
        }
        if !parent_name.is_empty() {
            return format!("{}/{}", parent_name, cur_name);
        }
    }
    project_root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| project_root.display().to_string())
}

/// Estima há quantos dias o projeto não é modificado olhando arquivos no diretório do projeto (fora do artefato).
fn estimate_project_inactive_days(
    project_root: &Path,
    artifact_path: &Path,
    now: SystemTime,
) -> u64 {
    let mut latest = SystemTime::UNIX_EPOCH;

    for entry in WalkDir::new(project_root)
        .follow_links(false)
        .max_depth(2)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let p = entry.path();
        if p.starts_with(artifact_path) {
            continue;
        }
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if ARTIFACT_NAMES.contains(&name) || name == ".git" {
                continue;
            }
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                if modified > latest {
                    latest = modified;
                }
            }
        }
    }

    if latest == SystemTime::UNIX_EPOCH {
        // Fallback: mtime do próprio artefato
        if let Ok(meta) = fs::metadata(artifact_path) {
            if let Ok(modified) = meta.modified() {
                latest = modified;
            }
        }
    }

    let elapsed = now.duration_since(latest).unwrap_or(Duration::ZERO);
    elapsed.as_secs() / 86_400
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_scan_projects_detects_rust_and_node_artifacts() {
        let tmp = tempdir().unwrap();

        // Projeto Rust válido
        let rust_proj = tmp.path().join("my-rust-app");
        fs::create_dir_all(rust_proj.join("target/debug")).unwrap();
        fs::write(rust_proj.join("Cargo.toml"), "[package]\nname=\"x\"\n").unwrap();
        fs::write(rust_proj.join("target/debug/app"), vec![0u8; 200_000]).unwrap();

        // Diretório `target` SEM Cargo.toml (não deve dar falso positivo)
        let fake_proj = tmp.path().join("not-a-project");
        fs::create_dir_all(fake_proj.join("target")).unwrap();
        fs::write(fake_proj.join("target/data.bin"), vec![0u8; 200_000]).unwrap();

        // Projeto Node válido
        let web_proj = tmp.path().join("web-app");
        fs::create_dir_all(web_proj.join("node_modules/pkg")).unwrap();
        fs::write(web_proj.join("package.json"), "{}").unwrap();
        fs::write(web_proj.join("node_modules/pkg/index.js"), vec![1u8; 100_000]).unwrap();

        let cfg = AppConfig::default();
        let results = scan_projects(&[tmp.path().to_path_buf()], 50_000, 0, &cfg);
        assert_eq!(results.len(), 2);
        let kinds: Vec<&str> = results.iter().map(|r| r.artifact_kind.as_str()).collect();
        assert!(kinds.contains(&"target"));
        assert!(kinds.contains(&"node_modules"));
    }
}
