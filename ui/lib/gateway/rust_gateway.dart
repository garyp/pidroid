import '../src/rust/ui/api.dart' as api;
import '../src/rust/ui/api.dart' show UiStatus, UiSubmitResult;
import '../src/rust/ui/api/approval.dart' as approval;
import '../src/rust/ui/api/types.dart';
import 'gateway.dart';

/// The [Gateway] onto the Rust core through flutter_rust_bridge: one line per method.
class RustGateway implements Gateway {
  @override
  UiStatus statusNow() => api.uiStatus();

  @override
  Stream<UiStatus> status() => api.watchStatus();

  @override
  Stream<UiJsBuildStatus> jsBuildStatus() => api.jsBuildStatus();

  @override
  Future<UiStatus> retryJsBuild() => api.retryJsBuild();

  @override
  Stream<UiConversation> conversation() => api.watchConversation();

  @override
  Stream<List<UiConversationMeta>> conversations() => api.watchConversations();

  @override
  Future<String> newConversation({UiAgentChoice? agent, String? folder}) =>
      api.newConversation(agent: agent, folder: folder);

  @override
  Future<String> setConversationFolder(String id, String folder) =>
      api.setConversationFolder(conversationId: id, folder: folder);

  @override
  Future<List<String>> folderChoices(String conversationId) =>
      api.folderChoices(conversationId: conversationId);

  @override
  Future<List<UiModel>> models() => api.models();

  @override
  Future<bool> hasUsableProvider() => api.hasUsableProvider();

  @override
  Future<void> configureConversation(
    String id, {
    required String provider,
    required String modelId,
    required String thinkingLevel,
  }) => api.configureConversation(
    conversationId: id,
    provider: provider,
    modelId: modelId,
    thinkingLevel: thinkingLevel,
  );

  @override
  Future<UiAgentChoice> defaultAgent() => api.defaultAgent();

  @override
  Future<void> setDefaultAgent({
    required String provider,
    required String modelId,
    required String thinkingLevel,
  }) => api.setDefaultAgent(
    provider: provider,
    modelId: modelId,
    thinkingLevel: thinkingLevel,
  );

  @override
  Future<void> openConversation(String id) => api.openConversation(id: id);

  @override
  Future<UiConversationSearch> searchConversations(String query) =>
      api.searchConversations(query: query);

  @override
  Future<UiConversationMatches> searchConversation(
    String query,
    String conversationId,
    String before,
  ) => api.searchConversation(
    query: query,
    conversationId: conversationId,
    before: before,
  );

  @override
  Future<void> setConversationMeta(
    String id, {
    String? title,
    bool? pinned,
    bool? archived,
  }) => api.setConversationMeta(
    id: id,
    title: title,
    pinned: pinned,
    archived: archived,
  );

  @override
  Stream<UiLive> live() => api.watchLive();

  @override
  Stream<UiInbox> inbox() => api.watchInbox();

  @override
  Stream<List<UiSurface>> home() => api.watchHome();

  @override
  Stream<UiSlots> uiSlots(String conversationId) =>
      api.watchUiSlots(conversationId: conversationId);

  @override
  Stream<UiRunNotice> runNotices() => api.watchRunNotices();

  @override
  Future<List<UiCommand>> commands() async => api.commands();

  @override
  Future<void> runCommand(String conversationId, String id, String args) =>
      api.runCommand(conversationId: conversationId, id: id, args: args);

  @override
  Future<bool> loadEarlier() => api.loadEarlier();

  @override
  Future<bool> loadLater() => api.loadLater();

  @override
  Future<void> showLatest() => api.showLatest();

  @override
  Future<UiEntryText> entryText(String key, int offset) =>
      api.entryText(key: key, offset: offset);

  @override
  Future<UiEntryText> approvalText(String id, String field, int offset) =>
      api.approvalText(id: id, field: field, offset: offset);

  @override
  Future<bool> showEntry(String conversationId, String entryId) =>
      api.showEntry(conversationId: conversationId, entryId: entryId);

  @override
  Future<UiDraft?> composerDraft(String conversationId) =>
      api.composerDraft(conversationId: conversationId);

  @override
  Future<void> saveComposerDraft(String conversationId, UiDraft draft) =>
      api.setComposerDraft(conversationId: conversationId, draft: draft);

  @override
  Future<UiSubmitResult> submit(
    String text, {
    required String conversationId,
    List<String> attachments = const [],
    String? skill,
    String? template,
  }) => api.submit(
    conversationId: conversationId,
    text: text,
    attachments: attachments,
    skill: skill,
    template: template,
  );

  @override
  Future<List<UiTemplate>> promptTemplates() => api.promptTemplates();

  @override
  Future<UiExportFile> exportMarkdown(
    String conversationId,
    String exportedAt,
  ) => api.exportMarkdown(
    conversationId: conversationId,
    exportedAt: exportedAt,
  );

  @override
  Future<UiBugReportFile> exportBugReport(
    String conversationId,
    String exportedAt, {
    required String versionName,
    required int versionCode,
    required String platform,
  }) => api.exportBugReport(
    conversationId: conversationId,
    exportedAt: exportedAt,
    versionName: versionName,
    versionCode: versionCode,
    platform: platform,
  );

  @override
  UiDebugInfo debugInfo({
    required String versionName,
    required int versionCode,
    required String platform,
  }) => api.debugInfo(
    versionName: versionName,
    versionCode: versionCode,
    platform: platform,
  );

  @override
  bool trustedProcessEnabled() => api.trustedProcessEnabled();

  @override
  Future<List<UiSkill>> skills() => api.skills();

  @override
  Stream<List<UiSkill>> watchSkills() => api.watchSkills();

  @override
  Stream<List<String>> watchSkillProblems() => api.watchSkillProblems();

  @override
  Future<UiSkillFetch> addSkillFromGit(String url, String ref, String folder) =>
      api.addSkillFromGit(url: url, reference: ref, folder: folder);

  @override
  Future<UiSkillFetch> updateSkillFromGit(String key, String? ref) =>
      api.updateSkillFromGit(key: key, reference: ref);

  @override
  Future<UiSkillReview> reviewSkill(String key) => api.reviewSkill(key: key);

  @override
  Future<UiImport> importSkill(String path) => api.importSkill(path: path);

  @override
  Future<List<UiImportResult>> approvePackage(String reviewId) =>
      api.approvePackage(reviewId: reviewId);

  @override
  Future<void> approveSkill(String reviewId) =>
      api.approveSkill(reviewId: reviewId);

  @override
  Future<void> setSkillOn(String key, bool on) =>
      api.setSkillOn(key: key, on_: on);

  @override
  Future<void> deleteSkill(String key) => api.deleteSkill(key: key);

  @override
  Future<UiSubmitResult> sendUiMessage(UiRendererMessage message) =>
      api.submitUiMessage(m: message);

  @override
  Future<String> importAttachment(
    String kind,
    String conversationId,
    String name,
    String path,
  ) => api.importAttachment(
    kind: kind,
    conversationId: conversationId,
    name: name,
    src: path,
  );

  @override
  Future<List<UiProvider>> providers() => api.providers();

  @override
  Future<UiStatus> setProviderKey(String provider, String key) =>
      api.setProviderKey(provider: provider, key: key);

  @override
  Future<void> removeProviderCredential(String provider) =>
      api.removeProviderCredential(provider: provider);

  @override
  Future<UiStatus> saveCustomProvider(
    UiCustomProviderInput input, {
    String? key,
  }) => api.saveCustomProvider(input: input, key: key);

  @override
  Future<void> deleteCustomProvider(String name) =>
      api.deleteCustomProvider(name: name);

  @override
  Future<UiFetchedModels> fetchProviderModels(String name) =>
      api.fetchProviderModels(name: name);

  @override
  Future<void> refreshProviderModels(String provider) =>
      api.refreshProviderModels(provider: provider);

  @override
  Future<int> addProviderModels(String name, List<String> ids) =>
      api.addProviderModels(name: name, ids: ids);

  @override
  Future<UiSignIn> startSignIn(String provider, String method) =>
      api.startSignIn(provider: provider, method: method);

  @override
  Stream<UiSignInState> watchSignIn(String id) => api.watchSignIn(id: id);

  @override
  Future<void> finishSignIn(String id, String callbackUrl) =>
      api.finishSignIn(id: id, callbackUrl: callbackUrl);

  @override
  void cancelSignIn(String id, {bool noBrowser = false}) =>
      api.cancelSignIn(id: id, noBrowser: noBrowser);

  @override
  Future<UiSignIn> startMcpSignIn(String server) =>
      api.startMcpSignIn(server: server);

  @override
  void cancelMcpSignInStart() => api.cancelMcpSignInStart();

  @override
  Future<void> signOutMcpServer(String server) =>
      api.signOutMcpServer(server: server);

  @override
  Future<String> pinSurface(UiSurfaceInput input) =>
      api.pinSurface(input: input);

  @override
  Future<void> unpinSurface(String id) => api.unpinSurface(id: id);

  @override
  Future<void> answerAsk(String id, UiAnswer answer) =>
      approval.answerAsk(id: id, answer: answer);

  @override
  Future<void> stopReview(String id) => approval.stopReview(id: id);

  @override
  Future<void> dismissNotice(int id) => api.dismissNotice(id: id);

  @override
  Future<void> retryNotice(int id) => api.retryNotice(id: id);

  @override
  Future<void> stopBlockedTasks(int id) => api.stopBlockedTasks(id: id);

  @override
  Future<void> stopTurn({required String conversationId}) =>
      api.stopTurn(conversationId: conversationId);

  @override
  Future<bool> takeBack(String conversationId, String sendId) =>
      api.takeBack(conversationId: conversationId, sendId: sendId);

  @override
  Future<List<UiReturnedSend>> returnedSends(String conversationId) =>
      api.returnedSends(conversationId: conversationId);

  @override
  Future<void> takeReturned(
    String conversationId,
    UiDraft draft,
    List<String> ids,
  ) => api.takeReturned(conversationId: conversationId, draft: draft, ids: ids);

  @override
  Future<void> retryConversation(String conversationId) =>
      api.retryConversation(conversationId: conversationId);

  @override
  Future<void> grantFromNotice(int id, UiScope scope) =>
      api.grantFromNotice(id: id, scope: scope);

  @override
  Future<List<UiGrant>> grants() => api.grants();

  @override
  Future<List<UiDeviceSource>> deviceAccess() => api.deviceAccess();

  @override
  Future<void> revokeGrant(int id) => api.revokeGrant(id: id);

  @override
  Future<void> revokeThreadGrants(String thread) =>
      api.revokeThreadGrants(thread: thread);

  @override
  Future<List<UiAudit>> activity({int? before, int limit = 200}) =>
      api.activity(before: before, limit: limit);

  @override
  Future<UiBudget> budget() => api.budget();

  @override
  Future<void> setBudgetLimits({int? requests, int? bytes}) =>
      api.setBudgetLimits(requests: requests, bytes: bytes);

  @override
  Future<List<UiSecret>> secrets() => api.secrets();

  @override
  Future<void> removeSecret(String name) => api.removeSecret(name: name);

  @override
  Future<List<UiDeclaredSecret>> declaredSecrets() => api.declaredSecrets();

  @override
  Future<void> setDeclaredSecret(
    String name,
    String value,
    List<String> origins,
  ) => api.setDeclaredSecret(name: name, value: value, origins: origins);

  @override
  Future<List<UiMcpServer>> mcpServers() => api.mcpServers();

  @override
  Stream<List<UiMcpServer>> watchMcpServers() => api.watchMcpServers();

  @override
  Future<void> saveMcpServer(UiMcpServerInput input) =>
      api.saveMcpServer(input: input);

  @override
  Future<void> saveAnytypeServer(UiAnytypeServerInput input) =>
      api.saveAnytypeServer(input: input);

  @override
  Future<List<UiJsGeneration>> jsGenerations() => api.jsGenerations();

  @override
  Future<UiJsVersion> jsVersion(int id) => api.jsVersion(id: id);

  @override
  Future<UiExportFile> exportJsPatch(int id) => api.exportJsPatch(id: id);

  @override
  Future<void> setJsGeneration(int? id) => api.setJsGeneration(id: id);

  @override
  Future<void> retryJsGeneration(int id) => api.retryJsGeneration(id: id);

  @override
  Future<void> removeMcpServer(String name) => api.removeMcpServer(name: name);

  @override
  Future<void> reconnectMcpServer(String name) =>
      api.reconnectMcpServer(name: name);

  @override
  Future<UiAnytypeFind> anytypeFind() => api.anytypeFind();

  @override
  Future<void> anytypeApprovalDone(String server, bool ok) =>
      api.anytypeApprovalDone(server: server, ok: ok);

  @override
  Future<void> setMcpReadOnlyAuto(String name, bool on, String? shown) =>
      api.setMcpReadOnlyAuto(name: name, on_: on, shown: shown);

  @override
  Future<List<UiToolView>> toolViews() => api.toolViews();

  @override
  @override
  Future<UiDiffSummary> diffSummary(UiDiffOf of) => api.diffSummary(of: of);

  @override
  Future<List<UiDiffFile>> diffFiles(UiDiffOf of, String digest, int from) =>
      api.diffFiles(of: of, digest: digest, from: from);

  @override
  Future<void> retryDiff(UiDiffOf of, String digest) =>
      api.retryDiff(of: of, digest: digest);

  @override
  Future<List<UiDiffLine>> diffChunk(UiDiffOf of, String digest, int chunk) =>
      api.diffChunk(of: of, digest: digest, chunk: chunk);

  @override
  Future<void> answerSkillProposal(String id, bool add) =>
      api.answerSkillProposal(id: id, add: add);

  @override
  Future<void> setExtensionActive(String name, String? version) =>
      api.setExtensionActive(name: name, version: version);

  @override
  Future<void> deleteExtension(String name, String? version) =>
      api.deleteExtension(name: name, version: version);

  @override
  Future<List<UiExtension>> extensions() => api.extensions();

  @override
  Stream<List<UiExtension>> watchExtensions() => api.watchExtensions();

  @override
  Future<String> instructions() => api.instructions();

  @override
  Future<void> setInstructions(String text) => api.setInstructions(text: text);

  @override
  Future<bool> hasPreupdateCopy() => api.hasPreupdateCopy();

  @override
  Future<UiStatus> restorePreupdateCopy() => api.restorePreupdateCopy();

  @override
  Future<UiMedia> media(String src, UiMediaKind kind) =>
      api.media(src: src, kind: kind);

  @override
  Future<UiOpenLink> openLink(String url) => api.openLink(url: url);

  @override
  Future<void> notificationTapped(String taskId, String key) =>
      api.notificationTapped(taskId: taskId, key: key);
}
