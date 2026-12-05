use crate::model::SafetyLevel;
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "tidyrs",
    version,
    about = "Limpador de sistema, caches, projetos, duplicados e analisador de disco (CLI + TUI)"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Abre a interface interativa no terminal (TUI)
    Tui {
        /// Diretório inicial para Projetos / Analisador de Disco / Duplicados
        #[arg(short, long)]
        path: Option<PathBuf>,

        /// Aba inicial da TUI
        #[arg(short, long, value_enum, default_value_t = InitialTab::Junk)]
        tab: InitialTab,
    },

    /// Escaneia lixo e caches do sistema sem excluir nada
    Scan {
        /// Nível máximo de segurança exibido
        #[arg(short, long, value_enum, default_value_t = CliSafety::Aggressive)]
        level: CliSafety,

        /// Oculta itens que requerem sudo
        #[arg(long)]
        no_sudo: bool,
    },

    /// Limpa lixo e caches encontrados (dry-run por padrão; use --execute para apagar)
    Clean {
        /// Nível máximo de segurança incluído na limpeza
        #[arg(short, long, value_enum, default_value_t = CliSafety::Safe)]
        level: CliSafety,

        /// Inclui caches de sistema que exigem sudo (ex: dnf, PackageKit)
        #[arg(long)]
        include_sudo: bool,

        /// Move para a Lixeira do sistema (desfazível) em vez de remoção permanente
        #[arg(long)]
        trash: bool,

        /// Executa a exclusão de fato (sem esta flag, roda apenas em simulação/dry-run)
        #[arg(long)]
        execute: bool,

        /// Pula a confirmação interativa quando --execute está ativo
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// Encontra e opcionalmente limpa artefatos de build (target/, node_modules/, build/, bin/)
    Projects {
        /// Diretório raiz para buscar projetos (padrão: config.toml ou ~/Projetos, ~/Projects, ~/dev)
        path: Option<PathBuf>,

        /// Tamanho mínimo do artefato (ex: 20M, 100M, 1G)
        #[arg(short = 'm', long, default_value = "20M")]
        min_size: String,

        /// Apenas projetos sem modificação há pelo menos N dias
        #[arg(short = 'o', long, default_value_t = 0)]
        older_than: u64,

        /// Ativa modo de limpeza dos artefatos listados (dry-run sem --execute)
        #[arg(long)]
        clean: bool,

        /// Move para a Lixeira do sistema em vez de remoção permanente
        #[arg(long)]
        trash: bool,

        /// Executa a exclusão real quando combinado com --clean
        #[arg(long)]
        execute: bool,

        /// Pula confirmação interativa quando --clean e --execute estão ativos
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// Analisa uso de disco de um diretório e lista maiores pastas ou arquivos
    Analyze {
        /// Diretório a analisar (padrão: ~)
        path: Option<PathBuf>,

        /// Quantidade máxima de entradas exibidas
        #[arg(short = 'n', long, default_value_t = 20)]
        top: usize,

        /// Lista os maiores arquivos individuais em qualquer subpasta (visão flat)
        #[arg(short = 'f', long)]
        files: bool,
    },

    /// Detecta arquivos duplicados usando pipeline em 3 estágios com blake3
    Dupes {
        /// Diretório raiz para buscar duplicados (padrão: ~)
        path: Option<PathBuf>,

        /// Tamanho mínimo dos arquivos analisados (ex: 1M, 10M, 500K)
        #[arg(short = 'm', long)]
        min_size: Option<String>,

        /// Remove cópias extras mantendo a cópia mais antiga de cada grupo (dry-run sem --execute)
        #[arg(long)]
        clean: bool,

        /// Move duplicatas para a Lixeira do sistema em vez de remoção permanente
        #[arg(long)]
        trash: bool,

        /// Executa a remoção real quando combinado com --clean
        #[arg(long)]
        execute: bool,

        /// Pula confirmação interativa quando --clean e --execute estão ativos
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// Gerencia o arquivo de configuração (~/.config/tidyrs/config.toml)
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
}

#[derive(Subcommand, Debug)]
pub enum ConfigAction {
    /// Exibe a configuração atualmente carregada
    Show,
    /// Cria um ~/.config/tidyrs/config.toml padrão (não sobrescreve se já existir)
    Init,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliSafety {
    Safe,
    Moderate,
    Aggressive,
}

impl From<CliSafety> for SafetyLevel {
    fn from(value: CliSafety) -> Self {
        match value {
            CliSafety::Safe => SafetyLevel::Safe,
            CliSafety::Moderate => SafetyLevel::Moderate,
            CliSafety::Aggressive => SafetyLevel::Aggressive,
        }
    }
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitialTab {
    Junk,
    Projects,
    Disk,
    Dupes,
}
