import * as assert from "node:assert/strict";
import * as fs from "node:fs/promises";
import * as path from "node:path";
import { createHash } from "node:crypto";
import * as vscode from "vscode";
import { assertDeniedHistoryStatus } from "./release-bundle-findings";
import type { InstalledConnectorApi } from "./connectors-installed-acceptance.test";

const extensionRoot = path.resolve(__dirname, "../../..");
const { translate } = require(path.join(extensionRoot, "out/shared/i18n")) as { translate(locale: string, key: string): string };
type Event = { type: string; isError?: boolean; toolCallId?: string; outcome?: string };
const onboardingModelName = "deepseek-v4-flash";
// The connect dialog derives `{slug}/{model}` and LOCALHOST_API_KEY from the fixture's localhost address.
const onboardingModelId = `localhost/${onboardingModelName}`;
const utilityModelName = "deepseek-v4-pro";
type Api = { __testing: {
  getSettingsPanelState: InstalledConnectorApi["__testing"]["getSettingsPanelState"];
  sendSettingsDomAction: InstalledConnectorApi["__testing"]["sendSettingsDomAction"];
  getResolvedExecutable(): Promise<{ executable: string; found: boolean; source: string }>;
  getServeProcessId(): number | undefined;
  getPromptHistory(): Array<{ actions: string[] }>;
  getSessionState(sessionId: string): Promise<{ model: string; modelReady?: boolean }>;
  getObservedWebviewErrors(): unknown[];
  getObservedEvents(): Event[];
  getWebviewState(): { activeSessionId: string | null; sessions: Array<{ sessionId: string; title: string | null; isPinned?: boolean }> };
  clearObservedEvents(): void;
  focusWebview(): Promise<void>;
  waitForWebviewReady(): Promise<void>;
  createFreshWebviewSession(cwd: string): Promise<string>;
  reloadWebview(): Promise<void>;
  restartServe(): Promise<void>;
  sendWebviewIntent(intent: { type: string; messageId: string; data: Record<string, unknown> }): Promise<void>;
  sendWebviewDomAction(action: { kind: string; testId: string; files?: Array<{ filename: string; mimeType: string; dataBase64: string }> }): Promise<void>;
  getAttachmentDiagnostics(): { attachmentRoot: string | null; attachmentRootResolved: boolean };
  sendSettingsIntent(intent: { type: string; messageId: string; data: Record<string, unknown> }): Promise<void>;
  waitForEvent(filter: { type: string; sessionId: string; timeoutMs: number; textIncludes?: string }): Promise<Event>;
  captureWebviewDom(): Promise<{ html: string; messageTexts: string[] }>;
} };
const support = require(path.join(extensionRoot, "out/test/suite/support/hostE2eScenario.js")) as {
  getTomcatExtensionApi(): Promise<Api>;
  waitForWebviewDomSnapshot<T>(api: Api, predicate: (snapshot: Awaited<ReturnType<Api["__testing"]["captureWebviewDom"]>>) => T | undefined): Promise<T>;
};
type FrameSnapshot = { text: string; viewport: { width: number; height: number }; buttons: Array<{ testId: string | null; disabled: boolean; name: string }> };
type FrameDriver = {
  capture(file: string): Promise<unknown>; close(): void;
  evaluate<T>(expression: string): Promise<T>;
  click(testId: string): Promise<void>;
  fill(selector: string, value: string): Promise<void>;
  setViewport(width: number, height: number): Promise<void>;
  waitForSnapshot(predicate: (snapshot: FrameSnapshot) => boolean, description: string): Promise<FrameSnapshot>;
};
const capture = require(path.join(extensionRoot, "out/test/suite/support/workbenchFindDriver.js")) as {
  captureWorkbenchArtifacts(file: string): Promise<void>;
  WorkbenchFindDriver: { connectFromEnvironment(): Promise<{ waitForVisibleText(text: string): Promise<void>; close(): void }> };
  SettingsFrameDriver: { connectFromEnvironment(selector: string): Promise<FrameDriver> };
};
function required(name: string): string { const value = process.env[name]; assert.ok(value, `Missing ${name}`); return value; }

async function verifyInstalledImage(api: Api, sessionId: string, root: string, artifacts: string) {
  const host = api.__testing;
  const model = "acceptance/image";
  // Configure only the disposable Serve, and send image bytes only to the loopback model fixture.
  await host.sendSettingsIntent({ type: "upsertModel", messageId: "image-model", data: {
    model: { id: model, api: "openai", provider: "openai", apiKeyEnv: "ACCEPTANCE_API_KEY",
      baseUrl: `${required("TOMCAT_ONBOARDING_BASE_URL")}/v1`, modelName: model,
      capabilities: { vision: true, files: false, tools: true, reasoning: false } },
    providerKey: { envName: "ACCEPTANCE_API_KEY", value: "isolated-image-fixture" }, setAsDefault: true,
  } });
  const png = await fs.readFile(path.join(extensionRoot, "media/icon.png"));
  const sha = createHash("sha256").update(png).digest("hex");
  const draftThumb = '[data-testid="attachment-thumb"] img';
  const historyThumb = '[data-testid="history-attachment-thumb"] img';
  const decodedWidth = (driver: FrameDriver, selector: string) => driver.evaluate<number>(`new Promise((resolve, reject) => {
    const end = Date.now() + 8000;
    const timer = setInterval(() => {
      const img = document.querySelector(${JSON.stringify(selector)});
      if (img?.complete && img.naturalWidth > 0) { clearInterval(timer); resolve(img.naturalWidth); }
      else if (Date.now() >= end) { clearInterval(timer); reject(new Error('Image did not decode: ' + ${JSON.stringify(selector)})); }
    }, 100);
  })`);
  await host.focusWebview();
  await vscode.commands.executeCommand("workbench.action.maximizeAuxiliaryBar");
  const chat = await capture.SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  let thumbnail: number;
  let original: number;
  try {
    await chat.setViewport(1440, 900);
    const selected = await host.getSessionState(sessionId);
    assert.equal(selected.model, model, "The installed service selected the local vision model");
    assert.equal(selected.modelReady, true);
    await chat.fill('[data-testid="composer-input"]', "Inspect this image");
    await chat.waitForSnapshot(s => s.buttons.some(b => b.testId === "send-button" && !b.disabled), "The vision composer is ready");
    await host.sendWebviewDomAction({ kind: "pasteClipboardFiles", testId: "composer-input", files: [
      { filename: "acceptance.png", mimeType: "image/png", dataBase64: png.toString("base64") },
    ] });
    thumbnail = await decodedWidth(chat, draftThumb);
    assert.ok(thumbnail <= 192, "The strip must decode a downsampled thumbnail");
    await chat.click("attachment-thumb");
    const preview = await capture.SettingsFrameDriver.connectFromEnvironment('[data-testid="preview-stage"]');
    try {
      original = await decodedWidth(preview, '[data-testid="preview-stage-image"]');
      assert.equal(original, 256, "The preview must decode the original fixture image");
      await preview.capture(path.join(artifacts, "image-original.png"));
    } finally { preview.close(); }
    await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
    await host.focusWebview();
    const idle = host.waitForEvent({ type: "agent_idle", sessionId, timeoutMs: 30_000 });
    void idle.catch(() => undefined);
    await chat.click("send-button");
    assert.equal((await idle).outcome, "completed");
  } finally { chat.close(); }
  const reopen = async () => {
    const current = await capture.SettingsFrameDriver.connectFromEnvironment(".tc-shell");
    try {
      await current.evaluate("document.documentElement.setAttribute('data-before-acceptance-reload', '')");
    } finally { current.close(); }
    await vscode.commands.executeCommand("workbench.action.webview.reloadWebviewAction");
    // The host may still report the previous document ready when the command returns.
    return capture.SettingsFrameDriver.connectFromEnvironment("html:not([data-before-acceptance-reload]) .tc-shell");
  };
  const history = await reopen();
  try {
    assert.equal(await decodedWidth(history, historyThumb), thumbnail);
    await history.capture(path.join(artifacts, "image-history.png"));
  } finally { history.close(); }
  // Keep a present but unreadable thumbnail: a missing file can be repaired by backfill.
  // Touch only the fixture's thumbnail, not the original or the resource allowlist.
  await fs.writeFile(path.join(root, "thumbs", sha), "deliberately invalid image");
  const broken = await reopen();
  try {
    await broken.waitForSnapshot(s => s.text.includes("预览不可用"), "Undecodable thumbnail shows the localized fallback");
    assert.equal(await broken.evaluate<boolean>(`!!document.querySelector('[data-testid="history-attachment-preview-unavailable"]') && !document.querySelector(${JSON.stringify(historyThumb)})`), true);
    await broken.capture(path.join(artifacts, "image-fallback.png"));
  } finally { broken.close(); }
  return { thumbnail, original, historyDecoded: true, fallback: true };
}

async function verifyBuiltinPlaywright(api: Api, sessionId: string, artifacts: string) {
  await vscode.commands.executeCommand("tomcat.openSettings");
  const settings = await capture.SettingsFrameDriver.connectFromEnvironment(".tc-settings-shell");
  try {
    await settings.click("settings-nav-connectors");
    // Cold dependency preparation (120 s) plus default recovery (111.25 s).
    const deadline = Date.now() + 250_000;
    for (;;) {
      const state = api.__testing.getSettingsPanelState().state;
      const connector = state.connectors?.find(entry => entry.name === "playwright");
      if (connector?.state === "connected") { assert.ok(connector.toolCount > 0); break; }
      if (connector?.state === "failed" || Date.now() >= deadline) {
        await fs.writeFile(path.join(artifacts, "mcp-settings-failure.json"), JSON.stringify(state, null, 2));
        await settings.capture(path.join(artifacts, "mcp-settings-failure.png"));
        throw new Error(`Default Playwright did not connect: ${JSON.stringify(connector)}`);
      }
      await new Promise(resolve => setTimeout(resolve, 250));
    }
    await settings.click("connector-card-playwright");
    await settings.waitForSnapshot(snapshot => snapshot.text.includes("browser_navigate") && snapshot.text.includes("browser_take_screenshot"), "Real Playwright tool catalog must render");
    const state = api.__testing.getSettingsPanelState().state;
    for (const name of ["browser_navigate", "browser_snapshot", "browser_take_screenshot"]) {
      assert.ok(state.connectorTools?.some(tool => tool.rawName === name && tool.enabled));
    }
    await fs.writeFile(path.join(artifacts, "mcp-settings.json"), JSON.stringify(state, null, 2));
    // This is MCP functionality evidence, not a workbench responsive-layout test.
    // Shrinking the whole workbench to 390px can leave this editor only 2px wide.
    await settings.setViewport(1440, 900);
    await settings.capture(path.join(artifacts, "mcp-connected-desktop.png"));
  } finally { settings.close(); }
  await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
  await api.__testing.focusWebview();
  api.__testing.clearObservedEvents();
  const idle = api.__testing.waitForEvent({ type: "agent_idle", sessionId, timeoutMs: 180_000 });
  void idle.catch(() => undefined);
  await api.__testing.sendWebviewIntent({ type: "prompt", messageId: "real-mcp-smoke", data: { sessionId, text: "Use the built-in Playwright MCP to open the acceptance page, read it and return a screenshot." } });
  assert.equal((await idle).outcome, "completed");
  const events = api.__testing.getObservedEvents();
  await fs.writeFile(path.join(artifacts, "mcp-events.json"), JSON.stringify(events, null, 2));
  for (const id of ["mcp-search", "mcp-describe", "mcp-navigate", "mcp-snapshot", "mcp-screenshot", "mcp-console", "mcp-close"]) {
    assert.ok(events.some(event => event.type === "tool_execution_end" && event.toolCallId === id && event.isError === false), `${id} must execute successfully through the real MCP; see mcp-events.json`);
  }
  const chat = await capture.SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  try {
    await chat.waitForSnapshot(snapshot => snapshot.text.includes("MCP_BROWSER_SMOKE_COMPLETE"), "MCP turn must finish");
    await chat.setViewport(1440, 900);
    await chat.capture(path.join(artifacts, "mcp-chat-desktop.png"));
  } finally { chat.close(); }
  assert.deepEqual(api.__testing.getObservedWebviewErrors(), []);
}

async function assertLegacyUpgradeWorkflow(api: Api, artifacts: string) {
  const sessionId = required("TOMCAT_RELEASE_UPGRADE_SESSION");
  const planId = required("TOMCAT_RELEASE_UPGRADE_PLAN");
  const root = path.join(required("HOME"), ".tomcat");
  const configBefore = await fs.readFile(path.join(root, "tomcat.config.toml"), "utf8");
  const modelsBefore = await fs.readFile(path.join(root, "models.toml"), "utf8");
  await vscode.commands.executeCommand("workbench.action.maximizeAuxiliaryBar");
  const chat = await capture.SettingsFrameDriver.connectFromEnvironment('.tc-shell [data-testid="transcript"] [data-testid="message-text"]');
  const shots: string[] = [];
  const captureBoth = async (name: string) => {
    for (const [viewport, width, height] of [["wide", 1440, 900], ["narrow", 390, 844]] as const) {
      await chat.setViewport(width, height);
      const file = path.join(artifacts, `${name}-${viewport}.png`);
      await chat.capture(file); shots.push(file);
    }
    await chat.setViewport(1440, 900);
  };
  try {
    // Read the rendered conversation from the same frame we exercise below. A host-side
    // test message sent during startup can go unanswered even after history is visible.
    await chat.waitForSnapshot(snapshot => snapshot.text.includes("legacy fixture conversation"), "Saved conversation must be visible after upgrade");
    const firstPid = api.__testing.getServeProcessId();
    assert.ok(firstPid);
    assert.equal(api.__testing.getWebviewState().activeSessionId, sessionId);
    assert.ok(api.__testing.getWebviewState().sessions.some(session => session.sessionId === sessionId));
    const session = await api.__testing.getSessionState(sessionId);
    assert.equal(session.model, "gpt-5.4");
    assert.equal(session.modelReady, true);
    await chat.waitForSnapshot(snapshot => snapshot.text.includes("gpt-5.4"), "Upgraded model must be visible");
    await captureBoth("upgrade-ready");
    await api.__testing.sendWebviewIntent({ type: "prompt", messageId: "upgrade-start", data: { sessionId, text: "Implement the saved upgrade plan now." } });
    await chat.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "approval-option-plan-start-start"), "Start confirmation must render");
    assert.equal(await chat.evaluate<boolean>("!!document.querySelector('[data-testid=\"approval-option-plan-start-__custom__\"]')"), false);
    await captureBoth("start-plan-confirmation");
    await chat.click("approval-option-plan-start-start");
    await chat.click("approval-continue");
    await chat.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "approval-option-upgrade-question-brief"), "Executing question must render");
    const planPath = path.join(root, "plans", `${planId}.plan.md`);
    assert.ok((await fs.readFile(planPath, "utf8")).includes("state: executing"));
    assert.equal(await fs.readFile(path.join(root, "temp/upgrade-execution.txt"), "utf8"), "upgraded execution");
    await captureBoth("execution-question");
    const completed = api.__testing.waitForEvent({ type: "agent_idle", sessionId, timeoutMs: 30_000 });
    void completed.catch(() => undefined);
    await chat.click("approval-option-upgrade-question-brief");
    await chat.click("approval-continue");
    assert.equal((await completed).outcome, "completed");
    await chat.waitForSnapshot(snapshot => snapshot.text.includes("UPGRADE_EXECUTION_COMPLETE"), "Answer must resume execution");
    assert.ok((await fs.readFile(planPath, "utf8")).includes("state: completed"));
    assert.equal(api.__testing.getServeProcessId(), firstPid);
    await captureBoth("execution-continued");

    const fresh = await api.__testing.createFreshWebviewSession(required("TOMCAT_VSCODE_TEST_DEFAULT_CWD"));
    const pick = async (id: string) => {
      if (!await chat.evaluate<boolean>("!!document.querySelector('[data-testid=\"session-dropdown\"]')")) await chat.click("session-select");
      const title = api.__testing.getWebviewState().sessions.find(session => session.sessionId === id)?.title ?? id;
      assert.equal(await chat.evaluate<boolean>(`(() => { const row = [...document.querySelectorAll('[data-testid="session-option"]')].find(row => row.getAttribute('title') === ${JSON.stringify(title)}); if (!row) return false; row.click(); return true; })()`), true);
      await chat.waitForSnapshot(() => api.__testing.getWebviewState().activeSessionId === id, "Session selection must settle");
      assert.equal(await chat.evaluate<boolean>("!!document.querySelector('[data-testid=\"session-dropdown\"]')"), false);
    };
    await pick(sessionId); await pick(fresh); await pick(sessionId);
    const rowAction = async (icon: string) => {
      if (!await chat.evaluate<boolean>("!!document.querySelector('[data-testid=\"session-dropdown\"]')")) await chat.click("session-select");
      const title = api.__testing.getWebviewState().sessions.find(session => session.sessionId === sessionId)?.title ?? sessionId;
      assert.equal(await chat.evaluate<boolean>(`(() => { const row = [...document.querySelectorAll('.tc-session-row')].find(row => row.querySelector('[data-testid="session-option"]')?.getAttribute('title') === ${JSON.stringify(title)}); const button = row?.querySelector('.codicon-' + ${JSON.stringify(icon)})?.closest('button'); if (!button || button.disabled) return false; button.focus(); button.click(); return true; })()`), true);
    };
    await rowAction("pin");
    await chat.waitForSnapshot(() => !!api.__testing.getWebviewState().sessions.find(session => session.sessionId === sessionId)?.isPinned, "Pin must persist");
    await rowAction("trash");
    await chat.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "delete-session-cancel"), "Delete dialog must render");
    await chat.click("delete-session-cancel");
    assert.equal(await chat.evaluate<boolean>("!!document.querySelector('[data-testid=\"session-dropdown\"]') && document.activeElement !== document.body"), true);
    await captureBoth("session-menu");
    await chat.click("settings-button");
    assert.equal(await chat.evaluate<boolean>("!!document.querySelector('[data-testid=\"session-dropdown\"]')"), false);
    assert.equal(await fs.readFile(path.join(root, "tomcat.config.toml"), "utf8"), configBefore);
    assert.equal(await fs.readFile(path.join(root, "models.toml"), "utf8"), modelsBefore);
    assert.deepEqual(api.__testing.getObservedWebviewErrors(), []);
    return { tag: "ext-v0.1.90", firstPid, sessionId, planId, sameProcessChat: true, screenshots: shots };
  } finally { chat.close(); }
}

async function assertCliInstallationAndLogs(api: Api, artifacts: string, failed: boolean, resolved: Awaited<ReturnType<Api["__testing"]["getResolvedExecutable"]>>) {
  const firstPid = api.__testing.getServeProcessId();
  if (!failed) assert.ok(firstPid, "the user-level CLI must have started the real shared service");
  await vscode.commands.executeCommand("workbench.action.closeSidebar");
  await vscode.commands.executeCommand("workbench.action.closeAuxiliaryBar");
  await vscode.commands.executeCommand("tomcat.openSettings");
  const settings = await capture.SettingsFrameDriver.connectFromEnvironment(".tc-settings-shell");
  try {
    await settings.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "settings-view-logs" && !button.disabled)
      && api.__testing.getSettingsPanelState().state.ready === !failed, "Footer logs must remain usable with the real connection state");
    assert.equal(await settings.evaluate<boolean>(`!!document.querySelector('[data-testid="settings-version-footer"] [data-testid="settings-view-logs"]')`), true);
    for (const [name, width, height] of [["desktop", 1440, 900], ["narrow", 390, 844]] as const) {
      await settings.setViewport(width, height);
      await settings.capture(path.join(artifacts, `cli-settings-${name}.png`));
    }
    await settings.setViewport(1440, 900);
    await settings.click("settings-view-logs");
    const workbench = await capture.WorkbenchFindDriver.connectFromEnvironment();
    try { await workbench.waitForVisibleText("[cli-install]"); } finally { workbench.close(); }
    const output = vscode.workspace.textDocuments.find(document => document.uri.scheme === "output" && document.getText().includes("[cli-install]"));
    assert.ok(output, "the existing Tomcat output channel must contain raw installation diagnostics");
    const text = output.getText();
    assert.ok(text.includes("self-install --add-to-path"));
    if (failed) {
      assert.match(text, /code=1/);
      assert.equal(api.__testing.getSettingsPanelState().state.ready, false);
      const entry = path.join(required("HOME"), ".local/bin", process.platform === "win32" ? "tomcat.exe" : "tomcat");
      assert.equal(await fs.readFile(path.join(entry, "keep"), "utf8"), "owned directory must survive failed installation");
    } else {
      const partialPath = process.env.TOMCAT_CLI_INSTALL_EXPECT_PARTIAL === "1";
      assert.match(text, partialPath ? /code=1/ : /self-install exited with code 0/);
      if (partialPath) assert.doesNotMatch(text, /self-install exited with code 0/);
      assert.equal(api.__testing.getServeProcessId(), firstPid, "viewing logs must not restart or disconnect the service");
    }
    await fs.writeFile(path.join(artifacts, "cli-install-output.log"), text);
    await capture.captureWorkbenchArtifacts(path.join(artifacts, "cli-output.png"));
    assert.deepEqual(api.__testing.getObservedWebviewErrors(), []);
    await fs.writeFile(path.join(artifacts, "cli-discovery-host.json"), JSON.stringify({ status: "passed", installationFailure: failed,
      partialPath: process.env.TOMCAT_CLI_INSTALL_EXPECT_PARTIAL === "1", resolved, firstPid, platform: process.platform, architecture: process.arch, vscode: vscode.version,
      prompts: api.__testing.getPromptHistory(), webviewErrors: api.__testing.getObservedWebviewErrors() }, null, 2));
  } finally { settings.close(); }
}

suite("Native installed release bundle", () => {
  test(process.env.TOMCAT_CLI_DISCOVERY_ACCEPTANCE === "1"
    ? "checks automatic user CLI installation and settings log access"
    : process.env.TOMCAT_RELEASE_WEB_SEARCH === "1"
      ? "prepares web search without init and persists settings in the installed VSIX"
      : "installs and runs the user CLI through real Serve, model, policy gates, stop and reload", async function () {
    this.timeout(process.env.TOMCAT_RELEASE_MCP_SMOKE === "1" ? 600_000 : 240_000);
    const artifacts = required("TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR");
    const events: Event[] = [];
    const deniedHistoryScreenshots: string[] = [];
    let testing: Api["__testing"] | undefined;
    try {
      console.log("Release acceptance: activating the installed extension");
      const api = await support.getTomcatExtensionApi();
      console.log("Release acceptance: activation completed; checking the user executable");
      testing = api.__testing;
      const workspace = required("TOMCAT_VSCODE_TEST_DEFAULT_CWD");
      const resolved = await api.__testing.getResolvedExecutable();
      if (process.env.TOMCAT_CLI_INSTALL_EXPECT_FAILURE === "1") {
        assert.equal(resolved.source, "config");
        assert.equal(resolved.found, false, "the deliberately invalid override must not run the bundled installation source");
        await assertCliInstallationAndLogs(api, artifacts, true, resolved);
        return;
      }
      assert.equal(resolved.source, "user-bin");
      assert.equal(resolved.found, true);
      assert.equal(await fs.realpath(resolved.executable), await fs.realpath(path.join(required("HOME"), ".local", "bin", process.platform === "win32" ? "tomcat.exe" : "tomcat")));
      assert.notEqual(await fs.realpath(resolved.executable), await fs.realpath(required("TOMCAT_EXPECT_RELEASE_BINARY")));
      assert.equal(createHash("sha256").update(await fs.readFile(resolved.executable)).digest("hex"), required("TOMCAT_EXPECT_RELEASE_CLI_SHA256"));
      assert.equal(process.arch, required("TOMCAT_EXPECT_RELEASE_HOST_ARCH"), "Electron and verifier must share the native architecture");
      await api.__testing.focusWebview();
      await api.__testing.waitForWebviewReady();
      if (process.env.TOMCAT_CLI_DISCOVERY_ACCEPTANCE === "1") {
        await assertCliInstallationAndLogs(api, artifacts, false, resolved);
        return;
      }
      if (process.env.TOMCAT_RELEASE_UPGRADE_SESSION) {
        const upgrade = await assertLegacyUpgradeWorkflow(api, artifacts);
        await fs.writeFile(path.join(artifacts, "release-host.json"), JSON.stringify({ status: "passed", upgrade, resolved, architecture: process.arch, platform: process.platform, vscode: vscode.version, webviewErrors: api.__testing.getObservedWebviewErrors() }, null, 2));
        return;
      }
      const searchSmoke = process.env.TOMCAT_RELEASE_WEB_SEARCH === "1";
      const attachment = searchSmoke ? api.__testing.getAttachmentDiagnostics() : undefined;
      if (attachment) {
        assert.ok(attachment.attachmentRootResolved && attachment.attachmentRoot);
        const home = await fs.realpath(required("HOME"));
        assert.equal(attachment.attachmentRoot, path.join(home, ".tomcat", "agents", "main", "sessions", "attachments"));
      }
      const sessionId = await api.__testing.createFreshWebviewSession(workspace);
      const mcpPath = path.join(required("HOME"), ".tomcat/mcp.json");
      if (process.env.TOMCAT_RELEASE_NEW_USER === "1") {
        const mcp = JSON.parse(await fs.readFile(mcpPath, "utf8"));
        assert.equal(mcp.mcpServers.playwright.command, "npx");
        assert.match(mcp.mcpServers.playwright.args[1], /^@playwright\/mcp@/);
      }
      const configPath = path.join(required("HOME"), ".tomcat/tomcat.config.toml");
      for (const name of ["tomcat.config.toml", "models.toml", ".env"]) {
        await assert.rejects(fs.stat(path.join(path.dirname(configPath), name)), { code: "ENOENT" });
      }
      const firstPid = api.__testing.getServeProcessId();
      assert.ok(firstPid, "real Serve must be running before model configuration");
      if (searchSmoke) {
        const pluginDir = path.join(path.dirname(configPath), "plugins", "web-search-backends");
        for (const file of ["main.js", "plugin.json", "README.md"]) assert.ok((await fs.stat(path.join(pluginDir, file))).size > 0);
        assert.equal(vscode.window.terminals.length, 0, "cold start must not launch init in a terminal");
        const selector = '[data-testid="web-search-row-brave"]';
        const fixtureKey = "isolated-search-fixture";
        const credentialPath = path.join(path.dirname(configPath), "assets", ".env");
        const open = async () => {
          await vscode.commands.executeCommand("tomcat.openSettings", "tools");
          return capture.SettingsFrameDriver.connectFromEnvironment(".tc-search-settings__rows");
        };
        const settings = await open();
        try {
          await settings.setViewport(1440, 900);
          await settings.waitForSnapshot(s => s.text.includes("DeepSeek"), "Cold start exposes the bundled backends");
          assert.equal(await settings.evaluate<string>(`document.querySelector('[data-testid="web-search-toggle-deepseek"]').getAttribute('aria-checked')`), "true");
          assert.equal(await settings.evaluate<string>(`document.querySelector('[data-testid="web-search-row-deepseek"] .tc-search-settings__rank span').textContent`), "1");
          assert.equal(await settings.evaluate<string>(`document.querySelector('[data-testid="web-search-row-openai"] .tc-search-settings__rank span').textContent`), "6");
          await settings.capture(path.join(artifacts, "web-search-default.png"));
          await settings.click("web-search-key-brave");
          await settings.fill(`${selector} input[type=password]`, fixtureKey);
          await settings.click("web-search-key-submit");
          const saved = await settings.waitForSnapshot(s => s.text.includes("Configured"), "Saved Key becomes visible without plaintext");
          assert.ok(!saved.text.includes(fixtureKey));
          await settings.click("web-search-toggle-tavily");
          await settings.waitForSnapshot(s => s.text.includes("Tavily disabled"), "The new selection saves immediately");
          await settings.evaluate(`document.querySelector('${selector} button[aria-label="Move Brave up"]').click()`);
          await settings.waitForSnapshot(s => s.text.includes("Brave is now number 1"), "The new order saves immediately");
          assert.equal(api.__testing.getServeProcessId(), firstPid);
          await vscode.commands.executeCommand("workbench.action.closeSidebar");
          await vscode.commands.executeCommand("workbench.action.closeAuxiliaryBar");
          await settings.setViewport(540, 900);
          await settings.waitForSnapshot(s => s.viewport.width >= 320 && s.viewport.width <= 640,
            "The settings iframe—not just the workbench—must be narrow and visible");
          await settings.capture(path.join(artifacts, "web-search-configured-narrow.png"));
          assert.equal(await settings.evaluate<boolean>("document.documentElement.scrollWidth <= innerWidth"), true, "Narrow settings must not scroll horizontally");
        } finally { settings.close(); }
        await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
        await api.__testing.restartServe();
        const reopened = await open();
        try {
          await reopened.waitForSnapshot(s => s.text.includes("Configured"), "Key status survives service restart");
          assert.equal(await reopened.evaluate<string>(`document.querySelector('[data-testid="web-search-toggle-tavily"]').getAttribute('aria-checked')`), "false");
          assert.equal(await reopened.evaluate<string>(`document.querySelector('${selector} .tc-search-settings__rank span').textContent`), "1");
          await reopened.click("settings-nav-general");
          await reopened.waitForSnapshot(s => s.text.includes("Interface language"), "General language setting appears");
          await reopened.evaluate(`(() => {
            const select = document.querySelector('[data-testid="settings-language"]');
            Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(select, 'zh-CN');
            select.dispatchEvent(new Event('change', { bubbles: true }));
          })()`);
          await reopened.waitForSnapshot(s => s.text.includes("已保存"), "Tomcat switches to Chinese on receipt");
          await vscode.workspace.getConfiguration("workbench").update("colorTheme", "Default Light Modern", vscode.ConfigurationTarget.Global);
          await reopened.click("settings-nav-tools");
          await reopened.waitForSnapshot(s => s.text.includes("网页搜索") && s.text.includes("已配置"), "The real search settings show Chinese labels and saved state");
          await reopened.click("web-search-key-brave");
          await reopened.waitForSnapshot(s => s.text.includes("已保存 Key"), "The configured menu identifies the saved Key");
          await reopened.evaluate(`new Promise((resolve, reject) => {
            const timer = setTimeout(() => { observer.disconnect(); reject(new Error('Missing VS Code light theme')); }, 5000);
            const check = () => { if (document.body.classList.contains('vscode-light')) { clearTimeout(timer); observer.disconnect(); resolve(true); } };
            const observer = new MutationObserver(check);
            observer.observe(document.body, { attributes: true, attributeFilter: ['class'] });
            check();
          })`);
          await reopened.setViewport(1440, 980);
          await reopened.capture(path.join(artifacts, "web-search-zh-light.png"));
          assert.ok((await fs.readFile(credentialPath, "utf8")).includes(`BRAVE_API_KEY=${fixtureKey}`));
          if (process.platform !== "win32") assert.equal((await fs.stat(credentialPath)).mode & 0o077, 0);
          await reopened.evaluate(`Array.from(document.querySelectorAll('[data-testid="web-search-key-actions-brave"]:popover-open button')).find(button => button.textContent.includes('移除 Key')).click()`);
          await reopened.click("web-search-key-submit");
          await reopened.waitForSnapshot(s => s.buttons.some(b => b.testId === "web-search-key-brave" && !b.disabled && b.name === "去配置"), "Removal settles and Brave is no longer configured");
          const credentials = await fs.readFile(credentialPath, "utf8").catch(error => {
            if (error.code === "ENOENT") return "";
            throw error;
          });
          assert.doesNotMatch(credentials, /^BRAVE_API_KEY=/m);
        } finally { reopened.close(); }
        const config = await fs.readFile(configPath, "utf8");
        assert.match(config, /backends\s*=/);
        assert.ok(!config.includes(fixtureKey));
        const serviceLog = path.join(path.dirname(configPath), "agents", "main", "serve", "serve.log");
        assert.ok(!(await fs.readFile(serviceLog, "utf8")).includes(fixtureKey));
        assert.ok(attachment?.attachmentRoot);
        await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
        const image = await verifyInstalledImage(api, sessionId, attachment.attachmentRoot, artifacts);
        assert.deepEqual(api.__testing.getObservedWebviewErrors(), []);
        await fs.writeFile(path.join(artifacts, "release-host.json"), JSON.stringify({ status: "passed", firstPid, coldStart: true, image }, null, 2));
        return;
      }
      assert.equal((await api.__testing.getSessionState(sessionId)).modelReady, false);
      assert.ok(!api.__testing.getPromptHistory().some(prompt => prompt.actions.includes("Start Setup")));
      assert.equal(vscode.window.terminals.length, 0, "cold start must not launch init in a terminal");
      const requestCount = async () => {
        const response = await fetch(`${required("TOMCAT_ONBOARDING_BASE_URL")}/_test/request-count`);
        assert.equal(response.status, 200);
        return (await response.json() as { count: number }).count;
      };
      assert.equal(await requestCount(), 0);
      const chat = await capture.SettingsFrameDriver.connectFromEnvironment(".tc-shell");
      try {
        await chat.setViewport(1440, 900);
        await chat.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "configure-model"), "Inline configuration card must appear");
        assert.equal(await chat.evaluate<boolean>(`(() => {
          const card = document.querySelector('[data-testid="model-setup-card"]');
          return !!card && card.matches(".tc-empty-state") && !card.closest('[data-testid="composer-footer"]');
        })()`), true, "An empty session must show the card in the empty-state slot, not above the composer");
        await chat.fill('[data-testid="composer-input"]', "hello");
        assert.equal(await chat.evaluate<boolean>('document.querySelector(\'[data-testid="send-button"]\').disabled'), true);
        await chat.capture(path.join(artifacts, "onboarding-blocked-desktop.png"));
        await chat.setViewport(760, 900);
        await chat.capture(path.join(artifacts, "onboarding-blocked-narrow.png"));
        await chat.click("configure-model");
        const settings = await capture.SettingsFrameDriver.connectFromEnvironment(".tc-settings-shell");
        try {
          await settings.setViewport(1440, 900);
          await settings.click("settings-connectable-other");
          await settings.fill('[data-testid="settings-connect-address"]', required("TOMCAT_ONBOARDING_BASE_URL").replace("127.0.0.1", "localhost"));
          await settings.fill('[data-testid="settings-connect-api-key"]', "local-onboarding-dummy-key");
          await settings.click("settings-connect-fetch");
          await settings.waitForSnapshot(snapshot => snapshot.text.includes("deepseek-v4-pro"), "Fetched model names must be listed");
          const listed = await (await fetch(`${required("TOMCAT_ONBOARDING_BASE_URL")}/_test/request-count`)).json() as { modelListAuthorizations: string[] };
          assert.deepEqual(listed.modelListAuthorizations, ["Bearer local-onboarding-dummy-key"], "The typed key is used for the list request only");
          await settings.click(`settings-connect-model-${onboardingModelName}`);
          assert.equal(await settings.evaluate<string>(`document.querySelector('[data-testid="settings-connect-protocol-${onboardingModelName}"]').value`), "openai");
          await settings.click(`settings-connect-model-${utilityModelName}`);
          // One key, two protocols: the relay keeps a single card.
          await settings.click("settings-connect-model-claude-opus-5");
          assert.equal(await settings.evaluate<string>('document.querySelector(\'[data-testid="settings-connect-protocol-claude-opus-5"]\').value'), "anthropic-messages");
          assert.equal(await settings.evaluate<boolean>('!!document.querySelector(\'[data-testid="settings-connect-default-hint"]\')'), true, "The first saved model becomes the default");
          await settings.capture(path.join(artifacts, "onboarding-connect-desktop.png"));
          await settings.evaluate('document.querySelector(\'[data-testid="settings-connect-default-hint"]\').scrollIntoView({ block: "center" })');
          await settings.capture(path.join(artifacts, "onboarding-default-desktop.png"));
          await settings.setViewport(800, 900);
          await settings.capture(path.join(artifacts, "onboarding-connect-narrow.png"));
          await settings.evaluate('document.querySelector(\'[data-testid="settings-connect-default-hint"]\').scrollIntoView({ block: "center" })');
          await settings.capture(path.join(artifacts, "onboarding-default-narrow.png"));
          await settings.click("settings-connect-save");
          await settings.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === `settings-edit-${onboardingModelId}`) && !snapshot.buttons.some(button => button.testId === "settings-connect-save"), "Save must finish before the dialog closes");
          await settings.setViewport(1440, 900);
          assert.equal(await settings.evaluate<boolean>(`!!document.querySelector('[data-testid="settings-card-LOCALHOST_API_KEY"] [data-testid="settings-default-${onboardingModelId}"]')`), true, "The saved model must carry the Default chip in its provider card");
          assert.deepEqual(await settings.evaluate<string[]>('[...document.querySelectorAll("article.tc-settings-card")].map(card => card.dataset.testid)'), ["settings-card-LOCALHOST_API_KEY"]);
          const rowText = (id: string) => settings.evaluate<string>(`document.querySelector('[data-testid="settings-card-LOCALHOST_API_KEY"] [data-testid="settings-model-row-${id}"]')?.textContent ?? ""`);
          assert.match(await rowText(onboardingModelId), /OpenAI Completions/);
          assert.match(await rowText("localhost/claude-opus-5"), /Anthropic Messages/);
          await settings.fill('[data-testid="settings-utility-model-input"]', utilityModelName);
          await settings.click(`settings-utility-option-localhost/${utilityModelName}`);
          const utilityChip = `[data-testid="settings-card-LOCALHOST_API_KEY"] [data-testid="settings-utility-localhost/${utilityModelName}"]`;
          for (const deadline = Date.now() + 15_000; !await settings.evaluate<boolean>(`!!document.querySelector(${JSON.stringify(utilityChip)})`);) {
            assert.ok(Date.now() < deadline, "The utility chip must move to the picked row");
            await new Promise(resolve => setTimeout(resolve, 100));
          }
          await settings.capture(path.join(artifacts, "onboarding-model-saved.png"));
        } finally { settings.close(); }
        await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
        await api.__testing.focusWebview();
        // Settings used another CDP session; restore this session's desktop metrics.
        await chat.setViewport(1440, 900);
        await chat.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "send-button" && !button.disabled) && !snapshot.buttons.some(button => button.testId === "configure-model"), "Configuration must unlock the existing draft without restart");
        assert.equal(await chat.evaluate<string>('document.querySelector(\'[data-testid="composer-input"]\').textContent'), "hello");
        assert.equal(api.__testing.getServeProcessId(), firstPid);
        assert.equal(await requestCount(), 0, "Saving configuration must not automatically submit the draft");
        await chat.capture(path.join(artifacts, "onboarding-ready.png"));
      } finally { chat.close(); }
      assert.equal((await api.__testing.getSessionState(sessionId)).model, onboardingModelId);
      async function prompt(text: string, expected: string, fromComposer = false) {
        api.__testing.clearObservedEvents();
        const completed = api.__testing.waitForEvent({ type: "agent_idle", sessionId, timeoutMs: 30_000 });
        completed.catch(() => undefined);
        if (fromComposer) {
          const driver = await capture.SettingsFrameDriver.connectFromEnvironment(".tc-shell");
          try { await driver.setViewport(1440, 900); await driver.click("send-button"); } finally { driver.close(); }
        } else {
          await api.__testing.sendWebviewIntent({ type: "prompt", messageId: `release-${text}`, data: { sessionId, text } });
        }
        assert.equal((await completed).outcome, "completed");
        await support.waitForWebviewDomSnapshot(api, dom =>
          dom.messageTexts.some(message => message.includes(expected)) ? dom : undefined,
        );
        events.push(...api.__testing.getObservedEvents());
      }
      await prompt("hello", "RELEASE_BUNDLE_READY", true);
      assert.equal(api.__testing.getServeProcessId(), firstPid, "First model request must use the original cold-start process");
      if (process.env.TOMCAT_RELEASE_MCP_SMOKE === "1") {
        await verifyBuiltinPlaywright(api, sessionId, artifacts);
        await fs.writeFile(path.join(artifacts, "release-host.json"), JSON.stringify({ status: "passed", defaultMcpConfig: JSON.parse(await fs.readFile(mcpPath, "utf8")), resolved, firstPid, sessionId, webviewErrors: api.__testing.getObservedWebviewErrors() }, null, 2));
        return;
      }
      // The existing policy test requires startup-only permission configuration.
      // Add it only AFTER proving same-PID onboarding; reuse the same HOME and model.
      await fs.appendFile(configPath, `\n[workspace]\nworkspace_roots = [${JSON.stringify(workspace)}]\n[primitive]\nauto_confirm = false\npath_rules = [{ path = ${JSON.stringify(path.join(workspace, "release-denied.txt"))}, mode = "deny" }]\n`);
      await api.__testing.restartServe();
      await api.__testing.waitForWebviewReady();
      await prompt("permitted write", "RELEASE_ALLOWED");
      assert.equal(await fs.readFile(path.join(workspace, "release-allowed.txt"), "utf8"), "allowed by workspace policy");
      assert.ok(events.some(event => event.type === "tool_execution_end" && event.toolCallId === "release-allow" && event.isError === false));
      await prompt("denied write", "RELEASE_DENIED");
      await assert.rejects(fs.stat(path.join(workspace, "release-denied.txt")), { code: "ENOENT" });
      assert.ok(events.some(event => event.type === "tool_execution_end" && event.toolCallId === "release-deny" && event.isError === true));
      await vscode.commands.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar");
      const captureDeniedHistory = async (phase: string) => {
        const driver = await capture.SettingsFrameDriver.connectFromEnvironment(".tc-shell");
        try {
          await driver.waitForSnapshot(snapshot => snapshot.text.includes(translate("en", "tool.failedWrite")), "Denied write must render as failed");
          for (const [size, width, height] of [["wide", 1440, 900], ["narrow", 390, 844]] as const) {
            await driver.setViewport(width, height);
            const rows = await driver.evaluate<Array<{ text: string; error: boolean }>>(`(() => {
              const rows = [...document.querySelectorAll('[data-testid="tool-row"]')];
              rows.find(row => row.textContent.includes('release-denied.txt'))?.scrollIntoView({ block: 'center' });
              return rows.map(row => ({ text: row.querySelector('[data-testid="tool-row-label"]')?.textContent ?? '', error: row.classList.contains('tc-tool-row--error') }));
            })()`);
            assertDeniedHistoryStatus(rows.find(row => row.text.includes(translate("en", "tool.failedWrite")) && row.text.includes("release-denied.txt"))?.error);
            assert.equal(rows.find(row => row.text.includes(translate("en", "tool.created")) && row.text.includes("release-allowed.txt"))?.error, false);
            const file = path.join(artifacts, `denied-${phase}-${size}.png`);
            await driver.capture(file); deniedHistoryScreenshots.push(file);
          }
          await driver.setViewport(1440, 900);
        } finally { driver.close(); }
      };
      await captureDeniedHistory("before-reload");
      // This checks actual configured policy, not an auto-confirm shortcut or a
      // fake tool. Native interactive modal approval remains a manual acceptance.
      api.__testing.clearObservedEvents();
      const started = api.__testing.waitForEvent({ type: "message_update", sessionId, timeoutMs: 20_000, textIncludes: "RELEASE_STOP_STARTED" });
      const stopped = api.__testing.waitForEvent({ type: "agent_idle", sessionId, timeoutMs: 20_000 });
      started.catch(() => undefined); stopped.catch(() => undefined);
      await api.__testing.sendWebviewIntent({ type: "prompt", messageId: "release-stop", data: { sessionId, text: "stop this request" } });
      await started;
      await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "stop-button" });
      assert.equal((await stopped).outcome, "interrupted");
      events.push(...api.__testing.getObservedEvents());
      await api.__testing.reloadWebview();
      await api.__testing.waitForWebviewReady();
      await api.__testing.restartServe();
      await api.__testing.waitForWebviewReady();
      assert.equal((await api.__testing.getSessionState(sessionId)).model, onboardingModelId, "Saved selection must survive restart");
      await prompt("after reload", "RELEASE_RELOADED");
      // After reload, assert the hydrated history in the actual rendered frame,
      // not the host's current-turn-only timeline snapshot.
      await assert.rejects(fs.stat(path.join(workspace, "release-denied.txt")), { code: "ENOENT" });
      await captureDeniedHistory("after-reload");
      const driver = await capture.SettingsFrameDriver.connectFromEnvironment(".tc-shell");
      try { await driver.capture(path.join(artifacts, "release-agent-box.png")); } finally { driver.close(); }
      await capture.captureWorkbenchArtifacts(path.join(artifacts, "release-workbench.png"));
      assert.deepEqual(api.__testing.getObservedWebviewErrors(), []);
      // Turn summaries only come from the tool turns, which run after the first restart.
      const { utilityRequests } = await (await fetch(`${required("TOMCAT_ONBOARDING_BASE_URL")}/_test/request-count`)).json() as { utilityRequests: Array<{ model: string; turnSummary: boolean }> };
      assert.ok(utilityRequests.some(request => !request.turnSummary), "The first prompt must request a session title");
      assert.ok(utilityRequests.some(request => request.turnSummary), "Tool turns must request turn summaries");
      assert.deepEqual([...new Set(utilityRequests.map(request => request.model))], [utilityModelName], "Title calls must use the picked utility model before and after restart");
      await fs.writeFile(path.join(artifacts, "release-host.json"), JSON.stringify({ onboarding: { firstPid, model: onboardingModelId, sameProcessFirstRequest: true }, architecture: process.arch, platform: process.platform, vscode: vscode.version, resolved, events, webviewErrors: api.__testing.getObservedWebviewErrors(), knownIssues: [], deniedHistoryScreenshots, status: "passed" }, null, 2));
    } catch (error) {
      await fs.writeFile(path.join(artifacts, "release-host.json"), JSON.stringify({ status: "failed", error: String(error), events: [...events, ...(testing?.getObservedEvents() ?? [])], webviewErrors: testing?.getObservedWebviewErrors() ?? [] }, null, 2));
      await capture.captureWorkbenchArtifacts(path.join(artifacts, "release-failure.png")).catch(captureError => console.warn(captureError));
      throw error;
    }
  });
});
