//! The Node server's `env()` and `flag()` helpers, and the string semantics they rest on.
//!
//! `server.js` reads settings through two helpers and two one-off comparisons, and the four do not
//! agree with each other (design §1.4). Parity means keeping all four, so they live here together
//! where the difference is visible:
//!
//! | Reader | Trims? | Case | False values |
//! | --- | --- | --- | --- |
//! | `env(k, d)` | yes, and a blank value means `d` | — | — |
//! | `flag(k, d)` | yes, through `env` | lowercased | `false`, `0`, `no`, `off` |
//! | `SMTP_SECURE` | yes, through `env` | exact | `false` only |
//! | `TRUST_PROXY` | **no** | exact | everything but `true` |
//!
//! Whitespace is JavaScript's, not Rust's. `String.prototype.trim` and the `\s` class cover
//! `WhiteSpace` plus `LineTerminator` plus U+FEFF, which is **not** the same set as
//! `char::is_whitespace`: JavaScript includes U+FEFF and excludes U+0085. Both differences are
//! reachable from a `docker run -e` value, so the set is spelled out rather than borrowed.

use std::collections::BTreeMap;

/// Every code point JavaScript's `trim()` strips and its `\s` class matches.
const JS_SPACE: &[char] = &[
    '\u{0009}', '\u{000a}', '\u{000b}', '\u{000c}', '\u{000d}', '\u{0020}', '\u{00a0}', '\u{1680}',
    '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}',
    '\u{2008}', '\u{2009}', '\u{200a}', '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}',
    '\u{feff}',
];

/// True for the code points JavaScript treats as whitespace.
#[must_use]
pub fn is_js_space(c: char) -> bool {
    JS_SPACE.contains(&c)
}

/// `String.prototype.trim`.
#[must_use]
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `s.replace(/\s+/g, '')` — what `GMAIL_APP_PASSWORD` gets, because Google displays an app
/// password in groups of four and people paste the spaces with it.
#[must_use]
pub fn strip_js_space(s: &str) -> String {
    s.chars().filter(|c| !is_js_space(*c)).collect()
}

/// The environment a configuration is read from: the process environment, a `.env` file merged
/// under it, or a fixed map in a test. Nothing below reads `std::env` directly, so every
/// semantic here is testable without touching the process.
#[derive(Debug, Default, Clone)]
pub struct Env {
    vars: BTreeMap<String, String>,
}

impl Env {
    /// An environment with nothing in it, so every setting takes its default.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// The real process environment.
    #[must_use]
    pub fn from_process() -> Self {
        Self {
            vars: std::env::vars().collect(),
        }
    }

    /// Sets one variable, as `docker run -e` would.
    pub fn set(&mut self, key: &str, value: impl Into<String>) -> &mut Self {
        self.vars.insert(key.to_owned(), value.into());
        self
    }

    /// Sets one variable only if it is not set already — how `.env` is merged: the real
    /// environment wins (`if (!(m[1] in process.env))` in `server.js`).
    pub fn set_if_absent(&mut self, key: &str, value: impl Into<String>) -> &mut Self {
        if !self.vars.contains_key(key) {
            self.vars.insert(key.to_owned(), value.into());
        }
        self
    }

    /// True when the variable is present, whatever its value — including blank.
    #[must_use]
    pub fn has(&self, key: &str) -> bool {
        self.vars.contains_key(key)
    }

    /// The raw value, untrimmed, as the process holds it.
    #[must_use]
    pub fn raw(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str)
    }

    /// `env(key, fallback)`: unset, or set to nothing but whitespace, yields `fallback`;
    /// otherwise the value, trimmed.
    #[must_use]
    pub fn get<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        match self.vars.get(key) {
            Some(v) if !js_trim(v).is_empty() => js_trim(v),
            _ => fallback,
        }
    }

    /// `env(key, '')`.
    #[must_use]
    pub fn get_or_empty(&self, key: &str) -> &str {
        self.get(key, "")
    }

    /// `flag(key, fallback)`: lowercased, then anything outside `false`/`0`/`no`/`off` is true.
    /// A value of `maybe`, `nope` or `0.0` is therefore **true**, which is the behaviour three
    /// live sites are configured against.
    #[must_use]
    pub fn flag(&self, key: &str, fallback: bool) -> bool {
        let default = if fallback { "true" } else { "false" };
        let v = self.get(key, default).to_lowercase();
        !matches!(v.as_str(), "false" | "0" | "no" | "off")
    }

    /// `env('SMTP_SECURE', 'true') !== 'false'`: trimmed like `env`, compared exactly, so
    /// `FALSE` and `False` both mean **true**.
    #[must_use]
    pub fn secure_dialect(&self, key: &str) -> bool {
        self.get(key, "true") != "false"
    }

    /// `process.env.TRUST_PROXY === 'true'`: the raw value, never trimmed, compared exactly, so
    /// a trailing space or `TRUE` means **false**.
    #[must_use]
    pub fn exact_true_dialect(&self, key: &str) -> bool {
        self.raw(key) == Some("true")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checklist item 1.
    #[test]
    fn env_treats_blank_as_unset_and_trims_the_rest() {
        let mut env = Env::empty();
        env.set("A", "  spaced  ")
            .set("B", "   ")
            .set("C", "")
            .set("D", "\u{feff}\u{00a0}\t\n")
            .set("E", "\u{feff}kept\u{00a0}");
        assert_eq!(env.get("A", "d"), "spaced");
        assert_eq!(env.get("B", "d"), "d", "all whitespace means unset");
        assert_eq!(env.get("C", "d"), "d");
        assert_eq!(
            env.get("D", "d"),
            "d",
            "U+FEFF and U+00A0 are whitespace in JS"
        );
        assert_eq!(env.get("E", "d"), "kept");
        assert_eq!(env.get("MISSING", "d"), "d");
        assert_eq!(env.get_or_empty("MISSING"), "");
        // U+0085 is whitespace to Rust and not to JavaScript: it must survive the trim.
        let mut nel = Env::empty();
        nel.set("N", "\u{0085}");
        assert_eq!(nel.get("N", "d"), "\u{0085}");
    }

    /// Checklist item 2: the false set is exactly these four words, lowercased.
    #[test]
    fn flag_accepts_only_four_false_values() {
        for v in ["false", "FALSE", "False", "0", "no", "NO", "off", "OFF"] {
            let mut env = Env::empty();
            env.set("F", v);
            assert!(!env.flag("F", true), "{v:?} should be false");
        }
        for v in [
            "true", "1", "yes", "on", "maybe", "nope", "0.0", "00", "-0", "falsey", "off!",
        ] {
            let mut env = Env::empty();
            env.set("F", v);
            assert!(env.flag("F", true), "{v:?} should be true");
        }
        // " off " trims to "off" through env(), so it is false after all — the one case where the
        // trim and the lowercase interact.
        let mut spaced = Env::empty();
        spaced.set("F", " off ");
        assert!(!spaced.flag("F", true));
    }

    #[test]
    fn flag_falls_back_to_its_default() {
        let env = Env::empty();
        assert!(env.flag("MISSING", true));
        assert!(!env.flag("MISSING", false));
        let mut blank = Env::empty();
        blank.set("MISSING", "   ");
        assert!(blank.flag("MISSING", true));
        assert!(!blank.flag("MISSING", false));
    }

    /// Checklist item 3: three dialects, kept apart.
    #[test]
    fn the_three_boolean_dialects_stay_distinct() {
        let mut env = Env::empty();
        env.set("SMTP_SECURE", "FALSE").set("TRUST_PROXY", "TRUE");
        assert!(
            env.secure_dialect("SMTP_SECURE"),
            "SMTP_SECURE compares case-sensitively against 'false'"
        );
        assert!(
            !env.exact_true_dialect("TRUST_PROXY"),
            "TRUST_PROXY compares case-sensitively against 'true'"
        );

        let mut spaced = Env::empty();
        spaced
            .set("SMTP_SECURE", " false ")
            .set("TRUST_PROXY", " true ");
        assert!(
            !spaced.secure_dialect("SMTP_SECURE"),
            "SMTP_SECURE is trimmed by env() before the comparison"
        );
        assert!(
            !spaced.exact_true_dialect("TRUST_PROXY"),
            "TRUST_PROXY is not trimmed, so a padded value is not 'true'"
        );

        let mut off = Env::empty();
        off.set("SMTP_SECURE", "off").set("TRUST_PROXY", "off");
        assert!(
            off.secure_dialect("SMTP_SECURE"),
            "flag()'s false words are not SMTP_SECURE's"
        );
        assert!(!off.exact_true_dialect("TRUST_PROXY"));

        // Defaults differ too: SMTP_SECURE defaults true, TRUST_PROXY false.
        let empty = Env::empty();
        assert!(empty.secure_dialect("SMTP_SECURE"));
        assert!(!empty.exact_true_dialect("TRUST_PROXY"));
        let mut blank = Env::empty();
        blank.set("TRUST_PROXY", "");
        assert!(!blank.exact_true_dialect("TRUST_PROXY"));
    }

    /// Checklist item 4.
    #[test]
    fn app_password_loses_every_kind_of_whitespace() {
        assert_eq!(strip_js_space("abcd efgh ijkl mnop"), "abcdefghijklmnop");
        assert_eq!(
            strip_js_space("\tabcd\u{00a0}efgh\r\nijkl\u{feff}mnop "),
            "abcdefghijklmnop"
        );
        assert_eq!(strip_js_space(""), "");
    }

    #[test]
    fn dotenv_values_lose_to_the_real_environment() {
        let mut env = Env::empty();
        env.set("REAL", "process");
        env.set_if_absent("REAL", "dotenv");
        env.set_if_absent("ONLY_DOTENV", "dotenv");
        assert_eq!(env.get_or_empty("REAL"), "process");
        assert_eq!(env.get_or_empty("ONLY_DOTENV"), "dotenv");
    }

    /// `.env` loses even when the real value is blank: `in process.env` is a presence test.
    #[test]
    fn a_blank_real_value_still_beats_dotenv() {
        let mut env = Env::empty();
        env.set("BLANK", "");
        env.set_if_absent("BLANK", "dotenv");
        assert_eq!(env.raw("BLANK"), Some(""));
        assert_eq!(env.get("BLANK", "default"), "default");
    }
}
