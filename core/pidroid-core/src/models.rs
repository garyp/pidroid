//! The models a conversation can run on and its thinking level (UX batch Task 5; plan 2g Task 7).
//!
//! The list, the levels and the clamping are pi-ai's (`Models.getModels()`,
//! `getSupportedThinkingLevels`, `clampThinkingLevel`, pi-ai 1.8.0 `dist/models.d.ts` L145–151,
//! L278–279), asked through the runtime ([`crate::agent::Agent::models`]); the per-conversation
//! choice is Pi Durable's `pi.agent` (`Conversation.configure`). Every model and choice carries
//! its provider (spec "Models, ids and choices"). Rust checks what the UI sends before any
//! runtime call and caps what the runtime reports.
//!
//! The default new conversations start from (owner answer A1) is one row of `policy.db`'s
//! `settings` table (key [`DEFAULT_AGENT_KEY`]), as the budget limits are. With none stored,
//! there is no default: nothing is guessed (spec C5, C21).

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::broker::capability::card_unsafe;
use crate::ext::providers::ext_id_shaped;
use crate::policy::{PolicyError, PolicyStore};
use crate::providers::builtin;
use crate::providers::custom::{valid_name, CUSTOM_ID_PREFIX};
use crate::providers::registry::Registry;

/// The thinking levels Rust accepts (pi-ai `ModelThinkingLevelSchema`).
pub const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
/// Most models [`parse_models`] keeps of one provider (spec decision 5).
pub const MAX_MODELS_PER_PROVIDER: usize = 1000;
/// Most models [`parse_models`] keeps in all (spec decision 5).
pub const MAX_MODELS_TOTAL: usize = 3000;
/// Longest model name, in characters.
pub const MAX_MODEL_NAME_CHARS: usize = 128;
/// Longest model id, in characters (all ASCII; plan 2g Decision 18).
pub const MAX_MODEL_ID: usize = 128;
/// The `settings` key of the default model and level.
pub const DEFAULT_AGENT_KEY: &str = "agent.default";

/// A model of a provider, as the runtime reported it and Rust capped it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    /// A [valid](valid_provider_id) provider id.
    pub provider: String,
    pub id: String,
    /// At most [`MAX_MODEL_NAME_CHARS`] characters, card-unsafe ones replaced by U+FFFD.
    pub name: String,
    pub context_window: u64,
    /// The model's levels, filtered to [`THINKING_LEVELS`].
    pub thinking_levels: Vec<String>,
    /// Whether the model takes images (images sent to any other model reach it as a note).
    pub images: bool,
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

/// The provider id rule (spec "Models, ids and choices"): a shipped built-in id, `custom-`
/// plus the name of a custom provider saved in `reg`, or the id of an extension provider whose
/// extension is on. Anything else the runtime reports is dropped.
pub fn valid_provider_id(id: &str, reg: &Registry) -> bool {
    builtin(id).is_some() || reg.custom(id).is_some() || reg.ext(id).is_some_and(|e| e.enabled)
}

/// Whether `id` has the shape of a provider id: a shipped built-in's, `custom-` plus a name the
/// custom name rule allows, or an extension provider's (whether that provider exists is checked
/// when it is used).
fn provider_id_shaped(id: &str) -> bool {
    builtin(id).is_some()
        || id.strip_prefix(CUSTOM_ID_PREFIX).is_some_and(valid_name)
        || ext_id_shaped(id)
}

/// Checks a provider, model and level the UI sent: `unknown provider <id>` for an id that has no
/// provider's [shape](provider_id_shaped), `unknown model <id>` for an
/// id that is not [valid](valid_model_id), `unknown thinking level <level>` for a level outside
/// [`THINKING_LEVELS`] (each cut to [`MAX_MODEL_ID`] characters, card-unsafe ones replaced).
pub fn check_choice(provider: &str, model_id: &str, level: &str) -> Result<(), String> {
    if !provider_id_shaped(provider) {
        return Err(format!("unknown provider {}", shown(provider)));
    }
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

/// The runtime's `models()` result as Rust passes it on. Entries with an invalid id, a provider
/// that is not [valid](valid_provider_id) in `reg`, or a context window that is not a
/// non-negative integer are dropped; names are cut and cleaned, levels filtered. Then only the
/// [usable](Registry::usable) providers' models are kept, and only those count toward the caps
/// (spec: "Rust filters to usable providers … and caps"): past [`MAX_MODELS_PER_PROVIDER`] of
/// one provider or [`MAX_MODELS_TOTAL`] in all, the rest are dropped in catalog order. Every
/// drop is logged. `None` when `v` is not an array.
pub(crate) fn parse_models(v: &Value, reg: &Registry) -> Option<Vec<ModelInfo>> {
    let list = v.as_array()?;
    let usable: std::collections::HashSet<String> = reg.usable().into_iter().collect();
    let mut out: Vec<ModelInfo> = Vec::new();
    let mut per_provider = std::collections::HashMap::<String, usize>::new();
    let (mut invalid, mut unusable, mut capped) = (0usize, 0usize, 0usize);
    for m in list {
        let Some(info) = model_info(m, reg) else {
            invalid += 1;
            continue;
        };
        if !usable.contains(&info.provider) {
            unusable += 1;
            continue;
        }
        let n = per_provider.entry(info.provider.clone()).or_default();
        if *n >= MAX_MODELS_PER_PROVIDER || out.len() >= MAX_MODELS_TOTAL {
            capped += 1;
            continue;
        }
        *n += 1;
        out.push(info);
    }
    if invalid > 0 {
        log::warn!(target: "pidroid::models", "dropped {invalid} models with a bad id, provider or field");
    }
    if unusable > 0 {
        log::debug!(target: "pidroid::models", "dropped {unusable} models of providers not usable now");
    }
    if capped > 0 {
        log::warn!(
            target: "pidroid::models",
            "dropped {capped} models past the caps ({MAX_MODELS_PER_PROVIDER} per provider, {MAX_MODELS_TOTAL} in all)"
        );
    }
    Some(out)
}

/// One runtime model entry, checked; `None` when it fails a rule.
fn model_info(m: &Value, reg: &Registry) -> Option<ModelInfo> {
    let provider = m.get("provider")?.as_str()?;
    let id = m.get("id")?.as_str()?;
    if !valid_provider_id(provider, reg) || !valid_model_id(id) {
        return None;
    }
    let name = m.get("name")?.as_str()?;
    let levels = m.get("thinkingLevels")?.as_array()?;
    Some(ModelInfo {
        provider: provider.to_owned(),
        id: id.to_owned(),
        name: clean_model_name(name),
        context_window: m.get("contextWindow")?.as_u64()?,
        thinking_levels: THINKING_LEVELS
            .iter()
            .filter(|l| levels.iter().any(|x| x.as_str() == Some(l)))
            .map(|l| (*l).to_owned())
            .collect(),
        images: m.get("images")?.as_bool()?,
    })
}

/// A provider, model and level as stored and as the runtime gets them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentChoice {
    pub provider: String,
    pub model_id: String,
    pub thinking_level: String,
}

/// The stored default: the row as stored, whether or not its provider is usable now (the
/// admission checks refuse it with their own reason). `None` when none is stored, and when the
/// row cannot be read or fails [`check_choice`] (logged; a row without a provider among them):
/// there is no default then, and the user picks one. Nothing is guessed (spec C5; owner: no
/// silent fallback, final review #6).
pub(crate) fn read_default(policy: &PolicyStore) -> Option<AgentChoice> {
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
            .and_then(|c| check_choice(&c.provider, &c.model_id, &c.thinking_level).map(|()| c))
            .map(Some),
        Ok(None) => Ok(None),
        Err(e) => Err(e.to_string()),
    };
    parsed.unwrap_or_else(|e| {
        log::error!(target: "pidroid::models", "default model unreadable; the user picks one: {e}");
        None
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
    use crate::providers::custom::{CustomModel, CustomProvider};
    use crate::providers::BUILTINS;
    use serde_json::json;

    /// Every catalog id of every pi-ai 1.8.0 provider (`runtime-js/scripts/model-ids.mjs`).
    const PI_AI_MODEL_IDS: &str = include_str!("../tests/fixtures/pi-ai-model-ids.txt");

    /// A registry of one saved custom provider `x` (`custom-x`, keyless, so usable) and a key
    /// for every built-in that takes one.
    fn registry() -> Registry {
        let keyed: Vec<&str> = BUILTINS.iter().map(|b| b.id).collect();
        registry_keyed(&keyed)
    }

    /// The custom provider `x` and keys for the built-ins `keyed` only.
    fn registry_keyed(keyed: &[&str]) -> Registry {
        let stored = BUILTINS
            .iter()
            .filter(|b| keyed.contains(&b.id))
            .filter_map(crate::providers::builtin_binding)
            .map(|b| {
                (
                    b,
                    crate::secrets::CredentialState {
                        kind: crate::secrets::CredentialKind::ApiKey,
                        expired: false,
                    },
                )
            })
            .collect();
        Registry::new(
            vec![CustomProvider {
                name: "x".into(),
                base_url: "http://192.168.1.20:11434/v1".into(),
                local_network: true,
                key: false,
                models: vec![CustomModel {
                    id: "m".into(),
                    name: None,
                    context_window: None,
                    input: None,
                }],
            }],
            vec![],
            stored,
        )
    }

    fn model(provider: &str, id: &str) -> Value {
        json!({"provider": provider, "id": id, "name": "n", "contextWindow": 1, "thinkingLevels": ["off"], "images": false})
    }

    fn policy() -> (tempfile::TempDir, std::sync::Arc<PolicyStore>) {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        (dir, policy)
    }

    fn put_default(policy: &PolicyStore, value: &str) {
        policy
            .with_tx(|tx| {
                tx.execute(
                    "INSERT INTO settings(key, value_json) VALUES (?1, ?2) \
                     ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
                    params![DEFAULT_AGENT_KEY, value],
                )?;
                Ok(())
            })
            .unwrap();
    }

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
    fn provider_id_rule() {
        let reg = registry();
        assert!(valid_provider_id(BUILTINS[0].id, &reg));
        assert!(valid_provider_id("custom-x", &reg));
        for id in ["custom-ghost", "custom-", "x", "", "nope", "custom-x/"] {
            assert!(!valid_provider_id(id, &reg), "{id:?}");
        }
    }

    #[test]
    fn choice_checked() {
        let p = BUILTINS[0].id;
        assert_eq!(check_choice(p, "claude-haiku-5-5", "off"), Ok(()));
        // A custom provider's id by its name rule: whether it is saved is checked later.
        assert_eq!(
            check_choice("custom-ollama", "library/llava@q4", "off"),
            Ok(())
        );
        assert_eq!(
            check_choice(p, "a b", "off"),
            Err("unknown model a b".to_owned())
        );
        assert_eq!(
            check_choice(p, "m", "huge\u{202E}"),
            Err("unknown thinking level huge\u{FFFD}".to_owned())
        );
        assert_eq!(
            check_choice("nope\u{202E}", "m", "off"),
            Err("unknown provider nope\u{FFFD}".to_owned())
        );
        assert_eq!(
            check_choice("custom-a b", "m", "off"),
            Err("unknown provider custom-a b".to_owned())
        );
    }

    #[test]
    fn models_cleaned() {
        let reg = registry();
        let p = BUILTINS[0].id;
        let list = vec![
            json!({"provider": p, "id": "big", "name": format!("\u{202E}{}", "x".repeat(300)),
                   "contextWindow": 5, "thinkingLevels": ["max", "huge", "off", "low"], "images": true}),
            json!({"provider": p, "id": "bad id", "name": "n", "contextWindow": 1, "thinkingLevels": [], "images": false}),
            json!({"provider": p, "id": "neg", "name": "n", "contextWindow": -1, "thinkingLevels": [], "images": false}),
            model(p, "m-0"),
        ];
        let out = parse_models(&Value::Array(list), &reg).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].id, "big");
        assert_eq!(out[0].provider, p);
        assert_eq!(out[0].name.chars().count(), MAX_MODEL_NAME_CHARS);
        assert!(out[0].name.starts_with('\u{FFFD}'));
        assert_eq!(out[0].thinking_levels, ["off", "low", "max"]);
        assert!(out[0].images);
        assert_eq!(out[1].id, "m-0");
        assert!(!out[1].images);
        assert!(parse_models(&json!({}), &reg).is_none());
    }

    #[test]
    fn caps_per_provider_and_total() {
        let reg = registry();
        let ids = keyable(4);
        // 1001 of one provider: the first 1000 kept, in catalog order.
        let one: Vec<Value> = (0..=MAX_MODELS_PER_PROVIDER)
            .map(|i| model(ids[0], &format!("m-{i}")))
            .collect();
        let out = parse_models(&Value::Array(one), &reg).unwrap();
        assert_eq!(out.len(), MAX_MODELS_PER_PROVIDER);
        assert_eq!(
            out.last().unwrap().id,
            format!("m-{}", MAX_MODELS_PER_PROVIDER - 1)
        );
        // Four providers of 1000: 3000 in all, the first three in catalog order.
        let four: Vec<Value> = ids
            .iter()
            .flat_map(|p| (0..MAX_MODELS_PER_PROVIDER).map(move |i| model(p, &format!("m-{i}"))))
            .collect();
        let out = parse_models(&Value::Array(four), &reg).unwrap();
        assert_eq!(out.len(), MAX_MODELS_TOTAL);
        assert!(
            out.iter().all(|m| m.provider != ids[3]),
            "the fourth is past the total cap"
        );
        assert_eq!(out[0].provider, ids[0]);
        assert_eq!(out[MAX_MODELS_TOTAL - 1].provider, ids[2]);
    }

    /// The first `n` built-ins that take an API key, in table order.
    fn keyable(n: usize) -> Vec<&'static str> {
        let ids: Vec<&str> = BUILTINS
            .iter()
            .filter(|b| crate::providers::builtin_binding(b).is_some())
            .take(n)
            .map(|b| b.id)
            .collect();
        assert_eq!(ids.len(), n, "{n} keyable built-ins ship");
        ids
    }

    #[test]
    fn unusable_providers_filtered_before_caps() {
        // Four keyable built-ins, the first without a key: its 1000 models come first in the
        // catalog but are dropped before the caps, so the other three's 3000 all fit.
        let ids = keyable(4);
        let reg = registry_keyed(&ids[1..]);
        let four: Vec<Value> = ids
            .iter()
            .flat_map(|p| (0..MAX_MODELS_PER_PROVIDER).map(move |i| model(p, &format!("m-{i}"))))
            .collect();
        let out = parse_models(&Value::Array(four), &reg).unwrap();
        assert_eq!(out.len(), MAX_MODELS_TOTAL);
        assert!(
            out.iter().all(|m| m.provider != ids[0]),
            "the unkeyed provider is not usable"
        );
        assert_eq!(out[0].provider, ids[1]);
        assert_eq!(out[MAX_MODELS_TOTAL - 1].provider, ids[3]);
        // A keyless custom provider with no models is not usable either.
        let base = registry_keyed(&[]);
        let x = base.custom("custom-x").unwrap().clone();
        let empty = Registry::new(
            vec![CustomProvider {
                models: vec![],
                ..x
            }],
            vec![],
            vec![],
        );
        assert!(
            parse_models(&Value::Array(vec![model("custom-x", "c")]), &empty)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn unknown_provider_dropped() {
        let reg = registry();
        let p = BUILTINS[0].id;
        let list = vec![
            model("nope", "a"),
            model("custom-ghost", "b"),
            model("custom-x", "c"),
            json!({"id": "d", "name": "n", "contextWindow": 1, "thinkingLevels": ["off"], "images": false}),
            json!({"provider": 7, "id": "e", "name": "n", "contextWindow": 1, "thinkingLevels": ["off"], "images": false}),
            model(p, "f"),
        ];
        let out = parse_models(&Value::Array(list), &reg).unwrap();
        let kept: Vec<(&str, &str)> = out
            .iter()
            .map(|m| (m.provider.as_str(), m.id.as_str()))
            .collect();
        assert_eq!(kept, [("custom-x", "c"), (p, "f")]);
    }

    #[test]
    fn choice_with_and_without_provider() {
        let (_dir, policy) = policy();
        let c = AgentChoice {
            provider: BUILTINS[0].id.into(),
            model_id: "s".into(),
            thinking_level: "high".into(),
        };
        store_default(&policy, &c).unwrap();
        assert_eq!(read_default(&policy), Some(c));
        // A row of the previous shape (no provider) is unreadable: no default, the user picks.
        put_default(&policy, r#"{"modelId":"s","thinkingLevel":"high"}"#);
        assert_eq!(read_default(&policy), None);
        // So is one that fails the checks, and one that is not a choice at all.
        put_default(
            &policy,
            &format!(
                r#"{{"provider":"{}","modelId":"a b","thinkingLevel":"off"}}"#,
                BUILTINS[0].id
            ),
        );
        assert_eq!(read_default(&policy), None);
        put_default(&policy, "not json");
        assert_eq!(read_default(&policy), None);
    }

    #[test]
    fn no_default_is_none() {
        let (_dir, policy) = policy();
        // Nothing is guessed from the keys stored (C5): read_default reads the row only.
        assert_eq!(read_default(&policy), None);
        // A stored default is returned even when its provider is not usable now (the admission
        // checks refuse it with their own reason).
        let c = AgentChoice {
            provider: "custom-gone".into(),
            model_id: "m".into(),
            thinking_level: "off".into(),
        };
        store_default(&policy, &c).unwrap();
        assert_eq!(read_default(&policy), Some(c));
    }
}
