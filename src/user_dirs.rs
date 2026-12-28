//! The user's home, config, state and cache folders: the one place the program asks where it
//! keeps files. In a unit test build the answer is a scratch folder of the test's own, so a
//! test can never open or create the real menu, crash report, debug log or shell history.

use std::path::PathBuf;

#[cfg(not(test))]
pub(crate) fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

#[cfg(not(test))]
pub(crate) fn config_dir() -> Option<PathBuf> {
    dirs::config_dir()
}

#[cfg(not(test))]
pub(crate) fn state_dir() -> Option<PathBuf> {
    dirs::state_dir()
}

#[cfg(not(test))]
pub(crate) fn cache_dir() -> Option<PathBuf> {
    dirs::cache_dir()
}

#[cfg(test)]
pub(crate) fn home_dir() -> Option<PathBuf> {
    in_test(dirs::home_dir, "")
}

#[cfg(test)]
pub(crate) fn config_dir() -> Option<PathBuf> {
    in_test(dirs::config_dir, ".config")
}

#[cfg(test)]
pub(crate) fn state_dir() -> Option<PathBuf> {
    in_test(dirs::state_dir, ".local/state")
}

#[cfg(test)]
pub(crate) fn cache_dir() -> Option<PathBuf> {
    in_test(dirs::cache_dir, ".cache")
}

/// What a folder question gets inside a test. A copy of the test binary started by
/// `test_home::in_throwaway_home` (it sets the marker and an empty `HOME`) gets the real
/// answer, checked to lie inside that empty home; every other test gets a folder inside its own
/// scratch home. Nothing in a test build ever returns a folder of the person running it.
#[cfg(test)]
fn in_test(real: fn() -> Option<PathBuf>, scratch_folder: &str) -> Option<PathBuf> {
    match std::env::var_os(crate::test_home::THROWAWAY_HOME) {
        // Windows asks the system for these folders and ignores `HOME`, so no copy can be sent
        // elsewhere: there the real folders are never asked for at all.
        Some(throwaway_home) if cfg!(windows) => {
            Some(PathBuf::from(throwaway_home).join(scratch_folder))
        }
        Some(throwaway_home) => {
            let found = real()?;
            assert!(
                found.starts_with(&throwaway_home),
                "{} is outside the throwaway home {}: a test reached a folder of the person running it",
                found.display(),
                PathBuf::from(throwaway_home).display()
            );
            Some(found)
        }
        None => Some(SCRATCH_HOME.with(|scratch| scratch.0.join(scratch_folder))),
    }
}

/// A home folder of this test's own, removed when the test's thread ends.
#[cfg(test)]
struct ScratchHome(PathBuf);

#[cfg(test)]
thread_local! {
    static SCRATCH_HOME: ScratchHome = ScratchHome::create();
}

#[cfg(test)]
impl ScratchHome {
    fn create() -> Self {
        let thread = std::thread::current();
        let label: String = thread
            .name()
            .unwrap_or("unnamed")
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() {
                    character
                } else {
                    '-'
                }
            })
            .take(60)
            .collect();
        let folder = std::env::temp_dir().join(format!(
            "start-tui-scratch-home-{}-{:?}-{label}",
            std::process::id(),
            thread.id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("create the test's scratch home");
        Self(folder)
    }
}

#[cfg(test)]
impl Drop for ScratchHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_every_folder_in_a_unit_test_lies_inside_its_own_scratch_home() {
        let home = home_dir().unwrap();
        assert!(home.starts_with(std::env::temp_dir()), "{}", home.display());
        assert!(
            home.exists(),
            "the scratch home is made when first asked for"
        );
        for folder in [config_dir(), state_dir(), cache_dir()] {
            let folder = folder.unwrap();
            assert!(folder.starts_with(&home), "{}", folder.display());
            assert_ne!(folder, home);
        }
    }

    #[test]
    fn test_the_config_path_is_inside_the_scratch_home() {
        let path = crate::config::get_config_path().unwrap();
        assert!(path.starts_with(home_dir().unwrap()), "{}", path.display());
        assert!(!path.exists(), "a new scratch home holds no menu");
    }

    #[test]
    fn test_the_crash_report_and_the_history_are_inside_the_scratch_home_too() {
        let home = home_dir().unwrap();
        let report = crate::diagnostics::crash_log_path().unwrap();
        assert!(report.starts_with(&home), "{}", report.display());
        // Nothing to read: the history of the person running the test is out of reach.
        let counts = crate::shell_history::command_use(&["ls".to_string(), "git".to_string()]);
        assert!(counts.is_empty(), "{counts:?}");
    }

    #[test]
    fn test_each_test_thread_gets_a_different_home_that_goes_when_the_thread_ends() {
        let mine = home_dir().unwrap();
        let theirs = std::thread::spawn(|| {
            let home = home_dir().unwrap();
            assert!(home.exists());
            home
        })
        .join()
        .unwrap();
        assert_ne!(mine, theirs);
        assert!(!theirs.exists(), "{} was left behind", theirs.display());
    }

    #[test]
    fn test_a_first_run_in_a_unit_test_saves_its_menu_in_the_scratch_home_only() {
        let _ = crate::app::App::load();
        let saved = crate::config::get_config_path().unwrap();
        assert!(
            saved.starts_with(home_dir().unwrap()),
            "{}",
            saved.display()
        );
        assert!(saved.exists(), "the first run saved its starter menu there");
    }

    // Not on Windows, where a test build never asks for a real folder (see `in_test`).
    #[cfg(unix)]
    #[test]
    fn test_a_folder_outside_the_throwaway_home_is_refused_loudly() {
        // A copy of this test binary that claims a throwaway home but resolves the real one.
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "user_dirs::tests::test_the_config_path_is_inside_the_scratch_home",
                "--nocapture",
            ])
            .env(crate::test_home::THROWAWAY_HOME, "/start-tui-not-the-home")
            .output()
            .unwrap();
        let report = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{report}");
        assert!(report.contains("outside the throwaway home"), "{report}");
    }
}
