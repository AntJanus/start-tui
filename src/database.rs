use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;

/// Windows managers are searched by id, which is rarely the command's name, so the table has to
/// give one: there is no default for them.
const MANAGERS_WITHOUT_A_DEFAULT: [&str; 3] = ["winget", "scoop", "choco"];

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ToolMetadata {
    pub name: String,
    pub description: String,
    pub category: String,
    #[serde(default)]
    pub url: String,
    /// Package name when it differs from the command (`rg` is packaged as `ripgrep`).
    /// Empty means the command name is the package name.
    #[serde(default)]
    pub package: String,
    /// Names for the managers that differ from `package`; `null` means that manager has none.
    #[serde(default)]
    pub packages: HashMap<String, Option<String>>,
    /// Command the packages install when it is not `name` (`kakoune` installs `kak`).
    #[serde(default)]
    pub binary: String,
    /// Managers whose package installs a different command from `binary`.
    #[serde(default)]
    pub binaries: HashMap<String, String>,
}

impl ToolMetadata {
    /// Name to hand to `manager`, or `None` when it has no package for this tool.
    pub fn package_for(&self, manager: &str) -> Option<&str> {
        match self.packages.get(manager) {
            Some(package) => package.as_deref(),
            None if MANAGERS_WITHOUT_A_DEFAULT.contains(&manager) => None,
            None if self.package.is_empty() => Some(&self.name),
            None => Some(&self.package),
        }
    }

    /// Command that exists after installing this tool with `manager`.
    pub fn command_from(&self, manager: &str) -> &str {
        match self.binaries.get(manager) {
            Some(binary) => binary,
            None if self.binary.is_empty() => &self.name,
            None => &self.binary,
        }
    }
}

/// The systems whose command names are told apart, because the same name can be another
/// program elsewhere (Windows has its own `convert`, which is not ImageMagick).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Linux,
    MacOs,
    Windows,
    Other,
}

impl System {
    pub fn current() -> Self {
        match std::env::consts::OS {
            "linux" => Self::Linux,
            "macos" => Self::MacOs,
            "windows" => Self::Windows,
            _ => Self::Other,
        }
    }
}

/// Where a package manager's packages run. A command name a manager installs is trusted as that
/// tool only on these systems: `fdfind` and `batcat` are Debian's names, MacPorts' `convert` is
/// ImageMagick 6, and neither says anything about another system's program of that name.
fn systems_of(manager: &str) -> &'static [System] {
    match manager {
        "apt" | "dnf" | "pacman" | "zypper" | "apk" => &[System::Linux],
        "brew" => &[System::MacOs, System::Linux],
        "port" => &[System::MacOs],
        "winget" | "scoop" | "choco" => &[System::Windows],
        _ => &[],
    }
}

impl ToolMetadata {
    /// The commands that run this tool on `system`, best first: its real command (`hx` for
    /// Helix), then the names its packages install there (`fdfind` on Debian).
    pub fn commands_on(&self, system: System) -> Vec<&str> {
        let real = if self.binary.is_empty() {
            &self.name
        } else {
            &self.binary
        };
        let mut managers: Vec<&String> = self
            .binaries
            .keys()
            .filter(|manager| systems_of(manager).contains(&system))
            .collect();
        // A map has no order, and the one that is found first is the one launched.
        managers.sort();

        let mut commands = vec![real.as_str()];
        for manager in managers {
            let command = self.binaries[manager].as_str();
            if !commands.contains(&command) {
                commands.push(command);
            }
        }
        commands
    }
}

/// A command that resolved on PATH.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundCommand {
    /// The name that was found: the saved command, or the real or alternate name of its tool.
    /// This is what to run.
    pub name: String,
    pub path: PathBuf,
}

/// A name to look up on PATH, as opposed to a path or a command with arguments.
fn is_bare_command(command: &str) -> bool {
    !command.is_empty()
        && !command
            .chars()
            .any(|c| c.is_whitespace() || c == '/' || c == '\\')
}

/// Which command, if any, runs `saved` on this machine: the saved command first, then the real
/// command of the built-in tool of that name, then the names that tool has on this system.
///
/// A saved path or a command with arguments, and a tool outside the database, are looked up as
/// they are and nothing else. This is the only place that decides it, so the menu, `add`,
/// launching and discovery cannot disagree.
pub fn find_command(saved: &str) -> Option<FoundCommand> {
    find_command_with(
        saved,
        System::current(),
        |name| which::which(name).ok(),
        lookup_tool,
    )
}

/// `find_command` with the PATH lookup, the system and the database supplied.
fn find_command_with(
    saved: &str,
    system: System,
    find_on_path: impl Fn(&str) -> Option<PathBuf>,
    tool_named: impl FnOnce(&str) -> Option<ToolMetadata>,
) -> Option<FoundCommand> {
    if let Some(path) = find_on_path(saved) {
        return Some(FoundCommand {
            name: saved.to_string(),
            path,
        });
    }
    if !is_bare_command(saved) {
        return None;
    }
    let tool = tool_named(saved)?;
    find_other_command(&tool, system, &find_on_path)
}

/// The first of a tool's other commands (the real one, then the per-system names) that is on
/// PATH. Its own name is left out: the caller has looked for it already.
fn find_other_command(
    tool: &ToolMetadata,
    system: System,
    find_on_path: &impl Fn(&str) -> Option<PathBuf>,
) -> Option<FoundCommand> {
    tool.commands_on(system)
        .into_iter()
        .filter(|command| *command != tool.name)
        .find_map(|command| {
            find_on_path(command).map(|path| FoundCommand {
                name: command.to_string(),
                path,
            })
        })
}

/// `find_command` for a tool already in hand (the discovery scan walks the whole database), so
/// the database is not searched for it again. Same order, same systems, same rules.
pub fn find_tool_command(tool: &ToolMetadata) -> Option<FoundCommand> {
    find_tool_command_with(tool, System::current(), |name| which::which(name).ok())
}

fn find_tool_command_with(
    tool: &ToolMetadata,
    system: System,
    find_on_path: impl Fn(&str) -> Option<PathBuf>,
) -> Option<FoundCommand> {
    if let Some(path) = find_on_path(&tool.name) {
        return Some(FoundCommand {
            name: tool.name.clone(),
            path,
        });
    }
    find_other_command(tool, system, &find_on_path)
}

/// `find_tool_command` for `system` against a made-up PATH of one folder.
#[cfg(test)]
pub(crate) fn find_tool_command_in(
    tool: &ToolMetadata,
    system: System,
    folder: &std::path::Path,
) -> Option<FoundCommand> {
    find_tool_command_with(tool, system, |name| {
        which::which_in(name, Some(folder), folder).ok()
    })
}

/// `find_command` for `system` against a made-up PATH of one folder, for tests that must not
/// look at the real one.
#[cfg(test)]
pub(crate) fn find_command_in(
    saved: &str,
    system: System,
    folder: &std::path::Path,
) -> Option<FoundCommand> {
    find_command_with(
        saved,
        system,
        |name| which::which_in(name, Some(folder), folder).ok(),
        lookup_tool,
    )
}

#[derive(Deserialize)]
struct ToolDatabase {
    tools: Vec<ToolMetadata>,
}

const DATABASE_JSON: &str = include_str!("../data/tools.json");

/// The database, read once: every menu entry that is missing from PATH asks for its tool, and
/// parsing the 134 entries each time was most of the startup time.
fn database() -> &'static [ToolMetadata] {
    static DATABASE: std::sync::OnceLock<Vec<ToolMetadata>> = std::sync::OnceLock::new();
    DATABASE.get_or_init(|| {
        serde_json::from_str::<ToolDatabase>(DATABASE_JSON)
            .map(|database| database.tools)
            .unwrap_or_default()
    })
}

pub fn lookup_tool(command: &str) -> Option<ToolMetadata> {
    database().iter().find(|tool| tool.name == command).cloned()
}

/// The built-in tool `command` is a name of on `system`: the tool called that, else the one that
/// command runs (`hx` is Helix).
pub fn tool_run_by(command: &str, system: System) -> Option<ToolMetadata> {
    lookup_tool(command).or_else(|| {
        database()
            .iter()
            .find(|tool| tool.commands_on(system).contains(&command))
            .cloned()
    })
}

pub fn get_all_tools() -> Vec<ToolMetadata> {
    database().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tool(name: &str) -> ToolMetadata {
        lookup_tool(name).unwrap_or_else(|| panic!("{name} is not in the built-in database"))
    }

    #[test]
    fn test_moc_and_imagemagick_are_listed_under_the_commands_they_install() {
        // The tool's name is not its command: MOC runs as `mocp`, ImageMagick 7 as `magick`.
        for manager in ["brew", "apt", "dnf", "pacman", "zypper", "apk", "winget"] {
            assert_eq!(tool("moc").command_from(manager), "mocp", "{manager}");
        }
        for manager in ["brew", "apt", "dnf", "zypper", "winget", "scoop", "choco"] {
            assert_eq!(
                tool("imagemagick").command_from(manager),
                "magick",
                "{manager}"
            );
        }
        // MacPorts still packages ImageMagick 6, which has no `magick`.
        assert_eq!(tool("imagemagick").command_from("port"), "convert");
    }

    /// A PATH made of the names given, found without touching the disk. Counts the lookups.
    struct Installed {
        names: Vec<&'static str>,
        lookups: std::cell::RefCell<Vec<String>>,
    }

    impl Installed {
        fn new(names: &[&'static str]) -> Self {
            Self {
                names: names.to_vec(),
                lookups: Default::default(),
            }
        }

        fn find(&self, saved: &str, system: System) -> Option<String> {
            let found = find_command_with(
                saved,
                system,
                |name| {
                    self.lookups.borrow_mut().push(name.to_string());
                    self.names
                        .contains(&name)
                        .then(|| PathBuf::from("/scratch").join(name))
                },
                lookup_tool,
            );
            found.map(|found| found.name)
        }

        fn lookups(&self) -> Vec<String> {
            self.lookups.borrow().clone()
        }
    }

    #[test]
    fn test_the_saved_command_wins_over_the_real_command_and_the_alternates() {
        let path = Installed::new(&["fd", "fdfind"]);
        assert_eq!(path.find("fd", System::Linux).as_deref(), Some("fd"));
        // Found at once: the database is not even read, and nothing else is looked up.
        assert_eq!(path.lookups(), ["fd"]);
    }

    #[test]
    fn test_the_real_command_comes_before_the_alternates() {
        let made_up = ToolMetadata {
            name: "widget".to_string(),
            binary: "wdg".to_string(),
            binaries: HashMap::from([("apt".to_string(), "widget-debian".to_string())]),
            ..ToolMetadata::default()
        };
        let find = |on_path: &[&str]| {
            let lookups = std::cell::RefCell::new(Vec::new());
            let found = find_command_with(
                "widget",
                System::Linux,
                |name| {
                    lookups.borrow_mut().push(name.to_string());
                    on_path.contains(&name).then(|| PathBuf::from(name))
                },
                |_| Some(made_up.clone()),
            );
            (found.map(|found| found.name), lookups.into_inner())
        };

        let (name, lookups) = find(&["widget-debian", "wdg"]);
        assert_eq!(name.as_deref(), Some("wdg"));
        assert_eq!(lookups, ["widget", "wdg"]);
        let (name, lookups) = find(&["widget-debian"]);
        assert_eq!(name.as_deref(), Some("widget-debian"));
        assert_eq!(lookups, ["widget", "wdg", "widget-debian"]);
        let (name, _) = find(&["widget", "wdg"]);
        assert_eq!(name.as_deref(), Some("widget"));
    }

    #[test]
    fn test_a_tool_is_found_under_its_real_command() {
        for (saved, command) in [
            ("helix", "hx"),
            ("kakoune", "kak"),
            ("nushell", "nu"),
            ("moc", "mocp"),
            ("imagemagick", "magick"),
        ] {
            for system in [System::Linux, System::MacOs, System::Windows] {
                let path = Installed::new(&[command]);
                assert_eq!(
                    path.find(saved, system).as_deref(),
                    Some(command),
                    "{saved} on {system:?}"
                );
            }
        }
    }

    #[test]
    fn test_debian_names_for_fd_and_bat_count_on_linux_only() {
        let path = Installed::new(&["fdfind", "batcat"]);
        assert_eq!(path.find("fd", System::Linux).as_deref(), Some("fdfind"));
        assert_eq!(path.find("bat", System::Linux).as_deref(), Some("batcat"));
        for system in [System::MacOs, System::Windows, System::Other] {
            assert_eq!(path.find("fd", system), None, "{system:?}");
            assert_eq!(path.find("bat", system), None, "{system:?}");
        }
    }

    #[test]
    fn test_convert_is_imagemagick_only_where_macports_installs_it() {
        // Windows has its own `convert` (a disk converter) and other systems may too.
        let path = Installed::new(&["convert"]);
        assert_eq!(
            path.find("imagemagick", System::MacOs).as_deref(),
            Some("convert")
        );
        for system in [System::Linux, System::Windows, System::Other] {
            assert_eq!(path.find("imagemagick", system), None, "{system:?}");
        }
    }

    #[test]
    fn test_only_the_systems_of_a_manager_trust_its_name_for_a_command() {
        let helix = tool("helix");
        // Arch and openSUSE install `helix`, and so does Scoop, which is Windows only.
        assert_eq!(helix.commands_on(System::Linux), ["hx", "helix"]);
        assert_eq!(helix.commands_on(System::Windows), ["hx", "helix"]);
        assert_eq!(helix.commands_on(System::MacOs), ["hx"]);
        assert_eq!(helix.commands_on(System::Other), ["hx"]);
        assert_eq!(tool("fd").commands_on(System::Linux), ["fd", "fdfind"]);
        assert_eq!(tool("fd").commands_on(System::MacOs), ["fd"]);
    }

    #[test]
    fn test_a_tool_in_hand_is_found_by_the_same_rules_without_looking_it_up_by_name() {
        let find = |tool_name: &str, on_path: &[&'static str], system| {
            let path = Installed::new(on_path);
            let found = find_tool_command_with(&tool(tool_name), system, |name| {
                path.lookups.borrow_mut().push(name.to_string());
                on_path
                    .contains(&name)
                    .then(|| PathBuf::from("/scratch").join(name))
            });
            (found.map(|found| found.name), path.lookups())
        };

        // Its own name first, and nothing more once found.
        assert_eq!(
            find("fd", &["fd", "fdfind"], System::Linux),
            (Some("fd".to_string()), vec!["fd".to_string()])
        );
        // The real command next: the name is not looked up twice when it is the real command.
        assert_eq!(
            find("helix", &["hx"], System::Linux),
            (
                Some("hx".to_string()),
                vec!["helix".to_string(), "hx".to_string()]
            )
        );
        assert_eq!(
            find("fd", &["fdfind"], System::Linux),
            (
                Some("fdfind".to_string()),
                vec!["fd".to_string(), "fdfind".to_string()]
            )
        );
        // Another system's name is not taken.
        assert_eq!(find("fd", &["fdfind"], System::MacOs).0, None);
    }

    #[test]
    fn test_a_tool_that_is_not_installed_is_not_found() {
        let path = Installed::new(&["unrelated"]);
        assert_eq!(path.find("helix", System::Linux), None);
        assert_eq!(path.lookups(), ["helix", "hx"]);
    }

    #[test]
    fn test_a_command_outside_the_database_is_looked_up_once_as_it_always_was() {
        let path = Installed::new(&[]);
        assert_eq!(path.find("standin-tool", System::Linux), None);
        assert_eq!(path.lookups(), ["standin-tool"]);
    }

    #[test]
    fn test_a_full_path_or_a_command_with_arguments_gets_no_alternates() {
        let path = Installed::new(&["hx", "fdfind"]);
        for saved in [
            "/usr/bin/helix",
            "./helix",
            "C:\\tools\\helix.exe",
            "helix --clean",
            "fd --hidden",
        ] {
            assert_eq!(path.find(saved, System::Linux), None, "{saved}");
        }
        assert_eq!(path.lookups().len(), 5, "one lookup each");
    }

    #[test]
    fn test_an_alternate_never_stands_in_for_a_tool_that_has_none() {
        // `convert` and `fdfind` are looked for only on behalf of the tools they belong to.
        let path = Installed::new(&["convert", "fdfind", "hx"]);
        assert_eq!(path.find("curl", System::MacOs), None);
        assert_eq!(path.find("hx", System::Linux).as_deref(), Some("hx"));
    }

    #[test]
    fn test_every_alternate_in_the_database_belongs_to_a_system() {
        for tool in get_all_tools() {
            for manager in tool.binaries.keys() {
                assert!(
                    !systems_of(manager).is_empty(),
                    "{}: no system for {manager}",
                    tool.name
                );
            }
        }
    }

    #[test]
    fn test_every_renamed_tool_says_what_its_command_is() {
        for (name, command) in [
            ("helix", "hx"),
            ("kakoune", "kak"),
            ("nushell", "nu"),
            ("moc", "mocp"),
            ("imagemagick", "magick"),
        ] {
            assert_eq!(tool(name).binary, command, "{name}");
        }
        assert_eq!(tool("fd").command_from("apt"), "fdfind");
        assert_eq!(tool("bat").command_from("apt"), "batcat");
    }
}
