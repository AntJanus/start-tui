//! Failure observability: the crash report and the opt-in debug log. Both stay on this machine.
//!
//! Neither may record command arguments, environment variable values or typed text, so callers
//! pass counts and fixed labels, not the values themselves.

use std::any::Any;
use std::backtrace::Backtrace;
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What is known about a panic when the crash report is written.
pub struct CrashContext<'a> {
    pub at: SystemTime,
    pub uptime: Duration,
    pub thread: &'a str,
    pub location: Option<String>,
    /// Only compile-time panic messages: one built at run time can quote user data.
    pub message: Option<&'static str>,
    pub terminal_size: Option<(u16, u16)>,
}

/// Format a time as `YYYY-MM-DDTHH:MM:SSZ`.
#[must_use]
pub fn utc_timestamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (mut days, second_of_day) = (seconds / 86_400, seconds % 86_400);
    let is_leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let mut year = 1970;
    while days >= if is_leap(year) { 366 } else { 365 } {
        days -= if is_leap(year) { 366 } else { 365 };
        year += 1;
    }
    let february = if is_leap(year) { 29 } else { 28 };
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}Z",
        days + 1,
        second_of_day / 3600,
        second_of_day / 60 % 60,
        second_of_day % 60
    )
}

/// Render the text of a crash report.
#[must_use]
pub fn crash_report(context: &CrashContext, backtrace: &str) -> String {
    let build = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let terminal = context.terminal_size.map_or_else(
        || "unknown".to_string(),
        |(width, height)| format!("{width}x{height}"),
    );
    format!(
        "start-tui crash report\n\
         ======================\n\n\
         Version: {version}\n\
         Build: {build}\n\
         System: {os} {arch}\n\
         Time: {time}\n\
         Uptime: {uptime:.1}s\n\
         Thread: {thread}\n\
         Terminal: {terminal}\n\
         Location: {location}\n\
         Message: {message}\n\n\
         Backtrace:\n{backtrace}\n",
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        time = utc_timestamp(context.at),
        uptime = context.uptime.as_secs_f64(),
        thread = context.thread,
        location = context.location.as_deref().unwrap_or("unknown"),
        message = context
            .message
            .unwrap_or("withheld (built at run time, so it can quote your data)"),
    )
}

/// The crash report file inside the user's state folder, or inside the cache folder on a
/// platform without one (macOS and Windows).
fn crash_log_path_in(state_dir: Option<PathBuf>, cache_dir: Option<PathBuf>) -> Option<PathBuf> {
    let base = state_dir.or(cache_dir)?;
    Some(base.join("start-tui").join("crash.log"))
}

/// Where this user's crash report goes. `None` when the home folder is unknown: there is no
/// shared folder to use instead, because another user could plant a link under a known name.
#[must_use]
pub fn crash_log_path() -> Option<PathBuf> {
    crash_log_path_in(crate::user_dirs::state_dir(), crate::user_dirs::cache_dir())
}

/// Set once the menu has taken over the terminal (raw mode, alternate screen).
static TERMINAL_TAKEN: AtomicBool = AtomicBool::new(false);

/// Say that the terminal is about to be taken over, so a crash puts it back. Call it before
/// `ratatui::init`, which can fail half way. A command that never calls this never has its
/// terminal touched by a crash.
pub fn mark_terminal_taken() {
    TERMINAL_TAKEN.store(true, Ordering::SeqCst);
}

/// Whether a panic message is the standard library's report that the program's own output went
/// away (`start-tui list | head -1` closes the pipe while lines are still coming). That is the
/// reader's choice, not a fault in the program, so it is not a crash. Only the error number is
/// matched, as the words for it change with the system's language.
fn is_closed_output(message: &str) -> bool {
    const CLOSED: &[&str] = if cfg!(windows) {
        &["(os error 232)", "(os error 109)"]
    } else {
        &["(os error 32)"]
    };
    (message.starts_with("failed printing to stdout:")
        || message.starts_with("failed printing to stderr:"))
        && CLOSED.iter().any(|code| message.ends_with(code))
}

fn panic_message(payload: &(dyn Any + Send)) -> Option<&str> {
    payload
        .downcast_ref::<&'static str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
}

/// Install the panic hook: the first thing `main` does after the version, so every command and
/// the menu alike leave a crash report. The hook
///
/// - puts the terminal back, but only when [`mark_terminal_taken`] was called;
/// - saves `crash_report` to [`crash_log_path`], the same file with the same fields for a
///   command as for the menu (a command has no terminal, so its size reads `unknown`);
/// - prints one line, in red when stderr is a terminal, then the standard panic message;
/// - does none of that when the output went away, which is not a crash: it exits quietly.
pub fn install_crash_hook() {
    let original_hook = std::panic::take_hook();
    let started = Instant::now();

    std::panic::set_hook(Box::new(move |panic_info| {
        let terminal_taken = TERMINAL_TAKEN.load(Ordering::SeqCst);
        // Restore the terminal first (errors ignored so they cannot mask the panic).
        if terminal_taken {
            crate::terminal_watch::restore_terminal();
        }

        if panic_message(panic_info.payload()).is_some_and(is_closed_output) {
            std::process::exit(1);
        }

        let backtrace = Backtrace::force_capture();
        let thread = std::thread::current();
        let context = CrashContext {
            at: SystemTime::now(),
            uptime: started.elapsed(),
            thread: thread.name().unwrap_or("unnamed"),
            location: panic_info.location().map(ToString::to_string),
            message: panic_info.payload().downcast_ref::<&'static str>().copied(),
            // Never asked of a terminal that is not there: with no terminal on standard output
            // crossterm opens /dev/tty, and opening that blocks for good once its window is gone.
            terminal_size: if terminal_taken && std::io::stdout().is_terminal() {
                ratatui::crossterm::terminal::size().ok()
            } else {
                None
            },
        };
        log(|| {
            format!(
                "panic at {}",
                context.location.as_deref().unwrap_or("unknown")
            )
        });
        // A failed write is ignored: panicking inside the panic hook would abort.
        if let Some(path) = crash_log_path() {
            let report = crash_report(&context, &backtrace.to_string());
            let _ = write_crash_report(&path, &report);
        }

        // One line, with no mention of the log file. Written without `eprintln!`, which panics
        // when stderr is closed, and that would abort inside the hook.
        let mut stderr = std::io::stderr();
        let _ = if stderr.is_terminal() {
            writeln!(stderr, "\x1b[31mstart-tui crashed unexpectedly\x1b[0m")
        } else {
            writeln!(stderr, "start-tui crashed unexpectedly")
        };

        original_hook(panic_info);
    }));
}

/// Replace the crash report at `path` with `report`, creating its folder if needed. A new
/// file is readable by its owner only.
///
/// # Errors
///
/// Returns the I/O error when the folder or file cannot be created or written.
pub fn write_crash_report(path: &Path, report: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(report.as_bytes())
}

/// The environment variable that turns the debug log on when set to `1`.
pub const DEBUG_ENV_VAR: &str = "START_TUI_DEBUG";

/// Size past which the debug log is moved to `debug.log.1` at the next start.
const DEBUG_LOG_MAX_BYTES: u64 = 1024 * 1024;

static DEBUG_LOG: OnceLock<DebugLog> = OnceLock::new();

/// Whether the value of `START_TUI_DEBUG` asks for the debug log.
#[must_use]
pub fn debug_requested(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| value == "1")
}

/// A command name that is safe to log: the file name alone, withheld when it looks like it
/// holds arguments or an assignment (a hand-edited config can put anything there).
#[must_use]
pub fn loggable_name(executable: &str) -> &str {
    let name = Path::new(executable)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default();
    let unsafe_character = |c: char| c.is_whitespace() || c.is_control() || c == '=';
    if name.is_empty() || name.chars().any(unsafe_character) {
        "<withheld>"
    } else {
        name
    }
}

/// A subcommand label that is safe to log. Unrecognised input is never echoed.
#[must_use]
pub fn loggable_command(argument: Option<&str>) -> &'static str {
    let Some(argument) = argument else {
        return "tui";
    };
    [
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
    ]
    .into_iter()
    .find(|known| *known == argument)
    .unwrap_or("unknown")
}

/// An append-only debug log file, readable by its owner only.
pub struct DebugLog {
    file: File,
}

impl DebugLog {
    /// Open the log at `path`, first setting aside one that has grown past `max_bytes`.
    ///
    /// # Errors
    ///
    /// Returns a message when the folder or file cannot be created, rotated or opened.
    pub fn open(path: &Path, max_bytes: u64) -> Result<Self, String> {
        let describe = |e: std::io::Error| format!("{}: {e}", path.display());
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(describe)?;
        }
        if std::fs::metadata(path).is_ok_and(|found| found.len() > max_bytes) {
            std::fs::rename(path, path.with_extension("log.1")).map_err(describe)?;
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(path).map_err(describe)?;
        Ok(Self { file })
    }

    /// Append one line.
    pub fn write(&self, message: &str) {
        let line = format!(
            "{} pid={} {message}\n",
            utc_timestamp(SystemTime::now()),
            std::process::id()
        );
        // A failed write is ignored: the terminal belongs to the TUI, so there is nowhere to
        // report it, and logging must not stop the launcher.
        let _ = (&self.file).write_all(line.as_bytes());
    }
}

/// Turn on the debug log next to the config file, for the rest of the process.
///
/// # Errors
///
/// Returns a message when the config folder is unknown or the log cannot be opened.
pub fn enable_debug_log() -> Result<(), String> {
    let path = crate::config::get_config_path()?.with_file_name("debug.log");
    let log = DebugLog::open(&path, DEBUG_LOG_MAX_BYTES)?;
    // Only `main` calls this, once, so the cell is always empty here.
    let _ = DEBUG_LOG.set(log);
    Ok(())
}

/// Write to the debug log if it is on. The message is only built when it is.
pub fn log(message: impl FnOnce() -> String) {
    if let Some(debug_log) = DEBUG_LOG.get() {
        debug_log.write(&message());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn context(message: Option<&'static str>) -> CrashContext<'static> {
        CrashContext {
            at: UNIX_EPOCH + Duration::from_secs(1_798_041_600),
            uptime: Duration::from_millis(2_500),
            thread: "main",
            location: Some("src/ui.rs:10:5".to_string()),
            message,
            terminal_size: Some((80, 24)),
        }
    }

    #[test]
    fn test_utc_timestamp_formats_known_instants() {
        let at = |seconds| utc_timestamp(UNIX_EPOCH + Duration::from_secs(seconds));
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(951_827_696), "2000-02-29T12:34:56Z");
        assert_eq!(at(1_798_041_600), "2026-12-23T16:00:00Z");
    }

    #[test]
    fn test_crash_report_records_build_system_and_run_metadata() {
        let report = crash_report(&context(Some("boom")), "0: frame");
        let expected_lines = [
            format!("Version: {}", env!("CARGO_PKG_VERSION")),
            "Build: debug".to_string(),
            format!(
                "System: {} {}",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
            "Time: 2026-12-23T16:00:00Z".to_string(),
            "Uptime: 2.5s".to_string(),
            "Thread: main".to_string(),
            "Terminal: 80x24".to_string(),
            "Location: src/ui.rs:10:5".to_string(),
            "Message: boom".to_string(),
        ];
        for line in expected_lines {
            assert!(report.lines().any(|found| found == line), "missing {line}");
        }
        assert!(report.ends_with("Backtrace:\n0: frame\n"));
    }

    #[test]
    fn test_crash_report_says_when_details_are_unavailable() {
        let mut unknown = context(None);
        unknown.location = None;
        unknown.terminal_size = None;
        let report = crash_report(&unknown, "");
        assert!(report.contains("\nTerminal: unknown\n"));
        assert!(report.contains("\nLocation: unknown\n"));
        assert!(report.contains("\nMessage: withheld (built at run time"));
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "start-tui-diagnostics-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn test_crash_log_goes_in_the_state_folder_or_else_the_cache_folder() {
        let state = || Some(PathBuf::from("/home/someone/.local/state"));
        let cache = || Some(PathBuf::from("/home/someone/.cache"));
        assert_eq!(
            crash_log_path_in(state(), cache()),
            Some(PathBuf::from(
                "/home/someone/.local/state/start-tui/crash.log"
            ))
        );
        assert_eq!(
            crash_log_path_in(None, cache()),
            Some(PathBuf::from("/home/someone/.cache/start-tui/crash.log"))
        );
        assert_eq!(crash_log_path_in(None, None), None);
    }

    #[test]
    fn test_crash_report_is_written_to_a_private_file_and_replaces_the_last_one() {
        let dir = temp_dir("crash");
        let path = dir.join("nested").join("crash.log");
        write_crash_report(&path, "a much longer first report").unwrap();
        write_crash_report(&path, "second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn test_debug_logging_is_requested_only_by_the_value_one() {
        assert!(debug_requested(Some(OsStr::new("1"))));
        for value in [None, Some(""), Some("0"), Some("true")] {
            assert!(!debug_requested(value.map(OsStr::new)), "{value:?}");
        }
    }

    #[test]
    fn test_debug_log_appends_timestamped_lines_to_a_private_file() {
        let dir = temp_dir("append");
        let path = dir.join("nested").join("debug.log");
        DebugLog::open(&path, 1024).unwrap().write("first");
        DebugLog::open(&path, 1024).unwrap().write("second");
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with(&format!("Z pid={} first", std::process::id())));
        assert!(lines[1].ends_with(" second"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn test_debug_log_keeps_one_previous_file_once_over_the_limit() {
        let dir = temp_dir("rotate");
        let path = dir.join("debug.log");
        DebugLog::open(&path, 10).unwrap().write("old line");
        DebugLog::open(&path, 10).unwrap().write("new line");
        let previous = std::fs::read_to_string(dir.join("debug.log.1")).unwrap();
        let current = std::fs::read_to_string(&path).unwrap();
        assert!(previous.contains("old line"));
        assert!(current.contains("new line") && !current.contains("old line"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn test_loggable_values_never_carry_arguments() {
        assert_eq!(loggable_name("htop"), "htop");
        assert_eq!(loggable_name("/usr/bin/vim"), "vim");
        for unsafe_name in ["curl -H secret", "tool --key=abc", "KEY=abc", "a\nb", ""] {
            assert_eq!(loggable_name(unsafe_name), "<withheld>", "{unsafe_name:?}");
        }
        assert_eq!(loggable_command(None), "tui");
        assert_eq!(loggable_command(Some("set-args")), "set-args");
        assert_eq!(loggable_command(Some("--token=abc")), "unknown");
    }
    // ── The crash hook ───────────────────────────────────────────────

    use crate::test_home::run_in_throwaway_home;

    /// Set in the copy of the test binary that crashes on purpose.
    const CRASH_CASE: &str = "START_TUI_CRASH_CASE";
    const SECRET: &str = "variable-secret-value";

    /// What the crashing copy does: install the hook, then panic with a message built at run
    /// time from an environment value, as a command quoting its input would.
    fn crash_with_the_hook(terminal_taken: bool) {
        if terminal_taken {
            mark_terminal_taken();
        }
        install_crash_hook();
        let secret = std::env::var("EXAMPLE_API_KEY").unwrap();
        let _ = std::panic::catch_unwind(|| panic!("{secret}"));
    }

    #[test]
    fn test_a_crash_of_a_command_saves_the_report_and_leaves_the_terminal_alone() {
        let name = "diagnostics::tests::test_a_crash_of_a_command_saves_the_report_and_leaves_the_terminal_alone";
        if std::env::var_os(CRASH_CASE).is_some() {
            crash_with_the_hook(false);
            return;
        }
        let run = run_in_throwaway_home(name, &[(CRASH_CASE, "1"), ("EXAMPLE_API_KEY", SECRET)]);
        let report =
            std::fs::read_to_string(run.find("crash.log").expect("no crash report saved")).unwrap();
        assert!(report.starts_with("start-tui crash report\n"), "{report}");
        assert!(
            report.contains(&format!("Version: {}", env!("CARGO_PKG_VERSION"))),
            "{report}"
        );
        assert!(report.contains("Backtrace:"), "{report}");
        assert!(report.contains("\nTerminal: unknown\n"), "{report}");
        assert!(report.contains("Message: withheld"), "{report}");
        assert!(!report.contains(SECRET), "{report}");
        // Not one byte to put a terminal back that was never taken over.
        assert!(!run.stdout().contains('\u{1b}'), "{:?}", run.stdout());
        assert!(
            !run.stderr().contains("Failed to restore"),
            "{}",
            run.stderr()
        );
        assert!(
            run.stderr().contains("start-tui crashed unexpectedly"),
            "{}",
            run.stderr()
        );
        assert!(
            !run.stderr().contains('\u{1b}'),
            "no colour codes into a pipe: {:?}",
            run.stderr()
        );
    }

    #[test]
    fn test_a_crash_of_the_menu_puts_the_terminal_back_and_saves_the_same_report() {
        let name = "diagnostics::tests::test_a_crash_of_the_menu_puts_the_terminal_back_and_saves_the_same_report";
        if std::env::var_os(CRASH_CASE).is_some() {
            crash_with_the_hook(true);
            return;
        }
        let run = run_in_throwaway_home(name, &[(CRASH_CASE, "1"), ("EXAMPLE_API_KEY", SECRET)]);
        let report =
            std::fs::read_to_string(run.find("crash.log").expect("no crash report saved")).unwrap();
        assert!(report.starts_with("start-tui crash report\n"), "{report}");
        assert!(report.contains("Message: withheld"), "{report}");
        assert!(!report.contains(SECRET), "{report}");
        assert!(
            run.stdout().contains("\u{1b}[?1049l"),
            "the alternate screen was not left: {:?}",
            run.stdout()
        );
    }

    #[test]
    fn test_a_closed_output_is_told_apart_from_a_crash() {
        let broken_pipe = if cfg!(windows) {
            "failed printing to stdout: The pipe is being closed. (os error 232)"
        } else {
            "failed printing to stdout: Broken pipe (os error 32)"
        };
        assert!(is_closed_output(broken_pipe));
        // Whatever words the system uses for the same error.
        let translated = if cfg!(windows) {
            "failed printing to stdout: (os error 232)"
        } else {
            "failed printing to stdout: Tuberia rota (os error 32)"
        };
        assert!(is_closed_output(translated));
        assert!(is_closed_output(&broken_pipe.replace("stdout", "stderr")));
        for crash in [
            "index out of bounds: the len is 3 but the index is 7",
            "failed printing to stdout: No space left on device (os error 28)",
            "Broken pipe (os error 32)",
            "called `Result::unwrap()` on an `Err` value: Broken pipe (os error 32)",
            "",
        ] {
            assert!(!is_closed_output(crash), "{crash:?}");
        }
    }
}
