use anyhow::{Result, bail};
use std::path::Path;

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut size = bytes as f64;
    let mut unit_idx = 0;

    while size >= 1024.0 && unit_idx < UNITS.len() - 1 {
        size /= 1024.0;
        unit_idx += 1;
    }

    if unit_idx == 0 {
        format!("{} {}", bytes, UNITS[unit_idx])
    } else {
        format!("{:.1} {}", size, UNITS[unit_idx])
    }
}

pub fn parse_size(input: &str) -> Result<u64> {
    let trimmed = input.trim().to_uppercase();
    if trimmed.is_empty() {
        bail!("Tamanho vazio");
    }

    let split_idx = trimmed
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(trimmed.len());

    let (num_part, unit_part) = trimmed.split_at(split_idx);
    let value: f64 = num_part
        .parse()
        .map_err(|_| anyhow::anyhow!("Número inválido em '{}'", input))?;

    if value < 0.0 {
        bail!("Tamanho não pode ser negativo");
    }

    let multiplier: f64 = match unit_part.trim() {
        "" | "B" => 1.0,
        "K" | "KB" | "KIB" => 1024.0,
        "M" | "MB" | "MIB" => 1024.0 * 1024.0,
        "G" | "GB" | "GIB" => 1024.0 * 1024.0 * 1024.0,
        "T" | "TB" | "TIB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        other => bail!("Unidade desconhecida '{}' em '{}'", other, input),
    };

    Ok((value * multiplier) as u64)
}

/// Faz parse de tamanhos exibidos por ferramentas externas (ex: `2.997GB`, `837.1kB`, `80M`, `138.4MB`).
pub fn parse_human_size_loose(input: &str) -> Option<u64> {
    let cleaned = input.trim().replace(',', ".");
    let token = cleaned.split_whitespace().next()?;
    parse_size(token).ok()
}

pub fn format_age_days(days: u64) -> String {
    match days {
        0 => "hoje".to_string(),
        1 => "1d".to_string(),
        2..=59 => format!("{}d", days),
        60..=364 => format!("{}m", days / 30),
        _ => format!("{}a", days / 365),
    }
}

pub fn shorten_home(path: &Path) -> String {
    if let Some(home) = dirs::home_dir() {
        if let Ok(rel) = path.strip_prefix(&home) {
            if rel.as_os_str().is_empty() {
                return "~".to_string();
            }
            return format!("~/{}", rel.display());
        }
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(1536 * 1024), "1.5 MiB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.0 GiB");
    }

    #[test]
    fn test_parse_size() {
        assert_eq!(parse_size("50M").unwrap(), 50 * 1024 * 1024);
        assert_eq!(parse_size("1.5G").unwrap(), (1.5 * 1024.0 * 1024.0 * 1024.0) as u64);
        assert_eq!(parse_size("256KiB").unwrap(), 256 * 1024);
        assert!(parse_size("abc").is_err());
    }

    #[test]
    fn test_parse_human_size_loose() {
        assert_eq!(parse_human_size_loose("2.997GB (85%)"), Some((2.997 * 1024.0 * 1024.0 * 1024.0) as u64));
        assert_eq!(parse_human_size_loose("837.1kB"), Some((837.1 * 1024.0) as u64));
        assert_eq!(parse_human_size_loose("0B"), Some(0));
    }
}
