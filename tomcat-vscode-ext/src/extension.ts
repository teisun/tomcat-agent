import * as fs from "node:fs/promises";
import { editorSearchPath } from "./serveClient/editorSearchPath";
import { resolvePlanPath } from "./shared/homePath";
import * as path from "node:path";
import { execFile, type ExecFileOptionsWithStringEncoding } from "node:child_process";
import { promisify } from "node:util";
import * as vscode from "vscode";
import { getLocale, normalizeLocale, setLocale, subscribeLocale, t, type MessageKey } from "./shared/i18n";

import {
  TOMCAT_ADD_FILE_TO_CHAT_COMMAND,
  TOMCAT_ADD_SELECTION_TO_CHAT_COMMAND,
  TOMCAT_FOCUS_WEBVIEW_COMMAND,
  TEST_DEFAULT_CWD_ENV,
  TEST_EXTRA_ARGS_ENV,
  TEST_INFO_ACTION_ENV,
  TEST_SUPPRESS_EXIT_PROMPT_ENV,
  TEST_WARNING_ACTION_ENV,
  TOMCAT_CONFIG_SECTION,
  TOMCAT_EXECUTABLE_NAME,
  TOMCAT_LIST_SESSIONS_COMMAND,
  TOMCAT_NEW_SESSION_COMMAND,
  TOMCAT_OPEN_SETTINGS_COMMAND,
  TOMCAT_PLAN_ADD_SELECTION_TO_CHAT_COMMAND,
  TOMCAT_PLAN_BUILD_COMMAND,
  TOMCAT_PLAN_CAN_BUILD_CONTEXT_KEY,
  TOMCAT_PLAN_SELECT_BUILD_MODEL_COMMAND,
  TOMCAT_PLAN_TOOLBAR_STYLE_SETTING,
  TOMCAT_PLAN_VIEW_AS_MARKDOWN_COMMAND,
  TOMCAT_PLAN_VIEW_AS_PREVIEW_COMMAND,
  TOMCAT_RESTART_COMMAND,
  TOMCAT_WEBVIEW_CONTAINER_ID,
  TOMCAT_WEBVIEW_ID,
} from "./constants";
import {
  resolveTomcatExecutable,
  userExecutablePath,
  type ResolvedTomcatExecutable,
} from "./config/resolveTomcatExecutable";
import { installUserCli } from "./config/installUserCli";
import { VsCodeIde } from "./ide/VsCodeIde";
import {
  hasAnyModelAdminCapability,
  initializeServe,
  type InitializeResult,
} from "./serveClient/initialize";
import {
  ServeConnectionSupervisor,
  summarizeServeFailure,
  type ServeConnectionFailure,
} from "./serveClient/ServeConnectionSupervisor";
import {
  SessionRouter,
  type SessionHistoryPayload,
  type SessionStatePayload,
} from "./serveClient/sessionRouter";
import { TomcatMessenger, type ControlRequestHandler } from "./serveClient/TomcatMessenger";
import { ProjectTrustPrompt } from "./ui/ProjectTrustPrompt";
import type { ServeEvent } from "./serveClient/wire";
import {
  createHostFrameMessageId,
  type HostEventFrameContent,
  type WebviewDomAction,
  type WebviewIntent,
} from "./ui/webview/protocol";
import {
  buildSelectionReference,
  buildSelectionReferenceFromParts,
  resolveUriToFileReference,
} from "./ui/webview/contextReferences";
import { consumeHostRestart, reopenStaleTabs, type Reopener } from "./ui/hostRestart";
import {
  SETTINGS_VIEW_TYPE,
  SettingsPanel,
  type SettingsDomSnapshot,
} from "./ui/settings/SettingsPanel";
import type {
  ImagePreviewDomAction,
  ImagePreviewDomSnapshot,
} from "./shared/imagePreviewProtocol";
import type {
  SettingsIntent,
  SettingsRoute,
  SettingsStateSnapshot,
} from "./shared/settingsProtocol";
import type {
  PlanPreviewDomAction,
  PlanPreviewDomSnapshot,
} from "./shared/planPreviewProtocol";
import { ImagePreviewPanel } from "./ui/imagePreview/ImagePreviewPanel";
import {
  type PlanActivePanelInfo,
  PLAN_PREVIEW_VIEW_TYPE,
  PlanPreviewEditorProvider,
} from "./ui/planPreview/PlanPreviewEditorProvider";
import { PLAN_PREVIEW_EDITOR_OPTIONS } from "./ui/planPreview/registrationOptions";
import { TomcatWebviewViewProvider } from "./ui/webview/provider";

export type { WebviewIntent } from "./ui/webview/protocol";

let disposeRuntime: (() => Promise<void>) | undefined;
const execFileAsync = promisify(execFile);
const RETRY_CONNECTION_ACTION: MessageKey = "host.action.retry";
const OPEN_GUIDE_ACTION: MessageKey = "host.action.guide";
const VIEW_LOGS_ACTION: MessageKey = "host.action.logs";
const OPEN_SETTINGS_ACTION: MessageKey = "host.action.settings";

type PromptRecord = {
  actions: string[];
  message: string;
  severity: "info" | "warning";
};

type BootstrapFailure = {
  error: Error;
  kind: "bootstrap";
  stderr: string;
};

export interface ObservedEventFilter {
  sessionId?: string;
  textIncludes?: string;
  timeoutMs?: number;
  type?: ServeEvent["type"];
}

export interface TomcatExtensionApi {
  __testing: {
    captureSettingsDom(): Promise<SettingsDomSnapshot>;
    captureImagePreviewDom(): Promise<ImagePreviewDomSnapshot>;
    captureWebviewDom(): Promise<{
      activeSessionId: string | null;
      answerCardCount: number;
      answerOutcomes: string[];
      approvalCount: number;
      composerControlMetrics: Record<
        string,
        {
          top: number;
          width: number;
          left: number;
          right: number;
        }
      >;
      composerFooterPlanStatus: string | null;
      composerPlanStatusInBarCount: number;
      composerRowCount: number;
      composerText?: string | null;
      ctxLabel: string | null;
      disabledTestIds: string[];
      expandedThinkingCount: number;
      expandedToolTitles: string[];
      fileChipTopWithinStream: number | null;
      fileChipVisible: boolean;
      historyLoaderVisible: boolean;
      historyAttachmentThumbCount: number;
      html: string;
      jumpToLatestVisible: boolean;
      planCardTopWithinStream: number | null;
      latestUserTopWithinStream: number | null;
      messageTexts: string[];
      modelDropdownBottom: number | null;
      modelDropdownFullyVisible: boolean;
      modelDropdownHeight: number;
      modelDropdownLeft: number | null;
      modelDropdownRight: number | null;
      modelDropdownTop: number | null;
      overflowAnchor: string | null;
      pendingAttachmentStripClientWidth: number;
      pendingAttachmentStripOverflowing: boolean;
      pendingAttachmentStripScrollWidth: number;
      pendingAttachmentThumbCount: number;
      sessionTabs: string[];
      sessionGroupHeaders: string[];
      sessionMoreButtons: string[];
      stickyPromptText: string | null;
      streamMetrics: {
        clientHeight: number;
        distanceFromBottom: number;
        scrollHeight: number;
        scrollTop: number;
      };
      timelineKinds: string[];
      toolBodyMetrics: Array<{
        clientHeight: number;
        expanded: boolean;
        scrollHeight: number;
        title: string;
      }>;
      toolTitles: string[];
      assistantResponseGroups: number;
      assistantClickablePathCount: number;
      assistantCodeCardCount: number;
      groupFoldTitles: string[];
      userPromptPill: boolean;
      assistantNoCard: boolean;
      planCardCount: number;
      planFooterSameRow: boolean;
      planCardTodoCountText: string | null;
      planCardTitleText: string | null;
      planNoticeReplayed: boolean;
      planStateText: string | null;
      progressRow: boolean;
      loadingShimmerCount: number;
      planTodos: number;
      standaloneThinkingTitles: string[];
      todoWidgetExpanded: boolean;
      todoWidgetItemCount: number;
      todoWidgetTitle: string | null;
      todoWidgetVisible: boolean;
      toolRowFlat: boolean;
      toolRowExpandable: boolean;
      ellipsisAboveGroupHeader: boolean;
      leftGuideLine: boolean;
      toolRowCount: number;
      toolCardCount: number;
      actionToolRowCount: number;
      editDiffBadgeCount: number;
      commandBlockCount: number;
      fileChipOpen: boolean;
      sessionTitleUpdated: boolean;
    }>;
    clearObservedEvents(): void;
    clearObservedFileOpens(): void;
    clearObservedWebviewErrors(): void;
    createFreshWebviewSession(cwd?: string | null): Promise<string>;
    dispatchImagePreviewDomAction(action: ImagePreviewDomAction): Promise<void>;
    executeCommand(command: string, ...args: unknown[]): Thenable<unknown>;
    focusWebview(): Promise<void>;
    getObservedEvents(): ServeEvent[];
    getObservedFileOpens(): Array<{ line?: number; path: string }>;
    getObservedWebviewErrors(): ReturnType<
      TomcatWebviewViewProvider["getObservedWebviewErrors"]
    >;
    getPromptHistory(): PromptRecord[];
    getResolvedExecutable(): Promise<ResolvedTomcatExecutable>;
    getServeProcessId(): number | undefined;
    getLastContextSearchIntent(): Extract<
      WebviewIntent,
      { type: "searchContext" }
    > | null;
    getSessionState(
      sessionId?: string,
    ): Promise<Awaited<ReturnType<SessionRouter["getState"]>>>;
    getSettingsPanelState(): {
      route: SettingsRoute;
      state: SettingsStateSnapshot;
      visible: boolean;
      webviewReady: boolean;
    };
    getAttachmentDiagnostics(): ReturnType<
      TomcatWebviewViewProvider["getAttachmentDiagnostics"]
    >;
    getWebviewState(): ReturnType<TomcatWebviewViewProvider["currentState"]>;
    hydrateWebviewHistory(payload: SessionHistoryPayload): Promise<void>;
    applyWebviewSessionState(payload: SessionStatePayload): Promise<void>;
    injectServeEvent(event: ServeEvent): Promise<void>;
    listSessions(
      scope?: Parameters<SessionRouter["listSessions"]>[0],
    ): Promise<Awaited<ReturnType<SessionRouter["listSessions"]>>>;
    reloadWebview(): Promise<void>;
    restartServe(): Promise<void>;
    sendSettingsDomAction(action: {
      kind: "clickTestId" | "setInputValue";
      testId?: string;
      value?: string;
    }): Promise<void>;
    sendWebviewDomAction(action: WebviewDomAction): Promise<void>;
    sendWebviewHostEvent(content: HostEventFrameContent): Promise<void>;
    sendWebviewIntent(
      intent: Exclude<WebviewIntent, { type: "__test.dom_snapshot" }>,
    ): Promise<void>;
    sendSettingsIntent(intent: SettingsIntent): Promise<void>;
    setOpenDialogHandler(
      handler:
        | ((
            options: vscode.OpenDialogOptions,
          ) =>
            | Thenable<readonly vscode.Uri[] | undefined>
            | readonly vscode.Uri[]
            | undefined)
        | undefined,
    ): void;
    waitForEvent(filter: ObservedEventFilter): Promise<ServeEvent>;
    waitForWebviewReady(timeoutMs?: number): Promise<void>;
    openPlanPreview(planPath: string): Promise<void>;
    capturePlanPreviewDom(planPath: string): Promise<PlanPreviewDomSnapshot>;
    dispatchPlanPreviewDomAction(
      planPath: string,
      action: PlanPreviewDomAction,
    ): Promise<void>;
  };
}

function getEnvOverride(name: string): string | undefined {
  const value = process.env[name];
  return value && value.trim() ? value.trim() : undefined;
}

function matchesObservedEvent(
  event: ServeEvent,
  filter: ObservedEventFilter,
): boolean {
  if (filter.type && event.type !== filter.type) {
    return false;
  }
  if (filter.sessionId && event.sessionId !== filter.sessionId) {
    return false;
  }
  if (
    filter.textIncludes &&
    !JSON.stringify(event).includes(filter.textIncludes)
  ) {
    return false;
  }
  return true;
}

const CODELENS_REFRESH_DEBOUNCE_MS = 150;

export class TomcatSelectionCodeLensProvider
  implements vscode.CodeLensProvider, vscode.Disposable
{
  private readonly changeEmitter = new vscode.EventEmitter<void>();
  private readonly stopLocale = subscribeLocale(() => this.refresh());

  readonly onDidChangeCodeLenses = this.changeEmitter.event;

  dispose(): void {
    this.stopLocale();
    this.changeEmitter.dispose();
  }

  refresh(): void {
    this.changeEmitter.fire();
  }

  provideCodeLenses(document: vscode.TextDocument): vscode.CodeLens[] {
    const editor = vscode.window.activeTextEditor;
    if (!editor || editor.document.uri.toString() !== document.uri.toString()) {
      return [];
    }
    const reference = buildSelectionReference(editor);
    if (!reference) {
      return [];
    }
    return [
      new vscode.CodeLens(
        new vscode.Range(
          editor.selection.start.line,
          0,
          editor.selection.start.line,
          0,
        ),
        {
        command: TOMCAT_ADD_SELECTION_TO_CHAT_COMMAND,
        title: t("host.addSelection"),
        },
      ),
    ];
  }
}

function getTomcatConfiguration(): vscode.WorkspaceConfiguration {
  return vscode.workspace.getConfiguration(TOMCAT_CONFIG_SECTION);
}

function isTomcatPathConfigured(): boolean {
  const inspect = getTomcatConfiguration().inspect<string>("path");
  return (
    inspect?.globalValue !== undefined ||
    inspect?.workspaceFolderValue !== undefined ||
    inspect?.workspaceValue !== undefined
  );
}

function getTomcatExtraArgs(): string[] {
  const envValue = getEnvOverride(TEST_EXTRA_ARGS_ENV);
  if (!envValue) {
    return getTomcatConfiguration().get<string[]>("serve.extraArgs", []);
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(envValue);
  } catch (error) {
    throw new Error(`Invalid ${TEST_EXTRA_ARGS_ENV}: ${String(error)}`);
  }

  if (
    !Array.isArray(parsed) ||
    !parsed.every((entry) => typeof entry === "string")
  ) {
    throw new Error(`${TEST_EXTRA_ARGS_ENV} must be a JSON string array`);
  }

  return parsed;
}

function shouldSuppressExitPrompt(): boolean {
  return process.env[TEST_SUPPRESS_EXIT_PROMPT_ENV] === "1";
}

function autoSelectedPromptAction(
  severity: PromptRecord["severity"],
  actions: readonly MessageKey[],
): MessageKey | undefined {
  const envName =
    severity === "info" ? TEST_INFO_ACTION_ENV : TEST_WARNING_ACTION_ENV;
  const configured = process.env[envName]?.trim();
  return actions.find(action => action === configured);
}

export async function showPromptMessage(
  promptHistory: PromptRecord[],
  severity: PromptRecord["severity"],
  message: string,
  actions: MessageKey[] = [],
): Promise<MessageKey | undefined> {
  const items = actions.map(id => ({ id, title: t(id) }));
  promptHistory.push({ actions: items.map(item => item.title), message, severity });
  const autoSelected = autoSelectedPromptAction(severity, actions);
  if (autoSelected) return autoSelected;
  if (shouldSuppressExitPrompt()) return undefined;
  const selected = severity === "info"
    ? await vscode.window.showInformationMessage(message, ...items)
    : await vscode.window.showWarningMessage(message, ...items);
  return selected?.id;
}

export const nativeConfirmationHandler: ControlRequestHandler = async (frame, controlContext) => {
  const request = frame.payload && typeof frame.payload === "object"
    ? frame.payload as Record<string, unknown>
    : null;
  const suggestedRoot = typeof request?.suggestedRoot === "string" ? request.suggestedRoot : undefined;
  const preview = typeof request?.preview === "string" ? request.preview : t("host.protectedOperation");
  const allowOnce = { title: t("host.allowOnce") };
  const allowRoot = { title: t("host.allowFolder") };
  const choice = await vscode.window.showWarningMessage(
    typeof request?.source === 'string' ? t('host.workerApproval', {name:request.source}) : preview,
    typeof request?.source === 'string' ? { modal: true, detail: preview } : { modal: true },
    allowOnce,
    ...(suggestedRoot ? [allowRoot] : []),
  );
  if (controlContext.signal.aborted) {
    return { kind: "cancel", payload: { reason: "host_disconnected" } };
  }
  if (choice === allowOnce) {
    return { kind: "response", payload: { decision: "allow_once" }, sessionId: frame.sessionId };
  }
  if (choice === allowRoot && suggestedRoot) {
    return { kind: "response", payload: { decision: "allow_and_persist_root", root: suggestedRoot }, sessionId: frame.sessionId };
  }
  return { kind: "response", payload: { decision: "deny" }, sessionId: frame.sessionId };
};

async function showInformationMessage(
  promptHistory: PromptRecord[],
  message: string,
): Promise<void> {
  await showPromptMessage(promptHistory, "info", message);
}

async function showWarningMessage(
  promptHistory: PromptRecord[],
  message: string,
): Promise<void> {
  await showPromptMessage(promptHistory, "warning", message);
}

function getDefaultCwd(): string | undefined {
  const envOverride = getEnvOverride(TEST_DEFAULT_CWD_ENV);
  if (envOverride) {
    return envOverride;
  }

  const configured = getTomcatConfiguration().get<string>("session.defaultCwd");
  if (configured && configured.trim()) {
    return configured.trim();
  }

  return vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
}

async function selectConnectorWorkspaceRoot(): Promise<string | null> {
  const folders = vscode.workspace.workspaceFolders ?? [];
  if (folders.length === 0) {
    return null;
  }
  if (folders.length === 1) {
    return folders[0].uri.fsPath;
  }
  const selected = await vscode.window.showWorkspaceFolderPick({
    placeHolder: t("host.selectWorkspace"),
  });
  return selected?.uri.fsPath ?? null;
}

function bundledExecutableName(
  platform: NodeJS.Platform = process.platform,
): string {
  return platform === "win32" ? "tomcat.exe" : "tomcat";
}

function bundledExecutableCandidate(extensionPath: string): string {
  return path.join(extensionPath, "bin", bundledExecutableName());
}

async function clearMacQuarantine(targetPath: string): Promise<void> {
  if (process.platform !== "darwin") {
    return;
  }
  try {
    await execFileAsync("xattr", ["-dr", "com.apple.quarantine", targetPath]);
  } catch {
    // Best-effort only. Browser-downloaded binaries may carry quarantine flags.
  }
}

function isReadonlyExecutableError(error: unknown): boolean {
  if (!error || typeof error !== "object") {
    return false;
  }
  const code =
    "code" in error ? String((error as { code?: unknown }).code ?? "") : "";
  return code === "EPERM" || code === "EROFS";
}

async function ensureBundledExecutable(
  context: vscode.ExtensionContext,
  candidatePath: string,
): Promise<string> {
  try {
    await fs.access(candidatePath);
  } catch {
    return candidatePath;
  }

  try {
    if (process.platform !== "win32") {
      await fs.chmod(candidatePath, 0o755);
      await clearMacQuarantine(candidatePath);
    }
    return candidatePath;
  } catch (error) {
    if (!isReadonlyExecutableError(error)) {
      return candidatePath;
    }
  }

  const fallbackDir = context.globalStorageUri.fsPath;
  const fallbackPath = path.join(fallbackDir, path.basename(candidatePath));
  await fs.mkdir(fallbackDir, { recursive: true });
  await fs.copyFile(candidatePath, fallbackPath);
  if (process.platform !== "win32") {
    await fs.chmod(fallbackPath, 0o755);
    await clearMacQuarantine(fallbackPath);
  }
  return fallbackPath;
}

export async function openExtensionGuide(
  context: vscode.ExtensionContext,
  section?: "multica",
): Promise<void> {
  // vsce normalizes the published README to readme.md; source checkouts keep README.md.
  const chinese = section === "multica" && getLocale() === "zh-CN";
  let guidePath = path.join(context.extensionPath, chinese ? "README.zh.md" : "readme.md");
  try {
    await fs.access(guidePath);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    guidePath = path.join(context.extensionPath, "README.md");
  }
  const document = await vscode.workspace.openTextDocument(vscode.Uri.file(guidePath));
  if (section === "multica") {
    const line = document.getText().split(/\r?\n/).findIndex(text => text.startsWith("## Multica "));
    if (line >= 0) {
      await vscode.window.showTextDocument(document, { preview: true, selection: new vscode.Range(line, 0, line, 0) });
      return;
    }
  }
  await vscode.window.showTextDocument(document, { preview: true });
}

/** One in-flight CLI call per window; dismissing a notification never gates the next command. */
export function multicaAction(
  context: vscode.ExtensionContext,
  history: PromptRecord[],
  installation: Promise<void>,
  run: (file: string, args: string[], options: ExecFileOptionsWithStringEncoding) => Promise<{ stdout: string }> = execFileAsync,
  platform = process.platform,
): () => Promise<void> {
  let busy = false;
  return async () => {
    if (busy) return;
    if (vscode.env.remoteName || (platform !== "darwin" && platform !== "win32")) {
      void showWarningMessage(history, t("host.multica.local"));
      return;
    }
    busy = true;
    try {
      await installation;
      const file = userExecutablePath(platform, process.env);
      if (!file || !path.isAbsolute(file)) throw new Error("Missing user CLI");
      const { stdout } = await run(file, ["multica"], {
        timeout: platform === "win32" ? 30_000 : 10_000,
        windowsHide: true, encoding: "utf8", env: { ...process.env, TOMCAT__UI__LANGUAGE: getLocale() },
      });
      const summary = stdout.split(/\r?\n/, 1)[0].trim();
      if (!summary) throw new Error("Missing CLI result");
      void showPromptMessage(history, "info", summary, ["host.multica.steps"])
        .then(action => action === "host.multica.steps" ? openExtensionGuide(context, "multica") : undefined)
        .catch(() => showWarningMessage(history, t("host.multica.check")));
    } catch (error) {
      const { killed, stderr } = error as { killed?: boolean; stderr?: string };
      const detail = stderr?.split(/\r?\n/, 1)[0].trim();
      void showWarningMessage(history, killed ? t("host.multica.check") : detail || t("host.multica.unavailable"));
    } finally {
      busy = false;
    }
  };
}

async function resolveExecutable(): Promise<ResolvedTomcatExecutable> {
  return resolveTomcatExecutable({
    configuredPath: getTomcatConfiguration().get<string>(
      "path",
      TOMCAT_EXECUTABLE_NAME,
    ),
    pathWasConfigured: isTomcatPathConfigured(),
  });
}

function appendOutput(
  output: vscode.OutputChannel,
  prefix: string,
  message: string,
): void {
  for (const line of message.split(/\r?\n/)) {
    if (!line.trim()) {
      continue;
    }
    output.appendLine(`[${prefix}] ${line}`);
  }
}

export function reopenerForHostRestart(settingsPanel: Pick<SettingsPanel, "reveal">): Reopener {
  return tab => {
    const { input } = tab;
    if (input instanceof vscode.TabInputCustom && input.viewType === PLAN_PREVIEW_VIEW_TYPE) {
      const options = { viewColumn: tab.group.viewColumn, preserveFocus: true, preview: tab.isPreview };
      return () => vscode.commands.executeCommand("vscode.openWith", input.uri, PLAN_PREVIEW_VIEW_TYPE, options);
    }
    // Panel tabs can report VS Code's internal "mainThreadWebview-" prefix.
    if (input instanceof vscode.TabInputWebview &&
        (input.viewType === SETTINGS_VIEW_TYPE || input.viewType === `mainThreadWebview-${SETTINGS_VIEW_TYPE}`)) {
      const column = tab.group.viewColumn;
      return async () => settingsPanel.reveal("general", undefined, column);
    }
    return undefined;
  };
}

export async function activate(
  context: vscode.ExtensionContext,
): Promise<TomcatExtensionApi> {
  setLocale(normalizeLocale(vscode.env.language ?? "en"));
  await vscode.commands.executeCommand("setContext", "tomcat.chatView.rebuilding", false);
  const output = vscode.window.createOutputChannel("Tomcat");
  const ide = new VsCodeIde();
  const observedFileOpens: Array<{ line?: number; path: string }> = [];
  const promptHistory: PromptRecord[] = [];
  let disposeEventProbe: (() => void) | undefined;
  const rawShowFile = ide.showFile.bind(ide);
  ide.showFile = async (displayPath: string, line?: number) => {
    await rawShowFile(displayPath, line);
    observedFileOpens.push({ line, path: displayPath });
  };
  const installation = ensureBundledExecutable(context, bundledExecutableCandidate(context.extensionPath))
    .then(executable => installUserCli(executable, message => appendOutput(output, "cli-install", message)))
    .catch(error => appendOutput(output, "cli-install", `${new Date().toISOString()} Failed to prepare bundled CLI: ${String(error)}`));
  let resolvedExecutable: ResolvedTomcatExecutable = {
    executable: TOMCAT_EXECUTABLE_NAME, found: false, source: "default",
  };

  const messenger = new TomcatMessenger({
    env: { ...await editorSearchPath(vscode.env.appRoot), TOMCAT_HOST_LOCALE: vscode.env.language ?? "en" },
    cwd: getDefaultCwd(),
    executable: resolvedExecutable.executable,
    extraArgs: getTomcatExtraArgs(),
    logger: {
      debug: (message) => appendOutput(output, "debug", message),
      error: (message) => appendOutput(output, "error", message),
      info: (message) => appendOutput(output, "info", message),
      warn: (message) => appendOutput(output, "warn", message),
    },
  });
  const sessionRouter = new SessionRouter(messenger, getDefaultCwd);

  let webviewProvider!: TomcatWebviewViewProvider;
  let hasEstablishedConnection = false;
  let hasFailedConnection = false;
  let supervisor!: ServeConnectionSupervisor;
  let warnedExecutable: string | undefined;

  const openTomcatPathSettings = async (): Promise<void> => {
    await vscode.commands.executeCommand(
      "workbench.action.openSettings",
      `${TOMCAT_CONFIG_SECTION}.path`,
    );
  };

  const maybeShowExecutableWarning = async (): Promise<void> => {
    if (resolvedExecutable.found) {
      warnedExecutable = undefined;
      return;
    }
    if (warnedExecutable === resolvedExecutable.executable) {
      return;
    }
    warnedExecutable = resolvedExecutable.executable;

    const selection = await showPromptMessage(
      promptHistory,
      "warning",
      t("host.cliMissing"),
      [OPEN_GUIDE_ACTION, OPEN_SETTINGS_ACTION],
    );
    if (selection === OPEN_GUIDE_ACTION) {
      await openExtensionGuide(context);
      return;
    }
    if (selection === OPEN_SETTINGS_ACTION) {
      await openTomcatPathSettings();
    }
  };

  const showConnectionFailure = async (
    failure: ServeConnectionFailure | BootstrapFailure,
  ): Promise<void> => {
    if (failure.kind === "executable_missing") {
      await maybeShowExecutableWarning();
      return;
    }
    // A visible chat panel already shows the failure with the same actions.
    if (webviewProvider?.isViewVisible()) return;
    const bootstrapFailed = failure.kind === "bootstrap";
    const title = bootstrapFailed
      ? t("host.failure.bootstrap")
      : failure.kind === "handshake_timeout"
      ? t("host.failure.timeout")
      : t("host.failure.start");
    const detail = summarizeServeFailure(failure);
    const selection = await showPromptMessage(
      promptHistory,
      "warning",
      detail ? t("host.failure.detail", { title, detail }) : title,
      [RETRY_CONNECTION_ACTION, VIEW_LOGS_ACTION],
    );
    if (selection === RETRY_CONNECTION_ACTION) {
      if (bootstrapFailed) {
        void webviewProvider.retryBootstrap().catch(() => undefined);
      } else {
        void supervisor.reconnect().catch(() => undefined);
      }
    } else if (selection === VIEW_LOGS_ACTION) {
      output.show(true);
    }
  };

  const applyRuntimeConfiguration = async (): Promise<void> => {
    await installation;
    resolvedExecutable = await resolveExecutable();
    messenger.updateOptions({
      cwd: getDefaultCwd(),
      executable: resolvedExecutable.executable,
      extraArgs: getTomcatExtraArgs(),
    });
    appendOutput(
      output,
      "info",
      `tomcat executable: ${resolvedExecutable.executable} (${resolvedExecutable.source})`,
    );
    void maybeShowExecutableWarning();
  };

  const runtimeReady = applyRuntimeConfiguration();
  void runtimeReady.catch(error => appendOutput(output, "error", `runtime configuration: ${String(error)}`));

  supervisor = new ServeConnectionSupervisor({
    initialize: (timeoutMs) => initializeServe(messenger, timeoutMs),
    isExecutableAvailable: () => resolvedExecutable.found,
    messenger,
  });
  const projectTrustPrompt = new ProjectTrustPrompt({
    getDefaultCwd,
    messenger,
    confirm: async (root) => {
      const trustChoice: { title: string; isCloseAffordance?: boolean } = { title: t("host.trust") };
      const choice = await vscode.window.showWarningMessage(
        t("host.trustQuestion"),
        { modal: true, detail: root },
        trustChoice,
        { title: t("host.notNow"), isCloseAffordance: true },
      );
      return choice === trustChoice;
    },
    reportError: (error, visible) => {
      appendOutput(output, "error", `project trust: ${String(error)}`);
      if (visible) void vscode.window.showErrorMessage(t("host.trustFailed", { detail: String(error) }));
    },
  });
  const supervisorStateSubscription = supervisor.onStateChange((state) => {
    appendOutput(
      output,
      "debug",
      `serve connection: ${state.phase} (attempt ${state.attempt})`,
    );
    if (state.status !== "ready") {
      sessionRouter.clearBootstrapSessionId();
    }
    if (webviewProvider) {
      if (state.phase === "starting") webviewProvider.prepareForServeReconnect();
      void webviewProvider.setServeConnectionState(state.status, state.failure ? {
        kind: state.failure.kind,
        detail: summarizeServeFailure(state.failure),
      } : undefined);
    }
    if (state.phase === "ready" && state.result) {
      if (state.result.uiPreferences) setLocale(state.result.uiPreferences.effective);
      if (state.result.sessionId) {
        sessionRouter.setBootstrapSessionId(state.result.sessionId);
      }
      const reconnected = hasEstablishedConnection || hasFailedConnection;
      hasEstablishedConnection = true;
      void projectTrustPrompt.onServeReady(state.result);
      if (reconnected && webviewProvider) {
        void webviewProvider.refreshAfterServeRestart()
          .finally(() => planPreviewProvider?.refreshAll())
          .catch((error: unknown) => appendOutput(output, "error", `reconnect refresh: ${String(error)}`));
      }
      return;
    }
    if (state.phase === "fatal" && state.failure) {
      hasFailedConnection = true;
      appendOutput(
        output,
        "error",
        `serve connection failed: ${state.failure.error.message}`,
      );
      void showConnectionFailure(state.failure);
    }
  });

  const ensureInitialized = async (): Promise<InitializeResult> => {
    await runtimeReady;
    const result = await supervisor.whenReady();
    if (result.sessionId) {
      sessionRouter.setBootstrapSessionId(result.sessionId);
    }
    return result;
  };

  let testOpenDialogHandler:
    | ((
        options: vscode.OpenDialogOptions,
      ) =>
        | Thenable<readonly vscode.Uri[] | undefined>
        | readonly vscode.Uri[]
        | undefined)
    | undefined;
  let settingsPanel: SettingsPanel;
  let planPreviewProvider!: PlanPreviewEditorProvider;
  const extensionPackage = context.extension.packageJSON as {
    tomcat?: {
      bundledCliVersion?: unknown;
    };
    version?: unknown;
  };
  const extensionVersion =
    typeof extensionPackage.version === "string"
      ? extensionPackage.version
      : null;
  const expectedCliVersion =
    typeof extensionPackage.tomcat?.bundledCliVersion === "string"
      ? extensionPackage.tomcat.bundledCliVersion
      : null;
  webviewProvider = new TomcatWebviewViewProvider({
    extensionMode: context.extensionMode,
    // Workspace-scoped: the attachment directory follows the tomcat data dir, which can
    // differ per workspace, and a wrong remembered path would grant the wrong root.
    attachmentRootMemento: context.workspaceState,
    sessionPinStorage: context.workspaceState,
    draftStorage: context,
    extensionUri: context.extensionUri,
    getDefaultCwd,
    ide,
    initialize: ensureInitialized,
    messenger,
    openExternal: async (href) => {
      await vscode.env.openExternal(vscode.Uri.parse(href));
    },
    openSettings: (route,role) => settingsPanel.reveal(route ?? "general",role),
    reconnectServe: async () => { await runtimeReady; await supervisor.reconnect(); },
    restartServe: async () => { await vscode.commands.executeCommand(TOMCAT_RESTART_COMMAND); },
    enableMultica: multicaAction(context, promptHistory, installation),
    showConnectionLogs: () => output.show(true),
    refreshPlanPreview: (planId, path, state) =>
      planPreviewProvider.refreshFromServeEvent(planId, path, state),
    sessionRouter,
    reportBootstrapFailure: (error) => {
      appendOutput(output, "error", `serve bootstrap failed: ${error.message}`);
      void showConnectionFailure({
        error,
        kind: "bootstrap",
        stderr: "",
      });
    },
    showOpenDialog: (options) =>
      testOpenDialogHandler?.(options) ?? vscode.window.showOpenDialog(options),
  });
  void webviewProvider.setServeConnectionState(supervisor.currentState.status);
  settingsPanel = new SettingsPanel({
    ensureInitialized,
    showConnectionLogs: () => output.show(true),
    expectedCliVersion,
    extensionUri: context.extensionUri,
    extensionVersion,
    messenger,
    clearBuildModelPreference: async (modelId) => {
      const configuration = vscode.workspace.getConfiguration(TOMCAT_CONFIG_SECTION);
      if ((configuration.get<string>("plan.buildModel", "") ?? "") !== modelId) {
        return false;
      }
      await configuration.update(
        "plan.buildModel",
        "",
        vscode.ConfigurationTarget.Global,
      );
      await webviewProvider.syncBuildModel();
      return true;
    },
    onModelCatalogChanged: () => webviewProvider.refreshModelCatalog(),
    selectConnectorWorkspaceRoot,
  });
  context.subscriptions.push(supervisor.onStateChange((state) => {
    void settingsPanel.onServeConnectionChanged(state.phase === "ready");
  }));
  const projectTrustRefresh = projectTrustPrompt.onDidTrustProject(() => settingsPanel.onProjectTrusted());
  const selectionCodeLensProvider = new TomcatSelectionCodeLensProvider();
  let selectionCodeLensTimer: ReturnType<typeof setTimeout> | undefined;
  const scheduleSelectionCodeLensRefresh = () => {
    if (selectionCodeLensTimer) {
      clearTimeout(selectionCodeLensTimer);
    }
    selectionCodeLensTimer = setTimeout(() => {
      selectionCodeLensProvider.refresh();
    }, CODELENS_REFRESH_DEBOUNCE_MS);
  };

  const focusWebviewSurface = (): Promise<string | null> => webviewProvider.readySessionId(async () => {
    await vscode.commands.executeCommand(
      `workbench.view.extension.${TOMCAT_WEBVIEW_CONTAINER_ID}`,
    );
    try {
      await vscode.commands.executeCommand(`${TOMCAT_WEBVIEW_ID}.focus`);
    } catch {
      // Some host builds do not expose an auto-generated focus command for custom views.
    }
    webviewProvider.reveal();
  });

  planPreviewProvider = new PlanPreviewEditorProvider({
    addSelectionToChat: async (planPath, text, lineRange) => {
      const reference = buildSelectionReferenceFromParts(
        vscode.Uri.file(planPath),
        text,
        lineRange?.lineStart,
        lineRange?.lineEnd,
      );
      if (!reference) {
        return;
      }
      const sessionId = await focusWebviewSurface();
      if (!sessionId) {
        await showWarningMessage(
          promptHistory,
          t("host.sidebarNotReady"),
        );
        return;
      }
      await webviewProvider.postInsertReference(sessionId, reference);
    },
    buildPlan: async (planId) => {
      const sessionId = await focusWebviewSurface();
      if (!sessionId) {
        await showWarningMessage(promptHistory, t("host.sidebarNotReady"));
        return;
      }
      await webviewProvider.buildPlan(sessionId, planId);
    },
    ensureInitialized,
    ensureSession: focusWebviewSurface,
    extensionUri: context.extensionUri,
    getBuildModel: () =>
      vscode.workspace
        .getConfiguration(TOMCAT_CONFIG_SECTION)
        .get<string>("plan.buildModel", "") ?? "",
    getSessionModel: () => webviewProvider.activeSessionModel(),
    getSessionModelAndEffort: async () => {
      const sessionId = webviewProvider.currentState().activeSessionId;
      const state = sessionId ? await sessionRouter.getState(sessionId) : null;
      return state ? { model: state.model ?? "", thinkingLevel: state.thinkingLevel ?? null } : null;
    },
    messenger,
    openExternal: async (href) => {
      await vscode.env.openExternal(vscode.Uri.parse(href));
    },
    openFile: (filePath, line) => ide.showFile(filePath, line),
    setBuildModel: async (modelId) => {
      await vscode.workspace
        .getConfiguration(TOMCAT_CONFIG_SECTION)
        .update("plan.buildModel", modelId, vscode.ConfigurationTarget.Global);
    },
  });

  // Mirror the focused plan editor into a context key so the native title-bar
  // menu can gate the Build icon (canBuild).
  const applyPlanContextKeys = (info: PlanActivePanelInfo | null): void => {
    void vscode.commands.executeCommand(
      "setContext",
      TOMCAT_PLAN_CAN_BUILD_CONTEXT_KEY,
      info?.canBuild ?? false,
    );
  };
  const planContextSubscription =
    planPreviewProvider.onDidChangeActivePlan(applyPlanContextKeys);
  applyPlanContextKeys(planPreviewProvider.getActivePlanInfo());

  const planBuildCommand = vscode.commands.registerCommand(
    TOMCAT_PLAN_BUILD_COMMAND,
    async () => {
      await planPreviewProvider.runBuildForActive();
    },
  );
  const planSelectBuildModelCommand = vscode.commands.registerCommand(
    TOMCAT_PLAN_SELECT_BUILD_MODEL_COMMAND,
    async () => {
      const current =
        planPreviewProvider.getBuildModel() ||
        webviewProvider.activeSessionModel();
      const available = await planPreviewProvider.getAvailableModels();
      type ModelQuickPickItem = vscode.QuickPickItem & { modelId: string };
      const items: ModelQuickPickItem[] = available.map<ModelQuickPickItem>(
        (model) => ({
        description: model === current ? "$(check)" : undefined,
        label: model,
        modelId: model,
        }),
      );
      const picked = await vscode.window.showQuickPick(items, {
        placeHolder: t("host.selectBuildModel"),
        title: t("host.buildModelTitle"),
      });
      if (picked) {
        await planPreviewProvider.setBuildModel(picked.modelId);
      }
    },
  );
  const PLAN_FILE_SUFFIX = ".plan.md";
  // "Preview" runs from the native text editor: reopen the focused *.plan.md in
  // the custom preview editor.
  const planViewAsPreview = async (): Promise<void> => {
    const uri = vscode.window.activeTextEditor?.document.uri;
    if (!uri || !uri.fsPath.endsWith(PLAN_FILE_SUFFIX)) {
      return;
    }
    await vscode.commands.executeCommand(
      "vscode.openWith",
      uri,
      PLAN_PREVIEW_VIEW_TYPE,
    );
  };
  // "Markdown" runs from the custom preview editor: reopen the focused plan in
  // the plain native text editor (VS Code's `default` editor).
  const planViewAsMarkdown = async (): Promise<void> => {
    const path = planPreviewProvider.getActivePlanPath();
    if (!path) {
      return;
    }
    await vscode.commands.executeCommand(
      "vscode.openWith",
      vscode.Uri.file(path),
      "default",
    );
  };
  const planViewPreviewCommand = vscode.commands.registerCommand(
    TOMCAT_PLAN_VIEW_AS_PREVIEW_COMMAND,
    planViewAsPreview,
  );
  const planViewMarkdownCommand = vscode.commands.registerCommand(
    TOMCAT_PLAN_VIEW_AS_MARKDOWN_COMMAND,
    planViewAsMarkdown,
  );
  const planAddSelectionToChatCommand = vscode.commands.registerCommand(
    TOMCAT_PLAN_ADD_SELECTION_TO_CHAT_COMMAND,
    async () => {
      await planPreviewProvider.requestCaptureSelection();
    },
  );

  const askQuestionHandler = messenger.registerAskQuestionHandler(
    async (request, frame, context) => {
      return webviewProvider.askUser(request, frame.sessionId, context.signal);
    },
  );
  const confirmationHandler = messenger.registerControlRequestHandler(
    "confirmation",
    nativeConfirmationHandler,
  );

  const stderrSubscription = messenger.onStderr((chunk) => {
    appendOutput(output, "stderr", chunk);
  });
  const frameErrorSubscription = messenger.onFrameError((error) => {
    appendOutput(output, "frame", error.message);
  });
  const exitLoggingSubscription = messenger.onExit((event) => {
    appendOutput(
      output,
      "exit",
      `code=${String(event.code)} signal=${String(event.signal)} stderr=${event.stderr.trim()}`,
    );
    if (event.error) {
      appendOutput(output, "error", event.error.message);
    }
  });

  const restartCommand = vscode.commands.registerCommand(
    TOMCAT_RESTART_COMMAND,
    async () => {
      await applyRuntimeConfiguration();
      sessionRouter.clearBootstrapSessionId();
      const result = await supervisor.restartService();
      await showInformationMessage(
        promptHistory,
        t("host.serveRestarted", { id: result.sessionId ?? "n/a" }),
      );
    },
  );

  const newSessionCommand = vscode.commands.registerCommand(
    TOMCAT_NEW_SESSION_COMMAND,
    async () => {
      await ensureInitialized();
      const sessionId = await webviewProvider.beginNewSession();
      await showInformationMessage(
        promptHistory,
        t("host.sessionCreated", { id: sessionId ?? "unknown" }),
      );
    },
  );

  const listSessionsCommand = vscode.commands.registerCommand(
    TOMCAT_LIST_SESSIONS_COMMAND,
    async () => {
      await ensureInitialized();
      const payload = await sessionRouter.listSessions("disk");
      const sessionLines = payload.sessions.map((session) => {
        const busy = t(session.busy ? "host.busy" : "host.idle");
        const active =
          payload.activeSessionId === session.sessionId ? t("host.active") : "";
        return `${session.sessionId} - ${busy}${active}`;
      });
      await showInformationMessage(
        promptHistory,
        sessionLines.length > 0
          ? t("host.sessions", { list: sessionLines.join(", ") })
          : t("host.noSessions"),
      );
    },
  );
  const focusWebviewCommand = vscode.commands.registerCommand(
    TOMCAT_FOCUS_WEBVIEW_COMMAND,
    async () => {
      await focusWebviewSurface();
    },
  );
  const openSettingsCommand = vscode.commands.registerCommand(
    TOMCAT_OPEN_SETTINGS_COMMAND,
    (route?: SettingsRoute) => {
      // The settings shell must remain accessible even when Serve is unavailable.
      settingsPanel.reveal(route ?? "general");
    },
  );
  const addSelectionToChatCommand = vscode.commands.registerCommand(
    TOMCAT_ADD_SELECTION_TO_CHAT_COMMAND,
    async () => {
      const editor = vscode.window.activeTextEditor;
      if (!editor) {
        await showWarningMessage(
          promptHistory,
          t("host.selectEditor"),
        );
        return;
      }
      const reference = buildSelectionReference(editor);
      if (!reference) {
        await showWarningMessage(
          promptHistory,
          t("host.selectText"),
        );
        return;
      }
      const sessionId = await focusWebviewSurface();
      if (!sessionId) {
        await showWarningMessage(
          promptHistory,
          t("host.sidebarNotReady"),
        );
        return;
      }
      await webviewProvider.postInsertReference(sessionId, reference);
    },
  );
  const addFileToChatCommand = vscode.commands.registerCommand(
    TOMCAT_ADD_FILE_TO_CHAT_COMMAND,
    async (uri?: vscode.Uri, selectedUris?: vscode.Uri[]) => {
      const targets =
        Array.isArray(selectedUris) && selectedUris.length > 0
        ? selectedUris
        : uri
          ? [uri]
          : [];
      if (!targets.length) {
        await showWarningMessage(
          promptHistory,
          t("host.chooseFile"),
        );
        return;
      }
      const sessionId = await focusWebviewSurface();
      if (!sessionId) {
        await showWarningMessage(
          promptHistory,
          t("host.sidebarNotReady"),
        );
        return;
      }
      for (const target of targets) {
        const reference = await resolveUriToFileReference(target);
        await webviewProvider.postInsertReference(sessionId, reference);
      }
    },
  );
  const webviewRegistration = vscode.window.registerWebviewViewProvider(
    TOMCAT_WEBVIEW_ID,
    webviewProvider,
    {
      webviewOptions: {
        retainContextWhenHidden: true,
      },
    },
  );
  const planPreviewRegistration = vscode.window.registerCustomEditorProvider(
    PLAN_PREVIEW_VIEW_TYPE,
    planPreviewProvider,
    PLAN_PREVIEW_EDITOR_OPTIONS,
  );
  if (consumeHostRestart(context.workspaceState)) {
    context.subscriptions.push(reopenStaleTabs(reopenerForHostRestart(settingsPanel)));
  }
  const configurationSubscription = vscode.workspace.onDidChangeConfiguration(
    (event) => {
      if (
        event.affectsConfiguration(`${TOMCAT_CONFIG_SECTION}.plan.buildModel`)
      ) {
        void webviewProvider.syncBuildModel().catch(() => undefined);
      }
      if (
        !event.affectsConfiguration(`${TOMCAT_CONFIG_SECTION}.path`) &&
        !event.affectsConfiguration(
          `${TOMCAT_CONFIG_SECTION}.serve.extraArgs`,
        ) &&
        !event.affectsConfiguration(
          `${TOMCAT_CONFIG_SECTION}.session.defaultCwd`,
        )
      ) {
        return;
      }

      void (async () => {
        await applyRuntimeConfiguration();
        sessionRouter.clearBootstrapSessionId();
        await supervisor.reconnect();
        await showInformationMessage(
          promptHistory,
          t("host.settingsRestarted"),
        );
      })().catch((error: unknown) => {
        appendOutput(output, "error", `config update failed: ${String(error)}`);
      });
    },
  );
  const codeLensRegistration = vscode.languages.registerCodeLensProvider(
    [{ scheme: "file" }, { scheme: "vscode-remote" }, { scheme: "untitled" }],
    selectionCodeLensProvider,
  );
  const selectionChangeSubscription =
    vscode.window.onDidChangeTextEditorSelection(() => {
    scheduleSelectionCodeLensRefresh();
  });
  const activeEditorSubscription = vscode.window.onDidChangeActiveTextEditor(
    () => {
    scheduleSelectionCodeLensRefresh();
    },
  );

  context.subscriptions.push(
    output,
    ide,
    configurationSubscription,
    restartCommand,
    newSessionCommand,
    listSessionsCommand,
    focusWebviewCommand,
    openSettingsCommand,
    addSelectionToChatCommand,
    addFileToChatCommand,
    settingsPanel,
    webviewProvider,
    webviewRegistration,
    planPreviewProvider,
    planPreviewRegistration,
    planContextSubscription,
    planBuildCommand,
    planSelectBuildModelCommand,
    planViewPreviewCommand,
    planViewMarkdownCommand,
    planAddSelectionToChatCommand,
    codeLensRegistration,
    selectionChangeSubscription,
    activeEditorSubscription,
    selectionCodeLensProvider,
    {
      dispose() {
        if (selectionCodeLensTimer) {
          clearTimeout(selectionCodeLensTimer);
        }
      },
    },
  );
  scheduleSelectionCodeLensRefresh();

  disposeRuntime = () => {
    askQuestionHandler.dispose();
    confirmationHandler.dispose();
    disposeEventProbe?.();
    stderrSubscription.dispose();
    frameErrorSubscription.dispose();
    exitLoggingSubscription.dispose();
    projectTrustRefresh.dispose();
    supervisorStateSubscription.dispose();
    settingsPanel.dispose();
    supervisor.dispose();
    webviewProvider.dispose();
    ide.dispose();
    return webviewProvider.flushDrafts();
  };

  function createTestingApi(): TomcatExtensionApi["__testing"] {
    const observedEvents: ServeEvent[] = [];
    const eventWaiters = new Set<{
      filter: ObservedEventFilter;
      reject(error: Error): void;
      resolve(event: ServeEvent): void;
      timeout: NodeJS.Timeout;
    }>();
    const recordObservedEvent = (event: ServeEvent) => {
      observedEvents.push(event);
      for (const waiter of eventWaiters) {
        if (!matchesObservedEvent(event, waiter.filter)) continue;
        clearTimeout(waiter.timeout);
        eventWaiters.delete(waiter);
        waiter.resolve(event);
      }
    };
    const subscription = messenger.onEvent(recordObservedEvent);
    disposeEventProbe = () => {
      subscription.dispose();
      observedEvents.length = 0;
      for (const waiter of eventWaiters) {
        clearTimeout(waiter.timeout);
        waiter.reject(new Error("Tomcat extension is shutting down"));
      }
      eventWaiters.clear();
    };
    return {
      captureImagePreviewDom: async () => {
        const panel = ImagePreviewPanel.getCurrent();
        if (!panel?.isVisible) {
          throw new Error("Image preview panel is not open");
        }
        return panel.__testingCaptureDom();
      },
      captureSettingsDom: async () => settingsPanel.__testingCaptureDom(),
      captureWebviewDom: async () => {
        await webviewProvider.waitUntilReady();
        const dom = await webviewProvider.captureDomSnapshot();
        return {
          ...dom,
          fileChipOpen: webviewProvider.getOpenFileObserved(),
          sessionTitleUpdated: observedEvents.some(
            (event) =>
              (event as { type: string }).type === "session.title_updated",
          ),
        };
      },
      clearObservedEvents: () => {
        observedEvents.length = 0;
        webviewProvider.resetOpenFileObserved();
      },
      clearObservedFileOpens: () => {
        observedFileOpens.length = 0;
      },
      clearObservedWebviewErrors: () => {
        webviewProvider.clearObservedWebviewErrors();
      },
      createFreshWebviewSession: (cwd) =>
        webviewProvider.createFreshSessionForTest(cwd),
      dispatchImagePreviewDomAction: async (action) => {
        const panel = ImagePreviewPanel.getCurrent();
        if (!panel?.isVisible) {
          throw new Error("Image preview panel is not open");
        }
        await panel.__testingDispatchDomAction(action);
      },
      executeCommand: (command, ...args) =>
        vscode.commands.executeCommand(command, ...args),
      focusWebview: async () => {
        await vscode.commands.executeCommand(TOMCAT_FOCUS_WEBVIEW_COMMAND);
      },
      getObservedEvents: () => [...observedEvents],
      getObservedFileOpens: () => [...observedFileOpens],
      getObservedWebviewErrors: () =>
        webviewProvider.getObservedWebviewErrors(),
      getPromptHistory: () => [...promptHistory],
      getResolvedExecutable: async () => { await runtimeReady; return resolvedExecutable; },
      getServeProcessId: () => messenger.pid,
      getLastContextSearchIntent: () =>
        webviewProvider.getLastContextSearchIntent(),
      getSettingsPanelState: () => settingsPanel.__testingSnapshot(),
      getAttachmentDiagnostics: () =>
        webviewProvider.getAttachmentDiagnostics(),
      getWebviewState: () => webviewProvider.currentState(),
      hydrateWebviewHistory: async (payload) => {
        await webviewProvider.waitUntilReady();
        (
          webviewProvider as unknown as {
            stateStore: {
              hydrateHistory(
                sessionId: string,
                history: SessionHistoryPayload,
              ): void;
            };
            postState(): Promise<void>;
          }
        ).stateStore.hydrateHistory(payload.sessionId, payload);
        await (
          webviewProvider as unknown as {
            postState(): Promise<void>;
          }
        ).postState();
      },
      applyWebviewSessionState: async (payload) => {
        await webviewProvider.waitUntilReady();
        (
          webviewProvider as unknown as {
            stateStore: {
              applySessionState(payload: SessionStatePayload): void;
            };
            postState(): Promise<void>;
          }
        ).stateStore.applySessionState(payload);
        await (
          webviewProvider as unknown as {
            postState(): Promise<void>;
          }
        ).postState();
      },
      injectServeEvent: async (event) => {
        recordObservedEvent(event);
        await (
          webviewProvider as unknown as {
            handleServeEvent(frame: ServeEvent): Promise<void>;
          }
        ).handleServeEvent(event);
      },
      getSessionState: async (sessionId?: string) => {
        await ensureInitialized();
        return sessionRouter.getState(sessionId);
      },
      listSessions: async (scope = "live") => {
        await ensureInitialized();
        return sessionRouter.listSessions(scope);
      },
      reloadWebview: async () => {
        webviewProvider.resetForTestReload();
        await webviewProvider.dispatchTestIntent({
          messageId: createHostFrameMessageId("webview-ready"),
          type: "ready",
        });
      },
      restartServe: async () => {
        await vscode.commands.executeCommand(TOMCAT_RESTART_COMMAND);
      },
      sendWebviewIntent: async (intent) => {
        await webviewProvider.dispatchTestIntent(intent);
      },
      sendSettingsIntent: async (intent) => {
        await settingsPanel.__testingDispatchIntent(intent);
      },
      sendSettingsDomAction: async (action) => {
        await settingsPanel.__testingDispatchDomAction(action);
      },
      openPlanPreview: async (planPath) => {
        const resolved = resolvePlanPath(planPath);
        if (!resolved) throw new Error(t("host.planPathInvalid", { path: planPath }));
        await vscode.commands.executeCommand(
          "vscode.openWith",
          vscode.Uri.file(resolved),
          PLAN_PREVIEW_VIEW_TYPE,
        );
      },
      capturePlanPreviewDom: (planPath) =>
        planPreviewProvider.captureDomSnapshot(planPath),
      dispatchPlanPreviewDomAction: (planPath, action) =>
        planPreviewProvider.dispatchDomAction(planPath, action),
      sendWebviewDomAction: async (action) => {
        await webviewProvider.dispatchTestDomAction(action);
      },
      sendWebviewHostEvent: async (content) => {
        await webviewProvider.dispatchTestHostEvent(content);
      },
      setOpenDialogHandler: (handler) => {
        testOpenDialogHandler = handler;
      },
      waitForEvent: async (
        filter: ObservedEventFilter,
      ): Promise<ServeEvent> => {
        const existing = observedEvents.find((event) =>
          matchesObservedEvent(event, filter),
        );
        if (existing) {
          return existing;
        }

        return new Promise<ServeEvent>((resolve, reject) => {
          const timeout = setTimeout(() => {
            eventWaiters.delete(waiter);
            reject(
              new Error(
                `Timed out waiting for Tomcat event ${JSON.stringify(filter)}`,
              ),
            );
          }, filter.timeoutMs ?? 10_000);
          const waiter = {
            filter,
            reject,
            resolve,
            timeout,
          };
          eventWaiters.add(waiter);
        });
      },
      waitForWebviewReady: async (timeoutMs = 15_000) => {
        await webviewProvider.waitUntilReady(timeoutMs);
      },
    };
  }

  let testing: TomcatExtensionApi["__testing"] | undefined;
  return { get __testing() { return testing ??= createTestingApi(); } };
}

export async function deactivate(): Promise<void> {
  const dispose = disposeRuntime;
  disposeRuntime = undefined;
  await dispose?.();
}
