//! Declared device sources (Phase 6 design "The declaration", B17; P6, P7, P19, P32).
//!
//! Each device source is one entry in a data file Rust compiles in:
//! `core/schema/device-sources.json` (share, notify, open) and, with test hooks only,
//! `core/schema/tests/device-sources.test.json` (`/device/test-items`). `build.rs` generates the wire
//! types ([`wire`]) from `core/schema/device-sources.schema.json` with typify, as it does for
//! the capability schema; this module converts them into the domain types below, checks a
//! request's arguments against them ([`validate_args`]), fills an op's resource template
//! ([`templated_path`]) and lints every declaration ([`lint`], a test fails the build on any
//! message).
//!
//! The conversion only changes representation: every rule the schema cannot say (caps present,
//! schema files, pointers, resources) is [`lint`]'s, so a broken declaration still parses and
//! the lint names what is wrong.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::OnceLock;

use serde_json::{Map, Value};

use super::kinds::{self, TextRule};
use super::result::{self, DeviceError};
use crate::broker::capability::{Mode, Mount};
use crate::broker::path::{self, ResourcePath, Verb};

/// The wire types typify generates from `core/schema/device-sources.schema.json`.
#[allow(clippy::all, missing_docs, dead_code)]
pub mod wire {
    include!(concat!(env!("OUT_DIR"), "/device_sources.rs"));
}

/// The release declarations.
const RELEASE: &str = include_str!("../../../schema/device-sources.json");
/// The test source's declarations (P32): compiled only with test hooks.
#[cfg(feature = "test-hooks")]
const TEST: Option<&str> = Some(include_str!(
    "../../../schema/tests/device-sources.test.json"
));
#[cfg(not(feature = "test-hooks"))]
const TEST: Option<&str> = None;

/// The argument that names an op (B18): `args.op`.
const OP_ARG: &str = "op";

/// Every declared source of this build, and the result schemas they name.
#[derive(Debug, Clone)]
pub struct Sources {
    release: Vec<Source>,
    test: Vec<Source>,
    schemas: BTreeMap<String, String>,
}

impl Sources {
    /// The sources declared in `release` and `test` (the JSON of a declaration file each), with
    /// the result schema files `schemas` (name under `core/schema/device/` → text). `Err` when a
    /// file does not match the declaration schema; every other rule is [`lint`]'s.
    pub fn parse(
        release: &str,
        test: Option<&str>,
        schemas: BTreeMap<String, String>,
    ) -> Result<Self, String> {
        let read = |what: &str, text: &str| -> Result<Vec<Source>, String> {
            let w: wire::DeviceSources = serde_json::from_str(text)
                .map_err(|e| format!("the {what} device sources do not parse: {e}"))?;
            Ok(w.sources.into_iter().map(Source::from_wire).collect())
        };
        Ok(Self {
            release: read("release", release)?,
            test: test.map_or(Ok(Vec::new()), |t| read("test", t))?,
            schemas,
        })
    }

    /// The source whose root is `path`.
    pub fn get(&self, path: &str) -> Option<&Source> {
        self.all().find(|s| s.path == path)
    }

    /// The release sources (never the test file's): what Kotlin's handlers must match.
    pub fn release(&self) -> impl Iterator<Item = &Source> {
        self.release.iter()
    }

    /// Every source, release first.
    pub fn all(&self) -> impl Iterator<Item = &Source> {
        self.release.iter().chain(&self.test)
    }
}

/// The sources compiled into this build: the release file, and with test hooks the test file.
pub fn sources() -> &'static Sources {
    static SOURCES: OnceLock<Sources> = OnceLock::new();
    SOURCES.get_or_init(|| {
        Sources::parse(RELEASE, TEST, result::schema_files())
            .expect("the compiled-in device sources parse (tests/device_decl.rs)")
    })
}

/// One device source: a family root under `/device` and its ops.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    /// The source root, e.g. `/device/notify`.
    pub path: String,
    /// Its name in Settings and the audit (UI text).
    pub title: String,
    /// [`Mode::Allow`] or [`Mode::Ask`]; never deny (an undeclared source does not exist).
    pub default_mode: Mode,
    /// `false`: Once only (share).
    pub lasting: bool,
    pub android_permission: Option<AndroidPermission>,
    /// Calls allowed in a rolling hour.
    pub rate_per_hour: Option<u32>,
    /// Platform columns never passed on (B40): exact names, or prefixes ending in `*`.
    pub exclude_columns: Vec<String>,
    pub choices: Option<Choices>,
    pub ops: BTreeMap<String, Op>,
}

/// Android's runtime permission for a source (no agent-facing text, B46).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndroidPermission {
    pub name: String,
    pub when_off: WhenOff,
    /// Shown before Android's dialog (UI text).
    pub disclosure: String,
    /// The Inbox notice, once a day (UI text).
    pub notice_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenOff {
    Settings,
    Prompt,
}

/// The generic picker of a source. `id`, `label`, `detail` and `preselect`'s keys are JSON
/// Pointers into one entry of `op`'s list.
#[derive(Debug, Clone, PartialEq)]
pub struct Choices {
    /// The read op that lists the items.
    pub op: String,
    /// The argument naming chosen items.
    pub items_arg: String,
    /// An item's path, `<source root>/{id}`.
    pub item_path: String,
    pub id: String,
    pub label: String,
    pub detail: Option<String>,
    /// JSON Pointer → the value it must equal for the item to be ticked by default (P7).
    pub preselect: BTreeMap<String, Value>,
    /// The picker heading (UI text).
    pub title: String,
    pub max_pick: usize,
    /// A `bool` argument of `op` (and of no other op): `true` asks the user on the picker
    /// even when items are covered (P7). Never passed to the platform (P8).
    pub ask_arg: Option<String>,
}

/// One op of a source, named by `args.op`.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    /// Must match the host function.
    pub verb: Verb,
    pub args: BTreeMap<String, ArgKind>,
    pub rules: Vec<Rule>,
    pub resource: Resource,
    pub card: CardDecl,
    pub result: ResultDecl,
    pub android_ui: AndroidUi,
    /// Writes only: the card adds its sentence.
    pub notifies_others: bool,
    /// The largest reply Kotlin may send, in bytes.
    pub reply_bytes: usize,
}

/// Rust-owned card copy: the line after "`<tool>` wants to", and the arguments or rules shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardDecl {
    pub line: String,
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AndroidUi {
    None,
    Launch,
    Await,
}

/// What grant paths a use needs (design "`resource`: from an op to grant paths").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resource {
    /// The source root.
    Root,
    /// Each item `choices.itemsArg` names, or the covered items when it names none.
    Items,
    /// A template over the arguments: `{name}` segments filled from validated arguments.
    Path(String),
}

/// What an op resolves with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultDecl {
    /// One JSON value valid against `schema` (under `core/schema/device/`).
    Json {
        schema: String,
        list: Option<ListDecl>,
        /// A single result's item (P9): it must be the item of the call's filled path, else
        /// `device_error {detail: "reply names another item"}`.
        item: Option<ItemRef>,
    },
    /// Specified, not built: the lint refuses it.
    File { max_bytes: u64, mimes: Vec<String> },
}

/// A result holding a list of entries at `pointer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListDecl {
    pub pointer: String,
    /// Required by the lint.
    pub max_rows: Option<usize>,
    pub limit_arg: Option<String>,
    pub item: Option<ItemRef>,
    /// A JSON Pointer to an integer property at the top of the result: Rust writes there how
    /// many entries it dropped as not covered (P6).
    pub uncovered_count: Option<String>,
}

/// Where a list entry names its item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemRef {
    pub pointer: String,
    pub form: ItemForm,
}

impl ItemRef {
    /// The items `entry` names (preflight H10): the string at `pointer` (form `value`) or the
    /// keys of the object there (form `keys`). `None` when it is absent, of the other type, or
    /// empty: such an entry names no item.
    pub fn ids(&self, entry: &Value) -> Option<Vec<String>> {
        let ids: Vec<String> = match (self.form, entry.pointer(&self.pointer)?) {
            (ItemForm::Value, Value::String(s)) => vec![s.clone()],
            (ItemForm::Keys, Value::Object(map)) => map.keys().cloned().collect(),
            _ => return None,
        };
        (!ids.is_empty() && ids.iter().all(|id| !id.is_empty())).then_some(ids)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemForm {
    /// The value at the pointer.
    Value,
    /// The keys of the object at the pointer.
    Keys,
}

/// An argument's kind: the closed set of [`kinds`] checks (design "The declaration", P7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgKind {
    Text {
        rule: TextRule,
        required: bool,
    },
    When {
        required: bool,
    },
    Int {
        min: i64,
        max: i64,
        default: Option<i64>,
    },
    Bool {
        default: Option<bool>,
    },
    Id {
        required: bool,
    },
    Items {
        max: usize,
    },
    Enum {
        values: Vec<String>,
        required: bool,
    },
    Uri {
        max_bytes: usize,
        required: bool,
    },
    VfsFile {
        mounts: Vec<Mount>,
        max_bytes: u64,
        required: bool,
    },
    ConversationId {
        required: bool,
    },
    Tap {
        required: bool,
    },
}

impl ArgKind {
    /// The kind's name, as declared (and as `invalid_args`' `rule` names a kind failure).
    pub fn name(&self) -> &'static str {
        match self {
            Self::Text { .. } => "text",
            Self::When { .. } => "when",
            Self::Int { .. } => "int",
            Self::Bool { .. } => "bool",
            Self::Id { .. } => "id",
            Self::Items { .. } => "items",
            Self::Enum { .. } => "enum",
            Self::Uri { .. } => "uri",
            Self::VfsFile { .. } => "vfsFile",
            Self::ConversationId { .. } => "conversationId",
            Self::Tap { .. } => "tap",
        }
    }

    /// Whether a request must give it.
    pub fn required(&self) -> bool {
        match self {
            Self::Text { required, .. }
            | Self::When { required }
            | Self::Id { required }
            | Self::Enum { required, .. }
            | Self::Uri { required, .. }
            | Self::VfsFile { required, .. }
            | Self::ConversationId { required }
            | Self::Tap { required } => *required,
            Self::Int { .. } | Self::Bool { .. } | Self::Items { .. } => false,
        }
    }

    /// Whether `v` is of this kind, within its bounds.
    fn check(&self, v: &Value) -> Result<(), String> {
        let text = || v.as_str().ok_or_else(|| "must be a string".to_owned());
        match self {
            Self::Text { rule, .. } => kinds::check_text(text()?, *rule),
            Self::When { .. } => kinds::parse_when(text()?).map(|_| ()),
            Self::Int { min, max, .. } => kinds::check_int(v, *min, *max).map(|_| ()),
            Self::Bool { .. } => v
                .as_bool()
                .map(|_| ())
                .ok_or_else(|| "must be true or false".to_owned()),
            Self::Id { .. } => kinds::decimal_id(text()?),
            Self::Items { max } => kinds::check_items(v, *max).map(|_| ()),
            Self::Enum { values, .. } => {
                let s = text()?;
                if values.iter().any(|x| x == s) {
                    Ok(())
                } else {
                    Err(format!("must be one of {}", values.join(", ")))
                }
            }
            Self::Uri { max_bytes, .. } => kinds::check_uri(text()?, *max_bytes),
            Self::VfsFile { mounts, .. } => kinds::check_vfs_file(text()?, mounts),
            Self::ConversationId { .. } => kinds::check_conversation_id(text()?),
            Self::Tap { .. } => kinds::check_tap(v),
        }
    }
}

/// A rule over an op's arguments (a closed set).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    /// Exactly one of the two.
    OneOf(String, String),
    /// The first only with the second (P7).
    Together(String, String),
    /// `from` and `to` (`when` arguments): both or neither, in one form, `to` after `from`, at
    /// most `max_days` apart.
    Range {
        from: String,
        to: String,
        max_days: i64,
    },
}

impl Rule {
    /// The rule's name, as declared (and as a card field or `invalid_args`' `rule` names it).
    pub fn name(&self) -> &'static str {
        match self {
            Self::OneOf(..) => "oneOf",
            Self::Together(..) => "together",
            Self::Range { .. } => "range",
        }
    }

    /// The arguments it names.
    fn args(&self) -> [&str; 2] {
        match self {
            Self::OneOf(a, b) | Self::Together(a, b) => [a, b],
            Self::Range { from, to, .. } => [from, to],
        }
    }
}

/// An argument that fails its kind or a rule: `invalid_args {arg, rule}` (B46), with a message
/// for tests and logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgError {
    /// The argument (`op` for the op itself).
    pub arg: String,
    /// The kind or rule it fails: a kind's name, a rule's name, `required`, `unknown` (not
    /// declared) or `op` (no such op).
    pub rule: String,
    pub message: String,
}

impl ArgError {
    fn new(arg: &str, rule: &str, message: impl Into<String>) -> Self {
        Self {
            arg: arg.chars().take(64).collect(),
            rule: rule.to_owned(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ArgError {}

impl From<ArgError> for DeviceError {
    fn from(e: ArgError) -> Self {
        DeviceError::InvalidArgs {
            arg: e.arg,
            rule: e.rule,
        }
    }
}

impl From<ArgError> for String {
    fn from(e: ArgError) -> Self {
        e.message
    }
}

/// `args` of a request on `src`: `args.op` names one of its ops, every other key is a declared
/// argument of that op and of its kind, the required ones are present and the rules hold.
/// Unknown keys are refused. The op's name and declaration.
pub fn validate_args<'s>(src: &'s Source, args: &Value) -> Result<(&'s str, &'s Op), ArgError> {
    let obj = args
        .as_object()
        .ok_or_else(|| ArgError::new("args", "object", "args must be an object"))?;
    let name = match obj.get(OP_ARG) {
        Some(Value::String(s)) => s,
        Some(_) => return Err(ArgError::new(OP_ARG, OP_ARG, "op must be a string")),
        None => return Err(ArgError::new(OP_ARG, "required", "op is required")),
    };
    let (name, op) = src.ops.get_key_value(name.as_str()).ok_or_else(|| {
        ArgError::new(
            OP_ARG,
            OP_ARG,
            format!(
                "{} has no op {:?}",
                src.path,
                name.chars().take(64).collect::<String>()
            ),
        )
    })?;
    if let Some(k) = obj
        .keys()
        .find(|k| k.as_str() != OP_ARG && !op.args.contains_key(k.as_str()))
    {
        return Err(ArgError::new(
            k,
            "unknown",
            format!(
                "unknown argument {:?}",
                k.chars().take(64).collect::<String>()
            ),
        ));
    }
    for (key, kind) in &op.args {
        match obj.get(key) {
            None if kind.required() => {
                return Err(ArgError::new(key, "required", format!("{key} is required")));
            }
            None => {}
            Some(v) => kind
                .check(v)
                .map_err(|e| ArgError::new(key, kind.name(), format!("{key} {e}")))?,
        }
    }
    for rule in &op.rules {
        check_rule(rule, obj)?;
    }
    Ok((name.as_str(), op))
}

fn check_rule(rule: &Rule, args: &Map<String, Value>) -> Result<(), ArgError> {
    let has = |k: &str| args.contains_key(k);
    match rule {
        Rule::OneOf(a, b) if has(a) == has(b) => Err(ArgError::new(
            a,
            rule.name(),
            format!("give exactly one of {a} and {b}"),
        )),
        Rule::Together(a, b) if has(a) && !has(b) => Err(ArgError::new(
            a,
            rule.name(),
            format!("{a} goes only with {b}"),
        )),
        Rule::Range { from, to, max_days } => {
            let text = |k: &str| args.get(k).and_then(Value::as_str);
            match (text(from), text(to)) {
                (None, None) => Ok(()),
                (Some(f), Some(t)) => kinds::check_range(f, t, *max_days)
                    .map_err(|e| ArgError::new(from, rule.name(), e)),
                _ => Err(ArgError::new(
                    from,
                    rule.name(),
                    format!("{from} and {to} go together: give both or neither"),
                )),
            }
        }
        _ => Ok(()),
    }
}

/// The name in a `{name}` template segment.
fn placeholder(seg: &str) -> Option<&str> {
    seg.strip_prefix('{')?.strip_suffix('}')
}

/// The source's identifier: its root without `/device/`.
fn source_name(src: &Source) -> &str {
    src.path.strip_prefix("/device/").unwrap_or(&src.path)
}

/// The path an op with a [`Resource::Path`] uses, its template filled from `args` (validated by
/// [`validate_args`]): a `{name}` segment is the argument's text, and a template whose whole
/// tail is one `uri` argument is that link's path ([`path::device_open`], whose `http(s)` form
/// is built from the parsed URL; the `uri` kind admits only a URL already written that way, so
/// the path names exactly what Kotlin opens). `None` for root and items resources.
pub fn templated_path(src: &Source, op: &Op, args: &Value) -> Result<Option<ResourcePath>, String> {
    let Resource::Path(template) = &op.resource else {
        return Ok(None);
    };
    let tail = template
        .strip_prefix(src.path.as_str())
        .and_then(|t| t.strip_prefix('/'))
        .ok_or_else(|| format!("{template} is not below {}", src.path))?;
    let arg = |name: &str| {
        args.get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{name} is required"))
    };
    if let Some(name) = placeholder(tail) {
        if matches!(op.args.get(name), Some(ArgKind::Uri { .. })) {
            return path::device_open(arg(name)?).map(Some).map_err(|e| e.0);
        }
    }
    let segs = tail
        .split('/')
        .map(|seg| match placeholder(seg) {
            Some(name) => arg(name),
            None => Ok(seg),
        })
        .collect::<Result<Vec<&str>, String>>()?;
    path::device(source_name(src), &segs)
        .map(Some)
        .map_err(|e| e.0)
}

/// The item id `path` names, when it is at or below an item of `src`'s choices (its
/// `itemPath`, `{id}` a decimal id).
pub fn item_of(src: &Source, path: &ResourcePath) -> Option<String> {
    let prefix = src.choices.as_ref()?.item_path.strip_suffix("{id}")?;
    let rest = path.as_str().strip_prefix(prefix)?;
    let id = rest.split('/').next()?;
    kinds::decimal_id(id).ok()?;
    Some(id.to_owned())
}

/// The items a request on a choices source names: its `itemsArg` ids for an items resource
/// (`None` when it names none: the covered items are meant), the item of its filled template
/// for a path resource; `None` for a source without choices or a root resource.
pub fn named_items(src: &Source, op: &Op, args: &Value) -> Option<Vec<String>> {
    let choices = src.choices.as_ref()?;
    match &op.resource {
        Resource::Items => Some(
            args.get(&choices.items_arg)?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        ),
        Resource::Path(_) => {
            let path = templated_path(src, op, args).ok()??;
            item_of(src, &path).map(|id| vec![id])
        }
        Resource::Root => None,
    }
}

/// Whether a request of `op` with `args` asks the user on the picker (P7): its source's
/// `askArg` is an argument of `op` and is `true`, or absent with a declared default of `true`.
pub fn asks_user(src: &Source, op: &Op, args: &Value) -> bool {
    let Some(arg) = src.choices.as_ref().and_then(|c| c.ask_arg.as_ref()) else {
        return false;
    };
    let Some(ArgKind::Bool { default }) = op.args.get(arg) else {
        return false;
    };
    args.get(arg)
        .and_then(Value::as_bool)
        .or(*default)
        .unwrap_or(false)
}

fn int(n: std::num::NonZeroU64) -> usize {
    usize::try_from(n.get()).unwrap_or(usize::MAX)
}

impl Source {
    fn from_wire(w: wire::Source) -> Self {
        Self {
            path: w.path,
            title: w.title.into(),
            default_mode: match w.default_mode {
                wire::DefaultMode::Allow => Mode::Allow,
                wire::DefaultMode::Ask => Mode::Ask,
            },
            lasting: w.lasting,
            android_permission: w.android_permission.map(|p| AndroidPermission {
                name: p.name.into(),
                when_off: match p.when_off {
                    wire::WhenOff::Settings => WhenOff::Settings,
                    wire::WhenOff::Prompt => WhenOff::Prompt,
                },
                disclosure: p.disclosure.into(),
                notice_text: p.notice_text.into(),
            }),
            rate_per_hour: w
                .rate_per_hour
                .map(|n| u32::try_from(n.get()).unwrap_or(u32::MAX)),
            exclude_columns: w.exclude_columns.into_iter().map(Into::into).collect(),
            choices: w.choices.map(|c| Choices {
                op: c.op,
                items_arg: c.items_arg,
                item_path: c.item_path,
                id: c.id,
                label: c.label,
                detail: c.detail,
                preselect: c.preselect.into_iter().collect(),
                title: c.title.into(),
                max_pick: int(c.max_pick),
                ask_arg: c.ask_arg,
            }),
            ops: w
                .ops
                .into_iter()
                .map(|(name, op)| (name, Op::from_wire(op)))
                .collect(),
        }
    }
}

impl Op {
    fn from_wire(w: wire::Op) -> Self {
        Self {
            verb: match w.verb {
                wire::Verb::Read => Verb::Read,
                wire::Verb::Call => Verb::Call,
                wire::Verb::Write => Verb::Write,
            },
            args: w
                .args
                .into_iter()
                .map(|(name, kind)| (name, arg_kind(kind)))
                .collect(),
            rules: w
                .rules
                .into_iter()
                .map(|r| match r {
                    wire::Rule::OneOf { a, b } => Rule::OneOf(a, b),
                    wire::Rule::Together { a, b } => Rule::Together(a, b),
                    wire::Rule::Range { from, to, max_days } => Rule::Range {
                        from,
                        to,
                        max_days: i64::try_from(max_days.get()).unwrap_or(i64::MAX),
                    },
                })
                .collect(),
            resource: match w.resource {
                wire::Resource::Scope(wire::ResourceScope::Root) => Resource::Root,
                wire::Resource::Scope(wire::ResourceScope::Items) => Resource::Items,
                wire::Resource::Template(t) => Resource::Path(t.path),
            },
            card: CardDecl {
                line: w.card.line.into(),
                fields: w.card.fields,
            },
            result: match w.result {
                wire::OpResult::Json { schema, list, item } => ResultDecl::Json {
                    schema,
                    list: list.map(|l| ListDecl {
                        pointer: l.pointer,
                        max_rows: l.max_rows.map(int),
                        limit_arg: l.limit_arg,
                        item: l.item.map(item_ref),
                        uncovered_count: l.uncovered_count,
                    }),
                    item: item.map(item_ref),
                },
                wire::OpResult::File { max_bytes, mimes } => ResultDecl::File {
                    max_bytes: max_bytes.get(),
                    mimes,
                },
            },
            android_ui: match w.android_ui {
                wire::AndroidUi::None => AndroidUi::None,
                wire::AndroidUi::Launch => AndroidUi::Launch,
                wire::AndroidUi::Await => AndroidUi::Await,
            },
            notifies_others: w.notifies_others.unwrap_or(false),
            reply_bytes: int(w.reply_bytes),
        }
    }
}

fn item_ref(w: wire::ItemRef) -> ItemRef {
    ItemRef {
        pointer: w.pointer,
        form: match w.form {
            wire::ItemForm::Value => ItemForm::Value,
            wire::ItemForm::Keys => ItemForm::Keys,
        },
    }
}

fn arg_kind(w: wire::ArgKind) -> ArgKind {
    let req = |r: Option<bool>| r.unwrap_or(false);
    match w {
        wire::ArgKind::Text {
            card_safe,
            card_title,
            max,
            max_bytes,
            min,
            required,
        } => ArgKind::Text {
            rule: TextRule {
                min: min.map_or(0, |n| usize::try_from(n).unwrap_or(usize::MAX)),
                max: max.map(int),
                max_bytes: max_bytes.map(int),
                card_safe: card_safe.unwrap_or(false),
                card_title: card_title.unwrap_or(false),
            },
            required: req(required),
        },
        wire::ArgKind::When { required } => ArgKind::When {
            required: req(required),
        },
        wire::ArgKind::Int { default, max, min } => ArgKind::Int { min, max, default },
        wire::ArgKind::Bool { default } => ArgKind::Bool { default },
        wire::ArgKind::Id { required } => ArgKind::Id {
            required: req(required),
        },
        wire::ArgKind::Items { max } => ArgKind::Items { max: int(max) },
        wire::ArgKind::Enum { required, values } => ArgKind::Enum {
            values,
            required: req(required),
        },
        wire::ArgKind::Uri {
            max_bytes,
            required,
        } => ArgKind::Uri {
            max_bytes: int(max_bytes),
            required: req(required),
        },
        wire::ArgKind::VfsFile {
            max_bytes,
            mounts,
            required,
        } => ArgKind::VfsFile {
            mounts: mounts
                .into_iter()
                .map(|m| match m {
                    wire::Mount::Files => Mount::Files,
                    wire::Mount::Workspace => Mount::Workspace,
                    wire::Mount::Inbox => Mount::Inbox,
                })
                .collect(),
            max_bytes: max_bytes.get(),
            required: req(required),
        },
        wire::ArgKind::ConversationId { required } => ArgKind::ConversationId {
            required: req(required),
        },
        wire::ArgKind::Tap { required } => ArgKind::Tap {
            required: req(required),
        },
    }
}

/// The lint (design "The lint", plus P7, P19 and preflight H5): one message per broken rule of
/// any source in `sources`, empty when every declaration is sound. A Rust test fails the build
/// on any message.
///
/// - every result schema file is JSON, references other files only by a relative path to one of
///   them (no remote or file `$ref`), and compiles (draft 2020-12, offline);
/// - every source root is a canonical `/device/<source>` path, declared once;
/// - every `text` argument has `max` or `maxBytes` (P7); no argument is named `op`; an `items`
///   argument is its source's `choices.itemsArg`; a `limitArg` is an `int`;
/// - every rule and every `card.fields` entry names a declared argument or a rule;
/// - `verb` is `read` or `call` (no `write` op until `device.write` exists); `notifiesOthers`
///   only on writes; `lasting: false` only with `resource: "root"`; no `file` result;
/// - every op's `schema` file exists and compiles; every `list` has `maxRows`, declares and
///   requires a boolean `truncated` and `notes` referencing `notes.json` at the top (P10) and
///   an array at `list.pointer`; every `list` of an items source has an `item`, whose pointer
///   resolves in the entry schema; an `uncoveredCount` names an integer property at the top
///   (P6);
/// - a single result's `item` (P9) is on a path op of a choices source, not on a list, and
///   resolves in the result schema;
/// - schema pointers resolve through `properties`, following local `$ref`s (preflight H4);
/// - an `items` resource is a choices source's; `choices.itemsArg` is an `items` argument of
///   each op whose resource is `items`, except the choices op itself (H5: a directory read);
///   `choices.op` is a read op with a `list`; `choices.id`, `label`, `detail` and
///   `preselect`'s pointers resolve in its entry schema; `itemPath` is `<root>/{id}`;
/// - a `Path` resource (P19) lies below its source's root, each `{name}` a required `id`
///   argument, or one `uri` argument as the whole tail of `/device/open`; on a choices source
///   it starts with the `itemPath`, `{id}` replaced by an `id` argument.
pub fn lint(sources: &Sources) -> Vec<String> {
    let mut out = Vec::new();
    let schemas = lint_schemas(&sources.schemas, &mut out);
    let mut seen = BTreeSet::new();
    for src in sources.all() {
        if !seen.insert(src.path.as_str()) {
            out.push(format!("{}: declared twice", src.path));
        }
        lint_source(src, &schemas, &mut out);
    }
    out
}

/// A result schema as the lint knows it: its JSON, and whether it compiled.
struct LintSchema {
    json: Value,
    compiled: Result<(), String>,
}

/// Parses, checks the `$ref`s of and compiles every schema file.
fn lint_schemas(
    files: &BTreeMap<String, String>,
    out: &mut Vec<String>,
) -> BTreeMap<String, LintSchema> {
    let mut parsed = BTreeMap::new();
    for (name, text) in files {
        match serde_json::from_str::<Value>(text) {
            Ok(v) => {
                parsed.insert(name.clone(), v);
            }
            Err(e) => out.push(format!("result schema {name} is not JSON: {e}")),
        }
    }
    let names: BTreeSet<String> = parsed.keys().cloned().collect();
    let mut local = BTreeMap::new();
    let mut refused = BTreeMap::new();
    for (name, v) in parsed {
        let mut refs = Vec::new();
        collect_refs(&v, &mut refs);
        let bad: Vec<&str> = refs
            .iter()
            .map(String::as_str)
            .filter(|r| ref_target(name.as_str(), r).is_none_or(|t| !names.contains(&t)))
            .collect();
        if bad.is_empty() {
            local.insert(name, v);
        } else {
            let msg = format!(
                "result schema {name}: $ref {:?} is not a local schema file (no remote or \
                 file references)",
                bad[0]
            );
            out.push(msg.clone());
            refused.insert(name, (v, msg));
        }
    }
    let registry = match result::registry(&local) {
        Ok(r) => Some(r),
        Err(e) => {
            out.push(e);
            None
        }
    };
    let mut schemas: BTreeMap<String, LintSchema> = local
        .into_iter()
        .map(|(name, json)| {
            let compiled = match &registry {
                Some(r) => result::compile(r, &name, &json).map(|_| ()),
                None => Err(format!("result schema {name} does not resolve")),
            };
            if let Err(e) = &compiled {
                out.push(e.clone());
            }
            (name, LintSchema { json, compiled })
        })
        .collect();
    for (name, (json, msg)) in refused {
        schemas.insert(
            name,
            LintSchema {
                json,
                compiled: Err(msg),
            },
        );
    }
    schemas
}

/// Every `$ref` string in `v`.
fn collect_refs(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                match (k.as_str(), child) {
                    ("$ref", Value::String(r)) => out.push(r.clone()),
                    _ => collect_refs(child, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|c| collect_refs(c, out)),
        _ => {}
    }
}

/// The schema file a `$ref` in the file `from` names (`from` itself for a `#…` fragment), if it
/// is a relative reference to a [`result::schema_uri`].
fn ref_target(from: &str, r: &str) -> Option<String> {
    if r.starts_with('#') {
        return Some(from.to_owned());
    }
    let base = url::Url::parse(&result::schema_uri(from)).ok()?;
    let mut target = base.join(r).ok()?;
    target.set_fragment(None);
    result::schema_name(target.as_str()).map(str::to_owned)
}

/// Most `$ref`s one schema lookup follows: a reference cycle ends there.
const MAX_REF_HOPS: usize = 32;

/// A subschema and the schema file it is written in (its relative `$ref`s start there).
#[derive(Clone, Copy)]
struct At<'a> {
    file: &'a str,
    schema: &'a Value,
}

/// The whole schema file `name`.
fn top<'a>(schemas: &'a BTreeMap<String, LintSchema>, name: &str) -> Option<At<'a>> {
    let (file, s) = schemas.get_key_value(name)?;
    Some(At {
        file,
        schema: &s.json,
    })
}

/// The subschema `$ref` `r`, written in file `from`, names: a local schema file, or the part
/// of one its fragment (a JSON Pointer) names.
fn follow<'a>(schemas: &'a BTreeMap<String, LintSchema>, from: &str, r: &str) -> Option<At<'a>> {
    let at = top(schemas, &ref_target(from, r)?)?;
    match r.split_once('#').map_or("", |(_, fragment)| fragment) {
        "" => Some(at),
        fragment => Some(At {
            file: at.file,
            schema: at.schema.pointer(fragment)?,
        }),
    }
}

/// `at` with its `$ref`s followed, to the first subschema without one.
fn deref<'a>(schemas: &'a BTreeMap<String, LintSchema>, mut at: At<'a>) -> Option<At<'a>> {
    for _ in 0..MAX_REF_HOPS {
        match at.schema.get("$ref") {
            Some(r) => at = follow(schemas, at.file, r.as_str()?)?,
            None => return Some(at),
        }
    }
    None
}

/// The subschema a JSON Pointer into an instance names (preflight H4): through `properties`,
/// following a local `$ref` (to another schema file or within one) where a schema does not
/// declare the property itself. The subschema found is returned as written (its own `$ref`
/// not followed: [`deref`]).
fn schema_at<'a>(
    schemas: &'a BTreeMap<String, LintSchema>,
    at: At<'a>,
    pointer: &str,
) -> Option<At<'a>> {
    if pointer.is_empty() {
        return Some(at);
    }
    let mut at = at;
    for seg in pointer.strip_prefix('/')?.split('/') {
        let seg = seg.replace("~1", "/").replace("~0", "~");
        at = property(schemas, at, &seg)?;
    }
    Some(at)
}

/// Property `name` of the object schema `at`, through its `$ref`s.
fn property<'a>(
    schemas: &'a BTreeMap<String, LintSchema>,
    mut at: At<'a>,
    name: &str,
) -> Option<At<'a>> {
    for _ in 0..MAX_REF_HOPS {
        if let Some(p) = at.schema.get("properties").and_then(|p| p.get(name)) {
            return Some(At {
                file: at.file,
                schema: p,
            });
        }
        at = follow(schemas, at.file, at.schema.get("$ref")?.as_str()?)?;
    }
    None
}

/// The `type` the subschema `at` declares, through its `$ref`s.
fn type_of<'a>(schemas: &'a BTreeMap<String, LintSchema>, at: At<'a>) -> Option<&'a Value> {
    deref(schemas, at)?.schema.get("type")
}

/// The entry schema of `op`'s list (the `items` subschema of the array at `list.pointer`).
fn entry_schema<'a>(op: &Op, schemas: &'a BTreeMap<String, LintSchema>) -> Option<At<'a>> {
    let ResultDecl::Json {
        schema,
        list: Some(list),
        ..
    } = &op.result
    else {
        return None;
    };
    let array = deref(
        schemas,
        schema_at(schemas, top(schemas, schema)?, &list.pointer)?,
    )?;
    Some(At {
        file: array.file,
        schema: array.schema.get("items")?,
    })
}

fn lint_source(src: &Source, schemas: &BTreeMap<String, LintSchema>, out: &mut Vec<String>) {
    let at = &src.path;
    let canonical = src
        .path
        .strip_prefix("/device/")
        .and_then(|name| path::device(name, &[]).ok())
        .is_some_and(|p| p.as_str() == src.path);
    if !canonical {
        out.push(format!(
            "{at}: the path is not a source root /device/<source>"
        ));
    }
    if src.ops.is_empty() {
        out.push(format!("{at}: no ops"));
    }
    if let Some(c) = &src.choices {
        lint_choices(src, c, schemas, out);
        lint_ask_arg(src, c, out);
    }
    for (name, op) in &src.ops {
        lint_op(src, name, op, schemas, out);
    }
}

fn lint_choices(
    src: &Source,
    c: &Choices,
    schemas: &BTreeMap<String, LintSchema>,
    out: &mut Vec<String>,
) {
    let at = &src.path;
    if c.item_path != format!("{}/{{id}}", src.path) {
        out.push(format!(
            "{at}: choices.itemPath {:?} is not {}/{{id}}",
            c.item_path, src.path
        ));
    }
    let list_op = src.ops.get(&c.op).filter(|op| {
        op.verb == Verb::Read && matches!(&op.result, ResultDecl::Json { list: Some(_), .. })
    });
    let Some(list_op) = list_op else {
        out.push(format!(
            "{at}: choices.op {:?} is not a read op with a list",
            c.op
        ));
        return;
    };
    for (name, op) in &src.ops {
        if op.resource == Resource::Items
            && name != &c.op
            && !matches!(op.args.get(&c.items_arg), Some(ArgKind::Items { .. }))
        {
            out.push(format!(
                "{at} {name}: choices.itemsArg {:?} is not an items argument of this op",
                c.items_arg
            ));
        }
    }
    let Some(entry) = entry_schema(list_op, schemas) else {
        // The list op's own lint names a missing schema or list array.
        return;
    };
    let pointers = [
        ("id", Some(&c.id)),
        ("label", Some(&c.label)),
        ("detail", c.detail.as_ref()),
    ];
    for (what, p) in pointers {
        if let Some(p) = p {
            if schema_at(schemas, entry, p).is_none() {
                out.push(format!(
                    "{at}: choices.{what} {p:?} resolves nowhere in the list's entry schema"
                ));
            }
        }
    }
    for p in c.preselect.keys() {
        if schema_at(schemas, entry, p).is_none() {
            out.push(format!(
                "{at}: choices.preselect {p:?} resolves nowhere in the list's entry schema"
            ));
        }
    }
}

/// `askArg` names a `bool` argument of the choices op and of no other op (P7).
fn lint_ask_arg(src: &Source, c: &Choices, out: &mut Vec<String>) {
    let Some(arg) = &c.ask_arg else {
        return;
    };
    let at = &src.path;
    for (name, op) in &src.ops {
        let kind = op.args.get(arg);
        if name == &c.op && !matches!(kind, Some(ArgKind::Bool { .. })) {
            out.push(format!(
                "{at}: choices.askArg {arg:?} is not a bool argument of {name}"
            ));
        } else if name != &c.op && kind.is_some() {
            out.push(format!(
                "{at} {name}: choices.askArg {arg:?} is an argument of an op other than choices.op"
            ));
        }
    }
}

fn lint_op(
    src: &Source,
    name: &str,
    op: &Op,
    schemas: &BTreeMap<String, LintSchema>,
    out: &mut Vec<String>,
) {
    let at = format!("{} {name}", src.path);
    let mut say = |msg: String| out.push(format!("{at}: {msg}"));
    match op.verb {
        Verb::Write => say("a write op (no device.write exists yet)".into()),
        Verb::Read | Verb::Call => {}
    }
    if op.notifies_others && op.verb != Verb::Write {
        say("notifiesOthers on an op that is not a write".into());
    }
    if !src.lasting && op.resource != Resource::Root {
        say("lasting: false with a resource other than root".into());
    }
    if op.resource == Resource::Items && src.choices.is_none() {
        say("an items resource on a source without choices".into());
    }
    for (arg, kind) in &op.args {
        if arg == OP_ARG {
            say("an argument named op (args.op names the op)".into());
        }
        match kind {
            ArgKind::Text { rule, .. } if rule.max.is_none() && rule.max_bytes.is_none() => {
                say(format!("text argument {arg} has no cap (max or maxBytes)"))
            }
            ArgKind::Items { .. } if src.choices.as_ref().is_none_or(|c| &c.items_arg != arg) => {
                say(format!("items argument {arg} is not choices.itemsArg"))
            }
            ArgKind::Int { min, max, default }
                if min > max || default.is_some_and(|d| d < *min || d > *max) =>
            {
                say(format!(
                    "int argument {arg} has an empty range or a default outside it"
                ))
            }
            _ => {}
        }
    }
    for rule in &op.rules {
        for a in rule.args() {
            if !op.args.contains_key(a) {
                say(format!("rule {} names no argument {a:?}", rule.name()));
            }
        }
        if let Rule::Range { from, to, .. } = rule {
            for a in [from, to] {
                if op
                    .args
                    .get(a)
                    .is_some_and(|k| !matches!(k, ArgKind::When { .. }))
                {
                    say(format!("range argument {a} is not a when argument"));
                }
            }
        }
    }
    for field in &op.card.fields {
        if !op.args.contains_key(field) && !op.rules.iter().any(|r| r.name() == field) {
            say(format!("card field {field:?} names no argument or rule"));
        }
    }
    if let Resource::Path(template) = &op.resource {
        lint_template(src, op, template, &mut say);
    }
    match &op.result {
        ResultDecl::File { .. } => say("a file result (not built)".into()),
        ResultDecl::Json { schema, list, item } => {
            match schemas.get(schema) {
                None => say(format!("schema file {schema} does not exist")),
                Some(s) if s.compiled.is_err() => {
                    say(format!("schema file {schema} does not compile"))
                }
                Some(_) => {}
            }
            if let Some(list) = list {
                lint_list(src, op, schema, list, schemas, &mut say);
            }
            if let Some(item) = item {
                lint_result_item(src, op, schema, item, schemas, &mut say);
            }
        }
    }
}

fn lint_list(
    src: &Source,
    op: &Op,
    schema: &str,
    list: &ListDecl,
    schemas: &BTreeMap<String, LintSchema>,
    say: &mut impl FnMut(String),
) {
    if list.max_rows.is_none() {
        say("a list with no maxRows".into());
    }
    if let Some(arg) = &list.limit_arg {
        if !matches!(op.args.get(arg), Some(ArgKind::Int { .. })) {
            say(format!("list.limitArg {arg:?} is not an int argument"));
        }
    }
    if src.choices.is_some() && list.item.is_none() {
        say("a list of an items source with no item".into());
    }
    let Some(json) = top(schemas, schema) else {
        return;
    };
    let truncated = schema_at(schemas, json, "/truncated").and_then(|s| type_of(schemas, s));
    if truncated != Some(&Value::from("boolean")) {
        say(format!("{schema} declares no boolean truncated at the top"));
    }
    let notes = schema_at(schemas, json, "/notes").and_then(|s| {
        let r = s.schema.get("$ref")?.as_str()?;
        ref_target(s.file, r)
    });
    if notes.as_deref() != Some("notes.json") {
        say(format!(
            "{schema} declares no notes referencing notes.json at the top"
        ));
    }
    // P10: Rust writes both on every list result, so the schema can require them.
    let required = deref(schemas, json)
        .and_then(|s| s.schema.get("required"))
        .and_then(Value::as_array);
    let requires = |name: &str| required.is_some_and(|r| r.iter().any(|v| v == name));
    if !requires("truncated") || !requires("notes") {
        say(format!("{schema} does not require truncated and notes"));
    }
    if let Some(p) = &list.uncovered_count {
        let at_top = p.strip_prefix('/').is_some_and(|name| !name.contains('/'));
        let integer = schema_at(schemas, json, p).and_then(|s| type_of(schemas, s));
        if !at_top || integer != Some(&Value::from("integer")) {
            say(format!(
                "list.uncoveredCount {p:?} is not an integer property at the top of {schema}"
            ));
        }
    }
    let array = schema_at(schemas, json, &list.pointer);
    if array.and_then(|s| type_of(schemas, s)) != Some(&Value::from("array")) {
        say(format!("{schema} declares no array at {:?}", list.pointer));
    }
    if let (Some(item), Some(entry)) = (&list.item, entry_schema(op, schemas)) {
        if schema_at(schemas, entry, &item.pointer).is_none() {
            say(format!(
                "list.item {:?} resolves nowhere in the entry schema",
                item.pointer
            ));
        }
    }
}

/// P9: a single result's `item` is on a path op of a choices source (whose filled path names
/// one item), not on a list, and resolves in the result schema.
fn lint_result_item(
    src: &Source,
    op: &Op,
    schema: &str,
    item: &ItemRef,
    schemas: &BTreeMap<String, LintSchema>,
    say: &mut impl FnMut(String),
) {
    if !matches!(op.resource, Resource::Path(_)) || src.choices.is_none() {
        say("result.item on an op that is not a path op of a choices source".into());
    }
    if matches!(&op.result, ResultDecl::Json { list: Some(_), .. }) {
        say("result.item on a list result (list.item names each entry's item)".into());
    }
    if let Some(json) = top(schemas, schema) {
        if schema_at(schemas, json, &item.pointer).is_none() {
            say(format!(
                "result.item {:?} resolves nowhere in {schema}",
                item.pointer
            ));
        }
    }
}

/// P19 and the choices rule for a `Path` resource `template` of `op`.
fn lint_template(src: &Source, op: &Op, template: &str, say: &mut impl FnMut(String)) {
    let Some(tail) = template
        .strip_prefix(src.path.as_str())
        .and_then(|t| t.strip_prefix('/'))
    else {
        say(format!(
            "resource {template:?} is not below the source root"
        ));
        return;
    };
    let segs: Vec<&str> = tail.split('/').collect();
    let mut link = false;
    let mut filled = Vec::new();
    for seg in &segs {
        let Some(arg) = placeholder(seg) else {
            filled.push(*seg);
            continue;
        };
        filled.push("1");
        match op.args.get(arg) {
            Some(ArgKind::Id { required: true }) => {}
            Some(ArgKind::Uri { required: true, .. })
                if src.path == "/device/open" && segs.len() == 1 =>
            {
                link = true
            }
            _ => say(format!(
                "resource {template:?}: {{{arg}}} is not a required id argument (or the one uri \
                 argument of /device/open)"
            )),
        }
    }
    // A link's path is `path::device_open`'s, built from the link itself.
    if !link && path::device(source_name(src), &filled).is_err() {
        say(format!(
            "resource {template:?} has a segment no path may have"
        ));
    }
    if let Some(c) = &src.choices {
        let under_item = c
            .item_path
            .strip_suffix("{id}")
            .and_then(|prefix| template.strip_prefix(prefix))
            .and_then(|rest| placeholder(rest.split('/').next().unwrap_or("")))
            .is_some_and(|arg| matches!(op.args.get(arg), Some(ArgKind::Id { .. })));
        if !under_item {
            say(format!(
                "resource {template:?} does not start with choices.itemPath {:?}, {{id}} an id \
                 argument",
                c.item_path
            ));
        }
    }
}

/// P32: the test source is compiled only with test hooks.
#[cfg(all(test, not(feature = "test-hooks")))]
mod tests {
    use super::*;

    #[test]
    fn test_source_absent() {
        assert!(sources().get("/device/test-items").is_none());
        assert!(sources().get("/device/notify").is_some());
        assert!(super::result::validator("test-items/entry.json").is_err());
    }
}
