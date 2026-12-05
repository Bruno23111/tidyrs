use crate::format::{format_age_days, format_bytes, shorten_home};
use crate::fs_utils::RemoveMode;
use crate::model::SafetyLevel;
use crate::tui::app::{ActiveTab, App, DiskViewMode, DupeRow, PendingConfirm};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, Gauge, List, ListItem, ListState, Paragraph, Tabs, Wrap,
};

pub fn draw(frame: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Tabs
            Constraint::Length(3), // Barra de uso do disco
            Constraint::Min(10),   // Conteúdo principal
            Constraint::Length(4), // Detalhes / Status
            Constraint::Length(2), // Barra de atalhos
        ])
        .split(frame.area());

    draw_tabs(frame, app, chunks[0]);
    draw_disk_gauge(frame, app, chunks[1]);

    match app.active_tab {
        ActiveTab::Junk => draw_junk_tab(frame, app, chunks[2], chunks[3]),
        ActiveTab::Projects => draw_projects_tab(frame, app, chunks[2], chunks[3]),
        ActiveTab::Disk => draw_disk_tab(frame, app, chunks[2], chunks[3]),
        ActiveTab::Dupes => draw_dupes_tab(frame, app, chunks[2], chunks[3]),
    }

    draw_help_bar(frame, app, chunks[4]);

    if let Some(ref confirm) = app.confirm_modal {
        draw_confirm_modal(frame, confirm);
    }
}

fn draw_tabs(frame: &mut Frame, app: &App, area: Rect) {
    let titles = vec![
        Line::from(" 1: Lixo & Caches "),
        Line::from(" 2: Projetos "),
        Line::from(" 3: Analisador de Disco "),
        Line::from(" 4: Duplicados "),
    ];

    let loading_badge = if app.is_current_tab_loading() {
        format!(" {} Escaneando... ", app.spinner_char())
    } else {
        String::new()
    };

    let tabs = Tabs::new(titles)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" tidyrs v0.2{} ", loading_badge)),
        )
        .select(app.active_tab.index())
        .style(Style::default().fg(Color::Gray))
        .highlight_style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );

    frame.render_widget(tabs, area);
}

fn draw_disk_gauge(frame: &mut Frame, app: &App, area: Rect) {
    let (ratio, label, color) = if let Some(ref info) = app.disk_space {
        let r = info.used_ratio();
        let pct = r * 100.0;
        let color = if pct >= 85.0 {
            Color::Red
        } else if pct >= 70.0 {
            Color::Yellow
        } else {
            Color::Green
        };
        let label = format!(
            "{} ({}) — Usado: {} / {} ({:.1}%) | Livre: {}",
            info.mount_point,
            info.filesystem,
            format_bytes(info.used_bytes),
            format_bytes(info.total_bytes),
            pct,
            format_bytes(info.avail_bytes)
        );
        (r, label, color)
    } else {
        (0.0, "Espaço em disco indisponível".to_string(), Color::DarkGray)
    };

    let gauge = Gauge::default()
        .block(Block::default().borders(Borders::ALL).title(" Espaço em Disco "))
        .gauge_style(Style::default().fg(color).bg(Color::Black))
        .ratio(ratio)
        .label(Span::styled(
            label,
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));

    frame.render_widget(gauge, area);
}

fn draw_junk_tab(frame: &mut Frame, app: &App, main_area: Rect, details_area: Rect) {
    if app.junk_loading && !app.junk_loaded {
        draw_loading_box(frame, app, main_area, " Lixo & Caches ", "Escaneando lixo e caches do sistema em paralelo...");
        draw_status_only(frame, app, details_area);
        return;
    }

    let visible = app.visible_junk_indices();
    let max_size = visible
        .iter()
        .map(|&i| app.junk_items[i].size_bytes)
        .max()
        .unwrap_or(1)
        .max(1);

    let selected_total: u64 = app
        .junk_items
        .iter()
        .filter(|i| i.selected)
        .map(|i| i.size_bytes)
        .sum();
    let selected_count = app.junk_items.iter().filter(|i| i.selected).count();
    let visible_total: u64 = visible.iter().map(|&i| app.junk_items[i].size_bytes).sum();

    let items: Vec<ListItem> = visible
        .iter()
        .map(|&idx| {
            let item = &app.junk_items[idx];
            let check = if item.selected { "[x]" } else { "[ ]" };
            let (badge_color, badge) = match item.safety {
                SafetyLevel::Safe => (Color::Green, "[SAFE]"),
                SafetyLevel::Moderate => (Color::Yellow, "[MOD ]"),
                SafetyLevel::Aggressive => (Color::Red, "[AGG ]"),
            };
            let sudo_tag = if item.requires_sudo { " [sudo]" } else { "" };
            let bar = render_bar(item.size_bytes, max_size, 12);

            let line = Line::from(vec![
                Span::styled(
                    format!("{} ", check),
                    Style::default().fg(if item.selected {
                        Color::Cyan
                    } else {
                        Color::DarkGray
                    }),
                ),
                Span::styled(
                    format!("{} ", badge),
                    Style::default().fg(badge_color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{:>10} ", format_bytes(item.size_bytes)),
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{} ", bar), Style::default().fg(badge_color)),
                Span::raw(format!("{}{}", item.name, sudo_tag)),
            ]);
            ListItem::new(line)
        })
        .collect();

    let title = format!(
        " Lixo & Caches | Filtro: {} | Visível: {} | Marcados: {} ({}) ",
        app.safety_filter.label(),
        format_bytes(visible_total),
        selected_count,
        format_bytes(selected_total)
    );

    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(title))
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    let mut state = ListState::default();
    if !visible.is_empty() {
        state.select(Some(app.junk_cursor.min(visible.len() - 1)));
    }
    frame.render_stateful_widget(list, main_area, &mut state);

    let detail_text = if let Some(&idx) = visible.get(app.junk_cursor) {
        let item = &app.junk_items[idx];
        format!(
            "Categoria: {} | Caminho: {}\n{} | {}",
            item.category, item.path_display, item.description, app.status_message
        )
    } else {
        format!("Nenhum item encontrado.\n{}", app.status_message)
    };

    let details = Paragraph::new(detail_text)
        .block(Block::default().borders(Borders::ALL).title(" Detalhes "))
        .wrap(Wrap { trim: true });
    frame.render_widget(details, details_area);
}

fn draw_projects_tab(frame: &mut Frame, app: &App, main_area: Rect, details_area: Rect) {
    if app.projects_loading && !app.projects_loaded {
        draw_loading_box(frame, app, main_area, " Projetos ", "Buscando artefatos de build (target/, node_modules/, build/, bin/)...");
        draw_status_only(frame, app, details_area);
        return;
    }

    let visible = app.visible_project_indices();
    let max_size = visible
        .iter()
        .map(|&i| app.project_artifacts[i].size_bytes)
        .max()
        .unwrap_or(1)
        .max(1);

    let selected_total: u64 = app
        .project_artifacts
        .iter()
        .filter(|a| a.selected)
        .map(|a| a.size_bytes)
        .sum();
    let selected_count = app.project_artifacts.iter().filter(|a| a.selected).count();

    let items: Vec<ListItem> = visible
        .iter()
        .map(|&idx| {
            let art = &app.project_artifacts[idx];
            let check = if art.selected { "[x]" } else { "[ ]" };
            let age = format_age_days(art.inactive_days);
            let age_color = if art.inactive_days >= 30 {
                Color::Green
            } else if art.inactive_days >= 7 {
                Color::Yellow
            } else {
                Color::DarkGray
            };
            let bar = render_bar(art.size_bytes, max_size, 10);

            let line = Line::from(vec![
                Span::styled(
                    format!("{} ", check),
                    Style::default().fg(if art.selected {
                        Color::Cyan
                    } else {
                        Color::DarkGray
                    }),
                ),
                Span::styled(
                    format!("{:>10} ", format_bytes(art.size_bytes)),
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{} ", bar), Style::default().fg(Color::Magenta)),
                Span::styled(format!("[{:>4}] ", age), Style::default().fg(age_color)),
                Span::styled(
                    format!("{:<12} ", art.artifact_kind),
                    Style::default().fg(Color::Yellow),
                ),
                Span::raw(art.project_name.clone()),
            ]);
            ListItem::new(line)
        })
        .collect();

    let filter_label = if app.project_min_days_filter == 0 {
        "Todos".to_string()
    } else {
        format!(">= {}d inativos", app.project_min_days_filter)
    };

    let title = format!(
        " Artefatos de Projetos | Filtro: {} | Marcados: {} ({}) ",
        filter_label,
        selected_count,
        format_bytes(selected_total)
    );

    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(title))
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    let mut state = ListState::default();
    if !visible.is_empty() {
        state.select(Some(app.projects_cursor.min(visible.len() - 1)));
    }
    frame.render_stateful_widget(list, main_area, &mut state);

    let detail_text = if let Some(&idx) = visible.get(app.projects_cursor) {
        let art = &app.project_artifacts[idx];
        format!(
            "Projeto: {} | Artefato: {} | Inativo há: {}\n{}",
            shorten_home(&art.project_root),
            shorten_home(&art.artifact_path),
            format_age_days(art.inactive_days),
            app.status_message
        )
    } else {
        format!(
            "Nenhum artefato encontrado com o filtro atual.\n{}",
            app.status_message
        )
    };

    let details = Paragraph::new(detail_text)
        .block(Block::default().borders(Borders::ALL).title(" Detalhes "))
        .wrap(Wrap { trim: true });
    frame.render_widget(details, details_area);
}

fn draw_disk_tab(frame: &mut Frame, app: &App, main_area: Rect, details_area: Rect) {
    if app.disk_loading && !app.disk_loaded {
        draw_loading_box(
            frame,
            app,
            main_area,
            " Analisador de Disco ",
            &format!("Analisando {} em paralelo...", shorten_home(&app.disk_root_path)),
        );
        draw_status_only(frame, app, details_area);
        return;
    }

    let Some(cur) = app.current_disk_node() else {
        draw_loading_box(frame, app, main_area, " Analisador de Disco ", "Carregando árvore de disco...");
        draw_status_only(frame, app, details_area);
        return;
    };

    let search_tag = if app.disk_search_active {
        format!(" | Busca: /{}_ ", app.disk_search_query)
    } else if !app.disk_search_query.is_empty() {
        format!(" | Filtro: '{}' ", app.disk_search_query)
    } else {
        String::new()
    };

    let sel_tag = if !app.disk_selected.is_empty() {
        format!(" | Marcados: {} ", app.disk_selected.len())
    } else {
        String::new()
    };

    match app.disk_view_mode {
        DiskViewMode::Tree => {
            let visible = app.visible_disk_tree_indices();
            let parent_total = cur.size_bytes.max(1);

            let items: Vec<ListItem> = visible
                .iter()
                .map(|&idx| {
                    let child = &cur.children[idx];
                    let marked = app.disk_selected.contains(&child.path);
                    let check = if marked { "[x]" } else { "[ ]" };
                    let pct = (child.size_bytes as f64 / parent_total as f64) * 100.0;
                    let bar = render_bar(child.size_bytes, parent_total, 12);
                    let slash = if child.is_dir { "/" } else { "" };
                    let name_style = if child.is_dir {
                        Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(Color::White)
                    };

                    let line = Line::from(vec![
                        Span::styled(
                            format!("{} ", check),
                            Style::default().fg(if marked {
                                Color::Cyan
                            } else {
                                Color::DarkGray
                            }),
                        ),
                        Span::styled(
                            format!("{:>10} ", format_bytes(child.size_bytes)),
                            Style::default()
                                .fg(Color::White)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(format!("{:>5.1}% ", pct), Style::default().fg(Color::Yellow)),
                        Span::styled(format!("{} ", bar), Style::default().fg(Color::Blue)),
                        Span::styled(format!("{}{}", child.name, slash), name_style),
                    ]);
                    ListItem::new(line)
                })
                .collect();

            let title = format!(
                " {} | {} ({} arqs) | Visão: {} | Ordem: {}{}{} ",
                shorten_home(&cur.path),
                format_bytes(cur.size_bytes),
                cur.file_count,
                app.disk_view_mode.label(),
                app.disk_sort.label(),
                search_tag,
                sel_tag
            );

            let list = List::new(items)
                .block(Block::default().borders(Borders::ALL).title(title))
                .highlight_style(
                    Style::default()
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("▶ ");

            let mut state = ListState::default();
            if !visible.is_empty() {
                state.select(Some(app.disk_cursor.min(visible.len() - 1)));
            }
            frame.render_stateful_widget(list, main_area, &mut state);

            let detail_text = if let Some(&idx) = visible.get(app.disk_cursor) {
                let child = &cur.children[idx];
                format!(
                    "Item: {} ({}, {} arquivos)\n{}",
                    shorten_home(&child.path),
                    format_bytes(child.size_bytes),
                    child.file_count,
                    app.status_message
                )
            } else {
                format!("Nenhum item visível.\n{}", app.status_message)
            };
            let details = Paragraph::new(detail_text)
                .block(Block::default().borders(Borders::ALL).title(" Detalhes "))
                .wrap(Wrap { trim: true });
            frame.render_widget(details, details_area);
        }
        DiskViewMode::LargestFiles => {
            let visible = app.visible_disk_largest_indices();
            let max_size = visible
                .iter()
                .map(|&i| app.disk_largest_files[i].size_bytes)
                .max()
                .unwrap_or(1)
                .max(1);

            let items: Vec<ListItem> = visible
                .iter()
                .map(|&idx| {
                    let entry = &app.disk_largest_files[idx];
                    let marked = app.disk_selected.contains(&entry.path);
                    let check = if marked { "[x]" } else { "[ ]" };
                    let bar = render_bar(entry.size_bytes, max_size, 12);

                    let line = Line::from(vec![
                        Span::styled(
                            format!("{} ", check),
                            Style::default().fg(if marked {
                                Color::Cyan
                            } else {
                                Color::DarkGray
                            }),
                        ),
                        Span::styled(
                            format!("{:>10} ", format_bytes(entry.size_bytes)),
                            Style::default()
                                .fg(Color::White)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(format!("{} ", bar), Style::default().fg(Color::LightRed)),
                        Span::raw(shorten_home(&entry.path)),
                    ]);
                    ListItem::new(line)
                })
                .collect();

            let title = format!(
                " Top Maiores Arquivos em {} | Ordem: {}{}{} ",
                shorten_home(&cur.path),
                app.disk_sort.label(),
                search_tag,
                sel_tag
            );

            let list = List::new(items)
                .block(Block::default().borders(Borders::ALL).title(title))
                .highlight_style(
                    Style::default()
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("▶ ");

            let mut state = ListState::default();
            if !visible.is_empty() {
                state.select(Some(app.disk_cursor.min(visible.len() - 1)));
            }
            frame.render_stateful_widget(list, main_area, &mut state);

            let detail_text = if let Some(&idx) = visible.get(app.disk_cursor) {
                let entry = &app.disk_largest_files[idx];
                format!(
                    "Arquivo: {} ({})\n{}",
                    shorten_home(&entry.path),
                    format_bytes(entry.size_bytes),
                    app.status_message
                )
            } else {
                format!("Nenhum arquivo visível.\n{}", app.status_message)
            };
            let details = Paragraph::new(detail_text)
                .block(Block::default().borders(Borders::ALL).title(" Detalhes "))
                .wrap(Wrap { trim: true });
            frame.render_widget(details, details_area);
        }
    }
}

fn draw_dupes_tab(frame: &mut Frame, app: &App, main_area: Rect, details_area: Rect) {
    if app.dupes_loading && !app.dupes_loaded {
        draw_loading_box(
            frame,
            app,
            main_area,
            " Duplicados (blake3) ",
            &format!(
                "Executando pipeline 3 estágios (tamanho → hash parcial → blake3) em {}...",
                shorten_home(&app.dupes_root_path)
            ),
        );
        draw_status_only(frame, app, details_area);
        return;
    }

    let rows = app.visible_dupe_rows();
    let total_reclaimable: u64 = app
        .dupe_groups
        .iter()
        .map(|g| g.reclaimable_bytes())
        .sum();
    let (sel_count, sel_bytes) = app.dupe_groups.iter().fold((0usize, 0u64), |acc, g| {
        let c = g.files.iter().filter(|f| f.selected).count();
        (acc.0 + c, acc.1.saturating_add(g.file_size * c as u64))
    });

    let items: Vec<ListItem> = rows
        .iter()
        .map(|row| match row {
            DupeRow::Header(g_idx) => {
                let g = &app.dupe_groups[*g_idx];
                let short_hash = &g.hash[..10.min(g.hash.len())];
                let line = Line::from(vec![
                    Span::styled(
                        format!(
                            "━━ Grupo #{} — {} cópias × {} (recuperável: {}) [blake3:{}]",
                            g_idx + 1,
                            g.files.len(),
                            format_bytes(g.file_size),
                            format_bytes(g.reclaimable_bytes()),
                            short_hash
                        ),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]);
                ListItem::new(line)
            }
            DupeRow::File {
                group_idx,
                file_idx,
            } => {
                let f = &app.dupe_groups[*group_idx].files[*file_idx];
                let check = if f.selected { "[x]" } else { "[ ]" };
                let role = if *file_idx == 0 {
                    Span::styled(" [ORIG] ", Style::default().fg(Color::Green))
                } else {
                    Span::styled(" [DUPL] ", Style::default().fg(Color::Magenta))
                };
                let line = Line::from(vec![
                    Span::raw("   "),
                    Span::styled(
                        check,
                        Style::default().fg(if f.selected {
                            Color::Cyan
                        } else {
                            Color::DarkGray
                        }),
                    ),
                    role,
                    Span::raw(shorten_home(&f.path)),
                ]);
                ListItem::new(line)
            }
        })
        .collect();

    let title = format!(
        " Duplicados em {} | {} grupos ({} recuperáveis) | Marcados: {} ({}) ",
        shorten_home(&app.dupes_root_path),
        app.dupe_groups.len(),
        format_bytes(total_reclaimable),
        sel_count,
        format_bytes(sel_bytes)
    );

    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(title))
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    let mut state = ListState::default();
    if !rows.is_empty() {
        state.select(Some(app.dupes_cursor.min(rows.len() - 1)));
    }
    frame.render_stateful_widget(list, main_area, &mut state);

    let detail_text = match rows.get(app.dupes_cursor) {
        Some(DupeRow::File {
            group_idx,
            file_idx,
        }) => {
            let g = &app.dupe_groups[*group_idx];
            let f = &g.files[*file_idx];
            format!(
                "Arquivo: {} | Tamanho: {} | Hash: {}\n{}",
                shorten_home(&f.path),
                format_bytes(g.file_size),
                g.hash,
                app.status_message
            )
        }
        Some(DupeRow::Header(g_idx)) => {
            let g = &app.dupe_groups[*g_idx];
            format!(
                "Grupo #{} com {} cópias idênticas ({} cada) | Aperte 'a' para selecionar extras.\n{}",
                g_idx + 1,
                g.files.len(),
                format_bytes(g.file_size),
                app.status_message
            )
        }
        None => format!(
            "Nenhum arquivo duplicado (>= {} KiB) encontrado.\n{}",
            app.config.min_dupe_size_kb, app.status_message
        ),
    };

    let details = Paragraph::new(detail_text)
        .block(Block::default().borders(Borders::ALL).title(" Detalhes "))
        .wrap(Wrap { trim: true });
    frame.render_widget(details, details_area);
}

fn draw_loading_box(frame: &mut Frame, app: &App, area: Rect, title: &str, msg: &str) {
    let text = format!("\n  {}  {}\n\n  Você pode trocar de aba (Tab/1-4) ou sair (q) a qualquer momento.", app.spinner_char(), msg);
    let p = Paragraph::new(text)
        .style(Style::default().fg(Color::Cyan))
        .block(Block::default().borders(Borders::ALL).title(title));
    frame.render_widget(p, area);
}

fn draw_status_only(frame: &mut Frame, app: &App, area: Rect) {
    let details = Paragraph::new(app.status_message.clone())
        .block(Block::default().borders(Borders::ALL).title(" Status "))
        .wrap(Wrap { trim: true });
    frame.render_widget(details, area);
}

fn draw_help_bar(frame: &mut Frame, app: &App, area: Rect) {
    let text = if app.disk_search_active {
        " MODO BUSCA: Digite para filtrar | [Enter] Fixar filtro | [Esc] Limpar e sair da busca"
    } else {
        match app.active_tab {
            ActiveTab::Junk => {
                " [Tab/1-4] Abas | [↑↓/jk] Nav | [Espaço] Marcar | [a] Todos SAFE | [f] Filtro | [d] Limpar | [r] Re-escanear | [q] Sair"
            }
            ActiveTab::Projects => {
                " [Tab/1-4] Abas | [↑↓/jk] Nav | [Espaço] Marcar | [a] Todos | [f] Idade | [o] Abrir pasta | [d] Limpar | [r] Re-escanear | [q] Sair"
            }
            ActiveTab::Disk => {
                " [↑↓] Nav | [Enter/→] Abrir | [←/Bksp] Subir | [/] Buscar | [s] Ordem | [v] Maiores Arqs | [Espaço] Marcar | [o] Abrir FM | [d] Excluir"
            }
            ActiveTab::Dupes => {
                " [Tab/1-4] Abas | [↑↓/jk] Nav | [Espaço] Marcar | [a] Auto-marcar extras | [o] Abrir pasta | [d] Limpar | [r] Re-escanear | [q] Sair"
            }
        }
    };

    let bar = Paragraph::new(text).style(Style::default().fg(Color::DarkGray));
    frame.render_widget(bar, area);
}

fn draw_confirm_modal(frame: &mut Frame, confirm: &PendingConfirm) {
    let area = centered_rect(72, 48, frame.area());
    frame.render_widget(Clear, area);

    let mode = confirm.mode();
    let mode_color = match mode {
        RemoveMode::Trash => Color::Yellow,
        RemoveMode::Permanent => Color::Red,
    };

    let (title, summary) = match confirm {
        PendingConfirm::Junk {
            indices,
            total_bytes,
            has_sudo,
            ..
        } => {
            let sudo_warn = if *has_sudo {
                "\nATENÇÃO: Alguns itens exigem sudo (o terminal pedirá sua senha)."
            } else {
                ""
            };
            (
                " Confirmar Limpeza de Lixo & Caches ",
                format!(
                    "Itens marcados: {} | Espaço estimado: {}{}",
                    indices.len(),
                    format_bytes(*total_bytes),
                    sudo_warn
                ),
            )
        }
        PendingConfirm::Projects {
            indices,
            total_bytes,
            ..
        } => (
            " Confirmar Remoção de Artefatos de Projeto ",
            format!(
                "Pastas de build selecionadas: {} | Espaço estimado: {}",
                indices.len(),
                format_bytes(*total_bytes)
            ),
        ),
        PendingConfirm::DiskPaths {
            paths, total_bytes, ..
        } => {
            let preview = if paths.len() == 1 {
                shorten_home(&paths[0])
            } else {
                format!("{} itens selecionados", paths.len())
            };
            (
                " Confirmar Remoção no Analisador de Disco ",
                format!("Alvo: {}\nEspaço estimado: {}", preview, format_bytes(*total_bytes)),
            )
        }
        PendingConfirm::DupePaths {
            paths,
            total_bytes,
            all_copies_warning,
            ..
        } => {
            let warn = if *all_copies_warning {
                "\n⚠ AVISO: Você marcou TODAS as cópias de pelo menos um grupo!"
            } else {
                "\nPelo menos 1 cópia de cada grupo será preservada."
            };
            (
                " Confirmar Remoção de Duplicados ",
                format!(
                    "Arquivos marcados: {} | Espaço estimado: {}{}",
                    paths.len(),
                    format_bytes(*total_bytes),
                    warn
                ),
            )
        }
    };

    let body = format!(
        "{}\n\nModo de remoção: {}\n\n[y / Enter] Confirmar\n[m]         Alternar modo (Lixeira / Permanente)\n[t]         Simular (Dry-Run)\n[n / Esc]   Cancelar",
        summary,
        mode.label()
    );

    let modal = Paragraph::new(body)
        .alignment(Alignment::Left)
        .wrap(Wrap { trim: true })
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(title)
                .border_style(Style::default().fg(mode_color).add_modifier(Modifier::BOLD)),
        );

    frame.render_widget(modal, area);
}

fn render_bar(value: u64, max: u64, width: usize) -> String {
    let ratio = if max == 0 {
        0.0
    } else {
        (value as f64 / max as f64).clamp(0.0, 1.0)
    };
    let filled = (ratio * width as f64).round() as usize;
    let empty = width.saturating_sub(filled);
    format!("[{}{}]", "█".repeat(filled), "░".repeat(empty))
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}
