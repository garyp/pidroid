//! The two pure helpers the decode loop is built out of: the KV-prefix reuse
//! decision, and the byte-stream -> text-delta decoder.
//!
//! Both are deliberately free of any llama.cpp state beyond `LlamaToken` (which
//! is a `repr(transparent)` newtype over `i32`), so the interesting edge cases —
//! a codepoint straddling two tokens, a stop marker split across two tokens, a
//! prompt that only *looks* like an extension of the cached one — are unit
//! testable with no model, no context and no FFI.

use llama_cpp_2::token::LlamaToken;

/// How many leading tokens of `prompt` are already decoded into the KV cache
/// and can be kept, given `cached` is what the cache currently holds.
///
/// **Append-only by design.** Reuse is granted *only* when the new prompt is a
/// strict extension of the cached tokens; every other relationship — identical,
/// shorter, or diverging at some interior position — returns 0 and forces a full
/// reprocess.
///
/// Why not "longest common prefix", which would reuse more?
///
/// - A *shorter or diverging* prompt requires truncating the cache at the
///   divergence point. For an attention KV cache that is cheap. For the
///   recurrent half of a hybrid-recurrent model (Qwen3.5 — two of the five
///   catalog entries) the "cache" is a single evolving state, not per-token
///   rows, so truncation is only possible at all through the bounded
///   `n_rs_seq` snapshot ring (see `context.rs`'s `N_RS_SEQ`), and only for a
///   rollback shorter than that ring. Outside that window
///   `llama_memory_seq_rm` returns **false**, and a caller that ignores the
///   false and decodes from `keep` anyway produces *wrong output* — not merely
///   slow output — because the recurrent state still reflects the discarded
///   tokens.
/// - *Identical* returns 0 rather than `len` because the caller needs at least
///   one token left to decode in order to obtain logits to sample from. A
///   "reuse everything" answer would leave the batch empty.
///
/// So this function answers the narrow question the decode loop can act on
/// safely with no rollback at all: "is this turn just the previous turn plus
/// more text?". That is exactly the multi-turn chat case — the previous prompt
/// plus the tokens we generated plus the template's turn-closing tokens plus
/// the new user turn.
pub fn append_only_prefix_len(cached: &[LlamaToken], prompt: &[LlamaToken]) -> usize {
    if cached.is_empty() || prompt.len() <= cached.len() {
        return 0;
    }
    if prompt[..cached.len()] != *cached {
        return 0;
    }
    cached.len()
}

/// What one `push_bytes` produced: text to emit (if any), and whether a stop
/// sequence completed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DecodeStep {
    /// Text that is now safe to emit. `None` when everything decoded so far is
    /// still being withheld — either an incomplete UTF-8 codepoint or a partial
    /// stop-sequence match.
    pub text: Option<String>,
    /// A stop sequence completed. The decode loop must break; nothing after the
    /// marker is ever emitted.
    pub stop: bool,
}

/// Turns the raw bytes of detokenized tokens into text deltas, withholding
/// exactly as much as it must and never dropping anything else.
///
/// Two hazards, both of which come from the fact that a *token* boundary has
/// nothing to do with either a *character* boundary or a *marker* boundary:
///
/// 1. **Partial UTF-8.** A multi-byte codepoint routinely straddles two tokens
///    (emoji and CJK especially). Converting each token's bytes lossily on
///    arrival turns the first half into U+FFFD and permanently corrupts the
///    output. Invalid *trailing* bytes are therefore buffered until the
///    codepoint completes; only `flush` converts lossily, and only for bytes
///    that can no longer be completed because generation ended.
///
/// 2. **Partial stop sequence.** A stop marker such as `<|end|>` can arrive
///    across two tokens, so a marker check that only looked at the newest
///    token's text would miss it. The search therefore reaches back
///    `max_stop_len` bytes behind the emitted watermark, and any trailing text
///    that is a proper prefix of some stop sequence is withheld until it is
///    known whether it completes.
///
/// The withhold-and-release contract is the same one `response-text-scanner.ts`
/// implements for the LiteRT-LM path: **no output is dropped, only delayed** —
/// except text at or after a completed stop marker, which is dropped on
/// purpose.
pub struct StreamDecoder {
    /// Every byte that has successfully decoded to UTF-8 so far, including text
    /// currently being withheld. This is also what the chat parser is fed, so
    /// it must be the *whole* turn, not just the emitted part.
    generated_text: String,
    /// Bytes that did not form valid UTF-8 yet. Always a proper prefix of one
    /// incomplete codepoint in practice, but nothing here relies on that.
    pending_bytes: Vec<u8>,
    stop_sequences: Vec<String>,
    max_stop_len: usize,
    /// Byte offset in `generated_text` up to which text has been handed out.
    emitted_len: usize,
    /// Byte offset at which a stop sequence matched, once one has.
    stop_at: Option<usize>,
}

impl StreamDecoder {
    pub fn new(stop_sequences: &[String]) -> Self {
        // Empty stop sequences would match at every position; drop them rather
        // than let a stray "" in a template's `additional_stops` terminate the
        // turn before the first token.
        let stop_sequences: Vec<String> =
            stop_sequences.iter().filter(|s| !s.is_empty()).cloned().collect();
        let max_stop_len = stop_sequences.iter().map(String::len).max().unwrap_or(0);
        Self {
            generated_text: String::new(),
            pending_bytes: Vec::new(),
            stop_sequences,
            max_stop_len,
            emitted_len: 0,
            stop_at: None,
        }
    }

    /// The full text of the turn so far, truncated at a completed stop marker.
    /// This is what the chat parser sees — it must include withheld text,
    /// because the parser's own partial handling is what decides whether a
    /// half-written tool call is meaningful yet.
    pub fn text(&self) -> &str {
        &self.generated_text[..self.stop_at.unwrap_or(self.generated_text.len())]
    }

    /// Feeds one token's detokenized bytes in and reports what became emittable.
    pub fn push_bytes(&mut self, bytes: &[u8]) -> DecodeStep {
        if self.stop_at.is_some() {
            return DecodeStep::default();
        }

        self.pending_bytes.extend_from_slice(bytes);
        self.drain_valid_utf8();

        // Reach back `max_stop_len - 1` bytes behind the watermark: a stop
        // marker that starts before the watermark cannot exist (anything that
        // was a prefix of one was withheld rather than emitted), but one that
        // starts inside the withheld tail certainly can.
        let search_from = self.emitted_len.saturating_sub(self.max_stop_len.saturating_sub(1));
        let search_from = floor_char_boundary(&self.generated_text, search_from);
        if let Some(at) = self
            .stop_sequences
            .iter()
            .filter_map(|stop| self.generated_text[search_from..].find(stop.as_str()))
            .min()
            .map(|offset| search_from + offset)
        {
            self.stop_at = Some(at);
            // `at` can be behind the watermark only if a marker was emitted,
            // which the withholding below prevents; `saturating_sub` keeps a
            // future change to that invariant from panicking on a bad range.
            let text = self.take(at.max(self.emitted_len));
            return DecodeStep { text, stop: true };
        }

        // Withhold the longest trailing run that could still turn into a stop
        // marker.
        let hold = self.partial_stop_suffix_len();
        let release_to = self.generated_text.len() - hold;
        let text = self.take(release_to.max(self.emitted_len));
        DecodeStep { text, stop: false }
    }

    /// Releases everything still withheld at the end of a turn.
    ///
    /// Only called once no more bytes can arrive, which is the one moment a
    /// lossy conversion of `pending_bytes` is correct: an incomplete codepoint
    /// that will never be completed is genuinely malformed output, and
    /// U+FFFD is a truer report of that than silently discarding the bytes.
    /// Text at or after a completed stop marker stays dropped.
    pub fn flush(&mut self) -> Option<String> {
        if self.stop_at.is_some() {
            return None;
        }
        if !self.pending_bytes.is_empty() {
            let tail = String::from_utf8_lossy(&self.pending_bytes).into_owned();
            self.pending_bytes.clear();
            self.generated_text.push_str(&tail);
        }
        self.take(self.generated_text.len())
    }

    /// Moves the emitted watermark to `to` and returns what that released.
    fn take(&mut self, to: usize) -> Option<String> {
        if to <= self.emitted_len {
            return None;
        }
        let text = self.generated_text[self.emitted_len..to].to_string();
        self.emitted_len = to;
        Some(text)
    }

    /// Appends the valid-UTF-8 prefix of `pending_bytes` to `generated_text`,
    /// leaving only the (necessarily trailing) incomplete codepoint behind.
    fn drain_valid_utf8(&mut self) {
        match std::str::from_utf8(&self.pending_bytes) {
            Ok(text) => {
                self.generated_text.push_str(text);
                self.pending_bytes.clear();
            }
            Err(err) => {
                let valid = err.valid_up_to();
                if valid > 0 {
                    // SAFETY-free: `from_utf8` already validated this prefix.
                    let text = std::str::from_utf8(&self.pending_bytes[..valid])
                        .expect("valid_up_to marks a validated prefix");
                    self.generated_text.push_str(text);
                    self.pending_bytes.drain(..valid);
                }
                // `error_len() == Some(n)` means a genuinely invalid sequence
                // rather than a truncated one. Holding it forever would stall
                // the stream, so let it through as replacement characters now
                // and keep the loop moving.
                if let Some(bad) = err.error_len() {
                    let text = String::from_utf8_lossy(&self.pending_bytes[..bad]).into_owned();
                    self.generated_text.push_str(&text);
                    self.pending_bytes.drain(..bad);
                    // The remainder may itself be complete now.
                    self.drain_valid_utf8();
                }
            }
        }
    }

    /// Length, in bytes, of the longest suffix of `generated_text` that is a
    /// proper prefix of some stop sequence.
    fn partial_stop_suffix_len(&self) -> usize {
        let mut best = 0;
        for stop in &self.stop_sequences {
            // A *proper* prefix: a full match is handled by the search above,
            // and treating it as "partial" here would withhold forever.
            for (end, _) in stop.char_indices().skip(1) {
                if end > best && self.generated_text.ends_with(&stop[..end]) {
                    best = end;
                }
            }
        }
        best
    }
}

/// `str::floor_char_boundary` is still unstable, and slicing a `String` at a
/// byte offset that lands mid-codepoint panics. The search window offset is
/// computed in bytes, so it has to be walked back to a boundary.
fn floor_char_boundary(s: &str, mut index: usize) -> usize {
    if index >= s.len() {
        return s.len();
    }
    while !s.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::{append_only_prefix_len, StreamDecoder};
    use llama_cpp_2::token::LlamaToken;

    fn toks(ids: &[i32]) -> Vec<LlamaToken> {
        ids.iter().copied().map(LlamaToken).collect()
    }

    #[test]
    fn reuses_only_strict_prefix_extensions() {
        assert_eq!(append_only_prefix_len(&[], &toks(&[1])), 0);
        assert_eq!(
            append_only_prefix_len(&toks(&[1, 2]), &toks(&[1, 2])),
            0,
            "identical is not an extension"
        );
        assert_eq!(append_only_prefix_len(&toks(&[1, 2, 3]), &toks(&[1, 2])), 0, "shorter prompt");
        assert_eq!(append_only_prefix_len(&toks(&[1, 2]), &toks(&[1, 3, 4])), 0, "diverged");
        assert_eq!(append_only_prefix_len(&toks(&[1, 2]), &toks(&[1, 2, 3])), 2, "extension reuses");
    }

    #[test]
    fn withholds_partial_utf8_until_complete() {
        let mut d = StreamDecoder::new(&[]);
        assert_eq!(d.push_bytes(&[0xF0, 0x9F]).text, None);
        assert_eq!(d.push_bytes(&[0x99, 0x82]).text.as_deref(), Some("🙂"));
    }

    #[test]
    fn detects_a_stop_sequence_split_across_pushes() {
        let mut d = StreamDecoder::new(&["<|end|>".to_string()]);
        assert_eq!(d.push_bytes(b"hi <|en").text.as_deref(), Some("hi "), "partial stop withheld");
        let step = d.push_bytes(b"d|> more");
        assert!(step.stop, "stop must fire once the sequence completes");
        assert_eq!(step.text, None, "nothing after the stop marker is emitted");
    }

    /// The withheld tail must come back out when the turn ends without ever
    /// completing the marker — "delayed, never dropped".
    #[test]
    fn flush_releases_a_partial_stop_that_never_completed() {
        let mut d = StreamDecoder::new(&["<|end|>".to_string()]);
        assert_eq!(d.push_bytes(b"hi <|en").text.as_deref(), Some("hi "));
        assert_eq!(d.flush().as_deref(), Some("<|en"));
    }

    /// The parser is fed the whole turn including withheld text, but never a
    /// byte past the stop marker.
    #[test]
    fn parser_text_includes_withheld_text_and_stops_at_the_marker() {
        let mut d = StreamDecoder::new(&["<|end|>".to_string()]);
        d.push_bytes(b"hi <|en");
        assert_eq!(d.text(), "hi <|en", "withheld text is still parser input");
        d.push_bytes(b"d|> more");
        assert_eq!(d.text(), "hi ", "nothing at or after the marker reaches the parser");
    }

    /// Multiple stop sequences: the earliest match wins, and a longer sequence
    /// sharing a prefix with a shorter one must not mask it.
    #[test]
    fn the_earliest_stop_match_wins() {
        let mut d = StreamDecoder::new(&["<|end|>".to_string(), "STOP".to_string()]);
        let step = d.push_bytes(b"a STOP b <|end|>");
        assert!(step.stop);
        assert_eq!(step.text.as_deref(), Some("a "));
    }

    /// Genuinely malformed bytes (not a truncated codepoint) must not stall the
    /// stream forever waiting for a completion that cannot come.
    #[test]
    fn invalid_utf8_is_replaced_rather_than_withheld_forever() {
        let mut d = StreamDecoder::new(&[]);
        let step = d.push_bytes(&[0xFF, b'o', b'k']);
        assert_eq!(step.text.as_deref(), Some("\u{FFFD}ok"));
    }

    /// After a stop, later tokens are inert — the decode loop breaks on `stop`,
    /// but a straggler must not resurrect the stream.
    #[test]
    fn pushes_after_a_stop_emit_nothing() {
        let mut d = StreamDecoder::new(&["<|end|>".to_string()]);
        assert!(d.push_bytes(b"x<|end|>").stop);
        assert_eq!(d.push_bytes(b"more").text, None);
        assert_eq!(d.flush(), None);
    }
}
