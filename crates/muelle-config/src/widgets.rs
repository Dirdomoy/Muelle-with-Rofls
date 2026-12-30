//! Choices for the Dock's cards and the island: player, usage, clock.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayerStyle {
    /// A compact card: round artwork, progress and controls in one row.
    Card,
    #[default]
    #[serde(other)]
    Classic,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UsageGrouping {
    /// One capsule for each AI.
    Capsules,
    /// One capsule for all of them.
    #[default]
    #[serde(other)]
    Together,
}

/// What the menu bar clock shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClockFormat {
    /// Weekday, date and time.
    #[default]
    Full,
    /// Weekday, day of the month and time.
    Day,
    Time,
}

/// When the menu bar moves on to the next of the user's phrases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuoteChange {
    /// Only when another one is chosen in its menu.
    #[default]
    Never,
    Custom,
    Hourly,
    Daily,
}

/// How many phrases are kept, and how many characters of each.
pub const MAX_QUOTES: usize = 10_000;
pub const MAX_QUOTE_CHARS: usize = 500;

/// Strips Markdown formatting (headings, rules, blockquotes, list markers,
/// and numbered prefixes such as `1. ` or `1375) `) and returns clean,
/// non-empty quote lines.
#[must_use]
pub fn parse_quotes_text(content: &str) -> Vec<String> {
    content
        .strip_prefix('\u{feff}')
        .unwrap_or(content)
        .lines()
        .filter_map(clean_quote_line)
        .take(MAX_QUOTES)
        .collect()
}

/// Reads and parses quotes from a `.md` or `.txt` file. Returns empty on I/O error.
#[must_use]
pub fn load_quotes_file(path: &str) -> Vec<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    std::fs::read_to_string(trimmed)
        .map(|content| parse_quotes_text(&content))
        .unwrap_or_default()
}

fn clean_quote_line(raw: &str) -> Option<String> {
    let normalized = raw.replace(char::is_control, " ");
    let trimmed = normalized.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || is_markdown_rule(trimmed) {
        return None;
    }
    let mut line = trimmed.strip_prefix('>').map_or(trimmed, str::trim_start);
    if let Some(rest) = strip_numbered_prefix(line) {
        line = rest;
    } else if let Some(rest) = ["- ", "* ", "+ "]
        .iter()
        .find_map(|prefix| line.strip_prefix(prefix))
    {
        line = rest.trim_start();
    }
    let kept: String = line.trim().chars().take(MAX_QUOTE_CHARS).collect();
    let kept = kept.trim_end();
    (!kept.is_empty()).then(|| kept.to_owned())
}

fn is_markdown_rule(line: &str) -> bool {
    let mut count = 0usize;
    let mut marker = None;
    for ch in line.chars().filter(|ch| !ch.is_whitespace()) {
        if !matches!(ch, '-' | '*' | '_') {
            return false;
        }
        if let Some(first) = marker {
            if ch != first {
                return false;
            }
        } else {
            marker = Some(ch);
        }
        count += 1;
    }
    count >= 3
}

fn strip_numbered_prefix(line: &str) -> Option<&str> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let after_digits = &line[digits..];
    let after_punct = after_digits
        .strip_prefix('.')
        .or_else(|| after_digits.strip_prefix(')'))?;
    let trimmed = after_punct.trim_start();
    // Require whitespace after `.` or `)` so decimals/versions aren't stripped.
    (trimmed.len() < after_punct.len()).then_some(trimmed)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UsageGauge {
    /// The percentage with its ring, without the logo.
    Ring,
    /// An outline around each AI's capsule that fills with its usage.
    Border,
    /// Logo and percentage, with a ring where there is room.
    #[default]
    #[serde(other)]
    Classic,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IslandPosition {
    Left,
    Center,
    Right,
    /// Where the style has always put it: the notch in the middle, the
    /// bubble by the status icons.
    #[default]
    #[serde(other)]
    Auto,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IslandStyle {
    /// Compact rounded bubble placed next to the right-side status indicators.
    Bubble,
    /// Centered curved notch hanging from the top of the menu bar.
    #[default]
    #[serde(other)]
    Notch,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_markdown_quotes_and_strips_numbering() {
        let md = "\u{feff}## 2021\n\n1. КалыВанга\n2.   Дырдамой  \n1375. Снюсоотсос\n42) Скобка\n---\n***\n> 7. Цитата в цитате\n- Маркер списка\n28 искусственных\n-110 аллах кредитов\n";
        let parsed = parse_quotes_text(md);
        assert_eq!(
            parsed,
            vec![
                "КалыВанга",
                "Дырдамой",
                "Снюсоотсос",
                "Скобка",
                "Цитата в цитате",
                "Маркер списка",
                "28 искусственных",
                "-110 аллах кредитов",
            ]
        );
    }
}
