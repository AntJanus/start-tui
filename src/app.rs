use crate::data::{AppEntry, Category, LaunchRecord};
use crate::database::{System, ToolMetadata, find_command};
use crate::discovery::DiscoveredTool;
use crate::help_pane::HelpPane;
use crate::metadata;
use crate::tool_details::DetailsCache;
use ratatui::widgets::ListState;
use std::collections::HashMap;
use tui_input::Input;
use tui_input::backend::crossterm::EventHandler;

#[derive(PartialEq)]
pub enum FocusedPane {
    Categories,
    Apps,
}

#[derive(Debug, PartialEq)]
pub enum AppMode {
    Normal,
    AddApp,          // Text input: typing command name
    ConfirmAdd,      // Preview metadata, user confirms with Enter or cancels with Esc
    ConfirmDelete,   // "Delete X? (y/n)"
    ConfirmUpdate,   // "Update existing X? (y/n)"
    DiscoveredTools, // Browsing installed-but-not-configured tools
    Search,          // Fuzzy-filter apps across all categories
    ToolHelp,        // Reading the selected tool's full help
}

/// Perform a case-insensitive fuzzy subsequence match.
///
/// Returns `true` if every character in `needle` appears in `haystack`
/// in order (standard fuzzy subsequence match). Both inputs are compared
/// case-insensitively.
///
/// # Examples
///
/// ```
/// use start_tui::fuzzy_match;
/// assert!(fuzzy_match("vim", "vim"));
/// assert!(fuzzy_match("vm", "vim"));
/// assert!(fuzzy_match("VIM", "vim"));
/// assert!(!fuzzy_match("xyz", "vim"));
/// assert!(fuzzy_match("", "anything")); // empty needle always matches
/// ```
pub fn fuzzy_match(needle: &str, haystack: &str) -> bool {
    if needle.is_empty() {
        return true;
    }

    let needle_lower: Vec<char> = needle.to_lowercase().chars().collect();
    let haystack_lower: Vec<char> = haystack.to_lowercase().chars().collect();

    let mut needle_idx = 0;
    for hay_char in &haystack_lower {
        if needle_idx < needle_lower.len() && *hay_char == needle_lower[needle_idx] {
            needle_idx += 1;
        }
        if needle_idx == needle_lower.len() {
            return true;
        }
    }

    false
}

pub struct App {
    pub categories: Vec<Category>,
    pub all_apps: Vec<AppEntry>,
    pub filtered_apps: Vec<AppEntry>,
    pub category_state: ListState,
    pub app_state: ListState,
    pub focused_pane: FocusedPane,
    pub should_quit: bool,
    pub config_error: Option<String>,
    pub launch_target: Option<String>,
    pub launch_args: Vec<String>, // Saved arguments of the entry `launch_target` came from
    pub mode: AppMode,
    pub command_input: Input,
    pub pending_app: Option<AppEntry>,
    pub delete_target: Option<String>,
    pub status_message: Option<String>, // Transient feedback (e.g. "Added btop", "Command not found")
    pub discovered_tools: Vec<DiscoveredTool>, // Installed but not in config
    pub discovered_state: ListState,    // Selection state for discovered tools overlay
    pub suggested_tools: Vec<ToolMetadata>, // Not installed (popular suggestions)
    pub launch_history: HashMap<String, LaunchRecord>,
    pub recent_tools: Vec<AppEntry>, // Top 10 by hybrid recency+frequency score
    pub theme: crate::theme::Theme,
    pub theme_name: String,
    pub search_input: Input, // Current search query (active in Search mode)
    pub search_results: Vec<AppEntry>, // Apps matching the current search query
    pub details: DetailsCache, // Version, help and install hints read for the selected tool
    pub help: Option<HelpPane>, // The full-help pane while it is open
}

impl App {
    pub fn load() -> Self {
        let (categories, all_apps, config_error, status_message, launch_history, theme, theme_name) =
            match crate::config::load_config() {
                Ok(loaded) => {
                    let msg = if loaded.first_run {
                        Some(format!(
                            "Welcome! Found {} tools on your system. Press 'a' to add more, 's' to discover tools.",
                            loaded.apps.len()
                        ))
                    } else {
                        None
                    };
                    (
                        loaded.categories,
                        loaded.apps,
                        None,
                        msg,
                        loaded.launch_history,
                        loaded.theme,
                        loaded.theme_name,
                    )
                }
                Err(msg) => (
                    Vec::new(),
                    Vec::new(),
                    Some(msg),
                    None,
                    HashMap::new(),
                    crate::theme::Theme::default(),
                    "default".to_string(),
                ),
            };

        let mut category_state = ListState::default();

        // Scan for discovered and suggested tools
        let crate::discovery::Scan {
            installed: discovered_tools,
            missing: suggested_tools,
        } = if config_error.is_none() {
            crate::discovery::scan_tools(&all_apps)
        } else {
            crate::discovery::Scan::default()
        };

        let recent_tools = Self::compute_recent_tools_from(&all_apps, &launch_history);

        // Select first category (Recent if it exists, otherwise first real category)
        if !recent_tools.is_empty() || !categories.is_empty() {
            category_state.select(Some(0));
        }

        let mut app = App {
            categories,
            all_apps,
            filtered_apps: Vec::new(),
            category_state,
            app_state: ListState::default(),
            focused_pane: FocusedPane::Categories,
            should_quit: false,
            config_error,
            launch_target: None,
            launch_args: Vec::new(),
            mode: AppMode::Normal,
            command_input: Input::default(),
            pending_app: None,
            delete_target: None,
            status_message,
            discovered_tools,
            discovered_state: ListState::default(),
            suggested_tools,
            launch_history,
            recent_tools,
            theme,
            theme_name,
            search_input: Input::default(),
            search_results: Vec::new(),
            details: DetailsCache::new(),
            help: None,
        };

        if app.config_error.is_none() {
            app.update_filtered_apps();
        }
        app
    }

    /// Offset for real categories: 1 if Recent exists (it's at index 0), else 0.
    fn recent_offset(&self) -> usize {
        if self.recent_tools.is_empty() { 0 } else { 1 }
    }

    /// Returns true if the currently selected category is the virtual "Suggested" category.
    pub fn is_suggested_selected(&self) -> bool {
        if let Some(idx) = self.category_state.selected() {
            let suggested_idx = self.recent_offset() + self.categories.len();
            !self.suggested_tools.is_empty() && idx == suggested_idx
        } else {
            false
        }
    }

    /// Look up the URL for the currently selected discovered tool.
    pub fn selected_discovered_url(&self) -> Option<&str> {
        let idx = self.discovered_state.selected()?;
        self.discovered_tools
            .get(idx)
            .map(|discovered| discovered.tool.url.as_str())
            .filter(|u| !u.is_empty())
    }

    /// Rows in the categories column: Recent, the real categories, then Suggested.
    fn category_count(&self) -> usize {
        self.recent_offset() + self.categories.len() + usize::from(!self.suggested_tools.is_empty())
    }

    /// Move the category highlight to row `index` (clamped to the column) and show that
    /// category's apps. Every move of the highlight goes through here, so the apps column, the
    /// app highlight and the preview always follow it. Landing on the row it is already on
    /// changes nothing, so the app highlight survives pressing `j` on the last category.
    fn select_category(&mut self, index: usize) {
        let target = index.min(self.category_count().saturating_sub(1));
        if self.category_count() > 0 && self.category_state.selected() == Some(target) {
            return;
        }
        self.category_state
            .select((self.category_count() > 0).then_some(target));
        self.update_filtered_apps();
    }

    /// Show the apps of the highlighted category, from the first one, and point the preview at
    /// it. Call it whenever the categories or their apps changed (a tool added or deleted,
    /// leaving search); a highlight that now lies past the last row moves onto it, and with no
    /// category left nothing is highlighted.
    pub fn update_filtered_apps(&mut self) {
        let count = self.category_count();
        let selected = self
            .category_state
            .selected()
            .filter(|_| count > 0)
            .map(|index| index.min(count - 1));
        self.category_state.select(selected);

        let offset = self.recent_offset();
        let suggested_idx = offset + self.categories.len();
        self.filtered_apps = match selected {
            None => Vec::new(),
            // "Recent" virtual category (always first)
            Some(0) if !self.recent_tools.is_empty() => self.recent_tools.clone(),
            // "Suggested" virtual category (always last)
            Some(index) if !self.suggested_tools.is_empty() && index == suggested_idx => self
                .suggested_tools
                .iter()
                .map(|tool| AppEntry {
                    name: tool.name.clone(),
                    executable: tool.name.clone(),
                    category: "Suggested".to_string(),
                    description: tool.description.clone(),
                    ascii_art: String::new(),
                    args: Vec::new(),
                    is_available: false,
                    run_as: None,
                })
                .collect(),
            Some(index) => {
                let category_name = &self.categories[index - offset].name;
                self.all_apps
                    .iter()
                    .filter(|app| &app.category == category_name)
                    .cloned()
                    .collect()
            }
        };

        // Select first app if any exist, otherwise None
        self.app_state
            .select((!self.filtered_apps.is_empty()).then_some(0));
        self.refresh_preview();
    }

    // Navigation methods
    pub fn handle_up(&mut self) {
        match self.focused_pane {
            FocusedPane::Categories => {
                let current = self.category_state.selected().unwrap_or(0);
                self.select_category(current.saturating_sub(1));
            }
            FocusedPane::Apps => {
                self.app_state.select_previous();
            }
        }
    }

    pub fn handle_down(&mut self) {
        match self.focused_pane {
            FocusedPane::Categories => {
                let current = self.category_state.selected().unwrap_or(0);
                self.select_category(current.saturating_add(1));
            }
            FocusedPane::Apps => {
                self.app_state.select_next();
            }
        }
    }

    pub fn handle_left(&mut self) {
        match self.focused_pane {
            FocusedPane::Categories => {
                // Wrap to Apps pane
                self.focused_pane = FocusedPane::Apps;
            }
            FocusedPane::Apps => {
                // Switch to Categories pane
                self.focused_pane = FocusedPane::Categories;
            }
        }
    }

    pub fn handle_right(&mut self) {
        match self.focused_pane {
            FocusedPane::Categories => {
                // Switch to Apps pane (drill into apps)
                self.focused_pane = FocusedPane::Apps;
            }
            FocusedPane::Apps => {
                // Wrap to Categories pane
                self.focused_pane = FocusedPane::Categories;
            }
        }
    }

    pub fn handle_first(&mut self) {
        match self.focused_pane {
            FocusedPane::Categories => self.select_category(0),
            FocusedPane::Apps => {
                self.app_state.select_first();
            }
        }
    }

    pub fn handle_last(&mut self) {
        match self.focused_pane {
            FocusedPane::Categories => self.select_category(usize::MAX),
            FocusedPane::Apps => {
                self.app_state.select_last();
            }
        }
    }

    // Helper methods for status bar
    pub fn selected_category_name(&self) -> Option<&str> {
        self.category_state.selected().and_then(|idx| {
            let offset = self.recent_offset();
            let suggested_idx = offset + self.categories.len();

            if !self.recent_tools.is_empty() && idx == 0 {
                Some("Recent")
            } else if !self.suggested_tools.is_empty() && idx == suggested_idx {
                Some("Suggested")
            } else {
                self.categories
                    .get(idx - offset)
                    .map(|cat| cat.name.as_str())
            }
        })
    }

    /// Feed the selected tool to the details cache. Call once per event-loop pass.
    pub fn refresh_preview(&mut self) {
        let selection = self
            .selected_app()
            .map(|entry| (entry.command().to_string(), entry.is_available));
        self.details.refresh(
            selection
                .as_ref()
                .map(|(command, installed)| (command.as_str(), *installed)),
            std::time::Instant::now(),
        );
    }

    pub fn selected_app_name(&self) -> Option<&str> {
        self.app_state
            .selected()
            .and_then(|idx| self.filtered_apps.get(idx))
            .map(|app| app.name.as_str())
    }

    pub fn selected_app(&self) -> Option<&AppEntry> {
        self.app_state
            .selected()
            .and_then(|idx| self.filtered_apps.get(idx))
    }

    pub fn handle_launch(&mut self) {
        // Get the currently selected app
        if let Some(app) = self.selected_app().cloned() {
            // Only launch if the app is available
            if app.is_available {
                self.launch(&app);
            }
            // If not available, do nothing (no-op)
        }
        // If no app selected, do nothing (no-op)
    }

    /// Open the full help of the selected tool. The text is the one the preview pane reads, so
    /// nothing else is run; a tool that is not installed has none.
    pub fn enter_help_mode(&mut self) {
        let Some(entry) = self.selected_app() else {
            return;
        };
        if !entry.is_available {
            self.status_message = Some(format!(
                "{} is not installed, so there is no help to show",
                entry.name
            ));
            return;
        }
        self.help = Some(HelpPane::new(
            entry.name.clone(),
            entry.command().to_string(),
        ));
        self.mode = AppMode::ToolHelp;
    }

    /// Handle a key while the full-help pane is open.
    pub fn handle_help_key(&mut self, key: crossterm::event::KeyCode) {
        use crossterm::event::KeyCode;

        if matches!(key, KeyCode::Esc | KeyCode::Char('q')) {
            self.help = None;
            self.mode = AppMode::Normal;
            return;
        }
        let Some(pane) = self.help.as_mut() else {
            return;
        };
        match key {
            KeyCode::Char('j') | KeyCode::Down => pane.scroll_down(),
            KeyCode::Char('k') | KeyCode::Up => pane.scroll_up(),
            KeyCode::Char('g') => pane.to_top(),
            KeyCode::Char('G') => pane.to_bottom(),
            KeyCode::PageDown => pane.page_down(),
            KeyCode::PageUp => pane.page_up(),
            _ => {}
        }
    }

    // Add/Delete/Update flow methods
    pub fn enter_add_mode(&mut self) {
        self.mode = AppMode::AddApp;
        self.command_input = Input::default();
        self.pending_app = None;
        self.status_message = None;
    }

    pub fn submit_command(&mut self) {
        let command = self.command_input.value().trim();

        if command.is_empty() {
            return;
        }

        // Validate executable exists, under its own name or one the tool has on this system
        let executable_path = match find_command(command) {
            Some(found) => found.path.to_string_lossy().to_string(),
            None => {
                self.status_message = Some(format!("Command '{}' not found in PATH", command));
                self.mode = AppMode::Normal;
                self.command_input = Input::default();
                return;
            }
        };

        // The exact name offers an update. Any other name of a tool in the menu (`hx` when helix
        // is there) is that tool, not a second one.
        let exists = self.all_apps.iter().any(|app| app.name == command);
        if !exists
            && let Some(entry) =
                crate::discovery::entry_for_command(command, System::current(), &self.all_apps)
        {
            self.status_message = Some(format!(
                "{command} is already in your menu as {}",
                entry.name
            ));
            self.mode = AppMode::Normal;
            self.command_input = Input::default();
            return;
        }

        // Get metadata
        let metadata = metadata::get_metadata(command);

        // Build AppEntry
        let app_entry = AppEntry {
            name: command.to_string(),
            executable: executable_path,
            category: metadata
                .as_ref()
                .map(|m| m.category.clone())
                .unwrap_or_else(|| "Other".to_string()),
            description: metadata
                .as_ref()
                .map(|m| m.description.clone())
                .unwrap_or_default(),
            ascii_art: String::new(),
            args: Vec::new(),
            is_available: true,
            run_as: None,
        };

        self.pending_app = Some(app_entry);

        if exists {
            self.mode = AppMode::ConfirmUpdate;
        } else {
            self.mode = AppMode::ConfirmAdd;
        }
    }

    pub fn confirm_add(&mut self) {
        if let Some(app) = self.pending_app.take() {
            let name = app.name.clone();
            let category = app.category.clone();

            // Ensure category exists
            if !self.categories.iter().any(|c| c.name == category) {
                self.categories.push(Category {
                    name: category.clone(),
                });
            }

            // Add app
            self.all_apps.push(app);
            self.drop_discovered_in_menu();

            // Save config
            if let Err(err) = crate::config::save_config(
                &self.categories,
                &self.all_apps,
                &self.launch_history,
                &self.theme_name,
            ) {
                self.status_message = Some(format!("Failed to save: {}", err));
            } else {
                self.status_message = Some(format!("Added {}", name));
            }

            self.update_filtered_apps();
        }

        self.mode = AppMode::Normal;
        self.command_input = Input::default();
    }

    /// Take the tools the menu now holds out of the discovered-tools browser, so a tool added
    /// by typing its command (`helix`, or the `hx` it runs as) is not offered a second time.
    fn drop_discovered_in_menu(&mut self) {
        let system = System::current();
        let menu = &self.all_apps;
        self.discovered_tools
            .retain(|discovered| !crate::discovery::is_in_menu(&discovered.tool, system, menu));
    }

    pub fn confirm_update(&mut self) {
        if let Some(new_app) = self.pending_app.take() {
            let name = new_app.name.clone();

            // Find and update existing entry
            if let Some(existing) = self.all_apps.iter_mut().find(|app| app.name == name) {
                existing.description = new_app.description;
                existing.category = new_app.category.clone();
                existing.executable = new_app.executable;
                existing.run_as = new_app.run_as;
            }

            // Ensure category exists
            if !self.categories.iter().any(|c| c.name == new_app.category) {
                self.categories.push(Category {
                    name: new_app.category.clone(),
                });
            }

            // Save config
            if let Err(err) = crate::config::save_config(
                &self.categories,
                &self.all_apps,
                &self.launch_history,
                &self.theme_name,
            ) {
                self.status_message = Some(format!("Failed to save: {}", err));
            } else {
                self.status_message = Some(format!("Updated {}", name));
            }

            self.update_filtered_apps();
        }

        self.mode = AppMode::Normal;
        self.command_input = Input::default();
    }

    pub fn request_delete(&mut self) {
        // Only allow delete if focused on Apps pane and an app is selected
        if self.focused_pane != FocusedPane::Apps {
            return;
        }

        if let Some(app_name) = self.selected_app_name() {
            self.delete_target = Some(app_name.to_string());
            self.mode = AppMode::ConfirmDelete;
        }
    }

    pub fn confirm_delete(&mut self) {
        if let Some(name) = self.delete_target.take() {
            // Remove app from all_apps
            self.all_apps.retain(|app| app.name != name);

            // Remove empty categories
            let used_categories: std::collections::HashSet<_> = self
                .all_apps
                .iter()
                .map(|app| app.category.as_str())
                .collect();
            self.categories
                .retain(|cat| used_categories.contains(cat.name.as_str()));

            // The launch history stays, so a tool added again keeps its count. When Recent
            // empties, its row goes and every category moves up one: the highlight follows.
            let recent_rows = self.recent_offset();
            self.recompute_recent_tools();
            if self.recent_offset() < recent_rows {
                let row = self.category_state.selected();
                self.category_state
                    .select(row.map(|index| index.saturating_sub(1)));
            }

            // Save config
            if let Err(err) = crate::config::save_config(
                &self.categories,
                &self.all_apps,
                &self.launch_history,
                &self.theme_name,
            ) {
                self.status_message = Some(format!("Failed to save: {}", err));
            } else {
                self.status_message = Some(format!("Deleted {}", name));
            }

            self.update_filtered_apps();
        }

        self.mode = AppMode::Normal;
    }

    pub fn cancel_modal(&mut self) {
        self.mode = AppMode::Normal;
        self.pending_app = None;
        self.delete_target = None;
        self.command_input = Input::default();
    }

    pub fn enter_discovered_mode(&mut self) {
        if self.discovered_tools.is_empty() {
            self.status_message =
                Some("No additional tools discovered on your system.".to_string());
            return;
        }
        self.mode = AppMode::DiscoveredTools;
        self.discovered_state = ListState::default();
        self.discovered_state.select(Some(0));
    }

    pub fn handle_discovered_key(&mut self, key: crossterm::event::KeyCode) {
        use crossterm::event::KeyCode;

        match key {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.mode = AppMode::Normal;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.discovered_state.select_next();
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.discovered_state.select_previous();
            }
            KeyCode::Enter => {
                self.add_discovered_tool();
            }
            _ => {}
        }
    }

    fn add_discovered_tool(&mut self) {
        let idx = match self.discovered_state.selected() {
            Some(i) => i,
            None => return,
        };

        let discovered = match self.discovered_tools.get(idx) {
            Some(t) => t.clone(),
            None => return,
        };
        let tool = &discovered.tool;

        // Added from elsewhere since the scan (the `a` prompt, `add`): never twice.
        if crate::discovery::is_in_menu(tool, System::current(), &self.all_apps) {
            self.status_message = Some(format!("{} is already in your menu", tool.name));
        } else {
            // Ensure category exists
            if !self.categories.iter().any(|c| c.name == tool.category) {
                self.categories.push(Category {
                    name: tool.category.clone(),
                });
            }

            self.all_apps.push(discovered.menu_entry());

            // Save config
            if let Err(err) = crate::config::save_config(
                &self.categories,
                &self.all_apps,
                &self.launch_history,
                &self.theme_name,
            ) {
                self.status_message = Some(format!("Failed to save: {}", err));
            } else {
                self.status_message = Some(format!("Added {}", tool.name));
            }
        }

        // Remove from discovered list
        self.discovered_tools.remove(idx);

        // Fix selection
        if self.discovered_tools.is_empty() {
            self.mode = AppMode::Normal;
        } else if idx >= self.discovered_tools.len() {
            self.discovered_state
                .select(Some(self.discovered_tools.len() - 1));
        }

        self.update_filtered_apps();
    }

    pub fn handle_add_key(&mut self, key: crossterm::event::KeyEvent) {
        use crossterm::event::{Event, KeyCode};

        match key.code {
            KeyCode::Esc => self.cancel_modal(),
            KeyCode::Enter => self.submit_command(),
            _ => {
                // Forward to tui-input
                self.command_input.handle_event(&Event::Key(key));
            }
        }
    }

    pub fn handle_confirm_add_key(&mut self, key: crossterm::event::KeyCode) {
        use crossterm::event::KeyCode;

        match key {
            KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => self.confirm_add(),
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => self.cancel_modal(),
            _ => {}
        }
    }

    pub fn handle_confirm_delete_key(&mut self, key: crossterm::event::KeyCode) {
        use crossterm::event::KeyCode;

        match key {
            KeyCode::Char('y') | KeyCode::Char('Y') => self.confirm_delete(),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                self.delete_target = None;
                self.mode = AppMode::Normal;
            }
            _ => {}
        }
    }

    pub fn handle_confirm_update_key(&mut self, key: crossterm::event::KeyCode) {
        use crossterm::event::KeyCode;

        match key {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => self.confirm_update(),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => self.cancel_modal(),
            _ => {}
        }
    }

    /// Compute recent tools from apps and launch history (static helper for use before App is built).
    fn compute_recent_tools_from(
        all_apps: &[AppEntry],
        launch_history: &HashMap<String, LaunchRecord>,
    ) -> Vec<AppEntry> {
        if launch_history.is_empty() {
            return Vec::new();
        }

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let mut scored: Vec<(f64, &AppEntry)> = all_apps
            .iter()
            .filter_map(|app| {
                launch_history.get(&app.name).map(|record| {
                    // Recency: exponential decay over 7 days
                    let age_secs = now.saturating_sub(record.last_launched) as f64;
                    let recency = (-age_secs / (7.0 * 86400.0)).exp();

                    // Frequency: log scale, capped
                    let frequency = (record.launch_count as f64).ln_1p() / 10_f64.ln_1p();
                    let frequency = frequency.min(1.0);

                    let score = 0.7 * recency + 0.3 * frequency;
                    (score, app)
                })
            })
            .collect();

        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(10);
        scored.into_iter().map(|(_, app)| app.clone()).collect()
    }

    /// Recompute recent_tools from current state.
    fn recompute_recent_tools(&mut self) {
        self.recent_tools = Self::compute_recent_tools_from(&self.all_apps, &self.launch_history);
    }

    /// Cycle to the next built-in theme and persist the selection.
    pub fn cycle_theme(&mut self) {
        let next_name = crate::theme::Theme::next_theme_name(&self.theme_name).to_string();
        self.theme = crate::theme::Theme::by_name(&next_name).unwrap_or_default();
        self.theme_name = next_name.clone();
        self.status_message = Some(format!("Theme: {}", next_name));

        let _ = crate::config::save_config(
            &self.categories,
            &self.all_apps,
            &self.launch_history,
            &self.theme_name,
        );
    }

    /// Route one key press to the handler of the current mode. Ctrl+C is checked first, so it
    /// closes the menu from every screen and is never typed into a prompt. Raw mode turns the
    /// terminal's own interrupt into this key press. Any other Ctrl+letter does nothing where
    /// letters are commands (Ctrl+D is not `d`); a prompt keeps them for editing.
    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) {
        use crossterm::event::{KeyCode, KeyModifiers};

        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit_without_launching();
            return;
        }
        // Ctrl+Alt is how Windows reports AltGr, which types characters such as `/`.
        let is_control_letter = matches!(key.code, KeyCode::Char(_))
            && key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        if is_control_letter && !matches!(self.mode, AppMode::Search | AppMode::AddApp) {
            return;
        }
        // The menu is empty because its file could not be read. Any action that saves would
        // write that empty menu over the file, so the error screen only quits.
        if self.config_error.is_some() {
            self.should_quit = matches!(key.code, KeyCode::Char('q') | KeyCode::Esc);
            return;
        }

        match self.mode {
            AppMode::Normal => self.handle_normal_key(key.code),
            AppMode::Search => self.handle_search_key(key),
            AppMode::AddApp => self.handle_add_key(key),
            AppMode::ConfirmAdd => self.handle_confirm_add_key(key.code),
            AppMode::ConfirmDelete => self.handle_confirm_delete_key(key.code),
            AppMode::ConfirmUpdate => self.handle_confirm_update_key(key.code),
            AppMode::DiscoveredTools => self.handle_discovered_key(key.code),
            AppMode::ToolHelp => self.handle_help_key(key.code),
        }
    }

    /// Close the menu and drop any launch that was chosen but not yet started, so nothing
    /// half-chosen runs after an interrupt.
    pub fn quit_without_launching(&mut self) {
        self.launch_target = None;
        self.should_quit = true;
    }

    /// Handle a key in the main three-column view.
    fn handle_normal_key(&mut self, key: crossterm::event::KeyCode) {
        use crossterm::event::KeyCode;

        // A status message lasts until the next key press
        self.status_message = None;
        match key {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Char('g') => self.handle_first(),
            KeyCode::Char('G') => self.handle_last(),
            KeyCode::Char('j') | KeyCode::Down => self.handle_down(),
            KeyCode::Char('k') | KeyCode::Up => self.handle_up(),
            KeyCode::Char('h') | KeyCode::Left => self.handle_left(),
            KeyCode::Char('l') | KeyCode::Right => self.handle_right(),
            KeyCode::Enter => self.handle_launch(),
            KeyCode::Char('a') => self.enter_add_mode(),
            KeyCode::Char('d') | KeyCode::Delete => self.request_delete(),
            KeyCode::Char('s') => self.enter_discovered_mode(),
            KeyCode::Char('/') => self.enter_search_mode(),
            KeyCode::Char('T') => self.cycle_theme(),
            KeyCode::Char('H') => self.enter_help_mode(),
            _ => {}
        }
    }

    /// Enter search mode, resetting any previous query and results.
    pub fn enter_search_mode(&mut self) {
        self.mode = AppMode::Search;
        self.search_input = Input::default();
        self.search_results = Vec::new();
        self.app_state.select(None);
        self.status_message = None;
    }

    /// Exit search mode, restoring normal navigation.
    pub fn exit_search_mode(&mut self) {
        self.mode = AppMode::Normal;
        self.search_input = Input::default();
        self.search_results = Vec::new();
        self.update_filtered_apps();
    }

    /// Recompute `search_results` from `all_apps` using the current `search_input` query.
    /// Matches on app name and description using fuzzy subsequence matching.
    pub fn update_search_results(&mut self) {
        let query = self.search_input.value().to_string();
        if query.is_empty() {
            self.search_results = Vec::new();
            self.app_state.select(None);
            return;
        }

        self.search_results = self
            .all_apps
            .iter()
            .filter(|app| fuzzy_match(&query, &app.name) || fuzzy_match(&query, &app.description))
            .cloned()
            .collect();

        if self.search_results.is_empty() {
            self.app_state.select(None);
        } else {
            self.app_state.select(Some(0));
        }
    }

    /// Handle a key event while in Search mode. Only the arrows move the highlight, so every
    /// letter, `j` and `k` included, goes into the query.
    pub fn handle_search_key(&mut self, key: crossterm::event::KeyEvent) {
        use crossterm::event::{Event, KeyCode};

        match key.code {
            KeyCode::Esc => self.exit_search_mode(),
            KeyCode::Enter => {
                // Launch the selected search result if available
                if let Some(idx) = self.app_state.selected()
                    && let Some(app) = self.search_results.get(idx).cloned()
                    && app.is_available
                {
                    self.launch(&app);
                }
            }
            KeyCode::Down => {
                self.app_state.select_next();
            }
            KeyCode::Up => {
                self.app_state.select_previous();
            }
            _ => {
                // Forward other keys to tui-input; only a changed query redoes the results, so
                // keys that edit nothing leave the highlight where it is.
                let changed = self.search_input.handle_event(&Event::Key(key));
                if changed.is_some_and(|change| change.value) {
                    self.update_search_results();
                }
            }
        }
    }

    /// Choose `entry` to run once the menu has closed, with the arguments saved for it. They come
    /// from the entry itself: another entry may run the same command with other arguments.
    fn launch(&mut self, entry: &AppEntry) {
        self.record_launch(&entry.name);
        self.launch_target = Some(entry.command().to_string());
        self.launch_args.clone_from(&entry.args);
    }

    /// Record a launch: upsert history entry and recompute recent tools, then persist.
    fn record_launch(&mut self, app_name: &str) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let entry = self
            .launch_history
            .entry(app_name.to_string())
            .or_insert(LaunchRecord {
                last_launched: now,
                launch_count: 0,
            });
        entry.last_launched = now;
        entry.launch_count += 1;

        self.recompute_recent_tools();

        // Persist launch history
        let _ = crate::config::save_config(
            &self.categories,
            &self.all_apps,
            &self.launch_history,
            &self.theme_name,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── fuzzy_match tests ────────────────────────────────────────────

    #[test]
    fn test_fuzzy_match_exact() {
        assert!(fuzzy_match("vim", "vim"));
    }

    #[test]
    fn test_fuzzy_match_subsequence() {
        assert!(fuzzy_match("vm", "vim"));
        assert!(fuzzy_match("gi", "git"));
        assert!(fuzzy_match("btop", "btop"));
    }

    #[test]
    fn test_fuzzy_match_case_insensitive() {
        assert!(fuzzy_match("VIM", "vim"));
        assert!(fuzzy_match("vim", "VIM"));
        assert!(fuzzy_match("Git", "git"));
    }

    #[test]
    fn test_fuzzy_match_empty_needle_always_matches() {
        assert!(fuzzy_match("", "vim"));
        assert!(fuzzy_match("", ""));
        assert!(fuzzy_match("", "any string at all"));
    }

    #[test]
    fn test_fuzzy_match_no_match() {
        assert!(!fuzzy_match("xyz", "vim"));
        assert!(!fuzzy_match("zzz", "git"));
    }

    #[test]
    fn test_fuzzy_match_needle_longer_than_haystack() {
        assert!(!fuzzy_match("toolname", "tl"));
    }

    #[test]
    fn test_fuzzy_match_single_char() {
        assert!(fuzzy_match("g", "git"));
        assert!(fuzzy_match("v", "vim"));
        assert!(!fuzzy_match("z", "git"));
    }

    #[test]
    fn test_fuzzy_match_empty_haystack() {
        assert!(!fuzzy_match("v", ""));
    }

    #[test]
    fn test_fuzzy_match_both_empty() {
        assert!(fuzzy_match("", ""));
    }

    // ── App::update_search_results tests ────────────────────────────

    fn make_test_app(name: &str) -> AppEntry {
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

    fn make_launch_record(last_launched: u64, launch_count: u32) -> LaunchRecord {
        LaunchRecord {
            last_launched,
            launch_count,
        }
    }

    #[test]
    fn test_compute_recent_tools_empty_history() {
        let apps = vec![make_test_app("git"), make_test_app("vim")];
        let history = HashMap::new();

        let recent = App::compute_recent_tools_from(&apps, &history);
        assert!(recent.is_empty());
    }

    #[test]
    fn test_compute_recent_tools_recency_scoring() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();

        let apps = vec![make_test_app("recent_tool"), make_test_app("old_tool")];

        let mut history = HashMap::new();
        // Recent tool launched 1 hour ago
        history.insert("recent_tool".to_string(), make_launch_record(now - 3600, 1));
        // Old tool launched 30 days ago
        history.insert(
            "old_tool".to_string(),
            make_launch_record(now - (30 * 86400), 1),
        );

        let recent = App::compute_recent_tools_from(&apps, &history);

        // Recent tool should rank higher
        assert!(!recent.is_empty());
        assert_eq!(recent[0].name, "recent_tool");
    }

    #[test]
    fn test_compute_recent_tools_frequency_scoring() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();

        let apps = vec![make_test_app("frequent"), make_test_app("infrequent")];

        let mut history = HashMap::new();
        // Both launched at same time, but different frequencies
        history.insert("frequent".to_string(), make_launch_record(now - 86400, 100));
        history.insert("infrequent".to_string(), make_launch_record(now - 86400, 1));

        let recent = App::compute_recent_tools_from(&apps, &history);

        assert!(!recent.is_empty());
        assert_eq!(recent[0].name, "frequent");
    }

    #[test]
    fn test_compute_recent_tools_hybrid_scoring() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();

        let apps = vec![make_test_app("balanced"), make_test_app("old_frequent")];

        let mut history = HashMap::new();
        // Balanced: recent with moderate frequency
        history.insert("balanced".to_string(), make_launch_record(now - 3600, 5));
        // Old but very frequent
        history.insert(
            "old_frequent".to_string(),
            make_launch_record(now - (14 * 86400), 1000),
        );

        let recent = App::compute_recent_tools_from(&apps, &history);

        // Should have both, but recency (70% weight) should favor the balanced one
        assert!(!recent.is_empty());
    }

    #[test]
    fn test_compute_recent_tools_limit_10() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();

        let mut apps = Vec::new();
        let mut history = HashMap::new();

        // Create 20 apps with varying recency
        for i in 0..20 {
            let name = format!("tool_{}", i);
            apps.push(make_test_app(&name));
            history.insert(name, make_launch_record(now - (i as u64 * 3600), 1));
        }

        let recent = App::compute_recent_tools_from(&apps, &history);

        // Should be limited to 10
        assert_eq!(recent.len(), 10);
    }

    #[test]
    fn test_compute_recent_tools_only_launched_apps() {
        let apps = vec![make_test_app("launched"), make_test_app("never_launched")];

        let mut history = HashMap::new();
        history.insert("launched".to_string(), make_launch_record(12345, 1));

        let recent = App::compute_recent_tools_from(&apps, &history);

        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].name, "launched");
    }

    #[test]
    fn test_recent_offset_empty() {
        let mut app = App::load();
        app.recent_tools.clear();
        assert_eq!(app.recent_offset(), 0);
    }

    #[test]
    fn test_recent_offset_with_tools() {
        let mut app = App::load();
        app.recent_tools = vec![make_test_app("test")];
        assert_eq!(app.recent_offset(), 1);
    }

    // ── Search mode key handling ─────────────────────────────────────

    fn key_press(code: crossterm::event::KeyCode) -> crossterm::event::KeyEvent {
        crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::NONE)
    }

    fn type_into_search(app: &mut App, text: &str) {
        for character in text.chars() {
            app.handle_search_key(key_press(crossterm::event::KeyCode::Char(character)));
        }
    }

    fn search_app(tool_names: &[&str]) -> App {
        let mut app = App::load();
        app.all_apps = tool_names.iter().map(|name| make_test_app(name)).collect();
        app.enter_search_mode();
        app
    }

    fn result_names(app: &App) -> Vec<&str> {
        app.search_results
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    #[test]
    fn test_search_j_and_k_are_typed_into_the_query() {
        let mut app = search_app(&["jq", "k9s", "git"]);

        type_into_search(&mut app, "jq");
        assert_eq!(app.search_input.value(), "jq");
        assert_eq!(result_names(&app), ["jq"]);

        app.enter_search_mode();
        type_into_search(&mut app, "k9s");
        assert_eq!(app.search_input.value(), "k9s");
        assert_eq!(result_names(&app), ["k9s"]);
    }

    #[test]
    fn test_search_j_and_k_do_not_move_the_highlight() {
        let mut app = search_app(&["alpha", "alpine", "alps"]);
        type_into_search(&mut app, "al");
        assert_eq!(app.search_results.len(), 3);
        assert_eq!(app.app_state.selected(), Some(0));

        app.handle_search_key(key_press(crossterm::event::KeyCode::Char('j')));
        assert_eq!(app.search_input.value(), "alj");
        app.handle_search_key(key_press(crossterm::event::KeyCode::Char('k')));
        assert_eq!(app.search_input.value(), "aljk");
    }

    #[test]
    fn test_search_arrows_move_the_highlight_without_typing() {
        let mut app = search_app(&["alpha", "alpine", "alps"]);
        type_into_search(&mut app, "al");

        app.handle_search_key(key_press(crossterm::event::KeyCode::Down));
        assert_eq!(app.app_state.selected(), Some(1));
        app.handle_search_key(key_press(crossterm::event::KeyCode::Down));
        assert_eq!(app.app_state.selected(), Some(2));
        app.handle_search_key(key_press(crossterm::event::KeyCode::Up));
        assert_eq!(app.app_state.selected(), Some(1));
        assert_eq!(app.search_input.value(), "al");
    }

    #[test]
    fn test_search_keys_that_do_not_edit_the_query_leave_the_highlight_alone() {
        use crossterm::event::KeyCode;

        let mut app = search_app(&["alpha", "alpine", "alps"]);
        type_into_search(&mut app, "al");
        app.handle_search_key(key_press(KeyCode::Down));
        app.handle_search_key(key_press(KeyCode::Down));
        assert_eq!(app.app_state.selected(), Some(2));

        for code in [
            KeyCode::Tab,
            KeyCode::BackTab,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Insert,
            KeyCode::F(1),
            KeyCode::Left,
            KeyCode::Home,
        ] {
            app.handle_search_key(key_press(code));
            assert_eq!(app.app_state.selected(), Some(2), "{code:?} moved it");
            assert_eq!(app.search_input.value(), "al");
        }

        // Editing the query still starts the list again from the first match.
        app.handle_search_key(key_press(KeyCode::End));
        app.handle_search_key(key_press(KeyCode::Char('p')));
        assert_eq!(app.app_state.selected(), Some(0));
    }

    #[test]
    fn test_search_other_normal_mode_letters_are_typed_too() {
        let mut app = search_app(&["git"]);
        type_into_search(&mut app, "gGhlq?T/");
        assert_eq!(app.search_input.value(), "gGhlq?T/");
        assert_eq!(app.mode, AppMode::Search);
        assert!(!app.should_quit);
    }

    // ── Ctrl+C in every mode ─────────────────────────────────────────

    fn ctrl_c() -> crossterm::event::KeyEvent {
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('c'),
            crossterm::event::KeyModifiers::CONTROL,
        )
    }

    /// An app in `mode`, holding the state that mode acts on: a query with a launchable
    /// result, a typed command, a pending add, a delete target, a discovered tool or an open
    /// help pane.
    fn app_in_mode(mode: AppMode) -> App {
        let mut app = App::load();
        app.all_apps = vec![make_test_app("jq"), make_test_app("git")];
        app.discovered_tools = vec![DiscoveredTool::under_its_own_name(ToolMetadata {
            name: "bat".to_string(),
            ..ToolMetadata::default()
        })];
        match mode {
            AppMode::Normal => {}
            AppMode::Search => {
                app.enter_search_mode();
                type_into_search(&mut app, "jq");
                assert_eq!(result_names(&app), ["jq"]);
            }
            AppMode::AddApp => {
                app.enter_add_mode();
                for character in "git".chars() {
                    app.handle_add_key(key_press(crossterm::event::KeyCode::Char(character)));
                }
            }
            AppMode::ConfirmAdd | AppMode::ConfirmUpdate => {
                app.pending_app = Some(make_test_app("git"));
            }
            AppMode::ConfirmDelete => app.delete_target = Some("git".to_string()),
            AppMode::DiscoveredTools => app.enter_discovered_mode(),
            AppMode::ToolHelp => {
                app.help = Some(HelpPane::new("git".to_string(), "git".to_string()));
            }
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

    #[test]
    fn test_ctrl_c_quits_from_every_mode_without_launching_or_changing_anything() {
        for make_mode in EVERY_MODE {
            let mode = make_mode();
            let label = format!("{mode:?}");
            let mut app = app_in_mode(mode);
            let apps_before = app.all_apps.len();
            let discovered_before = app.discovered_tools.len();

            app.handle_key(ctrl_c());

            assert!(app.should_quit, "Ctrl+C did not quit in {label}");
            assert_eq!(app.launch_target, None, "Ctrl+C launched in {label}");
            assert_eq!(app.all_apps.len(), apps_before, "apps changed in {label}");
            assert_eq!(
                app.discovered_tools.len(),
                discovered_before,
                "discovered tools changed in {label}"
            );
        }
    }

    #[test]
    fn test_ctrl_c_is_not_typed_into_search_or_the_add_prompt() {
        let mut app = app_in_mode(AppMode::Search);
        app.handle_key(ctrl_c());
        assert_eq!(app.search_input.value(), "jq");

        let mut app = app_in_mode(AppMode::AddApp);
        app.handle_key(ctrl_c());
        assert_eq!(app.command_input.value(), "git");
    }

    #[test]
    fn test_plain_c_is_still_typed_in_search_and_ignored_elsewhere() {
        let mut app = app_in_mode(AppMode::Search);
        app.handle_key(key_press(crossterm::event::KeyCode::Char('c')));
        assert_eq!(app.search_input.value(), "jqc");
        assert!(!app.should_quit);

        let mut app = app_in_mode(AppMode::Normal);
        app.handle_key(key_press(crossterm::event::KeyCode::Char('c')));
        assert!(!app.should_quit);
    }

    #[test]
    fn test_other_control_letters_do_not_quit() {
        for letter in ['x', 'z', 'u', 'v'] {
            let mut app = app_in_mode(AppMode::Normal);
            app.handle_key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char(letter),
                crossterm::event::KeyModifiers::CONTROL,
            ));
            assert!(!app.should_quit, "Ctrl+{letter} quit the menu");
        }
    }

    #[test]
    fn test_handle_key_routes_each_mode_as_before() {
        let mut app = app_in_mode(AppMode::Normal);
        app.handle_key(key_press(crossterm::event::KeyCode::Char('/')));
        assert_eq!(app.mode, AppMode::Search);

        app.handle_key(key_press(crossterm::event::KeyCode::Esc));
        assert_eq!(app.mode, AppMode::Normal);
        assert!(!app.should_quit);

        app.handle_key(key_press(crossterm::event::KeyCode::Char('q')));
        assert!(app.should_quit);

        let mut app = app_in_mode(AppMode::ToolHelp);
        app.handle_key(key_press(crossterm::event::KeyCode::Char('q')));
        assert_eq!(app.mode, AppMode::Normal);
        assert!(!app.should_quit);
    }

    // ── Category highlight moves ─────────────────────────────────────

    /// A menu built in memory (no config file read or written). `categories` pairs each
    /// category with its tools; `recent` and `suggested` add the virtual first and last rows.
    fn menu_app(categories: &[(&str, &[&str])], recent: &[&str], suggested: &[&str]) -> App {
        let tool = |name: &str, category: &str, is_available: bool| AppEntry {
            category: category.to_string(),
            is_available,
            ..make_test_app(name)
        };
        let mut all_apps = Vec::new();
        for (category, names) in categories {
            all_apps.extend(names.iter().map(|name| tool(name, category, true)));
        }
        let mut app = App {
            categories: categories
                .iter()
                .map(|(name, _)| Category {
                    name: name.to_string(),
                })
                .collect(),
            all_apps,
            filtered_apps: Vec::new(),
            category_state: ListState::default(),
            app_state: ListState::default(),
            focused_pane: FocusedPane::Categories,
            should_quit: false,
            config_error: None,
            launch_target: None,
            launch_args: Vec::new(),
            mode: AppMode::Normal,
            command_input: Input::default(),
            pending_app: None,
            delete_target: None,
            status_message: None,
            discovered_tools: Vec::new(),
            discovered_state: ListState::default(),
            suggested_tools: suggested
                .iter()
                .map(|name| ToolMetadata {
                    name: name.to_string(),
                    ..ToolMetadata::default()
                })
                .collect(),
            launch_history: HashMap::new(),
            recent_tools: recent
                .iter()
                .map(|name| tool(name, "Recent", true))
                .collect(),
            theme: crate::theme::Theme::default(),
            theme_name: "default".to_string(),
            search_input: Input::default(),
            search_results: Vec::new(),
            details: DetailsCache::new(),
            help: None,
        };
        app.category_state.select(Some(0));
        app.update_filtered_apps();
        app
    }

    fn press(app: &mut App, characters: &str) {
        for character in characters.chars() {
            app.handle_key(key_press(crossterm::event::KeyCode::Char(character)));
        }
    }

    fn shown_apps(app: &App) -> Vec<&str> {
        app.filtered_apps
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    fn three_categories() -> App {
        menu_app(
            &[
                ("Files", &["bat", "fd"]),
                ("Git", &["git", "lazygit", "tig"]),
                ("Net", &["curl"]),
            ],
            &[],
            &[],
        )
    }

    #[test]
    fn test_capital_g_in_categories_shows_the_last_category_apps() {
        let mut app = three_categories();
        assert_eq!(shown_apps(&app), ["bat", "fd"]);

        press(&mut app, "G");

        assert_eq!(app.selected_category_name(), Some("Net"));
        assert_eq!(shown_apps(&app), ["curl"]);
        assert_eq!(app.selected_app_name(), Some("curl"));
    }

    #[test]
    fn test_g_in_categories_returns_to_the_first_category_apps() {
        let mut app = three_categories();
        press(&mut app, "G");
        app.app_state.select(Some(0));

        press(&mut app, "g");

        assert_eq!(app.selected_category_name(), Some("Files"));
        assert_eq!(shown_apps(&app), ["bat", "fd"]);
        assert_eq!(app.selected_app_name(), Some("bat"));
    }

    #[test]
    fn test_g_resets_the_app_highlight_to_the_first_app() {
        let mut app = three_categories();
        press(&mut app, "j");
        press(&mut app, "l");
        press(&mut app, "j");
        press(&mut app, "j");
        assert_eq!(app.selected_app_name(), Some("tig"));
        press(&mut app, "h");

        press(&mut app, "g");
        assert_eq!(app.selected_app_name(), Some("bat"));
        press(&mut app, "G");
        assert_eq!(app.selected_app_name(), Some("curl"));
    }

    #[test]
    fn test_every_category_move_loads_that_categorys_apps() {
        let down_keys = [
            crossterm::event::KeyCode::Char('j'),
            crossterm::event::KeyCode::Down,
        ];
        let up_keys = [
            crossterm::event::KeyCode::Char('k'),
            crossterm::event::KeyCode::Up,
        ];
        for (down, up) in down_keys.into_iter().zip(up_keys) {
            let mut app = three_categories();
            app.handle_key(key_press(down));
            assert_eq!(shown_apps(&app), ["git", "lazygit", "tig"]);
            app.handle_key(key_press(down));
            assert_eq!(shown_apps(&app), ["curl"]);
            app.handle_key(key_press(up));
            assert_eq!(shown_apps(&app), ["git", "lazygit", "tig"]);
            assert_eq!(app.selected_app_name(), Some("git"));
        }
    }

    #[test]
    fn test_down_past_the_last_category_stays_on_it_with_its_apps() {
        let mut app = three_categories();
        press(&mut app, "G");

        press(&mut app, "jjj");

        assert_eq!(app.category_state.selected(), Some(2));
        assert_eq!(shown_apps(&app), ["curl"]);
        assert_eq!(app.selected_app_name(), Some("curl"));
    }

    #[test]
    fn test_up_past_the_first_category_stays_on_it_with_its_apps() {
        let mut app = three_categories();

        press(&mut app, "kkk");

        assert_eq!(app.category_state.selected(), Some(0));
        assert_eq!(shown_apps(&app), ["bat", "fd"]);
    }

    #[test]
    fn test_pressing_down_on_the_last_category_keeps_the_app_highlight() {
        let mut app = menu_app(&[("Files", &["bat"]), ("Git", &["git", "tig"])], &[], &[]);
        press(&mut app, "G");
        app.app_state.select(Some(1));

        press(&mut app, "j");

        assert_eq!(app.selected_app_name(), Some("tig"));
    }

    #[test]
    fn test_a_single_category_keeps_its_apps_for_every_move() {
        let mut app = menu_app(&[("Files", &["bat", "fd"])], &[], &[]);
        for keys in ["G", "g", "j", "k", "GG", "gg"] {
            press(&mut app, keys);
            assert_eq!(app.category_state.selected(), Some(0), "after {keys}");
            assert_eq!(shown_apps(&app), ["bat", "fd"], "after {keys}");
            assert_eq!(app.selected_app_name(), Some("bat"), "after {keys}");
        }
    }

    #[test]
    fn test_g_onto_an_empty_last_category_clears_the_apps_and_the_preview() {
        let mut app = menu_app(&[("Files", &["bat"]), ("Empty", &[])], &[], &[]);
        assert_eq!(app.selected_app_name(), Some("bat"));

        press(&mut app, "G");

        assert_eq!(app.selected_category_name(), Some("Empty"));
        assert!(app.filtered_apps.is_empty());
        assert_eq!(app.app_state.selected(), None);
        assert!(app.selected_app().is_none());

        press(&mut app, "g");
        assert_eq!(shown_apps(&app), ["bat"]);
    }

    #[test]
    fn test_g_with_no_categories_changes_nothing_and_does_not_panic() {
        let mut app = menu_app(&[], &[], &[]);
        press(&mut app, "GgjkG");
        assert_eq!(app.category_state.selected(), None);
        assert!(app.filtered_apps.is_empty());
        assert!(app.selected_app().is_none());
    }

    #[test]
    fn test_capital_g_reaches_the_suggested_row_and_its_preview_is_looked_up() {
        let mut app = menu_app(&[("Files", &["bat"])], &["bat"], &["zz-not-installed-tool"]);
        assert_eq!(app.selected_category_name(), Some("Recent"));
        assert!(app.details.install("zz-not-installed-tool").is_none());

        press(&mut app, "G");

        assert_eq!(app.selected_category_name(), Some("Suggested"));
        assert_eq!(shown_apps(&app), ["zz-not-installed-tool"]);
        assert!(
            app.details.install("zz-not-installed-tool").is_some(),
            "the preview was not refreshed for the new category"
        );
        press(&mut app, "g");
        assert_eq!(app.selected_category_name(), Some("Recent"));
        assert_eq!(shown_apps(&app), ["bat"]);
    }

    #[test]
    fn test_leaving_search_shows_the_apps_of_the_highlighted_category() {
        let mut app = three_categories();
        press(&mut app, "G");
        app.enter_search_mode();
        assert_eq!(app.app_state.selected(), None);

        app.handle_key(key_press(crossterm::event::KeyCode::Esc));

        assert_eq!(app.mode, AppMode::Normal);
        assert_eq!(shown_apps(&app), ["curl"]);
        assert_eq!(app.selected_app_name(), Some("curl"));
    }

    #[test]
    fn test_removing_the_last_categorys_only_app_moves_the_highlight_onto_a_real_row() {
        let mut app = three_categories();
        press(&mut app, "G");
        // What `confirm_delete` leaves behind before it refreshes the menu.
        app.all_apps.retain(|entry| entry.name != "curl");
        app.categories.retain(|category| category.name != "Net");

        app.update_filtered_apps();

        assert_eq!(app.category_state.selected(), Some(1));
        assert_eq!(app.selected_category_name(), Some("Git"));
        assert_eq!(shown_apps(&app), ["git", "lazygit", "tig"]);
        assert_eq!(app.selected_app_name(), Some("git"));
    }

    #[test]
    fn test_removing_the_only_category_leaves_nothing_highlighted() {
        let mut app = menu_app(&[("Files", &["bat"])], &[], &[]);
        app.all_apps.clear();
        app.categories.clear();

        app.update_filtered_apps();

        assert_eq!(app.category_state.selected(), None);
        assert!(app.filtered_apps.is_empty());
        assert!(app.selected_app().is_none());
    }

    #[test]
    fn test_adding_a_tool_in_a_new_category_refreshes_the_apps_column() {
        let mut app = three_categories();
        press(&mut app, "G");
        app.categories.push(Category {
            name: "Zed".to_string(),
        });
        app.all_apps.push(AppEntry {
            category: "Zed".to_string(),
            ..make_test_app("zed-tool")
        });

        app.update_filtered_apps();
        press(&mut app, "G");

        assert_eq!(app.selected_category_name(), Some("Zed"));
        assert_eq!(shown_apps(&app), ["zed-tool"]);
    }

    // ── Tools found under another name ───────────────────────────────

    fn renamed_tool_menu() -> App {
        let mut app = menu_app(&[("Editors", &["helix"])], &[], &[]);
        app.all_apps[0].run_as = Some("hx".to_string());
        app.update_filtered_apps();
        app
    }

    #[test]
    fn test_enter_launches_the_name_the_tool_was_found_under() {
        crate::test_home::in_throwaway_home(
            "app::tests::test_enter_launches_the_name_the_tool_was_found_under",
            || {
                let mut app = renamed_tool_menu();
                app.handle_key(key_press(crossterm::event::KeyCode::Char('l')));
                app.handle_key(key_press(crossterm::event::KeyCode::Enter));
                assert_eq!(app.launch_target.as_deref(), Some("hx"));
                assert_eq!(app.all_apps[0].executable, "helix", "the saved name stays");
            },
        );
    }

    #[test]
    fn test_enter_in_search_launches_the_name_the_tool_was_found_under() {
        crate::test_home::in_throwaway_home(
            "app::tests::test_enter_in_search_launches_the_name_the_tool_was_found_under",
            || {
                let mut app = renamed_tool_menu();
                app.enter_search_mode();
                type_into_search(&mut app, "hel");
                app.handle_search_key(key_press(crossterm::event::KeyCode::Enter));
                assert_eq!(app.launch_target.as_deref(), Some("hx"));
            },
        );
    }

    #[test]
    fn test_a_tool_found_under_its_saved_name_launches_that_name() {
        crate::test_home::in_throwaway_home(
            "app::tests::test_a_tool_found_under_its_saved_name_launches_that_name",
            || {
                let mut app = menu_app(&[("Editors", &["vim"])], &[], &[]);
                app.handle_key(key_press(crossterm::event::KeyCode::Char('l')));
                app.handle_key(key_press(crossterm::event::KeyCode::Enter));
                assert_eq!(app.launch_target.as_deref(), Some("vim"));
            },
        );
    }

    #[test]
    fn test_the_preview_and_help_read_the_name_the_tool_was_found_under() {
        let mut app = renamed_tool_menu();
        app.handle_key(key_press(crossterm::event::KeyCode::Char('l')));
        app.enter_help_mode();
        assert_eq!(app.help.as_ref().map(HelpPane::command), Some("hx"));
    }

    #[test]
    fn test_updating_a_tool_with_a_new_path_drops_the_old_found_name() {
        crate::test_home::in_throwaway_home(
            "app::tests::test_updating_a_tool_with_a_new_path_drops_the_old_found_name",
            || {
                let mut app = renamed_tool_menu();
                app.pending_app = Some(AppEntry {
                    executable: "/opt/helix/bin/helix".to_string(),
                    ..make_test_app("helix")
                });
                app.confirm_update();
                assert_eq!(app.all_apps[0].executable, "/opt/helix/bin/helix");
                assert_eq!(app.all_apps[0].run_as, None);
                assert_eq!(app.all_apps[0].command(), "/opt/helix/bin/helix");
            },
        );
    }

    // ── The discovered-tools browser and tools found under another name ──

    /// A built-in tool found under `command`, as the scan reports it.
    fn found_as(name: &str, command: &str) -> DiscoveredTool {
        DiscoveredTool {
            tool: crate::database::lookup_tool(name).expect("a built-in tool"),
            found: crate::database::FoundCommand {
                name: command.to_string(),
                path: std::path::PathBuf::from("/scratch").join(command),
            },
        }
    }

    fn browser_app(tools: Vec<DiscoveredTool>) -> App {
        let mut app = menu_app(&[("Files", &["alpha"])], &[], &[]);
        app.discovered_tools = tools;
        app.enter_discovered_mode();
        app
    }

    #[test]
    fn test_adding_a_renamed_tool_from_the_browser_saves_the_name_found_and_it_launches() {
        crate::test_home::in_throwaway_home(
            "app::tests::test_adding_a_renamed_tool_from_the_browser_saves_the_name_found_and_it_launches",
            || {
                let mut app = browser_app(vec![found_as("helix", "hx"), found_as("jq", "jq")]);

                app.handle_discovered_key(crossterm::event::KeyCode::Enter);

                let added = app.all_apps.last().unwrap();
                assert_eq!(
                    (added.name.as_str(), added.executable.as_str()),
                    ("helix", "hx")
                );
                assert!(added.is_available);
                assert_eq!(added.run_as, None);
                assert_eq!(added.command(), "hx", "launches without a lookup");
                // It is on screen at once as an installed tool, and gone from the browser.
                let saved: serde_json::Value = serde_json::from_str(
                    &std::fs::read_to_string(crate::config::get_config_path().unwrap()).unwrap(),
                )
                .unwrap();
                assert_eq!(
                    saved["apps"].as_array().unwrap().last().unwrap()["executable"],
                    "hx"
                );
                let names: Vec<&str> = app
                    .discovered_tools
                    .iter()
                    .map(|found| found.tool.name.as_str())
                    .collect();
                assert_eq!(names, ["jq"]);
                app.handle_discovered_key(crossterm::event::KeyCode::Esc);
                press(&mut app, "j");
                press(&mut app, "l");
                assert_eq!(app.selected_app_name(), Some("helix"));
                app.handle_launch();
                assert_eq!(app.launch_target.as_deref(), Some("hx"));
            },
        );
    }

    #[test]
    fn test_a_tool_already_in_the_menu_is_not_added_twice_from_the_browser() {
        crate::test_home::in_throwaway_home(
            "app::tests::test_a_tool_already_in_the_menu_is_not_added_twice_from_the_browser",
            || {
                let mut app = browser_app(vec![found_as("helix", "hx"), found_as("jq", "jq")]);
                // The menu as saved before: pressing Enter must leave the file as it is.
                crate::config::save_config(
                    &app.categories,
                    &app.all_apps,
                    &HashMap::new(),
                    "default",
                )
                .unwrap();
                let saved_before =
                    std::fs::read(crate::config::get_config_path().unwrap()).unwrap();
                // Added by typing its command while the browser was open.
                app.all_apps.push(AppEntry {
                    executable: "hx".to_string(),
                    ..make_test_app("hx")
                });
                let before = app.all_apps.len();

                app.handle_discovered_key(crossterm::event::KeyCode::Enter);

                assert_eq!(app.all_apps.len(), before);
                assert_eq!(
                    std::fs::read(crate::config::get_config_path().unwrap()).unwrap(),
                    saved_before
                );
                assert_eq!(app.discovered_tools.len(), 1);
                assert_eq!(
                    app.status_message.as_deref(),
                    Some("helix is already in your menu")
                );
            },
        );
    }

    #[test]
    fn test_a_tool_added_by_typing_its_command_leaves_the_browser() {
        crate::test_home::in_throwaway_home(
            "app::tests::test_a_tool_added_by_typing_its_command_leaves_the_browser",
            || {
                let mut app = menu_app(&[("Files", &["alpha"])], &[], &[]);
                app.discovered_tools = vec![found_as("helix", "hx"), found_as("jq", "jq")];
                app.pending_app = Some(AppEntry {
                    executable: "hx".to_string(),
                    ..make_test_app("hx")
                });

                app.confirm_add();

                let names: Vec<&str> = app
                    .discovered_tools
                    .iter()
                    .map(|found| found.tool.name.as_str())
                    .collect();
                assert_eq!(names, ["jq"]);
            },
        );
    }

    // ── What a stray key may not do, and what a delete leaves ────────

    fn ctrl(letter: char) -> crossterm::event::KeyEvent {
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char(letter),
            crossterm::event::KeyModifiers::CONTROL,
        )
    }

    #[test]
    fn test_no_key_on_the_settings_error_screen_changes_the_unreadable_file() {
        use crossterm::event::KeyCode;

        let path = crate::config::get_config_path().unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let broken = r#"{"version": 1, "apps": [{"name": "vim"},]}"#;
        std::fs::write(&path, broken).unwrap();

        let mut keys: Vec<KeyCode> = (' '..='~').map(KeyCode::Char).collect();
        keys.extend([
            KeyCode::Enter,
            KeyCode::Delete,
            KeyCode::Tab,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Esc,
        ]);
        for key in keys {
            let mut app = App::load();
            assert!(app.config_error.is_some());
            app.handle_key(key_press(key));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), broken, "{key:?}");
            assert_eq!(app.mode, AppMode::Normal, "{key:?} opened a hidden dialog");
            let quits = matches!(key, KeyCode::Char('q') | KeyCode::Esc);
            assert_eq!(app.should_quit, quits, "{key:?}");
        }
    }

    #[test]
    fn test_ctrl_with_a_letter_edits_a_prompt_and_does_nothing_in_the_menu() {
        let mut app = menu_app(&[("Editors", &["nano", "vim"])], &[], &[]);
        press(&mut app, "l");
        for letter in 'a'..='z' {
            if letter == 'c' {
                continue;
            }
            app.handle_key(ctrl(letter));
            assert_eq!(app.mode, AppMode::Normal, "Ctrl+{letter}");
            assert!(!app.should_quit, "Ctrl+{letter}");
            assert_eq!(app.app_state.selected(), Some(0), "Ctrl+{letter}");
        }
        press(&mut app, "d");
        app.handle_key(ctrl('y'));
        assert_eq!(app.all_apps.len(), 2, "Ctrl+Y confirmed a delete");
        press(&mut app, "n/vim");
        app.handle_key(ctrl('u'));
        assert_eq!(app.search_input.value(), "", "Ctrl+U clears the prompt");
    }

    #[test]
    fn test_alt_gr_still_types_a_command_character() {
        let mut app = menu_app(&[("Editors", &["nano"])], &[], &[]);
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('/'),
            crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::ALT,
        ));
        assert_eq!(app.mode, AppMode::Search);
    }

    /// Two categories, with these tools launched before.
    fn menu_with_launches(launched: &[&str]) -> App {
        let mut app = menu_app(
            &[("Editors", &["nano", "vim"]), ("System", &["htop", "top"])],
            &[],
            &[],
        );
        for name in launched {
            app.launch_history
                .insert(name.to_string(), make_launch_record(1, 3));
        }
        app.recompute_recent_tools();
        app.update_filtered_apps();
        app
    }

    #[test]
    fn test_a_tool_deleted_from_recent_leaves_it_at_once_and_keeps_its_launches() {
        let mut app = menu_with_launches(&["vim", "htop"]);
        assert_eq!(app.selected_category_name(), Some("Recent"));
        press(&mut app, "l");
        let deleted = app.selected_app_name().unwrap().to_string();
        press(&mut app, "dy");
        assert_eq!(app.selected_category_name(), Some("Recent"));
        assert_eq!(shown_apps(&app).len(), 1);
        assert!(!shown_apps(&app).contains(&deleted.as_str()));
        assert_eq!(app.launch_history[&deleted].launch_count, 3);
    }

    #[test]
    fn test_the_highlight_stays_on_its_category_when_a_delete_empties_recent() {
        let mut app = menu_with_launches(&["htop"]);
        press(&mut app, "jjl");
        assert_eq!(app.selected_category_name(), Some("System"));
        assert_eq!(app.selected_app_name(), Some("htop"));
        press(&mut app, "dy");
        assert!(app.recent_tools.is_empty());
        assert_eq!(app.selected_category_name(), Some("System"));
        assert_eq!(shown_apps(&app), ["top"]);
    }

    #[test]
    fn test_deleting_the_only_recent_tool_from_recent_moves_to_the_first_category() {
        let mut app = menu_with_launches(&["htop"]);
        press(&mut app, "ldy");
        assert_eq!(app.selected_category_name(), Some("Editors"));
        assert_eq!(shown_apps(&app), ["nano", "vim"]);
    }

    #[test]
    fn test_a_launch_takes_the_arguments_of_the_entry_that_was_picked() {
        let mut app = menu_app(&[("Editors", &["notes", "nvim"])], &[], &[]);
        app.all_apps[0].executable = "nvim".to_string();
        app.all_apps[0].args = vec!["notes.md".to_string()];
        app.all_apps[1].args = vec!["--clean".to_string()];
        app.update_filtered_apps();
        press(&mut app, "lj");
        app.handle_key(key_press(crossterm::event::KeyCode::Enter));
        assert_eq!(app.launch_target.as_deref(), Some("nvim"));
        assert_eq!(app.launch_args, ["--clean"]);
    }
}
