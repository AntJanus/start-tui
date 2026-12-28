use crate::data::{AppEntry, Category, LaunchRecord};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};

/// Current config schema version. Bump this when the config format changes.
pub const CURRENT_CONFIG_VERSION: u32 = 1;

#[derive(serde::Deserialize, serde::Serialize, Debug, Clone, PartialEq)]
struct Config {
    version: u32,
    categories: Vec<Category>,
    apps: Vec<AppEntry>,
    #[serde(default)]
    launch_history: HashMap<String, LaunchRecord>,
    #[serde(default = "default_theme_name")]
    theme_name: String,
}

fn default_theme_name() -> String {
    "default".to_string()
}

pub fn get_config_path() -> Result<PathBuf, String> {
    // Prefer XDG-style ~/.config on all platforms for consistency
    if let Some(home) = crate::user_dirs::home_dir() {
        let xdg_path = home.join(".config").join("start-tui").join("config.json");
        if xdg_path.exists() || cfg!(not(target_os = "macos")) {
            return Ok(xdg_path);
        }
    }
    // Fall back to platform-native config dir (~/Library/Application Support on macOS)
    let config_dir =
        crate::user_dirs::config_dir().ok_or("Could not determine config directory")?;
    Ok(config_dir.join("start-tui").join("config.json"))
}

/// Result of loading config, including whether this was auto-generated on first run.
pub struct LoadedConfig {
    pub categories: Vec<Category>,
    pub apps: Vec<AppEntry>,
    pub first_run: bool,
    pub launch_history: HashMap<String, LaunchRecord>,
    pub theme: crate::theme::Theme,
    pub theme_name: String,
}

pub fn load_config() -> Result<LoadedConfig, String> {
    let loaded = read_or_create_config();
    crate::diagnostics::log(|| match &loaded {
        Ok(config) => format!(
            "config loaded categories={} apps={} first_run={}",
            config.categories.len(),
            config.apps.len(),
            config.first_run
        ),
        // The error text can quote the file, which may hold tool arguments.
        Err(_) => "config load failed".to_string(),
    });
    loaded
}

fn read_or_create_config() -> Result<LoadedConfig, String> {
    let path = get_config_path()?;

    if !path.exists() {
        // First run: auto-generate config from discovered tools
        let (categories, apps) = crate::discovery::generate_starter_config();
        let launch_history = HashMap::new();

        // Save the generated config
        save_config(&categories, &apps, &launch_history, "default")?;

        let theme = crate::theme::Theme::default();

        return Ok(LoadedConfig {
            categories,
            apps,
            first_run: true,
            launch_history,
            theme,
            theme_name: "default".to_string(),
        });
    }

    let mut config = load_and_migrate_config_from_path(&path)?;

    // Validate executables and set is_available flag
    for app in &mut config.apps {
        app.locate();
    }

    let theme = crate::theme::Theme::by_name(&config.theme_name).unwrap_or_default();

    Ok(LoadedConfig {
        categories: config.categories,
        apps: config.apps,
        first_run: false,
        launch_history: config.launch_history,
        theme,
        theme_name: config.theme_name,
    })
}

/// Load config from a specific path, applying migration and validation.
/// This is the core logic extracted for testability.
fn load_and_migrate_config_from_path(path: &Path) -> Result<Config, String> {
    let file = File::open(path).map_err(|e| format!("Failed to open config file: {}", e))?;
    let reader = BufReader::new(file);

    // Parse as untyped JSON first so we can detect version and migrate
    let raw: serde_json::Value = serde_json::from_reader(reader).map_err(|e| {
        format!(
            "Config file is not valid JSON (line {}, column {}): {}.\n\
             Hint: check for trailing commas, missing quotes, or unmatched brackets.",
            e.line(),
            e.column(),
            e
        )
    })?;

    load_and_migrate_config_json(raw)
}

/// Parse, migrate, and validate a config from a raw JSON value.
/// Extracted for unit testing without filesystem access.
fn load_and_migrate_config_json(mut raw: serde_json::Value) -> Result<Config, String> {
    // The config must be a JSON object
    if !raw.is_object() {
        return Err(
            "Config file must contain a JSON object (e.g. {\"version\": 1, ...}), \
             but found a different JSON type."
                .to_string(),
        );
    }

    // Detect version and migrate if needed
    match raw.get("version") {
        None => {
            // No version field: this is a v0 (pre-versioning) config. Migrate it.
            migrate_v0_to_v1(&mut raw)?;
        }
        Some(v) if !v.is_u64() => {
            // Version field exists but is not a valid positive integer
            return Err("Config 'version' must be a positive integer (e.g. 1).".to_string());
        }
        Some(v) if v.as_u64().unwrap() > CURRENT_CONFIG_VERSION as u64 => {
            return Err(format!(
                "Config version {} is newer than this version of start-tui supports (max version {}).\n\
                 Hint: upgrade start-tui to the latest version, or delete the config file to regenerate it.",
                v.as_u64().unwrap(),
                CURRENT_CONFIG_VERSION
            ));
        }
        Some(_) => {
            // Current version: fill any missing optional/semi-required fields with defaults
            // rather than failing hard. This makes start-tui resilient to hand-edited configs
            // that omit optional arrays.
            fill_missing_fields_with_defaults(&mut raw)?;
        }
    }

    // Validate required fields before deserializing into typed struct
    validate_config_json(&raw)?;

    // Deserialize into the typed Config struct
    let mut config: Config = serde_json::from_value(raw).map_err(|e| {
        format!(
            "Config file has an invalid structure: {}.\n\
             Hint: ensure 'categories' is an array of {{\"name\": \"...\"}} objects \
             and 'apps' is an array of app objects with 'name', 'executable', and 'category' fields.",
            e
        )
    })?;

    // Post-deserialization validation
    validate_config(&config)?;
    drop_duplicate_apps(&mut config);

    Ok(config)
}

/// Migrate a v0 config (no version field) to v1.
///
/// v0 configs are identical to v1 but lack the "version" field.
/// We inject `"version": 1` then delegate to `fill_missing_fields_with_defaults`.
fn migrate_v0_to_v1(raw: &mut serde_json::Value) -> Result<(), String> {
    {
        let obj = raw.as_object_mut().ok_or("Config must be a JSON object")?;

        // Set version to 1 — borrow of obj ends at the closing brace below
        obj.insert(
            "version".to_string(),
            serde_json::Value::Number(serde_json::Number::from(CURRENT_CONFIG_VERSION)),
        );
    }

    fill_missing_fields_with_defaults(raw)
}

/// Fill missing or absent fields with safe defaults.
///
/// Called for both v0-migrated and current-version configs to ensure that
/// hand-edited or partially-written configs load gracefully instead of
/// failing with a hard error.
///
/// Fields defaulted when absent:
/// - `categories` → empty array `[]`
/// - `apps`       → empty array `[]`
/// - `launch_history` → empty object `{}`
/// - `theme_name` → `"default"`
///
/// Fields that are present but have the wrong type are left as-is and will
/// produce a clear error during the subsequent `validate_config_json` step.
fn fill_missing_fields_with_defaults(raw: &mut serde_json::Value) -> Result<(), String> {
    let obj = raw.as_object_mut().ok_or("Config must be a JSON object")?;

    if !obj.contains_key("categories") {
        obj.insert(
            "categories".to_string(),
            serde_json::Value::Array(Vec::new()),
        );
    }

    if !obj.contains_key("apps") {
        obj.insert("apps".to_string(), serde_json::Value::Array(Vec::new()));
    }

    if !obj.contains_key("launch_history") {
        obj.insert(
            "launch_history".to_string(),
            serde_json::Value::Object(serde_json::Map::new()),
        );
    }

    if !obj.contains_key("theme_name") {
        obj.insert(
            "theme_name".to_string(),
            serde_json::Value::String("default".to_string()),
        );
    }

    Ok(())
}

/// Validate that required fields exist and have the right types in the raw JSON.
/// Provides targeted error messages for common issues.
fn validate_config_json(raw: &serde_json::Value) -> Result<(), String> {
    let obj = raw.as_object().ok_or("Config must be a JSON object")?;

    // version must be present (after migration) and a positive integer
    match obj.get("version") {
        Some(v) => {
            if !v.is_u64() {
                return Err("Config 'version' must be a positive integer (e.g. 1).".to_string());
            }
        }
        None => {
            return Err("Config is missing the required 'version' field.".to_string());
        }
    }

    // categories must be an array if present (absence is already filled with [] by migration)
    if let Some(v) = obj.get("categories")
        && !v.is_array()
    {
        return Err(
            "Config 'categories' must be an array of category objects (e.g. [{\"name\": \"Editors\"}])."
                .to_string(),
        );
    }

    // apps must be an array if present (absence is already filled with [] by migration)
    if let Some(v) = obj.get("apps")
        && !v.is_array()
    {
        return Err("Config 'apps' must be an array of app objects.".to_string());
    }

    // Validate individual app entries have required string fields
    if let Some(apps) = obj.get("apps").and_then(|v| v.as_array()) {
        for (i, app) in apps.iter().enumerate() {
            let app_obj = app.as_object().ok_or_else(|| {
                format!(
                    "apps[{}] must be a JSON object, but found: {}.",
                    i,
                    truncated_json(app)
                )
            })?;

            for field in &["name", "executable", "category"] {
                match app_obj.get(*field) {
                    Some(v) if v.is_string() => {}
                    Some(v) => {
                        return Err(format!(
                            "apps[{}].{} must be a string, but found: {}.",
                            i,
                            field,
                            truncated_json(v)
                        ));
                    }
                    None => {
                        return Err(format!(
                            "apps[{}] is missing required field '{}'.\n\
                             Hint: each app needs 'name', 'executable', and 'category' fields.",
                            i, field
                        ));
                    }
                }
            }
        }
    }

    // Validate individual category entries have a name field
    if let Some(cats) = obj.get("categories").and_then(|v| v.as_array()) {
        for (i, cat) in cats.iter().enumerate() {
            let cat_obj = cat.as_object().ok_or_else(|| {
                format!(
                    "categories[{}] must be a JSON object with a 'name' field, but found: {}.",
                    i,
                    truncated_json(cat)
                )
            })?;

            match cat_obj.get("name") {
                Some(v) if v.is_string() => {}
                Some(v) => {
                    return Err(format!(
                        "categories[{}].name must be a string, but found: {}.",
                        i,
                        truncated_json(v)
                    ));
                }
                None => {
                    return Err(format!(
                        "categories[{}] is missing required field 'name'.\n\
                         Hint: each category needs a 'name' field, e.g. {{\"name\": \"Editors\"}}.",
                        i
                    ));
                }
            }
        }
    }

    Ok(())
}

/// Post-deserialization validation on the typed Config struct.
fn validate_config(config: &Config) -> Result<(), String> {
    // Check that all apps reference an existing category
    let category_names: HashSet<&str> = config.categories.iter().map(|c| c.name.as_str()).collect();

    for app in &config.apps {
        if !category_names.contains(app.category.as_str()) {
            return Err(format!(
                "App '{}' references category '{}' which is not defined in the categories list.\n\
                 Hint: add {{\"name\": \"{}\"}} to the categories array, or change the app's category.",
                app.name, app.category, app.category
            ));
        }
    }

    Ok(())
}

/// Keep only the first app of each name.
///
/// Launch history, `remove` and the menu's delete all go by name, so two apps of one name cannot
/// be told apart. The file stays as it is until the next save, which writes the list without the
/// later copies. A category that held nothing but dropped copies goes too, as it does when an app
/// is deleted.
fn drop_duplicate_apps(config: &mut Config) {
    let mut seen_names = HashSet::new();
    let mut dropped_from = HashSet::new();
    config.apps.retain(|app| {
        let is_first = seen_names.insert(app.name.clone());
        if !is_first {
            crate::diagnostics::log(|| {
                let name = crate::diagnostics::loggable_name(&app.name);
                format!("config duplicate app dropped name={name}")
            });
            dropped_from.insert(app.category.clone());
        }
        is_first
    });

    let apps = &config.apps;
    config.categories.retain(|category| {
        !dropped_from.contains(&category.name)
            || apps.iter().any(|app| app.category == category.name)
    });
}

/// Truncate JSON value for display in error messages.
fn truncated_json(value: &serde_json::Value) -> String {
    let s = value.to_string();
    if s.len() > 60 {
        format!("{}...", &s[..57])
    } else {
        s
    }
}

pub fn save_config(
    categories: &[Category],
    apps: &[AppEntry],
    launch_history: &HashMap<String, LaunchRecord>,
    theme_name: &str,
) -> Result<(), String> {
    let saved = save_config_to_path(
        &get_config_path()?,
        categories,
        apps,
        launch_history,
        theme_name,
    );
    crate::diagnostics::log(|| {
        let outcome = if saved.is_ok() {
            "saved"
        } else {
            "save failed"
        };
        format!("config {outcome}")
    });
    saved
}

/// Held for the whole of a save, so that whoever has to end the process (`terminal_watch`) can
/// wait until a change being saved is on disk first.
static SAVE_IN_PROGRESS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Wait for a save in progress to finish, and keep later saves from starting: for a process
/// that is about to end. The guard is never meant to be given back.
pub fn wait_for_saves() -> std::sync::MutexGuard<'static, ()> {
    SAVE_IN_PROGRESS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Save config to a specific path. Extracted for testability.
pub fn save_config_to_path(
    path: &Path,
    categories: &[Category],
    apps: &[AppEntry],
    launch_history: &HashMap<String, LaunchRecord>,
    theme_name: &str,
) -> Result<(), String> {
    let _saving = wait_for_saves();
    // Ensure parent directory exists
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create config directory: {}", e))?;
    }

    let config = Config {
        version: CURRENT_CONFIG_VERSION,
        categories: categories.to_vec(),
        apps: apps.to_vec(),
        launch_history: launch_history.clone(),
        theme_name: theme_name.to_string(),
    };

    let json = serde_json::to_string_pretty(&config)
        .map_err(|e| format!("JSON serialization failed: {}", e))?;

    let mut file = atomic_write_file::AtomicWriteFile::open(path)
        .map_err(|e| format!("Failed to open config for writing: {}", e))?;

    file.write_all(json.as_bytes())
        .map_err(|e| format!("Write failed: {}", e))?;

    file.commit()
        .map_err(|e| format!("Atomic commit failed: {}", e))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    // ── Helpers ──────────────────────────────────────────────────────

    /// Build a minimal valid v1 config JSON value.
    fn valid_v1_json() -> serde_json::Value {
        serde_json::json!({
            "version": 1,
            "categories": [{"name": "Editors"}, {"name": "Shell"}],
            "apps": [
                {
                    "name": "vim",
                    "executable": "vim",
                    "category": "Editors",
                    "description": "Text editor",
                    "ascii_art": ""
                },
                {
                    "name": "bash",
                    "executable": "bash",
                    "category": "Shell",
                    "description": "Bourne-again shell",
                    "ascii_art": ""
                }
            ],
            "launch_history": {},
            "theme_name": "default"
        })
    }

    /// Build a v0 config JSON (no version field, same structure otherwise).
    fn valid_v0_json() -> serde_json::Value {
        serde_json::json!({
            "categories": [{"name": "Editors"}],
            "apps": [
                {
                    "name": "vim",
                    "executable": "vim",
                    "category": "Editors",
                    "description": "Text editor",
                    "ascii_art": ""
                }
            ]
        })
    }

    // ── Existing tests (preserved) ──────────────────────────────────

    #[test]
    fn test_default_theme_name() {
        assert_eq!(default_theme_name(), "default");
    }

    #[test]
    fn test_config_serialization() {
        let config = Config {
            version: 1,
            categories: vec![Category {
                name: "Test".to_string(),
            }],
            apps: vec![AppEntry {
                name: "test".to_string(),
                executable: "test".to_string(),
                category: "Test".to_string(),
                description: "Test app".to_string(),
                ascii_art: String::new(),
                args: Vec::new(),
                is_available: true,
                run_as: None,
            }],
            launch_history: HashMap::new(),
            theme_name: "default".to_string(),
        };

        let json = serde_json::to_string(&config).unwrap();
        let deserialized: Config = serde_json::from_str(&json).unwrap();

        assert_eq!(deserialized.version, 1);
        assert_eq!(deserialized.categories.len(), 1);
        assert_eq!(deserialized.apps.len(), 1);
        assert_eq!(deserialized.theme_name, "default");
    }

    #[test]
    fn test_config_default_values() {
        let json = r#"{"version":1,"categories":[],"apps":[]}"#;
        let config: Config = serde_json::from_str(json).unwrap();

        assert!(config.launch_history.is_empty());
        assert_eq!(config.theme_name, "default");
    }

    #[test]
    fn test_get_config_path_returns_ok() {
        let path = get_config_path();
        assert!(path.is_ok());
        let path = path.unwrap();
        assert!(path.to_string_lossy().contains("start-tui"));
        assert!(path.to_string_lossy().contains("config.json"));
    }

    // ── Loading a current (v1) config ───────────────────────────────

    #[test]
    fn test_load_current_v1_config() {
        let config = load_and_migrate_config_json(valid_v1_json()).unwrap();
        assert_eq!(config.version, CURRENT_CONFIG_VERSION);
        assert_eq!(config.categories.len(), 2);
        assert_eq!(config.apps.len(), 2);
        assert_eq!(config.apps[0].name, "vim");
        assert_eq!(config.apps[1].name, "bash");
        assert_eq!(config.theme_name, "default");
    }

    #[test]
    fn test_load_v1_config_with_launch_history() {
        let mut json = valid_v1_json();
        json["launch_history"] = serde_json::json!({
            "vim": {"last_launched": 1700000000, "launch_count": 5}
        });

        let config = load_and_migrate_config_json(json).unwrap();
        assert_eq!(config.launch_history.len(), 1);
        assert_eq!(config.launch_history["vim"].launch_count, 5);
    }

    #[test]
    fn test_load_v1_config_minimal() {
        // Minimal valid config: just version, empty categories, empty apps
        let json = serde_json::json!({
            "version": 1,
            "categories": [],
            "apps": []
        });

        let config = load_and_migrate_config_json(json).unwrap();
        assert_eq!(config.version, 1);
        assert!(config.categories.is_empty());
        assert!(config.apps.is_empty());
        assert!(config.launch_history.is_empty());
        assert_eq!(config.theme_name, "default");
    }

    // ── Loading and migrating a v0 (no version) config ──────────────

    #[test]
    fn test_load_v0_config_migrates_to_v1() {
        let config = load_and_migrate_config_json(valid_v0_json()).unwrap();
        assert_eq!(config.version, CURRENT_CONFIG_VERSION);
        assert_eq!(config.categories.len(), 1);
        assert_eq!(config.apps.len(), 1);
        assert_eq!(config.apps[0].name, "vim");
    }

    #[test]
    fn test_load_v0_config_gets_default_theme() {
        let config = load_and_migrate_config_json(valid_v0_json()).unwrap();
        assert_eq!(config.theme_name, "default");
    }

    #[test]
    fn test_load_v0_config_gets_empty_launch_history() {
        let config = load_and_migrate_config_json(valid_v0_json()).unwrap();
        assert!(config.launch_history.is_empty());
    }

    #[test]
    fn test_load_v0_config_with_existing_optional_fields() {
        // A v0 config that already has launch_history and theme_name
        let json = serde_json::json!({
            "categories": [{"name": "Tools"}],
            "apps": [{
                "name": "curl",
                "executable": "curl",
                "category": "Tools",
                "description": "Transfer data",
                "ascii_art": ""
            }],
            "launch_history": {"curl": {"last_launched": 1700000000, "launch_count": 3}},
            "theme_name": "dracula"
        });

        let config = load_and_migrate_config_json(json).unwrap();
        assert_eq!(config.version, CURRENT_CONFIG_VERSION);
        // Should preserve existing optional fields, not overwrite
        assert_eq!(config.launch_history.len(), 1);
        assert_eq!(config.theme_name, "dracula");
    }

    // ── Malformed config errors ─────────────────────────────────────

    #[test]
    fn test_malformed_not_an_object() {
        let json = serde_json::json!([1, 2, 3]);
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("JSON object"),
            "Error should mention JSON object, got: {}",
            err
        );
    }

    #[test]
    fn test_missing_categories_falls_back_to_empty() {
        // A config missing 'categories' should load with an empty categories list
        // rather than failing hard — graceful degradation for hand-edited configs.
        let json = serde_json::json!({
            "version": 1,
            "apps": []
        });
        let config = load_and_migrate_config_json(json).unwrap();
        assert!(
            config.categories.is_empty(),
            "Missing 'categories' should default to empty vec"
        );
    }

    #[test]
    fn test_missing_apps_falls_back_to_empty() {
        // A config missing 'apps' should load with an empty apps list
        // rather than failing hard — graceful degradation for hand-edited configs.
        let json = serde_json::json!({
            "version": 1,
            "categories": []
        });
        let config = load_and_migrate_config_json(json).unwrap();
        assert!(
            config.apps.is_empty(),
            "Missing 'apps' should default to empty vec"
        );
    }

    #[test]
    fn test_missing_both_categories_and_apps_falls_back_to_empty() {
        // Minimal valid config: just a version field, everything else defaults gracefully.
        let json = serde_json::json!({ "version": 1 });
        let config = load_and_migrate_config_json(json).unwrap();
        assert!(config.categories.is_empty());
        assert!(config.apps.is_empty());
        assert!(config.launch_history.is_empty());
        assert_eq!(config.theme_name, "default");
    }

    #[test]
    fn test_malformed_categories_not_array() {
        let json = serde_json::json!({
            "version": 1,
            "categories": "not an array",
            "apps": []
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("categories") && err.contains("array"),
            "Error should mention categories must be an array, got: {}",
            err
        );
    }

    #[test]
    fn test_malformed_apps_not_array() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [],
            "apps": "not an array"
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("apps") && err.contains("array"),
            "Error should mention apps must be an array, got: {}",
            err
        );
    }

    #[test]
    fn test_malformed_version_not_integer() {
        let json = serde_json::json!({
            "version": "one",
            "categories": [],
            "apps": []
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("version") && err.contains("integer"),
            "Error should mention version must be integer, got: {}",
            err
        );
    }

    #[test]
    fn test_malformed_future_version() {
        let json = serde_json::json!({
            "version": 999,
            "categories": [],
            "apps": []
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("999") && err.contains("newer"),
            "Error should mention the future version, got: {}",
            err
        );
    }

    #[test]
    fn test_malformed_app_missing_name() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [{"name": "Test"}],
            "apps": [{
                "executable": "vim",
                "category": "Test"
            }]
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("apps[0]") && err.contains("name"),
            "Error should point to apps[0] missing name, got: {}",
            err
        );
    }

    #[test]
    fn test_malformed_app_missing_executable() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [{"name": "Test"}],
            "apps": [{
                "name": "vim",
                "category": "Test"
            }]
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("apps[0]") && err.contains("executable"),
            "Error should point to apps[0] missing executable, got: {}",
            err
        );
    }

    #[test]
    fn test_malformed_app_missing_category() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [{"name": "Test"}],
            "apps": [{
                "name": "vim",
                "executable": "vim"
            }]
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("apps[0]") && err.contains("category"),
            "Error should point to apps[0] missing category, got: {}",
            err
        );
    }

    #[test]
    fn test_malformed_app_not_object() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [],
            "apps": ["not an object"]
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("apps[0]") && err.contains("object"),
            "Error should point to apps[0] not being an object, got: {}",
            err
        );
    }

    #[test]
    fn test_malformed_category_missing_name() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [{}],
            "apps": []
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("categories[0]") && err.contains("name"),
            "Error should point to categories[0] missing name, got: {}",
            err
        );
    }

    #[test]
    fn test_malformed_category_not_object() {
        let json = serde_json::json!({
            "version": 1,
            "categories": ["not an object"],
            "apps": []
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("categories[0]") && err.contains("object"),
            "Error should point to categories[0] not being an object, got: {}",
            err
        );
    }

    #[test]
    fn test_malformed_app_references_nonexistent_category() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [{"name": "Editors"}],
            "apps": [{
                "name": "bash",
                "executable": "bash",
                "category": "Shell",
                "description": "",
                "ascii_art": ""
            }]
        });
        let err = load_and_migrate_config_json(json).unwrap_err();
        assert!(
            err.contains("bash") && err.contains("Shell"),
            "Error should mention the app and missing category, got: {}",
            err
        );
    }

    // ── Duplicated apps ─────────────────────────────────────────────

    #[test]
    fn test_duplicated_app_name_keeps_the_first_copy() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [{"name": "Tools"}],
            "apps": [
                {"name": "curl", "executable": "curl", "category": "Tools", "args": ["-s"]},
                {"name": "git", "executable": "git", "category": "Tools"},
                {"name": "curl", "executable": "/usr/bin/curl", "category": "Tools"},
                {"name": "curl", "executable": "curl8", "category": "Tools"}
            ]
        });

        let config = load_and_migrate_config_json(json).unwrap();

        let loaded: Vec<(&str, &str)> = config
            .apps
            .iter()
            .map(|app| (app.name.as_str(), app.executable.as_str()))
            .collect();
        assert_eq!(loaded, [("curl", "curl"), ("git", "git")]);
        assert_eq!(config.apps[0].args, ["-s"]);
    }

    #[test]
    fn test_category_emptied_by_dropping_a_duplicate_goes_with_it() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [{"name": "Network"}, {"name": "Other"}, {"name": "Saved for later"}],
            "apps": [
                {"name": "curl", "executable": "curl", "category": "Network"},
                {"name": "curl", "executable": "curl", "category": "Other"}
            ]
        });

        let config = load_and_migrate_config_json(json).unwrap();

        let categories: Vec<&str> = config
            .categories
            .iter()
            .map(|category| category.name.as_str())
            .collect();
        // A category that was already empty was not emptied by the drop, so it stays.
        assert_eq!(categories, ["Network", "Saved for later"]);
    }

    #[test]
    fn test_apps_of_different_names_running_one_command_are_both_kept() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [{"name": "Tools"}],
            "apps": [
                {"name": "curl", "executable": "curl", "category": "Tools"},
                {"name": "Quiet curl", "executable": "curl", "category": "Tools"}
            ]
        });

        let config = load_and_migrate_config_json(json).unwrap();

        assert_eq!(config.apps.len(), 2);
    }

    // ── Round-trip: save then load produces identical config ─────────

    #[test]
    fn test_round_trip_save_then_load() {
        let temp_dir =
            std::env::temp_dir().join(format!("start-tui-roundtrip-{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let config_path = temp_dir.join("config.json");

        let categories = vec![
            Category {
                name: "Editors".to_string(),
            },
            Category {
                name: "Shell".to_string(),
            },
        ];
        let apps = vec![
            AppEntry {
                name: "vim".to_string(),
                executable: "vim".to_string(),
                category: "Editors".to_string(),
                description: "Text editor".to_string(),
                ascii_art: String::new(),
                args: Vec::new(),
                is_available: true,
                run_as: None,
            },
            AppEntry {
                name: "zsh".to_string(),
                executable: "zsh".to_string(),
                category: "Shell".to_string(),
                description: "Z shell".to_string(),
                ascii_art: "ASCII".to_string(),
                args: Vec::new(),
                is_available: false,
                run_as: None,
            },
        ];
        let mut launch_history = HashMap::new();
        launch_history.insert(
            "vim".to_string(),
            LaunchRecord {
                last_launched: 1700000000,
                launch_count: 10,
            },
        );

        // Save
        save_config_to_path(&config_path, &categories, &apps, &launch_history, "default").unwrap();

        // Load back
        let loaded = load_and_migrate_config_from_path(&config_path).unwrap();

        // Verify version
        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);

        // Verify categories
        assert_eq!(loaded.categories.len(), categories.len());
        for (loaded_cat, orig_cat) in loaded.categories.iter().zip(categories.iter()) {
            assert_eq!(loaded_cat.name, orig_cat.name);
        }

        // Verify apps (is_available is skipped in serialization, so compare other fields)
        assert_eq!(loaded.apps.len(), apps.len());
        for (loaded_app, orig_app) in loaded.apps.iter().zip(apps.iter()) {
            assert_eq!(loaded_app.name, orig_app.name);
            assert_eq!(loaded_app.executable, orig_app.executable);
            assert_eq!(loaded_app.category, orig_app.category);
            assert_eq!(loaded_app.description, orig_app.description);
            assert_eq!(loaded_app.ascii_art, orig_app.ascii_art);
        }

        // Verify launch history
        assert_eq!(loaded.launch_history.len(), launch_history.len());
        assert_eq!(loaded.launch_history["vim"].launch_count, 10);
        assert_eq!(loaded.launch_history["vim"].last_launched, 1700000000);

        // Verify theme default
        assert_eq!(loaded.theme_name, "default");

        // Cleanup
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_round_trip_empty_config() {
        let temp_dir =
            std::env::temp_dir().join(format!("start-tui-empty-rt-{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let config_path = temp_dir.join("config.json");

        let categories: Vec<Category> = vec![];
        let apps: Vec<AppEntry> = vec![];
        let launch_history = HashMap::new();

        save_config_to_path(&config_path, &categories, &apps, &launch_history, "default").unwrap();
        let loaded = load_and_migrate_config_from_path(&config_path).unwrap();

        assert_eq!(loaded.version, CURRENT_CONFIG_VERSION);
        assert!(loaded.categories.is_empty());
        assert!(loaded.apps.is_empty());
        assert!(loaded.launch_history.is_empty());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_load_from_file_malformed_json_syntax() {
        let temp_dir =
            std::env::temp_dir().join(format!("start-tui-badjson-{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let config_path = temp_dir.join("config.json");

        // Write invalid JSON (trailing comma)
        std::fs::write(&config_path, r#"{"version": 1, "categories": [],}"#).unwrap();

        let err = load_and_migrate_config_from_path(&config_path).unwrap_err();
        assert!(
            err.contains("not valid JSON"),
            "Error should mention invalid JSON, got: {}",
            err
        );
        assert!(
            err.contains("Hint"),
            "Error should include a hint, got: {}",
            err
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_load_v0_config_from_file() {
        let temp_dir =
            std::env::temp_dir().join(format!("start-tui-v0file-{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let config_path = temp_dir.join("config.json");

        // Write a v0 config file (no version field)
        let v0_content = serde_json::to_string_pretty(&valid_v0_json()).unwrap();
        std::fs::write(&config_path, v0_content).unwrap();

        let config = load_and_migrate_config_from_path(&config_path).unwrap();
        assert_eq!(config.version, CURRENT_CONFIG_VERSION);
        assert_eq!(config.apps[0].name, "vim");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    // ── Migration preserves data ────────────────────────────────────

    #[test]
    fn test_migration_v0_preserves_all_apps() {
        let json = serde_json::json!({
            "categories": [{"name": "Dev"}, {"name": "Net"}],
            "apps": [
                {"name": "git", "executable": "git", "category": "Dev", "description": "VCS", "ascii_art": ""},
                {"name": "curl", "executable": "curl", "category": "Net", "description": "Transfer", "ascii_art": "art"}
            ]
        });

        let config = load_and_migrate_config_json(json).unwrap();
        assert_eq!(config.apps.len(), 2);
        assert_eq!(config.apps[0].name, "git");
        assert_eq!(config.apps[0].description, "VCS");
        assert_eq!(config.apps[1].name, "curl");
        assert_eq!(config.apps[1].ascii_art, "art");
    }

    // ── CURRENT_CONFIG_VERSION constant ─────────────────────────────

    #[test]
    fn test_current_config_version_is_positive() {
        assert!(CURRENT_CONFIG_VERSION > 0);
    }

    #[test]
    fn test_save_writes_current_version() {
        let temp_dir = std::env::temp_dir().join(format!("start-tui-ver-{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let config_path = temp_dir.join("config.json");

        save_config_to_path(&config_path, &[], &[], &HashMap::new(), "default").unwrap();

        let content = std::fs::read_to_string(&config_path).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&content).unwrap();
        assert_eq!(raw["version"], CURRENT_CONFIG_VERSION);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    // ── Custom launch args round-trip ───────────────────────────────

    #[test]
    fn test_app_entry_args_default_empty() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [{"name": "Editors"}],
            "apps": [{
                "name": "vim",
                "executable": "vim",
                "category": "Editors",
                "description": "Text editor",
                "ascii_art": ""
            }]
        });

        let config = load_and_migrate_config_json(json).unwrap();
        assert!(
            config.apps[0].args.is_empty(),
            "args field should default to empty vec when absent from JSON"
        );
    }

    #[test]
    fn test_app_entry_args_roundtrip() {
        let temp_dir =
            std::env::temp_dir().join(format!("start-tui-args-rt-{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let config_path = temp_dir.join("config.json");

        let categories = vec![Category {
            name: "Editors".to_string(),
        }];
        let apps = vec![AppEntry {
            name: "nvim".to_string(),
            executable: "nvim".to_string(),
            category: "Editors".to_string(),
            description: "Neovim".to_string(),
            ascii_art: String::new(),
            args: vec!["--clean".to_string(), "--noplugin".to_string()],
            is_available: true,
            run_as: None,
        }];

        save_config_to_path(&config_path, &categories, &apps, &HashMap::new(), "default").unwrap();

        let loaded = load_and_migrate_config_from_path(&config_path).unwrap();

        assert_eq!(loaded.apps[0].args, vec!["--clean", "--noplugin"]);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_app_entry_args_empty_roundtrip() {
        let temp_dir =
            std::env::temp_dir().join(format!("start-tui-args-empty-{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let config_path = temp_dir.join("config.json");

        let categories = vec![Category {
            name: "Tools".to_string(),
        }];
        let apps = vec![AppEntry {
            name: "git".to_string(),
            executable: "git".to_string(),
            category: "Tools".to_string(),
            description: "Version control".to_string(),
            ascii_art: String::new(),
            args: Vec::new(),
            is_available: true,
            run_as: None,
        }];

        save_config_to_path(&config_path, &categories, &apps, &HashMap::new(), "default").unwrap();

        let loaded = load_and_migrate_config_from_path(&config_path).unwrap();

        assert!(loaded.apps[0].args.is_empty());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    // ── Theme persistence round-trip ────────────────────────────────

    #[test]
    fn test_theme_name_roundtrip() {
        let temp_dir =
            std::env::temp_dir().join(format!("start-tui-theme-rt-{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let config_path = temp_dir.join("config.json");

        save_config_to_path(&config_path, &[], &[], &HashMap::new(), "catppuccin-mocha").unwrap();

        let loaded = load_and_migrate_config_from_path(&config_path).unwrap();

        assert_eq!(loaded.theme_name, "catppuccin-mocha");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_theme_name_default_when_absent() {
        let json = serde_json::json!({
            "version": 1,
            "categories": [],
            "apps": []
        });

        let config = load_and_migrate_config_json(json).unwrap();
        assert_eq!(config.theme_name, "default");
    }
}
