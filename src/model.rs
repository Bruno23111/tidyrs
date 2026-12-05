use std::fmt;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SafetyLevel {
    Safe,
    Moderate,
    Aggressive,
}

impl SafetyLevel {
    pub fn label(self) -> &'static str {
        match self {
            SafetyLevel::Safe => "SAFE",
            SafetyLevel::Moderate => "MOD",
            SafetyLevel::Aggressive => "AGG",
        }
    }

    pub fn label_pt(self) -> &'static str {
        match self {
            SafetyLevel::Safe => "Seguro",
            SafetyLevel::Moderate => "Moderado",
            SafetyLevel::Aggressive => "Agressivo",
        }
    }
}

impl fmt::Display for SafetyLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.label_pt())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Trash,
    UserCache,
    AppCache,
    Flatpak,
    Temp,
    SystemPkg,
    Containers,
    DevCache,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Trash => "Lixeira",
            Category::UserCache => "Cache do Usuário",
            Category::AppCache => "Cache de Apps",
            Category::Flatpak => "Flatpak",
            Category::Temp => "Temporários",
            Category::SystemPkg => "Pacotes do Sistema",
            Category::Containers => "Containers",
            Category::DevCache => "Cache de Dev",
        }
    }
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.label())
    }
}

#[derive(Debug, Clone)]
pub enum CleanAction {
    /// Remove o arquivo ou diretório inteiro.
    RemovePath(PathBuf),
    /// Remove o conteúdo interno de um diretório, preservando o próprio diretório.
    RemoveContents(PathBuf),
    /// Remove múltiplos caminhos específicos (arquivos ou pastas).
    RemovePaths(Vec<PathBuf>),
    /// Limpa o conteúdo de múltiplos diretórios preservando as raízes.
    RemoveContentsMany(Vec<PathBuf>),
    /// Executa um comando gerenciado (ex: podman system prune, dnf clean all).
    RunCommand {
        program: String,
        args: Vec<String>,
        requires_sudo: bool,
    },
}

#[derive(Debug, Clone)]
pub struct JunkItem {
    pub id: String,
    pub name: String,
    pub category: Category,
    pub safety: SafetyLevel,
    pub size_bytes: u64,
    pub description: String,
    pub path_display: String,
    pub action: CleanAction,
    pub requires_sudo: bool,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct ProjectArtifact {
    pub project_name: String,
    pub project_root: PathBuf,
    pub artifact_kind: String,
    pub artifact_path: PathBuf,
    pub size_bytes: u64,
    pub inactive_days: u64,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct DiskNode {
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub is_dir: bool,
    pub file_count: u64,
    pub modified_secs: u64,
    pub children: Vec<DiskNode>,
}

#[derive(Debug, Clone)]
pub struct LargeFileEntry {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified_secs: u64,
}

#[derive(Debug, Clone)]
pub struct DiskAnalysis {
    pub root: DiskNode,
    pub largest_files: Vec<LargeFileEntry>,
}

#[derive(Debug, Clone)]
pub struct DuplicateFile {
    pub path: PathBuf,
    pub modified_secs: u64,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct DuplicateGroup {
    pub hash: String,
    pub file_size: u64,
    pub files: Vec<DuplicateFile>,
}

impl DuplicateGroup {
    pub fn reclaimable_bytes(&self) -> u64 {
        self.file_size
            .saturating_mul(self.files.len().saturating_sub(1) as u64)
    }
}

#[derive(Debug, Default, Clone)]
pub struct CleanReport {
    pub attempted: usize,
    pub succeeded: usize,
    pub failed: Vec<(String, String)>,
    pub bytes_freed: u64,
    pub dry_run: bool,
    pub used_trash: bool,
}
