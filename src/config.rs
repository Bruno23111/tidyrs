use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Caminhos (ou prefixos) ignorados na busca de projetos, duplicados e limpeza.
    /// Suporta `~` no início (ex: "~/Projetos/emu-core/target").
    pub ignore_paths: Vec<String>,

    /// Diretórios raiz personalizados para busca de projetos.
    /// Se vazio, usa os padrões (~/Projetos, ~/Projects, ~/dev, ~/workspace, ~/development).
    pub project_roots: Vec<String>,

    /// Quando true, move arquivos/pastas para a Lixeira XDG por padrão em vez de remoção permanente.
    pub use_trash_by_default: bool,

    /// Tamanho mínimo padrão (em MiB) para artefatos de projetos na TUI.
    pub min_project_size_mb: u64,

    /// Tamanho mínimo padrão (em KiB) para busca de arquivos duplicados.
    pub min_dupe_size_kb: u64,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            ignore_paths: Vec::new(),
            project_roots: Vec::new(),
            use_trash_by_default: false,
            min_project_size_mb: 10,
            min_dupe_size_kb: 1024, // 1 MiB
        }
    }
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("tidyrs").join("config.toml"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        if !path.exists() {
            return Self::default();
        }
        match fs::read_to_string(&path) {
            Ok(content) => toml::from_str(&content).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn init_default_file() -> Result<PathBuf> {
        let path = Self::config_path()
            .ok_or_else(|| anyhow::anyhow!("Não foi possível determinar ~/.config"))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Falha ao criar diretório {}", parent.display()))?;
        }
        if !path.exists() {
            let sample = r#"# Configuração do tidyrs (~/.config/tidyrs/config.toml)

# Quando true, usa a Lixeira do sistema (desfazível) por padrão para projetos, disco e duplicados.
use_trash_by_default = false

# Tamanho mínimo padrão (em MiB) para artefatos de projetos na TUI.
min_project_size_mb = 10

# Tamanho mínimo padrão (em KiB) para busca de arquivos duplicados (1024 = 1 MiB).
min_dupe_size_kb = 1024

# Diretórios raiz adicionais/personalizados para busca de projetos.
# Deixe vazio para usar os padrões (~/Projetos, ~/Projects, ~/dev, ~/workspace).
project_roots = []

# Caminhos ou prefixos que o tidyrs nunca deve listar para limpeza (suporta ~).
# Exemplo:
# ignore_paths = [
#     "~/Projetos/meu-projeto-ativo/target",
#     "~/Documentos/backups",
# ]
ignore_paths = []
"#;
            fs::write(&path, sample)
                .with_context(|| format!("Falha ao gravar {}", path.display()))?;
        }
        Ok(path)
    }

    pub fn expanded_ignore_paths(&self) -> Vec<PathBuf> {
        self.ignore_paths.iter().map(|s| expand_tilde(s)).collect()
    }

    pub fn expanded_project_roots(&self) -> Vec<PathBuf> {
        self.project_roots
            .iter()
            .map(|s| expand_tilde(s))
            .filter(|p| p.is_dir())
            .collect()
    }

    pub fn is_ignored(&self, path: &Path) -> bool {
        if self.ignore_paths.is_empty() {
            return false;
        }
        let expanded = self.expanded_ignore_paths();
        expanded.iter().any(|ign| path == ign || path.starts_with(ign))
    }
}

pub fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    } else if raw == "~" {
        if let Some(home) = dirs::home_dir() {
            return home;
        }
    }
    PathBuf::from(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_config_toml_and_ignore() {
        let raw = r#"
            use_trash_by_default = true
            min_project_size_mb = 25
            min_dupe_size_kb = 512
            ignore_paths = ["/tmp/protected_proj", "/var/keep"]
        "#;
        let cfg: AppConfig = toml::from_str(raw).unwrap();
        assert!(cfg.use_trash_by_default);
        assert_eq!(cfg.min_project_size_mb, 25);
        assert_eq!(cfg.min_dupe_size_kb, 512);
        assert!(cfg.is_ignored(Path::new("/tmp/protected_proj/target")));
        assert!(!cfg.is_ignored(Path::new("/tmp/other_proj/target")));
    }
}
