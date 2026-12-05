pub mod app;
pub mod ui;

use crate::cli::InitialTab;
use crate::config::AppConfig;
use anyhow::Result;
use app::{ActiveTab, App};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

pub fn run_tui(
    initial_tab: InitialTab,
    custom_path: Option<PathBuf>,
    config: AppConfig,
) -> Result<()> {
    let mut app = App::new(initial_tab, custom_path, config);

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Inicia varredura assíncrona imediatamente sem travar a abertura da TUI
    app.ensure_current_tab_loaded();

    let res = run_event_loop(&mut terminal, &mut app);

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    res
}

fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> Result<()> {
    while !app.should_quit {
        app.poll_background_events();
        terminal.draw(|f| ui::draw(f, app))?;

        if !event::poll(Duration::from_millis(80))? {
            continue;
        }

        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }

        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            app.should_quit = true;
            continue;
        }

        // Modal de confirmação aberto
        if app.confirm_modal.is_some() {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('s') | KeyCode::Enter => {
                    let suspend = app.needs_terminal_suspend_for_confirm();
                    if suspend {
                        disable_raw_mode()?;
                        execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
                        terminal.show_cursor()?;
                    }

                    app.execute_confirmed(false);

                    if suspend {
                        enable_raw_mode()?;
                        execute!(terminal.backend_mut(), EnterAlternateScreen)?;
                        terminal.clear()?;
                    }
                }
                KeyCode::Char('m') => {
                    if let Some(ref mut modal) = app.confirm_modal {
                        modal.toggle_mode();
                    }
                }
                KeyCode::Char('t') => {
                    app.execute_confirmed(true);
                }
                KeyCode::Char('n') | KeyCode::Esc => {
                    app.confirm_modal = None;
                    app.status_message = "Operação cancelada.".to_string();
                }
                _ => {}
            }
            continue;
        }

        // Modo de busca na aba Disco
        if app.disk_search_active {
            match key.code {
                KeyCode::Esc => {
                    app.disk_search_active = false;
                    app.disk_search_query.clear();
                    app.disk_cursor = 0;
                }
                KeyCode::Enter => {
                    app.disk_search_active = false;
                }
                KeyCode::Backspace => {
                    app.disk_search_query.pop();
                    app.disk_cursor = 0;
                }
                KeyCode::Char(c) => {
                    app.disk_search_query.push(c);
                    app.disk_cursor = 0;
                }
                _ => {}
            }
            continue;
        }

        match key.code {
            KeyCode::Char('q') => app.should_quit = true,
            KeyCode::Esc => {
                if app.active_tab == ActiveTab::Disk && !app.disk_search_query.is_empty() {
                    app.disk_search_query.clear();
                    app.disk_cursor = 0;
                } else {
                    app.should_quit = true;
                }
            }
            KeyCode::Tab => {
                app.active_tab = app.active_tab.next();
                app.ensure_current_tab_loaded();
            }
            KeyCode::BackTab => {
                app.active_tab = app.active_tab.prev();
                app.ensure_current_tab_loaded();
            }
            KeyCode::Char('1') => {
                app.active_tab = ActiveTab::Junk;
                app.ensure_current_tab_loaded();
            }
            KeyCode::Char('2') => {
                app.active_tab = ActiveTab::Projects;
                app.ensure_current_tab_loaded();
            }
            KeyCode::Char('3') => {
                app.active_tab = ActiveTab::Disk;
                app.ensure_current_tab_loaded();
            }
            KeyCode::Char('4') => {
                app.active_tab = ActiveTab::Dupes;
                app.ensure_current_tab_loaded();
            }
            KeyCode::Up | KeyCode::Char('k') => app.move_up(),
            KeyCode::Down | KeyCode::Char('j') => app.move_down(),
            KeyCode::Char(' ') => app.toggle_select(),
            KeyCode::Char('a') => app.toggle_select_all_smart(),
            KeyCode::Char('f') => app.cycle_filter(),
            KeyCode::Char('s') => app.cycle_disk_sort(),
            KeyCode::Char('v') => app.toggle_disk_view_mode(),
            KeyCode::Char('o') => app.open_selected_in_fm(),
            KeyCode::Char('/') if app.active_tab == ActiveTab::Disk => {
                app.disk_search_active = true;
            }
            KeyCode::Char('d') | KeyCode::Delete => app.request_clean(),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                if app.active_tab == ActiveTab::Disk {
                    app.disk_enter();
                } else {
                    app.toggle_select();
                }
            }
            KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h') => {
                if app.active_tab == ActiveTab::Disk {
                    app.disk_go_up();
                }
            }
            KeyCode::Char('r') => match app.active_tab {
                ActiveTab::Junk => app.start_reload_junk(),
                ActiveTab::Projects => app.start_reload_projects(),
                ActiveTab::Disk => app.start_reload_disk_current(false),
                ActiveTab::Dupes => app.start_reload_dupes(),
            },
            _ => {}
        }
    }

    Ok(())
}
