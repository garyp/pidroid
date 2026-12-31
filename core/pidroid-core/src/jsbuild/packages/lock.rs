//! A lock's entry and the checks on it: nothing is downloaded for an entry that fails them.

use std::fmt;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

/// The one registry packages come from.
pub const REGISTRY: &str = "https://registry.npmjs.org";

/// As a lock holds it: untrusted.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct LockEntry {
    pub name: String,
    pub version: String,
    pub resolved: String,
    pub integrity: String,
}

/// The sha512 of a package's compressed file, which names it in the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Integrity([u8; 64]);

impl Integrity {
    /// `sha512-<base64>`, npm's form, holding one whole digest.
    pub fn parse(sri: &str) -> Option<Self> {
        let digest = STANDARD.decode(sri.strip_prefix("sha512-")?).ok()?;
        digest.try_into().ok().map(Self)
    }

    /// The integrity of a file with this digest.
    pub fn of(digest: [u8; 64]) -> Self {
        Self(digest)
    }

    /// The digest [`Self::hex`] wrote, and nothing else.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let digit = |b: u8| match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            _ => None,
        };
        let mut digest = [0; 64];
        if hex.len() != 2 * digest.len() {
            return None;
        }
        for (byte, pair) in digest.iter_mut().zip(hex.as_bytes().chunks_exact(2)) {
            *byte = digit(pair[0])? << 4 | digit(pair[1])?;
        }
        Some(Self(digest))
    }

    /// npm's form, `sha512-<base64>`.
    pub fn sri(&self) -> String {
        format!("sha512-{}", STANDARD.encode(self.0))
    }

    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// An entry that passed [`LockEntry::check`].
#[derive(Debug, Clone)]
pub struct CheckedEntry {
    pub name: String,
    pub version: String,
    pub url: url::Url,
    pub integrity: Integrity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockError {
    package: String,
    why: &'static str,
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Could not add {}: {}.", self.package, self.why)
    }
}

impl std::error::Error for LockError {}

/// Whether `name` is one npm package name: it is also safe as part of an address.
pub fn name_ok(name: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && !p.starts_with(['.', '_'])
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    };
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(rest) => rest
                .split_once('/')
                .is_some_and(|(scope, name)| part(scope) && part(name)),
            None => part(name),
        }
}

/// The registry's address of a version's tarball.
pub fn tarball_url(name: &str, version: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    format!("{REGISTRY}/{name}/-/{base}-{version}.tgz")
}

impl LockEntry {
    /// The entry, if it names one exact version of a package at the registry's own address for
    /// it and gives its sha512.
    pub fn check(&self) -> Result<CheckedEntry, LockError> {
        let refuse = |why| LockError {
            // Both are untrusted: no more of them than a real package needs.
            package: format!(
                "{}@{}",
                self.name.chars().take(214).collect::<String>(),
                self.version.chars().take(64).collect::<String>()
            )
            .escape_debug()
            .to_string(),
            why,
        };
        if !name_ok(&self.name) {
            return Err(refuse("its name is not a package name"));
        }
        if !semver::Version::parse(&self.version).is_ok_and(|v| v.build.is_empty()) {
            return Err(refuse("its version is not one exact version"));
        }
        // Compared as text, so no URL normalisation can widen what is accepted.
        if self.resolved != tarball_url(&self.name, &self.version) {
            return Err(refuse(
                "its address is not the npm registry's address for it",
            ));
        }
        let url =
            url::Url::parse(&self.resolved).map_err(|_| refuse("its address cannot be read"))?;
        let integrity = Integrity::parse(&self.integrity)
            .ok_or_else(|| refuse("it has no sha512 integrity"))?;
        Ok(CheckedEntry {
            name: self.name.clone(),
            version: self.version.clone(),
            url,
            integrity,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sri(digest: &[u8]) -> String {
        format!("sha512-{}", STANDARD.encode(digest))
    }

    fn entry(name: &str, version: &str) -> LockEntry {
        LockEntry {
            name: name.into(),
            version: version.into(),
            resolved: tarball_url(name, version),
            integrity: sri(&[7; 64]),
        }
    }

    #[test]
    fn a_plain_and_a_scoped_package_are_accepted() {
        let yaml = entry("yaml", "2.9.1").check().unwrap();
        assert_eq!(
            (yaml.name.as_str(), yaml.version.as_str()),
            ("yaml", "2.9.1")
        );
        assert_eq!(
            yaml.url.as_str(),
            "https://registry.npmjs.org/yaml/-/yaml-2.9.1.tgz"
        );
        assert_eq!(yaml.integrity.hex(), "07".repeat(64));

        let scoped = entry("@scope/pkg", "1.0.0-beta.1").check().unwrap();
        assert_eq!(
            scoped.url.as_str(),
            "https://registry.npmjs.org/@scope/pkg/-/pkg-1.0.0-beta.1.tgz"
        );
    }

    #[test]
    fn a_name_that_is_not_one_package_is_refused() {
        let long = "a".repeat(215);
        for name in [
            "../x", "a/b", ".a", "_a", "@s/", "@/a", "@s/a/b", "", "a b", "a%2f", &long,
        ] {
            assert!(!name_ok(name), "{name}");
            assert!(entry(name, "1.0.0").check().is_err(), "{name}");
        }
        assert!(name_ok(&"a".repeat(214)));
    }

    #[test]
    fn only_an_exact_version_is_accepted() {
        for version in ["^1.0.0", "1.0", "1.0.0/..", "latest", "", "1.0.0+build"] {
            assert!(entry("yaml", version).check().is_err(), "{version}");
        }
    }

    #[test]
    fn only_the_canonical_registry_address_is_accepted() {
        let good = tarball_url("yaml", "2.9.1");
        for resolved in [
            good.replace("registry.npmjs.org", "evil.test"),
            good.replace("https:", "http:"),
            good.replace("https://", "https://user@"),
            good.replace("registry.npmjs.org", "registry.npmjs.org.evil.test"),
            good.replace("registry.npmjs.org", "registry.npmjs.org:443"),
            tarball_url("other", "2.9.1"),
            good.replace("/yaml/-/", "/yaml/../yaml/-/"),
            format!("{good}?x=1"),
        ] {
            let e = LockEntry {
                resolved: resolved.clone(),
                ..entry("yaml", "2.9.1")
            };
            assert!(e.check().is_err(), "{resolved}");
        }
    }

    #[test]
    fn only_one_whole_sha512_is_accepted() {
        let whole = sri(&[7; 64]);
        for integrity in [
            "sha1-2jmj7l5rSw0yVb/vlWAYkK/YBwk=".to_string(),
            sri(&[7; 63]),
            sri(&[7; 65]),
            "sha512-not base64!".to_string(),
            format!("{whole} {whole}"),
            "sha512-".to_string(),
            String::new(),
        ] {
            let e = LockEntry {
                integrity: integrity.clone(),
                ..entry("yaml", "2.9.1")
            };
            assert!(e.check().is_err(), "{integrity}");
        }
    }

    #[test]
    fn an_integrity_is_read_back_from_its_hex() {
        let integrity = Integrity::of([0xa7; 64]);
        assert_eq!(Integrity::from_hex(&integrity.hex()), Some(integrity));
        assert_eq!(Integrity::parse(&integrity.sri()), Some(integrity));
        for hex in [
            "",
            "a7",
            &"g".repeat(128),
            &"A7".repeat(64),
            &"é".repeat(64),
        ] {
            assert_eq!(Integrity::from_hex(hex), None, "{hex}");
        }
    }

    #[test]
    fn a_refusal_names_the_package() {
        let e = LockEntry {
            integrity: String::new(),
            ..entry("yaml", "2.9.1")
        };
        let text = e.check().unwrap_err().to_string();
        assert!(text.contains("yaml") && text.contains("2.9.1"), "{text}");
    }
}
