//! The one line that makes Codex run a hook the host gave it by flag: `[hooks.state.'KEY'] trusted_hash = "HASH"` in the
//! user-level `config.toml` of the home Codex runs with.
//!
//! Codex asks the person to trust a hook before it runs it and keeps the answer in that file, under the hook's key and the hash of
//! what the hook is; a hook given by `--config` is listed (`hooks/list`) with both, and `hooks.state` given the same way is ignored.
//! [`set_trusted_hash`] writes the line for one hook and nothing else: the file is read as text, the line is added or its hash
//! replaced, every other byte stays, and the file is replaced in one rename. A file this cannot read with certainty (a value that
//! does not end, the table written as an inline table or in dotted keys) is left as it is and the call says why.

use alloc::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Only one edit of a file at a time in this process.
static EDITING: Mutex<()> = Mutex::new(());

/// What the file's text says of the hook's table, as far as an edit needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// No table of the hook's key.
    No,
    /// A table of the hook's key whose header ends at the byte, with no `trusted_hash` in it.
    Table(usize),
    /// A table whose `trusted_hash` value is the span.
    Hash(usize, usize),
}

struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn starts(&self, prefix: &str) -> bool {
        self.text[self.at..].starts_with(prefix)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.at += 1;
        }
    }

    /// One part of a key: bare, `"basic"` or `'literal'`.
    fn key_part(&mut self) -> Result<String, String> {
        match self.peek() {
            Some('"') => {
                self.at += 1;
                let mut out = String::new();
                loop {
                    match self.bump() {
                        Some('"') => return Ok(out),
                        Some('\\') => out.push(self.escape()?),
                        Some(c) if c != '\n' => out.push(c),
                        _ => return Err("a quoted key does not end".to_owned()),
                    }
                }
            }
            Some('\'') => {
                self.at += 1;
                let start = self.at;
                while let Some(c) = self.bump() {
                    if c == '\'' {
                        return Ok(self.text[start..self.at - 1].to_owned());
                    }
                    if c == '\n' {
                        break;
                    }
                }
                Err("a quoted key does not end".to_owned())
            }
            Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '-' => {
                let start = self.at;
                while self
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                {
                    self.at += 1;
                }
                Ok(self.text[start..self.at].to_owned())
            }
            _ => Err("a key is not one this reads".to_owned()),
        }
    }

    fn escape(&mut self) -> Result<char, String> {
        match self.bump() {
            Some('\\') => Ok('\\'),
            Some('"') => Ok('"'),
            Some('n') => Ok('\n'),
            Some('t') => Ok('\t'),
            Some('r') => Ok('\r'),
            Some('b') => Ok('\u{8}'),
            Some('f') => Ok('\u{c}'),
            Some('e') => Ok('\u{1b}'),
            Some(kind @ ('u' | 'U')) => {
                let width = if kind == 'u' { 4 } else { 8 };
                let digits = self
                    .text
                    .get(self.at..self.at + width)
                    .ok_or("an escape does not end")?;
                self.at += width;
                u32::from_str_radix(digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| "an escape names no character".to_owned())
            }
            _ => Err("an escape is not one this reads".to_owned()),
        }
    }

    /// A dotted key path, up to the first character that is not part of one.
    fn key_path(&mut self) -> Result<Vec<String>, String> {
        let mut path = Vec::new();
        loop {
            self.blanks();
            path.push(self.key_part()?);
            self.blanks();
            if self.peek() == Some('.') {
                self.at += 1;
            } else {
                return Ok(path);
            }
        }
    }

    /// Past one value, to where it ends on its line (before a comment or the line's end), however many lines it spans.
    fn value(&mut self) -> Result<(), String> {
        let mut depth = 0_usize;
        loop {
            let Some(c) = self.peek() else {
                return if depth == 0 {
                    Ok(())
                } else {
                    Err("a value does not end".to_owned())
                };
            };
            match c {
                '"' if self.starts("\"\"\"") => {
                    self.at += 3;
                    loop {
                        if self.starts("\"\"\"") {
                            self.at += 3;
                            while self.peek() == Some('"') {
                                self.at += 1;
                            }
                            break;
                        }
                        match self.bump() {
                            Some('\\') => {
                                self.bump();
                            }
                            Some(_) => {}
                            None => return Err("a string does not end".to_owned()),
                        }
                    }
                }
                '\'' if self.starts("'''") => {
                    self.at += 3;
                    loop {
                        if self.starts("'''") {
                            self.at += 3;
                            while self.peek() == Some('\'') {
                                self.at += 1;
                            }
                            break;
                        }
                        if self.bump().is_none() {
                            return Err("a string does not end".to_owned());
                        }
                    }
                }
                '"' => {
                    self.at += 1;
                    loop {
                        match self.bump() {
                            Some('"') => break,
                            Some('\\') => {
                                self.bump();
                            }
                            Some('\n') | None => return Err("a string does not end".to_owned()),
                            Some(_) => {}
                        }
                    }
                }
                '\'' => {
                    self.at += 1;
                    loop {
                        match self.bump() {
                            Some('\'') => break,
                            Some('\n') | None => return Err("a string does not end".to_owned()),
                            Some(_) => {}
                        }
                    }
                }
                '[' | '{' => {
                    depth += 1;
                    self.at += 1;
                }
                ']' | '}' => {
                    depth = depth
                        .checked_sub(1)
                        .ok_or("a bracket closes what was not opened")?;
                    self.at += 1;
                }
                '#' => {
                    if depth == 0 {
                        return Ok(());
                    }
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                '\n' => {
                    if depth == 0 {
                        return Ok(());
                    }
                    self.at += 1;
                }
                _ => self.at += c.len_utf8(),
            }
        }
    }

    /// Past the rest of the line, which may hold a comment and nothing else.
    fn end_of_line(&mut self) -> Result<(), String> {
        self.blanks();
        match self.peek() {
            None | Some('\n') => Ok(()),
            Some('\r') if self.starts("\r\n") => Ok(()),
            Some('#') => {
                while self.peek().is_some_and(|c| c != '\n') {
                    self.at += 1;
                }
                Ok(())
            }
            _ => Err("a line holds more than this reads".to_owned()),
        }
    }
}

/// What the text says of the table `[hooks.state.'key']`, or why an edit would not be sure.
fn find(text: &str, key: &str) -> Result<Found, String> {
    let wanted = ["hooks", "state", key];
    let mut cursor = Cursor { text, at: 0 };
    let mut table: Vec<String> = Vec::new();
    let mut found = Found::No;
    loop {
        // Blank lines, comments and the line's start.
        while matches!(cursor.peek(), Some(' ' | '\t' | '\r' | '\n')) {
            cursor.at += 1;
        }
        if cursor.peek() == Some('#') {
            while cursor.peek().is_some_and(|c| c != '\n') {
                cursor.at += 1;
            }
            continue;
        }
        let Some(first) = cursor.peek() else {
            return Ok(found);
        };
        if first == '[' {
            let array = cursor.starts("[[");
            cursor.at += if array { 2 } else { 1 };
            let path = cursor.key_path()?;
            cursor.blanks();
            let close = if array { "]]" } else { "]" };
            if !cursor.starts(close) {
                return Err("a table header does not end".to_owned());
            }
            cursor.at += close.len();
            cursor.end_of_line()?;
            if path.len() >= 3 && path[..3] == wanted {
                if array || path.len() > 3 || found != Found::No {
                    return Err(
                        "the hook's entry is written in a form this does not edit".to_owned()
                    );
                }
                found = Found::Table(cursor.at);
            }
            if array && path.first().is_some_and(|first| first == "hooks") && path.len() <= 2 {
                return Err("`hooks` holds an array of tables".to_owned());
            }
            table = path;
        } else {
            let path = cursor.key_path()?;
            cursor.blanks();
            if cursor.peek() != Some('=') {
                return Err("a line is not a key and a value".to_owned());
            }
            cursor.at += 1;
            cursor.blanks();
            let value_start = cursor.at;
            cursor.value()?;
            let mut end = cursor.at;
            while end > value_start && text.as_bytes()[end - 1].is_ascii_whitespace() {
                end -= 1;
            }
            let full: Vec<String> = table.iter().cloned().chain(path.iter().cloned()).collect();
            let inside = full.len() >= 3 && full[..3] == wanted;
            if full == ["hooks"] || full == ["hooks", "state"] {
                return Err("`hooks` or `hooks.state` is a value, not a table".to_owned());
            }
            if inside {
                if table.len() == 3 && table[..3] == wanted && path == ["trusted_hash"] {
                    found = Found::Hash(value_start, end);
                    continue;
                }
                if table.len() < 3 || table[..3] != wanted {
                    return Err(
                        "the hook's entry is written as dotted keys or an inline table".to_owned(),
                    );
                }
            }
        }
    }
}

/// The text with the table of `key` holding `hash`, or `None` when it already does. Everything else is as it was.
///
/// # Errors
///
/// Why the text is not one an edit is sure of.
pub fn edited(text: &str, key: &str, hash: &str) -> Result<Option<String>, String> {
    if key.chars().any(char::is_control) || hash.chars().any(|c| c == '"' || c.is_control()) {
        return Err("the key or the hash holds a character a TOML string cannot".to_owned());
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let value = format!("\"{hash}\"");
    match find(text, key)? {
        Found::Hash(start, end) => {
            if text[start..end] == value {
                return Ok(None);
            }
            Ok(Some(format!("{}{value}{}", &text[..start], &text[end..])))
        }
        Found::Table(at) => {
            let mut at = at;
            // After the header's own line break.
            if text[at..].starts_with("\r\n") {
                at += 2;
            } else if text[at..].starts_with('\n') {
                at += 1;
            }
            let lead = if at > 0 && !text[..at].ends_with('\n') {
                newline
            } else {
                ""
            };
            Ok(Some(format!(
                "{}{lead}trusted_hash = {value}{newline}{}",
                &text[..at],
                &text[at..]
            )))
        }
        Found::No => {
            let mut out = text.to_owned();
            if !out.is_empty() {
                if !out.ends_with('\n') {
                    out.push_str(newline);
                }
                out.push_str(newline);
            }
            let name = if key.contains('\'') {
                format!("\"{}\"", key.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                format!("'{key}'")
            };
            out.push_str(&format!(
                "[hooks.state.{name}]{newline}trusted_hash = {value}{newline}"
            ));
            Ok(Some(out))
        }
    }
}

/// Puts `trusted_hash = "hash"` under `[hooks.state.'key']` in the file `config`, making the file when there is none. `true` when
/// the file changed. The write is a temporary file beside it and a rename, so a reader sees the old file or the new one.
///
/// # Errors
///
/// Why the file could not be read, is not one an edit is sure of, or could not be replaced; it is as it was.
pub fn set_trusted_hash(config: &Path, key: &str, hash: &str) -> Result<bool, String> {
    let _only = EDITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // A link to the file is written through, never replaced.
    let target: PathBuf = std::fs::canonicalize(config).unwrap_or_else(|_| config.to_path_buf());
    let text = match std::fs::read(&target) {
        Ok(bytes) => String::from_utf8(bytes)
            .map_err(|_| format!("{} is not UTF-8 text", target.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("{} cannot be read ({error})", target.display())),
    };
    let Some(next) = edited(&text, key, hash)
        .map_err(|why| format!("{} is left as it is: {why}", target.display()))?
    else {
        return Ok(false);
    };
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| format!("{} has no folder", target.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("{} cannot be made ({error})", parent.display()))?;
    let temporary = parent.join(format!(
        ".config.toml.{}.{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    ));
    let written = std::fs::write(&temporary, next.as_bytes())
        .and_then(|()| match std::fs::metadata(&target) {
            Ok(meta) => std::fs::set_permissions(&temporary, meta.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| std::fs::rename(&temporary, &target));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("{} cannot be written ({error})", target.display()));
    }
    Ok(true)
}

/// Codex's home for a launch: `CODEX_HOME` of what the launch sets over this process's environment (not over it when
/// `clear_env`), else `.codex` in the home directory (`USERPROFILE` on Windows, `HOME` elsewhere).
#[must_use]
pub fn codex_home(env: &BTreeMap<OsString, OsString>, clear_env: bool) -> Option<PathBuf> {
    let get = |name: &str| {
        env.iter()
            .find(|(key, _)| key.to_string_lossy().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.clone())
            .or_else(|| {
                if clear_env {
                    None
                } else {
                    std::env::var_os(name)
                }
            })
            .filter(|value| !value.is_empty())
    };
    if let Some(dir) = get("CODEX_HOME") {
        return Some(PathBuf::from(dir));
    }
    let home = if cfg!(windows) {
        get("USERPROFILE").or_else(|| get("HOME"))
    } else {
        get("HOME")
    };
    home.map(|home| PathBuf::from(home).join(".codex"))
}
