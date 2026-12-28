use crate::app::{App, AppMode, FocusedPane};
use crate::help_pane::wrap;
use crate::key_bar::{self, BarPlan, KeyHint};
use crate::tool_details::{PROBE_TIMEOUT, details_lines, install_lines};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap};

pub fn render(frame: &mut Frame, app: &mut App) {
    let screen = frame.area();
    let hints = if app.config_error.is_some() {
        key_bar::CONFIG_ERROR
    } else {
        key_bar::hints_for(&app.mode)
    };
    // The full-help pane names its tool in its own title, so it has no breadcrumb row.
    let breadcrumb = app.config_error.is_none() && app.mode != AppMode::ToolHelp;
    let plan = key_bar::plan(
        hints,
        app.status_message.as_deref(),
        breadcrumb,
        screen.width,
        screen.height,
    );
    let [main_area, bar_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(plan.height())]).areas(screen);
    render_bar(frame, app, bar_area, &plan);

    if let Some(error_msg) = &app.config_error {
        let error_lines = vec![
            Line::from(Span::styled(
                "Configuration Error",
                Style::default().fg(app.theme.error.0).bold(),
            )),
            Line::from(""),
            Line::from(error_msg.as_str()),
        ];

        let error_paragraph = Paragraph::new(error_lines)
            .block(Block::bordered())
            .alignment(Alignment::Left);

        frame.render_widget(error_paragraph, main_area);
        return;
    }

    if app.mode == AppMode::ToolHelp {
        render_help_pane(frame, app, main_area);
        return;
    }

    // Determine layout based on terminal width
    let is_narrow = screen.width < 80;

    let columns = if is_narrow {
        // Two-column layout (categories/apps)
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(main_area)
    } else {
        // Three-column layout (categories/apps/preview)
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(25),
                Constraint::Percentage(25),
                Constraint::Percentage(50),
            ])
            .split(main_area)
    };

    // Render Categories column (Recent first, then real categories, then Suggested)
    let mut category_items: Vec<ListItem> = Vec::new();

    if !app.recent_tools.is_empty() {
        category_items.push(
            ListItem::new(format!("Recent ({})", app.recent_tools.len()))
                .style(Style::default().fg(app.theme.success.0)),
        );
    }

    category_items.extend(
        app.categories
            .iter()
            .map(|cat| ListItem::new(cat.name.clone())),
    );

    if !app.suggested_tools.is_empty() {
        category_items.push(
            ListItem::new(format!("Suggested ({})", app.suggested_tools.len()))
                .style(Style::default().fg(app.theme.warning.0)),
        );
    }

    let category_highlight_style = if app.focused_pane == FocusedPane::Categories {
        Style::default().reversed()
    } else {
        Style::default().bg(app.theme.dimmed.0)
    };

    let categories_list = List::new(category_items)
        .block(Block::bordered().title("Categories"))
        .highlight_symbol("> ")
        .highlight_style(category_highlight_style);

    frame.render_stateful_widget(categories_list, columns[0], &mut app.category_state);

    // Render Apps column
    let app_items: Vec<ListItem> = app
        .filtered_apps
        .iter()
        .map(|app_entry| {
            if app_entry.is_available {
                ListItem::new(app_entry.name.clone())
            } else {
                ListItem::new(format!("{} (not found)", app_entry.name))
                    .style(Style::default().fg(app.theme.dimmed.0))
            }
        })
        .collect();

    let app_highlight_style = if app.focused_pane == FocusedPane::Apps {
        Style::default().reversed()
    } else {
        Style::default().bg(app.theme.dimmed.0)
    };

    let apps_list = List::new(app_items)
        .block(Block::bordered().title("Applications"))
        .highlight_symbol("> ")
        .highlight_style(app_highlight_style);

    frame.render_stateful_widget(apps_list, columns[1], &mut app.app_state);

    // Render Preview column (only if wide terminal)
    if !is_narrow {
        let preview_content = if let Some(app_entry) = app.selected_app() {
            // Build preview: name (bold), executable path (dimmed), availability warning, description, ASCII art
            let mut lines = vec![
                // App name as bold header
                Line::from(Span::styled(
                    app_entry.name.clone(),
                    Style::default().fg(app.theme.accent.0).bold(),
                )),
            ];

            // Executable path (if not empty)
            if !app_entry.executable.is_empty() {
                lines.push(Line::from(Span::styled(
                    app_entry.executable.clone(),
                    Style::default().fg(app.theme.dimmed.0),
                )));
            }

            // Found under another name: say which one Enter will run
            if let Some(found_as) = &app_entry.run_as {
                lines.push(Line::from(Span::styled(
                    format!("runs as {found_as}"),
                    Style::default().fg(app.theme.dimmed.0),
                )));
            }

            // Blank line separator after header section
            lines.push(Line::from(""));

            // Missing tool: say so, then where to get it
            if !app_entry.is_available {
                let (headline, color) = if app.is_suggested_selected() {
                    ("Not installed".to_string(), app.theme.warning.0)
                } else {
                    (
                        format!("Executable '{}' not found in PATH", app_entry.executable),
                        app.theme.error.0,
                    )
                };
                lines.push(Line::from(Span::styled(
                    headline,
                    Style::default().fg(color),
                )));
                lines.push(Line::from(""));
                lines.extend(install_lines(
                    app.details.install(&app_entry.executable),
                    &app.theme,
                ));
            }

            // Custom launch args (if any)
            if !app_entry.args.is_empty() {
                lines.push(Line::from(vec![
                    Span::styled("Args: ", Style::default().fg(app.theme.dimmed.0)),
                    Span::styled(
                        app_entry.args.join(" "),
                        Style::default().fg(app.theme.accent.0),
                    ),
                ]));
                lines.push(Line::from(""));
            }

            // Description (if not empty)
            if !app_entry.description.is_empty() {
                lines.push(Line::from(app_entry.description.clone()));
                lines.push(Line::from(""));
            }

            // Version and help snippet for installed tools
            if app_entry.is_available {
                lines.extend(details_lines(
                    app.details.details(app_entry.command()),
                    &app.theme,
                ));
            }

            // ASCII art (if not empty)
            if !app_entry.ascii_art.is_empty() {
                for art_line in app_entry.ascii_art.lines() {
                    lines.push(Line::from(art_line));
                }
            }

            lines
        } else {
            vec![Line::from("No application selected")]
        };

        let mut block = Block::bordered().title("Preview");
        if app.selected_app().is_some_and(|entry| entry.is_available) {
            block = block.title_bottom(Span::styled(
                " H: full help ",
                Style::default().fg(app.theme.dimmed.0),
            ));
        }
        let mut preview = Paragraph::new(preview_content).block(block);
        // An install command cut off at the pane's edge cannot be copied, so wrap for missing
        // tools. Installed ones show help text, which keeps its layout by being clipped.
        if app.selected_app().is_some_and(|entry| !entry.is_available) {
            preview = preview.wrap(Wrap { trim: false });
        }

        frame.render_widget(preview, columns[2]);
    }

    // Render modal overlays on top
    match app.mode {
        // The help pane returned above, and a plain menu has no overlay.
        AppMode::Normal | AppMode::ToolHelp => {}
        AppMode::Search => render_search_overlay(frame, app, main_area),
        AppMode::AddApp => render_add_app_overlay(frame, app, main_area),
        AppMode::ConfirmAdd => render_confirm_add_overlay(frame, app, main_area),
        AppMode::ConfirmDelete => render_confirm_delete_overlay(frame, app, main_area),
        AppMode::ConfirmUpdate => render_confirm_update_overlay(frame, app, main_area),
        AppMode::DiscoveredTools => render_discovered_tools_overlay(frame, app, main_area),
    }
}

/// The breadcrumb: the highlighted category, and the tool when the apps column has the focus.
fn breadcrumb(app: &App) -> String {
    match app.focused_pane {
        FocusedPane::Apps => match (app.selected_category_name(), app.selected_app_name()) {
            (Some(category), Some(tool)) => format!("{category} > {tool}"),
            (Some(category), None) => category.to_string(),
            _ => String::new(),
        },
        FocusedPane::Categories => app
            .selected_category_name()
            .map(str::to_string)
            .unwrap_or_default(),
    }
}

/// One key row: each hint's keys in bold, then what they do, with a gap between hints.
fn key_row(row: &[KeyHint], cut: bool) -> Line<'static> {
    let mut spans = Vec::new();
    for (index, hint) in row.iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw(" ".repeat(key_bar::GAP)));
        }
        spans.push(Span::styled(
            hint.shown,
            Style::default().add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(format!(" {}", hint.action)));
    }
    if cut {
        spans.push(Span::raw(" ".repeat(key_bar::GAP)));
        spans.push(Span::raw("\u{2026}"));
    }
    Line::from(spans)
}

/// The bar along the bottom: the keys of the current mode, then a temporary message (whole,
/// over as many rows as it needs) or, without one, the breadcrumb.
fn render_bar(frame: &mut Frame, app: &App, area: Rect, plan: &BarPlan) {
    let [keys_area, info_area] = Layout::vertical([
        Constraint::Length(u16::try_from(plan.key_rows.len()).unwrap_or(u16::MAX)),
        Constraint::Min(0),
    ])
    .areas(area);

    let last = plan.key_rows.len().saturating_sub(1);
    let key_lines: Vec<Line> = plan
        .key_rows
        .iter()
        .enumerate()
        .map(|(index, row)| key_row(row, plan.cut && index == last))
        .collect();
    let keys = Paragraph::new(key_lines).style(
        Style::default()
            .bg(app.theme.status_bg.0)
            .fg(app.theme.status_fg.0),
    );
    frame.render_widget(keys, keys_area);

    if !plan.message_rows.is_empty() {
        let message = Paragraph::new(
            plan.message_rows
                .iter()
                .map(|row| Line::from(row.as_str()))
                .collect::<Vec<_>>(),
        )
        .style(Style::default().fg(app.theme.warning.0));
        frame.render_widget(message, info_area);
    } else if plan.breadcrumb {
        let crumb = Paragraph::new(breadcrumb(app)).style(Style::default().fg(app.theme.dimmed.0));
        frame.render_widget(crumb, info_area);
    }
}

/// One tool's whole `--help` over the whole screen above the key bar. There are no side borders, so that help
/// written for 80 columns fits an 80-column terminal.
fn render_help_pane(frame: &mut Frame, app: &mut App, body: Rect) {
    let Some(pane) = app.help.as_mut() else {
        return;
    };
    frame.render_widget(Clear, body);

    let mut block = Block::new()
        .borders(Borders::TOP | Borders::BOTTOM)
        .title(Span::styled(
            format!(" {} --help ", pane.name()),
            Style::default().fg(app.theme.accent.0).bold(),
        ));
    let inner = block.inner(body);

    let notice = match app.details.details(pane.command()) {
        None => Some("Reading help...".to_string()),
        Some(details) if !details.help.is_empty() => {
            pane.layout(
                &details.help,
                details.help_cut_off,
                inner.width,
                inner.height,
            );
            None
        }
        Some(details) if details.help_timed_out => Some(format!(
            "--help did not finish within {} seconds, so it was stopped.",
            PROBE_TIMEOUT.as_secs_f32()
        )),
        Some(_) => Some("This tool gave no --help output.".to_string()),
    };
    let content = match notice {
        Some(notice) => Paragraph::new(notice)
            .style(Style::default().fg(app.theme.dimmed.0))
            .wrap(Wrap { trim: false }),
        None => {
            if let Some((first, last, total)) = pane.position() {
                block = block.title_bottom(
                    Line::from(format!(" {first}-{last} of {total} ")).right_aligned(),
                );
            }
            Paragraph::new(pane.visible().map(Line::from).collect::<Vec<_>>())
        }
    };
    frame.render_widget(content.block(block), body);
}

/// Create a centered rectangle
fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

fn render_add_app_overlay(frame: &mut Frame, app: &App, within: Rect) {
    let area = centered_rect(60, 20, within);

    // Clear background
    frame.render_widget(Clear, area);

    // Create dialog block
    let block = Block::bordered().title("Add Application");

    // Inner area for content
    let inner = block.inner(area);

    // Render block
    frame.render_widget(block, area);

    // Split inner area for the input line
    let inner_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Input field
            Constraint::Min(0),    // Rest
        ])
        .split(inner);

    // Render input field with label
    let input_text = format!("Command: {}", app.command_input.value());
    let input_widget = Paragraph::new(input_text);
    frame.render_widget(input_widget, inner_layout[0]);

    // Set cursor position
    let cursor_x = inner_layout[0].x + 9 + app.command_input.visual_cursor() as u16;
    let cursor_y = inner_layout[0].y;
    frame.set_cursor_position((cursor_x, cursor_y));
}

fn render_confirm_add_overlay(frame: &mut Frame, app: &App, within: Rect) {
    let area = centered_rect(60, 40, within);

    // Clear background
    frame.render_widget(Clear, area);

    // Create dialog block
    let block = Block::bordered().title("Add Application - Confirm");

    // Inner area for content
    let inner = block.inner(area);

    // Render block
    frame.render_widget(block, area);

    // Build preview lines
    let mut lines = Vec::new();

    if let Some(ref app_entry) = app.pending_app {
        // Name (bold)
        lines.push(Line::from(Span::styled(
            app_entry.name.clone(),
            Style::default().fg(app.theme.accent.0).bold(),
        )));

        // Executable path (dimmed)
        lines.push(Line::from(Span::styled(
            app_entry.executable.clone(),
            Style::default().fg(app.theme.dimmed.0),
        )));

        lines.push(Line::from(""));

        // Category
        lines.push(Line::from(vec![
            Span::styled("Category: ", Style::default().fg(app.theme.dimmed.0)),
            Span::raw(&app_entry.category),
        ]));

        lines.push(Line::from(""));

        // Description
        if !app_entry.description.is_empty() {
            lines.push(Line::from(app_entry.description.as_str()));
            lines.push(Line::from(""));
        }
    }

    let preview = Paragraph::new(lines);
    frame.render_widget(preview, inner);
}

fn render_confirm_delete_overlay(frame: &mut Frame, app: &App, within: Rect) {
    let Some(name) = &app.delete_target else {
        return;
    };
    let question = format!("Delete '{name}'?");

    // As wide as the question needs, half the screen at least; a longer name wraps.
    let needed = u16::try_from(Line::from(question.as_str()).width() + 4).unwrap_or(u16::MAX);
    let width = needed.max(within.width / 2).min(within.width);
    let mut lines: Vec<Line> = wrap(&question, usize::from(width.saturating_sub(4)).max(1))
        .into_iter()
        .map(Line::from)
        .collect();

    // As tall as the text. When rows run short the blank ones go first, then the end of the
    // question, never the answer keys.
    let room = usize::from(within.height.saturating_sub(2));
    lines.truncate(room.saturating_sub(1).max(1));
    let spare = room.saturating_sub(lines.len() + 1);
    if spare >= 1 {
        lines.push(Line::from(""));
    }
    lines.push(Line::from(Span::styled(
        "(y/n)",
        Style::default().fg(app.theme.dimmed.0),
    )));
    if spare >= 3 {
        lines.insert(0, Line::from(""));
        lines.push(Line::from(""));
    }

    let height = u16::try_from(lines.len() + 2)
        .unwrap_or(u16::MAX)
        .min(within.height);
    let area = Rect {
        x: within.x + (within.width - width) / 2,
        y: within.y + (within.height - height) / 2,
        width,
        height,
    };
    let content = Paragraph::new(lines)
        .alignment(Alignment::Center)
        .block(Block::bordered().title("Confirm Delete"));
    frame.render_widget(Clear, area);
    frame.render_widget(content, area);
}

fn render_confirm_update_overlay(frame: &mut Frame, app: &App, within: Rect) {
    let area = centered_rect(60, 40, within);

    // Clear background
    frame.render_widget(Clear, area);

    // Create dialog block
    let block = Block::bordered().title("Update Existing Application");

    // Inner area for content
    let inner = block.inner(area);

    // Render block
    frame.render_widget(block, area);

    // Build content
    let mut lines = Vec::new();

    if let Some(ref app_entry) = app.pending_app {
        lines.push(Line::from(Span::styled(
            format!("'{}' already exists", app_entry.name),
            Style::default().bold(),
        )));
        lines.push(Line::from(""));

        // Show new metadata
        lines.push(Line::from("New metadata:"));
        lines.push(Line::from(""));

        lines.push(Line::from(vec![
            Span::styled("Category: ", Style::default().fg(app.theme.dimmed.0)),
            Span::raw(&app_entry.category),
        ]));

        if !app_entry.description.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(app_entry.description.as_str()));
        }

        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            app_entry.executable.clone(),
            Style::default().fg(app.theme.dimmed.0),
        )));
    }

    let content = Paragraph::new(lines);
    frame.render_widget(content, inner);
}

fn render_search_overlay(frame: &mut Frame, app: &mut App, within: Rect) {
    let area = centered_rect(70, 70, within);

    // Clear background
    frame.render_widget(Clear, area);

    let query = app.search_input.value().to_string();
    let title = format!("Search: {}_", query);
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if query.is_empty() {
        // Show prompt when no query has been typed yet
        let prompt = Paragraph::new("Type to search across all apps…")
            .style(Style::default().fg(app.theme.dimmed.0));
        frame.render_widget(prompt, inner);
    } else if app.search_results.is_empty() {
        let no_results =
            Paragraph::new("No matches found").style(Style::default().fg(app.theme.dimmed.0));
        frame.render_widget(no_results, inner);
    } else {
        let items: Vec<ListItem> = app
            .search_results
            .iter()
            .map(|entry| {
                let style = if entry.is_available {
                    Style::default()
                } else {
                    Style::default().fg(app.theme.dimmed.0)
                };
                let label = if entry.description.is_empty() {
                    Line::from(vec![
                        Span::styled(entry.name.clone(), style.fg(app.theme.accent.0)),
                        Span::styled(
                            format!("  [{}]", entry.category),
                            Style::default().fg(app.theme.dimmed.0),
                        ),
                    ])
                } else {
                    Line::from(vec![
                        Span::styled(entry.name.clone(), style.fg(app.theme.accent.0)),
                        Span::styled(
                            format!("  [{}]  ", entry.category),
                            Style::default().fg(app.theme.dimmed.0),
                        ),
                        Span::styled(entry.description.clone(), style),
                    ])
                };
                ListItem::new(label)
            })
            .collect();

        let list = List::new(items)
            .highlight_symbol("> ")
            .highlight_style(Style::default().reversed());

        frame.render_stateful_widget(list, inner, &mut app.app_state);
    }
}

fn render_discovered_tools_overlay(frame: &mut Frame, app: &mut App, within: Rect) {
    let area = centered_rect(60, 60, within);

    // Clear background
    frame.render_widget(Clear, area);

    // Create dialog block
    let block = Block::bordered().title("Discovered Tools");

    // Inner area for content
    let inner = block.inner(area);

    // Render block
    frame.render_widget(block, area);

    // Split inner area for list and URL
    let inner_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(1),    // Scrollable list
            Constraint::Length(1), // URL line
        ])
        .split(inner);

    // Build list items
    let items: Vec<ListItem> = app
        .discovered_tools
        .iter()
        .map(|discovered| {
            let tool = &discovered.tool;
            let mut spans = vec![Span::styled(
                &tool.name,
                Style::default().fg(app.theme.accent.0),
            )];
            // Found under another name: say which one Enter will run, as the preview does
            if let Some(found_as) = discovered.runs_as() {
                spans.push(Span::styled(
                    format!(" (runs as {found_as})"),
                    Style::default().fg(app.theme.dimmed.0),
                ));
            }
            spans.push(Span::raw(" — "));
            spans.push(Span::styled(
                &tool.description,
                Style::default().fg(app.theme.dimmed.0),
            ));
            ListItem::new(Line::from(spans))
        })
        .collect();

    let list = List::new(items)
        .highlight_symbol("> ")
        .highlight_style(Style::default().reversed());

    frame.render_stateful_widget(list, inner_layout[0], &mut app.discovered_state);

    // Render URL for selected tool
    let url_text = app.selected_discovered_url().unwrap_or("");
    let url_line =
        Paragraph::new(url_text).style(Style::default().fg(app.theme.link.0).underlined());
    frame.render_widget(url_line, inner_layout[1]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{AppEntry, Category};
    use crate::tool_details::{DetailsCache, ToolDetails};
    use crossterm::event::KeyCode;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::widgets::ListState;

    /// An app showing one configured tool, built without reading any config file.
    fn app_showing(entry: AppEntry) -> App {
        let mut category_state = ListState::default();
        category_state.select(Some(0));
        let mut app_state = ListState::default();
        app_state.select(Some(0));
        App {
            categories: vec![Category {
                name: entry.category.clone(),
            }],
            all_apps: vec![entry.clone()],
            filtered_apps: vec![entry],
            category_state,
            app_state,
            focused_pane: FocusedPane::Apps,
            should_quit: false,
            config_error: None,
            launch_target: None,
            launch_args: Vec::new(),
            mode: AppMode::Normal,
            command_input: Default::default(),
            pending_app: None,
            delete_target: None,
            status_message: None,
            discovered_tools: Vec::new(),
            discovered_state: ListState::default(),
            suggested_tools: Vec::new(),
            launch_history: Default::default(),
            recent_tools: Vec::new(),
            theme: Default::default(),
            theme_name: "default".to_string(),
            search_input: Default::default(),
            search_results: Vec::new(),
            details: DetailsCache::new(),
            help: None,
        }
    }

    #[test]
    fn test_preview_of_a_missing_tool_wraps_instead_of_cutting_text_off() {
        let mut app = app_showing(AppEntry {
            name: "absent".to_string(),
            executable: "absent-tool".to_string(),
            category: "Test".to_string(),
            description: "a line far wider than the preview column ending in lastword".to_string(),
            ascii_art: String::new(),
            args: Vec::new(),
            is_available: false,
            run_as: None,
        });
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(screen.contains("lastword"), "{screen}");
    }

    fn installed(name: &str) -> AppEntry {
        AppEntry {
            name: name.to_string(),
            executable: name.to_string(),
            category: "Test".to_string(),
            description: String::new(),
            ascii_art: String::new(),
            args: Vec::new(),
            is_available: true,
            run_as: None,
        }
    }

    #[test]
    fn test_preview_says_which_name_a_renamed_tool_runs_as_and_shows_its_help() {
        let mut entry = installed("helix");
        entry.run_as = Some("hx".to_string());
        let mut app = app_showing(entry);
        app.details.remember(
            "hx",
            ToolDetails {
                help: vec!["help-read-from-hx".to_string()],
                ..ToolDetails::default()
            },
        );

        for (width, height) in [(80, 24), (120, 40)] {
            let screen = draw(&mut app, width, height).join("\n");
            assert!(screen.contains("runs as hx"), "{screen}");
            assert!(screen.contains("help-read-from-hx"), "{screen}");
        }

        app.enter_help_mode();
        let screen = draw(&mut app, 80, 24).join("\n");
        assert!(screen.contains("help-read-from-hx"), "{screen}");
    }

    #[test]
    fn test_preview_of_a_tool_found_under_its_own_name_has_no_runs_as_line() {
        let mut app = app_showing(installed("helix"));
        let screen = draw(&mut app, 120, 40).join("\n");
        assert!(!screen.contains("runs as"), "{screen}");
    }

    /// An app whose one tool has already been read and printed `help`.
    fn app_with_help(help: Vec<String>) -> App {
        app_read_as(ToolDetails {
            help,
            ..ToolDetails::default()
        })
    }

    fn app_read_as(details: ToolDetails) -> App {
        let mut app = app_showing(installed("made-up"));
        app.details.remember("made-up", details);
        app
    }

    fn numbered(count: usize) -> Vec<String> {
        (1..=count)
            .map(|number| format!("option-{number:03}"))
            .collect()
    }

    fn draw(app: &mut App, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .chunks(usize::from(width))
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect()
    }

    fn press(app: &mut App, keys: &[KeyCode]) {
        for key in keys {
            app.handle_help_key(*key);
        }
    }

    #[test]
    fn test_full_help_shows_more_than_the_preview_snippet() {
        let mut app = app_with_help(numbered(60));
        let preview = draw(&mut app, 100, 30).join("\n");
        assert!(preview.contains("option-008"), "{preview}");
        assert!(!preview.contains("option-009"), "{preview}");

        app.enter_help_mode();
        assert_eq!(app.mode, AppMode::ToolHelp);
        let screen = draw(&mut app, 80, 24);
        assert!(screen[0].contains("made-up --help"), "{screen:#?}");
        assert!(screen[1].starts_with("option-001"), "{screen:#?}");
        assert!(screen[21].starts_with("option-021"), "{screen:#?}");
        assert!(screen[22].contains("1-21 of 60"), "{screen:#?}");
        assert!(screen[23].starts_with("j/k/arrows scroll"), "{screen:#?}");
    }

    #[test]
    fn test_full_help_scrolls_with_the_apps_keys_and_by_page() {
        let mut app = app_with_help(numbered(60));
        app.enter_help_mode();
        draw(&mut app, 80, 24);
        let top = |app: &mut App| draw(app, 80, 24)[1].trim_end().to_string();

        press(&mut app, &[KeyCode::Char('j'), KeyCode::Down]);
        assert_eq!(top(&mut app), "option-003");
        press(&mut app, &[KeyCode::Char('k'), KeyCode::Up]);
        assert_eq!(top(&mut app), "option-001");
        press(&mut app, &[KeyCode::Char('G')]);
        assert_eq!(top(&mut app), "option-040");
        press(&mut app, &[KeyCode::Char('g')]);
        assert_eq!(top(&mut app), "option-001");
        press(&mut app, &[KeyCode::PageDown]);
        assert_eq!(top(&mut app), "option-021");
        press(&mut app, &[KeyCode::PageUp]);
        assert_eq!(top(&mut app), "option-001");
    }

    #[test]
    fn test_esc_and_q_close_the_help_and_leave_the_selection_alone() {
        for key in [KeyCode::Esc, KeyCode::Char('q')] {
            let mut app = app_with_help(numbered(60));
            app.enter_help_mode();
            press(&mut app, &[key]);
            assert_eq!(app.mode, AppMode::Normal);
            assert!(!app.should_quit);
            assert_eq!(app.selected_app_name(), Some("made-up"));
            assert!(draw(&mut app, 80, 24)[0].contains("Categories"));
        }
    }

    #[test]
    fn test_full_help_opens_at_the_top_every_time() {
        let mut app = app_with_help(numbered(60));
        app.enter_help_mode();
        draw(&mut app, 80, 24);
        press(&mut app, &[KeyCode::Char('G'), KeyCode::Esc]);
        app.enter_help_mode();
        assert!(draw(&mut app, 80, 24)[1].starts_with("option-001"));
    }

    #[test]
    fn test_full_help_is_not_opened_for_a_tool_that_is_not_installed() {
        let mut app = app_showing(AppEntry {
            is_available: false,
            run_as: None,
            ..installed("absent")
        });
        app.enter_help_mode();
        assert_eq!(app.mode, AppMode::Normal);
        assert_eq!(
            app.status_message.as_deref(),
            Some("absent is not installed, so there is no help to show")
        );
    }

    #[test]
    fn test_full_help_key_does_nothing_without_a_selected_tool() {
        let mut app = app_showing(installed("made-up"));
        app.app_state.select(None);
        app.enter_help_mode();
        assert_eq!(app.mode, AppMode::Normal);
    }

    #[test]
    fn test_full_help_wraps_wide_lines_and_keeps_every_word() {
        let long = format!("{} lastword", "word ".repeat(60).trim_end());
        let mut app = app_with_help(vec![long]);
        app.enter_help_mode();
        let screen = draw(&mut app, 40, 20).join(" ");
        assert_eq!(screen.matches("word ").count(), 61, "{screen}");
        assert!(screen.contains("lastword"), "{screen}");
    }

    #[test]
    fn test_full_help_says_why_there_is_nothing_to_show() {
        let mut reading = app_showing(installed("made-up"));
        reading.enter_help_mode();
        assert_eq!(draw(&mut reading, 80, 10)[1].trim_end(), "Reading help...");

        let mut silent = app_read_as(ToolDetails::default());
        silent.enter_help_mode();
        assert_eq!(
            draw(&mut silent, 80, 10)[1].trim_end(),
            "This tool gave no --help output."
        );

        let mut slow = app_read_as(ToolDetails {
            help_timed_out: true,
            ..ToolDetails::default()
        });
        slow.enter_help_mode();
        assert_eq!(
            draw(&mut slow, 80, 10)[1].trim_end(),
            "--help did not finish within 1.5 seconds, so it was stopped."
        );
        // On a narrow screen the sentence wraps and is not cut off.
        let narrow = draw(&mut slow, 24, 10).join(" ");
        assert!(narrow.contains("stopped."), "{narrow}");
    }

    #[test]
    fn test_full_help_follows_a_resize_and_survives_tiny_screens() {
        let mut app = app_with_help(numbered(60));
        app.enter_help_mode();
        draw(&mut app, 80, 24);
        press(&mut app, &[KeyCode::PageDown]);
        for (width, height) in [(1, 1), (2, 2), (5, 3), (9, 4), (200, 70), (30, 6)] {
            draw(&mut app, width, height);
            press(&mut app, &[KeyCode::Char('j'), KeyCode::Char('k')]);
        }
        let screen = draw(&mut app, 80, 6);
        assert!(screen[1].starts_with("option-"), "{screen:#?}");
        assert!(screen[5].starts_with("j/k/arrows scroll"), "{screen:#?}");
    }

    #[test]
    fn test_full_help_follows_the_theme() {
        let mut app = app_with_help(numbered(3));
        app.theme = crate::theme::Theme::dracula();
        app.enter_help_mode();
        let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
        terminal.draw(|frame| render(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(1, 0)].fg, app.theme.accent.0);
        assert_eq!(buffer[(0, 9)].bg, app.theme.status_bg.0);
        assert_eq!(buffer[(0, 9)].fg, app.theme.status_fg.0);
    }

    #[test]
    fn test_menu_says_which_key_opens_the_full_help() {
        let mut app = app_with_help(numbered(3));
        let wide = draw(&mut app, 120, 20);
        // The preview names the key in its border, the bar lists it with the others.
        assert!(wide[17].contains("H: full help"), "{wide:#?}");
        assert!(
            wide[17..].iter().any(|row| row.contains("H help")),
            "{wide:#?}"
        );
        // The bar shows it, and the breadcrumb under the keys, on an 80-column terminal too.
        let narrow = draw(&mut app, 80, 20);
        assert!(
            narrow[17..].iter().any(|row| row.contains("H help")),
            "{narrow:#?}"
        );
        assert!(narrow[19].starts_with("Test > made-up"), "{narrow:#?}");

        let mut missing = app_showing(AppEntry {
            is_available: false,
            run_as: None,
            ..installed("absent")
        });
        assert!(!draw(&mut missing, 120, 20)[17].contains("H: full help"));
    }

    #[cfg(unix)]
    #[test]
    fn test_no_escape_or_control_character_from_a_tool_reaches_the_screen() {
        use crate::tool_details::probe_tool_details;
        use crate::tool_details::test_scripts::{make_script, one_probe_at_a_time};

        let _serial = one_probe_at_a_time();
        let path = make_script(
            "pane-escapes",
            r#"[ "$1" = "--help" ] || exit 1
printf '\033]0;title\007\033[2J\033[1;31mred\033[0m\tb\010bold\r\n\007\033(Bend\177\n'"#,
        );
        let mut app = app_read_as(probe_tool_details(&path));
        app.enter_help_mode();
        let screen = draw(&mut app, 60, 10);
        assert!(!screen.concat().chars().any(char::is_control), "{screen:?}");
        assert_eq!(screen[1].trim_end(), "red     bold");
        assert_eq!(screen[2].trim_end(), "end");
    }

    /// The help of a made-up tool whose options and descriptions are two tab-aligned columns:
    /// the descriptions start at tab stop 16, after one tab, or two where the option is short.
    fn tab_aligned_help() -> Vec<String> {
        crate::tool_details::help_lines_of(
            "Usage: made-up [OPTIONS]\n\nOptions:\n\
             \x20 -a, --all\tshow every entry\n\
             \x20 -v\t\tsay more\n\
             \x20 --quiet-mode\thush\n\
             \x20 -e, --exact\tmatch whole words\n",
        )
    }

    /// How many columns from the left edge of its row `needle` starts, in the first row that
    /// holds it.
    fn column_of(screen: &[String], needle: &str) -> usize {
        let row = screen
            .iter()
            .find(|row| row.contains(needle))
            .unwrap_or_else(|| panic!("no {needle:?} on {screen:#?}"));
        row[..row.find(needle).unwrap()].chars().count()
    }

    #[test]
    fn test_tab_aligned_help_lines_up_in_the_preview_and_the_full_help() {
        for (width, height) in [(80, 24), (120, 40)] {
            let mut app = app_with_help(tab_aligned_help());
            let preview = draw(&mut app, width, height);
            app.enter_help_mode();
            let full = draw(&mut app, width, height);
            for (place, screen) in [("preview", preview), ("full help", full)] {
                // Whatever the pane's own indentation, the columns are measured from the
                // help's first column, which "Usage" starts in.
                let origin = column_of(&screen, "Usage");
                let message = format!("{place} at {width}x{height}: {screen:#?}");
                assert_eq!(column_of(&screen, "-a, --all"), origin + 2, "{message}");
                for description in ["show every entry", "say more", "hush", "match whole words"] {
                    assert_eq!(column_of(&screen, description), origin + 16, "{message}");
                }
            }
        }
    }

    #[test]
    fn test_the_browser_says_which_command_a_renamed_tool_runs_as() {
        let mut app = app_showing(installed("made-up"));
        let found = |name: &str, command: &str| crate::discovery::DiscoveredTool {
            tool: crate::database::ToolMetadata {
                name: name.to_string(),
                description: format!("about {name}"),
                ..Default::default()
            },
            found: crate::database::FoundCommand {
                name: command.to_string(),
                path: std::path::PathBuf::from("/scratch").join(command),
            },
        };
        app.discovered_tools = vec![found("helix", "hx"), found("jq", "jq")];
        app.enter_discovered_mode();

        let screen = draw(&mut app, 100, 30).join("\n");

        assert!(
            screen.contains("helix (runs as hx) — about helix"),
            "{screen}"
        );
        assert!(screen.contains("jq — about jq"), "{screen}");
        assert_eq!(screen.matches("runs as").count(), 1, "{screen}");
    }

    // ── The key bar on screen ────────────────────────────────────────

    /// An app in `mode` with the state that mode draws.
    fn app_in(mode: AppMode) -> App {
        let mut app = app_with_help(numbered(60));
        app.discovered_tools = vec![crate::discovery::DiscoveredTool::under_its_own_name(
            crate::database::ToolMetadata {
                name: "bat".to_string(),
                description: "A cat clone".to_string(),
                category: "Files".to_string(),
                url: "https://example.invalid/bat".to_string(),
                ..Default::default()
            },
        )];
        app.discovered_state.select(Some(0));
        app.pending_app = Some(installed("pending"));
        app.delete_target = Some("made-up".to_string());
        app.all_apps = vec![installed("made-up"), installed("made-over")];
        match mode {
            AppMode::Search => {
                app.enter_search_mode();
                app.search_input = "made".into();
                app.update_search_results();
            }
            AppMode::AddApp => app.enter_add_mode(),
            AppMode::ToolHelp => app.enter_help_mode(),
            _ => {}
        }
        app.mode = mode;
        app
    }

    const EVERY_MODE: [fn() -> AppMode; 8] = [
        || AppMode::Normal,
        || AppMode::Search,
        || AppMode::AddApp,
        || AppMode::ConfirmAdd,
        || AppMode::ConfirmDelete,
        || AppMode::ConfirmUpdate,
        || AppMode::DiscoveredTools,
        || AppMode::ToolHelp,
    ];

    const SIZES: [(u16, u16); 3] = [(80, 24), (60, 20), (120, 40)];

    #[test]
    fn test_every_mode_shows_every_key_it_accepts_whole_at_three_sizes() {
        for make_mode in EVERY_MODE {
            for (width, height) in SIZES {
                let mode = make_mode();
                let label = format!("{mode:?} at {width}x{height}");
                let hints = key_bar::hints_for(&mode);
                let mut app = app_in(mode);
                let screen = draw(&mut app, width, height);
                for hint in hints {
                    let text = format!("{} {}", hint.shown, hint.action);
                    assert!(
                        screen.iter().any(|row| row.contains(&text)),
                        "{label}: no row holds '{text}'\n{}",
                        screen.join("\n")
                    );
                }
            }
        }
    }

    #[test]
    fn test_the_second_key_row_appears_only_when_the_keys_need_it() {
        let mut app = app_in(AppMode::Normal);
        let rows_with_keys = |screen: &[String]| {
            screen
                .iter()
                .filter(|row| row.contains("Enter launch") || row.contains("T theme"))
                .count()
        };
        // 120 columns hold the whole list on one row, 80 do not.
        assert_eq!(rows_with_keys(&draw(&mut app, 120, 24)), 1);
        let eighty = draw(&mut app, 80, 24);
        assert_eq!(rows_with_keys(&eighty), 2);
        // The two rows are the bottom of the bar and the breadcrumb is under them.
        assert!(eighty[21].contains("hjkl/arrows move"), "{eighty:#?}");
        assert!(eighty[22].contains("T theme"), "{eighty:#?}");
        assert!(eighty[23].starts_with("Test > made-up"), "{eighty:#?}");
        // Taking the second row costs the lists exactly one row.
        let wide = draw(&mut app, 120, 24);
        assert!(wide[22].contains("hjkl/arrows move"), "{wide:#?}");
        assert!(wide[21].contains("\u{2514}"), "{wide:#?}");
        assert!(eighty[20].contains("\u{2514}"), "{eighty:#?}");
    }

    #[test]
    fn test_a_message_sharing_the_bar_shows_whole_at_every_width() {
        let message = "Failed to save: Failed to open config for writing: permission denied";
        for (width, height) in [(80, 24), (60, 20), (40, 20), (30, 24)] {
            for make_mode in EVERY_MODE {
                let mut app = app_in(make_mode());
                app.status_message = Some(message.to_string());
                let screen = draw(&mut app, width, height);
                let bottom = screen[usize::from(height) - 4..].join(" ");
                let squeezed = bottom.split_whitespace().collect::<Vec<_>>().join(" ");
                assert!(
                    squeezed.contains(message) || {
                        // Rows break between words, so compare the words in order.
                        let words: Vec<&str> = message.split_whitespace().collect();
                        let seen: Vec<&str> = squeezed.split_whitespace().collect();
                        seen.windows(words.len()).any(|window| window == words)
                    },
                    "{:?} at {width}x{height}\n{}",
                    app.mode,
                    screen.join("\n")
                );
            }
        }
    }

    #[test]
    fn test_the_selected_row_stays_visible_when_the_terminal_is_resized() {
        let mut app = app_showing(installed("tool-000"));
        app.all_apps = (0..60)
            .map(|number| installed(&format!("tool-{number:03}")))
            .collect();
        app.filtered_apps = app.all_apps.clone();
        app.app_state.select(Some(45));
        let mut sizes = vec![
            (80, 40),
            (80, 24),
            (60, 12),
            (40, 9),
            (80, 40),
            (120, 24),
            (80, 10),
        ];
        sizes.extend([(30, 6), (80, 24)]);
        for (width, height) in sizes {
            let screen = draw(&mut app, width, height);
            assert!(
                screen.iter().any(|row| row.contains("> tool-045")),
                "{width}x{height}\n{}",
                screen.join("\n")
            );
        }
    }

    #[test]
    fn test_a_short_terminal_cuts_the_key_list_with_an_ellipsis_and_keeps_the_lists() {
        let mut app = app_in(AppMode::Normal);
        let screen = draw(&mut app, 40, 7);
        // Bar: one key row ending in an ellipsis, then the breadcrumb; the lists keep four rows.
        assert!(screen[4].contains("hjkl/arrows move"), "{screen:#?}");
        assert!(screen[5].contains("a add  \u{2026}"), "{screen:#?}");
        assert!(screen[6].starts_with("Test > made-up"), "{screen:#?}");
        assert!(screen[0].contains("Categories"), "{screen:#?}");
        assert!(screen[3].contains('\u{2518}'), "{screen:#?}");
    }

    #[test]
    fn test_every_mode_draws_on_tiny_and_odd_screens_without_panicking() {
        for make_mode in EVERY_MODE {
            for (width, height) in [
                (1, 1),
                (2, 3),
                (10, 3),
                (20, 5),
                (40, 8),
                (13, 40),
                (200, 70),
            ] {
                let mut app = app_in(make_mode());
                app.status_message = Some("A message that is longer than the screen".to_string());
                draw(&mut app, width, height);
            }
        }
    }

    #[test]
    fn test_the_config_error_screen_lists_how_to_quit() {
        let mut app = app_in(AppMode::Normal);
        app.config_error = Some("bad config".to_string());
        let screen = draw(&mut app, 80, 24);
        assert!(screen[1].contains("Configuration Error"), "{screen:#?}");
        assert!(screen[23].starts_with("q/Esc/^C quit"), "{screen:#?}");
    }

    #[test]
    fn test_the_delete_question_and_its_answer_show_whole_at_every_height() {
        let long_name = "a-tool-with-a-name-much-longer-than-half-of-a-small-terminal-window";
        for name in ["vim", long_name] {
            for width in [40, 60, 80, 100] {
                for height in [10, 12, 15, 19, 20, 24, 26, 40] {
                    let mut app = app_in(AppMode::ConfirmDelete);
                    app.delete_target = Some(name.to_string());
                    let screen = draw(&mut app, width, height);
                    let boxed: String = screen
                        .iter()
                        .skip_while(|row| !row.contains("Confirm Delete"))
                        .skip(1)
                        .flat_map(|row| row.chars())
                        .filter(|symbol| symbol.is_ascii_graphic())
                        .collect();
                    let at = format!("{name} at {width}x{height}: {screen:#?}");
                    assert!(screen.join("\n").contains("(y/n)"), "{at}");
                    if name == "vim" {
                        assert!(screen.join("\n").contains("Delete 'vim'?"), "{at}");
                    } else {
                        assert!(boxed.contains(&name[name.len() - 8..]), "{at}");
                    }
                }
            }
        }
    }
}
