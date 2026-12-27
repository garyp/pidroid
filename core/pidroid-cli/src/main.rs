//! Headless PiDroid agent, and the terminal stand-in for the trusted UI (until plan 1c).
//!
//! ```text
//! pidroid-cli --data <dir> [--origin-rewrite <url>] [--request-id <id>] turn <text>
//! pidroid-cli --data <dir> [--origin-rewrite <url>] resume
//! pidroid-cli --data <dir> budget
//! pidroid-cli --data <dir> [--origin-rewrite <url>] usage
//! pidroid-cli --data <dir> export <file>
//! pidroid-cli --data <dir> restore <file> [--yes]
//! pidroid-cli --data <dir> approvals list
//! pidroid-cli --data <dir> approvals answer <id> (allow|deny) [--scope once|conversation|1h|always]
//! pidroid-cli --data <dir> grants list
//! pidroid-cli --data <dir> grants set <verb> <path> (allow|ask|deny) [--exact] [--scope 1h|always]
//! pidroid-cli --data <dir> grants revoke <id>
//! pidroid-cli --data <dir> secrets list
//! pidroid-cli --data <dir> secrets set <name> --preset <api> --origin <o>
//! pidroid-cli --data <dir> secrets remove <name>
//! pidroid-cli --data <dir> providers set-key <id>
//! pidroid-cli --data <dir> audit [--limit <n>]
//! pidroid-cli --data <dir> notices
//! ```
//!
//! A built-in provider's key is the secret `provider-<id>` sealed in `<dir>/keys/secrets.sealed`
//! (key file `<dir>/keys/secret.key`); `providers set-key <id>` stores one. For each built-in
//! whose environment name (as pi-ai reads it, e.g. `MOONSHOT_API_KEY`) is set and not empty, it
//! is imported as that secret before the agent starts; a name more than one built-in reads (both
//! Moonshot rows read `MOONSHOT_API_KEY`) is imported for none of them. The agent boots like the app; `turn` and
//! `resume` need a provider with a key, on none in particular. `turn` and `resume` print the transcript as JSON lines
//! (`{"role": ..., "text": ...}`). When the work parks on approvals, they then print
//! `{"status":"parked"}`, write the pending approvals to stderr (as `approvals list` prints
//! them) and exit 3: answer them, then `resume`, which delivers the answers at boot and runs
//! until idle. `--origin-rewrite` sends requests for every built-in provider's origin to
//! another origin (a loopback mock); it needs a build with the `test-hooks` feature and is
//! refused otherwise.
//!
//! The agent's JS runtime runs in a child process, the `pidroid-runtime` binary, which must sit
//! next to this one (`AgentConfig::new`'s default, as on Android: Phase 4 Task 12); without it
//! the agent does not start. Build it with `cargo build -p pidroid-runtime --bins`; the CLI never
//! runs the runtime in process.
//!
//! `web_fetch`'s HTML and images for the model are converted in a child process, the
//! `pidroid-convert` binary, which must sit next to this one: build both (`cargo build -p
//! pidroid-cli -p pidroid-core --bins`). Without it, HTML pages give the model "This page could
//! not be converted to text." and images are left out.
//!
//! The read-only `budget` command prints the model budget of the current local day as one JSON
//! line, `{"day", "requests", "bytes", "limits": {"daily_requests", "daily_bytes"}}`, without
//! starting the agent; the caps are changed only from the trusted UI. `usage` boots the agent
//! and prints Durable's spend, `{"day", "usage": {"models", "tools"}}`. Both name the local day
//! (`YYYY-MM-DD`) the budget counts in.
//!
//! `export` writes an encrypted archive of the data directory (never `keys/`) and prints
//! `{"databases", "files", "bytes"}`. `restore` checks an archive and prints what it would bring
//! back, `{"databases", "files", "grants": [{"verb", "path", "match", "mode", "scope"}]}`; only
//! with `--yes` does it then replace all data in `<dir>` (keeping `keys/`), printing the same.
//! Both run offline (no agent may hold `<dir>`) and take the passphrase from
//! `PIDROID_PASSPHRASE`, or else from the first line of stdin (a prompt without echo when stdin
//! is a terminal).
//!
//! The terminal is the trusted channel: the runtime never sees the commands below. Each runs
//! offline, under the data directory's lock (so not while a `turn` or `resume` holds it), and
//! prints JSON lines:
//!
//! - `approvals list`: `{"id", "tool", "verb", "path", "args", "description", "agentSays"}`
//!   per pending approval (`path` the request's resource path, `args` its arguments). `approvals
//!   answer` records an answer; scoped `once` (the default) an allow is a lease on that one tool
//!   call, `conversation` a grant for the card's conversation thread. The next `resume` delivers
//!   it.
//! - `grants list`: `{"id", "verb", "path", "match", "argsPin", "mode", "scope", "conversation",
//!   "label", "createdMs", "expiresMs", "consumed", "approval"}`, `match` being `prefix` (the
//!   path and everything below it) or `exact`. `grants set <verb> <path>` prints `{"id"}`: the
//!   verb is `read`, `write` or `call`, the path a canonical resource path (`/fs/files/proj`,
//!   `/net/https/com.example/`, `/mcp/<server>/<tool>`, …; anything else is refused, never
//!   fixed), matched by prefix unless `--exact`. `ask` and `deny` grants are only at a family
//!   root, by prefix. Its scope is `always` (default): only an approval mints a `once`
//!   lease, a `conversation` grant or a `1h` grant.
//! - `secrets list`: each binding, `{"name", "origins", "auths": [{"header", "prefix"}],
//!   "method", "kind"}`, never a value. `secrets set` reads the value from stdin (one trailing
//!   newline dropped; a prompt without echo on a terminal), never from the command line, and
//!   binds it to `--origin` through the header of `--preset`, a pi-ai API name
//!   (`anthropic-messages`, `openai-completions`, `openai-responses`, `mistral-conversations`,
//!   `google-generative-ai`). A provider's key (`provider-*`) is refused there: `providers
//!   set-key <id>` stores a built-in's key, read the same way, bound to the row's origin and
//!   header slots.
//! - `audit`: the newest `--limit` (default 50) audit rows, newest first, `{"id", "atMs",
//!   "ext", "kind", "detail"}`. `notices`: the undismissed Inbox notices, newest first,
//!   `{"id", "atMs", "kind", "detail"}`.

use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use pidroid_core::agent::{store_provider_key, Agent, AgentConfig, SubmitOutcome};
use pidroid_core::broker::capability::{Defaults, Mode};
use pidroid_core::broker::path::{self, Match, Verb};
use pidroid_core::broker::GrantKind;
use pidroid_core::broker::{
    local_day, ApprovalAnswer, ApprovalChannel, ApprovalId, Broker, Grant, GrantScope, GrantSpec,
    PendingApproval, SystemClock,
};
use pidroid_core::datadir::DataDir;
use pidroid_core::export::{self, RestoreConfirm, RestoreSummary};
use pidroid_core::gateway::ModelBudget;
use pidroid_core::policy::PolicyStore;
use pidroid_core::providers::{builtin, builtin_origins, is_provider_secret, BUILTINS};
use pidroid_core::secrets::{ApiPreset, CredentialKind, FileKeyCipher, PlainKey, SecretStore};
use serde_json::{json, Value};

/// Where `export` and `restore` read the passphrase from, before stdin.
const PASSPHRASE_ENV: &str = "PIDROID_PASSPHRASE";
/// How many rows `audit` prints without `--limit`.
const DEFAULT_AUDIT_LIMIT: usize = 50;
/// The exit code of a `turn` or `resume` that parks on approvals.
const EXIT_PARKED: u8 = 3;
#[derive(Debug, PartialEq)]
enum Command {
    Turn {
        text: String,
        request_id: String,
    },
    Resume,
    Budget,
    Usage,
    Export {
        file: PathBuf,
    },
    Restore {
        file: PathBuf,
        yes: bool,
    },
    ApprovalsList,
    ApprovalsAnswer {
        id: String,
        answer: ApprovalAnswer,
    },
    GrantsList,
    GrantsSet(GrantSpec),
    GrantsRevoke {
        id: i64,
    },
    SecretsList,
    SecretsSet {
        name: String,
        preset: ApiPreset,
        origin: String,
    },
    SecretsRemove {
        name: String,
    },
    ProvidersSetKey {
        id: String,
    },
    Audit {
        limit: usize,
    },
    Notices,
}

#[derive(Debug, PartialEq)]
struct Args {
    data: PathBuf,
    origin_rewrite: Option<String>,
    command: Command,
}

/// The command line as clap sees it. Every flag is global, so it may come before or after the
/// command words (`--request-id r turn hi`, `resume --data d`); [`parse`] then refuses a flag
/// on a command it does not apply to, and checks what clap cannot.
#[derive(Parser, Debug)]
#[command(
    name = "pidroid-cli",
    about = "Headless PiDroid agent, and the terminal stand-in for the trusted UI",
    disable_help_subcommand = true
)]
struct Cli {
    /// The data directory (required).
    #[arg(long, global = true, value_name = "DIR", overrides_with = "data")]
    data: Option<PathBuf>,
    /// Send requests for every built-in provider origin to this origin (test-hooks builds only).
    #[arg(
        long,
        global = true,
        value_name = "URL",
        overrides_with = "origin_rewrite"
    )]
    origin_rewrite: Option<String>,
    /// `turn`: the request ID that makes the turn idempotent (default: a fresh one).
    #[arg(long, global = true, value_name = "ID")]
    request_id: Option<String>,
    /// `restore`: replace the data after checking the archive.
    #[arg(long, global = true, overrides_with = "yes")]
    yes: bool,
    /// `approvals answer` (once|conversation|1h|always, default once), `grants set` (always
    /// only).
    #[arg(long, global = true)]
    scope: Option<String>,
    /// `grants set`: the grant covers its path only, not what is below it.
    #[arg(long, global = true, overrides_with = "exact")]
    exact: bool,
    /// `secrets set`: the pi-ai API whose header carries the secret.
    #[arg(long, global = true, value_name = "API")]
    preset: Option<String>,
    /// `secrets set`: the origin the secret is bound to.
    #[arg(long, global = true, value_name = "O")]
    origin: Option<String>,
    /// `audit`: how many rows (default 50).
    #[arg(long, global = true, value_name = "N")]
    limit: Option<usize>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Run a turn with this user text.
    Turn {
        #[arg(allow_hyphen_values = true)]
        text: String,
    },
    /// Deliver answered approvals and run until idle.
    Resume,
    /// Print today's model budget.
    Budget,
    /// Print Durable's spend for today.
    Usage,
    /// Write an encrypted archive of the data directory.
    Export { file: PathBuf },
    /// Check an archive, and with --yes replace the data with it.
    Restore { file: PathBuf },
    /// Pending approvals.
    Approvals {
        #[command(subcommand)]
        command: ApprovalsCmd,
    },
    /// Grants.
    Grants {
        #[command(subcommand)]
        command: GrantsCmd,
    },
    /// Secret bindings.
    Secrets {
        #[command(subcommand)]
        command: SecretsCmd,
    },
    /// Model providers.
    Providers {
        #[command(subcommand)]
        command: ProvidersCmd,
    },
    /// The newest audit rows.
    Audit,
    /// The undismissed Inbox notices.
    Notices,
}

#[derive(Subcommand, Debug)]
enum ApprovalsCmd {
    List,
    /// Answer approval <id>.
    Answer {
        id: String,
        decision: Decision,
    },
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum Decision {
    Allow,
    Deny,
}

#[derive(Subcommand, Debug)]
enum GrantsCmd {
    List,
    /// Set a grant.
    Set {
        /// read, write or call.
        verb: String,
        /// A resource path, e.g. /fs/files/proj or /net/https/com.example/.
        path: String,
        /// allow, ask or deny.
        mode: String,
    },
    Revoke {
        #[arg(allow_hyphen_values = true)]
        id: i64,
    },
}

#[derive(Subcommand, Debug)]
enum SecretsCmd {
    List,
    /// Bind the secret <name> (value read from stdin).
    Set {
        name: String,
    },
    Remove {
        name: String,
    },
}

#[derive(Subcommand, Debug)]
enum ProvidersCmd {
    /// Store built-in provider <id>'s API key (read from stdin).
    SetKey { id: String },
}

/// Why the command line was refused: clap's own error (it prints itself, with usage), or a
/// check made after parsing.
enum ParseError {
    Clap(clap::Error),
    Invalid(String),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Clap(e) => write!(f, "{e}"),
            Self::Invalid(e) => f.write_str(e),
        }
    }
}

#[cfg(test)]
fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    parse_cli(args).map_err(|e| e.to_string())
}

fn parse_cli(args: impl IntoIterator<Item = String>) -> Result<Args, ParseError> {
    let argv = std::iter::once("pidroid-cli".to_string()).chain(args);
    let cli = Cli::try_parse_from(argv).map_err(ParseError::Clap)?;
    from_cli(cli).map_err(ParseError::Invalid)
}

/// The checks clap does not make: `--data` given, each flag on a command it applies to, and the
/// values of the command's flags.
fn from_cli(mut cli: Cli) -> Result<Args, String> {
    let data = cli.data.take().ok_or("--data is required")?;
    let name = match &cli.command {
        Cmd::Turn { .. } => "turn",
        Cmd::Resume => "resume",
        Cmd::Budget => "budget",
        Cmd::Usage => "usage",
        Cmd::Export { .. } => "export",
        Cmd::Restore { .. } => "restore",
        Cmd::Approvals { command } => match command {
            ApprovalsCmd::List => "approvals list",
            ApprovalsCmd::Answer { .. } => "approvals answer",
        },
        Cmd::Grants { command } => match command {
            GrantsCmd::List => "grants list",
            GrantsCmd::Set { .. } => "grants set",
            GrantsCmd::Revoke { .. } => "grants revoke",
        },
        Cmd::Secrets { command } => match command {
            SecretsCmd::List => "secrets list",
            SecretsCmd::Set { .. } => "secrets set",
            SecretsCmd::Remove { .. } => "secrets remove",
        },
        Cmd::Providers { command } => match command {
            ProvidersCmd::SetKey { .. } => "providers set-key",
        },
        Cmd::Audit => "audit",
        Cmd::Notices => "notices",
    };
    if cli.yes && name != "restore" {
        return Err("--yes applies to restore only".into());
    }
    if cli.exact && name != "grants set" {
        return Err("--exact applies to grants set only".into());
    }
    let given = [
        ("--request-id", cli.request_id.is_some(), &["turn"][..]),
        (
            "--scope",
            cli.scope.is_some(),
            &["approvals answer", "grants set"],
        ),
        ("--preset", cli.preset.is_some(), &["secrets set"]),
        ("--origin", cli.origin.is_some(), &["secrets set"]),
        ("--limit", cli.limit.is_some(), &["audit"]),
    ];
    if let Some((flag, ..)) = given
        .iter()
        .find(|(_, set, commands)| *set && !commands.contains(&name))
    {
        return Err(format!("{flag} does not apply to `{name}`"));
    }
    let command = match cli.command {
        Cmd::Turn { text } => Command::Turn {
            text,
            request_id: cli.request_id.unwrap_or_else(default_request_id),
        },
        Cmd::Resume => Command::Resume,
        Cmd::Budget => Command::Budget,
        Cmd::Usage => Command::Usage,
        Cmd::Export { file } => Command::Export { file },
        Cmd::Restore { file } => Command::Restore { file, yes: cli.yes },
        Cmd::Approvals { command } => match command {
            ApprovalsCmd::List => Command::ApprovalsList,
            ApprovalsCmd::Answer { id, decision } => {
                let scope = match cli.scope {
                    Some(s) => parse_scope(&s)?,
                    None => GrantScope::Once,
                };
                let answer = match decision {
                    Decision::Allow => ApprovalAnswer::Allow(scope),
                    Decision::Deny => ApprovalAnswer::Deny(scope),
                };
                Command::ApprovalsAnswer { id, answer }
            }
        },
        Cmd::Grants { command } => match command {
            GrantsCmd::List => Command::GrantsList,
            GrantsCmd::Set { verb, path, mode } => {
                Command::GrantsSet(grant_spec(&verb, &path, &mode, cli.exact, cli.scope)?)
            }
            GrantsCmd::Revoke { id } => Command::GrantsRevoke { id },
        },
        Cmd::Secrets { command } => match command {
            SecretsCmd::List => Command::SecretsList,
            SecretsCmd::Set { name } => {
                if is_provider_secret(&name) {
                    return Err("use 'providers set-key <id>' for a provider key".into());
                }
                let api = cli.preset.ok_or("secrets set needs --preset <api>")?;
                let preset = ApiPreset::from_api(&api).ok_or_else(|| {
                    format!(
                        "unknown preset {api:?} (anthropic-messages, openai-completions, \
                         openai-responses, mistral-conversations or google-generative-ai)"
                    )
                })?;
                Command::SecretsSet {
                    name,
                    preset,
                    origin: cli.origin.ok_or("secrets set needs --origin <origin>")?,
                }
            }
            SecretsCmd::Remove { name } => Command::SecretsRemove { name },
        },
        Cmd::Providers { command } => match command {
            ProvidersCmd::SetKey { id } => Command::ProvidersSetKey { id },
        },
        Cmd::Audit => Command::Audit {
            limit: cli.limit.unwrap_or(DEFAULT_AUDIT_LIMIT),
        },
        Cmd::Notices => Command::Notices,
    };
    Ok(Args {
        data,
        origin_rewrite: cli.origin_rewrite,
        command,
    })
}

fn parse_scope(s: &str) -> Result<GrantScope, String> {
    [
        GrantScope::Once,
        GrantScope::Conversation,
        GrantScope::OneHour,
        GrantScope::Always,
    ]
    .into_iter()
    .find(|g| g.as_str() == s)
    .ok_or_else(|| format!("scope must be once, conversation, 1h or always, not {s:?}"))
}

/// `grants set <verb> <path> <mode> [--exact] [--scope]`, checked as far as can be offline;
/// [`pidroid_core::broker::GrantAdmin::set`] checks the rest (family roots, defaults, device
/// sources).
fn grant_spec(
    verb: &str,
    path: &str,
    mode: &str,
    exact: bool,
    scope: Option<String>,
) -> Result<GrantSpec, String> {
    let verb = Verb::parse(verb)
        .ok_or_else(|| format!("verb must be read, write or call, not {verb:?}"))?;
    let path = path::parse(path).map_err(|e| e.to_string())?;
    let mode = match mode {
        "allow" => Mode::Allow,
        "ask" => Mode::Ask,
        "deny" => Mode::Deny,
        m => return Err(format!("mode must be allow, ask or deny, not {m:?}")),
    };
    let scope = match scope.as_deref() {
        None => GrantScope::Always,
        Some("once" | "conversation" | "1h") => {
            return Err(
                "grants set takes --scope always: a once lease, a conversation grant or a 1h \
                 grant comes only from `approvals answer <id> allow --scope once|conversation|1h`"
                    .into(),
            )
        }
        Some(s) => parse_scope(s)?,
    };
    Ok(GrantSpec {
        verb,
        path,
        matching: if exact { Match::Exact } else { Match::Prefix },
        kind: GrantKind::Plain,
        mode,
        scope,
        conversation: None,
        label: None,
    })
}

/// A fresh request ID per invocation; pass `--request-id` to make a turn idempotent.
fn default_request_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("cli-{nanos}")
}

/// The data directory, locked, and its policy store.
fn open_policy(data: PathBuf) -> Result<(Arc<DataDir>, Arc<PolicyStore>), String> {
    let dir = Arc::new(DataDir::open(data).map_err(|e| format!("data directory: {e}"))?);
    let policy = PolicyStore::in_data_dir(dir.clone()).map_err(|e| format!("policy: {e}"))?;
    Ok((dir, policy))
}

/// Prints today's model budget, read from `policy.db` under the data directory's lock.
fn budget(data: PathBuf) -> Result<(), String> {
    let (_dir, policy) = open_policy(data)?;
    let s = ModelBudget::new(policy, Arc::new(SystemClock)).status();
    println!(
        "{}",
        json!({
            "day": s.day,
            "requests": s.requests,
            "bytes": s.bytes,
            "limits": s.limits,
        })
    );
    Ok(())
}

/// The passphrase from [`PASSPHRASE_ENV`], or else the first line of stdin: prompted for
/// without echo when stdin is a terminal.
fn passphrase() -> Result<String, String> {
    let pass = match std::env::var(PASSPHRASE_ENV) {
        Ok(p) => p,
        Err(_) if std::io::stdin().is_terminal() => rpassword::prompt_password("Passphrase: ")
            .map_err(|e| format!("reading the passphrase: {e}"))?,
        Err(_) => {
            let mut line = String::new();
            std::io::stdin()
                .read_line(&mut line)
                .map_err(|e| format!("reading the passphrase: {e}"))?;
            line.trim_end_matches(['\n', '\r']).to_string()
        }
    };
    if pass.is_empty() {
        return Err(format!(
            "empty passphrase (set {PASSPHRASE_ENV} or pass it on stdin)"
        ));
    }
    Ok(pass)
}

fn restore_json(s: &RestoreSummary) -> serde_json::Value {
    let grants: Vec<_> = s
        .grants_restored
        .iter()
        .map(|g| {
            json!({
                "verb": g.verb.as_str(),
                "path": g.path.to_string(),
                "match": g.match_text(),
                "mode": mode_str(g.mode),
                "scope": g.scope.as_str(),
            })
        })
        .collect();
    json!({ "databases": s.databases, "files": s.files, "grants": grants, "digest": s.digest })
}

/// `export` and `restore`, offline under the data directory's lock.
fn archive_command(data: PathBuf, command: Command) -> Result<(), String> {
    match command {
        Command::Export { file } => {
            let s = export::export_dir(&data, &file, &passphrase()?)
                .map_err(|e| format!("export: {e}"))?;
            println!(
                "{}",
                json!({ "databases": s.databases, "files": s.files, "bytes": s.bytes })
            );
            Ok(())
        }
        Command::Restore { file, yes: false } => {
            let s = export::inspect_archive(&file, &passphrase()?)
                .map_err(|e| format!("restore: {e}"))?;
            println!("{}", restore_json(&s));
            Err(format!(
                "restore replaces all data in {} (keeping keys/); run again with --yes to \
                 confirm",
                data.display()
            ))
        }
        Command::Restore { file, yes: true } => {
            // `--yes` confirms the archive as it is now: inspect it, then restore exactly
            // those bytes (a change in between fails `ArchiveChanged`).
            let passphrase = passphrase()?;
            let digest = export::inspect_archive(&file, &passphrase)
                .map_err(|e| format!("restore: {e}"))?
                .digest;
            let s = export::restore(&data, &file, &passphrase, RestoreConfirm::Digest(digest))
                .map_err(|e| format!("restore: {e}"))?;
            println!("{}", restore_json(&s));
            Ok(())
        }
        _ => unreachable!("not an archive command"),
    }
}

fn mode_str(m: Mode) -> &'static str {
    match m {
        Mode::Allow => "allow",
        Mode::Ask => "ask",
        Mode::Deny => "deny",
    }
}

fn approval_json(p: &PendingApproval) -> Value {
    json!({
        "id": p.id.0,
        "tool": p.tool,
        "verb": p.request.verb().as_str(),
        "path": p.request.path().to_string(),
        "args": p.request.args(),
        "description": p.description,
        "agentSays": p.agent_says,
    })
}

fn grant_json(g: &Grant) -> Value {
    json!({
        "id": g.id,
        "verb": g.verb.as_str(),
        "path": g.path.to_string(),
        "match": g.match_text(),
        "argsPin": g.args_pin,
        "mode": mode_str(g.mode),
        "scope": g.scope.as_str(),
        "conversation": g.conversation,
        "label": g.label,
        "createdMs": g.created_ms,
        "expiresMs": g.expires_ms,
        "consumed": g.consumed,
        "approval": g.approval.as_ref().map(|a| &a.0),
    })
}

/// A broker over `policy` for the offline commands. Its provider list (the providers whose
/// `model:<id>` is allowed) is empty: an agent's is the built-ins with a key stored, read with
/// the secrets, and nothing offline checks a model call.
fn offline_broker(policy: Arc<PolicyStore>) -> Arc<Broker> {
    let defaults = Defaults::default();
    Broker::new(policy, defaults, Arc::new(SystemClock))
}

/// The secret value: a prompt without echo when stdin is a terminal, else stdin with one
/// trailing newline dropped. Never from the command line.
fn secret_value() -> Result<String, String> {
    let value = if std::io::stdin().is_terminal() {
        rpassword::prompt_password("Secret value: ")
            .map_err(|e| format!("reading the secret value: {e}"))?
    } else {
        let mut value = String::new();
        std::io::stdin()
            .read_to_string(&mut value)
            .map_err(|e| format!("reading the secret value from stdin: {e}"))?;
        value
    };
    let value = value
        .strip_suffix('\n')
        .map(|v| v.strip_suffix('\r').unwrap_or(v))
        .unwrap_or(&value);
    if value.is_empty() {
        return Err("empty secret value (pass it on stdin)".into());
    }
    Ok(value.to_string())
}

/// The trusted-UI commands: offline, under the data directory's lock, without the runtime.
async fn offline_command(data: PathBuf, command: Command) -> Result<(), String> {
    let (dir, policy) = open_policy(data)?;
    match command {
        Command::ApprovalsList => {
            let channel = ApprovalChannel::offline(offline_broker(policy));
            for p in channel.pending().map_err(|e| format!("approvals: {e}"))? {
                println!("{}", approval_json(&p));
            }
        }
        Command::ApprovalsAnswer { id, answer } => {
            ApprovalChannel::offline(offline_broker(policy))
                .answer(&ApprovalId(id), answer)
                .await
                .map_err(|e| format!("approvals answer: {e}"))?;
        }
        Command::GrantsList => {
            let grants = offline_broker(policy).admin().list();
            for g in grants.map_err(|e| format!("grants: {e}"))? {
                println!("{}", grant_json(&g));
            }
        }
        Command::GrantsSet(spec) => {
            let id = offline_broker(policy)
                .admin()
                .set(spec)
                .map_err(|e| format!("grants set: {e}"))?;
            println!("{}", json!({ "id": id }));
        }
        Command::GrantsRevoke { id } => {
            offline_broker(policy)
                .admin()
                .revoke(id)
                .map_err(|e| format!("grants revoke: {e}"))?;
        }
        Command::SecretsList | Command::SecretsSet { .. } | Command::SecretsRemove { .. } => {
            let cipher = FileKeyCipher::open_or_create(&dir.keys_dir(), &PlainKey)
                .map_err(|e| format!("key file: {e}"))?;
            let store = SecretStore::open(dir.secrets_file(), Arc::new(cipher), policy);
            match command {
                Command::SecretsList => {
                    for (b, state) in store.list().map_err(|e| format!("secrets: {e}"))? {
                        println!("{}", secret_json(&b, state.kind));
                    }
                }
                Command::SecretsSet {
                    name,
                    preset,
                    origin,
                } => {
                    let value = secret_value()?;
                    store
                        .set(preset.binding(&name, vec![origin]), &value)
                        .map_err(|e| format!("secrets set: {e}"))?;
                }
                Command::SecretsRemove { name } => store
                    .remove(&name)
                    .map_err(|e| format!("secrets remove: {e}"))?,
                _ => unreachable!("a secrets command"),
            }
        }
        Command::Audit { limit } => {
            for r in policy
                .audit_tail(limit)
                .map_err(|e| format!("audit: {e}"))?
            {
                println!(
                    "{}",
                    json!({
                        "id": r.id,
                        "atMs": r.at_ms,
                        "ext": r.ext,
                        "kind": r.kind,
                        "detail": r.detail,
                    })
                );
            }
        }
        Command::Notices => {
            for n in policy.notices().map_err(|e| format!("notices: {e}"))? {
                println!(
                    "{}",
                    json!({
                        "id": n.id,
                        "atMs": n.at_ms,
                        "kind": n.kind.as_str(),
                        "detail": n.detail,
                    })
                );
            }
        }
        _ => unreachable!("not an offline command"),
    }
    Ok(())
}

/// `secrets list`'s line for binding `b` of a `kind` credential.
fn secret_json(b: &pidroid_core::egress::SecretBinding, kind: CredentialKind) -> Value {
    let mut v = json!(b);
    v["kind"] = json!(kind);
    v
}

/// `providers set-key <id>`: stores built-in `id`'s key, read as `secrets set` reads a value,
/// under the data directory's lock.
fn providers_set_key(data: PathBuf, id: &str) -> Result<(), String> {
    if builtin(id).is_none() {
        return Err(format!("unknown provider {id}"));
    }
    let value = secret_value()?;
    let cipher = FileKeyCipher::open_or_create(&data.join("keys"), &PlainKey)
        .map_err(|e| format!("key file: {e}"))?;
    store_provider_key(&data, Arc::new(cipher), id, &value)
        .map_err(|e| format!("providers set-key: {e}"))
}

/// Runs the command; `Ok(true)` when the work parked on approvals.
async fn run(args: Args) -> Result<bool, String> {
    match args.command {
        Command::Budget => return budget(args.data).map(|()| false),
        Command::ProvidersSetKey { id } => {
            return providers_set_key(args.data, &id).map(|()| false)
        }
        c @ (Command::Export { .. } | Command::Restore { .. }) => {
            return archive_command(args.data, c).map(|()| false)
        }
        Command::Turn { .. } | Command::Resume | Command::Usage => {}
        c => return offline_command(args.data, c).await.map(|()| false),
    }
    let cipher = FileKeyCipher::open_or_create(&args.data.join("keys"), &PlainKey)
        .map_err(|e| format!("key file: {e}"))?;
    // Its default runtime factory: a `pidroid-runtime` child beside this binary.
    let mut cfg = AgentConfig::new(args.data, Arc::new(cipher));
    // An env name shared by more than one row (both Moonshot rows read MOONSHOT_API_KEY) does
    // not say which provider the key is for, so it is imported for none of them.
    let envs: Vec<&str> = BUILTINS
        .iter()
        .filter_map(|r| r.api_key().map(|m| m.env))
        .collect();
    for row in BUILTINS {
        let Some(env) = row.api_key().map(|m| m.env) else {
            continue;
        };
        if envs.iter().filter(|e| **e == env).count() > 1 {
            continue;
        }
        let key = std::env::var(env).unwrap_or_default();
        if !key.is_empty() {
            store_provider_key(&cfg.data_dir, cfg.cipher.clone(), row.id, &key)
                .map_err(|e| format!("storing {env}: {e}"))?;
        }
    }
    // Fast retries only when talking to a test server.
    cfg.retry_base_delay_ms = args.origin_rewrite.is_some().then_some(100);
    if let Some(to) = args.origin_rewrite {
        cfg.origin_rewrites = builtin_origins()
            .map(|o| (o.to_string(), to.clone()))
            .collect();
    }
    let agent = Agent::start(cfg).await.map_err(|e| format!("start: {e}"))?;
    // Every path closes the agent; the command's own error wins over a close error.
    let res = drive(&agent, &args.command).await;
    let closed = agent.close().await.map_err(|e| format!("close: {e}"));
    res.and_then(|parked| closed.map(|()| parked))
}

/// Runs an agent command and prints its output; `Ok(true)` when the work parked.
async fn drive(agent: &Agent, command: &Command) -> Result<bool, String> {
    if matches!(command, Command::Turn { .. } | Command::Resume)
        && agent
            .registry()
            .map_err(|e| format!("providers: {e}"))?
            .usable()
            .is_empty()
    {
        return Err("no model provider has a key stored".into());
    }
    let parked = match command {
        Command::Turn { text, request_id } => {
            let outcome = agent
                .submit(text, request_id, None)
                .await
                .map_err(|e| format!("turn: {e}"))?;
            outcome == SubmitOutcome::Parked
        }
        Command::Resume => {
            let wake = agent.resume().await.map_err(|e| format!("resume: {e}"))?;
            let pending = agent.approvals().pending();
            // A run waiting only on a card reports inactive (plan 2c Task 7): parked too.
            (wake.active || wake.waiting_on_user)
                && !pending.map_err(|e| format!("approvals: {e}"))?.is_empty()
        }
        Command::Usage => {
            let usage = agent.usage().await.map_err(|e| format!("usage: {e}"))?;
            let day = local_day(&SystemClock);
            println!("{}", json!({ "day": day, "usage": usage }));
            return Ok(false);
        }
        _ => unreachable!("handled without an agent"),
    };
    let transcript = agent
        .transcript()
        .await
        .map_err(|e| format!("transcript: {e}"))?;
    for (role, text) in transcript {
        println!("{}", json!({ "role": role, "text": text }));
    }
    if parked {
        // The work waits on approvals (or a later sleep): answer them, then `resume`.
        println!("{}", json!({ "status": "parked" }));
        let pending = agent
            .approvals()
            .pending()
            .map_err(|e| format!("approvals: {e}"))?;
        eprintln!(
            "pidroid-cli: parked on {} pending approval(s); answer with `approvals answer <id> \
             allow|deny`, then `resume`",
            pending.len()
        );
        for p in &pending {
            eprintln!("{}", approval_json(p));
        }
    }
    Ok(parked)
}

fn main() -> ExitCode {
    let args = match parse_cli(std::env::args().skip(1)) {
        Ok(a) => a,
        // Help goes to stdout with exit 0; a usage error to stderr with exit 2.
        Err(ParseError::Clap(e)) => e.exit(),
        Err(ParseError::Invalid(e)) => {
            eprintln!("pidroid-cli: {e}\n\n{}", Cli::command().render_usage());
            return ExitCode::from(2);
        }
    };
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("pidroid-cli: tokio runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match rt.block_on(run(args)) {
        Ok(false) => ExitCode::SUCCESS,
        Ok(true) => ExitCode::from(EXIT_PARKED),
        Err(e) => {
            eprintln!("pidroid-cli: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Result<Args, String> {
        parse(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_turn_and_resume() {
        let a = p(&[
            "--data",
            "d",
            "--origin-rewrite",
            "http://x",
            "--request-id",
            "r1",
            "turn",
            "hi",
        ])
        .unwrap();
        assert_eq!(
            a,
            Args {
                data: "d".into(),
                origin_rewrite: Some("http://x".into()),
                command: Command::Turn {
                    text: "hi".into(),
                    request_id: "r1".into()
                },
            }
        );
        let a = p(&["resume", "--data", "d"]).unwrap();
        assert_eq!(a.command, Command::Resume);
        assert_eq!(a.origin_rewrite, None);
        assert_eq!(
            p(&["--data", "d", "budget"]).unwrap().command,
            Command::Budget
        );
        assert_eq!(
            p(&["--data", "d", "usage"]).unwrap().command,
            Command::Usage
        );
    }

    #[test]
    fn rejects_bad_args() {
        assert!(p(&["turn", "hi"]).is_err(), "missing --data");
        assert!(p(&["--data", "d"]).is_err(), "missing command");
        assert!(p(&["--data", "d", "turn"]).is_err(), "missing text");
        assert!(p(&["--data", "d", "--bogus", "turn", "x"]).is_err());
        assert!(p(&["--data"]).is_err());
        assert!(p(&["--data", "d", "--request-id", "r", "resume"]).is_err());
        assert!(p(&["--data", "d", "--request-id", "r", "budget"]).is_err());
        assert!(p(&["--data", "d", "budget", "x"]).is_err());
        assert!(p(&["--data", "d", "--yes", "export", "f"]).is_err());
        assert!(p(&["--data", "d", "export"]).is_err());
        assert!(p(&["--data", "d", "--request-id", "r", "restore", "f"]).is_err());
    }

    #[test]
    fn parse_new_commands() {
        use pidroid_core::broker::GrantKind;
        use pidroid_core::broker::{GrantScope, GrantSpec};
        let cmd = |v: &[&str]| {
            let mut all = vec!["--data", "d"];
            all.extend(v);
            p(&all).map(|a| a.command)
        };
        let spec = |verb, p: &str, matching, mode, scope| GrantSpec {
            verb,
            path: path::parse(p).unwrap(),
            matching,
            kind: GrantKind::Plain,
            mode,
            scope,
            conversation: None,
            label: None,
        };
        let ok: Vec<(&[&str], Command)> = vec![
            (
                &["--request-id", "r", "turn", "hi"],
                Command::Turn {
                    text: "hi".into(),
                    request_id: "r".into(),
                },
            ),
            (&["resume"], Command::Resume),
            (&["approvals", "list"], Command::ApprovalsList),
            (
                &["approvals", "answer", "apr_1", "allow"],
                Command::ApprovalsAnswer {
                    id: "apr_1".into(),
                    answer: ApprovalAnswer::Allow(GrantScope::Once),
                },
            ),
            (
                &["approvals", "answer", "apr_1", "deny", "--scope", "always"],
                Command::ApprovalsAnswer {
                    id: "apr_1".into(),
                    answer: ApprovalAnswer::Deny(GrantScope::Always),
                },
            ),
            (
                &["approvals", "answer", "apr_1", "allow", "--scope", "1h"],
                Command::ApprovalsAnswer {
                    id: "apr_1".into(),
                    answer: ApprovalAnswer::Allow(GrantScope::OneHour),
                },
            ),
            (
                &[
                    "approvals",
                    "answer",
                    "apr_1",
                    "allow",
                    "--scope",
                    "conversation",
                ],
                Command::ApprovalsAnswer {
                    id: "apr_1".into(),
                    answer: ApprovalAnswer::Allow(GrantScope::Conversation),
                },
            ),
            (&["grants", "list"], Command::GrantsList),
            (
                &["grants", "set", "write", "/fs/files/b", "allow"],
                Command::GrantsSet(spec(
                    Verb::Write,
                    "/fs/files/b",
                    Match::Prefix,
                    Mode::Allow,
                    GrantScope::Always,
                )),
            ),
            (
                &[
                    "grants",
                    "set",
                    "read",
                    "/fs/files/b.md",
                    "allow",
                    "--exact",
                    "--scope",
                    "always",
                ],
                Command::GrantsSet(spec(
                    Verb::Read,
                    "/fs/files/b.md",
                    Match::Exact,
                    Mode::Allow,
                    GrantScope::Always,
                )),
            ),
            (
                &[
                    "grants",
                    "set",
                    "write",
                    "/fs/files",
                    "ask",
                    "--scope",
                    "always",
                ],
                Command::GrantsSet(spec(
                    Verb::Write,
                    "/fs/files",
                    Match::Prefix,
                    Mode::Ask,
                    GrantScope::Always,
                )),
            ),
            (
                &["grants", "set", "read", "/net/https/example.a/", "deny"],
                Command::GrantsSet(spec(
                    Verb::Read,
                    "/net/https/example.a/",
                    Match::Prefix,
                    Mode::Deny,
                    GrantScope::Always,
                )),
            ),
            (&["grants", "revoke", "7"], Command::GrantsRevoke { id: 7 }),
            (&["secrets", "list"], Command::SecretsList),
            (
                &[
                    "secrets",
                    "set",
                    "k",
                    "--preset",
                    "anthropic-messages",
                    "--origin",
                    "https://a.example",
                ],
                Command::SecretsSet {
                    name: "k".into(),
                    preset: ApiPreset::AnthropicMessages,
                    origin: "https://a.example".into(),
                },
            ),
            (
                &[
                    "secrets",
                    "set",
                    "k",
                    "--preset",
                    "openai-completions",
                    "--origin",
                    "https://a.example",
                ],
                Command::SecretsSet {
                    name: "k".into(),
                    preset: ApiPreset::OpenAiCompletions,
                    origin: "https://a.example".into(),
                },
            ),
            (
                &["secrets", "remove", "k"],
                Command::SecretsRemove { name: "k".into() },
            ),
            (
                &["audit"],
                Command::Audit {
                    limit: DEFAULT_AUDIT_LIMIT,
                },
            ),
            (&["audit", "--limit", "5"], Command::Audit { limit: 5 }),
            (&["notices"], Command::Notices),
        ];
        for (args, want) in ok {
            assert_eq!(cmd(args), Ok(want), "{args:?}");
        }
        let bad: &[&[&str]] = &[
            &["approvals", "answer", "x", "maybe"],
            &["approvals", "answer", "x"],
            &["approvals", "answer", "x", "allow", "--scope", "forever"],
            &["approvals", "list", "--scope", "1h"],
            &[
                "grants",
                "set",
                "read",
                "/fs/files",
                "allow",
                "--scope",
                "1h",
            ],
            &["approvals"],
            &["grants", "set", "read", "/core/grants", "allow"],
            &["grants", "set", "read", "/fs/files/a/../b", "allow"],
            &["grants", "set", "write", "/fs/files/", "allow"],
            &["grants", "set", "write", "fs:/files:write", "allow"],
            &["grants", "set", "change", "/fs/files", "allow"],
            &[
                "grants",
                "set",
                "write",
                "/fs/files",
                "allow",
                "--scope",
                "once",
            ],
            &[
                "grants",
                "set",
                "write",
                "/fs/files",
                "allow",
                "--scope",
                "conversation",
            ],
            &["grants", "set", "write", "/fs/files", "maybe"],
            &["grants", "set", "write", "/fs/files"],
            &["approvals", "list", "--exact"],
            &["grants", "revoke", "x"],
            &["secrets", "set", "k", "--origin", "https://a.example"],
            &["secrets", "set", "k", "--preset", "anthropic-messages"],
            &[
                "secrets",
                "set",
                "k",
                "--preset",
                "nope",
                "--origin",
                "https://a.example",
            ],
            &[
                "secrets",
                "set",
                "k",
                "v",
                "--preset",
                "anthropic-messages",
                "--origin",
                "https://a.example",
            ],
            &["secrets", "remove"],
            &["audit", "--limit", "x"],
            &["notices", "--limit", "3"],
            &["--request-id", "r", "approvals", "list"],
            &["--exact", "resume"],
        ];
        for args in bad {
            assert!(cmd(args).is_err(), "{args:?} parsed");
        }
        let e = cmd(&["grants", "set", "read", "/core/grants", "allow"]).unwrap_err();
        assert!(e.contains("invalid path"), "{e}");
        let e = cmd(&[
            "grants",
            "set",
            "write",
            "/fs/files",
            "allow",
            "--scope",
            "once",
        ])
        .unwrap_err();
        assert!(e.contains("approvals answer"), "{e}");
    }

    #[test]
    fn parses_export_and_restore() {
        assert_eq!(
            p(&["--data", "d", "export", "f.age"]).unwrap().command,
            Command::Export {
                file: "f.age".into()
            }
        );
        assert_eq!(
            p(&["--data", "d", "restore", "f.age"]).unwrap().command,
            Command::Restore {
                file: "f.age".into(),
                yes: false
            }
        );
        assert_eq!(
            p(&["--data", "d", "restore", "f.age", "--yes"])
                .unwrap()
                .command,
            Command::Restore {
                file: "f.age".into(),
                yes: true
            }
        );
    }
}
