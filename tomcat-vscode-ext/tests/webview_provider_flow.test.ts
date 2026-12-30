import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import * as path from "node:path";

import { describe, expect, it, vi } from "vitest";
import * as vscode from "vscode";

import type { InitializeResult } from "../src/serveClient/initialize";
import type {
  ActivePlanPayload,
  SessionStatePayload,
  RestoreCheckpointPayload,
  SessionCheckpointListPayload,
  SessionHistoryPayload,
  SessionOpenResult,
} from "../src/serveClient/sessionRouter";
import { TomcatWebviewViewProvider } from "../src/ui/webview/provider";
import type { IdeHost } from "../src/ui/webview/types";
import type { HostToWebviewFrame, WebviewSessionSnapshot, WebviewStateSnapshot } from "../src/ui/webview/protocol";
import type { StateBroadcaster } from "../src/ui/webview/stateBroadcaster";
import { mergeSessionViewSnapshot, reconcileStateSnapshot } from "../gui/src/stateReconcile";
import { applySessionPatchFrame } from "../gui/src/statePatch";
import { getLocale, setLocale } from "../src/shared/i18n";
import { en } from "../src/shared/i18n/en";
import { recoveryClock } from "../src/ui/webview/tests/errorRecoveryClock";
import type { ErrorRecoveryClock } from "../src/ui/webview/errorRecovery";

const __testing = (
  vscode as typeof vscode & {
    __testing: {
      registerDirectory(dirPath: string): void;
      registerFile(filePath: string, text: string): void;
      reset(): void;
      setConfiguration(key: string, value: unknown): void;
      setQuickPickHandler(handler: ((items: vscode.QuickPickItem[]) => vscode.QuickPickItem | undefined) | undefined): void;
      setOpenDialogHandler(
        handler: ((options: unknown) => vscode.Uri[] | Promise<vscode.Uri[] | undefined> | undefined) | undefined,
      ): void;
      setWarningMessageHandler(
        handler:
          | ((
              message: string,
              items: Array<string | vscode.MessageItem>,
              options?: { detail?: string; modal?: boolean },
            ) => string | vscode.MessageItem | undefined)
          | undefined,
      ): void;
    };
  }
).__testing;

type MutableSessionState = {
  busy: boolean;
  contextRatio: number | null;
  interrupted: boolean;
  model: string;
  modelThinking: Record<string, string | null>;
  activePlan: ActivePlanPayload | null;
  agentMode: "chat" | "plan";
  workspaceMode: string;
  thinkingLevel: string | null;
};

type BuildProviderOptions = {
  errorRecoveryClock?: ErrorRecoveryClock;
  sessionPinStorage?: Pick<vscode.Memento, "get" | "update">;
  messageQueueSupported?: boolean;
  getMessagesImpl?: (
    sessionId?: string,
    params?: { cursor?: string | null; limit?: number },
  ) => Promise<SessionHistoryPayload>;
  getStateImpl?: (sessionId?: string) => Promise<SessionStatePayload>;
  historyMessages?: unknown[];
  historyResponses?: Record<string, SessionHistoryPayload>;
  ideOverrides?: Partial<IdeHost>;
  listCheckpointsImpl?: (sessionId?: string) => Promise<SessionCheckpointListPayload>;
  listModelsPayload?: Record<string, unknown>;
  listSessionsImpl?: () => Promise<Record<string, unknown>>;
  openSettings?: (route?: "general" | "models" | "connectors") => void;
  requestImpl?: (command: Record<string, unknown>) => Promise<Record<string, unknown>>;
  retryImpl?: (sessionId: string, messageId: string) => Promise<void>;
  resumeImpl?: (sessionId: string) => Promise<void>;
  restoreCheckpointImpl?: (
    sessionId: string,
    checkpointId: string,
    revertFiles: boolean,
  ) => Promise<RestoreCheckpointPayload>;
  sessionState?: Partial<MutableSessionState>;
};

function planFixture(state: ActivePlanPayload["state"] = "planning"): ActivePlanPayload {
  return { id: "plan-1", path: "/workspace/plans/plan-1.plan.md", state };
}

class FakeMessenger {
  readonly requestCalls: Array<Record<string, unknown>> = [];
  readonly setPlanModeCalls: Array<Record<string, unknown>> = [];
  readonly setThinkingLevelCalls: Array<{
    level: string;
    model: string;
    sessionId: string | null | undefined;
  }> = [];
  /**
   * A real directory standing in for the backend blob store.
   *
   * Real, not mocked, because the host decides whether a draft's attachment still exists
   * by looking for the file. A fake path would make every attachment look missing, and
   * the "bytes are gone" degradation would be all these tests ever exercised.
   */
  readonly attachmentRoot = mkdtempSync(path.join(tmpdir(), "tomcat-blobs-"));
  private readonly listeners = new Set<(event: Record<string, unknown>) => void>();
  listModelsPayload: Record<string, unknown> = {
    models: [{ id: "gpt-5.4" }, { id: "claude-4.6-sonnet" }],
  };

  constructor(
    private readonly sessionState: MutableSessionState,
    private readonly requestImpl?: (command: Record<string, unknown>) => Promise<Record<string, unknown>>,
  ) {}

  emit(event: Record<string, unknown>): void {
    for (const listener of this.listeners) {
      listener(event);
    }
  }

  onEvent(listener: (event: Record<string, unknown>) => void) {
    this.listeners.add(listener);
    return {
      dispose: () => {
        this.listeners.delete(listener);
      },
    };
  }

  async request(command: Record<string, unknown>) {
    this.requestCalls.push(command);
    const sessionId = String(command.sessionId ?? "session-1");
    if (command.type === "get_state") {
      return {
        payload: { sessionId },
        sessionId,
        success: true,
        type: "response",
      };
    }
    if (command.type === "cache_attachment_thumbnail") {
      const thumbnail = command.thumbnail as Record<string, unknown>;
      const sourceSha = String(thumbnail.sourceSha ?? "");
      mkdirSync(path.join(this.attachmentRoot, "thumbs"), { recursive: true });
      writeFileSync(
        path.join(this.attachmentRoot, "thumbs", sourceSha),
        Buffer.from(String(thumbnail.thumbBase64 ?? ""), "base64"),
      );
      return { payload: null, sessionId, success: true, type: "response" };
    }
    if (command.type === "ingest_attachment") {
      const attachment = command.attachment as Record<string, unknown>;
      const bytes = Buffer.from(String(attachment.dataBase64 ?? ""), "base64");
      // Content addressing, same as the backend: the hash *is* the name.
      const blobSha = createHash("sha256").update(bytes).digest("hex");
      const filename = String(attachment.filename ?? "pasted-image.png");
      const mimeType = String(attachment.mimeType ?? "image/png");
      mkdirSync(path.join(this.attachmentRoot, "blobs"), { recursive: true });
      writeFileSync(path.join(this.attachmentRoot, "blobs", blobSha), bytes);
      let providerSha: string | null = null;
      if (typeof attachment.providerBase64 === "string") {
        const providerBytes = Buffer.from(attachment.providerBase64, "base64");
        providerSha = createHash("sha256").update(providerBytes).digest("hex");
        writeFileSync(path.join(this.attachmentRoot, "blobs", providerSha), providerBytes);
      }
      return {
        payload: {
          blobSha,
          bytes: bytes.length,
          filename,
          hasThumb: typeof attachment.thumbBase64 === "string",
          mimeType,
          providerSha,
        },
        sessionId,
        success: true,
        type: "response",
      };
    }
    if (this.requestImpl) {
      return this.requestImpl(command);
    }
    return {
      payload: { accepted: true },
      sessionId,
      success: true,
      type: "response",
    };
  }

  async sendListModels() {
    return {
      payload: this.listModelsPayload,
      success: true,
      type: "response",
    };
  }

  async sendSetModel(_sessionId: string | null | undefined, model: string) {
    this.sessionState.model = model;
    this.sessionState.thinkingLevel = this.sessionState.modelThinking[model] ?? null;
    return {
      payload: { model },
      success: true,
      type: "response",
    };
  }

  async sendSetThinkingLevel(
    sessionId: string | null | undefined,
    model: string,
    level: "high" | "low" | "medium" | "xhigh",
  ) {
    this.setThinkingLevelCalls.push({ level, model, sessionId });
    this.sessionState.modelThinking[model] = level;
    if (this.sessionState.model === model) {
      this.sessionState.thinkingLevel = level;
    }
    return {
      payload: { level, model },
      success: true,
      type: "response",
    };
  }

  async sendSetPlanMode(command: Record<string, unknown>) {
    this.setPlanModeCalls.push(command);
    const sessionId = String(command.sessionId ?? "session-1");
    if (command.action === "enter") {
      if (this.sessionState.agentMode === "plan") {
        return { success: false, error: "plan_already_in_mode", type: "response" };
      }
      this.sessionState.agentMode = "plan";
    } else if (command.action === "build") {
      // This fake models the existing test plan on disk, not enter creating one.
      if (!command.planId && !this.sessionState.activePlan) {
        return { success: false, error: "plan_build_blocked", type: "response" };
      }
      this.sessionState.activePlan = { ...(this.sessionState.activePlan ?? planFixture()), state: "executing" };
      this.sessionState.agentMode = "chat";
      this.emit({
        path: this.sessionState.activePlan.path,
        planId: this.sessionState.activePlan.id,
        sessionId,
        state: this.sessionState.activePlan.state,
        type: "plan.build",
      });
    } else {
      if (this.sessionState.agentMode !== "plan") {
        return { success: false, error: "plan_state_conflict", type: "response" };
      }
      this.sessionState.agentMode = "chat";
    }
    this.emit({ agentMode: this.sessionState.agentMode, sessionId, type: "session.agent_mode.changed" });
    return {
      payload: {
        activePlan: this.sessionState.activePlan,
        agentMode: this.sessionState.agentMode,
        sessionId,
      },
      success: true,
      type: "response",
    };
  }
}

function initializeResult(messageQueueSupported = false): InitializeResult {
  return {
    attachmentRoot: null,
    capabilities: [
      ...(messageQueueSupported ? ["message_queue"] : []),
      "ask_question",
      "list_provider_keys",
      "prompt",
      "remove_model",
      "list_models",
      "set_provider_key",
      "set_plan_mode",
      "set_thinking_level",
      "upsert_model",
    ],
    protocolVersion: 1,
    sessionId: "session-1",
  };
}

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  const promise = new Promise<T>((innerResolve) => {
    resolve = innerResolve;
  });
  return { promise, resolve };
}

function buildProvider(options: BuildProviderOptions = {}) {
  __testing.reset();
  __testing.setQuickPickHandler(items => items[0]);

  const sessionState: MutableSessionState = {
    busy: false,
    contextRatio: null,
    interrupted: false,
    model: "gpt-5.4",
    modelThinking: {
      "claude-4.6-sonnet": "low",
      "gpt-5.4": "high",
    },
    activePlan: null,
    agentMode: "chat",
    workspaceMode: "code",
    thinkingLevel: "high",
    ...options.sessionState,
  };
  const messenger = new FakeMessenger(sessionState, options.requestImpl);
  const historyCalls: Array<{
    params?: { cursor?: string | null; limit?: number };
    sessionId?: string;
  }> = [];
  const retryCalls: Array<{ messageId: string; sessionId: string }> = [];
  const resumeCalls: string[] = [];
  const sessionRouter = {
    buildResultMetadata(sessionId: string) {
      return { sessionId };
    },
    async closeSession() {
      return true;
    },
    async getMessages(sessionId?: string, params?: { cursor?: string | null; limit?: number }) {
      historyCalls.push({ params, sessionId });
      if (options.getMessagesImpl) {
        return options.getMessagesImpl(sessionId, params);
      }
      const response =
        (params?.cursor ? options.historyResponses?.[params.cursor] : options.historyResponses?.__latest__) ??
        ({
          messages: options.historyMessages ?? [
            {
              id: "hist-user-1",
              message: {
                content: "restored prompt",
                role: "user",
              },
              type: "message",
            },
            {
              id: "hist-assistant-1",
              message: {
                content: "restored answer",
                role: "assistant",
              },
              type: "message",
            },
          ],
          sessionId: sessionId ?? "session-1",
          upToSeq: null,
        } satisfies SessionHistoryPayload);
      return {
        ...response,
        sessionId: response.sessionId ?? sessionId ?? "session-1",
      };
    },
    async getState(sessionId?: string) {
      if (options.getStateImpl) {
        return options.getStateImpl(sessionId);
      }
      return {
        busy: sessionState.busy,
        contextRatio: sessionState.contextRatio,
        interrupted: sessionState.interrupted,
        model: sessionState.model,
        activePlan: sessionState.activePlan,
        agentMode: sessionState.agentMode,
        workspaceMode: sessionState.workspaceMode,
        sessionId: sessionId ?? "session-1",
        thinkingLevel: sessionState.thinkingLevel,
      };
    },
    async listSessions() {
      if (options.listSessionsImpl) {
        return options.listSessionsImpl();
      }
      return {
        activeSessionId: "session-1",
        scope: "disk" as const,
        sessions: [
          {
            // Serve reads both the list and get_state from the same running turn.
            busy: sessionState.busy,
            interrupted: sessionState.interrupted,
            isCurrent: true,
            sessionId: "session-1",
            updatedAt: Date.now(),
          },
        ],
      };
    },
    async retainAttachmentLeases(
      _sessionId: string,
      attachments: Array<{ blobSha: string }>,
    ): Promise<string[]> {
      return attachments.map((attachment) => attachment.blobSha);
    },
    async newSession() {
      return "session-1";
    },
    async retry(sessionId: string, messageId: string) {
      retryCalls.push({ messageId, sessionId });
      await options.retryImpl?.(sessionId, messageId);
    },
    async resume(sessionId: string) {
      resumeCalls.push(sessionId);
      await options.resumeImpl?.(sessionId);
    },
    async listCheckpoints(sessionId?: string) {
      if (options.listCheckpointsImpl) {
        return options.listCheckpointsImpl(sessionId);
      }
      return {
        checkpoints: [],
        sessionId: sessionId ?? "session-1",
      } satisfies SessionCheckpointListPayload;
    },
    async resolveSessionId() {
      return "session-1";
    },
    async restoreCheckpoint(sessionId: string, checkpointId: string, revertFiles: boolean) {
      if (options.restoreCheckpointImpl) {
        return options.restoreCheckpointImpl(sessionId, checkpointId, revertFiles);
      }
      return {
        changedPaths: [],
        checkpointId,
        createdAt: "2026-07-12T12:00:00Z",
        dryRun: false,
        kind: "turn_end",
        restoredPaths: [],
        revertFiles,
        sessionId,
        transcriptTruncated: true,
        warnings: [],
      } satisfies RestoreCheckpointPayload;
    },
    async switchSession(sessionId: string): Promise<SessionOpenResult> {
      return { sessionId, access: "control", origin: null };
    },
  };
  const openSettings = options.openSettings ?? vi.fn();

  const provider = new TomcatWebviewViewProvider({
    extensionMode: vscode.ExtensionMode.Development,
    extensionUri: vscode.Uri.file("/extension"),
    getDefaultCwd: () => "/workspace",
    ide: {
      showFile: async () => undefined,
      ...options.ideOverrides,
    } as never,
    // The host learns where attachment bytes live from the handshake, and uses it to grant
    // the webview read access. Without it every image resolves to nothing.
    initialize: async () => ({
      ...initializeResult(options.messageQueueSupported),
      attachmentRoot: messenger.attachmentRoot,
    }),
    messenger: messenger as never,
    openSettings,
    sessionRouter: sessionRouter as never,
    sessionPinStorage: options.sessionPinStorage,
    errorRecoveryClock: options.errorRecoveryClock,
  });

  messenger.listModelsPayload = options.listModelsPayload ?? messenger.listModelsPayload;
  return { historyCalls, messenger, provider, retryCalls, resumeCalls, sessionState, sessionRouter };
}

type BroadcastInternals = {
  stateBroadcaster: StateBroadcaster;
  handleServeEvent(event: Record<string, unknown>): Promise<void>;
  postState(): Promise<void>;
  postSessionView(sessionId: string): Promise<void>;
  enrichPlanSession(view: WebviewSessionSnapshot): Promise<WebviewSessionSnapshot>;
};

async function prepareBroadcastProvider(options: BuildProviderOptions = {}) {
  const { provider, messenger } = buildProvider({ historyMessages: [], ...options });
  // Resolve attachment roots before the document's ready handshake, as production does.
  await provider.dispatchTestIntent({ messageId: "prime-broadcast", type: "ready" });
  const postedFrames: HostToWebviewFrame[] = [];
  provider.resolveWebviewView({
    onDidDispose: () => new vscode.Disposable(() => undefined),
    onDidChangeVisibility: () => new vscode.Disposable(() => undefined),
    show() {}, visible: true,
    webview: {
      asWebviewUri: (uri: vscode.Uri) => uri,
      cspSource: "vscode-test-webview", html: "", options: {},
      onDidReceiveMessage: () => new vscode.Disposable(() => undefined),
      postMessage: async (frame: HostToWebviewFrame) => { postedFrames.push(frame); return true; },
    },
  } as unknown as vscode.WebviewView);
  await provider.dispatchTestIntent({ messageId: "ready-broadcast", type: "ready" });
  const internals = provider as unknown as BroadcastInternals;
  return { provider, messenger, postedFrames, internals };
}

function stream(internals: BroadcastInternals, sessionId: string, text: string) {
  return internals.handleServeEvent({
    assistantMessageEvent: { delta: text, kind: "content_delta" },
    assistantMessageId: `assistant-${sessionId}`, message: {}, sessionId, type: "message_update",
  });
}

function replayFrames(frames: HostToWebviewFrame[]): WebviewStateSnapshot {
  let state: WebviewStateSnapshot | undefined;
  for (const frame of frames) {
    if (frame.channel === "state") {
      state = reconcileStateSnapshot(state, frame.content);
    } else if (frame.channel === "sessionView") {
      if (!state) throw new Error("session view arrived before initial state");
      state = mergeSessionViewSnapshot(state, frame.content);
    } else if (frame.channel === "sessionPatch") {
      if (!state) throw new Error("patch arrived before initial state");
      const result = applySessionPatchFrame(state, frame.content);
      if (!result.ok) throw new Error(result.error);
      state = result.state;
    }
  }
  if (!state) throw new Error("no initial state frame");
  return state;
}

/** sha256 of the "png-bytes" fixture, i.e. the name the backend gives it. */
const PNG_SHA = "ea80334363eed145dfeee51ebae7dc3f1cd7d0c7879f8bfd2070c061d3c33f56";

describe("webview provider integration", () => {
  it.each(["present", "deleted", "reconnected"])("rebuilds the selected observation or falls back when %s", async phase => {
    let ids = ["session-1", "session-2"];
    const { provider, sessionRouter } = buildProvider({
      listSessionsImpl: async () => ({ scope: "disk", activeSessionId: "session-1",
        sessions: ids.map(sessionId => ({ sessionId, isCurrent: sessionId === "session-1", busy: false, updatedAt: 1 })),
      }),
    });
    const create = vi.spyOn(sessionRouter, "newSession");
    vi.spyOn(sessionRouter, "switchSession").mockImplementation(async sessionId => ({
      sessionId, access: sessionId === "session-2" ? "observe" : "control",
      origin: sessionId === "session-2" ? { kind: "acp", clientName: "test-host" } : null,
    }));
    try {
      await provider.dispatchTestIntent({ type: "ready", messageId: "first-ready" });
      expect(provider.currentState().activeSessionId).toBe("session-1");
      await provider.dispatchTestIntent({ type: "syncComposerDraft", messageId: "draft-b",
        data: { sessionId: "session-2", text: "keep this draft", segments: [] },
      });
      await provider.flushDrafts();
      await provider.dispatchTestIntent({ type: "switchSession", messageId: "select-b", data: { sessionId: "session-2" } });
      const before = provider.currentState().sessionViews["session-2"];
      expect(provider.currentState().activeSessionId).toBe("session-2");
      expect(before.access).toBe("observe");
      expect(before.composerDraft.text).toBe("keep this draft");
      if (phase === "deleted") ids = ["session-1"];
      if (phase === "reconnected") provider.prepareForServeReconnect();
      await provider.dispatchTestIntent({ type: "ready", messageId: "replacement-ready" });
      const state = provider.currentState();
      expect(state.activeSessionId).toBe(phase === "present" ? "session-2" : "session-1");
      expect(create).not.toHaveBeenCalled();
      if (phase === "present") {
        expect(state.sessionViews["session-2"]).toMatchObject({ access: before.access, origin: before.origin,
          ownedByThisFrontend: false, composerDraft: before.composerDraft,
        });
        expect(state.sessionViews["session-2"].errorRecovery).toEqual(before.errorRecovery);
      }
    } finally { provider.dispose(); vi.restoreAllMocks(); }
  });

  it("projects host countdown identically in full and session frames and calls only the existing retry route", async () => {
    const time = recoveryClock();
    const historyMessages = [
      { type: "message", id: "u1", message: { role: "user", content: "original", superseded: true, turn_failed: true } },
      { type: "error", id: "e1", summary: "HTTP 403", detail: "Forbidden" },
    ];
    const retry = vi.fn();
    const { provider, internals, postedFrames, messenger } = await prepareBroadcastProvider({ historyMessages, errorRecoveryClock: time.clock, retryImpl: retry });
    try {
      await internals.handleServeEvent({ type: "agent_end", sessionId: "session-1", messages: [], error: "HTTP 403" });
      await internals.handleServeEvent({ type: "agent_idle", sessionId: "session-1", outcome: "failed" });
      await internals.postState(); await internals.postSessionView("session-1");
      const expected = { errorId: "e1", dueAt: time.clock.now() + 300_000 };
      const full = postedFrames.filter(f => f.channel === "state").at(-1)!;
      const single = postedFrames.filter(f => f.channel === "sessionView").at(-1)!;
      expect(full.channel === "state" && full.content.sessionViews["session-1"].errorRecovery).toEqual(expected);
      expect(single.channel === "sessionView" && single.content.view.errorRecovery).toEqual(expected);
      time.advance(300_000); await new Promise(resolve => setTimeout(resolve, 30));
      expect(retry).toHaveBeenCalledExactlyOnceWith("session-1", "u1");
      expect(messenger.requestCalls.filter(c => c.type === "prompt")).toHaveLength(0);
      expect(replayFrames(postedFrames).sessionViews["session-1"].errorRecovery).toBeUndefined();
    } finally { provider.dispose(); }
  });

  it.each([
    { messageQueueSupported: false, busy: false },
    { messageQueueSupported: true, busy: false },
    { messageQueueSupported: true, busy: true },
  ])("preserves accepted input when draft cleanup fails (queue=$messageQueueSupported, busy=$busy)", async ({ messageQueueSupported, busy }) => {
    const { provider, messenger, postedFrames } = await prepareBroadcastProvider({ messageQueueSupported, sessionState: { busy } });
    const previousLocale = getLocale();
    setLocale("en");
    const text = "accepted despite local cleanup error";
    try {
      await provider.dispatchTestIntent({ type: "syncComposerDraft", messageId: "draft", data: { sessionId: "session-1", text, segments: [] } });
      await provider.flushDrafts();
      const originalDelete = vscode.workspace.fs.delete.bind(vscode.workspace.fs);
      const deletion = vi.spyOn(vscode.workspace.fs, "delete").mockImplementation(async (uri, options) => {
        if (uri.path.endsWith("/session-1.json")) throw new Error("permission denied");
        await originalDelete(uri, options);
      });
      const warning = vi.spyOn(vscode.window, "showWarningMessage");
      await provider.dispatchTestIntent({ type: "prompt", messageId: "submit", data: { sessionId: "session-1", text, segments: [], userMessageId: "submitted" } });
      expect(deletion).toHaveBeenCalled();
      expect(warning).toHaveBeenCalledWith(en["host.draftCleanupFailed"].replace("{detail}", "permission denied"));
      const view = replayFrames(postedFrames).sessionViews["session-1"];
      expect(view.composerDraft.text).toBe("");
      if (busy) {
        expect(view.messageQueue?.items).toEqual([expect.objectContaining({ text })]);
        expect(messenger.requestCalls.filter(call => call.type === "prompt")).toHaveLength(0);
      } else {
        expect(messenger.requestCalls.filter(call => call.type === "prompt")).toHaveLength(1);
        const message = view.timeline.find(item => item.type === "message" && item.kind === "user" && item.text === text);
        expect(message).toBeDefined();
        expect(message).not.toHaveProperty("deliveryState", "failed");
        expect(message).not.toHaveProperty("deliveryError");
      }
      if (messageQueueSupported) expect(postedFrames).toContainEqual(expect.objectContaining({
        channel: "event", content: expect.objectContaining({ type: "composerSubmissionResult", accepted: true, userMessageId: "submitted" }),
      }));
    } finally {
      setLocale(previousLocale);
      provider.dispose();
    }
  });

  it("preserves the original and provider rendition when retrying a rejected image", async () => {
    let attempts = 0;
    const { messenger, provider } = buildProvider({
      requestImpl: async command => command.type === "prompt" && ++attempts === 1
        ? { success: false, error: "busy" }
        : { success: true, payload: { accepted: true } },
    });
    const original = Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>');
    // The fake backend treats bytes as opaque; rasterization is covered by imagePipeline.
    const rendition = Buffer.from("distinct provider png bytes");
    const providerSha = createHash("sha256").update(rendition).digest("hex");
    try {
      await provider.dispatchTestIntent({ type: "ready", messageId: "ready-svg-retry" });
      await provider.dispatchTestIntent({
        type: "attachFiles", messageId: "attach-svg-retry",
        data: { sessionId: "session-1", files: [{
          filename: "retry.svg", mimeType: "image/svg+xml", dataBase64: original.toString("base64"),
          providerBase64: rendition.toString("base64"), providerMimeType: "image/png",
        }] },
      });
      await provider.dispatchTestIntent({
        type: "prompt", messageId: "prompt-svg-retry", data: { sessionId: "session-1", text: "describe the drawing" },
      });
      const first = messenger.requestCalls.find(call => call.type === "prompt")!;
      const params = first.params as { userMessageId: string; attachments: unknown[] };
      expect(params.attachments).toEqual([expect.objectContaining({
        blobSha: createHash("sha256").update(original).digest("hex"), providerSha,
      })]);
      await provider.dispatchTestIntent({
        type: "retryUserMessage", messageId: "retry-svg", data: { sessionId: "session-1", messageId: params.userMessageId },
      });
      const requests = messenger.requestCalls.filter(call => call.type === "prompt");
      expect(requests).toHaveLength(2);
      expect(requests[1].params).toMatchObject({ userMessageId: params.userMessageId, attachments: params.attachments });
    } finally {
      provider.dispose();
    }
  });

  it.each(["state", "session"] as const)("does not replay pending appendText after an immediate %s snapshot", async (kind) => {
    vi.useFakeTimers();
    const { postedFrames, provider, internals } = await prepareBroadcastProvider();
    try {
      await stream(internals, "s1", "hello");
      await internals.stateBroadcaster.forceFlush();
      postedFrames.length = 0;
      await internals.postState();
      await stream(internals, "s1", " world");
      if (kind === "state") await internals.postState();
      else await internals.postSessionView("s1");
      await internals.stateBroadcaster.forceFlush();
      expect(replayFrames(postedFrames).sessionViews.s1.timeline.find(item => item.type === "message")?.text).toBe("hello world");
    } finally {
      provider.dispose();
      vi.useRealTimers();
    }
  });

  it("captures every session snapshot before awaiting another session's plan metadata", async () => {
    vi.useFakeTimers();
    const { postedFrames, provider, internals } = await prepareBroadcastProvider();
    const barrier = deferred<void>();
    const started = deferred<void>();
    const original = internals.enrichPlanSession.bind(internals);
    let spy: ReturnType<typeof vi.spyOn> | undefined;
    try {
      await stream(internals, "s1", "one");
      await stream(internals, "s2", "two");
      await internals.stateBroadcaster.forceFlush();
      postedFrames.length = 0;
      await internals.postState();
      spy = vi.spyOn(internals, "enrichPlanSession").mockImplementation(async view => {
        if (view.sessionId === "s1") { started.resolve(); await barrier.promise; }
        return original(view);
      });
      internals.stateBroadcaster.markSession("s1");
      internals.stateBroadcaster.markSession("s2");
      const pending = internals.stateBroadcaster.forceFlush();
      await started.promise;
      await stream(internals, "s2", " +");
      barrier.resolve();
      await pending;
      await internals.stateBroadcaster.forceFlush();
      expect(replayFrames(postedFrames).sessionViews.s2.timeline.find(item => item.type === "message")?.text).toBe("two +");
    } finally {
      barrier.resolve();
      spy?.mockRestore();
      provider.dispose();
      vi.useRealTimers();
    }
  });

  it("projects durable pins without changing last-active or calling the backend", async () => {
    const values = new Map<string, unknown>();
    const storage = {
      get: <T>(key: string, fallback?: T): T => (values.has(key) ? values.get(key) : fallback) as T,
      update: vi.fn(async (key: string, value: unknown) => { values.set(key, value); }),
    };
    const { provider, messenger } = buildProvider({ sessionPinStorage: storage });
    try {
      await provider.dispatchTestIntent({ messageId: "ready-pin", type: "ready" });
      const before = provider.currentState();
      const id = before.sessions[0].sessionId;
      const requests = messenger.requestCalls.length;
      await provider.dispatchTestIntent({ messageId: "pin", type: "setSessionPinned", data: { sessionId: id, pinned: true } });
      const after = provider.currentState();
      expect(after.sessions.find(s => s.sessionId === id)?.isPinned).toBe(true);
      expect(after.activeSessionId).toBe(before.activeSessionId);
      expect(after.sessions.map(s => [s.sessionId, s.isCurrent, s.updatedAt])).toEqual(before.sessions.map(s => [s.sessionId, s.isCurrent, s.updatedAt]));
      expect(messenger.requestCalls).toHaveLength(requests);
      storage.update.mockRejectedValueOnce(new Error("memento failure"));
      await provider.dispatchTestIntent({ messageId: "unpin", type: "setSessionPinned", data: { sessionId: id, pinned: false } });
      expect(provider.currentState().sessions.find(s => s.sessionId === id)?.isPinned).toBe(true);
    } finally { provider.dispose(); }
  });

  it("hydrates history during bootstrap and carries attachments through prompt requests", async () => {
    const { messenger, provider } = buildProvider();
    __testing.registerFile("/workspace/diagram.png", "png-bytes");
    __testing.setOpenDialogHandler(() => [vscode.Uri.file("/workspace/diagram.png")]);

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });

    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ kind: "user", text: "restored prompt", type: "message" }),
        expect.objectContaining({ kind: "assistant", text: "restored answer", type: "message" }),
      ]),
    );

    await provider.dispatchTestIntent({
      messageId: "pick-1",
      type: "pickContext",
    });
    expect(provider.currentState().sessionViews["session-1"]?.pendingAttachments[0]).toMatchObject({
      // A hash and two URLs. The bytes went to the backend once, at pick time, and the
      // host holds nothing but this reference from here on.
      blobSha: PNG_SHA,
      // The file picker never passes through a webview, so nothing has produced a
      // thumbnail for this image yet. It must stay marked as such: the strip draws a
      // placeholder rather than the 4000x3000 original.
      hasThumb: false,
      kind: "image",
      label: "diagram.png",
      mimeType: "image/png",
    });

    // The webview notices the gap and fills it. Once the thumbnail lands, the attachment
    // flips over to it — otherwise a picked image would show a placeholder forever.
    await provider.dispatchTestIntent({
      data: {
        blobSha: PNG_SHA,
        sessionId: "session-1",
        thumbBase64: Buffer.from("thumb-bytes").toString("base64"),
      },
      messageId: "thumb-1",
      type: "cacheAttachmentThumbnail",
    });
    expect(
      provider.currentState().sessionViews["session-1"]?.pendingAttachments[0],
    ).toMatchObject({ blobSha: PNG_SHA, hasThumb: true });
    expect(
      messenger.requestCalls.filter(
        (call) => call.type === "cache_attachment_thumbnail",
      ),
    ).toHaveLength(1);

    await provider.dispatchTestIntent({
      data: {
        sessionId: "session-1",
        text: "send with attachment",
      },
      messageId: "prompt-1",
      type: "prompt",
    });

    const promptRequest = messenger.requestCalls.find((call) => call.type === "prompt");
    expect(promptRequest).toEqual(
      expect.objectContaining({
        params: expect.objectContaining({
          // Sending carries the hash the backend already has. This is the whole
          // write-amplification fix in one assertion: the bytes crossed the boundary
          // once, at pick time, and the send is a few dozen bytes no matter how large
          // the image is.
          attachments: [
            expect.objectContaining({
              blobSha: PNG_SHA,
              filename: "diagram.png",
              kind: "image",
              mimeType: "image/png",
            }),
          ],
          userMessageId: expect.any(String),
        }),
        sessionId: "session-1",
        text: "send with attachment",
        type: "prompt",
      }),
    );
    expect(JSON.stringify(promptRequest)).not.toContain(
      Buffer.from("png-bytes", "utf8").toString("base64"),
    );
    const userMessageId = (promptRequest?.params as { userMessageId?: string } | undefined)?.userMessageId;
    const sentUserMessage = provider.currentState().sessionViews["session-1"]?.timeline.find(
      (item) => item.type === "message" && item.id === userMessageId,
    );
    expect(sentUserMessage).toMatchObject({
      id: userMessageId,
      kind: "user",
      submitKind: "prompt",
      text: "send with attachment",
      type: "message",
    });
    expect(sentUserMessage).not.toHaveProperty("deliveryError");
    expect(sentUserMessage).not.toHaveProperty("deliveryState");
    expect(sentUserMessage).not.toHaveProperty("retryable");
    expect(provider.currentState().sessionViews["session-1"]?.pendingAttachments).toHaveLength(0);

    provider.dispose();
  });

  it("keeps a newer edit when the earlier prompt is acknowledged", async () => {
    const response = deferred<Record<string, unknown>>();
    const { messenger, provider } = buildProvider({
      requestImpl: async (command) => {
        if (command.type === "prompt") return response.promise;
        return { success: true };
      },
    });
    await provider.dispatchTestIntent({ messageId: "ready-draft-retirement", type: "ready" });
    await provider.dispatchTestIntent({
      data: { segments: [], sessionId: "session-1", text: "first prompt" },
      messageId: "draft-before-prompt",
      type: "syncComposerDraft",
    });

    const sending = provider.dispatchTestIntent({
      data: { sessionId: "session-1", text: "first prompt" },
      messageId: "prompt-before-new-edit",
      type: "prompt",
    });
    await vi.waitFor(() => expect(messenger.requestCalls.some((call) => call.type === "prompt")).toBe(true));
    await provider.dispatchTestIntent({
      data: { segments: [], sessionId: "session-1", text: "newer draft" },
      messageId: "draft-after-prompt",
      type: "syncComposerDraft",
    });
    response.resolve({ success: true });
    await sending;

    expect(provider.currentState().sessionViews["session-1"]?.composerDraft).toMatchObject({
      text: "newer draft",
    });
    provider.dispose();
  });

  it("keeps an edit that returns to the same text while a prompt is pending", async () => {
    const response = deferred<Record<string, unknown>>();
    const { messenger, provider } = buildProvider({
      requestImpl: async (command) =>
        command.type === "prompt" ? response.promise : { success: true },
    });
    await provider.dispatchTestIntent({ messageId: "ready-same-text", type: "ready" });
    await provider.dispatchTestIntent({
      data: { segments: [], sessionId: "session-1", text: "same text" },
      messageId: "draft-before-same-text-prompt",
      type: "syncComposerDraft",
    });
    const sending = provider.dispatchTestIntent({
      data: { sessionId: "session-1", text: "same text" },
      messageId: "same-text-prompt",
      type: "prompt",
    });
    await vi.waitFor(() => expect(messenger.requestCalls.some((call) => call.type === "prompt")).toBe(true));
    await provider.dispatchTestIntent({
      data: { segments: [], sessionId: "session-1", text: "temporary text" },
      messageId: "draft-temporary-text",
      type: "syncComposerDraft",
    });
    await provider.dispatchTestIntent({
      data: { segments: [], sessionId: "session-1", text: "same text" },
      messageId: "draft-returned-to-same-text",
      type: "syncComposerDraft",
    });
    response.resolve({ success: true });
    await sending;

    expect(provider.currentState().sessionViews["session-1"]?.composerDraft).toMatchObject({
      text: "same text",
    });
    provider.dispose();
  });

  it("does not clear a newer composer draft after a successful history retry", async () => {
    const response = deferred<Record<string, unknown>>();
    const { messenger, provider } = buildProvider({
      requestImpl: async (command) =>
        command.type === "prompt" ? response.promise : { success: true },
    });
    await provider.dispatchTestIntent({ messageId: "ready-retry-preserves-draft", type: "ready" });
    await provider.dispatchTestIntent({
      data: { segments: [], sessionId: "session-1", text: "new draft beside retry" },
      messageId: "draft-beside-retry",
      type: "syncComposerDraft",
    });
    const internals = provider as unknown as {
      sendUserMessage(
        sessionId: string,
        kind: "prompt",
        text: string,
        segments: [],
        options: { attachments: []; messageId: string; retrying: true },
      ): Promise<void>;
    };
    const retrying = internals.sendUserMessage(
      "session-1",
      "prompt",
      "old failed prompt",
      [],
      { attachments: [], messageId: "retrying-user-message", retrying: true },
    );
    await vi.waitFor(() => expect(messenger.requestCalls.some((call) => call.type === "prompt")).toBe(true));
    response.resolve({ success: true });
    await retrying;

    expect(provider.currentState().sessionViews["session-1"]?.composerDraft).toMatchObject({
      text: "new draft beside retry",
    });
    provider.dispose();
  });

  it("keeps the submitted draft after a failed prompt", async () => {
    const { provider } = buildProvider({
      requestImpl: async (command) =>
        command.type === "prompt" ? { error: "offline", success: false } : { success: true },
    });
    await provider.dispatchTestIntent({ messageId: "ready-failed-draft", type: "ready" });
    await provider.dispatchTestIntent({
      data: { segments: [], sessionId: "session-1", text: "retry this" },
      messageId: "draft-before-failure",
      type: "syncComposerDraft",
    });
    await provider.dispatchTestIntent({
      data: { sessionId: "session-1", text: "retry this" },
      messageId: "failed-prompt",
      type: "prompt",
    });

    expect(provider.currentState().sessionViews["session-1"]?.composerDraft).toMatchObject({
      text: "retry this",
    });
    provider.dispose();
  });

  it("routes separate file and folder picks into the existing attachment and reference channels", async () => {
    const { provider } = buildProvider();
    __testing.registerFile("/workspace/diagram.png", "png-bytes");
    __testing.registerFile("/workspace/src/app.ts", "export const answer = 42;\n");
    __testing.registerDirectory("/workspace/src/folder");
    __testing.registerFile("/outside/log.txt", "outside-log");
    const openDialog = vi.fn((options: unknown) => {
      const { canSelectFiles, canSelectFolders, canSelectMany } = options as vscode.OpenDialogOptions;
      expect(canSelectFiles).not.toBe(canSelectFolders);
      expect(canSelectMany).toBe(true);
      return canSelectFolders ? [vscode.Uri.file("/workspace/src/folder")] : [
        vscode.Uri.file("/workspace/diagram.png"),
        vscode.Uri.file("/workspace/src/app.ts"),
        vscode.Uri.file("/outside/log.txt"),
      ];
    });
    __testing.setOpenDialogHandler(openDialog);

    await provider.dispatchTestIntent({
      messageId: "ready-pick-context",
      type: "ready",
    });

    await provider.dispatchTestIntent({
      messageId: "pick-context-1",
      type: "pickContext",
    });
    __testing.setQuickPickHandler(items => items[1]);
    await provider.dispatchTestIntent({ messageId: "pick-folders-1", type: "pickContext" });
    expect(openDialog.mock.calls.map(([options]) => (options as vscode.OpenDialogOptions).canSelectFiles)).toEqual([true, false]);


    expect(
      provider.currentState().sessionViews["session-1"]?.composerDraft?.segments,
    ).toMatchObject([
      {
        kind: "file",
        label: "app.ts",
        path: "/workspace/src/app.ts",
        type: "reference",
        occurrenceId: expect.any(String),
      },
      {
        kind: "file",
        label: "log.txt",
        path: "/outside/log.txt",
        type: "reference",
      },
      {
        kind: "file",
        label: "folder/",
        path: "/workspace/src/folder/",
        type: "reference",
      },
    ]);
    expect(provider.currentState().sessionViews["session-1"]?.pendingAttachments).toEqual([
      expect.objectContaining({
        blobSha: PNG_SHA,
        bytes: "png-bytes".length,
        filename: "diagram.png",
        kind: "image",
        label: "diagram.png",
        mimeType: "image/png",
        path: "/workspace/diagram.png",
      }),
    ]);
    // The contract this replaced an assertion on inline base64 with: the snapshot the
    // webview receives must contain no image bytes anywhere.
    expect(
      JSON.stringify(provider.currentState().sessionViews["session-1"]?.pendingAttachments),
    ).not.toContain(Buffer.from("png-bytes", "utf8").toString("base64"));

    const attachmentId = provider.currentState().sessionViews["session-1"]?.pendingAttachments[0]?.id;
    expect(attachmentId).toBeTruthy();

    await provider.dispatchTestIntent({
      data: {
        attachmentId: attachmentId ?? "missing-attachment-id",
        sessionId: "session-1",
      },
      messageId: "remove-picked-attachment",
      type: "removeAttachment",
    });

    expect(provider.currentState().sessionViews["session-1"]?.pendingAttachments).toEqual([]);
    provider.dispose();
  });

  it.each(["type", "dialog", "error"])("settles picker work and preserves the draft on %s cancellation/failure", async (stage) => {
    const { provider } = buildProvider();
    const postEvent = vi.spyOn(provider as unknown as { postEvent(content: Record<string, unknown>): Promise<void> }, "postEvent").mockResolvedValue(undefined);
    await provider.dispatchTestIntent({ type: "syncComposerDraft", messageId: "existing-draft", data: { sessionId: "session-1", text: "keep me", segments: [{ type: "text", text: "keep me" }] } });
    const before = provider.currentState().sessionViews["session-1"]?.composerDraft;
    if (stage === "type") __testing.setQuickPickHandler(() => undefined);
    const openDialog = vi.fn(() => {
      if (stage === "error") throw new Error("picker unavailable");
      return undefined;
    });
    __testing.setOpenDialogHandler(openDialog);
    await provider.dispatchTestIntent({ type: "pickContext", messageId: "cancel-pick", data: { sessionId: "session-1", operationId: "pick-work" } });
    expect(openDialog).toHaveBeenCalledTimes(stage === "type" ? 0 : 1);
    expect(provider.currentState().sessionViews["session-1"]?.composerDraft).toEqual(before);
    expect(postEvent).toHaveBeenCalledWith(expect.objectContaining({ type: "composerWorkResult", operationId: "pick-work", sessionId: "session-1", success: stage !== "error" }));
    provider.dispose();
  });

  it("passes ordered message segments through prompt requests and optimistic history", async () => {
    const { messenger, provider } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-segments",
      type: "ready",
    });

    const segments = [
      { text: "Inspect ", type: "text" as const },
      {
        kind: "selection" as const,
        label: "app.ts:3-5",
        lineEnd: 5,
        lineStart: 3,
        path: "app.ts",
        text: "const answer = 42;",
        type: "reference" as const,
      },
      { text: " carefully", type: "text" as const },
    ];

    await provider.dispatchTestIntent({
      data: {
        segments,
        sessionId: "session-1",
        text: "Inspect app.ts:3-5 carefully",
      },
      messageId: "prompt-segments",
      type: "prompt",
    });

    const promptRequest = messenger.requestCalls.find((call) => call.type === "prompt");
    expect(promptRequest).toEqual(
      expect.objectContaining({
        params: expect.objectContaining({
          segments,
        }),
        sessionId: "session-1",
        text: "Inspect app.ts:3-5 carefully",
      }),
    );

    const userMessageId = (promptRequest?.params as { userMessageId?: string } | undefined)?.userMessageId;
    expect(
      provider.currentState().sessionViews["session-1"]?.timeline.find(
        (item) => item.type === "message" && item.id === userMessageId,
      ),
    ).toMatchObject({
      id: userMessageId,
      kind: "user",
      segments,
      submitKind: "prompt",
      text: "Inspect app.ts:3-5 carefully",
      type: "message",
    });

    provider.dispose();
  });

  it("shapes multi-root @ search references like dropped file references and preserves their targets in prompt segments", async () => {
    const { messenger, provider } = buildProvider();
    (vscode.workspace as unknown as { workspaceFolders: Array<{ uri: vscode.Uri; name: string }> }).workspaceFolders = [
      { uri: vscode.Uri.file("/workspace"), name: "Remote" },
      { uri: vscode.Uri.file("/webrtc-sdk"), name: "WebRTC" },
    ];
    const target = "/webrtc-sdk/src/app.ts";
    __testing.registerFile("/workspace/src/app.ts", "ONLY_A");
    __testing.registerFile(target, "ONLY_B");

    const postEventSpy = vi
      .spyOn(provider as unknown as { postEvent(content: Record<string, unknown>): Promise<void> }, "postEvent")
      .mockResolvedValue(undefined);

    await provider.dispatchTestIntent({
      data: {
        query: "app",
        requestId: "req-at-1",
        sessionId: "session-1",
      },
      messageId: "search-at-1",
      type: "searchContext",
    });

    const searchEvent = postEventSpy.mock.calls
      .map(([content]) => content)
      .find((content) => content.type === "contextSearchResult");
    const matches = (searchEvent as {
      matches: Array<{ reference: Record<string, unknown> }>;
    }).matches;
    expect(matches.map((match) => match.reference.path).sort()).toEqual([target, "/workspace/src/app.ts"].sort());
    const searchReference = matches.find((match) => match.reference.path === target)?.reference;
    expect(searchReference).toMatchObject({ path: target, label: "app.ts" });

    await provider.dispatchTestIntent({
      data: {
        sessionId: "session-1",
        uris: [vscode.Uri.file(target).toString()],
      },
      messageId: "drop-shape-1",
      type: "resolveDrop",
    });

    const droppedReference = provider.currentState()
      .sessionViews["session-1"]
      ?.composerDraft
      ?.segments
      .find((segment) => segment.type === "reference");
    const { occurrenceId: _occurrence, ...droppedMetadata } = droppedReference!;
    expect(searchReference).toEqual(droppedMetadata);

    const segments = [
      { text: "Inspect ", type: "text" as const },
      searchReference as {
        kind: "file";
        label: string;
        path: string;
        type: "reference";
      },
      { text: " now", type: "text" as const },
    ];

    await provider.dispatchTestIntent({
      data: {
        segments,
        sessionId: "session-1",
        text: "Inspect app.ts now",
      },
      messageId: "prompt-at-shape",
      type: "prompt",
    });

    expect(messenger.requestCalls.find((call) => call.type === "prompt")).toEqual(
      expect.objectContaining({
        params: expect.objectContaining({
          segments,
        }),
      }),
    );

    postEventSpy.mockRestore();
    provider.dispose();
  });

  it("routes dropped uris into matching reference and attachment channels", async () => {
    const { provider } = buildProvider();
    __testing.registerFile("/workspace/src/app.ts", "export const answer = 42;\n");
    __testing.registerFile("/workspace/assets/mockup.png", "png-bytes");
    __testing.registerDirectory("/workspace/src/folder");

    await provider.dispatchTestIntent({
      messageId: "ready-drop",
      type: "ready",
    });

    await provider.dispatchTestIntent({
      data: {
        sessionId: "session-1",
        uris: [
          vscode.Uri.file("/workspace/src/app.ts").toString(),
          vscode.Uri.file("/workspace/assets/mockup.png").toString(),
          vscode.Uri.file("/workspace/src/folder").toString(),
        ],
      },
      messageId: "drop-1",
      type: "resolveDrop",
    });

    expect(
      provider.currentState().sessionViews["session-1"]?.composerDraft?.segments,
    ).toMatchObject([
      {
        kind: "file",
        label: "app.ts",
        path: "/workspace/src/app.ts",
        type: "reference",
        occurrenceId: expect.any(String),
      },
      {
        kind: "file",
        label: "folder/",
        path: "/workspace/src/folder/",
        type: "reference",
      },
    ]);
    expect(provider.currentState().sessionViews["session-1"]?.pendingAttachments).toEqual([
      expect.objectContaining({
        blobSha: PNG_SHA,
        filename: "mockup.png",
        kind: "image",
        label: "mockup.png",
        mimeType: "image/png",
        path: "/workspace/assets/mockup.png",
      }),
    ]);

    provider.dispose();
  });

  it("keeps sourcePath on clipboard-ingested PDFs in pending and optimistic history without leaking it to serve", async () => {
    const { messenger, provider } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-pdf-source-path",
      type: "ready",
    });

    await provider.dispatchTestIntent({
      data: {
        files: [
          {
            dataBase64: Buffer.from("%PDF-1.7\nAcceptance PDF\n", "utf8").toString("base64"),
            filename: "brief.pdf",
            mimeType: "application/pdf",
            sourcePath: "/workspace/docs/brief.pdf",
          },
        ],
        sessionId: "session-1",
      },
      messageId: "attach-pdf-source-path",
      type: "attachFiles",
    });

    expect(provider.currentState().sessionViews["session-1"]?.pendingAttachments).toEqual([
      expect.objectContaining({
        filename: "brief.pdf",
        kind: "file",
        mimeType: "application/pdf",
        path: "/workspace/docs/brief.pdf",
      }),
    ]);

    await provider.dispatchTestIntent({
      data: {
        sessionId: "session-1",
        text: "Read this PDF",
      },
      messageId: "prompt-pdf-source-path",
      type: "prompt",
    });

    const promptRequest = messenger.requestCalls.find((call) => call.type === "prompt") as
      | undefined
      | { params?: { attachments?: Array<Record<string, unknown>> } };
    expect(promptRequest?.params?.attachments?.[0]).toEqual(
      expect.objectContaining({
        filename: "brief.pdf",
        kind: "file",
        mimeType: "application/pdf",
      }),
    );
    expect(promptRequest?.params?.attachments?.[0]).not.toHaveProperty("sourcePath");

    const sentUserMessage = provider.currentState().sessionViews["session-1"]?.timeline.find(
      (item) => item.type === "message" && item.kind === "user" && item.text === "Read this PDF",
    );
    expect(sentUserMessage).toEqual(
      expect.objectContaining({
        attachments: [
          expect.objectContaining({
            filename: "brief.pdf",
            path: "/workspace/docs/brief.pdf",
          }),
        ],
      }),
    );

    provider.dispose();
  });

  it("opens model settings when the composer footer intent fires", async () => {
    const openSettings = vi.fn();
    const { provider } = buildProvider({
      listModelsPayload: { models: [] },
      openSettings,
    });

    await provider.dispatchTestIntent({
      messageId: "ready-open-model-settings",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: { route: "models" },
      messageId: "open-model-settings",
      type: "openSettings",
    });

    expect(openSettings).toHaveBeenCalledWith("models");
    provider.dispose();
  });

  it("refreshes the available model catalog after external model changes", async () => {
    const { messenger, provider } = buildProvider({
      listModelsPayload: {
        models: [{ id: "gpt-5.4", keyPresent: true }],
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-refresh-model-catalog",
      type: "ready",
    });
    expect(provider.currentState().availableModels).toEqual(["gpt-5.4"]);

    messenger.listModelsPayload = {
      models: [
        { id: "gpt-5.4", keyPresent: true },
        { id: "claude-opus-gateway", keyPresent: true },
        { id: "missing-key", keyPresent: false },
      ],
    };

    await provider.refreshModelCatalog();

    expect(provider.currentState().availableModels).toEqual([
      "gpt-5.4",
      "claude-opus-gateway",
    ]);
    provider.dispose();
  });

  it("never surfaces plaintext provider keys in webview state snapshots", async () => {
    const { provider } = buildProvider({
      listModelsPayload: {
        models: [
          {
            apiKey: "relay-secret",
            id: "claude-opus-gateway",
            keyPresent: true,
          },
        ],
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-no-plaintext-state",
      type: "ready",
    });

    const snapshot = JSON.stringify(provider.currentState());
    expect(snapshot).not.toContain("relay-secret");
    expect(provider.currentState().availableModels).toEqual(["claude-opus-gateway"]);
    provider.dispose();
  });

  it("refreshes the session list after a prompt so generated titles appear", async () => {
    let listSessionsCalls = 0;
    const { provider } = buildProvider({
      listSessionsImpl: async () => {
        listSessionsCalls += 1;
        return {
          activeSessionId: "session-1",
          scope: "disk",
          sessions: [
            {
              busy: false,
              isCurrent: true,
              sessionId: "session-1",
              title: listSessionsCalls >= 2 ? "Transcript cleanup plan" : undefined,
              updatedAt: Date.now(),
            },
          ],
        };
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-title-refresh",
      type: "ready",
    });
    const callsAfterReady = listSessionsCalls;

    await provider.dispatchTestIntent({
      data: {
        sessionId: "session-1",
        text: "Generate a better title",
      },
      messageId: "prompt-title-refresh",
      type: "prompt",
    });

    expect(listSessionsCalls).toBeGreaterThan(callsAfterReady);
    expect(provider.currentState().sessions[0]?.title).toBe("Transcript cleanup plan");
    provider.dispose();
  });

  it("keeps the user-selected session active when listSessions reports another running session", async () => {
    let listSessionsCalls = 0;
    const { messenger, provider } = buildProvider({
      listSessionsImpl: async () => {
        listSessionsCalls += 1;
        return {
          activeSessionId: listSessionsCalls >= 2 ? "session-2" : "session-1",
          scope: "disk",
          sessions: [
            {
              busy: false,
              isCurrent: listSessionsCalls < 2,
              sessionId: "session-1",
              title: "Session A",
              updatedAt: 1,
            },
            {
              busy: true,
              isCurrent: listSessionsCalls >= 2,
              sessionId: "session-2",
              title: "Session B",
              updatedAt: 2,
            },
          ],
        };
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-keep-active-session",
      type: "ready",
    });

    expect(provider.currentState().activeSessionId).toBe("session-1");

    await provider.dispatchTestIntent({
      data: {
        sessionId: "session-1",
        text: "stay on A",
      },
      messageId: "prompt-keep-active-session",
      type: "prompt",
    });

    expect(messenger.requestCalls).toContainEqual(
      expect.objectContaining({
        sessionId: "session-1",
        text: "stay on A",
        type: "prompt",
      }),
    );
    expect(provider.currentState().activeSessionId).toBe("session-1");
    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ kind: "user", text: "stay on A", type: "message" }),
      ]),
    );

    provider.dispose();
  });

  it("keeps rejected user bubbles inline and retries them with the same stable id", async () => {
    let requestCount = 0;
    const { messenger, provider } = buildProvider({
      requestImpl: async (command) => {
        requestCount += 1;
        return requestCount === 1
          ? {
              error: "busy",
              sessionId: String(command.sessionId ?? "session-1"),
              success: false,
              type: "response",
            }
          : {
              payload: { accepted: true },
              sessionId: String(command.sessionId ?? "session-1"),
              success: true,
              type: "response",
            };
      },
    });
    __testing.registerFile("/workspace/retry-image.png", "png-bytes");
    __testing.setOpenDialogHandler(() => [vscode.Uri.file("/workspace/retry-image.png")]);

    await provider.dispatchTestIntent({
      messageId: "ready-retry-user-message",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      messageId: "pick-retry-attachment",
      type: "pickContext",
    });
    await provider.dispatchTestIntent({
      data: {
        sessionId: "session-1",
        text: "retry me",
      },
      messageId: "prompt-retry-user-message",
      type: "prompt",
    });

    const failedSession = provider.currentState().sessionViews["session-1"];
    const failedUserMessage = failedSession?.timeline.find(
      (item) => item.type === "message" && item.kind === "user" && item.text === "retry me",
    );
    expect(failedUserMessage).toMatchObject({
      deliveryError: "A previous request is still running. Wait for it to finish or stop the current task before retrying.",
      deliveryErrorDetail: "busy",
      deliveryState: "failed",
      retryable: true,
      submitKind: "prompt",
      text: "retry me",
      type: "message",
    });
    expect(
      (messenger.requestCalls.find((call) => call.type === "prompt")?.params as {
        attachments?: Array<{ blobSha?: string }>;
      }).attachments,
    ).toEqual([expect.objectContaining({ blobSha: PNG_SHA })]);
    expect(
      failedSession?.timeline.some((item) => item.type === "message" && item.kind === "error"),
    ).toBe(false);

    const firstPromptRequest = messenger.requestCalls.find((call) => call.type === "prompt");
    const firstUserMessageId = (
      firstPromptRequest?.params as { userMessageId?: string } | undefined
    )?.userMessageId;
    expect(failedUserMessage?.id).toBe(firstUserMessageId);

    await provider.dispatchTestIntent({
      data: {
        messageId: String(firstUserMessageId),
        sessionId: "session-1",
      },
      messageId: "retry-user-message",
      type: "retryUserMessage",
    });

    const retriedRequests = messenger.requestCalls.filter((call) => call.type === "prompt");
    expect(retriedRequests).toHaveLength(2);
    expect(
      (
        retriedRequests[1]?.params as { userMessageId?: string } | undefined
      )?.userMessageId,
    ).toBe(firstUserMessageId);
    expect(
      (retriedRequests[1]?.params as { attachments?: Array<{ blobSha?: string }> }).attachments,
    ).toEqual([expect.objectContaining({ blobSha: PNG_SHA })]);
    const retriedUserMessages =
      provider.currentState().sessionViews["session-1"]?.timeline.filter(
        (item) => item.type === "message" && item.kind === "user" && item.text === "retry me",
      ) ?? [];
    expect(retriedUserMessages).toHaveLength(1);
    expect(retriedUserMessages[0]).toMatchObject({
      id: firstUserMessageId,
      kind: "user",
      submitKind: "prompt",
      text: "retry me",
      type: "message",
    });
    expect(retriedUserMessages[0]).not.toHaveProperty("deliveryError");
    expect(retriedUserMessages[0]).not.toHaveProperty("deliveryState");
    expect(retriedUserMessages[0]).not.toHaveProperty("retryable");
  });

  it("retains the abandoned chapter alongside the fresh Retry chapter", async () => {
    const historyMessages: unknown[] = [
      {
        id: "user-1",
        message: {
          content: [
            { text: "retry this image", type: "text" },
            {
              blobSha: PNG_SHA,
              filename: "retry-image.png",
              mimeType: "image/png",
              type: "input_image",
            },
          ],
          role: "user",
          superseded: true,
          turn_failed: true,
        },
        type: "message",
      },
      { event: "auto_retry_start", id: "retry-start-1", type: "custom" },
      { event: "auto_retry_end", id: "retry-end-1", type: "custom" },
      { detail: "network failed", id: "error-1", summary: "network failed", type: "error" },
    ];
    const { messenger, provider, retryCalls, resumeCalls } = buildProvider({
      getMessagesImpl: async () => ({
        hasMore: false,
        messages: historyMessages,
        nextCursor: null,
        sessionId: "session-1",
      }),
      retryImpl: async () => {
        historyMessages.push(
          {
            id: "user-2",
            message: {
              content: [
                { text: "retry this image", type: "text" },
                {
                  blobSha: PNG_SHA,
                  filename: "retry-image.png",
                  mimeType: "image/png",
                  type: "input_image",
                },
              ],
              role: "user",
            },
            type: "message",
          },
          {
            id: "assistant-2",
            message: { content: "recovered answer", role: "assistant" },
            type: "message",
          },
        );
      },
    });

    await provider.dispatchTestIntent({ messageId: "ready-error-retry", type: "ready" });
    await provider.dispatchTestIntent({
      data: { action: "retry", errorId: "error-1", sessionId: "session-1" },
      messageId: "recover-error-retry",
      type: "recoverErrorTurn",
    });

    expect(retryCalls).toEqual([{ messageId: "user-1", sessionId: "session-1" }]);
    expect(resumeCalls).toEqual([]);
    expect(messenger.requestCalls.filter((call) => call.type === "prompt")).toHaveLength(0);
    const users = provider.currentState().sessionViews["session-1"]?.timeline.filter(
      (item) => item.type === "message" && item.kind === "user" && item.text === "retry this image",
    ) ?? [];
    expect(users).toEqual([
      expect.objectContaining({
        abandoned: true,
        attachments: [expect.objectContaining({ blobSha: PNG_SHA })],
        id: "user-1",
      }),
      expect.objectContaining({
        attachments: [expect.objectContaining({ blobSha: PNG_SHA })],
        id: "user-2",
      }),
    ]);
    const recoveredError = provider.currentState().sessionViews["session-1"]?.timeline.find(
      (item) => item.type === "message" && item.id === "error-1",
    );
    expect(recoveredError).toMatchObject({ kind: "error" });
    expect(recoveredError).not.toHaveProperty("recoveryAction");
    expect(
      provider.currentState().sessionViews["session-1"]?.timeline.find(
        (item) => item.type === "message" && item.id === "assistant-2",
      ),
    ).toMatchObject({ kind: "assistant", text: "recovered answer" });
    provider.dispose();
  });

  it("offers Resume after hydration repairs a dangling tool call and continues", async () => {
    const historyMessages: unknown[] = [
      {
        id: "user-1",
        message: { content: "inspect the project", role: "user" },
        type: "message",
      },
      {
        id: "assistant-1",
        message: {
          content: null,
          role: "assistant",
          tool_calls: [
            {
              function: { arguments: "{}", name: "read_file" },
              id: "read-1",
              type: "function",
            },
          ],
        },
        type: "message",
      },
      { detail: "connection dropped", id: "error-1", summary: "connection dropped", type: "error" },
      {
        id: "tool-1",
        message: { content: "[pending]", role: "tool", tool_call_id: "read-1" },
        type: "message",
      },
    ];
    const { provider, retryCalls, resumeCalls } = buildProvider({
      getMessagesImpl: async () => ({
        hasMore: false,
        messages: historyMessages,
        nextCursor: null,
        sessionId: "session-1",
      }),
      resumeImpl: async () => {
        historyMessages.push({
          id: "assistant-2",
          message: { content: "continued after the recovered tool result", role: "assistant" },
          type: "message",
        });
      },
    });

    await provider.dispatchTestIntent({ messageId: "ready-error-resume", type: "ready" });
    expect(
      provider.currentState().sessionViews["session-1"]?.timeline.find(
        (item) => item.type === "message" && item.id === "error-1",
      ),
    ).toMatchObject({ recoveryAction: "resume" });

    await provider.dispatchTestIntent({
      data: { action: "resume", errorId: "error-1", sessionId: "session-1" },
      messageId: "recover-error-resume",
      type: "recoverErrorTurn",
    });

    expect(provider.currentState().sessionViews["session-1"]?.timeline.filter(
      (item) => item.type === "message" && item.kind === "user",
    )).toEqual([expect.objectContaining({ id: "user-1", text: "inspect the project" })]);
    expect(resumeCalls).toEqual(["session-1"]);
    expect(retryCalls).toEqual([]);
    const recoveredError = provider.currentState().sessionViews["session-1"]?.timeline.find(
      (item) => item.type === "message" && item.id === "error-1",
    );
    expect(recoveredError).toMatchObject({ kind: "error" });
    expect(recoveredError).not.toHaveProperty("recoveryAction");
    expect(
      provider.currentState().sessionViews["session-1"]?.timeline.find(
        (item) => item.type === "message" && item.id === "assistant-2",
      ),
    ).toMatchObject({ kind: "assistant", text: "continued after the recovered tool result" });
    provider.dispose();
  });

  it("clears sending immediately for queued steering messages", async () => {
    const { messenger, provider } = buildProvider({
      requestImpl: async (command) => ({
        payload: { queued: true },
        sessionId: String(command.sessionId ?? "session-1"),
        success: true,
        type: "response",
      }),
      sessionState: {
        busy: true,
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-queued-steer",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: {
        sessionId: "session-1",
        text: "keep going",
      },
      messageId: "steer-queued-message",
      type: "steer",
    });

    const steerRequest = messenger.requestCalls.find((call) => call.type === "steer");
    const userMessageId = (steerRequest?.params as { userMessageId?: string } | undefined)?.userMessageId;
    const steerMessage = provider.currentState().sessionViews["session-1"]?.timeline.find(
      (item) => item.type === "message" && item.id === userMessageId,
    );
    expect(steerMessage).toMatchObject({
      id: userMessageId,
      kind: "user",
      submitKind: "steer",
      text: "keep going",
      type: "message",
    });
    expect(steerMessage).not.toHaveProperty("deliveryError");
    expect(steerMessage).not.toHaveProperty("deliveryState");
    expect(steerMessage).not.toHaveProperty("retryable");
  });

  it("prepends older history pages with cursor pagination", async () => {
    const { historyCalls, provider } = buildProvider({
      historyResponses: {
        __latest__: {
          hasMore: true,
          messages: [
            {
              id: "hist-user-2",
              message: { content: "second prompt", role: "user" },
              type: "message",
            },
            {
              id: "hist-assistant-2",
              message: { content: "second answer", role: "assistant" },
              type: "message",
            },
          ],
          nextCursor: "cursor-1",
          sessionId: "session-1",
        },
        "cursor-1": {
          hasMore: false,
          messages: [
            {
              id: "hist-user-1",
              message: { content: "first prompt", role: "user" },
              type: "message",
            },
            {
              id: "hist-assistant-1",
              message: { content: "first answer", role: "assistant" },
              type: "message",
            },
          ],
          nextCursor: null,
          sessionId: "session-1",
        },
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-history-pages",
      type: "ready",
    });

    expect(historyCalls[0]).toMatchObject({
      params: { limit: 80 },
      sessionId: "session-1",
    });
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      hasMoreHistory: true,
      historyLoading: false,
    });

    await provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "older-history-1",
      type: "loadOlderHistory",
    });

    expect(historyCalls[1]).toMatchObject({
      params: { cursor: "cursor-1", limit: 80 },
      sessionId: "session-1",
    });
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      hasMoreHistory: false,
      historyLoading: false,
    });
    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ kind: "user", text: "first prompt", type: "message" }),
        expect.objectContaining({ kind: "assistant", text: "first answer", type: "message" }),
        expect.objectContaining({ kind: "user", text: "second prompt", type: "message" }),
        expect.objectContaining({ kind: "assistant", text: "second answer", type: "message" }),
      ]),
    );
  });

  it("falls back to single-page history when the server omits cursor metadata", async () => {
    const { historyCalls, provider } = buildProvider({
      historyResponses: {
        __latest__: {
          messages: [
            {
              id: "hist-user-1",
              message: { content: "single prompt", role: "user" },
              type: "message",
            },
          ],
          sessionId: "session-1",
        },
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-old-server",
      type: "ready",
    });

    expect(historyCalls).toHaveLength(1);
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      hasMoreHistory: false,
      historyLoading: false,
    });
  });

  it("restores current state before deferred history resolves during bootstrap", async () => {
    const historyResponse = deferred<SessionHistoryPayload>();
    const { provider } = buildProvider({
      getMessagesImpl: async () => historyResponse.promise,
      getStateImpl: async (sessionId) => ({
        busy: false,
        contextRatio: 0.42,
        model: "gpt-5.4",
        activePlan: planFixture("executing"),
        agentMode: "chat",
        sessionId: sessionId ?? "session-1",
        thinkingLevel: "high",
      }),
    });

    const readyPromise = provider.dispatchTestIntent({
      messageId: "ready-state-first",
      type: "ready",
    });

    for (let i = 0; i < 20; i += 1) {
      if (provider.currentState().sessionViews["session-1"]) {
        break;
      }
      await new Promise((resolve) => setTimeout(resolve, 0));
    }

    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      contextRatio: 0.42,
      activePlan: {
        path: "/workspace/plans/plan-1.plan.md",
        planId: "plan-1",
        state: "executing",
      },
      agentMode: "chat",
    });
    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual([]);
    expect(
      provider.currentState().sessionViews["session-1"]?.timeline.some(
        (item) => item.type === "message" && item.kind === "user",
      ),
    ).toBe(false);

    historyResponse.resolve({
      messages: [
        {
          id: "hist-user-1",
          message: { content: "restored prompt", role: "user" },
          type: "message",
        },
      ],
      sessionId: "session-1",
    });
    await readyPromise;

    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ kind: "user", text: "restored prompt", type: "message" }),
      ]),
    );
  });

  it("guards against duplicate in-flight older-history requests", async () => {
    const olderResponse = deferred<SessionHistoryPayload>();
    const { historyCalls, provider } = buildProvider({
      getMessagesImpl: async (_sessionId, params) => {
        if (params?.cursor === "cursor-1") {
          return olderResponse.promise;
        }
        return {
          hasMore: true,
          messages: [
            {
              id: "hist-user-2",
              message: { content: "second prompt", role: "user" },
              type: "message",
            },
          ],
          nextCursor: "cursor-1",
          sessionId: "session-1",
        };
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-inflight-guard",
      type: "ready",
    });

    const first = provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "older-inflight-1",
      type: "loadOlderHistory",
    });
    const second = provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "older-inflight-2",
      type: "loadOlderHistory",
    });

    for (let i = 0; i < 4; i += 1) {
      await Promise.resolve();
    }

    expect(
      historyCalls.filter((call) => call.params?.cursor === "cursor-1"),
    ).toHaveLength(1);
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      historyLoading: true,
    });

    olderResponse.resolve({
      hasMore: false,
      messages: [
        {
          id: "hist-user-1",
          message: { content: "first prompt", role: "user" },
          type: "message",
        },
      ],
      nextCursor: null,
      sessionId: "session-1",
    });

    await Promise.all([first, second]);
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      hasMoreHistory: false,
      historyLoading: false,
    });
  });

  it("clears stale older-history loading when a newer history refresh wins", async () => {
    const olderResponse = deferred<SessionHistoryPayload>();
    const { provider } = buildProvider({
      getMessagesImpl: async (sessionId, params) => {
        if (params?.cursor === "cursor-1") {
          return olderResponse.promise;
        }
        if (sessionId === "session-2") {
          return {
            hasMore: false,
            messages: [
              {
                id: "hist-session-b-1",
                message: { content: "session B", role: "assistant" },
                type: "message",
              },
            ],
            nextCursor: null,
            sessionId: "session-2",
          };
        }
        return {
          hasMore: true,
          messages: [
            {
              id: "hist-user-2",
              message: { content: "second prompt", role: "user" },
              type: "message",
            },
          ],
          nextCursor: "cursor-1",
          sessionId: "session-1",
        };
      },
      getStateImpl: async (sessionId) => ({
        busy: false,
        contextRatio: null,
        interrupted: false,
        model: "gpt-5.4",
        activePlan: null,
        agentMode: "chat",
        sessionId: sessionId ?? "session-1",
        thinkingLevel: "high",
      }),
      listSessionsImpl: async () => ({
        activeSessionId: "session-1",
        scope: "disk" as const,
        sessions: [
          { busy: false, isCurrent: true, sessionId: "session-1", updatedAt: 1 },
          { busy: false, isCurrent: false, sessionId: "session-2", updatedAt: 2 },
        ],
      }),
    });

    await provider.dispatchTestIntent({
      messageId: "ready-stale-older-history",
      type: "ready",
    });

    const loadingOlder = provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "older-stale-history-1",
      type: "loadOlderHistory",
    });
    for (let i = 0; i < 4; i += 1) {
      await Promise.resolve();
    }

    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      historyLoading: true,
    });

    await provider.dispatchTestIntent({
      data: { sessionId: "session-2" },
      messageId: "switch-stale-older-to-b",
      type: "switchSession",
    });
    await provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "switch-stale-older-back-to-a",
      type: "switchSession",
    });

    olderResponse.resolve({
      hasMore: false,
      messages: [
        {
          id: "hist-user-1",
          message: { content: "older prompt", role: "user" },
          type: "message",
        },
      ],
      nextCursor: null,
      sessionId: "session-1",
    });
    await loadingOlder;

    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      historyLoading: false,
    });
  });

  it("replays historical plan notices without overwriting current plan state", async () => {
    const { provider } = buildProvider({
      historyResponses: {
        __latest__: {
          hasMore: true,
          messages: [],
          nextCursor: "cursor-plan",
          sessionId: "session-1",
        },
        "cursor-plan": {
          hasMore: false,
          messages: [
            {
              event: "plan.review",
              id: "review-1",
              plan_id: "plan-1",
              summary: "looks good",
              type: "custom",
            },
          ],
          nextCursor: null,
          sessionId: "session-1",
        },
      },
      sessionState: {
        activePlan: planFixture("executing"),
        agentMode: "chat",
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-plan-replay",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "older-plan-replay",
      type: "loadOlderHistory",
    });

    const session = provider.currentState().sessionViews["session-1"];
    expect(session).toMatchObject({
      activePlan: { planId: "plan-1", state: "executing" },
      agentMode: "chat",
    });
    expect(session?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          kind: "notice",
          text: "Tomcat plan review: looks good",
          type: "message",
        }),
      ]),
    );
  });

  it("preserves live events that arrive while older history is still loading", async () => {
    const olderResponse = deferred<SessionHistoryPayload>();
    const { messenger, provider } = buildProvider({
      getMessagesImpl: async (_sessionId, params) => {
        if (params?.cursor === "cursor-live") {
          return olderResponse.promise;
        }
        return {
          hasMore: true,
          messages: [
            {
              id: "hist-user-2",
              message: { content: "second prompt", role: "user" },
              type: "message",
            },
          ],
          nextCursor: "cursor-live",
          sessionId: "session-1",
        };
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-live-paginate",
      type: "ready",
    });

    const loadingOlder = provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "older-live-paginate",
      type: "loadOlderHistory",
    });
    for (let i = 0; i < 4; i += 1) {
      await Promise.resolve();
    }

    messenger.emit({
      assistantMessageId: "live-assistant-1",
      assistantMessageEvent: { delta: "live answer", kind: "content_delta" },
      message: {},
      sessionId: "session-1",
      type: "message_update",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ kind: "assistant", text: "live answer", type: "message" }),
      ]),
    );

    olderResponse.resolve({
      hasMore: false,
      messages: [
        {
          id: "hist-user-1",
          message: { content: "first prompt", role: "user" },
          type: "message",
        },
      ],
      nextCursor: null,
      sessionId: "session-1",
    });
    await loadingOlder;

    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ kind: "assistant", text: "live answer", type: "message" }),
        expect.objectContaining({ kind: "user", text: "first prompt", type: "message" }),
        expect.objectContaining({ kind: "user", text: "second prompt", type: "message" }),
      ]),
    );
  });

  it("drops stale latest-history responses when a newer refresh wins after switching away and back", async () => {
    const firstSessionAResponse = deferred<SessionHistoryPayload>();
    const secondSessionAResponse = deferred<SessionHistoryPayload>();
    let sessionALatestCalls = 0;

    const { historyCalls, provider } = buildProvider({
      getMessagesImpl: async (sessionId, params) => {
        if (params?.cursor) {
          throw new Error("unexpected older-history request");
        }
        if (sessionId === "session-1") {
          sessionALatestCalls += 1;
          return sessionALatestCalls === 1
            ? firstSessionAResponse.promise
            : secondSessionAResponse.promise;
        }
        return {
          hasMore: false,
          messages: [
            {
              id: "hist-session-b-1",
              message: { content: "session B ready", role: "assistant" },
              type: "message",
            },
          ],
          nextCursor: null,
          sessionId: "session-2",
        };
      },
      getStateImpl: async (sessionId) => ({
        busy: false,
        contextRatio: null,
        interrupted: false,
        model: "gpt-5.4",
        activePlan: null,
        agentMode: "chat",
        sessionId: sessionId ?? "session-1",
        thinkingLevel: "high",
      }),
      listSessionsImpl: async () => ({
        activeSessionId: "session-1",
        scope: "disk" as const,
        sessions: [
          { busy: false, isCurrent: true, sessionId: "session-1", updatedAt: 1 },
          { busy: false, isCurrent: false, sessionId: "session-2", updatedAt: 2 },
        ],
      }),
    });

    const readyPromise = provider.dispatchTestIntent({
      messageId: "ready-stale-latest-history",
      type: "ready",
    });

    for (let i = 0; i < 20; i += 1) {
      if (provider.currentState().sessions.length >= 2) {
        break;
      }
      await new Promise((resolve) => setTimeout(resolve, 0));
    }

    await provider.dispatchTestIntent({
      data: { sessionId: "session-2" },
      messageId: "switch-stale-latest-to-b",
      type: "switchSession",
    });

    const switchBackPromise = provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "switch-stale-latest-back-to-a",
      type: "switchSession",
    });

    for (let i = 0; i < 20; i += 1) {
      if (historyCalls.filter((call) => call.sessionId === "session-1" && !call.params?.cursor).length >= 2) {
        break;
      }
      await new Promise((resolve) => setTimeout(resolve, 0));
    }

    firstSessionAResponse.resolve({
      hasMore: false,
      messages: [
        {
          id: "hist-session-a-stale",
          message: { content: "stale history should be dropped", role: "assistant" },
          type: "message",
        },
      ],
      nextCursor: null,
      sessionId: "session-1",
    });
    secondSessionAResponse.resolve({
      hasMore: false,
      messages: [
        {
          id: "hist-session-a-fresh",
          message: { content: "fresh history wins", role: "assistant" },
          type: "message",
        },
      ],
      nextCursor: null,
      sessionId: "session-1",
    });

    await Promise.all([readyPromise, switchBackPromise]);

    const timeline = provider.currentState().sessionViews["session-1"]?.timeline ?? [];
    expect(
      timeline.some(
        (item) =>
          item.type === "message" &&
          item.kind === "assistant" &&
          item.text === "stale history should be dropped",
      ),
    ).toBe(false);
    expect(
      timeline.some(
        (item) =>
          item.type === "message" &&
          item.kind === "assistant" &&
          item.text === "fresh history wins",
      ),
    ).toBe(true);
  });

  it.each([
    ["switchSession", "history"], ["switchSession", "checkpoints"],
    ["closeSession", "history"], ["closeSession", "checkpoints"],
  ] as const)("T-A1: %s keeps the incoming page when idle arrives during %s", async (route, phase) => {
    const a = "session-1", b = "session-2";
    const started = deferred<void>(), resume = deferred<void>();
    let fallback = false;
    async function pause(id: string | undefined, stage: string) {
      if (id === b && stage === phase) { started.resolve(); await resume.promise; }
    }
    const { provider } = buildProvider({
      listSessionsImpl: async () => ({ scope: "disk", activeSessionId: fallback ? b : a,
        sessions: [a, b].map(id => ({ sessionId: id, busy: false, isCurrent: id === (fallback ? b : a), updatedAt: 1 })) }),
      getMessagesImpl: async (id = a) => {
        await pause(id, "history");
        return { sessionId: id, messages: [{ type: "message", id: `row-${id}`, message: { role: "user", content: `latest-${id}` } }] };
      },
      listCheckpointsImpl: async (id = a) => { await pause(id, "checkpoints"); return { sessionId: id, checkpoints: [] }; },
    });
    try {
      await provider.dispatchTestIntent({ type: "ready", messageId: "ready" });
      fallback = route === "closeSession";
      const opening = provider.dispatchTestIntent({ type: route, messageId: "open-b", data: { sessionId: fallback ? a : b } });
      await started.promise;
      expect(provider.currentState().activeSessionId).toBe(a);
      await (provider as unknown as BroadcastInternals).handleServeEvent({ type: "agent_idle", sessionId: b, outcome: "completed" });
      resume.resolve();
      await opening;
      expect(provider.currentState().activeSessionId).toBe(b);
      expect(provider.currentState().sessionViews[b].timeline).toContainEqual(expect.objectContaining({ text: `latest-${b}` }));
    } finally { resume.resolve(); provider.dispose(); }
  });

  it("T-A2: a failed switch no longer protects background history from idle", async () => {
    const { provider, sessionRouter } = buildProvider();
    try {
      await provider.dispatchTestIntent({ type: "ready", messageId: "ready" });
      vi.spyOn(sessionRouter, "listSessions").mockRejectedValueOnce(new Error("list failed"));
      const b = "session-2";
      await expect(provider.dispatchTestIntent({ type: "switchSession", messageId: "switch", data: { sessionId: b } })).rejects.toThrow("list failed");
      expect(provider.currentState().activeSessionId).not.toBe(b);
      expect(provider.currentState().sessionViews[b].timeline.length).toBeGreaterThan(0);
      await (provider as unknown as BroadcastInternals).handleServeEvent({ type: "agent_idle", sessionId: b, outcome: "completed" });
      expect(provider.currentState().sessionViews[b].timeline).toEqual([]);
    } finally { provider.dispose(); }
  });

  it.each(["apply", "scroll", "new turn"] as const)("only resets the followed idle page while it is still current (%s)", async (race) => {
    const pending = deferred<SessionHistoryPayload>();
    const requested = deferred<void>();
    let reads = 0;
    const row = (id: string) => ({ id, type: "message", message: { role: "user", content: id } });
    const { provider } = buildProvider({ getMessagesImpl: async (sessionId) => {
      if (++reads === 1) return { sessionId, messages: [row("old")] };
      requested.resolve();
      return pending.promise;
    } });
    const id = "session-1";
    const tail = (following: boolean) => provider.dispatchTestIntent({ type: "transcriptTail", messageId: "tail", data: { sessionId: id, following } });
    const host = provider as unknown as { handleServeEvent(e: Record<string, unknown>): Promise<void> };
    await provider.dispatchTestIntent({ type: "ready", messageId: "ready" });
    await tail(false);
    await host.handleServeEvent({ type: "agent_idle", sessionId: id, outcome: "completed" });
    expect(reads).toBe(1);
    await tail(true);
    await host.handleServeEvent({ type: "agent_idle", sessionId: id, outcome: "completed" });
    await requested.promise;
    if (race === "scroll") await tail(false);
    if (race === "new turn") await host.handleServeEvent({ type: "agent_start", sessionId: id });
    pending.resolve({ sessionId: id, messages: [row("latest")] });
    await new Promise(resolve => setTimeout(resolve, 0));
    const texts = provider.currentState().sessionViews[id].timeline.flatMap(item => item.type === "message" ? [item.text] : []);
    expect(texts).toContain(race === "apply" ? "latest" : "old");
    expect(texts).not.toContain(race === "apply" ? "old" : "latest");
    provider.dispose();
  });

  it.each(["failed refresh", "concurrent refresh", "switch away/back"] as const)("T-B1/T-B2: releases only the invalidated page loader (%s)", async race => {
    const id = "session-1";
    const latest = { sessionId: id, messages: [], hasMore: true, nextCursor: "older" };
    const pending = [deferred<SessionHistoryPayload>(), deferred<SessionHistoryPayload>()];
    const requested = [deferred<void>(), deferred<void>()];
    const refreshing = deferred<void>(), failRefresh = deferred<void>();
    let pageIndex = 0, shouldFail = false;
    const { provider, postedFrames } = await prepareBroadcastProvider({ getMessagesImpl: async (sessionId = id, params) => {
      if (params?.cursor) {
        const i = pageIndex++;
        requested[i].resolve();
        return pending[i].promise;
      }
      if (shouldFail) { refreshing.resolve(); await failRefresh.promise; throw new Error("refresh failed"); }
      return { ...latest, sessionId };
    } });
    const load = () => provider.dispatchTestIntent({ type: "loadOlderHistory", messageId: "page", data: { sessionId: id } });
    const loading = () => replayFrames(postedFrames).sessionViews[id].historyLoading;
    try {
      const first = load();
      await requested[0].promise;
      expect(loading()).toBe(true);
      let failure: Promise<unknown> | undefined;
      if (race === "switch away/back") {
        for (const sessionId of ["session-2", id]) {
          await provider.dispatchTestIntent({ type: "switchSession", messageId: "switch", data: { sessionId } });
        }
      } else {
        shouldFail = true;
        const host = provider as unknown as { refreshSessionHistory(id: string, options: { strict: boolean }): Promise<void> };
        failure = expect(host.refreshSessionHistory(id, { strict: true })).rejects.toThrow("refresh failed");
        await refreshing.promise;
      }
      expect(loading()).toBe(false); // The renderer saw the reset without a successful latest page.
      if (race === "failed refresh") {
        failRefresh.resolve(); await failure;
        pending[0].resolve(latest); await first;
        expect(loading()).toBe(false);
      }
      const second = load();
      await requested[1].promise;
      if (race !== "failed refresh") {
        failRefresh.resolve(); await failure;
        pending[0].resolve(latest); await first;
      }
      expect(loading()).toBe(true);
      expect(provider.currentState().sessionViews[id].historyLoading).toBe(true);
      pending[1].resolve({ sessionId: id, messages: [], hasMore: false }); await second;
      expect(loading()).toBe(false);
    } finally { failRefresh.resolve(); for (const p of pending) p.resolve(latest); provider.dispose(); }
  });

  it("drops stale older-history pages after a newer session refresh rebuilds the view", async () => {
    const olderResponse = deferred<SessionHistoryPayload>();
    let sessionALatestCalls = 0;

    const { provider } = buildProvider({
      getMessagesImpl: async (sessionId, params) => {
        if (sessionId === "session-2") {
          return {
            hasMore: false,
            messages: [],
            nextCursor: null,
            sessionId: "session-2",
          };
        }
        if (params?.cursor === "cursor-1") {
          return olderResponse.promise;
        }
        sessionALatestCalls += 1;
        return sessionALatestCalls === 1
          ? {
              hasMore: true,
              messages: [
                {
                  id: "hist-session-a-latest-1",
                  message: { content: "latest page before switch", role: "user" },
                  type: "message",
                },
              ],
              nextCursor: "cursor-1",
              sessionId: "session-1",
            }
          : {
              hasMore: false,
              messages: [
                {
                  id: "hist-session-a-latest-2",
                  message: { content: "rebuilt after switch back", role: "user" },
                  type: "message",
                },
              ],
              nextCursor: null,
              sessionId: "session-1",
            };
      },
      getStateImpl: async (sessionId) => ({
        busy: false,
        contextRatio: null,
        interrupted: false,
        model: "gpt-5.4",
        activePlan: null,
        agentMode: "chat",
        sessionId: sessionId ?? "session-1",
        thinkingLevel: "high",
      }),
      listSessionsImpl: async () => ({
        activeSessionId: "session-1",
        scope: "disk" as const,
        sessions: [
          { busy: false, isCurrent: true, sessionId: "session-1", updatedAt: 1 },
          { busy: false, isCurrent: false, sessionId: "session-2", updatedAt: 2 },
        ],
      }),
    });

    await provider.dispatchTestIntent({
      messageId: "ready-stale-older-history",
      type: "ready",
    });

    const loadOlderPromise = provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "load-stale-older-history",
      type: "loadOlderHistory",
    });

    for (let i = 0; i < 4; i += 1) {
      await Promise.resolve();
    }

    await provider.dispatchTestIntent({
      data: { sessionId: "session-2" },
      messageId: "switch-stale-older-to-b",
      type: "switchSession",
    });
    await provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "switch-stale-older-back-to-a",
      type: "switchSession",
    });

    olderResponse.resolve({
      hasMore: false,
      messages: [
        {
          id: "hist-session-a-stale-older",
          message: { content: "stale older page", role: "user" },
          type: "message",
        },
      ],
      nextCursor: null,
      sessionId: "session-1",
    });
    await loadOlderPromise;

    const session = provider.currentState().sessionViews["session-1"];
    const timeline = session?.timeline ?? [];
    expect(session).toMatchObject({
      hasMoreHistory: false,
      historyLoading: false,
    });
    expect(
      timeline.some(
        (item) => item.type === "message" && item.kind === "user" && item.text === "stale older page",
      ),
    ).toBe(false);
    expect(
      timeline.some(
        (item) =>
          item.type === "message" &&
          item.kind === "user" &&
          item.text === "rebuilt after switch back",
      ),
    ).toBe(true);
  });

  it("drops latest-history payloads whose sessionId does not match the requested session", async () => {
    const { provider } = buildProvider({
      getMessagesImpl: async () => ({
        hasMore: false,
        messages: [
          {
            id: "wrong-session-history",
            message: { content: "should be ignored", role: "assistant" },
            type: "message",
          },
        ],
        nextCursor: null,
        sessionId: "session-2",
      }),
    });

    await provider.dispatchTestIntent({
      messageId: "ready-history-session-guard",
      type: "ready",
    });

    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual([]);
  });

  it("drops older-history payloads whose sessionId does not match the requested session", async () => {
    const { provider } = buildProvider({
      getMessagesImpl: async (_sessionId, params) => {
        if (params?.cursor === "cursor-1") {
          return {
            hasMore: false,
            messages: [
              {
                id: "wrong-older-history",
                message: { content: "should be ignored", role: "user" },
                type: "message",
              },
            ],
            nextCursor: null,
            sessionId: "session-2",
          };
        }
        return {
          hasMore: true,
          messages: [
            {
              id: "latest-history",
              message: { content: "latest history", role: "user" },
              type: "message",
            },
          ],
          nextCursor: "cursor-1",
          sessionId: "session-1",
        };
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-older-session-guard",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "load-older-session-guard",
      type: "loadOlderHistory",
    });

    const session = provider.currentState().sessionViews["session-1"];
    expect(session).toMatchObject({
      hasMoreHistory: true,
      historyLoading: false,
    });
    expect(
      session?.timeline.some(
        (item) => item.type === "message" && item.kind === "user" && item.text === "latest history",
      ),
    ).toBe(true);
    expect(
      session?.timeline.some(
        (item) =>
          item.type === "message" && item.kind === "user" && item.text === "should be ignored",
      ),
    ).toBe(false);
  });

  it("releases older pages on switch, keeps the live tail, and can still page back", async () => {
    const olderMessages = Array.from({ length: 5 }, (_, index) => ({
      id: `older-user-${index + 1}`,
      message: { content: `ghost prompt ${index + 1}`, role: "user" },
      type: "message" as const,
    }));
    const recentMessages = Array.from({ length: 80 }, (_, index) => ({
      id: `recent-${index + 1}`,
      message: {
        content: `recent message ${index + 1}`,
        role: index % 2 === 0 ? "user" : "assistant",
      },
      type: "message" as const,
    }));
    const { messenger, provider } = buildProvider({
      getMessagesImpl: async (sessionId, params) => {
        if (sessionId === "session-2") {
          return {
            hasMore: false,
            messages: [],
            nextCursor: null,
            sessionId: "session-2",
          };
        }
        if (params?.cursor === "cursor-older-a") {
          return {
            hasMore: false,
            messages: olderMessages,
            nextCursor: null,
            sessionId: "session-1",
          };
        }
        return {
          hasMore: true,
          messages: recentMessages,
          nextCursor: "cursor-older-a",
          sessionId: "session-1",
        };
      },
      getStateImpl: async (sessionId) => ({
        busy: sessionId === "session-1",
        contextRatio: null,
        interrupted: false,
        model: "gpt-5.4",
        activePlan: null,
        agentMode: "chat",
        sessionId: sessionId ?? "session-1",
        thinkingLevel: "high",
      }),
      listSessionsImpl: async () => ({
        activeSessionId: "session-1",
        scope: "disk" as const,
        sessions: [
          { busy: true, isCurrent: true, sessionId: "session-1", updatedAt: 1 },
          { busy: false, isCurrent: false, sessionId: "session-2", updatedAt: 2 },
        ],
      }),
    });

    await provider.dispatchTestIntent({
      messageId: "ready-busy-switch-back-order",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "load-busy-switch-back-order",
      type: "loadOlderHistory",
    });

    messenger.emit({
      assistantMessageId: "live-tail-a",
      assistantMessageEvent: {
        delta: "still streaming",
        kind: "content_delta",
      },
      message: {},
      sessionId: "session-1",
      type: "message_update",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    await provider.dispatchTestIntent({
      data: { sessionId: "session-2" },
      messageId: "switch-busy-order-to-b",
      type: "switchSession",
    });
    await provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "switch-busy-order-back-to-a",
      type: "switchSession",
    });

    const texts = (provider.currentState().sessionViews["session-1"]?.timeline ?? []).flatMap((item) =>
      item.type === "message" ? [item.text] : [],
    );
    expect(texts).not.toContain("ghost prompt 5");
    expect(texts.at(-1)).toBe("still streaming");
    await provider.dispatchTestIntent({ type: "loadOlderHistory", messageId: "older-again", data: { sessionId: "session-1" } });
    const restored = provider.currentState().sessionViews["session-1"].timeline.flatMap(item => item.type === "message" ? [item.text] : []);
    expect(restored.slice(0, 5)).toEqual(olderMessages.map(entry => entry.message.content));
    expect(restored.at(-1)).toBe("still streaming");
  });

  it("routes live events into their own session bucket while another session stays visible", async () => {
    const { messenger, provider } = buildProvider({
      getMessagesImpl: async (sessionId) => ({
        hasMore: false,
        messages: [],
        nextCursor: null,
        sessionId: sessionId ?? "session-1",
      }),
      getStateImpl: async (sessionId) => ({
        busy: false,
        contextRatio: null,
        interrupted: false,
        model: "gpt-5.4",
        activePlan: null,
        agentMode: "chat",
        sessionId: sessionId ?? "session-1",
        thinkingLevel: "high",
      }),
      listSessionsImpl: async () => ({
        activeSessionId: "session-1",
        scope: "disk" as const,
        sessions: [
          { busy: false, isCurrent: true, sessionId: "session-1", updatedAt: 1 },
          { busy: false, isCurrent: false, sessionId: "session-2", updatedAt: 2 },
        ],
      }),
    });

    await provider.dispatchTestIntent({
      messageId: "ready-cross-session-routing",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: { sessionId: "session-2" },
      messageId: "switch-cross-session-to-b",
      type: "switchSession",
    });

    messenger.emit({
      assistantMessageId: "assistant-live-a",
      assistantMessageEvent: {
        delta: "session A live event",
        kind: "content_delta",
      },
      message: {},
      sessionId: "session-1",
      type: "message_update",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(provider.currentState().activeSessionId).toBe("session-2");
    expect(
      provider.currentState().sessionViews["session-2"]?.timeline.some(
        (item) =>
          item.type === "message" &&
          item.kind === "assistant" &&
          item.text === "session A live event",
      ),
    ).toBe(false);
    expect(
      provider.currentState().sessionViews["session-1"]?.timeline.some(
        (item) =>
          item.type === "message" &&
          item.kind === "assistant" &&
          item.text === "session A live event",
      ),
    ).toBe(true);

    await provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "switch-cross-session-back-to-a",
      type: "switchSession",
    });

    expect(provider.currentState().activeSessionId).toBe("session-1");
    expect(
      provider.currentState().sessionViews["session-1"]?.timeline.some(
        (item) =>
          item.type === "message" &&
          item.kind === "assistant" &&
          item.text === "session A live event",
      ),
    ).toBe(true);
  });

  it("keeps Chat after Build when busy input is queued and sent once on idle", async () => {
    const { messenger, provider, sessionState } = buildProvider({ messageQueueSupported: true });
    const sessionId = "session-1";
    try {
      await provider.setServeConnectionState("ready");
      await provider.dispatchTestIntent({ messageId: "ready-build-queue", type: "ready" });
      await provider.dispatchTestIntent({ messageId: "enter-plan", type: "setPlanMode", data: { sessionId, action: "enter" } });
      expect(provider.currentState().sessionViews[sessionId].agentMode).toBe("plan");
      await provider.dispatchTestIntent({ messageId: "build-plan", type: "setPlanMode", data: { sessionId, action: "build", planId: "plan-1" } });
      sessionState.busy = true;
      messenger.emit({ type: "agent_start", sessionId });
      await vi.waitFor(() => expect(provider.currentState().sessionViews[sessionId]).toMatchObject({ busy: true, agentMode: "chat" }));
      await provider.dispatchTestIntent({ messageId: "queue-X", type: "prompt", data: { sessionId, text: "X", userMessageId: "X" } });
      expect(provider.currentState().sessionViews[sessionId].messageQueue?.items.map(item => item.userMessageId)).toEqual(["X"]);
      expect(messenger.requestCalls.filter(call => call.type === "prompt")).toHaveLength(0);
      sessionState.busy = false;
      messenger.emit({ type: "agent_idle", sessionId, outcome: "completed" });
      await vi.waitFor(() => expect(provider.currentState().sessionViews[sessionId].messageQueue?.items).toEqual([]));
      const prompts = messenger.requestCalls.filter(call => call.type === "prompt");
      expect(prompts).toHaveLength(1);
      expect(prompts[0]).toMatchObject({ text: "X", params: { userMessageId: "X" } });
      expect(prompts[0].params).not.toHaveProperty("agentMode");
      expect(prompts[0].params).not.toHaveProperty("model");
      expect(sessionState.agentMode).toBe("chat");
      expect(provider.currentState().sessionViews[sessionId].agentMode).toBe("chat");
      expect(messenger.setPlanModeCalls.map(call => call.action)).toEqual(["enter", "build"]);
    } finally { provider.dispose(); }
  });

  it("tracks enter, build, and exit plan state through provider intents", async () => {
    const { messenger, provider } = buildProvider();
    await provider.setServeConnectionState("ready");

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: {
        action: "enter",
        sessionId: "session-1",
      },
      messageId: "plan-enter-1",
      type: "setPlanMode",
    });
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      activePlan: null,
      agentMode: "plan",
    });

    await provider.dispatchTestIntent({
      data: {
        action: "build",
        planId: "plan-1",
        sessionId: "session-1",
      },
      messageId: "plan-build-1",
      type: "setPlanMode",
    });
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      activePlan: {
        path: "/workspace/plans/plan-1.plan.md",
        planId: "plan-1",
        state: "executing",
      },
      agentMode: "chat",
    });

    // Enter/exit changes the mode without completing the already built plan.
    await provider.dispatchTestIntent({
      data: { action: "enter", sessionId: "session-1" },
      messageId: "plan-enter-again",
      type: "setPlanMode",
    });
    await provider.dispatchTestIntent({
      data: {
        action: "exit",
        planId: "plan-1",
        sessionId: "session-1",
      },
      messageId: "plan-exit-1",
      type: "setPlanMode",
    });
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      agentMode: "chat", activePlan: { planId: "plan-1", state: "executing" },
    });
    expect(messenger.setPlanModeCalls.map((call) => call.action)).toEqual([
      "enter",
      "build",
      "enter",
      "exit",
    ]);

    provider.dispose();
  });

  it("asks before building on a model other than the session's", async () => {
    const { messenger, provider } = buildProvider();
    await provider.setServeConnectionState("ready");
    __testing.setConfiguration("tomcat.plan.buildModel", "deepseek-v4-flash");
    const prompts: Array<{ detail?: string; message: string }> = [];
    __testing.setWarningMessageHandler((message, items, options) => {
      prompts.push({ detail: options?.detail, message });
      return items[0];
    });

    await provider.dispatchTestIntent({ messageId: "ready-1", type: "ready" });
    await provider.dispatchTestIntent({
      data: { action: "build", planId: "plan-1", sessionId: "session-1" },
      messageId: "plan-build-1",
      type: "setPlanMode",
    });

    // 只陈述事实：两个模型分别是什么、这个值是从哪来的。
    expect(prompts).toHaveLength(1);
    expect(prompts[0].message).toContain("deepseek-v4-flash");
    expect(prompts[0].detail).toContain("Session model: gpt-5.4");
    expect(prompts[0].detail).toContain("This build will use: deepseek-v4-flash");
    expect(prompts[0].detail).toContain("tomcat.plan.buildModel");
    expect(messenger.setPlanModeCalls.map((call) => call.action)).toEqual(["build"]);
    expect(provider.currentState().sessionViews["session-1"]?.model).toBe("deepseek-v4-flash");

    provider.dispose();
  });

  it("cancelling the build-model prompt neither builds nor switches the model", async () => {
    const { messenger, provider } = buildProvider();
    await provider.setServeConnectionState("ready");
    __testing.setConfiguration("tomcat.plan.buildModel", "deepseek-v4-flash");
    __testing.setWarningMessageHandler(() => undefined);

    await provider.dispatchTestIntent({ messageId: "ready-1", type: "ready" });
    await provider.dispatchTestIntent({
      data: { action: "build", planId: "plan-1", sessionId: "session-1" },
      messageId: "plan-build-cancel",
      type: "setPlanMode",
    });

    expect(messenger.setPlanModeCalls).toEqual([]);
    expect(provider.currentState().sessionViews["session-1"]?.model).toBe("gpt-5.4");
    expect(provider.currentState().sessionViews["session-1"]?.activePlan?.state).not.toBe("executing");

    provider.dispose();
  });

  it("does not prompt when the build model already matches the session model", async () => {
    const { messenger, provider } = buildProvider();
    await provider.setServeConnectionState("ready");
    __testing.setConfiguration("tomcat.plan.buildModel", "gpt-5.4");
    let prompted = false;
    __testing.setWarningMessageHandler(() => {
      prompted = true;
      return "Continue Build";
    });

    await provider.dispatchTestIntent({ messageId: "ready-1", type: "ready" });
    await provider.dispatchTestIntent({
      data: { action: "build", planId: "plan-1", sessionId: "session-1" },
      messageId: "plan-build-same",
      type: "setPlanMode",
    });

    expect(prompted).toBe(false);
    expect(messenger.setPlanModeCalls.map((call) => call.action)).toEqual(["build"]);

    provider.dispose();
  });

  it("routes plan.todos events onto the active plan state", async () => {
    const { messenger, provider } = buildProvider({ sessionState: { activePlan: planFixture() } });

    await provider.dispatchTestIntent({
      messageId: "ready-plan-todos",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: {
        action: "enter",
        sessionId: "session-1",
      },
      messageId: "plan-enter-todos",
      type: "setPlanMode",
    });

    messenger.emit({
      planId: "plan-1",
      sessionId: "session-1",
      todos: [
        { content: "Setup canvas", id: "t1", status: "pending" },
        { content: "Implement physics", id: "t2", status: "in_progress" },
        { content: "Verify in browser", id: "t3", status: "pending" },
      ],
      type: "plan.todos",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    const session = provider.currentState().sessionViews["session-1"];
    expect(session.activePlan).toMatchObject({
      path: "/workspace/plans/plan-1.plan.md",
      planId: "plan-1",
      state: "planning",
    });
    expect(session.planTodos).toHaveLength(3);
    expect(session.timeline.filter((item) => item.type === "plan")).toEqual([]);

    provider.dispose();
  });

  it("shows a VS Code error message when opening a file fails", async () => {
    const showErrorSpy = vi.spyOn(vscode.window, "showErrorMessage").mockResolvedValue(undefined);
    const { provider } = buildProvider({
      ideOverrides: {
        showFile: vi.fn().mockRejectedValue(new Error("boom")),
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-open-file-error",
      type: "ready",
    });

    await provider.dispatchTestIntent({
      data: { path: "/workspace/missing.ts" },
      messageId: "open-file-error",
      type: "openFile",
    });

    const timeline = provider.currentState().sessionViews["session-1"]?.timeline ?? [];
    expect(showErrorSpy).toHaveBeenCalledWith(
      expect.stringContaining("open file /workspace/missing.ts"),
    );
    expect(timeline.at(-1)).toMatchObject({
      kind: "assistant",
      text: "restored answer",
      type: "message",
    });

    showErrorSpy.mockRestore();
    provider.dispose();
  });

  it("shows a notice when answering an expired question", async () => {
    const { provider } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-stale-question",
      type: "ready",
    });

    await provider.dispatchTestIntent({
      data: {
        requestId: "missing-request",
        result: {
          answers: [],
          cancelled: false,
        },
        sessionId: "session-1",
      },
      messageId: "answer-stale-question",
      type: "answerQuestion",
    });

    const timeline = provider.currentState().sessionViews["session-1"]?.timeline ?? [];
    expect(timeline.at(-1)).toMatchObject({
      kind: "notice",
      text: "This question is no longer active. Please ask again if you still need it.",
      type: "message",
    });

    provider.dispose();
  });

  it("changes plan mode without reloading history", async () => {
    const { historyCalls, provider } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });
    expect(historyCalls).toHaveLength(1);

    await provider.dispatchTestIntent({
      data: {
        action: "enter",
        sessionId: "session-1",
      },
      messageId: "plan-enter-no-history",
      type: "setPlanMode",
    });

    expect(historyCalls).toHaveLength(1);
    expect(provider.currentState().sessionViews["session-1"]?.agentMode).toBe("plan");

    provider.dispose();
  });

  it("restores an active plan ref and context ratio from getState on ready", async () => {
    const { provider } = buildProvider({
      sessionState: {
        contextRatio: 0.42,
        activePlan: planFixture("executing"),
        agentMode: "chat",
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });

    const session = provider.currentState().sessionViews["session-1"];
    expect(session).toMatchObject({
      contextRatio: 0.42,
      activePlan: {
        path: "/workspace/plans/plan-1.plan.md",
        planId: "plan-1",
        state: "executing",
      },
      agentMode: "chat",
    });
    expect(session?.timeline.filter((item) => item.type === "plan")).toEqual([]);

    provider.dispose();
  });

  it("replays custom plan history while keeping current state truth", async () => {
    const { provider } = buildProvider({
      historyMessages: [
        {
          event: "plan.create",
          id: "hist-plan-create",
          path: "/workspace/plans/plan-1.plan.md",
          plan_id: "plan-1",
          state: "planning",
          type: "custom",
        },
        {
          event: "plan.review",
          id: "hist-plan-review",
          plan_id: "plan-1",
          summary: "looks good",
          type: "custom",
        },
        {
          event: "plan.verify",
          id: "hist-plan-verify",
          plan_id: "plan-1",
          type: "custom",
          verdict: "pass",
        },
      ],
      sessionState: {
        activePlan: planFixture("executing"),
        agentMode: "chat",
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });

    const session = provider.currentState().sessionViews["session-1"];
    const notices = session?.timeline.filter(
      (item) => item.type === "message" && item.kind === "notice",
    );
    expect(session?.activePlan).toMatchObject({
      path: "/workspace/plans/plan-1.plan.md",
      planId: "plan-1",
      state: "executing",
    });
    expect(session?.timeline.filter((item) => item.type === "plan")).toEqual([]);
    expect(notices).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ text: "Tomcat plan review: looks good" }),
        expect.objectContaining({ text: "Tomcat plan verify: pass" }),
      ]),
    );

    provider.dispose();
  });

  it("converges plan state from sequential transition events", async () => {
    const { messenger, provider } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });

    messenger.emit({
      agentMode: "plan",
      sessionId: "session-1",
      type: "session.agent_mode.changed",
    });
    messenger.emit({
      path: "/workspace/plans/plan-1.plan.md",
      planId: "plan-1",
      sessionId: "session-1",
      state: "executing",
      type: "plan.build",
    });
    messenger.emit({
      path: "/workspace/plans/plan-1.plan.md",
      planId: "plan-1",
      sessionId: "session-1",
      state: "pending",
      type: "plan.pending",
    });
    messenger.emit({
      path: "/workspace/plans/plan-1.plan.md",
      planId: "plan-1",
      sessionId: "session-1",
      state: "completed",
      type: "plan.complete",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    const session = provider.currentState().sessionViews["session-1"];
    expect(session).toMatchObject({
      activePlan: null,
      agentMode: "chat",
    });
    expect(session?.timeline.filter((item) => item.type === "plan")).toEqual([]);

    provider.dispose();
  });

  it("projects the live code reviewer process into a single review row", async () => {
    const { messenger, provider } = buildProvider({
      sessionState: {
        activePlan: planFixture("executing"),
        agentMode: "chat",
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-review-1",
      type: "ready",
    });

    messenger.emit({
      planId: "plan-1",
      reviewAttemptId: "plan-1:1",
      round: 1,
      sessionId: "session-1",
      toolCallId: "tc-update",
      type: "plan.code_review.started",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    let review = provider
      .currentState()
      .sessionViews["session-1"]?.timeline.find((item) => item.type === "review");
    expect(review).toMatchObject({
      id: "review:plan-1:1",
      planId: "plan-1",
      reviewAttemptId: "plan-1:1",
      round: 1,
      status: "running",
      type: "review",
    });

    messenger.emit({
      findings: [{ area: "logic", note: "Missing null guard", severity: "concern" }],
      planId: "plan-1",
      reviewAttemptId: "plan-1:1",
      round: 1,
      rounds: 1,
      toolCallId: "tc-update",
      sessionId: "session-1",
      summary: "Fix the missing null guard before completing the plan.",
      type: "plan.code_review",
      verdict: "partial",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    const reviews = provider
      .currentState()
      .sessionViews["session-1"]?.timeline.filter((item) => item.type === "review");
    expect(reviews).toHaveLength(1);
    review = reviews?.[0];
    expect(review).toMatchObject({
      findings: [{ area: "logic", note: "Missing null guard", severity: "concern" }],
      planId: "plan-1",
      rounds: 1,
      status: "done",
      summary: "Fix the missing null guard before completing the plan.",
      type: "review",
      verdict: "partial",
    });

    provider.dispose();
  });

  it("reconciles terminal plan events back to getState truth", async () => {
    const { messenger, provider, sessionState } = buildProvider({
      sessionState: {
        activePlan: planFixture("executing"),
        agentMode: "chat",
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });

    sessionState.activePlan = null;
    sessionState.agentMode = "chat";
    messenger.emit({
      path: "/workspace/plans/plan-1.plan.md",
      planId: "plan-1",
      sessionId: "session-1",
      state: "completed",
      type: "plan.complete",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    const session = provider.currentState().sessionViews["session-1"];
    expect(session).toMatchObject({
      activePlan: null,
      agentMode: "chat",
    });

    provider.dispose();
  });

  it("keeps interrupted sessions busy until agent_idle arrives, then returns to idle", async () => {
    const { messenger, provider, sessionState } = buildProvider({
      sessionState: {
        busy: true,
        interrupted: false,
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-interrupted",
      type: "ready",
    });
    expect(provider.currentState().sessionViews["session-1"]?.busy).toBe(true);

    sessionState.interrupted = true;
    messenger.emit({
      partialTextLen: 0,
      sessionId: "session-1",
      toolResultsCount: 1,
      type: "agent_interrupted",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    let session = provider.currentState().sessionViews["session-1"];
    expect(session?.busy).toBe(true);
    expect(session?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ kind: "warn", text: "Tomcat turn interrupted", type: "message" }),
      ]),
    );

    messenger.emit({
      sessionId: "session-1",
      type: "agent_idle",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    session = provider.currentState().sessionViews["session-1"];
    expect(session?.busy).toBe(false);

    provider.dispose();
  });

  it("keeps busy true across stale agent_end get_state reconciles until agent_idle arrives", async () => {
    const { messenger, provider, sessionState } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-agent-idle-success",
      type: "ready",
    });
    messenger.emit({
      sessionId: "session-1",
      type: "agent_start",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(provider.currentState().sessionViews["session-1"]?.busy).toBe(true);

    sessionState.busy = true;
    messenger.emit({
      error: null,
      messages: [],
      sessionId: "session-1",
      type: "agent_end",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(provider.currentState().sessionViews["session-1"]?.busy).toBe(true);

    messenger.emit({
      sessionId: "session-1",
      type: "agent_idle",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    const snapshot = provider.currentState();
    expect(snapshot.sessionViews["session-1"]?.busy).toBe(false);
    expect(snapshot.sessions.find((session) => session.sessionId === "session-1")?.busy).toBe(false);

    provider.dispose();
  });

  it("does not resurrect busy when a late agent_end arrives after agent_idle", async () => {
    const { messenger, provider, sessionState } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-agent-idle-late-end",
      type: "ready",
    });
    messenger.emit({
      sessionId: "session-1",
      type: "agent_start",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    messenger.emit({
      sessionId: "session-1",
      type: "agent_idle",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(provider.currentState().sessionViews["session-1"]?.busy).toBe(false);

    sessionState.busy = true;
    messenger.emit({
      error: null,
      messages: [],
      sessionId: "session-1",
      type: "agent_end",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    const snapshot = provider.currentState();
    expect(snapshot.sessionViews["session-1"]?.busy).toBe(false);
    expect(snapshot.sessions.find((session) => session.sessionId === "session-1")?.busy).toBe(false);

    provider.dispose();
  });

  it("resolves batched askQuestion answers through the provider roundtrip", async () => {
    const { provider } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });

    const responsePromise = provider.askUser(
      {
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
        requestId: "ask-1",
        responseEvent: "response-ask-1",
      },
      "session-1",
    );

    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          request: expect.objectContaining({ requestId: "ask-1" }),
          resolved: false,
          type: "approval",
        }),
      ]),
    );

    await provider.dispatchTestIntent({
      data: {
        requestId: "ask-1",
        sessionId: "session-1",
        result: {
          answers: [
            {
              optionIds: ["day"],
              pickedRecommended: true,
              questionId: "q1",
            },
            {
              customText: "Rust",
              optionIds: ["__custom__"],
              pickedRecommended: false,
              questionId: "q2",
            },
          ],
          cancelled: false,
        },
      },
      messageId: "answer-question-1",
      type: "answerQuestion",
    });

    await expect(responsePromise).resolves.toEqual({
      requestId: "ask-1",
      result: {
        answers: [
          {
            optionIds: ["day"],
            pickedRecommended: true,
            questionId: "q1",
          },
          {
            customText: "Rust",
            optionIds: ["__custom__"],
            pickedRecommended: false,
            questionId: "q2",
          },
        ],
        cancelled: false,
      },
    });
    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          request: expect.objectContaining({ requestId: "ask-1" }),
          resolved: true,
          type: "approval",
        }),
      ]),
    );

    provider.dispose();
  });

  it("resolves cancelled askQuestion answers through the provider roundtrip", async () => {
    const { provider } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });

    const responsePromise = provider.askUser(
      {
        questions: [
          {
            id: "q1",
            options: [{ id: "yes", label: "Yes", recommended: true }],
            prompt: "Proceed?",
          },
        ],
        requestId: "ask-2",
        responseEvent: "response-ask-2",
      },
      "session-1",
    );

    await provider.dispatchTestIntent({
      data: {
        requestId: "ask-2",
        sessionId: "session-1",
        result: {
          answers: [],
          cancelled: true,
        },
      },
      messageId: "answer-question-2",
      type: "answerQuestion",
    });

    await expect(responsePromise).resolves.toEqual({
      requestId: "ask-2",
      result: {
        answers: [],
        cancelled: true,
      },
    });

    provider.dispose();
  });

  it("keeps pending questions across webview reload, finalizes on child exit, and rejects late clicks", async () => {
    const { provider } = buildProvider();
    await provider.dispatchTestIntent({ messageId: "ready-before-reload", type: "ready" });
    const childLifetime = new AbortController();
    const responsePromise = provider.askUser(
      {
        questions: [{
          id: "q-exit",
          allowCustom: false,
          options: [{ id: "continue", label: "Continue", recommended: true }],
          prompt: "Continue after reload?",
        }],
        requestId: "ask-exit",
        responseEvent: "response-ask-exit",
      },
      "session-1",
      childLifetime.signal,
    );

    await provider.dispatchTestIntent({ messageId: "ready-after-reload", type: "ready" });
    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          request: expect.objectContaining({ requestId: "ask-exit", questions: [expect.objectContaining({ id: "q-exit", allowCustom: false })] }),
          resolved: false,
          type: "approval",
        }),
      ]),
    );

    childLifetime.abort(new Error("serve pipe closed"));
    await expect(responsePromise).resolves.toEqual({
      requestId: "ask-exit",
      result: { answers: [], cancelled: true, outcome: "host_disconnected" },
    });

    await provider.dispatchTestIntent({
      data: {
        requestId: "ask-exit",
        sessionId: "session-1",
        result: {
          answers: [{
            optionIds: ["continue"],
            pickedRecommended: true,
            questionId: "q-exit",
          }],
          cancelled: false,
          outcome: "answered",
        },
      },
      messageId: "late-answer-after-exit",
      type: "answerQuestion",
    });
    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          kind: "notice",
          text: expect.stringContaining("no longer active"),
          type: "message",
        }),
      ]),
    );
    provider.dispose();
  });

  it("surfaces prompt bridge timeouts on the inline failed user bubble", async () => {
    const { messenger, provider } = buildProvider();
    vi.spyOn(messenger, "request").mockRejectedValue(
      new Error("Timed out waiting for response prompt-timeout"),
    );

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: {
        sessionId: "session-1",
        text: "will timeout",
      },
      messageId: "prompt-timeout-1",
      type: "prompt",
    });

    const timeoutMessage = provider.currentState().sessionViews["session-1"]?.timeline.find(
      (item) => item.type === "message" && item.kind === "user" && item.text === "will timeout",
    );
    expect(timeoutMessage).toMatchObject({
      deliveryError: expect.stringContaining("Tomcat bridge is not responding"),
      deliveryState: "failed",
      retryable: false,
      submitKind: "prompt",
      text: "will timeout",
      type: "message",
    });

    provider.dispose();
  });

  it("surfaces setModel bridge exits as user-visible errors", async () => {
    const { messenger, provider, sessionState } = buildProvider();
    vi.spyOn(messenger, "sendSetModel").mockRejectedValue(
      new Error("tomcat serve exited (code=1, signal=null)"),
    );

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: {
        modelId: "claude-4.6-sonnet",
        sessionId: "session-1",
      },
      messageId: "set-model-error-1",
      type: "setModel",
    });

    expect(sessionState.model).toBe("gpt-5.4");
    expect(provider.currentState().sessionViews["session-1"]?.timeline).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          kind: "error",
          text: expect.stringContaining("Tomcat serve exited"),
          type: "message",
        }),
      ]),
    );

    provider.dispose();
  });

  it("roundtrips setThinkingLevel through provider refresh", async () => {
    const { messenger, provider, sessionState } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: {
        level: "xhigh",
        modelId: "gpt-5.4",
        sessionId: "session-1",
      },
      messageId: "set-thinking-level-1",
      type: "setThinkingLevel",
    });

    expect(messenger.setThinkingLevelCalls).toEqual([
      {
        level: "xhigh",
        model: "gpt-5.4",
        sessionId: "session-1",
      },
    ]);
    expect(sessionState.thinkingLevel).toBe("xhigh");
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      model: "gpt-5.4",
      thinkingLevel: "xhigh",
    });

    provider.dispose();
  });

  it("updates thinkingLevel from getState when switching models", async () => {
    const { provider } = buildProvider();

    await provider.dispatchTestIntent({
      messageId: "ready-1",
      type: "ready",
    });
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      model: "gpt-5.4",
      thinkingLevel: "high",
    });

    await provider.dispatchTestIntent({
      data: {
        modelId: "claude-4.6-sonnet",
        sessionId: "session-1",
      },
      messageId: "set-model-1",
      type: "setModel",
    });
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      model: "claude-4.6-sonnet",
      thinkingLevel: "low",
    });

    await provider.dispatchTestIntent({
      data: {
        modelId: "gpt-5.4",
        sessionId: "session-1",
      },
      messageId: "set-model-2",
      type: "setModel",
    });
    expect(provider.currentState().sessionViews["session-1"]).toMatchObject({
      model: "gpt-5.4",
      thinkingLevel: "high",
    });

    provider.dispose();
  });

  it("refreshes checkpoint markers and history after transcript-only restore", async () => {
    let restored = false;
    const restoreCalls: Array<{ checkpointId: string; revertFiles: boolean; sessionId: string }> = [];
    const { provider } = buildProvider({
      getMessagesImpl: async (sessionId) => ({
        messages: restored
          ? [
              {
                id: "hist-user-1",
                message: {
                  content: "first prompt",
                  role: "user",
                },
                type: "message",
              },
              {
                id: "hist-assistant-1",
                message: {
                  content: "first reply",
                  role: "assistant",
                },
                type: "message",
              },
              {
                id: "hist-user-2",
                message: {
                  content: "second prompt",
                  role: "user",
                  superseded: true,
                },
                type: "message",
              },
              {
                id: "hist-assistant-2",
                message: {
                  content: "second reply",
                  role: "assistant",
                  superseded: true,
                },
                type: "message",
              },
              {
                customType: "checkpoint.restore",
                id: "restore-entry-1",
                type: "custom",
              },
            ]
          : [
              {
                id: "hist-user-1",
                message: {
                  content: "first prompt",
                  role: "user",
                },
                type: "message",
              },
              {
                id: "hist-assistant-1",
                message: {
                  content: "first reply",
                  role: "assistant",
                },
                type: "message",
              },
              {
                id: "hist-user-2",
                message: {
                  content: "second prompt",
                  role: "user",
                },
                type: "message",
              },
              {
                id: "hist-assistant-2",
                message: {
                  content: "second reply",
                  role: "assistant",
                },
                type: "message",
              },
            ],
        sessionId: sessionId ?? "session-1",
        upToSeq: null,
      }),
      listCheckpointsImpl: async (sessionId) => ({
        checkpoints: restored
          ? []
          : [
              {
                changedFiles: ["src/app.ts"],
                createdAt: "2026-07-12T12:00:00Z",
                id: "ck-1",
                kind: "turn_end",
                messageAnchor: "hist-assistant-1",
              },
            ],
        sessionId: sessionId ?? "session-1",
      }),
      restoreCheckpointImpl: async (sessionId, checkpointId, revertFiles) => {
        restoreCalls.push({ checkpointId, revertFiles, sessionId });
        restored = true;
        return {
          changedPaths: ["src/app.ts"],
          checkpointId,
          createdAt: "2026-07-12T12:00:00Z",
          dryRun: false,
          kind: "turn_end",
          restoredPaths: [],
          revertFiles,
          sessionId,
          transcriptTruncated: true,
          warnings: [],
        };
      },
    });

    await provider.dispatchTestIntent({
      messageId: "ready-restore-checkpoint",
      type: "ready",
    });

    expect(provider.currentState().sessionViews["session-1"]?.timeline.map((item) => item.id)).toEqual([
      "hist-user-1",
      "hist-assistant-1",
      "hist-user-2",
      "hist-assistant-2",
    ]);
    expect(provider.currentState().sessionViews["session-1"]?.checkpoints).toEqual([
      {
        changedFiles: ["src/app.ts"],
        createdAt: "2026-07-12T12:00:00Z",
        id: "ck-1",
        kind: "turn_end",
        label: null,
        messageAnchor: "hist-assistant-1",
      },
    ]);

    await provider.dispatchTestIntent({
      data: {
        checkpointId: "ck-1",
        revertFiles: false,
        sessionId: "session-1",
      },
      messageId: "restore-checkpoint-1",
      type: "restoreCheckpoint",
    });

    expect(restoreCalls).toEqual([
      {
        checkpointId: "ck-1",
        revertFiles: false,
        sessionId: "session-1",
      },
    ]);
    expect(provider.currentState().sessionViews["session-1"]?.timeline.map((item) => item.id)).toEqual([
      "hist-user-1",
      "hist-assistant-1",
    ]);
    expect(provider.currentState().sessionViews["session-1"]?.checkpoints).toEqual([]);

    provider.dispose();
  });

  it("keeps the latest live turn visible when checkpoint refresh runs against stale history", async () => {
    const { messenger, provider } = buildProvider({
      getMessagesImpl: async (sessionId) => ({
        messages: [
          {
            id: "hist-user-1",
            message: {
              content: "first prompt",
              role: "user",
            },
            type: "message",
          },
          {
            id: "hist-assistant-1",
            message: {
              content: "first reply",
              role: "assistant",
            },
            type: "message",
          },
        ],
        sessionId: sessionId ?? "session-1",
        upToSeq: null,
      }),
      listCheckpointsImpl: async (sessionId) => ({
        checkpoints: [
          {
            changedFiles: ["src/app.ts"],
            createdAt: "2026-07-12T12:00:00Z",
            id: "ck-1",
            kind: "turn_end",
            messageAnchor: "hist-assistant-1",
          },
        ],
        sessionId: sessionId ?? "session-1",
      }),
    });

    await provider.dispatchTestIntent({
      messageId: "ready-live-checkpoint-refresh",
      type: "ready",
    });
    await provider.dispatchTestIntent({
      data: {
        sessionId: "session-1",
        text: "latest prompt",
      },
      messageId: "prompt-live-checkpoint-refresh",
      type: "prompt",
    });

    messenger.emit({
      assistantMessageEvent: { delta: "latest answer", kind: "content_delta" },
      assistantMessageId: "assistant-live-1",
      message: {},
      sessionId: "session-1",
      type: "message_update",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    messenger.emit({
      assistantMessageId: "assistant-live-1",
      message: {},
      sessionId: "session-1",
      toolCallIds: [],
      turnIndex: 1,
      type: "turn_end",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));

    const afterTurnEnd = provider.currentState().sessionViews["session-1"];
    const textsAfterTurnEnd = (afterTurnEnd?.timeline ?? []).flatMap((item) =>
      item.type === "message" ? [item.text] : [],
    );
    expect(textsAfterTurnEnd).toContain("first prompt");
    expect(textsAfterTurnEnd).toContain("first reply");
    expect(textsAfterTurnEnd).toContain("latest prompt");
    expect(textsAfterTurnEnd).toContain("latest answer");
    expect((afterTurnEnd?.timeline ?? []).every((item) => item.type !== "checkpoint")).toBe(true);
    expect(afterTurnEnd?.checkpoints).toEqual([
      {
        changedFiles: ["src/app.ts"],
        createdAt: "2026-07-12T12:00:00Z",
        id: "ck-1",
        kind: "turn_end",
        label: null,
        messageAnchor: "hist-assistant-1",
      },
    ]);

    const beforeListCheckpoints = (afterTurnEnd?.timeline ?? []).map((item) => item.id);

    await provider.dispatchTestIntent({
      data: { sessionId: "session-1" },
      messageId: "list-checkpoints-live-checkpoint-refresh",
      type: "listCheckpoints",
    });

    expect(provider.currentState().sessionViews["session-1"]?.timeline.map((item) => item.id)).toEqual(
      beforeListCheckpoints,
    );

    provider.dispose();
  });
});
