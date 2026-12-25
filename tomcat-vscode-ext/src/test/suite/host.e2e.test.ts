import * as assert from "node:assert/strict";
import * as path from "node:path";
import { captureWorkbenchArtifacts } from "./support/workbenchFindDriver";
import { en } from "../../shared/i18n/en";
import { assertSubagentJourney, assertWorkerDockJourney } from './support/subagentJourney';
import { assertSharedObservationFlow, assertWorktreeObservation } from "./support/sharedObservationScenario";
import { assertExternalHostObservation } from "./support/externalHostObservationScenario";
import { assertVersionMismatchRecovery } from "./support/versionMismatchScenario";
import { assertSharedServiceLifecycle } from "./support/windowsSharedServiceScenario";

import {
  assertOrdinaryFileMenus,
  assertPlanPreviewCustomEditorFlow,
  assertSessionSettingsLanguageFlow,
  assertSessionMenuDismissalFlow,
  assertPlanPreviewTablesFlow,
  assertInlineUserMessageEditFlow,
  assertOpenPlanRecovery,
  assertSessionFilesDockFlow,
  assertMessageQueueDocksFlow,
  assertWebviewCompletedPlanStaysInChat,
  assertWebviewPlanModeSwitchFlow,
  assertWebviewCompactControlFlow,
  assertWebviewPersistedMessageKindFlow,
  assertWebviewToolImageThumbnailFlow,
  assertWebviewAnswerCardFlow,
  assertWebviewAddModelsFlow,
  assertWebviewBootstrapDegradedFlow,
  assertWebviewDiffFlow,
  assertWebviewCompactDiffFlow,
  assertWebviewEditDisplayReplayFlow,
  assertWebviewReviewProgressFlow,
  assertWebviewAtMentionDirectoryAndWarningFlow,
  assertWebviewAtMentionReferenceFlow,
  assertMultiRootContextReferences,
  assertWebviewDraftForkPreservesReferenceFlow,
  assertWebviewFileDropReferenceFlow,
  assertWebviewPickContextFlow,
  assertWebviewRecoveryRejectionFlow,
  assertWebviewResumeCardFlow,
  assertWebviewRetryRecoveryFlow,
  assertAutomaticErrorRecoveryCountdown,
  assertRequestRetryAndPaginatedResume,
  assertWebviewGiantGroupLazyLoadFlow,
  assertLongConversationResidency,
  assertWebviewInterruptFlow,
  assertWebviewMultiSessionFlow,
  assertWebviewPlanToolUxFlow,
  assertWebviewReloadReplayFlow,
  assertWebviewSelectionReferenceFlow,
  assertWebviewInstructionInvocationFlow,
  assertWebviewSessionTitleFlow,
  assertWebviewSessionSwitchRestoreFlow,
  assertWebviewStickyHistoryFlow,
  assertWebviewStreamingFlow,
  assertTranscriptUiFlow,
  assertTranscriptRichRenderingFlow,
  assertTranscriptSwitchBackOrder,
  assertWebviewMaxReasoningAndLoadingGapFlow,
  getTomcatExtensionApi,
} from "./support/hostE2eScenario";

suite("Tomcat host E2E", () => {
  (process.env.TOMCAT_E2E_SHARED_LIFECYCLE === "1" ? test : test.skip)("shared service lifecycle: real task before window exit", async function () {
    this.timeout(120_000);
    await assertSharedServiceLifecycle(getTomcatExtensionApi);
  });

  (process.env.TOMCAT_E2E_VERSION_MISMATCH === "1" ? test : test.skip)("shared service version mismatch: explicit restart and recovery", async function () {
    this.timeout(120_000);
    await assertVersionMismatchRecovery(getTomcatExtensionApi);
  });

  (process.env.TOMCAT_E2E_EXTERNAL_OBSERVATION ? test : test.skip)("external host observation: existing host session and project boundary", async function () {
    this.timeout(240_000); // A peer devhost stays open while the answering window builds and starts.
    await assertExternalHostObservation(getTomcatExtensionApi);
  });

  (process.env.TOMCAT_E2E_REAL_OBSERVATION === "1" ? test : test.skip)("shared service observation: project-scoped, live and shared-input", async function () {
    this.timeout(180_000);
    await assertSharedObservationFlow(getTomcatExtensionApi);
  });

  (process.env.TOMCAT_E2E_REAL_OBSERVATION === "1" ? test : test.skip)("worktree observation: live task and read-only history after removal", async function () {
    this.timeout(120_000);
    await assertWorktreeObservation(getTomcatExtensionApi);
  });

  (process.env.TOMCAT_E2E_REAL_OBSERVATION === '1' ? test : test.skip)('real subagent: foreground stop, background reports and read-only child view', async function () {
    this.timeout(180_000);
    await assertSubagentJourney(await getTomcatExtensionApi());
  });

  (process.env.TOMCAT_E2E_REAL_OBSERVATION === '1' ? test : test.skip)('Worker dock and effort settings', async function () {
    this.timeout(150_000);
    await assertWorkerDockJourney(await getTomcatExtensionApi());
  });

  teardown(async function () {
    const directory = process.env.TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR;
    if (this.currentTest?.state !== "failed" || !directory) return;
    // Preserve the original assertion failure; a broken DOM bridge still needs
    // real renderer evidence, collected through the existing CDP capture path.
    const target = path.join(directory, `failure-${Date.now()}.png`);
    try {
      await captureWorkbenchArtifacts(target);
      console.log(`Failure artifacts for ${this.currentTest.fullTitle()}: ${target}`);
    } catch (error) {
      console.warn(`Secondary failure-artifact error (original failure retained): ${String(error)}`);
    }
  });

  test("ordinary file context menus add references from the editor and tab", async function () {
    this.timeout(90_000);
    await assertOrdinaryFileMenus(await getTomcatExtensionApi());
  });

  test("session menu dismissal: external clicks and session selection", async function () {
    this.timeout(90_000);
    await assertSessionMenuDismissalFlow(await getTomcatExtensionApi());
  });
  test("session pins and language: gear, bilingual controls, deletion and fixed review choices", async function () {
    this.timeout(180_000);
    await assertSessionSettingsLanguageFlow(await getTomcatExtensionApi());
  });
  test("tool images: thumbnail, original preview and reload", async function () {
    this.timeout(120_000);
    await assertWebviewToolImageThumbnailFlow(await getTomcatExtensionApi());
  });
  test("message queue docks: busy input, independent editing and Stop retention", async function () {
    this.timeout(180_000);
    await assertMessageQueueDocksFlow(await getTomcatExtensionApi());
  });
  test("plan preview tables: visible grid, overflow and source mapping", async function () {
    this.timeout(120_000);
    await assertPlanPreviewTablesFlow(await getTomcatExtensionApi());
  });

  test("session files dock: native complete diff, question retention and dirty protection", async function () {
    this.timeout(90_000);
    await assertSessionFilesDockFlow(await getTomcatExtensionApi());
  });
  (process.env.TOMCAT_E2E_PLAN_RECOVERY === "1" ? test : test.skip)("same open plan survives reconnect and editing a sent message", async function () {
    this.timeout(120_000);
    await assertOpenPlanRecovery(await getTomcatExtensionApi());
  });
  test("inline user-message edit keeps the main draft and reverts a running turn", async () => {
    const api = await getTomcatExtensionApi();
    await assertInlineUserMessageEditFlow(api);
  });
  (process.env.TOMCAT_VSCODE_TEST_BOOTSTRAP_LIST_MODELS_FAILURES === "1" ? test : test.skip)(
    "shows the connected-but-degraded bootstrap state and recovers after inline Retry",
    async () => {
      const api = await getTomcatExtensionApi();
      await assertWebviewBootstrapDegradedFlow(api);
    },
  );

  test("preserves an instruction invocation chip across draft reload, send and history", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewInstructionInvocationFlow(api);
  });

  test("lays out the webview composer without VS Code's default body padding", async () => {
    const api = await getTomcatExtensionApi();
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady();
    const snapshot = await api.__testing.captureWebviewDom();
    const surface = snapshot.composerControlMetrics["composer-surface"];
    const first = snapshot.composerControlMetrics["attachment-add"];
    assert.ok(surface && first, "expected measured composer controls");
    assert.ok(Math.abs(surface.left-15)<=1 && Math.abs(surface.right-15)<=1, JSON.stringify(surface));
    assert.ok(Math.abs(first.left-25)<=1, JSON.stringify(first));
  });

  test("interrupts an executing plan and resumes it in Chat", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewPlanModeSwitchFlow(api);
  });

  test("keeps the Composer in Chat after plan completion", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewCompletedPlanStaysInChat(api);
  });

  test("renders the .plan.md custom editor (hybrid default), mode switch, hot reload, and selection-to-chat", async function () {
    // Visual acceptance deliberately records four real window frames in this
    // already broad flow. Keep the regular timeout unchanged, but give that
    // explicitly requested I/O work enough room when screenshot mode is on.
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      this.timeout(90_000);
    }
    const api = await getTomcatExtensionApi();
    await assertPlanPreviewCustomEditorFlow(api);
  });

  test("adds a model through settings and uses it in the webview", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewAddModelsFlow(api);
  });

  test("keeps max reasoning and pre-stream loading states working in the webview", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewMaxReasoningAndLoadingGapFlow(api);
  });

  test("streams in the Tomcat webview", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewStreamingFlow(api);
  });

  test("applies edits from the Tomcat webview", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewDiffFlow(api);
  });

  test("replays single-file and multi-file edit cards after a webview reload", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewEditDisplayReplayFlow(api);
  });

  test("opens compact edit fragments together as read-only diffs", async function () {
    this.timeout(90_000);
    const api = await getTomcatExtensionApi();
    await assertWebviewCompactDiffFlow(api);
  });

  test("shows running review progress and settles into pass/fail rows", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewReviewProgressFlow(api);
  });

  test("request retry feedback and paginated Resume", async function () {
    this.timeout(120_000);
    await assertRequestRetryAndPaginatedResume(await getTomcatExtensionApi());
  });

  test("automatic error recovery countdown", async function () {
    this.timeout(360_000);
    await assertAutomaticErrorRecoveryCountdown(await getTomcatExtensionApi());
  });

  test("copy-forwards a failed same-session retry while preserving the failed chapter", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewRetryRecoveryFlow(api);
  });

  test("shows a rejected recovery reason inline on its restored error card", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewRecoveryRejectionFlow(api);
  });

  test("resumes a failed tool turn and preserves its completed error card", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewResumeCardFlow(api);
  });

  test("places the compact control beside new session with a visible layers icon", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewCompactControlFlow(api);
  });

  test("rehydrates steering, guard, and background message kinds with their distinct UI", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewPersistedMessageKindFlow(api);
  });

  test("renders ask_question answers in the Tomcat webview transcript", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewAnswerCardFlow(api);
  });

  test("renders transcript action rows and context groups in the Tomcat webview", async () => {
    const api = await getTomcatExtensionApi();
    await assertTranscriptUiFlow(api);
  });

  test("renders transcript markdown as rich code cards and clickable file paths", async () => {
    const api = await getTomcatExtensionApi();
    await assertTranscriptRichRenderingFlow(api);
  });

  test("keeps plan tool UX clean in the Tomcat webview transcript", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewPlanToolUxFlow(api);
  });

  test("keeps sticky user prompts aligned with historical turns in the Tomcat webview", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewStickyHistoryFlow(api);
  });

  test("resets interrupted Tomcat webview sessions back to send mode", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewInterruptFlow(api);
  });

  test("keeps multiple Tomcat webview sessions isolated", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewMultiSessionFlow(api);
  });

  test("restores plan cards and Ctx after switching sessions", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewSessionSwitchRestoreFlow(api);
  });

  test("replays plan history after a webview reload", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewReloadReplayFlow(api);
  });

  test("keeps transcript thinking and tool order stable after switching away and back", async () => {
    const api = await getTomcatExtensionApi();
    await assertTranscriptSwitchBackOrder(api);
  });

  test("releases ten history pages across ten session switches", async function () {
    this.timeout(120_000);
    await assertLongConversationResidency(await getTomcatExtensionApi());
  });

  test("lazy loads a giant historical tool group without rendering half a group", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewGiantGroupLazyLoadFlow(api);
  });

  test("preserves file targets across multi-root context references", async function () {
    this.timeout(120_000);
    await assertMultiRootContextReferences(await getTomcatExtensionApi());
  });

  test("adds editor selections to the webview composer and rehydrates them from history", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewSelectionReferenceFlow(api);
  });

  test("keeps repeated dropped file references in the webview composer", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewFileDropReferenceFlow(api);
  });

  test("keeps source draft references when creating a session", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewDraftForkPreservesReferenceFlow(api);
  });

  test("routes smart picker selections into attachments and context chips", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewPickContextFlow(api);
  });

  test("supports @ file search, inline chips, and replay after reload", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewAtMentionReferenceFlow(api);
  });

  test("supports @ directory search and no-workspace warning fallback", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewAtMentionDirectoryAndWarningFlow(api);
  });

  test("derives non-placeholder session titles from first webview prompt segments", async () => {
    const api = await getTomcatExtensionApi();
    await assertWebviewSessionTitleFlow(api);
  });

  test("self-heals one transient serve startup failure without showing setup", async function () {
    if (process.env.TOMCAT_EXPECT_TRANSIENT_SERVE_RECOVERY !== "1") {
      this.skip();
      return;
    }

    const api = await getTomcatExtensionApi();
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady();
    const deadline = Date.now() + 15_000;
    while (Date.now() < deadline && !api.__testing.getWebviewState().ready) {
      await new Promise((resolve) => setTimeout(resolve, 100));
    }

    assert.equal(api.__testing.getWebviewState().connectionStatus, "ready");
    assert.ok(
      !api.__testing
        .getPromptHistory()
        .some((prompt) => prompt.message.includes(en["host.failure.start"])),
      "a transient startup failure must recover silently instead of suggesting setup",
    );
  });

  test("connects when serve takes longer than the former handshake budget", async function () {
    if (process.env.TOMCAT_EXPECT_SLOW_HANDSHAKE !== "1") {
      this.skip();
      return;
    }

    this.timeout(35_000);
    const api = await getTomcatExtensionApi();
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady(25_000);

    assert.equal(api.__testing.getWebviewState().connectionStatus, "ready");
    assert.ok(
      !api.__testing
        .getPromptHistory()
        .some((prompt) => prompt.message.includes(en["host.failure.start"])),
      "a slow but healthy handshake must not be treated as a startup crash",
    );
  });
});
