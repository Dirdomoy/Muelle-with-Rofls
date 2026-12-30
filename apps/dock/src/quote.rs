//! The user's own phrases (issue #320), in the menu bar and in a Dock card:
//! which one shows now, and when the next one follows.

use std::{
    fs,
    sync::{Arc, Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

use muelle_config::{Config, QuoteChange};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::menubar::days_from_civil;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quotes {
    pub list: Arc<Vec<String>>,
    change: QuoteChange,
    interval_minutes: u32,
    offset: u32,
}

impl Default for Quotes {
    fn default() -> Self {
        Self {
            list: Arc::default(),
            change: QuoteChange::Never,
            interval_minutes: 15,
            offset: 0,
        }
    }
}

struct CachedFile {
    path: String,
    len: u64,
    modified: Option<SystemTime>,
    quotes: Arc<Vec<String>>,
}

static FILE_CACHE: OnceLock<Mutex<Option<CachedFile>>> = OnceLock::new();

/// Resolves the active quote list from `config.quotes_file` (cached by mtime/size),
/// falling back to `config.quotes` when no file is set or it yields no lines.
pub fn resolve_list(config: &Config) -> Arc<Vec<String>> {
    if let Some(path) = config.quotes_file.as_deref() {
        let meta = fs::metadata(path).ok();
        let len = meta.as_ref().map_or(0, fs::Metadata::len);
        let modified = meta.as_ref().and_then(|m| m.modified().ok());
        let cache = FILE_CACHE.get_or_init(|| Mutex::new(None));
        if let Ok(guard) = cache.lock()
            && let Some(entry) = guard.as_ref()
            && entry.path == path
            && entry.len == len
            && entry.modified == modified
        {
            if !entry.quotes.is_empty() {
                return Arc::clone(&entry.quotes);
            }
            return Arc::new(config.quotes.clone());
        }
        let loaded = Arc::new(muelle_config::load_quotes_file(path));
        if let Ok(mut guard) = cache.lock() {
            *guard = Some(CachedFile {
                path: path.to_owned(),
                len,
                modified,
                quotes: Arc::clone(&loaded),
            });
        }
        if !loaded.is_empty() {
            return loaded;
        }
    }
    Arc::new(config.quotes.clone())
}

impl Quotes {
    pub fn new(config: &Config) -> Self {
        Self {
            list: resolve_list(config),
            change: config.quote_change,
            interval_minutes: config.quote_interval_minutes.clamp(1, 1440),
            offset: config.quote_offset,
        }
    }

    /// The menu bar's phrases: none while they are off there.
    pub fn in_menu_bar(config: &Config) -> Self {
        if config.menu_bar_quote {
            Self::new(config)
        } else {
            Self::default()
        }
    }

    /// The place in the list of the phrase that shows now.
    pub fn current(&self) -> usize {
        place(
            self.list.len(),
            self.offset,
            period(self.change, self.interval_minutes),
        )
    }

    pub fn text(&self) -> Option<&str> {
        self.list.get(self.current()).map(String::as_str)
    }

    /// The offset that makes the phrase at `index` show now.
    pub fn offset_for(&self, index: usize) -> u32 {
        offset_at(
            self.list.len(),
            index,
            period(self.change, self.interval_minutes),
        )
    }

    /// The offset that advances to the next phrase in the list.
    pub fn next_offset(&self) -> u32 {
        let len = self.list.len().max(1);
        self.offset_for((self.current() + 1) % len)
    }

    /// The offset that jumps to a pseudo-random phrase (different from current when len > 1).
    pub fn random_offset(&self) -> u32 {
        let len = self.list.len();
        if len < 2 {
            return 0;
        }
        let current = self.current();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as u64 ^ d.as_secs());
        let mut x = nanos ^ ((current as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        let pick = (x.wrapping_mul(0x2545_F491_4F6C_DD1D) as usize) % (len - 1);
        let index = if pick >= current { pick + 1 } else { pick };
        self.offset_for(index)
    }
}

/// The active phrase text for the Dock's card.
pub fn showing(config: &Config) -> Option<String> {
    let list = resolve_list(config);
    let current = place(
        list.len(),
        config.quote_offset,
        period(
            config.quote_change,
            config.quote_interval_minutes.clamp(1, 1440),
        ),
    );
    list.get(current).cloned()
}

/// How long the phrase that shows now stays, in milliseconds; `None` when it
/// does not change by itself.
pub fn time_left(config: &Config) -> Option<u32> {
    if resolve_list(config).len() < 2 {
        return None;
    }
    // SAFETY: Returns the current local time by value.
    let now = unsafe { GetLocalTime() };
    let hour = 3_600_000
        - (u32::from(now.wMinute) * 60 + u32::from(now.wSecond)) * 1000
        - u32::from(now.wMilliseconds);
    // A little past the change, so the clock already reads the new hour.
    match config.quote_change {
        QuoteChange::Never => None,
        QuoteChange::Custom => {
            let interval = config.quote_interval_minutes.clamp(1, 1440);
            let minute_of_day = u32::from(now.wHour) * 60 + u32::from(now.wMinute);
            let rem_mins = interval - (minute_of_day % interval);
            let sub_min_ms = u32::from(now.wSecond) * 1000 + u32::from(now.wMilliseconds);
            Some(rem_mins * 60_000 - sub_min_ms + 50)
        }
        QuoteChange::Hourly => Some(hour + 50),
        QuoteChange::Daily => Some(hour + (23 - u32::from(now.wHour)) * 3_600_000 + 50),
    }
}

fn place(count: usize, offset: u32, period: usize) -> usize {
    (period + offset as usize) % count.max(1)
}

fn offset_at(count: usize, index: usize, period: usize) -> u32 {
    let count = count.max(1);
    ((index % count + count - period % count) % count) as u32
}

/// The intervals, hours, or days gone by, in local time.
fn period(change: QuoteChange, interval_minutes: u32) -> usize {
    if change == QuoteChange::Never {
        return 0;
    }
    // SAFETY: Returns the current local time by value.
    let now = unsafe { GetLocalTime() };
    let days = days_from_civil(
        i64::from(now.wYear),
        u32::from(now.wMonth),
        u32::from(now.wDay),
    );
    let days = usize::try_from(days).unwrap_or_default();
    match change {
        QuoteChange::Custom => {
            let total_minutes =
                days * 24 * 60 + usize::from(now.wHour) * 60 + usize::from(now.wMinute);
            total_minutes / interval_minutes.clamp(1, 1440) as usize
        }
        QuoteChange::Hourly => days * 24 + usize::from(now.wHour),
        _ => days,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(change: QuoteChange, offset: u32) -> Config {
        Config {
            menu_bar_quote: true,
            quotes: ["one", "two", "three"].map(str::to_owned).to_vec(),
            quote_change: change,
            quote_offset: offset,
            ..Config::default()
        }
    }

    #[test]
    fn the_chosen_quote_shows_now_and_the_next_follows_it() {
        for period in 20_000..20_004 {
            for index in 0..3 {
                let offset = offset_at(3, index, period);
                assert_eq!(place(3, offset, period), index);
                assert_eq!(place(3, offset, period + 1), (index + 1) % 3);
            }
        }
    }

    #[test]
    fn offsets_above_255_and_markdown_files_work() {
        let count = 1500;
        let offset = offset_at(count, 1374, 12345);
        assert_eq!(place(count, offset, 12345), 1374);

        let path = std::env::temp_dir().join(format!("muelle-quotes-{}.md", std::process::id()));
        let _ = fs::write(&path, "## 2024\n1. First\n2. Second\n");
        let cfg = Config {
            menu_bar_quote: true,
            quotes_file: Some(path.to_string_lossy().into_owned()),
            quote_offset: 1,
            ..Config::default()
        };
        let quotes = Quotes::new(&cfg);
        assert_eq!(quotes.text(), Some("Second"));
        assert_ne!(quotes.random_offset(), quotes.offset_for(1));
        assert_eq!(showing(&cfg).as_deref(), Some("Second"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn a_fixed_quote_stays_and_the_bar_shows_none_while_off() {
        let mut fixed = config(QuoteChange::Never, 2);
        assert_eq!(Quotes::in_menu_bar(&fixed).text(), Some("three"));
        assert_eq!(showing(&fixed).as_deref(), Some("three"));
        // A shorter list than when it was chosen still shows one of them.
        fixed.quotes.truncate(2);
        assert_eq!(showing(&fixed).as_deref(), Some("one"));
        fixed.menu_bar_quote = false;
        assert_eq!(Quotes::in_menu_bar(&fixed).text(), None);
        fixed.quotes.clear();
        assert_eq!(showing(&fixed), None);
    }

    #[test]
    fn only_quotes_that_change_wake_the_dock_and_never_later_than_their_period() {
        assert_eq!(time_left(&config(QuoteChange::Never, 0)), None);
        let hourly = time_left(&config(QuoteChange::Hourly, 0));
        assert!(hourly.is_some_and(|ms| ms <= 3_600_050));
        let daily = time_left(&config(QuoteChange::Daily, 0));
        assert!(daily.is_some_and(|ms| ms <= 24 * 3_600_000 + 50));
        let mut alone = config(QuoteChange::Hourly, 0);
        alone.quotes.truncate(1);
        assert_eq!(time_left(&alone), None);

        let mut custom = config(QuoteChange::Custom, 0);
        custom.quote_interval_minutes = 7;
        let wait = time_left(&custom);
        assert!(wait.is_some_and(|ms| ms > 0 && ms <= 7 * 60_000 + 50));
    }
}
