use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FsError {
    NotFound,
    NotSupported,
    ReadOnly,
    PolicyDenied { layer: String, driver_kind: String, prefix: String },
    NoCompatibleInterface { layer: String, driver_kind: String, prefix: String },
    IsDirectory,
    NotADirectory,
    PermissionDenied { reason: String },
    Io { message: String },
}

impl std::fmt::Display for FsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(f, "not found"),
            Self::NotSupported => write!(f, "operation not supported by this driver"),
            Self::ReadOnly => write!(f, "mount is read-only"),
            Self::PolicyDenied { layer, driver_kind, prefix } => write!(
                f,
                "path under mount '{prefix}' (kind {driver_kind}) is not accessible to the {layer} (denied by policy)"
            ),
            Self::NoCompatibleInterface { layer, driver_kind, prefix } => write!(
                f,
                "path under mount '{prefix}' (kind {driver_kind}) cannot be served by the {layer}: no compatible interface"
            ),
            Self::IsDirectory => write!(f, "is a directory"),
            Self::NotADirectory => write!(f, "not a directory"),
            Self::PermissionDenied { reason } => write!(f, "permission denied: {reason}"),
            Self::Io { message } => write!(f, "io error: {message}"),
        }
    }
}

impl std::error::Error for FsError {}

impl From<std::io::Error> for FsError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::NotFound {
            Self::NotFound
        } else {
            Self::Io { message: e.to_string() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_messages_are_clear() {
        assert_eq!(format!("{}", FsError::NotFound), "not found");
        assert_eq!(format!("{}", FsError::ReadOnly), "mount is read-only");
        let denied = FsError::PolicyDenied {
            layer: "agent read-tool".into(),
            driver_kind: "js:opfs".into(),
            prefix: "/home/user/.pi".into(),
        };
        assert!(format!("{}", denied).contains("denied by policy"));
        assert!(format!("{}", denied).contains("js:opfs"));
    }

    #[test]
    fn serializes_with_kind_tag() {
        let err = FsError::NotFound;
        assert_eq!(serde_json::to_string(&err).unwrap(), r#"{"kind":"not_found"}"#);
    }
}
