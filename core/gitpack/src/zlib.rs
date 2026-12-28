//! Inflating in pieces.

use std::fs::File;
use std::os::unix::fs::FileExt;

use flate2::{Decompress, FlushDecompress, Status};

use crate::files::Job;
use crate::{Error, Result, CHUNK};

pub(crate) const CUT: Error = Error::Bad("the pack ends early");
/// What is read first: most deltas are shorter.
const FIRST: usize = 4096;
const DAMAGED: Error = Error::Bad("the compressed data is damaged");

pub(crate) struct Inflater {
    z: Decompress,
    input: Vec<u8>,
    output: Vec<u8>,
}

pub(crate) struct Step<'a> {
    /// Bytes of the input that were used.
    pub used: usize,
    pub out: &'a [u8],
    pub end: bool,
}

impl Inflater {
    pub fn new() -> Self {
        Inflater {
            z: Decompress::new(true),
            input: vec![0; CHUNK],
            output: vec![0; CHUNK],
        }
    }

    pub fn reset(&mut self) {
        self.z.reset(true);
    }

    /// Inflates up to a buffer's worth of `input`. Empty input means there is no more.
    pub fn step(&mut self, input: &[u8]) -> Result<Step<'_>> {
        step(&mut self.z, input, &mut self.output)
    }

    /// Inflates the stream at `off`, handing each piece to `take` until that answers false.
    pub fn read(
        &mut self,
        file: &File,
        mut off: u64,
        job: &Job,
        mut take: impl FnMut(&[u8]) -> Result<bool>,
    ) -> Result<()> {
        self.reset();
        let (mut at, mut have, mut most) = (0, 0, FIRST);
        loop {
            job.check()?;
            if at == have {
                have = file.read_at(&mut self.input[..most], off)?;
                most = CHUNK;
                at = 0;
                off += have as u64;
            }
            let s = step(&mut self.z, &self.input[at..have], &mut self.output)?;
            at += s.used;
            if !take(s.out)? || s.end {
                return Ok(());
            }
        }
    }
}

fn step<'a>(z: &mut Decompress, input: &[u8], output: &'a mut [u8]) -> Result<Step<'a>> {
    let (i, o) = (z.total_in(), z.total_out());
    let status = z
        .decompress(input, output, FlushDecompress::None)
        .map_err(|_| DAMAGED)?;
    let used = (z.total_in() - i) as usize;
    let made = (z.total_out() - o) as usize;
    let end = status == Status::StreamEnd;
    if used == 0 && made == 0 && !end {
        return Err(if input.is_empty() { CUT } else { DAMAGED });
    }
    Ok(Step {
        used,
        out: &output[..made],
        end,
    })
}
