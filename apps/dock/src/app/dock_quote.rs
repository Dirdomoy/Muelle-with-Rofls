//! The user's phrase in the Dock (issue #320): its card, and the menu it
//! shares with the menu bar's. It wakes only when the phrase is to change,
//! and only while a card shows.

use anyhow::Result;
use muelle_config::{DockWidget, QuoteChange};
use windows::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};

use super::{
    App, DOCK_QUOTE_TIMER, HIDE_DELAY_MS, HIDE_TIMER, MenuItem, MenuRequest, MenuTarget, Outside,
    status_menus::SETTINGS,
};
use crate::{
    dock_quote::QuoteFace,
    menu,
    quote::{self, Quotes},
    shell_work::SettingsPage,
    strings,
    weather::{Card, Key, event},
};

const HIDE: u32 = 390;
pub(super) const QUOTE_NEXT: u32 = 391;
pub(super) const QUOTE_RANDOM: u32 = 392;
pub(super) const QUOTE_PICK_FILE: u32 = 393;
pub(super) const QUOTE_CLEAR_FILE: u32 = 394;
/// The first phrase's command; the others follow it.
pub(super) const QUOTE: u32 = 400;
const COMPACT_MENU_THRESHOLD: usize = 12;

#[derive(Default)]
pub(super) struct State {
    pub(super) card: Option<Card>,
    pub(super) hovering: bool,
    text: String,
    revision: u64,
    /// What the timer was set for.
    armed: Option<(QuoteChange, u32)>,
}

/// The phrases (or compact Next/Random controls for large lists), then file picker & settings.
pub(super) fn menu_items(quotes: &Quotes, has_file: bool) -> Vec<MenuItem> {
    let ru = strings::language() == muelle_config::Language::Ru;
    let current = quotes.current();
    let mut items = Vec::new();
    if quotes.list.len() <= COMPACT_MENU_THRESHOLD {
        items.extend(quotes.list.iter().enumerate().map(|(index, quote)| MenuItem::Action {
            command: QUOTE + index as u32,
            label: quote.replace('&', "&&"),
            checked: index == current,
            enabled: true,
            icon: None,
        }));
    } else {
        if let Some(active) = quotes.text() {
            let preview = truncate_preview(active, 56);
            let label = format!("{} ({}/{})", preview.replace('&', "&&"), current + 1, quotes.list.len());
            items.push(MenuItem::Action {
                command: 0,
                label,
                checked: true,
                enabled: false,
                icon: None,
            });
            items.push(MenuItem::Separator);
        }
        items.push(MenuItem::action(
            QUOTE_NEXT,
            if ru { "Следующая цитата" } else { "Next quote" },
        ));
        items.push(MenuItem::action(
            QUOTE_RANDOM,
            if ru { "Случайная цитата" } else { "Random quote" },
        ));
    }
    items.push(MenuItem::Separator);
    items.push(MenuItem::action(
        QUOTE_PICK_FILE,
        if ru {
            "Выбрать файл цитат (.md / .txt)..."
        } else {
            "Choose quotes file (.md / .txt)..."
        },
    ));
    if has_file {
        items.push(MenuItem::action(
            QUOTE_CLEAR_FILE,
            if ru { "Отвязать файл цитат" } else { "Clear quotes file" },
        ));
    }
    items.push(MenuItem::action(SETTINGS, strings::text().edit_quotes));
    items
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

impl App {
    pub(super) fn dock_quote_model(&self) -> (u64, &str) {
        (self.dock_quote.revision, &self.dock_quote.text)
    }

    pub(super) fn sync_dock_quote(&mut self) {
        if self.quote_card_on() {
            // The time left to concentrate takes the phrase's place.
            let text = self
                .focus_label()
                .or_else(|| quote::showing(&self.config))
                .unwrap_or_default();
            if self.dock_quote.text != text {
                self.dock_quote.text = text;
                self.dock_quote.revision = self.dock_quote.revision.wrapping_add(1);
            }
        }
        self.sync_main_quote();
        self.sync_mirror_card(DockWidget::Quote);
        self.arm_dock_quote();
    }

    fn quote_card_on(&self) -> bool {
        self.config.dock_quote || self.focus_needs_card()
    }

    /// Wakes when the phrase is to change, while one shows.
    fn arm_dock_quote(&mut self) {
        let shows = self.dock_quote.card.is_some() || self.mirrors_show(DockWidget::Quote);
        let wanted = (shows && quote::resolve_list(&self.config).len() > 1)
            .then_some((
                self.config.quote_change,
                self.config.quote_interval_minutes.clamp(1, 1440),
            ))
            .filter(|&(change, _)| change != QuoteChange::Never);
        if self.dock_quote.armed == wanted {
            return;
        }
        self.dock_quote.armed = wanted;
        // SAFETY: Our own window, on its thread; the same id replaces an
        // earlier timer.
        unsafe {
            match quote::time_left(&self.config).filter(|_| wanted.is_some()) {
                Some(wait) => {
                    SetTimer(Some(self.input), DOCK_QUOTE_TIMER, wait, None);
                }
                None => {
                    let _ = KillTimer(Some(self.input), DOCK_QUOTE_TIMER);
                }
            }
        }
    }

    /// The phrase's time is up, or the computer woke or changed its clock.
    pub(super) fn dock_quote_tick(&mut self) -> Result<()> {
        self.dock_quote.armed = None;
        self.sync_dock_quote();
        Ok(())
    }

    fn sync_main_quote(&mut self) {
        let shown = self.quote_card_on() && self.cards_allowed();
        let key = self
            .stage
            .as_ref()
            .filter(|_| shown)
            .and_then(|stage| {
                Some(Key {
                    placement: stage.places.get(DockWidget::Quote)?,
                    screen: stage.key.screen,
                    look: stage.key.look,
                    scale: stage.scale,
                    revision: self.dock_quote.revision,
                    language: strings::language(),
                    temperature_unit: self.config.weather_temperature_unit,
                    style: muelle_config::WeatherStyle::Glass,
                })
            })
            .filter(|key| key.visible_bounds().is_some());
        let Some(key) = key else {
            self.suspend_dock_quote();
            return;
        };
        let state = &mut self.dock_quote;
        let face = QuoteFace(&state.text);
        let moved = state
            .card
            .as_ref()
            .is_some_and(|card| card.key.same_surface(key));
        let result = match &mut state.card {
            Some(card) if moved => card.reposition(key),
            Some(card) => card.update(&self.gfx, key, &face),
            None => Card::new(&self.gfx, key, &face).map(|card| state.card = Some(card)),
        };
        if let Err(error) = result {
            self.suspend_dock_quote();
            crate::recovery::graphics_error(&error);
            muelle_shell::log::line(&format!("tarjeta de la frase: {error:#}"));
            return;
        }
        if !moved {
            self.queue_weather_graphics_trim();
        }
    }

    fn suspend_dock_quote(&mut self) {
        if self.dock_quote.card.take().is_some() {
            self.queue_weather_graphics_trim();
        }
        self.clock.drag = self
            .clock
            .drag
            .take()
            .filter(|drag| drag.widget != DockWidget::Quote);
        if std::mem::take(&mut self.dock_quote.hovering) && self.config.hides_automatically() {
            // SAFETY: A one-shot timer on our own window.
            unsafe {
                SetTimer(Some(self.input), HIDE_TIMER, HIDE_DELAY_MS, None);
            }
        }
    }

    pub(super) fn dock_quote_after_menu(&mut self, pointer: HWND) {
        self.dock_quote.hovering = self
            .dock_quote
            .card
            .as_ref()
            .is_some_and(|card| card.track_after_menu(pointer == card.hwnd()));
    }

    pub(super) fn refresh_dock_quote_backdrops(&self) -> Result<()> {
        if let Some(card) = &self.dock_quote.card {
            card.refresh_backdrops(&self.gfx)?;
        }
        Ok(())
    }

    /// Either click opens the phrases, as in the menu bar.
    pub(super) fn dock_quote_card_event(&mut self, ev: usize) -> Result<Option<Outside>> {
        if ev <= event::ENTER {
            self.dock_quote.hovering = ev == event::ENTER;
            self.card_hover(ev == event::ENTER)?;
            return Ok(None);
        }
        if !matches!(ev, event::CLICK | event::MENU)
            || self.drag.is_some()
            || self.drag_over
            || self.switching
        {
            return Ok(None);
        }
        let Some(context) = self.popup_context(DockWidget::Quote) else {
            return Ok(None);
        };
        let mut items = if self.focus.is_some() {
            self.focus_items()
        } else {
            menu_items(&Quotes::new(&self.config), self.config.quotes_file.is_some())
        };
        if self.config.dock_quote {
            items.extend([
                MenuItem::Separator,
                MenuItem::action(HIDE, strings::text().remove_from_dock),
            ]);
        }
        Ok(Some(Outside::Menu(MenuRequest {
            gfx: self.gfx.clone(),
            target: MenuTarget::Quote,
            items,
            anchor: POINT {
                x: (context.anchor.left + context.anchor.right) / 2,
                y: context.anchor.top,
            },
            placement: self
                .site_stage()
                .map_or(menu::Placement::Above, super::Stage::menu_placement),
            look: context.look,
        })))
    }

    pub(super) fn dock_quote_command(
        &mut self,
        command: u32,
        point: POINT,
    ) -> Result<Option<Outside>> {
        match command {
            SETTINGS => {
                return Ok(Some(Outside::OpenSettings {
                    page: SettingsPage::Dock,
                    point,
                }));
            }
            HIDE => {
                muelle_config::update_preferences(
                    &muelle_config::default_path(),
                    serde_json::Map::from_iter([("dockQuote".to_owned(), false.into())]),
                )?;
                self.config.dock_quote = false;
                self.sync_dock_quote();
                self.refresh_dock()?;
                self.hide_if_unused()?;
            }
            QUOTE_NEXT => {
                let quotes = Quotes::new(&self.config);
                self.next_quote(&quotes)?;
            }
            QUOTE_RANDOM => {
                let quotes = Quotes::new(&self.config);
                self.random_quote(&quotes)?;
            }
            QUOTE_PICK_FILE => {
                self.pick_quotes_file();
            }
            QUOTE_CLEAR_FILE => {
                self.clear_quotes_file()?;
            }
            command if command >= QUOTE => {
                self.choose_quote(&Quotes::new(&self.config), command)?;
            }
            _ => {}
        }
        Ok(None)
    }

    /// Shows the phrase picked in either menu, in both places, and keeps it.
    pub(super) fn choose_quote(&mut self, quotes: &Quotes, command: u32) -> Result<()> {
        let offset = quotes.offset_for(command.saturating_sub(QUOTE) as usize);
        self.apply_quote_offset(offset)
    }

    pub(super) fn next_quote(&mut self, quotes: &Quotes) -> Result<()> {
        self.apply_quote_offset(quotes.next_offset())
    }

    pub(super) fn random_quote(&mut self, quotes: &Quotes) -> Result<()> {
        self.apply_quote_offset(quotes.random_offset())
    }

    pub(super) fn apply_quote_offset(&mut self, offset: u32) -> Result<()> {
        self.config.quote_offset = offset;
        if let Some(bar) = &mut self.menubar {
            bar.set_quotes(&self.gfx, Quotes::in_menu_bar(&self.config))?;
        }
        self.sync_dock_quote();
        let patch = serde_json::Map::from_iter([("quoteOffset".to_owned(), offset.into())]);
        muelle_config::update_preferences(&muelle_config::default_path(), patch)?;
        Ok(())
    }

    pub(super) fn pick_quotes_file(&self) {
        let initial = self.config.quotes_file.clone();
        let ru = strings::language() == muelle_config::Language::Ru;
        let (label, all) = if ru {
            ("Файлы цитат (*.md, *.txt)", "Все файлы (*.*)")
        } else {
            ("Quotes files (*.md, *.txt)", "All files (*.*)")
        };
        std::thread::spawn(move || {
            let Some(picked) = muelle_shell::folder::pick_text_file(0, initial.as_deref(), label, all)
            else {
                return;
            };
            let patch = serde_json::Map::from_iter([
                ("quotesFile".to_owned(), picked.into()),
                ("quoteOffset".to_owned(), 0.into()),
            ]);
            if let Err(error) =
                muelle_config::update_preferences(&muelle_config::default_path(), patch)
            {
                muelle_shell::log::line(&format!("выбор файла цитат: {error:#}"));
                return;
            }
            muelle_shell::dock_link::notify_config_changed();
        });
    }

    pub(super) fn clear_quotes_file(&mut self) -> Result<()> {
        self.config.quotes_file = None;
        self.config.quote_offset = 0;
        if let Some(bar) = &mut self.menubar {
            bar.set_quotes(&self.gfx, Quotes::in_menu_bar(&self.config))?;
        }
        self.sync_dock_quote();
        let patch = serde_json::Map::from_iter([
            ("quotesFile".to_owned(), serde_json::Value::Null),
            ("quoteOffset".to_owned(), 0.into()),
        ]);
        muelle_config::update_preferences(&muelle_config::default_path(), patch)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quote_that_shows_is_checked_and_editing_comes_last() {
        let items = menu_items(
            &Quotes::new(&muelle_config::Config {
                quotes: vec!["Rest & go".into(), "Small steps".into()],
                quote_offset: 1,
                ..muelle_config::Config::default()
            }),
            false,
        );
        let commands: Vec<_> = items
            .iter()
            .map(|item| match item {
                MenuItem::Action {
                    command, checked, ..
                } => (*command, *checked),
                _ => (0, false),
            })
            .collect();
        assert_eq!(
            commands,
            [
                (QUOTE, false),
                (QUOTE + 1, true),
                (0, false),
                (QUOTE_PICK_FILE, false),
                (SETTINGS, false)
            ]
        );
        assert!(matches!(&items[0], MenuItem::Action { label, .. } if label == "Rest && go"));
    }

    #[test]
    fn large_quote_lists_render_compact_menu() {
        let quotes: Vec<String> = (1..=50).map(|i| format!("Quote {i}")).collect();
        let items = menu_items(
            &Quotes::new(&muelle_config::Config {
                quotes,
                quote_offset: 0,
                ..muelle_config::Config::default()
            }),
            true,
        );
        let commands: Vec<u32> = items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { command, .. } => Some(*command),
                _ => None,
            })
            .collect();
        assert_eq!(
            commands,
            [0, QUOTE_NEXT, QUOTE_RANDOM, QUOTE_PICK_FILE, QUOTE_CLEAR_FILE, SETTINGS]
        );
    }
}
