//! The two languages of the user-visible text. Both versions stand side by
//! side where they are used: `t!("Kapalı", "Off")`, or with values
//! `tf!("{n} kanal", "{n} channels")`. The language is one global choice, set
//! by the front end from the settings; text made before a change keeps the old
//! language. Log lines are always English.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// The setting: follow the system, or one fixed language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    Auto,
    Turkish,
    English,
}

impl Language {
    /// The word used in the settings file and by the page.
    pub fn code(self) -> &'static str {
        match self {
            Language::Auto => "auto",
            Language::Turkish => "tr",
            Language::English => "en",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        [Language::Auto, Language::Turkish, Language::English].into_iter().find(|l| l.code() == code)
    }

    /// Whether this choice means Turkish on this system.
    pub fn is_turkish(self) -> bool {
        match self {
            Language::Auto => system_is_turkish(),
            other => other == Language::Turkish,
        }
    }

    /// Makes this the language of everything said from now on.
    pub fn apply(self) {
        ENGLISH.store(!self.is_turkish(), Relaxed);
    }
}

/// Turkish until a front end says otherwise, which is also what the tests see.
static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn english() -> bool {
    ENGLISH.load(Relaxed)
}

#[cfg(windows)]
fn system_is_turkish() -> bool {
    // The low ten bits are the language, the rest the region.
    const LANG_TURKISH: u16 = 0x1f;
    // SAFETY: takes nothing and only reads the user's display language.
    unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == LANG_TURKISH }
}

#[cfg(not(windows))]
fn system_is_turkish() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .is_some_and(|v| v.starts_with("tr"))
}

/// Picks the Turkish or the English text.
#[macro_export]
macro_rules! t {
    ($tr:expr, $en:expr) => {
        if $crate::i18n::english() {
            $en
        } else {
            $tr
        }
    };
}

/// Like [`t!`] with `format!` strings.
#[macro_export]
macro_rules! tf {
    ($tr:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::english() {
            format!($en $(, $arg)*)
        } else {
            format!($tr $(, $arg)*)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_unknown_ones_are_refused() {
        for l in [Language::Auto, Language::Turkish, Language::English] {
            assert_eq!(Language::from_code(l.code()), Some(l));
        }
        assert_eq!(Language::from_code("de"), None);
        assert_eq!(Language::from_code(""), None);
    }

    #[test]
    fn a_fixed_choice_does_not_ask_the_system() {
        assert!(Language::Turkish.is_turkish());
        assert!(!Language::English.is_turkish());
    }
}
