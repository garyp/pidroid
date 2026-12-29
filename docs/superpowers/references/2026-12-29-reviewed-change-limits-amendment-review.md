# Fresh review of the reviewed-change limits amendment (2026-12-29), for pid-c5au

Reviewer had not worked on the design. Code read only, nothing run. Paths under core/pidroid-core/src.
Verdict: don't build pid-c5au from the amendment as written. 1-4 block it, 5-8 don't.

1. BLOCKS. "A snapshot is stored as files" fits only skills (skill_proposal_files). Extensions already stage as files
   (ext/store.rs:begin); own code is re-read from js/git and checked by digest (jsbuild/proposal_recovery.rs:read_back).
   A second store duplicates that and loses the commit install history needs (jsbuild/install.rs:installed_changes).
   Item 6 calls pid-c5au the plain kind; that is pid-1m5w. Fix: own-code identity = commit + base commit + active
   generation + overlay digest in js/git; move the rest to pid-1m5w.
2. BLOCKS. Partial restore: export/compose.rs:443-463 carries reviews only where kind='extension'. Own-code rows must
   follow the Extensions part, else a stale approval can install against a restored generation with the same number, or a
   waiting change is silently dropped. Fix: follow the Extensions part; extend compose tests; export.rs:1358.
3. BLOCKS. Shared lifecycle differs from own code today: killed while evaluating (re-evaluated today, discarded when
   shared); killed after Install (rebuilt and installed today, shared can only end it or return it to Waiting); a new
   proposal while approved (refused today, allowed when shared). App::answer_review is hard-wired to Extensions.
   Fix: the kind decides on resume; keep the refusal while Applying.
4. BLOCKS. 2.5.0 migration of waiting own-code rows unspecified. Fix: withdraw them with the existing "base changed"
   notice, silently if the generation is already installed; never turn `approved` into a fresh card unannounced; test all
   three states.
5. Removing limits "for every kind" is unsafe for own code: overlays, trees and diffs are held in memory and recover
   re-reads at every start. Keep overlay.rs:17-21, ImportCaps and walk caps until those paths stream.
6. "Freed when a review ends" is false for own code: import writes loose objects nobody prunes, up to 64 MiB a failing
   proposal, and backups carry them. Fix: scratch store promoted on Install, or safe pruning; define the reserve. Ticket.
7. Paging weakens approval binding: answer_review takes only an id and settle can rebuild a card under it. Pin both diff
   sides in the review; pages and the answer carry a card revision. (Concerns pid-vzsn.)
8. For pid-1m5w: shared content-addressed blobs need reference counting (per-review folders avoid it); sweep by row on
   restore; copy at most the opened length and hash what is written; read_installed applies the same caps.
