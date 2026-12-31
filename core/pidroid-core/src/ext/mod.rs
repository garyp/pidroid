//! Installed extensions (spec §7.7, §7.10; plan 2a): the manifest, the snapshot of an
//! extension's files, the store of versions, pins and proposals, the TypeScript transpiler, and
//! the module loader.

use std::collections::BTreeMap;

pub mod bundle;
pub(crate) mod install;
pub mod loader;
mod lookup;
pub mod manifest;
pub mod proposal;
pub mod providers;
pub(crate) mod review;
pub mod secrets;
pub mod skills;
pub mod snapshot;
pub mod store;
pub mod tests;
pub mod transpile;

pub use loader::{
    api_stamp, attributed_ext, prepare, ExtModules, ExtTools, KnownExtensions, Prepared,
};
pub use manifest::{parse_manifest, Manifest};
pub use proposal::{propose, CapabilityChange, Change, ProposalCard};
pub use providers::{parse_providers, ExtKey, ExtOrigin, ExtProviderDecl};
pub use secrets::{parse_secrets, ExtSecretDecl};
pub use skills::{extension_skills, ExtSkill, ExtSkills};
pub use snapshot::{read_draft, read_installed, ReadError, Snapshot};
pub use store::{ExtError, ExtensionStore, ExtensionVersion, MAX_PENDING};
pub use tests::{ExtTests, TestError, TestReport};
pub use transpile::{transpile, TranspileCache, TranspileError};

/// The extensions the runtime installs itself, with their tools: `{"<name>": ["<tool>", …]}`. They come from the
/// build ([`crate::jsbuild::derived`]): the built-ins under `src/builtins` and `src/core` (the runtime's `describeDerived().builtins`),
/// then the others `build-config.json` `otherExtensions` lists (`approval-results`, `fit-images`, `image-budget`,
/// `scheduled-failure`, `ext-run`, `tool-search`, `debug-tools`). Empty until the first boot sets the build's facts.
/// `tests/tool_views.rs` (`registry_names_are_reserved`) checks it against the booted registry.
pub fn builtin_extensions() -> BTreeMap<String, Vec<String>> {
    crate::jsbuild::derived::current().builtins.clone()
}

/// Names reserved beyond [`builtin_extensions`] (plan 2a P13): the install flow's own name, the
/// audit name of media downloads ([`PRIVATE_EXT`](crate::egress::PRIVATE_EXT), `media`), that of
/// package downloads ([`PACKAGE_STORE_EXT`](crate::egress::PACKAGE_STORE_EXT)) and that
/// of Fetch models ([`FETCH_EXT`](crate::providers::fetch::FETCH_EXT), `fetch-models`).
pub const OTHER_RESERVED_NAMES: [&str; 4] = [
    "extension-install",
    crate::egress::PRIVATE_EXT,
    crate::egress::PACKAGE_STORE_EXT,
    crate::providers::fetch::FETCH_EXT,
];

/// Whether an installed extension may not take `name`: a built-in's or another reserved name.
/// Every name is reserved while the build's registry is empty (before the first boot: fail closed).
pub fn is_reserved_name(name: &str) -> bool {
    let derived = crate::jsbuild::derived::current();
    derived.builtins.is_empty()
        || derived.builtins.contains_key(name)
        || OTHER_RESERVED_NAMES.contains(&name)
}
