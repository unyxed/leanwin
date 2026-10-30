//! Colors and styles.
//!
//! Why it exists: the default palette must work in the old Windows console (16 colors), with
//! richer colors only when the terminal says it can show them (ARCHITECTURE section 9). Color is
//! never the only signal: every tier also has a text badge, and the selected row is bold.

use lw_core::Tier;
use ratatui::style::{Color, Modifier, Style};

/// How many colors the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    /// The 16 named colors every terminal has.
    Basic16,
    /// 24-bit colors (Windows Terminal and most modern terminals).
    TrueColor,
}

/// The look of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Color depth.
    pub mode: ColorMode,
    /// Plainer, stronger contrast (no dim text; selection is reversed).
    pub high_contrast: bool,
}

impl Theme {
    /// Picks the color mode from the terminal's own hints.
    #[must_use]
    pub fn detect() -> Theme {
        let truecolor = std::env::var("COLORTERM")
            .is_ok_and(|v| v.contains("truecolor") || v.contains("24bit"))
            || std::env::var_os("WT_SESSION").is_some();
        Theme {
            mode: if truecolor {
                ColorMode::TrueColor
            } else {
                ColorMode::Basic16
            },
            high_contrast: false,
        }
    }

    fn pick(self, basic: Color, rgb: (u8, u8, u8)) -> Color {
        match self.mode {
            ColorMode::Basic16 => basic,
            ColorMode::TrueColor => Color::Rgb(rgb.0, rgb.1, rgb.2),
        }
    }

    /// Tier colors: safe green, moderate yellow, system blue, review magenta.
    #[must_use]
    pub fn tier_color(self, tier: Tier) -> Color {
        match tier {
            Tier::Safe => self.pick(Color::Green, (0x4c, 0xc3, 0x6b)),
            Tier::Moderate => self.pick(Color::Yellow, (0xe0, 0xb0, 0x3c)),
            Tier::System => self.pick(Color::Blue, (0x5b, 0x9b, 0xf0)),
            Tier::Review => self.pick(Color::Magenta, (0xc0, 0x7a, 0xe0)),
        }
    }

    /// Style of a tier badge.
    #[must_use]
    pub fn tier(self, tier: Tier) -> Style {
        Style::new().fg(self.tier_color(tier))
    }

    /// Normal text.
    #[must_use]
    pub fn text(self) -> Style {
        Style::new()
    }

    /// Less important text.
    #[must_use]
    pub fn dim(self) -> Style {
        if self.high_contrast {
            Style::new()
        } else {
            Style::new().fg(self.pick(Color::DarkGray, (0x8a, 0x8f, 0x98)))
        }
    }

    /// Headings and the focused frame.
    #[must_use]
    pub fn accent(self) -> Style {
        Style::new()
            .fg(self.pick(Color::Cyan, (0x4f, 0xc1, 0xe9)))
            .add_modifier(Modifier::BOLD)
    }

    /// Good news (space freed, check passed).
    #[must_use]
    pub fn good(self) -> Style {
        Style::new().fg(self.pick(Color::Green, (0x4c, 0xc3, 0x6b)))
    }

    /// Something to look at.
    #[must_use]
    pub fn warn(self) -> Style {
        Style::new().fg(self.pick(Color::Yellow, (0xe0, 0xb0, 0x3c)))
    }

    /// Something went wrong.
    #[must_use]
    pub fn bad(self) -> Style {
        Style::new().fg(self.pick(Color::Red, (0xe5, 0x5d, 0x5d)))
    }

    /// The row under the cursor.
    #[must_use]
    pub fn selected(self) -> Style {
        if self.high_contrast {
            Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::new()
                .bg(self.pick(Color::DarkGray, (0x2b, 0x31, 0x3b)))
                .add_modifier(Modifier::BOLD)
        }
    }
}

/// The short text badge of a tier, so color is never the only signal.
#[must_use]
pub fn tier_badge(tier: Tier) -> &'static str {
    match tier {
        Tier::Safe => "[safe]",
        Tier::Moderate => "[mod ]",
        Tier::System => "[sys ]",
        Tier::Review => "[rev ]",
    }
}
