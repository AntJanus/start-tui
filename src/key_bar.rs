//! The key bar along the bottom of the screen: which keys work in each mode, and how the list
//! is laid out for a terminal of a given size. Drawing is in `ui.rs`.
//!
//! Each mode has exactly one list, [`hints_for`]. The bar is drawn from that list, and a test
//! presses every key against `App::handle_key` to prove the list and the handlers agree, so a
//! key added to a handler without a hint (or the other way round) fails the build.

use crate::app::AppMode;
use crate::help_pane::wrap;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;

/// The rows the lists above the bar keep for themselves on a short terminal: two lines inside a
/// border. The bar takes whatever is left, but never fewer than one key row.
const MIN_LIST_ROWS: u16 = 4;

/// What a hint stands for.
#[derive(Debug)]
pub enum Keys {
    /// These key presses, each doing something in the mode.
    Pressed(&'static [KeyEvent]),
    /// Typing: every printable character goes into a text field, which also takes
    /// Backspace, Delete, Left, Right, Home and End.
    Typed,
}

/// One entry of the bar: the keys as shown, what they do, and the key presses they stand for.
#[derive(Debug)]
pub struct KeyHint {
    pub shown: &'static str,
    pub action: &'static str,
    pub keys: Keys,
}

impl KeyHint {
    /// Screen columns the hint takes: the keys, a space and the action.
    #[must_use]
    pub fn width(&self) -> usize {
        Line::from(self.shown).width() + 1 + Line::from(self.action).width()
    }
}

const fn plain(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

const fn character(letter: char) -> KeyEvent {
    plain(KeyCode::Char(letter))
}

const CTRL_C: KeyEvent = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);

const fn pressed(shown: &'static str, action: &'static str, keys: &'static [KeyEvent]) -> KeyHint {
    KeyHint {
        shown,
        action,
        keys: Keys::Pressed(keys),
    }
}

const fn typed(action: &'static str) -> KeyHint {
    KeyHint {
        shown: "type",
        action,
        keys: Keys::Typed,
    }
}

/// Quits the menu from every mode.
const QUIT_MENU: KeyHint = pressed("^C", "quit", &[CTRL_C]);

/// Quits the menu from the main view.
const QUIT_NORMAL: KeyHint = pressed(
    "q/Esc/^C",
    "quit",
    &[character('q'), plain(KeyCode::Esc), CTRL_C],
);

const NORMAL: &[KeyHint] = &[
    pressed(
        "hjkl/arrows",
        "move",
        &[
            character('h'),
            character('j'),
            character('k'),
            character('l'),
            plain(KeyCode::Left),
            plain(KeyCode::Right),
            plain(KeyCode::Up),
            plain(KeyCode::Down),
        ],
    ),
    pressed("g/G", "top/end", &[character('g'), character('G')]),
    pressed("Enter", "launch", &[plain(KeyCode::Enter)]),
    pressed("/", "search", &[character('/')]),
    pressed("a", "add", &[character('a')]),
    pressed("d/Del", "delete", &[character('d'), plain(KeyCode::Delete)]),
    pressed("s", "discover", &[character('s')]),
    pressed("H", "help", &[character('H')]),
    pressed("T", "theme", &[character('T')]),
    QUIT_NORMAL,
];

const SEARCH: &[KeyHint] = &[
    typed("to search"),
    pressed(
        "Up/Down",
        "move",
        &[plain(KeyCode::Up), plain(KeyCode::Down)],
    ),
    pressed("Enter", "launch", &[plain(KeyCode::Enter)]),
    pressed("Esc", "close", &[plain(KeyCode::Esc)]),
    QUIT_MENU,
];

const ADD_APP: &[KeyHint] = &[
    typed("a command"),
    pressed("Enter", "look up", &[plain(KeyCode::Enter)]),
    pressed("Esc", "cancel", &[plain(KeyCode::Esc)]),
    QUIT_MENU,
];

const CONFIRM_ADD: &[KeyHint] = &[
    pressed(
        "Enter/y",
        "add",
        &[plain(KeyCode::Enter), character('y'), character('Y')],
    ),
    pressed(
        "Esc/n",
        "cancel",
        &[plain(KeyCode::Esc), character('n'), character('N')],
    ),
    QUIT_MENU,
];

const CONFIRM_DELETE: &[KeyHint] = &[
    pressed("y", "delete", &[character('y'), character('Y')]),
    pressed(
        "n/Esc",
        "cancel",
        &[character('n'), character('N'), plain(KeyCode::Esc)],
    ),
    QUIT_MENU,
];

const CONFIRM_UPDATE: &[KeyHint] = &[
    pressed(
        "Enter/y",
        "update",
        &[plain(KeyCode::Enter), character('y'), character('Y')],
    ),
    pressed(
        "Esc/n",
        "cancel",
        &[plain(KeyCode::Esc), character('n'), character('N')],
    ),
    QUIT_MENU,
];

const DISCOVERED_TOOLS: &[KeyHint] = &[
    pressed(
        "j/k/arrows",
        "move",
        &[
            character('j'),
            character('k'),
            plain(KeyCode::Up),
            plain(KeyCode::Down),
        ],
    ),
    pressed("Enter", "add", &[plain(KeyCode::Enter)]),
    pressed("Esc/q", "close", &[plain(KeyCode::Esc), character('q')]),
    QUIT_MENU,
];

const TOOL_HELP: &[KeyHint] = &[
    pressed(
        "j/k/arrows",
        "scroll",
        &[
            character('j'),
            character('k'),
            plain(KeyCode::Up),
            plain(KeyCode::Down),
        ],
    ),
    pressed("g/G", "top/bottom", &[character('g'), character('G')]),
    pressed(
        "PgUp/PgDn",
        "page",
        &[plain(KeyCode::PageUp), plain(KeyCode::PageDown)],
    ),
    pressed("q/Esc", "close", &[character('q'), plain(KeyCode::Esc)]),
    QUIT_MENU,
];

/// The screen that replaces the menu when the config cannot be read. `App::handle_key` takes only
/// these keys there: saving the empty menu would overwrite the file.
pub const CONFIG_ERROR: &[KeyHint] = &[QUIT_NORMAL];

/// Every key that works in `mode`, in the order the bar shows them.
#[must_use]
pub fn hints_for(mode: &AppMode) -> &'static [KeyHint] {
    match mode {
        AppMode::Normal => NORMAL,
        AppMode::Search => SEARCH,
        AppMode::AddApp => ADD_APP,
        AppMode::ConfirmAdd => CONFIRM_ADD,
        AppMode::ConfirmDelete => CONFIRM_DELETE,
        AppMode::ConfirmUpdate => CONFIRM_UPDATE,
        AppMode::DiscoveredTools => DISCOVERED_TOOLS,
        AppMode::ToolHelp => TOOL_HELP,
    }
}

/// Columns between two hints on a row.
pub const GAP: usize = 2;

/// Split `hints` into rows of at most `width` columns, in order. A row breaks between hints,
/// never inside one, and a hint wider than the screen gets a row of its own. An empty list
/// gives no rows.
#[must_use]
pub fn pack(hints: &[KeyHint], width: usize) -> Vec<&[KeyHint]> {
    let mut rows = Vec::new();
    let mut start = 0;
    let mut used = 0;
    for (index, hint) in hints.iter().enumerate() {
        let needed = if index == start {
            hint.width()
        } else {
            used + GAP + hint.width()
        };
        if index > start && needed > width {
            rows.push(&hints[start..index]);
            start = index;
            used = hint.width();
        } else {
            used = needed;
        }
    }
    if start < hints.len() {
        rows.push(&hints[start..]);
    }
    rows
}

/// What the bar shows on a terminal of a given size, and how many rows it needs.
#[derive(Debug)]
pub struct BarPlan {
    /// The key rows, each a run of whole hints.
    pub key_rows: Vec<&'static [KeyHint]>,
    /// The last key row stops short of the list: the terminal is too short for all of it.
    pub cut: bool,
    /// The temporary message cut into rows that fit, or empty when there is none.
    pub message_rows: Vec<String>,
    /// With no message, a row under the keys holds the breadcrumb.
    pub breadcrumb: bool,
}

impl BarPlan {
    /// Rows under the key rows: the message, or the breadcrumb when there is none.
    #[must_use]
    pub fn info_rows(&self) -> usize {
        if self.message_rows.is_empty() {
            usize::from(self.breadcrumb)
        } else {
            self.message_rows.len()
        }
    }

    /// Rows the bar takes at the bottom of the screen.
    #[must_use]
    pub fn height(&self) -> u16 {
        u16::try_from(self.key_rows.len() + self.info_rows()).unwrap_or(u16::MAX)
    }
}

/// Lay out the bar for `hints` and an optional temporary `message` on a `width` by `height`
/// terminal. `breadcrumb` asks for a row under the keys that holds it while there is no message.
///
/// The rows give way in this order as the terminal shrinks: the key list first wraps to a second
/// row and more, only when it no longer fits one. On a terminal too short for that, the key
/// rows are cut from the end of the list (the last row ends in an ellipsis) until the lists
/// above keep four rows, and the message is cut to what then fits. The message is the last to
/// go: it wraps between words, so it shows whole at any width, and the lists above give way for
/// it.
#[must_use]
pub fn plan(
    hints: &'static [KeyHint],
    message: Option<&str>,
    breadcrumb: bool,
    width: u16,
    height: u16,
) -> BarPlan {
    let columns = usize::from(width).max(1);
    let mut message_rows: Vec<String> = message
        .map(|text| text.lines().flat_map(|line| wrap(line, columns)).collect())
        .unwrap_or_default();

    let room = usize::from(height.saturating_sub(MIN_LIST_ROWS)).max(2);
    message_rows.truncate((room - 1).max(1));
    let info_rows = if message_rows.is_empty() {
        usize::from(breadcrumb)
    } else {
        message_rows.len()
    };

    let mut key_rows = pack(hints, columns);
    let allowed = (room - info_rows).max(1);
    let cut = key_rows.len() > allowed;
    if cut {
        key_rows.truncate(allowed);
        if let Some(last) = key_rows.last_mut() {
            let mut kept = last.len();
            while kept > 1 && row_width(&last[..kept]) + GAP + 1 > columns {
                kept -= 1;
            }
            *last = &last[..kept];
        }
    }
    BarPlan {
        key_rows,
        cut,
        message_rows,
        breadcrumb,
    }
}

/// Columns a run of hints takes with the gaps between them.
#[must_use]
pub fn row_width(row: &[KeyHint]) -> usize {
    row.iter().map(KeyHint::width).sum::<usize>() + GAP * row.len().saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(shown: &'static str, action: &'static str) -> KeyHint {
        pressed(shown, action, &[])
    }

    #[test]
    fn test_pack_breaks_between_hints_and_measures_display_width() {
        // Each of these is 9 columns wide, though "日本語" is 3 characters.
        let hints = [
            hint("a", "bbbbbbb"),
            hint("日本語", "ccc"),
            hint("d", "eeeeeee"),
        ];
        assert_eq!(hints[1].width(), 10);
        let rows = pack(&hints, 22);
        let shown: Vec<Vec<&str>> = rows
            .iter()
            .map(|row| row.iter().map(|hint| hint.shown).collect())
            .collect();
        // 9 + 2 + 10 = 21 fits in 22, and adding the third would be 32.
        assert_eq!(shown, [vec!["a", "日本語"], vec!["d"]]);
        for row in rows {
            assert!(row_width(row) <= 22);
        }
        assert_eq!(pack(&hints, 21).len(), 2);
        assert_eq!(pack(&hints, 20).len(), 3);
    }

    #[test]
    fn test_pack_keeps_a_hint_wider_than_the_screen_whole_on_its_own_row() {
        let hints = [hint("a", "b"), hint("wide", "hint here"), hint("c", "d")];
        let rows = pack(&hints, 6);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1][0].shown, "wide");
        assert!(pack(&[], 80).is_empty());
    }

    #[test]
    fn test_pack_keeps_every_hint_once_in_order() {
        for width in 1..=130 {
            let rows = pack(NORMAL, width);
            let flat: Vec<&str> = rows
                .iter()
                .flat_map(|row| row.iter())
                .map(|hint| hint.shown)
                .collect();
            let expected: Vec<&str> = NORMAL.iter().map(|hint| hint.shown).collect();
            assert_eq!(flat, expected, "width {width}");
        }
    }

    #[test]
    fn test_the_normal_bar_is_two_rows_at_80_columns_and_one_row_when_it_fits() {
        assert_eq!(pack(NORMAL, 80).len(), 2);
        assert_eq!(row_width(NORMAL), 118);
        assert_eq!(pack(NORMAL, 118).len(), 1);
        assert_eq!(pack(NORMAL, 117).len(), 2);
        assert_eq!(pack(NORMAL, 60).len(), 2);
        assert_eq!(pack(NORMAL, 40).len(), 4);
    }

    #[test]
    fn test_every_mode_but_normal_fits_one_row_at_80_columns() {
        for mode in [
            AppMode::Search,
            AppMode::AddApp,
            AppMode::ConfirmAdd,
            AppMode::ConfirmDelete,
            AppMode::ConfirmUpdate,
            AppMode::DiscoveredTools,
            AppMode::ToolHelp,
        ] {
            assert_eq!(pack(hints_for(&mode), 80).len(), 1, "{mode:?}");
        }
    }

    #[test]
    fn test_plan_takes_the_second_row_only_when_the_keys_need_it() {
        let wide = plan(NORMAL, None, true, 120, 24);
        assert_eq!(wide.key_rows.len(), 1);
        assert_eq!(wide.height(), 2);
        let normal = plan(NORMAL, None, true, 80, 24);
        assert_eq!(normal.key_rows.len(), 2);
        assert_eq!(normal.height(), 3);
        assert!(!normal.cut);
    }

    #[test]
    fn test_plan_shows_a_message_whole_by_taking_rows_for_it() {
        let message = "absent-tool is not installed, so there is no help to show";
        let plan = plan(NORMAL, Some(message), true, 30, 30);
        assert!(plan.message_rows.len() >= 2);
        assert_eq!(plan.message_rows.join(" "), message);
        for row in &plan.message_rows {
            assert!(Line::from(row.as_str()).width() <= 30, "{row}");
        }
        assert_eq!(
            usize::from(plan.height()),
            plan.key_rows.len() + plan.message_rows.len()
        );
    }

    #[test]
    fn test_plan_on_a_short_terminal_cuts_the_keys_before_the_message() {
        let message = "Added btop";
        let short = plan(NORMAL, Some(message), true, 40, 8);
        assert_eq!(short.message_rows, [message]);
        assert!(short.cut);
        assert!(usize::from(short.height()) <= 4, "{}", short.height());
        // The last kept row leaves room for the ellipsis.
        let last = short.key_rows.last().unwrap();
        assert!(row_width(last) + GAP + 1 <= 40);

        // With room, nothing is cut.
        assert!(!plan(NORMAL, Some(message), true, 40, 30).cut);
    }

    #[test]
    fn test_plan_survives_any_size() {
        for width in 0..=3 {
            for height in 0..=3 {
                let _ = plan(NORMAL, Some("a message"), true, width, height).height();
            }
        }
        for (width, height) in [(1, 1), (5, 2), (40, 5), (200, 100)] {
            for mode in [AppMode::Normal, AppMode::ToolHelp] {
                let result = plan(
                    hints_for(&mode),
                    Some("Failed to save: disk full"),
                    true,
                    width,
                    height,
                );
                assert!(!result.key_rows.is_empty());
            }
        }
    }

    // ── The lists against what App::handle_key accepts ───────────────

    use crate::app::{App, FocusedPane};
    use crate::data::{AppEntry, Category};
    use crate::database::ToolMetadata;
    use crate::help_pane::HelpPane;
    use crate::test_home::in_throwaway_home;
    use crate::tool_details::DetailsCache;
    use ratatui::widgets::ListState;
    use tui_input::Input;

    fn tool(name: &str, category: &str) -> AppEntry {
        AppEntry {
            name: name.to_string(),
            executable: name.to_string(),
            category: category.to_string(),
            description: format!("{name} stand-in"),
            ascii_art: String::new(),
            args: Vec::new(),
            is_available: true,
            run_as: None,
        }
    }

    /// Three categories of three made-up tools, the highlight in the middle of each column.
    fn menu(focused_pane: FocusedPane) -> App {
        let names = ["editors", "files", "network"];
        let mut app = App {
            categories: names
                .iter()
                .map(|name| Category {
                    name: (*name).to_string(),
                })
                .collect(),
            all_apps: names
                .iter()
                .flat_map(|category| {
                    (1..=3).map(move |number| tool(&format!("kb-{category}-{number}"), category))
                })
                .collect(),
            filtered_apps: Vec::new(),
            category_state: ListState::default(),
            app_state: ListState::default(),
            focused_pane,
            should_quit: false,
            config_error: None,
            launch_target: None,
            launch_args: Vec::new(),
            mode: AppMode::Normal,
            command_input: Input::default(),
            pending_app: None,
            delete_target: None,
            status_message: None,
            discovered_tools: ["kb-found-1", "kb-found-2", "kb-found-3"]
                .iter()
                .map(|name| {
                    crate::discovery::DiscoveredTool::under_its_own_name(ToolMetadata {
                        name: (*name).to_string(),
                        category: "network".to_string(),
                        ..ToolMetadata::default()
                    })
                })
                .collect(),
            discovered_state: ListState::default(),
            suggested_tools: Vec::new(),
            launch_history: Default::default(),
            recent_tools: Vec::new(),
            theme: Default::default(),
            theme_name: "default".to_string(),
            search_input: Input::default(),
            search_results: Vec::new(),
            details: DetailsCache::new(),
            help: None,
        };
        app.category_state.select(Some(1));
        app.update_filtered_apps();
        app.app_state.select(Some(1));
        app
    }

    fn event(code: KeyCode) -> KeyEvent {
        plain(code)
    }

    fn type_text(app: &mut App, text: &str) {
        for letter in text.chars() {
            app.handle_key(character(letter));
        }
    }

    /// Starting states for `mode`. A key counts as working when it changes any of them, since
    /// some keys can only act from one state (Up on the first row does nothing).
    fn states_in(mode: &AppMode) -> Vec<App> {
        match mode {
            AppMode::Normal => vec![menu(FocusedPane::Categories), menu(FocusedPane::Apps)],
            AppMode::Search => [0, 4]
                .into_iter()
                .map(|row| {
                    let mut app = menu(FocusedPane::Apps);
                    app.enter_search_mode();
                    type_text(&mut app, "stand");
                    assert_eq!(app.search_results.len(), 9);
                    app.app_state.select(Some(row));
                    app
                })
                .collect(),
            AppMode::AddApp => {
                let mut app = menu(FocusedPane::Apps);
                app.enter_add_mode();
                type_text(&mut app, "kb-no-such-tool");
                vec![app]
            }
            AppMode::ConfirmAdd | AppMode::ConfirmUpdate | AppMode::ConfirmDelete => {
                let mut app = menu(FocusedPane::Apps);
                app.pending_app = Some(tool("kb-pending", "files"));
                app.delete_target = Some("kb-files-2".to_string());
                app.mode = if *mode == AppMode::ConfirmAdd {
                    AppMode::ConfirmAdd
                } else if *mode == AppMode::ConfirmUpdate {
                    AppMode::ConfirmUpdate
                } else {
                    AppMode::ConfirmDelete
                };
                vec![app]
            }
            AppMode::DiscoveredTools => {
                let mut app = menu(FocusedPane::Apps);
                app.enter_discovered_mode();
                app.discovered_state.select(Some(1));
                vec![app]
            }
            AppMode::ToolHelp => [0, 20]
                .into_iter()
                .map(|scrolled| {
                    let mut app = menu(FocusedPane::Apps);
                    let mut pane = HelpPane::new("kb".to_string(), "kb".to_string());
                    let lines: Vec<String> = (1..=60).map(|row| format!("line {row}")).collect();
                    pane.layout(&lines, false, 80, 10);
                    for _ in 0..scrolled {
                        pane.scroll_down();
                    }
                    app.help = Some(pane);
                    app.mode = AppMode::ToolHelp;
                    app
                })
                .collect(),
        }
    }

    /// Everything a key press can change that the user could see or that a handler decides.
    fn snapshot(app: &App) -> String {
        [
            format!("{:?}", app.mode),
            format!("{}", app.focused_pane == FocusedPane::Apps),
            format!("{:?}", app.category_state.selected()),
            format!("{:?}", app.app_state.selected()),
            format!("{} {:?}", app.should_quit, app.launch_target),
            format!("{:?}", app.status_message),
            format!(
                "{:?} {}",
                app.search_input.value(),
                app.search_input.cursor()
            ),
            format!(
                "{:?} {}",
                app.command_input.value(),
                app.command_input.cursor()
            ),
            format!("{:?}", app.discovered_state.selected()),
            format!("{:?} {}", app.delete_target, app.pending_app.is_some()),
            format!("{} {}", app.all_apps.len(), app.discovered_tools.len()),
            format!("{}", app.theme_name),
            format!("{:?}", app.help.as_ref().and_then(HelpPane::position)),
        ]
        .join("|")
    }

    /// Whether pressing `key` changes any starting state of `mode`.
    fn works_in(mode: &AppMode, key: KeyEvent) -> bool {
        states_in(mode).into_iter().any(|mut app| {
            let before = snapshot(&app);
            app.handle_key(key);
            snapshot(&app) != before
        })
    }

    fn every_key() -> Vec<KeyEvent> {
        let mut keys: Vec<KeyEvent> = (' '..='~').map(character).collect();
        keys.extend(
            [
                KeyCode::Enter,
                KeyCode::Esc,
                KeyCode::Tab,
                KeyCode::BackTab,
                KeyCode::Backspace,
                KeyCode::Delete,
                KeyCode::Insert,
                KeyCode::Home,
                KeyCode::End,
                KeyCode::PageUp,
                KeyCode::PageDown,
                KeyCode::Up,
                KeyCode::Down,
                KeyCode::Left,
                KeyCode::Right,
                KeyCode::F(1),
            ]
            .map(event),
        );
        keys.extend(
            ('a'..='z').map(|letter| KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL)),
        );
        keys
    }

    const EVERY_MODE: [AppMode; 8] = [
        AppMode::Normal,
        AppMode::Search,
        AppMode::AddApp,
        AppMode::ConfirmAdd,
        AppMode::ConfirmDelete,
        AppMode::ConfirmUpdate,
        AppMode::DiscoveredTools,
        AppMode::ToolHelp,
    ];

    /// Text fields edit with these, whether or not the cursor happens to move.
    fn edits_text(key: KeyEvent) -> bool {
        matches!(
            key.code,
            KeyCode::Delete | KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End
        ) && key.modifiers.is_empty()
            || (key.modifiers == KeyModifiers::CONTROL && key != CTRL_C)
    }

    fn check_every_mode_against_its_hints() {
        let mut mismatches = Vec::new();
        for mode in &EVERY_MODE {
            let hints = hints_for(mode);
            let listed: Vec<KeyEvent> = hints
                .iter()
                .filter_map(|hint| match hint.keys {
                    Keys::Pressed(keys) => Some(keys),
                    Keys::Typed => None,
                })
                .flatten()
                .copied()
                .collect();
            let typed = hints.iter().any(|hint| matches!(hint.keys, Keys::Typed));
            for key in every_key() {
                if typed && edits_text(key) {
                    continue;
                }
                let accepted = works_in(mode, key);
                let should = listed.contains(&key)
                    || (typed
                        && key.modifiers.is_empty()
                        && matches!(key.code, KeyCode::Char(_) | KeyCode::Backspace));
                if accepted != should {
                    mismatches.push(format!(
                        "{mode:?}: {:?} {:?} {} but the bar {}",
                        key.modifiers,
                        key.code,
                        if accepted { "works" } else { "does nothing" },
                        if should {
                            "lists it"
                        } else {
                            "does not list it"
                        },
                    ));
                }
            }
        }
        assert!(mismatches.is_empty(), "{mismatches:#?}");
    }

    #[test]
    fn test_every_modes_bar_lists_the_keys_handle_key_accepts_and_no_others() {
        in_throwaway_home(
            "key_bar::tests::test_every_modes_bar_lists_the_keys_handle_key_accepts_and_no_others",
            check_every_mode_against_its_hints,
        );
    }

    #[test]
    fn test_what_a_hint_shows_names_the_keys_it_stands_for() {
        let named = |shown: &str, code: KeyCode| {
            let shown = shown.to_lowercase();
            match code {
                KeyCode::Char(letter) => shown.contains(letter.to_ascii_lowercase()),
                KeyCode::Enter => shown.contains("enter"),
                KeyCode::Esc => shown.contains("esc"),
                KeyCode::Delete => shown.contains("del"),
                KeyCode::PageUp | KeyCode::PageDown => shown.contains("pg"),
                KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right => {
                    shown.contains("arrows") || shown.contains("up/down")
                }
                _ => false,
            }
        };
        for mode in &EVERY_MODE {
            for hint in hints_for(mode) {
                let Keys::Pressed(keys) = hint.keys else {
                    continue;
                };
                for key in keys {
                    assert!(
                        named(hint.shown, key.code),
                        "{mode:?}: '{}' does not show {:?}",
                        hint.shown,
                        key.code
                    );
                }
            }
        }
    }

    fn check_the_config_error_screen_quits_on_what_it_lists() {
        for hint in CONFIG_ERROR {
            let Keys::Pressed(keys) = hint.keys else {
                continue;
            };
            for key in keys {
                let mut app = menu(FocusedPane::Apps);
                app.config_error = Some("broken".to_string());
                app.handle_key(*key);
                assert!(app.should_quit, "{:?} did not quit", key.code);
            }
        }
    }

    #[test]
    fn test_the_config_error_screen_lists_only_keys_that_quit() {
        check_the_config_error_screen_quits_on_what_it_lists();
    }
}
