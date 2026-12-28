//! Shell history: which commands the user has run, read from the files the supported shells
//! keep.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The most bytes read from the end of one history file, about the last 25,000 commands.
/// A history can run to hundreds of megabytes, and the newest part says what is run now.
/// Reading and counting 4 MiB of 100,000 lines took 11 ms on a first run that takes 4 ms; a quarter of
/// that took a quarter of the time (measured 2026-12-27, release build).
const HISTORY_TAIL_BYTES: u64 = 1 << 20;

/// zsh writes the bytes it keeps for itself as this marker followed by the byte XOR 32.
const ZSH_META: u8 = 0x83;

/// How often each of the `wanted` command names was run, from the history files the supported
/// shells keep: `~/.zsh_history`, `~/.bash_history` and, on Windows, PowerShell's. At most the
/// last [`HISTORY_TAIL_BYTES`] of each file are read.
///
/// Only the names asked for are counted and returned, and only those with a count above zero:
/// nothing else the history holds is kept. A file that is missing or cannot be read adds
/// nothing, and a line that is not text costs that line only.
pub fn command_use(wanted: &[String]) -> HashMap<String, u64> {
    let home = crate::user_dirs::home_dir();
    // `%APPDATA%` on Windows, the only platform where PSReadLine saves under it.
    let app_data = if cfg!(windows) {
        crate::user_dirs::config_dir()
    } else {
        None
    };

    command_use_from(home.as_deref(), app_data.as_deref(), wanted)
}

/// `command_use` with the folders named, so tests can supply their own.
fn command_use_from(
    home: Option<&Path>,
    app_data: Option<&Path>,
    wanted: &[String],
) -> HashMap<String, u64> {
    let mut counts: HashMap<&[u8], u64> = wanted.iter().map(|name| (name.as_bytes(), 0)).collect();
    for_each_command(home, app_data, &mut |command| {
        if let Some(count) = counts.get_mut(command) {
            *count += 1;
        }
    });
    counts
        .into_iter()
        .filter(|&(_, count)| count > 0)
        .filter_map(|(name, count)| Some((String::from_utf8(name.to_vec()).ok()?, count)))
        .collect()
}

/// Call `found` with the command word of every command in the history files, once per run.
fn for_each_command(home: Option<&Path>, app_data: Option<&Path>, found: &mut impl FnMut(&[u8])) {
    if let Some(home) = home {
        for (file_name, shell) in [(".zsh_history", Shell::Zsh), (".bash_history", Shell::Bash)] {
            let Some(tail) = read_logged(&home.join(file_name), file_name) else {
                continue;
            };
            for_each_entry(&tail.bytes, shell, |entry| {
                for_each_command_word(entry, found);
            });
        }
    }

    if let Some(app_data) = app_data {
        for path in powershell_history_files(app_data) {
            if let Some(tail) = read_logged(&path, "powershell") {
                // One badly encoded entry must not cost the rest of the file.
                for name in powershell_command_names(&String::from_utf8_lossy(&tail.bytes)) {
                    found(name.as_bytes());
                }
            }
        }
    }
}

/// The end of a history file.
struct Tail {
    /// Whole lines only.
    bytes: Vec<u8>,
    /// How many bytes of older history were left unread.
    unread: u64,
}

/// `read_tail` of the most that is read, saying in the debug log how much was and was not.
/// `label` is a fixed name, never the content.
fn read_logged(path: &Path, label: &str) -> Option<Tail> {
    let tail = read_tail(path, HISTORY_TAIL_BYTES);
    crate::diagnostics::log(|| match &tail {
        Some(tail) => format!(
            "history read file={label} bytes={} unread={}",
            tail.bytes.len(),
            tail.unread
        ),
        None => format!("history skipped file={label}"),
    });
    tail
}

/// The last `limit` bytes of the file, from the start of a line. `None` when it is not a
/// regular file or cannot be read: a first run must not fail over history.
fn read_tail(path: &Path, limit: u64) -> Option<Tail> {
    let mut file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    // Not a pipe or a device, which could block or never end.
    if !metadata.is_file() {
        return None;
    }
    let unread = metadata.len().saturating_sub(limit);
    file.seek(SeekFrom::Start(unread)).ok()?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    if unread > 0 {
        // The cut landed inside a line: drop what is left of it.
        let first_line_end = bytes.iter().position(|&byte| byte == b'\n');
        bytes.drain(..first_line_end.map_or(bytes.len(), |end| end + 1));
    }
    Some(Tail { bytes, unread })
}

#[derive(Clone, Copy)]
enum Shell {
    Zsh,
    Bash,
}

/// Call `found` with each history entry, as the command line it holds.
///
/// zsh history is bytes, not text: it escapes some bytes (`unmetafy`), so a curly quote is
/// not UTF-8 as written, and it saves a command typed over several lines with a backslash
/// ending every line but the last. `: <time>:<seconds>;` starts an entry when the extended
/// format is on. bash keeps one command per line, and with `HISTTIMEFORMAT` a `#<time>`
/// line before each. An entry is not required to be text.
fn for_each_entry(bytes: &[u8], shell: Shell, mut found: impl FnMut(&[u8])) {
    let mut joined: Vec<u8> = Vec::new();
    let mut continuing = false;

    for line in bytes.split(|&byte| byte == b'\n') {
        match shell {
            Shell::Bash => {
                if !is_bash_timestamp(line) {
                    found(line);
                }
            }
            Shell::Zsh => {
                // Line by line: the bytes zsh escapes are never a newline or a backslash.
                let line = unmetafy(line);
                let line = if continuing {
                    &line
                } else {
                    strip_extended_prefix(&line)
                };
                if ends_with_continuation(line) {
                    joined.extend_from_slice(&line[..line.len() - 1]);
                    joined.push(b'\n');
                    continuing = true;
                } else if continuing {
                    joined.extend_from_slice(line);
                    found(&joined);
                    joined.clear();
                    continuing = false;
                } else {
                    found(line);
                }
            }
        }
    }
    // The file ends inside a command typed over several lines.
    if continuing {
        found(&joined);
    }
}

/// Undo zsh's escaping: `0x83` followed by a byte stands for that byte XOR 32. This has to
/// happen on the bytes, before anything decodes them as UTF-8: a curly quote (`E2 80 99`) is
/// written `E2 83 A0 83 B9`.
fn unmetafy(bytes: &[u8]) -> Cow<'_, [u8]> {
    if !bytes.contains(&ZSH_META) {
        return Cow::Borrowed(bytes);
    }
    let mut plain = Vec::with_capacity(bytes.len());
    let mut remaining = bytes.iter();
    while let Some(&byte) = remaining.next() {
        if byte == ZSH_META {
            // A marker with nothing after it is a file cut off there.
            if let Some(&escaped) = remaining.next() {
                plain.push(escaped ^ 32);
            }
        } else {
            plain.push(byte);
        }
    }
    Cow::Owned(plain)
}

/// The command line after `: <digits>:<digits>;`, or the line as it is.
fn strip_extended_prefix(line: &[u8]) -> &[u8] {
    fn after_digits(bytes: &[u8]) -> Option<&[u8]> {
        let digits = bytes
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        (digits > 0).then(|| &bytes[digits..])
    }
    line.strip_prefix(b": ")
        .and_then(after_digits)
        .and_then(|rest| rest.strip_prefix(b":"))
        .and_then(after_digits)
        .and_then(|rest| rest.strip_prefix(b";"))
        .unwrap_or(line)
}

/// True when the line ends in a backslash that is not itself escaped.
fn ends_with_continuation(line: &[u8]) -> bool {
    let backslashes = line.iter().rev().take_while(|&&byte| byte == b'\\').count();
    backslashes % 2 == 1
}

/// bash writes `#<seconds since 1970>` before each command when `HISTTIMEFORMAT` is set.
fn is_bash_timestamp(line: &[u8]) -> bool {
    line.strip_prefix(b"#")
        .is_some_and(|digits| !digits.is_empty() && digits.iter().all(u8::is_ascii_digit))
}

/// Words that run the command after them: `sudo` and its kind, the keywords that start a
/// command (`then`, `do`, `!`), each with the options that take a value as a separate word.
const PREFIXES: &[(&str, &[&str])] = &[
    (
        "sudo",
        &[
            "-u", "-g", "-h", "-p", "-C", "-D", "-R", "-T", "-U", "-r", "-t",
        ],
    ),
    ("doas", &["-u", "-C"]),
    ("env", &["-u", "-C"]),
    ("exec", &["-a"]),
    ("nohup", &[]),
    ("time", &[]),
    ("!", &[]),
    ("{", &[]),
    ("if", &[]),
    ("elif", &[]),
    ("else", &[]),
    ("then", &[]),
    ("while", &[]),
    ("until", &[]),
    ("do", &[]),
];

/// What the next word of a command line is. The `&[&str]` are the options of the prefix
/// being looked through that take a value as the word after them.
#[derive(Clone, Copy)]
enum Next {
    /// The start of a command: an assignment, a prefix or the command itself.
    Command,
    /// After a prefix such as `sudo`: its options, then the command.
    AfterPrefix(&'static [&'static str]),
    /// The value of one of the prefix's options.
    OptionValue(&'static [&'static str]),
    /// The arguments, which name no command.
    Arguments,
}

/// Call `found` with the command word of each simple command in one history entry: the first
/// word of the line and of each part after `|`, `&`, `;`, a newline, a parenthesis or a
/// backtick, looking through assignments (`FOO=1 jq`), prefixes (`sudo`, `env`, `time`,
/// `then`) and a path (`/usr/bin/rg` is `rg`).
///
/// This is not a shell: it reads quotes, backslashes and `#` comments and nothing more. It
/// misses a tool run through an alias or a function (`g` for `git`), through another command
/// (`xargs rg`, `watch htop`, `ssh host htop`, `sh -c "htop"`, `find -exec`, `command fd`),
/// from the text of a here-document, or after an option of a prefix that takes a value and is
/// not listed (`env -S`). It also counts words that are not commands (`done`, `}`), which
/// match no tool.
fn for_each_command_word(entry: &[u8], found: &mut impl FnMut(&[u8])) {
    let mut lexer = Lexer::new(entry);
    let mut next = Next::Command;
    // The text of the arguments is not wanted: only where they end.
    while let Some(token) = lexer.next(!matches!(next, Next::Arguments)) {
        next = match (token, next) {
            (Token::Break, _) => Next::Command,
            (Token::Word(_), Next::Arguments) => Next::Arguments,
            (Token::Word(_), Next::OptionValue(options)) => Next::AfterPrefix(options),
            (Token::Word(word), Next::AfterPrefix(options))
                if word.len() > 1 && word.starts_with(b"-") =>
            {
                if options.iter().any(|option| option.as_bytes() == word) {
                    Next::OptionValue(options)
                } else {
                    Next::AfterPrefix(options)
                }
            }
            (Token::Word(word), current) => at_command(word, current, found),
        };
    }
}

/// The state after `word`, which stands where a command may: an assignment changes nothing, a
/// prefix lets the command come after it, and anything else is the command.
fn at_command(word: &[u8], current: Next, found: &mut impl FnMut(&[u8])) -> Next {
    if is_assignment(word) {
        return current;
    }
    if let Some((_, options)) = PREFIXES
        .iter()
        .find(|(prefix, _)| prefix.as_bytes() == word)
    {
        return Next::AfterPrefix(options);
    }
    let name = word.rsplit(|&byte| byte == b'/').next().unwrap_or(word);
    if !name.is_empty() {
        found(name);
    }
    Next::Arguments
}

/// `NAME=value`, which sets a variable for the command after it.
fn is_assignment(word: &[u8]) -> bool {
    let Some(equals) = word.iter().position(|&byte| byte == b'=') else {
        return false;
    };
    let name = word[..equals].strip_suffix(b"+").unwrap_or(&word[..equals]);
    name.first()
        .is_some_and(|&byte| byte.is_ascii_alphabetic() || byte == b'_')
        && name
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

enum Token<'a> {
    /// A word with its quotes and backslashes removed.
    Word(&'a [u8]),
    /// `|`, `&`, `;`, a newline, a parenthesis or a backtick: a new command may follow.
    Break,
}

/// Splits one entry into words and breaks, the way a shell would. A quote still open at the
/// end ends there, with the word so far.
struct Lexer<'a> {
    entry: &'a [u8],
    index: usize,
    /// The text of a word that had quotes or backslashes in it.
    unquoted: Vec<u8>,
}

/// Bytes that end an unquoted word, or change how the rest of it is read.
const fn special_bytes() -> [bool; 256] {
    let mut table = [false; 256];
    let specials = b" \t\r\n;|&()`'\"\\";
    let mut position = 0;
    while position < specials.len() {
        table[specials[position] as usize] = true;
        position += 1;
    }
    table
}
static SPECIAL: [bool; 256] = special_bytes();

impl<'a> Lexer<'a> {
    fn new(entry: &'a [u8]) -> Self {
        Self {
            entry,
            index: 0,
            unquoted: Vec::new(),
        }
    }

    /// The next token. With `keep_text` false a word that needed unquoting comes back empty:
    /// it is still read, to find where it ends, but its text is not wanted.
    fn next(&mut self, keep_text: bool) -> Option<Token<'_>> {
        loop {
            let byte = *self.entry.get(self.index)?;
            match byte {
                b' ' | b'\t' | b'\r' => self.index += 1,
                b'\n' | b';' | b'|' | b'&' | b'(' | b')' | b'`' => {
                    self.index += 1;
                    return Some(Token::Break);
                }
                b'#' => {
                    // A comment: the rest of the line.
                    while self
                        .entry
                        .get(self.index)
                        .is_some_and(|&byte| byte != b'\n')
                    {
                        self.index += 1;
                    }
                }
                _ => return Some(self.word(keep_text)),
            }
        }
    }

    fn word(&mut self, keep_text: bool) -> Token<'_> {
        let entry = self.entry;
        let start = self.index;
        let mut end = start;
        // Most words are plain: they are a slice of the entry.
        while end < entry.len() {
            let byte = entry[end];
            if !SPECIAL[usize::from(byte)] || (byte == b'&' && Self::redirects(entry, end)) {
                end += 1;
            } else {
                break;
            }
        }
        if !matches!(entry.get(end), Some(b'\'' | b'"' | b'\\')) {
            self.index = end;
            return Token::Word(&entry[start..end]);
        }

        self.unquoted.clear();
        if keep_text {
            self.unquoted.extend_from_slice(&entry[start..end]);
        }
        let mut quote: Option<u8> = None;
        let mut index = end;
        while index < entry.len() {
            let byte = entry[index];
            index += 1;
            let kept = match (quote, byte) {
                (Some(b'\''), b'\'') | (Some(b'"'), b'"') => {
                    quote = None;
                    None
                }
                (Some(b'"'), b'\\') => match entry.get(index) {
                    // Inside double quotes a backslash only escapes these.
                    Some(&next @ (b'$' | b'`' | b'"' | b'\\')) => {
                        index += 1;
                        Some(next)
                    }
                    Some(b'\n') => {
                        index += 1;
                        None
                    }
                    _ => Some(byte),
                },
                (Some(_), _) => Some(byte),
                (None, b'\'' | b'"') => {
                    quote = Some(byte);
                    None
                }
                (None, b'\\') => match entry.get(index) {
                    Some(b'\n') => {
                        index += 1;
                        None
                    }
                    Some(&next) => {
                        index += 1;
                        Some(next)
                    }
                    None => None,
                },
                (None, b'&') if Self::redirects(entry, index - 1) => Some(byte),
                (None, byte) if SPECIAL[usize::from(byte)] => {
                    index -= 1;
                    break;
                }
                (None, _) => Some(byte),
            };
            if let (true, Some(kept)) = (keep_text, kept) {
                self.unquoted.push(kept);
            }
        }
        self.index = index;
        Token::Word(&self.unquoted)
    }

    /// True for the `&` of `2>&1` and `<&3`, which is part of a redirection.
    fn redirects(entry: &[u8], ampersand: usize) -> bool {
        ampersand
            .checked_sub(1)
            .is_some_and(|before| matches!(entry[before], b'>' | b'<'))
    }
}

/// PSReadLine writes one `<host name>_history.txt` per PowerShell host.
/// <https://learn.microsoft.com/en-us/powershell/module/psreadline/about/about_psreadline#command-history>
fn powershell_history_files(app_data: &Path) -> Vec<PathBuf> {
    let folder = app_data.join("Microsoft/Windows/PowerShell/PSReadLine");
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };

    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|file_name| file_name.to_str())
                .is_some_and(|file_name| file_name.ends_with("_history.txt"))
        })
        .collect()
}

/// The first word of each PSReadLine history entry.
///
/// An entry spanning several lines is saved with a backtick ending every line
/// but the last. PowerShell ignores case and a typed `.exe`, so both are
/// removed to match the tool database.
/// <https://github.com/PowerShell/PSReadLine/blob/master/PSReadLine/History.cs>
fn powershell_command_names(content: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut awaiting_command = true;

    for line in content.trim_start_matches('\u{feff}').lines() {
        let unfinished_line = line.strip_suffix('`');
        if awaiting_command
            && let Some(word) = unfinished_line.unwrap_or(line).split_whitespace().next()
        {
            let word = word.to_lowercase();
            names.push(word.strip_suffix(".exe").unwrap_or(&word).to_string());
            awaiting_command = false;
        }
        if unfinished_line.is_none() {
            awaiting_command = true;
        }
    }

    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    /// A home and an application-data folder of made-up history, removed on drop.
    struct HistoryFolders(PathBuf);

    impl HistoryFolders {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("start-tui-history-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn home(&self) -> PathBuf {
            self.0.join("home")
        }

        fn app_data(&self) -> PathBuf {
            self.0.join("app-data")
        }

        fn write_shell_history(&self, file_name: &str, content: impl AsRef<[u8]>) {
            std::fs::create_dir_all(self.home()).unwrap();
            std::fs::write(self.home().join(file_name), content).unwrap();
        }

        fn write_powershell_history(&self, file_name: &str, content: impl AsRef<[u8]>) {
            let folder = self
                .app_data()
                .join("Microsoft/Windows/PowerShell/PSReadLine");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(file_name), content).unwrap();
        }

        /// The command words read, each once and sorted: history order carries no meaning.
        fn read(&self) -> Vec<String> {
            let mut commands = BTreeSet::new();
            for_each_command(Some(&self.home()), Some(&self.app_data()), &mut |word| {
                // A word that is not text is no tool, and is left out here as it is when counting.
                if let Ok(word) = std::str::from_utf8(word) {
                    commands.insert(word.to_string());
                }
            });
            commands.into_iter().collect()
        }

        fn uses(&self, wanted: &[&str]) -> BTreeMap<String, u64> {
            let wanted: Vec<String> = wanted.iter().map(ToString::to_string).collect();
            command_use_from(Some(&self.home()), Some(&self.app_data()), &wanted)
                .into_iter()
                .collect()
        }
    }

    impl Drop for HistoryFolders {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_read_shell_history_deduplicates() {
        let folders = HistoryFolders::new("dedup");
        folders.write_shell_history(".zsh_history", ": 1700000000:0;git status\nvim a\n");
        folders.write_shell_history(".bash_history", "git log\nhtop\n");
        folders.write_powershell_history("ConsoleHost_history.txt", "git pull\r\nhtop\r\n");

        assert_eq!(folders.read(), ["git", "htop", "vim"]);
    }

    #[test]
    fn test_powershell_multi_line_entry_counts_its_first_command_only() {
        let folders = HistoryFolders::new("multiline");
        folders.write_powershell_history(
            "ConsoleHost_history.txt",
            "docker run `\r\n  --rm `\r\n  alpine\r\n`\r\nforeach ($item in $items) {`\r\n  $item`\r\n}\r\nrg todo\r\n",
        );

        assert_eq!(folders.read(), ["docker", "foreach", "rg"]);
    }

    #[test]
    fn test_powershell_multi_line_entry_may_start_with_an_empty_line() {
        let folders = HistoryFolders::new("leading-blank");
        folders
            .write_powershell_history("ConsoleHost_history.txt", "`\r\nlazygit`\r\n--version\r\n");

        assert_eq!(folders.read(), ["lazygit"]);
    }

    #[test]
    fn test_powershell_commands_ignore_case_exe_and_byte_order_mark() {
        let folders = HistoryFolders::new("spelling");
        folders.write_powershell_history(
            "ConsoleHost_history.txt",
            "\u{feff}Git status\r\nNVIM.EXE notes.md\r\n",
        );

        assert_eq!(folders.read(), ["git", "nvim"]);
    }

    #[test]
    fn test_powershell_history_of_every_host_is_read() {
        let folders = HistoryFolders::new("hosts");
        folders.write_powershell_history("ConsoleHost_history.txt", "git status\r\n");
        folders.write_powershell_history("Visual Studio Code Host_history.txt", "fzf\r\n");
        folders.write_powershell_history("notes.txt", "htop\r\n");

        assert_eq!(folders.read(), ["fzf", "git"]);
    }

    #[test]
    fn test_powershell_history_survives_a_line_that_is_not_utf8() {
        let folders = HistoryFolders::new("encoding");
        folders
            .write_powershell_history("ConsoleHost_history.txt", b"echo \xff\r\nbat README.md\r\n");

        assert_eq!(folders.read(), ["bat", "echo"]);
    }

    #[test]
    fn test_powershell_history_is_skipped_without_an_application_data_folder() {
        let folders = HistoryFolders::new("no-app-data");
        folders.write_shell_history(".bash_history", "git log\n");
        folders.write_powershell_history("ConsoleHost_history.txt", "htop\r\n");

        let wanted = ["git".to_string(), "htop".to_string()];
        let uses = command_use_from(Some(&folders.home()), None, &wanted);
        assert_eq!(uses, HashMap::from([("git".to_string(), 1)]));
    }

    #[test]
    fn test_missing_history_files_give_no_commands() {
        let folders = HistoryFolders::new("empty");

        assert!(folders.read().is_empty());
    }

    // ── zsh history is bytes, not text ────────────────────────────────

    /// What zsh writes for `byte`: the bytes it reserves for its own use (0x83 to 0x9f, and
    /// NUL) are 0x83 followed by the byte XOR 32.
    fn metafied(text: &str) -> Vec<u8> {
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

    #[test]
    fn test_unmetafy_undoes_the_bytes_zsh_wrote_as_0x83_and_the_byte_xor_32() {
        // A right curly quote is E2 80 99 in UTF-8: zsh writes 80 and 99 as 83 A0 and 83 B9.
        let written = [b'a', 0xe2, 0x83, 0xa0, 0x83, 0xb9, b'b'];
        assert_eq!(unmetafy(&written).as_ref(), "a\u{2019}b".as_bytes());
        // Nothing to undo: the same bytes, not a copy.
        assert!(matches!(unmetafy(b"git status"), Cow::Borrowed(_)));
        // 0x83 is a marker, so a cut-off file may end on one; it has no byte to undo.
        assert_eq!(unmetafy(&[b'a', 0x83]).as_ref(), b"a");
        // NUL is written as 83 20 and comes back.
        assert_eq!(unmetafy(&[0x83, 0x20]).as_ref(), [0u8]);
    }

    #[test]
    fn test_a_curly_quoted_command_does_not_hide_the_rest_of_the_zsh_history() {
        let folders = HistoryFolders::new("curly");
        let mut history = b": 1700000000:0;git status\n".to_vec();
        history.extend(metafied(
            ": 1700000001:0;echo \u{201c}hi\u{201d} \u{2019}there\u{2019}\n",
        ));
        history.extend(b": 1700000002:0;rg todo\n");
        folders.write_shell_history(".zsh_history", &history);
        // The bytes zsh wrote are not UTF-8 as they stand: the whole file used to be dropped.
        assert!(std::str::from_utf8(&history).is_err());

        assert_eq!(folders.read(), ["echo", "git", "rg"]);
    }

    #[test]
    fn test_an_accented_command_is_read_as_the_command_it_is() {
        let folders = HistoryFolders::new("accent");
        let mut history = metafied(": 1:0;caf\u{e9}-tool --help\n");
        history.extend(metafied(": 2:0;\u{2019}quoted\u{2019} arg\n"));
        folders.write_shell_history(".zsh_history", history);

        assert_eq!(folders.read(), ["caf\u{e9}-tool", "\u{2019}quoted\u{2019}"]);
    }

    #[test]
    fn test_a_line_that_is_not_utf8_costs_only_that_line() {
        let folders = HistoryFolders::new("bad-line");
        let mut history = b": 1:0;ls \xff\xfe\n".to_vec();
        history.extend(b": 2:0;\xc3\n");
        history.extend(b": 3:0;git status\n");
        history.extend(b"vim notes\n");
        folders.write_shell_history(".zsh_history", &history);
        folders.write_shell_history(".bash_history", b"\xff\xfe\nhtop\n");

        // `ls` still counts: only the bytes that are not text are lost, and a command word that
        // is not text is skipped.
        assert_eq!(folders.read(), ["git", "htop", "ls", "vim"]);
    }

    #[test]
    fn test_the_extended_format_and_semicolons_in_the_command() {
        let folders = HistoryFolders::new("extended");
        folders.write_shell_history(
            ".zsh_history",
            ": 1700000000:12;cd src; ls\n: 1700000001:0;git add . && git commit\nplain line\n:not extended\n",
        );

        assert_eq!(folders.read(), [":not", "cd", "git", "ls", "plain"]);
    }

    #[test]
    fn test_a_zsh_command_over_several_lines_is_one_entry() {
        let folders = HistoryFolders::new("multi-line");
        folders.write_shell_history(
            ".zsh_history",
            ": 1:0;for file in *; do\\\n  rg todo $file\\\ndone\n: 2:0;bat notes\n: 3:0;echo ends with two backslashes \\\\\n: 4:0;fd txt\n",
        );

        // The entry's lines are commands of their own, and the entry ends where the backslash
        // stops: `bat` starts an entry, and so does `fd` after a line ending in two.
        assert_eq!(folders.read(), ["bat", "done", "echo", "fd", "for", "rg"]);
    }

    #[test]
    fn test_a_cut_off_last_line_and_a_cut_off_character_are_read() {
        let folders = HistoryFolders::new("cut-off");
        let mut history = b": 1:0;git status\n: 2:0;rg caf".to_vec();
        history.push(0xc3);
        folders.write_shell_history(".zsh_history", &history);
        assert_eq!(folders.read(), ["git", "rg"]);

        // Cut off inside a multi-line command, and after a lone 0x83.
        folders.write_shell_history(".zsh_history", b": 1:0;fd x\\\nbat\n: 2:0;hx a\\");
        assert_eq!(folders.read(), ["bat", "fd", "hx"]);
        folders.write_shell_history(".zsh_history", b": 1:0;eza\n: 2:0;jq \x83");
        assert_eq!(folders.read(), ["eza", "jq"]);
    }

    #[test]
    fn test_bash_timestamp_comments_are_not_commands() {
        let folders = HistoryFolders::new("bash-timestamps");
        folders.write_shell_history(".bash_history", "#1700000000\ngit log\n#1700000001\nhtop\n");

        assert_eq!(folders.read(), ["git", "htop"]);
    }

    #[test]
    fn test_only_the_end_of_a_huge_history_is_read() {
        let folders = HistoryFolders::new("huge");
        let path = folders.home().join("history");
        std::fs::create_dir_all(folders.home()).unwrap();
        // 1000 lines of 10 bytes: `old000000\n` to `old000999\n`, then the one that matters.
        let mut history = String::new();
        for number in 0..1000 {
            history.push_str(&format!("old{number:06}\n"));
        }
        history.push_str("newest-tool\n");
        std::fs::write(&path, &history).unwrap();

        let tail = read_tail(&path, 100).expect("a regular file");

        assert!(tail.bytes.len() <= 100);
        assert_eq!(tail.unread, history.len() as u64 - 100);
        let text = String::from_utf8(tail.bytes).unwrap();
        // The line the cut landed in is dropped whole, and the newest line is there.
        assert!(text.starts_with("old"), "{text:?}");
        assert!(
            text.len() < 100 && text.ends_with("old000999\nnewest-tool\n"),
            "{text:?}"
        );
        let first_line = text.lines().next().unwrap();
        assert_eq!(first_line.len(), 9, "a half line was kept: {first_line:?}");

        // A file within the limit is read whole.
        let tail = read_tail(&path, 1 << 20).unwrap();
        assert_eq!((tail.bytes.len(), tail.unread), (history.len(), 0));
    }

    #[test]
    fn test_a_huge_history_file_gives_commands_from_its_end_only() {
        let folders = HistoryFolders::new("huge-read");
        let mut history = String::new();
        history.push_str(": 1:0;oldest-tool\n");
        // Larger than what is read at once.
        let filler = ": 2:0;filler-tool --with --some --arguments --to --take --room\n";
        for _ in 0..(HISTORY_TAIL_BYTES as usize / filler.len() + 10) {
            history.push_str(filler);
        }
        history.push_str(": 3:0;newest-tool\n");
        folders.write_shell_history(".zsh_history", &history);

        assert_eq!(folders.read(), ["filler-tool", "newest-tool"]);
    }

    // ── Which commands a line runs ────────────────────────────────────

    fn words(line: &str) -> Vec<String> {
        command_words(line.as_bytes())
    }

    fn command_words(entry: &[u8]) -> Vec<String> {
        let mut commands = Vec::new();
        for_each_command_word(entry, &mut |word| {
            commands.push(String::from_utf8_lossy(word).into_owned());
        });
        commands
    }

    #[test]
    fn test_the_command_of_each_simple_command_counts_after_a_pipe_and_or_and_semicolon() {
        assert_eq!(words("git status"), ["git"]);
        assert_eq!(
            words("cat a | rg x && fd y; bat z || jq . & eza\nhx"),
            ["cat", "rg", "fd", "bat", "jq", "eza", "hx"]
        );
        assert_eq!(words("  \tgit\tlog "), ["git"]);
        assert!(words("").is_empty() && words("   ").is_empty());
    }

    #[test]
    fn test_sudo_env_assignments_and_the_other_prefixes_are_looked_through() {
        assert_eq!(words("sudo rg x"), ["rg"]);
        assert_eq!(words("sudo -u root fd x"), ["fd"]);
        assert_eq!(words("sudo -E -- bat x"), ["bat"]);
        assert_eq!(words("sudo env FOO=1 BAR=2 jq ."), ["jq"]);
        assert_eq!(words("doas -u me hx"), ["hx"]);
        assert_eq!(words("env -u HOME eza"), ["eza"]);
        assert_eq!(words("FOO=1 BAR=\"a b\" jq ."), ["jq"]);
        assert_eq!(words("time -p fzf"), ["fzf"]);
        assert_eq!(words("exec -a name htop"), ["htop"]);
        assert_eq!(words("nohup fd x &"), ["fd"]);
        // Only an assignment: nothing runs.
        assert!(words("FOO=1").is_empty());
        // `sudo` alone, and `sudo` as an argument, are not a tool.
        assert_eq!(words("sudo"), Vec::<String>::new());
        assert_eq!(words("echo sudo rg"), ["echo"]);
    }

    #[test]
    fn test_a_path_to_a_tool_counts_as_the_tool() {
        assert_eq!(words("/usr/local/bin/rg x"), ["rg"]);
        assert_eq!(words("./hx notes"), ["hx"]);
        assert_eq!(words("~/.cargo/bin/fd"), ["fd"]);
        assert_eq!(words("sudo /usr/bin/bat x"), ["bat"]);
        assert!(words("/usr/bin/").is_empty());
    }

    #[test]
    fn test_an_argument_or_a_message_naming_a_tool_does_not_count() {
        assert_eq!(words("echo htop"), ["echo"]);
        assert_eq!(words("git commit -m \"use htop and jq\""), ["git"]);
        assert_eq!(words("git commit -m 'fix: rg; fd | bat'"), ["git"]);
        assert_eq!(words("man fd"), ["man"]);
        assert_eq!(words("which bat"), ["which"]);
        assert_eq!(words("cd ~/projects/jq"), ["cd"]);
        assert_eq!(words("alias top=htop"), ["alias"]);
        assert_eq!(words("git log --author=fd"), ["git"]);
        assert_eq!(words("cat file > htop"), ["cat"]);
    }

    #[test]
    fn test_quoting_is_read_as_the_shell_reads_it() {
        assert_eq!(words("\"git\" status"), ["git"]);
        assert_eq!(words("'rg' x"), ["rg"]);
        assert_eq!(words("\\ls -l"), ["ls"]);
        // A separator inside quotes, or escaped, separates nothing.
        assert_eq!(words("echo \"a; htop\" 'b | jq' c\\;fd"), ["echo"]);
        assert_eq!(words("git commit -m \"it's \\\"htop\\\" | fd\""), ["git"]);
        // A quoted space does not end the word.
        assert_eq!(words("\"my tool\" x"), ["my tool"]);
    }

    #[test]
    fn test_substitutions_subshells_and_keywords_run_commands_too() {
        assert_eq!(words("echo $(fd x | bat)"), ["echo", "fd", "bat"]);
        assert_eq!(words("(cd a && hx .)"), ["cd", "hx"]);
        assert_eq!(words("echo `jq .`"), ["echo", "jq"]);
        assert_eq!(
            words("for file in *; do rg todo $file; done"),
            ["for", "rg", "done"]
        );
        assert_eq!(
            words("if ! fd x; then bat y; else eza; fi"),
            ["fd", "bat", "eza", "fi"]
        );
        assert_eq!(words("while true; do hx; done"), ["true", "hx", "done"]);
        assert_eq!(words("{ jq .; }"), ["jq", "}"]);
    }

    #[test]
    fn test_comments_and_redirections() {
        assert!(words("# htop").is_empty());
        assert_eq!(words("echo a # jq"), ["echo"]);
        assert_eq!(words("echo a#b; fd"), ["echo", "fd"]);
        assert_eq!(words("rg x >out 2>&1 | bat"), ["rg", "bat"]);
        assert_eq!(words("rg x 2>/dev/null"), ["rg"]);
    }

    #[test]
    fn test_a_line_that_is_cut_off_or_not_text_is_read_as_far_as_it_goes() {
        // An open quote runs to the end of the line, and the next entry starts afresh.
        assert_eq!(words("git commit -m \"oops; htop"), ["git"]);
        assert_eq!(words("echo 'unterminated"), ["echo"]);
        assert_eq!(words("rg x \\"), ["rg"]);
        assert_eq!(
            command_words(b"ls \xff\xfe | \xc3 | rg x"),
            ["ls", "\u{fffd}", "rg"]
        );
    }

    #[test]
    fn test_an_open_quote_in_one_entry_does_not_swallow_the_next() {
        let folders = HistoryFolders::new("open-quote");
        folders.write_shell_history(
            ".zsh_history",
            ": 1:0;git commit -m \"never closed\n: 2:0;rg todo\n: 3:0;it's\nbat x\n",
        );

        assert_eq!(folders.read(), ["bat", "git", "its", "rg"]);
    }

    #[test]
    fn test_command_use_counts_each_run_of_the_tools_asked_for_and_nothing_else() {
        let folders = HistoryFolders::new("counts");
        let mut zsh = metafied(": 1:0;git commit -m \u{201c}mention htop\u{201d}\n");
        zsh.extend(
            b": 2:0;git push && rg todo | rg done\n: 3:0;sudo hx a\n: 4:0;secret-tool lookup\n",
        );
        zsh.extend(b": 5:0;echo fd; man bat\n: 6:0;/usr/bin/git log\n");
        folders.write_shell_history(".zsh_history", zsh);
        folders.write_shell_history(".bash_history", "FOO=1 hx b\ncat a | git diff\n");
        folders.write_powershell_history("ConsoleHost_history.txt", "Git status\r\nrg x\r\n");

        let uses = folders.uses(&["git", "rg", "hx", "fd", "bat", "never-run"]);

        // Only the names asked for come back, whatever else the history holds.
        assert_eq!(
            uses,
            BTreeMap::from([
                ("git".to_string(), 5),
                ("rg".to_string(), 3),
                ("hx".to_string(), 2),
            ])
        );
    }

    #[test]
    fn test_command_use_of_a_missing_or_empty_history_is_empty() {
        let folders = HistoryFolders::new("no-use");
        assert!(folders.uses(&["git"]).is_empty());
        folders.write_shell_history(".zsh_history", "");
        assert!(folders.uses(&["git"]).is_empty());
        assert!(command_use_from(None, None, &["git".to_string()]).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn test_a_history_that_cannot_be_read_gives_no_commands_and_no_error() {
        use std::os::unix::fs::PermissionsExt;
        let folders = HistoryFolders::new("unreadable");
        // A directory where the file should be, and a file nobody may read.
        std::fs::create_dir_all(folders.home().join(".zsh_history")).unwrap();
        folders.write_shell_history(".bash_history", "git log\n");
        let bash = folders.home().join(".bash_history");
        std::fs::set_permissions(&bash, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable_anyway = std::fs::read(&bash).is_ok(); // running as root

        let commands = folders.read();

        std::fs::set_permissions(&bash, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(commands, if readable_anyway { vec!["git"] } else { vec![] });
    }
}
