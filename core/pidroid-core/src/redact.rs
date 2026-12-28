//! The `redact_text` host function (`pidroid:secrets`): a text with every saved secret value
//! replaced by `[redacted]`, so an extension can scrub what it hands the model without holding
//! the values. It reuses the bug report's scrub ([`crate::ui::export_bug`]), for whole values
//! and, with `cut` (the text was cut off), the start of one at the very end. It catches mistakes; it is no security boundary.
//!
//! | name | request | reply |
//! |---|---|---|
//! | `redact_text` | `{text, cut?}` | `{text}` |

use std::sync::Arc;

use futures::FutureExt;
use serde_json::{json, Value};

use crate::runtime::{HostFn, HostTable, Message};
use crate::secrets::SecretStore;

/// The most text one call takes, in bytes: `MAX_REDACT_CHARS` UTF-16 units of
/// `runtime-js/src/pidroid/secrets.ts` at three bytes each.
pub const MAX_REDACT_BYTES: usize = 768 * 1024;

/// The host function over `store`.
pub fn host_fns(store: Arc<SecretStore>) -> HostTable {
    let f: HostFn = Arc::new(move |m: Message| {
        let store = store.clone();
        async move {
            let args: Value = serde_json::from_str(&m.json)
                .map_err(|e| format!("BadHandle: bad redact_text arguments: {e}"))?;
            let text = args["text"]
                .as_str()
                .ok_or("BadHandle: redact_text takes {text}")?;
            if text.len() > MAX_REDACT_BYTES {
                return Err(format!(
                    "BadHandle: redact_text takes at most {MAX_REDACT_BYTES} bytes"
                ));
            }
            let secrets = store
                .secret_values()
                .map_err(|e| format!("Could not read the saved keys: {e}"))?;
            let text = if args["cut"].as_bool() == Some(true) {
                crate::ui::export_bug::redact_cut_text(&secrets, text)
            } else {
                crate::ui::export_bug::redact_text(&secrets, text)
            };
            Ok(Message::json(json!({ "text": text }).to_string()))
        }
        .boxed()
    });
    HostTable::from([("redact_text".to_string(), f)])
}
