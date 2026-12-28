use crate::data::{AppEntry, Category};
use crate::database::{self, FoundCommand, System, ToolMetadata};
use crate::shell_history;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// A built-in tool that is installed here, with the command it was found under (`hx` for
/// Helix, `fdfind` for fd on Debian).
#[derive(Clone, Debug)]
pub struct DiscoveredTool {
    pub tool: ToolMetadata,
    pub found: FoundCommand,
}

impl DiscoveredTool {
    /// A tool found under its own name, for tests that need a browser row.
    #[cfg(test)]
    pub(crate) fn under_its_own_name(tool: ToolMetadata) -> Self {
        let found = FoundCommand {
            name: tool.name.clone(),
            path: std::path::PathBuf::from("/scratch").join(&tool.name),
        };
        Self { tool, found }
    }

    /// The command to say it runs as, when that is not the tool's own name.
    pub fn runs_as(&self) -> Option<&str> {
        Some(self.found.name.as_str()).filter(|name| *name != self.tool.name)
    }

    /// The menu entry for this tool. It saves the name that was found, as `add` does, so it
    /// launches without looking the tool up again.
    pub fn menu_entry(&self) -> AppEntry {
        AppEntry {
            name: self.tool.name.clone(),
            executable: self.found.name.clone(),
            category: self.tool.category.clone(),
            description: self.tool.description.clone(),
            ascii_art: String::new(),
            args: Vec::new(),
            is_available: true,
            run_as: None,
        }
    }
}

/// The built-in tools that are not in the menu, split by whether they are installed here.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub installed: Vec<DiscoveredTool>,
    pub missing: Vec<ToolMetadata>,
}

/// True when the menu already has this tool under its name or under a command that runs it:
/// an entry's name, its executable, or the file name of an executable saved as a full path.
pub fn is_in_menu(tool: &ToolMetadata, system: System, menu: &[AppEntry]) -> bool {
    entry_of_tool(tool, system, menu).is_some()
}

fn entry_of_tool<'menu>(
    tool: &ToolMetadata,
    system: System,
    menu: &'menu [AppEntry],
) -> Option<&'menu AppEntry> {
    let commands = commands_to_count(tool, system);
    menu.iter().find(|entry| {
        let file_name = Path::new(&entry.executable)
            .file_name()
            .and_then(|file_name| file_name.to_str());
        commands
            .iter()
            .any(|&command| entry.answers_to(command) || file_name == Some(command))
    })
}

/// The menu entry a typed command already stands for: one of that name or executable, else the
/// entry of the built-in tool the command is a name of (`hx` and `helix` are one tool).
pub fn entry_for_command<'menu>(
    command: &str,
    system: System,
    menu: &'menu [AppEntry],
) -> Option<&'menu AppEntry> {
    menu.iter()
        .find(|entry| entry.name == command)
        .or_else(|| menu.iter().find(|entry| entry.answers_to(command)))
        .or_else(|| {
            let tool = database::tool_run_by(command, system)?;
            entry_of_tool(&tool, system, menu)
        })
}

/// Sort the built-in tools that are not in `menu` into installed and missing, in one pass:
/// each name is looked up once, through the lookup `add` and the menu use.
pub fn scan_tools(menu: &[AppEntry]) -> Scan {
    scan_tools_with(
        database::get_all_tools(),
        menu,
        System::current(),
        database::find_tool_command,
    )
}

fn scan_tools_with(
    tools: Vec<ToolMetadata>,
    menu: &[AppEntry],
    system: System,
    find: impl Fn(&ToolMetadata) -> Option<FoundCommand>,
) -> Scan {
    let tool_names: HashSet<String> = tools.iter().map(|tool| tool.name.clone()).collect();
    let mut scan = Scan::default();
    for tool in tools {
        if is_in_menu(&tool, system, menu) {
            continue;
        }
        match find(&tool) {
            // Found as another built-in tool (`python` as `python3`): that tool is the one
            // to list, not a second entry that runs the same program.
            Some(found) if found.name != tool.name && tool_names.contains(&found.name) => {}
            Some(found) => scan.installed.push(DiscoveredTool { tool, found }),
            None => scan.missing.push(tool),
        }
    }
    scan
}

/// Generate a starter config from the built-in tools installed on this system, the ones run
/// most often first (see `shell_history::command_use`).
/// Returns (categories, apps) ready for saving.
pub fn generate_starter_config() -> (Vec<Category>, Vec<AppEntry>) {
    starter_config_with(
        System::current(),
        database::find_tool_command,
        shell_history::command_use,
    )
}

/// `generate_starter_config` with the lookup and the history supplied. The history is asked
/// how often each command of the installed tools was run, and only when there is more than one
/// tool to order.
fn starter_config_with(
    system: System,
    find: impl Fn(&ToolMetadata) -> Option<FoundCommand>,
    history: impl FnOnce(&[String]) -> HashMap<String, u64>,
) -> (Vec<Category>, Vec<AppEntry>) {
    // Tools installed on PATH, under whatever command they have here
    let mut merged = scan_tools_with(database::get_all_tools(), &[], system, find).installed;

    if merged.len() > 1 {
        let mut wanted: Vec<String> = merged
            .iter()
            .flat_map(|discovered| commands_to_count(&discovered.tool, system))
            .map(str::to_string)
            .collect();
        wanted.sort();
        wanted.dedup();
        let uses = history(&wanted);
        // Never-run tools, and tools run equally often, keep the order they had.
        merged.sort_by_cached_key(|discovered| {
            Reverse(
                commands_to_count(&discovered.tool, system)
                    .iter()
                    .map(|command| uses.get(*command).copied().unwrap_or(0))
                    .sum::<u64>(),
            )
        });
        crate::diagnostics::log(|| {
            let run = merged
                .iter()
                .filter(|discovered| {
                    commands_to_count(&discovered.tool, system)
                        .iter()
                        .any(|command| uses.contains_key(*command))
                })
                .count();
            format!(
                "starter list ordered by history tools={} run={run}",
                merged.len()
            )
        });
    }

    // Build categories from metadata
    let mut category_set: HashMap<String, usize> = HashMap::new();
    let mut categories: Vec<Category> = Vec::new();

    for discovered in &merged {
        let category = &discovered.tool.category;
        if !category_set.contains_key(category) {
            category_set.insert(category.clone(), categories.len());
            categories.push(Category {
                name: category.clone(),
            });
        }
    }

    let apps = merged.iter().map(DiscoveredTool::menu_entry).collect();
    (categories, apps)
}

/// The tool's name and the commands that run it on `system`, each once (`helix` and `hx`):
/// the names a menu entry answers to, and the ones that count as a run of the tool.
fn commands_to_count(tool: &ToolMetadata, system: System) -> Vec<&str> {
    let mut commands = vec![tool.name.as_str()];
    for command in tool.commands_on(system) {
        if !commands.contains(&command) {
            commands.push(command);
        }
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn make_test_app(name: &str, category: &str) -> AppEntry {
        AppEntry {
            name: name.to_string(),
            executable: name.to_string(),
            category: category.to_string(),
            description: format!("{} description", name),
            ascii_art: String::new(),
            args: Vec::new(),
            is_available: true,
            run_as: None,
        }
    }

    fn make_test_tool(name: &str, category: &str, description: &str) -> ToolMetadata {
        ToolMetadata {
            name: name.to_string(),
            category: category.to_string(),
            description: description.to_string(),
            ..ToolMetadata::default()
        }
    }

    /// A history with nothing in it. The tests never read the real one: it can hold passwords.
    fn no_history(_wanted: &[String]) -> HashMap<String, u64> {
        HashMap::new()
    }

    #[test]
    fn test_scan_filters_configured() {
        let configured = vec![
            make_test_app("ls", "File Management"),
            make_test_app("cat", "File Management"),
            make_test_app("sometool", "Development"),
        ];

        let scan = scan_tools(&configured);

        // Should not contain any configured apps
        for name in ["ls", "cat", "sometool"] {
            assert!(!scan.installed.iter().any(|found| found.tool.name == name));
            assert!(!scan.missing.iter().any(|tool| tool.name == name));
        }
    }

    // ── Tools found under another command name, on a made-up PATH ─────

    #[cfg(unix)]
    mod on_a_made_up_path {
        use super::*;
        use crate::database::find_tool_command_in;
        use std::cell::RefCell;
        use std::os::unix::fs::PermissionsExt;

        /// A folder of stand-in programs, the only PATH these tests look at.
        fn folder_with(label: &str, programs: &[&str]) -> PathBuf {
            let folder = std::env::temp_dir().join(format!(
                "start-tui-discovery-{label}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            for program in programs {
                let path = folder.join(program);
                std::fs::write(&path, "#!/bin/sh\n").unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            folder.canonicalize().unwrap()
        }

        fn scan(system: System, folder: &Path, menu: &[AppEntry]) -> Scan {
            scan_tools_with(database::get_all_tools(), menu, system, |tool| {
                find_tool_command_in(tool, system, folder)
            })
        }

        fn found_as(scan: &Scan, name: &str) -> Option<String> {
            scan.installed
                .iter()
                .find(|found| found.tool.name == name)
                .map(|found| found.found.name.clone())
        }

        fn is_missing(scan: &Scan, name: &str) -> bool {
            scan.missing.iter().any(|tool| tool.name == name)
        }

        fn entry(name: &str, executable: &str) -> AppEntry {
            AppEntry {
                executable: executable.to_string(),
                ..make_test_app(name, "Test")
            }
        }

        #[test]
        fn test_a_tool_installed_under_its_real_command_is_discovered_not_suggested() {
            let commands = ["hx", "kak", "nu", "mocp", "magick"];
            let folder = folder_with("real-commands", &commands);
            for system in [System::Linux, System::MacOs, System::Windows] {
                let scan = scan(system, &folder, &[]);
                for (tool, command) in ["helix", "kakoune", "nushell", "moc", "imagemagick"]
                    .into_iter()
                    .zip(commands)
                {
                    assert_eq!(
                        found_as(&scan, tool).as_deref(),
                        Some(command),
                        "{system:?}"
                    );
                    assert!(!is_missing(&scan, tool), "{tool} on {system:?}");
                }
            }
        }

        #[test]
        fn test_debian_names_are_discovered_on_linux_only() {
            let folder = folder_with("debian", &["fdfind", "batcat"]);

            let linux = scan(System::Linux, &folder, &[]);
            assert_eq!(found_as(&linux, "fd").as_deref(), Some("fdfind"));
            assert_eq!(found_as(&linux, "bat").as_deref(), Some("batcat"));
            assert!(!is_missing(&linux, "fd") && !is_missing(&linux, "bat"));

            let mac = scan(System::MacOs, &folder, &[]);
            assert_eq!(found_as(&mac, "fd"), None);
            assert!(is_missing(&mac, "fd") && is_missing(&mac, "bat"));
        }

        #[test]
        fn test_a_tool_under_its_own_name_is_found_as_that_name() {
            let folder = folder_with("own-name", &["fd", "fdfind", "hx", "helix"]);
            let scan = scan(System::Linux, &folder, &[]);
            assert_eq!(found_as(&scan, "fd").as_deref(), Some("fd"));
            assert_eq!(found_as(&scan, "helix").as_deref(), Some("helix"));
            assert_eq!(
                scan.installed
                    .iter()
                    .find(|found| found.tool.name == "fd")
                    .and_then(DiscoveredTool::runs_as),
                None
            );
        }

        #[test]
        fn test_a_tool_in_the_menu_under_either_name_is_not_offered_again() {
            let folder = folder_with("in-menu", &["hx", "fdfind", "kak", "nu"]);
            let menu = [
                // What `add helix` and the browser save: the name, and the command found.
                entry("helix", "hx"),
                // `add fdfind` saves the command as the name.
                entry("fdfind", "fdfind"),
                // A full path saved by an older menu or the add prompt.
                entry("my-kak", &folder.join("kak").display().to_string()),
                // Saved by name only, not found under it: still the menu's tool.
                entry("nushell", "nushell"),
            ];

            let scan = scan(System::Linux, &folder, &menu);

            for name in ["helix", "fd", "kakoune", "nushell"] {
                assert_eq!(found_as(&scan, name), None, "{name} offered again");
                assert!(!is_missing(&scan, name), "{name} suggested again");
            }
        }

        #[test]
        fn test_a_command_that_is_another_tool_of_the_database_lists_only_that_tool() {
            // `python` is installed as `python3` by Homebrew, and `python3` has its own entry:
            // one program, one row.
            let folder = folder_with("python", &["python3"]);
            let scan = scan(System::MacOs, &folder, &[]);
            assert_eq!(found_as(&scan, "python3").as_deref(), Some("python3"));
            assert_eq!(found_as(&scan, "python"), None);
            assert!(!is_missing(&scan, "python"));
        }

        #[test]
        fn test_every_name_is_looked_up_at_most_once_in_a_scan() {
            let lookups = RefCell::new(Vec::new());
            let folder = folder_with("lookups", &[]);
            scan_tools_with(database::get_all_tools(), &[], System::Linux, |tool| {
                lookups.borrow_mut().push(tool.name.clone());
                let found = find_tool_command_in(tool, System::Linux, &folder);
                assert!(found.is_none());
                None
            });
            // One call per tool: the database is walked once, and not once more for the
            // tools that are not installed.
            let lookups = lookups.into_inner();
            assert_eq!(lookups.len(), database::get_all_tools().len());
        }

        #[test]
        fn test_the_starter_list_holds_a_tool_found_under_another_name_as_that_name() {
            let folder = folder_with("starter", &["hx", "fdfind", "jq"]);
            let (categories, apps) = starter_config_with(
                System::Linux,
                |tool| find_tool_command_in(tool, System::Linux, &folder),
                no_history,
            );

            let saved: Vec<(&str, &str)> = apps
                .iter()
                .map(|app| (app.name.as_str(), app.executable.as_str()))
                .collect();
            // Same as `add` saves: the name found, so the entry launches without a lookup.
            assert_eq!(saved, [("helix", "hx"), ("fd", "fdfind"), ("jq", "jq")]);
            for app in &apps {
                assert!(app.is_available, "{}", app.name);
                assert_eq!(app.run_as, None, "{}", app.name);
                assert!(
                    categories
                        .iter()
                        .any(|category| category.name == app.category)
                );
            }
        }

        // ── The starter list is ordered by what is run ────────────────

        const INSTALLED: [&str; 6] = ["jq", "rg", "fzf", "hx", "fdfind", "htop"];

        /// The names in the starter list on Linux, given what the history says was run.
        fn starter_names(label: &str, uses: &[(&str, u64)]) -> Vec<String> {
            starter_names_asking(label, uses).0
        }

        /// The same, and the command names the history was asked about.
        fn starter_names_asking(label: &str, uses: &[(&str, u64)]) -> (Vec<String>, Vec<String>) {
            let folder = folder_with(label, &INSTALLED);
            let asked = RefCell::new(Vec::new());
            let (_, apps) = starter_config_with(
                System::Linux,
                |tool| find_tool_command_in(tool, System::Linux, &folder),
                |wanted| {
                    asked.borrow_mut().extend_from_slice(wanted);
                    uses.iter()
                        .map(|(name, count)| (name.to_string(), *count))
                        .collect()
                },
            );
            let names = apps.into_iter().map(|app| app.name).collect();
            (names, asked.into_inner())
        }

        fn moved_first(order: &[String], first: &[&str]) -> Vec<String> {
            first
                .iter()
                .map(ToString::to_string)
                .chain(
                    order
                        .iter()
                        .filter(|name| !first.contains(&name.as_str()))
                        .cloned(),
                )
                .collect()
        }

        #[test]
        fn test_the_starter_list_puts_the_tools_you_run_most_first() {
            let unranked = starter_names("rank-none", &[]);
            assert_eq!(unranked.len(), INSTALLED.len(), "{unranked:?}");

            let ranked = starter_names("rank", &[("rg", 40), ("jq", 3), ("htop", 12)]);

            // Most used first; the rest (never run) keep the order they had.
            assert_eq!(ranked, moved_first(&unranked, &["rg", "htop", "jq"]));
        }

        #[test]
        fn test_tools_run_equally_often_keep_the_order_they_had() {
            let unranked = starter_names("ties-none", &[]);

            let ranked = starter_names("ties", &[("htop", 5), ("jq", 5), ("rg", 5), ("fzf", 1)]);

            let tied: Vec<&str> = unranked
                .iter()
                .map(String::as_str)
                .filter(|name| ["htop", "jq", "rg"].contains(name))
                .collect();
            let mut expected = tied;
            expected.push("fzf");
            assert_eq!(ranked, moved_first(&unranked, &expected));
        }

        #[test]
        fn test_a_tool_is_counted_under_every_command_it_has() {
            let unranked = starter_names("names-none", &[]);

            // Helix is run as `hx`; fd on Debian as `fdfind`. Neither is its database name.
            let ranked = starter_names("names", &[("fdfind", 3), ("hx", 2), ("helix", 2)]);

            assert_eq!(ranked, moved_first(&unranked, &["helix", "fd"]));
        }

        #[test]
        fn test_ranking_never_changes_which_tools_are_listed() {
            let unranked = starter_names("same-none", &[]);

            // Counts of tools that are not installed, and of names that are no tool.
            let ranked = starter_names(
                "same",
                &[("docker", 99), ("not-a-tool", 5), ("rg", 1), ("zzz", 1)],
            );

            let mut sorted_ranked = ranked.clone();
            sorted_ranked.sort();
            let mut sorted_unranked = unranked.clone();
            sorted_unranked.sort();
            assert_eq!(sorted_ranked, sorted_unranked);
            assert_eq!(ranked[0], "rg");
        }

        #[test]
        fn test_categories_follow_the_first_tool_of_each() {
            let folder = folder_with("categories", &INSTALLED);
            let (categories, apps) = starter_config_with(
                System::Linux,
                |tool| find_tool_command_in(tool, System::Linux, &folder),
                |_| HashMap::from([("htop".to_string(), 3)]),
            );

            let mut by_first_tool: Vec<&str> = Vec::new();
            for app in &apps {
                if !by_first_tool.contains(&app.category.as_str()) {
                    by_first_tool.push(&app.category);
                }
            }
            let listed: Vec<&str> = categories.iter().map(|c| c.name.as_str()).collect();
            assert_eq!(listed, by_first_tool);
            assert_eq!(apps[0].name, "htop");
        }

        #[test]
        fn test_history_is_asked_only_about_installed_tools_and_only_when_there_is_a_choice() {
            let (_, asked) = starter_names_asking("asked", &[]);

            // The commands of the tools that are installed, once each: nothing else is read
            // out of the history.
            let mut asked_sorted = asked.clone();
            asked_sorted.sort();
            asked_sorted.dedup();
            assert_eq!(asked_sorted.len(), asked.len(), "{asked:?}");
            for command in ["jq", "rg", "fzf", "hx", "helix", "fdfind", "htop"] {
                assert!(asked.contains(&command.to_string()), "{command}: {asked:?}");
            }
            assert!(!asked.contains(&"docker".to_string()), "{asked:?}");

            // One tool, or none, leaves nothing to order: the history is not opened.
            for (label, programs) in [("one", vec!["jq"]), ("none", vec![])] {
                let folder = folder_with(&format!("asked-{label}"), &programs);
                let (_, apps) = starter_config_with(
                    System::Linux,
                    |tool| find_tool_command_in(tool, System::Linux, &folder),
                    |_| panic!("the history was read to order {} tools", programs.len()),
                );
                assert_eq!(apps.len(), programs.len());
            }
        }

        #[test]
        fn test_the_starter_list_is_empty_when_nothing_is_installed() {
            let folder = folder_with("starter-empty", &[]);
            let (categories, apps) = starter_config_with(
                System::Linux,
                |tool| find_tool_command_in(tool, System::Linux, &folder),
                no_history,
            );
            assert!(categories.is_empty() && apps.is_empty());
        }
    }

    #[test]
    fn test_generate_starter_config_creates_categories() {
        let (categories, apps) =
            starter_config_with(System::current(), database::find_tool_command, no_history);

        // Every app should have a matching category
        for app in &apps {
            assert!(categories.iter().any(|c| c.name == app.category));
        }
    }

    #[test]
    fn test_generate_starter_config_deduplicates() {
        let (_, apps) =
            starter_config_with(System::current(), database::find_tool_command, no_history);

        // All app names should be unique
        let names: HashSet<_> = apps.iter().map(|a| &a.name).collect();
        assert_eq!(names.len(), apps.len());
    }

    #[test]
    fn test_generate_starter_config_only_available() {
        let (_, apps) =
            starter_config_with(System::current(), database::find_tool_command, no_history);

        // All apps should be marked as available
        for app in &apps {
            assert!(app.is_available);
        }
    }

    #[test]
    fn test_a_typed_command_finds_the_entry_it_is_another_name_of() {
        let entry = |name: &str, executable: &str| AppEntry {
            name: name.to_string(),
            executable: executable.to_string(),
            category: "Editors".to_string(),
            description: String::new(),
            ascii_art: String::new(),
            args: Vec::new(),
            is_available: true,
            run_as: None,
        };
        let found = |command: &str, menu: &[AppEntry]| {
            entry_for_command(command, System::MacOs, menu).map(|entry| entry.name.clone())
        };
        for executable in ["helix", "hx", "/opt/bin/hx"] {
            let menu = [entry("vim", "vim"), entry("helix", executable)];
            assert_eq!(found("hx", &menu).as_deref(), Some("helix"), "{executable}");
            assert_eq!(found("helix", &menu).as_deref(), Some("helix"));
            assert_eq!(found("nano", &menu), None);
        }
        // The other way round, and a name that is another entry's command.
        assert_eq!(found("helix", &[entry("hx", "hx")]).as_deref(), Some("hx"));
        let menu = [entry("notes", "nvim"), entry("nvim", "nvim")];
        assert_eq!(found("nvim", &menu).as_deref(), Some("nvim"));
    }
}
