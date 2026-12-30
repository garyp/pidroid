//! PiDroid's JS build: a Rolldown build of the `runtime-js` tree, the plugins
//! (`pidroid:*` modules, the codemode prelude) and the build checks, run on the phone (in the isolated
//! converter) and on the host (cache prefill, `pidroid-core`'s `jsbuild::prefill`: it needs the core's cache and `Derived`, so it
//! lives there and calls `build_agent` from here).
//!
//! Rolldown lives only in `libpidroid_convert.so`, so everything that bundles
//! sits behind the `build` feature, off by default. Without it this crate is the data model, which
//! pidroid-core can share without linking Rolldown: [`Tree`] (the files of a build, with a tar form and a
//! hash), [`BuildOutput`], [`BuildError`], [`StaticDerived`], [`derive_static`] and [`ROLLDOWN_VERSION`]. With it,
//! [`build_agent`] and [`build_node_module`] are added. [`derive_static`], which only reads the tree's JSON, is there
//! without the feature (pidroid-core runs it on the phone). It must never depend on
//! pidroid-core.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

#[cfg(feature = "build")]
mod build;
#[cfg(feature = "build")]
mod checks;
#[cfg(feature = "build")]
mod config;
#[cfg(feature = "build")]
mod extension;
#[cfg(feature = "build")]
mod plugins;
#[cfg(feature = "build")]
mod treefs;

#[cfg(feature = "build")]
pub use build::{build_agent, build_agent_module, build_node_module, runtime};
#[cfg(feature = "build")]
pub use extension::build_extension;

mod derive;
pub use derive::derive_static;

/// Limits on a tree read from a tar (agent-editable data): one file, and all files together.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_TREE_BYTES: u64 = 512 * 1024 * 1024;

/// Threads of a build: its Tokio runtime's workers, and Rolldown's rayon pool when the process sets
/// `RAYON_NUM_THREADS` to this number. Every thread reserves stack and allocator address space, so a
/// count that follows the core count can exceed the converter's `RLIMIT_AS` on a many-core host; a
/// build of the base tree takes about a second on four.
pub const BUILD_THREADS: usize = 4;

/// The Rolldown version this crate builds with (`=1.5.1` in Cargo.toml).
pub const ROLLDOWN_VERSION: &str = "1.5.1";

/// The file at the root of a tree that makes it an extension's build rather than the agent's.
pub const BUILD_REQUEST: &str = "pidroid-build.json";

/// What `build_extension` is asked for, as [`BUILD_REQUEST`] holds it. The extension's files, and its packages'
/// under `ext/node_modules/`, are under `ext/` in the tree.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct BuildRequest {
    /// Paths under `ext/`.
    pub entries: Vec<String>,
    /// The test module, under `ext/`.
    pub test: Option<String>,
    /// What the host provides, which stays an import: each spec and its export names.
    pub shared: BTreeMap<String, Vec<String>>,
}

/// The files of a build: `src/**`, `node_modules/**` and `build-config.json`, by relative `/`-separated path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    pub files: BTreeMap<String, Vec<u8>>,
}

/// The error for a tar that could not be read, or the end of the process when the read ran out of
/// memory. Reads reserve memory fallibly; every other allocation aborts when memory runs out, and so
/// does this one, so that running out of memory (the converter's cap, say) is never mistaken for a
/// fault in the tree.
fn unreadable(e: std::io::Error, size: u64, what: &str) -> BuildError {
    if e.kind() == std::io::ErrorKind::OutOfMemory {
        let layout = std::alloc::Layout::array::<u8>(size.max(1) as usize)
            .unwrap_or(std::alloc::Layout::new::<u8>());
        std::alloc::handle_alloc_error(layout);
    }
    BuildError::Other(format!("{what}: {e}"))
}

impl Tree {
    /// Reads `src/**`, `node_modules/**` and `build-config.json` under `root`. With `closure`, only the
    /// `node_modules` files it lists are read (the device holds only the closure); `src` and the config
    /// are always read whole. Dot-entries directly under `node_modules` (`.bin`, `.package-lock.json`) are
    /// skipped, and so are symlinks to directories; a symlink to a file is read as that file.
    pub fn from_dir(root: &Path, closure: Option<&[String]>) -> io::Result<Tree> {
        let wanted: Option<BTreeSet<&str>> =
            closure.map(|c| c.iter().map(String::as_str).collect());
        let mut files = BTreeMap::new();
        let config = root.join("build-config.json");
        if config.is_file() {
            files.insert("build-config.json".to_string(), std::fs::read(&config)?);
        }
        for top in ["src", "node_modules"] {
            let dir = root.join(top);
            if dir.is_dir() {
                walk(
                    &dir,
                    top,
                    top == "node_modules",
                    wanted.as_ref(),
                    &mut files,
                )?;
            }
        }
        Ok(Tree { files })
    }

    /// Reads a tar written by [`Tree::to_tar`]: regular files only, with relative paths that stay inside
    /// the tree.
    pub fn from_tar(bytes: &[u8]) -> Result<Tree, BuildError> {
        let mut files = BTreeMap::new();
        let mut total = 0u64;
        let mut archive = tar::Archive::new(bytes);
        let entries = archive
            .entries()
            .map_err(|e| unreadable(e, 0, "the tree archive is unreadable"))?;
        for entry in entries {
            let mut entry =
                entry.map_err(|e| unreadable(e, 0, "the tree archive is unreadable"))?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let path = entry
                .path()
                .map_err(|e| BuildError::Other(format!("the tree archive has a bad path: {e}")))?
                .to_str()
                .ok_or_else(|| {
                    BuildError::Other("the tree archive has a path that is not UTF-8".into())
                })?
                .to_string();
            if !relative_inside(&path) {
                return Err(BuildError::Other(format!("the tree archive has the path {path:?}, which is not a relative path inside the tree")));
            }
            // The header is untrusted: its size is checked, never used to allocate.
            let size = entry.size();
            if size > MAX_FILE_BYTES || total.saturating_add(size) > MAX_TREE_BYTES {
                return Err(BuildError::Other(format!(
                    "the tree archive entry {path} claims {size} bytes, over the limit (a file {MAX_FILE_BYTES}, the tree {MAX_TREE_BYTES})"
                )));
            }
            let mut data = Vec::new();
            (&mut entry)
                .take(size)
                .read_to_end(&mut data)
                .map_err(|e| {
                    unreadable(
                        e,
                        size,
                        &format!("the tree archive entry {path} is unreadable"),
                    )
                })?;
            if (data.len() as u64) != size {
                return Err(BuildError::Other(format!(
                    "the tree archive entry {path} is truncated"
                )));
            }
            total += size;
            if files.insert(path.clone(), data).is_some() {
                return Err(BuildError::Other(format!(
                    "the tree archive lists {path} twice"
                )));
            }
        }
        Ok(Tree { files })
    }

    /// A deterministic tar: entries sorted by path, mode 0644, zero mtime, uid and gid, no directory entries.
    pub fn to_tar(&self) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, data) in &self.files {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_mtime(0);
            header.set_uid(0);
            header.set_gid(0);
            header.set_entry_type(tar::EntryType::Regular);
            // `append_data` writes a GNU long-name entry for a path over 100 bytes; writing to a Vec
            // does not fail.
            builder
                .append_data(&mut header, path, data.as_slice())
                .expect("writing a tar entry to memory");
        }
        builder.into_inner().expect("finishing a tar in memory")
    }
}

fn relative_inside(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
}

fn walk(
    dir: &Path,
    rel: &str,
    in_modules: bool,
    wanted: Option<&BTreeSet<&str>>,
    files: &mut BTreeMap<String, Vec<u8>>,
) -> io::Result<()> {
    let mut entries = std::fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().into_string().map_err(|n| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{n:?} is not a UTF-8 file name"),
            )
        })?;
        // `node_modules/.bin` and the like: not importable code.
        if in_modules && rel == "node_modules" && name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let child = format!("{rel}/{name}");
        let meta = std::fs::metadata(&path)?;
        if meta.is_dir() {
            if !entry.file_type()?.is_symlink() {
                walk(&path, &child, in_modules, wanted, files)?;
            }
        } else if meta.is_file()
            && (!in_modules || wanted.is_none_or(|w| w.contains(child.as_str())))
        {
            files.insert(child, std::fs::read(&path)?);
        }
    }
    Ok(())
}

/// The SHA-256 of each file of `t`, by path.
pub fn file_digests(t: &Tree) -> BTreeMap<String, [u8; 32]> {
    t.files
        .iter()
        .map(|(p, d)| (p.clone(), Sha256::digest(d).into()))
        .collect()
}

/// A tree's identity from its files' SHA-256s: SHA-256 over the files in path order, each as
/// `len-le8 path digest`. Two trees have the same identity exactly when they have the same paths and
/// the same file contents, so a caller that already knows the digests (the base's manifest, an overlay's
/// entries) gets the tree's hash without reading or hashing its files.
pub fn tree_hash_of_digests(digests: &BTreeMap<String, [u8; 32]>) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"pidroid-tree-hash\0");
    for (path, digest) in digests {
        h.update((path.len() as u64).to_le_bytes());
        h.update(path.as_bytes());
        h.update(digest);
    }
    h.finalize().into()
}

/// [`tree_hash_of_digests`] of `t`'s [`file_digests`].
pub fn tree_hash(t: &Tree) -> [u8; 32] {
    tree_hash_of_digests(&file_digests(t))
}

/// What a build of the agent produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildOutput {
    /// The entry's name, `agent.mjs`.
    pub entry: String,
    /// The entry's source (`chunks` lists only `chunks/<name>-<hash>.mjs`).
    pub entry_source: Vec<u8>,
    /// `(chunks/<name>-<hash>.mjs, source)`, sorted by name.
    pub chunks: Vec<(String, Vec<u8>)>,
    /// What each output holds, for the checks and tools that need the shape of the split (a metafile's role): the
    /// entry first, then the chunks by name.
    pub report: Vec<ChunkReport>,
    /// Every tree file the build read (modules and the `package.json` files the resolver consulted), sorted:
    /// the closure the phone must hold.
    pub inputs: Vec<String>,
}

/// One output file of a build: what it imports and which modules have bytes in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChunkReport {
    /// `agent.mjs` or `chunks/<name>-<hash>.mjs`.
    pub name: String,
    /// The outputs this one imports statically, and the ones it loads with `import()`.
    pub imports: Vec<String>,
    pub dynamic_imports: Vec<String>,
    /// The tree path of the module this output is the entry of (an `import()` target or the agent's entry), if any.
    pub entry_point: Option<String>,
    /// `(tree path, bytes in this output)` of each module that has bytes in it, in execution order.
    pub modules: Vec<(String, u64)>,
}

/// The tree directories whose subdirectories are built-ins, each named as its directory: the extensions, and the core
/// modules the runtime installs the same way.
pub const BUILTIN_ROOTS: [&str; 2] = ["src/builtins", "src/core"];

/// The facts the Rust side needs from the tree that do not come from bundling.
#[derive(Clone, Debug, PartialEq)]
pub struct StaticDerived {
    /// The built-ins' directory names under [`BUILTIN_ROOTS`], sorted: `describeDerived().builtins` must list exactly these.
    pub builtin_dirs: Vec<String>,
    /// The extensions the runtime installs that are not a directory (`build-config.json` `otherExtensions`): name to tools.
    pub other_extensions: BTreeMap<String, Vec<String>>,
    /// `{ "<name>@<version>": { "<tool>": view } }` from each built-in's `pidroid.toolViews`.
    pub tool_views: serde_json::Value,
    /// `{ "<name>@<version>": <pidroid.providers> }` from each built-in that declares any.
    pub providers: serde_json::Value,
    /// `{ "<name>@<version>": <pidroid.secrets> }` from each built-in that declares any.
    pub secrets: serde_json::Value,
    /// The built-ins' `pidroid.renamedTools`: a tool's former name to its current one.
    pub renamed_tools: std::collections::BTreeMap<String, String>,
    /// `<package>@<version>` of the packages whose versions stamp the API (`stampedPackages`).
    pub versions: Vec<String>,
}

/// Why a build failed. Every message is written to be read by the agent that edited the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildError {
    /// `importer` imports `path`, which is not in the tree.
    Missing {
        path: String,
        importer: String,
    },
    /// A specifier that cannot be resolved, or a `pidroid:*` import that is not allowed.
    Resolve(String),
    /// A syntax error at `file:line:col` (both 1-based).
    Parse {
        file: String,
        line: usize,
        col: usize,
        msg: String,
    },
    /// Code that must stay out of the bundle is in it, or an import outside what an installed extension may use.
    Banned(String),
    /// The codemode prelude is in an output.
    Prelude(String),
    /// A package file the build needs is not in the closure shipped with the app.
    NotInApk(String),
    Other(String),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BuildError::Missing { path, importer } => write!(f, "{importer} imports {path}, which is not in the tree"),
            BuildError::Resolve(m) | BuildError::Banned(m) | BuildError::Prelude(m) | BuildError::Other(m) => f.write_str(m),
            BuildError::Parse { file, line, col, msg } => write!(f, "{file}:{line}:{col}: {msg}"),
            BuildError::NotInApk(p) => write!(
                f,
                "{p} is not in this app's installed packages (only the files the built-in bundle uses are shipped); import something else"
            ),
        }
    }
}

impl std::error::Error for BuildError {}
