import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';

/// Everything the UI asks of the Rust core. The DTOs are frb's classes. [RustGateway] is the
/// real one; widget tests use a fake.
abstract interface class Gateway {
  /// The status now. Throws [UiError] (`not_running`, with the init failure's reason)
  /// while no core is attached.
  UiStatus statusNow();

  /// The status, then each change; fails like [statusNow] while no core is attached.
  Stream<UiStatus> status();

  /// The load of PiDroid's JavaScript, then each change: the first start on a phone builds it
  /// (the first-build screen shows the steps), later starts read it from a cache. Fails like
  /// [status] while no core is attached.
  Stream<UiJsBuildStatus> jsBuildStatus();

  /// Tries the load again after a failed one the status called retryable; the status after.
  /// Throws [UiError] (`not_running`).
  Future<UiStatus> retryJsBuild();

  /// The conversation shown (`UiConversation.conversationId` names it), then each change.
  Stream<UiConversation> conversation();

  /// The conversation list (pinned first, then the most recently updated), then each change.
  /// Titles are untrusted plain text: show them on one line, never as Markdown.
  Stream<List<UiConversationMeta>> conversations();

  /// Creates a conversation on [agent] (a pick; not stored as the default), else on the
  /// stored default, in [folder] (else one of its own), and opens it; returns its id. Throws
  /// [UiError] (`model_unavailable`: no default yet, its provider removed or without a key, or
  /// pi-ai no longer lists the model; the message is Rust's reason, and the user picks
  /// another. `invalid`: [folder] is not a folder a conversation may have, or not a folder).
  Future<String> newConversation({UiAgentChoice? agent, String? folder});

  /// Sets conversation [id]'s folder (its working directory) from its next request; returns
  /// it normalized. Throws [UiError] (`invalid`: the conversation is busy, or not a folder
  /// under `/workspace`, `/files` or a `/shared` tree, or not a folder; the message is Rust's,
  /// for the user).
  Future<String> setConversationFolder(String id, String folder);

  /// The folders offered for a conversation: its own (if it has one), `/workspace`, then
  /// the clones under `/files/repos`. The `/shared` trees come from [Host.folders].
  Future<List<String>> folderChoices(String conversationId);

  /// pi-ai's models of the usable providers, with their provider and thinking levels. Throws
  /// [UiError] (`not_running`).
  Future<List<UiModel>> models();

  /// Whether any provider is usable. Throws [UiError] (`not_running`).
  Future<bool> hasUsableProvider();

  /// Sets conversation [id]'s provider, model and thinking level from its next request (Rust
  /// clamps the level to the model's). Throws [UiError] (`invalid`: `unknown model <id>`, an
  /// unknown provider or level, no such conversation).
  Future<void> configureConversation(
    String id, {
    required String provider,
    required String modelId,
    required String thinkingLevel,
  });

  /// The provider, model and level new conversations start from (Settings), and whether the
  /// model is still listed; all empty when none is stored. Throws [UiError] (`not_running`).
  Future<UiAgentChoice> defaultAgent();

  /// Stores the default new conversations start from (Rust clamps the level); existing
  /// conversations keep theirs. Throws [UiError] as [configureConversation].
  Future<void> setDefaultAgent({
    required String provider,
    required String modelId,
    required String thinkingLevel,
  });

  /// Shows conversation [id]: the feed and the composer follow it. Throws [UiError]
  /// (`invalid`: not a listed conversation; `not_running`).
  Future<void> openConversation(String id);

  /// The listed conversations with a message holding every word of
  /// [query], each with an excerpt of the latest such message. A newer search ends an older one.
  Future<UiConversationSearch> searchConversations(String query);

  /// The other matches of a search's [query] in conversation [conversationId]: those older
  /// than entry [before], newest first, a page at a time. A newer search ends it.
  Future<UiConversationMatches> searchConversation(
    String query,
    String conversationId,
    String before,
  );

  /// Renames ([title]), pins ([pinned]) and/or archives ([archived]) conversation [id]. Throws [UiError] (`invalid`:
  /// not listed, or a title that is empty, over 200 bytes or not one plain line).
  Future<void> setConversationMeta(
    String id, {
    String? title,
    bool? pinned,
    bool? archived,
  });
  Stream<UiLive> live();
  Stream<UiInbox> inbox();
  Stream<List<UiSurface>> home();

  /// What conversation [conversationId] shows in each UI slot, then each change (at most one
  /// push per 250 ms). Works while the agent is closed. Throws [UiError] (`invalid`: not a
  /// conversation id).
  Stream<UiSlots> uiSlots(String conversationId);

  /// The transient messages of extension runs (a run's `ctx.ui.notify` text, or why it
  /// failed), for any conversation, as Rust sends them; none is stored or sent again.
  Stream<UiRunNotice> runNotices();

  /// The commands extensions registered, for the composer's `/` sheet, in extension load
  /// order: each one's [UiCommand.label] (`/review`; `/review:1` and `/review:2` when two
  /// extensions register `review`) and its untrusted description (show it inside `AgentContentFrame`). The list
  /// PiDroid last had, also while it is suspended. A change of it sends a [watchExtensions]
  /// event.
  Future<List<UiCommand>> commands();

  /// Runs command [id] (a [UiCommand.id]) in conversation [conversationId] with [args], the
  /// text typed after it, and returns once its run has started. Throws [UiError] (`invalid`:
  /// the command is no longer listed, or the conversation is unknown; `not_running`).
  Future<void> runCommand(String conversationId, String id, String args);
  Future<bool> loadEarlier();

  /// Loads a page of later entries, for a conversation shown at an earlier part
  /// ([UiConversation.hasLater]); false when nothing was added.
  Future<bool> loadLater();

  /// Shows the newest end of the conversation shown again.
  Future<void> showLatest();

  /// A piece of the whole text of the item keyed [key] of the conversation shown, from
  /// [offset] (0, or the piece's [UiEntryText.next]). Throws [UiError].
  Future<UiEntryText> entryText(String key, int offset);

  /// A piece of the whole text behind a cut value of waiting approval [id]'s card, from
  /// [offset] (0, or the piece's [UiEntryText.next]). [field] is `agent_says` or one of the
  /// card's field names. Throws [UiError].
  Future<UiEntryText> approvalText(String id, String field, int offset);

  /// Makes entry [entryId] of conversation [conversationId] (a [UiConversationHit.entryId])
  /// part of the conversation shown, loading the pages around it; false when it cannot be
  /// reached.
  Future<bool> showEntry(String conversationId, String entryId);

  /// Conversation [conversationId]'s composer draft as last stored, without attachments whose
  /// files are gone; null when it has none. Throws [UiError] (`invalid`: not a conversation).
  Future<UiDraft?> composerDraft(String conversationId);

  /// Stores [draft] as conversation [conversationId]'s, so it outlives the process; an empty
  /// one removes it.
  Future<void> saveComposerDraft(String conversationId, UiDraft draft);

  /// Submits [text] with [attachments] (paths [importAttachment] returned for [conversationId])
  /// to conversation [conversationId], the one on screen when Send was tapped, and
  /// waits until it is answered or parks. An empty id is refused (`invalid`), an unknown one
  /// too (`failed`). [UiSubmitStatus.failed]
  /// (with [UiSubmitResult.error]): the input was admitted, then its run failed, so there is
  /// nothing to send again. Throws [UiError] when nothing was admitted (`invalid`: an
  /// attachment is not in `/inbox`; `not_running`; `model_unavailable`:
  /// pi-ai no longer lists the conversation's model, so the user picks another).
  ///
  /// [skill] is a skill chosen in the composer (a [skills] row whose state is `on`): the turn
  /// starts with that skill's instructions and the transcript shows a `Skill: <name>` chip
  /// with the text. Throws `invalid` (`NotFound: no skill named <name> is on`) or `limit`
  /// (its `SKILL.md` is over 128 KiB) and admits nothing then.
  ///
  /// [template] is a prompt template chosen in the composer (a [promptTemplates] name, plan
  /// 2f): the runtime expands it with [text] as its arguments and sends the expansion as the
  /// user's message; the transcript shows a `Prompt: <name>` label. Throws `invalid`
  /// (`NotFound: no prompt named <name>`) or `limit`
  /// (`LimitExceeded: the prompt expands to <n> bytes; at most 262144`) and admits nothing then. [skill] and [template] may both be set.
  Future<UiSubmitResult> submit(
    String text, {
    required String conversationId,
    List<String> attachments = const [],
    String? skill,
    String? template,
  });

  /// The prompt templates in `/files/prompts`, by name, for the composer's `/` sheet (plan 2f).
  /// Names, descriptions and hints are untrusted text Rust capped and cleaned: show them inside
  /// `AgentContentFrame`. Throws [UiError] (`not_running` while PiDroid starts).
  Future<List<UiTemplate>> promptTemplates();

  /// Conversation [conversationId] as one Markdown file (plan 2f), staged by Rust in the
  /// cache's `export/` directory (emptied first) for `Host.copyToTarget` or `Host.shareFile`.
  /// [exportedAt] is the phone's local time, `yyyy-mm-dd hh:mm`. Throws [UiError]
  /// (`not_running` while PiDroid starts; `invalid`; `limit`: `LimitExceeded: the conversation
  /// is over 8 MiB as Markdown`).
  Future<UiExportFile> exportMarkdown(String conversationId, String exportedAt);

  /// Conversation [conversationId] as a bug report: a `.zip` of its stored rows as raw JSON
  /// Lines, with every saved key's value replaced by `[redacted]`, staged like
  /// [exportMarkdown]'s file for `Host.shareFile`, with the share subject Rust built from the
  /// title with saved keys redacted (never build it from the raw title). [exportedAt] as there; [versionName],
  /// [versionCode] and [platform] go in its manifest. Throws [UiError] (`not_running`,
  /// `invalid`, `limit`: over 64 MiB compressed).
  Future<UiBugReportFile> exportBugReport(
    String conversationId,
    String exportedAt, {
    required String versionName,
    required int versionCode,
    required String platform,
  });

  /// The build's and the phone's debug facts (Settings → Diagnostics; the bug report's
  /// manifest `build` holds the same). Nothing secret. Throws [UiError] while the core is not
  /// attached.
  UiDebugInfo debugInfo({
    required String versionName,
    required int versionCode,
    required String platform,
  });

  /// Whether this build runs the trusted process, so that a bug report holds its record.
  bool trustedProcessEnabled();

  /// The skills as Settings → Skills lists them (plan 2d): name, description, source and
  /// state. The composer's picker offers those whose state is `on`. Names and descriptions are
  /// untrusted plain text: never Markdown.
  Future<List<UiSkill>> skills();

  /// [skills], then each change (Settings → Skills).
  Stream<List<UiSkill>> watchSkills();

  /// Skills found but not listed (nested too deep, a folder name PiDroid cannot use, no
  /// description, past the discovery cap), each `<path>: <why>`, then each change. Untrusted
  /// plain text.
  Stream<List<String>> watchSkillProblems();

  /// Fetches the skill at a git URL and stages its review ([approveSkill] writes it): Settings
  /// → Skills → Add from git. A refusal is Rust's text.
  Future<UiSkillFetch> addSkillFromGit(String url, String ref, String folder);

  /// Fetches skill [key]'s recorded source again, at [ref] when given.
  Future<UiSkillFetch> updateSkillFromGit(String key, String? ref);

  /// Stages skill [key] (a [UiSkill.key] of yours, `user/<dir>`) as its files are now for the
  /// review screen. Throws [UiError] (`invalid`: no such skill, past a cap).
  Future<UiSkillReview> reviewSkill(String key);

  /// Reads the file the host staged at [path] (the document picker's) as a single skill
  /// (`.zip`/`.skill`, at most 8 MiB: [UiImport.skill], written by [approveSkill]) or a Pi
  /// package (`.tgz`/`.zip`, at most 16 MiB: [UiImport.package], written by
  /// [approvePackage]) and stages its review; nothing is written before then. The staged
  /// file is removed either way. Throws [UiError] (`invalid`: `Not a skill: <reason>`,
  /// `Not a skill or Pi package: <reason>`, or a package refusal).
  Future<UiImport> importSkill(String path);

  /// Import for package review [reviewId]: writes its skills (reviewed and on) and prompts
  /// one by one, never over one you have, and returns each item's result. Throws [UiError]
  /// (`invalid`: the review is no longer open).
  Future<List<UiImportResult>> approvePackage(String reviewId);

  /// Turn on for review [reviewId]: records exactly the reviewed files and turns the skill on
  /// (an imported skill's files are written first). Throws [UiError] (`invalid`: `Changed
  /// while reviewing; review again`).
  Future<void> approveSkill(String reviewId);

  /// Turns skill [key] on or off. Throws [UiError] (`invalid`: never reviewed).
  Future<void> setSkillOn(String key, bool on);

  /// Deletes skill [key] (`user/<dir>` only): its folder and its review record. Throws
  /// [UiError] (`invalid` for an extension's skill).
  Future<void> deleteSkill(String key);

  /// Sends a surface's action or renderer error to the agent as a turn in
  /// `message.conversationId` (null: the conversation shown), and waits until it is answered or
  /// parks; [UiSubmitStatus.dropped] when it became no turn (a repeat, an error past the cap, an
  /// error not from an inline surface of the conversation shown). `message.messageJson` is
  /// a2ui_core's `ActionMessage`/`ErrorMessage` `toJson()`. Throws [UiError] (`invalid`: over
  /// 16 KiB, not v1.0, not one action or one error, an action name over 128 bytes, a bad
  /// surface key; `not_running`; `model_unavailable` as [submit]).
  Future<UiSubmitResult> sendUiMessage(UiRendererMessage message);

  /// Moves the file Kotlin staged at [path] into `/inbox/<kind>/<conversationId>/…` under
  /// [name], sanitized by Rust ([kind]: `attachments`, the composer's picker; share-in is
  /// deferred to after v1); returns its VFS path for [submit]. The file belongs to conversation
  /// [conversationId] (the one shown): only a submission while it is shown takes it. Throws
  /// [UiError] (`invalid`: not a staged file, not a conversation); the staged file
  /// is then left for the host to delete.
  Future<String> importAttachment(
    String kind,
    String conversationId,
    String name,
    String path,
  );

  /// Every provider for Settings → Providers: the built-ins in table order, then the custom
  /// providers by name, each with its Rust-worded status. Never a key.
  Future<List<UiProvider>> providers();

  /// Stores [key] as [provider]'s API key (a built-in id, or `custom-<name>`); the core boots
  /// when it is not running. The key goes straight to Rust, which zeroizes it. Throws [UiError]
  /// (`invalid`: an unknown provider, a key over the rule).
  Future<UiStatus> setProviderKey(String provider, String key);

  /// Removes [provider]'s credential. Throws [UiError] (`invalid`: an unknown provider).
  Future<void> removeProviderCredential(String provider);

  /// Adds (`input.original` unset) or edits a custom provider and stores [key] when one is
  /// given (none or empty keeps the saved key). Throws [UiError] (`invalid` with the Copy
  /// table's save errors; `failed`: the provider is saved but the key could not be stored).
  Future<UiStatus> saveCustomProvider(
    UiCustomProviderInput input, {
    String? key,
  });

  /// Deletes custom provider [name] with its key. Throws [UiError] (`invalid`: no such one).
  Future<void> deleteCustomProvider(String name);

  /// Lists custom provider [name]'s models from its server (untrusted ids, checked in Rust).
  /// Throws [UiError] (`failed`: `Could not fetch models: <reason>`; `not_running`).
  Future<UiFetchedModels> fetchProviderModels(String name);

  /// Fetches extension provider [provider]'s model list again and returns once the agent has it.
  Future<void> refreshProviderModels(String provider);

  /// Adds models [ids] to custom provider [name]; returns how many. Throws [UiError]
  /// (`invalid`: past 200 models, a bad or duplicate id, an unknown provider).
  Future<int> addProviderModels(String name, List<String> ids);

  /// Starts signing in to built-in [provider] with its OAuth [method], ending any running
  /// sign-in; returns the authorize URL for the host to open (never log it). Throws [UiError]
  /// (`invalid`: an unknown provider or method; `failed`: `Sign-in failed: <reason>`).
  Future<UiSignIn> startSignIn(String provider, String method);

  /// Sign-in [id]'s state, then each change; the stream ends after a terminal state. Throws
  /// [UiError] (`invalid`) for an unknown or ended id.
  Stream<UiSignInState> watchSignIn(String id);

  /// The paste fallback: completes sign-in [id] with the address the browser ended on. Throws
  /// [UiError] (`failed`: `Sign-in failed: the pasted address is not this sign-in's`).
  Future<void> finishSignIn(String id, String callbackUrl);

  /// Cancels sign-in [id]; [noBrowser]: the host could not open the URL (Rust then words the
  /// failure). Nothing for an unknown or ended id.
  void cancelSignIn(String id, {bool noBrowser = false});

  /// Starts signing in to MCP server [server] (its auth kind is none or oauth), ending any
  /// running sign-in; returns the authorize URL for the host to open (never log it) and the
  /// sign-in service's host to confirm ([UiSignIn.authHost]). The session then runs as
  /// [startSignIn]'s: [watchSignIn], [finishSignIn] and [cancelSignIn] take its id. Throws
  /// [UiError] (`invalid`: an unknown server or one that does not sign in; `failed`:
  /// `Sign-in failed: <reason>`, or `Sign-in cancelled.` after [cancelMcpSignInStart]).
  Future<UiSignIn> startMcpSignIn(String server);

  /// Ends a [startMcpSignIn] still finding the sign-in service; it then throws
  /// `Sign-in cancelled.`. Nothing when no start is under way.
  void cancelMcpSignInStart();

  /// Signs out of MCP server [server]: deletes its sign-in and keeps it set to sign in. Throws
  /// [UiError] (`invalid`: an unknown server or one that does not sign in).
  Future<void> signOutMcpServer(String server);

  /// Pins a surface last on Home; returns its id. `input.surfaceKey` is the A2UI `surfaceId`
  /// it comes from (`pidroid:surface` data updates address it by this), and
  /// `input.conversationId` the conversation, when known. Throws [UiError] (`invalid`: not the
  /// catalog, a component its schema refuses, a bad key; `limit`; `not_running`).
  Future<String> pinSurface(UiSurfaceInput input);
  Future<void> unpinSurface(String id);

  /// The user's answer to what waits under [id] (trusted UI only): exactly one part of [answer] is set, that of the
  /// ask's kind. [AskAnswers] has a call for each kind.
  Future<void> answerAsk(String id, UiAnswer answer);

  /// Stops review [id] while it is being installed: nothing of it is installed and it waits again. Once the version is
  /// being placed it does nothing.
  Future<void> stopReview(String id);
  Future<void> dismissNotice(int id);

  /// Retries the conversation of `RunFailed` notice [id], then dismisses the notice. Throws
  /// [UiError] (`invalid`: another kind, a busy conversation, nothing to retry;
  /// `model_unavailable` as [submit], which keeps the notice).
  Future<void> retryNotice(int id);

  /// **Stop them** on `TasksBlocked` notice [id]: Rust aborts every task blocked on a
  /// turned-off extension, then dismisses the notice. Throws [UiError] (`invalid`: another kind).
  Future<void> stopBlockedTasks(int id);

  /// **Stop** while a turn or an extension run is live: Rust aborts the work of conversation
  /// [conversationId] and no other (its runs end and their dialogs go; spec §5.6), and
  /// discards the runtime if a turn has not ended within about 10 s. A running [submit] there
  /// then returns [UiSubmitStatus.stopped] (or, after a discard, throws). Idle: no-op.
  Future<void> stopTurn({required String conversationId});

  /// Withdraws waiting message [sendId] ([UiWaiting.id]); false when it has already been sent.
  Future<bool> takeBack(String conversationId, String sendId);

  /// The withdrawn messages of [conversationId] its draft does not hold yet, in send order.
  Future<List<UiReturnedSend>> returnedSends(String conversationId);

  /// Stores [draft], which now holds the returned messages [ids].
  Future<void> takeReturned(
    String conversationId,
    UiDraft draft,
    List<String> ids,
  );

  /// Retries conversation [conversationId]'s failed run (`UiLive.failure`) and waits until it
  /// is answered or parks. Throws [UiError] (`invalid`: busy, or nothing to retry;
  /// `model_unavailable` as [submit]).
  Future<void> retryConversation(String conversationId);
  Future<void> grantFromNotice(int id, UiScope scope);
  Future<List<UiGrant>> grants();

  /// Settings → Device access: each device source with an Android permission (its title, the
  /// permission's name and PiDroid's disclosure), from the release declarations.
  Future<List<UiDeviceSource>> deviceAccess();
  Future<void> revokeGrant(int id);

  /// Removes every "This conversation" grant of conversation thread [thread] (a grant's
  /// `conversation`, its root id): Settings' "Revoke all". Throws [UiError] (`invalid`) for an
  /// id that is not a conversation id.
  Future<void> revokeThreadGrants(String thread);

  /// The newest [limit] audit rows older than row [before] (all if null), newest first.
  Future<List<UiAudit>> activity({int? before, int limit = 200});
  Future<UiBudget> budget();
  Future<void> setBudgetLimits({int? requests, int? bytes});
  Future<List<UiSecret>> secrets();
  Future<void> removeSecret(String name);

  /// The secrets built-ins and extensions declare, each with its destinations and whether a value is saved (never
  /// the value).
  Future<List<UiDeclaredSecret>> declaredSecrets();

  /// Seals [value] as the declared secret [name]; [origins] are the destinations the page showed. Write-only: the
  /// core never returns it. Throws [UiError] (`invalid`) when nothing declares [name], the destinations have
  /// changed, or the value is empty, over-long or has characters a key cannot have.
  Future<void> setDeclaredSecret(
    String name,
    String value,
    List<String> origins,
  );

  /// The MCP servers for Settings → MCP servers (plan 2e). Name, URL and description are the
  /// user's; `state`, `error` and the tools are the runtime's and the server's (untrusted).
  Future<List<UiMcpServer>> mcpServers();

  /// [mcpServers], then each change.
  Stream<List<UiMcpServer>> watchMcpServers();

  /// Adds (`originalName` unset) or edits an MCP server. Throws [UiError] (`invalid`, with the
  /// text to show under the form).
  Future<void> saveMcpServer(UiMcpServerInput input);

  /// Adds (`originalName` unset) or edits the Anytype server, which has no URL or token. A
  /// change of `package` or `tier` drops the server's permissions and read-only opt-in. Throws
  /// [UiError] (`invalid`).
  Future<void> saveAnytypeServer(UiAnytypeServerInput input);

  /// Every installed version of PiDroid's own code, newest first, read from disk (it works with
  /// the agent stopped). Settings → PiDroid's own code.
  Future<List<UiJsGeneration>> jsGenerations();

  /// What version [id] of PiDroid's own code changes, read from disk. Throws [UiError]
  /// (`invalid`, with the text to show).
  Future<UiJsVersion> jsVersion(int id);

  /// Version [id]'s commits as a `git format-patch` file, staged like [exportMarkdown]'s for
  /// `Host.shareFile`. Throws [UiError] (`invalid`: it cannot be shared this way).
  Future<UiExportFile> exportJsPatch(int id);

  /// Runs version [id] of PiDroid's own code, or, with `null`, the original code only. Waits for
  /// PiDroid to be idle, then restarts it on that code. Throws [UiError] (`invalid`, with the
  /// text to show: the version is gone or was set aside).
  Future<void> setJsGeneration(int? id);

  /// Tries the set-aside version [id] again. Throws [UiError] when it does not work: the
  /// code that ran before keeps running.
  Future<void> retryJsGeneration(int id);

  /// Deletes an MCP server with its token and permissions. Throws [UiError] (`invalid`).
  Future<void> removeMcpServer(String name);

  /// Connects to an MCP server again (the Anytype server: through Rust's link, returning once
  /// the bridge answered). Throws [UiError] (`invalid`).
  Future<void> reconnectMcpServer(String name);

  /// The installed Anytype bridge apps, by package: those signed by a build PiDroid trusts, and
  /// those that offer the bridge but are not.
  Future<UiAnytypeFind> anytypeFind();

  /// Anytype's approval screen returned with [ok]. Rust does not trust it: it connects either
  /// way, and the bridge's answer decides the server's state. Throws [UiError] (`invalid`: not
  /// the Anytype server).
  Future<void> anytypeApprovalDone(String server, bool ok);

  /// The server page's "Allow read-only tools without asking": [on] pins what the server
  /// reported, as the page showed it: [shown] is the server's [UiMcpServer.shown] the page drew.
  /// Throws [UiError] (`invalid`: no such server, `Connect the server first.`, or `The server's
  /// tools changed; look again.` when Rust has observed something else since).
  Future<void> setMcpReadOnlyAuto(String name, bool on, String? shown);

  /// The tool views (`pidroid.toolViews`): the built-ins' (embedded in the core at build
  /// time, `builtin`), then every installed extension version's. A tool row picks its view by
  /// its stamp (`ext`, `ver`) and tool name. Read it again on each [watchExtensions] event.
  Future<List<UiToolView>> toolViews();

  /// What there is to page of the diff [of] (trusted UI only, as the two calls below).
  /// Throws [UiError] (`invalid`: the change was replaced, or it cannot be read).
  Future<UiDiffSummary> diffSummary(UiDiffOf of);

  /// A page of the files of diff [digest], from number [from]; none past the end. Throws
  /// [UiError] (`invalid`, with the text to show).
  Future<List<UiDiffFile>> diffFiles(UiDiffOf of, String digest, int from);

  /// The rows of chunk [chunk] of diff [digest]; none past the end. Throws [UiError]
  /// (`invalid`, with the text to show).
  Future<List<UiDiffLine>> diffChunk(UiDiffOf of, String digest, int chunk);

  /// Compares again the files diff [digest] left out because PiDroid closed while comparing them (rows of kind
  /// `closed`); read the diff again afterwards. Throws [UiError] (`invalid`, with the text to show).
  Future<void> retryDiff(UiDiffOf of, String digest);

  /// Answers skill proposal [id] from its Inbox card (trusted UI only): [add] writes exactly
  /// the files on the card to `/files/skills/<name>`, replacing the folder there, and turns
  /// the skill on; otherwise it is dismissed. Throws [UiError] (`invalid`: no longer waiting,
  /// or the files written did not read back as the card's).
  Future<void> answerSkillProposal(String id, bool add);

  /// Makes [version] the active version of extension [name] (a rollback or an enable), or with
  /// null turns it off. Throws [UiError] (`failed`: that version did not load).
  Future<void> setExtensionActive(String name, String? version);

  /// Deletes [version] of extension [name], or with null every version of it. Deleting the
  /// active version turns the extension off.
  Future<void> deleteExtension(String name, String? version);

  /// The installed extensions, each with its versions.
  Future<List<UiExtension>> extensions();

  /// The installed extensions, then each change.
  Stream<List<UiExtension>> watchExtensions();

  /// The user's standing instructions (`""` when none are set).
  Future<String> instructions();

  /// Stages surface media [src] (a PiDroid file path, an `http(s)` URL or a `data:` URL) as a
  /// local file and returns it; Rust reads or fetches it under the user's grants and never
  /// asks. An image is already decoded and encoded again by the isolated converter. Throws
  /// [UiError]: `refused` (the message names what was refused: a `net` request's origin
  /// `https://host[:port]`, an `fs` request's VFS path),
  /// `limit` (too large), `invalid` (not an allowed type) or `failed`.
  Future<UiMedia> media(String src, UiMediaKind kind);

  /// Opens a surface's link ([url] exactly as given; any scheme) through
  /// `device:intents.open`: `opened`, `denied`, or `ask` with the pending approval's id.
  /// Throws [UiError] (`invalid`: not an absolute URI of at most 8 KiB; `failed`: the device's
  /// message, such as no app opening it).
  Future<UiOpenLink> openLink(String url);

  /// Tells the agent that the user tapped a notification posted with a `tap`: hands [key] to
  /// task [taskId] (a decimal id) as a signal. A finished or unknown task is no error. Throws
  /// [UiError] (`invalid`: a malformed [taskId] or [key]).
  Future<void> notificationTapped(String taskId, String key);

  /// Replaces the user's standing instructions. Throws [UiError] (`invalid`: over 32 KiB of
  /// UTF-8).
  Future<void> setInstructions(String text);

  /// Whether a copy of the conversations from before a PiDroid update exists (Settings →
  /// Backup shows its restore action only then).
  Future<bool> hasPreupdateCopy();

  /// Puts the copy from before the update back: PiDroid closes, restores the conversations as
  /// they were before the update and starts again; the status after. Throws [UiError]
  /// (`invalid`: there is no copy; `failed` with the user's text).
  Future<UiStatus> restorePreupdateCopy();
}

/// [Gateway.answerAsk] for each kind of ask.
extension AskAnswers on Gateway {
  /// Answers approval [id]. With [allow], [reach] is what it covers: the request, the
  /// request's whole origin ([UiReach.site], on a card whose `siteAllowed` is true) or the
  /// origin's registrable domain and its subdomains ([UiReach.siteAndSubdomains], on a card
  /// with a `domain`); Rust refuses either elsewhere.
  Future<void> answerApproval(
    String id, {
    required bool allow,
    required UiScope scope,
    UiReach reach = UiReach.page,
  }) => answerAsk(
    id,
    UiAnswer(
      approval: UiApprovalAnswer(allow: allow, scope: scope, reach: reach),
    ),
  );

  /// Answers picker card [id] with the user's pick: allows the items [ids] (ids the card's
  /// `choices` offer) for [scope], each its own grant. Throws [UiError] (`invalid`: not a
  /// picker card, no item, more than the card allows, an id it does not offer). Deny is
  /// [answerApproval] with `allow` false.
  Future<void> answerPickedApproval(
    String id, {
    required UiScope scope,
    required List<String> ids,
  }) => answerAsk(
    id,
    UiAnswer(
      approval: UiApprovalAnswer(
        allow: true,
        scope: scope,
        reach: UiReach.page,
        picked: ids,
      ),
    ),
  );

  /// Answers dialog [n] of extension run [runId] (`UiSlots.customInput`): [actionJson] is
  /// the tapped component's action, `null` a cancel. Throws `invalid` when that dialog is not
  /// showing any more.
  Future<void> answerCustomInput(String runId, int n, String? actionJson) =>
      answerAsk(
        '$runId:$n',
        UiAnswer(dialog: UiDialogAnswer(actionJson: actionJson)),
      );

  /// Answers [review] as its card showed it: [accept] applies exactly that, and returns once it is being applied (the
  /// card shows the outcome); otherwise it is dismissed. Throws [UiError] (`invalid`: unknown, answered, or changed
  /// since it was shown).
  Future<void> answerReview(UiReview review, bool accept) => answerAsk(
    review.id,
    UiAnswer(
      review: UiReviewAnswer(accept: accept, cardDigest: review.cardDigest),
    ),
  );
}
