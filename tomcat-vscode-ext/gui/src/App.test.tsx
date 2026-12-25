import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeAll, describe, expect, it, vi } from "vitest";

import { App } from "./App";
import { LocaleProvider } from "./i18n/LocaleProvider";
import { translate, type Locale } from "../../src/shared/i18n";
import { recoveryFixture } from "../../src/ui/webview/tests/errorRecoveryFixture";
import type {
  HostToWebviewFrame,
  VsCodeApiLike,
  WebviewCheckpoint,
  WebviewSessionSnapshot,
  WebviewStateSnapshot,
  WebviewTimelineItem,
} from "./types";

const SECOND_TURN_INPUT = "第二轮问题";
const THIRD_TURN_INPUT = "第三轮问题";
const SESSION_TITLE_INPUT = "帮我重构 session 列表";

vi.mock("./attachments/imagePipeline", () => ({
  prepareAttachment: vi.fn(
    async (raw: { filename: string | null; mimeType: string; sourcePath?: string | null }) => ({
      dataBase64: "c3R1Yg==",
      filename: raw.filename,
      mimeType: raw.mimeType,
      sourcePath: raw.sourcePath ?? null,
      warnings: [],
    }),
  ),
}));

function mount(initialState?: unknown, locale?: Locale) {
  const postMessage = vi.fn();
  let persistedState = initialState;
  const vscodeApi: VsCodeApiLike = {
    getState: vi.fn(() => persistedState),
    postMessage,
    setState: vi.fn((state) => {
      persistedState = state;
    }),
  };
  const view = render(<LocaleProvider locale={locale}><App vscodeApi={vscodeApi} /></LocaleProvider>);
  return {
    getPersistedState: () => persistedState,
    postMessage,
    unmount: view.unmount,
    rerenderLocale: (next: Locale) => view.rerender(<LocaleProvider locale={next}><App vscodeApi={vscodeApi} /></LocaleProvider>),
    vscodeApi,
  };
}

it("renders the foreground compaction flag even when it is the only snapshot change", async () => {
  const view = mount(undefined, "en");
  const snapshot = approvalDraftSnapshot("s1");
  Object.assign(snapshot.sessionViews.s1, {
    busy: true,
    timeline: [{ type: "message", kind: "user", id: "prompt", text: "Original input" }],
  });
  await emitState({ channel: "state", content: snapshot, messageId: "compact-idle" });
  expect(screen.queryByTestId("progress-row-label")).toBeNull();
  snapshot.sessionViews.s1.compacting = true;
  await emitState({ channel: "state", content: snapshot, messageId: "compact-active" });
  expect(screen.getByTestId("progress-row-label").textContent).toBe("Compacting context");
  view.rerenderLocale("zh-CN");
  expect(screen.getByTestId("progress-row-label").textContent).toBe("Context 压缩中");
  delete snapshot.sessionViews.s1.compacting;
  await emitState({ channel: "state", content: snapshot, messageId: "compact-ended" });
  expect(screen.getByTestId("progress-row-dots")).toBeTruthy();
  expect(screen.queryByTestId("progress-row-label")).toBeNull();
});

describe("request retry feedback", () => {
  it("projects only the active session's live attempt and removes it on idle", async () => {
    const { unmount } = mount(undefined, "en");
    const snapshot = approvalDraftSnapshot("s1");
    Object.assign(snapshot.sessionViews.s1, { busy: true, requestRetry: { attempt: 2, maxAttempts: 10 },
      timeline: [{ type: "message", kind: "user", id: "original", text: "Original input" }] });
    await emitState({ channel: "state", content: snapshot, messageId: "retry-live" });
    expect(screen.getByTestId("progress-row-label").textContent).toBe(translate("en", "progress.retrying", { attempt: 2, maxAttempts: 10 }));
    snapshot.activeSessionId = "s2";
    await emitState({ channel: "state", content: snapshot, messageId: "retry-other" });
    expect(screen.queryByTestId("progress-row-label")).toBeNull();
    snapshot.activeSessionId = "s1";
    snapshot.sessionViews.s1.requestRetry = { attempt: 3, maxAttempts: 10 };
    await emitState({ channel: "state", content: snapshot, messageId: "retry-return" });
    expect(screen.getAllByTestId("progress-row-label")).toHaveLength(1);
    expect(screen.getByTestId("progress-row-label").textContent).toBe(translate("en", "progress.retrying", { attempt: 3, maxAttempts: 10 }));
    Object.assign(snapshot.sessionViews.s1, { busy: false, requestRetry: undefined });
    await emitState({ channel: "state", content: snapshot, messageId: "retry-idle" });
    expect(screen.queryByTestId("progress-row")).toBeNull();
    unmount();
  });
});

describe("manual recovery App to Provider", () => {
  const cases: Array<{ name: string; overrides: Partial<WebviewSessionSnapshot> }> = [
    { name: "ordinary idle", overrides: {} },
    { name: "shared observed session", overrides: { access: "observe", ownedByThisFrontend: false } },
    { name: "pending command", overrides: { commandPending: true } },
    { name: "unready model", overrides: { modelReady: false } },
  ];
  for (const action of ["retry", "resume"] as const) it.each(cases)(`${action}: $name submits once and renders the real rejection`, async ({ overrides }) => {
    const f = recoveryFixture(action);
    const view = mount(undefined, "en");
    try {
      await f.failed();
      f.host.stateStore.setReady(true);
      Object.assign(f.host.stateStore.view().sessionViews.s1, { access: "control", ...overrides });
      if (overrides.access === "observe") f.host.initialized = { capabilities: ["shared_session_input"] };
      const rpc = action === "retry" ? f.retry : f.resume;
      rpc.mockRejectedValueOnce(new Error("busy"));
      if (overrides.commandPending) {
        f.time.advance(300_000);
        await new Promise<void>(resolve => setImmediate(resolve));
        expect(rpc).not.toHaveBeenCalled(); // Automatic recovery retains the stronger idle gate.
      }
      let handled = Promise.resolve();
      view.postMessage.mockImplementation(intent => {
        if (intent.type === "recoverErrorTurn") handled = f.provider.dispatchTestIntent(intent);
      });
      await emitState({ channel: "state", content: f.provider.currentState(), messageId: "provider-ready" });
      const button = screen.getByTestId("recover-error-turn");
      expect(button).toHaveProperty("disabled", false);
      await act(async () => { fireEvent.click(button); await handled; });
      expect(rpc).toHaveBeenCalledExactlyOnceWith("s1", ...(action === "retry" ? ["user-1"] : []));
      expect(action === "retry" ? f.resume : f.retry).not.toHaveBeenCalled();
      await emitState({ channel: "state", content: f.provider.currentState(), messageId: "provider-rejected" });
      const card = f.card();
      expect(card).toMatchObject({ recoveryAction: action, recoveryError: expect.any(String) });
      expect(screen.getByTestId("error-recovery-rejection").textContent).toBe(card?.type === "message" ? card.recoveryError : undefined);
      expect(screen.getByTestId("recover-error-turn")).toHaveProperty("disabled", false);
    } finally { view.unmount(); f.provider.dispose(); vi.restoreAllMocks(); }
  });

  it.each(["busy", "observe"] as const)("does not route an action from a %s session", async gate => {
    const f = recoveryFixture("resume");
    const view = mount(undefined, "en");
    try {
      f.host.stateStore.setReady(true);
      Object.assign(f.host.stateStore.view().sessionViews.s1, gate === "busy" ? { busy: true } : { access: "observe" });
      view.postMessage.mockImplementation(intent => {
        if (intent.type === "recoverErrorTurn") void f.provider.dispatchTestIntent(intent);
      });
      await emitState({ channel: "state", content: f.provider.currentState(), messageId: "provider-blocked" });
      if (gate === "busy") {
        const button = screen.getByTestId("recover-error-turn");
        expect(button).toHaveProperty("disabled", true);
        fireEvent.click(button);
      } else expect(screen.queryByTestId("recover-error-turn")).toBeNull();
      expect(view.postMessage.mock.calls.some(([intent]) => intent.type === "recoverErrorTurn")).toBe(false);
      expect(f.retry).not.toHaveBeenCalled(); expect(f.resume).not.toHaveBeenCalled();
    } finally { view.unmount(); f.provider.dispose(); vi.restoreAllMocks(); }
  });
});

describe("error recovery countdown projection", () => {
  it("routes cancel and immediate recovery from only the matching error card, retaining manual recovery after cancel", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    const session = snapshot.sessionViews.s1;
    session.busy = false;
    session.timeline = [
      { type: "message", kind: "user", id: "original", text: "Original input" },
      { type: "message", kind: "error", id: "old-error", text: "Earlier failure" },
      { type: "message", kind: "error", id: "error-1", text: "Current failure", recoveryAction: "resume" },
    ];
    session.errorRecovery = { errorId: "error-1", dueAt: Date.now() + 300_000 };
    await emitState({ channel: "state", content: snapshot, messageId: "scheduled" });
    expect(screen.getAllByTestId("error-recovery-countdown")).toHaveLength(1);
    fireEvent.click(screen.getByTestId("cancel-error-recovery"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "cancelErrorRecovery", data: { sessionId: "s1", ...session.errorRecovery } }));
    await emitState({ channel: "sessionView", content: { sessionId: "s1", view: createSessionSnapshot({ ...session, errorRecovery: undefined }) }, messageId: "cancelled" });
    expect(screen.queryByTestId("error-recovery-countdown")).toBeNull();
    fireEvent.click(screen.getByTestId("recover-error-turn"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "recoverErrorTurn", data: { sessionId: "s1", errorId: "error-1", action: "resume" } }));
    expect(screen.getByText("Current failure")).toBeTruthy();
  });
});

describe("read-only session observation", () => {
  it("uses the session directory for chat images without granting worktree access", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.mediaRoots = [{ fsPath: "/workspace", webviewBase: "vscode-webview://workspace" }];
    const session = snapshot.sessionViews.s1;
    session.cwd = "/workspace/pkg";
    session.timeline = [{ type: "message", id: "m", kind: "assistant", text: "![图](docs/图%201.png)" }];
    await emitState({ channel: "state", content: snapshot, messageId: "inside" });
    expect(screen.getByTestId("inline-image").getAttribute("src")).toBe("vscode-webview://workspace/pkg/docs/%E5%9B%BE%201.png");
    session.cwd = "/job/task";
    await emitState({ channel: "state", content: snapshot, messageId: "outside" });
    expect(screen.queryByTestId("inline-image")).toBeNull();
    fireEvent.click(screen.getByTestId("blocked-inline-image"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "openFile", data: expect.objectContaining({ path: "docs/图 1.png" }) }));
  });

  it("keeps Stop available with a draft when the worktree disappears", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.messageQueueSupported = snapshot.sharedInputSupported = true;
    const session = snapshot.sessionViews.s1;
    Object.assign(session, { access: "observe", busy: true, timeline: [] });
    await emitState({ channel: "state", content: snapshot, messageId: "live" });
    const draft = screen.getByTestId("composer-input");
    await act(async () => { fireEvent.paste(draft, { clipboardData: { getData: () => "unsent draft" } }); });
    session.cwdMissing = true;
    await emitState({ channel: "state", content: snapshot, messageId: "gone" });
    expect(draft.getAttribute("contenteditable")).toBe("false");
    expect(draft.textContent).toBe("unsent draft");
    fireEvent.click(screen.getByTestId("stop-button"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "interrupt", data: { sessionId: "s1" } }));
  });

  it("preserves queued edits and allows only deletion and Stop after worktree removal", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.messageQueueSupported = true;
    const session = snapshot.sessionViews.s1;
    session.busy = true;
    session.messageQueue = { paused: true, editingId: "a", items: ["a", "b"].map(userMessageId => ({
      userMessageId, text: `queued ${userMessageId}`, segments: [], attachments: [], status: "queued" as const,
    })) };
    await emitState({ channel: "state", content: snapshot, messageId: "edit" });
    const input = screen.getByTestId("queue-edit-composer-input");
    await act(async () => { fireEvent.paste(input, { clipboardData: { getData: () => " amended" } }); });
    session.cwdMissing = true;
    await emitState({ channel: "state", content: snapshot, messageId: "removed-edit" });
    expect(screen.getByTestId("queue-edit-composer-input").textContent).toContain("amended");
    expect(input.getAttribute("contenteditable")).toBe("false");
    expect(screen.queryByTestId("queue-send")).toBeNull();
    expect(screen.queryByTestId("queue-edit")).toBeNull();
    expect(screen.getAllByTestId("queue-delete")).toHaveLength(2);
    fireEvent.click(screen.getByTestId("queue-edit-stop-button"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "interrupt" }));
    session.busy = false;
    await emitState({ channel: "state", content: snapshot, messageId: "idle-edit" });
    expect(screen.getByTestId("queue-edit-send-button")).toHaveProperty("disabled", true);
    expect(input.textContent).toContain("amended");
  });

  it("keeps a failed historical edit when the missing-directory state arrives first", async () => {
    const { postMessage } = mount(undefined, "en");
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.rewindSupported = true;
    const session = snapshot.sessionViews.s1;
    session.timeline = ["old", "other"].map(id => ({ type: "message", id, kind: "user", text: id, rewindEligible: true }));
    await emitState({ channel: "state", content: snapshot, messageId: "before" });
    fireEvent.click(screen.getByText("old"));
    const input = screen.getByTestId("edit-composer-input");
    await act(async () => { fireEvent.paste(input, { clipboardData: { getData: () => " changed" } }); });
    fireEvent.click(screen.getByTestId("edit-send-button"));
    const request = postMessage.mock.calls.find(([m]) => m.type === "rewindAndResend")![0];
    session.cwdMissing = true;
    await emitState({ channel: "state", content: snapshot, messageId: "missing" });
    const errorDetail = translate("en", "session.cwdMissing");
    await emitState({ channel: "event", messageId: "failure", content: { type: "rewindAndResendResult", sessionId: "s1",
      requestId: request.messageId, success: false, error: "session_cwd_missing", errorDetail } });
    expect(screen.getByTestId("edit-composer-input").textContent).toContain("changed");
    expect(screen.getByTestId("inline-message-editor").textContent).toContain(errorDetail);
    expect(input.getAttribute("contenteditable")).toBe("false");
    expect(screen.getByTestId("edit-send-button")).toHaveProperty("disabled", true);
    expect(screen.queryByTestId("edit-user-message")).toBeNull();
  });

  it("disables input when the worktree disappears even with shared input", async () => {
    mount(undefined, "en");
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.sharedInputSupported = true;
    Object.assign(snapshot.sessionViews.s1, { access: "observe", busy: false, cwdMissing: true, timeline: [] });
    await emitState({ channel: "state", content: snapshot, messageId: "removed" });
    expect(screen.getByTestId("observer-notice").textContent).toBe(translate("en", "session.cwdMissing"));
    expect(screen.getByTestId("composer-input").getAttribute("contenteditable")).toBe("false");
  });
  it("names the current host rather than the session origin and hides the notice when idle", async () => {
    const { unmount } = mount(undefined, "en");
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.sharedInputSupported = true;
    Object.assign(snapshot.sessionViews.s1, {
      access: "observe", ownedByThisFrontend: false, busy: true,
      origin: { kind: "acp", clientName: "original host" },
    });
    for (const controllerName of ["multica-agent-sdk", "another host", null]) {
      snapshot.sessionViews.s1.controllerName = controllerName;
      await emitState({ channel: "state", content: snapshot, messageId: `host-${controllerName}` });
      expect(screen.getByTestId("observer-notice").textContent).toBe(controllerName
        ? translate("en", "session.runningIn", { host: controllerName })
        : translate("en", "session.runningElsewhere"));
    }
    snapshot.sessionViews.s1.busy = false;
    await emitState({ channel: "state", content: snapshot, messageId: "host-idle" });
    expect(screen.queryByTestId("observer-notice")).toBeNull();
    unmount();
  });
  it("keeps the existing question card answerable without enabling task controls", async () => {
    const { postMessage } = mount(undefined, "en");
    const snapshot = approvalDraftSnapshot("s1");
    Object.assign(snapshot.sessionViews.s1, { access: "observe", ownedByThisFrontend: false, busy: true });
    await emitState({ channel: "state", content: snapshot, messageId: "observer-question" });
    expect(screen.getByTestId("observer-notice").textContent).toBe(translate("en", "session.observerCanAnswer"));
    expect(screen.getByTestId("pending-question-panel")).toBeTruthy();
    expect(screen.getByTestId("composer-input").getAttribute("contenteditable")).toBe("false");
    expect(screen.getByTestId("stop-button")).toHaveProperty("disabled", true);
    expect(postMessage.mock.calls.some(([message]) => ["prompt", "interrupt", "buildPlan"].includes(message.type))).toBe(false);
  });
  it.each([false, true])("applies read/write gates by shared-input capability (%s) without blocking reading", async (sharedInputSupported) => {
    const { postMessage } = mount(undefined, "en");
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.messageQueueSupported = true;
    snapshot.rewindSupported = true;
    snapshot.sessionFilesSupported = true;
    snapshot.sharedInputSupported = sharedInputSupported;
    const host = snapshot.sessionViews.s1;
    Object.assign(host, {
      access: "observe", ownedByThisFrontend: false, busy: true,
      origin: { kind: "acp", clientName: "paperclip" },
      activePlan: { path: "/plan.md", planId: "plan-1", state: "pending" },
      checkpoints: [{ id: "ck-1", kind: "turn_end", createdAt: "2026-10-20T00:00:00Z", changedFiles: ["/workspace/a.ts"], messageAnchor: "answer", label: null }],
      timeline: [
        { type: "message", id: "host-prompt", kind: "user", text: "host prompt", rewindEligible: true },
        { type: "message", id: "answer", kind: "assistant", text: "already generated prefix" },
        { type: "message", id: "host-followup", kind: "user", text: "host follow-up", rewindEligible: true },
        { type: "tool", id: "plan-create", toolCallId: "call-plan", toolName: "create_plan", isError: false, status: "complete", summary: "created", planId: "plan-1", planPath: "/plan.md", planActivity: { kind: "create", stateAfter: "pending", title: "Host plan" } },
      ],
      sessionFiles: { sourceTurnId: "host-prompt", files: [{ path: "/workspace/a.ts", status: "modified", added: 1, removed: 1, restorable: true }] },
    });
    await emitState({ channel: "state", content: snapshot, messageId: "observing-busy" });
    expect(screen.getByTestId("observer-notice").textContent).toBe(sharedInputSupported ? translate("en", "session.runningElsewhere") : translate("en", "session.readOnlyFrom", { source: "paperclip" }));
    expect(screen.getByTestId("composer-input").getAttribute("contenteditable")).toBe(String(sharedInputSupported));
    expect(screen.getByTestId("stop-button")).toHaveProperty("disabled", !sharedInputSupported);
    expect(screen.getByTestId("mode-select")).toHaveProperty("disabled", true);
    expect(screen.getByTestId("model-select")).toHaveProperty("disabled", true);
    if (sharedInputSupported) {
      fireEvent.click(screen.getByTestId("stop-button"));
      expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "interrupt", data: { sessionId: "s1" } }));
      postMessage.mockClear();
    }
    host.busy = false;
    host.composerDraft = { text: "saved draft", segments: [{ type: "text", text: "saved draft" }] };
    await emitState({ channel: "state", content: snapshot, messageId: "observing-idle" });
    expect(screen.getByTestId("composer-input").textContent).toBe("saved draft");
    for (const id of ["send-button", "attachment-add", "mode-select", "model-select", "checkpoint-marker-button", "build-plan", "keep-all-files", "undo-all-files"]) {
      expect(screen.getByTestId(id)).toHaveProperty("disabled", !sharedInputSupported);
      if (!sharedInputSupported) fireEvent.click(screen.getByTestId(id));
    }
    if (sharedInputSupported) expect(screen.queryByTestId("observer-notice")).toBeNull();
    fireEvent.click(screen.getByText("host prompt"));
    expect(!!screen.queryByTestId("edit-user-message")).toBe(sharedInputSupported);
    if (!sharedInputSupported) {
      await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), { clipboardData: { getData: () => "must not edit" } }); });
      expect(screen.getByTestId("composer-input").textContent).toBe("saved draft");
    }
    expect(postMessage.mock.calls.some(([m]) => ["prompt", "interrupt", "setModel", "setPlanMode", "restoreCheckpoint", "buildPlan", "keepSessionFiles", "restoreSessionFiles"].includes(m.type))).toBe(false);
    fireEvent.click(screen.getByTestId("files-toggle"));
    expect(screen.getByTestId("undo-file")).toHaveProperty("disabled", !sharedInputSupported);
    fireEvent.click(screen.getByTestId("session-file-diff"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "openSessionFileDiff" }));
    expect(screen.getByTestId("new-session-button")).toHaveProperty("disabled", false);
    fireEvent.click(screen.getByTestId("session-select"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "listSessions" }));
    fireEvent.click(screen.getByTestId("session-select"));
    snapshot.activeSessionId = "s2";
    snapshot.sessionViews.s2.access = "control";
    await emitState({ channel: "state", content: snapshot, messageId: "own-session" });
    expect(screen.queryByTestId("observer-notice")).toBeNull();
    expect(screen.getByTestId("composer-input").getAttribute("contenteditable")).toBe("true");
    expect(screen.getByTestId("mode-select")).toHaveProperty("disabled", false);
  });
});

describe("chat locale continuity", () => {
  it("switches chrome without changing the current session, draft or technical terms", async () => {
    const f = mount(undefined, "en");
    const snapshot = approvalDraftSnapshot("s1");
    Object.assign(snapshot.sessionViews.s1, { timeline: [], contextRatio: 0.34, activePlan: { path: "/plan.md", planId: "p", state: "planning" } });
    await emitState({ channel: "state", content: snapshot, messageId: "locale-state" });
    const input = screen.getByTestId("composer-input");
    await act(async () => { fireEvent.paste(input, { clipboardData: { getData: () => "keep my unsent draft" } }); });
    const settings = screen.getByRole("button", { name: translate("en", "settings.title") });
    f.postMessage.mockClear();
    f.rerenderLocale("zh-CN");
    expect(screen.getByTestId("composer-input")).toBe(input);
    expect(input.textContent).toBe("keep my unsent draft");
    expect(screen.getByTestId("settings-button")).toBe(settings);
    expect(screen.getByTestId("mode-select").textContent).toContain("Chat");
    expect(screen.getByTestId("composer-notice-plan").textContent).toBe("Plan: planning");
    expect(screen.getByTestId("context-ratio").textContent).toBe("Ctx 34%");
    expect(document.documentElement.lang).toBe("zh-CN");
    expect(f.postMessage.mock.calls.some(([m]) => ["prompt", "newSession", "switchSession", "setModel"].includes(m.type))).toBe(false);
  });
});

describe("busy input and local queue acknowledgement", () => {
  it.each(["cancel", "save"] as const)("restores the correct normal action after %s for empty/nonempty drafts and busy/idle tasks", async action => {
    for (const busy of [true, false]) for (const text of ["", "keep this draft"]) {
      const { postMessage, unmount } = mount();
      const sessionId = "s1";
      const snapshot = approvalDraftSnapshot(sessionId); snapshot.messageQueueSupported = true;
      const session = snapshot.sessionViews[sessionId];
      Object.assign(session, { busy: true, timeline: [], pendingAttachments: [] });
      session.messageQueue = { paused: true, editingId: null, items: [{ userMessageId: "q", text: "queued", segments: [], attachments: [], status: "queued" }] };
      await emitState({ channel: "state", content: snapshot, messageId: "restore-before" });
      if (text) await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), { clipboardData: { getData: () => text } }); });
      const editor = screen.getByTestId("composer-input");
      session.messageQueue = { ...session.messageQueue, editingId: "q" };
      await emitState({ channel: "state", content: snapshot, messageId: "restore-edit" });
      session.busy = busy;
      await emitState({ channel: "state", content: snapshot, messageId: "restore-task-state" });
      expect(screen.queryByTestId("queue-edit-stop-button")).toBeNull();
      expect(screen.getByTestId("queue-edit-send-button").getAttribute("aria-label")).toBe("Save queued message");
      fireEvent.click(screen.getByTestId(action === "save" ? "queue-edit-send-button" : "queue-edit-cancel"));
      session.messageQueue = { ...session.messageQueue, editingId: null };
      await emitState({ channel: "state", content: snapshot, messageId: "restore-after" });
      expect(screen.getByTestId("composer-input")).toBe(editor);
      expect(editor.textContent).toBe(text); expect(document.activeElement).toBe(editor);
      const stop = busy && !text;
      expect(screen.queryByTestId(stop ? "send-button" : "stop-button")).toBeNull();
      expect(screen.getByTestId(stop ? "stop-button" : "send-button")).toHaveProperty("disabled", !busy && !text);
      expect(postMessage.mock.calls.some(([m]) => ["prompt", "interrupt", "rewindAndResend"].includes(m.type))).toBe(false);
      unmount();
    }
  });

  it.each(["cancel", "save"] as const)("queue composer %s restores the same main editor and its draft/attachments", async action => {
    const { postMessage } = mount(); const snapshot = approvalDraftSnapshot("s1"); snapshot.messageQueueSupported = true;
    const session = snapshot.sessionViews.s1;
    Object.assign(session, { timeline: [], busy: true, agentMode: "plan", model: "gpt-5.4" });
    session.pendingAttachments = [{ id: "main-file", kind: "file", filename: "main.pdf", label: "main.pdf", mimeType: "application/pdf", blobSha: "a".repeat(64) }];
    session.messageQueue = { paused: true, editingId: null, items: [{ userMessageId: "q1", text: "queued original", segments: [], attachments: [], status: "queued" }] };
    await emitState({ channel: "state", content: snapshot, messageId: "queue-composer-initial" });
    const main = screen.getByTestId("composer-input");
    await act(async () => { fireEvent.paste(main, { clipboardData: { getData: () => "unsent main draft" } }); });
    fireEvent.click(screen.getByTestId("queue-edit"));
    session.messageQueue = { ...session.messageQueue, editingId: "q1" };
    await emitState({ channel: "state", content: snapshot, messageId: "queue-composer-edit" });
    expect(screen.getByTestId("queue-editor").closest('[data-testid="composer-area"]')).toBeTruthy();
    expect(screen.getByTestId("queue-editor").closest('[data-testid="queue-row"]')).toBeNull();
    expect(screen.getByTestId("main-composer-draft")).toHaveProperty("hidden", true);
    expect(main.textContent).toBe("unsent main draft");
    expect(screen.getByTestId("main-composer-draft").querySelector('[aria-label="main.pdf"]')).toBeTruthy();
    expect(screen.getByTestId("queue-edit-mode-select").textContent).toContain("Plan");
    expect(screen.getByTestId("queue-edit-model-select").textContent).toContain("gpt-5.4");
    expect(screen.getByTestId("queue-edit-mode-select")).toHaveProperty("disabled", true);
    expect(screen.getByTestId("queue-edit-model-select")).toHaveProperty("disabled", true);
    await act(async () => { fireEvent.paste(screen.getByTestId("queue-edit-composer-input"), { clipboardData: { getData: () => " changed" } }); });
    fireEvent.click(screen.getByTestId(action === "save" ? "queue-edit-send-button" : "queue-edit-cancel"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "queueAction", data: expect.objectContaining({ action, userMessageId: "q1" }) }));
    expect(postMessage.mock.calls.some(([message]) => message.type === "prompt" || message.type === "steer")).toBe(false);
    session.messageQueue = { ...session.messageQueue, editingId: null };
    await emitState({ channel: "state", content: snapshot, messageId: "queue-composer-closed" });
    expect(screen.getByTestId("main-composer-draft")).toHaveProperty("hidden", false);
    expect(screen.getByTestId("composer-input")).toBe(main);
    expect(main.textContent).toBe("unsent main draft"); expect(document.activeElement).toBe(main);
  });

  it("unlocks busy input but locks configuration to the session and ignores double submit", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1"); snapshot.messageQueueSupported = true;
    Object.assign(snapshot.sessionViews.s1, { busy: true, timeline: [], agentMode: "plan", model: "gpt-5.4" });
    await emitState({ channel: "state", content: snapshot, messageId: "busy-queue" });
    expect(screen.getByTestId("composer-input").getAttribute("contenteditable")).toBe("true");
    expect(screen.getByTestId("mode-select")).toHaveProperty("disabled", true);
    expect(screen.getByTestId("model-select")).toHaveProperty("disabled", true);
    expect(screen.getByTestId("mode-select").textContent).toContain("Plan");
    expect(screen.getByTestId("model-select").textContent).toContain("gpt-5.4");
    expect(screen.getByTestId("stop-button")).toBeTruthy();
    await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), { clipboardData: { getData: () => "follow-up" } }); });
    expect(screen.queryByTestId("stop-button")).toBeNull();
    expect(screen.getByTestId("send-button").getAttribute("aria-label")).toBe("Queue message");
    fireEvent.click(screen.getByTestId("send-button")); fireEvent.click(screen.getByTestId("send-button"));
    const submits = postMessage.mock.calls.map(([m]) => m).filter(m => m.type === "prompt");
    expect(submits).toHaveLength(1);
    snapshot.sessionViews.s1.messageQueue = { paused: false, editingId: null, items: [{ userMessageId: submits[0].data.userMessageId, text: "follow-up", segments: [], attachments: [], status: "queued" }] };
    await emitState({ channel: "state", content: snapshot, messageId: "queued-ack" });
    expect(screen.getByTestId("composer-input").textContent).toBe("");
    expect(screen.getByTestId("messages-dock")).toBeTruthy();
    expect(screen.queryByTestId("send-button")).toBeNull();
    expect(screen.getByTestId("stop-button")).toBeTruthy();
  });
  it("keeps only a disabled Send while attachment work is pending and never auto-submits on completion", async () => {
    const { postMessage } = mount(); const snapshot = approvalDraftSnapshot("s1"); snapshot.messageQueueSupported = true; snapshot.sessionViews.s1.busy = true;
    await emitState({ channel: "state", content: snapshot, messageId: "cutoff" });
    await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), { clipboardData: { getData: () => "frozen" } }); });
    fireEvent.click(screen.getByTestId("attachment-add"));
    const prior = postMessage.mock.calls.map(([m]) => m).find(m => m.type === "pickContext").data.operationId;
    expect(screen.getByTestId("send-button")).toHaveProperty("disabled", true);
    expect(screen.queryByTestId("stop-button")).toBeNull();
    fireEvent.click(screen.getByTestId("send-button"));
    expect(postMessage.mock.calls.some(([m]) => m.type === "prompt")).toBe(false);
    await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), { clipboardData: { getData: () => " newer" } }); });
    fireEvent.click(screen.getByTestId("attachment-add"));
    const later = postMessage.mock.calls.map(([m]) => m).filter(m => m.type === "pickContext").at(-1).data.operationId;
    expect(later).not.toBe(prior);
    await emitState({ channel: "event", messageId: "prepared-prior", content: { type: "composerWorkResult", sessionId: "s1", operationId: prior, success: true, attachmentIds: ["prior-image"] } });
    expect(postMessage.mock.calls.some(([m]) => m.type === "prompt")).toBe(false);
    expect(screen.getByTestId("send-button")).toHaveProperty("disabled", true);
    expect(screen.getByTestId("composer-input").textContent).toContain("newer");
    await emitState({ channel: "event", messageId: "prepared-later", content: { type: "composerWorkResult", sessionId: "s1", operationId: later, success: true, attachmentIds: ["later-image"] } });
    expect(postMessage.mock.calls.some(([m]) => m.type === "prompt")).toBe(false);
    expect(screen.getByTestId("send-button")).toHaveProperty("disabled", false);
    fireEvent.click(screen.getByTestId("send-button"));
    const sent = postMessage.mock.calls.map(([m]) => m).find(m => m.type === "prompt");
    expect(sent.data.text).toBe("frozen newer");
    expect(postMessage.mock.calls.filter(([m]) => m.type === "prompt")).toHaveLength(1);
  });
  it("preparation failures preserve input and do not silently send only the text", async () => {
    const { postMessage } = mount(); const snapshot = approvalDraftSnapshot("s1"); snapshot.messageQueueSupported = true; snapshot.sessionViews.s1.busy = true;
    await emitState({ channel: "state", content: snapshot, messageId: "prepare-fail" });
    await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), { clipboardData: { getData: () => "keep input" } }); });
    fireEvent.click(screen.getByTestId("attachment-add"));
    const operationId = postMessage.mock.calls.map(([m]) => m).find(m => m.type === "pickContext").data.operationId;
    fireEvent.click(screen.getByTestId("send-button"));
    await emitState({ channel: "event", messageId: "failed-work", content: { type: "composerWorkResult", sessionId: "s1", operationId, success: false, error: "missing image" } });
    expect(postMessage.mock.calls.some(([m]) => m.type === "prompt")).toBe(false);
    expect(screen.getByTestId("composer-input").textContent).toBe("keep input");
  });
  it("a late local queue acknowledgement never clears newer input", async () => {
    const { postMessage } = mount(); const snapshot = approvalDraftSnapshot("s1"); snapshot.messageQueueSupported = true; snapshot.sessionViews.s1.busy = true;
    await emitState({ channel: "state", content: snapshot, messageId: "typing-queue" });
    await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), { clipboardData: { getData: () => "old" } }); });
    fireEvent.click(screen.getByTestId("send-button"));
    const submit = postMessage.mock.calls.map(([m]) => m).find(m => m.type === "prompt");
    await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), { clipboardData: { getData: () => " newer" } }); });
    snapshot.sessionViews.s1.messageQueue = { paused: false, editingId: null, items: [{ userMessageId: submit.data.userMessageId, text: "old", segments: [], attachments: [], status: "queued" }] };
    await emitState({ channel: "state", content: snapshot, messageId: "late-queue-ack" });
    expect(screen.getByTestId("composer-input").textContent).toContain("newer");
  });
});

describe("inline user-message editing in App", () => {
  it("does not expose editing for a read-only foreign session", async () => {
    mount();
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.rewindSupported = true;
    snapshot.sessionViews.s1.ownedByThisFrontend = false;
    snapshot.sessionViews.s1.access = "observe";
    snapshot.sessionViews.s1.timeline = [{type:"message",id:"foreign",kind:"user",text:"read-only prompt",rewindEligible:true}];
    await emitState({channel:"state",content:snapshot,messageId:"foreign-state"});
    fireEvent.click(screen.getByText("read-only prompt"));
    expect(screen.queryByTestId("edit-user-message")).toBeNull();
    expect(screen.queryByTestId("inline-message-editor")).toBeNull();
  });
  it("unlocks the main composer when history arrives before the resend result", async () => {
    mount();
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.rewindSupported = true;
    snapshot.sessionViews.s1.timeline = [{type:"message",id:"old",kind:"user",text:"old editable",rewindEligible:true}];
    await emitState({channel:"state",content:snapshot,messageId:"before-edit"});
    fireEvent.click(screen.getByText("old editable"));
    expect(screen.getByTestId("composer-input").getAttribute("contenteditable")).toBe("false");
    snapshot.sessionViews.s1.timeline = [{type:"message",id:"new",kind:"user",text:"replacement",rewindEligible:true}];
    await emitState({channel:"state",content:snapshot,messageId:"after-edit"});
    expect(screen.queryByTestId("inline-message-editor")).toBeNull();
    expect(screen.getByTestId("composer-input").getAttribute("contenteditable")).toBe("true");
  });
  it("keeps Stop usable while an old message is being edited", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.rewindSupported = true;
    snapshot.sessionViews.s1.busy = true;
    snapshot.sessionViews.s1.timeline = [{ type: "message", id: "old", kind: "user", text: "old editable", rewindEligible: true }];
    await emitState({ channel: "state", content: snapshot, messageId: "busy-edit" });
    fireEvent.click(screen.getByText("old editable"));
    const stop = screen.getByTestId("stop-button");
    expect((stop as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByTestId("edit-mode-select")).toHaveProperty("disabled", true);
    expect(screen.getByTestId("edit-model-select")).toHaveProperty("disabled", true);
    expect(screen.getByTestId("edit-composer-input").getAttribute("contenteditable")).toBe("true");
    expect(screen.getByTestId("edit-attachment-add")).toHaveProperty("disabled", false);
    const editor = screen.getByTestId("edit-composer-input");
    await act(async () => { fireEvent.paste(editor, { clipboardData: { getData: () => " amended" } }); });
    const editedText = editor.textContent;
    fireEvent(stop.firstElementChild ?? stop, new MouseEvent("pointerdown", { bubbles: true, button: 0 }));
    expect(screen.getByTestId("edit-composer-input")).toBe(editor);
    fireEvent.click(stop);
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "interrupt", data: { sessionId: "s1" } }));
    expect(screen.getByTestId("edit-composer-input").textContent).toBe(editedText);
    expect(screen.getByTestId("composer-input").getAttribute("contenteditable")).toBe("false");
    expect(postMessage.mock.calls.some(([message]) => message.type === "prompt")).toBe(false);
    expect(screen.getByTestId("edit-mode-select")).toHaveProperty("disabled", true);
    expect(screen.getByTestId("edit-model-select")).toHaveProperty("disabled", true);
    snapshot.sessionViews.s1.busy = false;
    snapshot.sessionViews.s1.agentMode = "plan";
    await emitState({ channel: "state", content: snapshot, messageId: "actually-stopped" });
    expect(screen.getByTestId("edit-composer-input")).toBe(editor);
    expect(editor.textContent).toBe(editedText);
    expect(screen.getByTestId("edit-mode-select")).toHaveProperty("disabled", false);
    expect(screen.getByTestId("edit-model-select")).toHaveProperty("disabled", false);
    expect(screen.getByTestId("edit-mode-select").textContent).toContain("Plan");
    expect(screen.getByTestId("composer-input").getAttribute("contenteditable")).toBe("false");
  });

  it("cancels the first edit when another user bubble is opened", async () => {
    mount();
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.rewindSupported = true;
    snapshot.sessionViews.s1.timeline = [
      { type: "message", id: "first", kind: "user", text: "First editable", rewindEligible: true },
      { type: "message", id: "second", kind: "user", text: "Second editable", rewindEligible: true },
    ];
    await emitState({channel:"state",content:snapshot,messageId:"switch-edit"});
    fireEvent.click(screen.getByText("First editable"));
    expect(screen.getByTestId("edit-composer-input").textContent).toBe("First editable");
    const second = screen.getByText("Second editable");
    fireEvent(second, new MouseEvent("pointerdown", {bubbles:true,button:0}));
    fireEvent.click(second);
    expect(screen.getAllByTestId("inline-message-editor")).toHaveLength(1);
    expect(screen.getByTestId("edit-composer-input").textContent).toBe("Second editable");
  });

  it("opens a historical composer without consuming the bottom draft", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.rewindSupported = true;
    snapshot.sessionViews.s1.timeline = [{type:"message",id:"editable",kind:"user",text:"Old request",rewindEligible:true}];
    snapshot.sessionViews.s1.composerDraft = {text:"Unsent main draft",segments:[{type:"text",text:"Unsent main draft"}]};
    await emitState({channel:"state",content:snapshot,messageId:"edit-state"});
    fireEvent.click(screen.getByText("Old request"));
    expect(screen.getByTestId("inline-message-editor")).toBeTruthy();
    expect(screen.getByTestId("edit-composer-input").textContent).toBe("Old request");
    expect(screen.getByTestId("composer-input").textContent).toBe("Unsent main draft");
    expect(screen.getByTestId("composer-input").getAttribute("contenteditable")).toBe("false");
    const before = postMessage.mock.calls.length;
    await act(async () => document.body.dispatchEvent(new MouseEvent("pointerdown",{bubbles:true,button:0})));
    expect(screen.queryByTestId("inline-message-editor")).toBeNull();
    expect(screen.getByTestId("composer-input").textContent).toBe("Unsent main draft");
    expect(postMessage.mock.calls.slice(before)).toEqual([]);
  });
});

describe("inline model configuration", () => {
  it("guides an empty window to Open Folder without failure actions, while preserving generic degraded recovery", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    const detail = translate("en", "bridge.workspaceRequired");
    await emitState({ channel: "state", content: {
      ...snapshot, activeSessionId: null, sessions: [], sessionViews: {}, ready: false,
      connectionStatus: "workspace_required",
    }, messageId: "workspace-required" });
    const loading = within(screen.getByTestId("loading-state"));
    expect(loading.getByText(detail)).toBeTruthy();
    expect(loading.queryByText(translate("en", "chat.degraded"))).toBeNull();
    expect(loading.queryByRole("alert")).toBeNull();
    expect(loading.queryByTestId("retry-connection")).toBeNull();
    expect(loading.queryByTestId("view-connection-logs")).toBeNull();
    expect(loading.getAllByRole("button")).toHaveLength(1);
    expect(screen.getByTestId("connection-chip").getAttribute("aria-label")).toBe(translate("en", "connection.ready"));
    expect(screen.getByTestId("connection-chip").classList.contains("tc-conn-light--connected")).toBe(true);
    expect(loading.getByRole("status").textContent).toBe(detail);
    expect(screen.getByTestId("loading-state").querySelector(".tc-spinner")).toBeNull();
    fireEvent.click(loading.getByRole("button", { name: translate("en", "host.action.openProjectFolder") }));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "openFolder" }));
    await emitState({ channel: "state", content: {
      ...snapshot, ready: false, connectionStatus: "degraded",
      connectionFailure: { kind: "bootstrap", detail: "unknown_session" },
    }, messageId: "real-bootstrap-error" });
    expect(loading.getByText(translate("en", "chat.degraded"))).toBeTruthy();
    expect(loading.getByTestId("retry-connection")).toBeTruthy();
    expect(loading.getByTestId("view-connection-logs")).toBeTruthy();
    expect(loading.queryByTestId("open-project-folder")).toBeNull();
  });

  it("offers the shared-service restart with its consequence instead of retry on version mismatch", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    const detail = translate("en", "bridge.serviceVersionMismatch", { running: "0.1.81", client: "0.1.82" });
    await emitState({ channel: "state", content: {
      ...snapshot, ready: false, connectionStatus: "failed",
      connectionFailure: { kind: "version_mismatch", detail },
    }, messageId: "version-mismatch" });
    expect(screen.getByRole("alert").textContent).toBe(detail);
    expect(screen.queryByTestId("retry-connection")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: translate("en", "host.action.restartSharedService") }));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "restartSharedService" }));
    fireEvent.click(screen.getByTestId("view-connection-logs"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "viewConnectionLogs" }));
    await emitState({ channel: "state", content: snapshot, messageId: "restart-recovered" });
    expect(screen.queryByTestId("restart-shared-service")).toBeNull();
  });

  it("shows an actionable failure without a spinner or a misleading setup card", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    await emitState({ channel: "state", content: { ...snapshot, ready: false, connectionStatus: "failed", connectionFailure: { kind: "deterministic_startup", detail: "config.toml is invalid" } }, messageId: "connection-failed" });
    expect(screen.getByRole("alert").textContent).toBe("config.toml is invalid");
    expect(screen.getByTestId("loading-state").querySelector(".tc-spinner")).toBeNull();
    expect(screen.queryByTestId("model-setup-card")).toBeNull();
    fireEvent.click(screen.getByTestId("retry-connection"));
    fireEvent.click(screen.getByTestId("view-connection-logs"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "retryConnection" }));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "viewConnectionLogs" }));
  });

  it("puts the setup card in the empty state of an unconfigured session and swaps in readiness without losing the draft", async () => {
    mount();
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.sessionViews.s1.timeline = [];
    snapshot.sessionViews.s1.composerDraft = { segments: [{ type: "text", text: "Keep this draft" }], text: "Keep this draft" };
    snapshot.sessionViews.s1.modelReady = false;
    await emitState({ channel: "state", content: snapshot, messageId: "not-configured" });
    expect(screen.getAllByTestId("model-setup-card")).toHaveLength(1);
    expect(within(screen.getByTestId("composer-footer")).queryByTestId("model-setup-card")).toBeNull();
    expect(screen.queryByText(translate("en", "chat.ready"))).toBeNull();
    await emitState({ channel: "state", content: { ...snapshot, sessionViews: { ...snapshot.sessionViews, s1: { ...snapshot.sessionViews.s1, modelReady: true } } }, messageId: "configured-empty" });
    expect(screen.queryByTestId("model-setup-card")).toBeNull();
    expect(screen.getByText(translate("en", "chat.ready"))).toBeTruthy();
    expect(screen.getByTestId("composer-input").textContent).toBe("Keep this draft");
  });

  it("keeps history, editable drafts, attachments, and model selection while blocking send; readiness alone unlocks it", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.modelAdminSupported = true;
    snapshot.sessionViews.s1.timeline = [{ type: "message", id: "old-message", kind: "user", text: "Existing conversation" }];
    snapshot.sessionViews.s1.composerDraft = { segments: [{ type: "text", text: "Keep this draft" }], text: "Keep this draft" };
    snapshot.sessionViews.s1.pendingAttachments = [{ id: "fixture", label: "draft.png", filename: "draft.png", kind: "image", mimeType: "image/png", bytes: 10, blobSha: "a".repeat(64) }];
    snapshot.sessionViews.s1.modelReady = false;
    await emitState({ channel: "state", content: snapshot, messageId: "blocked" });
    expect(screen.getAllByTestId("model-setup-card")).toHaveLength(1);
    expect(within(screen.getByTestId("composer-footer")).getByTestId("model-setup-card")).toBeTruthy();
    expect(screen.getByText("Existing conversation")).toBeTruthy();
    const editor = screen.getByTestId("composer-input");
    expect(editor.getAttribute("contenteditable")).toBe("true");
    expect(editor.textContent).toBe("Keep this draft");
    expect(screen.getByTestId("send-button")).toHaveProperty("disabled", true);
    expect(screen.getByTestId("model-select")).toHaveProperty("disabled", false);
    fireEvent.click(screen.getByTestId("send-button"));
    fireEvent.keyDown(editor, { key: "Enter" });
    expect(postMessage.mock.calls.some(([m]) => m.type === "prompt")).toBe(false);
    fireEvent.click(screen.getByTestId("configure-model"));
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "openSettings", data: { route: "models" } }));
    await emitState({ channel: "state", content: { ...snapshot, sessionViews: { ...snapshot.sessionViews, s1: { ...snapshot.sessionViews.s1, modelReady: true } } }, messageId: "configured" });
    expect(screen.queryByTestId("model-setup-card")).toBeNull();
    expect(editor.textContent).toBe("Keep this draft");
    expect(screen.getByTestId("send-button")).toHaveProperty("disabled", false);
    expect(postMessage.mock.calls.some(([m]) => m.type === "prompt")).toBe(false);
  });
});

describe("shared slash submission and command waiting", () => {
  const commands = ["reload", "install", "uninstall"].map((name) => ({name, usage:`/${name}`, summary:name}));
  const ready = async (session:Partial<WebviewSessionSnapshot> = {}, slashCommands = commands) => {
    const snapshot = approvalDraftSnapshot("s1");
    snapshot.sessionViews.s1.timeline = [];
    Object.assign(snapshot.sessionViews.s1, session);
    snapshot.slashCommands = slashCommands;
    await emitState({channel:"state",content:snapshot,messageId:"slash-ready"});
    return snapshot;
  };
  const submit = async (text:string) => {
    await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), {clipboardData:{getData:()=>text}}); });
    fireEvent.click(screen.getByTestId("send-button"));
  };
  it("completes /multica without executing and submits one local intent", async () => {
    const { postMessage } = mount(undefined, "en"); await ready();
    await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), {clipboardData:{getData:()=>"/mul"}}); });
    const option = screen.getByRole("option", {name:/\/multica/});
    await act(async () => { fireEvent.mouseDown(option); fireEvent.click(option); });
    expect(screen.getByTestId("composer-input").textContent).toBe("/multica ");
    expect(postMessage.mock.calls.some(([m]) => m.type === "enableMultica")).toBe(false);
    fireEvent.click(screen.getByTestId("send-button"));
    const messages = postMessage.mock.calls.map(([m])=>m);
    expect(messages.filter(m => m.type === "enableMultica")).toHaveLength(1);
    expect(messages[messages.findIndex(m => m.type === "enableMultica")-1]).toMatchObject({type:"syncComposerDraft", data:{text:""}});
    expect(messages.some(m => ["prompt","queueAction","restartSharedService","runSlashCommand"].includes(m.type))).toBe(false);
  });
  it.each(["/multica", "/multica now"])("only intercepts exact local text: %s", async text => {
    const { postMessage } = mount(); await ready(); await submit(text);
    expect(postMessage.mock.calls.some(([m])=>m.type === "enableMultica")).toBe(text === "/multica");
    expect(postMessage.mock.calls.some(([m])=>m.type === "prompt")).toBe(text !== "/multica");
  });
  it("does not switch Multica when an attachment is present", async () => {
    const {postMessage} = mount();
    await ready({pendingAttachments:[{id:"image",label:"image.png",blobSha:"a".repeat(64),filename:"image.png",kind:"image",mimeType:"image/png",bytes:10}]});
    await submit("/multica");
    expect(postMessage.mock.calls.some(([m])=>m.type === "enableMultica")).toBe(false);
  });
  it("offers restart only as text completion until Send is clicked", async () => {
    const { postMessage } = mount(undefined, "en"); await ready();
    await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), { clipboardData: { getData: () => "/" } }); });
    const group = screen.getByRole("group", { name: translate("en", "slash.terminal") });
    const option = within(group).getByRole("option", { name: /\/restart/ });
    expect(option.textContent).toContain(translate("en", "host.action.restartSharedService"));
    await act(async () => { fireEvent.mouseDown(option); fireEvent.click(option); });
    expect(screen.getByTestId("composer-input").textContent).toBe("/restart ");
    expect(postMessage.mock.calls.some(([m]) => ["restartSharedService", "prompt", "runSlashCommand"].includes(m.type))).toBe(false);
  });
  it.each(["/restart", "/restart "])("syncs the cleared draft before one host restart: %s", async (text) => {
    const { postMessage } = mount(); await ready(); await submit(text);
    const messages = postMessage.mock.calls.map(([m]) => m);
    expect(messages.filter(m => m.type === "restartSharedService")).toHaveLength(1);
    expect(messages[messages.findIndex(m => m.type === "restartSharedService") - 1]).toMatchObject({type:"syncComposerDraft", data:{sessionId:"s1", text:"", segments:[]}});
    expect(messages.some(m => ["prompt", "runSlashCommand", "queueAction"].includes(m.type))).toBe(false);
    expect(screen.getByTestId("composer-input").textContent).toBe("");
    await ready();
    expect(screen.getByTestId("composer-input").textContent).toBe("");
  });
  it("restarts directly while busy instead of queueing a prompt", async () => {
    const { postMessage } = mount();
    const snapshot = await ready({busy:true}); snapshot.messageQueueSupported = true;
    await emitState({channel:"state",content:snapshot,messageId:"busy-restart"});
    await submit("/restart");
    expect(postMessage.mock.calls.filter(([m]) => m.type === "restartSharedService")).toHaveLength(1);
    expect(postMessage.mock.calls.some(([m]) => ["prompt", "runSlashCommand", "queueAction"].includes(m.type))).toBe(false);
  });
  it.each(["/restart now", "/restart.txt"])("keeps non-exact restart text on the ordinary route: %s", async text => {
    const { postMessage } = mount(); await ready(); await submit(text);
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({type:"prompt",data:expect.objectContaining({text})}));
    expect(postMessage.mock.calls.some(([m]) => m.type === "restartSharedService")).toBe(false);
  });
  const restartResources: Array<[string, Partial<WebviewSessionSnapshot>]> = [
    ["reference", {composerDraft:{text:"/restart app.ts",segments:[{type:"text",text:"/restart "},{type:"reference",kind:"file",label:"app.ts",path:"app.ts"}]}}],
    ["instruction", {composerDraft:{text:"/restart",segments:[{type:"instruction",kind:"command",label:"/restart",resourceId:"command:.cursor/commands/restart.md"}]}}],
    ["attachment", {composerDraft:{text:"/restart",segments:[{type:"text",text:"/restart"}]},pendingAttachments:[{id:"image",label:"image.png",blobSha:"a".repeat(64),filename:"image.png",kind:"image",mimeType:"image/png",bytes:10}]}],
  ];
  it.each(restartResources)("does not steal restart with %s", async (_name, session) => {
    const { postMessage } = mount(); await ready(session);
    fireEvent.click(screen.getByTestId("send-button"));
    expect(postMessage.mock.calls.some(([m]) => m.type === "prompt")).toBe(true);
    expect(postMessage.mock.calls.some(([m]) => m.type === "restartSharedService")).toBe(false);
  });
  it("keeps restart disabled during attachment preparation", async () => {
    const { postMessage } = mount(); await ready();
    await act(async () => { fireEvent.paste(screen.getByTestId("composer-input"), {clipboardData:{getData:()=>"/restart"}}); });
    fireEvent.click(screen.getByTestId("attachment-add"));
    expect(screen.getByTestId("send-button")).toHaveProperty("disabled", true);
    fireEvent.click(screen.getByTestId("send-button"));
    expect(postMessage.mock.calls.some(([m]) => m.type === "restartSharedService")).toBe(false);
  });
  it("does not bypass missing model credentials for restart", async () => {
    const { postMessage } = mount(); await ready({modelReady:false}); await submit("/restart");
    expect(screen.getByTestId("send-button")).toHaveProperty("disabled", true);
    expect(postMessage.mock.calls.some(([m]) => m.type === "restartSharedService")).toBe(false);
  });
  it("does not offer the local restart command in the history editor", async () => {
    mount(undefined, "en");
    const snapshot = await ready({timeline:[{type:"message",id:"old",kind:"user",text:"Edit me",rewindEligible:true}]});
    snapshot.rewindSupported = true;
    await emitState({channel:"state",content:snapshot,messageId:"history-menu"});
    fireEvent.click(screen.getByText("Edit me"));
    const editor = screen.getByTestId("edit-composer-input");
    await act(async () => { fireEvent.keyDown(editor, {key:"a",ctrlKey:true}); });
    await act(async () => { fireEvent.paste(editor, {clipboardData:{getData:()=>"/"}}); });
    expect(editor.textContent).toBe("/");
    const menu = screen.getByTestId("slash-command-menu");
    expect(within(menu).getByText("/reload")).toBeTruthy();
    expect(within(menu).queryByText("/restart")).toBeNull();
    expect(within(menu).queryByText("/multica")).toBeNull();
  });
  it.each(["/reload", "/install './folder with space' agent"])("routes plain leading command without a transcript user message: %s", async (text) => {
    const {postMessage} = mount(); await ready(); await submit(text);
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({type:"runSlashCommand", data:{sessionId:"s1",text}}));
    expect(postMessage.mock.calls.some(([message]) => message.type === "prompt")).toBe(false);
    expect(screen.getByTestId("composer-input").textContent).toBe("");
  });
  it.each(["/foo x", "/model list", "/Users/me/a.txt", "help /reload"])("keeps ordinary messages: %s", async (text) => {
    const {postMessage} = mount(); await ready(); await submit(text);
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({type:"prompt",data:expect.objectContaining({text})}));
    expect(postMessage.mock.calls.some(([message]) => message.type === "runSlashCommand")).toBe(false);
  });
  it("does not steal a legacy-server prompt or a command carrying a reference", async () => {
    const first = mount(); await ready({}, []); await submit("/reload");
    expect(first.postMessage.mock.calls.some(([message]) => message.type === "prompt")).toBe(true);
    first.unmount();
    const second = mount(); await ready({composerDraft:{segments:[{type:"text",text:"/reload "},{type:"reference",kind:"file",label:"app.ts",path:"app.ts"}], text:"/reload app.ts"}});
    fireEvent.click(screen.getByTestId("send-button"));
    expect(second.postMessage.mock.calls.some(([message]) => message.type === "prompt")).toBe(true);
    expect(second.postMessage.mock.calls.some(([message]) => message.type === "runSlashCommand")).toBe(false);
  });
  it("does not send an attachment-only draft through the shared composer", async () => {
    const {postMessage}=mount();
    await ready({pendingAttachments:[{id:"image",label:"image.png",blobSha:"a".repeat(64),filename:"image.png",kind:"image",mimeType:"image/png",bytes:10}]});
    expect((screen.getByTestId("send-button") as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByTestId("send-button"));
    expect(postMessage.mock.calls.some(([message]) => message.type === "prompt")).toBe(false);
  });
  it("preserves attachment prompts, disables send and Build, and keeps Settings available while pending", async () => {
    const {postMessage} = mount();
    await ready({pendingAttachments:[{id:"attachment-1",label:"a.png",blobSha:"a".repeat(64),filename:"a.png",kind:"image",mimeType:"image/png",bytes:42}]});
    await submit("/reload");
    expect(postMessage.mock.calls.some(([message]) => message.type === "prompt")).toBe(true);
    await ready({commandPending:true, activePlan:{path:"/tmp/example.plan.md",planId:"plan-1",state:"pending"}, timeline:[{type:"tool", id:"plan-create",toolCallId:"call-plan",toolName:"create_plan",isError:false,status:"complete",summary:"created",planId:"plan-1",planPath:"/tmp/example.plan.md",planActivity:{kind:"create",stateAfter:"pending",title:"Plan"}}]});
    expect((screen.getByTestId("send-button") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("settings-button") as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByTestId("build-plan") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId("composer-notice-command").textContent).toContain("Processing command");
    await ready({commandPending:false});
    expect((screen.getByTestId("settings-button") as HTMLButtonElement).disabled).toBe(false);
  });
});

type StateTestSession = Partial<WebviewSessionSnapshot> &
  Pick<WebviewSessionSnapshot, "sessionId" | "timeline">;

function createSessionSnapshot(fixture: StateTestSession): WebviewSessionSnapshot {
  return {
    access: fixture.access,
    backgroundTasks: fixture.backgroundTasks,
    controllerName: fixture.controllerName,
    cwd: fixture.cwd,
    cwdMissing: fixture.cwdMissing,
    origin: fixture.origin,
    activePlan: fixture.activePlan ?? null,
    agentMode: fixture.agentMode ?? "chat",
    busy: fixture.busy ?? false,
    commandPending: fixture.commandPending,
    checkpoints: fixture.checkpoints,
    composerDraft: fixture.composerDraft,
    messageQueue: fixture.messageQueue,
    errorRecovery: fixture.errorRecovery,
    requestRetry: fixture.requestRetry,
    compacting: fixture.compacting,
    contextRatio: fixture.contextRatio,
    hasMoreHistory: fixture.hasMoreHistory,
    historyLoading: fixture.historyLoading,
    model: fixture.model,
    modelReady: fixture.modelReady,
    ownedByThisFrontend: fixture.ownedByThisFrontend ?? true,
    pendingAttachments: fixture.pendingAttachments ?? [],
    planTodos: fixture.planTodos ?? [],
    sessionId: fixture.sessionId,
    sessionTodos: fixture.sessionTodos ?? [],
    sessionFiles: fixture.sessionFiles,
    thinkingLevel: fixture.thinkingLevel,
    timeline: fixture.timeline,
  };
}

type StateTestFrame = {
  channel: "state";
  content: Omit<WebviewStateSnapshot, "modelAdminSupported" | "sessionViews"> & {
    modelAdminSupported?: boolean;
    sessionViews: Record<string, StateTestSession>;
  };
  messageId: string;
};

type TestFrame = StateTestFrame | Exclude<HostToWebviewFrame, { channel: "state" }>;

async function emitState(frame: TestFrame) {
  let normalizedFrame: HostToWebviewFrame;
  if (frame.channel === "state") {
    const sessionViews: Record<string, WebviewSessionSnapshot> = {};
    for (const [sessionId, session] of Object.entries(frame.content.sessionViews)) {
      sessionViews[sessionId] = createSessionSnapshot(session);
    }
    normalizedFrame = {
      ...frame,
      content: {
        modelAdminSupported: false,
        ...frame.content,
        sessionViews,
      },
    };
  } else {
    normalizedFrame = frame;
  }
  await act(async () => {
    window.dispatchEvent(new MessageEvent("message", { data: normalizedFrame }));
  });
}

async function emitReadySessionState(
  sessionId = "s1",
  contextRatio: number | null = null,
) {
  await emitState({
    channel: "state",
    content: {
      activeSessionId: sessionId,
      availableModels: ["gpt-5.4"],
      ready: true,
      sessions: [
        {
          busy: false,
          isCurrent: true,
          ownedByThisFrontend: true,
          sessionId,
          title: null,
          updatedAt: 1,
        },
      ],
      sessionViews: {
        [sessionId]: {
          busy: false,
          contextRatio,
          hasMoreHistory: false,
          historyLoading: false,
          model: "gpt-5.4",
          ownedByThisFrontend: true,
          pendingAttachments: [],
          activePlan: null,
          agentMode: "chat",
          sessionId,
          thinkingLevel: "high",
          timeline: [],
        },
      },
    },
    messageId: `state-ready-${sessionId}`,
  });
}

function approvalDraftSnapshot(activeSessionId: "s1" | "s2"): WebviewStateSnapshot {
  const session = (sessionId: "s1" | "s2", timeline: WebviewStateSnapshot["sessionViews"][string]["timeline"]) => ({
    busy: false,
    checkpoints: [],
    composerDraft: { segments: [], text: "" },
    contextRatio: null,
    hasMoreHistory: false,
    historyLoading: false,
    model: "gpt-5.4",
    ownedByThisFrontend: true,
    pendingAttachments: [],
    activePlan: null,
    agentMode: "chat" as const,
    planTodos: [],
    sessionId,
    sessionTodos: [],
    thinkingLevel: "high",
    timeline,
  });
  return {
    activeSessionId,
    availableModelCapabilities: {},
    availableModelReasoningLevels: {},
    availableModels: ["gpt-5.4"],
    mediaRoots: [],
    modelAdminSupported: false,
    ready: true,
    sessions: ["s1", "s2"].map((sessionId) => ({
      busy: false,
      isCurrent: sessionId === activeSessionId,
      ownedByThisFrontend: true,
      sessionId,
      title: sessionId,
      updatedAt: 1,
    })),
    sessionViews: {
      s1: session("s1", [{
        id: "approval-draft-1",
        live: true,
        request: {
          questions: [{
            id: "q-draft",
            options: [
              { id: "yes", label: "Yes", recommended: true },
              { id: "no", label: "No" },
            ],
            prompt: "Keep this answer draft?",
          }],
          requestId: "request-draft-1",
          responseEvent: "response-draft-1",
        },
        resolved: false,
        sessionId: "s1",
        type: "approval",
      }]),
      s2: session("s2", []),
    },
  };
}

async function emitCheckpointSessionState(
  timeline: WebviewTimelineItem[],
  checkpoints: WebviewCheckpoint[] = [],
  sessionId = "s1",
) {
  await emitState({
    channel: "state",
    content: {
      activeSessionId: sessionId,
      availableModels: ["gpt-5.4"],
      ready: true,
      sessions: [
        {
          busy: false,
          isCurrent: true,
          ownedByThisFrontend: true,
          sessionId,
          title: null,
          updatedAt: 1,
        },
      ],
      sessionViews: {
        [sessionId]: {
          busy: false,
          checkpoints,
          contextRatio: null,
          hasMoreHistory: false,
          historyLoading: false,
          model: "gpt-5.4",
          ownedByThisFrontend: true,
          pendingAttachments: [],
          activePlan: null,
          agentMode: "chat",
          sessionId,
          thinkingLevel: "high",
          timeline,
        },
      },
    },
    messageId: `checkpoint-state-${sessionId}-${timeline.length}-${checkpoints.length}`,
  });
}

async function emitTranscriptSessionState({
  busy,
  messageId,
  sessionId = "s1",
  timeline,
}: {
  busy: boolean;
  messageId: string;
  sessionId?: string;
  timeline: WebviewTimelineItem[];
}) {
  await emitState({
    channel: "state",
    content: {
      activeSessionId: sessionId,
      availableModels: ["gpt-5.4"],
      ready: true,
      sessions: [
        {
          busy,
          isCurrent: true,
          ownedByThisFrontend: true,
          sessionId,
          title: null,
          updatedAt: 1,
        },
      ],
      sessionViews: {
        [sessionId]: {
          busy,
          contextRatio: null,
          hasMoreHistory: false,
          historyLoading: false,
          model: "gpt-5.4",
          ownedByThisFrontend: true,
          pendingAttachments: [],
          activePlan: null,
          agentMode: "chat",
          sessionId,
          thinkingLevel: "high",
          timeline,
        },
      },
    },
    messageId,
  });
}

beforeAll(() => {
  const emptyRect = () => ({
    bottom: 0,
    height: 0,
    left: 0,
    right: 0,
    toJSON() {
      return {};
    },
    top: 0,
    width: 0,
    x: 0,
    y: 0,
  });
  Object.defineProperty(Range.prototype, "getBoundingClientRect", {
    configurable: true,
    value: emptyRect,
  });
  Object.defineProperty(Range.prototype, "getClientRects", {
    configurable: true,
    value: () => [],
  });
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
    configurable: true,
    value: vi.fn(),
  });
});

function mockScrollableTranscript({
  scrollHeight,
  scrollTop,
  userBottom,
  userTop,
}: {
  scrollHeight: number;
  scrollTop: number;
  userBottom: number;
  userTop: number;
}) {
  const stream = screen.getByTestId("stream-container");
  const transcript = screen.getByTestId("transcript");
  const userMessage = screen
    .getAllByTestId("message-block")
    .find((node) => node.getAttribute("data-kind") === "user");

  if (!userMessage) {
    throw new Error("Expected a user message in the transcript");
  }

  Object.defineProperty(stream, "clientHeight", {
    configurable: true,
    get: () => 100,
  });
  Object.defineProperty(stream, "scrollHeight", {
    configurable: true,
    get: () => scrollHeight,
  });
  Object.defineProperty(stream, "scrollTop", {
    configurable: true,
    get: () => scrollTop,
  });
  Object.defineProperty(transcript, "scrollHeight", {
    configurable: true,
    get: () => scrollHeight,
  });

  (stream as HTMLElement).getBoundingClientRect = vi.fn(
    () =>
      ({
        top: 0,
        bottom: 100,
        height: 100,
        left: 0,
        right: 0,
        width: 0,
        x: 0,
        y: 0,
      }) as DOMRect,
  );
  (transcript as HTMLElement).getBoundingClientRect = vi.fn(
    () =>
      ({
        top: -scrollTop,
        bottom: scrollHeight - scrollTop,
        height: scrollHeight,
        left: 0,
        right: 0,
        width: 0,
        x: 0,
        y: -scrollTop,
      }) as DOMRect,
  );
  (userMessage as HTMLElement).getBoundingClientRect = vi.fn(
    () =>
      ({
        top: userTop,
        bottom: userBottom,
        height: userBottom - userTop,
        left: 0,
        right: 0,
        width: 0,
        x: 0,
        y: userTop,
      }) as DOMRect,
  );
}

function mockScrollableTranscriptUsers({
  metrics,
  scrollHeight,
  users,
}: {
  metrics: { scrollTop: number };
  scrollHeight: number;
  users: Array<{ bottom: number; id: string; top: number }>;
}) {
  const stream = screen.getByTestId("stream-container");
  const transcript = screen.getByTestId("transcript");
  const userMessages = screen
    .getAllByTestId("message-block")
    .filter((node) => node.getAttribute("data-kind") === "user");

  Object.defineProperty(stream, "clientHeight", {
    configurable: true,
    get: () => 100,
  });
  Object.defineProperty(stream, "scrollHeight", {
    configurable: true,
    get: () => scrollHeight,
  });
  Object.defineProperty(stream, "scrollTop", {
    configurable: true,
    get: () => metrics.scrollTop,
  });
  Object.defineProperty(transcript, "scrollHeight", {
    configurable: true,
    get: () => scrollHeight,
  });

  (stream as HTMLElement).getBoundingClientRect = vi.fn(
    () =>
      ({
        top: 0,
        bottom: 100,
        height: 100,
        left: 0,
        right: 0,
        width: 0,
        x: 0,
        y: 0,
      }) as DOMRect,
  );
  (transcript as HTMLElement).getBoundingClientRect = vi.fn(
    () =>
      ({
        top: -metrics.scrollTop,
        bottom: scrollHeight - metrics.scrollTop,
        height: scrollHeight,
        left: 0,
        right: 0,
        width: 0,
        x: 0,
        y: -metrics.scrollTop,
      }) as DOMRect,
  );

  for (const userMessage of userMessages) {
    const id = userMessage.getAttribute("data-message-id");
    const metric = users.find((entry) => entry.id === id);
    if (!metric) {
      continue;
    }
    (userMessage as HTMLElement).getBoundingClientRect = vi.fn(
      () =>
        ({
          top: metric.top - metrics.scrollTop,
          bottom: metric.bottom - metrics.scrollTop,
          height: metric.bottom - metric.top,
          left: 0,
          right: 0,
          width: 0,
          x: 0,
          y: metric.top - metrics.scrollTop,
        }) as DOMRect,
    );
  }
}

describe("Tomcat webview App", () => {
  it("routes View diff using the displayed session when tool call IDs repeat", async () => {
    const { postMessage } = mount();
    for (const activeSessionId of ["s1", "s2"] as const) {
      const snapshot = approvalDraftSnapshot(activeSessionId);
      for (const sessionId of ["s1", "s2"] as const) {
        snapshot.sessionViews[sessionId].timeline = [{
          id: "tool-shared-id",
          toolCallId: "shared-call",
          toolName: "edit",
          type: "tool",
          status: "complete",
          isError: false,
          display: { kind: "file", file: `/workspace/${sessionId}.ts` },
          diff: [
            { tag: "gap", text: "omitted" },
            { tag: "del", text: `old ${sessionId}`, oldLine: 25 },
            { tag: "add", text: `new ${sessionId}`, newLine: 25 },
          ],
        }];
      }
      await emitState({ channel: "state", content: snapshot, messageId: `diff-${activeSessionId}` });
      postMessage.mockClear();
      fireEvent.click(screen.getByTestId("tool-row-open-diff"));
      expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({
        type: "openDiff",
        data: { sessionId: activeSessionId, toolCallId: "shared-call" },
      }));
      expect(postMessage.mock.calls.some(([message]) => message.type === "openFile")).toBe(false);
    }
  });

  it("shows a loading state while serve is connecting", async () => {
    mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: null,
        availableModels: [],
        ready: false,
        sessions: [],
        sessionViews: {},
      },
      messageId: "state-loading",
    });

    expect(screen.getByTestId("loading-state").textContent).toContain(
      "Connecting",
    );
    expect(screen.queryByText("No active Tomcat session")).toBeNull();
    expect(
      screen.getByTestId("connection-chip").getAttribute("aria-label"),
    ).toContain("Connecting");
    expect(screen.getByTestId("connection-chip").className).toContain(
      "tc-conn-light--connecting",
    );
  });

  it("shows Ready to chat when connected but no active session", async () => {
    mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: null,
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [],
        sessionViews: {},
      },
      messageId: "state-ready-empty",
    });

    expect(screen.getByText("Ready to chat")).toBeTruthy();
    expect(screen.queryByText("No active Tomcat session")).toBeNull();
    expect(screen.queryByTestId("loading-state")).toBeNull();
  });

  it("distinguishes an automatic reconnection from the first connection", async () => {
    mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: null,
        availableModels: [],
        connectionStatus: "reconnecting",
        ready: false,
        sessions: [],
        sessionViews: {},
      },
      messageId: "state-reconnecting",
    });

    expect(screen.getByTestId("loading-state").textContent).toContain(
      "Reconnecting",
    );
    expect(
      screen.getByTestId("connection-chip").getAttribute("aria-label"),
    ).toContain("Reconnecting");
  });

  it("renders a history-only approval inline without opening the sticky answer panel", async () => {
    mount();
    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [{
          busy: true,
          isCurrent: true,
          ownedByThisFrontend: true,
          sessionId: "s1",
          title: null,
          updatedAt: 1,
        }],
        sessionViews: {
          s1: {
            sessionId: "s1",
            timeline: [{
              id: "history-approval",
              live: false,
              request: {
                questions: [{
                  id: "q1",
                  options: [{ id: "yes", label: "Yes", recommended: true }],
                  prompt: "Proceed?",
                }],
                requestId: "",
                responseEvent: "",
              },
              resolved: false,
              sessionId: "s1",
              type: "approval",
            }],
          },
        },
      },
      messageId: "history-only-approval",
    });

    expect(screen.getByTestId("approval-card-restoring")).toBeTruthy();
    expect(screen.queryByTestId("pending-question-panel")).toBeNull();
  });

  it("renders one asking-question row and its live sticky answer panel", async () => {
    mount();
    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [{
          busy: true,
          isCurrent: true,
          ownedByThisFrontend: true,
          sessionId: "s1",
          title: null,
          updatedAt: 1,
        }],
        sessionViews: {
          s1: {
            busy: true,
            sessionId: "s1",
            timeline: [
              {
                id: "ask-call-live",
                isError: false,
                status: "running",
                toolCallId: "ask-call-live",
                toolName: "ask_question",
                type: "tool",
              },
              {
                id: "approval:ask-call-live",
                live: true,
                request: {
                  questions: [{
                    id: "q1",
                    options: [{ id: "yes", label: "Yes", recommended: true }],
                    prompt: "Proceed?",
                  }],
                  requestId: "request-live",
                  responseEvent: "plan.ask_question.response.request-live",
                  toolCallId: "ask-call-live",
                },
                resolved: false,
                sessionId: "s1",
                type: "approval",
              },
            ],
          },
        },
      },
      messageId: "ask-question-live",
    });

    expect(screen.getAllByText("Asking question")).toHaveLength(1);
    expect(screen.getByTestId("pending-question-panel")).toBeTruthy();
    expect(screen.getByText("Proceed?")).toBeTruthy();
  });

  it("hides the context label until the first measured usage arrives", async () => {
    mount();
    expect(screen.getByTestId("context-ratio").textContent).toBe("");

    await emitReadySessionState();
    expect(screen.getByTestId("context-ratio").textContent).toBe("");

    await emitReadySessionState("s1", 0.6);

    expect(screen.getByTestId("context-ratio").textContent).toBe("Ctx 60%");
  });

  it("renders transcript timeline, plan UI, attachments, and context ratio", async () => {
    const { postMessage } = mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4", "claude-4.6-sonnet"],
        availableModelReasoningLevels: {
          "claude-4.6-sonnet": ["low", "medium", "high", "max"],
          "gpt-5.4": ["low", "medium", "high", "xhigh"],
        },
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: 0.42,
            hasMoreHistory: true,
            historyLoading: true,
            model: "gpt-5.4",
            thinkingLevel: "high",
            ownedByThisFrontend: true,
            pendingAttachments: [
              {
                blobSha: "a".repeat(64),
                bytes: 3,
                filename: "README.md",
                id: "att-1",
                kind: "file",
                label: "README.md",
                mimeType: "text/markdown",
                path: "/workspace/README.md",
              },
            ],
            planTodos: [
              {
                content: "Audit transcript rendering",
                id: "todo-1",
                status: "pending",
              },
              {
                content: "Render update_plan rows",
                id: "todo-2",
                status: "pending",
              },
            ],
            activePlan: {
              path: "/workspace/login-refactor.plan.md",
              planId: "plan-1",
              state: "planning",
            },
            agentMode: "plan",
            sessionId: "s1",
            sessionTodos: [],
            timeline: [
              {
                coveredCount: 12,
                id: "boundary-1",
                summary: "Earlier turns were compacted.",
                type: "boundary",
              },
              { id: "m2", text: "thinking...", type: "thinking" },
              { id: "m1", kind: "assistant", text: "hello", type: "message" },
              {
                display: { file: "src/app.ts", kind: "file" },
                diffStat: { added: 1, removed: 1 },
                id: "tool-card-1",
                isError: false,
                status: "complete",
                summary: "updated file",
                toolCallId: "tool-1",
                toolName: "edit",
                type: "tool",
              },
              {
                args: {
                  goal: "Login refactor plan",
                  path: "/workspace/login-refactor.plan.md",
                  todos: [
                    {
                      content: "Audit transcript rendering",
                      id: "todo-1",
                      status: "pending",
                    },
                    {
                      content: "Render update_plan rows",
                      id: "todo-2",
                      status: "pending",
                    },
                  ],
                },
                id: "plan-create-1",
                isError: false,
                planActivity: {
                  completed: 0,
                  kind: "create",
                  stateAfter: "planning",
                  title: "Login refactor plan",
                  total: 2,
                },
                planPath: "/workspace/login-refactor.plan.md",
                planId: "plan-1",
                status: "complete",
                summary:
                  '{"plan_id":"plan-1","path":"/workspace/login-refactor.plan.md","state":"planning"}',
                toolCallId: "tc-plan-create-1",
                toolName: "create_plan",
                type: "tool",
              },
              {
                id: "approval-1",
                live: true,
                request: {
                  questions: [
                    {
                      id: "q1",
                      options: [
                        { id: "yes", label: "Yes", recommended: true },
                        { id: "no", label: "No" },
                      ],
                      prompt: "Proceed?",
                    },
                  ],
                  requestId: "r1",
                  responseEvent: "response",
                },
                resolved: false,
                sessionId: "s1",
                type: "approval",
              },
            ],
          },
        },
      },
      messageId: "state-1",
    });

    expect(screen.getByText("hello")).toBeTruthy();
    expect(screen.getByTestId("history-loader").textContent).toContain(
      "Loading earlier",
    );
    expect(screen.getByTestId("boundary-block").textContent).toContain(
      "Earlier history summary",
    );
    expect(screen.getByTestId("thinking-summary").textContent).toContain(
      "thinking...",
    );
    expect(screen.queryByTestId("thinking-body")).toBeNull();
    fireEvent.click(screen.getByTestId("thinking-toggle"));
    expect(screen.getByTestId("thinking-body").textContent).toContain(
      "thinking...",
    );
    expect(screen.getByText("Questions")).toBeTruthy();
    expect(screen.getByText("Proceed?")).toBeTruthy();
    expect(screen.getByTestId("file-chip").textContent).toContain("app.ts");
    expect(screen.queryByTestId("tool-row-open-diff")).toBeNull();
    fireEvent.click(screen.getByTestId("session-select"));
    expect(screen.getByTestId("session-option").textContent).toContain(
      "New session",
    );
    expect(screen.queryByLabelText("Close active session")).toBeNull();
    expect(screen.getByTestId("plan-card").textContent).toContain(
      "login-refactor.plan.md",
    );
    expect(screen.getByTestId("build-plan").textContent).toContain("Build");
    expect(screen.getByTestId("attachment-chip").getAttribute("aria-label")).toContain(
      "README.md",
    );
    expect(screen.getByTestId("context-ratio").textContent).toContain(
      "Ctx 42%",
    );
  });

  it("forwards a plan card build-model selection as a setBuildModel intent", async () => {
    const { postMessage } = mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4", "claude-4.6-sonnet"],
        buildModel: "",
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            ownedByThisFrontend: true,
            pendingAttachments: [],
            planTodos: [],
            sessionTodos: [],
            activePlan: {
              path: "/workspace/login-refactor.plan.md",
              planId: "plan-1",
              state: "planning",
            },
            agentMode: "plan",
            sessionId: "s1",
            timeline: [
              {
                args: {
                  goal: "Login refactor plan",
                  path: "/workspace/login-refactor.plan.md",
                  todos: [
                    {
                      content: "Audit transcript rendering",
                      id: "todo-1",
                      status: "pending",
                    },
                  ],
                },
                id: "plan-create-1",
                isError: false,
                planActivity: {
                  completed: 0,
                  kind: "create",
                  stateAfter: "planning",
                  title: "Login refactor plan",
                  total: 1,
                },
                planPath: "/workspace/login-refactor.plan.md",
                planId: "plan-1",
                status: "complete",
                summary:
                  '{"plan_id":"plan-1","path":"/workspace/login-refactor.plan.md","state":"planning"}',
                toolCallId: "tc-plan-create-1",
                toolName: "create_plan",
                type: "tool",
              },
            ],
          },
        },
      },
      messageId: "state-build-model",
    });

    fireEvent.click(screen.getByTestId("plan-card-build-model"));
    fireEvent.click(
      screen
        .getAllByTestId("model-option")
        .find((node) => node.textContent?.includes("claude-4.6-sonnet")) ??
        screen.getAllByTestId("model-option")[0],
    );

    expect(postMessage).toHaveBeenCalledWith(
      expect.objectContaining({
        data: { modelId: "claude-4.6-sonnet" },
        type: "setBuildModel",
      }),
    );
  });

  it("requests older history when the transcript is underfilled or scrolled near the top", async () => {
    const { postMessage } = mount();
    const stream = screen.getByTestId("stream-container");
    let scrollTop = 0;

    Object.defineProperty(stream, "clientHeight", {
      configurable: true,
      get: () => 100,
    });
    Object.defineProperty(stream, "scrollHeight", {
      configurable: true,
      get: () => 40,
    });
    Object.defineProperty(stream, "scrollTop", {
      configurable: true,
      get: () => scrollTop,
      set: (value: number) => {
        scrollTop = value;
      },
    });

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            hasMoreHistory: true,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            timeline: [
              { id: "m-user", kind: "user", text: "hello", type: "message" },
              {
                id: "m-assistant",
                kind: "assistant",
                text: "world",
                type: "message",
              },
            ],
          },
        },
      },
      messageId: "state-underfill",
    });

    expect(postMessage).toHaveBeenCalledWith(
      expect.objectContaining({
        data: { sessionId: "s1" },
        type: "loadOlderHistory",
      }),
    );

    postMessage.mockClear();
    scrollTop = 12;
    act(() => {
      fireEvent.scroll(stream);
    });
    expect(postMessage).toHaveBeenCalledWith(
      expect.objectContaining({
        data: { sessionId: "s1" },
        type: "loadOlderHistory",
      }),
    );

    postMessage.mockClear();
    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            timeline: [
              { id: "m-user", kind: "user", text: "hello", type: "message" },
            ],
          },
        },
      },
      messageId: "state-no-more-history",
    });
    scrollTop = 8;
    act(() => {
      fireEvent.scroll(stream);
    });
    expect(postMessage).not.toHaveBeenCalled();
  });

  it("keeps requesting older history when the restored timeline is still empty", async () => {
    const { postMessage } = mount();
    const stream = screen.getByTestId("stream-container");

    Object.defineProperty(stream, "clientHeight", {
      configurable: true,
      get: () => 100,
    });
    Object.defineProperty(stream, "scrollHeight", {
      configurable: true,
      get: () => 0,
    });
    Object.defineProperty(stream, "scrollTop", {
      configurable: true,
      get: () => 0,
      set: () => undefined,
    });

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            hasMoreHistory: true,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            timeline: [],
          },
        },
      },
      messageId: "state-empty-history",
    });

    expect(postMessage).toHaveBeenCalledWith(
      expect.objectContaining({
        data: { sessionId: "s1" },
        type: "loadOlderHistory",
      }),
    );
  });

  it("keeps Build enabled for a restored planning card even when activeSession.planFile is null", async () => {
    mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: "Restored plan session",
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "plan",
            planTodos: [],
            sessionId: "s1",
            sessionTodos: [],
            timeline: [
              {
                args: {
                  goal: "Restored plan",
                  path: "/workspace/restored.plan.md",
                  todos: [
                    {
                      content: "Resume execution",
                      id: "todo-1",
                      status: "pending",
                    },
                  ],
                },
                id: "plan-create-1",
                isError: false,
                planActivity: {
                  completed: 0,
                  kind: "create",
                  stateAfter: "planning",
                  title: "Restored plan",
                  total: 1,
                },
                planPath: "/workspace/restored.plan.md",
                planId: "plan-restored",
                status: "complete",
                summary:
                  '{"plan_id":"plan-restored","path":"/workspace/restored.plan.md","state":"planning"}',
                toolCallId: "tc-plan-create-1",
                toolName: "create_plan",
                type: "tool",
              },
            ],
          },
        },
      },
      messageId: "state-restored-plan-build",
    });

    expect(
      (screen.getByTestId("build-plan") as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("keeps top-pagination alive when older pages still do not advance the visible oldest item", async () => {
    const { postMessage } = mount();
    const stream = screen.getByTestId("stream-container");
    let scrollTop = 60;

    Object.defineProperty(stream, "clientHeight", {
      configurable: true,
      get: () => 100,
    });
    Object.defineProperty(stream, "scrollHeight", {
      configurable: true,
      get: () => 220,
    });
    Object.defineProperty(stream, "scrollTop", {
      configurable: true,
      get: () => scrollTop,
      set: (value: number) => {
        scrollTop = value;
      },
    });

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            hasMoreHistory: true,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            timeline: [
              {
                id: "visible-oldest",
                kind: "assistant",
                text: "chunk",
                type: "message",
              },
            ],
          },
        },
      },
      messageId: "state-top-pagination-ready",
    });

    postMessage.mockClear();
    scrollTop = 0;
    act(() => {
      fireEvent.scroll(stream);
    });
    expect(postMessage.mock.calls.filter(([m]) => m?.type === "loadOlderHistory")).toHaveLength(1);
    expect(postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: "transcriptTail", data: { sessionId: "s1", following: false } }));

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            hasMoreHistory: true,
            historyLoading: true,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            timeline: [
              {
                id: "visible-oldest",
                kind: "assistant",
                text: "chunk",
                type: "message",
              },
            ],
          },
        },
      },
      messageId: "state-top-pagination-loading",
    });

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            hasMoreHistory: true,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            timeline: [
              {
                id: "visible-oldest",
                kind: "assistant",
                text: "chunk",
                type: "message",
              },
            ],
          },
        },
      },
      messageId: "state-top-pagination-still-buffered",
    });

    const loadOlderCalls = postMessage.mock.calls.filter(
      ([message]) => message?.type === "loadOlderHistory",
    );
    expect(loadOlderCalls).toHaveLength(2);
  });

  it("stops bootstrap underfill requests at the safety cap", async () => {
    const { postMessage } = mount();
    const stream = screen.getByTestId("stream-container");
    let scrollTop = 0;

    Object.defineProperty(stream, "clientHeight", {
      configurable: true,
      get: () => 100,
    });
    Object.defineProperty(stream, "scrollHeight", {
      configurable: true,
      get: () => 80,
    });
    Object.defineProperty(stream, "scrollTop", {
      configurable: true,
      get: () => scrollTop,
      set: (value: number) => {
        scrollTop = value;
      },
    });

    for (let index = 0; index < 6; index += 1) {
      await emitState({
        channel: "state",
        content: {
          activeSessionId: "s1",
          availableModels: ["gpt-5.4"],
          ready: true,
          sessions: [
            {
              busy: false,
              isCurrent: true,
              ownedByThisFrontend: true,
              sessionId: "s1",
              title: null,
              updatedAt: 1,
            },
          ],
          sessionViews: {
            s1: {
              busy: false,
              hasMoreHistory: true,
              historyLoading: true,
              model: "gpt-5.4",
              ownedByThisFrontend: true,
              pendingAttachments: [],
              activePlan: null,
              agentMode: "chat",
              sessionId: "s1",
              timeline: [
                {
                  id: `m-${index}`,
                  kind: "assistant",
                  text: "chunk",
                  type: "message",
                },
              ],
            },
          },
        },
        messageId: `state-underfill-loading-${index}`,
      });

      await emitState({
        channel: "state",
        content: {
          activeSessionId: "s1",
          availableModels: ["gpt-5.4"],
          ready: true,
          sessions: [
            {
              busy: false,
              isCurrent: true,
              ownedByThisFrontend: true,
              sessionId: "s1",
              title: null,
              updatedAt: 1,
            },
          ],
          sessionViews: {
            s1: {
              busy: false,
              hasMoreHistory: true,
              historyLoading: false,
              model: "gpt-5.4",
              ownedByThisFrontend: true,
              pendingAttachments: [],
              activePlan: null,
              agentMode: "chat",
              sessionId: "s1",
              timeline: [
                {
                  id: `m-${index}`,
                  kind: "assistant",
                  text: "chunk",
                  type: "message",
                },
              ],
            },
          },
        },
        messageId: `state-underfill-cap-${index}`,
      });
    }

    const loadOlderCalls = postMessage.mock.calls.filter(
      ([message]) => message?.type === "loadOlderHistory",
    );
    expect(loadOlderCalls).toHaveLength(4);
    fireEvent.click(screen.getByRole('button', {name: 'Load earlier messages'}));
    expect(postMessage.mock.calls.filter(([m]) => m?.type === 'loadOlderHistory')).toHaveLength(5);
  });

  it("hides the subtle history loader when loading finishes", async () => {
    mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            hasMoreHistory: true,
            historyLoading: true,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            timeline: [],
          },
        },
      },
      messageId: "state-loader-on",
    });

    expect(screen.getByTestId("history-loader")).toBeTruthy();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            timeline: [
              { id: "m1", kind: "assistant", text: "done", type: "message" },
            ],
          },
        },
      },
      messageId: "state-loader-off",
    });

    expect(screen.queryByTestId("history-loader")).toBeNull();
  });

  it("posts prompt and composer action intents", async () => {
    const { postMessage } = mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4", "claude-4.6-sonnet"],
        availableModelReasoningLevels: {
          "claude-4.6-sonnet": ["low", "medium", "high", "max"],
          "gpt-5.4": ["low", "medium", "high", "xhigh"],
        },
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: 0.42,
            activePlan: {
              path: "/workspace/login-refactor.plan.md",
              planId: "plan-1",
              state: "planning",
            },
            agentMode: "plan",
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [
              {
                blobSha: "a".repeat(64),
                bytes: 3,
                filename: "README.md",
                id: "att-1",
                kind: "file",
                label: "README.md",
                mimeType: "text/markdown",
                path: "/workspace/README.md",
              },
            ],
            planTodos: [
              {
                content: "Audit transcript rendering",
                id: "todo-1",
                status: "pending",
              },
            ],
            sessionId: "s1",
            sessionTodos: [],
            timeline: [
              {
                args: {
                  goal: "Login refactor plan",
                  path: "/workspace/login-refactor.plan.md",
                  todos: [
                    {
                      content: "Audit transcript rendering",
                      id: "todo-1",
                      status: "pending",
                    },
                  ],
                },
                id: "plan-create-1",
                isError: false,
                planActivity: {
                  completed: 0,
                  kind: "create",
                  stateAfter: "planning",
                  title: "Login refactor plan",
                  total: 1,
                },
                planPath: "/workspace/login-refactor.plan.md",
                planId: "plan-1",
                status: "complete",
                summary:
                  '{"plan_id":"plan-1","path":"/workspace/login-refactor.plan.md","state":"planning"}',
                toolCallId: "tc-plan-create-1",
                toolName: "create_plan",
                type: "tool",
              },
              {
                assistantMessageId: "assistant-plan",
                kind: "assistant",
                id: "assistant-plan",
                text: "Plan is ready to build.",
                type: "message",
              },
              {
                id: "approval-1",
                live: true,
                request: {
                  questions: [
                    {
                      id: "q1",
                      options: [
                        { id: "yes", label: "Yes", recommended: true },
                        { id: "no", label: "No" },
                      ],
                      prompt: "Proceed?",
                    },
                  ],
                  requestId: "r1",
                  responseEvent: "response",
                },
                resolved: false,
                sessionId: "s1",
                type: "approval",
              },
            ],
          },
        },
      },
      messageId: "state-2",
    });

    fireEvent.paste(screen.getByTestId("composer-input"), {
      clipboardData: {
        getData: (type: string) => (type === "text/plain" ? "send this" : ""),
      },
    });
    fireEvent.click(screen.getByTestId("send-button"));
    fireEvent.click(screen.getByTestId("model-select"));
    fireEvent.click(
      screen
        .getAllByTestId("model-option")
        .find((node) => node.textContent?.includes("claude-4.6-sonnet")) ??
        screen.getAllByTestId("model-option")[0],
    );
    fireEvent.click(screen.getByTestId("thinking-level-select"));
    fireEvent.click(
      screen
        .getAllByTestId("thinking-level-option")
        .find((node) => node.textContent?.includes("Xhigh")) ??
        screen.getAllByTestId("thinking-level-option")[0],
    );
    fireEvent.click(screen.getByTestId("mode-select"));
    fireEvent.click(
      screen
        .getAllByTestId("mode-option")
        .find((node) => node.textContent?.includes("Chat")) ??
        screen.getAllByTestId("mode-option")[0],
    );
    fireEvent.click(screen.getByLabelText("Add files/folders/images"));
    fireEvent.click(screen.getByTestId("attachment-chip"));
    fireEvent.click(screen.getByTestId("attachment-remove"));
    fireEvent.click(screen.getByTestId("plan-card-title"));
    fireEvent.click(screen.getByTestId("build-plan"));
    fireEvent.click(screen.getByTestId("approval-option-q1-yes"));
    fireEvent.click(screen.getByTestId("approval-continue"));

    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "prompt" && message.data?.text === "send this",
      ),
    ).toBe(true);
    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "answerQuestion" &&
          message.data?.requestId === "r1" &&
          message.data?.result?.cancelled === false &&
          message.data?.result?.answers?.[0]?.questionId === "q1" &&
          message.data?.result?.answers?.[0]?.optionIds?.[0] === "yes" &&
          message.data?.result?.answers?.[0]?.pickedRecommended === true,
      ),
    ).toBe(true);
    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "setModel" &&
          message.data?.modelId === "claude-4.6-sonnet",
      ),
    ).toBe(true);
    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "setThinkingLevel" &&
          message.data?.level === "xhigh" &&
          message.data?.modelId === "gpt-5.4",
      ),
    ).toBe(true);
    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "setPlanMode" && message.data?.action === "exit",
      ),
    ).toBe(true);
    expect(
      postMessage.mock.calls.some(
        ([message]) => message.type === "pickContext",
      ),
    ).toBe(true);
    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "openFile" &&
          message.data?.path === "/workspace/README.md",
      ),
    ).toBe(true);
    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "removeDraftAttachment" &&
          message.data?.attachmentId === "att-1",
      ),
    ).toBe(true);
    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "openPlanFile" &&
          message.data?.path === "/workspace/login-refactor.plan.md",
      ),
    ).toBe(true);
    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "setPlanMode" &&
          message.data?.action === "build" &&
          message.data?.planId === "/workspace/login-refactor.plan.md",
      ),
    ).toBe(true);
  });

  it("posts batched approval answers after all questions are selected", async () => {
    const { postMessage } = mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
          activePlan: null,
          agentMode: "chat",
            sessionId: "s1",
            timeline: [
              {
                id: "approval-1",
                live: true,
                request: {
                  questions: [
                    {
                      id: "q1",
                      options: [
                        { id: "day", label: "Day", recommended: true },
                        { id: "night", label: "Night" },
                      ],
                      prompt: "When do you prefer to code?",
                    },
                    {
                      id: "q2",
                      options: [
                        { id: "ts", label: "TypeScript", recommended: true },
                        { id: "rs", label: "Rust" },
                      ],
                      prompt: "Which language do you want to use?",
                    },
                  ],
                  requestId: "r2",
                  responseEvent: "response-2",
                },
                resolved: false,
                sessionId: "s1",
                type: "approval",
              },
            ],
          },
        },
      },
      messageId: "state-batched-approval",
    });

    const pendingPanel = screen.getByTestId("pending-question-panel");
    const stream = screen.getByTestId("stream-container");
    const composer = screen.getByTestId("composer");
    expect(stream.contains(pendingPanel)).toBe(false);
    expect(
      pendingPanel.compareDocumentPosition(composer) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).not.toBe(0);

    const continueButton = screen.getByTestId("approval-continue");
    expect((continueButton as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByTestId("approval-option-q1-day"));
    expect((continueButton as HTMLButtonElement).disabled).toBe(true);

    expect(screen.getAllByRole("radiogroup")).toHaveLength(1);
    expect(screen.queryByTestId("approval-option-q2-rs")).toBeNull();
    fireEvent.click(screen.getByTestId("approval-next-question"));
    expect(screen.queryByTestId("approval-option-q1-day")).toBeNull();
    fireEvent.click(screen.getByTestId("approval-option-q2-rs"));
    expect((continueButton as HTMLButtonElement).disabled).toBe(false);

    fireEvent.click(continueButton);
    fireEvent.click(continueButton);

    const answerMessages = postMessage.mock.calls.filter(
      ([message]) => message.type === "answerQuestion" && message.data?.requestId === "r2",
    );
    expect(answerMessages).toHaveLength(1);
    expect((continueButton as HTMLButtonElement).disabled).toBe(true);

    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "answerQuestion" &&
          message.data?.requestId === "r2" &&
          message.data?.result?.cancelled === false &&
          JSON.stringify(message.data?.result?.answers) ===
            JSON.stringify([
              {
                optionIds: ["day"],
                pickedRecommended: true,
                questionId: "q1",
              },
              {
                optionIds: ["rs"],
                pickedRecommended: false,
                questionId: "q2",
              },
            ]),
      ),
    ).toBe(true);
  });

  it('shows the Worker name and role in the dock without repository plumbing', async () => {
    mount();
    const snapshot = approvalDraftSnapshot('s1');
    snapshot.sessionViews.s1.backgroundTasks = [{kind: 'subagent', id: 'w1', type: 'worker', name: 'Jerry', description: 'API', activity: '', state: 'running', startedAt: 42, revision: 2}];
    await emitState({channel: 'state', content: snapshot, messageId: 'worker-row'});
    const dock = within(screen.getByTestId('dock-subagent'));
    const toggle = dock.getByTestId('dock-subagent-toggle');
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(toggle.querySelector('.tc-loading-shimmer')).toBeTruthy();
    expect(dock.queryByRole('button', {name:'Jerry · API'})).toBeNull();
    fireEvent.click(toggle);
    expect(dock.getByRole('button', {name:'Jerry · API'})).toBeTruthy();
    expect(dock.getByRole('button', {name:'Worker'}).getAttribute('title')).toBe('Configure model');
    expect(dock.getByRole('button', {name:'Jerry · API'}).previousElementSibling?.classList.contains('codicon-record')).toBe(true);
    expect(dock.getByRole('button', {name:'Stop Jerry · API'})).toBeTruthy();
  });

  it.each(['worker','explorer','plan_reviewer'] as const)('shows the bound model and effort in the %s view without sharing parent tasks', async(type)=>{
    mount(); const snapshot=approvalDraftSnapshot('s1'), parent=snapshot.sessionViews.s1, id=`s1-child-${type}`;
    parent.backgroundTasks=[{kind:'subagent',type,id,description:'Selected child',activity:'',state:'running',startedAt:1,revision:1,model:'child-model',thinkingLevel:'high'}, {kind:'shell',id:'parent-only',command:'parent-only',state:'running',startedAt:1,revision:1}];
    snapshot.sessionViews[id]={...parent,sessionId:id,timeline:[],backgroundTasks:[{kind:'shell',id:'child-build',command:'build child',state:'running',startedAt:1,revision:1}],sessionTodos:[{id:'done',content:'Child task',status:'completed'}]};
    await emitState({channel:'state',content:snapshot,messageId:'child-meta'});
    fireEvent.click(screen.getByTestId('dock-subagent-toggle'));fireEvent.click(screen.getByTestId('dock-child-title'));
    const child=screen.getByTestId('readonly-child-view');expect(child.querySelector('header')?.textContent).toMatch(/child-model · high/i);
    if(type==='worker') {
      const dock=within(child).getByTestId('worker-dock');
      expect(dock.textContent).toContain('Child task');expect(dock.textContent).toContain('build child');expect(dock.textContent).not.toContain('parent-only');expect(within(dock).queryByText('Stop')).toBeNull();
    } else expect(within(child).queryByTestId('worker-dock')).toBeNull();
  });

  it('shows the resumed Worker by id even if the original dispatch owns its toolCallId', async () => {
    mount();
    const snapshot = approvalDraftSnapshot('s1');
    const parent = snapshot.sessionViews.s1;
    parent.timeline = [{type:'tool', id:'card', toolCallId:'append-call', status:'complete', toolName:'resume_agent', args:{id:'w1',prompt:'continue'}, summary:'queued', isError:false}];
    parent.backgroundTasks = [{kind:'subagent',id:'w1', type:'worker',name:'Jerry',description:'API',toolCallId:'original-call',state:'running',activity:'Checking API',startedAt:42,revision:2}];
    await emitState({channel:'state',content:snapshot,messageId:'resumed-worker'});
    const title = screen.getByTestId('card-child-title');
    expect(title.textContent).toBe('Jerry · API');
    expect(title.closest('li')?.querySelector('.tc-loading-shimmer')?.textContent).toBe('Checking API');
    const ended = {...parent, backgroundTasks: parent.backgroundTasks.map(r => ({...r, state:'completed' as const, revision:3}))};
    await emitState({channel:'state',content:{...snapshot,sessionViews:{...snapshot.sessionViews,s1:ended}},messageId:'worker-finished'});
    expect(screen.queryByTestId('dock-subagent')).toBeNull();
    expect(screen.getByTestId('card-child-title').closest('li')?.querySelector('.tc-loading-shimmer')).toBeNull();
  });

  it('opens the same read-only child from the dispatch card and dock without losing the draft or routing Stop as navigation',async()=>{
    const {postMessage}=mount();const state=approvalDraftSnapshot('s1');const parent=state.sessionViews.s1;
    const id='s1-child-explorer';parent.timeline=[{type:'tool',id:'card',toolCallId:'call',status:'complete',toolName:'dispatch_agent',args:{tasks:[{description:'Investigate',type:'explorer'}]},summary:'ticket',isError:false}];parent.busy=false;
    parent.backgroundTasks=[{kind:'subagent',id,type:'explorer',description:'Investigate',activity:'Reading files…',toolCallId:'call',state:'running',startedAt:42,revision:2}];
    state.sessionViews[id]={...parent,sessionId:id,timeline:[{type:'message',id:'child-msg',kind:'assistant',text:'Child reply'}]};
    await emitState({channel:'state',content:state,messageId:'child-rows'});
    const tool = screen.getByTestId('tool-row');
    expect(within(tool).getByTestId('tool-row-label').textContent).toContain('dispatch agent');
    const toggle = within(tool).getByTestId('tool-row-toggle');
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    fireEvent.click(toggle);
    expect(within(tool).getByTestId('tool-row-body').textContent).toContain('ticket');
    fireEvent.click(toggle);
    expect(screen.getByTestId('card-child-title').textContent).toBe('Investigate');
    const editor=screen.getByTestId('composer-input');fireEvent.paste(editor,{clipboardData:{getData:(type:string)=>type==='text/plain'?'Preserve draft':''}});
    fireEvent.click(screen.getAllByRole('button',{name:'Stop Investigate'})[0]);expect(screen.queryByTestId('readonly-child-view')).toBeNull();
    for (const index of [0,1]) {if(index===1) fireEvent.click(screen.getByTestId('dock-subagent-toggle'));const origin=screen.getAllByRole('button',{name:'Investigate'})[index]; fireEvent.click(origin);const view=screen.getByTestId('readonly-child-view');expect(view.textContent).toContain('Child reply');expect(view.querySelector('header')?.textContent).toContain('Reading files…');expect(document.activeElement).toBe(within(view).getByRole('heading',{name:'Investigate'}));expect(view.querySelector('textarea,[contenteditable=true]')).toBeNull();fireEvent.click(screen.getByRole('button',{name:/Main conversation/}));expect(document.activeElement).toBe(origin);expect(screen.getByTestId('composer-input')).toBe(editor);expect(editor.textContent).toContain('Preserve draft');}
    expect(postMessage.mock.calls.filter(([m])=>m.type==='viewChild').map(([m])=>m.data)).toEqual(Array(2).fill({sessionId:'s1',childId:id}));
  });

  it("reports real docked Todos to the DOM capture bridge after removing the old widget shell", async () => {
    const {postMessage}=mount();
    const snapshot=approvalDraftSnapshot("s1");
    snapshot.sessionViews.s1.busy=true;
    snapshot.sessionViews.s1.sessionTodos=[{id:"todo",content:"Check files",status:"in_progress"}];
    await emitState({channel:"state",content:snapshot,messageId:"dock-metrics"});
    await emitState({channel:"event",content:{type:"__test.capture_dom"},messageId:"capture-dock"});
    expect(postMessage.mock.calls.some(([message]) => message.type==="__test.dom_snapshot" && message.data.todoWidgetVisible===true && message.data.todoWidgetTitle==="Check files (1/1)")).toBe(true);
  });

  it("places the pending panel before the dock without remounting or clearing the composer", async () => {
    mount();
    const pending = approvalDraftSnapshot("s1");
    pending.sessionViews.s1.busy = true;
    pending.sessionViews.s1.sessionTodos = [
      { id: "todo-1", content: "Check the question panel", status: "in_progress" },
    ];
    const idle = {
      ...pending,
      sessionViews: {
        ...pending.sessionViews,
        s1: { ...pending.sessionViews.s1, busy: false, timeline: [] },
      },
    };
    await emitState({ channel: "state", content: idle, messageId: "before-question" });
    const editor = screen.getByTestId("composer-input");
    fireEvent.paste(editor, {
      clipboardData: { getData: (type: string) => type === "text/plain" ? "Keep this draft" : "" },
    });
    expect(document.querySelector(".tc-shell--question-pending")).toBeNull();

    await emitState({ channel: "state", content: pending, messageId: "show-question" });
    expect(document.querySelector(".tc-shell--question-pending")).toBeTruthy();
    const panel = screen.getByTestId("pending-question-panel");
    const dock = screen.getByTestId("session-dock");
    const footer = screen.getByTestId("composer-footer");
    expect(dock.parentElement).toBe(footer);
    expect(footer.parentElement).toBe(panel.parentElement);
    expect(panel.compareDocumentPosition(dock) & Node.DOCUMENT_POSITION_FOLLOWING).not.toBe(0);
    expect(screen.getByTestId("composer").closest('[data-testid="composer-area"]')).toBe(screen.getByTestId("composer-area"));
    expect(screen.getByTestId("composer-input")).toBe(editor);
    expect(editor.textContent).toBe("Keep this draft");

    fireEvent.click(screen.getByTestId("approval-collapse"));
    fireEvent.click(screen.getByTestId("approval-collapse"));
    await emitState({ channel: "state", content: idle, messageId: "question-finished" });
    expect(document.querySelector(".tc-shell--question-pending")).toBeNull();
    expect(screen.getByTestId("composer-input")).toBe(editor);
    expect(editor.textContent).toBe("Keep this draft");
  });

  it("shows one pending question group at a time and moves to the next group after the host confirms completion", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    const firstPending = snapshot.sessionViews.s1.timeline.find(
      (item) => item.type === "approval",
    );
    if (!firstPending || firstPending.type !== "approval") {
      throw new Error("expected the approval fixture to include a pending question");
    }
    const nextPending = {
      ...firstPending,
      id: "approval-next",
      request: {
        ...firstPending.request,
        questions: [{
          id: "q-next",
          options: [
            { id: "finish", label: "Finish", recommended: true },
            { id: "later", label: "Later" },
          ],
          prompt: "What should happen next?",
        }],
        requestId: "request-next",
      },
    };
    snapshot.sessionViews.s1.timeline = [firstPending, nextPending];
    await emitState({
      channel: "state",
      content: snapshot,
      messageId: "two-pending-question-groups",
    });

    expect(screen.getByText("1 more question group waiting")).toBeTruthy();
    expect(screen.getByTestId("approval-option-q-draft-yes")).toBeTruthy();
    expect(screen.queryByTestId("approval-option-q-next-finish")).toBeNull();

    fireEvent.click(screen.getByTestId("approval-option-q-draft-yes"));
    fireEvent.click(screen.getByTestId("approval-continue"));
    expect(
      postMessage.mock.calls.some(
        ([message]) => message.type === "answerQuestion" && message.data?.requestId === "request-draft-1",
      ),
    ).toBe(true);

    const resolvedFirst = approvalDraftSnapshot("s1");
    resolvedFirst.sessionViews.s1.timeline = [nextPending];
    await emitState({
      channel: "state",
      content: resolvedFirst,
      messageId: "first-pending-question-group-resolved",
    });

    expect(screen.queryByText("1 more question group waiting")).toBeNull();
    expect(screen.queryByTestId("approval-option-q-draft-yes")).toBeNull();
    expect(screen.getByTestId("approval-option-q-next-finish")).toBeTruthy();
  });

  it("keeps an answer draft across session switches and a webview DOM reload", async () => {
    const first = mount();
    await emitState({
      channel: "state",
      content: approvalDraftSnapshot("s1"),
      messageId: "approval-draft-s1",
    });

    expect(screen.getByTestId("question-announcement").textContent).toBe(
      "Question waiting in s1.",
    );
    const announcementNode = screen.getByTestId("question-announcement");
    await emitState({
      channel: "state",
      content: approvalDraftSnapshot("s1"),
      messageId: "approval-draft-s1-replay",
    });
    expect(screen.getByTestId("question-announcement")).toBe(announcementNode);

    const option = screen.getByTestId("approval-option-q-draft-yes");
    fireEvent.click(option);
    expect(option.getAttribute("aria-checked")).toBe("true");

    await emitState({
      channel: "state",
      content: approvalDraftSnapshot("s2"),
      messageId: "approval-draft-s2",
    });
    expect(screen.queryByTestId("approval-option-q-draft-yes")).toBeNull();

    fireEvent.click(screen.getByTestId("session-select"));
    const badge = screen.getByTestId("session-pending-badge");
    expect(badge.textContent).toBe("1");
    expect(badge.closest("button")?.getAttribute("aria-label")).toContain("1 pending question");

    await emitState({
      channel: "state",
      content: approvalDraftSnapshot("s1"),
      messageId: "approval-draft-s1-return",
    });
    expect(screen.getByTestId("approval-option-q-draft-yes").getAttribute("aria-checked")).toBe(
      "true",
    );
    await act(async () => {
      await new Promise((resolve) => window.requestAnimationFrame(resolve));
    });
    expect(document.activeElement).toBe(screen.getByTestId("approval-option-q-draft-yes"));

    const persisted = first.getPersistedState();
    expect(Object.keys(persisted as object)).toEqual(["approvalAnswers"]);
    first.unmount();
    mount(persisted);
    await emitState({
      channel: "state",
      content: approvalDraftSnapshot("s1"),
      messageId: "approval-draft-after-reload",
    });
    expect(screen.getByTestId("approval-option-q-draft-yes").getAttribute("aria-checked")).toBe(
      "true",
    );
  });

  it("does not persist unchanged answer drafts on state, sessionView or sessionPatch frames", async () => {
    const { vscodeApi, getPersistedState } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    await emitState({ channel: "state", content: snapshot, messageId: "initial-answers" });
    fireEvent.click(screen.getByTestId("approval-option-q-draft-yes"));
    const writes = vi.mocked(vscodeApi.setState!).mock.calls.length;
    const saved = getPersistedState();
    for (let index = 0; index < 3; index += 1) {
      await emitState({ channel: "state", content: snapshot, messageId: `state-${index}` });
      await emitState({ channel: "sessionView", content: { sessionId: "s1", view: snapshot.sessionViews.s1 }, messageId: `view-${index}` });
      await emitState({ channel: "sessionPatch", content: { sessionId: "s1", seq: 1, ops: [] }, messageId: `patch-${index}` });
    }
    expect(vscodeApi.setState).toHaveBeenCalledTimes(writes);
    expect(getPersistedState()).toBe(saved);
    // Resolving the question really changes the answers, so it must still save.
    snapshot.sessionViews.s1.timeline = [];
    await emitState({ channel: "state", content: snapshot, messageId: "question-resolved" });
    expect(vscodeApi.setState).toHaveBeenCalledTimes(writes + 1);
    expect(getPersistedState()).toEqual({ approvalAnswers: {} });
  });

  it("replaces a legacy full snapshot on mount while restoring its answer draft", async () => {
    const first = mount();
    const snapshot = approvalDraftSnapshot("s1");
    await emitState({ channel: "state", content: snapshot, messageId: "legacy-question" });
    fireEvent.click(screen.getByTestId("approval-option-q-draft-yes"));
    const answersOnly = first.getPersistedState() as { approvalAnswers: unknown };
    first.unmount();
    const restored = mount({ ...snapshot, ...answersOnly });
    expect(restored.vscodeApi.setState).toHaveBeenCalledTimes(1);
    expect(restored.getPersistedState()).toEqual(answersOnly);
    expect(Object.keys(restored.getPersistedState() as object)).toEqual(["approvalAnswers"]);
    await emitState({ channel: "state", content: snapshot, messageId: "legacy-replayed" });
    expect(screen.getByTestId("approval-option-q-draft-yes").getAttribute("aria-checked")).toBe("true");
    expect(restored.vscodeApi.setState).toHaveBeenCalledTimes(1);
  });

  it("submits the prompt on Enter without Shift", async () => {
    const { postMessage } = mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            timeline: [],
          },
        },
      },
      messageId: "state-enter",
    });

    const textbox = screen.getByTestId("composer-input");
    fireEvent.paste(textbox, {
      clipboardData: {
        getData: (type: string) =>
          type === "text/plain" ? "submit via enter" : "",
      },
    });
    fireEvent.keyDown(textbox, { key: "Enter" });

    expect(
      postMessage.mock.calls.some(
        ([message]) =>
          message.type === "prompt" &&
          message.data?.text === "submit via enter",
      ),
    ).toBe(true);
  });

  it("captures a source draft once, locks session controls, and routes only the matching result", async () => {
    const { postMessage } = mount();
    await emitReadySessionState("s1");
    const textbox = screen.getByTestId("composer-input");
    fireEvent.paste(textbox, {
      clipboardData: {
        getData: (type: string) => (type === "text/plain" ? "fork this text" : ""),
      },
    });
    postMessage.mockClear();

    const create = screen.getByTestId("new-session-button");
    fireEvent.click(create);
    fireEvent.click(create);
    expect(postMessage.mock.calls.filter(([message]) => message.type === "newSession")).toHaveLength(1);
    expect((create as HTMLButtonElement).disabled).toBe(true);
    expect(create.getAttribute("aria-busy")).toBe("true");
    expect((screen.getByTestId("session-select") as HTMLButtonElement).disabled).toBe(true);

    await emitState({
      channel: "event",
      content: {
        operationId: "fork-op-1",
        sourceSessionId: "s1",
        type: "captureDraftForFork",
      },
      messageId: "capture-fork-op-1",
    });
    const fork = postMessage.mock.calls.find(([message]) => message.type === "forkSession")?.[0];
    expect(fork?.data).toMatchObject({
      operationId: "fork-op-1",
      sourceSessionId: "s1",
      text: "fork this text",
    });

    await emitState({
      channel: "event",
      content: {
        operationId: "stale-op",
        sourceSessionId: "s1",
        success: false,
        error: "stale failure",
        type: "draftForkResult",
      },
      messageId: "stale-result",
    });
    expect((create as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByText("stale failure")).toBeNull();

    await emitState({
      channel: "event",
      content: {
        operationId: "fork-op-1",
        sourceSessionId: "s1",
        success: false,
        error: "target write failed",
        type: "draftForkResult",
      },
      messageId: "fork-result-1",
    });
    expect((create as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByRole("alert").textContent).toContain("target write failed");
  });

  it("unlocks the new-session control after an unfinished composer operation times out", async () => {
    vi.useFakeTimers();
    try {
      const { postMessage } = mount();
      await emitReadySessionState("s1");
      fireEvent.click(screen.getByTestId("attachment-add"));
      const create = screen.getByTestId("new-session-button");
      fireEvent.click(create);
      await emitState({
        channel: "event",
        content: {
          operationId: "fork-timeout-op",
          sourceSessionId: "s1",
          type: "captureDraftForFork",
        },
        messageId: "capture-fork-timeout",
      });

      expect(postMessage.mock.calls.some(([message]) => message.type === "forkSession")).toBe(false);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10_000);
      });
      expect(
        postMessage.mock.calls.some(
          ([message]) =>
            message.type === "forkSession" &&
            message.data?.operationId === "fork-timeout-op",
        ),
      ).toBe(true);

      await emitState({
        channel: "event",
        content: {
          error: "fork failed after timeout",
          operationId: "fork-timeout-op",
          sourceSessionId: "s1",
          success: false,
          type: "draftForkResult",
        },
        messageId: "fork-timeout-result",
      });
      expect((create as HTMLButtonElement).disabled).toBe(false);
      expect(screen.getByTestId("draft-fork-error").textContent).toContain(
        "fork failed after timeout",
      );
    } finally {
      vi.useRealTimers();
    }
  });

  it("renders the top bar without legacy title or refresh button", async () => {
    const { postMessage } = mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "medium",
            timeline: [],
          },
        },
      },
      messageId: "state-topbar",
    });

    expect(screen.getByTestId("new-session-button").textContent).toBe("+");
    expect(
      screen.getByTestId("connection-chip").getAttribute("aria-label"),
    ).toContain("Connected");
    expect(screen.getByTestId("connection-chip").className).toContain(
      "tc-conn-light--connected",
    );
    expect(screen.queryByText("Tomcat")).toBeNull();
    expect(screen.queryByRole("button", { name: /refresh/i })).toBeNull();

    const topbar = screen.getByLabelText("Session bar");
    expect(topbar.firstElementChild).toBe(
      screen.getByTestId("connection-chip"),
    );
    const newSession = screen.getByTestId("new-session-button");
    const settings = screen.getByTestId("settings-button");
    expect(newSession.nextElementSibling).toBe(settings);
    expect(topbar.lastElementChild).toBe(settings);
    expect(settings.querySelector(".codicon-settings-gear")).not.toBeNull();
    fireEvent.click(settings);
    expect(postMessage.mock.calls.some(([message]) => message.type === "openSettings" && message.data?.route === "general")).toBe(true);
    expect(postMessage.mock.calls.some(([message]) => message.type === "compact")).toBe(false);
  });

  it("updates the thinking level select from session state", async () => {
    mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4", "claude-4.6-sonnet"],
        availableModelReasoningLevels: {
          "claude-4.6-sonnet": ["low", "medium", "high", "max"],
          "gpt-5.4": ["low", "medium", "high", "xhigh"],
        },
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: [],
          },
        },
      },
      messageId: "state-thinking-gpt",
    });

    expect(screen.getByTestId("thinking-level-select").textContent).toContain(
      "High",
    );

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4", "claude-4.6-sonnet"],
        availableModelReasoningLevels: {
          "claude-4.6-sonnet": ["low", "medium", "high", "max"],
          "gpt-5.4": ["low", "medium", "high", "xhigh"],
        },
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 2,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            model: "claude-4.6-sonnet",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "low",
            timeline: [],
          },
        },
      },
      messageId: "state-thinking-claude",
    });

    expect(screen.getByTestId("thinking-level-select").textContent).toContain(
      "Low",
    );
  });

  it("shows a sticky prompt and live cluster for the active turn", async () => {
    const prompt = "今天美国那边有什么有趣的新闻";
    const thinking = "先整理美国热点新闻，再决定是否需要补 fetch。";
    mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: true,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: true,
            contextRatio: null,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: [
              {
                id: "user-1",
                kind: "user",
                text: prompt,
                type: "message",
              },
              {
                id: "thinking-1",
                text: thinking,
                type: "thinking",
              },
              {
                id: "tool-1",
                isError: false,
                status: "complete",
                summary: "已完成第一轮搜索",
                toolCallId: "tool-1",
                toolName: "web_search",
                type: "tool",
              },
            ],
          },
        },
      },
      messageId: "state-live-cluster",
    });

    expect(screen.getByTestId("live-cluster")).toBeTruthy();
    expect(screen.getByTestId("thinking-summary").textContent).toContain(
      thinking.slice(0, 10),
    );
    expect(
      document.querySelector('.tc-thinking [data-testid="thinking-body"]')
        ?.textContent,
    ).toBeFalsy();

    mockScrollableTranscript({
      scrollHeight: 320,
      scrollTop: 220,
      userBottom: -160,
      userTop: -200,
    });
    fireEvent.scroll(screen.getByTestId("stream-container"));

    expect(screen.getByTestId("sticky-user-prompt-text").textContent).toContain(
      prompt,
    );

    fireEvent.click(screen.getByTestId("thinking-toggle"));
    expect(
      document.querySelector('.tc-thinking [data-testid="thinking-body"]')
        ?.textContent,
    ).toContain(thinking);
  });

  it("hides the previous sticky prompt until the newly revealed user turn scrolls past the top edge", async () => {
    mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: true,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: true,
            contextRatio: null,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: [
              {
                id: "user-1",
                kind: "user",
                text: "第一轮问题",
                type: "message",
              },
              {
                id: "assistant-1",
                kind: "assistant",
                text: "第一轮回答",
                type: "message",
              },
              {
                id: "user-2",
                kind: "user",
                text: SECOND_TURN_INPUT,
                type: "message",
              },
              {
                id: "thinking-2",
                text: "正在回答第二轮问题",
                type: "thinking",
              },
            ],
          },
        },
      },
      messageId: "state-sticky-reveal",
    });

    const metrics = { scrollTop: 300 };
    mockScrollableTranscriptUsers({
      metrics,
      scrollHeight: 640,
      users: [
        { id: "user-1", top: 80, bottom: 120 },
        { id: "user-2", top: 300, bottom: 340 },
      ],
    });

    fireEvent.scroll(screen.getByTestId("stream-container"));
    expect(screen.queryByTestId("sticky-user-prompt")).toBeNull();

    metrics.scrollTop = 360;
    fireEvent.scroll(screen.getByTestId("stream-container"));
    expect(screen.getByTestId("sticky-user-prompt-text").textContent).toContain(SECOND_TURN_INPUT);
  });

  it("settles the previous turn and auto-switches from reveal-to-top into the current sticky prompt", async () => {
    mount();

    const previousTurn: WebviewTimelineItem[] = [
      { id: "user-1", kind: "user", text: "第一轮问题", type: "message" },
      {
        assistantMessageId: "assistant-1",
        id: "thinking-1",
        text: "上一轮思考已经结束",
        type: "thinking",
      },
      {
        assistantMessageId: "assistant-1",
        diffStat: { added: 2, removed: 1 },
        display: { file: "src/app.ts", kind: "file" },
        id: "tool-1",
        isError: false,
        status: "complete",
        summary: "updated file",
        toolCallId: "tool-1",
        toolName: "edit",
        type: "tool",
      },
      {
        assistantMessageId: "assistant-1",
        id: "assistant-1",
        kind: "assistant",
        text: "第一轮回答",
        type: "message",
      },
    ];

    await emitTranscriptSessionState({
      busy: false,
      messageId: "state-progress-initial",
      timeline: previousTurn,
    });

    const stream = screen.getByTestId("stream-container");
    const transcript = screen.getByTestId("transcript");
    let baseContentHeight = 160;
    let scrollTop = 0;
    const currentSpacerHeight = () =>
      Number.parseFloat(
        screen.getByTestId("transcript-spacer").style.height || "0",
      );
    const rect = (top: number, bottom: number): DOMRect =>
      ({
        top,
        bottom,
        height: bottom - top,
        left: 0,
        right: 0,
        width: 0,
        x: 0,
        y: top,
      }) as DOMRect;

    Object.defineProperty(stream, "clientHeight", {
      configurable: true,
      get: () => 100,
    });
    Object.defineProperty(stream, "scrollHeight", {
      configurable: true,
      get: () => baseContentHeight + currentSpacerHeight(),
    });
    Object.defineProperty(stream, "scrollTop", {
      configurable: true,
      get: () =>
        Math.max(
          0,
          Math.min(scrollTop, baseContentHeight + currentSpacerHeight() - 100),
        ),
      set: (value: number) => {
        const maxTop = Math.max(
          0,
          baseContentHeight + currentSpacerHeight() - 100,
        );
        scrollTop = Math.max(0, Math.min(value, maxTop));
      },
    });
    Object.defineProperty(transcript, "scrollHeight", {
      configurable: true,
      get: () => baseContentHeight + currentSpacerHeight(),
    });

    const rectSpy = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockImplementation(function mockRect(this: HTMLElement) {
        if (this === stream) {
          return rect(0, 100);
        }
        if (this === transcript) {
          return rect(-scrollTop, baseContentHeight - scrollTop);
        }
        const messageId = this.getAttribute("data-message-id");
        if (messageId === "user-1") {
          return rect(80 - scrollTop, 120 - scrollTop);
        }
        if (messageId === "user-2") {
          return rect(200 - scrollTop, 240 - scrollTop);
        }
        return rect(0, 0);
      });

    try {
      baseContentHeight = 260;
      await emitTranscriptSessionState({
        busy: true,
        messageId: "state-progress-reveal",
        timeline: [
          ...previousTurn,
          { id: "user-2", kind: "user", text: SECOND_TURN_INPUT, type: "message" },
          {
            assistantMessageId: "assistant-2",
            id: "thinking-2",
            text: "正在回答第二轮问题",
            type: "thinking",
          },
        ],
      });

      expect((stream as HTMLElement).scrollTop).toBe(200);
      expect(screen.getByTestId("transcript-spacer").style.height).toBe("40px");
      expect(screen.queryByTestId("sticky-user-prompt")).toBeNull();
      expect(screen.queryByTestId("tool-row-running-indicator")).toBeNull();
      expect(screen.getByTestId("tool-row-label").textContent).toContain(
        "Edited",
      );
      expect(document.querySelectorAll(".tc-codicon-spin")).toHaveLength(0);
      expect(screen.queryByTestId("thinking-streaming-indicator")).toBeNull();

      baseContentHeight = 340;
      await emitTranscriptSessionState({
        busy: true,
        messageId: "state-progress-follow-bottom",
        timeline: [
          ...previousTurn,
          { id: "user-2", kind: "user", text: SECOND_TURN_INPUT, type: "message" },
          {
            assistantMessageId: "assistant-2",
            id: "thinking-2",
            text: "正在回答第二轮问题，并继续补充足够多的内容，让当前轮超过一整屏。",
            type: "thinking",
          },
          {
            assistantMessageId: "assistant-2",
            id: "assistant-2",
            kind: "assistant",
            text: "现在应该切回底部跟随，同时顶部显示当前轮 sticky。",
            type: "message",
          },
        ],
      });

      expect((stream as HTMLElement).scrollTop).toBe(240);
      expect(screen.getByTestId("transcript-spacer").style.height).toBe("0px");
      expect(
        screen.getByTestId("sticky-user-prompt-text").textContent,
      ).toContain(SECOND_TURN_INPUT);
      expect(screen.queryByTestId("tool-row-running-indicator")).toBeNull();
      expect(screen.getByTestId("tool-row-label").textContent).toContain(
        "Edited",
      );
      expect(document.querySelectorAll(".tc-codicon-spin")).toHaveLength(0);
      expect(screen.queryByTestId("thinking-streaming-indicator")).toBeNull();
    } finally {
      rectSpy.mockRestore();
    }
  });

  it("keeps sticky hidden while the newest user turn is still visible at the bottom of the viewport", async () => {
    mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: true,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: true,
            contextRatio: null,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: [
              {
                id: "user-1",
                kind: "user",
                text: "第一轮问题",
                type: "message",
              },
              {
                id: "assistant-1",
                kind: "assistant",
                text: "第一轮回答",
                type: "message",
              },
              {
                id: "user-2",
                kind: "user",
                text: SECOND_TURN_INPUT,
                type: "message",
              },
              {
                id: "assistant-2",
                kind: "assistant",
                text: "第二轮回答",
                type: "message",
              },
              {
                id: "user-3",
                kind: "user",
                text: THIRD_TURN_INPUT,
                type: "message",
              },
              {
                id: "thinking-3",
                text: "正在回答第三轮问题",
                type: "thinking",
              },
            ],
          },
        },
      },
      messageId: "state-sticky-live-bottom",
    });

    const metrics = { scrollTop: 320 };
    mockScrollableTranscriptUsers({
      metrics,
      scrollHeight: 760,
      users: [
        { id: "user-1", top: 80, bottom: 120 },
        { id: "user-2", top: 240, bottom: 280 },
        { id: "user-3", top: 390, bottom: 430 },
      ],
    });

    fireEvent.scroll(screen.getByTestId("stream-container"));
    expect(screen.queryByTestId("sticky-user-prompt")).toBeNull();

    metrics.scrollTop = 460;
    fireEvent.scroll(screen.getByTestId("stream-container"));
    expect(screen.getByTestId("sticky-user-prompt-text").textContent).toContain(
      THIRD_TURN_INPUT,
    );
  });

  it("switches the sticky prompt to the visible historical turn while scrolling upward", async () => {
    mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: [
              {
                id: "user-1",
                kind: "user",
                text: "第一轮问题",
                type: "message",
              },
              {
                id: "assistant-1",
                kind: "assistant",
                text: "第一轮回答",
                type: "message",
              },
              {
                id: "user-2",
                kind: "user",
                text: SECOND_TURN_INPUT,
                type: "message",
              },
              {
                id: "assistant-2",
                kind: "assistant",
                text: "第二轮回答",
                type: "message",
              },
              {
                id: "user-3",
                kind: "user",
                text: THIRD_TURN_INPUT,
                type: "message",
              },
              {
                id: "assistant-3",
                kind: "assistant",
                text: "第三轮回答",
                type: "message",
              },
            ],
          },
        },
      },
      messageId: "state-sticky-history",
    });

    const metrics = { scrollTop: 350 };
    mockScrollableTranscriptUsers({
      metrics,
      scrollHeight: 900,
      users: [
        { id: "user-1", top: 80, bottom: 120 },
        { id: "user-2", top: 280, bottom: 320 },
        { id: "user-3", top: 480, bottom: 520 },
      ],
    });

    fireEvent.scroll(screen.getByTestId("stream-container"));
    expect(screen.getByTestId("sticky-user-prompt-text").textContent).toContain(SECOND_TURN_INPUT);

    metrics.scrollTop = 560;
    fireEvent.scroll(screen.getByTestId("stream-container"));
    expect(screen.getByTestId("sticky-user-prompt-text").textContent).toContain(
      THIRD_TURN_INPUT,
    );

    metrics.scrollTop = 0;
    fireEvent.scroll(screen.getByTestId("stream-container"));
    expect(screen.queryByTestId("sticky-user-prompt")).toBeNull();
  });

  it("drives send stop state from busy instead of inferring from transcript tail", async () => {
    mount();

    const danglingTimeline: WebviewTimelineItem[] = [
      {
        assistantMessageId: "assistant-1",
        id: "assistant-1-thinking",
        summaryTitle: null,
        text: "stale thinking",
        type: "thinking" as const,
      },
      {
        assistantMessageId: "assistant-1",
        id: "assistant-1",
        kind: "assistant" as const,
        text: "previous answer",
        type: "message" as const,
      },
      {
        id: "warn-1",
        kind: "warn" as const,
        text: "Tomcat turn interrupted",
        type: "message" as const,
      },
    ];

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: true,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: "Busy session",
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: true,
            contextRatio: null,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: danglingTimeline,
          },
        },
      },
      messageId: "state-busy-tail",
    });

    expect(screen.getByTestId("stop-button")).toBeTruthy();
    expect(screen.queryByTestId("send-button")).toBeNull();
    expect(screen.getByTestId("session-select").textContent).toContain(
      "running",
    );

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: "Busy session",
            updatedAt: 2,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: danglingTimeline,
          },
        },
      },
      messageId: "state-idle-tail",
    });

    expect(screen.getByTestId("send-button")).toBeTruthy();
    expect(screen.queryByTestId("stop-button")).toBeNull();
    expect(screen.getByTestId("session-select").textContent).not.toContain(
      "running",
    );
  });

  it("shows the session title instead of the raw sessionId in the dropdown", async () => {
    mount();
    const now = Date.now();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "1781621492962_3ee132361e6832e6",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "1781621492962_3ee132361e6832e6",
            title: SESSION_TITLE_INPUT,
            updatedAt: now,
          },
        ],
        sessionViews: {
          "1781621492962_3ee132361e6832e6": {
            busy: false,
            contextRatio: null,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "1781621492962_3ee132361e6832e6",
            thinkingLevel: "medium",
            timeline: [],
          },
        },
      },
      messageId: "state-title",
    });

    expect(screen.getByTestId("session-select").textContent).toContain(
      SESSION_TITLE_INPUT,
    );
    expect(screen.getByTestId("session-select").textContent).not.toContain(
      "1781621492962",
    );

    fireEvent.click(screen.getByTestId("session-select"));
    expect(screen.getByTestId("session-option").textContent).toContain(
      SESSION_TITLE_INPUT,
    );
  });

  it("falls back to New session when title is empty or whitespace", async () => {
    mount();
    const now = Date.now();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "empty-session",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "empty-session",
            title: null,
            updatedAt: now,
          },
          {
            busy: false,
            isCurrent: false,
            ownedByThisFrontend: true,
            sessionId: "whitespace-session",
            title: "   ",
            updatedAt: now - 1000,
          },
        ],
        sessionViews: {
          "empty-session": {
            busy: false,
            contextRatio: null,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "empty-session",
            thinkingLevel: "medium",
            timeline: [],
          },
        },
      },
      messageId: "state-empty-title",
    });

    expect(screen.getByTestId("session-select").textContent).toContain(
      "New session",
    );
    expect(screen.getByTestId("session-select").textContent).not.toContain(
      "empty-session",
    );

    fireEvent.click(screen.getByTestId("session-select"));
    const options = screen
      .getAllByTestId("session-option")
      .map((o) => o.textContent);
    expect(options[0]).toContain("New session");
    expect(options[1]).toContain("New session");
    expect(options.every((o) => !o?.includes("whitespace-session"))).toBe(true);
  });

  it("caps each group at 6 and reveals more on click", async () => {
    mount();
    const now = Date.now();
    const sessions = Array.from({ length: 7 }, (_, index) => ({
      busy: false,
      isCurrent: index === 0,
      ownedByThisFrontend: true,
      sessionId: `s${index}`,
      title: `topic ${index}`,
      updatedAt: now - index * 1000,
    }));

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s0",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions,
        sessionViews: {
          s0: {
            busy: false,
            contextRatio: null,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s0",
            thinkingLevel: "medium",
            timeline: [],
          },
        },
      },
      messageId: "state-cap",
    });

    fireEvent.click(screen.getByTestId("session-select"));
    expect(screen.getAllByTestId("session-option").length).toBe(6);
    expect(screen.getByTestId("session-more").textContent).toContain(
      "Show 1 more",
    );

    fireEvent.click(screen.getByTestId("session-more"));
    expect(screen.getAllByTestId("session-option").length).toBe(7);
    expect(screen.queryByTestId("session-more")).toBeNull();
  });

  it("groups sessions by date with section headers", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-07-21T12:00:00.000Z"));
    try {
      mount();
      const now = Date.now();
      const day = 24 * 60 * 60 * 1000;

      await emitState({
        channel: "state",
        content: {
          activeSessionId: "today-s",
          availableModels: ["gpt-5.4"],
          ready: true,
          sessions: [
            {
              busy: false,
              isCurrent: true,
              ownedByThisFrontend: true,
              sessionId: "today-s",
              title: "today topic",
              updatedAt: now - 60_000,
            },
            {
              busy: false,
              isCurrent: false,
              ownedByThisFrontend: true,
              sessionId: "yesterday-s",
              title: "yesterday topic",
              updatedAt: now - day - 60_000,
            },
            {
              busy: false,
              isCurrent: false,
              ownedByThisFrontend: true,
              sessionId: "last7-s",
              title: "last7 topic",
              updatedAt: now - 4 * day,
            },
            {
              busy: false,
              isCurrent: false,
              ownedByThisFrontend: true,
              sessionId: "last30-s",
              title: "last30 topic",
              updatedAt: now - 20 * day,
            },
            {
              busy: false,
              isCurrent: false,
              ownedByThisFrontend: true,
              sessionId: "older-s",
              title: "older topic",
              updatedAt: now - 400 * day,
            },
          ],
          sessionViews: {
            "today-s": {
              busy: false,
              contextRatio: null,
              model: "gpt-5.4",
              ownedByThisFrontend: true,
              pendingAttachments: [],
              activePlan: null,
              agentMode: "chat",
              sessionId: "today-s",
              thinkingLevel: "medium",
              timeline: [],
            },
          },
        },
        messageId: "state-groups",
      });

      fireEvent.click(screen.getByTestId("session-select"));
      const headers = screen
        .getAllByTestId("session-group-header")
        .map((h) => h.textContent);
      expect(headers).toEqual([
        "Today",
        "Yesterday",
        "Last 7 days",
        "Last 30 days",
        "Older",
      ]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("accepts insertReference events and sends reference-only prompts", async () => {
    const { postMessage } = mount();

    await emitReadySessionState("s1");

    await emitState({
      channel: "event",
      content: {
        reference: {
          kind: "file",
          label: "app.ts",
          path: "src/app.ts",
          type: "reference",
        },
        sessionId: "s1",
        type: "insertReference",
      },
      messageId: "event-insert-reference",
    });

    expect(screen.getByTestId("composer-reference-chip").textContent).toContain(
      "app.ts",
    );

    fireEvent.click(screen.getByTestId("send-button"));

    expect(postMessage).toHaveBeenCalledWith(
      expect.objectContaining({
        data: expect.objectContaining({
          segments: [
            {
              kind: "file",
              label: "app.ts",
              lineEnd: null,
              lineStart: null,
              occurrenceId: expect.any(String),
              path: "src/app.ts",
              text: null,
              type: "reference",
            },
            {
              text: " ",
              type: "text",
            },
          ],
          sessionId: "s1",
          text: "app.ts ",
          userMessageId: expect.any(String),
        }),
        type: "prompt",
      }),
    );
  });

  it("applies every reference from one picker transaction", async () => {
    mount();
    await emitReadySessionState("s1");

    await emitState({
      channel: "event",
      content: {
        references: [
          {
            kind: "file",
            label: "app.ts",
            path: "src/app.ts",
            type: "reference",
          },
          {
            kind: "file",
            label: "folder/",
            path: "src/folder/",
            type: "reference",
          },
        ],
        sessionId: "s1",
        type: "insertReferences",
      },
      messageId: "event-insert-reference-batch",
    });

    expect(screen.getAllByTestId("composer-reference-chip")).toHaveLength(2);
    expect(screen.getByLabelText("src/folder/")).toBeTruthy();
  });

  it("keeps independent composer drafts while switching A to B and back", async () => {
    const { postMessage } = mount();
    const snapshot = approvalDraftSnapshot("s1");
    await emitState({
      channel: "state",
      content: snapshot,
      messageId: "state-independent-drafts-s1",
    });

    const selectSession = async (sessionId: "s1" | "s2") => {
      const previousLabel = screen.getByTestId("session-select").textContent;
      if (!screen.queryByTestId("session-dropdown")) fireEvent.click(screen.getByTestId("session-select"));
      fireEvent.click(
        screen.getAllByTestId("session-option").find(
          (option) => option.textContent?.includes(sessionId),
        ) ?? screen.getAllByTestId("session-option")[0],
      );
      expect(screen.queryByTestId("session-dropdown")).toBeNull();
      expect(screen.getByTestId("session-select").textContent).toBe(previousLabel);
      expect(postMessage).toHaveBeenLastCalledWith(expect.objectContaining({
        type: "switchSession", data: { sessionId },
      }));
      await emitState({
        channel: "state",
        content: approvalDraftSnapshot(sessionId),
        messageId: `state-independent-drafts-${sessionId}-${postMessage.mock.calls.length}`,
      });
      expect(screen.queryByTestId("session-dropdown")).toBeNull();
    };

    fireEvent.paste(screen.getByTestId("composer-input"), {
      clipboardData: { getData: () => "draft from A" },
    });
    await selectSession("s2");
    expect(screen.getByTestId("composer-input").textContent?.trim()).toBe("");

    fireEvent.paste(screen.getByTestId("composer-input"), {
      clipboardData: { getData: () => "draft from B" },
    });
    await selectSession("s1");
    expect(screen.getByTestId("composer-input").textContent).toContain("draft from A");

    await selectSession("s2");
    expect(screen.getByTestId("composer-input").textContent).toContain("draft from B");
    expect(postMessage.mock.calls.map(([message]) => message)).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          data: expect.objectContaining({ sessionId: "s1", text: "draft from A" }),
          type: "syncComposerDraft",
        }),
        expect.objectContaining({
          data: expect.objectContaining({ sessionId: "s2", text: "draft from B" }),
          type: "syncComposerDraft",
        }),
      ]),
    );
  });

  it("does not resurrect A's sent draft when confirmation arrives while B is active", async () => {
    const { postMessage } = mount();
    await emitState({
      channel: "state",
      content: approvalDraftSnapshot("s1"),
      messageId: "state-send-in-a",
    });
    fireEvent.paste(screen.getByTestId("composer-input"), {
      clipboardData: { getData: () => "sent from A" },
    });
    fireEvent.click(screen.getByTestId("send-button"));
    const userMessageId = postMessage.mock.calls.find(([message]) => message.type === "prompt")?.[0]
      ?.data?.userMessageId;
    expect(typeof userMessageId).toBe("string");

    const confirmedWhileBActive = approvalDraftSnapshot("s2");
    confirmedWhileBActive.sessionViews.s1.timeline = [{
      id: userMessageId,
      kind: "user",
      text: "sent from A",
      type: "message",
    }];
    await emitState({
      channel: "state",
      content: confirmedWhileBActive,
      messageId: "state-confirm-a-while-b-active",
    });

    const backToA = approvalDraftSnapshot("s1");
    backToA.sessionViews.s1.timeline = confirmedWhileBActive.sessionViews.s1.timeline;
    await emitState({
      channel: "state",
      content: backToA,
      messageId: "state-return-to-a-after-confirmation",
    });
    expect(screen.getByTestId("composer-input").textContent?.trim()).toBe("");
  });

  it("keeps a post-submit edit that returns to the same visible text", async () => {
    const { postMessage } = mount();
    await emitState({
      channel: "state",
      content: approvalDraftSnapshot("s1"),
      messageId: "state-same-text-submit",
    });
    const textbox = screen.getByTestId("composer-input");
    fireEvent.paste(textbox, { clipboardData: { getData: () => "same visible text" } });
    fireEvent.click(screen.getByTestId("send-button"));
    const userMessageId = postMessage.mock.calls.find(([message]) => message.type === "prompt")?.[0]
      ?.data?.userMessageId;
    fireEvent.paste(textbox, { clipboardData: { getData: () => " changed" } });
    fireEvent.keyDown(textbox, { ctrlKey: true, key: "z" });
    fireEvent.paste(textbox, { clipboardData: { getData: () => "same visible text" } });
    expect(textbox.textContent).toContain("same visible text");

    const confirmed = approvalDraftSnapshot("s1");
    confirmed.sessionViews.s1.timeline = [{
      id: userMessageId,
      kind: "user",
      text: "same visible text",
      type: "message",
    }];
    await emitState({
      channel: "state",
      content: confirmed,
      messageId: "state-same-text-submit-confirmed",
    });

    expect(screen.getByTestId("composer-input").textContent).toContain("same visible text");
  });

  it("hydrates every reference from one durable draft snapshot", async () => {
    mount();
    const state = approvalDraftSnapshot("s1");
    state.sessionViews.s1.composerDraft = {
      segments: [
        { kind: "file", label: "app.ts", path: "src/app.ts", type: "reference" },
        { kind: "file", label: "folder/", path: "src/folder/", type: "reference" },
      ],
      text: "app.ts folder/ ",
    };
    await emitState({
      channel: "state",
      content: state,
      messageId: "state-hydrate-reference-batch",
    });

    expect(screen.getAllByTestId("composer-reference-chip")).toHaveLength(2);
    expect(screen.getByLabelText("src/folder/")).toBeTruthy();
  });

  it("merges host-added references into a locally dirty draft", async () => {
    mount();
    await emitReadySessionState("s1");
    await emitState({
      channel: "event",
      content: {
        reference: {
          kind: "file",
          label: "app.ts",
          occurrenceId: "app-occurrence",
          path: "src/app.ts",
          type: "reference",
        },
        sessionId: "s1",
        type: "insertReference",
      },
      messageId: "event-local-reference",
    });

    const state = approvalDraftSnapshot("s1");
    state.sessionViews.s1.composerDraft = {
      segments: [
        { kind: "file", label: "app.ts", path: "src/app.ts", type: "reference", occurrenceId: "app-occurrence" },
        { kind: "file", label: "folder/", path: "src/folder/", type: "reference", occurrenceId: "folder-occurrence" },
      ],
      text: "app.ts folder/ ",
    };
    await emitState({
      channel: "state",
      content: state,
      messageId: "state-host-added-second-reference",
    });

    expect(screen.getAllByTestId("composer-reference-chip")).toHaveLength(2);
    expect(screen.getByLabelText("src/folder/")).toBeTruthy();
  });

  it("does not restore a reference the user removed when an old snapshot repeats", async () => {
    mount();
    const state = approvalDraftSnapshot("s1");
    state.sessionViews.s1.composerDraft = {
      segments: [{ kind: "file", label: "app.ts", path: "src/app.ts", type: "reference" }],
      text: "app.ts ",
    };
    await emitState({
      channel: "state",
      content: state,
      messageId: "state-reference-before-delete",
    });
    fireEvent.click(screen.getByTestId("composer-reference-chip-remove"));
    expect(screen.queryByTestId("composer-reference-chip")).toBeNull();

    await emitState({
      channel: "state",
      content: state,
      messageId: "state-reference-old-repeat",
    });
    expect(screen.queryByTestId("composer-reference-chip")).toBeNull();
  });

  it("keeps composer content until a sent prompt is confirmed, then clears it", async () => {
    const { postMessage } = mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: [],
          },
        },
      },
      messageId: "state-clear-success",
    });

    const textbox = screen.getByTestId("composer-input");
    fireEvent.paste(textbox, {
      clipboardData: {
        getData: (type: string) => (type === "text/plain" ? "send this" : ""),
      },
    });
    fireEvent.click(screen.getByTestId("send-button"));

    expect(textbox.textContent).toContain("send this");

    const promptMessage = postMessage.mock.calls.find(
      ([message]) => message.type === "prompt",
    )?.[0];
    const userMessageId = promptMessage?.data?.userMessageId;
    expect(typeof userMessageId).toBe("string");

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 2,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: [
              {
                id: userMessageId,
                kind: "user",
                text: "send this",
                type: "message",
              },
            ],
          },
        },
      },
      messageId: "state-clear-success-confirmed",
    });

    expect(screen.getByTestId("composer-input").textContent?.trim()).toBe("");
  });

  it("keeps composer content when a sent prompt fails", async () => {
    const { postMessage } = mount();

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: [],
          },
        },
      },
      messageId: "state-clear-failed",
    });

    const textbox = screen.getByTestId("composer-input");
    fireEvent.paste(textbox, {
      clipboardData: {
        getData: (type: string) => (type === "text/plain" ? "keep me" : ""),
      },
    });
    fireEvent.click(screen.getByTestId("send-button"));

    const promptMessage = postMessage.mock.calls.find(
      ([message]) => message.type === "prompt",
    )?.[0];
    const userMessageId = promptMessage?.data?.userMessageId;
    expect(typeof userMessageId).toBe("string");

    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 2,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: [
              {
                deliveryError: "busy",
                deliveryState: "failed",
                id: userMessageId,
                kind: "user",
                retryable: true,
                text: "keep me",
                type: "message",
              },
            ],
          },
        },
      },
      messageId: "state-clear-failed-result",
    });

    expect(screen.getByTestId("composer-input").textContent).toContain(
      "keep me",
    );
  });

  it("ignores malformed insertReference events without a concrete session id", async () => {
    mount();

    await emitReadySessionState("s1");

    await emitState({
      channel: "event",
      content: {
        reference: {
          kind: "file",
          label: "app.ts",
          path: "src/app.ts",
          type: "reference",
        },
        sessionId: null,
        type: "insertReference",
      },
      messageId: "event-invalid-insert-reference",
    });

    expect(screen.queryByTestId("composer-reference-chip")).toBeNull();
  });

  it("debounces @ searches, routes fresh results, and drops stale ones", async () => {
    vi.useFakeTimers();
    try {
      const { postMessage } = mount();
      await emitReadySessionState("s1");
      postMessage.mockClear();

      const textbox = screen.getByTestId("composer-input");
      await act(async () => {
        fireEvent.paste(textbox, {
          clipboardData: {
            getData: (type: string) => (type === "text/plain" ? "@app" : ""),
          },
        });
      });

      expect(
        screen.getByTestId("context-search-loading").textContent,
      ).toContain("Searching");
      expect(postMessage).not.toHaveBeenCalled();

      await act(async () => {
        await vi.advanceTimersByTimeAsync(150);
      });

      const searchIntent = postMessage.mock.calls.find(
        ([message]) => message.type === "searchContext",
      )?.[0];
      expect(searchIntent?.data).toMatchObject({
        kind: "file",
        query: "app",
        sessionId: "s1",
      });

      await emitState({
        channel: "event",
        content: {
          matches: [
            {
              description: "old",
              reference: {
                kind: "file",
                label: "old.ts",
                path: "old/old.ts",
                type: "reference",
              },
            },
          ],
          query: "app",
          requestId: "stale-request",
          truncated: false,
          type: "contextSearchResult",
          workspaceAvailable: true,
        },
        messageId: "stale-result",
      });
      expect(screen.queryByText("old.ts")).toBeNull();

      await emitState({
        channel: "event",
        content: {
          matches: [
            {
              description: "src",
              reference: {
                kind: "file",
                label: "app.ts",
                path: "src/app.ts",
                type: "reference",
              },
            },
          ],
          query: "app",
          requestId: searchIntent?.data?.requestId ?? "missing",
          truncated: false,
          type: "contextSearchResult",
          workspaceAvailable: true,
        },
        messageId: "fresh-result",
      });

      expect(screen.getByTestId("context-search-dropdown")).toBeTruthy();
      expect(screen.getByTitle("src/app.ts")).toBeTruthy();
      expect(screen.getByText("src")).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it("warns once and closes the menu when @ search runs without a workspace", async () => {
    vi.useFakeTimers();
    try {
      const { postMessage } = mount();
      await emitReadySessionState("s1");
      postMessage.mockClear();

      const textbox = screen.getByTestId("composer-input");
      await act(async () => {
        fireEvent.paste(textbox, {
          clipboardData: {
            getData: (type: string) => (type === "text/plain" ? "@app" : ""),
          },
        });
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(150);
      });
      const firstSearch = postMessage.mock.calls.find(
        ([message]) => message.type === "searchContext",
      )?.[0];
      expect(firstSearch?.data?.requestId).toBeTruthy();

      await emitState({
        channel: "event",
        content: {
          matches: [],
          query: "app",
          requestId: firstSearch?.data?.requestId ?? "missing",
          truncated: false,
          type: "contextSearchResult",
          workspaceAvailable: false,
        },
        messageId: "no-workspace-result-1",
      });

      expect(
        postMessage.mock.calls.filter(
          ([message]) => message.type === "showWarningMessage",
        ),
      ).toHaveLength(1);
      expect(screen.queryByTestId("context-search-dropdown")).toBeNull();

      postMessage.mockClear();
      await act(async () => {
        fireEvent.paste(textbox, {
          clipboardData: {
            getData: (type: string) => (type === "text/plain" ? "@app" : ""),
          },
        });
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(150);
      });
      const secondSearch = postMessage.mock.calls.find(
        ([message]) => message.type === "searchContext",
      )?.[0];
      await emitState({
        channel: "event",
        content: {
          matches: [],
          query: "app",
          requestId: secondSearch?.data?.requestId ?? "missing-2",
          truncated: false,
          type: "contextSearchResult",
          workspaceAvailable: false,
        },
        messageId: "no-workspace-result-2",
      });

      expect(
        postMessage.mock.calls.filter(
          ([message]) => message.type === "showWarningMessage",
        ),
      ).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps the previous @ results visible while the next query is debouncing", async () => {
    vi.useFakeTimers();
    try {
      const { postMessage } = mount();
      await emitReadySessionState("s1");
      postMessage.mockClear();

      const textbox = screen.getByTestId("composer-input");
      await act(async () => {
        fireEvent.paste(textbox, {
          clipboardData: {
            getData: (type: string) => (type === "text/plain" ? "@app" : ""),
          },
        });
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(150);
      });

      const searchIntent = postMessage.mock.calls.find(
        ([message]) => message.type === "searchContext",
      )?.[0];
      await emitState({
        channel: "event",
        content: {
          matches: [
            {
              description: "src",
              reference: {
                kind: "file",
                label: "app.ts",
                path: "src/app.ts",
                type: "reference",
              },
            },
          ],
          query: "app",
          requestId: searchIntent?.data?.requestId ?? "missing",
          truncated: false,
          type: "contextSearchResult",
          workspaceAvailable: true,
        },
        messageId: "context-search-result-app",
      });

      postMessage.mockClear();
      await act(async () => {
        fireEvent.paste(textbox, {
          clipboardData: {
            getData: (type: string) => (type === "text/plain" ? "l" : ""),
          },
        });
      });

      expect(screen.getByTitle("src/app.ts")).toBeTruthy();
      expect(
        screen.getByTestId("context-search-loading-inline").textContent,
      ).toContain("Searching");
      expect(postMessage).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows only the composer capability hint when pasted attachments are unsupported", async () => {
    const { postMessage } = mount();
    await emitState({
      channel: "state",
      content: {
        activeSessionId: "s1",
        availableModelCapabilities: {
          "gpt-5.4": [],
        },
        availableModels: ["gpt-5.4"],
        ready: true,
        sessions: [
          {
            busy: false,
            isCurrent: true,
            ownedByThisFrontend: true,
            sessionId: "s1",
            title: null,
            updatedAt: 1,
          },
        ],
        sessionViews: {
          s1: {
            busy: false,
            contextRatio: null,
            hasMoreHistory: false,
            historyLoading: false,
            model: "gpt-5.4",
            ownedByThisFrontend: true,
            pendingAttachments: [],
            activePlan: null,
            agentMode: "chat",
            sessionId: "s1",
            thinkingLevel: "high",
            timeline: [],
          },
        },
      },
      messageId: "state-unsupported-paste",
    });
    postMessage.mockClear();

    const textbox = screen.getByTestId("composer-input");
    const file = new File(["x"], "shot.png", { type: "image/png" });
    await act(async () => {
      fireEvent.paste(textbox, {
        clipboardData: {
          getData: () => "",
          items: [
            {
              getAsFile: () => file,
              kind: "file",
              type: file.type,
            },
          ],
        },
      });
    });

    expect(await screen.findByText(/does not declare vision capability/)).toBeTruthy();
    expect(
      postMessage.mock.calls.filter(([message]) => message.type === "showWarningMessage"),
    ).toHaveLength(0);
  });

  it("closes an active @ dropdown when the active session changes", async () => {
    const { postMessage } = mount();
    await emitReadySessionState("s1");
    postMessage.mockClear();

    const textbox = screen.getByTestId("composer-input");
    await act(async () => {
      fireEvent.paste(textbox, {
        clipboardData: {
          getData: (type: string) => (type === "text/plain" ? "@app" : ""),
        },
      });
    });

    expect(screen.getByTestId("context-search-dropdown")).toBeTruthy();

    await emitReadySessionState("s2");

    expect(screen.queryByTestId("context-search-dropdown")).toBeNull();
  });

  it("opens the checkpoint dialog first, then posts don't-revert and refills the composer after truncation", async () => {
    const { postMessage } = mount();
    await emitCheckpointSessionState(
      [
        {
          id: "assistant-1",
          kind: "assistant",
          text: "checkpoint reached",
          type: "message",
        },
        {
          id: "user-2",
          kind: "user",
          text: "follow-up prompt",
          type: "message",
        },
        {
          id: "assistant-2",
          kind: "assistant",
          text: "newer answer",
          type: "message",
        },
      ],
      [
        {
          changedFiles: ["src/app.ts", "src/state.ts"],
          createdAt: "2026-07-12T12:00:00Z",
          id: "ck-1",
          kind: "turn_end",
          messageAnchor: "assistant-1",
        },
      ],
    );

    postMessage.mockClear();
    fireEvent.click(screen.getByTestId("checkpoint-marker-button"));

    expect(screen.getByTestId("cp-confirm-dialog")).toBeTruthy();
    expect(postMessage).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("cp-confirm-dont-revert"));

    expect(postMessage).toHaveBeenCalledWith({
      data: {
        checkpointId: "ck-1",
        revertFiles: false,
        sessionId: "s1",
      },
      messageId: expect.any(String),
      type: "restoreCheckpoint",
    });

    await emitCheckpointSessionState(
      [
        {
          id: "assistant-1",
          kind: "assistant",
          text: "checkpoint reached",
          type: "message",
        },
      ],
      [
        {
          changedFiles: ["src/app.ts", "src/state.ts"],
          createdAt: "2026-07-12T12:00:00Z",
          id: "ck-1",
          kind: "turn_end",
          messageAnchor: "assistant-1",
        },
      ],
    );

    expect(screen.queryByTestId("cp-confirm-dialog")).toBeNull();
    expect(screen.getByTestId("composer-input").textContent).toContain(
      "follow-up prompt",
    );
  });

  it("does nothing when the checkpoint dialog is cancelled or dismissed with Escape", async () => {
    const { postMessage } = mount();
    await emitCheckpointSessionState(
      [
        {
          id: "assistant-1",
          kind: "assistant",
          text: "checkpoint reached",
          type: "message",
        },
        {
          id: "user-2",
          kind: "user",
          text: "follow-up prompt",
          type: "message",
        },
        {
          id: "assistant-2",
          kind: "assistant",
          text: "newer answer",
          type: "message",
        },
      ],
      [
        {
          changedFiles: ["src/app.ts"],
          createdAt: "2026-07-12T12:03:00Z",
          id: "ck-cancel",
          kind: "turn_end",
          messageAnchor: "assistant-1",
        },
      ],
    );

    const composerTextBefore =
      screen.getByTestId("composer-input").textContent ?? "";
    postMessage.mockClear();

    fireEvent.click(screen.getByTestId("checkpoint-marker-button"));
    expect(screen.getByTestId("cp-confirm-dialog")).toBeTruthy();

    fireEvent.click(screen.getByTestId("cp-confirm-cancel"));

    expect(screen.queryByTestId("cp-confirm-dialog")).toBeNull();
    expect(postMessage).not.toHaveBeenCalled();
    expect(screen.getByText("follow-up prompt")).toBeTruthy();
    expect(screen.getByText("newer answer")).toBeTruthy();
    expect(screen.getByTestId("composer-input").textContent ?? "").toBe(
      composerTextBefore,
    );

    fireEvent.click(screen.getByTestId("checkpoint-marker-button"));
    expect(screen.getByTestId("cp-confirm-dialog")).toBeTruthy();

    fireEvent.keyDown(document, { key: "Escape" });

    expect(screen.queryByTestId("cp-confirm-dialog")).toBeNull();
    expect(postMessage).not.toHaveBeenCalled();
    expect(screen.getByText("follow-up prompt")).toBeTruthy();
    expect(screen.getByText("newer answer")).toBeTruthy();
    expect(screen.getByTestId("composer-input").textContent ?? "").toBe(
      composerTextBefore,
    );
  });

  it("posts revertFiles=true when the Revert action is chosen", async () => {
    const { postMessage } = mount();
    await emitCheckpointSessionState(
      [
        {
          id: "assistant-1",
          kind: "assistant",
          text: "checkpoint reached",
          type: "message",
        },
        {
          id: "user-3",
          kind: "user",
          text: "revert me",
          type: "message",
        },
      ],
      [
        {
          changedFiles: ["src/app.ts"],
          createdAt: "2026-07-12T12:05:00Z",
          id: "ck-2",
          kind: "turn_end",
          messageAnchor: "assistant-1",
        },
      ],
    );

    postMessage.mockClear();
    fireEvent.click(screen.getByTestId("checkpoint-marker-button"));
    fireEvent.click(screen.getByTestId("cp-confirm-revert"));

    expect(postMessage).toHaveBeenCalledWith({
      data: {
        checkpointId: "ck-2",
        revertFiles: true,
        sessionId: "s1",
      },
      messageId: expect.any(String),
      type: "restoreCheckpoint",
    });
  });

  it("replays background wait slices and keeps the bash card loading until the background task finishes", async () => {
    vi.useFakeTimers();
    try {
      const startedAt = new Date("2026-07-21T07:00:00.000Z").getTime();
      vi.setSystemTime(startedAt);
      mount();

      await emitTranscriptSessionState({
        busy: true,
        messageId: "countdown-start",
        timeline: [
          {
            args: {
              command: "sleep 12; echo TOKEN_MULTI_TIMEOUT",
              run_in_background: true,
            },
            backgroundRunning: true,
            backgroundTaskId: "task-1",
            id: "tool-bash-background",
            isError: false,
            status: "complete",
            summary:
              '{"taskId":"task-1","logPath":"/tmp/task-1.log","startedAtUnixMs":1752000000000}',
            toolCallId: "tc-bash-background",
            toolName: "bash",
            type: "tool",
          },
          {
            args: { block: true, task_id: "task-1", wait_ms: 10000 },
            id: "tool-task-output-1",
            isError: false,
            startedAt,
            status: "running",
            toolCallId: "tc-task-output-1",
            toolName: "task_output",
            type: "tool",
          },
        ],
      });

      expect(screen.getByText("Running in background")).toBeTruthy();
      expect(screen.getByText("Waiting up to 10s for shell")).toBeTruthy();

      await act(async () => {
        vi.advanceTimersByTime(1000);
      });
      expect(screen.getByText("Waiting up to 9s for shell")).toBeTruthy();

      await emitTranscriptSessionState({
        busy: true,
        messageId: "countdown-second-slice",
        timeline: [
          {
            args: {
              command: "sleep 12; echo TOKEN_MULTI_TIMEOUT",
              run_in_background: true,
            },
            backgroundRunning: true,
            backgroundTaskId: "task-1",
            id: "tool-bash-background",
            isError: false,
            status: "complete",
            summary:
              '{"taskId":"task-1","logPath":"/tmp/task-1.log","startedAtUnixMs":1752000000000}',
            toolCallId: "tc-bash-background",
            toolName: "bash",
            type: "tool",
          },
          {
            args: { block: true, task_id: "task-1", wait_ms: 10000 },
            id: "tool-task-output-1",
            isError: false,
            startedAt,
            status: "complete",
            summary: '{"wakeReason":"wait_window_elapsed"}',
            toolCallId: "tc-task-output-1",
            toolName: "task_output",
            type: "tool",
          },
          {
            args: { block: true, task_id: "task-1", wait_ms: 5000 },
            id: "tool-task-output-2",
            isError: false,
            startedAt: startedAt + 1000,
            status: "running",
            toolCallId: "tc-task-output-2",
            toolName: "task_output",
            type: "tool",
          },
        ],
      });

      expect(screen.getAllByText("Waited for shell")).toHaveLength(1);
      expect(screen.getByText("Running in background")).toBeTruthy();
      expect(screen.getByText("Waiting up to 5s for shell")).toBeTruthy();

      await act(async () => {
        vi.advanceTimersByTime(1000);
      });
      expect(screen.getByText("Waiting up to 4s for shell")).toBeTruthy();

      await emitTranscriptSessionState({
        busy: false,
        messageId: "countdown-finished",
        timeline: [
          {
            args: {
              command: "sleep 12; echo TOKEN_MULTI_TIMEOUT",
              run_in_background: true,
            },
            backgroundExitCode: 0,
            backgroundRunning: false,
            backgroundTaskId: "task-1",
            id: "tool-bash-background",
            isError: false,
            status: "complete",
            summary:
              '{"taskId":"task-1","logPath":"/tmp/task-1.log","startedAtUnixMs":1752000000000}',
            toolCallId: "tc-bash-background",
            toolName: "bash",
            type: "tool",
          },
          {
            args: { block: true, task_id: "task-1", wait_ms: 10000 },
            id: "tool-task-output-1",
            isError: false,
            startedAt,
            status: "complete",
            summary: '{"wakeReason":"wait_window_elapsed"}',
            toolCallId: "tc-task-output-1",
            toolName: "task_output",
            type: "tool",
          },
          {
            args: { block: true, task_id: "task-1", wait_ms: 5000 },
            id: "tool-task-output-2",
            isError: false,
            startedAt: startedAt + 1000,
            status: "complete",
            summary: "{}",
            toolCallId: "tc-task-output-2",
            toolName: "task_output",
            type: "tool",
          },
        ],
      });

      expect(screen.queryByText(/Waiting up to .* for shell/)).toBeNull();
      expect(screen.queryByText("Running in background")).toBeNull();
      expect(screen.getByText("Ran")).toBeTruthy();
      expect(screen.getAllByText("Waited for shell")).toHaveLength(2);
    } finally {
      vi.useRealTimers();
    }
  });

});
