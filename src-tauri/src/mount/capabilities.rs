use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub readable: bool,
    pub writable: bool,
}

impl Capabilities {
    pub const READ_ONLY: Self = Self { readable: true, writable: false };
    pub const READ_WRITE: Self = Self { readable: true, writable: true };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_have_expected_shape() {
        assert!(Capabilities::READ_ONLY.readable);
        assert!(!Capabilities::READ_ONLY.writable);
        assert!(Capabilities::READ_WRITE.readable);
        assert!(Capabilities::READ_WRITE.writable);
    }

    #[test]
    fn serializes_as_object() {
        let json = serde_json::to_string(&Capabilities::READ_WRITE).unwrap();
        assert_eq!(json, r#"{"readable":true,"writable":true}"#);
    }
}
