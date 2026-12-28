use crate::config;
use crate::data::{AppEntry, Category};
use crate::database::{System, find_command};
use crate::discovery::entry_for_command;
use crate::metadata;

/// Add a tool to the config by command name.
/// Validates the command exists via `which`, looks up metadata, checks for duplicates.
pub fn cli_add(command: &str) {
    // Validate the command exists on PATH, under its own name or one the tool has on this system
    let Some(found) = find_command(command) else {
        eprintln!("Error: '{}' not found on PATH", command);
        std::process::exit(1);
    };

    // Load current config
    let loaded = match config::load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error loading config: {}", e);
            std::process::exit(1);
        }
    };

    let mut categories = loaded.categories;
    let mut apps = loaded.apps;
    let launch_history = loaded.launch_history;

    // Check for duplicates
    if let Some(entry) = entry_for_command(command, System::current(), &apps) {
        if entry.answers_to(command) {
            eprintln!("'{command}' is already in the config");
        } else {
            eprintln!("'{command}' is already in the config as '{}'", entry.name);
        }
        std::process::exit(1);
    }

    // Look up metadata
    let (description, category_name) = match metadata::get_metadata(command) {
        Some(meta) => (meta.description, meta.category),
        None => (String::new(), "Other".to_string()),
    };

    // Ensure category exists
    if !categories.iter().any(|c| c.name == category_name) {
        categories.push(Category {
            name: category_name.clone(),
        });
    }

    apps.push(AppEntry {
        name: command.to_string(),
        executable: found.name,
        category: category_name.clone(),
        description: description.clone(),
        ascii_art: String::new(),
        args: Vec::new(),
        is_available: true,
        run_as: None,
    });

    // Save (preserve launch_history and theme from loaded config)
    if let Err(e) = config::save_config(&categories, &apps, &launch_history, &loaded.theme_name) {
        eprintln!("Error saving config: {}", e);
        std::process::exit(1);
    }

    if description.is_empty() {
        println!("Added '{}' to [{}]", command, category_name);
    } else {
        println!(
            "Added '{}' to [{}] — {}",
            command, category_name, description
        );
    }
}

/// Remove a tool from the config, by its name or by its command.
/// Prunes empty categories after removal.
pub fn cli_remove(command: &str) {
    let loaded = match config::load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error loading config: {}", e);
            std::process::exit(1);
        }
    };

    let mut categories = loaded.categories;
    let mut apps = loaded.apps;
    let launch_history = loaded.launch_history;
    let theme_name = loaded.theme_name;

    let before_len = apps.len();
    // A name belongs to one tool and is what `d` in the menu deletes by, so it wins. Only when
    // no tool has that name is `command` taken as the command a tool runs.
    let is_a_name = apps.iter().any(|app| app.name == command);
    apps.retain(|app| {
        if is_a_name {
            app.name != command
        } else {
            app.executable != command
        }
    });

    if apps.len() == before_len {
        eprintln!("'{}' not found in config", command);
        std::process::exit(1);
    }

    // Prune categories that no longer have any apps
    let used_categories: std::collections::HashSet<&str> =
        apps.iter().map(|a| a.category.as_str()).collect();
    categories.retain(|c| used_categories.contains(c.name.as_str()));

    if let Err(e) = config::save_config(&categories, &apps, &launch_history, &theme_name) {
        eprintln!("Error saving config: {}", e);
        std::process::exit(1);
    }

    println!("Removed '{}'", command);
}

/// List all tools grouped by category.
pub fn cli_list() {
    let loaded = match config::load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error loading config: {}", e);
            std::process::exit(1);
        }
    };

    if loaded.apps.is_empty() {
        println!("No tools configured. Use 'start-tui add <command>' to add one.");
        return;
    }

    for category in &loaded.categories {
        let cat_apps: Vec<&AppEntry> = loaded
            .apps
            .iter()
            .filter(|a| a.category == category.name)
            .collect();

        if cat_apps.is_empty() {
            continue;
        }

        println!("{}:", category.name);
        for app in cat_apps {
            if app.description.is_empty() {
                println!("  {}", app.name);
            } else {
                println!("  {} — {}", app.name, app.description);
            }
        }
    }
}

/// Where the tool called `tool_name` is: the one of that name, else the first that runs that
/// command. A name wins because it is what the menu and `list` show, as in `cli_remove`.
fn position_of(apps: &[AppEntry], tool_name: &str) -> Option<usize> {
    apps.iter()
        .position(|app| app.name == tool_name)
        .or_else(|| apps.iter().position(|app| app.executable == tool_name))
}

/// Set per-tool launch arguments.
///
/// Replaces the entire `args` list for the named tool.
/// Use `--` separator on the CLI to avoid flag conflicts:
///   `start-tui set-args nvim -- --clean`
pub fn cli_set_args(tool_name: &str, new_args: &[String]) {
    let loaded = match config::load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error loading config: {}", e);
            std::process::exit(1);
        }
    };

    let mut apps = loaded.apps;
    let categories = loaded.categories;
    let launch_history = loaded.launch_history;
    let theme_name = loaded.theme_name;

    let tool_entry = position_of(&apps, tool_name).map(|index| &mut apps[index]);

    match tool_entry {
        Some(entry) => {
            entry.args = new_args.to_vec();
        }
        None => {
            eprintln!("'{}' not found in config", tool_name);
            std::process::exit(1);
        }
    }

    if let Err(e) = config::save_config(&categories, &apps, &launch_history, &theme_name) {
        eprintln!("Error saving config: {}", e);
        std::process::exit(1);
    }

    if new_args.is_empty() {
        println!("Cleared args for '{}'", tool_name);
    } else {
        println!("Set args for '{}': {}", tool_name, new_args.join(" "));
    }
}

/// Print the current launch arguments for a tool.
pub fn cli_get_args(tool_name: &str) {
    let loaded = match config::load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error loading config: {}", e);
            std::process::exit(1);
        }
    };

    let tool_entry = position_of(&loaded.apps, tool_name).map(|index| &loaded.apps[index]);

    match tool_entry {
        Some(entry) => {
            if entry.args.is_empty() {
                println!("No custom args set for '{}'", tool_name);
            } else {
                println!("{}: {}", tool_name, entry.args.join(" "));
            }
        }
        None => {
            eprintln!("'{}' not found in config", tool_name);
            std::process::exit(1);
        }
    }
}

/// Clear (reset to empty) the per-tool launch arguments.
pub fn cli_clear_args(tool_name: &str) {
    cli_set_args(tool_name, &[]);
}

/// Set the active theme by name and persist it to config.
pub fn cli_set_theme(theme_name: &str) {
    // Validate the theme name first
    if crate::theme::Theme::by_name(theme_name).is_none() {
        eprintln!(
            "Unknown theme '{}'. Available themes: {}",
            theme_name,
            crate::theme::AVAILABLE_THEMES.join(", ")
        );
        std::process::exit(1);
    }

    let loaded = match config::load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error loading config: {}", e);
            std::process::exit(1);
        }
    };

    if let Err(e) = config::save_config(
        &loaded.categories,
        &loaded.apps,
        &loaded.launch_history,
        theme_name,
    ) {
        eprintln!("Error saving config: {}", e);
        std::process::exit(1);
    }

    println!("Theme set to '{}'", theme_name);
}

/// Print usage/help text.
/// The line `--version` prints: the program's name and the crate version.
#[must_use]
pub fn version_line() -> String {
    format!("start-tui {}", env!("CARGO_PKG_VERSION"))
}

pub fn print_usage() {
    println!("start-tui — Terminal tool launcher");
    println!();
    println!("Usage:");
    println!("  start-tui                          Launch the TUI");
    println!("  start-tui add <cmd>                Add a tool to the launcher");
    println!("  start-tui remove <cmd>             Remove a tool from the launcher");
    println!("  start-tui list                     List configured tools");
    println!("  start-tui set-args <tool> -- <args...>  Set per-tool launch arguments");
    println!("  start-tui get-args <tool>          Show per-tool launch arguments");
    println!("  start-tui clear-args <tool>        Clear per-tool launch arguments");
    println!(
        "  start-tui set-theme <name>         Set active theme ({})",
        crate::theme::AVAILABLE_THEMES.join(", ")
    );
    println!("  start-tui help, --help, -h         Show this help message");
    println!("  start-tui --version, -V            Show the version");
    println!();
    println!("Set START_TUI_DEBUG=1 to write debug.log next to the config file.");
}
