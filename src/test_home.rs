//! Test support: run a test that saves the config in a copy of the test binary whose `HOME` is
//! an empty folder, so a unit test never writes the real menu.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Set in a copy of the test binary whose `HOME` is an empty folder; it holds that folder.
/// Only such a copy may resolve the real folders, and only inside that home.
pub(crate) const THROWAWAY_HOME: &str = "START_TUI_THROWAWAY_HOME";

/// Run `body` in a copy of this test binary whose `HOME` is an empty folder. Pressing the
/// keys saves the config (launching, theme, add, delete), and a unit test must never write
/// the real one. The copy proves where the config would go before it presses anything, and
/// the parent proves a config was written there.
pub(crate) fn in_throwaway_home(test: &str, body: fn()) {
    if let Some(home) = std::env::var_os(THROWAWAY_HOME) {
        let home = PathBuf::from(home);
        let config = crate::config::get_config_path().expect("config path");
        assert!(
            config.starts_with(&home),
            "{} is outside the throwaway home {}",
            config.display(),
            home.display()
        );
        body();
        return;
    }
    // One folder per test: tests run side by side.
    let label = test.replace("::", "-");
    let home = std::env::temp_dir().join(format!(
        "start-tui-throwaway-home-{}-{label}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let output = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env("HOME", &home)
        .env(THROWAWAY_HOME, &home)
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .expect("run the test binary");
    let report = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{report}");
    assert!(
        report.contains("1 passed"),
        "the test did not run: {report}"
    );
    assert!(
        holds_a_config(&home),
        "no config was written under {}",
        home.display()
    );
    let _ = std::fs::remove_dir_all(&home);
}

fn holds_a_config(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let path = entry.path();
            path.file_name().is_some_and(|name| name == "config.json") || holds_a_config(&path)
        })
    })
}

/// One run of a test in a copy of the test binary under a throwaway home, for tests that look
/// at what the copy printed and left in the home. The home is removed when this is dropped.
pub(crate) struct ThrowawayRun {
    pub output: std::process::Output,
    pub home: PathBuf,
}

impl Drop for ThrowawayRun {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

impl ThrowawayRun {
    pub fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.output.stdout).into_owned()
    }

    pub fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.output.stderr).into_owned()
    }

    /// The one file called `name` anywhere under the home, if there is one.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        find_file(&self.home, name)
    }
}

fn find_file(folder: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(folder).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if path.file_name().is_some_and(|found| found == name) {
            Some(path)
        } else {
            find_file(&path, name)
        }
    })
}

/// Run `test` in a copy of this test binary with an empty `HOME` and `extra_environment`, and
/// hand back what it printed and left behind. The copy's own pass or failure is for the caller
/// to judge.
pub(crate) fn run_in_throwaway_home(
    test: &str,
    extra_environment: &[(&str, &str)],
) -> ThrowawayRun {
    let label = test.replace("::", "-");
    let home = std::env::temp_dir().join(format!(
        "start-tui-throwaway-run-{}-{label}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let output = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env("HOME", &home)
        .env(THROWAWAY_HOME, &home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_STATE_HOME")
        .env_remove("XDG_CACHE_HOME")
        .envs(extra_environment.iter().copied())
        .output()
        .expect("run the test binary");
    ThrowawayRun { output, home }
}
