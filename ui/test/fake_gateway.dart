import 'dart:async';

import 'package:pidroid/gateway/gateway.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

export 'fake_host.dart';

/// The calendar's Settings → Device access row, as the release declaration gives it.
const calendarSource = UiDeviceSource(
  path: '/device/calendar',
  title: 'Calendar',
  permission: 'android.permission.READ_CALENDAR',
  disclosure:
      'PiDroid can let the agent read the calendars you choose. What it reads is sent to '
      'your model provider. The agent cannot change your calendar. Android will ask you '
      'next.',
);

/// A [Gateway] over synchronous broadcast [StreamController]s (an added value reaches the
/// widgets at once; `pump` then shows it) that records every call. Tests push values with the
/// controllers and set the `next*` results; every Dart test uses it.
class FakeGateway implements Gateway {
  final statusController = StreamController<UiStatus>.broadcast(sync: true);
  final jsBuildController = StreamController<UiJsBuildStatus>.broadcast(
    sync: true,
  );
  final conversationController = StreamController<UiConversation>.broadcast(
    sync: true,
  );
  final liveController = StreamController<UiLive>.broadcast(sync: true);
  final conversationsController =
      StreamController<List<UiConversationMeta>>.broadcast(sync: true);
  final inboxController = StreamController<UiInbox>.broadcast(sync: true);
  final runNoticesController = StreamController<UiRunNotice>.broadcast(
    sync: true,
  );
  final homeController = StreamController<List<UiSurface>>.broadcast(
    sync: true,
  );
  final _slotsControllers = <String, StreamController<UiSlots>>{};
  final extensionsController = StreamController<List<UiExtension>>.broadcast(
    sync: true,
  );
  final skillsController = StreamController<List<UiSkill>>.broadcast(
    sync: true,
  );
  final skillProblemsController = StreamController<List<String>>.broadcast(
    sync: true,
  );

  /// Every call as `name` or `name(args)`, in order.
  final calls = <String>[];

  UiStatus? current;

  /// When set, the core is not attached: [statusNow] throws it and [status] fails with it.
  UiError? detached;
  bool nextLoadEarlier = false;
  bool nextShowEntry = false;
  UiSubmitResult nextSubmit = const UiSubmitResult(
    status: UiSubmitStatus.answered,
  );
  String nextPinId = 'srf_0000000000000000';
  List<UiGrant> nextGrants = [];

  /// What [deviceAccess] answers: the release declaration's calendar row by default.
  List<UiDeviceSource> nextDeviceAccess = const [calendarSource];
  List<UiAudit> nextActivity = [];

  /// What [budget] answers; the defaults (300 requests, 100 MiB) when null.
  UiBudget? nextBudget;
  List<UiSecret> nextSecrets = [];

  /// What [declaredSecrets] answers. [setDeclaredSecret] keeps the value in [savedSecrets] by name (never in
  /// [calls]).
  List<UiDeclaredSecret> nextDeclaredSecrets = const [];
  final Map<String, String> savedSecrets = {};
  String nextInstructions = '';
  List<UiToolView> nextToolViews = const [];
  List<UiExtension> nextExtensions = const [];
  String nextConversationId = '2';
  List<UiSkill> nextSkills = const [];
  List<UiMcpServer> nextMcpServers = const [];
  List<UiJsGeneration> nextJsGenerations = const [];
  UiAnytypeFind nextAnytypeFind = const UiAnytypeFind(
    trusted: [],
    untrusted: [],
  );
  final mcpServersController = StreamController<List<UiMcpServer>>.broadcast(
    sync: true,
  );

  /// When set, every Future method throws it.
  UiError? failWith;

  /// Per method (by name, e.g. `secrets`): that method throws the error.
  final failOn = <String, UiError>{};

  /// Per method (by name): the next call of that method throws the error (a [UiError] or any
  /// other object), later ones do not.
  final failOnce = <String, Object>{};

  /// When set, every Future method waits for it after recording the call.
  Completer<void>? hold;

  Future<T> _call<T>(String call, T value) async {
    calls.add(call);
    if (hold case final h?) await h.future;
    if (failWith != null) throw failWith!;
    final name = call.split('(').first;
    if (failOn[name] case final e?) throw e;
    if (failOnce.remove(name) case final e?) throw e;
    return value;
  }

  /// Pushes [s] as the current status.
  void pushStatus(UiStatus s) {
    current = s;
    statusController.add(s);
  }

  @override
  UiStatus statusNow() {
    if (detached case final e?) throw e;
    return current ?? const UiStatus(status: 'starting', service: false);
  }

  @override
  Stream<UiStatus> status() {
    if (detached case final e?) return Stream.error(e);
    return statusController.stream;
  }

  @override
  Stream<UiJsBuildStatus> jsBuildStatus() {
    if (detached case final e?) return Stream.error(e);
    return jsBuildController.stream;
  }

  @override
  Future<UiStatus> retryJsBuild() => _call('retryJsBuild', _status);

  @override
  Stream<UiConversation> conversation() => conversationController.stream;

  @override
  Stream<List<UiConversationMeta>> conversations() =>
      conversationsController.stream;

  /// The pick the last [newConversation] passed (null: the stored default).
  UiAgentChoice? lastNewConversationAgent;

  /// The folder the last [newConversation] passed (null: one of its own).
  String? lastNewConversationFolder;

  @override
  Future<String> newConversation({UiAgentChoice? agent, String? folder}) {
    lastNewConversationAgent = agent;
    lastNewConversationFolder = folder;
    return _call('newConversation', nextConversationId);
  }

  @override
  Future<String> setConversationFolder(String id, String folder) =>
      _call('setConversationFolder($id, $folder)', folder);

  List<String> nextFolderChoices = ['/workspace'];

  @override
  Future<List<String>> folderChoices(String conversationId) =>
      _call('folderChoices($conversationId)', List.of(nextFolderChoices));

  @override
  Future<void> openConversation(String id) =>
      _call('openConversation($id)', null);

  @override
  Future<UiConversationSearch> searchConversations(String query) {
    calls.add('searchConversations($query)');
    return onSearch(query);
  }

  /// What a search of message text answers.
  Future<UiConversationSearch> Function(String query) onSearch = (_) async =>
      const UiConversationSearch(hits: [], partial: false);

  @override
  Future<UiConversationMatches> searchConversation(
    String query,
    String conversationId,
    String before,
  ) {
    calls.add('searchConversation($query, $conversationId, $before)');
    return onMatches(before);
  }

  /// What the page of a conversation's matches older than an entry holds.
  Future<UiConversationMatches> Function(String before) onMatches = (_) async =>
      const UiConversationMatches(matches: []);

  @override
  Future<void> setConversationMeta(
    String id, {
    String? title,
    bool? pinned,
    bool? archived,
  }) {
    final more = archived == null ? '' : ', archived: $archived';
    return _call(
      'setConversationMeta($id, title: $title, pinned: $pinned$more)',
      null,
    );
  }

  @override
  Stream<UiLive> live() => liveController.stream;

  @override
  Stream<UiInbox> inbox() => inboxController.stream;

  @override
  Stream<List<UiSurface>> home() => homeController.stream;

  StreamController<UiSlots> _slotsController(String conversationId) =>
      _slotsControllers.putIfAbsent(
        conversationId,
        () => StreamController<UiSlots>.broadcast(sync: true),
      );

  /// Pushes [slots] to the watchers of its conversation.
  void emitSlots(UiSlots slots) =>
      _slotsController(slots.conversationId).add(slots);

  /// Like the bridge: Rust refuses an empty conversation id, and the refusal reaches Dart as an
  /// unhandled error (which fails the test), not through the stream's `onError`.
  @override
  Stream<UiSlots> uiSlots(String conversationId) {
    if (conversationId.isEmpty) {
      unawaited(
        Future<void>.error(
          const UiError(code: 'invalid', message: 'not a conversation id'),
        ),
      );
    }
    return _slotsController(conversationId).stream;
  }

  @override
  Stream<UiRunNotice> runNotices() => runNoticesController.stream;

  /// What [commands] answers. Not recorded in [calls]: every chat page and `/` sheet reads it.
  List<UiCommand> nextCommands = const [];

  @override
  Future<List<UiCommand>> commands() async => nextCommands;

  /// What [composerDraft] answers, by conversation; [saveComposerDraft] updates it, an empty
  /// draft removing the row, as Rust does. Neither is recorded in [calls]: the composer reads
  /// and writes drafts all the time.
  final storedDrafts = <String, UiDraft>{};

  /// How often [saveComposerDraft] was called.
  int draftSaves = 0;

  /// When set, [composerDraft] waits for it.
  Completer<void>? holdDraftLoad;

  /// How many times [composerDraft] fails before it answers.
  int draftLoadFailures = 0;

  @override
  Future<UiDraft?> composerDraft(String conversationId) async {
    if (holdDraftLoad case final h?) await h.future;
    if (draftLoadFailures > 0) {
      draftLoadFailures--;
      throw const UiError(code: 'failed', message: 'x');
    }
    return storedDrafts[conversationId];
  }

  @override
  Future<void> saveComposerDraft(String conversationId, UiDraft draft) async {
    draftSaves++;
    if (draft.text.isEmpty &&
        draft.attachments.isEmpty &&
        draft.skill == null &&
        draft.template == null) {
      storedDrafts.remove(conversationId);
    } else {
      storedDrafts[conversationId] = draft;
    }
  }

  @override
  Future<void> runCommand(String conversationId, String id, String args) =>
      _call('runCommand($conversationId, $id, $args)', null);

  @override
  Future<bool> loadEarlier() => _call('loadEarlier', nextLoadEarlier);

  @override
  Future<bool> loadLater() => _call('loadLater', true);

  @override
  Future<void> showLatest() => _call('showLatest', null);

  /// The pieces [entryText] answers, in order.
  List<String> nextEntryText = const ['whole text'];

  @override
  Future<UiEntryText> entryText(String key, int offset) => _call(
    'entryText($key, $offset)',
    UiEntryText(
      text: nextEntryText[offset],
      next: offset + 1 < nextEntryText.length ? offset + 1 : null,
    ),
  );

  /// The pieces [approvalText] answers, in order.
  List<String> nextApprovalText = const ['the whole of it'];

  @override
  Future<UiEntryText> approvalText(String id, String field, int offset) =>
      _call(
        'approvalText($id, $field, $offset)',
        UiEntryText(
          text: nextApprovalText[offset],
          next: offset + 1 < nextApprovalText.length ? offset + 1 : null,
        ),
      );

  @override
  Future<bool> showEntry(String conversationId, String entryId) =>
      _call('showEntry($conversationId, $entryId)', nextShowEntry);

  @override
  Future<UiSubmitResult> submit(
    String text, {
    required String conversationId,
    List<String> attachments = const [],
    String? skill,
    String? template,
  }) {
    submitTargets.add(conversationId);
    return _call(
      'submit(${[text, ...attachments, if (skill != null) 'skill: $skill', if (template != null) 'template: $template'].join(', ')})',
      nextSubmit,
    );
  }

  /// The conversation each [submit] named, in order.
  final submitTargets = <String>[];

  /// What [exportMarkdown] answers.
  UiExportFile nextExportFile = const UiExportFile(
    path: '/data/cache/export/Trip 2026-12-05.md',
    name: 'Trip 2026-12-05.md',
    bytes: 42,
  );

  @override
  Future<UiExportFile> exportMarkdown(
    String conversationId,
    String exportedAt,
  ) => _call('exportMarkdown($conversationId, $exportedAt)', nextExportFile);

  /// What [exportBugReport] answers.
  UiBugReportFile nextBugReport = const UiBugReportFile(
    path: '/data/cache/export/Trip 2026-12-05 bug report.zip',
    name: 'Trip 2026-12-05 bug report.zip',
    bytes: 4200,
    subject: 'PiDroid bug report: Trip',
  );

  @override
  Future<UiBugReportFile> exportBugReport(
    String conversationId,
    String exportedAt, {
    required String versionName,
    required int versionCode,
    required String platform,
  }) => _call(
    'exportBugReport($conversationId, $exportedAt, $versionName, $versionCode)',
    nextBugReport,
  );

  /// What [debugInfo] answers.
  UiDebugInfo nextDebugInfo = UiDebugInfo(
    appVersionName: '0.0.0',
    appVersionCode: 1,
    coreVersion: '0.0.0',
    gitCommit: 'unknown',
    runtimeBuild: '00',
    apiStamp: '',
    policySchema: 10,
    surfacesSchema: 2,
    platform: 'test',
    target: 'linux-x86_64',
    packageBuilds: const [],
  );

  /// What [trustedProcessEnabled] answers.
  bool nextTrustedProcessEnabled = false;

  @override
  bool trustedProcessEnabled() => nextTrustedProcessEnabled;

  @override
  UiDebugInfo debugInfo({
    required String versionName,
    required int versionCode,
    required String platform,
  }) {
    calls.add('debugInfo($versionName, $versionCode)');
    return nextDebugInfo;
  }

  /// What [promptTemplates] answers.
  List<UiTemplate> nextTemplates = const [];

  @override
  Future<List<UiTemplate>> promptTemplates() =>
      _call('promptTemplates', nextTemplates);

  @override
  Future<List<UiSkill>> skills() => _call('skills', nextSkills);

  @override
  Stream<List<UiSkill>> watchSkills() => skillsController.stream;

  @override
  Stream<List<String>> watchSkillProblems() => skillProblemsController.stream;

  /// What [addSkillFromGit] and [updateSkillFromGit] answer.
  UiSkillFetch nextFetch = const UiSkillFetch(folders: [], upToDate: true);

  @override
  Future<UiSkillFetch> addSkillFromGit(String url, String ref, String folder) =>
      _call('addSkillFromGit($url, $ref, $folder)', nextFetch);

  @override
  Future<UiSkillFetch> updateSkillFromGit(String key, String? ref) =>
      _call('updateSkillFromGit($key, $ref)', nextFetch);

  /// What [reviewSkill] and [importSkill] answer.
  UiSkillReview? nextReview;

  UiSkillReview get _review =>
      nextReview ?? (throw StateError('set FakeGateway.nextReview'));

  @override
  Future<UiSkillReview> reviewSkill(String key) =>
      _call('reviewSkill($key)', _review);

  /// What [importSkill] answers; unset, [nextReview] as a single skill.
  UiImport? nextImport;

  @override
  Future<UiImport> importSkill(String path) =>
      _call('importSkill($path)', nextImport ?? UiImport(skill: _review));

  /// What [approvePackage] answers.
  List<UiImportResult> nextImportResults = const [];

  @override
  Future<List<UiImportResult>> approvePackage(String reviewId) =>
      _call('approvePackage($reviewId)', nextImportResults);

  @override
  Future<void> approveSkill(String reviewId) =>
      _call('approveSkill($reviewId)', null);

  @override
  Future<void> setSkillOn(String key, bool on) =>
      _call('setSkillOn($key, $on)', null);

  @override
  Future<void> deleteSkill(String key) => _call('deleteSkill($key)', null);

  /// Every message [sendUiMessage] got, in order.
  final uiMessages = <UiRendererMessage>[];

  @override
  Future<UiSubmitResult> sendUiMessage(UiRendererMessage message) {
    uiMessages.add(message);
    return _call('sendUiMessage(${message.surfaceKey})', nextSubmit);
  }

  /// What [importAttachment] answers (a fresh `/inbox/<kind>/<conversation>/s/<name>` path
  /// when null).
  String? nextImportPath;

  @override
  Future<String> importAttachment(
    String kind,
    String conversationId,
    String name,
    String path,
  ) => _call(
    'importAttachment($kind, $conversationId, $name, $path)',
    nextImportPath ?? '/inbox/$kind/$conversationId/s/$name',
  );

  /// The providers, in memory: two built-in rows and the custom ones saved through
  /// [saveCustomProvider], with the Rust statuses and texts (Copy, "Provider statuses").
  List<UiProvider> providerRows = [
    fakeProvider('prov-a', 'Alpha AI', 'builtin'),
    fakeProvider('prov-b', 'Beta AI', 'builtin'),
  ];

  /// The last [saveCustomProvider] input and key, as sent.
  UiCustomProviderInput? lastCustomInput;
  String? lastCustomKey;

  /// When set, [saveCustomProvider] saves the provider without its key and then throws this
  /// (C18: the config is written, the key write failed).
  UiError? keyWriteFails;

  /// What [fetchProviderModels] answers.
  UiFetchedModels nextFetched = const UiFetchedModels(
    ids: [],
    unsupported: 0,
    truncated: false,
  );

  UiStatus get _status =>
      current ?? const UiStatus(status: 'starting', service: false);

  void _replaceProvider(String id, UiProvider Function(UiProvider) change) {
    providerRows = [for (final p in providerRows) p.id == id ? change(p) : p];
  }

  UiProvider _row(String id) {
    final row = providerRows.where((p) => p.id == id).firstOrNull;
    if (row == null) {
      throw UiError(code: 'invalid', message: 'No provider is named $id');
    }
    return row;
  }

  @override
  Future<List<UiProvider>> providers() async {
    calls.add('providers');
    if (failWith != null) throw failWith!;
    if (failOn['providers'] case final e?) throw e;
    return List.of(providerRows);
  }

  @override
  Future<UiStatus> setProviderKey(String provider, String key) async {
    final status = await _call('setProviderKey($provider, $key)', _status);
    _row(provider);
    _replaceProvider(provider, (p) => withKey(p, true));
    return status;
  }

  @override
  Future<void> refreshProviderModels(String provider) =>
      _call('refreshProviderModels($provider)', null);

  @override
  Future<void> removeProviderCredential(String provider) async {
    await _call('removeProviderCredential($provider)', null);
    _row(provider);
    _replaceProvider(provider, (p) => withKey(p, false));
  }

  @override
  Future<UiStatus> saveCustomProvider(
    UiCustomProviderInput input, {
    String? key,
  }) async {
    final status = await _call(
      'saveCustomProvider(${input.original}, ${input.name}, ${input.baseUrl}, '
      'key: ${key != null && key.isNotEmpty}, models: ${input.models.length})',
      _status,
    );
    lastCustomInput = input;
    lastCustomKey = key;
    final id = 'custom-${input.name}';
    final old = providerRows.where((p) => p.id == id).firstOrNull;
    if (input.original == null && old != null) {
      throw UiError(
        code: 'invalid',
        message: 'Another custom provider is named ${input.name}',
      );
    }
    final keyFails = keyWriteFails;
    final hasKey =
        input.takesKey &&
        keyFails == null &&
        ((key?.isNotEmpty ?? false) || (old?.hasKey ?? false));
    final row = fakeProvider(
      id,
      input.name,
      'custom',
      takesKey: input.takesKey,
      hasKey: hasKey,
      baseUrl: input.baseUrl,
      localNetwork: input.localNetwork,
      models: input.models,
    );
    providerRows = [
      for (final p in providerRows)
        if (p.id == id) row else p,
      if (old == null) row,
    ];
    if (keyFails != null) throw keyFails;
    return status;
  }

  @override
  Future<void> deleteCustomProvider(String name) async {
    await _call('deleteCustomProvider($name)', null);
    _row('custom-$name');
    providerRows = [
      for (final p in providerRows)
        if (p.id != 'custom-$name') p,
    ];
  }

  @override
  Future<UiFetchedModels> fetchProviderModels(String name) =>
      _call('fetchProviderModels($name)', nextFetched);

  @override
  Future<int> addProviderModels(String name, List<String> ids) async {
    await _call('addProviderModels($name, ${ids.join(',')})', null);
    final row = _row('custom-$name');
    final models = [
      ...?row.models,
      for (final id in ids)
        UiCustomModel(id: id, name: null, contextWindow: null, images: false),
    ];
    _replaceProvider(
      row.id,
      (p) => fakeProvider(
        p.id,
        p.name,
        p.kind,
        takesKey: p.takesKey,
        hasKey: p.hasKey,
        baseUrl: p.baseUrl,
        localNetwork: p.localNetwork,
        models: models,
      ),
    );
    return ids.length;
  }

  /// Sign-in states pushed by tests; [watchSignIn] listens to it.
  final signInStates = StreamController<UiSignInState>.broadcast(sync: true);

  /// The next [startSignIn] result.
  UiSignIn signInStart = const UiSignIn(
    id: 'signin-1',
    url: 'https://example.test/authorize',
    providerName: 'OpenAI',
    methodLabel: 'Sign in with ChatGPT',
    expiresAtMs: 1,
  );

  /// When set, [startSignIn] / [finishSignIn] throw it.
  UiError? startSignInError;
  UiError? finishSignInError;

  @override
  Future<UiSignIn> startSignIn(String provider, String method) async {
    await _call('startSignIn($provider, $method)', null);
    final e = startSignInError;
    if (e != null) throw e;
    return signInStart;
  }

  /// Set once the sign-in has ended: like Rust, [watchSignIn] then refuses the id.
  bool signInEnded = false;

  @override
  Stream<UiSignInState> watchSignIn(String id) {
    calls.add('watchSignIn($id)');
    if (signInEnded) {
      return Stream.error(
        const UiError(
          code: 'invalid',
          message: 'No sign-in is running with that id',
        ),
      );
    }
    return signInStates.stream;
  }

  @override
  Future<void> finishSignIn(String id, String callbackUrl) async {
    await _call('finishSignIn($id, $callbackUrl)', null);
    final e = finishSignInError;
    if (e != null) throw e;
  }

  @override
  void cancelSignIn(String id, {bool noBrowser = false}) {
    calls.add('cancelSignIn($id, noBrowser: $noBrowser)');
  }

  /// The next [startMcpSignIn] result (its server is the provider name).
  UiSignIn mcpSignInStart = const UiSignIn(
    id: 'mcp-signin-1',
    url: 'https://as.test/authorize?client_id=x',
    providerName: 'docs',
    methodLabel: 'Sign in',
    expiresAtMs: 1,
    authHost: 'as.test',
  );

  /// How long [startMcpSignIn] takes to find the sign-in service.
  Duration mcpSignInDelay = Duration.zero;

  /// When set, [startMcpSignIn] fails with it after [mcpSignInDelay].
  UiError? mcpSignInError;

  /// The running [startMcpSignIn], which [cancelMcpSignInStart] ends.
  Completer<UiSignIn>? _mcpStart;

  @override
  Future<UiSignIn> startMcpSignIn(String server) {
    calls.add('startMcpSignIn($server)');
    final c = _mcpStart = Completer<UiSignIn>();
    Timer(mcpSignInDelay, () {
      if (c.isCompleted) return;
      if (mcpSignInError case final e?) {
        c.completeError(e);
      } else {
        c.complete(mcpSignInStart);
      }
    });
    return c.future;
  }

  /// When false, [cancelMcpSignInStart] comes too late: the start still answers with a session
  /// (Rust's start had already ended discovery).
  bool cancelEndsMcpStart = true;

  /// Like Rust, the running start then fails with `Sign-in cancelled.`.
  @override
  void cancelMcpSignInStart() {
    calls.add('cancelMcpSignInStart');
    final c = _mcpStart;
    if (cancelEndsMcpStart && c != null && !c.isCompleted) {
      c.completeError(
        const UiError(code: 'failed', message: 'Sign-in cancelled.'),
      );
    }
  }

  @override
  Future<void> signOutMcpServer(String server) =>
      _call('signOutMcpServer($server)', null);

  /// Every [pinSurface] input, in order.
  final pinned = <UiSurfaceInput>[];

  @override
  Future<String> pinSurface(UiSurfaceInput input) {
    pinned.add(input);
    return _call(
      'pinSurface(${input.surfaceKey}, ${input.conversationId})',
      nextPinId,
    );
  }

  @override
  Future<void> unpinSurface(String id) => _call('unpinSurface($id)', null);

  /// The answers given, oldest first; [calls] names each by the call of [AskAnswers] that gave it.
  final List<UiAnswer> answers = [];

  @override
  Future<void> answerAsk(String id, UiAnswer answer) {
    answers.add(answer);
    final approval = answer.approval;
    final dialog = answer.dialog;
    final review = answer.review;
    assert([approval, dialog, review].nonNulls.length == 1);
    if (dialog != null) {
      final [run, n] = id.split(':');
      return _call('answerCustomInput($run, $n, ${dialog.actionJson})', null);
    }
    if (review != null) {
      return _call('answerReview($id, ${review.accept})', null);
    }
    final UiApprovalAnswer(:allow, :scope, :reach, :picked) = approval!;
    if (picked != null) {
      return _call(
        'answerPickedApproval($id, scope: ${scope.name}, ids: ${picked.join(',')})',
        null,
      );
    }
    return _call(
      'answerApproval($id, allow: $allow, scope: ${scope.name}'
      '${reach == UiReach.page ? '' : ', reach: ${reach.name}'})',
      null,
    );
  }

  @override
  Future<void> stopReview(String id) => _call('stopReview($id)', null);

  @override
  Future<void> dismissNotice(int id) => _call('dismissNotice($id)', null);

  @override
  Future<void> retryNotice(int id) => _call('retryNotice($id)', null);

  @override
  Future<void> stopBlockedTasks(int id) => _call('stopBlockedTasks($id)', null);

  @override
  Future<void> stopTurn({required String conversationId}) =>
      _call('stopTurn($conversationId)', null);

  /// What [takeBack] answers.
  bool nextTakeBack = true;

  @override
  Future<bool> takeBack(String conversationId, String sendId) =>
      _call('takeBack($conversationId, $sendId)', nextTakeBack);

  /// The withdrawn messages not yet taken, by conversation.
  final returned = <String, List<UiReturnedSend>>{};

  @override
  Future<List<UiReturnedSend>> returnedSends(String conversationId) async =>
      returned[conversationId] ?? const [];

  @override
  Future<void> takeReturned(
    String conversationId,
    UiDraft draft,
    List<String> ids,
  ) async {
    calls.add('takeReturned($conversationId, ${ids.join(' ')})');
    returned[conversationId]?.removeWhere((s) => ids.contains(s.id));
    await saveComposerDraft(conversationId, draft);
  }

  @override
  Future<void> retryConversation(String conversationId) =>
      _call('retryConversation($conversationId)', null);

  @override
  Future<void> grantFromNotice(int id, UiScope scope) =>
      _call('grantFromNotice($id, ${scope.name})', null);

  @override
  Future<List<UiGrant>> grants() => _call('grants', nextGrants);

  @override
  Future<List<UiDeviceSource>> deviceAccess() =>
      _call('deviceAccess', nextDeviceAccess);

  @override
  Future<void> revokeGrant(int id) => _call('revokeGrant($id)', null);

  @override
  Future<void> revokeThreadGrants(String thread) =>
      _call('revokeThreadGrants($thread)', null);

  @override
  Future<List<UiAudit>> activity({int? before, int limit = 200}) => _call(
    'activity(${before == null ? '' : 'before: $before, '}$limit)',
    [
      for (final r in nextActivity)
        if (before == null || r.id < before) r,
    ].take(limit).toList(),
  );

  @override
  Future<UiBudget> budget() => _call(
    'budget',
    nextBudget ??
        const UiBudget(
          day: '2026-11-27',
          requests: 0,
          bytes: 0,
          limitRequests: 300,
          limitBytes: 100 << 20,
          budgetLine: defaultBudgetLine,
          usageJson: '{}',
        ),
  );

  @override
  Future<void> setBudgetLimits({int? requests, int? bytes}) =>
      _call('setBudgetLimits($requests, $bytes)', null);

  @override
  Future<List<UiSecret>> secrets() => _call('secrets', nextSecrets);

  @override
  Future<void> removeSecret(String name) => _call('removeSecret($name)', null);

  @override
  Future<List<UiDeclaredSecret>> declaredSecrets() =>
      _call('declaredSecrets', nextDeclaredSecrets);

  @override
  Future<void> setDeclaredSecret(
    String name,
    String value,
    List<String> origins,
  ) async {
    await _call('setDeclaredSecret', null);
    savedSecrets[name] = value;
  }

  @override
  Future<List<UiMcpServer>> mcpServers() => _call('mcpServers', nextMcpServers);

  @override
  Stream<List<UiMcpServer>> watchMcpServers() => mcpServersController.stream;

  @override
  Future<void> saveMcpServer(UiMcpServerInput i) => _call(
    'saveMcpServer(${i.originalName}, ${i.name}, ${i.url}, ${i.description}, '
    'on: ${i.on_}, local: ${i.localNetwork}, '
    'kind: ${i.authKind}, header: ${i.authHeader}, client: ${i.clientId}, '
    'token: ${i.token}, clear: ${i.clearToken})',
    null,
  );

  @override
  Future<void> saveAnytypeServer(UiAnytypeServerInput i) => _call(
    'saveAnytypeServer(${i.originalName}, ${i.name}, ${i.description}, '
    'on: ${i.on_}, package: ${i.package}, tier: ${i.tier})',
    null,
  );

  @override
  // Not recorded in [calls]: the shell reads it in the background for the Settings badge.
  Future<List<UiJsGeneration>> jsGenerations() async => nextJsGenerations;

  UiJsVersion nextJsVersion = const UiJsVersion(
    release: '2.5.0',
    changes: [],
    files: [],
  );

  /// The one added line of each commit's diff.
  Map<String?, String> nextDiffs = {};
  List<UiDiffLine>? nextDiffLines;

  @override
  Future<UiJsVersion> jsVersion(int id) =>
      _call('jsVersion($id)', nextJsVersion);

  @override
  Future<UiExportFile> exportJsPatch(int id) => _call(
    'exportJsPatch($id)',
    UiExportFile(
      path: '/data/cache/export/PiDroid version $id.patch',
      name: 'PiDroid version $id.patch',
      bytes: 42,
    ),
  );

  /// The paged diff of a review: its chunks and files, under [nextDiffDigest]. A diff of a
  /// version's file is [nextDiffLines], else the line [nextDiffs] has for its commit, unless
  /// [nextDiffChunks] has chunks.
  List<List<UiDiffLine>> nextDiffChunks = [];
  List<UiDiffFile> nextDiffFiles = [];
  String nextDiffDigest = 'digest1';

  /// Rust's refusal of a digest that is not the diff's.
  void _checkDigest(String digest) {
    if (digest != nextDiffDigest) {
      throw const UiError(
        code: 'invalid',
        message: 'This change was replaced. Go back to the card.',
      );
    }
  }

  List<List<UiDiffLine>> _chunksOf(UiDiffOf of) =>
      of.kind != 'js_version' || nextDiffChunks.isNotEmpty
      ? nextDiffChunks
      : [
          nextDiffLines ??
              [
                UiDiffLine(
                  kind: 'added',
                  text: nextDiffs[of.commit] ?? '',
                  continued: false,
                ),
              ],
        ];

  @override
  Future<UiDiffSummary> diffSummary(UiDiffOf of) => _call(
    of.kind == 'js_version'
        ? 'diffSummary(${of.id}, ${of.commit}, ${of.path})'
        : 'diffSummary(${of.id})',
    UiDiffSummary(
      digest: nextDiffDigest,
      chunks: _chunksOf(of).length,
      rows: _chunksOf(of).fold(0, (n, c) => n + c.length),
      unreadable: nextDiffUnreadable,
    ),
  );

  /// The files [diffSummary] says are left out.
  int nextDiffUnreadable = 0;

  /// Holds the next [diffFiles] call: its page is the one there was when it was asked for.
  Completer<void>? holdFiles;

  @override
  Future<List<UiDiffFile>> diffFiles(
    UiDiffOf of,
    String digest,
    int from,
  ) async {
    await _call('diffFiles(${of.id}, $from)', null);
    _checkDigest(digest);
    final page = nextDiffFiles.skip(from).take(2).toList();
    final held = holdFiles;
    holdFiles = null;
    if (held != null) await held.future;
    return page;
  }

  /// The chunks once [retryDiff] is called.
  List<List<UiDiffLine>>? diffChunksAfterRetry;

  @override
  Future<void> retryDiff(UiDiffOf of, String digest) async {
    await _call('retryDiff(${of.id}, $digest)', null);
    _checkDigest(digest);
    nextDiffChunks = diffChunksAfterRetry ?? nextDiffChunks;
  }

  @override
  Future<List<UiDiffLine>> diffChunk(
    UiDiffOf of,
    String digest,
    int chunk,
  ) async {
    await _call('diffChunk($chunk)', null);
    _checkDigest(digest);
    return _chunksOf(of).elementAtOrNull(chunk) ?? [];
  }

  @override
  Future<void> setJsGeneration(int? id) => _call('setJsGeneration($id)', null);

  @override
  Future<void> retryJsGeneration(int id) =>
      _call('retryJsGeneration($id)', null);

  @override
  Future<void> removeMcpServer(String name) =>
      _call('removeMcpServer($name)', null);

  @override
  Future<void> reconnectMcpServer(String name) =>
      _call('reconnectMcpServer($name)', null);

  @override
  Future<UiAnytypeFind> anytypeFind() => _call('anytypeFind', nextAnytypeFind);

  @override
  Future<void> anytypeApprovalDone(String server, bool ok) =>
      _call('anytypeApprovalDone($server, $ok)', null);

  @override
  Future<void> setMcpReadOnlyAuto(String name, bool on, String? shown) =>
      _call('setMcpReadOnlyAuto($name, $on, $shown)', null);

  @override
  Future<List<UiToolView>> toolViews() => _call('toolViews', nextToolViews);

  @override
  @override
  Future<void> answerSkillProposal(String id, bool add) =>
      _call('answerSkillProposal($id, $add)', null);

  @override
  Future<void> setExtensionActive(String name, String? version) =>
      _call('setExtensionActive($name, $version)', null);

  @override
  Future<void> deleteExtension(String name, String? version) =>
      _call('deleteExtension($name, $version)', null);

  @override
  Future<List<UiExtension>> extensions() => _call('extensions', nextExtensions);

  @override
  Stream<List<UiExtension>> watchExtensions() => extensionsController.stream;

  @override
  Future<String> instructions() => _call('instructions', nextInstructions);

  @override
  Future<void> setInstructions(String text) =>
      _call('setInstructions($text)', null);

  /// What [hasPreupdateCopy] answers.
  bool nextHasPreupdateCopy = false;

  @override
  Future<bool> hasPreupdateCopy() =>
      _call('hasPreupdateCopy', nextHasPreupdateCopy);

  @override
  Future<UiStatus> restorePreupdateCopy() =>
      _call('restorePreupdateCopy', _status);

  /// What [media] answers, by source (`failed` for a source not listed).
  final staged = <String, UiMedia>{};

  /// Per source: [media] throws this.
  final mediaErrors = <String, UiError>{};

  @override
  Future<UiMedia> media(String src, UiMediaKind kind) async {
    calls.add('media($src, ${kind.name})');
    if (mediaErrors[src] case final e?) throw e;
    if (staged[src] case final m?) return m;
    throw const UiError(code: 'failed', message: 'not staged');
  }

  /// What [models] answers.
  List<UiModel> modelsResult = const [];

  /// What [defaultAgent] answers.
  UiAgentChoice nextDefaultAgent = const UiAgentChoice(
    provider: 'anthropic',
    modelId: 'claude-haiku-5-5',
    thinkingLevel: 'off',
    available: true,
  );

  @override
  Future<List<UiModel>> models() => _call('models', modelsResult);

  /// What [hasUsableProvider] answers; not logged, so the call logs hold the user's actions.
  bool usableProvider = true;

  @override
  Future<bool> hasUsableProvider() async => usableProvider;

  /// The provider the last [configureConversation] or [setDefaultAgent] sent (the call log
  /// names the model and level only).
  String? lastProvider;

  @override
  Future<void> configureConversation(
    String id, {
    required String provider,
    required String modelId,
    required String thinkingLevel,
  }) {
    lastProvider = provider;
    return _call('configureConversation($id, $modelId, $thinkingLevel)', null);
  }

  @override
  Future<UiAgentChoice> defaultAgent() =>
      _call('defaultAgent', nextDefaultAgent);

  @override
  Future<void> setDefaultAgent({
    required String provider,
    required String modelId,
    required String thinkingLevel,
  }) {
    lastProvider = provider;
    return _call('setDefaultAgent($modelId, $thinkingLevel)', null);
  }

  UiOpenLink nextOpenLink = const UiOpenLink(status: 'opened');

  @override
  Future<UiOpenLink> openLink(String url) =>
      _call('openLink($url)', nextOpenLink);

  @override
  Future<void> notificationTapped(String taskId, String key) =>
      _call('notificationTapped($taskId, $key)', null);
}

/// A provider row with the Rust statuses and texts (Copy, "Provider statuses").
UiProvider fakeProvider(
  String id,
  String name,
  String kind, {
  bool takesKey = true,
  bool hasKey = false,
  String? baseUrl,
  bool? localNetwork,
  List<UiCustomModel>? models,
  int? modelCount,
  List<UiAuthMethod>? methods,

  /// The declaring extension of an `extension` row, and its key hint.
  String? extension,
  String? keyHint,

  /// The row's model list can be fetched again (an extension provider with a dynamic list).
  bool canRefreshModels = false,

  /// An OAuth method id (`chatgpt`, `openrouter_oauth`) makes the row signed in (or [expired]);
  /// `api_key` is the stored key. Without it, the key decides.
  String? activeMethod,
  bool expired = false,
}) {
  final builtin = kind == 'builtin';
  final oauth = activeMethod != null && activeMethod != 'api_key';
  if (activeMethod == 'api_key') hasKey = true;
  if (oauth) hasKey = !expired;
  final noModels = kind == 'custom' && (models?.isEmpty ?? true);
  final (status, text) = switch ((takesKey, hasKey)) {
    _ when oauth && expired => (UiProviderStatus.expired, 'Sign in again'),
    _ when oauth => (UiProviderStatus.signedIn, 'Signed in'),
    _ when noModels => (UiProviderStatus.noModels, 'No models'),
    (true, true) => (UiProviderStatus.keyStored, 'Key stored'),
    (true, false) when !builtin => (UiProviderStatus.keyNeeded, 'Key needed'),
    (true, false) => (UiProviderStatus.noKey, 'No key'),
    (false, _) => (UiProviderStatus.noKeyNeeded, 'No key needed'),
  };
  return UiProvider(
    id: id,
    name: name,
    kind: kind,
    status: status,
    statusText: text,
    methods:
        methods ??
        const [
          UiAuthMethod(
            id: 'api_key',
            kind: UiAuthKind.apiKey,
            label: 'API key',
          ),
        ],
    activeMethod: activeMethod ?? (hasKey ? 'api_key' : null),
    keyHint: keyHint,
    keyHelp: builtin ? 'Get a key at https://$id.example.test/keys.' : null,
    originHost: kind == 'custom' ? 'example.test' : '$id.example.test',
    hasKey: hasKey,
    takesKey: takesKey,
    // A built-in's count is its models in the running agent's list.
    modelCount: modelCount ?? models?.length ?? (builtin ? 7 : 0),
    baseUrl: baseUrl,
    localNetwork: localNetwork,
    models: models,
    extensionName: extension,
    canRefreshModels: canRefreshModels,
  );
}

/// [p] with a key stored (or not): the status the Rust rows show.
UiProvider withKey(UiProvider p, bool hasKey) => fakeProvider(
  p.id,
  p.name,
  p.kind,
  takesKey: p.takesKey,
  hasKey: hasKey,
  baseUrl: p.baseUrl,
  localNetwork: p.localNetwork,
  models: p.models,
  modelCount: p.modelCount,
  methods: p.methods,
  extension: p.extensionName,
  keyHint: p.keyHint,
  canRefreshModels: p.canRefreshModels,
);

/// The OpenAI row's methods (Rust's order: the OAuth method, then `API key`).
const openaiMethods = [
  UiAuthMethod(
    id: 'chatgpt',
    kind: UiAuthKind.oAuth,
    label: 'Sign in with ChatGPT',
  ),
  UiAuthMethod(id: 'api_key', kind: UiAuthKind.apiKey, label: 'API key'),
];

/// The OpenRouter row's methods.
const openrouterMethods = [
  UiAuthMethod(
    id: 'openrouter_oauth',
    kind: UiAuthKind.oAuth,
    label: 'Sign in with OpenRouter',
  ),
  UiAuthMethod(id: 'api_key', kind: UiAuthKind.apiKey, label: 'API key'),
];

/// The Copy line for the default limits, as the core writes it (`gateway::budget_line`).
const defaultBudgetLine =
    'PiDroid stops calling AI providers after 300 requests or 100 MB a day. '
    'This is not a limit in money. Change it in Settings \u2192 Budgets.';
