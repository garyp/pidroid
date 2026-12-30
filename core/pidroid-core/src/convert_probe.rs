//! Debug and test builds only: measures bundling a set larger than the base tree. It writes the
//! base tree and generated modules that the agent's entry uses into a tar on disk, bundles it
//! through a [`Converter`] with the converter's input and output caps lifted, and reports the
//! time, the sizes and this process's resident memory.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use pidroid_bundle::Tree;
use pidroid_convert_wire::{BUNDLED, COMPLETE, UNCAPPED};
use serde::Serialize;

use crate::convert::{Converter, Op};

/// How long a probe waits for the converter: a build gives no output until it is done.
const PATIENCE: Duration = Duration::from_secs(600);
const ENTRY: &str = "src/entry.ts";

/// How the tar reaches the converter and the output comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// From the file and to a file ([`Converter::open`]).
    Stream,
    /// Both held whole in this process ([`Converter::run`]).
    Whole,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeReport {
    pub ok: bool,
    pub ms: u64,
    pub input_bytes: u64,
    /// The bytes of the converter's output.
    pub out_bytes: u64,
    /// The files of the build: the entry and its chunks.
    pub outputs: u64,
    /// Why there is no build.
    pub failure: Option<String>,
    /// This process's resident set before the converter was called, and the most it reached.
    pub rss_before_kb: u64,
    pub rss_peak_kb: u64,
}

/// Writes to `to` the tar of `base` with `files` modules under `node_modules/`, `megabytes` of
/// them in all, each imported by the agent's entry so that none is shaken away. Returns the
/// tar's length. The modules are made one at a time, never all held.
pub fn write_probe_tar(base: &Tree, megabytes: usize, files: usize, to: &Path) -> io::Result<u64> {
    let mut tar = tar::Builder::new(BufWriter::new(File::create(to)?));
    let mut append = |path: &str, data: &[u8]| {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut header, path, data)
    };
    for (path, data) in &base.files {
        if path == ENTRY && files > 0 {
            let mut entry = data.clone();
            let mut uses = Vec::with_capacity(files);
            for i in 0..files {
                writeln!(entry, "import * as __probe{i} from \"probe-{i}\";")?;
                uses.push(format!("__probe{i}"));
            }
            writeln!(
                entry,
                "(globalThis as any).__pidroidProbe = [{}];",
                uses.join(", ")
            )?;
            append(path, &entry)?;
        } else {
            append(path, data)?;
        }
    }
    let each = (megabytes << 20).checked_div(files).unwrap_or(0);
    for i in 0..files {
        let mut module = Vec::with_capacity(each + 128);
        let mut n = 0;
        while module.len() < each {
            writeln!(
                module,
                "export function f{i}_{n}(x) {{ return x + {n} + \"probe {i} {n}\"; }}"
            )?;
            n += 1;
        }
        append(&format!("node_modules/probe-{i}/index.js"), &module)?;
    }
    tar.into_inner()?.flush()?;
    Ok(std::fs::metadata(to)?.len())
}

/// Bundles the tar at `tar` through `converter`, writing what it streams into `scratch`.
pub fn bundle_probe(
    converter: &dyn Converter,
    tar: &Path,
    scratch: &Path,
    mode: Mode,
) -> ProbeReport {
    let rss_before_kb = rss_kb();
    let peak = AtomicU64::new(rss_before_kb);
    let done = AtomicBool::new(false);
    let started = Instant::now();
    let built = std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                peak.fetch_max(rss_kb(), Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let built = match mode {
            Mode::Stream => stream(converter, tar, &scratch.join("probe.out")),
            Mode::Whole => whole(converter, tar),
        };
        peak.fetch_max(rss_kb(), Ordering::Relaxed);
        done.store(true, Ordering::Relaxed);
        built
    });
    let ms = started.elapsed().as_millis() as u64;
    let (out_bytes, outputs, failure) = match built {
        Ok((bytes, outputs)) => (bytes, outputs, None),
        Err(e) => (0, 0, Some(e)),
    };
    ProbeReport {
        ok: failure.is_none(),
        ms,
        input_bytes: std::fs::metadata(tar).map(|m| m.len()).unwrap_or(0),
        out_bytes,
        outputs,
        failure,
        rss_before_kb,
        rss_peak_kb: peak.load(Ordering::Relaxed),
    }
}

fn op() -> Op {
    Op::Bundle {
        max_out: UNCAPPED,
        memory: 0,
    }
}

/// `(output bytes, output files)` of a streamed bundle.
fn stream(converter: &dyn Converter, tar: &Path, out: &Path) -> Result<(u64, u64), String> {
    let input = File::open(tar).map_err(|e| e.to_string())?;
    let mut output = converter
        .open(op(), Box::new(input), PATIENCE)
        .map_err(|e| e.to_string())?;
    let mut to = File::create(out).map_err(|e| e.to_string())?;
    let bytes = io::copy(&mut output, &mut to).map_err(|e| match e.get_ref() {
        Some(inner) => inner.to_string(),
        None => e.to_string(),
    })?;
    drop(to);
    let outputs = File::open(out)
        .and_then(|f| outputs_of(&mut BufReader::new(f)))
        .map_err(|e| e.to_string());
    let _ = std::fs::remove_file(out);
    Ok((bytes, outputs?))
}

fn whole(converter: &dyn Converter, tar: &Path) -> Result<(u64, u64), String> {
    let input = std::fs::read(tar).map_err(|e| e.to_string())?;
    let out = converter
        .run(op(), &input, UNCAPPED, PATIENCE)
        .map_err(|e| e.to_string())?;
    let outputs = outputs_of(&mut io::Cursor::new(&out)).map_err(|e| e.to_string())?;
    Ok((out.len() as u64, outputs))
}

/// The number of files in a bundle's wire output, its errors included as `Err`.
fn outputs_of(wire: &mut (impl Read + Seek)) -> io::Result<u64> {
    let bad = |m: String| io::Error::new(io::ErrorKind::InvalidData, m);
    let end = wire.seek(SeekFrom::End(0))?;
    let mut byte = [0u8];
    if end < 2 {
        return Err(bad(format!("crashed: an output of {end} bytes")));
    }
    wire.seek(SeekFrom::End(-1))?;
    wire.read_exact(&mut byte)?;
    if byte[0] != COMPLETE {
        return Err(bad("crashed: the output has no status byte".into()));
    }
    wire.seek(SeekFrom::Start(0))?;
    wire.read_exact(&mut byte)?;
    if byte[0] != BUNDLED {
        let mut error = String::new();
        wire.take((end - 2).min(2000)).read_to_string(&mut error)?;
        return Err(bad(format!("refused: {error}")));
    }
    let mut length = [0u8; 4];
    // The entry's name and its source.
    for _ in 0..2 {
        wire.read_exact(&mut length)?;
        wire.seek(SeekFrom::Current(i64::from(u32::from_le_bytes(length))))?;
    }
    wire.read_exact(&mut length)?;
    Ok(1 + u64::from(u32::from_le_bytes(length)))
}

/// This process's resident set (`VmRSS`), 0 where it cannot be read.
fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("VmRSS:"))
                .and_then(|v| v.split_whitespace().next()?.parse().ok())
        })
        .unwrap_or(0)
}
