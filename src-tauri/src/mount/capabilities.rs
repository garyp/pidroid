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

/// Per-mount, per-layer access policy. Access control is keyed on these fields,
/// never on driver kind (design § 6 "Per-mount policies, not per-kind").
///
/// `layer1_*` governs pi-coding-agent's trusted internal **sync** I/O
/// (`node-fs` stub); `layer2_*` governs the agent's file tools and the QuickJS
/// javascript tool via the Rust boundary. The `layer1_*` fields are set
/// authoritatively at registration (`MountRegistry::register_inner`): layer 1
/// serves exactly the JS/OPFS mounts and cannot serve Rust-backed mounts, so
/// the preset values below are placeholders that registration overrides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountPolicy {
    pub layer1_read: bool,
    pub layer1_write: bool,
    pub layer2_read: bool,
    pub layer2_write: bool,
    pub requires_write_approval: bool,
}

impl MountPolicy {
    pub const DENY: Self = Self { layer1_read: false, layer1_write: false, layer2_read: false, layer2_write: false, requires_write_approval: false };
    pub const READ_ONLY: Self = Self { layer1_read: false, layer1_write: false, layer2_read: true, layer2_write: false, requires_write_approval: false };
    pub const READ_WRITE_APPROVAL: Self = Self { layer1_read: false, layer1_write: false, layer2_read: true, layer2_write: true, requires_write_approval: true };
    pub const READ_WRITE_NO_APPROVAL: Self = Self { layer1_read: false, layer1_write: false, layer2_read: true, layer2_write: true, requires_write_approval: false };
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

    #[test]
    fn mount_policy_serializes_snake_case() {
        let json = serde_json::to_string(&MountPolicy::READ_WRITE_APPROVAL).unwrap();
        assert_eq!(json, r#"{"layer1_read":false,"layer1_write":false,"layer2_read":true,"layer2_write":true,"requires_write_approval":true}"#);
    }

    #[test]
    fn mount_policy_deny_blocks_everything() {
        let p = MountPolicy::DENY;
        assert!(!p.layer2_read && !p.layer2_write && !p.requires_write_approval);
    }
}
