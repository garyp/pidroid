//! Installed extensions (spec §7.7, §7.10; plan 2a): the manifest, the snapshot of an
//! extension's files, the store of versions, pins and proposals, the TypeScript transpiler, and
//! the module loader.

use std::collections::BTreeMap;
use std::sync::OnceLock;

pub mod loader;
pub mod manifest;
pub mod proposal;
pub mod skills;
pub mod snapshot;
pub mod store;
pub mod tests;
pub mod transpile;

pub use loader::{api_stamp, prepare, ExtModules, KnownExtensions, Prepared, IMPORT_MAP};
pub use manifest::{parse_manifest, Manifest};
pub use proposal::{propose, CapabilityChange, Change, ProposalCard};
pub use skills::{extension_skills, ExtSkill, ExtSkills};
pub use snapshot::{read_draft, read_installed, ReadError, Snapshot};
pub use store::{ExtError, ExtensionStore, ExtensionVersion, MAX_PENDING};
pub use tests::{ExtTests, TestError, TestReport};
pub use transpile::{transpile, TranspileCache, TranspileError};

/// The extensions the runtime installs itself, with their tools: `{"<name>": ["<tool>", …]}`.
/// `runtime-js/build.mjs` writes it: the built-ins under `src/builtins` (from `checkBuiltins`),
/// then the other extensions `harness-adapter.ts` installs (`fit-images`, `image-budget`,
/// `debug-tools`). `tests/tool_views.rs` (`registry_names_are_reserved`) checks it against the
/// booted registry.
pub const BUILTIN_EXTENSIONS: &str = include_str!("../../../../runtime-js/dist/builtins.json");

/// Names reserved beyond [`BUILTIN_EXTENSIONS`] (plan 2a P13): the install flow's own name, the
/// audit name of media downloads ([`PRIVATE_EXT`](crate::egress::PRIVATE_EXT), `media`) and that
/// of Fetch models ([`FETCH_EXT`](crate::providers::fetch::FETCH_EXT), `fetch-models`).
pub const OTHER_RESERVED_NAMES: [&str; 3] = [
    "extension-install",
    crate::egress::PRIVATE_EXT,
    crate::providers::fetch::FETCH_EXT,
];

/// [`BUILTIN_EXTENSIONS`], parsed once. Empty (and logged) if the embedded file does not
/// parse, which `tests/ext_manifest.rs` rules out.
pub fn builtin_extensions() -> &'static BTreeMap<String, Vec<String>> {
    static PARSED: OnceLock<BTreeMap<String, Vec<String>>> = OnceLock::new();
    PARSED.get_or_init(|| {
        serde_json::from_str(BUILTIN_EXTENSIONS).unwrap_or_else(|e| {
            log::error!(target: "pidroid::ext", "builtins.json: {e}");
            BTreeMap::new()
        })
    })
}

/// Whether an installed extension may not take `name`: a built-in's or another reserved name.
/// Every name is reserved if [`BUILTIN_EXTENSIONS`] did not parse (fail closed).
pub fn is_reserved_name(name: &str) -> bool {
    let builtins = builtin_extensions();
    builtins.is_empty() || builtins.contains_key(name) || OTHER_RESERVED_NAMES.contains(&name)
}
