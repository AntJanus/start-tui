fn default_available() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct LaunchRecord {
    pub last_launched: u64, // Unix timestamp (seconds)
    pub launch_count: u32,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Category {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct AppEntry {
    pub name: String,
    pub executable: String,
    pub category: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub ascii_art: String,
    /// Extra arguments appended to the command when launching this tool.
    /// Example: `["--clean"]` for `nvim --clean`.
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(skip, default = "default_available")]
    pub is_available: bool,
    /// The command to run when `executable` itself is not on PATH but the tool is there under
    /// another name (`fdfind` for `fd`). Found at load and never saved, so the menu file keeps
    /// what the user or `add` wrote.
    #[serde(skip)]
    pub run_as: Option<String>,
}

impl AppEntry {
    /// Decide whether this tool is installed and under which name (see `find_command`).
    pub fn locate(&mut self) {
        self.locate_with(crate::database::find_command);
    }

    fn locate_with(&mut self, find: impl Fn(&str) -> Option<crate::database::FoundCommand>) {
        let found = find(&self.executable);
        self.is_available = found.is_some();
        self.run_as = found
            .map(|found| found.name)
            .filter(|name| *name != self.executable);
    }

    /// What to run, and to read the version and help of: the name it was found under.
    pub fn command(&self) -> &str {
        self.run_as.as_deref().unwrap_or(&self.executable)
    }

    /// True when `command` is this entry's name or its executable.
    ///
    /// The menu saves the typed command as the name and the full path as the executable, so a
    /// command typed in a shell has to be compared with both.
    pub(crate) fn answers_to(&self, command: &str) -> bool {
        self.name == command || self.executable == command
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{System, find_command_in};
    use std::path::{Path, PathBuf};

    fn entry(name: &str, executable: &str) -> AppEntry {
        AppEntry {
            name: name.to_string(),
            executable: executable.to_string(),
            category: "Test".to_string(),
            description: String::new(),
            ascii_art: String::new(),
            args: Vec::new(),
            is_available: false,
            run_as: None,
        }
    }

    #[test]
    fn test_run_as_is_never_saved() {
        let mut saved = entry("helix", "helix");
        saved.run_as = Some("hx".to_string());
        let json = serde_json::to_value(&saved).unwrap();
        assert!(json.get("run_as").is_none(), "{json}");
        assert!(json.get("is_available").is_none(), "{json}");
        let loaded: AppEntry = serde_json::from_value(json).unwrap();
        assert_eq!(loaded.run_as, None);
        assert_eq!(loaded.executable, "helix");
    }

    #[test]
    fn test_command_is_the_executable_unless_it_was_found_under_another_name() {
        let mut tool = entry("helix", "helix");
        assert_eq!(tool.command(), "helix");
        tool.run_as = Some("hx".to_string());
        assert_eq!(tool.command(), "hx");
        assert_eq!(tool.executable, "helix");
    }

    #[cfg(unix)]
    mod on_a_made_up_path {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        /// A folder of stand-in programs, the only PATH these tests look at.
        fn folder_with(label: &str, programs: &[&str]) -> PathBuf {
            let folder = std::env::temp_dir()
                .join(format!("start-tui-renamed-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            for program in programs {
                let path = folder.join(program);
                std::fs::write(&path, "#!/bin/sh\n").unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            folder.canonicalize().unwrap()
        }

        fn located(system: System, folder: &Path, saved: &str) -> AppEntry {
            let mut tool = entry("saved", saved);
            tool.locate_with(|command| find_command_in(command, system, folder));
            tool
        }

        #[test]
        fn test_a_tool_saved_under_its_name_is_available_when_only_its_command_exists() {
            let folder = folder_with("hx", &["hx", "kak", "nu", "mocp", "magick"]);
            for (saved, command) in [
                ("helix", "hx"),
                ("kakoune", "kak"),
                ("nushell", "nu"),
                ("moc", "mocp"),
                ("imagemagick", "magick"),
            ] {
                let tool = located(System::Linux, &folder, saved);
                assert!(tool.is_available, "{saved}");
                assert_eq!(tool.run_as.as_deref(), Some(command), "{saved}");
                assert_eq!(tool.command(), command);
                assert_eq!(tool.executable, saved, "the saved name is left alone");
            }
            std::fs::remove_dir_all(folder).unwrap();
        }

        #[test]
        fn test_debian_names_are_found_on_linux_and_not_elsewhere() {
            let folder = folder_with("debian", &["fdfind", "batcat"]);
            for (saved, command) in [("fd", "fdfind"), ("bat", "batcat")] {
                let tool = located(System::Linux, &folder, saved);
                assert!(tool.is_available, "{saved}");
                assert_eq!(tool.command(), command);
                for system in [System::MacOs, System::Windows, System::Other] {
                    let tool = located(system, &folder, saved);
                    assert!(!tool.is_available, "{saved} on {system:?}");
                    assert_eq!(tool.run_as, None);
                }
            }
            std::fs::remove_dir_all(folder).unwrap();
        }

        #[test]
        fn test_a_program_that_only_shares_a_name_is_not_the_tool() {
            // `convert` is not ImageMagick on Windows or Linux, and `hx` is not `fd`.
            let folder = folder_with("clash", &["convert", "hx", "nu"]);
            for system in [System::Linux, System::Windows] {
                assert!(!located(system, &folder, "imagemagick").is_available);
            }
            assert!(!located(System::Linux, &folder, "fd").is_available);
            assert!(!located(System::Linux, &folder, "curl").is_available);
            std::fs::remove_dir_all(folder).unwrap();
        }

        #[test]
        fn test_a_tool_found_under_its_saved_name_runs_as_that_name() {
            let folder = folder_with("same", &["fd", "fdfind", "standin-tool"]);
            for saved in ["fd", "standin-tool"] {
                let tool = located(System::Linux, &folder, saved);
                assert!(tool.is_available, "{saved}");
                assert_eq!(tool.run_as, None, "{saved}");
            }
            std::fs::remove_dir_all(folder).unwrap();
        }

        #[test]
        fn test_a_saved_path_or_arguments_behave_as_they_always_did() {
            let folder = folder_with("paths", &["hx", "fdfind", "standin-tool"]);
            let here = |program: &str| folder.join(program).to_string_lossy().to_string();

            // A path that exists is available as it is.
            let tool = located(System::Linux, &folder, &here("standin-tool"));
            assert!(tool.is_available);
            assert_eq!(tool.run_as, None);
            // A path to a program that is not there does not become another program.
            for saved in [here("helix"), here("fd"), "/nonexistent/helix".to_string()] {
                let tool = located(System::Linux, &folder, &saved);
                assert!(!tool.is_available, "{saved}");
                assert_eq!(tool.run_as, None, "{saved}");
            }
            // Arguments are not part of a command name.
            for saved in ["helix --clean", "fd --hidden", "hx --clean"] {
                assert!(
                    !located(System::Linux, &folder, saved).is_available,
                    "{saved}"
                );
            }
            std::fs::remove_dir_all(folder).unwrap();
        }
    }
}
