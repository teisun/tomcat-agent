import * as fs from "node:fs/promises";
import * as os from "node:os";
import * as path from "node:path";

import { afterEach, describe, expect, it, vi } from "vitest";
import * as vscode from "vscode";

import {
  TomcatWebviewViewProvider,
  buildAttachmentOpenDialogOptions,
  classifyPickedUri,
  parseModelCatalog,
  parsePlanFrontmatter,
  readPlanMetadata,
} from "../provider";
import type { FileDiffLine, HostToWebviewFrame, WebviewToolDisplayFile } from "../protocol";
import { isWebviewIntent } from "../protocol";
import type { WebviewStateStore } from "../state";
import { setLocale, translate } from "../../../shared/i18n";

const __testing = (
  vscode as typeof vscode & {
    __testing: {
      registerDirectory(dirPath: string): void;
      setErrorMessageHandler(handler: ((message: string, items: string[]) => string | undefined) | undefined): void;
      setWarningMessageHandler(
        handler:
          | ((message: string, items: Array<string | vscode.MessageItem>, options?: { detail?: string; modal?: boolean }) => string | vscode.MessageItem | undefined)
          | undefined,
      ): void;
      registerFile(filePath: string, text: string): void;
      reset(): void;
      setConfiguration(key: string, value: unknown): void;
    };
  }
).__testing;

const remoteErrorDetail = "LLM调用错误: API 错误 403: <!DOCTYPE html><html><title>403 Forbidden</title>";
const remoteErrorSummary = "API 错误 403 · aigateway.sunmi.com · Request-Id req-123";

it("explains an empty window's missing workspace without inventing a session", async () => {
  __testing.reset();
  setLocale("en");
  const reportBootstrapFailure = vi.fn();
  const provider = new TomcatWebviewViewProvider({
    extensionUri: vscode.Uri.file("/workspace/extension"),
    extensionMode: vscode.ExtensionMode.Development,
    getDefaultCwd: () => undefined,
    ide: {} as never,
    initialize: async () => ({ attachmentRoot: null, capabilities: [], protocolVersion: 2, sessionId: null, serverVersion: "0.1.81" }),
    messenger: { onEvent: () => ({ dispose() {} }) } as never,
    sessionRouter: {} as never,
    reportBootstrapFailure,
  });
  const host = provider as any;
  const logging = vi.spyOn(console, "error").mockImplementation(() => undefined);
  vi.spyOn(host, "refreshModels").mockResolvedValue(undefined);
  vi.spyOn(host.sessionPool, "refresh").mockRejectedValue(new Error("scope_requires_cwd"));
  try {
    await provider.dispatchTestIntent({ type: "ready", messageId: "empty-window" });
    expect(provider.currentState()).toMatchObject({
      activeSessionId: null,
      connectionStatus: "workspace_required",
      ready: false,
    });
    expect(provider.currentState().connectionFailure).toBeUndefined();
    await provider.setServeConnectionState("ready");
    expect(provider.currentState()).toMatchObject({ connectionStatus: "workspace_required", ready: false });
    expect(reportBootstrapFailure).not.toHaveBeenCalled();
    expect(logging).not.toHaveBeenCalled();
  } finally {
    provider.dispose();
    logging.mockRestore();
  }
});

it("projects live remote input through the provider without fetching history or touching the queue", async () => {
  const getMessages = vi.fn();
  let receive!: (event: any) => void;
  const provider = new TomcatWebviewViewProvider({
    extensionUri: vscode.Uri.file("/workspace/extension"), getDefaultCwd: () => "/workspace", ide: {} as never,
    initialize: async () => ({ capabilities: [] } as never),
    messenger: { onEvent: (callback: typeof receive) => { receive = callback; return { dispose() {} }; } } as never,
    sessionRouter: { getMessages } as never,
  });
  const host = provider as any;
  host.stateStore.setActiveSession("s1");
  host.stateStore.applySessionOpen({ sessionId: "s1", access: "observe", origin: null });
  host.draftStore.update("s1", () => ({ text: "keep my draft", segments: [], attachments: [] }));
  host.messageQueue.pause("s1");
  const draft = host.draftStore.peek("s1");
  const queue = host.messageQueue.view("s1");
  const broadcast = vi.spyOn(host, "broadcastMutation").mockResolvedValue(undefined);
  try {
    receive({ type: "session.user_message", sessionId: "s1", userMessageId: "remote", message: { role: "user", content: "continued in ACP", rewindEligible: true } });
    await host.serveEventQueue;
    expect(provider.currentState().sessionViews.s1.timeline).toEqual([expect.objectContaining({ id: "remote", kind: "user", text: "continued in ACP" })]);
    expect(broadcast).toHaveBeenCalledWith(expect.objectContaining({ kind: "patch" }), expect.anything());
    expect(getMessages).not.toHaveBeenCalled();
    expect(host.draftStore.peek("s1")).toEqual(draft);
    expect(host.messageQueue.view("s1")).toEqual(queue);
    expect(provider.currentState().sessionViews.s1.access).toBe("observe");
  } finally { provider.dispose(); }
});

it("reports rejected thumbnail storage without removing the original attachment", async () => {
  const request = vi.fn().mockResolvedValue({ success: false });
  const provider = new TomcatWebviewViewProvider({
    extensionUri: vscode.Uri.file("/workspace/extension"), getDefaultCwd: () => "/workspace", ide: {} as never,
    initialize: async () => ({ capabilities: [] } as never),
    messenger: { onEvent: () => ({ dispose() {} }), request } as never, sessionRouter: {} as never,
  });
  const host = provider as any;
  const sha = "a".repeat(64);
  host.draftStore.update("s1", () => ({ text: "", segments: [], attachments: [{ id: "image", blobSha: sha, kind: "image", hasThumb: false }] }));
  const post = vi.spyOn(host, "postEvent").mockResolvedValue(undefined);
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  try {
    await host.storeGeneratedThumbnail({ sessionId: "s1", blobSha: sha, thumbBase64: "fixture" });
    expect(request).toHaveBeenCalledWith({ sessionId: "s1", type: "cache_attachment_thumbnail", thumbnail: { sourceSha: sha, thumbBase64: "fixture" } });
    expect(post).toHaveBeenCalledWith({ type: "attachmentThumbnailFailed", sessionId: "s1", blobSha: sha });
    expect(host.draftStore.peek("s1").attachments).toEqual([{ id: "image", blobSha: sha, kind: "image", hasThumb: false }]);
  } finally { warn.mockRestore(); provider.dispose(); }
});

describe("shared-session draft hydration", () => {
  it.each([false, true])("renews observed drafts only with shared-input capability (%s)", async sharedInput => {
    const retainAttachmentLeases = vi.fn().mockResolvedValue(undefined);
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"), getDefaultCwd: () => "/workspace", ide: {} as never,
      initialize: async () => ({ capabilities: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      sessionRouter: { retainAttachmentLeases } as never,
    });
    const host = provider as any;
    host.initialized = { capabilities: sharedInput ? ["shared_session_input"] : [] };
    host.stateStore.setActiveSession("host");
    host.stateStore.applySessionOpen({ sessionId: "host", access: "observe" });
    const attachment = { id: "image", blobSha: "a".repeat(64), bytes: 10, filename: "image.png", kind: "image", mimeType: "image/png" };
    vi.spyOn(host.draftStore, "hydrate").mockResolvedValue({ text: "saved", segments: [], attachments: [attachment] });
    try {
      await host.hydrateDraft("host");
      if (sharedInput) expect(retainAttachmentLeases).toHaveBeenCalledExactlyOnceWith("host", [{ blobSha: attachment.blobSha, providerSha: null }]);
      else expect(retainAttachmentLeases).not.toHaveBeenCalled();
      expect(provider.currentState().sessionViews.host.access).toBe("observe");
    } finally { provider.dispose(); }
  });
});

describe("observer question lifecycle", () => {
  it("reuses pending answers and drops remote termination without caching or closing a reissued question", async () => {
    __testing.reset();
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"), getDefaultCwd: () => "/workspace", ide: {} as never,
      initialize: async () => ({ capabilities: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never, sessionRouter: {} as never,
    });
    const host = provider as any;
    host.stateStore.setActiveSession("observed");
    host.stateStore.applySessionOpen({ sessionId: "observed", access: "observe" });
    const request = { requestId: "question", responseEvent: "response-question", toolCallId: "question-tool", questions: [{
      id: "choice", prompt: "Choose", options: [{ id: "a", label: "A", recommended: true }, { id: "b", label: "B" }],
    }] };
    const old = new AbortController();
    const first = provider.askUser(request, "observed", old.signal);
    const duplicate = provider.askUser(request, "observed", old.signal);
    expect(host.pendingQuestions.size).toBe(1);
    old.abort();
    const resumed = provider.askUser(request, "observed");
    await expect(first).resolves.toMatchObject({ result: { outcome: "host_disconnected" } });
    await expect(duplicate).resolves.toMatchObject({ result: { outcome: "host_disconnected" } });
    expect(host.pendingQuestions.size).toBe(1);
    expect(host.finalizedQuestionResults.size).toBe(0);
    expect(provider.currentState().sessionViews.observed.timeline).toEqual(expect.arrayContaining([
      expect.objectContaining({ type: "approval", resolved: false, live: true }),
    ]));
    const answer = { answers: [{ questionId: "choice", optionIds: ["b"], pickedRecommended: false }], outcome: "answered" as const, cancelled: false };
    await provider.dispatchTestIntent({ type: "answerQuestion", messageId: "answer", data: { sessionId: "observed", requestId: "question", result: answer } });
    await expect(resumed).resolves.toMatchObject({ result: answer });
    expect(host.finalizedQuestionResults.size).toBe(1);
    // A local submission is not an authoritative server tool result (another window may win).
    expect(provider.currentState().sessionViews.observed.timeline.some(item => item.type === "tool")).toBe(false);
    const skipped = provider.askUser({ ...request, requestId: "skip-question" }, "observed");
    await provider.dispatchTestIntent({ type: "answerQuestion", messageId: "cannot-cancel", data: { sessionId: "observed", requestId: "skip-question", result: { answers: [], cancelled: true, outcome: "interrupted" } } });
    expect(host.pendingQuestions.get("observed\0skip-question").settled).toBe(false);
    await provider.dispatchTestIntent({ type: "answerQuestion", messageId: "skip", data: { sessionId: "observed", requestId: "skip-question", result: { answers: [], cancelled: true, outcome: "skipped" } } });
    await expect(skipped).resolves.toMatchObject({ result: { outcome: "answered", cancelled: false, answers: [{ questionId: "choice", skipped: true, optionIds: [] }] } });
    provider.dispose();
  });
});

describe("Host message queue integration", () => {
  function setup() {
    __testing.reset();
    const request = vi.fn(async (_message: any) => ({ success: true }));
    const setModel = vi.fn(), setMode = vi.fn();
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"), getDefaultCwd: () => "/workspace", ide: {} as never,
      initialize: async () => ({ capabilities: ["message_queue"] } as never),
      messenger: { onEvent: () => ({ dispose() {} }), request, sendSetModel: setModel, sendSetPlanMode: setMode } as never,
      sessionRouter: {} as never,
    });
    const host = provider as any;
    host.initialized = { capabilities: ["message_queue"] };
    host.stateStore.setActiveSession("s");
    host.stateStore.applySessionState({ sessionId: "s", busy: true, model: "A", agentMode: "chat" });
    vi.spyOn(host, "ensureWebviewSession").mockResolvedValue("s");
    vi.spyOn(host, "ensureWebviewSessionWithoutHistory").mockResolvedValue("s");
    return { provider, host, request, setModel, setMode };
  }
  it.each(["control", "observe"])("clears a missed observer idle on reopen with %s access and sends the next prompt", async access => {
    const { host, provider, request } = setup();
    try {
      const origin = { kind: "acp", clientName: "multica-agent-sdk" };
      const router = host.deps.sessionRouter;
      let running = true;
      router.switchSession = async (sessionId: string) => sessionId === "s" ? { sessionId, access, origin } : { sessionId, access: "control" };
      router.getState = async (sessionId: string) => ({ sessionId, busy: sessionId === "s" && running, interrupted: !running && access === "control" });
      router.listSessions = async () => ({ sessions: [await router.getState("s"), await router.getState("other")] });
      host.stateStore.applySessionOpen({ sessionId: "s", access: "observe", origin });
      await host.handleServeEvent({ type: "agent_start", sessionId: "s" });
      await host.switchSessionView("other");
      await host.switchSessionView("s");
      expect(provider.currentState().sessionViews.s.busy).toBe(true);
      await host.switchSessionView("other");
      // Only the controller and the active observer receive agent_idle.
      running = false;
      await host.switchSessionView("s");
      expect(provider.currentState().sessionViews.s.busy).toBe(false);
      await host.handleIntent({ type: "prompt", messageId: "next", data: { sessionId: "s", text: "next", userMessageId: "next" } });
      expect(request).toHaveBeenCalledWith(expect.objectContaining({ type: "prompt", sessionId: "s", text: "next" }));
    } finally { provider.dispose(); }
  });

  it.each(["state", "list"])("does not let a %s snapshot requested before agent_start clear the new turn", async source => {
    const { host, provider } = setup();
    try {
      let resolve!: (value: unknown) => void;
      const router = host.deps.sessionRouter, idle = { sessionId: "s", busy: false };
      const late = () => new Promise(done => { resolve = done; });
      host.stateStore.applySessionOpen({ sessionId: "s", access: "control" });
      router.getState = vi.fn().mockResolvedValue({ ...idle, busy: true });
      if (source === "state") router.getState.mockImplementationOnce(late);
      else router.listSessions = vi.fn(late);
      const refresh = source === "state" ? host.refreshSessionState("s") : host.refreshSessions({ post: false });
      await vi.waitFor(() => expect(resolve).toBeTypeOf("function"));
      await host.handleServeEvent({ type: "agent_start", sessionId: "s" });
      resolve(source === "state" ? idle : { sessions: [idle] });
      await refresh;
      expect(host.stateStore.view().sessionViews.s.busy).toBe(true);
      expect(host.stateStore.view().sessions.find((tab: { sessionId: string }) => tab.sessionId === "s").busy).toBe(true);
    } finally { provider.dispose(); }
  });

  it("keeps a background observer's queued message for review when its turn ended unseen", async () => {
    const { host, provider, request } = setup();
    try {
      let running = true;
      const router = host.deps.sessionRouter;
      router.switchSession = async (sessionId: string) => ({ sessionId, access: sessionId === "s" ? "observe" : "control" });
      router.getState = async (sessionId: string) => ({ sessionId, busy: sessionId === "s" && running });
      router.listSessions = async () => ({ sessions: [await router.getState("s"), await router.getState("other")] });
      await host.switchSessionView("s");
      host.messageQueue.enqueue("s", { userMessageId: "q", text: "queued", segments: [], attachments: [] });
      await host.switchSessionView("other");
      running = false;
      await host.refreshSessions();
      // The list alone corrects both the tab and the background view.
      expect(provider.currentState().sessionViews.s.busy).toBe(false);
      await host.switchSessionView("s");
      expect(provider.currentState().sessionViews.s.messageQueue).toMatchObject({ paused: true, items: [{ text: "queued", status: "queued" }] });
      expect(request).not.toHaveBeenCalledWith(expect.objectContaining({ type: "prompt" }));
    } finally { provider.dispose(); }
  });

  it.each(["setModel", "restoreCheckpoint", "compact", "runSlashCommand", "rewindAndResend"])("refreshes and explains a removed worktree on %s", async type => {
    const f = setup();
    try {
      const active = { sessionId: "s", busy: false, cwd: "/job" };
      f.host.stateStore.applySessionState(active);
      f.host.initialized.capabilities.push("rewind_and_resend", "run_slash_command");
      const failure = { success: false, error: "session_cwd_missing" };
      f.setModel.mockResolvedValue(failure);
      f.request.mockResolvedValue(failure);
      const router = f.host.deps.sessionRouter;
      router.getState = vi.fn().mockResolvedValue({ ...active, cwdMissing: true });
      router.restoreCheckpoint = router.compact = router.runSlashCommand = vi.fn().mockRejectedValue(new Error(failure.error));
      const event = vi.spyOn(f.host, "postEvent");
      await f.host.handleIntent({ type, messageId: "failed", data: { sessionId: "s", modelId: "B", messageId: "old",
        text: "updated", files: "keep", segments: [], attachments: [], checkpointId: "ck", revertFiles: false } });
      const view = f.provider.currentState().sessionViews.s;
      expect(view.cwdMissing).toBe(true);
      const detail = translate("en", "session.cwdMissing");
      if (type === "rewindAndResend") {
        expect(event).toHaveBeenCalledWith(expect.objectContaining({ error: failure.error, errorDetail: detail }));
      } else {
        expect(view.timeline).toContainEqual(expect.objectContaining({ text: detail }));
      }
    } finally { f.provider.dispose(); }
  });

  it("refreshes read-only state when a worktree disappears between opening and sending", async () => {
    const f = setup();
    const active = { sessionId: "s", busy: false, cwd: "/job" };
    f.host.stateStore.applySessionState(active);
    f.host.deps.sessionRouter.getState = vi.fn().mockResolvedValue({ ...active, cwdMissing: true });
    f.request.mockResolvedValueOnce({ success: false, error: "session_cwd_missing" } as never);
    await f.host.handleIntent({ type: "prompt", messageId: "send", data: { sessionId: "s", text: "X", userMessageId: "X" } });
    await vi.waitFor(() => expect(f.provider.currentState().sessionViews.s.cwdMissing).toBe(true));
    expect(f.provider.currentState().sessionViews.s.timeline).toContainEqual(expect.objectContaining({ text: translate("en", "session.cwdMissing") }));
    f.provider.dispose();
  });
  it("captures only selected attachments and does not overwrite a newer draft during delayed preparation", async () => {
    const f = setup();
    const photo = (id: string) => ({ id, blobSha: "a".repeat(64), bytes: 10, filename: `${id}.png`, kind: "image", mimeType: "image/png" });
    f.host.draftStore.update("s", () => ({ text: "newer draft", segments: [{ type: "text", text: "newer draft" }], attachments: [photo("prior"), photo("later")] }));
    await f.host.handleIntent({ type: "prompt", messageId: "frozen", data: { sessionId: "s", text: "frozen", segments: [{ type: "text", text: "frozen" }], attachmentIds: ["prior"], userMessageId: "frozen" } });
    expect(f.provider.currentState().sessionViews.s.messageQueue?.items[0].attachments.map(a => a.id)).toEqual(["prior"]);
    expect(f.host.draftStore.peek("s").text).toBe("newer draft");
    expect(f.host.draftStore.peek("s").attachments.map((a: any) => a.id)).toEqual(["prior", "later"]);
    f.provider.dispose();
  });
  it("busy submits remain content-only; picker edits do not send RPC or override the session", async () => {
    const f = setup();
    await f.host.handleIntent({ type: "prompt", messageId: "submit", data: { sessionId: "s", text: "X", userMessageId: "X" } });
    expect(f.request).not.toHaveBeenCalled();
    expect(f.provider.currentState().sessionViews.s.messageQueue?.items[0].text).toBe("X");
    expect(f.host.draftStore.peek("s").text).toBe("");
    await f.host.handleIntent({ type: "setModel", messageId: "model", data: { sessionId: "s", modelId: "B" } });
    await f.host.handleIntent({ type: "setPlanMode", messageId: "mode", data: { sessionId: "s", action: "enter" } });
    expect(f.setModel).not.toHaveBeenCalled(); expect(f.setMode).not.toHaveBeenCalled();
    expect(f.provider.currentState().sessionViews.s).toMatchObject({ model: "A", agentMode: "chat" });
    expect(f.provider.currentState().sessionViews.s).not.toHaveProperty("composerConfig");
    await f.host.handleIntent({ type: "queueAction", messageId: "now", data: { sessionId: "s", userMessageId: "X", action: "send" } });
    expect(f.request).toHaveBeenCalledWith(expect.objectContaining({ type: "steer", params: expect.objectContaining({ onlyIfRunning: true, userMessageId: "X" }) }));
    expect(f.request.mock.calls[0][0].params).not.toHaveProperty("model");
    expect(f.request.mock.calls[0][0].params).not.toHaveProperty("agentMode");
    await f.host.handleServeEvent({ type: "steering_consumed", sessionId: "s", userMessageIds: ["X"] });
    const state = f.provider.currentState().sessionViews.s;
    expect(state.messageQueue?.items).toEqual([]);
    expect(state.timeline.filter(item => item.type === "message" && item.id === "X")).toHaveLength(1);
    f.provider.dispose();
  });
  it.each([true, false])("idle pickers use RPC and retain authoritative state after model success=%s", async success => {
    const f = setup();
    const backend = { sessionId: "s", busy: false, model: "A", agentMode: "chat" };
    f.host.stateStore.applySessionState(backend);
    const refreshModels = vi.spyOn(f.host, "refreshModels").mockResolvedValue(undefined);
    const refreshSession = vi.spyOn(f.host, "refreshSessionState").mockImplementation(async () => {
      f.host.stateStore.applySessionState(backend);
    });
    f.setModel.mockImplementation(async (_sessionId, model) => {
      if (success) backend.model = model;
      return { success, error: success ? undefined : "model_not_found" };
    });
    f.setMode.mockImplementation(async () => { backend.agentMode = "plan"; return { success: true }; });
    await f.host.handleIntent({ type: "setModel", messageId: "model", data: { sessionId: "s", modelId: "B" } });
    expect(f.setModel).toHaveBeenCalledWith("s", "B");
    expect(refreshModels).toHaveBeenCalledOnce();
    expect(f.provider.currentState().sessionViews.s.model).toBe(success ? "B" : "A");
    await f.host.handleIntent({ type: "setPlanMode", messageId: "mode", data: { sessionId: "s", action: "enter" } });
    expect(f.setMode).toHaveBeenCalledWith(expect.objectContaining({ sessionId: "s", action: "enter" }));
    expect(refreshSession).toHaveBeenCalledTimes(2);
    expect(f.provider.currentState().sessionViews.s.agentMode).toBe("plan");
    expect(f.provider.currentState().sessionViews.s).not.toHaveProperty("composerConfig");
    f.provider.dispose();
  });
  it("Stop retains ordinary queue; idle Enter sends C before retained work without touching another session", async () => {
    const f = setup();
    for (const text of ["A", "B"]) await f.host.handleIntent({ type: "prompt", messageId: text, data: { sessionId: "s", text, userMessageId: text } });
    await f.host.handleIntent({ type: "interrupt", messageId: "stop", data: { sessionId: "s" } });
    await f.host.handleServeEvent({ type: "agent_idle", sessionId: "s", outcome: "interrupted" });
    f.host.stateStore.setActiveSession("background");
    await f.host.handleIntent({ type: "prompt", messageId: "C", data: { sessionId: "s", text: "C", userMessageId: "C" } });
    expect(f.request.mock.calls.map(c => c[0].type)).toEqual(["interrupt", "prompt"]);
    expect(f.request.mock.calls[1][0].text).toBe("C");
    expect(f.request.mock.calls[1][0].params).not.toHaveProperty("model");
    expect(f.request.mock.calls[1][0].params).not.toHaveProperty("agentMode");
    expect(f.provider.currentState().activeSessionId).toBe("background");
    expect(f.provider.currentState().sessionViews.s.messageQueue?.items.map(item => item.text)).toEqual(["A", "B"]);
    expect(f.provider.currentState().sessionViews.s.messageQueue?.paused).toBe(false);
    f.provider.dispose();
  });
  it("serve replacement clears every queue and leaves draft/history intact; Webview readiness alone does not clear", async () => {
    const f = setup();
    await f.host.handleIntent({ type: "prompt", messageId: "A", data: { sessionId: "s", text: "A", userMessageId: "A" } });
    f.host.messageQueue.enqueue("background", { userMessageId: "B", text: "B", attachments: [], segments: [] });
    f.host.draftStore.update("s", () => ({ text: "new draft", attachments: [], segments: [] }));
    f.host.stateStore.appendMessage("s", "user", "history");
    expect(f.provider.currentState().sessionViews.s.messageQueue?.items).toHaveLength(1);
    await f.provider.setServeConnectionState("reconnecting");
    expect(f.provider.currentState().sessionViews.s.messageQueue?.items).toEqual([]);
    expect(f.host.messageQueue.view("background").items).toEqual([]);
    expect(f.host.draftStore.peek("s").text).toBe("new draft");
    expect(f.provider.currentState().sessionViews.s.timeline.some(item => item.type === "message" && item.text === "history")).toBe(true);
    f.provider.dispose();
  });
});

describe("plan metadata helpers", () => {
  const tempDirs: string[] = [];

  afterEach(async () => {
    await Promise.all(
      tempDirs.map(async (dir) => {
        await fs.rm(dir, { force: true, recursive: true });
      }),
    );
    tempDirs.length = 0;
  });

  it("parses title and overview from plan frontmatter", () => {
    const parsed = parsePlanFrontmatter(`---
name: Demo Plan UI
overview: Render the transcript UI with plan metadata.
todos:
  - id: one
---
# body
`);

    expect(parsed).toEqual({
      overview: "Render the transcript UI with plan metadata.",
      title: "Demo Plan UI",
    });
  });

  it("falls back to goal as title when name/title are absent", () => {
    const title = "在 test-stuff/ 下创建经典世嘉 OutRun 风格赛车网页游戏";
    const parsed = parsePlanFrontmatter(`---
goal: ${title}
draft: ...
---
# body
`);

    expect(parsed).toEqual({
      title,
    });
  });

  it("truncates a long goal to the first line and 96 chars", () => {
    const longGoal = "目标".repeat(60);
    const parsed = parsePlanFrontmatter(`---
goal: ${longGoal}
---
`);
    expect(parsed.title).toBeDefined();
    expect(parsed.title!.length).toBeLessThanOrEqual(96);
    expect(parsed.title!.endsWith("...")).toBe(true);
  });

  it("prefers explicit title/name over goal", () => {
    const byTitle = parsePlanFrontmatter(`---
title: Explicit Title
goal: some goal
---
`);
    expect(byTitle.title).toBe("Explicit Title");

    const byName = parsePlanFrontmatter(`---
name: Named Plan
goal: some goal
---
`);
    expect(byName.title).toBe("Named Plan");
  });

  it("returns empty metadata when there is no frontmatter", () => {
    expect(parsePlanFrontmatter("# just a body\nno frontmatter here")).toEqual({});
  });

  it("reads metadata from disk and refreshes the cache when the file changes", async () => {
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), "tomcat-plan-metadata-"));
    tempDirs.push(dir);
    const filePath = path.join(dir, "demo.plan.md");
    const cache = new Map<string, { mtimeMs: number; overview?: string; title?: string }>();

    await fs.writeFile(
      filePath,
      `---
name: First Title
overview: First overview.
---
`,
      "utf8",
    );

    const first = await readPlanMetadata(filePath, cache);
    expect(first).toEqual({
      overview: "First overview.",
      title: "First Title",
    });

    await new Promise((resolve) => setTimeout(resolve, 20));
    await fs.writeFile(
      filePath,
      `---
name: Updated Title
overview: Updated overview.
---
`,
      "utf8",
    );

    const second = await readPlanMetadata(filePath, cache);
    expect(second).toEqual({
      overview: "Updated overview.",
      title: "Updated Title",
    });
  });

  it("expands ~ in the plan path before reading from disk", async () => {
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), "tomcat-plan-home-"));
    tempDirs.push(dir);
    const previousHome = process.env.HOME;
    // Tomcat honors the isolated HOME even when Windows has a different USERPROFILE.
    const previousUserProfile = process.env.USERPROFILE;
    process.env.HOME = dir;
    process.env.USERPROFILE = path.join(dir, "different-profile");
    try {
      const planPath = path.join(dir, "demo.plan.md");
      await fs.writeFile(
        planPath,
        `---
goal: Home-expanded plan
---
`,
        "utf8",
      );

      const cache = new Map<string, { mtimeMs: number; overview?: string; title?: string }>();
      const metadata = await readPlanMetadata("~/demo.plan.md", cache);
      expect(metadata).toEqual({ title: "Home-expanded plan" });
      expect(cache.has(planPath)).toBe(true);
      expect(await readPlanMetadata("$HOME/demo.plan.md", cache)).toMatchObject(metadata);
      expect(await readPlanMetadata("demo.plan.md", cache)).toEqual({});
      expect(await readPlanMetadata("~/missing.plan.md", cache)).toEqual({});
    } finally {
      for (const [key, value] of [["HOME", previousHome], ["USERPROFILE", previousUserProfile]] as const) {
        if (value === undefined) {
          delete process.env[key];
        } else {
          process.env[key] = value;
        }
      }
    }
  });
});

describe("attachment picker options", () => {
  it.each(["files", "folders"] as const)("selects only %s, including on Windows/Linux", (kind) => {
    expect(buildAttachmentOpenDialogOptions(kind)).toEqual({
      canSelectFiles: kind === "files",
      canSelectFolders: kind === "folders",
      canSelectMany: true,
      openLabel: translate("en", "host.addToTomcat"),
    });
  });
});

describe("picked uri classification", () => {
  it("routes directories to references and images/pdf to attachments", async () => {
    __testing.reset();
    __testing.registerDirectory("/workspace/src/folder");
    __testing.registerFile("/workspace/assets/mockup.png", "png");
    __testing.registerFile("/workspace/specs/notes.pdf", "%PDF");
    __testing.registerFile("/workspace/src/app.ts", "export const answer = 42;\n");
    __testing.registerFile("/workspace/tmp/blob.bin", "raw");

    await expect(classifyPickedUri(vscode.Uri.file("/workspace/src/folder"))).resolves.toBe("reference");
    await expect(classifyPickedUri(vscode.Uri.file("/workspace/assets/mockup.png"))).resolves.toBe("attachment");
    await expect(classifyPickedUri(vscode.Uri.file("/workspace/specs/notes.pdf"))).resolves.toBe("attachment");
    await expect(classifyPickedUri(vscode.Uri.file("/workspace/src/app.ts"))).resolves.toBe("reference");
    await expect(classifyPickedUri(vscode.Uri.file("/workspace/tmp/blob.bin"))).resolves.toBe("reference");
  });

  it("commits a mixed picker selection through one draft lane", async () => {
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      sessionRouter: {} as never,
    });
    const host = provider as any;
    const firstReference = {
      kind: "file",
      path: "/workspace/src/first.ts",
      type: "reference",
    };
    const secondReference = {
      kind: "file",
      path: "/workspace/src/second.ts",
      type: "reference",
    };
    const attachment = {
      blobSha: "a".repeat(64),
      bytes: 12,
      filename: "diagram.png",
      id: "attachment-1",
      kind: "image",
      mimeType: "image/png",
    };
    const run = vi.spyOn(host.draftCoordinator, "run");
    vi.spyOn(host, "resolvePickedUri")
      .mockResolvedValueOnce({ kind: "reference", reference: firstReference })
      .mockResolvedValueOnce({ kind: "attachment", upload: { filename: "diagram.png" } })
      .mockResolvedValueOnce({ kind: "reference", reference: secondReference });
    vi.spyOn(host, "ingestUploads").mockImplementation(async (...args: unknown[]) => {
      const sessionId = args[0] as string;
      await host.saveAttachmentsToDraft(sessionId, [attachment]);
      return [attachment];
    });
    vi.spyOn(host, "postInsertedReference").mockResolvedValue(undefined);
    vi.spyOn(host, "reportAttachmentOutcome").mockResolvedValue(undefined);

    await host.ingestPickedUris("s1", [
      vscode.Uri.file("/workspace/src/first.ts"),
      vscode.Uri.file("/workspace/assets/diagram.png"),
      vscode.Uri.file("/workspace/src/second.ts"),
    ]);

    expect(run).toHaveBeenCalledTimes(1);
    expect(host.draftStore.peek("s1")).toMatchObject({
      attachments: [attachment],
      segments: [firstReference, secondReference],
    });
    provider.dispose();
  });
});

describe("draft fork delivery", () => {
  function attachFailingWebview(
    provider: TomcatWebviewViewProvider,
    postMessage: ReturnType<typeof vi.fn>,
  ): void {
    provider.resolveWebviewView({
      onDidDispose: () => new vscode.Disposable(() => undefined),
      onDidChangeVisibility: () => new vscode.Disposable(() => undefined),
      show() {},
      visible: true,
      webview: {
        asWebviewUri: (uri: vscode.Uri) => uri,
        cspSource: "vscode-test-webview",
        html: "",
        onDidReceiveMessage: () => new vscode.Disposable(() => undefined),
        options: {},
        postMessage,
      },
    } as unknown as vscode.WebviewView);
  }

  it("retries a failed fork-result hand-off three times then rejects and clears the operation", async () => {
    vi.useFakeTimers();
    try {
      const postMessage = vi.fn().mockRejectedValue(new Error("bridge down"));
      const provider = new TomcatWebviewViewProvider({
        // This fixture advances every timer to test fork retries, not heartbeat.
        extensionMode: vscode.ExtensionMode.Development,
        extensionUri: vscode.Uri.file("/workspace/extension"),
        getDefaultCwd: () => "/workspace",
        ide: {} as never,
        initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
        messenger: { onEvent: () => ({ dispose() {} }) } as never,
        sessionRouter: {} as never,
      });
      attachFailingWebview(provider, postMessage);
      const host = provider as any;
      const resolve = vi.fn();
      const reject = vi.fn();
      const operation = {
        captureAccepted: false,
        cwd: null,
        operationId: "fork-delivery-failure",
        promise: Promise.resolve("unused"),
        reject,
        resolve,
        sourceSessionId: "s1",
      };
      host.pendingDraftForks.set(operation.operationId, operation);
      host.pendingDraftForkBySource.set(operation.sourceSessionId, operation);
      vi.spyOn(host, "executeDraftFork").mockResolvedValue("target-session");

      const capture = host.handleDraftForkCapture({
        cwd: null,
        operationId: operation.operationId,
        segments: [],
        sourceSessionId: "s1",
        text: "",
      });
      await vi.runAllTimersAsync();
      await capture;

      expect(postMessage).toHaveBeenCalledTimes(3);
      expect(resolve).not.toHaveBeenCalled();
      expect(reject).toHaveBeenCalledWith(expect.objectContaining({ message: "bridge down" }));
      expect(host.pendingDraftForks.size).toBe(0);
      expect(host.pendingDraftForkBySource.size).toBe(0);
      provider.dispose();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps ordinary event delivery best effort when the bridge rejects", async () => {
    const postMessage = vi.fn().mockRejectedValue(new Error("bridge down"));
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      sessionRouter: {} as never,
    });
    attachFailingWebview(provider, postMessage);

    await expect((provider as any).postEvent({
      data: { hasErrors: false, message: "attached" },
      type: "attachmentFeedback",
    })).resolves.toBeUndefined();
    await Promise.resolve();
    expect(postMessage).toHaveBeenCalledTimes(1);
    provider.dispose();
  });

  it("rejects and clears pending draft forks when a test webview reloads", () => {
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      sessionRouter: {} as never,
    });
    const host = provider as any;
    const reject = vi.fn();
    const operation = {
      captureAccepted: false,
      cwd: null,
      operationId: "reload-fork",
      promise: Promise.resolve("unused"),
      reject,
      resolve: vi.fn(),
      sourceSessionId: "s1",
    };
    host.pendingDraftForks.set(operation.operationId, operation);
    host.pendingDraftForkBySource.set(operation.sourceSessionId, operation);

    provider.resetForTestReload();

    expect(reject).toHaveBeenCalledOnce();
    expect(reject.mock.calls[0]?.[0]).toMatchObject({
      message: "Tomcat webview reloaded before draft fork capture completed",
    });
    expect(host.pendingDraftForks.size).toBe(0);
    expect(host.pendingDraftForkBySource.size).toBe(0);
    provider.dispose();
  });
});

describe("model catalog parsing", () => {
  it("retains per-model metadata and defaults speeds for legacy catalogs", () => {
    expect(
      parseModelCatalog({
        models: [
          {
            capabilities: {
              reasoning: true,
            },
            contextWindow: 400000,
            contextWindowOptions: [400000, 1000000],
            description: "Fast reasoning model",
            id: "deepseek-v4-flash",
            keyPresent: true,
            selectedContextWindow: 1000000,
            selectedReasoningLevel: "max",
            supportedReasoningLevels: ["high", "max"],
          },
          {
            capabilities: ["vision", "files"],
            id: "gpt-5.4",
            keyPresent: true,
            supportedReasoningLevels: ["low", "medium", "high", "xhigh"],
          },
          {
            capabilities: null,
            id: "text-only",
            keyPresent: true,
          },
          {
            capabilities: {
              tools: true,
            },
            id: "missing-key",
            keyPresent: false,
          },
        ],
      }),
    ).toEqual({
      capabilities: {
        "deepseek-v4-flash": ["reasoning"],
        "gpt-5.4": ["vision", "files"],
        "text-only": [],
      },
      ids: ["deepseek-v4-flash", "gpt-5.4", "text-only"],
      modelDetails: {
        "deepseek-v4-flash": {
          capabilities: ["reasoning"],
          contextWindow: 400000,
          contextWindowOptions: [400000, 1000000],
          description: "Fast reasoning model",
          id: "deepseek-v4-flash",
          modelName: null,
          selectedContextWindow: 1000000,
          selectedReasoningLevel: "max",
          selectedSpeed: null,
          supportedSpeeds: [],
          supportedReasoningLevels: ["high", "max"],
        },
        "gpt-5.4": {
          capabilities: ["vision", "files"],
          contextWindowOptions: [],
          description: null,
          id: "gpt-5.4",
          modelName: null,
          selectedReasoningLevel: null,
          selectedSpeed: null,
          supportedSpeeds: [],
          supportedReasoningLevels: ["low", "medium", "high", "xhigh"],
        },
        "text-only": {
          capabilities: [],
          contextWindowOptions: [],
          description: null,
          id: "text-only",
          modelName: null,
          selectedReasoningLevel: null,
          selectedSpeed: null,
          supportedSpeeds: [],
          supportedReasoningLevels: [],
        },
      },
      reasoningLevels: {
        "deepseek-v4-flash": ["high", "max"],
        "gpt-5.4": ["low", "medium", "high", "xhigh"],
        "text-only": [],
      },
    });
  });
});

describe("error-turn recovery", () => {
  function createRecoveryProvider(
    retry: ReturnType<typeof vi.fn>,
    resume: ReturnType<typeof vi.fn>,
  ) {
    return new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ sessionId: "s1", capabilities: [], slashCommands: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      sessionRouter: { retry, resume } as never,
    });
  }

  function seedRetryableError(provider: TomcatWebviewViewProvider): void {
    const host = provider as any;
    host.stateStore.setActiveSession("s1");
    host.stateStore.hydrateHistory("s1", {
      messages: [
        {
          id: "user-1",
          message: {
            content: "keep this exact prompt",
            role: "user",
            superseded: true,
            turn_failed: true,
          },
          type: "message",
        },
        { detail: "failed", id: "error-1", summary: "failed", type: "error" },
      ],
      sessionId: "s1",
    });
    vi.spyOn(host, "ensureInitialized").mockResolvedValue({ sessionId: "s1" });
    vi.spyOn(host, "ensureWebviewSession").mockResolvedValue("s1");
    vi.spyOn(host, "refreshSessionState").mockResolvedValue(undefined);
    vi.spyOn(host, "refreshSessions").mockResolvedValue(undefined);
    vi.spyOn(host, "postState").mockResolvedValue(undefined);
  }

  it("keeps the failed chapter visible while durable Retry starts", async () => {
    const retry = vi.fn().mockResolvedValue(undefined);
    const resume = vi.fn().mockResolvedValue(undefined);
    const provider = createRecoveryProvider(retry, resume);
    seedRetryableError(provider);
    const host = provider as any;
    const sendUserMessage = vi.spyOn(host, "sendUserMessage");

    await host.handleIntent({
      data: { action: "retry", errorId: "error-1", sessionId: "s1" },
      messageId: "retry-error-1",
      type: "recoverErrorTurn",
    });

    expect(retry).toHaveBeenCalledWith("s1", "user-1");
    expect(resume).not.toHaveBeenCalled();
    expect(sendUserMessage).not.toHaveBeenCalled();
    const failedChapter = host.currentState().sessionViews.s1.timeline.filter(
      (item: { kind?: string; type: string }) => item.type === "message" && item.kind === "user",
    );
    expect(failedChapter).toHaveLength(1);
    expect(failedChapter[0]).toMatchObject({ abandoned: true, id: "user-1" });
    expect(
      host.currentState().sessionViews.s1.timeline.find(
        (item: { id?: string; type: string }) => item.type === "message" && item.id === "error-1",
      ),
    ).toMatchObject({ id: "error-1", kind: "error" });
    provider.dispose();
  });

  it("restores the same card when Retry is rejected", async () => {
    const retry = vi.fn().mockRejectedValue(new Error("retry_target_stale"));
    const resume = vi.fn().mockRejectedValue(new Error("bridge unavailable"));
    const provider = createRecoveryProvider(retry, resume);
    seedRetryableError(provider);
    const host = provider as any;
    const warnings: string[] = [];
    __testing.setWarningMessageHandler((message) => {
      warnings.push(message);
      return undefined;
    });

    await host.handleIntent({
      data: { action: "retry", errorId: "error-1", sessionId: "s1" },
      messageId: "retry-error-1",
      type: "recoverErrorTurn",
    });

    expect(
      host.currentState().sessionViews.s1.timeline.find(
        (item: { id?: string; type: string }) => item.type === "message" && item.id === "error-1",
      ),
    ).toMatchObject({ recoveryAction: "retry" });
    expect(
      host.currentState().sessionViews.s1.timeline.find(
        (item: { id?: string; type: string }) => item.type === "message" && item.id === "user-1",
      ),
    ).toMatchObject({ kind: "user", text: "keep this exact prompt" });
    expect(warnings).toEqual([]);
    expect(
      host.currentState().sessionViews.s1.timeline.find(
        (item: { id?: string; type: string }) => item.type === "message" && item.id === "error-1",
      ),
    ).toMatchObject({
      recoveryError: "This error card is out of date and cannot be retried. Refresh the session and enter your request again.",
    });
    provider.dispose();
    __testing.setWarningMessageHandler(undefined);
  });

  it("keeps Resume on the no-input recovery route", async () => {
    const retry = vi.fn().mockResolvedValue(undefined);
    const resume = vi.fn().mockResolvedValue(undefined);
    const provider = createRecoveryProvider(retry, resume);
    const host = provider as any;
    host.stateStore.setActiveSession("s1");
    host.stateStore.hydrateHistory("s1", {
      messages: [
        { id: "user-1", message: { content: "inspect", role: "user" }, type: "message" },
        {
          id: "assistant-1",
          message: {
            content: null,
            role: "assistant",
            tool_calls: [{ id: "read-1", name: "read" }],
          },
          type: "message",
        },
        {
          id: "tool-1",
          message: { content: "contents", role: "tool", tool_call_id: "read-1" },
          type: "message",
        },
        { detail: "failed", id: "error-1", summary: "failed", type: "error" },
      ],
      sessionId: "s1",
    });
    vi.spyOn(host, "ensureInitialized").mockResolvedValue({ sessionId: "s1" });
    vi.spyOn(host, "ensureWebviewSession").mockResolvedValue("s1");
    vi.spyOn(host, "refreshSessionState").mockResolvedValue(undefined);
    vi.spyOn(host, "refreshSessions").mockResolvedValue(undefined);
    vi.spyOn(host, "postState").mockResolvedValue(undefined);

    await host.handleIntent({
      data: { action: "resume", errorId: "error-1", sessionId: "s1" },
      messageId: "resume-error-1",
      type: "recoverErrorTurn",
    });

    expect(resume).toHaveBeenCalledWith("s1");
    expect(retry).not.toHaveBeenCalled();
    expect(
      host.currentState().sessionViews.s1.timeline.find(
        (item: { id?: string; type: string }) => item.type === "message" && item.id === "error-1",
      ),
    ).toMatchObject({ id: "error-1", kind: "error" });
    expect(
      host.currentState().sessionViews.s1.timeline.find(
        (item: { id?: string; type: string }) => item.type === "message" && item.id === "user-1",
      ),
    ).toMatchObject({ kind: "user", text: "inspect" });
    provider.dispose();
  });

  it("distinguishes an unavailable bridge from a stale recovery anchor", async () => {
    const retry = vi.fn().mockResolvedValue(undefined);
    const resume = vi.fn().mockRejectedValue(new Error("bridge unavailable"));
    const provider = createRecoveryProvider(retry, resume);
    const host = provider as any;
    host.stateStore.setActiveSession("s1");
    host.stateStore.hydrateHistory("s1", {
      messages: [
        { id: "user-1", message: { content: "inspect", role: "user" }, type: "message" },
        {
          id: "assistant-1",
          message: {
            content: null,
            role: "assistant",
            tool_calls: [{ id: "read-1", name: "read" }],
          },
          type: "message",
        },
        {
          id: "tool-1",
          message: { content: "contents", role: "tool", tool_call_id: "read-1" },
          type: "message",
        },
        { detail: "failed", id: "error-1", summary: "failed", type: "error" },
      ],
      sessionId: "s1",
    });
    vi.spyOn(host, "ensureInitialized").mockResolvedValue({ sessionId: "s1" });
    vi.spyOn(host, "ensureWebviewSession").mockResolvedValue("s1");
    vi.spyOn(host, "postState").mockResolvedValue(undefined);
    const warnings: string[] = [];
    __testing.setWarningMessageHandler((message) => {
      warnings.push(message);
      return undefined;
    });

    await host.handleIntent({
      data: { action: "resume", errorId: "error-1", sessionId: "s1" },
      messageId: "resume-error-1",
      type: "recoverErrorTurn",
    });

    expect(resume).toHaveBeenCalledWith("s1");
    expect(warnings).toEqual([]);
    expect(
      host.currentState().sessionViews.s1.timeline.find(
        (item: { id?: string; type: string }) => item.type === "message" && item.id === "error-1",
      ),
    ).toMatchObject({
      recoveryAction: "resume",
      recoveryError: "Unable to recover this turn: bridge unavailable",
    });
    provider.dispose();
    __testing.setWarningMessageHandler(undefined);
  });
});

describe("thinking level intent handling", () => {
  it("routes max through handleWebviewMessage and refreshes session state", async () => {
    const sendSetThinkingLevel = vi.fn().mockResolvedValue({ success: true });
    const refreshModels = vi.fn().mockResolvedValue(undefined);
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
        sendSetThinkingLevel,
      } as never,
      sessionRouter: {
        getState: vi.fn().mockResolvedValue({
          busy: false,
          model: "claude-4.6-sonnet",
          sessionId: "s1",
          thinkingLevel: "max",
        }),
      } as never,
    });
    vi.spyOn(provider as any, "ensureInitialized").mockResolvedValue(undefined);
    vi.spyOn(provider as any, "ensureWebviewSession").mockResolvedValue("s1");
    vi.spyOn(provider as any, "refreshModels").mockImplementation(refreshModels);
    vi.spyOn(provider as any, "postState").mockResolvedValue(undefined);

    await (
      provider as unknown as {
        handleWebviewMessage(message: unknown): Promise<void>;
      }
    ).handleWebviewMessage({
      data: {
        level: "max",
        modelId: "claude-4.6-sonnet",
        sessionId: "s1",
      },
      messageId: "thinking-max",
      type: "setThinkingLevel",
    });

    expect(sendSetThinkingLevel).toHaveBeenCalledWith("s1", "claude-4.6-sonnet", "max");
    expect(refreshModels).toHaveBeenCalledTimes(1);
    expect(provider.currentState().sessionViews.s1).toMatchObject({
      model: "claude-4.6-sonnet",
      thinkingLevel: "max",
    });

    provider.dispose();
  });
});

describe("webview html asset resolution", () => {
  const tempDirs: string[] = [];

  afterEach(async () => {
    await Promise.all(
      tempDirs.map(async (dir) => {
        await fs.rm(dir, { force: true, recursive: true });
      }),
    );
    tempDirs.length = 0;
  });

  async function createExtensionRoot(files: Record<string, string>): Promise<vscode.Uri> {
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), "tomcat-webview-assets-"));
    tempDirs.push(dir);
    await Promise.all(
      Object.entries(files).map(async ([relativePath, contents]) => {
        const filePath = path.join(dir, relativePath);
        await fs.mkdir(path.dirname(filePath), { recursive: true });
        await fs.writeFile(filePath, contents, "utf8");
      }),
    );
    return vscode.Uri.file(dir);
  }

  function createWebview(): vscode.Webview {
    return {
      asWebviewUri(uri: vscode.Uri) {
        return uri;
      },
      cspSource: "vscode-test-webview",
    } as unknown as vscode.Webview;
  }

  it("links the built stylesheet when gui dist ships styles.css", async () => {
    const extensionUri = await createExtensionRoot({
      "gui/dist/index.js": "console.log('index');",
      "gui/dist/styles.css": "body { color: red; }",
    });
    const provider = new TomcatWebviewViewProvider({
      extensionUri,
      getDefaultCwd: () => undefined,
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: {} as never,
    });

    const html = (
      provider as unknown as {
        renderHtml(webview: vscode.Webview): string;
      }
    ).renderHtml(createWebview());

    expect(html).toContain('rel="stylesheet"');
    expect(html).toContain('class="tc-chat-webview"');
    expect(html).toContain('--tc-controls-inset:15px;--tc-content-inset:25px');
    __testing.setConfiguration("tomcat.layout.controlsInset",10);
    __testing.setConfiguration("tomcat.layout.contentInset",15);
    expect((provider as any).renderHtml(createWebview())).toContain('--tc-controls-inset:10px;--tc-content-inset:15px');
    __testing.setConfiguration("tomcat.layout.controlsInset",0);
    __testing.setConfiguration("tomcat.layout.contentInset",0);
    expect((provider as any).renderHtml(createWebview())).toContain('--tc-controls-inset:0px;--tc-content-inset:0px');
    __testing.setConfiguration("tomcat.layout.controlsInset",4);
    __testing.setConfiguration("tomcat.layout.contentInset",24);
    expect((provider as any).renderHtml(createWebview())).toContain('--tc-controls-inset:4px;--tc-content-inset:24px');
    __testing.setConfiguration("tomcat.layout.controlsInset",undefined);
    __testing.setConfiguration("tomcat.layout.contentInset",undefined);
    expect((provider as any).renderHtml(createWebview())).toContain('--tc-controls-inset:15px;--tc-content-inset:25px');
    expect(html).toContain("styles.css");
    provider.dispose();
  });

  it("carries every stylesheet the built index.html declares (codicon.css guard)", async () => {
    const extensionUri = await createExtensionRoot({
      "gui/dist/index.html": `<!doctype html><html><head>
        <script type="module" crossorigin src="./index.js"></script>
        <link rel="stylesheet" crossorigin href="./styles.css">
        <link rel="stylesheet" crossorigin href="./codicon.css">
      </head><body><div id="root"></div></body></html>`,
      "gui/dist/index.js": "console.log('index');",
      "gui/dist/styles.css": "body { color: red; }",
      "gui/dist/codicon.css": "@font-face { font-family: codicon; }",
    });
    const provider = new TomcatWebviewViewProvider({
      extensionUri,
      getDefaultCwd: () => undefined,
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: {} as never,
    });

    const html = (
      provider as unknown as {
        renderHtml(webview: vscode.Webview): string;
      }
    ).renderHtml(createWebview());

    // The icon font stylesheet must be linked, or every codicon renders blank.
    expect(html).toContain("styles.css");
    expect(html).toContain("codicon.css");
    provider.dispose();
  });

  it("allows dynamic import chunks and mermaid inline styles in the chat webview CSP", async () => {
    const extensionUri = await createExtensionRoot({
      "gui/dist/index.js": "console.log('index');",
      "gui/dist/styles.css": "body { color: red; }",
    });
    const provider = new TomcatWebviewViewProvider({
      extensionUri,
      getDefaultCwd: () => undefined,
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: {} as never,
    });

    const html = (
      provider as unknown as {
        renderHtml(webview: vscode.Webview): string;
      }
    ).renderHtml(createWebview());

    expect(html).toContain("style-src vscode-test-webview 'unsafe-inline';");
    expect(html).toContain("script-src 'nonce-");
    expect(html).toContain("'strict-dynamic';");
    provider.dispose();
  });
});

function buildSearchProvider(): {
  postedFrames: HostToWebviewFrame[];
  provider: TomcatWebviewViewProvider;
} {
  const postedFrames: HostToWebviewFrame[] = [];
  const provider = new TomcatWebviewViewProvider({
    extensionUri: vscode.Uri.file("/workspace/extension"),
    getDefaultCwd: () => "/workspace",
    ide: {} as never,
    initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
    messenger: {
      onEvent: () => ({ dispose() {} }),
    } as never,
    sessionRouter: {} as never,
  });

  provider.resolveWebviewView({
    onDidDispose: () => new vscode.Disposable(() => undefined),
    onDidChangeVisibility: () => new vscode.Disposable(() => undefined),
    show() {},
    visible: true,
    webview: {
      asWebviewUri(uri: vscode.Uri) {
        return uri;
      },
      cspSource: "vscode-test-webview",
      html: "",
      onDidReceiveMessage: () => new vscode.Disposable(() => undefined),
      options: {},
      postMessage: async (frame: HostToWebviewFrame) => {
        postedFrames.push(frame);
        return true;
      },
    },
  } as unknown as vscode.WebviewView);

  return { postedFrames, provider };
}

describe("context search intent handling", () => {
  it("routes searchContext intents into contextSearchResult events", async () => {
    __testing.reset();
    __testing.registerFile("/workspace/src/app.ts", "export const app = true;\n");
    const { postedFrames, provider } = buildSearchProvider();

    await provider.dispatchTestIntent({
      data: {
        query: "app",
        requestId: "req-1",
        sessionId: "session-1",
      },
      messageId: "search-1",
      type: "searchContext",
    });

    expect(postedFrames.at(-1)).toEqual({
      channel: "event",
      content: {
        matches: [
          {
            description: "src",
            reference: {
              kind: "file",
              label: "app.ts",
              path: "/workspace/src/app.ts",
              type: "reference",
            },
          },
        ],
        query: "app",
        requestId: "req-1",
        sessionId: "session-1",
        truncated: false,
        type: "contextSearchResult",
        workspaceAvailable: true,
      },
      messageId: expect.any(String),
    });

    provider.dispose();
  });

  it("cancels the previous search when a new query arrives", async () => {
    __testing.reset();
    __testing.registerFile("/workspace/src/new.ts", "export const next = true;\n");
    const { postedFrames, provider } = buildSearchProvider();
    let firstCancelled = false;
    const findFilesSpy = vi
      .spyOn(vscode.workspace, "findFiles")
      .mockImplementationOnce(
        async (_include, _exclude, _maxResults, token) =>
          new Promise((resolve) => {
            token?.onCancellationRequested(() => {
              firstCancelled = true;
              resolve([]);
            });
          }),
      )
      .mockResolvedValueOnce([vscode.Uri.file("/workspace/src/new.ts")]);

    const firstRequest = provider.dispatchTestIntent({
      data: {
        query: "old",
        requestId: "req-old",
        sessionId: "session-1",
      },
      messageId: "search-old",
      type: "searchContext",
    });
    const secondRequest = provider.dispatchTestIntent({
      data: {
        query: "new",
        requestId: "req-new",
        sessionId: "session-1",
      },
      messageId: "search-new",
      type: "searchContext",
    });

    await Promise.all([firstRequest, secondRequest]);

    expect(firstCancelled).toBe(true);
    const resultsByRequestId = new Map(
      postedFrames.map((frame) => [
        (frame.content as { requestId?: string }).requestId,
        frame.content,
      ]),
    );
    expect(resultsByRequestId.get("req-old")).toEqual(
      expect.objectContaining({
        matches: [],
        query: "old",
        requestId: "req-old",
        truncated: false,
        type: "contextSearchResult",
      }),
    );
    expect(resultsByRequestId.get("req-new")).toEqual(
      expect.objectContaining({
        matches: [
          {
            description: "src",
            reference: {
              kind: "file",
              label: "new.ts",
              path: "/workspace/src/new.ts",
              type: "reference",
            },
          },
        ],
        query: "new",
        requestId: "req-new",
        type: "contextSearchResult",
      }),
    );

    findFilesSpy.mockRestore();
    provider.dispose();
  });

  it("returns an empty result when no workspace folder is open", async () => {
    __testing.reset();
    const workspace = vscode.workspace as typeof vscode.workspace & {
      workspaceFolders: Array<{ uri: vscode.Uri }>;
    };
    workspace.workspaceFolders = [];
    const { postedFrames, provider } = buildSearchProvider();

    await provider.dispatchTestIntent({
      data: {
        query: "app",
        requestId: "req-noworkspace",
      },
      messageId: "search-noworkspace",
      type: "searchContext",
    });

    expect(postedFrames.at(-1)?.content).toEqual({
      matches: [],
      query: "app",
      requestId: "req-noworkspace",
      sessionId: null,
      truncated: false,
      type: "contextSearchResult",
      workspaceAvailable: false,
    });

    provider.dispose();
  });

  it("swallows search errors and responds with an empty result", async () => {
    __testing.reset();
    const { postedFrames, provider } = buildSearchProvider();
    const findFilesSpy = vi
      .spyOn(vscode.workspace, "findFiles")
      .mockRejectedValueOnce(new Error("boom"));
    const consoleErrorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);

    await expect(
      provider.dispatchTestIntent({
        data: {
          query: "app",
          requestId: "req-error",
          sessionId: "session-1",
        },
        messageId: "search-error",
        type: "searchContext",
      }),
    ).resolves.toBeUndefined();

    expect(postedFrames.at(-1)?.content).toEqual({
      matches: [],
      query: "app",
      requestId: "req-error",
      sessionId: "session-1",
      truncated: false,
      type: "contextSearchResult",
      workspaceAvailable: undefined,
    });

    expect(consoleErrorSpy).toHaveBeenCalled();
    consoleErrorSpy.mockRestore();
    findFilesSpy.mockRestore();
    provider.dispose();
  });
});

describe("mutation diff stat injection", () => {
  it("serializes serve events while a plan preview refresh is pending", async () => {
    let emitEvent: ((event: Record<string, unknown>) => void) | undefined;
    let releaseRefresh!: () => void;
    const refreshPending = new Promise<void>((resolve) => {
      releaseRefresh = resolve;
    });
    const refreshPlanPreview = vi.fn().mockReturnValue(refreshPending);
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: (listener: (event: Record<string, unknown>) => void) => {
          emitEvent = listener;
          return { dispose() {} };
        },
      } as never,
      refreshPlanPreview,
      sessionRouter: {} as never,
    });
    const host = provider as unknown as { stateStore: WebviewStateStore; serveEventQueue: Promise<void> };
    const applyEvent = vi.spyOn(host.stateStore, "applyEvent");
    const toolEvent = {
      args: { path: "src/app.ts" },
      sessionId: "s1",
      toolCallId: "tool-edit-race",
      toolName: "edit",
      type: "tool_execution_start",
    };

    try {
      emitEvent!({ type: "plan.update", sessionId: "s1", planId: "plan-1" });
      await vi.waitFor(() => expect(refreshPlanPreview).toHaveBeenCalledTimes(1));
      emitEvent!(toolEvent);
      await Promise.resolve();
      expect(applyEvent).not.toHaveBeenCalledWith(toolEvent);

      releaseRefresh();
      await host.serveEventQueue;
      expect(applyEvent).toHaveBeenCalledWith(toolEvent);
    } finally {
      releaseRefresh();
      await host.serveEventQueue;
      provider.dispose();
    }
  });

  it("refreshes the event session's model and effort on agent_start without changing other sessions", async () => {
    const getState = vi.fn(async (sessionId: string) => ({
      sessionId, busy: true, model: "relay/selected", thinkingLevel: "low",
    }));
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace", ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      sessionRouter: { getState } as never,
    });
    const host = provider as unknown as {
      stateStore: WebviewStateStore;
      handleServeEvent(event: Record<string, unknown>): Promise<void>;
    };
    try {
      host.stateStore.applySessionState({ sessionId: "other", busy: false, model: "other-model", thinkingLevel: "high" });
      host.stateStore.applySessionState({ sessionId: "acp-session", busy: false, model: "old-model", thinkingLevel: "high" });
      await host.handleServeEvent({ type: "agent_start", sessionId: "acp-session" });
      expect(getState).toHaveBeenCalledExactlyOnceWith("acp-session");
      expect(provider.currentState().sessionViews["acp-session"]).toMatchObject({ model: "relay/selected", thinkingLevel: "low", busy: true });
      expect(provider.currentState().sessionViews.other).toMatchObject({ model: "other-model", thinkingLevel: "high", busy: false });
    } finally { provider.dispose(); }
  });

  it("keeps an errored edit tool settled as complete+error through turn_end and agent_idle", async () => {
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: {
        getState: vi.fn().mockResolvedValue({
          busy: false,
          sessionId: "s1",
        }),
        listCheckpoints: vi.fn().mockResolvedValue({
          checkpoints: [],
          sessionId: "s1",
        }),
      } as never,
    });

    // Inactive sessions intentionally release their timeline when they become idle.
    (provider as unknown as { stateStore: WebviewStateStore }).stateStore.setActiveSession("s1");
    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      sessionId: "s1",
      type: "agent_start",
    });
    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      assistantMessageEvent: { delta: "updating file", kind: "content_delta" },
      assistantMessageId: "assistant-1",
      message: {},
      sessionId: "s1",
      type: "message_update",
    });
    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      args: { path: "src/app.ts" },
      sessionId: "s1",
      toolCallId: "tool-edit-err",
      toolName: "edit",
      type: "tool_execution_start",
    });
    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      display: { file: "src/app.ts", kind: "file" },
      isError: true,
      result: "stale edit rejected",
      sessionId: "s1",
      toolCallId: "tool-edit-err",
      toolName: "edit",
      type: "tool_execution_end",
    });
    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      assistantMessageId: "assistant-1",
      message: {},
      sessionId: "s1",
      toolCallIds: ["tool-edit-err"],
      turnIndex: 0,
      type: "turn_end",
    });
    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      sessionId: "s1",
      type: "agent_idle",
    });

    const tool = provider
      .currentState()
      .sessionViews.s1.timeline.find((item) => item.type === "tool" && item.toolCallId === "tool-edit-err");
    expect(tool).toMatchObject({
      assistantMessageId: "assistant-1",
      isError: true,
      status: "complete",
      summary: "stale edit rejected",
      toolCallId: "tool-edit-err",
      toolName: "edit",
      type: "tool",
    });
    expect(provider.currentState().sessionViews.s1.busy).toBe(false);

    provider.dispose();
  });

  it("replaces a live raw error bubble with the hydrated transcript summary on agent_idle", async () => {
    const getMessages = vi.fn().mockResolvedValue({
      messages: [
        {
          detail: remoteErrorDetail,
          id: "history-error-1",
          summary: remoteErrorSummary,
          type: "error",
        },
      ],
      sessionId: "s1",
    });
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: {
        getMessages,
        getState: vi.fn().mockResolvedValue({
          busy: true,
          sessionId: "s1",
        }),
      } as never,
    });

    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      sessionId: "s1",
      type: "agent_start",
    });
    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      error: remoteErrorDetail,
      messages: [],
      sessionId: "s1",
      type: "agent_end",
    });

    expect(getMessages).not.toHaveBeenCalled();
    let errorBubble = provider
      .currentState()
      .sessionViews.s1.timeline.find((item) => item.type === "message" && item.kind === "error");
    expect(errorBubble).toMatchObject({
      text: remoteErrorDetail,
      type: "message",
    });
    expect(errorBubble && "detailText" in errorBubble ? errorBubble.detailText : undefined).toBeUndefined();

    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      sessionId: "s1",
      type: "agent_idle",
    });

    expect(getMessages).toHaveBeenCalledTimes(1);
    errorBubble = provider
      .currentState()
      .sessionViews.s1.timeline.find((item) => item.type === "message" && item.kind === "error");
    expect(errorBubble).toMatchObject({
      detailText: remoteErrorDetail,
      text: remoteErrorSummary,
      type: "message",
    });

    provider.dispose();
  });

  it("does not refresh history on a clean agent_end/agent_idle cycle", async () => {
    const getMessages = vi.fn().mockResolvedValue({
      messages: [],
      sessionId: "s1",
    });
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: {
        getMessages,
        getState: vi.fn().mockResolvedValue({
          busy: false,
          sessionId: "s1",
        }),
      } as never,
    });

    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      sessionId: "s1",
      type: "agent_start",
    });
    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      error: null,
      messages: [],
      sessionId: "s1",
      type: "agent_end",
    });
    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      sessionId: "s1",
      type: "agent_idle",
    });

    expect(getMessages).not.toHaveBeenCalled();

    provider.dispose();
  });

  it("derives added/removed stats directly from file display metadata", async () => {
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: {} as never,
    });

    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      display: {
        added: 2,
        diff: [
          { newLine: 1, oldLine: null, tag: "add", text: "export const x = 1;" },
          { newLine: 2, oldLine: null, tag: "add", text: "export const y = 2;" },
        ],
        file: "src/new.ts",
        kind: "file",
        removed: 0,
      },
      isError: false,
      result: "created file",
      sessionId: "s1",
      toolCallId: "tool-write-1",
      toolName: "write",
      type: "tool_execution_end",
    });
    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      display: { added: 0, file: "src/steady.ts", kind: "file", removed: 0 },
      isError: false,
      result: "updated file",
      sessionId: "s1",
      toolCallId: "tool-edit-1",
      toolName: "edit",
      type: "tool_execution_end",
    });

    const tools = provider
      .currentState()
      .sessionViews.s1.timeline.filter((item) => item.type === "tool");
    expect(
      tools.find((tool) => tool.toolCallId === "tool-write-1"),
    ).toMatchObject({
      diff: [
        { newLine: 1, oldLine: null, tag: "add", text: "export const x = 1;" },
        { newLine: 2, oldLine: null, tag: "add", text: "export const y = 2;" },
      ],
      diffStat: {
        added: 2,
        removed: 0,
      },
      toolCallId: "tool-write-1",
    });
    expect(
      tools.find((tool) => tool.toolCallId === "tool-edit-1"),
    ).toMatchObject({
      diffStat: {
        added: 0,
        removed: 0,
      },
      toolCallId: "tool-edit-1",
    });

    provider.dispose();
  });

  it("keeps diff stats empty when file display omits counts", async () => {
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: {} as never,
    });

    await (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent({
      display: { file: "src/app.ts", kind: "file" },
      isError: false,
      result: "updated file",
      sessionId: "s1",
      toolCallId: "tool-edit-1",
      toolName: "edit",
      type: "tool_execution_end",
    });

    const tool = provider
      .currentState()
      .sessionViews.s1.timeline.find((item) => item.type === "tool" && item.toolCallId === "tool-edit-1");
    expect(tool).toMatchObject({
      toolCallId: "tool-edit-1",
      type: "tool",
    });
    expect(tool && "diffStat" in tool ? tool.diffStat : undefined).toBeUndefined();
    expect(tool && "diff" in tool ? tool.diff : undefined).toBeUndefined();

    provider.dispose();
  });

  it("routes openFile intents into ide.showFile with an optional line number", async () => {
    const showFile = vi.fn().mockResolvedValue(undefined);
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {
        showFile,
      } as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: {} as never,
    });

    await provider.dispatchTestIntent({
      data: { line: 42, path: "src/app.ts" },
      messageId: "intent-open-file-1",
      type: "openFile",
    });

    expect(showFile).toHaveBeenCalledWith("src/app.ts", 42);
    const host = provider as unknown as { stateStore: WebviewStateStore; contextSearch: { resolvePaths: () => Promise<[]> } };
    const cwd = path.resolve("/job/worktree");
    host.stateStore.setActiveSession("wt");
    host.stateStore.applySessionState({ sessionId: "wt", busy: false, cwd });
    const resolve = vi.spyOn(host.contextSearch, "resolvePaths").mockResolvedValue([]);
    await provider.dispatchTestIntent({ type: "resolvePaths", data: { paths: ["src/app.ts"], requestId: "1" }, messageId: "resolve" });
    expect(resolve).toHaveBeenCalledWith({ paths: ["src/app.ts"], relativeBase: cwd });
    await provider.dispatchTestIntent({ type: "openFile", data: { path: "src/app.ts", line: 1 }, messageId: "file" });
    await provider.dispatchTestIntent({ type: "openLink", data: { href: "src/app.ts#L2" }, messageId: "link" });
    for (const line of [1, 2]) expect(showFile).toHaveBeenCalledWith(path.join(cwd, "src/app.ts"), line);

    provider.dispose();
  });

  it("routes chat links through the shared external-or-file classifier", async () => {
    const showFile = vi.fn().mockResolvedValue(undefined);
    const openExternal = vi.fn().mockResolvedValue(undefined);
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: { showFile } as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      openExternal,
      sessionRouter: {} as never,
    });

    await provider.dispatchTestIntent({
      data: { href: "src/app.ts:59-103" },
      messageId: "intent-open-local-link",
      type: "openLink",
    });
    await provider.dispatchTestIntent({
      data: { href: "https://example.com/docs" },
      messageId: "intent-open-external-link",
      type: "openLink",
    });

    expect(showFile).toHaveBeenCalledWith("src/app.ts", 59);
    expect(openExternal).toHaveBeenCalledWith("https://example.com/docs");
    const { stateStore } = provider as unknown as { stateStore: WebviewStateStore };
    const cwd = path.resolve("/removed/worktree");
    stateStore.setActiveSession("wt");
    stateStore.applySessionState({ sessionId: "wt", cwd, cwdMissing: true, busy: false });
    showFile.mockRejectedValueOnce(new Error("missing"));
    const errors: string[] = [];
    __testing.setErrorMessageHandler(message => { errors.push(message); return undefined; });
    await provider.dispatchTestIntent({ type: "openLink", data: { href: "src/app.ts#L3" }, messageId: "removed" });
    const target = path.join(cwd, "src/app.ts");
    expect(showFile).toHaveBeenLastCalledWith(target, 3);
    expect(errors).toEqual([expect.stringContaining(target)]);
    expect(openExternal).toHaveBeenCalledTimes(1);
    provider.dispose();
  });

  it("shows a toast instead of appending a transcript error when openFile fails", async () => {
    const showFile = vi.fn().mockRejectedValue(new Error("boom"));
    const toastMessages: string[] = [];
    __testing.setErrorMessageHandler((message) => {
      toastMessages.push(message);
      return undefined;
    });
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {
        showFile,
      } as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: {} as never,
    });
    const stateStore = (provider as unknown as { stateStore: { appendMessage: (...args: unknown[]) => void; setActiveSession(sessionId: string): void } }).stateStore;
    stateStore.setActiveSession("s1");
    const appendMessageSpy = vi.spyOn(stateStore, "appendMessage");

    await provider.dispatchTestIntent({
      data: { line: 42, path: "src/app.ts" },
      messageId: "intent-open-file-failure",
      type: "openFile",
    });

    expect(showFile).toHaveBeenCalledWith("src/app.ts", 42);
    expect(appendMessageSpy).not.toHaveBeenCalled();
    expect(toastMessages).toEqual([
      expect.stringContaining("Unable to open file src/app.ts"),
    ]);

    provider.dispose();
  });

  function createDiffProvider() {
    const openDiffPreview = vi.fn().mockResolvedValue(undefined);
    const showFile = vi.fn().mockResolvedValue(undefined);
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {
        openDiffPreview,
        showFile,
      } as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      sessionRouter: {} as never,
    });
    const host = provider as unknown as {
      handleServeEvent(event: Record<string, unknown>): Promise<void>;
      stateStore: WebviewStateStore;
    };
    const recordDiff = async (
      display: WebviewToolDisplayFile,
      sessionId = "s1",
      toolCallId = "tool-edit-1",
    ) => host.handleServeEvent({
      display,
      isError: false,
      result: "updated file",
      sessionId,
      toolCallId,
      toolName: "edit",
      type: "tool_execution_end",
    });
    const openDiff = async (sessionId = "s1", toolCallId = "tool-edit-1") =>
      provider.dispatchTestIntent({
        data: { sessionId, toolCallId },
        messageId: `open-diff-${sessionId}-${toolCallId}`,
        type: "openDiff",
      });
    return {
      host, openDiff, openDiffPreview, provider, recordDiff, showFile,
    };
  }

  const fullDiff: FileDiffLine[] = [
    { newLine: 1, oldLine: 1, tag: "ctx", text: "before" },
    { newLine: null, oldLine: 2, tag: "del", text: "old line" },
    { newLine: 2, oldLine: null, tag: "add", text: "new line" },
  ];
  const fullPresentation = {
    kind: "full",
    fragments: [{
      before: "before\nold line\n",
      after: "before\nnew line\n",
      oldRange: { start: 1, end: 2 },
      newRange: { start: 1, end: 2 },
    }],
  };

  it("opens stored live diffs", async () => {
    const test = createDiffProvider();
    await test.host.handleServeEvent({
      args: { path: "src/app.ts" },
      sessionId: "s1",
      toolCallId: "tool-edit-1",
      toolName: "edit",
      type: "tool_execution_start",
    });
    await test.recordDiff({ file: "src/app.ts", kind: "file", diff: fullDiff });

    await test.openDiff();

    expect(test.openDiffPreview).toHaveBeenCalledWith(
      "s1", "tool-edit-1", "src/app.ts", fullPresentation,
    );
    expect(test.showFile).not.toHaveBeenCalled();
    test.provider.dispose();
  });

  it("opens separated gap fragments", async () => {
    const test = createDiffProvider();
    await test.recordDiff({
      file: "src/partial.ts",
      kind: "file",
      diff: [
        ...fullDiff,
        { tag: "gap", text: "90 unmodified lines" },
        { newLine: 93, oldLine: 93, tag: "ctx", text: "after gap" },
        { newLine: 94, oldLine: null, tag: "add", text: "added" },
      ],
    });
    await test.openDiff();

    expect(test.openDiffPreview).toHaveBeenCalledWith(
      "s1", "tool-edit-1", "src/partial.ts", {
        kind: "fragments",
        fragments: [
          fullPresentation.fragments[0],
          {
            before: "after gap\n",
            after: "after gap\nadded\n",
            oldRange: { start: 93, end: 93 },
            newRange: { start: 93, end: 94 },
          },
        ],
      },
    );
    expect(test.showFile).not.toHaveBeenCalled();
    test.provider.dispose();
  });

  it.each([false, true])("isolates repeated tool IDs across sessions (gaps: %s)", async (hasGap) => {
    const test = createDiffProvider();
    const gap: FileDiffLine[] = hasGap ? [{ tag: "gap", text: "earlier lines" }] : [];
    await test.recordDiff({ file: "src/first.ts", kind: "file", diff: [...gap, ...fullDiff] }, "s1");
    await test.recordDiff({
      file: "src/second.ts",
      kind: "file",
      diff: [...gap, { newLine: 5, tag: "add", text: "second session" }],
    }, "s2");
    test.host.stateStore.setActiveSession("s1");
    await test.openDiff("s2");
    await test.openDiff("s1");

    expect(test.openDiffPreview).toHaveBeenNthCalledWith(1,
      "s2", "tool-edit-1", "src/second.ts", {
        kind: hasGap ? "fragments" : "full",
        fragments: [{ before: "", after: "second session\n", newRange: { start: 5, end: 5 } }],
      },
    );
    expect(test.openDiffPreview).toHaveBeenNthCalledWith(2,
      "s1", "tool-edit-1", "src/first.ts", { ...fullPresentation, kind: hasGap ? "fragments" : "full" },
    );
    expect(test.showFile).not.toHaveBeenCalled();
    test.provider.dispose();
  });

  it.each([
    { display: { file: "src/app.ts", kind: "file" }, reason: "没有保存 diff" },
    { display: { file: "src/app.ts", kind: "file", diff: fullDiff, expired: true }, reason: "已过期" },
    { display: { file: "src/app.ts", kind: "file", diff: fullDiff, diffTruncated: true }, reason: "被截断" },
    { display: { file: "src/app.ts", kind: "file", diff: [fullDiff[0]] }, reason: "没有实际增删" },
  ] satisfies { display: WebviewToolDisplayFile; reason: string }[])(
    "reports unavailable diff: $reason without changing the transcript or opening a file",
    async ({ display }) => {
      const warning = vi.spyOn(vscode.window, "showWarningMessage").mockResolvedValue(undefined);
      const test = createDiffProvider();
      await test.recordDiff(display);
      const timeline = structuredClone(test.provider.currentState().sessionViews.s1.timeline);
      await test.openDiff();

      expect(warning).toHaveBeenCalledWith("Cannot view this change: there is no diff available.");
      expect(test.showFile).not.toHaveBeenCalled();
      expect(test.openDiffPreview).not.toHaveBeenCalled();
      expect(test.provider.currentState().sessionViews.s1.timeline).toEqual(timeline);
      test.provider.dispose();
    },
  );

  it.each([
    ["s2", "tool-edit-1"],
    ["s1", "missing-tool"],
  ])("rejects a stale diff request for %s / %s without searching other sessions", async (sessionId, toolCallId) => {
    const warning = vi.spyOn(vscode.window, "showWarningMessage").mockResolvedValue(undefined);
    const test = createDiffProvider();
    await test.recordDiff({ file: "src/app.ts", kind: "file", diff: fullDiff });
    await test.openDiff(sessionId, toolCallId);

    expect(warning).toHaveBeenCalledWith("Cannot view this change: there is no diff available.");
    expect(test.openDiffPreview).not.toHaveBeenCalled();
    expect(test.showFile).not.toHaveBeenCalled();
    test.provider.dispose();
  });

  it("reports a missing file path instead of silently ignoring the diff request", async () => {
    const warning = vi.spyOn(vscode.window, "showWarningMessage").mockResolvedValue(undefined);
    const test = createDiffProvider();
    await test.recordDiff({ file: "", kind: "file", diff: fullDiff });
    await test.openDiff();
    expect(warning).toHaveBeenCalledWith("Cannot view this change: there is no diff available.");
    expect(test.openDiffPreview).not.toHaveBeenCalled();
    expect(test.showFile).not.toHaveBeenCalled();
    test.provider.dispose();
  });

  it("reports preview failures in a toast without changing the transcript", async () => {
    const error = vi.spyOn(vscode.window, "showErrorMessage").mockResolvedValue(undefined);
    const test = createDiffProvider();
    test.openDiffPreview.mockRejectedValue(new Error("editor failed"));
    await test.recordDiff({ file: "src/app.ts", kind: "file", diff: fullDiff });
    const timeline = structuredClone(test.provider.currentState().sessionViews.s1.timeline);
    await test.openDiff();

    expect(error).toHaveBeenCalledWith(expect.stringContaining("Unable to open diff src/app.ts"));
    expect(test.showFile).not.toHaveBeenCalled();
    expect(test.provider.currentState().sessionViews.s1.timeline).toEqual(timeline);
    test.provider.dispose();
  });

  it("previews rehydrated history from its stored data after the current file changes", async () => {
    const test = createDiffProvider();
    const history = {
      sessionId: "s1",
      messages: [{
        id: "assistant-1",
        type: "message",
        message: {
          role: "assistant",
          tool_calls: [{
            id: "tool-edit-1",
            function: { name: "edit", arguments: '{"path":"src/app.ts"}' },
          }],
        },
      }, {
        id: "result-1",
        type: "message",
        message: {
          role: "tool",
          tool_call_id: "tool-edit-1",
          content: "updated file",
          tool_display: { file: "src/app.ts", kind: "file", diff: fullDiff },
        },
      }],
    };
    test.host.stateStore.hydrateHistory("s1", history);
    await test.openDiff();
    __testing.registerFile("/workspace/src/app.ts", "completely unrelated current content");
    test.host.stateStore.hydrateHistory("s1", history);
    await test.openDiff();

    expect(test.openDiffPreview).toHaveBeenCalledTimes(2);
    for (const call of test.openDiffPreview.mock.calls) {
      expect(call).toEqual(["s1", "tool-edit-1", "src/app.ts", fullPresentation]);
    }
    expect(test.showFile).not.toHaveBeenCalled();
    test.provider.dispose();
  });

});

describe("checkpoint intent handling", () => {
  function createCheckpointProvider(sessionRouter: Partial<Record<string, unknown>> = {}) {
    return new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ sessionId: "s1", capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      sessionRouter: sessionRouter as never,
    });
  }

  it.each([true, false])("preserves a rewind receipt when history refresh fails (success=%s)", async success => {
    setLocale("en");
    const provider = createCheckpointProvider();
    const host = provider as any;
    const response = { success, sessionId: "s1", error: success ? undefined : "server committed failure", payload: { committed: !success } };
    const request = vi.fn().mockResolvedValue(response);
    host.deps.messenger.request = request;
    vi.spyOn(host, "ensureInitialized").mockResolvedValue({ capabilities: ["rewind_and_resend"] });
    vi.spyOn(host, "refreshSessionHistory").mockRejectedValue(new Error("history read failed"));
    const events = vi.spyOn(host, "postEvent").mockResolvedValue(undefined);
    const warning = vi.spyOn(vscode.window, "showWarningMessage").mockResolvedValue(undefined);
    try {
      await provider.dispatchTestIntent({ type: "rewindAndResend", messageId: "receipt", data: {
        sessionId: "s1", messageId: "old", files: "keep", text: "new question", segments: [], attachments: [],
      } });
      expect(request).toHaveBeenCalledOnce();
      expect(events).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
        type: "rewindAndResendResult", requestId: "receipt", success, error: response.error,
      }));
      expect(warning).toHaveBeenCalledWith(translate("en", "host.historyRefreshFailed", { detail: "history read failed" }));
    } finally {
      provider.dispose();
    }
  });

  it("bridges rewindAndResend without touching the main draft and requests replacement history", async () => {
    const request = vi.fn().mockResolvedValue({success:true,sessionId:"s1",payload:{accepted:true}});
    const provider = new TomcatWebviewViewProvider({extensionUri:vscode.Uri.file("/workspace/extension"),getDefaultCwd:()=>"/workspace",ide:{} as never,
      initialize:async()=>({sessionId:"s1",capabilities:["rewind_and_resend"]} as never),messenger:{onEvent:()=>({dispose(){}}),request} as never,sessionRouter:{} as never});
    vi.spyOn(provider as any,"ensureInitialized").mockResolvedValue({capabilities:["rewind_and_resend"]});
    const history=vi.spyOn(provider as any,"refreshSessionHistory").mockResolvedValue(undefined);
    vi.spyOn(provider as any,"refreshSessionState").mockResolvedValue(undefined);
    vi.spyOn(provider as any,"refreshCheckpoints").mockResolvedValue(undefined);
    vi.spyOn(provider as any,"postState").mockResolvedValue(undefined);
    const events=vi.spyOn(provider as any,"postEvent").mockResolvedValue(undefined);
    const draft=vi.spyOn((provider as any).draftStore,"update");
    await (provider as any).handleIntent({type:"rewindAndResend",messageId:"request",data:{sessionId:"s1",messageId:"old",files:"keep",text:"new",segments:[{type:"text",text:"new"}],attachments:[]}});
    expect(request).toHaveBeenCalledWith(expect.objectContaining({type:"rewind_and_resend",sessionId:"s1",messageId:"old",files:"keep",message:expect.objectContaining({text:"new"})}));
    expect(history).toHaveBeenCalledWith("s1",expect.objectContaining({strict:true,replace:expect.any(Set)}));
    expect(draft).not.toHaveBeenCalled();
    expect(events).toHaveBeenCalledWith(expect.objectContaining({type:"rewindAndResendResult",requestId:"request",success:true}));
    provider.dispose();
  });

  it.each([true, false])("keeps rewind failures visible at the correct scope (committed=%s)", async (committed) => {
    const provider = createCheckpointProvider();
    const host = provider as any;
    host.stateStore.hydrateHistory("s1", { sessionId: "s1", messages: [
      { type: "message", id: "old", message: { role: "user", content: "old question" } },
    ] });
    host.deps.messenger.request = vi.fn().mockResolvedValue({
      success: false, sessionId: "s1", error: committed ? "runtime refresh failed" : "revert_unavailable",
      payload: committed ? { committed: true } : { revertReason: "no_baselines" },
    });
    vi.spyOn(host, "ensureInitialized").mockResolvedValue({ capabilities: ["rewind_and_resend"] });
    const history = vi.spyOn(host, "refreshSessionHistory").mockImplementation(async () => {
      host.stateStore.replaceHistory("s1", { sessionId: "s1", messages: [
        { type: "message", id: "new", message: { role: "user", content: "new question" } },
      ] }, new Set(["old"]));
    });
    vi.spyOn(host, "refreshSessionState").mockResolvedValue(undefined);
    vi.spyOn(host, "refreshCheckpoints").mockResolvedValue(undefined);
    const snapshots: unknown[] = [];
    vi.spyOn(host, "postState").mockImplementation(async () => {
      snapshots.push(structuredClone(provider.currentState().sessionViews.s1.timeline));
    });
    const events = vi.spyOn(host, "postEvent").mockResolvedValue(undefined);
    await host.handleIntent({ type: "rewindAndResend", messageId: "edit-result", data: {
      sessionId: "s1", messageId: "old", files: "keep", text: "new question",
      segments: [{ type: "text", text: "new question" }], attachments: [],
    } });
    if (committed) {
      expect(history).toHaveBeenCalled();
      expect(snapshots.at(-1)).toEqual(expect.arrayContaining([
        expect.objectContaining({ kind: "user", text: "new question" }),
        expect.objectContaining({ kind: "error", text: expect.stringContaining("runtime refresh failed") }),
      ]));
      expect(provider.currentState().sessionViews.s1.timeline.some((item) => item.id === "old")).toBe(false);
    } else {
      expect(history).not.toHaveBeenCalled();
      expect(provider.currentState().sessionViews.s1.timeline.some((item) => item.type === "message" && item.kind === "error")).toBe(false);
    }
    expect(events).toHaveBeenCalledWith(expect.objectContaining({ type: "rewindAndResendResult", success: false }));
    provider.dispose();
  });

  it("dispatches restoreCheckpoint with revertFiles and refreshes state in order", async () => {
    const restoreCheckpoint = vi.fn().mockResolvedValue({
      checkpointId: "ck-1",
      revertFiles: false,
      sessionId: "s1",
    });
    const provider = createCheckpointProvider({ restoreCheckpoint });
    const ensureInitialized = vi
      .spyOn(provider as any, "ensureInitialized")
      .mockResolvedValue({ sessionId: "s1" } as never);
    const ensureWebviewSessionWithoutHistory = vi
      .spyOn(provider as any, "ensureWebviewSessionWithoutHistory")
      .mockResolvedValue("s1");
    const refreshSessionState = vi
      .spyOn(provider as any, "refreshSessionState")
      .mockResolvedValue(undefined);
    const refreshSessionHistory = vi
      .spyOn(provider as any, "refreshSessionHistory")
      .mockResolvedValue(undefined);
    const refreshCheckpoints = vi
      .spyOn(provider as any, "refreshCheckpoints")
      .mockResolvedValue(undefined);
    const refreshSessions = vi
      .spyOn(provider as any, "refreshSessions")
      .mockResolvedValue(undefined);
    const postState = vi.spyOn(provider as any, "postState").mockResolvedValue(undefined);

    await (provider as any).handleIntent({
      data: {
        checkpointId: "ck-1",
        revertFiles: false,
        sessionId: "s1",
      },
      messageId: "restore-1",
      type: "restoreCheckpoint",
    });

    expect(ensureInitialized).toHaveBeenCalled();
    expect(ensureWebviewSessionWithoutHistory).toHaveBeenCalledWith("s1");
    expect(restoreCheckpoint).toHaveBeenCalledWith("s1", "ck-1", false);
    expect(refreshSessionState).toHaveBeenCalledWith("s1", { trustBusy: true });
    expect(refreshSessionHistory).toHaveBeenCalledWith("s1");
    expect(refreshCheckpoints).toHaveBeenCalledWith("s1");
    expect(refreshSessions).toHaveBeenCalled();
    expect(postState).toHaveBeenCalled();
    expect(refreshSessionState.mock.invocationCallOrder[0]).toBeLessThan(
      refreshSessionHistory.mock.invocationCallOrder[0],
    );
    expect(refreshSessionHistory.mock.invocationCallOrder[0]).toBeLessThan(
      refreshCheckpoints.mock.invocationCallOrder[0],
    );
    expect(refreshCheckpoints.mock.invocationCallOrder[0]).toBeLessThan(
      refreshSessions.mock.invocationCallOrder[0],
    );

    provider.dispose();
  });

  it("stores checkpoint payloads returned by refreshCheckpoints", async () => {
    const provider = createCheckpointProvider({
      listCheckpoints: vi.fn().mockResolvedValue({
        checkpoints: [
          {
            changedFiles: ["src/app.ts"],
            createdAt: "2026-07-12T12:00:00Z",
            id: "ck-1",
            kind: "turn_end",
            messageAnchor: "assistant-1",
          },
        ],
        sessionId: "s1",
      }),
    });

    await (provider as any).refreshCheckpoints("s1");

    expect(provider.currentState().sessionViews.s1.checkpoints).toEqual([
      {
        changedFiles: ["src/app.ts"],
        createdAt: "2026-07-12T12:00:00Z",
        id: "ck-1",
        kind: "turn_end",
        label: null,
        messageAnchor: "assistant-1",
      },
    ]);

    provider.dispose();
  });

  it("refreshCheckpoints preserves the latest live turn while updating checkpoint payloads", async () => {
    const provider = createCheckpointProvider({
      listCheckpoints: vi.fn().mockResolvedValue({
        checkpoints: [
          {
            changedFiles: ["src/app.ts"],
            createdAt: "2026-07-12T12:00:00Z",
            id: "ck-1",
            kind: "turn_end",
            messageAnchor: "assistant-1",
          },
        ],
        sessionId: "s1",
      }),
    });
    const stateStore = (provider as unknown as { stateStore: Record<string, unknown> }).stateStore as {
      appendLocalUserMessage(
        sessionId: string,
        text: string,
        options: { messageId: string; submitKind: "prompt" | "steer" },
      ): void;
      applyEvent(frame: Record<string, unknown>): void;
      hydrateHistory(sessionId: string, history: Record<string, unknown>): void;
      markLocalUserMessageConfirmed(sessionId: string, messageId: string): void;
      setActiveSession(sessionId: string): void;
    };

    stateStore.setActiveSession("s1");
    stateStore.hydrateHistory("s1", {
      messages: [
        {
          id: "user-1",
          message: {
            content: "first prompt",
            role: "user",
          },
          type: "message",
        },
        {
          id: "assistant-1",
          message: {
            content: "first reply",
            role: "assistant",
          },
          type: "message",
        },
      ],
      sessionId: "s1",
    });
    stateStore.appendLocalUserMessage("s1", "latest prompt", {
      messageId: "user-2",
      submitKind: "prompt",
    });
    stateStore.markLocalUserMessageConfirmed("s1", "user-2");
    stateStore.applyEvent({
      assistantMessageEvent: { delta: "latest answer", kind: "content_delta" },
      assistantMessageId: "assistant-2",
      message: {},
      sessionId: "s1",
      type: "message_update",
    });
    stateStore.applyEvent({
      assistantMessageId: "assistant-2",
      message: {},
      sessionId: "s1",
      toolCallIds: [],
      turnIndex: 1,
      type: "turn_end",
    });

    const before = provider.currentState().sessionViews.s1.timeline.map((item) => item.id);

    await (provider as any).refreshCheckpoints("s1");

    const session = provider.currentState().sessionViews.s1;
    expect(session.timeline.map((item) => item.id)).toEqual(before);
    expect(session.timeline.every((item) => item.type !== "checkpoint")).toBe(true);
    expect(session.checkpoints).toEqual([
      {
        changedFiles: ["src/app.ts"],
        createdAt: "2026-07-12T12:00:00Z",
        id: "ck-1",
        kind: "turn_end",
        label: null,
        messageAnchor: "assistant-1",
      },
    ]);

    provider.dispose();
  });
});

describe("plan build orchestration", () => {
  function createBuildProvider(
    messenger: Record<string, unknown>,
  ): TomcatWebviewViewProvider {
    return new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ sessionId: "s1", capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
        ...messenger,
      } as never,
      sessionRouter: {} as never,
    });
  }

  async function stubBuildInternals(provider: TomcatWebviewViewProvider): Promise<{
    postState: ReturnType<typeof vi.spyOn>;
    refreshModels: ReturnType<typeof vi.spyOn>;
    refreshSessionHistory: ReturnType<typeof vi.spyOn>;
    refreshSessionState: ReturnType<typeof vi.spyOn>;
  }> {
    await provider.setServeConnectionState("ready");
    (provider as any).stateStore.setActiveSession("s1"); // A real card has a view to own commandPending.
    vi.spyOn(provider as any, "ensureInitialized").mockResolvedValue({ sessionId: "s1" } as never);
    vi.spyOn(provider as any, "ensureWebviewSessionWithoutHistory").mockResolvedValue("s1");
    const refreshModels = vi
      .spyOn(provider as any, "refreshModels")
      .mockResolvedValue(undefined);
    const refreshSessionState = vi
      .spyOn(provider as any, "refreshSessionState")
      .mockResolvedValue(undefined);
    const refreshSessionHistory = vi
      .spyOn(provider as any, "refreshSessionHistory")
      .mockResolvedValue(undefined);
    const postState = vi.spyOn(provider as any, "postState").mockResolvedValue(undefined);
    return { postState, refreshModels, refreshSessionHistory, refreshSessionState };
  }

  afterEach(() => {
    __testing.reset();
    vi.restoreAllMocks();
  });

  it("uses a translated native build question and accepts only the option shown", async () => {
    const provider = createBuildProvider({});
    setLocale("en");
    try {
      let shown: { message: string; detail: string | undefined; label: string | undefined } | undefined;
      __testing.setWarningMessageHandler((message, items, options) => {
        const item = items[0] as vscode.MessageItem;
        shown = { message, detail: options?.detail, label: item.title };
        return item;
      });
      expect(await (provider as any).confirmBuildModel("gpt-5.6", "gpt-5.4")).toBe(true);
      expect(shown).toMatchObject({
        message: translate("en", "host.buildQuestion", { model: "gpt-5.6" }),
        label: translate("en", "host.continueBuild"),
      });
      expect(shown?.detail).toContain(translate("en", "host.buildSessionModel", { model: "gpt-5.4" }));
      setLocale("zh-CN");
      expect(await (provider as any).confirmBuildModel("gpt-5.6", "gpt-5.4")).toBe(true);
      __testing.setWarningMessageHandler((_message, items) => ({ ...(items[0] as vscode.MessageItem) }));
      expect(await (provider as any).confirmBuildModel("gpt-5.6", "gpt-5.4")).toBe(false);
    } finally {
      setLocale("en");
      provider.dispose();
    }
  });

  it("explains a removed worktree when applying the build model", async () => {
    __testing.setConfiguration("tomcat.plan.buildModel", "configured");
    const sendSetModel = vi.fn().mockResolvedValue({ success: false, error: "session_cwd_missing" });
    const provider = createBuildProvider({ sendSetModel });
    try {
      const { refreshSessionState } = await stubBuildInternals(provider);
      refreshSessionState.mockRestore();
      (provider as any).deps.sessionRouter.getState = vi.fn().mockResolvedValue({ sessionId: "s1", cwdMissing: true });
      await provider.buildPlan("s1", "plan-1");
      const view = provider.currentState().sessionViews.s1;
      expect(view.cwdMissing).toBe(true);
      expect(view.timeline).toContainEqual(expect.objectContaining({ text: translate("en", "host.buildFailed", { reason: translate("en", "session.cwdMissing") }) }));
    } finally { provider.dispose(); }
  });

  it("buildPlan applies the configured build model before entering build mode", async () => {
    __testing.setConfiguration("tomcat.plan.buildModel", "gpt-5.4");
    const sendSetModel = vi.fn().mockResolvedValue({ success: true });
    const sendSetPlanMode = vi.fn().mockResolvedValue({ success: true });
    const provider = createBuildProvider({ sendSetModel, sendSetPlanMode });
    const { refreshModels, refreshSessionHistory } = await stubBuildInternals(provider);

    await provider.buildPlan("s1", "plan-1");

    expect(sendSetModel).toHaveBeenCalledWith("s1", "gpt-5.4");
    expect(sendSetPlanMode).toHaveBeenCalledWith({
      action: "build",
      planId: "plan-1",
      sessionId: "s1",
    });
    expect(sendSetModel.mock.invocationCallOrder[0]).toBeLessThan(
      sendSetPlanMode.mock.invocationCallOrder[0],
    );
    expect(refreshModels).toHaveBeenCalled();
    expect(refreshSessionHistory).toHaveBeenCalledWith("s1");

    provider.dispose();
  });

  it("abandons a build when its confirmed model is cleared while the dialog is open", async () => {
    __testing.setConfiguration("tomcat.plan.buildModel", "removed-model");
    const sendSetModel = vi.fn().mockResolvedValue({ success: true });
    const sendSetPlanMode = vi.fn().mockResolvedValue({ success: true });
    const provider = createBuildProvider({ sendSetModel, sendSetPlanMode });
    const { postState, refreshModels } = await stubBuildInternals(provider);
    vi.spyOn(provider as any, "confirmBuildModel").mockImplementation(async () => {
      __testing.setConfiguration("tomcat.plan.buildModel", "");
      return true;
    });

    await provider.buildPlan("s1", "plan-1");

    expect(sendSetModel).not.toHaveBeenCalled();
    expect(sendSetPlanMode).not.toHaveBeenCalled();
    expect(refreshModels).toHaveBeenCalledTimes(1);
    expect(postState).toHaveBeenCalledTimes(1);
    provider.dispose();
  });

  it("buildPlan skips the model switch when no build model is configured", async () => {
    const sendSetModel = vi.fn().mockResolvedValue({ success: true });
    const sendSetPlanMode = vi.fn().mockResolvedValue({ success: true });
    const provider = createBuildProvider({ sendSetModel, sendSetPlanMode });
    const { refreshModels } = await stubBuildInternals(provider);

    await provider.buildPlan("s1", "plan-1");

    expect(sendSetModel).not.toHaveBeenCalled();
    expect(sendSetPlanMode).toHaveBeenCalledWith({
      action: "build",
      planId: "plan-1",
      sessionId: "s1",
    });
    expect(refreshModels).not.toHaveBeenCalled();

    provider.dispose();
  });

  it.each(["plan_not_found", "read_only_session", "plan_build_blocked", "plan_io_error", "busy"])("keeps the build rejection visible: %s", async (error) => {
    const sendSetPlanMode = vi.fn().mockResolvedValue({ success: false, error });
    const provider = createBuildProvider({ sendSetPlanMode });
    const { refreshSessionHistory } = await stubBuildInternals(provider);
    const warning = vi.spyOn(vscode.window, "showWarningMessage");
    await provider.buildPlan("s1", "plan-1");
    expect(sendSetPlanMode).toHaveBeenCalledTimes(1);
    expect(refreshSessionHistory).not.toHaveBeenCalled();
    if (error === "busy") expect(warning).toHaveBeenCalledWith(translate("en", "host.buildBusy"));
    else {
      const reason = error === "plan_not_found" ? "the plan file was not found" : error === "read_only_session" ? "this session is running in another window and is view-only here" : error === "plan_build_blocked" ? "it is already running or finished" : error;
      expect(provider.currentState().sessionViews.s1?.timeline).toContainEqual(expect.objectContaining({ kind: "error", text: translate("en", "host.buildFailed", { reason }) }));
    }
    provider.dispose();
  });

  it("rejects a second click while a build is pending; a failed model switch never starts execution", async () => {
    __testing.setConfiguration("tomcat.plan.buildModel", "chosen");
    let resolve!: (r: { success: boolean }) => void;
    const sendSetModel = vi.fn(() => new Promise(r => { resolve = r; }));
    const sendSetPlanMode = vi.fn();
    const provider = createBuildProvider({ sendSetModel, sendSetPlanMode });
    await stubBuildInternals(provider);
    const build = provider.buildPlan("s1", "plan-1");
    await vi.waitFor(() => expect(sendSetModel).toHaveBeenCalledOnce());
    expect(provider.currentState().sessionViews.s1.commandPending).toBe(true);
    await provider.buildPlan("s1", "plan-1");
    expect(sendSetModel).toHaveBeenCalledOnce();
    resolve({ success: false });
    await build;
    expect(sendSetPlanMode).not.toHaveBeenCalled();
    expect(provider.currentState().sessionViews.s1.commandPending).toBe(false);
    provider.dispose();
  });

  it.each(["reconnect", "delete"] as const)("cancels when %s starts during model confirmation", async (change) => {
    __testing.setConfiguration("tomcat.plan.buildModel", "chosen");
    const sendSetModel = vi.fn(), sendSetPlanMode = vi.fn();
    const provider = createBuildProvider({ sendSetModel, sendSetPlanMode });
    await stubBuildInternals(provider);
    const warn = vi.spyOn(vscode.window, "showWarningMessage");
    vi.spyOn(provider as any, "confirmBuildModel").mockImplementation(async () => {
      if (change === "reconnect") await provider.setServeConnectionState("reconnecting"); // before generation advances
      else (provider as any).pendingDeletions.set("s1", {});
      return true;
    });
    await provider.buildPlan("s1", "plan-1");
    expect(warn).toHaveBeenCalledWith(translate("en", change === "reconnect" ? "host.sidebarNotReady" : "session.delete.pending"));
    expect(sendSetModel).not.toHaveBeenCalled();
    expect(sendSetPlanMode).not.toHaveBeenCalled();
    provider.dispose();
  });

  it("does not park a disconnected card click behind initialization", async () => {
    const sendSetModel = vi.fn(), sendSetPlanMode = vi.fn();
    const provider = createBuildProvider({ sendSetModel, sendSetPlanMode });
    await stubBuildInternals(provider);
    await provider.setServeConnectionState("reconnecting");
    await provider.dispatchTestIntent({ type: "setPlanMode", messageId: "card", data: { action: "build", sessionId: "s1", planId: "plan-1" } });
    await provider.setServeConnectionState("ready");
    expect((provider as any).ensureInitialized).not.toHaveBeenCalled();
    expect((provider as any).ensureWebviewSessionWithoutHistory).not.toHaveBeenCalled();
    expect(sendSetModel).not.toHaveBeenCalled();
    expect(sendSetPlanMode).not.toHaveBeenCalled();
    provider.dispose();
  });

  it("uses the explicit target on a healthy connection even when the sidebar is degraded", async () => {
    const sendSetPlanMode = vi.fn().mockResolvedValue({ success: true });
    const provider = createBuildProvider({ sendSetPlanMode });
    await stubBuildInternals(provider);
    (provider as any).stateStore.setActiveSession("other");
    (provider as any).stateStore.setConnectionStatus("degraded");
    await provider.buildPlan("s1", "plan-1");
    expect(sendSetPlanMode).toHaveBeenCalledExactlyOnceWith({ action: "build", planId: "plan-1", sessionId: "s1" });
    provider.dispose();
  });

  it("never sends build on a replacement connection after a model switch", async () => {
    __testing.setConfiguration("tomcat.plan.buildModel", "chosen");
    const sendSetPlanMode = vi.fn();
    const sendSetModel = vi.fn(async () => { provider.prepareForServeReconnect(); return { success: true }; });
    const provider = createBuildProvider({ sendSetModel, sendSetPlanMode });
    await stubBuildInternals(provider);
    await provider.buildPlan("s1", "plan-1");
    expect(sendSetModel).toHaveBeenCalledOnce();
    expect(sendSetPlanMode).not.toHaveBeenCalled();
    provider.dispose();
  });

  it("routes a card setPlanMode build intent through the same build path", async () => {
    __testing.setConfiguration("tomcat.plan.buildModel", "gpt-5.4");
    const sendSetModel = vi.fn().mockResolvedValue({ success: true });
    const sendSetPlanMode = vi.fn().mockResolvedValue({ success: true });
    const provider = createBuildProvider({ sendSetModel, sendSetPlanMode });
    await stubBuildInternals(provider);

    await (provider as any).handleIntent({
      data: { action: "build", planId: "plan-1", sessionId: "s1" },
      messageId: "build-1",
      type: "setPlanMode",
    });

    expect(sendSetModel).toHaveBeenCalledWith("s1", "gpt-5.4");
    expect(sendSetPlanMode).toHaveBeenCalledWith({
      action: "build",
      planId: "plan-1",
      sessionId: "s1",
    });
    expect(sendSetModel.mock.invocationCallOrder[0]).toBeLessThan(
      sendSetPlanMode.mock.invocationCallOrder[0],
    );

    provider.dispose();
  });
});

describe("plan preview auto-open after review", () => {
  function makeProvider(
    openWith: ReturnType<typeof vi.fn>,
    showFile: ReturnType<typeof vi.fn>,
    refreshPlanPreview?: ReturnType<typeof vi.fn>,
  ): TomcatWebviewViewProvider {
    return new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: { openWith, showFile } as never,
      initialize: async () => ({ capabilities: [], slashCommands: [] } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
      } as never,
      refreshPlanPreview,
      sessionRouter: {
        getState: vi.fn().mockResolvedValue({ busy: false, sessionId: "s1" }),
        listCheckpoints: vi.fn().mockResolvedValue({ checkpoints: [], sessionId: "s1" }),
      } as never,
    });
  }

  const emit = (provider: TomcatWebviewViewProvider, event: Record<string, unknown>) =>
    (
      provider as unknown as {
        handleServeEvent(event: Record<string, unknown>): Promise<void>;
      }
    ).handleServeEvent(event);

  it("uses the same absolute path for manual and automatic preview fallback; rejects relative plans", async () => {
    const openWith = vi.fn().mockRejectedValue(new Error("no preview"));
    const showFile = vi.fn().mockResolvedValue(undefined);
    const error = vi.spyOn(vscode.window, "showErrorMessage").mockResolvedValue(undefined);
    const provider = makeProvider(openWith, showFile);
    const home = path.join(os.tmpdir(), "测试 home");
    vi.stubEnv("HOME", home);
    try {
      for (const file of ["demo.plan.md", "~/demo.plan.md"]) {
        await provider.dispatchTestIntent({ type: "openPlanFile", messageId: file, data: { path: file } });
        await emit(provider, { path: file, planId: "p", sessionId: "s1", type: "plan.create" });
        await emit(provider, { planId: "p", sessionId: "s1", type: "plan.review" });
      }
      expect(error).toHaveBeenCalledTimes(1);
      const expected = path.join(home, "demo.plan.md");
      expect(openWith.mock.calls).toEqual([[expected, "tomcat.planPreview"], [expected, "tomcat.planPreview"]]);
      expect(showFile.mock.calls).toEqual([[expected], [expected]]);
    } finally { vi.unstubAllEnvs(); error.mockRestore(); provider.dispose(); }
  });

  it("records plan.create and opens once when plan.review arrives", async () => {
    const openWith = vi.fn().mockResolvedValue(undefined);
    const provider = makeProvider(openWith, vi.fn().mockResolvedValue(undefined));
    const planPath = "/workspace/plans/new.plan.md";

    await emit(provider, { path: planPath, planId: "p1", sessionId: "s1", type: "plan.create" });
    expect(openWith).not.toHaveBeenCalled();

    await emit(provider, { planId: "p1", sessionId: "s1", summary: "looks good", type: "plan.review" });
    expect(openWith).toHaveBeenCalledTimes(1);
    expect(openWith).toHaveBeenCalledWith(planPath, "tomcat.planPreview");

    // Repeated create/review + later update for the same path must NOT steal focus again.
    await emit(provider, { path: planPath, planId: "p1", sessionId: "s1", type: "plan.create" });
    await emit(provider, { planId: "p1", sessionId: "s1", summary: "still good", type: "plan.review" });
    await emit(provider, {
      path: planPath,
      planId: "p1",
      sessionId: "s1",
      state: "executing",
      type: "plan.update",
    });
    expect(openWith).toHaveBeenCalledTimes(1);

    provider.dispose();
  });

  it.each(["user_skipped", "parent_abort", "not_dispatched"])("opens the saved file once for %s without changing lifecycle", async (reason) => {
    const openWith = vi.fn().mockResolvedValue(undefined);
    const provider = makeProvider(openWith, vi.fn());
    try {
      const planPath = "/workspace/plans/skipped.plan.md";
      await emit(provider, { path: planPath, planId: "p1", sessionId: "s1", state: "planning", type: "plan.create" });
      await emit(provider, { planId: "p1", sessionId: "s1", aborted: true, reviewerStopReason: reason, summary: "not reviewed", type: "plan.review" });
      await emit(provider, { planId: "p1", sessionId: "s1", aborted: true, reviewerStopReason: reason, type: "plan.review" });
      expect(openWith).toHaveBeenCalledExactlyOnceWith(planPath, "tomcat.planPreview");
      expect(provider.currentState().sessionViews.s1.activePlan?.state).toBe("planning");
    } finally { provider.dispose(); }
  });

  it("does not auto-open on plan.update, path-less create, or unknown plan.review", async () => {
    const openWith = vi.fn().mockResolvedValue(undefined);
    const provider = makeProvider(openWith, vi.fn().mockResolvedValue(undefined));

    await emit(provider, {
      path: "/workspace/plans/mid.plan.md",
      planId: "p1",
      sessionId: "s1",
      type: "plan.update",
    });
    await emit(provider, { planId: "p1", sessionId: "s1", type: "plan.create" });
    await emit(provider, { planId: "p1", sessionId: "s1", summary: "reviewed", type: "plan.review" });
    await emit(provider, { planId: "unknown", sessionId: "s1", summary: "reviewed", type: "plan.review" });
    expect(openWith).not.toHaveBeenCalled();

    provider.dispose();
  });

  it("falls back to showFile when plan.review opening the custom editor throws", async () => {
    const openWith = vi.fn().mockRejectedValue(new Error("no custom editor"));
    const showFile = vi.fn().mockResolvedValue(undefined);
    const provider = makeProvider(openWith, showFile);
    const planPath = "/workspace/plans/fallback.plan.md";

    await emit(provider, { path: planPath, planId: "p1", sessionId: "s1", type: "plan.create" });
    await emit(provider, { planId: "p1", sessionId: "s1", summary: "looks good", type: "plan.review" });
    expect(openWith).toHaveBeenCalledWith(planPath, "tomcat.planPreview");
    expect(showFile).toHaveBeenCalledWith(planPath);

    provider.dispose();
  });

  it("bridges plan.create/update/todos events into the preview refresher", async () => {
    const refreshPlanPreview = vi.fn().mockResolvedValue(undefined);
    const provider = makeProvider(
      vi.fn().mockResolvedValue(undefined),
      vi.fn().mockResolvedValue(undefined),
      refreshPlanPreview,
    );
    const planPath = "/workspace/plans/live.plan.md";

    await emit(provider, { path: planPath, planId: "p1", sessionId: "s1", type: "plan.create" });
    await emit(provider, {
      path: planPath,
      planId: "p1",
      sessionId: "s1",
      state: "executing",
      type: "plan.update",
    });
    await emit(provider, {
      planId: "p1",
      sessionId: "s1",
      todos: [{ content: "Live item", id: "t1", status: "pending" }],
      type: "plan.todos",
    });

    expect(refreshPlanPreview).toHaveBeenNthCalledWith(1, "p1", planPath, null);
    expect(refreshPlanPreview).toHaveBeenNthCalledWith(2, "p1", planPath, "executing");
    expect(refreshPlanPreview).toHaveBeenNthCalledWith(3, "p1", null, null);

    provider.dispose();
  });

  it("does not refresh the preview for unrelated serve events", async () => {
    const refreshPlanPreview = vi.fn().mockResolvedValue(undefined);
    const provider = makeProvider(
      vi.fn().mockResolvedValue(undefined),
      vi.fn().mockResolvedValue(undefined),
      refreshPlanPreview,
    );

    await emit(provider, { sessionId: "s1", type: "turn_end" });
    await emit(provider, {
      args: "{}",
      sessionId: "s1",
      toolCallId: "tc-1",
      toolName: "read",
      type: "tool_execution_start",
    });

    expect(refreshPlanPreview).not.toHaveBeenCalled();

    provider.dispose();
  });

  it("tolerates plan refresh events when no preview refresher is injected", async () => {
    const provider = makeProvider(vi.fn().mockResolvedValue(undefined), vi.fn().mockResolvedValue(undefined));

    await expect(
      emit(provider, {
        path: "/workspace/plans/nohook.plan.md",
        planId: "p1",
        sessionId: "s1",
        type: "plan.update",
      }),
    ).resolves.toBeUndefined();

    provider.dispose();
  });
});

describe("draft fork provider transaction", () => {
  function makeDraftForkProvider(failAt?: "create" | "retain" | "install" | "switch") {
    const order: string[] = [];
    const installedDrafts: unknown[] = [];
    const router = {
      createDetachedSession: vi.fn(async () => {
        order.push("create");
        if (failAt === "create") throw new Error("create failed");
        return "target-1";
      }),
      discardDetachedSession: vi.fn(async () => {
        order.push("discard-session");
        return true;
      }),
      retainAttachmentLeases: vi.fn(async (_sessionId: string, attachments: unknown[]) => {
        order.push("retain");
        if (failAt === "retain") throw new Error("retain failed");
        return attachments;
      }),
      switchSession: vi.fn(async () => {
        order.push("switch");
        if (failAt === "switch") throw new Error("switch failed");
        return { sessionId: "target-1", access: "control" as const, origin: null };
      }),
    };
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ sessionId: "source-1", capabilities: [], slashCommands: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      sessionRouter: router as never,
    });
    const draft = {
      attachments: [{
        blobSha: "a".repeat(64),
        bytes: 4,
        filename: "image.png",
        id: "attachment-1",
        kind: "image" as const,
        mimeType: "image/png",
        providerSha: "b".repeat(64),
      }],
      segments: [
        { text: "draft", type: "text" as const },
        {
          kind: "file" as const,
          label: "main.rs",
          path: "/workspace/main.rs",
          type: "reference" as const,
        },
      ],
      text: "draft",
    };
    const internals = provider as unknown as {
      adoptCommittedDraftFork(sessionId: string): Promise<void>;
      draftStore: {
        discardStrict(sessionId: string): Promise<void>;
        installIfEmpty(sessionId: string, draft: unknown): Promise<unknown>;
        peek(sessionId: string): typeof draft;
        replaceAndFlush(sessionId: string, draft: unknown): Promise<typeof draft>;
      };
      executeDraftFork(operation: Record<string, unknown>, capture: Record<string, unknown>): Promise<string>;
    };
    internals.draftStore = {
      discardStrict: async () => { order.push("discard-draft"); },
      installIfEmpty: async (_sessionId, value) => {
        order.push("install");
        if (failAt === "install") throw new Error("install failed");
        installedDrafts.push(value);
        return value;
      },
      peek: () => draft,
      replaceAndFlush: async (_sessionId, value) => {
        order.push("persist");
        return value as typeof draft;
      },
    };
    internals.adoptCommittedDraftFork = async () => { order.push("select"); };
    const execute = () => internals.executeDraftFork(
      {
        cwd: null,
        operationId: "operation-1",
        sourceSessionId: "source-1",
      },
      {
        cwd: null,
        operationId: "operation-1",
        segments: draft.segments,
        sourceSessionId: "source-1",
        text: draft.text,
      },
    );
    return { execute, installedDrafts, order, provider, router };
  }

  it("commits in the durable order and retains blob/provider hashes without bytes", async () => {
    const { execute, installedDrafts, order, provider, router } = makeDraftForkProvider();
    await expect(execute()).resolves.toBe("target-1");
    expect(order).toEqual(["persist", "create", "retain", "install", "switch", "select"]);
    expect(router.retainAttachmentLeases).toHaveBeenCalledWith("target-1", [{
      blobSha: "a".repeat(64),
      providerSha: "b".repeat(64),
    }]);
    expect(router.discardDetachedSession).not.toHaveBeenCalled();
    expect(installedDrafts).toEqual([
      expect.objectContaining({
        segments: [
          { text: "draft", type: "text" },
          {
            kind: "file",
            label: "main.rs",
            path: "/workspace/main.rs",
            type: "reference",
          },
        ],
      }),
    ]);
    provider.dispose();
  });

  it.each(["create", "retain", "install", "switch"] as const)(
    "compensates the detached target when %s fails before commit",
    async (phase) => {
      const { execute, order, provider, router } = makeDraftForkProvider(phase);
      await expect(execute()).rejects.toThrow(`${phase} failed`);
      if (phase === "create") {
        expect(router.discardDetachedSession).not.toHaveBeenCalled();
        expect(order).toEqual(["persist", "create"]);
      } else {
        expect(order.slice(-2)).toEqual(["discard-draft", "discard-session"]);
        expect(router.discardDetachedSession).toHaveBeenCalledWith("target-1");
      }
      expect(order).not.toContain("select");
      provider.dispose();
    },
  );
});

it("refreshes the model catalog before a new-session intent creates a session", async () => {
  let finishRefresh!: (response: unknown) => void;
  const sendListModels = vi.fn(() => new Promise(resolve => { finishRefresh = resolve; }));
  const newSession = vi.fn().mockResolvedValue("fresh");
  const provider = new TomcatWebviewViewProvider({
    extensionUri: vscode.Uri.file("/workspace/extension"),
    getDefaultCwd: () => "/workspace",
    ide: {} as never,
    initialize: async () => ({
      attachmentRoot: null, capabilities: ["list_models"], protocolVersion: 2,
      sessionId: null, serverVersion: "0.2.11",
    }),
    messenger: { onEvent: () => ({ dispose() {} }), sendListModels } as never,
    sessionRouter: { newSession } as never,
  });
  vi.spyOn(provider as any, "selectSession").mockResolvedValue(undefined);
  try {
    const creation = provider.dispatchTestIntent({ type: "newSession", messageId: "fresh" });
    await vi.waitFor(() => expect(sendListModels).toHaveBeenCalledOnce());
    expect(newSession).not.toHaveBeenCalled();
    finishRefresh({ success: true, payload: { models: [{ id: "magpie/demo", keyPresent: true }] } });
    await creation;
    expect(newSession).toHaveBeenCalledExactlyOnceWith("/workspace");
    expect(sendListModels.mock.invocationCallOrder[0]).toBeLessThan(newSession.mock.invocationCallOrder[0]);
    expect(provider.currentState().availableModels).toContain("magpie/demo");
  } finally {
    provider.dispose();
  }
});

describe("serve connection readiness", () => {
  function createProvider(initialize: () => Promise<unknown>) {
    return new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: (async () => ({ capabilities: [], slashCommands: [], ...(await initialize() as object) })) as never,
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      sessionRouter: {} as never,
    });
  }

  it("opens the native folder picker without creating or initializing a session", async () => {
    const initialize = vi.fn(async () => ({}));
    const provider = createProvider(initialize);
    const execute = vi.spyOn(vscode.commands, "executeCommand").mockResolvedValue(undefined);
    try {
      const intent = { type: "openFolder", messageId: "open-folder" } as const;
      expect(isWebviewIntent(intent)).toBe(true);
      await provider.dispatchTestIntent(intent);
      expect(execute).toHaveBeenCalledExactlyOnceWith("vscode.openFolder");
      expect(initialize).not.toHaveBeenCalled();
    } finally {
      provider.dispose();
      execute.mockRestore();
    }
  });

  it("dispatches Multica locally without starting or restarting serve", async () => {
    const initialize = vi.fn(async () => ({}));
    const provider = createProvider(initialize);
    const enableMultica = vi.fn().mockResolvedValue(undefined);
    const restartServe = vi.fn();
    Object.assign((provider as any).deps, { enableMultica, restartServe });
    await provider.dispatchTestIntent({ type: "enableMultica", messageId: "multica" });
    expect(enableMultica).toHaveBeenCalledOnce();
    expect(restartServe).not.toHaveBeenCalled();
    expect(initialize).not.toHaveBeenCalled();
    provider.dispose();
  });

  it("validates the restart intent and invokes the existing restart owner without waiting for initialize", async () => {
    const initialize = vi.fn(async () => ({}));
    const provider = createProvider(initialize);
    const restartServe = vi.fn().mockResolvedValue(undefined);
    const reconnectServe = vi.fn();
    Object.assign((provider as any).deps, { restartServe, reconnectServe });
    const intent = { type: "restartSharedService", messageId: "restart-shared" } as const;
    expect(isWebviewIntent(intent)).toBe(true);
    await provider.dispatchTestIntent(intent);
    expect(restartServe).toHaveBeenCalledOnce();
    expect(reconnectServe).not.toHaveBeenCalled();
    expect(initialize).not.toHaveBeenCalled();
    // Failed restart state belongs to the supervisor, as with inline reconnect.
    restartServe.mockRejectedValueOnce(new Error("restart failed"));
    await expect(provider.dispatchTestIntent({ ...intent, messageId: "restart-failed" })).resolves.toBeUndefined();
    provider.dispose();
  });

  it("does not park a disconnected click; once connected it waits for the current session", async () => {
    const provider = createProvider(async () => ({ capabilities: [] }));
    const wait = vi.spyOn(provider, "waitUntilReady").mockResolvedValue(undefined);
    expect(await provider.readySessionId()).toBeNull();
    expect(wait).not.toHaveBeenCalled();
    await provider.setServeConnectionState("ready");
    let release!: () => void;
    const gate = new Promise<void>(resolve => { release = resolve; });
    vi.spyOn(provider as any, "bootstrap").mockImplementation(async () => { await gate; (provider as any).setActiveSession("restored"); });
    const bootstrap = provider.dispatchTestIntent({ type: "ready", messageId: "restore" });
    await vi.waitFor(() => expect((provider as any).bootstrapping).toBeDefined());
    const click = provider.readySessionId();
    release();
    await bootstrap;
    expect(await click).toBe("restored");
    wait.mockRejectedValueOnce(new Error("timeout"));
    expect(await provider.readySessionId()).toBeNull();
    (provider as any).stateStore.setConnectionStatus("degraded");
    expect(await provider.readySessionId()).toBeNull();
    provider.dispose();
  });

  it("does not revive a preview command when connectivity recovers during sidebar focus", async () => {
    const provider = createProvider(async () => ({}));
    (provider as any).setActiveSession("cached");
    await provider.setServeConnectionState("reconnecting");
    const wait = vi.spyOn(provider, "waitUntilReady").mockResolvedValue(undefined);
    expect(await provider.readySessionId(() => provider.setServeConnectionState("ready"))).toBeNull();
    expect(wait).not.toHaveBeenCalled();
    provider.dispose();
  });

  it("does not mark serve ready merely because the webview DOM announces ready", async () => {
    const provider = createProvider(async () => {
      throw new Error("serve handshake failed");
    });

    await expect(
      provider.dispatchTestIntent({
        messageId: "webview-ready-before-handshake",
        type: "ready",
      }),
    ).resolves.toBeUndefined();

    expect(provider.currentState()).toMatchObject({
      connectionStatus: "failed",
      connectionFailure: { detail: "serve handshake failed" },
      ready: false,
    });
    provider.dispose();
  });

  it("publishes a first-handshake failure and routes inline retry/log actions to their existing owners", async () => {
    const provider = createProvider(async () => { throw new Error("invalid config.toml"); });
    const reconnectServe = vi.fn().mockResolvedValue(undefined);
    const showConnectionLogs = vi.fn();
    Object.assign((provider as any).deps, { reconnectServe, showConnectionLogs });
    const published = vi.spyOn(provider as any, "postState").mockResolvedValue(undefined);
    await provider.dispatchTestIntent({ type: "ready", messageId: "first-failure" });
    expect(published).toHaveBeenCalled();
    expect(provider.currentState().connectionFailure?.detail).toBe("invalid config.toml");
    await provider.dispatchTestIntent({ type: "retryConnection", messageId: "retry" });
    await provider.dispatchTestIntent({ type: "viewConnectionLogs", messageId: "logs" });
    expect(reconnectServe).toHaveBeenCalledOnce();
    expect(showConnectionLogs).toHaveBeenCalledOnce();
    reconnectServe.mockRejectedValueOnce(new Error("still invalid"));
    await expect(provider.dispatchTestIntent({ type: "retryConnection", messageId: "retry-rejected" })).resolves.toBeUndefined();
    expect(provider.currentState().connectionStatus).toBe("failed");
    // A successful reconnect resets the old projection and loads initial data even
    // though there was never an earlier successful handshake.
    (provider as any).deps.initialize = async () => ({ capabilities: [], sessionId: "s1", attachmentRoot: null });
    const bootstrap = vi.spyOn(provider as any, "bootstrap").mockResolvedValue(undefined);
    provider.prepareForServeReconnect();
    await provider.setServeConnectionState("ready");
    await provider.refreshAfterServeRestart();
    expect(bootstrap).toHaveBeenCalledOnce();
    expect(provider.currentState().connectionFailure).toBeUndefined();
    provider.dispose();
  });

  it("keeps the live prefix received during initialization when readiness arrives later", async () => {
    const provider = createProvider(async () => ({ sessionId: "host" }));
    const store = (provider as unknown as { stateStore: WebviewStateStore }).stateStore;
    provider.prepareForServeReconnect();
    store.applyEvent({
      type: "message_update", sessionId: "host", assistantMessageId: "m-live",
      assistantMessageEvent: null, message: { role: "assistant", content: "already generating" },
    });
    await provider.setServeConnectionState("ready");
    await provider.refreshAfterServeRestart();
    expect(provider.currentState().sessionViews.host.timeline).toContainEqual(expect.objectContaining({
      type: "message", id: "m-live", text: "already generating",
    }));
    provider.dispose();
  });

  it("derives ready from the supervisor-owned serve connection state", async () => {
    const provider = createProvider(async () => ({}));

    await provider.setServeConnectionState("ready");
    expect(provider.currentState()).toMatchObject({
      connectionStatus: "ready",
      ready: true,
    });

    await provider.setServeConnectionState("reconnecting");
    expect(provider.currentState()).toMatchObject({
      connectionStatus: "reconnecting",
      ready: false,
    });
    provider.dispose();
  });

  it("waits for attachment-root reload before bootstrapping the replacement document", async () => {
    let resolveInitialize!: (value: unknown) => void;
    const initialize = vi.fn(
      () =>
        new Promise<unknown>((resolve) => {
          resolveInitialize = resolve;
        }),
    );
    const provider = createProvider(initialize);
    const bootstrap = vi.spyOn(provider as any, "bootstrap").mockResolvedValue(undefined);
    provider.resolveWebviewView({
      onDidDispose: () => new vscode.Disposable(() => undefined),
      onDidChangeVisibility: () => new vscode.Disposable(() => undefined),
      show() {},
      visible: true,
      webview: {
        asWebviewUri: (uri: vscode.Uri) => uri,
        cspSource: "vscode-test-webview",
        html: "",
        onDidReceiveMessage: () => new vscode.Disposable(() => undefined),
        options: {},
        postMessage: vi.fn().mockResolvedValue(true),
      },
    } as unknown as vscode.WebviewView);
    await provider.setServeConnectionState("ready");

    (provider as any).stateStore.setActiveSession("old-draft-target");
    const originalClick = provider.readySessionId();
    const invalidatedReady = provider.dispatchTestIntent({
      messageId: "webview-ready-before-attachment-root",
      type: "ready",
    });
    resolveInitialize({ attachmentRoot: "/storage/attachments", sessionId: "s1" });
    await invalidatedReady;
    expect(bootstrap).not.toHaveBeenCalled();

    await provider.dispatchTestIntent({
      messageId: "webview-ready-after-attachment-root",
      type: "ready",
    });
    expect(bootstrap).toHaveBeenCalledTimes(1);
    expect(await originalClick).toBeNull(); // A replaced document cannot supply a target for the old Add.
    provider.dispose();
  });

  it("marks the connection degraded and reports a post-handshake bootstrap failure", async () => {
    const reportBootstrapFailure = vi.fn();
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({
        capabilities: ["list_models"],
        sessionId: "s1",
      } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
        sendListModels: async () => {
          throw new Error("list_models timed out");
        },
      } as never,
      reportBootstrapFailure,
      sessionRouter: {} as never,
    });
    await provider.setServeConnectionState("ready");

    await provider.dispatchTestIntent({
      messageId: "webview-ready-bootstrap-timeout",
      type: "ready",
    });

    expect(provider.currentState()).toMatchObject({
      connectionStatus: "degraded",
      ready: false,
    });
    // The supervisor can deliver its ready notification after `initialize()` resolves.
    // That notification describes the process, not bootstrap success, so it must not
    // overwrite the actionable degraded UI state.
    await provider.setServeConnectionState("ready");
    expect(provider.currentState()).toMatchObject({
      connectionStatus: "degraded",
      ready: false,
    });
    expect(reportBootstrapFailure).toHaveBeenCalledWith(
      expect.objectContaining({ message: "list_models timed out" }),
    );
    consoleError.mockRestore();
    provider.dispose();
  });

  it("publishes a degraded snapshot for a duplicate-timeline bootstrap failure", async () => {
    const postMessage = vi.fn().mockResolvedValue(true);
    const reportBootstrapFailure = vi.fn();
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const provider = createProvider(async () => ({ sessionId: "s1" }));
    (provider as any).deps.reportBootstrapFailure = reportBootstrapFailure;
    provider.resolveWebviewView({
      onDidDispose: () => new vscode.Disposable(() => undefined),
      onDidChangeVisibility: () => new vscode.Disposable(() => undefined),
      show() {},
      visible: true,
      webview: {
        asWebviewUri: (uri: vscode.Uri) => uri,
        cspSource: "vscode-test-webview",
        html: "",
        onDidReceiveMessage: () => new vscode.Disposable(() => undefined),
        options: {},
        postMessage,
      },
    } as unknown as vscode.WebviewView);
    vi.spyOn(provider as any, "bootstrap").mockRejectedValue(
      new Error("duplicate timeline id in session s1: duplicate"),
    );

    await provider.setServeConnectionState("ready");
    await provider.dispatchTestIntent({
      messageId: "webview-ready-duplicate-timeline",
      type: "ready",
    });

    expect(provider.currentState()).toMatchObject({
      connectionStatus: "degraded",
      ready: false,
    });
    expect(reportBootstrapFailure).toHaveBeenCalledWith(
      expect.objectContaining({ message: "duplicate timeline id in session s1: duplicate" }),
    );
    expect(postMessage.mock.calls.some(([frame]) => frame.channel === "state")).toBe(true);
    consoleError.mockRestore();
    provider.dispose();
  });

  it("reports a bootstrap failure even when publishing degraded state fails", async () => {
    const reportBootstrapFailure = vi.fn();
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({ sessionId: "s1", capabilities: [], slashCommands: [] } as never),
      messenger: { onEvent: () => ({ dispose() {} }) } as never,
      reportBootstrapFailure,
      sessionRouter: {} as never,
    });
    vi.spyOn(provider as any, "bootstrap").mockRejectedValue(new Error("history failed"));
    vi.spyOn(provider as any, "postState").mockRejectedValueOnce(new Error("state publish failed"));

    await provider.setServeConnectionState("ready");
    await provider.dispatchTestIntent({
      messageId: "webview-ready-post-state-failure",
      type: "ready",
    });

    expect(reportBootstrapFailure).toHaveBeenCalledWith(
      expect.objectContaining({ message: "history failed" }),
    );
    expect(consoleError).toHaveBeenCalledWith(
      "[Tomcat webview] failed to publish degraded bootstrap state",
      expect.objectContaining({ message: "state publish failed" }),
    );
    consoleError.mockRestore();
    provider.dispose();
  });

  it("keeps a ready connection when list_models is not an advertised capability", async () => {
    const sendListModels = vi.fn();
    const reportBootstrapFailure = vi.fn();
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({
        capabilities: ["get_state"],
        sessionId: "s1",
      } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
        sendListModels,
      } as never,
      reportBootstrapFailure,
      sessionRouter: {} as never,
    });
    vi.spyOn(provider as any, "bootstrap").mockImplementation(async () => {
      await (provider as any).refreshModels({ strict: true });
    });
    (provider as any).isReady = true;
    await provider.setServeConnectionState("ready");

    await provider.retryBootstrap();

    expect(sendListModels).not.toHaveBeenCalled();
    expect(reportBootstrapFailure).not.toHaveBeenCalled();
    expect(provider.currentState()).toMatchObject({
      availableModels: [],
      connectionStatus: "ready",
      ready: true,
    });
    provider.dispose();
  });

  it("returns from degraded to ready when a bootstrap retry succeeds", async () => {
    const sendListModels = vi
      .fn()
      .mockRejectedValueOnce(new Error("first list_models failure"))
      .mockResolvedValueOnce({
        payload: { models: [] },
        success: true,
      });
    const reportBootstrapFailure = vi.fn();
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const provider = new TomcatWebviewViewProvider({
      extensionUri: vscode.Uri.file("/workspace/extension"),
      getDefaultCwd: () => "/workspace",
      ide: {} as never,
      initialize: async () => ({
        capabilities: ["list_models"],
        sessionId: "s1",
      } as never),
      messenger: {
        onEvent: () => ({ dispose() {} }),
        sendListModels,
      } as never,
      reportBootstrapFailure,
      sessionRouter: {} as never,
    });
    vi.spyOn(provider as any, "bootstrap").mockImplementation(async () => {
      await (provider as any).refreshModels({ strict: true });
    });
    (provider as any).isReady = true;
    await provider.setServeConnectionState("ready");

    await provider.retryBootstrap();
    expect(provider.currentState().connectionStatus).toBe("degraded");

    await provider.retryBootstrap();
    expect(provider.currentState()).toMatchObject({
      availableModels: [],
      connectionStatus: "ready",
      ready: true,
    });
    expect(sendListModels).toHaveBeenCalledTimes(2);
    expect(reportBootstrapFailure).toHaveBeenCalledTimes(1);
    consoleError.mockRestore();
    provider.dispose();
  });
});
