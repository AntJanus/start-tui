//! Reading the commands out of `start-tui help`, shared by the test files that compare them.

use std::collections::BTreeSet;

/// The words after `start-tui` on a line, up to the first placeholder: `add <cmd>` gives `add`,
/// `--version, -V` gives `--version` and `-V`.
pub fn command_words(line: &str) -> Vec<String> {
    line.trim()
        .strip_prefix("start-tui ")
        .map(|rest| {
            rest.split_whitespace()
                .take_while(|word| !word.starts_with('<') && *word != "--")
                .map(|word| word.trim_end_matches(',').to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Every command the usage text lists.
#[cfg(unix)]
pub fn listed_commands(usage: &str) -> BTreeSet<String> {
    usage
        .lines()
        .filter(|line| line.starts_with("  start-tui "))
        .flat_map(|line| {
            command_words(line.split("  ").find(|part| !part.is_empty()).unwrap_or(""))
        })
        .collect()
}
