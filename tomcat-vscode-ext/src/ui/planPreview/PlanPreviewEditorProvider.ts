import fs from "node:fs";
import path from "node:path";

import * as vscode from "vscode";

import {
  TOMCAT_CONFIG_SECTION,
  TOMCAT_PLAN_TOOLBAR_STYLE_SETTING,
} from "../../constants";
import {
  hasServeCapability,
  type InitializeResult,
  SERVE_CAPABILITY_LIST_MODELS,
  SERVE_CAPABILITY_SET_PLAN_MODE,
} from "../../serveClient/initialize";
import type { TomcatMessenger } from "../../serveClient/TomcatMessenger";
import {
  isPlanPreviewDomSnapshotReply,
  isPlanPreviewIntent,
  type PlanFileState,
  type PlanPreviewDomAction,
  type PlanPreviewDomSnapshot,
  type PlanPreviewEvent,
  type PlanPreviewHostFrame,
  type PlanPreviewIntent,
  type PlanPreviewModelInfo,
  type PlanPreviewStateSnapshot,
  type PlanToolbarStyle,
} from "../../shared/planPreviewProtocol";
import { classifyLink } from "../../shared/linkTarget";
import { resolveWebviewEntryAssets } from "../guiAssets";
import { parseModelCatalog } from "../webview/provider";
import { PendingMessageTracker } from "../webview/protocol";
import { ContextSearchService } from "../webview/contextSearch";
import { parsePlanDocument } from "./planDocument";

export const PLAN_PREVIEW_VIEW_TYPE = "tomcat.planPreview";
export const PLAN_BUILD_MODEL_SETTING = "plan.buildModel";

/** Snapshot of the plan editor VS Code currently has focused (drives context keys). */
export interface PlanActivePanelInfo {
  canBuild: boolean;
  path: string;
}

function normalizeToolbarStyle(value: unknown): PlanToolbarStyle {
  return value === "native" ? "native" : "hybrid";
}

function normalizePlanFileState(value: unknown): PlanFileState | null {
  return value === "planning" ||
    value === "pending" ||
    value === "executing" ||
    value === "completed"
    ? value
    : null;
}

function getNonce(): string {
  return (
    Math.random().toString(36).slice(2) + Math.random().toString(36).slice(2)
  );
}

/** `state ∈ {planning, pending}` and serve exposes `set_plan_mode`. */
export function deriveCanBuild(
  state: PlanFileState | null,
  hasSetPlanModeCapability: boolean,
): boolean {
  if (!hasSetPlanModeCapability) {
    return false;
  }
  return state === "planning" || state === "pending";
}

export type PlanLinkTarget =
  | { href: string; kind: "external" }
  | { kind: "ignore" }
  | { kind: "file"; line?: number; path: string };

function normalizePlanPath(value: string): string {
  const resolved = path.resolve(value);
  try {
    return path.normalize(fs.realpathSync.native(resolved));
  } catch {
    return path.normalize(resolved);
  }
}

/**
 * Decide how a link inside the rendered plan body should be handled. Pure and
 * exported for unit testing: external URLs open in the browser, anchors are
 * ignored, and everything else resolves relative to the plan file on disk.
 */
export function classifyPlanLink(
  href: string,
  planPath: string,
): PlanLinkTarget {
  const target = classifyLink(href);
  if (target.kind !== "file") {
    return target;
  }
  const resolvedPath = path.isAbsolute(target.path)
    ? target.path
    : path.resolve(path.dirname(planPath), target.path);
  return target.line === undefined
    ? { kind: "file", path: resolvedPath }
    : { kind: "file", line: target.line, path: resolvedPath };
}

export interface PlanPreviewDocumentLike {
  getText(): string;
  path: string;
}

/** 1-based inclusive line range of a selection inside the plan source. */
export interface PlanSelectionLineRange {
  lineEnd: number;
  lineStart: number;
}

export interface PlanPreviewEditorProviderDeps {
  /** Insert the given plan-preview selection into the Tomcat chat as a reference. */
  addSelectionToChat(
    planPath: string,
    text: string,
    lineRange?: PlanSelectionLineRange,
  ): Promise<void> | void;
  /** Kick off a plan build for the given planId (host owns session + model). */
  buildPlan(planId: string | null): Promise<void> | void;
  ensureInitialized(): Promise<InitializeResult>;
  /** Focus the chat surface and return a usable serve session for preference updates. */
  ensureSession?: () => Promise<string | null>;
  extensionUri: vscode.Uri;
  /** Current global build model (`tomcat.plan.buildModel`), "" when unset. */
  getBuildModel(): string;
  /** Model the chat session is on, "" when there is no session yet. */
  getSessionModel(): string;
  /** Read this sidebar session's model and effective effort from one GetState. */
  getSessionModelAndEffort(): Promise<{ model: string; thinkingLevel: string | null } | null>;
  messenger: TomcatMessenger;
  openExternal(href: string): Promise<void> | void;
  openFile(filePath: string, line?: number): Promise<void> | void;
  /** Persist the global build model to `settings.json` (Global scope). */
  setBuildModel(modelId: string): Promise<void> | void;
}

interface PlanPanelEntry {
  canonicalPath: string;
  getText(): string;
  panel: vscode.WebviewPanel;
  /** Increments for every refresh so a slow enrichment cannot overwrite newer text. */
  snapshotGeneration: number;
  watcher: vscode.FileSystemWatcher;
  watcherSubscriptions: vscode.Disposable[];
}

import { getLocale, subscribeLocale, t } from "../../shared/i18n";
export class PlanPreviewEditorProvider
  implements vscode.CustomReadonlyEditorProvider, vscode.Disposable
{
  static readonly viewType = PLAN_PREVIEW_VIEW_TYPE;

  /** Live panels keyed by document fsPath, so commands + E2E hooks can target one. */
  private readonly panels = new Map<string, PlanPanelEntry>();
  /** Latest derived `canBuild` per panel, so context keys stay in sync. */
  private readonly panelCanBuild = new Map<string, boolean>();
  /** Latest parsed planId per panel, so serve events can target an open preview. */
  private readonly panelPlanId = new Map<string, string | null>();
  /** fsPath of the plan editor VS Code currently has focused, or null. */
  private activePanelPath: string | null = null;
  private readonly domSnapshots =
    new PendingMessageTracker<PlanPreviewDomSnapshot>();
  private readonly activeEmitter =
    new vscode.EventEmitter<PlanActivePanelInfo | null>();
  private readonly pathResolver = new ContextSearchService();
  /** Test-only: where a serve-triggered refresh has progressed in the host. */
  private hostRefreshCalls = 0;
  private hostStatePostAttempts = 0;
  private hostStatePostDeliveries = 0;
  private readonly subscriptions: vscode.Disposable[];

  /** Fires whenever the focused plan editor (or its mode/canBuild) changes. */
  readonly onDidChangeActivePlan = this.activeEmitter.event;

  constructor(private readonly deps: PlanPreviewEditorProviderDeps) {
    this.subscriptions = [
      { dispose: subscribeLocale(() => { for (const path of this.panels.keys()) void this.postFor(path); }) },
      vscode.workspace.onDidChangeConfiguration((event) =>
        this.handleConfigurationChange(event),
      ),
    ];
  }

  dispose(): void {
    for (const entry of this.panels.values()) {
      for (const subscription of entry.watcherSubscriptions) {
        subscription.dispose();
      }
      entry.watcher.dispose();
    }
    this.panels.clear();
    for (const subscription of this.subscriptions) {
      subscription.dispose();
    }
    this.activeEmitter.dispose();
    this.pathResolver.dispose();
  }

  openCustomDocument(uri: vscode.Uri): vscode.CustomDocument {
    return {
      dispose: () => undefined,
      uri,
    };
  }

  resolveCustomEditor(
    document: vscode.CustomDocument,
    webviewPanel: vscode.WebviewPanel,
  ): void {
    webviewPanel.webview.options = {
      enableScripts: true,
      localResourceRoots: [
        vscode.Uri.joinPath(this.deps.extensionUri, "gui", "dist"),
      ],
    };
    webviewPanel.webview.html = this.renderHtml(webviewPanel.webview);

    const fsPath = document.uri.fsPath;
    const watcher = vscode.workspace.createFileSystemWatcher(
      new vscode.RelativePattern(document.uri, "*"),
    );
    const refresh = () => {
      void this.postFor(fsPath);
    };
    const watcherSubscriptions = [
      watcher.onDidChange(refresh),
      watcher.onDidCreate(refresh),
      watcher.onDidDelete(() => {
        webviewPanel.dispose();
      }),
    ];
    this.panels.set(fsPath, {
      canonicalPath: normalizePlanPath(fsPath),
      getText: () => fs.readFileSync(fsPath, "utf8"),
      panel: webviewPanel,
      snapshotGeneration: 0,
      watcher,
      watcherSubscriptions,
    });
    if (webviewPanel.active) {
      this.activePanelPath = fsPath;
    }

    const post = () => this.postFor(fsPath);

    const doc: PlanPreviewDocumentLike = {
      getText: () => fs.readFileSync(fsPath, "utf8"),
      path: document.uri.fsPath,
    };

    const messageSub = webviewPanel.webview.onDidReceiveMessage(
      (message: unknown) => {
        if (isPlanPreviewDomSnapshotReply(message)) {
          this.domSnapshots.resolve(message.messageId, message.data);
          return;
        }
        if (!isPlanPreviewIntent(message)) {
          return;
        }
        void this.handleIntent(message, doc, post, async (event) => {
          const frame: PlanPreviewHostFrame = {
            channel: "event",
            content: event,
            messageId: `plan-event-${Date.now()}-${Math.random().toString(36).slice(2)}`,
          };
          await webviewPanel.webview.postMessage(frame);
        });
      },
    );
    const viewStateSub = webviewPanel.onDidChangeViewState(() => {
      if (webviewPanel.active) {
        this.activePanelPath = fsPath;
        this.emitActive();
      } else if (this.activePanelPath === fsPath) {
        this.activePanelPath = null;
        this.emitActive();
      }
    });
    webviewPanel.onDidDispose(() => {
      messageSub.dispose();
      viewStateSub.dispose();
      if (this.panels.get(fsPath)?.panel === webviewPanel) {
        for (const subscription of watcherSubscriptions) {
          subscription.dispose();
        }
        watcher.dispose();
        this.panels.delete(fsPath);
        this.panelCanBuild.delete(fsPath);
        this.panelPlanId.delete(fsPath);
      }
      if (this.activePanelPath === fsPath) {
        this.activePanelPath = null;
        this.emitActive();
      }
    });

    void post();
  }

  /** Build a plan for whichever plan editor is focused (native title-bar Build). */
  async runBuildForActive(): Promise<void> {
    const entry = this.activePanelPath
      ? this.panels.get(this.activePanelPath)
      : undefined;
    if (!entry) {
      return;
    }
    await this.deps.buildPlan(entry.canonicalPath);
  }

  /**
   * Ask the focused plan webview to read its live DOM selection and reply with
   * an `addSelectionToChat` intent. Used by the right-click command, since the
   * host cannot see a webview's text selection directly.
   */
  async requestCaptureSelection(): Promise<void> {
    const path = this.activePanelPath;
    const entry = path ? this.panels.get(path) : undefined;
    if (!entry) {
      return;
    }
    const frame: PlanPreviewHostFrame = {
      channel: "event",
      content: { type: "captureSelectionForChat" },
      messageId: `plan-capture-selection-${Date.now()}`,
    };
    await entry.panel.webview.postMessage(frame);
  }

  /** fsPath of the focused plan preview editor, or null when none is focused. */
  getActivePlanPath(): string | null {
    const path = this.activePanelPath;
    return path && this.panels.has(path) ? path : null;
  }

  /** Info about the focused plan editor (for seeding context keys). */
  getActivePlanInfo(): PlanActivePanelInfo | null {
    const path = this.getActivePlanPath();
    if (!path) {
      return null;
    }
    return {
      canBuild: this.panelCanBuild.get(path) ?? false,
      path,
    };
  }

  /** Current global build model (`tomcat.plan.buildModel`), "" when unset. */
  getBuildModel(): string {
    return this.deps.getBuildModel();
  }

  /** Persist the global build model; the config listener re-posts open panels. */
  async setBuildModel(modelId: string): Promise<void> {
    await this.deps.setBuildModel(modelId);
  }

  /** Ready model ids exposed by the serve, for the native QuickPick. */
  async getAvailableModels(): Promise<string[]> {
    return (await this.fetchModelCatalog()).ids;
  }

  private emitActive(): void {
    this.activeEmitter.fire(this.getActivePlanInfo());
  }

  private readToolbarStyle(): PlanToolbarStyle {
    return normalizeToolbarStyle(
      vscode.workspace
        .getConfiguration(TOMCAT_CONFIG_SECTION)
        .get<string>(TOMCAT_PLAN_TOOLBAR_STYLE_SETTING, "hybrid"),
    );
  }

  private handleConfigurationChange(
    event: vscode.ConfigurationChangeEvent,
  ): void {
    if (
      event.affectsConfiguration(
        `${TOMCAT_CONFIG_SECTION}.${PLAN_BUILD_MODEL_SETTING}`,
      ) ||
      event.affectsConfiguration(
        `${TOMCAT_CONFIG_SECTION}.${TOMCAT_PLAN_TOOLBAR_STYLE_SETTING}`,
      )
    ) {
      for (const panelPath of this.panels.keys()) {
        void this.postFor(panelPath);
      }
    }
  }

  private async postFor(path: string): Promise<void> {
    const entry = this.panels.get(path);
    if (!entry) {
      return;
    }
    let text: string;
    try {
      text = entry.getText();
    } catch {
      return;
    }
    await this.postSnapshot(path, text, {
      toolbarStyle: this.readToolbarStyle(),
    });
  }

  async refreshFromServeEvent(
    planId: string | null,
    pathHint?: string | null,
    stateHint?: string | null,
  ): Promise<void> {
    this.hostRefreshCalls += 1;
    const panelPath = this.findPanelPath(planId, pathHint);
    if (!panelPath) {
      return;
    }
    const entry = this.panels.get(panelPath);
    if (!entry) {
      return;
    }
    let text: string;
    try {
      text = entry.getText();
    } catch {
      return;
    }
    await this.postSnapshot(panelPath, text, {
      stateHint: normalizePlanFileState(stateHint),
      toolbarStyle: this.readToolbarStyle(),
    });
  }

  private async postSnapshot(
    path: string,
    text: string,
    ui: { stateHint?: PlanFileState | null; toolbarStyle: PlanToolbarStyle },
  ): Promise<void> {
    const entry = this.panels.get(path);
    if (!entry) {
      return;
    }
    // The document is the primary artifact. Do not leave its webview blank
    // while an optional serve initialization/model request is still pending.
    const generation = ++entry.snapshotGeneration;
    this.hostStatePostAttempts += 1;
    await this.deliverSnapshot(
      path,
      entry,
      this.buildImmediateState(text, path, ui),
    );

    const enriched = await this.buildState(text, path, ui);
    if (
      this.panels.get(path) !== entry ||
      entry.snapshotGeneration !== generation
    ) {
      return;
    }
    await this.deliverSnapshot(path, entry, enriched);
  }

  private async deliverSnapshot(
    path: string,
    entry: PlanPanelEntry,
    snapshot: PlanPreviewStateSnapshot,
  ): Promise<void> {
    this.panelCanBuild.set(path, snapshot.canBuild);
    this.panelPlanId.set(path, snapshot.planId);
    const frame: PlanPreviewHostFrame = {
      channel: "state",
      content: { ...snapshot, locale: getLocale() },
      messageId: `plan-state-${Date.now()}`,
    };
    if (await entry.panel.webview.postMessage(frame)) {
      this.hostStatePostDeliveries += 1;
    }
    if (path === this.activePanelPath) {
      this.emitActive();
    }
  }

  private findPanelPath(
    planId: string | null,
    pathHint?: string | null,
  ): string | null {
    if (planId) {
      const byPlanId = [...this.panelPlanId.entries()].find(
        ([, value]) => value === planId,
      )?.[0];
      if (byPlanId) {
        return byPlanId;
      }
    }
    if (!pathHint) {
      return null;
    }
    const normalizedHint = normalizePlanPath(pathHint);
    return (
      [...this.panels.entries()].find(
        ([, entry]) => entry.canonicalPath === normalizedHint,
      )?.[0] ?? null
    );
  }

  /** Test-only: capture the rendered DOM of the panel showing `planPath`. */
  async captureDomSnapshot(planPath: string): Promise<PlanPreviewDomSnapshot> {
    const panel = this.requirePanel(planPath);
    const messageId = `plan-dom-${Date.now()}-${Math.random().toString(36).slice(2)}`;
    const pending = this.domSnapshots.create(messageId, 10_000);
    const frame: PlanPreviewHostFrame = {
      channel: "event",
      content: { type: "__test.capture_dom" },
      messageId,
    };
    await panel.webview.postMessage(frame);
    const snapshot = await pending;
    return {
      ...snapshot,
      refreshCounters: {
        ...snapshot.refreshCounters,
        hostPostAttempts: this.hostStatePostAttempts,
        hostPostDeliveries: this.hostStatePostDeliveries,
        hostRefreshCalls: this.hostRefreshCalls,
      },
    };
  }

  /** Test-only: drive a DOM interaction in the panel showing `planPath`. */
  async dispatchDomAction(
    planPath: string,
    action: PlanPreviewDomAction,
  ): Promise<void> {
    const panel = this.requirePanel(planPath);
    const frame: PlanPreviewHostFrame = {
      channel: "event",
      content: { action, type: "__test.dom_action" },
      messageId: `plan-dom-action-${Date.now()}`,
    };
    await panel.webview.postMessage(frame);
  }

  private requirePanel(planPath: string): vscode.WebviewPanel {
    const entry = this.panels.get(planPath);
    if (!entry) {
      throw new Error(`No plan preview panel is open for ${planPath}`);
    }
    return entry.panel;
  }

  /**
   * Synchronous document-only frame. Optional model/capability enrichment is
   * posted afterward so an unavailable or slow serve never hides Plan text.
   */
  private buildImmediateState(
    text: string,
    planPath: string,
    ui: { stateHint?: PlanFileState | null; toolbarStyle: PlanToolbarStyle },
  ): PlanPreviewStateSnapshot {
    const parsed = parsePlanDocument(text);
    return {
      availableModels: [],
      availableModelDetails: {},
      bodyLineMap: parsed.bodyLineMap,
      bodyMarkdown: parsed.bodyMarkdown,
      buildModel: "",
      canBuild: false,
      buildMode: parsed.buildMode,
      overview: parsed.overview,
      path: planPath,
      planId: parsed.planId,
      raw: parsed.raw,
      sessionModel: this.deps.getSessionModel(),
      state: ui.stateHint ?? parsed.state,
      sessionThinkingLevel: null,
      title: parsed.title,
      todos: parsed.todos,
      toolbarStyle: ui.toolbarStyle,
    };
  }

  /** Pure-ish: text + path (+ host UI state) → the snapshot the webview renders. */
  async buildState(
    text: string,
    planPath: string,
    ui: { stateHint?: PlanFileState | null; toolbarStyle: PlanToolbarStyle } = {
      toolbarStyle: "hybrid",
    },
  ): Promise<PlanPreviewStateSnapshot> {
    const parsed = parsePlanDocument(text);
    const modelCatalog = await this.fetchModelCatalog();
    const availableModels = modelCatalog.ids;
    const rawBuildModel = this.deps.getBuildModel();
    const buildModel =
      rawBuildModel &&
      availableModels.length > 0 &&
      !availableModels.includes(rawBuildModel)
        ? ""
        : rawBuildModel;
    let sessionModel = this.deps.getSessionModel();
    let sessionThinkingLevel: string | null = null;
    try {
      const settings = await this.deps.getSessionModelAndEffort();
      if (settings) {
        sessionModel = settings.model;
        sessionThinkingLevel = settings.thinkingLevel;
      }
    } catch {
      // Optional enrichment must not hide the plan when serve is unavailable.
    }
    const state = ui.stateHint ?? parsed.state;
    const init = await this.deps.ensureInitialized().catch(() => null);
    const canBuild = deriveCanBuild(state, !!init && hasServeCapability(init, SERVE_CAPABILITY_SET_PLAN_MODE));
    return {
      availableModels,
      availableModelDetails: modelCatalog.modelDetails,
      bodyLineMap: parsed.bodyLineMap,
      bodyMarkdown: parsed.bodyMarkdown,
      buildModel,
      canBuild,
      canSetBuildMode: !!init && hasServeCapability(init, "set_plan_build_mode"),
      buildMode: parsed.buildMode,
      overview: parsed.overview,
      path: planPath,
      planId: parsed.planId,
      raw: parsed.raw,
      sessionModel,
      state,
      sessionThinkingLevel,
      title: parsed.title,
      todos: parsed.todos,
      toolbarStyle: ui.toolbarStyle,
    };
  }

  /** Pure-ish: dispatch a webview intent using injected deps. Unit tested. */
  async handleIntent(
    intent: PlanPreviewIntent,
    doc: PlanPreviewDocumentLike,
    postState: () => Promise<void>,
    postEvent: (event: PlanPreviewEvent) => Promise<void> = async () =>
      undefined,
  ): Promise<void> {
    switch (intent.type) {
      case "plan.ready":
        await postState();
        return;
      case "openLink": {
        const target = classifyPlanLink(intent.data.href, doc.path);
        if (target.kind === "external") {
          await this.deps.openExternal(target.href);
        } else if (target.kind === "file") {
          try {
            if (target.line === undefined) {
              await this.deps.openFile(target.path);
            } else {
              await this.deps.openFile(target.path, target.line);
            }
          } catch {
            await this.deps.openExternal(intent.data.href);
          }
        }
        return;
      }
      case "openFile":
        try {
          await this.deps.openFile(intent.data.path, intent.data.line);
        } catch (error) {
          await vscode.window.showErrorMessage(
            error instanceof Error
              ? error.message
              : t("plan.host.openFailed", { path: intent.data.path }),
          );
        }
        return;
      case "resolvePaths": {
        const results = await this.pathResolver.resolvePaths({
          paths: intent.data.paths,
        });
        await postEvent({
          requestId: intent.data.requestId,
          results,
          type: "pathsResolved",
        });
        return;
      }
      case "setBuildModel":
        await this.deps.setBuildModel(intent.data.modelId);
        await postState();
        return;
      case "setSpeed": {
        const sessionId = (await this.deps.ensureSession?.()) ?? null;
        if (!sessionId) return;
        try {
          const response = await this.deps.messenger.sendSetSpeed(sessionId, intent.data.modelId, intent.data.speed);
          if (!response.success) throw new Error(response.error ?? t("plan.host.speedFailed"));
        } catch (error) {
          await vscode.window.showErrorMessage(
            error instanceof Error ? t("plan.host.speedError", { detail: error.message }) : t("plan.host.speedUnchanged"),
          );
          return;
        }
        await postState();
        return;
      }
      case "setContextWindow": {
        const sessionId = (await this.deps.ensureSession?.()) ?? null;
        if (!sessionId) return;
        try {
          const response = await this.deps.messenger.sendSetContextWindow(
            sessionId,
            intent.data.modelId,
            intent.data.contextWindow,
          );
          if (!response.success) {
            throw new Error(response.error ?? t("error.unknown"));
          }
        } catch (error) {
          await vscode.window.showErrorMessage(
            error instanceof Error
              ? t("plan.host.contextError", { detail: error.message })
              : t("plan.host.contextUnchanged"),
          );
          return;
        }
        await postState();
        return;
      }
      case "setThinkingLevel": {
        const sessionId = (await this.deps.ensureSession?.()) ?? null;
        if (!sessionId) return;
        try {
          const response = await this.deps.messenger.sendSetThinkingLevel(
            sessionId,
            intent.data.modelId,
            intent.data.level,
          );
          if (!response.success) {
            throw new Error(response.error ?? t("error.unknown"));
          }
        } catch (error) {
          await vscode.window.showErrorMessage(
            error instanceof Error
              ? t("plan.host.effortError", { detail: error.message })
              : t("plan.host.effortUnchanged"),
          );
          return;
        }
        await postState();
        return;
      }
      case "setPlanBuildMode": {
        const session = await this.deps.ensureSession?.();
        if (!session) return;
        try {
          const response = await this.deps.messenger.sendSetPlanBuildMode(session, doc.path, intent.data.buildMode);
          if (!response.success) throw new Error(response.error ?? t("host.planModeFailed"));
        } catch (error) { await vscode.window.showErrorMessage(error instanceof Error ? error.message : t("host.planModeFailed")); }
        await postState();
        return;
      }
      case "build": {
        await this.deps.buildPlan(doc.path);
        return;
      }
      case "addSelectionToChat": {
        const { lineEnd, lineStart, text } = intent.data;
        const lineRange =
          typeof lineStart === "number" && typeof lineEnd === "number"
            ? { lineEnd, lineStart }
            : undefined;
        await this.deps.addSelectionToChat(doc.path, text, lineRange);
        return;
      }
    }
  }

  private async fetchModelCatalog(): Promise<{
    ids: string[];
    modelDetails: Record<string, PlanPreviewModelInfo>;
  }> {
    const empty = { ids: [], modelDetails: {} };
    try {
      const init = await this.deps.ensureInitialized();
      if (!hasServeCapability(init, SERVE_CAPABILITY_LIST_MODELS)) {
        return empty;
      }
      const response = await this.deps.messenger
        .sendListModels()
        .catch(() => null);
      if (!response || !response.success) {
        return empty;
      }
      const catalog = parseModelCatalog(response.payload);
      return { ids: catalog.ids, modelDetails: catalog.modelDetails };
    } catch {
      return empty;
    }
  }

  private renderHtml(webview: vscode.Webview): string {
    const distRoot = path.join(this.deps.extensionUri.fsPath, "gui", "dist");
    const assets = resolveWebviewEntryAssets(distRoot, "plan.html", "plan.js");
    if (assets.scripts.length === 0) {
      return `<!DOCTYPE html>
<html lang="${getLocale()}">
  <body>
    <pre>Tomcat plan preview assets are missing. Run \`npm run build\` in \`tomcat-vscode-ext\` first.</pre>
  </body>
</html>`;
    }
    const nonce = getNonce();
    const styleTags = assets.stylesheets
      .map(
        (file) =>
          `<link rel="stylesheet" href="${webview.asWebviewUri(vscode.Uri.file(file)).toString()}" />`,
      )
      .join("\n    ");
    const scriptTags = assets.scripts
      .map(
        (file) =>
          `<script nonce="${nonce}" type="module" src="${webview.asWebviewUri(vscode.Uri.file(file)).toString()}"></script>`,
      )
      .join("\n    ");
    return `<!DOCTYPE html>
<html lang="${getLocale()}">
  <head>
    <meta charset="UTF-8" />
    <meta
      http-equiv="Content-Security-Policy"
      content="default-src 'none'; img-src ${webview.cspSource} data:; font-src ${webview.cspSource}; style-src ${webview.cspSource} 'unsafe-inline'; script-src 'nonce-${nonce}' 'strict-dynamic';"
    />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    ${styleTags}
    <title>Tomcat ${t("plan.preview")}</title>
  </head>
  <body class="tc-plan-webview">
    <div id="root"></div>
    ${scriptTags}
  </body>
</html>`;
  }
}
