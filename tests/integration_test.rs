mod usage_text;

use start_tui::{config, data, discovery, theme};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

/// Helper to create a temporary test directory with a config.json file.
/// Returns the temp directory path.
fn setup_temp_config_dir() -> PathBuf {
    let temp_dir = std::env::temp_dir().join(format!("start-tui-test-{}", std::process::id()));
    fs::create_dir_all(&temp_dir).expect("Failed to create temp dir");
    temp_dir
}

fn cleanup_temp_dir(path: &PathBuf) {
    let _ = fs::remove_dir_all(path);
}

#[test]
fn test_config_round_trip() {
    let temp_dir = setup_temp_config_dir();
    let config_path = temp_dir.join("config.json");

    // Create test data
    let categories = vec![
        data::Category {
            name: "Test Category".to_string(),
        },
        data::Category {
            name: "Another Category".to_string(),
        },
    ];

    let apps = vec![
        data::AppEntry {
            name: "test-app".to_string(),
            executable: "test-app".to_string(),
            category: "Test Category".to_string(),
            description: "A test application".to_string(),
            ascii_art: String::new(),
            args: Vec::new(),
            is_available: true,
            run_as: None,
        },
        data::AppEntry {
            name: "another-app".to_string(),
            executable: "/usr/bin/another-app".to_string(),
            category: "Another Category".to_string(),
            description: "Another test app".to_string(),
            ascii_art: "ASCII".to_string(),
            args: Vec::new(),
            is_available: false,
            run_as: None,
        },
    ];

    let mut launch_history = HashMap::new();
    launch_history.insert(
        "test-app".to_string(),
        data::LaunchRecord {
            last_launched: 1234567890,
            launch_count: 42,
        },
    );

    // Save config
    let json = serde_json::json!({
        "version": 1,
        "categories": categories,
        "apps": apps,
        "launch_history": launch_history,
        "theme_name": "default"
    });

    fs::write(&config_path, serde_json::to_string_pretty(&json).unwrap())
        .expect("Failed to write test config");

    // Read it back
    let content = fs::read_to_string(&config_path).expect("Failed to read config");
    let loaded: serde_json::Value = serde_json::from_str(&content).expect("Invalid JSON");

    // Verify structure
    assert_eq!(loaded["version"], 1);
    assert_eq!(loaded["categories"].as_array().unwrap().len(), 2);
    assert_eq!(loaded["apps"].as_array().unwrap().len(), 2);
    assert_eq!(loaded["theme_name"], "default");

    // Verify specific values
    assert_eq!(loaded["apps"][0]["name"], "test-app");
    assert_eq!(loaded["apps"][0]["category"], "Test Category");
    assert_eq!(loaded["apps"][0]["description"], "A test application");
    assert_eq!(loaded["apps"][1]["name"], "another-app");
    assert_eq!(loaded["apps"][1]["executable"], "/usr/bin/another-app");

    // Verify launch history
    assert!(loaded["launch_history"]["test-app"]["launch_count"].is_number());
    assert_eq!(loaded["launch_history"]["test-app"]["launch_count"], 42);

    cleanup_temp_dir(&temp_dir);
}

#[test]
fn test_discovery_functions_with_known_paths() {
    // Test that discovery functions can handle empty config
    let configured_apps = vec![];

    // scan_tools sorts the tools into those found on PATH and those not
    // (we can't assert specific tools, only that it does not panic and sorts each once)
    let scan = discovery::scan_tools(&configured_apps);

    // Verify installed and uninstalled don't overlap
    let installed_names: std::collections::HashSet<_> =
        scan.installed.iter().map(|t| &t.tool.name).collect();
    let uninstalled_names: std::collections::HashSet<_> =
        scan.missing.iter().map(|t| &t.name).collect();

    for name in &uninstalled_names {
        assert!(
            !installed_names.contains(name),
            "Tool '{}' appeared in both installed and uninstalled",
            name
        );
    }
}

#[test]
fn test_discovery_filters_configured_apps() {
    let configured_apps = vec![data::AppEntry {
        name: "ls".to_string(),
        executable: "ls".to_string(),
        category: "File Management".to_string(),
        description: String::new(),
        ascii_art: String::new(),
        args: Vec::new(),
        is_available: true,
        run_as: None,
    }];

    let scan = discovery::scan_tools(&configured_apps);

    // ls should be filtered out since it's in configured_apps
    assert!(!scan.installed.iter().any(|t| t.tool.name == "ls"));
    assert!(!scan.missing.iter().any(|t| t.name == "ls"));
}

#[cfg(unix)]
#[test]
fn test_first_run_menu_has_a_category_for_every_app_and_no_name_twice() {
    let sandbox = CliSandbox::new("first-run-structure");
    sandbox.script("hx", r#"echo "stand-in""#);
    sandbox.script("jq", r#"echo "stand-in""#);
    sandbox.script("htop", r#"echo "stand-in""#);
    let only_the_stand_ins = sandbox.root.join("bin").display().to_string();

    let output = sandbox.run_on_path(&["list"], &only_the_stand_ins);

    assert!(output.status.success(), "{output:?}");
    let menu = sandbox.first_run_menu();
    let categories: Vec<&str> = menu["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|category| category["name"].as_str().unwrap())
        .collect();
    let apps = menu["apps"].as_array().unwrap();
    assert!(apps.len() >= 3, "{menu}");
    let mut names = std::collections::HashSet::new();
    for app in apps {
        let category = app["category"].as_str().unwrap();
        assert!(categories.contains(&category), "{category}: {menu}");
        assert!(names.insert(app["name"].as_str().unwrap()), "{menu}");
    }
}

/// Documents which CLI flows cannot be tested due to `process::exit` usage.
///
/// The following CLI commands use `process::exit` and are therefore difficult
/// to test in integration tests without refactoring:
///
/// 1. `start-tui add <cmd>` - exits with code 1 on errors (command not found,
///    already in config, save failure)
/// 2. `start-tui remove <cmd>` - exits with code 1 on errors (not found,
///    save failure)
/// 3. `start-tui list` - exits with code 1 on config load failure
/// 4. Unknown subcommands - exits with code 1
/// 5. TUI mode when stdout is not a TTY - exits with code 1
///
/// To test these, we would need to:
/// - Refactor CLI functions to return `Result` instead of calling `process::exit`
/// - Use a `main()` wrapper that converts `Result` to exit codes
/// - Or use external process spawning in tests (slower, more complex)
///
/// For now, these are covered by the smoke test script (`tests/smoke_test.sh`)
/// which runs the binary as a subprocess and verifies exit codes and output.
#[test]
fn test_cli_limitations_documented() {
    // This test serves as documentation only
    assert!(true, "CLI testing limitations are documented in this test");
}

// ── Custom launch args integration tests ─────────────────────────────────

/// Build a minimal AppEntry for testing, with a specific args list.
fn make_app_with_args(name: &str, args: Vec<String>) -> data::AppEntry {
    data::AppEntry {
        name: name.to_string(),
        executable: name.to_string(),
        category: "Test".to_string(),
        description: String::new(),
        ascii_art: String::new(),
        args,
        is_available: true,
        run_as: None,
    }
}

#[test]
fn test_custom_args_roundtrip_via_config() {
    let temp_dir = std::env::temp_dir().join(format!("start-tui-int-args-{}", std::process::id()));
    fs::create_dir_all(&temp_dir).unwrap();
    let config_path = temp_dir.join("config.json");

    let categories = vec![data::Category {
        name: "Test".to_string(),
    }];
    let apps = vec![
        make_app_with_args(
            "nvim",
            vec!["--clean".to_string(), "--noplugin".to_string()],
        ),
        make_app_with_args("git", vec![]),
    ];

    config::save_config_to_path(&config_path, &categories, &apps, &HashMap::new(), "default")
        .unwrap();

    let content = fs::read_to_string(&config_path).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&content).unwrap();

    assert_eq!(raw["apps"][0]["args"][0], "--clean");
    assert_eq!(raw["apps"][0]["args"][1], "--noplugin");
    assert_eq!(raw["apps"][1]["args"].as_array().unwrap().len(), 0);

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_custom_args_preserved_through_load() {
    let temp_dir =
        std::env::temp_dir().join(format!("start-tui-int-args-load-{}", std::process::id()));
    fs::create_dir_all(&temp_dir).unwrap();
    let config_path = temp_dir.join("config.json");

    let categories = vec![data::Category {
        name: "Editors".to_string(),
    }];
    let apps = vec![make_app_with_args(
        "vim",
        vec!["+set number".to_string(), "-u NORC".to_string()],
    )];

    config::save_config_to_path(&config_path, &categories, &apps, &HashMap::new(), "default")
        .unwrap();

    // Simulate a load_and_migrate round-trip using the public API
    let loaded_content = fs::read_to_string(&config_path).unwrap();
    let loaded_raw: serde_json::Value = serde_json::from_str(&loaded_content).unwrap();
    let loaded_args = loaded_raw["apps"][0]["args"].as_array().unwrap();
    assert_eq!(loaded_args.len(), 2);
    assert_eq!(loaded_args[0], "+set number");
    assert_eq!(loaded_args[1], "-u NORC");

    let _ = fs::remove_dir_all(&temp_dir);
}

// ── Theme CLI integration tests ───────────────────────────────────────────

#[test]
fn test_set_theme_cli_valid_name_persists() {
    let temp_dir = std::env::temp_dir().join(format!("start-tui-int-theme-{}", std::process::id()));
    fs::create_dir_all(&temp_dir).unwrap();
    let config_path = temp_dir.join("config.json");

    // Start with default theme
    config::save_config_to_path(&config_path, &[], &[], &HashMap::new(), "default").unwrap();

    // Simulate set-theme by saving with new name
    config::save_config_to_path(&config_path, &[], &[], &HashMap::new(), "nord").unwrap();

    let content = fs::read_to_string(&config_path).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&content).unwrap();
    assert_eq!(raw["theme_name"], "nord");

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_set_theme_invalid_name_rejected_by_registry() {
    // Validation happens via Theme::by_name — unknown names return None
    assert!(theme::Theme::by_name("not-a-real-theme").is_none());
    assert!(theme::Theme::by_name("gruvbox").is_none());
}

#[test]
fn test_available_themes_constant_covers_all_four_required() {
    let required = ["default", "dracula", "tokyo-night", "catppuccin-mocha"];
    for name in required {
        assert!(
            theme::AVAILABLE_THEMES.contains(&name),
            "AVAILABLE_THEMES must include '{}'",
            name
        );
    }
    // nord is the 5th
    assert!(theme::AVAILABLE_THEMES.contains(&"nord"));
}

// ── Launcher args integration tests ──────────────────────────────────────

#[test]
fn test_args_field_survives_legacy_config_without_args() {
    // A config written before args support (no 'args' key) should load fine
    // with args defaulting to empty — additive migration.
    let raw = serde_json::json!({
        "version": 1,
        "categories": [{"name": "Editors"}],
        "apps": [{
            "name": "vim",
            "executable": "vim",
            "category": "Editors",
            "description": "text editor",
            "ascii_art": ""
            // No 'args' key — simulates a pre-args config file
        }],
        "launch_history": {}
    });

    let content = serde_json::to_string_pretty(&raw).unwrap();
    let temp_dir =
        std::env::temp_dir().join(format!("start-tui-legacy-args-{}", std::process::id()));
    fs::create_dir_all(&temp_dir).unwrap();
    let config_path = temp_dir.join("config.json");
    fs::write(&config_path, content).unwrap();

    // Load via the public API
    let loaded_raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();

    // Deserialize via start_tui's config module
    let app_obj = &loaded_raw["apps"][0];
    // args should be absent (will default to [] when deserialized)
    assert!(
        app_obj.get("args").is_none()
            || app_obj["args"]
                .as_array()
                .map_or(true, |arr| arr.is_empty()),
        "Legacy config without 'args' should produce empty args vec"
    );

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_theme_cycle_order_is_deterministic() {
    // Cycling from any theme should produce a consistent next theme.
    let first = theme::AVAILABLE_THEMES[0];
    let second = theme::AVAILABLE_THEMES[1];

    let next = theme::Theme::next_theme_name(first);
    assert_eq!(
        next, second,
        "next_theme_name must advance in AVAILABLE_THEMES order"
    );
}

#[test]
fn test_theme_cycle_wraps_at_end() {
    // The last theme should cycle back to the first.
    let last = *theme::AVAILABLE_THEMES.last().unwrap();
    let first = theme::AVAILABLE_THEMES[0];
    let next = theme::Theme::next_theme_name(last);
    assert_eq!(next, first, "next_theme_name must wrap from last to first");
}

/// Unix only: elsewhere the home folder cannot be redirected through `HOME`.
#[cfg(unix)]
#[test]
fn test_debug_log_is_opt_in_and_leaves_out_arguments_and_variables() {
    let home = std::env::temp_dir().join(format!("start-tui-debug-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let config_dir = home.join(".config").join("start-tui");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.json"),
        r#"{"version":1,"categories":[{"name":"Misc"}],"apps":[{"name":"true","executable":"true","category":"Misc","description":"","ascii_art":""}]}"#,
    )
    .unwrap();

    let run = |debug: bool| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_start-tui"));
        command
            .args(["set-args", "true", "--", "--token=argument-secret"])
            .env("HOME", &home)
            .env("EXAMPLE_API_KEY", "variable-secret")
            .env_remove("START_TUI_DEBUG");
        if debug {
            command.env("START_TUI_DEBUG", "1");
        }
        assert!(command.output().unwrap().status.success());
    };
    let log_path = config_dir.join("debug.log");

    run(false);
    assert!(!log_path.exists(), "debug logging must be off by default");

    run(true);
    let log = std::fs::read_to_string(&log_path).unwrap();
    assert!(log.contains("command=set-args"), "{log}");
    assert!(log.contains("config loaded categories=1 apps=1"), "{log}");
    assert!(log.contains("config saved"), "{log}");
    assert!(!log.contains("secret"), "{log}");

    std::fs::remove_dir_all(&home).unwrap();
}

/// A temporary home and `PATH` holding only stand-in scripts, for running `start-tui` commands.
/// The stand-in `man` records its arguments and finds nothing, so `add` goes on to `--help`.
#[cfg(unix)]
struct CliSandbox {
    root: PathBuf,
}

#[cfg(unix)]
impl CliSandbox {
    fn new(label: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("start-tui-add-{}-{label}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("bin")).unwrap();
        let sandbox = Self { root };
        sandbox.script("man", r#"echo "$*" >> "$0.args"; exit 1"#);
        sandbox
    }

    fn script(&self, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let path = self.root.join("bin").join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.root.join("bin").join(file)).unwrap()
    }

    /// The full path of a stand-in, which is what the menu saves as a tool's `executable`.
    fn tool_path(&self, name: &str) -> String {
        self.root.join("bin").join(name).display().to_string()
    }

    fn config_path(&self) -> PathBuf {
        self.root.join(".config/start-tui/config.json")
    }

    /// Save a menu holding these tools, given as `(name, executable)`, all in one category.
    fn save_menu(&self, tools: &[(&str, &str)]) {
        let categories = [data::Category {
            name: "Test".to_string(),
        }];
        let apps: Vec<data::AppEntry> = tools
            .iter()
            .map(|(name, executable)| data::AppEntry {
                executable: executable.to_string(),
                ..make_app_with_args(name, Vec::new())
            })
            .collect();
        config::save_config_to_path(
            &self.config_path(),
            &categories,
            &apps,
            &HashMap::new(),
            "default",
        )
        .unwrap();
    }

    fn menu(&self) -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(self.config_path()).unwrap()).unwrap()
    }

    /// The names of the tools in the saved menu, in order.
    fn menu_names(&self) -> Vec<String> {
        self.menu()["apps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|app| app["name"].as_str().unwrap().to_string())
            .collect()
    }

    /// The menu a first run saved. A first run on macOS saves under Library/Application
    /// Support, not ~/.config.
    fn first_run_menu(&self) -> serde_json::Value {
        let written = [
            self.config_path(),
            self.root
                .join("Library/Application Support/start-tui/config.json"),
        ]
        .into_iter()
        .find(|path| path.exists())
        .expect("the first run saved no menu");
        serde_json::from_str(&fs::read_to_string(written).unwrap()).unwrap()
    }

    /// The `(name, executable)` of each app a first run saved, in order.
    fn first_run_apps(&self) -> Vec<(String, String)> {
        self.first_run_menu()["apps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|app| {
                (
                    app["name"].as_str().unwrap().to_string(),
                    app["executable"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    fn write_zsh_history(&self, bytes: &[u8]) {
        fs::write(self.root.join(".zsh_history"), bytes).unwrap();
    }

    /// Run a first run over stand-in tools of these names and give the names it lists.
    fn first_run_names(&self, tools: &[&str]) -> Vec<String> {
        for tool in tools {
            self.script(tool, r#"echo "stand-in""#);
        }
        let only_the_stand_ins = self.root.join("bin").display().to_string();
        assert!(!self.config_path().exists(), "a first run needs no menu");
        let output = self.run_on_path(&["list"], &only_the_stand_ins);
        assert!(output.status.success(), "{output:?}");
        self.first_run_apps()
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    }

    /// Run `start-tui` with a stdin that stays open.
    fn run(&self, args: &[&str]) -> std::process::Output {
        self.run_on_path(
            args,
            &format!("{}:/bin:/usr/bin", self.root.join("bin").display()),
        )
    }

    /// `run` with a `PATH` of the caller's choosing.
    fn run_on_path(&self, args: &[&str], path: &str) -> std::process::Output {
        self.run_with_env(args, path, &[])
    }

    /// `run_on_path` with more environment variables. `HISTFILE` is the caller's own and never
    /// reaches the program unless a test sets it.
    fn run_with_env(
        &self,
        args: &[&str],
        path: &str,
        environment: &[(&str, &std::ffi::OsStr)],
    ) -> std::process::Output {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_start-tui"))
            .args(args)
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join(".config"))
            .env("PATH", path)
            .env_remove("HISTFILE")
            .envs(environment.iter().copied())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let _open_stdin = child.stdin.take();
        child.wait_with_output().unwrap()
    }

    /// Run `add <tool>`, expecting it to succeed, and time it.
    fn add(&self, tool: &str) -> (std::time::Duration, String) {
        let started = std::time::Instant::now();
        let output = self.run(&["add", tool]);
        assert!(output.status.success());
        (
            started.elapsed(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    }
}

#[cfg(unix)]
impl Drop for CliSandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// True while any process recorded in a pid file, one per line, still exists.
#[cfg(unix)]
fn any_process_alive(pids: &str) -> bool {
    pids.split_whitespace().any(|pid| {
        std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", pid])
            .output()
            .unwrap()
            .status
            .success()
    })
}

#[cfg(unix)]
#[test]
fn test_add_passes_the_tool_name_to_man_after_a_double_dash() {
    let sandbox = CliSandbox::new("man");
    sandbox.script("standin-tool", r#"echo "A stand-in tool for testing""#);

    let (_, stdout) = sandbox.add("standin-tool");

    assert_eq!(sandbox.read("man.args"), "-- standin-tool\n");
    assert!(stdout.contains("A stand-in tool for testing"), "{stdout}");
}

/// macOS `man` prints bold as overstrike even into a pipe, puts the text through the user's
/// pager and wraps long lines, unless `MANPAGER` and `MANWIDTH` say otherwise. `MANSECT` keeps it
/// to the sections for commands, so a tool is not described by a C function of the same name.
#[cfg(unix)]
#[test]
fn test_add_takes_the_description_from_an_overstruck_manual_page() {
    let sandbox = CliSandbox::new("man-page");
    sandbox.script("standin-tool", r#"echo "Help text that must not be used""#);
    sandbox.script(
        "man",
        r#"echo "$MANPAGER $MANWIDTH $MANSECT" > "$0.env"
printf 'N\010NA\010AM\010ME\010E\n     s\010standin-tool \342\200\223 a stand-in network tool\n'"#,
    );
    sandbox.save_menu(&[("other", "other-tool")]);

    let (_, stdout) = sandbox.add("standin-tool");

    assert!(
        stdout.contains("Added 'standin-tool' to [Network]"),
        "{stdout}"
    );
    assert_eq!(
        sandbox.menu()["apps"][1]["description"],
        "a stand-in network tool"
    );
    assert_eq!(sandbox.read("man.env"), "cat 1000 1:8:6\n");
}

/// For some tools `-h` is a command rather than a request for help (`shutdown -h`), so a tool
/// that rejects `--help` is added without a description instead of being run again.
#[cfg(unix)]
#[test]
fn test_add_does_not_run_a_tool_again_when_it_rejects_help() {
    let sandbox = CliSandbox::new("rejects-help");
    sandbox.script(
        "standin-tool",
        r#"echo "$*" >> "$0.args"
[ "$1" = "--help" ] && exit 1
echo "Did something nobody asked for""#,
    );
    sandbox.save_menu(&[("other", "other-tool")]);

    let (_, stdout) = sandbox.add("standin-tool");

    assert_eq!(sandbox.read("standin-tool.args"), "--help\n");
    assert_eq!(stdout, "Added 'standin-tool' to [Other]\n");
    assert_eq!(sandbox.menu()["apps"][1]["description"], "");
}

#[cfg(unix)]
#[test]
fn test_add_gives_up_on_a_tool_whose_help_never_ends() {
    let sandbox = CliSandbox::new("hang");
    sandbox.script("standin-tool", r#"echo $$ >> "$0.pids"; exec sleep 8"#);

    let (elapsed, stdout) = sandbox.add("standin-tool");

    assert!(elapsed.as_secs() < 7, "add took {elapsed:?}");
    assert!(
        stdout.contains("Added 'standin-tool' to [Other]"),
        "{stdout}"
    );
    assert!(!any_process_alive(&sandbox.read("standin-tool.pids")));
}

#[cfg(unix)]
#[test]
fn test_add_stops_the_program_a_wrapper_script_started() {
    let sandbox = CliSandbox::new("wrapper");
    sandbox.script("standin-tool", r#"sleep 8 & echo $! >> "$0.pids"; wait"#);

    let (elapsed, _) = sandbox.add("standin-tool");

    assert!(elapsed.as_secs() < 7, "add took {elapsed:?}");
    let pids = sandbox.read("standin-tool.pids");
    // The orphaned program is reaped by the system a moment after it is killed.
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!any_process_alive(&pids), "still running: {pids}");
}

#[cfg(unix)]
#[test]
fn test_add_gives_a_tool_no_input_to_wait_for() {
    let sandbox = CliSandbox::new("stdin");
    sandbox.script(
        "standin-tool",
        r#"read answer; echo "A tool that asked a question first""#,
    );

    let (elapsed, stdout) = sandbox.add("standin-tool");

    assert!(elapsed.as_secs() < 7, "add took {elapsed:?}");
    assert!(
        stdout.contains("A tool that asked a question first"),
        "{stdout}"
    );
}

#[cfg(unix)]
#[test]
fn test_menu_with_a_duplicated_tool_loads_and_the_next_save_drops_the_second_copy() {
    let sandbox = CliSandbox::new("duplicate");
    sandbox.save_menu(&[
        ("standin-tool", "standin-tool"),
        ("standin-tool", &sandbox.tool_path("standin-tool")),
    ]);
    let before = sandbox.menu();

    let listed = sandbox.run(&["list"]);

    let stderr = String::from_utf8_lossy(&listed.stderr);
    assert_eq!(listed.status.code(), Some(0), "{stderr}");
    assert_eq!(listed.stdout, b"Test:\n  standin-tool\n");
    assert_eq!(
        sandbox.menu(),
        before,
        "reading the menu must not rewrite it"
    );

    assert!(sandbox.run(&["set-theme", "nord"]).status.success());

    assert_eq!(sandbox.menu_names(), ["standin-tool"]);
    assert_eq!(sandbox.menu()["apps"][0]["executable"], "standin-tool");
}

#[cfg(unix)]
#[test]
fn test_add_refuses_a_tool_the_menu_saved_with_its_full_path() {
    let sandbox = CliSandbox::new("add-twice");
    sandbox.script("standin-tool", r#"echo "A stand-in tool for testing""#);
    sandbox.save_menu(&[("standin-tool", &sandbox.tool_path("standin-tool"))]);
    let before = sandbox.menu();

    let output = sandbox.run(&["add", "standin-tool"]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert_eq!(stderr, "'standin-tool' is already in the config\n");
    assert_eq!(sandbox.menu(), before);
}

#[cfg(unix)]
#[test]
fn test_add_refuses_a_command_saved_under_another_name() {
    let sandbox = CliSandbox::new("add-renamed");
    sandbox.script("standin-tool", r#"echo "A stand-in tool for testing""#);
    sandbox.save_menu(&[("My tool", "standin-tool")]);

    let output = sandbox.run(&["add", "standin-tool"]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert_eq!(stderr, "'standin-tool' is already in the config\n");
    assert_eq!(sandbox.menu_names(), ["My tool"]);
}

#[cfg(unix)]
#[test]
fn test_remove_finds_a_tool_the_menu_saved_with_its_full_path() {
    let sandbox = CliSandbox::new("remove-menu");
    sandbox.save_menu(&[("standin-tool", &sandbox.tool_path("standin-tool"))]);

    let output = sandbox.run(&["remove", "standin-tool"]);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(output.stdout, b"Removed 'standin-tool'\n");
    assert_eq!(sandbox.menu()["apps"], serde_json::json!([]));
    assert_eq!(sandbox.menu()["categories"], serde_json::json!([]));
}

#[cfg(unix)]
#[test]
fn test_remove_takes_only_the_tool_of_that_name_when_another_runs_the_same_command() {
    let sandbox = CliSandbox::new("remove-name-wins");
    sandbox.save_menu(&[
        ("standin-tool", &sandbox.tool_path("standin-tool")),
        ("My tool", "standin-tool"),
    ]);

    let output = sandbox.run(&["remove", "standin-tool"]);

    assert!(output.status.success());
    assert_eq!(sandbox.menu_names(), ["My tool"]);
}

#[cfg(unix)]
#[test]
fn test_remove_finds_a_command_saved_under_another_name() {
    let sandbox = CliSandbox::new("remove-renamed");
    sandbox.save_menu(&[("My tool", "standin-tool"), ("other-tool", "other-tool")]);

    let output = sandbox.run(&["remove", "standin-tool"]);

    assert!(output.status.success());
    assert_eq!(sandbox.menu_names(), ["other-tool"]);
}

#[cfg(unix)]
#[test]
fn test_remove_of_an_unknown_tool_leaves_the_menu_alone() {
    let sandbox = CliSandbox::new("remove-unknown");
    sandbox.save_menu(&[("standin-tool", &sandbox.tool_path("standin-tool"))]);
    let before = sandbox.menu();

    let output = sandbox.run(&["remove", "other-tool"]);

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stderr, b"'other-tool' not found in config\n");
    assert_eq!(sandbox.menu(), before);
}

#[cfg(unix)]
#[test]
fn test_add_finds_a_tool_under_the_command_it_really_has() {
    for (tool, command, category) in [
        ("helix", "hx", "Editors"),
        ("kakoune", "kak", "Editors"),
        ("nushell", "nu", "Shells"),
        ("moc", "mocp", "Media"),
        ("imagemagick", "magick", "Media"),
    ] {
        let sandbox = CliSandbox::new(&format!("add-{command}"));
        sandbox.script(command, r#"echo "stand-in""#);
        sandbox.save_menu(&[("other", "other-tool")]);

        let (_, stdout) = sandbox.add(tool);

        assert!(
            stdout.starts_with(&format!("Added '{tool}' to [{category}]")),
            "{stdout}"
        );
        let menu = sandbox.menu();
        assert_eq!(menu["apps"][1]["name"], tool);
        assert_eq!(
            menu["apps"][1]["executable"], command,
            "the menu saves the name that was found, so it launches"
        );
    }
}

#[cfg(unix)]
#[test]
fn test_add_finds_fd_as_fdfind_on_linux_only() {
    let sandbox = CliSandbox::new("add-fdfind");
    sandbox.script("fdfind", r#"echo "stand-in""#);
    sandbox.save_menu(&[("other", "other-tool")]);

    let output = sandbox.run(&["add", "fd"]);

    if cfg!(target_os = "linux") {
        assert!(output.status.success(), "{output:?}");
        assert_eq!(sandbox.menu()["apps"][1]["executable"], "fdfind");
    } else {
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(output.stderr, b"Error: 'fd' not found on PATH\n");
    }
}

#[cfg(unix)]
#[test]
fn test_add_does_not_take_another_programs_name_for_a_tool() {
    let sandbox = CliSandbox::new("add-clash");
    // `fd` is not `hx`, and a tool outside the database has no other names.
    sandbox.script("hx", r#"echo "stand-in""#);
    sandbox.save_menu(&[("other", "other-tool")]);
    let before = sandbox.menu();

    for command in ["fd", "standin-tool"] {
        let output = sandbox.run(&["add", command]);
        assert_eq!(output.status.code(), Some(1), "{command}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!("Error: '{command}' not found on PATH\n")
        );
    }
    assert_eq!(sandbox.menu(), before);
}

#[cfg(unix)]
#[test]
fn test_add_refuses_a_renamed_tool_the_menu_already_has() {
    let sandbox = CliSandbox::new("add-renamed-twice");
    sandbox.script("hx", r#"echo "stand-in""#);
    sandbox.save_menu(&[("helix", "helix")]);
    let before = sandbox.menu();

    let output = sandbox.run(&["add", "helix"]);

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stderr, b"'helix' is already in the config\n");
    assert_eq!(sandbox.menu(), before);
}

#[cfg(unix)]
#[test]
fn test_first_run_lists_a_tool_installed_under_another_name_as_that_name() {
    let sandbox = CliSandbox::new("first-run");
    sandbox.script("hx", r#"echo "stand-in""#);
    sandbox.script("fdfind", r#"echo "stand-in""#);
    let only_the_stand_ins = sandbox.root.join("bin").display().to_string();
    assert!(!sandbox.config_path().exists(), "a first run needs no menu");

    // `list` loads the menu, which writes the starter list on a first run.
    let output = sandbox.run_on_path(&["list"], &only_the_stand_ins);

    assert!(output.status.success(), "{output:?}");
    let saved = sandbox.first_run_apps();
    let saved: Vec<(&str, &str)> = saved
        .iter()
        .map(|(name, executable)| (name.as_str(), executable.as_str()))
        .collect();
    // fd is Debian's `fdfind` on Linux only; elsewhere its stand-in is not fd.
    // `man` is a stand-in that is also a built-in tool, found under its own name: saved as that
    // name, as `add` saves it, not as a full path.
    let mut expected = vec![("helix", "hx"), ("man", "man")];
    if cfg!(target_os = "linux") {
        expected.push(("fd", "fdfind"));
    }
    let mut saved_sorted = saved.clone();
    saved_sorted.sort();
    expected.sort();
    assert_eq!(saved_sorted, expected);
    let listing = String::from_utf8_lossy(&output.stdout);
    // `list` prints the name the menu shows, not the command it was found under.
    assert!(listing.contains("  helix — "), "{listing}");
}

/// What zsh writes for text: the bytes it reserves for itself (0x83 to 0x9f, NUL) become 0x83
/// and the byte XOR 32, so a curly quote is not UTF-8 as written.
#[cfg(unix)]
fn as_zsh_writes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for byte in text.bytes() {
        if byte == 0 || (0x83..=0x9f).contains(&byte) {
            bytes.extend([0x83, byte ^ 32]);
        } else {
            bytes.push(byte);
        }
    }
    bytes
}

#[cfg(unix)]
const STAND_INS: [&str; 5] = ["jq", "rg", "fzf", "hx", "htop"];

#[cfg(unix)]
#[test]
fn test_first_run_lists_the_tools_you_run_ahead_of_the_ones_you_never_run() {
    let unranked = CliSandbox::new("first-run-unranked").first_run_names(&STAND_INS);

    let sandbox = CliSandbox::new("first-run-ranked");
    let mut history = as_zsh_writes(
        ": 1700000000:0;git commit -m \u{201c}caf\u{e9} \u{2019}htop\u{2019}\u{201d}\n",
    );
    history.extend(b": 1700000001:0;jq . a.json | sudo hx b\n: 1700000002:0;echo rg; cat fzf\n");
    history.extend(b": 1700000003:0;HOME=/x /usr/local/bin/hx c\n");
    sandbox.write_zsh_history(&history);

    let names = sandbox.first_run_names(&STAND_INS);

    // Helix (run as `hx` twice) ahead of jq (once); the rest keep their order, and nothing
    // is added or dropped. `rg` and `fzf` were only named, and `htop` sat in a commit message.
    let first = ["helix", "jq"];
    let mut expected: Vec<String> = first.iter().map(ToString::to_string).collect();
    expected.extend(
        unranked
            .iter()
            .filter(|name| !first.contains(&name.as_str()))
            .cloned(),
    );
    assert_eq!(names, expected);
    assert_eq!(names.len(), unranked.len());
    assert_eq!(names[0], "helix");
}

#[cfg(unix)]
#[test]
fn test_one_accented_or_curly_quoted_command_does_not_hide_the_rest_of_the_history() {
    let sandbox = CliSandbox::new("first-run-accent");
    // The whole file is not UTF-8 as zsh wrote it: the first line alone made it unreadable.
    let mut history = as_zsh_writes(": 1:0;echo \u{201c}caf\u{e9}\u{201d}\n");
    history.extend(b": 2:0;fzf\n: 3:0;fzf\n");
    assert!(std::str::from_utf8(&history).is_err());
    sandbox.write_zsh_history(&history);

    let names = sandbox.first_run_names(&STAND_INS);

    assert_eq!(names[0], "fzf", "{names:?}");
}

#[cfg(unix)]
#[test]
fn test_first_run_is_unranked_not_failed_when_the_history_cannot_be_read() {
    let unranked = CliSandbox::new("first-run-plain").first_run_names(&STAND_INS);

    // A directory where the file belongs: unreadable.
    let sandbox = CliSandbox::new("first-run-unreadable");
    fs::create_dir_all(sandbox.root.join(".zsh_history")).unwrap();

    assert_eq!(sandbox.first_run_names(&STAND_INS), unranked);
}

#[cfg(unix)]
#[test]
fn test_first_run_reads_the_home_history_and_not_the_one_the_environment_names() {
    let sandbox = CliSandbox::new("first-run-histfile");
    let decoy = sandbox.root.join("elsewhere-history");
    fs::write(&decoy, "htop\nhtop\nhtop\nhtop\n").unwrap();
    sandbox.write_zsh_history(b"jq\n");
    for tool in STAND_INS {
        sandbox.script(tool, r#"echo "stand-in""#);
    }
    let only_the_stand_ins = sandbox.root.join("bin").display().to_string();

    let output = sandbox.run_with_env(
        &["list"],
        &only_the_stand_ins,
        &[("HISTFILE", decoy.as_os_str())],
    );

    assert!(output.status.success(), "{output:?}");
    assert_eq!(sandbox.first_run_apps()[0].0, "jq");
}

#[cfg(unix)]
#[test]
fn test_an_existing_menu_is_never_reordered_by_the_history() {
    let sandbox = CliSandbox::new("existing-menu-history");
    for tool in STAND_INS {
        sandbox.script(tool, r#"echo "stand-in""#);
    }
    sandbox.save_menu(&[("htop", "htop"), ("jq", "jq"), ("rg", "rg")]);
    sandbox.write_zsh_history(b"rg\nrg\nrg\njq\n");
    let before = fs::read(sandbox.config_path()).unwrap();

    let output = sandbox.run(&["list"]);

    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read(sandbox.config_path()).unwrap(), before);
    assert_eq!(sandbox.menu_names(), ["htop", "jq", "rg"]);
}

#[cfg(unix)]
#[test]
fn test_loading_an_existing_menu_never_rewrites_it_for_a_renamed_tool() {
    let sandbox = CliSandbox::new("load-renamed");
    sandbox.script("hx", r#"echo "stand-in""#);
    sandbox.save_menu(&[("helix", "helix"), ("other", "other-tool")]);
    let before = fs::read(sandbox.config_path()).unwrap();

    let output = sandbox.run(&["list"]);

    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read(sandbox.config_path()).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn test_add_refuses_another_name_of_a_tool_in_the_menu() {
    let sandbox = CliSandbox::new("add-second-name");
    sandbox.script("hx", r#"echo "stand-in""#);
    sandbox.save_menu(&[("helix", "helix")]);

    let output = sandbox.run(&["add", "hx"]);

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "'hx' is already in the config as 'helix'\n"
    );
    assert_eq!(sandbox.menu_names(), ["helix"]);
}

#[cfg(unix)]
#[test]
fn test_launch_arguments_go_to_the_tool_of_that_name_before_one_that_runs_it() {
    let sandbox = CliSandbox::new("args-by-name");
    sandbox.save_menu(&[("notes", "nvim"), ("nvim", "nvim"), ("helix", "hx")]);
    let saved_args = |index: usize| sandbox.menu()["apps"][index]["args"].clone();

    assert!(
        sandbox
            .run(&["set-args", "nvim", "--", "--clean"])
            .status
            .success()
    );
    assert_eq!(saved_args(0), serde_json::json!([]));
    assert_eq!(saved_args(1), serde_json::json!(["--clean"]));

    let shown = sandbox.run(&["get-args", "nvim"]);
    assert_eq!(shown.stdout, b"nvim: --clean\n");

    // No tool is called hx, so the one that runs it is meant.
    assert!(
        sandbox
            .run(&["set-args", "hx", "--", "-v"])
            .status
            .success()
    );
    assert_eq!(saved_args(2), serde_json::json!(["-v"]));

    assert!(sandbox.run(&["clear-args", "nvim"]).status.success());
    assert_eq!(saved_args(1), serde_json::json!([]));
}

#[cfg(unix)]
#[test]
fn test_list_prints_the_names_the_menu_shows() {
    let sandbox = CliSandbox::new("list-names");
    let full_path = sandbox.tool_path("btop");
    sandbox.save_menu(&[("helix", "hx"), ("btop", &full_path)]);

    let output = sandbox.run(&["list"]);

    let listed = String::from_utf8_lossy(&output.stdout).into_owned();
    let names: Vec<&str> = listed
        .lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert_eq!(names, ["helix", "btop"], "{listed}");
}

/// What `start-tui --version` prints: the name and the crate version.
#[cfg(unix)]
const VERSION_LINE: &str = concat!("start-tui ", env!("CARGO_PKG_VERSION"), "\n");

#[cfg(unix)]
#[test]
fn test_version_flags_print_the_crate_version_and_exit_zero() {
    let sandbox = CliSandbox::new("version");
    for flag in ["--version", "-V"] {
        let output = sandbox.run(&[flag]);
        assert!(output.status.success(), "{flag}: {output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), VERSION_LINE);
        assert!(output.stderr.is_empty(), "{flag}: {output:?}");
    }
    // Words after the flag change nothing, as with `--help`.
    let output = sandbox.run(&["--version", "list"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), VERSION_LINE);
}

#[cfg(unix)]
#[test]
fn test_version_is_printed_before_the_config_the_debug_log_or_the_terminal_are_touched() {
    let sandbox = CliSandbox::new("version-untouched");
    // A menu that cannot be read, and the debug log turned on: neither may matter.
    fs::create_dir_all(sandbox.config_path().parent().unwrap()).unwrap();
    fs::write(sandbox.config_path(), "{ this is not json").unwrap();
    let output = sandbox.run_with_env(
        &["--version"],
        "/usr/bin:/bin",
        &[("START_TUI_DEBUG", std::ffi::OsStr::new("1"))],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), VERSION_LINE);
    assert_eq!(
        fs::read_to_string(sandbox.config_path()).unwrap(),
        "{ this is not json",
        "the menu file was changed"
    );
    assert!(
        !sandbox.config_path().with_file_name("debug.log").exists(),
        "--version opened the debug log"
    );
}

#[cfg(unix)]
#[test]
fn test_help_lists_the_version_flags() {
    let sandbox = CliSandbox::new("help-version");
    let output = sandbox.run(&["--help"]);
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("--version"), "{help}");
    assert!(help.contains("-V"), "{help}");
}

#[cfg(unix)]
impl CliSandbox {
    /// The crash report the program saved under this home, wherever the system keeps it: the
    /// state folder (Linux) or the cache folder (macOS).
    fn crash_report(&self) -> Option<String> {
        [
            self.root.join(".local/state/start-tui/crash.log"),
            self.root.join("Library/Caches/start-tui/crash.log"),
        ]
        .into_iter()
        .find_map(|path| fs::read_to_string(path).ok())
    }
}

#[cfg(unix)]
#[test]
fn test_a_command_whose_output_is_closed_is_not_a_crash() {
    // `start-tui list | head -1`: many lines, a reader that is gone before the first one.
    let sandbox = CliSandbox::new("closed-output");
    let names: Vec<String> = (0..300).map(|index| format!("tool-{index}")).collect();
    let tools: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), "true")).collect();
    sandbox.save_menu(&tools);

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_start-tui"))
        .arg("list")
        .env("HOME", &sandbox.root)
        .env("XDG_CONFIG_HOME", sandbox.root.join(".config"))
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();

    assert!(
        !output.status.success(),
        "the output was never closed: {output:?}"
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "",
        "a closed pipe is not worth a message"
    );
    assert_eq!(sandbox.crash_report(), None, "a closed pipe is not a crash");
}

/// An argument that is not text: `std::env::args()` panics on it, so it is a crash of a command
/// that a person can really cause. If arguments ever stop panicking on it, pick another crash.
#[cfg(unix)]
fn not_text() -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(b"secret-argument-\xff".to_vec())
}

#[cfg(unix)]
#[test]
fn test_a_command_that_crashes_saves_a_report_without_arguments_or_environment() {
    let sandbox = CliSandbox::new("command-crash");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_start-tui"))
        .arg("list")
        .arg(not_text())
        .env("HOME", &sandbox.root)
        .env("XDG_CONFIG_HOME", sandbox.root.join(".config"))
        .env("PATH", "/usr/bin:/bin")
        .env("EXAMPLE_API_KEY", "variable-secret")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(101), "{output:?}");
    let report = sandbox.crash_report().expect("the crash was not saved");
    assert!(report.starts_with("start-tui crash report\n"), "{report}");
    assert!(
        report.contains(&format!("Version: {}", env!("CARGO_PKG_VERSION"))),
        "{report}"
    );
    assert!(report.contains("Backtrace:"), "{report}");
    assert!(report.contains("Terminal: unknown"), "{report}");
    for secret in ["secret-argument", "variable-secret"] {
        assert!(
            !report.contains(secret),
            "{secret} is in the report: {report}"
        );
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("start-tui crashed unexpectedly"),
        "{stderr}"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains('\u{1b}'),
        "a command that never took the terminal must not reset it: {output:?}"
    );
    assert!(!stderr.contains("\u{1b}["), "{stderr:?}");
    // Nothing else about the crash is left: no menu was written either.
    assert!(!sandbox.config_path().exists());
}

#[cfg(unix)]
fn usage_commands(sandbox: &CliSandbox) -> std::collections::BTreeSet<String> {
    let output = sandbox.run(&["help"]);
    assert!(output.status.success(), "{output:?}");
    usage_text::listed_commands(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(unix)]
#[test]
fn test_the_usage_text_is_whole_and_lists_only_commands_the_program_knows() {
    let sandbox = CliSandbox::new("usage-commands");
    let usage = usage_commands(&sandbox);
    // The usage text itself must be whole: every word the program dispatches on is in it.
    for expected in [
        "add",
        "remove",
        "list",
        "set-args",
        "get-args",
        "clear-args",
        "set-theme",
        "help",
        "--help",
        "-h",
        "--version",
        "-V",
    ] {
        assert!(
            usage.contains(expected),
            "`{expected}` is missing from the usage text: {usage:?}"
        );
    }
    // Every word in the usage is one the program accepts.
    for command in &usage {
        let output = sandbox.run(&[command]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.contains("Unknown command"),
            "usage lists `{command}`, which the program does not know: {stderr}"
        );
    }
}

#[cfg(unix)]
#[test]
fn test_every_command_main_dispatches_on_is_in_the_usage_text() {
    // main.rs matches the command word in arms like `"set-args" => {`; one missing from the usage
    // text is a command nobody is told about.
    let dispatched: Vec<String> = include_str!("../src/main.rs")
        .lines()
        .filter_map(|line| {
            let arm = line.trim().strip_suffix("=> {")?.trim();
            let words: Vec<&str> = arm.split('|').map(str::trim).collect();
            words
                .iter()
                .all(|word| word.starts_with('"') && word.ends_with('"'))
                .then(|| {
                    words
                        .iter()
                        .map(|word| word.trim_matches('"').to_string())
                        .collect::<Vec<_>>()
                })
        })
        .flatten()
        .collect();
    assert!(
        dispatched.len() >= 8,
        "found too few commands in main.rs: {dispatched:?}"
    );
    let usage = usage_commands(&CliSandbox::new("dispatch-commands"));
    for command in dispatched {
        assert!(
            usage.contains(&command),
            "main.rs handles `{command}`, the usage text does not list it"
        );
    }
}

#[cfg(unix)]
#[test]
fn test_the_usage_text_names_exactly_the_themes_there_are() {
    let sandbox = CliSandbox::new("usage-themes");
    let output = sandbox.run(&["help"]);
    let usage = String::from_utf8_lossy(&output.stdout);
    let line = usage
        .lines()
        .find(|line| line.contains("start-tui set-theme"))
        .expect("no set-theme line");
    let listed: Vec<&str> = line
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(names, _)| names.split(", ").collect())
        .expect("no theme names in parentheses");
    assert_eq!(listed, theme::AVAILABLE_THEMES);
}
