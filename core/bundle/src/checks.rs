//! The checks after a build (`build.mjs`'s): over what reached the output, not over what was parsed.

use std::collections::BTreeSet;

use rolldown_common::OutputChunk;

use crate::config::BuildConfig;
use crate::treefs::show;
use crate::BuildError;

/// Tree paths of the modules that have bytes in some output chunk (tree-shaken ones have none).
fn rendered(chunks: &[&OutputChunk]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for c in chunks {
        for (id, module) in c.modules.keys.iter().zip(&c.modules.values) {
            if module.rendered_byte_length() > 0 {
                out.insert(show(id.as_ref()).replace('\\', "/"));
            }
        }
    }
    out
}

/// The prelude must be in no output; pi-mcp's stdio transport, `cross-spawn` and the OAuth callback server must
/// stay out (their imports are shimmed only so the build resolves them, and `sideEffects: false` drops the
/// classes); the client the `mcp-http` built-in uses must be in (`sideEffects: false` would silently drop it if
/// nothing reached it). `require` is false for a bundle of only a part of the agent (tests, `--agent`), which need
/// not hold the client.
pub fn check_agent(
    config: &BuildConfig,
    chunks: &[&OutputChunk],
    require: bool,
) -> Result<(), BuildError> {
    if !config.prelude_marker.is_empty() {
        for c in chunks {
            if c.code.contains(&config.prelude_marker) {
                return Err(BuildError::Prelude(format!(
                    "{} contains the codemode prelude, which only the codemode child may hold",
                    c.filename
                )));
            }
        }
    }
    let present = rendered(chunks);
    let banned: Vec<&str> = present
        .iter()
        .filter(|p| config.banned.iter().any(|b| p.contains(b.as_str())))
        .map(String::as_str)
        .collect();
    if !banned.is_empty() {
        return Err(BuildError::Banned(format!(
            "the agent bundle holds pi-mcp's stdio or OAuth code: {}",
            banned.join(", ")
        )));
    }
    let missing: Vec<&str> = config
        .required
        .iter()
        .filter(|_| require)
        .filter(|r| !present.iter().any(|p| p.ends_with(r.as_str())))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        return Err(BuildError::Other(format!(
            "the agent bundle lacks pi-mcp's client: {} missing",
            missing.join(", ")
        )));
    }
    Ok(())
}
