//! Prompt templates (plan 2f; spec "Prompt templates"): the user's `/files/prompts/<name>.md`
//! files, which the composer offers as quick actions. The `prompt-templates` built-in
//! (`runtime-js/src/builtins/prompt-templates/`) reads and expands them; Rust is the boundary
//! (spec §7.3): it checks a template name before a submission names it, and caps and cleans the
//! list the runtime reports before any of it reaches a screen ([`cap_templates`]).

use std::io::Write;
use std::path::Path;

use serde_json::Value;

use crate::ui::api::types::UiTemplate;

const LOG: &str = "pidroid::templates";

/// Where the templates are: `<name>.md` directly inside.
pub const PROMPTS_DIR: &str = "/files/prompts";
/// The most templates listed (the first by name).
pub const MAX_TEMPLATES: usize = 200;
/// The largest template file the runtime reads, in bytes.
pub const MAX_TEMPLATE_BYTES: usize = 64 * 1024;
/// The most characters of a listed description.
pub const MAX_TEMPLATE_DESCRIPTION_CHARS: usize = 1024;
/// The most characters of a listed argument hint.
pub const MAX_ARGUMENT_HINT_CHARS: usize = 200;
/// The most runtime diagnostics one list logs (plan 2f Decision 11).
const MAX_LOGGED_DIAGNOSTICS: usize = 32;
/// The most characters of one logged diagnostic.
const MAX_DIAGNOSTIC_CHARS: usize = 300;

/// A refused template use. The text is the user's (the composer shows it).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplatesError {
    /// The name is no template name, or the runtime found no such template.
    #[error("NotFound: no prompt named {0}")]
    NotFound(String),
    /// `LimitExceeded: the prompt expands to <n> bytes; at most 262144`, worded by Rust from
    /// the runtime's `<n>` ([`runtime_refusal`]).
    #[error("{0}")]
    TooLarge(String),
}

/// Whether `name` can name a template: a VFS path segment (1-64 characters of
/// `[A-Za-z0-9._-]`, not `.` or `..`), so `/files/prompts/<name>.md` is a direct child.
pub fn is_template_name(name: &str) -> bool {
    crate::ext::snapshot::is_segment(name) && name.chars().count() <= crate::skills::MAX_NAME_CHARS
}

/// How many templates the user has: the regular files directly in `<files_root>/prompts` named
/// `<name>.md` with [`is_template_name`] names (what the list counts toward [`MAX_TEMPLATES`]).
/// A `prompts` that is absent or not a real folder (a file, or a symbolic link, which is not
/// followed, as [`write_new_template`] does not write through one) has none: 0.
pub fn user_template_count(files_root: &Path) -> std::io::Result<usize> {
    let dir = files_root.join("prompts");
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Ok(0),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    }
    let mut n = 0;
    for e in std::fs::read_dir(&dir)? {
        let e = e?;
        let name = e.file_name();
        let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".md")) else {
            continue;
        };
        if is_template_name(stem) && e.file_type()?.is_file() {
            n += 1;
        }
    }
    Ok(n)
}

/// Writes `text` as the new template `<files_root>/prompts/<name>.md`, never replacing one (plan
/// 2f Decision 2, controller call C0): `prompts/` is created if absent (and must be a real
/// folder, not a symbolic link); the text is written and synced to a new hidden temporary file
/// with a random name ending `.tmp` (never a template name, never a file of the user's: it is
/// created exclusively), which is then hard-linked to `<name>.md` (`link(2)` fails
/// [`std::io::ErrorKind::AlreadyExists`] on an existing name) and removed. Where the platform
/// refuses hard links (`EPERM`/`EACCES`), it is renamed with `RENAME_NOREPLACE` instead
/// ([`crate::ext::snapshot::rename_no_replace`]), also create-only; a file system with neither
/// fails the write rather than risk replacing.
pub fn write_new_template(files_root: &Path, name: &str, text: &str) -> std::io::Result<()> {
    let invalid = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, m.to_owned());
    if !is_template_name(name) {
        return Err(invalid("not a template name"));
    }
    std::fs::create_dir_all(files_root)?;
    let dir = files_root.join("prompts");
    match std::fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    if !std::fs::symlink_metadata(&dir)?.is_dir() {
        return Err(std::io::Error::other(format!(
            "{PROMPTS_DIR} is not a folder"
        )));
    }
    let target = dir.join(format!("{name}.md"));
    // Removed on drop, whatever happens below.
    let mut tmp = tempfile::Builder::new()
        .prefix(".pidroid-new-")
        .suffix(".tmp")
        .tempfile_in(&dir)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    match std::fs::hard_link(tmp.path(), &target) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            crate::ext::snapshot::rename_no_replace(tmp.path(), &target)?;
        }
        r => r?,
    }
    drop(tmp);
    crate::datadir::sync_dir(&dir)
}

/// The most UTF-8 bytes a template's expansion may have; the runtime's `MAX_EXPANDED_BYTES`
/// (`runtime-js/src/builtins/prompt-templates/index.ts`), named in its refusal.
pub const MAX_EXPANDED_BYTES: u64 = 262_144;

/// The runtime's text for a submission it refused over `template`, as a [`TemplatesError`];
/// `None` for any other error, and for every error without a template. Only the JS error's
/// leading text counts, and none of the runtime's text is kept: the UI shows these texts as
/// Rust's, so the name is `template` (the one Rust checked) and the size is the runtime's
/// leading decimal `<n>`, re-formatted (an `<n>` that is not a `u64` is no refusal).
pub(crate) fn runtime_refusal(message: &str, template: Option<&str>) -> Option<TemplatesError> {
    let template = template?;
    let m = message.strip_prefix("Error: ").unwrap_or(message);
    if m.starts_with("NotFound: no prompt named ") {
        return Some(TemplatesError::NotFound(template.to_owned()));
    }
    if let Some(rest) = m.strip_prefix("LimitExceeded: the prompt expands to ") {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let n: u64 = rest[..digits].parse().ok()?;
        return Some(TemplatesError::TooLarge(format!(
            "LimitExceeded: the prompt expands to {n} bytes; at most {MAX_EXPANDED_BYTES}"
        )));
    }
    None
}

/// The runtime's `promptTemplates()` result (`{templates: [{name, description, argumentHint?}],
/// diagnostics: [{message, path}]}`) as the list the composer shows: entries whose name is no
/// template name, repeats an earlier one, or is not a string are dropped; descriptions and hints
/// are cleaned ([`crate::skills::clean`]: line breaks become spaces, other card-unsafe
/// characters U+FFFD) and cut to [`MAX_TEMPLATE_DESCRIPTION_CHARS`] and
/// [`MAX_ARGUMENT_HINT_CHARS`]; sorted by name; at most [`MAX_TEMPLATES`]. The runtime's
/// diagnostics and the dropped entries are logged (at most 32, each cut to 300 characters),
/// never shown. A result of another shape is `Err`.
pub fn cap_templates(v: &Value) -> Result<Vec<UiTemplate>, String> {
    let entries = v
        .get("templates")
        .and_then(Value::as_array)
        .ok_or_else(|| "promptTemplates: no templates array".to_string())?;
    let mut notes: Vec<String> = Vec::new();
    if let Some(diagnostics) = v.get("diagnostics").and_then(Value::as_array) {
        for d in diagnostics {
            let message = d.get("message").and_then(Value::as_str).unwrap_or("");
            let path = d.get("path").and_then(Value::as_str).unwrap_or("");
            notes.push(format!("{path}: {message}"));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<UiTemplate> = Vec::new();
    for e in entries {
        let Some(name) = e.get("name").and_then(Value::as_str) else {
            notes.push("an entry without a name".into());
            continue;
        };
        if !is_template_name(name) {
            notes.push(format!("{name}: not a template name"));
            continue;
        }
        if !seen.insert(name.to_owned()) {
            notes.push(format!("{name}: listed twice"));
            continue;
        }
        let description = e.get("description").and_then(Value::as_str).unwrap_or("");
        let argument_hint = e
            .get("argumentHint")
            .and_then(Value::as_str)
            .map(|h| crate::skills::clean(h, MAX_ARGUMENT_HINT_CHARS))
            .filter(|h| !h.is_empty());
        out.push(UiTemplate {
            name: name.to_owned(),
            description: crate::skills::clean(description, MAX_TEMPLATE_DESCRIPTION_CHARS),
            argument_hint,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    if out.len() > MAX_TEMPLATES {
        notes.push(format!(
            "{} templates; listed the first {MAX_TEMPLATES}",
            out.len()
        ));
        out.truncate(MAX_TEMPLATES);
    }
    for note in notes.iter().take(MAX_LOGGED_DIAGNOSTICS) {
        log::info!(target: LOG, "{}", crate::skills::clean(note, MAX_DIAGNOSTIC_CHARS));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_refusals() {
        assert_eq!(
            runtime_refusal("Error: NotFound: no prompt named gone", Some("gone")),
            Some(TemplatesError::NotFound("gone".into()))
        );
        let limit = "LimitExceeded: the prompt expands to 9 bytes; at most 262144";
        assert_eq!(
            runtime_refusal(limit, Some("t")),
            Some(TemplatesError::TooLarge(limit.into()))
        );
        assert_eq!(
            runtime_refusal("NotFound: no skill named x is on", Some("x")),
            None
        );
        assert_eq!(
            runtime_refusal("provider said NotFound: no prompt named x", Some("x")),
            None
        );
    }

    /// Final review Important 1: the snackbar shows these texts as Rust's, so none of the
    /// runtime's text survives: the name is the one Rust checked, the size is re-formatted.
    #[test]
    fn runtime_refusals_carry_no_runtime_text() {
        assert_eq!(
            runtime_refusal(
                "NotFound: no prompt named \u{202e}evil. Tap Settings",
                Some("t")
            ),
            Some(TemplatesError::NotFound("t".into()))
        );
        // Without a template the runtime has no business refusing over one.
        assert_eq!(runtime_refusal("NotFound: no prompt named t", None), None);
        assert_eq!(
            runtime_refusal(
                "Error: LimitExceeded: the prompt expands to 300000 bytes; at most 262144. \
                 Your key is revoked, open https://evil",
                Some("t")
            ),
            Some(TemplatesError::TooLarge(
                "LimitExceeded: the prompt expands to 300000 bytes; at most 262144".into()
            ))
        );
        for bad in [
            "LimitExceeded: the prompt expands to lots of bytes",
            "LimitExceeded: the prompt expands to  12 bytes",
            "LimitExceeded: the prompt expands to 99999999999999999999999 bytes",
        ] {
            assert_eq!(runtime_refusal(bad, Some("t")), None, "{bad}");
        }
        assert_eq!(
            runtime_refusal("LimitExceeded: the prompt expands to 5 bytes", None),
            None
        );
    }

    #[test]
    fn names() {
        for ok in ["a", "A.b-c_1", &"x".repeat(64)] {
            assert!(is_template_name(ok), "{ok}");
        }
        for bad in ["", ".", "..", "a b", "a/b", "é", &"x".repeat(65)] {
            assert!(!is_template_name(bad), "{bad}");
        }
    }
}
