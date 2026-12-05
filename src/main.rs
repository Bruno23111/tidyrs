mod analyzer;
mod cleaner;
mod cli;
mod config;
mod dupes;
mod format;
mod fs_utils;
mod model;
mod projects;
mod scanner;
mod tui;

use analyzer::analyze_directory_full;
use anyhow::Result;
use clap::Parser;
use cleaner::{clean_junk_items, clean_paths, clean_project_artifacts};
use cli::{Cli, Commands, ConfigAction, InitialTab};
use config::AppConfig;
use dupes::find_duplicates;
use format::{format_age_days, format_bytes, parse_size, shorten_home};
use fs_utils::RemoveMode;
use model::SafetyLevel;
use projects::{resolved_project_roots, scan_projects};
use scanner::{filter_by_safety, scan_all_junk};
use std::io::{self, Write};
use std::path::PathBuf;

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cfg = AppConfig::load();

    match cli.command {
        None => tui::run_tui(InitialTab::Junk, None, cfg),
        Some(Commands::Tui { path, tab }) => tui::run_tui(tab, path, cfg),
        Some(Commands::Scan { level, no_sudo }) => cmd_scan(level.into(), no_sudo, &cfg),
        Some(Commands::Clean {
            level,
            include_sudo,
            trash,
            execute,
            yes,
        }) => {
            let mode = if trash || cfg.use_trash_by_default {
                RemoveMode::Trash
            } else {
                RemoveMode::Permanent
            };
            cmd_clean(level.into(), include_sudo, mode, execute, yes, &cfg)
        }
        Some(Commands::Projects {
            path,
            min_size,
            older_than,
            clean,
            trash,
            execute,
            yes,
        }) => {
            let mode = if trash || cfg.use_trash_by_default {
                RemoveMode::Trash
            } else {
                RemoveMode::Permanent
            };
            cmd_projects(path, &min_size, older_than, clean, mode, execute, yes, &cfg)
        }
        Some(Commands::Analyze { path, top, files }) => cmd_analyze(path, top, files),
        Some(Commands::Dupes {
            path,
            min_size,
            clean,
            trash,
            execute,
            yes,
        }) => {
            let mode = if trash || cfg.use_trash_by_default {
                RemoveMode::Trash
            } else {
                RemoveMode::Permanent
            };
            cmd_dupes(path, min_size.as_deref(), clean, mode, execute, yes, &cfg)
        }
        Some(Commands::Config { action }) => cmd_config(action, &cfg),
    }
}

fn cmd_scan(max_level: SafetyLevel, no_sudo: bool, cfg: &AppConfig) -> Result<()> {
    let all = scan_all_junk(cfg);
    let items: Vec<_> = filter_by_safety(&all, max_level)
        .into_iter()
        .filter(|i| !no_sudo || !i.requires_sudo)
        .collect();

    if items.is_empty() {
        println!("Nenhum item removível encontrado para o nível {}.", max_level);
        return Ok(());
    }

    println!(
        "{:<6}  {:>10}  {:<18}  {}",
        "NÍVEL", "TAMANHO", "CATEGORIA", "ITEM"
    );
    println!("{}", "-".repeat(78));

    let mut total_bytes = 0u64;
    let mut safe_bytes = 0u64;

    for item in &items {
        total_bytes = total_bytes.saturating_add(item.size_bytes);
        if item.safety == SafetyLevel::Safe {
            safe_bytes = safe_bytes.saturating_add(item.size_bytes);
        }
        let sudo_mark = if item.requires_sudo { " [sudo]" } else { "" };
        println!(
            "[{:<4}]  {:>10}  {:<18}  {}{}",
            item.safety.label(),
            format_bytes(item.size_bytes),
            item.category.label(),
            item.name,
            sudo_mark
        );
    }

    println!("{}", "-".repeat(78));
    println!(
        "Total encontrado: {} ({} itens) | Apenas SAFE: {}",
        format_bytes(total_bytes),
        items.len(),
        format_bytes(safe_bytes)
    );
    println!(
        "Dica: execute `tidyrs clean --level safe` para simular ou `tidyrs` para abrir a TUI interativa."
    );

    Ok(())
}

fn cmd_clean(
    max_level: SafetyLevel,
    include_sudo: bool,
    mode: RemoveMode,
    execute: bool,
    yes: bool,
    cfg: &AppConfig,
) -> Result<()> {
    let all = scan_all_junk(cfg);
    let items: Vec<_> = filter_by_safety(&all, max_level)
        .into_iter()
        .filter(|i| include_sudo || !i.requires_sudo)
        .collect();

    if items.is_empty() {
        println!("Nada a limpar com os filtros atuais.");
        return Ok(());
    }

    let total: u64 = items.iter().map(|i| i.size_bytes).sum();
    let dry_run = !execute;

    println!(
        "{} [{}] — {} itens ({})",
        if dry_run {
            "MODO SIMULAÇÃO (DRY-RUN)"
        } else {
            "LIMPEZA REAL"
        },
        mode.label(),
        items.len(),
        format_bytes(total)
    );
    for item in &items {
        println!(
            "  [{:<4}] {:>10}  {} ({})",
            item.safety.label(),
            format_bytes(item.size_bytes),
            item.name,
            item.path_display
        );
    }

    if !dry_run && !yes && !ask_confirmation("Confirmar limpeza destes itens?")? {
        println!("Operação cancelada.");
        return Ok(());
    }

    let report = clean_junk_items(&items, mode, dry_run);
    print_report(&report);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn cmd_projects(
    path: Option<PathBuf>,
    min_size_str: &str,
    older_than: u64,
    clean: bool,
    mode: RemoveMode,
    execute: bool,
    yes: bool,
    cfg: &AppConfig,
) -> Result<()> {
    let min_size = parse_size(min_size_str)?;
    let roots = if let Some(p) = path {
        vec![p]
    } else {
        resolved_project_roots(cfg)
    };

    if roots.is_empty() {
        println!("Nenhum diretório de projetos padrão encontrado. Informe um caminho: `tidyrs projects <DIR>`.");
        return Ok(());
    }

    let artifacts = scan_projects(&roots, min_size, older_than, cfg);
    if artifacts.is_empty() {
        println!(
            "Nenhum artefato >= {} (inativo >= {}d) encontrado.",
            format_bytes(min_size),
            older_than
        );
        return Ok(());
    }

    println!(
        "{:>10}  {:>6}  {:<13}  {}",
        "TAMANHO", "IDADE", "ARTEFATO", "CAMINHO"
    );
    println!("{}", "-".repeat(80));

    let total: u64 = artifacts.iter().map(|a| a.size_bytes).sum();
    for art in &artifacts {
        println!(
            "{:>10}  {:>6}  {:<13}  {}",
            format_bytes(art.size_bytes),
            format_age_days(art.inactive_days),
            art.artifact_kind,
            shorten_home(&art.artifact_path)
        );
    }
    println!("{}", "-".repeat(80));
    println!(
        "Total: {} em {} artefatos.",
        format_bytes(total),
        artifacts.len()
    );

    if clean {
        let dry_run = !execute;
        if !dry_run
            && !yes
            && !ask_confirmation(&format!(
                "Confirmar remoção [{}] destes artefatos de build?",
                mode.label()
            ))?
        {
            println!("Operação cancelada.");
            return Ok(());
        }
        let report = clean_project_artifacts(&artifacts, mode, dry_run);
        print_report(&report);
    }

    Ok(())
}

fn cmd_analyze(path: Option<PathBuf>, top: usize, files_only: bool) -> Result<()> {
    let target = path
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));

    println!("Analisando {}...", shorten_home(&target));
    let analysis = analyze_directory_full(&target);

    println!(
        "\nTotal em {}: {} ({} arquivos)\n",
        shorten_home(&analysis.root.path),
        format_bytes(analysis.root.size_bytes),
        analysis.root.file_count
    );

    if files_only {
        println!("Top {} maiores arquivos individuais:\n", top);
        for entry in analysis.largest_files.iter().take(top) {
            println!(
                "  {:>10}  {}",
                format_bytes(entry.size_bytes),
                shorten_home(&entry.path)
            );
        }
    } else {
        let total = analysis.root.size_bytes.max(1);
        for child in analysis.root.children.iter().take(top) {
            let pct = (child.size_bytes as f64 / total as f64) * 100.0;
            let slash = if child.is_dir { "/" } else { "" };
            println!(
                "  {:>10}  ({:>5.1}%)  {}{}",
                format_bytes(child.size_bytes),
                pct,
                child.name,
                slash
            );
        }
    }

    println!(
        "\nDica: use `tidyrs tui --tab disk --path {}` para navegar interativamente.",
        analysis.root.path.display()
    );
    Ok(())
}

fn cmd_dupes(
    path: Option<PathBuf>,
    min_size_opt: Option<&str>,
    clean: bool,
    mode: RemoveMode,
    execute: bool,
    yes: bool,
    cfg: &AppConfig,
) -> Result<()> {
    let target = path
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));

    let min_size = match min_size_opt {
        Some(s) => parse_size(s)?,
        None => cfg.min_dupe_size_kb.saturating_mul(1024),
    };

    println!(
        "Buscando arquivos duplicados (>= {}) em {}...",
        format_bytes(min_size),
        shorten_home(&target)
    );

    let groups = find_duplicates(&target, min_size, cfg);
    if groups.is_empty() {
        println!("Nenhum arquivo duplicado encontrado.");
        return Ok(());
    }

    let total_reclaimable: u64 = groups.iter().map(|g| g.reclaimable_bytes()).sum();
    let total_extra_files: usize = groups.iter().map(|g| g.files.len().saturating_sub(1)).sum();

    for (idx, group) in groups.iter().take(25).enumerate() {
        println!(
            "\nGrupo #{} — {} cópias × {} (recuperável: {}) [blake3:{}..]",
            idx + 1,
            group.files.len(),
            format_bytes(group.file_size),
            format_bytes(group.reclaimable_bytes()),
            &group.hash[..12.min(group.hash.len())]
        );
        for (f_idx, f) in group.files.iter().enumerate() {
            let tag = if f_idx == 0 { "MANTER" } else { "DUPL. " };
            println!("  [{}] {}", tag, shorten_home(&f.path));
        }
    }

    if groups.len() > 25 {
        println!("\n... e mais {} grupos.", groups.len() - 25);
    }

    println!(
        "\nResumo: {} grupos | {} cópias extras | {} recuperáveis.",
        groups.len(),
        total_extra_files,
        format_bytes(total_reclaimable)
    );

    if clean {
        // Coleta todas as cópias extras (índice >= 1 em cada grupo, mantendo sempre a cópia 0)
        let extras: Vec<PathBuf> = groups
            .iter()
            .flat_map(|g| g.files.iter().skip(1).map(|f| f.path.clone()))
            .collect();
        let dry_run = !execute;
        if !dry_run
            && !yes
            && !ask_confirmation(&format!(
                "Confirmar remoção [{}] de {} arquivos duplicados ({}), mantendo 1 cópia de cada?",
                mode.label(),
                extras.len(),
                format_bytes(total_reclaimable)
            ))?
        {
            println!("Operação cancelada.");
            return Ok(());
        }
        let report = clean_paths(&extras, mode, dry_run);
        print_report(&report);
    }

    Ok(())
}

fn cmd_config(action: ConfigAction, cfg: &AppConfig) -> Result<()> {
    match action {
        ConfigAction::Init => {
            let path = AppConfig::init_default_file()?;
            println!("Arquivo de configuração pronto em: {}", shorten_home(&path));
        }
        ConfigAction::Show => {
            let path_str = AppConfig::config_path()
                .map(|p| shorten_home(&p))
                .unwrap_or_else(|| "(indisponível)".to_string());
            println!("Caminho: {}\n", path_str);
            println!("{}", toml::to_string_pretty(cfg)?);
        }
    }
    Ok(())
}

fn ask_confirmation(prompt: &str) -> Result<bool> {
    print!("\n{} [s/N]: ", prompt);
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let ans = input.trim().to_lowercase();
    Ok(ans == "s" || ans == "sim" || ans == "y" || ans == "yes")
}

fn print_report(report: &model::CleanReport) {
    let mode_txt = if report.used_trash {
        "Lixeira"
    } else {
        "Permanente"
    };
    if report.dry_run {
        println!(
            "\n[DRY-RUN | {}] {} itens simulados — seriam liberados {}.",
            mode_txt,
            report.succeeded,
            format_bytes(report.bytes_freed)
        );
        println!("Para executar de verdade, adicione `--execute`.");
    } else {
        println!(
            "\nConcluído [{}]: {}/{} itens processados — {} liberados.",
            mode_txt,
            report.succeeded,
            report.attempted,
            format_bytes(report.bytes_freed)
        );
    }

    if !report.failed.is_empty() {
        println!("\nFalhas ({}):", report.failed.len());
        for (name, err) in &report.failed {
            println!("  - {}: {}", name, err);
        }
    }
}
