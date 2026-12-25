//! Whether the user's edits to PiDroid's code still find the host functions they call. The candidate check answers them
//! with stand-ins, so it does not notice a call to a function the app has lost.

use super::overlay::{Overlay, OverlayEntry};

/// The host functions an earlier release had and this one does not, including the old name of a renamed one.
/// `tests/interface_pin.rs` fails until a removed function is listed here.
pub const RETIRED_HOST_FUNCTIONS: &[&str] = &[];

/// The first file of `overlay` that names one of `retired`, as a string or as a property of `__host`, and the name.
pub(crate) fn retired_call<'a>(
    overlay: &'a Overlay,
    retired: &[&'a str],
) -> Option<(&'a str, &'a str)> {
    overlay.files.iter().find_map(|(path, entry)| {
        let (OverlayEntry::Edited { bytes, .. } | OverlayEntry::New { bytes }) = entry else {
            return None;
        };
        let text = String::from_utf8_lossy(bytes);
        retired
            .iter()
            .find(|name| names(&text, name))
            .map(|name| (path.as_str(), *name))
    })
}

/// Whether `text` holds `name` as a whole string literal, or as `__host.name`.
fn names(text: &str, name: &str) -> bool {
    ['"', '\'', '`']
        .iter()
        .any(|q| text.contains(&format!("{q}{name}{q}")))
        || text
            .match_indices(&format!("__host.{name}"))
            .any(|(at, found)| {
                !text[at + found.len()..]
                    .starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '$')
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlay(text: &str) -> Overlay {
        let mut o = Overlay::default();
        o.files.insert(
            "src/a.ts".into(),
            OverlayEntry::New {
                bytes: text.as_bytes().to_vec(),
            },
        );
        o
    }

    #[test]
    fn a_retired_name_is_found_as_a_string_or_a_host_property() {
        for text in [
            "hostCall(\"gone_fn\", {})",
            "call<T>(\n  'gone_fn', {})",
            "const n = `gone_fn`;",
            "globalThis.__host.gone_fn(j, b)",
        ] {
            assert_eq!(
                retired_call(&overlay(text), &["gone_fn"]),
                Some(("src/a.ts", "gone_fn")),
                "{text}"
            );
        }
    }

    /// PiDroid's shipped code names no retired host function: an edited copy of such a file would be set aside.
    #[test]
    fn shipped_code_names_no_retired_host_function() {
        let mut dirs =
            vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/src")];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
                for name in RETIRED_HOST_FUNCTIONS {
                    assert!(!names(&text, name), "{}: {name}", path.display());
                }
            }
        }
    }

    #[test]
    fn a_longer_name_a_bare_word_and_a_deletion_are_not_calls() {
        for text in [
            "hostCall(\"gone_fn_v2\", {})",
            "__host.gone_fn_v2()",
            "// gone_fn was here",
        ] {
            assert_eq!(retired_call(&overlay(text), &["gone_fn"]), None, "{text}");
        }
        let mut o = Overlay::default();
        o.files.insert(
            "src/a.ts".into(),
            OverlayEntry::Deleted {
                base_hash: "0".into(),
            },
        );
        assert_eq!(retired_call(&o, &["gone_fn"]), None);
    }
}
