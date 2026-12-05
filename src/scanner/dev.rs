use crate::format::shorten_home;
use crate::fs_utils::{command_exists, dir_size_parallel};
use crate::model::{Category, CleanAction, JunkItem, SafetyLevel};
use rayon::prelude::*;
use std::path::PathBuf;

const MIN_DEV_BYTES: u64 = 10 * 1024 * 1024; // 10 MiB

struct DevTarget {
    id: &'static str,
    name: &'static str,
    rel_paths: &'static [&'static str],
    safety: SafetyLevel,
    description: &'static str,
    use_go_clean: bool,
}

const DEV_TARGETS: &[DevTarget] = &[
    DevTarget {
        id: "dev-npm",
        name: "Cache do npm",
        rel_paths: &[".npm"],
        safety: SafetyLevel::Moderate,
        description: "Pacotes Node.js em cache global do npm (baixados novamente quando preciso).",
        use_go_clean: false,
    },
    DevTarget {
        id: "dev-pnpm",
        name: "Store global do pnpm",
        rel_paths: &[".local/share/pnpm/store"],
        safety: SafetyLevel::Moderate,
        description: "Store de pacotes pnpm (recriado sob demanda).",
        use_go_clean: false,
    },
    DevTarget {
        id: "dev-yarn",
        name: "Cache do Yarn",
        rel_paths: &[".yarn/cache", ".cache/yarn"],
        safety: SafetyLevel::Moderate,
        description: "Cache global de pacotes Yarn.",
        use_go_clean: false,
    },
    DevTarget {
        id: "dev-bun",
        name: "Cache do Bun",
        rel_paths: &[".bun/install/cache"],
        safety: SafetyLevel::Moderate,
        description: "Cache de pacotes do Bun.",
        use_go_clean: false,
    },
    DevTarget {
        id: "dev-nuget",
        name: "Pacotes em cache do NuGet (.NET)",
        rel_paths: &[".nuget/packages", ".local/share/NuGet"],
        safety: SafetyLevel::Moderate,
        description: "Pacotes NuGet baixados para projetos C#/.NET (restaurados via `dotnet restore`).",
        use_go_clean: false,
    },
    DevTarget {
        id: "dev-pub",
        name: "Cache do Pub (Dart/Flutter)",
        rel_paths: &[".pub-cache"],
        safety: SafetyLevel::Moderate,
        description: "Pacotes Dart/Flutter em cache (restaurados via `flutter pub get`).",
        use_go_clean: false,
    },
    DevTarget {
        id: "dev-cargo",
        name: "Cache do Cargo (Rust registry/git)",
        rel_paths: &[".cargo/registry/cache", ".cargo/registry/src", ".cargo/git"],
        safety: SafetyLevel::Moderate,
        description: "Crates baixados pelo Cargo (rebaixados no próximo build).",
        use_go_clean: false,
    },
    DevTarget {
        id: "dev-go",
        name: "Cache de módulos Go",
        rel_paths: &["go/pkg/mod"],
        safety: SafetyLevel::Moderate,
        description: "Módulos Go baixados (`go clean -modcache`).",
        use_go_clean: true,
    },
    DevTarget {
        id: "dev-gradle",
        name: "Cache do Gradle",
        rel_paths: &[".gradle/caches"],
        safety: SafetyLevel::Moderate,
        description: "Dependências e caches de build do Gradle/Android.",
        use_go_clean: false,
    },
    DevTarget {
        id: "dev-maven",
        name: "Repositório local Maven",
        rel_paths: &[".m2/repository"],
        safety: SafetyLevel::Moderate,
        description: "Artefatos baixados pelo Maven.",
        use_go_clean: false,
    },
    DevTarget {
        id: "dev-pip",
        name: "Cache do pip / uv (Python)",
        rel_paths: &[".cache/pip", ".cache/uv"],
        safety: SafetyLevel::Safe,
        description: "Wheels e pacotes Python baixados.",
        use_go_clean: false,
    },
    DevTarget {
        id: "dev-codex-tmp",
        name: "Temporários do Codex (~/.codex/.tmp)",
        rel_paths: &[".codex/.tmp"],
        safety: SafetyLevel::Safe,
        description: "Arquivos temporários do Codex CLI.",
        use_go_clean: false,
    },
];

pub fn scan_dev_caches() -> Vec<JunkItem> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };

    DEV_TARGETS
        .par_iter()
        .filter_map(|target| {
            let existing: Vec<PathBuf> = target
                .rel_paths
                .iter()
                .map(|r| home.join(r))
                .filter(|p| p.exists() && !p.is_symlink())
                .collect();

            if existing.is_empty() {
                return None;
            }

            let total: u64 = existing.iter().map(|p| dir_size_parallel(p)).sum();
            if total < MIN_DEV_BYTES {
                return None;
            }

            let path_display = existing
                .iter()
                .map(|p| shorten_home(p))
                .collect::<Vec<_>>()
                .join(", ");

            let action = if target.use_go_clean && command_exists("go") {
                CleanAction::RunCommand {
                    program: "go".to_string(),
                    args: vec!["clean".to_string(), "-modcache".to_string()],
                    requires_sudo: false,
                }
            } else if existing.len() == 1 {
                CleanAction::RemoveContents(existing[0].clone())
            } else {
                CleanAction::RemoveContentsMany(existing)
            };

            Some(JunkItem {
                id: target.id.to_string(),
                name: target.name.to_string(),
                category: Category::DevCache,
                safety: target.safety,
                size_bytes: total,
                description: target.description.to_string(),
                path_display,
                action,
                requires_sudo: false,
                selected: false,
            })
        })
        .collect()
}
