//! What the preview pane knows about a tool beyond its config entry: a version line and help
//! snippet read from the installed tool, and install hints for a missing one.
//!
//! Lives in its own library module (rather than `metadata.rs`) so the library target reaches it
//! and it adds no dead-code findings: every module is declared once, in `lib.rs`, and `main.rs` imports from the library.

use crate::database;
use crate::theme::Theme;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Lines of `--help` output shown in the preview pane.
pub const HELP_LINE_LIMIT: usize = 8;
/// Characters of a version or help line shown in the preview pane, which clips anything wider.
pub const LINE_WIDTH_LIMIT: usize = 100;
/// How long one `--version` or `--help` run may take before the tool is killed.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
/// Output kept per run; the rest is read and thrown away so the tool never blocks on a full pipe.
pub const PROBE_OUTPUT_LIMIT: usize = 64 * 1024;
/// Held while a probe process is started. On macOS std marks a new pipe close-on-exec only after
/// creating it, so a process started in between would inherit it and hold that run's output open.
static STARTING_PROBE: Mutex<()> = Mutex::new(());

/// Version and help text read from an installed tool, safe to draw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolDetails {
    pub version: Option<String>,
    /// Every line of `--help`, without leading or trailing blank lines. The preview shows the
    /// start of it and the help pane all of it.
    pub help: Vec<String>,
    /// `--help` was still running at `PROBE_TIMEOUT` and was stopped.
    pub help_timed_out: bool,
    /// `--help` printed more than `PROBE_OUTPUT_LIMIT` bytes; `help` ends where it was cut.
    pub help_cut_off: bool,
}

/// Run `<path> --version` and `<path> --help` and keep the version line and the help text.
///
/// Only the long flags are used: a short flag such as `-h` means something else for some
/// tools (`shutdown -h`). A run counts only if the tool exits successfully within
/// `PROBE_TIMEOUT`; stdin is closed and no shell is involved. The two runs happen at the same
/// time, so a slow tool is waited for once rather than twice.
pub fn probe_tool_details(path: &Path) -> ToolDetails {
    let run = |flag| run_probe(path, flag, PROBE_TIMEOUT).map(ProbeOutput::stdout_or_stderr);
    let (version, help) = thread::scope(|scope| {
        let version = scope.spawn(|| run("--version"));
        let help = run("--help");
        let version = version
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        (version, help)
    });
    let help_timed_out = matches!(help, Err(ProbeError::TimedOut));
    let (help, help_cut_off) = help
        .map(|(text, cut_off)| (help_lines(&text), cut_off))
        .unwrap_or_default();
    ToolDetails {
        version: version.ok().and_then(|(text, _)| version_line(&text)),
        help,
        help_timed_out,
        help_cut_off,
    }
}

/// Work out which file a configured `executable` would run, or `None` if it must not be probed.
///
/// A bare name resolves on PATH. A name with a path separator (the starter config stores
/// absolute paths such as `/usr/bin/vim`) is accepted only when it is an existing file inside a
/// directory listed in `path_dirs`, so a config entry cannot point the probe at an arbitrary
/// file. Only the directory is canonicalized: Homebrew's `bin/nvim` is a symlink whose target
/// lives outside PATH, and the symlink is what the user put on PATH.
fn resolve_probe_target(command: &str, path_dirs: &[PathBuf]) -> Option<PathBuf> {
    let candidate = Path::new(command);
    if candidate.components().count() <= 1 {
        return which::which(command).ok();
    }
    let directory = candidate.parent()?.canonicalize().ok()?;
    let file_name = candidate.file_name()?;
    let on_path = path_dirs
        .iter()
        .filter_map(|dir| dir.canonicalize().ok())
        .any(|dir| dir == directory);
    let resolved = directory.join(file_name);
    (on_path && resolved.is_file()).then_some(resolved)
}

/// Resolve a configured executable (see `resolve_probe_target`) and probe it.
pub fn probe_command(command: &str) -> ToolDetails {
    let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    match resolve_probe_target(command, &path_dirs) {
        Some(path) => probe_tool_details(&path),
        None => ToolDetails::default(),
    }
}

/// The bytes kept from one stream, and whether there were more than that.
type PipeOutput = (Vec<u8>, bool);

fn spawn_reader(mut pipe: impl Read + Send + 'static) -> Receiver<PipeOutput> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut cut_off = false;
        let mut chunk = [0u8; 4096];
        while let Ok(count) = pipe.read(&mut chunk) {
            if count == 0 {
                break;
            }
            let room = PROBE_OUTPUT_LIMIT.saturating_sub(kept.len());
            kept.extend_from_slice(&chunk[..count.min(room)]);
            cut_off |= count > room;
        }
        let _ = sender.send((kept, cut_off));
    });
    receiver
}

/// What a successful probe run printed, each stream cut off at `PROBE_OUTPUT_LIMIT`.
pub(crate) struct ProbeOutput {
    pub(crate) stdout: String,
    stdout_cut_off: bool,
    stderr: String,
    stderr_cut_off: bool,
}

impl ProbeOutput {
    /// Some tools print their help to stderr. Also says whether that stream was cut off.
    fn stdout_or_stderr(self) -> (String, bool) {
        if self.stdout.trim().is_empty() {
            (self.stderr, self.stderr_cut_off)
        } else {
            (self.stdout, self.stdout_cut_off)
        }
    }
}

/// Why a probe run has nothing to show.
#[derive(Debug, PartialEq)]
pub(crate) enum ProbeError {
    /// It could not be started or did not exit successfully.
    Failed,
    /// It, or something it started, was still going at the deadline and was stopped.
    TimedOut,
}

/// Run the tool with one flag and no input. Returns what it printed only when it exited
/// successfully within `timeout`; at the deadline it is stopped, along with whatever it started.
pub(crate) fn run_probe(
    path: &Path,
    flag: &str,
    timeout: Duration,
) -> Result<ProbeOutput, ProbeError> {
    let mut command = Command::new(path);
    command
        .arg(flag)
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A process group of its own can be stopped as a whole, and cannot read keys typed at the
    // menu even by opening the terminal directly.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let spawned = {
        let _starting = STARTING_PROBE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        command.spawn()
    };
    let mut child = spawned.map_err(|_| ProbeError::Failed)?;
    let stdout = spawn_reader(child.stdout.take().ok_or(ProbeError::Failed)?);
    let stderr = spawn_reader(child.stderr.take().ok_or(ProbeError::Failed)?);

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                stop(&mut child);
                return Err(ProbeError::TimedOut);
            }
            Err(_) => {
                stop(&mut child);
                return Err(ProbeError::Failed);
            }
        }
    };

    // A program the tool started can keep a pipe open after the tool exits, so these waits are
    // bounded too, and whatever is still holding one at the deadline is stopped.
    let collect = |pipe: Receiver<PipeOutput>| {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let (bytes, cut_off) = pipe.recv_timeout(remaining).ok()?;
        Some((String::from_utf8_lossy(&bytes).into_owned(), cut_off))
    };
    let (stdout, stderr) = (collect(stdout), collect(stderr));
    if stdout.is_none() || stderr.is_none() {
        stop_group(child.id());
    }
    if !status.success() {
        return Err(ProbeError::Failed);
    }
    let (stdout, stdout_cut_off) = stdout.ok_or(ProbeError::TimedOut)?;
    let (stderr, stderr_cut_off) = stderr.unwrap_or_default();
    Ok(ProbeOutput {
        stdout,
        stdout_cut_off,
        stderr,
        stderr_cut_off,
    })
}

/// Stop a tool that overran, with everything it started, and reap it.
fn stop(child: &mut Child) {
    stop_group(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// Kill the process group that a probe leads; its id is the probe's process id. The standard
/// library cannot signal a group, so this asks `kill`.
fn stop_group(group: u32) {
    #[cfg(unix)]
    let _ = Command::new("kill")
        .args(["-s", "KILL", "--", &format!("-{group}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    #[cfg(not(unix))]
    let _ = group;
}

/// The distance between tab stops, in screen columns.
const TAB_STOP: usize = 8;

/// How many screen columns the text built so far takes. Asked at every tab, so it remembers
/// the width of the part it has already measured instead of measuring a long line again.
#[derive(Default)]
struct Column {
    /// The first `bytes` of the text are `width` columns wide.
    bytes: usize,
    width: usize,
}

impl Column {
    /// The column the next character lands in.
    fn of(&mut self, text: &str) -> usize {
        self.width += Span::raw(&text[self.bytes..]).width();
        self.bytes = text.len();
        self.width
    }

    /// The text was cut back to `len` bytes.
    fn cut_to(&mut self, len: usize) {
        if len < self.bytes {
            *self = Self::default();
        }
    }
}

/// Remove escape sequences and control characters so tool output cannot corrupt the screen.
/// Handles colors (CSI), window-title sequences (OSC) and man-style overstrike (`x\x08x`).
///
/// A tab becomes the spaces that reach the next multiple of eight columns, counted from the
/// start of the line over what is left of it: wide characters take two columns, combining marks
/// none, and the stripped sequences and control characters none. A tab on a stop moves a whole
/// stop. Backspace takes a column back, so a tab's last space is the one it erases.
pub fn sanitize_line(line: &str) -> String {
    let mut cleaned = String::with_capacity(line.len());
    let mut column = Column::default();
    let mut chars = line.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\x1b' => match chars.peek() {
                Some('[') => {
                    chars.next();
                    // CSI ends at the first byte in 0x40..=0x7e
                    for next in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    // OSC ends at BEL or ESC \
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {
                    // Intermediate bytes in 0x20..=0x2f, then one final byte: `ESC ( B`
                    // selects a character set.
                    while chars.next_if(|next| (' '..='/').contains(next)).is_some() {}
                    chars.next();
                }
            },
            '\x08' => {
                cleaned.pop();
                column.cut_to(cleaned.len());
            }
            '\t' => {
                let spaces = TAB_STOP - column.of(&cleaned) % TAB_STOP;
                cleaned.extend(std::iter::repeat_n(' ', spaces));
            }
            control if control.is_control() => {}
            printable => cleaned.push(printable),
        }
    }
    cleaned
}

fn truncate_chars(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// First non-blank line of `--version` output.
fn version_line(text: &str) -> Option<String> {
    text.lines()
        .map(sanitize_line)
        .map(|line| line.trim().to_string())
        .find(|line| !line.is_empty())
        .map(|line| truncate_chars(&line, LINE_WIDTH_LIMIT))
}

/// `--help` output made safe to draw, without leading or trailing blank lines.
fn help_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| sanitize_line(line).trim_end().to_string())
        .skip_while(String::is_empty)
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// `--help` output as the preview and the full help show it.
#[cfg(test)]
pub(crate) fn help_lines_of(text: &str) -> Vec<String> {
    help_lines(text)
}

/// The part of the help text the preview pane shows.
fn help_snippet(lines: &[String]) -> Vec<String> {
    let mut snippet: Vec<String> = lines
        .iter()
        .take(HELP_LINE_LIMIT)
        .map(|line| truncate_chars(line, LINE_WIDTH_LIMIT))
        .collect();
    while snippet.last().is_some_and(|line| line.trim().is_empty()) {
        snippet.pop();
    }
    snippet
}

/// Where to install a tool that is not on this machine.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstallInfo {
    /// Ready-to-run command for the package manager found on this system.
    pub command: Option<String>,
    /// Said under the command when the package installs a differently named one.
    pub note: Option<String>,
    /// Package managers found here that have no package for the tool. Empty when there is a
    /// `command`, and when no known manager was found.
    pub unpackaged: Vec<&'static str>,
    /// Project home page from the built-in database.
    pub url: Option<String>,
}

/// Package managers per OS in preference order, with the command that installs a package.
fn package_managers(os: &str) -> &'static [(&'static str, &'static str)] {
    match os {
        "macos" => &[("brew", "brew install"), ("port", "sudo port install")],
        "linux" => &[
            ("apt", "sudo apt install"),
            ("dnf", "sudo dnf install"),
            ("pacman", "sudo pacman -S"),
            ("zypper", "sudo zypper install"),
            ("apk", "sudo apk add"),
        ],
        "windows" => &[
            // Exact id: a plain query can match several packages and install none.
            ("winget", "winget install -e --id"),
            ("scoop", "scoop install"),
            ("choco", "choco install"),
        ],
        _ => &[],
    }
}

/// Install command from the first manager on this system that has a package for `command`.
/// Nothing is run: this only builds the text the preview pane shows.
fn install_info_for(command: &str, os: &str, has_manager: impl Fn(&str) -> bool) -> InstallInfo {
    let Some(tool) = database::lookup_tool(command) else {
        return InstallInfo::default();
    };
    let mut info = InstallInfo {
        url: Some(tool.url.clone()).filter(|url| !url.is_empty()),
        ..InstallInfo::default()
    };
    // macOS and Windows users often have several managers. A Linux system has one of its own,
    // and another of these names on PATH may be something else (Debian's `pacman` is a game).
    let tried = if os == "linux" { 1 } else { usize::MAX };
    let present = package_managers(os)
        .iter()
        .filter(|(manager, _)| has_manager(manager))
        .take(tried);
    for &(manager, install) in present {
        let Some(package) = tool.package_for(manager) else {
            info.unpackaged.push(manager);
            continue;
        };
        let installed = tool.command_from(manager);
        info.command = Some(format!("{install} {package}"));
        info.note = (installed != tool.name).then(|| {
            format!(
                "This installs the command as {installed}, not {}.",
                tool.name
            )
        });
        info.unpackaged.clear();
        break;
    }
    info
}

/// Install hint for a tool from the built-in database, using the package managers on PATH.
/// A command outside the database gets no hint: its package name would be a guess.
pub fn install_info(command: &str) -> InstallInfo {
    install_info_for(command, std::env::consts::OS, |manager| {
        which::which(manager).is_ok()
    })
}

/// How long the selection must rest on a tool before it is probed, so scrolling past a list
/// does not start a process per row.
const PROBE_DEBOUNCE: Duration = Duration::from_millis(150);
/// How often the event loop looks for the result while the selected tool is being read.
const PROBE_RESULT_WAIT: Duration = Duration::from_millis(10);

/// Per-session cache behind the preview pane. Version and help text come from a background
/// thread, so drawing never waits on a tool; install hints are cheap and computed in place.
pub struct DetailsCache {
    details: HashMap<String, ToolDetails>,
    install: HashMap<String, InstallInfo>,
    in_flight: HashSet<String>,
    /// The command the selection is resting on and since when.
    focus: Option<(String, Instant)>,
    sender: Sender<(String, ToolDetails)>,
    receiver: Receiver<(String, ToolDetails)>,
    probe: fn(&str) -> ToolDetails,
    install_lookup: fn(&str) -> InstallInfo,
    debounce: Duration,
}

impl Default for DetailsCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DetailsCache {
    pub fn new() -> Self {
        Self::with_lookups(probe_command, install_info, PROBE_DEBOUNCE)
    }

    fn with_lookups(
        probe: fn(&str) -> ToolDetails,
        install_lookup: fn(&str) -> InstallInfo,
        debounce: Duration,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            details: HashMap::new(),
            install: HashMap::new(),
            in_flight: HashSet::new(),
            focus: None,
            sender,
            receiver,
            probe,
            install_lookup,
            debounce,
        }
    }

    /// Collect finished probes and start one for the selected tool if it has been selected long
    /// enough. `selection` is the selected tool's command and whether it is installed. Call this
    /// once per event-loop pass.
    pub fn refresh(&mut self, selection: Option<(&str, bool)>, now: Instant) {
        while let Ok((command, details)) = self.receiver.try_recv() {
            self.in_flight.remove(&command);
            self.details.insert(command, details);
        }

        let Some((command, installed)) = selection else {
            self.focus = None;
            return;
        };

        if !installed {
            self.focus = None;
            if !self.install.contains_key(command) {
                self.install
                    .insert(command.to_string(), (self.install_lookup)(command));
            }
            return;
        }

        let since = match &self.focus {
            Some((focused, since)) if focused == command => *since,
            _ => {
                self.focus = Some((command.to_string(), now));
                now
            }
        };
        if self.details.contains_key(command) || self.in_flight.contains(command) {
            return;
        }
        if now.saturating_duration_since(since) >= self.debounce {
            self.in_flight.insert(command.to_string());
            let sender = self.sender.clone();
            let probe = self.probe;
            let owned = command.to_string();
            thread::spawn(move || {
                let details = probe(&owned);
                let _ = sender.send((owned, details));
            });
        }
    }

    /// How long the event loop may wait for input before `refresh` has more to do for the
    /// selected tool: until it is due to be probed, or a moment while its probe runs. Never
    /// longer than `idle`.
    ///
    /// ```
    /// use std::time::{Duration, Instant};
    /// use start_tui::tool_details::DetailsCache;
    ///
    /// let idle = Duration::from_millis(100);
    /// // Nothing is selected yet, so there is nothing to wake up for.
    /// assert_eq!(DetailsCache::new().next_wait(Instant::now(), idle), idle);
    /// ```
    pub fn next_wait(&self, now: Instant, idle: Duration) -> Duration {
        let Some((command, since)) = &self.focus else {
            return idle;
        };
        if self.details.contains_key(command) {
            idle
        } else if self.in_flight.contains(command) {
            PROBE_RESULT_WAIT.min(idle)
        } else {
            (*since + self.debounce)
                .saturating_duration_since(now)
                .min(idle)
        }
    }

    /// Put a finished reading in the cache, for tests that only draw it.
    #[cfg(test)]
    pub(crate) fn remember(&mut self, command: &str, details: ToolDetails) {
        self.details.insert(command.to_string(), details);
    }

    /// Version and help for an installed tool; `None` until its probe has finished.
    pub fn details(&self, command: &str) -> Option<&ToolDetails> {
        self.details.get(command)
    }

    /// Install hint for a missing tool; `None` until it has been selected once.
    pub fn install(&self, command: &str) -> Option<&InstallInfo> {
        self.install.get(command)
    }
}

/// Install command and project link for a missing tool. Empty until the hint has been looked up.
pub fn install_lines(info: Option<&InstallInfo>, theme: &Theme) -> Vec<Line<'static>> {
    let Some(info) = info else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    match (&info.command, &info.url) {
        (Some(command), _) => {
            lines.push(Line::from(Span::styled(
                "Install with:",
                Style::default().fg(theme.dimmed.0),
            )));
            lines.push(Line::from(Span::styled(
                format!("  {command}"),
                Style::default().fg(theme.success.0),
            )));
            if let Some(note) = &info.note {
                lines.push(Line::from(Span::styled(
                    note.clone(),
                    Style::default().fg(theme.warning.0),
                )));
            }
            lines.push(Line::from(""));
        }
        (None, Some(_)) => {
            let reason = match info.unpackaged.split_last() {
                None => "No known package manager found on PATH.".to_string(),
                Some((last, [])) => format!("No {last} package for this tool."),
                Some((last, others)) => {
                    format!("No {} or {last} package for this tool.", others.join(", "))
                }
            };
            lines.push(Line::from(Span::styled(
                format!("{reason} Install from the project page:"),
                Style::default().fg(theme.dimmed.0),
            )));
        }
        (None, None) => {}
    }
    if let Some(url) = &info.url {
        lines.push(Line::from(Span::styled(
            url.clone(),
            Style::default().fg(theme.link.0).underlined(),
        )));
        lines.push(Line::from(""));
    }
    lines
}

/// Version line and help snippet for an installed tool, or a placeholder while it is read.
pub fn details_lines(details: Option<&ToolDetails>, theme: &Theme) -> Vec<Line<'static>> {
    let dimmed = Style::default().fg(theme.dimmed.0);
    let Some(details) = details else {
        return vec![Line::from(Span::styled(
            "Reading version and help...",
            dimmed,
        ))];
    };
    if details.version.is_none() && details.help.is_empty() {
        return vec![Line::from(Span::styled(
            "No --version or --help output",
            dimmed,
        ))];
    }
    let mut lines = Vec::new();
    if let Some(version) = &details.version {
        lines.push(Line::from(vec![
            Span::styled("Version: ", dimmed),
            Span::raw(version.clone()),
        ]));
        lines.push(Line::from(""));
    }
    if !details.help.is_empty() {
        lines.push(Line::from(Span::styled("Help:", dimmed)));
        lines.extend(
            help_snippet(&details.help)
                .into_iter()
                .map(|help_line| Line::from(format!("  {help_line}"))),
        );
        lines.push(Line::from(""));
    }
    lines
}

/// Stand-in tools for tests that start processes.
#[cfg(all(test, unix))]
pub(crate) mod test_scripts {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::{Mutex, MutexGuard};

    /// Probe tests run one at a time. On macOS std creates a pipe and then marks it
    /// close-on-exec in a second call, so a process forked by a sibling test in that gap
    /// keeps the pipe open (the hang test's `sleep` would hold it for 30 s) and the probe
    /// under test sees no end of output. `run_probe` locks around its own starts, but not
    /// around what other tests start.
    static PROBE_TESTS: Mutex<()> = Mutex::new(());

    pub(crate) fn one_probe_at_a_time() -> MutexGuard<'static, ()> {
        PROBE_TESTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Writes an executable shell script into a fresh temp directory.
    pub(crate) fn make_script(label: &str, body: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("start-tui-probe-{}-{}", std::process::id(), label));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fake-tool");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    mod probe {
        use super::*;
        use crate::tool_details::test_scripts::{make_script, one_probe_at_a_time};

        #[test]
        fn test_probe_reads_version_and_help() {
            let _serial = one_probe_at_a_time();
            let path = make_script(
                "both",
                r#"case "$1" in
  --version) echo "fake-tool 1.2.3" ;;
  --help) printf 'Usage: fake-tool [OPTIONS]\n\nOptions:\n  -a  all\n' ;;
  *) exit 2 ;;
esac"#,
            );
            let details = probe_tool_details(&path);
            assert_eq!(details.version.as_deref(), Some("fake-tool 1.2.3"));
            assert_eq!(
                details.help,
                vec!["Usage: fake-tool [OPTIONS]", "", "Options:", "  -a  all"]
            );
        }

        #[test]
        fn test_probe_reads_version_and_help_at_the_same_time() {
            let _serial = one_probe_at_a_time();
            // Each run answers only once it has seen the other one running.
            let path = make_script(
                "together",
                r#"case "$1" in --version) other="$0.--help" ;; *) other="$0.--version" ;; esac
: > "$0.$1"
tries=0
while [ ! -e "$other" ]; do
  tries=$((tries+1)); [ $tries -gt 50 ] && exit 1
  sleep 0.01
done
echo "answer to $1""#,
            );
            for flag in ["--version", "--help"] {
                let _ = std::fs::remove_file(format!("{}.{flag}", path.display()));
            }
            let details = probe_tool_details(&path);
            assert_eq!(details.version.as_deref(), Some("answer to --version"));
            assert_eq!(details.help, vec!["answer to --help"]);
        }

        #[test]
        fn test_probe_keeps_the_version_when_help_hangs() {
            let _serial = one_probe_at_a_time();
            let path = make_script(
                "help-hangs",
                r#"[ "$1" = "--version" ] && { echo "fake-tool 3.1"; exit 0; }
exec sleep 30"#,
            );
            let details = probe_tool_details(&path);
            assert_eq!(details.version.as_deref(), Some("fake-tool 3.1"));
            assert!(details.help.is_empty());
            assert!(details.help_timed_out);
        }

        #[test]
        fn test_probe_keeps_every_help_line_in_full() {
            let _serial = one_probe_at_a_time();
            let path = make_script(
                "all-lines",
                r#"[ "$1" = "--help" ] || exit 1
echo
i=1; while [ $i -le 30 ]; do echo "  option $i"; i=$((i+1)); done
printf '%0150d\n\n\n' 7"#,
            );
            let details = probe_tool_details(&path);
            assert_eq!(details.help.len(), 31, "{:?}", details.help);
            assert_eq!(details.help[0], "  option 1");
            assert_eq!(details.help[29], "  option 30");
            assert_eq!(details.help[30], format!("{:0150}", 7));
            assert!(!details.help_cut_off);
            assert!(!details.help_timed_out);
        }

        #[test]
        fn test_probe_falls_back_to_stderr_when_stdout_is_empty() {
            let _serial = one_probe_at_a_time();
            let path = make_script(
                "stderr",
                r#"[ "$1" = "--version" ] && { echo "fake-tool 9.9 (stderr)" >&2; exit 0; }
exit 1"#,
            );
            let details = probe_tool_details(&path);
            assert_eq!(details.version.as_deref(), Some("fake-tool 9.9 (stderr)"));
            assert!(details.help.is_empty());
        }

        #[test]
        fn test_probe_ignores_output_from_failed_runs() {
            let _serial = one_probe_at_a_time();
            let path = make_script("failing", r#"echo "error: unknown option $1" >&2; exit 1"#);
            let details = probe_tool_details(&path);
            assert_eq!(details, ToolDetails::default());
        }

        #[test]
        fn test_probe_only_passes_long_flags() {
            let _serial = one_probe_at_a_time();
            // A tool that would do something drastic for a short flag must never see one.
            let path = make_script(
                "flags",
                r#"case "$1" in
  --version|--help) exit 1 ;;
  *) echo "drastic action for $1"; exit 0 ;;
esac"#,
            );
            assert_eq!(probe_tool_details(&path), ToolDetails::default());
        }

        #[test]
        fn test_probe_gives_up_on_a_tool_that_hangs() {
            let _serial = one_probe_at_a_time();
            let path = make_script("hang", "exec sleep 30");
            let started = Instant::now();
            let details = probe_tool_details(&path);
            assert_eq!(
                details,
                ToolDetails {
                    help_timed_out: true,
                    ..ToolDetails::default()
                }
            );
            assert!(
                started.elapsed() < Duration::from_secs(8),
                "probe took {:?}",
                started.elapsed()
            );
        }

        #[test]
        fn test_probe_does_not_deadlock_on_huge_output() {
            let _serial = one_probe_at_a_time();
            let path = make_script(
                "huge",
                r#"[ "$1" = "--help" ] && { i=0; while [ $i -lt 20000 ]; do echo "line $i of a very long help text for the tool"; i=$((i+1)); done; exit 0; }
exit 1"#,
            );
            let details = probe_tool_details(&path);
            assert_eq!(
                details.help[0],
                "line 0 of a very long help text for the tool"
            );
            // About 900 KB was printed, so the 64 KiB limit cut it.
            assert!(details.help_cut_off);
            let kept: usize = details.help.iter().map(|line| line.len() + 1).sum();
            assert!(kept <= PROBE_OUTPUT_LIMIT + 1, "kept {kept} bytes");
            assert!(details.help.len() > 1000);
        }

        #[test]
        fn test_probe_strips_escape_sequences_from_output() {
            let _serial = one_probe_at_a_time();
            let path = make_script(
                "ansi",
                r#"[ "$1" = "--version" ] && { printf '\033[1;32mfake-tool\033[0m 2.0\n'; exit 0; }
exit 1"#,
            );
            let details = probe_tool_details(&path);
            assert_eq!(details.version.as_deref(), Some("fake-tool 2.0"));
        }
    }

    #[test]
    fn test_sanitize_strips_colors_overstrike_and_control_characters() {
        assert_eq!(sanitize_line("\x1b[31mred\x1b[0m"), "red");
        assert_eq!(sanitize_line("b\x08bold"), "bold");
        assert_eq!(sanitize_line("a\tb"), "a       b");
        assert_eq!(sanitize_line("bell\x07 ring\r"), "bell ring");
        assert_eq!(sanitize_line("\x1b]0;window title\x07text"), "text");
        // `tput sgr0` resets the character set as well as the colour.
        assert_eq!(sanitize_line("\x1b(B\x1b[mplain\x1b)0 text"), "plain text");
        assert_eq!(sanitize_line("cut off \x1b["), "cut off ");
        assert_eq!(sanitize_line("c1\u{9b}31m and del\x7f"), "c131m and del");
    }

    /// `sanitize_line` of `line`, with each space shown as a dot so a count is easy to see.
    fn dotted(line: &str) -> String {
        sanitize_line(line).replace(' ', ".")
    }

    #[test]
    fn test_a_tab_goes_to_the_next_multiple_of_eight_columns() {
        assert_eq!(dotted("\tx"), "........x");
        assert_eq!(dotted("a\tx"), "a.......x");
        assert_eq!(dotted("1234567\tx"), "1234567.x");
        // A tab that starts on a stop moves a whole stop, not none.
        assert_eq!(dotted("12345678\tx"), "12345678........x");
        assert_eq!(dotted("123456789\tx"), "123456789.......x");
        assert_eq!(dotted("0123456789abcdef\tx"), "0123456789abcdef........x");
    }

    #[test]
    fn test_tabs_in_a_row_each_move_one_stop() {
        assert_eq!(dotted("a\t\tb"), "a...............b");
        assert_eq!(dotted("\t\t\tx"), format!("{}x", ".".repeat(24)));
        assert_eq!(dotted("ab\t\tcd\te"), "ab..............cd......e");
    }

    #[test]
    fn test_tabs_at_the_end_of_a_line_are_spaces_that_trim_away() {
        assert_eq!(dotted("a\t"), "a.......");
        assert_eq!(dotted("\t\t"), ".".repeat(16));
        assert_eq!(help_lines("a\t\nb\t\t\n"), ["a", "b"]);
    }

    #[test]
    fn test_tab_stops_follow_display_width_not_character_count() {
        // Two cells each, so four columns before the tab.
        assert_eq!(dotted("日本\tx"), "日本....x");
        assert_eq!(dotted("日本語\tx"), "日本語..x");
        assert_eq!(dotted("日本語テ\tx"), "日本語テ........x");
        // A combining accent takes no column of its own.
        assert_eq!(dotted("e\u{301}\tx"), "e\u{301}.......x");
        assert_eq!(dotted("cafe\u{301}\tx"), "cafe\u{301}....x");
    }

    #[test]
    fn test_tab_stops_ignore_what_is_stripped_or_styled() {
        assert_eq!(dotted("\x1b[1;31mab\x1b[0m\tx"), "ab......x");
        assert_eq!(dotted("\x1b]0;a long window title\x07ab\tx"), "ab......x");
        assert_eq!(dotted("a\x07\x7fb\tx"), "ab......x");
        // Not tied to the terminal's line ending: the carriage return takes no column.
        assert_eq!(dotted("ab\r\tx"), "ab......x");
        assert_eq!(
            help_lines("ab\tx\r\ncde\tx\r\n"),
            ["ab      x", "cde     x"]
        );
    }

    #[test]
    fn test_tab_stops_follow_the_text_left_after_overstrike() {
        // Bold `bold` is printed as b^Hbo^Hol^Hld^Hd: four columns.
        assert_eq!(dotted("b\x08bo\x08ol\x08ld\x08d\tx"), "bold....x");
        // Backspace before a tab takes a column back, as on a terminal.
        assert_eq!(dotted("abc\x08\tx"), "ab......x");
        assert_eq!(dotted("日\x08\tx"), "........x");
        // And after one: the tab's last space is the one that goes.
        assert_eq!(dotted("a\t\x08b"), "a......b");
        // Nothing to erase.
        assert_eq!(dotted("\x08\tx"), "........x");
    }

    #[test]
    fn test_a_very_long_run_of_tabs_stays_fast() {
        let line = "a\t".repeat(30_000);
        assert_eq!(sanitize_line(&line).len(), 30_000 * 8);
    }

    #[test]
    fn test_help_snippet_skips_leading_blank_lines_and_caps_length() {
        let text = "\n\n  \nfirst\nsecond\nthird\nfourth\nfifth\nsixth\nseventh\neighth\nninth\n";
        let snippet = help_snippet(&help_lines(text));
        assert_eq!(snippet.len(), HELP_LINE_LIMIT);
        assert_eq!(snippet[0], "first");
        assert_eq!(snippet[HELP_LINE_LIMIT - 1], "eighth");
    }

    #[test]
    fn test_help_snippet_drops_trailing_blank_lines() {
        assert_eq!(help_snippet(&help_lines("one\n\n\n")), vec!["one"]);
        // A blank line that ends up last only because the snippet stops there goes too.
        assert_eq!(
            help_snippet(&help_lines("1\n2\n3\n4\n5\n6\n7\n\nninth")).len(),
            7
        );
    }

    #[test]
    fn test_help_snippet_truncates_long_lines_on_a_character_boundary() {
        let long = "é".repeat(LINE_WIDTH_LIMIT + 20);
        let snippet = help_snippet(&help_lines(&long));
        assert_eq!(snippet[0].chars().count(), LINE_WIDTH_LIMIT);
    }

    #[test]
    fn test_version_line_takes_first_non_blank_line() {
        assert_eq!(
            version_line("\n  \nfake 1.0\nbuilt with gcc\n").as_deref(),
            Some("fake 1.0")
        );
        assert_eq!(version_line("  \n\n"), None);
    }
    // ── install hints ────────────────────────────────────────────────

    fn only(managers: &'static [&'static str]) -> impl Fn(&str) -> bool {
        move |manager| managers.contains(&manager)
    }

    /// The command the preview would print for `tool` on `os` with these managers on PATH.
    fn hint(tool: &str, os: &str, managers: &'static [&'static str]) -> Option<String> {
        install_info_for(tool, os, only(managers)).command
    }

    #[test]
    fn test_install_command_uses_the_package_manager_found_on_the_system() {
        for (os, managers, expected) in [
            ("macos", &["brew"], "brew install btop"),
            ("linux", &["apt"], "sudo apt install btop"),
            ("linux", &["dnf"], "sudo dnf install btop"),
            ("linux", &["pacman"], "sudo pacman -S btop"),
            ("linux", &["zypper"], "sudo zypper install btop"),
            ("linux", &["apk"], "sudo apk add btop"),
            (
                "windows",
                &["winget"],
                "winget install -e --id aristocratos.btop4win",
            ),
            ("windows", &["scoop"], "scoop install btop"),
        ] {
            assert_eq!(hint("btop", os, managers).as_deref(), Some(expected));
        }
    }

    #[test]
    fn test_install_command_prefers_the_first_manager_in_the_list() {
        assert_eq!(
            hint("btop", "macos", &["brew", "port"]).as_deref(),
            Some("brew install btop")
        );
        assert_eq!(
            hint("btop", "macos", &["port"]).as_deref(),
            Some("sudo port install btop")
        );
    }

    #[test]
    fn test_install_command_is_none_without_a_known_manager() {
        assert_eq!(hint("btop", "linux", &[]), None);
        // brew on Linux is not in the Linux list, and an unknown OS has no list at all
        assert_eq!(hint("btop", "linux", &["brew"]), None);
        assert_eq!(hint("btop", "haiku", &["pkgman"]), None);
    }

    #[test]
    fn test_install_command_uses_each_managers_own_package_name() {
        for (tool, os, managers, expected) in [
            ("fd", "linux", &["apt"], "sudo apt install fd-find"),
            ("fd", "linux", &["dnf"], "sudo dnf install fd-find"),
            ("fd", "linux", &["pacman"], "sudo pacman -S fd"),
            ("node", "linux", &["apt"], "sudo apt install nodejs"),
            ("go", "linux", &["apt"], "sudo apt install golang-go"),
            ("go", "linux", &["dnf"], "sudo dnf install golang"),
            ("dig", "macos", &["brew"], "brew install bind"),
            ("ps", "linux", &["pacman"], "sudo pacman -S procps-ng"),
            ("xargs", "linux", &["apt"], "sudo apt install findutils"),
            ("yq", "linux", &["pacman"], "sudo pacman -S go-yq"),
        ] {
            assert_eq!(hint(tool, os, managers).as_deref(), Some(expected));
        }
        assert_eq!(
            hint("go", "windows", &["choco"]).as_deref(),
            Some("choco install golang")
        );
        assert_eq!(
            hint("fd", "windows", &["winget"]).as_deref(),
            Some("winget install -e --id sharkdp.fd")
        );
    }

    #[test]
    fn test_install_info_names_the_command_when_the_package_installs_another_one() {
        let note = |tool, os, managers| install_info_for(tool, os, only(managers)).note;
        assert_eq!(
            note("fd", "linux", &["apt"]).as_deref(),
            Some("This installs the command as fdfind, not fd.")
        );
        assert_eq!(
            note("bat", "linux", &["apt"]).as_deref(),
            Some("This installs the command as batcat, not bat.")
        );
        assert_eq!(
            note("helix", "macos", &["brew"]).as_deref(),
            Some("This installs the command as hx, not helix.")
        );
        assert_eq!(note("fd", "macos", &["brew"]), None);
        assert_eq!(
            note("moc", "linux", &["apt"]).as_deref(),
            Some("This installs the command as mocp, not moc.")
        );
        assert_eq!(
            note("imagemagick", "macos", &["brew"]).as_deref(),
            Some("This installs the command as magick, not imagemagick.")
        );
        // Arch's helix package is the one that keeps the name.
        assert_eq!(note("helix", "linux", &["pacman"]), None);
    }

    #[test]
    fn test_install_info_has_no_command_when_the_manager_has_no_package() {
        // apt's yq is a different program, so the Python one is not offered
        for (tool, os, managers) in [
            ("strace", "macos", &["brew"]),
            ("yq", "linux", &["apt"]),
            // winget searches by id, so a bare command name is never assumed there
            ("htop", "windows", &["winget"]),
        ] {
            let info = install_info_for(tool, os, only(managers));
            assert_eq!(info.command, None, "{tool}");
            assert_eq!(info.unpackaged, managers.to_vec(), "{tool}");
            assert!(info.url.is_some(), "{tool}");
        }
    }

    #[test]
    fn test_install_info_tries_the_next_manager_on_macos_and_windows() {
        assert_eq!(
            hint("traceroute", "macos", &["brew", "port"]).as_deref(),
            Some("sudo port install traceroute")
        );
        assert_eq!(
            hint("grep", "windows", &["winget", "scoop"]).as_deref(),
            Some("scoop install grep")
        );
        let info = install_info_for("strace", "macos", only(&["brew", "port"]));
        assert_eq!(info.unpackaged, ["brew", "port"]);
    }

    #[test]
    fn test_install_info_keeps_to_the_system_manager_on_linux() {
        // Debian ships a game called pacman, so a second manager on PATH proves nothing.
        let info = install_info_for("terraform", "linux", only(&["apt", "pacman"]));
        assert_eq!(info.command, None);
        assert_eq!(info.unpackaged, ["apt"]);
    }

    #[test]
    fn test_install_info_uses_the_database_package_name_and_url() {
        let info = install_info_for("rg", "macos", only(&["brew"]));
        assert_eq!(info.command.as_deref(), Some("brew install ripgrep"));
        assert!(
            info.url
                .as_deref()
                .is_some_and(|url| url.starts_with("http"))
        );
    }

    #[test]
    fn test_install_info_defaults_the_package_to_the_command_name() {
        let info = install_info_for("btop", "linux", only(&["apt"]));
        assert_eq!(info.command.as_deref(), Some("sudo apt install btop"));
    }

    #[test]
    fn test_install_info_is_empty_for_a_tool_outside_the_database() {
        let info = install_info_for("not-a-real-tool-xyz", "macos", only(&["brew"]));
        assert_eq!(info, InstallInfo::default());
    }

    #[test]
    fn test_tool_table_names_only_known_managers_and_plain_package_names() {
        let managers: Vec<&str> = ["macos", "linux", "windows"]
            .iter()
            .flat_map(|os| package_managers(os))
            .map(|(manager, _)| *manager)
            .collect();
        let plain = |word: &str| {
            !word.is_empty()
                && !word.starts_with('-')
                && word
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-+@".contains(c))
        };
        let tools = database::get_all_tools();
        assert_eq!(tools.len(), 134);
        for tool in tools {
            let name = &tool.name;
            // A misspelled manager would be ignored and the command name printed instead.
            for manager in tool.packages.keys().chain(tool.binaries.keys()) {
                assert!(managers.contains(&manager.as_str()), "{name}: {manager}");
            }
            for manager in &managers {
                if let Some(package) = tool.package_for(manager) {
                    assert!(plain(package), "{name} {manager}: {package:?}");
                    assert!(plain(tool.command_from(manager)), "{name} {manager}");
                }
            }
        }
    }

    #[cfg(unix)]
    mod targets {
        use super::*;
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;

        fn make_dir_with_tool(label: &str) -> (PathBuf, PathBuf) {
            let dir = std::env::temp_dir().join(format!(
                "start-tui-target-{}-{}",
                std::process::id(),
                label
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let tool = dir.join("some-tool");
            std::fs::write(&tool, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
            (dir, tool)
        }

        #[test]
        fn test_probe_target_accepts_a_path_inside_a_path_directory() {
            let (dir, tool) = make_dir_with_tool("inside");
            let target = resolve_probe_target(tool.to_str().unwrap(), std::slice::from_ref(&dir));
            assert_eq!(target, Some(dir.canonicalize().unwrap().join("some-tool")));
        }

        #[test]
        fn test_probe_target_refuses_a_path_outside_every_path_directory() {
            let (_dir, tool) = make_dir_with_tool("outside");
            let (other_dir, _) = make_dir_with_tool("other");
            assert_eq!(
                resolve_probe_target(tool.to_str().unwrap(), &[other_dir]),
                None
            );
            assert_eq!(resolve_probe_target(tool.to_str().unwrap(), &[]), None);
        }

        #[test]
        fn test_probe_target_refuses_a_directory_and_a_missing_file() {
            let (dir, _tool) = make_dir_with_tool("kinds");
            let parent = dir.parent().unwrap().to_path_buf();
            assert_eq!(resolve_probe_target(dir.to_str().unwrap(), &[parent]), None);
            assert_eq!(
                resolve_probe_target(dir.join("missing").to_str().unwrap(), &[dir]),
                None
            );
        }

        #[test]
        fn test_probe_command_does_not_run_a_path_that_is_not_on_path() {
            let (dir, tool) = make_dir_with_tool("not-on-path");
            std::fs::write(&tool, "#!/bin/sh\necho 'ran anyway'\n").unwrap();
            assert_eq!(
                probe_command(tool.to_str().unwrap()),
                ToolDetails::default()
            );
            drop(dir);
        }
    }

    // ── details cache ────────────────────────────────────────────────

    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    fn fake_details(command: &str) -> ToolDetails {
        ToolDetails {
            version: Some(format!("{command} 1.0")),
            ..ToolDetails::default()
        }
    }

    fn wait_for_details(cache: &mut DetailsCache, command: &str) {
        let give_up = Instant::now() + Duration::from_secs(2);
        while cache.details(command).is_none() {
            assert!(Instant::now() < give_up, "probe result never arrived");
            cache.refresh(
                Some((command, true)),
                Instant::now() + Duration::from_secs(60),
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn test_cache_waits_for_the_selection_to_settle_before_probing() {
        static PROBES: AtomicUsize = AtomicUsize::new(0);
        fn probe(command: &str) -> ToolDetails {
            PROBES.fetch_add(1, Ordering::SeqCst);
            fake_details(command)
        }
        let mut cache = DetailsCache::with_lookups(probe, install_info, Duration::from_millis(150));
        let start = Instant::now();

        cache.refresh(Some(("git", true)), start);
        cache.refresh(Some(("git", true)), start + Duration::from_millis(100));
        thread::sleep(Duration::from_millis(50));
        assert_eq!(
            PROBES.load(Ordering::SeqCst),
            0,
            "probed before the debounce"
        );

        cache.refresh(Some(("git", true)), start + Duration::from_millis(150));
        wait_for_details(&mut cache, "git");
        assert_eq!(PROBES.load(Ordering::SeqCst), 1);
        assert_eq!(
            cache
                .details("git")
                .and_then(|details| details.version.as_deref()),
            Some("git 1.0")
        );
    }

    #[test]
    fn test_cache_never_probes_a_tool_the_cursor_only_passed_over() {
        static PROBED_PASSED_OVER: AtomicUsize = AtomicUsize::new(0);
        fn probe(command: &str) -> ToolDetails {
            if command == "passing" {
                PROBED_PASSED_OVER.fetch_add(1, Ordering::SeqCst);
            }
            fake_details(command)
        }
        let mut cache = DetailsCache::with_lookups(probe, install_info, Duration::from_millis(150));
        let start = Instant::now();

        cache.refresh(Some(("passing", true)), start);
        cache.refresh(Some(("settled", true)), start + Duration::from_millis(100));
        cache.refresh(Some(("settled", true)), start + Duration::from_millis(250));
        wait_for_details(&mut cache, "settled");

        assert_eq!(PROBED_PASSED_OVER.load(Ordering::SeqCst), 0);
        assert!(cache.details("passing").is_none());
    }

    #[test]
    fn test_cache_keeps_a_late_probe_with_the_tool_it_read_not_the_new_selection() {
        static RELEASE_SLOW: AtomicBool = AtomicBool::new(false);
        fn probe(command: &str) -> ToolDetails {
            if command == "old-category-tool" {
                let give_up = Instant::now() + Duration::from_secs(5);
                while !RELEASE_SLOW.load(Ordering::SeqCst) && Instant::now() < give_up {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            fake_details(command)
        }
        let mut cache = DetailsCache::with_lookups(probe, install_info, Duration::ZERO);
        let start = Instant::now();

        // The old category's tool is still being read when the selection moves on.
        cache.refresh(Some(("old-category-tool", true)), start);
        cache.refresh(Some(("new-category-tool", true)), start);
        wait_for_details(&mut cache, "new-category-tool");
        assert!(cache.details("old-category-tool").is_none());

        RELEASE_SLOW.store(true, Ordering::SeqCst);
        let give_up = Instant::now() + Duration::from_secs(2);
        while cache.details("old-category-tool").is_none() {
            assert!(Instant::now() < give_up, "the slow probe never finished");
            cache.refresh(Some(("new-category-tool", true)), start);
            thread::sleep(Duration::from_millis(5));
        }

        let version_of = |command: &str| {
            cache
                .details(command)
                .and_then(|details| details.version.clone())
        };
        assert_eq!(
            version_of("new-category-tool").as_deref(),
            Some("new-category-tool 1.0")
        );
        assert_eq!(
            version_of("old-category-tool").as_deref(),
            Some("old-category-tool 1.0")
        );
    }

    #[test]
    fn test_cache_probes_each_tool_once() {
        static PROBES: AtomicUsize = AtomicUsize::new(0);
        fn probe(command: &str) -> ToolDetails {
            PROBES.fetch_add(1, Ordering::SeqCst);
            fake_details(command)
        }
        let mut cache = DetailsCache::with_lookups(probe, install_info, Duration::ZERO);
        let start = Instant::now();

        // Many refreshes while the first probe is still in flight, then more after it lands.
        for _ in 0..20 {
            cache.refresh(Some(("git", true)), start);
        }
        wait_for_details(&mut cache, "git");
        for _ in 0..20 {
            cache.refresh(Some(("git", true)), start + Duration::from_secs(1));
        }
        assert_eq!(PROBES.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn test_cache_does_not_probe_a_missing_tool_and_looks_up_its_install_hint_once() {
        static PROBES: AtomicUsize = AtomicUsize::new(0);
        static LOOKUPS: AtomicUsize = AtomicUsize::new(0);
        fn probe(command: &str) -> ToolDetails {
            PROBES.fetch_add(1, Ordering::SeqCst);
            fake_details(command)
        }
        fn lookup(command: &str) -> InstallInfo {
            LOOKUPS.fetch_add(1, Ordering::SeqCst);
            InstallInfo {
                command: Some(format!("brew install {command}")),
                ..InstallInfo::default()
            }
        }
        let mut cache = DetailsCache::with_lookups(probe, lookup, Duration::ZERO);
        let start = Instant::now();

        for step in 0..5 {
            cache.refresh(Some(("btop", false)), start + Duration::from_secs(step));
        }
        thread::sleep(Duration::from_millis(50));
        cache.refresh(Some(("btop", false)), start + Duration::from_secs(10));

        assert_eq!(PROBES.load(Ordering::SeqCst), 0);
        assert_eq!(LOOKUPS.load(Ordering::SeqCst), 1);
        assert_eq!(
            cache
                .install("btop")
                .and_then(|info| info.command.as_deref()),
            Some("brew install btop")
        );
        assert!(cache.details("btop").is_none());
    }

    const IDLE: Duration = Duration::from_millis(100);

    #[test]
    fn test_cache_asks_to_be_woken_when_the_resting_selection_is_due() {
        let mut cache =
            DetailsCache::with_lookups(fake_details, install_info, Duration::from_millis(150));
        let start = Instant::now();
        cache.refresh(Some(("git", true)), start);

        // Never longer than the idle wait, so keys and resizes are handled as before.
        assert_eq!(cache.next_wait(start, IDLE), IDLE);
        assert_eq!(
            cache.next_wait(start + Duration::from_millis(100), IDLE),
            Duration::from_millis(50)
        );
        assert_eq!(
            cache.next_wait(start + Duration::from_millis(170), IDLE),
            Duration::ZERO
        );
    }

    #[test]
    fn test_cache_is_woken_often_only_while_the_selected_tool_is_being_read() {
        static RELEASE: AtomicBool = AtomicBool::new(false);
        fn probe(command: &str) -> ToolDetails {
            while !RELEASE.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(1));
            }
            fake_details(command)
        }
        let mut cache = DetailsCache::with_lookups(probe, install_info, Duration::ZERO);
        let start = Instant::now();

        cache.refresh(Some(("git", true)), start);
        assert_eq!(cache.next_wait(start, IDLE), Duration::from_millis(10));

        // Another row is waiting for its own debounce, not for the first one's probe.
        cache.debounce = Duration::from_millis(150);
        cache.refresh(Some(("vim", true)), start);
        assert_eq!(cache.next_wait(start, IDLE), IDLE);
        cache.refresh(Some(("git", true)), start);
        assert_eq!(cache.next_wait(start, IDLE), Duration::from_millis(10));

        RELEASE.store(true, Ordering::SeqCst);
        wait_for_details(&mut cache, "git");
        assert_eq!(cache.next_wait(Instant::now(), IDLE), IDLE);
    }

    #[test]
    fn test_cache_leaves_the_idle_wait_alone_when_there_is_nothing_to_read() {
        let mut cache = DetailsCache::with_lookups(fake_details, install_info, Duration::ZERO);
        let now = Instant::now();
        assert_eq!(cache.next_wait(now, IDLE), IDLE);

        cache.refresh(Some(("btop", false)), now);
        assert_eq!(cache.next_wait(now, IDLE), IDLE);

        cache.refresh(None, now);
        assert_eq!(cache.next_wait(now, IDLE), IDLE);
    }

    #[test]
    fn test_cache_with_no_selection_does_nothing() {
        static PROBES: AtomicUsize = AtomicUsize::new(0);
        fn probe(command: &str) -> ToolDetails {
            PROBES.fetch_add(1, Ordering::SeqCst);
            fake_details(command)
        }
        let mut cache = DetailsCache::with_lookups(probe, install_info, Duration::ZERO);
        cache.refresh(None, Instant::now());
        thread::sleep(Duration::from_millis(30));
        cache.refresh(None, Instant::now() + Duration::from_secs(1));
        assert_eq!(PROBES.load(Ordering::SeqCst), 0);
    }

    fn text(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn test_details_lines_show_version_then_indented_help() {
        let details = ToolDetails {
            version: Some("git version 2.50.0".to_string()),
            help: vec![
                "usage: git [options]".to_string(),
                "  -v  verbose".to_string(),
            ],
            ..ToolDetails::default()
        };
        assert_eq!(
            text(&details_lines(Some(&details), &Theme::default())),
            vec![
                "Version: git version 2.50.0",
                "",
                "Help:",
                "  usage: git [options]",
                "    -v  verbose",
                "",
            ]
        );
    }

    #[test]
    fn test_details_lines_show_only_the_start_of_a_long_help_text() {
        let details = ToolDetails {
            help: (1..=20)
                .map(|number| format!("{number:0>width$}", width = LINE_WIDTH_LIMIT + 5))
                .collect(),
            ..ToolDetails::default()
        };
        let lines = text(&details_lines(Some(&details), &Theme::default()));
        // "Help:", the snippet and a blank line.
        assert_eq!(lines.len(), HELP_LINE_LIMIT + 2);
        assert_eq!(lines[1].len(), LINE_WIDTH_LIMIT + 2);
    }

    #[test]
    fn test_details_lines_with_only_help_omit_the_version_row() {
        let details = ToolDetails {
            help: vec!["usage: tool".to_string()],
            ..ToolDetails::default()
        };
        assert_eq!(
            text(&details_lines(Some(&details), &Theme::default())),
            vec!["Help:", "  usage: tool", ""]
        );
    }

    #[test]
    fn test_details_lines_say_when_the_tool_printed_nothing() {
        assert_eq!(
            text(&details_lines(
                Some(&ToolDetails::default()),
                &Theme::default()
            )),
            vec!["No --version or --help output"]
        );
    }

    #[test]
    fn test_details_lines_show_a_placeholder_while_the_probe_runs() {
        assert_eq!(
            text(&details_lines(None, &Theme::default())),
            vec!["Reading version and help..."]
        );
    }

    #[test]
    fn test_install_lines_show_command_and_project_link() {
        let info = InstallInfo {
            command: Some("brew install ripgrep".to_string()),
            url: Some("https://github.com/BurntSushi/ripgrep".to_string()),
            ..InstallInfo::default()
        };
        assert_eq!(
            text(&install_lines(Some(&info), &Theme::default())),
            vec![
                "Install with:",
                "  brew install ripgrep",
                "",
                "https://github.com/BurntSushi/ripgrep",
                "",
            ]
        );
    }

    #[test]
    fn test_install_lines_explain_a_missing_package_manager() {
        let info = InstallInfo {
            url: Some("https://example.org/tool".to_string()),
            ..InstallInfo::default()
        };
        assert_eq!(
            text(&install_lines(Some(&info), &Theme::default())),
            vec![
                "No known package manager found on PATH. Install from the project page:",
                "https://example.org/tool",
                "",
            ]
        );
    }

    #[test]
    fn test_install_lines_show_the_command_name_note_under_the_command() {
        let info = InstallInfo {
            command: Some("sudo apt install fd-find".to_string()),
            note: Some("This installs the command as fdfind, not fd.".to_string()),
            ..InstallInfo::default()
        };
        assert_eq!(
            text(&install_lines(Some(&info), &Theme::default())),
            vec![
                "Install with:",
                "  sudo apt install fd-find",
                "This installs the command as fdfind, not fd.",
                "",
            ]
        );
    }

    #[test]
    fn test_install_lines_name_the_managers_that_have_no_package() {
        let lines = |unpackaged: Vec<&'static str>| {
            let info = InstallInfo {
                unpackaged,
                url: Some("https://example.org/tool".to_string()),
                ..InstallInfo::default()
            };
            text(&install_lines(Some(&info), &Theme::default()))[0].clone()
        };
        assert_eq!(
            lines(vec!["brew"]),
            "No brew package for this tool. Install from the project page:"
        );
        assert_eq!(
            lines(vec!["winget", "scoop", "choco"]),
            "No winget, scoop or choco package for this tool. Install from the project page:"
        );
    }

    #[test]
    fn test_install_lines_are_empty_without_a_hint() {
        assert!(install_lines(None, &Theme::default()).is_empty());
        assert!(install_lines(Some(&InstallInfo::default()), &Theme::default()).is_empty());
    }
}
