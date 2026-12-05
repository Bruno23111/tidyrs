use crate::fs_utils::{
    RemoveMode, safe_remove_contents_with_mode, safe_remove_path_with_mode,
};
use crate::model::{Category, CleanAction, CleanReport, JunkItem, ProjectArtifact};
use anyhow::{Result, bail};
use std::path::PathBuf;
use std::process::Command;

pub fn clean_junk_items(items: &[JunkItem], mode: RemoveMode, dry_run: bool) -> CleanReport {
    let mut report = CleanReport {
        dry_run,
        used_trash: mode == RemoveMode::Trash,
        ..Default::default()
    };

    for item in items {
        report.attempted += 1;
        // A própria Lixeira nunca deve ser movida para a Lixeira
        let effective_mode = if item.category == Category::Trash {
            RemoveMode::Permanent
        } else {
            mode
        };
        match execute_action(&item.action, item.size_bytes, effective_mode, dry_run) {
            Ok(freed) => {
                report.succeeded += 1;
                report.bytes_freed = report.bytes_freed.saturating_add(freed);
            }
            Err(err) => {
                report.failed.push((item.name.clone(), err.to_string()));
            }
        }
    }

    report
}

pub fn clean_project_artifacts(
    artifacts: &[ProjectArtifact],
    mode: RemoveMode,
    dry_run: bool,
) -> CleanReport {
    let mut report = CleanReport {
        dry_run,
        used_trash: mode == RemoveMode::Trash,
        ..Default::default()
    };

    for art in artifacts {
        report.attempted += 1;
        match safe_remove_path_with_mode(&art.artifact_path, mode, dry_run) {
            Ok(freed) => {
                report.succeeded += 1;
                report.bytes_freed = report.bytes_freed.saturating_add(freed);
            }
            Err(err) => {
                report.failed.push((
                    format!("{}/{}", art.project_name, art.artifact_kind),
                    err.to_string(),
                ));
            }
        }
    }

    report
}

pub fn clean_paths(paths: &[PathBuf], mode: RemoveMode, dry_run: bool) -> CleanReport {
    let mut report = CleanReport {
        dry_run,
        used_trash: mode == RemoveMode::Trash,
        ..Default::default()
    };

    for path in paths {
        report.attempted += 1;
        match safe_remove_path_with_mode(path, mode, dry_run) {
            Ok(freed) => {
                report.succeeded += 1;
                report.bytes_freed = report.bytes_freed.saturating_add(freed);
            }
            Err(err) => {
                report
                    .failed
                    .push((path.display().to_string(), err.to_string()));
            }
        }
    }

    report
}

fn execute_action(
    action: &CleanAction,
    estimated_bytes: u64,
    mode: RemoveMode,
    dry_run: bool,
) -> Result<u64> {
    match action {
        CleanAction::RemovePath(path) => safe_remove_path_with_mode(path, mode, dry_run),
        CleanAction::RemoveContents(dir) => safe_remove_contents_with_mode(dir, mode, dry_run),
        CleanAction::RemovePaths(paths) => {
            let mut total = 0u64;
            for p in paths {
                total = total.saturating_add(safe_remove_path_with_mode(p, mode, dry_run)?);
            }
            Ok(total)
        }
        CleanAction::RemoveContentsMany(dirs) => {
            let mut total = 0u64;
            for d in dirs {
                total = total.saturating_add(safe_remove_contents_with_mode(d, mode, dry_run)?);
            }
            Ok(total)
        }
        CleanAction::RunCommand {
            program,
            args,
            requires_sudo,
        } => {
            if dry_run {
                return Ok(estimated_bytes);
            }

            let status = if *requires_sudo {
                Command::new("sudo").arg(program).args(args).status()
            } else {
                Command::new(program).args(args).status()
            };

            match status {
                Ok(s) if s.success() => Ok(estimated_bytes),
                Ok(s) => bail!(
                    "Comando `{} {}` encerrou com código {:?}",
                    program,
                    args.join(" "),
                    s.code()
                ),
                Err(e) => bail!("Falha ao executar `{}`: {}", program, e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, SafetyLevel};
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_clean_junk_items_dry_run_vs_real() {
        let tmp = tempdir().unwrap();
        let cache = tmp.path().join("fake_cache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("a.bin"), vec![7u8; 16384]).unwrap();

        let item = JunkItem {
            id: "test".to_string(),
            name: "Fake cache".to_string(),
            category: Category::UserCache,
            safety: SafetyLevel::Safe,
            size_bytes: 16384,
            description: "teste".to_string(),
            path_display: cache.display().to_string(),
            action: CleanAction::RemoveContents(cache.clone()),
            requires_sudo: false,
            selected: true,
        };

        let rep_dry = clean_junk_items(&[item.clone()], RemoveMode::Permanent, true);
        assert_eq!(rep_dry.succeeded, 1);
        assert!(cache.join("a.bin").exists());

        let rep_real = clean_junk_items(&[item], RemoveMode::Permanent, false);
        assert_eq!(rep_real.succeeded, 1);
        assert!(cache.exists());
        assert!(!cache.join("a.bin").exists());
    }
}
