//! Skills from a git URL (Settings → Skills → Add from git): where a skill came from, what the
//! user may type, and what the fetch may reach. The runtime half of the core skills feature
//! (`runtime-js/src/skill-source.ts`) does the fetch, under a [`crate::broker::JobScope`] built
//! here; the files it leaves are reviewed like any other skill's.

use serde::{Deserialize, Serialize};

use crate::ui::api::types::UiSkillOrigin;

/// Where a user skill's approved files came from. The URL, ref and folder are what the user
/// typed; `commit` and `kind` are what the runtime reported for that fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillSource {
    pub url: String,
    /// A branch, tag or commit id; empty for the repository's default branch.
    #[serde(rename = "ref")]
    pub reference: String,
    /// The skill's folder in the repository; empty for its top.
    pub folder: String,
    pub commit: String,
    pub kind: RefKind,
}

/// What a fetched ref is, which decides whether it is checked for updates or changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RefKind {
    Branch,
    Tag,
    Commit,
}

impl RefKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::Branch => "branch",
            Self::Tag => "tag",
            Self::Commit => "commit",
        }
    }
}

impl SkillSource {
    /// The source as the screens show it: plain text, card-unsafe characters replaced.
    pub(crate) fn view(&self) -> UiSkillOrigin {
        UiSkillOrigin {
            url: super::clean(&self.url, MAX_URL_BYTES),
            reference: super::clean(&self.reference, MAX_REF_BYTES),
            folder: super::clean(&self.folder, MAX_FOLDER_BYTES),
            commit: super::clean(&self.commit, 64),
            kind: self.kind.code().into(),
        }
    }
}

/// Longest URL, ref and folder taken, in bytes.
pub const MAX_URL_BYTES: usize = 2048;
pub const MAX_REF_BYTES: usize = 255;
pub const MAX_FOLDER_BYTES: usize = 512;

/// The repository, ref and folder the user typed, checked and trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInput {
    /// The repository's `https` address, with no user name, query or fragment and no
    /// trailing `/`.
    pub url: String,
    pub reference: String,
    pub folder: String,
}

/// Checks what the user typed; the error is the screen's text.
pub fn parse_input(url: &str, reference: &str, folder: &str) -> Result<SourceInput, String> {
    let url = url.trim().trim_end_matches('/');
    let parsed = url::Url::parse(url).map_err(|_| "That is not a URL.".to_string())?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        return Err("Use an https:// address.".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Leave the user name and password out of the address.".into());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() || url.len() > MAX_URL_BYTES {
        return Err("Use the repository's address, without ? or #.".into());
    }
    let reference = reference.trim();
    // git's rules for a ref name that matter here (https://git-scm.com/docs/git-check-ref-format).
    let bad_ref = reference.len() > MAX_REF_BYTES
        || reference.starts_with('-')
        || reference.contains("..")
        || reference
            .chars()
            .any(|c| c.is_control() || " ~^:?*[\\".contains(c));
    if bad_ref {
        return Err("That is not a branch, tag or commit id.".into());
    }
    let folder = folder.trim().trim_matches('/');
    let bad_folder = folder.len() > MAX_FOLDER_BYTES
        || folder.contains('\\')
        || (!folder.is_empty()
            && folder
                .split('/')
                .any(|s| s.is_empty() || s == "." || s == ".." || s.eq_ignore_ascii_case(".git")))
        || folder.chars().any(char::is_control);
    if bad_folder {
        return Err("That is not a folder in the repository.".into());
    }
    Ok(SourceInput {
        url: parsed.as_str().trim_end_matches('/').to_owned(),
        reference: reference.to_owned(),
        folder: folder.to_owned(),
    })
}

impl SourceInput {
    /// The two page requests a shallow fetch of this repository makes (git's smart HTTP), and
    /// no others: a fetch cannot push.
    pub fn pages(&self) -> Result<[(&'static str, url::Url); 2], String> {
        let page = |path: &str| {
            url::Url::parse(&format!("{}/{path}", self.url)).map_err(|e| e.to_string())
        };
        Ok([
            ("GET", page("info/refs")?),
            ("POST", page("git-upload-pack")?),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_an_https_repository_with_a_ref_and_folder() {
        let s = parse_input(" https://Example.com/o/r.git/ ", " v1.0 ", "/skills/a/").unwrap();
        assert_eq!(s.url, "https://example.com/o/r.git");
        assert_eq!(s.reference, "v1.0");
        assert_eq!(s.folder, "skills/a");
        let pages = s.pages().unwrap();
        assert_eq!(pages[0].1.as_str(), "https://example.com/o/r.git/info/refs");
        assert_eq!(pages[1].0, "POST");
    }

    #[test]
    fn refuses_other_schemes_credentials_and_odd_refs_and_folders() {
        for url in [
            "http://example.com/r",
            "git@example.com:o/r",
            "https://u:p@example.com/r",
            "https://example.com/r?x=1",
            "nonsense",
        ] {
            assert!(parse_input(url, "", "").is_err(), "{url}");
        }
        for reference in ["-x", "a..b", "a b", "a:b"] {
            assert!(parse_input("https://example.com/r", reference, "").is_err());
        }
        for folder in ["../x", "a//b", "a/.git", "a\\b", "./a"] {
            assert!(
                parse_input("https://example.com/r", "", folder).is_err(),
                "{folder}"
            );
        }
    }
}
