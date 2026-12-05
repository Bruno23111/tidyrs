use crate::format::parse_human_size_loose;
use crate::fs_utils::command_exists;
use crate::model::{Category, CleanAction, JunkItem, SafetyLevel};
use std::process::{Command, Stdio};

pub fn scan_containers_and_flatpak_unused() -> Vec<JunkItem> {
    let mut items = Vec::new();

    if command_exists("podman") {
        if let Some(item) = scan_engine("podman", "Podman") {
            items.push(item);
        }
    }

    if command_exists("docker") {
        if let Some(item) = scan_engine("docker", "Docker") {
            items.push(item);
        }
    }

    if command_exists("flatpak") {
        if let Some(item) = scan_flatpak_unused() {
            items.push(item);
        }
    }

    items
}

fn scan_engine(bin: &str, label: &str) -> Option<JunkItem> {
    let output = Command::new(bin)
        .args(["system", "df"])
        .stderr(Stdio::null())
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut reclaimable_total = 0u64;
    let mut details = Vec::new();

    for line in stdout.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 5 {
            continue;
        }
        // Linhas típicas:
        // Images         44   2   3.507GB   2.997GB (85%)
        // Containers     4    0   837.1kB   837.1kB (100%)
        // Local Volumes  2    2   138.4MB   0B (0%)
        // Build Cache    0    0   0B        0B
        let is_volume = line.starts_with("Local Volumes") || line.starts_with("Volumes");
        if is_volume {
            // Não contabiliza volumes para preservar bancos de dados e dados persistentes
            continue;
        }

        // O campo RECLAIMABLE fica antes de `(XX%)` ou é a última coluna
        let reclaim_token = if cols.last().is_some_and(|c| c.starts_with('(')) && cols.len() >= 2 {
            cols[cols.len() - 2]
        } else {
            cols[cols.len() - 1]
        };

        if let Some(bytes) = parse_human_size_loose(reclaim_token) {
            if bytes > 0 {
                reclaimable_total = reclaimable_total.saturating_add(bytes);
                let kind = if line.starts_with("Build Cache") {
                    "Build Cache"
                } else {
                    cols[0]
                };
                details.push(format!("{}: {}", kind, reclaim_token));
            }
        }
    }

    if reclaimable_total < 1024 * 1024 {
        return None;
    }

    Some(JunkItem {
        id: format!("container-{}", bin),
        name: format!("{}: imagens/containers não utilizados", label),
        category: Category::Containers,
        safety: SafetyLevel::Moderate,
        size_bytes: reclaimable_total,
        description: format!(
            "Executa `{} system prune -a -f` (preserva volumes ativos). Recuperável: {}.",
            bin,
            details.join(", ")
        ),
        path_display: format!("{} system df", bin),
        action: CleanAction::RunCommand {
            program: bin.to_string(),
            args: vec![
                "system".to_string(),
                "prune".to_string(),
                "-a".to_string(),
                "-f".to_string(),
            ],
            requires_sudo: false,
        },
        requires_sudo: false,
        selected: false,
    })
}

fn scan_flatpak_unused() -> Option<JunkItem> {
    let output = Command::new("flatpak")
        .args(["list", "--unused", "--columns=application,size"])
        .stderr(Stdio::null())
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut total = 0u64;
    let mut count = 0usize;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        count += 1;
        // Formato: org.freedesktop.Platform  650,2 MB
        let parts: Vec<&str> = trimmed.split('\t').collect();
        if let Some(sz_str) = parts.get(1) {
            let compact = sz_str.replace('\u{a0}', "").replace(' ', "");
            if let Some(b) = parse_human_size_loose(&compact) {
                total = total.saturating_add(b);
            }
        }
    }

    if count == 0 {
        return None;
    }

    Some(JunkItem {
        id: "flatpak-unused".to_string(),
        name: format!("Flatpak: {} runtimes não utilizados", count),
        category: Category::Flatpak,
        safety: SafetyLevel::Safe,
        size_bytes: total,
        description: "Runtimes Flatpak órfãos (`flatpak uninstall --unused -y`).".to_string(),
        path_display: "flatpak --unused".to_string(),
        action: CleanAction::RunCommand {
            program: "flatpak".to_string(),
            args: vec![
                "uninstall".to_string(),
                "--unused".to_string(),
                "-y".to_string(),
            ],
            requires_sudo: false,
        },
        requires_sudo: false,
        selected: false,
    })
}
