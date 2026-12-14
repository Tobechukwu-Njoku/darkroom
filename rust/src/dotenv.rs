//! The `.env` loader, for local runs. Containers set real environment variables and never reach it.
//!
//! `server.js` matches each line against `/^\s*([A-Z0-9_]+)\s*=\s*(.*?)\s*$/i`, skips anything whose
//! trimmed form starts with `#`, strips one matching pair of surrounding quotes, and assigns **only
//! if the name is absent from `process.env`** — so the real environment wins, and it wins even when
//! its value is blank, because `in` is a presence test. All of that is reproduced; a file this
//! loader cannot parse a line of is silently skipped, as it is today.

use std::io;
use std::path::Path;

use crate::jsenv::{Env, js_trim};

/// Merges `path` under `env`: values already present in `env` are kept.
///
/// Like Node, accepts a missing file or symlink target and decodes bytes as UTF-8 with replacement.
///
/// # Errors
///
/// Returns the I/O error if the file cannot be read.
pub fn merge_file(env: &mut Env, path: &Path) -> io::Result<()> {
    match std::fs::read(path) {
        Ok(bytes) => merge_str(env, &String::from_utf8_lossy(&bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Merges the contents of a `.env` file under `env`.
pub fn merge_str(env: &mut Env, text: &str) {
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if js_trim(line).starts_with('#') {
            continue;
        }
        if let Some((key, value)) = parse_line(line) {
            env.set_if_absent(key, value);
        }
    }
}

/// One line, or `None` when it does not match the assignment shape.
fn parse_line(line: &str) -> Option<(&str, String)> {
    let rest = line.trim_start_matches(is_space);
    let eq = rest.find('=')?;
    let (name, after) = rest.split_at(eq);
    let key = name.trim_end_matches(is_space);
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let value = after[1..]
        .trim_start_matches(is_space)
        .trim_end_matches(is_space);
    if value.contains(['\r', '\n', '\u{2028}', '\u{2029}']) {
        return None;
    }
    // Assigning to process.env passes the unquoted value to the OS as a NUL-terminated string.
    let unquoted = unquote(value);
    let value = unquoted
        .split_once('\0')
        .map_or(unquoted, |(prefix, _)| prefix);
    Some((key, value.to_owned()))
}

/// `/^(['"])(.*)\1$/` — one matching pair of quotes, and only a pair.
fn unquote(value: &str) -> &str {
    let mut chars = value.chars();
    let (Some(first), Some(last)) = (chars.next(), chars.next_back()) else {
        return value;
    };
    if (first == '\'' || first == '"') && first == last {
        &value[first.len_utf8()..value.len() - last.len_utf8()]
    } else {
        value
    }
}

/// `\s` in the loader's regex, which is JavaScript's whitespace class, not Rust's.
fn is_space(c: char) -> bool {
    crate::jsenv::is_js_space(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checklist item 12.
    #[test]
    fn dotenv_is_parsed_like_the_node_loader() {
        let mut env = Env::empty();
        env.set("SITE_NAME", "from the real environment");
        merge_str(
            &mut env,
            concat!(
                "SITE_NAME=from the file\n",
                "# comment\n",
                "   # indented comment\n",
                "SITE_SLOGAN = spaced out   \n",
                "QUOTED=\"double quoted\"\n",
                "SINGLE='single quoted'\n",
                "MISMATCHED=\"not a pair'\n",
                "lower_case=accepted\n",
                "EMPTY=\n",
                "NO_EQUALS\n",
                "BAD-NAME=skipped\n",
                "WITH_HASH=value # not a comment\r\n",
                "ONE_QUOTE=\"\n",
            ),
        );
        assert_eq!(env.get_or_empty("SITE_NAME"), "from the real environment");
        assert_eq!(env.get_or_empty("SITE_SLOGAN"), "spaced out");
        assert_eq!(env.get_or_empty("QUOTED"), "double quoted");
        assert_eq!(env.get_or_empty("SINGLE"), "single quoted");
        assert_eq!(env.get_or_empty("MISMATCHED"), "\"not a pair'");
        assert_eq!(env.get_or_empty("lower_case"), "accepted");
        assert_eq!(env.raw("EMPTY"), Some(""));
        assert!(!env.has("NO_EQUALS"));
        assert!(!env.has("BAD-NAME"));
        assert!(!env.has("BAD"));
        assert_eq!(env.get_or_empty("WITH_HASH"), "value # not a comment");
        assert_eq!(env.raw("ONE_QUOTE"), Some("\""), "a lone quote is kept");
    }

    #[test]
    fn a_missing_file_is_not_an_error() {
        let mut env = Env::empty();
        merge_file(&mut env, Path::new("/nonexistent/.env")).expect("missing file is optional");
        assert!(!env.has("ANYTHING"));
    }
}
