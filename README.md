# tidyrs

[![CI](https://github.com/Bruno23111/tidyrs/actions/workflows/ci.yml/badge.svg)](https://github.com/Bruno23111/tidyrs/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/Rust-2024-orange?logo=rust)](https://www.rust-lang.org/)
[![Version](https://img.shields.io/badge/version-v0.2.0-blue)](https://github.com/Bruno23111/tidyrs/releases)
[![Platform](https://img.shields.io/badge/platform-Linux-informational?logo=linux)](https://www.kernel.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)

Utilitário rápido em **Rust** (**CLI + TUI interativa assíncrona**) para limpeza de sistema e caches, detecção inteligente de artefatos de projetos, busca de arquivos duplicados com **`blake3`** e análise visual de espaço em disco no Linux.

---

## Funcionalidades

- **TUI Assíncrona com Barra de Espaço em Disco em Tempo Real:**
  - Varreduras rodam em threads de background com spinner animado — a interface abre instantaneamente e nunca trava ao trocar de aba.
  - Barra de uso real da partição (SSD/HD) no topo, atualizada automaticamente após cada limpeza.
- **Aba 1 — Lixo & Caches (`scan` / `clean`):**
  - Lixeira (`~/.local/share/Trash`), `~/.cache`, subpastas seguras de cache em `~/.config`, Flatpak (`~/.var/app/*/cache`, backups antigos, `--unused`), temporários do usuário em `/tmp`.
  - Caches do sistema (`dnf`/`libdnf5`, PackageKit, `apt`, `pacman`, coredumps, `journalctl`), containers (`podman`/`docker` preservando volumes) e caches de dev (`npm`, `pnpm`, `yarn`, `bun`, `NuGet`, `pub`, `cargo`, `go mod`, `gradle`, `maven`, `pip`/`uv`, `~/.codex/.tmp`).
- **Aba 2 — Projetos (`projects`):**
  - Detecta `target/`, `node_modules/`, `build/`, `bin/`, `obj/`, `.dart_tool/`, `.venv/`, `.next/`, `dist/` validando manifestos do projeto (`Cargo.toml`, `package.json`, `.csproj`, `pubspec.yaml`, etc.) e calculando dias de inatividade.
- **Aba 3 — Analisador de Disco (`analyze`):**
  - Navegação de pastas estilo `ncdu` + visão **Top Maiores Arquivos** (`v` ou `analyze --files`).
  - Busca instantânea (`/`), ordenação (`s`: Tamanho / Arquivos / Nome / Recente), multi-seleção (`Espaço`) e abrir no gerenciador de arquivos (`o`).
- **Aba 4 — Duplicados (`dupes`):**
  - Pipeline em 3 estágios ultrarrápido: tamanho exato (ignorando hardlinks do mesmo inode) → hash parcial (início + fim) → hash completo **`blake3`** em paralelo (`rayon`).
  - Auto-seleção inteligente (`a`) que preserva a cópia mais antiga de cada grupo e marca as duplicatas extras.
- **Modo Lixeira/Quarentena + Configuração (`config.toml`):**
  - Suporte a mover para a Lixeira XDG (desfazível) via `--trash` na CLI ou tecla `m` no modal de confirmação da TUI.
  - Configuração persistente em `~/.config/tidyrs/config.toml` (`ignore_paths`, `project_roots`, `use_trash_by_default`, `min_project_size_mb`, `min_dupe_size_kb`).
- **Proteções contra acidentes:**
  - Lista rígida de caminhos protegidos (`/`, `/home`, `$HOME`, `~/.config`, `~/Projetos`, etc.), não segue symlinks e roda em `dry-run` por padrão na CLI.

---

## Instalação

```bash
git clone https://github.com/Bruno23111/tidyrs.git
cd tidyrs
cargo install --path .
```

Ou apenas compilar o binário otimizado:

```bash
cargo build --release
./target/release/tidyrs
```

---

## Exemplos de Uso (CLI)

```bash
# Abrir a TUI interativa
tidyrs
tidyrs tui --tab disk --path ~
tidyrs tui --tab dupes --path ~/Downloads

# Escanear e limpar caches (dry-run por padrão; --trash move para a Lixeira)
tidyrs scan
tidyrs clean --level safe --trash --execute

# Artefatos de projetos inativos
tidyrs projects --min-size 50M --older-than 14
tidyrs projects --min-size 50M --older-than 30 --clean --trash --execute

# Analisar disco (pastas ou top maiores arquivos individuais)
tidyrs analyze ~/Projetos
tidyrs analyze ~/Projetos --files --top 15

# Buscar duplicados com blake3 (e simular remoção mantendo 1 cópia)
tidyrs dupes ~/Downloads --min-size 1M
tidyrs dupes ~/Downloads --clean --trash

# Criar / visualizar configuração
tidyrs config init
tidyrs config show
```

---

## Atalhos da TUI

| Tecla | Ação |
|---|---|
| `Tab` / `Shift+Tab` / `1`-`4` | Alternar entre abas |
| `↑` `↓` ou `j` `k` | Navegar na lista |
| `Espaço` | Marcar / desmarcar item (todas as abas) |
| `a` | Auto-seleção inteligente (SAFE em Lixo / cópias extras em Duplicados / limpar seleção em Disco) |
| `/` | Buscar / filtrar em tempo real (aba Disco) |
| `s` | Alternar ordenação (Tamanho, Arquivos, Nome, Recente — aba Disco) |
| `v` | Alternar visão Pastas ↔ Top Maiores Arquivos (aba Disco) |
| `f` | Alternar filtro de segurança (Lixo) ou idade (Projetos) |
| `o` | Abrir pasta/arquivo no gerenciador do sistema (`xdg-open`) |
| `Enter` / `→` / `l` | Entrar na pasta (Disco) ou marcar item |
| `Backspace` / `←` / `h` | Subir diretório (Disco) |
| `d` / `Delete` | Abrir modal de confirmação (`m` alterna Lixeira/Permanente, `t` dry-run) |
| `r` | Re-escanear aba atual em background |
| `q` / `Esc` | Sair (ou limpar busca ativa) |

---

## Licença

Distribuído sob a licença **MIT**. Veja [LICENSE](LICENSE) para mais detalhes.
