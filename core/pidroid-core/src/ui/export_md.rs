//! Markdown export of a conversation (plan 2f Task 5, spec "Markdown export"): the runtime's
//! `exportMarkdown` (`runtime-js/src/export-md.ts`) formats it; Rust re-checks the size, names
//! the file and stages it directly inside `<cache>/export/`, where Kotlin's `ExportFiles.staged`
//! accepts it for Save (`copyToTarget`) and Share (`shareFile`, a `FileProvider` URI).

use std::path::{Path, PathBuf};

use crate::app::AppError;

/// The staging directory's name under the app's cache (`ExportFiles.DIR`, `file_paths.xml`).
pub const EXPORT_STAGING_DIR: &str = "export";

/// The largest export, in UTF-8 bytes (`export-md.ts` `MAX_EXPORT_BYTES`; Rust checks again).
pub const MAX_EXPORT_BYTES: usize = 8 * 1024 * 1024;

/// The refusal past [`MAX_EXPORT_BYTES`], as the runtime words it (after `LimitExceeded: `).
pub(crate) const EXPORT_LIMIT_TEXT: &str = "the conversation is over 8 MiB as Markdown";

/// Most characters of the title in a file name.
const MAX_NAME_TITLE_CHARS: usize = 60;

/// The file name for an export of a conversation titled `title` on `date` (`yyyy-mm-dd`): the
/// title with each of `/\:*?"<>|` and every control or format character
/// ([`crate::broker::capability::card_unsafe`]: a bidi override could disguise the extension)
/// replaced by `-`, whitespace runs
/// as one space, trimmed of spaces and dots, cut to 60 characters (and trimmed again);
/// `Conversation` when nothing is left; then ` <date>.md`.
pub fn export_file_name(title: &str, date: &str) -> String {
    format!("{} {date}.md", name_title(title))
}

/// The cleaned title [`export_file_name`] builds on (also the bug report's file name).
pub(crate) fn name_title(title: &str) -> String {
    let mut cleaned = String::with_capacity(title.len());
    let mut space = false;
    for c in title.chars() {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if space {
            cleaned.push(' ');
            space = false;
        }
        cleaned.push(
            if crate::broker::capability::card_unsafe(c) || "/\\:*?\"<>|".contains(c) {
                '-'
            } else {
                c
            },
        );
    }
    let trim = |s: &str| s.trim_matches(|c| c == ' ' || c == '.').to_owned();
    let cut: String = trim(&cleaned).chars().take(MAX_NAME_TITLE_CHARS).collect();
    let name = trim(&cut);
    if name.is_empty() {
        "Conversation".to_owned()
    } else {
        name
    }
}

/// Whether `at` is `yyyy-mm-dd hh:mm` (ASCII digits).
pub(crate) fn valid_exported_at(at: &str) -> bool {
    let b = at.as_bytes();
    b.len() == 16
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b' ',
            13 => *c == b':',
            _ => c.is_ascii_digit(),
        })
}

/// Empties `staging` (creating it). Blocking.
pub(crate) fn clear_staging(staging: &Path) -> Result<(), AppError> {
    let io = |what: &str, e: std::io::Error| {
        AppError::Failed(format!("Could not stage the export ({what}): {e}"))
    };
    match std::fs::remove_dir_all(staging) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io("clearing", e)),
    }
    std::fs::create_dir_all(staging).map_err(|e| io("creating", e))
}

/// Empties `staging` (creating it) and writes `markdown` there as `name`; the file's path.
/// Blocking.
pub(crate) fn stage(staging: &Path, name: &str, markdown: &str) -> Result<PathBuf, AppError> {
    clear_staging(staging)?;
    let path = staging.join(name);
    std::fs::write(&path, markdown)
        .map_err(|e| AppError::Failed(format!("Could not stage the export (writing): {e}")))?;
    Ok(path)
}
