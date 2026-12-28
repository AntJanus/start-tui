//! The full-help pane's state: which tool it shows, how its help text is wrapped to the screen
//! and how far it is scrolled. Drawing is in `ui.rs`.

use ratatui::style::Style;
use ratatui::text::Span;

/// Said after the last line when the tool printed more than was kept.
const CUT_OFF_NOTE: &str = "(Help is longer than 64 KiB. The rest is not shown.)";

/// One screen row of the help text.
struct Row {
    /// Which line of the help text it was wrapped from.
    line: usize,
    text: String,
}

/// The full help of one tool, wrapped to the screen it is shown on.
///
/// ```
/// use start_tui::help_pane::HelpPane;
///
/// let help = vec!["Usage: tool".to_string(), "  -a  all of it".to_string()];
/// let mut pane = HelpPane::new("tool".to_string(), "tool".to_string());
/// pane.layout(&help, false, 80, 1);
/// pane.scroll_down();
/// assert_eq!(pane.visible().collect::<Vec<_>>(), ["  -a  all of it"]);
/// ```
pub struct HelpPane {
    name: String,
    command: String,
    rows: Vec<Row>,
    /// The width `rows` are wrapped to; `None` until there has been text to wrap.
    width: Option<u16>,
    /// The first row on screen.
    top: usize,
    /// Rows that fitted on screen at the last `layout`.
    height: usize,
}

impl HelpPane {
    /// A pane for the tool shown as `name` whose executable is `command`.
    #[must_use]
    pub fn new(name: String, command: String) -> Self {
        Self {
            name,
            command,
            rows: Vec::new(),
            width: None,
            top: 0,
            height: 0,
        }
    }

    /// The tool's name in the menu.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The executable whose help this is.
    #[must_use]
    pub fn command(&self) -> &str {
        &self.command
    }

    /// Fit the help text to an area of `width` by `height` cells; call before drawing. The text
    /// of one pane never changes, so it is wrapped again only when the width does, and the line
    /// at the top of the screen stays there.
    pub fn layout(&mut self, lines: &[String], cut_off: bool, width: u16, height: u16) {
        if self.width != Some(width) {
            let top_line = self.rows.get(self.top).map_or(0, |row| row.line);
            let columns = usize::from(width);
            let note = cut_off.then_some(CUT_OFF_NOTE);
            self.rows = lines
                .iter()
                .map(String::as_str)
                .chain(note)
                .enumerate()
                .flat_map(|(line, text)| {
                    wrap(text, columns)
                        .into_iter()
                        .map(move |text| Row { line, text })
                })
                .collect();
            self.top = self.rows.partition_point(|row| row.line < top_line);
            self.width = Some(width);
        }
        self.height = usize::from(height);
        self.top = self.top.min(self.last_top());
    }

    /// The rows on screen.
    pub fn visible(&self) -> impl Iterator<Item = &str> {
        self.rows
            .iter()
            .skip(self.top)
            .take(self.height)
            .map(|row| row.text.as_str())
    }

    /// First and last row on screen, counted from 1, and the number of rows.
    #[must_use]
    pub fn position(&self) -> Option<(usize, usize, usize)> {
        let total = self.rows.len();
        let last = total.min(self.top + self.height);
        (last > self.top).then_some((self.top + 1, last, total))
    }

    /// Move down one row.
    pub fn scroll_down(&mut self) {
        self.scroll_to(self.top + 1);
    }

    /// Move up one row.
    pub fn scroll_up(&mut self) {
        self.scroll_to(self.top.saturating_sub(1));
    }

    /// Move down a screen, keeping one row in view.
    pub fn page_down(&mut self) {
        self.scroll_to(self.top + self.page());
    }

    /// Move up a screen, keeping one row in view.
    pub fn page_up(&mut self) {
        self.scroll_to(self.top.saturating_sub(self.page()));
    }

    /// Go to the first row.
    pub fn to_top(&mut self) {
        self.scroll_to(0);
    }

    /// Go to the last screen.
    pub fn to_bottom(&mut self) {
        self.scroll_to(self.last_top());
    }

    fn page(&self) -> usize {
        self.height.saturating_sub(1).max(1)
    }

    /// The furthest the top can go and still fill the screen.
    fn last_top(&self) -> usize {
        self.rows.len().saturating_sub(self.height.max(1))
    }

    fn scroll_to(&mut self, row: usize) {
        self.top = row.min(self.last_top());
    }
}

/// Split one line into rows of at most `width` screen columns, between words where it can. Only
/// spaces at a break are lost, apart from indentation that would fill a whole row by itself. A
/// single character wider than `width` gets a row of its own.
pub(crate) fn wrap(line: &str, width: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut row_width = 0;
    // Where `row` can break: the byte offset of its latest space that follows some text.
    let mut break_at = None;
    for grapheme in Span::raw(line).styled_graphemes(Style::default()) {
        let symbol = grapheme.symbol;
        let symbol_width = Span::raw(symbol).width();
        let space = symbol == " ";
        while row_width + symbol_width > width && !row.is_empty() {
            let rest = match break_at.take() {
                Some(at) if !space => row.split_off(at),
                _ => String::new(),
            };
            if !row.trim().is_empty() {
                rows.push(row.trim_end().to_string());
            }
            row = rest.trim_start().to_string();
            row_width = Span::raw(row.as_str()).width();
        }
        if space {
            if row.is_empty() && !rows.is_empty() {
                continue;
            }
            if !row.trim().is_empty() {
                break_at = Some(row.len());
            }
        }
        row.push_str(symbol);
        row_width += symbol_width;
    }
    if !row.is_empty() || rows.is_empty() {
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(count: usize) -> Vec<String> {
        (1..=count).map(|number| format!("line {number}")).collect()
    }

    fn shown(pane: &HelpPane) -> Vec<&str> {
        pane.visible().collect()
    }

    fn pane_over(lines: &[String], width: u16, height: u16) -> HelpPane {
        let mut pane = HelpPane::new("made-up".to_string(), "made-up".to_string());
        pane.layout(lines, false, width, height);
        pane
    }

    #[test]
    fn test_wrap_leaves_a_line_that_fits_as_it_is() {
        assert_eq!(wrap("  -a   all of it", 16), ["  -a   all of it"]);
        assert_eq!(wrap("", 16), [""]);
    }

    #[test]
    fn test_wrap_breaks_a_wide_line_between_words() {
        assert_eq!(wrap("the quick brown fox", 10), ["the quick", "brown fox"]);
        assert_eq!(wrap("  -v  say more", 9), ["  -v  say", "more"]);
    }

    #[test]
    fn test_wrap_splits_a_word_wider_than_the_screen() {
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("ab cdefghij", 4), ["ab", "cdef", "ghij"]);
    }

    #[test]
    fn test_wrap_counts_screen_columns_not_characters() {
        assert_eq!(wrap("日本語テキスト", 6), ["日本語", "テキス", "ト"]);
        assert_eq!(wrap("ab 日本語", 5), ["ab", "日本", "語"]);
    }

    #[test]
    fn test_wrap_drops_indentation_wider_than_the_screen_instead_of_adding_blank_rows() {
        let rows = wrap("            text", 5);
        assert!(rows.iter().all(|row| !row.trim().is_empty()), "{rows:?}");
        assert_eq!(rows.concat().trim(), "text");
    }

    #[test]
    fn test_wrap_loses_nothing_on_a_very_narrow_screen() {
        for width in 0..4 {
            let rows = wrap("one two", width);
            assert_eq!(rows.concat().replace(' ', ""), "onetwo", "width {width}");
        }
    }

    #[test]
    fn test_tabs_are_expanded_before_wrapping_so_columns_hold_until_a_line_wraps() {
        let lines = crate::tool_details::help_lines_of(
            "\t-a\tshort\n\t-v\tsay more of this and more of that\n\t-q\thush\n",
        );
        let mut pane = pane_over(&lines, 40, 10);
        // Every description starts at column 16; only the long line takes a second row.
        assert_eq!(
            shown(&pane),
            [
                "        -a      short",
                "        -v      say more of this and",
                "more of that",
                "        -q      hush",
            ]
        );
        assert_eq!(pane.position(), Some((1, 4, 4)));
        // Wider, nothing wraps and the scroll limit counts the rows as shown.
        pane.layout(&lines, false, 60, 2);
        assert_eq!(pane.position(), Some((1, 2, 3)));
        pane.to_bottom();
        assert_eq!(pane.position(), Some((2, 3, 3)));
    }

    #[test]
    fn test_scrolling_stops_at_both_ends() {
        let lines = numbered(10);
        let mut pane = pane_over(&lines, 40, 4);
        pane.scroll_up();
        assert_eq!(shown(&pane), ["line 1", "line 2", "line 3", "line 4"]);
        for _ in 0..20 {
            pane.scroll_down();
        }
        assert_eq!(shown(&pane), ["line 7", "line 8", "line 9", "line 10"]);
        assert_eq!(pane.position(), Some((7, 10, 10)));
        pane.to_top();
        assert_eq!(pane.position(), Some((1, 4, 10)));
        pane.to_bottom();
        assert_eq!(pane.position(), Some((7, 10, 10)));
    }

    #[test]
    fn test_a_page_keeps_one_row_of_the_page_before() {
        let lines = numbered(20);
        let mut pane = pane_over(&lines, 40, 5);
        pane.page_down();
        assert_eq!(pane.position(), Some((5, 9, 20)));
        pane.page_up();
        assert_eq!(pane.position(), Some((1, 5, 20)));
        // Even a one-row screen moves on.
        pane.layout(&lines, false, 40, 1);
        pane.page_down();
        assert_eq!(shown(&pane), ["line 2"]);
    }

    #[test]
    fn test_a_short_help_text_does_not_scroll() {
        let lines = numbered(2);
        let mut pane = pane_over(&lines, 40, 10);
        pane.scroll_down();
        pane.page_down();
        pane.to_bottom();
        assert_eq!(shown(&pane), ["line 1", "line 2"]);
    }

    #[test]
    fn test_a_new_width_keeps_the_same_line_at_the_top() {
        let lines: Vec<String> = (1..=30)
            .map(|number| format!("entry{number} with some words after it"))
            .collect();
        let mut pane = pane_over(&lines, 80, 6);
        for _ in 0..10 {
            pane.scroll_down();
        }
        pane.layout(&lines, false, 12, 6);
        assert_eq!(shown(&pane)[0], "entry11 with");
        pane.layout(&lines, false, 80, 6);
        assert_eq!(shown(&pane)[0], lines[10]);
    }

    #[test]
    fn test_a_taller_screen_pulls_the_end_of_the_text_down_to_the_bottom() {
        let lines = numbered(10);
        let mut pane = pane_over(&lines, 40, 3);
        pane.to_bottom();
        pane.layout(&lines, false, 40, 6);
        assert_eq!(pane.position(), Some((5, 10, 10)));
    }

    #[test]
    fn test_a_screen_without_room_shows_nothing_and_recovers() {
        let lines = numbered(10);
        let mut pane = pane_over(&lines, 0, 0);
        assert_eq!(pane.visible().count(), 0);
        assert_eq!(pane.position(), None);
        pane.scroll_down();
        pane.layout(&lines, false, 40, 3);
        assert_eq!(shown(&pane)[0], "line 1");
    }

    #[test]
    fn test_help_that_was_cut_off_says_so_at_the_end() {
        let lines = numbered(3);
        let mut pane = HelpPane::new("made-up".to_string(), "made-up".to_string());
        pane.layout(&lines, true, 80, 10);
        assert_eq!(shown(&pane).len(), 4);
        assert_eq!(shown(&pane)[3], CUT_OFF_NOTE);
    }
}
