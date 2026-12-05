use crate::analyzer::{analyze_directory, analyze_directory_full};
use crate::cleaner::{clean_junk_items, clean_paths, clean_project_artifacts};
use crate::cli::InitialTab;
use crate::config::AppConfig;
use crate::dupes::find_duplicates;
use crate::format::{format_bytes, shorten_home};
use crate::fs_utils::{
    DiskSpaceInfo, RemoveMode, disk_usage_for, is_protected_path, open_in_file_manager,
};
use crate::model::{
    DiskAnalysis, DiskNode, DuplicateGroup, JunkItem, LargeFileEntry, ProjectArtifact, SafetyLevel,
};
use crate::projects::{resolved_project_roots, scan_projects};
use crate::scanner::scan_all_junk;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Junk,
    Projects,
    Disk,
    Dupes,
}

impl ActiveTab {
    pub fn index(self) -> usize {
        match self {
            ActiveTab::Junk => 0,
            ActiveTab::Projects => 1,
            ActiveTab::Disk => 2,
            ActiveTab::Dupes => 3,
        }
    }

    pub fn next(self) -> Self {
        match self {
            ActiveTab::Junk => ActiveTab::Projects,
            ActiveTab::Projects => ActiveTab::Disk,
            ActiveTab::Disk => ActiveTab::Dupes,
            ActiveTab::Dupes => ActiveTab::Junk,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            ActiveTab::Junk => ActiveTab::Dupes,
            ActiveTab::Projects => ActiveTab::Junk,
            ActiveTab::Disk => ActiveTab::Projects,
            ActiveTab::Dupes => ActiveTab::Disk,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyFilter {
    All,
    SafeOnly,
    UpToModerate,
}

impl SafetyFilter {
    pub fn next(self) -> Self {
        match self {
            SafetyFilter::All => SafetyFilter::SafeOnly,
            SafetyFilter::SafeOnly => SafetyFilter::UpToModerate,
            SafetyFilter::UpToModerate => SafetyFilter::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SafetyFilter::All => "Todos",
            SafetyFilter::SafeOnly => "Apenas SAFE",
            SafetyFilter::UpToModerate => "SAFE + MOD",
        }
    }

    pub fn matches(self, level: SafetyLevel) -> bool {
        match self {
            SafetyFilter::All => true,
            SafetyFilter::SafeOnly => level == SafetyLevel::Safe,
            SafetyFilter::UpToModerate => level <= SafetyLevel::Moderate,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskSort {
    SizeDesc,
    FilesDesc,
    NameAsc,
    RecentDesc,
}

impl DiskSort {
    pub fn next(self) -> Self {
        match self {
            DiskSort::SizeDesc => DiskSort::FilesDesc,
            DiskSort::FilesDesc => DiskSort::NameAsc,
            DiskSort::NameAsc => DiskSort::RecentDesc,
            DiskSort::RecentDesc => DiskSort::SizeDesc,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DiskSort::SizeDesc => "Tamanho",
            DiskSort::FilesDesc => "Arquivos",
            DiskSort::NameAsc => "Nome",
            DiskSort::RecentDesc => "Recente",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskViewMode {
    Tree,
    LargestFiles,
}

impl DiskViewMode {
    pub fn toggle(self) -> Self {
        match self {
            DiskViewMode::Tree => DiskViewMode::LargestFiles,
            DiskViewMode::LargestFiles => DiskViewMode::Tree,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DiskViewMode::Tree => "Pastas",
            DiskViewMode::LargestFiles => "Maiores Arquivos",
        }
    }
}

#[derive(Debug, Clone)]
pub enum DupeRow {
    Header(usize),
    File { group_idx: usize, file_idx: usize },
}

#[derive(Debug, Clone)]
pub enum PendingConfirm {
    Junk {
        indices: Vec<usize>,
        total_bytes: u64,
        has_sudo: bool,
        mode: RemoveMode,
    },
    Projects {
        indices: Vec<usize>,
        total_bytes: u64,
        mode: RemoveMode,
    },
    DiskPaths {
        paths: Vec<PathBuf>,
        total_bytes: u64,
        mode: RemoveMode,
    },
    DupePaths {
        paths: Vec<PathBuf>,
        total_bytes: u64,
        all_copies_warning: bool,
        mode: RemoveMode,
    },
}

impl PendingConfirm {
    pub fn toggle_mode(&mut self) {
        match self {
            PendingConfirm::Junk { mode, .. }
            | PendingConfirm::Projects { mode, .. }
            | PendingConfirm::DiskPaths { mode, .. }
            | PendingConfirm::DupePaths { mode, .. } => {
                *mode = mode.toggle();
            }
        }
    }

    pub fn mode(&self) -> RemoveMode {
        match self {
            PendingConfirm::Junk { mode, .. }
            | PendingConfirm::Projects { mode, .. }
            | PendingConfirm::DiskPaths { mode, .. }
            | PendingConfirm::DupePaths { mode, .. } => *mode,
        }
    }
}

pub enum BgEvent {
    JunkLoaded(Vec<JunkItem>),
    ProjectsLoaded(Vec<ProjectArtifact>),
    DiskLoaded {
        analysis: DiskAnalysis,
        replace_stack: bool,
    },
    DiskSubdirLoaded(DiskNode),
    DupesLoaded(Vec<DuplicateGroup>),
    DiskSpaceUpdated(Option<DiskSpaceInfo>),
}

pub struct App {
    pub config: AppConfig,
    pub active_tab: ActiveTab,
    pub should_quit: bool,
    pub status_message: String,
    pub tick_count: usize,

    // Canal de tarefas assíncronas
    bg_tx: Sender<BgEvent>,
    bg_rx: Receiver<BgEvent>,

    // Espaço real da partição (barra no topo)
    pub disk_space: Option<DiskSpaceInfo>,

    // Aba 1: Lixo & Caches
    pub junk_items: Vec<JunkItem>,
    pub junk_loaded: bool,
    pub junk_loading: bool,
    pub junk_cursor: usize,
    pub safety_filter: SafetyFilter,

    // Aba 2: Projetos
    pub project_roots: Vec<PathBuf>,
    pub project_artifacts: Vec<ProjectArtifact>,
    pub projects_loaded: bool,
    pub projects_loading: bool,
    pub projects_cursor: usize,
    pub project_min_days_filter: u64,

    // Aba 3: Analisador de Disco (ncdu)
    pub disk_root_path: PathBuf,
    pub disk_stack: Vec<DiskNode>,
    pub disk_largest_files: Vec<LargeFileEntry>,
    pub disk_loaded: bool,
    pub disk_loading: bool,
    pub disk_cursor: usize,
    pub disk_sort: DiskSort,
    pub disk_view_mode: DiskViewMode,
    pub disk_selected: HashSet<PathBuf>,
    pub disk_search_query: String,
    pub disk_search_active: bool,

    // Aba 4: Duplicados
    pub dupes_root_path: PathBuf,
    pub dupe_groups: Vec<DuplicateGroup>,
    pub dupes_loaded: bool,
    pub dupes_loading: bool,
    pub dupes_cursor: usize,

    // Modal de confirmação
    pub confirm_modal: Option<PendingConfirm>,
}

impl App {
    pub fn new(initial_tab: InitialTab, custom_path: Option<PathBuf>, config: AppConfig) -> Self {
        let active_tab = match initial_tab {
            InitialTab::Junk => ActiveTab::Junk,
            InitialTab::Projects => ActiveTab::Projects,
            InitialTab::Disk => ActiveTab::Disk,
            InitialTab::Dupes => ActiveTab::Dupes,
        };

        let project_roots = if let Some(ref p) = custom_path {
            vec![p.clone()]
        } else {
            resolved_project_roots(&config)
        };

        let base_path = custom_path
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));

        let disk_space = disk_usage_for(&base_path);
        let (bg_tx, bg_rx) = mpsc::channel();

        Self {
            config,
            active_tab,
            should_quit: false,
            status_message:
                "Tab/1-4: abas | Espaço: marcar | d: limpar | /: buscar (Disco) | q: sair"
                    .to_string(),
            tick_count: 0,
            bg_tx,
            bg_rx,
            disk_space,
            junk_items: Vec::new(),
            junk_loaded: false,
            junk_loading: false,
            junk_cursor: 0,
            safety_filter: SafetyFilter::All,
            project_roots,
            project_artifacts: Vec::new(),
            projects_loaded: false,
            projects_loading: false,
            projects_cursor: 0,
            project_min_days_filter: 0,
            disk_root_path: base_path.clone(),
            disk_stack: Vec::new(),
            disk_largest_files: Vec::new(),
            disk_loaded: false,
            disk_loading: false,
            disk_cursor: 0,
            disk_sort: DiskSort::SizeDesc,
            disk_view_mode: DiskViewMode::Tree,
            disk_selected: HashSet::new(),
            disk_search_query: String::new(),
            disk_search_active: false,
            dupes_root_path: base_path,
            dupe_groups: Vec::new(),
            dupes_loaded: false,
            dupes_loading: false,
            dupes_cursor: 0,
            confirm_modal: None,
        }
    }

    pub fn default_remove_mode(&self) -> RemoveMode {
        if self.config.use_trash_by_default {
            RemoveMode::Trash
        } else {
            RemoveMode::Permanent
        }
    }

    pub fn spinner_char(&self) -> &'static str {
        const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        FRAMES[self.tick_count % FRAMES.len()]
    }

    pub fn is_current_tab_loading(&self) -> bool {
        match self.active_tab {
            ActiveTab::Junk => self.junk_loading,
            ActiveTab::Projects => self.projects_loading,
            ActiveTab::Disk => self.disk_loading,
            ActiveTab::Dupes => self.dupes_loading,
        }
    }

    pub fn poll_background_events(&mut self) {
        self.tick_count = self.tick_count.wrapping_add(1);
        while let Ok(evt) = self.bg_rx.try_recv() {
            match evt {
                BgEvent::JunkLoaded(items) => {
                    let total: u64 = items.iter().map(|i| i.size_bytes).sum();
                    self.status_message = format!(
                        "Encontrados {} itens de lixo/cache ({}).",
                        items.len(),
                        format_bytes(total)
                    );
                    self.junk_items = items;
                    self.junk_loaded = true;
                    self.junk_loading = false;
                    self.junk_cursor = 0;
                }
                BgEvent::ProjectsLoaded(arts) => {
                    let total: u64 = arts.iter().map(|a| a.size_bytes).sum();
                    self.status_message = format!(
                        "Encontrados {} artefatos de build ({}).",
                        arts.len(),
                        format_bytes(total)
                    );
                    self.project_artifacts = arts;
                    self.projects_loaded = true;
                    self.projects_loading = false;
                    self.projects_cursor = 0;
                }
                BgEvent::DiskLoaded {
                    analysis,
                    replace_stack,
                } => {
                    self.status_message = format!(
                        "Analisado {} ({}, {} arquivos).",
                        shorten_home(&analysis.root.path),
                        format_bytes(analysis.root.size_bytes),
                        analysis.root.file_count
                    );
                    self.disk_largest_files = analysis.largest_files;
                    if replace_stack || self.disk_stack.is_empty() {
                        self.disk_stack = vec![analysis.root];
                    } else if let Some(last) = self.disk_stack.last_mut() {
                        *last = analysis.root;
                    }
                    self.disk_loaded = true;
                    self.disk_loading = false;
                    self.disk_cursor = 0;
                }
                BgEvent::DiskSubdirLoaded(node) => {
                    self.disk_stack.push(node);
                    self.disk_cursor = 0;
                    self.disk_loading = false;
                }
                BgEvent::DupesLoaded(groups) => {
                    let total_rec: u64 = groups.iter().map(|g| g.reclaimable_bytes()).sum();
                    self.status_message = format!(
                        "Encontrados {} grupos de duplicados ({} recuperáveis). Aperte 'a' para marcar cópias extras.",
                        groups.len(),
                        format_bytes(total_rec)
                    );
                    self.dupe_groups = groups;
                    self.dupes_loaded = true;
                    self.dupes_loading = false;
                    self.dupes_cursor = 0;
                }
                BgEvent::DiskSpaceUpdated(info) => {
                    self.disk_space = info;
                }
            }
        }
    }

    pub fn ensure_current_tab_loaded(&mut self) {
        match self.active_tab {
            ActiveTab::Junk if !self.junk_loaded && !self.junk_loading => self.start_reload_junk(),
            ActiveTab::Projects if !self.projects_loaded && !self.projects_loading => {
                self.start_reload_projects()
            }
            ActiveTab::Disk if !self.disk_loaded && !self.disk_loading => {
                self.start_reload_disk_current(false)
            }
            ActiveTab::Dupes if !self.dupes_loaded && !self.dupes_loading => {
                self.start_reload_dupes()
            }
            _ => {}
        }
    }

    pub fn refresh_disk_space_async(&self) {
        let tx = self.bg_tx.clone();
        let path = self.disk_root_path.clone();
        thread::spawn(move || {
            let _ = tx.send(BgEvent::DiskSpaceUpdated(disk_usage_for(&path)));
        });
    }

    pub fn start_reload_junk(&mut self) {
        if self.junk_loading {
            return;
        }
        self.junk_loading = true;
        self.status_message = "Escaneando lixo e caches em paralelo...".to_string();
        let tx = self.bg_tx.clone();
        let cfg = self.config.clone();
        thread::spawn(move || {
            let items = scan_all_junk(&cfg);
            let _ = tx.send(BgEvent::JunkLoaded(items));
        });
    }

    pub fn start_reload_projects(&mut self) {
        if self.projects_loading {
            return;
        }
        self.projects_loading = true;
        self.status_message = "Escaneando artefatos de projetos...".to_string();
        let tx = self.bg_tx.clone();
        let roots = self.project_roots.clone();
        let min_bytes = self.config.min_project_size_mb.saturating_mul(1024 * 1024);
        let cfg = self.config.clone();
        thread::spawn(move || {
            let arts = scan_projects(&roots, min_bytes, 0, &cfg);
            let _ = tx.send(BgEvent::ProjectsLoaded(arts));
        });
    }

    pub fn start_reload_disk_current(&mut self, replace_stack: bool) {
        if self.disk_loading {
            return;
        }
        self.disk_loading = true;
        let target = if replace_stack {
            self.disk_root_path.clone()
        } else {
            self.disk_stack
                .last()
                .map(|n| n.path.clone())
                .unwrap_or_else(|| self.disk_root_path.clone())
        };
        self.status_message = format!("Analisando {}...", shorten_home(&target));
        let tx = self.bg_tx.clone();
        thread::spawn(move || {
            let analysis = analyze_directory_full(&target);
            let _ = tx.send(BgEvent::DiskLoaded {
                analysis,
                replace_stack,
            });
        });
    }

    pub fn start_reload_dupes(&mut self) {
        if self.dupes_loading {
            return;
        }
        self.dupes_loading = true;
        let target = self.dupes_root_path.clone();
        let min_bytes = self.config.min_dupe_size_kb.saturating_mul(1024);
        self.status_message = format!(
            "Buscando duplicados (>= {}) com blake3 em {}...",
            format_bytes(min_bytes),
            shorten_home(&target)
        );
        let tx = self.bg_tx.clone();
        let cfg = self.config.clone();
        thread::spawn(move || {
            let groups = find_duplicates(&target, min_bytes, &cfg);
            let _ = tx.send(BgEvent::DupesLoaded(groups));
        });
    }

    pub fn visible_junk_indices(&self) -> Vec<usize> {
        self.junk_items
            .iter()
            .enumerate()
            .filter(|(_, item)| self.safety_filter.matches(item.safety))
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn visible_project_indices(&self) -> Vec<usize> {
        self.project_artifacts
            .iter()
            .enumerate()
            .filter(|(_, a)| a.inactive_days >= self.project_min_days_filter)
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn current_disk_node(&self) -> Option<&DiskNode> {
        self.disk_stack.last()
    }

    /// Retorna os índices dos filhos do diretório atual filtrados por busca e ordenados pelo critério ativo.
    pub fn visible_disk_tree_indices(&self) -> Vec<usize> {
        let Some(cur) = self.current_disk_node() else {
            return Vec::new();
        };
        let query = self.disk_search_query.trim().to_lowercase();
        let mut indices: Vec<usize> = cur
            .children
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                if query.is_empty() {
                    true
                } else {
                    c.name.to_lowercase().contains(&query)
                }
            })
            .map(|(i, _)| i)
            .collect();

        indices.sort_by(|&a, &b| {
            let ca = &cur.children[a];
            let cb = &cur.children[b];
            match self.disk_sort {
                DiskSort::SizeDesc => cb.size_bytes.cmp(&ca.size_bytes),
                DiskSort::FilesDesc => cb.file_count.cmp(&ca.file_count),
                DiskSort::NameAsc => ca.name.to_lowercase().cmp(&cb.name.to_lowercase()),
                DiskSort::RecentDesc => cb.modified_secs.cmp(&ca.modified_secs),
            }
        });
        indices
    }

    /// Retorna os índices dos top maiores arquivos filtrados por busca e ordenados pelo critério ativo.
    pub fn visible_disk_largest_indices(&self) -> Vec<usize> {
        let query = self.disk_search_query.trim().to_lowercase();
        let mut indices: Vec<usize> = self
            .disk_largest_files
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                if query.is_empty() {
                    true
                } else {
                    f.path.to_string_lossy().to_lowercase().contains(&query)
                }
            })
            .map(|(i, _)| i)
            .collect();

        indices.sort_by(|&a, &b| {
            let fa = &self.disk_largest_files[a];
            let fb = &self.disk_largest_files[b];
            match self.disk_sort {
                DiskSort::SizeDesc | DiskSort::FilesDesc => fb.size_bytes.cmp(&fa.size_bytes),
                DiskSort::NameAsc => fa.path.cmp(&fb.path),
                DiskSort::RecentDesc => fb.modified_secs.cmp(&fa.modified_secs),
            }
        });
        indices
    }

    pub fn visible_dupe_rows(&self) -> Vec<DupeRow> {
        let mut rows = Vec::new();
        for (g_idx, group) in self.dupe_groups.iter().enumerate() {
            rows.push(DupeRow::Header(g_idx));
            for f_idx in 0..group.files.len() {
                rows.push(DupeRow::File {
                    group_idx: g_idx,
                    file_idx: f_idx,
                });
            }
        }
        rows
    }

    pub fn move_up(&mut self) {
        match self.active_tab {
            ActiveTab::Junk => self.junk_cursor = self.junk_cursor.saturating_sub(1),
            ActiveTab::Projects => self.projects_cursor = self.projects_cursor.saturating_sub(1),
            ActiveTab::Disk => self.disk_cursor = self.disk_cursor.saturating_sub(1),
            ActiveTab::Dupes => self.dupes_cursor = self.dupes_cursor.saturating_sub(1),
        }
    }

    pub fn move_down(&mut self) {
        match self.active_tab {
            ActiveTab::Junk => {
                let len = self.visible_junk_indices().len();
                if len > 0 && self.junk_cursor + 1 < len {
                    self.junk_cursor += 1;
                }
            }
            ActiveTab::Projects => {
                let len = self.visible_project_indices().len();
                if len > 0 && self.projects_cursor + 1 < len {
                    self.projects_cursor += 1;
                }
            }
            ActiveTab::Disk => {
                let len = match self.disk_view_mode {
                    DiskViewMode::Tree => self.visible_disk_tree_indices().len(),
                    DiskViewMode::LargestFiles => self.visible_disk_largest_indices().len(),
                };
                if len > 0 && self.disk_cursor + 1 < len {
                    self.disk_cursor += 1;
                }
            }
            ActiveTab::Dupes => {
                let len = self.visible_dupe_rows().len();
                if len > 0 && self.dupes_cursor + 1 < len {
                    self.dupes_cursor += 1;
                }
            }
        }
    }

    pub fn toggle_select(&mut self) {
        match self.active_tab {
            ActiveTab::Junk => {
                let visible = self.visible_junk_indices();
                if let Some(&real_idx) = visible.get(self.junk_cursor) {
                    self.junk_items[real_idx].selected = !self.junk_items[real_idx].selected;
                }
            }
            ActiveTab::Projects => {
                let visible = self.visible_project_indices();
                if let Some(&real_idx) = visible.get(self.projects_cursor) {
                    self.project_artifacts[real_idx].selected =
                        !self.project_artifacts[real_idx].selected;
                }
            }
            ActiveTab::Disk => {
                if let Some(path) = self.current_disk_cursor_path() {
                    if is_protected_path(&path) {
                        self.status_message = format!(
                            "BLOQUEADO: {} é um caminho protegido.",
                            shorten_home(&path)
                        );
                        return;
                    }
                    if !self.disk_selected.remove(&path) {
                        self.disk_selected.insert(path);
                    }
                }
            }
            ActiveTab::Dupes => {
                let rows = self.visible_dupe_rows();
                if let Some(DupeRow::File {
                    group_idx,
                    file_idx,
                }) = rows.get(self.dupes_cursor)
                {
                    let f = &mut self.dupe_groups[*group_idx].files[*file_idx];
                    f.selected = !f.selected;
                }
            }
        }
    }

    pub fn toggle_select_all_smart(&mut self) {
        match self.active_tab {
            ActiveTab::Junk => {
                let safe_indices: Vec<usize> = self
                    .visible_junk_indices()
                    .into_iter()
                    .filter(|&i| {
                        self.junk_items[i].safety == SafetyLevel::Safe
                            && !self.junk_items[i].requires_sudo
                    })
                    .collect();
                let all_selected = !safe_indices.is_empty()
                    && safe_indices.iter().all(|&i| self.junk_items[i].selected);
                for i in safe_indices {
                    self.junk_items[i].selected = !all_selected;
                }
            }
            ActiveTab::Projects => {
                let visible = self.visible_project_indices();
                let all_selected = !visible.is_empty()
                    && visible.iter().all(|&i| self.project_artifacts[i].selected);
                for i in visible {
                    self.project_artifacts[i].selected = !all_selected;
                }
            }
            ActiveTab::Disk => {
                self.disk_selected.clear();
                self.status_message = "Seleção da aba Disco limpa.".to_string();
            }
            ActiveTab::Dupes => {
                // Auto-seleção inteligente: mantém índice 0 (cópia mais antiga) e marca/desmarca índices >= 1
                let any_unselected_extra = self.dupe_groups.iter().any(|g| {
                    g.files.iter().skip(1).any(|f| !f.selected)
                });
                for g in &mut self.dupe_groups {
                    for (idx, f) in g.files.iter_mut().enumerate() {
                        f.selected = if idx == 0 {
                            false
                        } else {
                            any_unselected_extra
                        };
                    }
                }
                self.status_message = if any_unselected_extra {
                    "Marcadas todas as cópias extras (mantendo a cópia mais antiga de cada grupo)."
                        .to_string()
                } else {
                    "Desmarcadas todas as cópias duplicadas.".to_string()
                };
            }
        }
    }

    pub fn cycle_filter(&mut self) {
        match self.active_tab {
            ActiveTab::Junk => {
                self.safety_filter = self.safety_filter.next();
                self.junk_cursor = 0;
                self.status_message = format!("Filtro: {}", self.safety_filter.label());
            }
            ActiveTab::Projects => {
                self.project_min_days_filter = match self.project_min_days_filter {
                    0 => 7,
                    7 => 30,
                    30 => 90,
                    _ => 0,
                };
                self.projects_cursor = 0;
                self.status_message = if self.project_min_days_filter == 0 {
                    "Mostrando todos os projetos.".to_string()
                } else {
                    format!(
                        "Mostrando projetos inativos há >= {} dias.",
                        self.project_min_days_filter
                    )
                };
            }
            ActiveTab::Disk | ActiveTab::Dupes => {}
        }
    }

    pub fn cycle_disk_sort(&mut self) {
        if self.active_tab == ActiveTab::Disk {
            self.disk_sort = self.disk_sort.next();
            self.disk_cursor = 0;
            self.status_message = format!("Ordenação: {}", self.disk_sort.label());
        }
    }

    pub fn toggle_disk_view_mode(&mut self) {
        if self.active_tab == ActiveTab::Disk {
            self.disk_view_mode = self.disk_view_mode.toggle();
            self.disk_cursor = 0;
            self.status_message = format!("Visão: {}", self.disk_view_mode.label());
        }
    }

    pub fn current_disk_cursor_path(&self) -> Option<PathBuf> {
        match self.disk_view_mode {
            DiskViewMode::Tree => {
                let cur = self.current_disk_node()?;
                let vis = self.visible_disk_tree_indices();
                let &idx = vis.get(self.disk_cursor)?;
                Some(cur.children[idx].path.clone())
            }
            DiskViewMode::LargestFiles => {
                let vis = self.visible_disk_largest_indices();
                let &idx = vis.get(self.disk_cursor)?;
                Some(self.disk_largest_files[idx].path.clone())
            }
        }
    }

    pub fn current_disk_cursor_size(&self) -> u64 {
        match self.disk_view_mode {
            DiskViewMode::Tree => {
                let Some(cur) = self.current_disk_node() else {
                    return 0;
                };
                let vis = self.visible_disk_tree_indices();
                vis.get(self.disk_cursor)
                    .map(|&idx| cur.children[idx].size_bytes)
                    .unwrap_or(0)
            }
            DiskViewMode::LargestFiles => {
                let vis = self.visible_disk_largest_indices();
                vis.get(self.disk_cursor)
                    .map(|&idx| self.disk_largest_files[idx].size_bytes)
                    .unwrap_or(0)
            }
        }
    }

    pub fn open_selected_in_fm(&mut self) {
        let target = match self.active_tab {
            ActiveTab::Disk => self.current_disk_cursor_path(),
            ActiveTab::Projects => {
                let vis = self.visible_project_indices();
                vis.get(self.projects_cursor)
                    .map(|&i| self.project_artifacts[i].project_root.clone())
            }
            ActiveTab::Dupes => {
                let rows = self.visible_dupe_rows();
                if let Some(DupeRow::File {
                    group_idx,
                    file_idx,
                }) = rows.get(self.dupes_cursor)
                {
                    Some(self.dupe_groups[*group_idx].files[*file_idx].path.clone())
                } else {
                    None
                }
            }
            ActiveTab::Junk => None,
        };

        if let Some(p) = target {
            match open_in_file_manager(&p) {
                Ok(()) => {
                    self.status_message = format!("Abrindo {} no gerenciador...", shorten_home(&p));
                }
                Err(e) => {
                    self.status_message = format!("Erro ao abrir: {}", e);
                }
            }
        }
    }

    pub fn disk_enter(&mut self) {
        if self.active_tab != ActiveTab::Disk || self.disk_view_mode != DiskViewMode::Tree {
            return;
        }
        if self.disk_loading {
            return;
        }

        let vis = self.visible_disk_tree_indices();
        let Some(&child_idx) = vis.get(self.disk_cursor) else {
            return;
        };
        let child = {
            let Some(cur) = self.current_disk_node() else {
                return;
            };
            cur.children[child_idx].clone()
        };

        if !child.is_dir {
            self.status_message = format!(
                "Arquivo: {} ({})",
                shorten_home(&child.path),
                format_bytes(child.size_bytes)
            );
            return;
        }

        self.disk_search_query.clear();
        self.disk_search_active = false;

        if child.children.is_empty() && child.size_bytes > 0 {
            self.disk_loading = true;
            self.status_message = format!("Carregando {}...", shorten_home(&child.path));
            let tx = self.bg_tx.clone();
            let path = child.path;
            thread::spawn(move || {
                let node = analyze_directory(&path);
                let _ = tx.send(BgEvent::DiskSubdirLoaded(node));
            });
        } else {
            self.disk_stack.push(child);
            self.disk_cursor = 0;
        }
    }

    pub fn disk_go_up(&mut self) {
        if self.active_tab != ActiveTab::Disk || self.disk_view_mode != DiskViewMode::Tree {
            return;
        }
        if self.disk_loading {
            return;
        }

        self.disk_search_query.clear();
        self.disk_search_active = false;

        if self.disk_stack.len() > 1 {
            self.disk_stack.pop();
            self.disk_cursor = 0;
        } else if let Some(cur) = self.disk_stack.first() {
            if let Some(parent) = cur.path.parent() {
                self.disk_root_path = parent.to_path_buf();
                self.start_reload_disk_current(true);
            }
        }
    }

    pub fn request_clean(&mut self) {
        let default_mode = self.default_remove_mode();

        match self.active_tab {
            ActiveTab::Junk => {
                let selected: Vec<usize> = self
                    .junk_items
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| i.selected)
                    .map(|(idx, _)| idx)
                    .collect();

                if selected.is_empty() {
                    self.status_message =
                        "Nenhum item marcado. Use Espaço para selecionar ou 'a' para todos os SAFE."
                            .to_string();
                    return;
                }

                let total_bytes: u64 = selected
                    .iter()
                    .map(|&i| self.junk_items[i].size_bytes)
                    .sum();
                let has_sudo = selected.iter().any(|&i| self.junk_items[i].requires_sudo);
                self.confirm_modal = Some(PendingConfirm::Junk {
                    indices: selected,
                    total_bytes,
                    has_sudo,
                    mode: default_mode,
                });
            }
            ActiveTab::Projects => {
                let selected: Vec<usize> = self
                    .project_artifacts
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.selected)
                    .map(|(idx, _)| idx)
                    .collect();

                if selected.is_empty() {
                    self.status_message =
                        "Nenhum artefato marcado. Use Espaço para selecionar.".to_string();
                    return;
                }

                let total_bytes: u64 = selected
                    .iter()
                    .map(|&i| self.project_artifacts[i].size_bytes)
                    .sum();
                self.confirm_modal = Some(PendingConfirm::Projects {
                    indices: selected,
                    total_bytes,
                    mode: default_mode,
                });
            }
            ActiveTab::Disk => {
                if !self.disk_selected.is_empty() {
                    let paths: Vec<PathBuf> = self.disk_selected.iter().cloned().collect();
                    let total_bytes: u64 = paths
                        .iter()
                        .map(|p| self.lookup_disk_size(p))
                        .sum();
                    self.confirm_modal = Some(PendingConfirm::DiskPaths {
                        paths,
                        total_bytes,
                        mode: default_mode,
                    });
                } else if let Some(path) = self.current_disk_cursor_path() {
                    if is_protected_path(&path) {
                        self.status_message = format!(
                            "BLOQUEADO: {} é um caminho protegido pelo tidyrs.",
                            shorten_home(&path)
                        );
                        return;
                    }
                    let size_bytes = self.current_disk_cursor_size();
                    self.confirm_modal = Some(PendingConfirm::DiskPaths {
                        paths: vec![path],
                        total_bytes: size_bytes,
                        mode: default_mode,
                    });
                }
            }
            ActiveTab::Dupes => {
                let mut paths = Vec::new();
                let mut total_bytes = 0u64;
                let mut all_copies_warning = false;

                for group in &self.dupe_groups {
                    let sel_count = group.files.iter().filter(|f| f.selected).count();
                    if sel_count > 0 && sel_count == group.files.len() {
                        all_copies_warning = true;
                    }
                    for f in &group.files {
                        if f.selected {
                            paths.push(f.path.clone());
                            total_bytes = total_bytes.saturating_add(group.file_size);
                        }
                    }
                }

                if paths.is_empty() {
                    self.status_message =
                        "Nenhuma duplicata marcada. Aperte 'a' para auto-marcar cópias extras ou Espaço."
                            .to_string();
                    return;
                }

                self.confirm_modal = Some(PendingConfirm::DupePaths {
                    paths,
                    total_bytes,
                    all_copies_warning,
                    mode: default_mode,
                });
            }
        }
    }

    fn lookup_disk_size(&self, path: &PathBuf) -> u64 {
        for node in &self.disk_stack {
            if let Some(c) = node.children.iter().find(|c| &c.path == path) {
                return c.size_bytes;
            }
        }
        if let Some(f) = self.disk_largest_files.iter().find(|f| &f.path == path) {
            return f.size_bytes;
        }
        0
    }

    pub fn needs_terminal_suspend_for_confirm(&self) -> bool {
        matches!(
            self.confirm_modal,
            Some(PendingConfirm::Junk { has_sudo: true, .. })
        )
    }

    pub fn execute_confirmed(&mut self, dry_run: bool) {
        let Some(pending) = self.confirm_modal.take() else {
            return;
        };

        let mode = pending.mode();

        match pending {
            PendingConfirm::Junk { indices, .. } => {
                let chosen: Vec<JunkItem> = indices
                    .iter()
                    .filter_map(|&i| self.junk_items.get(i).cloned())
                    .collect();
                let report = clean_junk_items(&chosen, mode, dry_run);
                if dry_run {
                    self.status_message = format!(
                        "[DRY-RUN | {}] {} itens simulados — liberaria {}.",
                        mode.label(),
                        report.succeeded,
                        format_bytes(report.bytes_freed)
                    );
                } else {
                    self.start_reload_junk();
                    self.refresh_disk_space_async();
                    self.status_message = format!(
                        "Limpeza [{}]: {}/{} itens ({} liberados).",
                        mode.label(),
                        report.succeeded,
                        report.attempted,
                        format_bytes(report.bytes_freed)
                    );
                }
            }
            PendingConfirm::Projects { indices, .. } => {
                let chosen: Vec<ProjectArtifact> = indices
                    .iter()
                    .filter_map(|&i| self.project_artifacts.get(i).cloned())
                    .collect();
                let report = clean_project_artifacts(&chosen, mode, dry_run);
                if dry_run {
                    self.status_message = format!(
                        "[DRY-RUN | {}] {} artefatos — liberaria {}.",
                        mode.label(),
                        report.succeeded,
                        format_bytes(report.bytes_freed)
                    );
                } else {
                    self.start_reload_projects();
                    self.refresh_disk_space_async();
                    self.status_message = format!(
                        "Artefatos [{}]: {}/{} removidos ({} liberados).",
                        mode.label(),
                        report.succeeded,
                        report.attempted,
                        format_bytes(report.bytes_freed)
                    );
                }
            }
            PendingConfirm::DiskPaths { paths, .. } => {
                let report = clean_paths(&paths, mode, dry_run);
                if dry_run {
                    self.status_message = format!(
                        "[DRY-RUN | {}] {} itens — liberaria {}.",
                        mode.label(),
                        report.succeeded,
                        format_bytes(report.bytes_freed)
                    );
                } else {
                    self.disk_selected.clear();
                    self.start_reload_disk_current(false);
                    self.refresh_disk_space_async();
                    self.status_message = format!(
                        "Disco [{}]: {}/{} removidos ({} liberados).",
                        mode.label(),
                        report.succeeded,
                        report.attempted,
                        format_bytes(report.bytes_freed)
                    );
                }
            }
            PendingConfirm::DupePaths { paths, .. } => {
                let report = clean_paths(&paths, mode, dry_run);
                if dry_run {
                    self.status_message = format!(
                        "[DRY-RUN | {}] {} duplicatas — liberaria {}.",
                        mode.label(),
                        report.succeeded,
                        format_bytes(report.bytes_freed)
                    );
                } else {
                    self.start_reload_dupes();
                    self.refresh_disk_space_async();
                    self.status_message = format!(
                        "Duplicados [{}]: {}/{} removidos ({} liberados).",
                        mode.label(),
                        report.succeeded,
                        report.attempted,
                        format_bytes(report.bytes_freed)
                    );
                }
            }
        }
    }
}
