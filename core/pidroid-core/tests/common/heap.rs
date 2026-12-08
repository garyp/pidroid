//! The one heap-scan helper (Phase 4 preflight F24): reads a live process's memory through
//! `/proc/<pid>/maps` and `/proc/<pid>/mem` and reports where any needle occurs. Task 12 scans the
//! agent's runtime child for provider keys and sign-in tokens; later suites add their needles to
//! the same scan. Linux only; the test process must be allowed to read the target's memory (its
//! own child, same user).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// A needle found in a readable mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The needle's index in the scan's list.
    pub needle: usize,
    /// The address of its first byte.
    pub addr: u64,
    /// The mapping's line in `maps` (its range, permissions and path).
    pub mapping: String,
}

/// What [`scan_memory`] read.
#[derive(Debug, Default)]
pub struct Scan {
    pub hits: Vec<Hit>,
    /// Bytes read, over every readable mapping that could be read.
    pub bytes: u64,
}

/// Each needle as ASCII bytes and as UTF-16LE (QuickJS keeps Latin-1 strings as bytes, others
/// as UTF-16), so a scan for these finds a JS string in either form.
pub fn ascii_and_utf16(needles: &[&str]) -> Vec<(String, Vec<u8>)> {
    needles
        .iter()
        .flat_map(|n| {
            let wide: Vec<u8> = n.encode_utf16().flat_map(u16::to_le_bytes).collect();
            [
                (n.to_string(), n.as_bytes().to_vec()),
                (format!("{n} (UTF-16)"), wide),
            ]
        })
        .collect()
}

/// Every readable mapping of process `pid` (`/proc/<pid>/maps`), read through
/// `/proc/<pid>/mem`, searched for each of `needles`. A mapping that cannot be read (`[vvar]`, a
/// guard page) is skipped. Panics if the maps cannot be opened.
pub fn scan_memory(pid: u32, needles: &[Vec<u8>]) -> Scan {
    let maps = std::fs::read_to_string(format!("/proc/{pid}/maps"))
        .unwrap_or_else(|e| panic!("/proc/{pid}/maps: {e}"));
    let mut mem =
        File::open(format!("/proc/{pid}/mem")).unwrap_or_else(|e| panic!("/proc/{pid}/mem: {e}"));
    let longest = needles.iter().map(Vec::len).max().unwrap_or(0);
    let mut scan = Scan::default();
    const CHUNK: u64 = 1 << 20;
    for line in maps.lines() {
        let mut fields = line.split_whitespace();
        let (Some(range), Some(perms)) = (fields.next(), fields.next()) else {
            continue;
        };
        if !perms.starts_with('r') || line.ends_with("[vvar]") || line.ends_with("[vsyscall]") {
            continue;
        }
        let Some((start, end)) = range.split_once('-') else {
            continue;
        };
        let (Ok(start), Ok(end)) = (u64::from_str_radix(start, 16), u64::from_str_radix(end, 16))
        else {
            continue;
        };
        // Chunks overlap by the longest needle less one byte, so a needle across a chunk edge
        // is found once.
        let mut at = start;
        let mut carry: Vec<u8> = Vec::new();
        while at < end {
            let len = CHUNK.min(end - at);
            let mut buf = vec![0u8; len as usize];
            if mem.seek(SeekFrom::Start(at)).is_err() || mem.read_exact(&mut buf).is_err() {
                break;
            }
            scan.bytes += len;
            let base = at - carry.len() as u64;
            let mut hay = std::mem::take(&mut carry);
            hay.extend_from_slice(&buf);
            for (i, needle) in needles.iter().enumerate() {
                if needle.is_empty() {
                    continue;
                }
                for (off, w) in hay.windows(needle.len()).enumerate() {
                    if w == needle.as_slice() {
                        scan.hits.push(Hit {
                            needle: i,
                            addr: base + off as u64,
                            mapping: line.to_string(),
                        });
                    }
                }
            }
            let keep = longest.saturating_sub(1).min(hay.len());
            carry = hay[hay.len() - keep..].to_vec();
            at += len;
        }
    }
    scan
}

/// The live children of this process whose executable is named `name` (from `/proc/*/stat`'s
/// parent pid and `/proc/<pid>/exe`).
pub fn children_named(name: &str) -> Vec<u32> {
    let me = std::process::id();
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    procs
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                return false;
            };
            // `pid (comm) state ppid ...`: the comm may hold spaces, so split after its `)`.
            let ppid = stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().nth(1))
                .and_then(|p| p.parse::<u32>().ok());
            ppid == Some(me)
                && std::fs::read_link(format!("/proc/{pid}/exe"))
                    .is_ok_and(|exe| exe.file_name().is_some_and(|f| f == name))
        })
        .collect()
}
