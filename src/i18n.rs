//! Process-wide interface language. A string lives next to the code that shows
//! it, as a `tr("中文", "English")` pair.
// shortcut: inline pairs only fit two languages, move to keyed catalogs when a third one arrives.
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    /// Stable code for the preference file and the component locale.
    pub fn code(self) -> &'static str {
        match self {
            Self::Zh => "zh-CN",
            Self::En => "en",
        }
    }
    pub fn parse(code: &str) -> Option<Self> {
        [Self::Zh, Self::En].into_iter().find(|l| l.code() == code)
    }
    pub fn pick<T>(self, zh: T, en: T) -> T {
        match self {
            Self::Zh => zh,
            Self::En => en,
        }
    }
}

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn lang() -> Lang {
    if ENGLISH.load(Ordering::Relaxed) {
        Lang::En
    } else {
        Lang::Zh
    }
}
pub fn set_lang(lang: Lang) {
    ENGLISH.store(lang == Lang::En, Ordering::Relaxed);
}
/// The text for the current interface language.
pub fn tr<T>(zh: T, en: T) -> T {
    lang().pick(zh, en)
}

/// `format!` with one template per language. Arguments are evaluated once.
#[macro_export]
macro_rules! trf {
    ($zh:literal, $en:literal $(, $($arg:tt)*)?) => {
        match $crate::i18n::lang() {
            $crate::i18n::Lang::Zh => format!($zh $(, $($arg)*)?),
            $crate::i18n::Lang::En => format!($en $(, $($arg)*)?),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    // The saved code must survive a restart, and an unknown one must fall
    // back to the default instead of selecting a wrong language.
    #[test]
    fn language_codes_round_trip_and_reject_unknown() {
        for l in [Lang::Zh, Lang::En] {
            assert_eq!(Lang::parse(l.code()), Some(l));
        }
        assert_eq!(Lang::parse("fr"), None);
        assert_eq!(Lang::parse(""), None);
        assert_eq!(Lang::Zh.pick("中", "en"), "中");
        assert_eq!(Lang::En.pick("中", "en"), "en");
    }
}
