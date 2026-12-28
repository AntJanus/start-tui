//! Startup-time guardrail: times what the menu does from reading its config to its
//! first drawn frame, and fails when that passes `BUDGET`.
//!
//! Every sample is a fresh copy of this test binary, so nothing cached by an earlier
//! sample hides work that a real launch would do. Each copy gets a temporary home and
//! a fixed `PATH`, so the number does not depend on whose machine it runs on.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;

use crate::app::App;
use crate::data::{AppEntry, Category, LaunchRecord};

/// The startup promise in the README: under 200 ms.
const BUDGET: Duration = Duration::from_millis(200);
/// The fastest sample is judged: a busy machine only ever adds time.
const SAMPLES: usize = 7;
const APPS: usize = 60;
const CATEGORIES: usize = 6;
/// Empty folders searched ahead of the tools, as on a long real `PATH`.
const EMPTY_PATH_FOLDERS: usize = 12;

const TEST_NAME: &str = "startup_guard::startup_to_first_frame_stays_within_budget";
/// Set for the copies that do the measuring; holds their temporary home.
const PROBE_HOME: &str = "START_TUI_STARTUP_PROBE_HOME";
const RESULT_PREFIX: &str = "startup_nanos=";

#[test]
fn startup_to_first_frame_stays_within_budget() {
    if let Some(home) = std::env::var_os(PROBE_HOME) {
        measure_one_startup(Path::new(&home));
        return;
    }

    let fixture = Fixture::create();
    let mut samples: Vec<Duration> = (0..SAMPLES).map(|_| fixture.sample()).collect();
    samples.sort();
    let report = format!(
        "startup to first frame: fastest {:?}, median {:?}, slowest {:?} over {SAMPLES} runs (limit {BUDGET:?})",
        samples[0],
        samples[SAMPLES / 2],
        samples[SAMPLES - 1],
    );
    println!("{report}");
    assert!(samples[0] <= BUDGET, "startup is too slow: {report}");
}

/// Runs in a copy of the test binary: one launch up to the first frame.
fn measure_one_startup(home: &Path) {
    // App::load writes a starter config when it finds none: never on a real home.
    assert_eq!(
        std::env::var_os("HOME").as_deref(),
        Some(home.as_os_str()),
        "the startup probe needs its temporary HOME"
    );

    let started = Instant::now();
    let mut app = App::load();
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).expect("test terminal");
    app.refresh_preview();
    terminal
        .draw(|frame| crate::ui::render(frame, &mut app))
        .expect("first frame");
    let elapsed = started.elapsed();

    // A fixture that fails to load would make a very fast, meaningless sample.
    assert_eq!(app.config_error, None);
    assert_eq!(app.all_apps.len(), APPS);
    let screen: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    assert!(screen.contains("tool-00"), "no apps on screen: {screen}");

    println!("{RESULT_PREFIX}{}", elapsed.as_nanos());
}

/// A temporary home holding a filled-in config and stand-ins for its tools.
struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn create() -> Self {
        let root =
            std::env::temp_dir().join(format!("start-tui-startup-guard-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let fixture = Self { root };

        let tools = fixture.root.join("bin");
        fs::create_dir_all(&tools).expect("tool folder");
        for folder in fixture.path_folders() {
            fs::create_dir_all(folder).expect("PATH folder");
        }

        let categories: Vec<Category> = (0..CATEGORIES)
            .map(|index| Category {
                name: format!("Category {index}"),
            })
            .collect();
        let apps: Vec<AppEntry> = (0..APPS)
            .map(|index| AppEntry {
                name: format!("tool-{index:02}"),
                executable: format!("tool-{index:02}"),
                category: categories[index % CATEGORIES].name.clone(),
                description: "A stand-in tool".to_string(),
                ascii_art: String::new(),
                args: Vec::new(),
                is_available: true,
                run_as: None,
            })
            .collect();
        // Every other tool is installed, so both lookups that hit and miss are timed.
        for entry in apps.iter().step_by(2) {
            let tool = tools.join(&entry.executable);
            fs::write(&tool, "#!/bin/sh\n").expect("stand-in tool");
            fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).expect("executable bit");
        }
        let history: HashMap<String, LaunchRecord> = apps
            .iter()
            .take(12)
            .map(|entry| {
                let record = LaunchRecord {
                    last_launched: 1_800_000_000,
                    launch_count: 3,
                };
                (entry.name.clone(), record)
            })
            .collect();

        crate::config::save_config_to_path(
            &fixture.root.join(".config/start-tui/config.json"),
            &categories,
            &apps,
            &history,
            "default",
        )
        .expect("fixture config");
        fixture
    }

    fn path_folders(&self) -> Vec<PathBuf> {
        (0..EMPTY_PATH_FOLDERS)
            .map(|index| self.root.join(format!("empty-{index}")))
            .chain([self.root.join("bin")])
            .collect()
    }

    fn sample(&self) -> Duration {
        let output = Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", TEST_NAME, "--nocapture"])
            .env(PROBE_HOME, &self.root)
            .env(crate::test_home::THROWAWAY_HOME, &self.root)
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join(".config"))
            .env(
                "PATH",
                std::env::join_paths(self.path_folders()).expect("fixture PATH"),
            )
            .output()
            .expect("startup probe");
        let stdout = String::from_utf8_lossy(&output.stdout);
        // A wrong TEST_NAME runs no test and still exits 0, so require the result.
        let nanos = stdout
            .split_once(RESULT_PREFIX)
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .and_then(|nanos| nanos.parse().ok());
        match nanos {
            Some(nanos) if output.status.success() => Duration::from_nanos(nanos),
            _ => panic!(
                "startup probe failed ({}):\n{stdout}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
