//! The models a conversation can run on and its thinking level (UX batch Task 5).
//!
//! The list, the levels and the clamping are pi-ai's (`Models.getModels(provider)`,
//! `getSupportedThinkingLevels`, `clampThinkingLevel`, pi-ai 1.8.0 `dist/models.d.ts` L151,
//! L278–279), asked
//! through the runtime ([`crate::agent::Agent::models`]); the per-conversation choice is Pi
//! Durable's `pi.agent` (`Conversation.configure`). Rust checks what the UI sends before any
//! runtime call and caps what the runtime reports.
//!
//! The default new conversations start from (owner answer A1) is one row of `policy.db`'s
//! `settings` table (key [`DEFAULT_AGENT_KEY`]), as the budget limits are: no schema change.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::broker::capability::card_unsafe;
use crate::policy::{PolicyError, PolicyStore};

/// The thinking levels Rust accepts (pi-ai `ModelThinkingLevelSchema`).
pub const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
/// Most models [`parse_models`] keeps.
pub const MAX_MODELS: usize = 200;
/// Longest model name, in characters.
pub const MAX_MODEL_NAME_CHARS: usize = 128;
/// Longest model id, in characters (all ASCII; plan 2g Decision 18).
pub const MAX_MODEL_ID: usize = 128;
/// The `settings` key of the default model and level.
pub const DEFAULT_AGENT_KEY: &str = "agent.default";
/// The level of the built-in default: Durable's for an unset level (`dist/harness/agent.js`).
pub const DEFAULT_THINKING_LEVEL: &str = "off";

/// A model of the configured provider, as the runtime reported it and Rust capped it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    /// At most [`MAX_MODEL_NAME_CHARS`] characters, card-unsafe ones replaced by U+FFFD.
    pub name: String,
    pub context_window: u64,
    /// The model's levels, filtered to [`THINKING_LEVELS`].
    pub thinking_levels: Vec<String>,
}

/// A runtime-reported model name: at most [`MAX_MODEL_NAME_CHARS`] characters, card-unsafe ones U+FFFD.
pub(crate) fn clean_model_name(name: &str) -> String {
    name.chars()
        .take(MAX_MODEL_NAME_CHARS)
        .map(|c| if card_unsafe(c) { '\u{FFFD}' } else { c })
        .collect()
}

/// The model id rule (spec decision 5, plan 2g Decision 18): 1 to [`MAX_MODEL_ID`] characters of
/// `[A-Za-z0-9._:/@~-]`, not starting or ending with `/`, with no `//`. Every pi-ai catalog id
/// passes, and so do Ollama and Hugging Face names (`library/llava@q4`, `hf.co/u/r:Q4_K_M`); no
/// space, bidi or control character can, so an id stays card-safe. An id is never a path or a
/// SQL key.
pub fn valid_model_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_MODEL_ID
        && id.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'/' | b'@' | b'~' | b'-')
        })
        && !id.starts_with('/')
        && !id.ends_with('/')
        && !id.contains("//")
}

/// Checks a model and level the UI sent: `unknown model <id>` for an id that is not
/// [valid](valid_model_id) (cut to [`MAX_MODEL_ID`] characters, card-unsafe ones replaced), `unknown thinking
/// level <level>` for a level outside [`THINKING_LEVELS`].
pub fn check_choice(model_id: &str, level: &str) -> Result<(), String> {
    if !valid_model_id(model_id) {
        return Err(format!("unknown model {}", shown(model_id)));
    }
    if !THINKING_LEVELS.contains(&level) {
        return Err(format!("unknown thinking level {}", shown(level)));
    }
    Ok(())
}

fn shown(s: &str) -> String {
    s.chars()
        .take(MAX_MODEL_ID)
        .map(|c| if card_unsafe(c) { '\u{FFFD}' } else { c })
        .collect()
}

/// The runtime's `models()` result as Rust passes it on: at most [`MAX_MODELS`] entries, those
/// with an invalid id or a context window that is not a non-negative integer dropped, names
/// cut and cleaned, levels filtered. `None` when `v` is not an array.
pub(crate) fn parse_models(v: &Value) -> Option<Vec<ModelInfo>> {
    let list = v.as_array()?;
    Some(
        list.iter()
            .filter_map(|m| {
                let id = m.get("id")?.as_str()?;
                if !valid_model_id(id) {
                    return None;
                }
                let name = m.get("name")?.as_str()?;
                let levels = m.get("thinkingLevels")?.as_array()?;
                Some(ModelInfo {
                    id: id.to_owned(),
                    name: clean_model_name(name),
                    context_window: m.get("contextWindow")?.as_u64()?,
                    thinking_levels: THINKING_LEVELS
                        .iter()
                        .filter(|l| levels.iter().any(|x| x.as_str() == Some(l)))
                        .map(|l| (*l).to_owned())
                        .collect(),
                })
            })
            .take(MAX_MODELS)
            .collect(),
    )
}

/// A model and level as stored and as the runtime gets them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentChoice {
    pub model_id: String,
    pub thinking_level: String,
}

/// The stored default; `Ok(None)` when none is stored (no provider's model is guessed here, C21).
/// `Err` (logged) when the row cannot be read or fails [`check_choice`]: there is no default
/// then, as when pi-ai no longer lists its model, and the user picks one (owner: no silent
/// fallback; final review #6).
pub(crate) fn read_default(policy: &PolicyStore) -> Result<Option<AgentChoice>, ()> {
    let stored: Result<Option<String>, PolicyError> = policy.with_tx(|tx| {
        Ok(tx
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                [DEFAULT_AGENT_KEY],
                |r| r.get(0),
            )
            .optional()?)
    });
    let parsed = match stored {
        Ok(Some(s)) => serde_json::from_str::<AgentChoice>(&s)
            .map_err(|e| e.to_string())
            .and_then(|c| check_choice(&c.model_id, &c.thinking_level).map(|()| c))
            .map(Some),
        Ok(None) => Ok(None),
        Err(e) => Err(e.to_string()),
    };
    parsed.map_err(|e| {
        log::error!(target: "pidroid::models", "default model unreadable; the user picks one: {e}");
    })
}

/// Stores `c` as the default.
pub(crate) fn store_default(policy: &PolicyStore, c: &AgentChoice) -> Result<(), PolicyError> {
    let value = serde_json::to_string(c).expect("a choice serializes");
    policy.with_tx(|tx| {
        tx.execute(
            "INSERT INTO settings(key, value_json) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![DEFAULT_AGENT_KEY, value],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Every catalog id of every pi-ai 1.8.0 provider (`runtime-js/scripts/model-ids.mjs`).
    const PI_AI_MODEL_IDS: &str = include_str!("../tests/fixtures/pi-ai-model-ids.txt");

    #[test]
    fn valid_model_id_rule() {
        let catalog: Vec<&str> = PI_AI_MODEL_IDS.lines().collect();
        assert!(catalog.len() > 1000, "the fixture lists the catalogs");
        for id in catalog {
            assert!(valid_model_id(id), "catalog id {id:?}");
        }
        for id in [
            "qwen2.5-coder:7b",
            "library/llava@q4",
            "hf.co/u/r:Q4_K_M",
            "a.b_c:d-1~x",
            &"a".repeat(128),
        ] {
            assert!(valid_model_id(id), "{id:?}");
        }
        for id in [
            "",
            &"a".repeat(129),
            "a b",
            "a\u{202E}b",
            "a\u{0007}",
            "a//b",
            "/a",
            "a/",
            "é",
        ] {
            assert!(!valid_model_id(id), "{id:?}");
        }
    }

    #[test]
    fn choice_checked() {
        assert_eq!(check_choice("claude-haiku-5-5", "off"), Ok(()));
        assert_eq!(
            check_choice("a b", "off"),
            Err("unknown model a b".to_owned())
        );
        assert_eq!(
            check_choice("m", "huge\u{202E}"),
            Err("unknown thinking level huge\u{FFFD}".to_owned())
        );
    }

    #[test]
    fn models_capped() {
        let mut list: Vec<Value> = (0..250)
            .map(|i| {
                json!({"id": format!("m-{i}"), "name": "n", "contextWindow": 1, "thinkingLevels": ["off"]})
            })
            .collect();
        list.insert(
            0,
            json!({"id": "big", "name": format!("\u{202E}{}", "x".repeat(300)), "contextWindow": 5,
                   "thinkingLevels": ["max", "huge", "off", "low"]}),
        );
        list.insert(1, json!({"id": "bad id", "name": "n", "contextWindow": 1, "thinkingLevels": []}));
        list.insert(2, json!({"id": "neg", "name": "n", "contextWindow": -1, "thinkingLevels": []}));
        let out = parse_models(&Value::Array(list)).unwrap();
        assert_eq!(out.len(), MAX_MODELS);
        assert_eq!(out[0].id, "big");
        assert_eq!(out[0].name.chars().count(), MAX_MODEL_NAME_CHARS);
        assert!(out[0].name.starts_with('\u{FFFD}'));
        assert_eq!(out[0].thinking_levels, ["off", "low", "max"]);
        assert_eq!(out[1].id, "m-0");
        assert!(parse_models(&json!({})).is_none());
    }

    #[test]
    fn default_stored() {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        assert_eq!(read_default(&policy), Ok(None));
        let c = AgentChoice {
            model_id: "s".into(),
            thinking_level: "high".into(),
        };
        store_default(&policy, &c).unwrap();
        assert_eq!(read_default(&policy), Ok(Some(c)));
        // A bad row is no default at all (no silent fallback to the built-in model): the user
        // picks another (final review #6).
        policy
            .with_tx(|tx| {
                tx.execute(
                    "UPDATE settings SET value_json = '{\"modelId\":\"a b\",\"thinkingLevel\":\"off\"}' WHERE key = ?1",
                    [DEFAULT_AGENT_KEY],
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(read_default(&policy), Err(()));
        // So is a row that is not a choice at all.
        policy
            .with_tx(|tx| {
                tx.execute(
                    "UPDATE settings SET value_json = 'not json' WHERE key = ?1",
                    [DEFAULT_AGENT_KEY],
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(read_default(&policy), Err(()));
    }
}
