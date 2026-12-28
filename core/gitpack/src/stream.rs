//! The answer to a `git-upload-pack` request: packet lines, then a pack, in a side band or bare
//! (gitprotocol-pack(5), "Packfile Data").

use std::io::{self, BufRead, BufReader, Read};

use crate::{Error, Result, Watch, CHUNK};

/// The lines before the pack go to JavaScript whole. A server sends about 50 bytes for each shallow commit.
const MAX_PREAMBLE: usize = 16 << 20;
/// A longer line of the server's progress text is cut.
const MAX_LINE: usize = 1000;

const BAD_LINE: Error = Error::Bad("the server's answer is not in git's format");
const CUT: Error = Error::Bad("the server's answer ends early");

enum At {
    /// Before the pack.
    Lines,
    /// In a pack that comes in side-band packets, this many bytes before the end of one.
    Band(usize),
    /// In a bare pack, whose first bytes were taken for a line's length and are still to be handed out.
    Bare(&'static [u8]),
    End,
}

pub(crate) struct PackStream<'a, R> {
    body: BufReader<R>,
    watch: &'a dyn Watch,
    at: At,
    /// The packets before the pack, as they came.
    pub preamble: Vec<u8>,
    text: Vec<u8>,
}

impl<'a, R: Read> PackStream<'a, R> {
    pub fn new(body: R, watch: &'a dyn Watch) -> Self {
        PackStream {
            body: BufReader::with_capacity(CHUNK, body),
            watch,
            at: At::Lines,
            preamble: Vec::new(),
            text: Vec::new(),
        }
    }

    /// The next bytes of the pack; 0 at its end.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        loop {
            // Packets that carry no pack data can go on for ever.
            if self.watch.stopped() {
                return Err(Error::Stopped);
            }
            match &mut self.at {
                At::End => return Ok(0),
                At::Bare(first) if !first.is_empty() => return Ok(first.read(buf)?),
                At::Bare(_) => return some(&mut self.body, buf),
                At::Lines | At::Band(0) => self.packet()?,
                At::Band(left) => {
                    let most = buf.len().min(*left);
                    let n = some(&mut self.body, &mut buf[..most])?;
                    if n == 0 {
                        return Err(CUT);
                    }
                    *left -= n;
                    return Ok(n);
                }
            }
        }
    }

    /// Reads the server's answer to its end. It holds nothing more of the pack.
    pub fn finish(&mut self) -> Result<()> {
        if self.read(&mut [0])? != 0 {
            return Err(Error::Bad("there is data after the end of the pack"));
        }
        Ok(())
    }

    /// Reads a packet, or the start of one with pack data.
    fn packet(&mut self) -> Result<()> {
        let in_pack = matches!(self.at, At::Band(_));
        if self.body.fill_buf().map_err(Error::Io)?.is_empty() {
            self.at = At::End;
            return Ok(());
        }
        let mut head = [0; 4];
        self.exact(&mut head)?;
        if !in_pack && head == *b"PACK" {
            self.at = At::Bare(b"PACK");
            return Ok(());
        }
        let len = length(&head)?;
        if len < 4 {
            // A flush ends the pack; before it, it only separates sections.
            if in_pack && len == 0 {
                self.at = At::End;
                return Ok(());
            }
            return self.keep(&head, &[]);
        }
        let mut left = len - 4;
        let mut band = [0];
        if left > 0 {
            self.exact(&mut band)?;
            left -= 1;
            if band[0] == 1 {
                self.at = At::Band(left);
                return Ok(());
            }
        }
        // At most 64 KiB: the length has four hexadecimal digits.
        let mut rest = vec![0; left];
        self.exact(&mut rest)?;
        match band[0] {
            2 if len > 4 => self.progress(&rest),
            3 if len > 4 => return Err(remote(&rest)),
            _ if in_pack && len > 4 => return Err(BAD_LINE),
            _ if len == 4 => self.keep(&head, &[])?,
            first => {
                if first == b'E' && rest.starts_with(b"RR ") {
                    return Err(remote(&rest[3..]));
                }
                self.keep(&head, &band)?;
                self.keep(&[], &rest)?;
            }
        }
        Ok(())
    }

    fn keep(&mut self, a: &[u8], b: &[u8]) -> Result<()> {
        // Once the pack has started, empty packets are only keepalives.
        if matches!(self.at, At::Lines) {
            if self.preamble.len() + a.len() + b.len() > MAX_PREAMBLE {
                return Err(Error::Bad(
                    "the server's answer has too many lines before the pack",
                ));
            }
            self.preamble.extend_from_slice(a);
            self.preamble.extend_from_slice(b);
        }
        Ok(())
    }

    /// Passes the server's text on in lines. Packets split it anywhere, and `\r` ends a line that the next one replaces.
    fn progress(&mut self, b: &[u8]) {
        for &c in b {
            if c == b'\n' || c == b'\r' {
                if !self.text.is_empty() {
                    self.watch.message(&String::from_utf8_lossy(&self.text));
                    self.text.clear();
                }
            } else if self.text.len() < MAX_LINE {
                self.text.push(c);
            }
        }
    }

    fn exact(&mut self, buf: &mut [u8]) -> Result<()> {
        self.body.read_exact(buf).map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => CUT,
            _ => Error::Io(e),
        })
    }
}

fn some(r: &mut impl Read, buf: &mut [u8]) -> Result<usize> {
    loop {
        match r.read(buf) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            r => return r.map_err(Error::Io),
        }
    }
}

fn length(head: &[u8; 4]) -> Result<usize> {
    let mut n = 0;
    for &c in head {
        n = n * 16 + (c as char).to_digit(16).ok_or(BAD_LINE)? as usize;
    }
    // 1 and 2 are the delimiters of protocol 2; 3 is not used.
    if n == 3 {
        return Err(BAD_LINE);
    }
    Ok(n)
}

fn remote(text: &[u8]) -> Error {
    let text = String::from_utf8_lossy(&text[..text.len().min(MAX_LINE)]);
    Error::Remote(text.trim().to_owned())
}
