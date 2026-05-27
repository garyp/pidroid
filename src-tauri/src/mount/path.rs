// src-tauri/src/mount/path.rs
//
// RelPath is a newtype guaranteeing a path has been validated:
// - No leading slash
// - No `..` components
// - No `\0` bytes
// - No empty components (which would result from double slashes)
//
// Constructable only via `RelPath::new`, which performs all validation.
// Drivers cannot forge a RelPath; new fs commands cannot skip the check
// because they cannot obtain a RelPath without going through the constructor.

use crate::mount::error::FsError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelPath(String);

impl RelPath {
    /// Construct from a string. Returns Err on any validation failure.
    /// Empty string represents the mount root.
    pub fn new(raw: &str) -> Result<Self, FsError> {
        if raw.contains('\0') {
            return Err(FsError::PermissionDenied { reason: "path contains NUL byte".into() });
        }
        if raw.starts_with('/') {
            return Err(FsError::PermissionDenied { reason: "RelPath must not start with /".into() });
        }
        for component in raw.split('/') {
            if component == ".." {
                return Err(FsError::PermissionDenied { reason: "path contains .. component".into() });
            }
            // Empty component allowed only if the whole string is empty (root).
            if component.is_empty() && !raw.is_empty() {
                return Err(FsError::PermissionDenied { reason: "path contains empty component (double slash?)".into() });
            }
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Return the rel path as an OsStr. On Windows this would convert / to \;
    /// for now we're POSIX only.
    pub fn as_os_str(&self) -> &std::ffi::OsStr {
        std::ffi::OsStr::new(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_normal_paths() {
        assert!(RelPath::new("").is_ok());
        assert!(RelPath::new("a").is_ok());
        assert!(RelPath::new("a/b/c").is_ok());
        assert!(RelPath::new("docs/extensions.md").is_ok());
    }

    #[test]
    fn rejects_leading_slash() {
        assert!(RelPath::new("/a").is_err());
        assert!(RelPath::new("/").is_err());
    }

    #[test]
    fn rejects_double_slash() {
        assert!(RelPath::new("a//b").is_err());
        assert!(RelPath::new("a/").is_err());  // trailing -> empty trailing component
    }

    #[test]
    fn rejects_dot_dot() {
        assert!(RelPath::new("..").is_err());
        assert!(RelPath::new("../a").is_err());
        assert!(RelPath::new("a/../b").is_err());
        assert!(RelPath::new("a/..").is_err());
    }

    #[test]
    fn rejects_nul_byte() {
        assert!(RelPath::new("a\0b").is_err());
    }
}
