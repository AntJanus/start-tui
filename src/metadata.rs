use crate::database::{self, ToolMetadata};
use crate::tool_details;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// What a formatted manual page can put between a name and its description: macOS pages mostly
/// print an en dash, others a hyphen-minus (one or two), a hyphen, a minus sign or an em dash.
const NAME_DASHES: [&str; 6] = ["-", "--", "–", "‐", "−", "—"];

/// Main entry point: attempts database lookup, then man page, then --help
pub fn get_metadata(command: &str) -> Option<ToolMetadata> {
    // First try built-in database (instant, rich data)
    if let Some(metadata) = database::lookup_tool(command) {
        return Some(metadata);
    }

    // Fall back to man page extraction
    if let Some(description) = extract_man_description(command) {
        let category = infer_category(&description);
        return Some(ToolMetadata {
            name: command.to_string(),
            description,
            category,
            ..ToolMetadata::default()
        });
    }

    // Fall back to --help extraction
    if let Some(description) = extract_help_description(command, tool_details::PROBE_TIMEOUT) {
        let category = infer_category(&description);
        return Some(ToolMetadata {
            name: command.to_string(),
            description,
            category,
            ..ToolMetadata::default()
        });
    }

    None
}

/// Extract description from man page NAME section
pub fn extract_man_description(command: &str) -> Option<String> {
    // `--` so that a name starting with a dash is looked up, not read as an option.
    // macOS `man` runs the user's pager even into a pipe and wraps at 80 columns, which would
    // cut a long name line short. Sections 1, 8 and 6 hold commands; without the limit a tool
    // called `daemon` or `signal` is given the C library function's page.
    let output = Command::new("man")
        .args(["--", command])
        .env("MANPAGER", "cat")
        .env("MANWIDTH", "1000")
        .env("MANSECT", "1:8:6")
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    name_section_description(&String::from_utf8_lossy(&output.stdout), command)
}

/// The description of `command` in a formatted manual page: what follows the dash on a
/// "name, other-name - description" line in the first 50 lines. Bold and underline, printed as
/// overstrike, are removed first.
fn name_section_description(page: &str, command: &str) -> Option<String> {
    page.lines().take(50).find_map(|line| {
        let line = tool_details::sanitize_line(line);
        let words: Vec<&str> = line.split_whitespace().collect();
        let dash = words.iter().position(|word| NAME_DASHES.contains(word))?;
        let listed = words[..dash]
            .join(" ")
            .split(',')
            .any(|name| name.trim().eq_ignore_ascii_case(command));
        let description = words[dash + 1..].join(" ");
        (listed && !description.is_empty()).then_some(description)
    })
}

/// Extract description from --help output
/// Returns the first line of more than ten bytes that the tool printed to stdout
///
/// The tool is run once, with no input, and stopped after `timeout`. There is no `-h` retry:
/// for some tools that is a command rather than a request for help (`shutdown -h`).
pub fn extract_help_description(command: &str, timeout: Duration) -> Option<String> {
    let output = tool_details::run_probe(Path::new(command), "--help", timeout).ok()?;
    output
        .stdout
        .lines()
        .map(str::trim)
        .find(|line| line.len() > 10)
        .map(str::to_string)
}

/// Infer category from description text using keyword matching
pub fn infer_category(description: &str) -> String {
    let desc_lower = description.to_lowercase();

    // Editor keywords
    if desc_lower.contains("editor") || desc_lower.contains("edit") || desc_lower.contains("vim") {
        return "Editors".to_string();
    }

    // System keywords
    if desc_lower.contains("process")
        || desc_lower.contains("system")
        || desc_lower.contains("monitor")
        || desc_lower.contains("memory")
        || desc_lower.contains("disk")
    {
        return "System".to_string();
    }

    // Network keywords
    if desc_lower.contains("network")
        || desc_lower.contains("http")
        || desc_lower.contains("ssh")
        || desc_lower.contains("download")
        || desc_lower.contains("upload")
        || desc_lower.contains("dns")
        || desc_lower.contains("socket")
    {
        return "Network".to_string();
    }

    // DevTools keywords
    if desc_lower.contains("compiler")
        || desc_lower.contains("build")
        || desc_lower.contains("debug")
        || desc_lower.contains("package")
        || desc_lower.contains("version control")
        || desc_lower.contains("git")
    {
        return "DevTools".to_string();
    }

    // Shell keywords
    if desc_lower.contains("shell") || desc_lower.contains("command interpreter") {
        return "Shells".to_string();
    }

    // File manager keywords
    if desc_lower.contains("file manager")
        || desc_lower.contains("directory") && desc_lower.contains("browse")
    {
        return "FileManagers".to_string();
    }

    // Media keywords
    if desc_lower.contains("media")
        || desc_lower.contains("audio")
        || desc_lower.contains("video")
        || desc_lower.contains("image")
        || desc_lower.contains("player")
        || desc_lower.contains("music")
    {
        return "Media".to_string();
    }

    // Default category
    "Other".to_string()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::tool_details::test_scripts::{make_script, one_probe_at_a_time};
    use std::time::Instant;

    /// Long enough for a stand-in script to start, short enough to keep these tests quick.
    const SHORT: Duration = Duration::from_secs(1);

    fn describe(path: &Path, timeout: Duration) -> Option<String> {
        extract_help_description(path.to_str().unwrap(), timeout)
    }

    /// Processes recorded in the script's pid file that still exist, zombies included.
    fn still_running(script: &Path) -> Vec<String> {
        // A killed orphan is reaped by the system a moment later.
        std::thread::sleep(Duration::from_millis(100));
        let pids = std::fs::read_to_string(script.with_extension("pids")).unwrap();
        pids.split_whitespace()
            .filter(|pid| {
                Command::new("ps")
                    .args(["-o", "stat=", "-p", pid])
                    .output()
                    .unwrap()
                    .status
                    .success()
            })
            .map(str::to_string)
            .collect()
    }

    /// Text as `man` prints it in bold: each character, a backspace, the character again.
    fn bold(text: &str) -> String {
        text.chars()
            .map(|character| format!("{character}\u{8}{character}"))
            .collect()
    }

    #[test]
    fn test_man_description_reads_an_overstruck_macos_page() {
        let page = format!(
            "LS(1)  General Commands Manual  LS(1)\n\n{}\n     {} – list directory contents\n",
            bold("NAME"),
            bold("ls")
        );
        assert_eq!(
            name_section_description(&page, "ls").as_deref(),
            Some("list directory contents")
        );
    }

    #[test]
    fn test_man_description_finds_the_tool_among_several_names() {
        let page = "NAME\n     grep, egrep, fgrep – file pattern searcher\n";
        for command in ["grep", "egrep", "fgrep"] {
            assert_eq!(
                name_section_description(page, command).as_deref(),
                Some("file pattern searcher"),
                "{command}"
            );
        }
    }

    #[test]
    fn test_man_description_reads_a_plain_page() {
        let page = "NAME\n       git - the stupid content tracker\n";
        assert_eq!(
            name_section_description(page, "git").as_deref(),
            Some("the stupid content tracker")
        );
    }

    #[test]
    fn test_man_description_reads_a_double_hyphen_page() {
        let page = "NAME\n     piconv -- iconv(1), reinvented in perl\n";
        assert_eq!(
            name_section_description(page, "piconv").as_deref(),
            Some("iconv(1), reinvented in perl")
        );
    }

    #[test]
    fn test_man_description_ignores_a_page_about_another_name() {
        let page = "NAME\n     python - an interpreted language\n\n     Use python3 - like this\n";
        assert_eq!(name_section_description(page, "python3"), None);
    }

    #[test]
    fn test_help_description_is_the_first_substantial_line() {
        let _serial = one_probe_at_a_time();
        let path = make_script(
            "describe",
            r#"[ "$1" = "--help" ] && printf 'short\n\n  A stand-in tool for testing  \n'"#,
        );
        assert_eq!(
            describe(&path, tool_details::PROBE_TIMEOUT).as_deref(),
            Some("A stand-in tool for testing")
        );
    }

    #[test]
    fn test_help_description_never_tries_the_short_flag() {
        let _serial = one_probe_at_a_time();
        // For some tools `-h` is a command rather than a request for help (`shutdown -h`).
        let path = make_script(
            "describe-refused",
            r#"echo "$*" >> "$0.flags"
[ "$1" = "--help" ] && exit 1
echo "Did something nobody asked for""#,
        );
        let flags = path.with_extension("flags");
        let _ = std::fs::remove_file(&flags);
        assert_eq!(describe(&path, tool_details::PROBE_TIMEOUT), None);
        assert_eq!(std::fs::read_to_string(&flags).unwrap(), "--help\n");
    }

    #[test]
    fn test_help_description_skips_a_warning_printed_to_stderr() {
        let _serial = one_probe_at_a_time();
        let path = make_script(
            "describe-warning",
            r#"[ "$1" = "--help" ] && echo "a warning printed to stderr" >&2"#,
        );
        assert_eq!(describe(&path, tool_details::PROBE_TIMEOUT), None);
    }

    #[test]
    fn test_help_description_gives_up_on_a_hanging_tool_and_reaps_it() {
        let _serial = one_probe_at_a_time();
        let path = make_script("describe-hang", r#"echo $$ >> "$0.pids"; exec sleep 8"#);
        let started = Instant::now();
        assert_eq!(describe(&path, SHORT), None);
        assert!(started.elapsed() < Duration::from_secs(4));
        assert_eq!(still_running(&path), Vec::<String>::new());
    }

    #[test]
    fn test_help_description_stops_a_flooding_program_the_tool_left_behind() {
        let _serial = one_probe_at_a_time();
        let path = make_script("describe-left", r#"yes & echo $! >> "$0.pids""#);
        assert_eq!(describe(&path, SHORT), None);
        assert_eq!(still_running(&path), Vec::<String>::new());
    }

    #[test]
    fn test_help_description_keeps_a_capped_amount_of_flooded_output() {
        let _serial = one_probe_at_a_time();
        let path = make_script("describe-flood", "head -c 1000000 /dev/zero | tr '\\0' x");
        let description = describe(&path, tool_details::PROBE_TIMEOUT).unwrap();
        assert_eq!(description.len(), 64 * 1024);
    }
}
