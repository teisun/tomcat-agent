import * as assert from "node:assert/strict";
import * as fs from "node:fs/promises";
import * as path from "node:path";

import * as vscode from "vscode";

import {
  EXTENSION_ID,
  TEST_DEFAULT_CWD_ENV,
  TEST_HISTORY_PAGE_GATE_FILE,
  TOMCAT_ADD_SELECTION_TO_CHAT_COMMAND,
  TOMCAT_PLAN_ADD_SELECTION_TO_CHAT_COMMAND,
} from "../../../constants";
import type {
  ObservedEventFilter,
  TomcatExtensionApi,
  WebviewIntent,
} from "../../../extension";
import type { SettingsIntent } from "../../../shared/settingsProtocol";
import { en } from "../../../shared/i18n/en";
import { translate } from "../../../shared/i18n";
import { captureWorkbenchArtifacts, SettingsFrameDriver, WorkbenchFindDriver } from "./workbenchFindDriver";
import { withRichRenderFixtures, type RichRenderFixturePaths } from "./richRenderFixtures";


function requireEnv(name: string): string {
  const value = process.env[name];
  assert.ok(value, `expected ${name} to be defined for host E2E`);
  return value;
}

async function pause(ms: number): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, ms));
}

async function waitFor(
  predicate: () => boolean | Promise<boolean>,
  timeoutMs = 20_000,
  errorMessage = "Timed out waiting for condition",
): Promise<void> {
  const startedAt = Date.now();
  while (Date.now() - startedAt < timeoutMs) {
    if (await predicate()) {
      return;
    }
    await pause(100);
  }
  throw new Error(errorMessage);
}

type CaptureRegion = "editor" | "sidebar" | "window";


/** Collect both external-click observations before asserting dismissal, so the
 * unmodified baseline proves both focus prerequisites even though it stays open. */
export async function assertSessionMenuDismissalFlow(api: TomcatExtensionApi): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const target = await createFreshWebviewSession(api, "menu-dismissal-target");
  const active = await createFreshWebviewSession(api, "menu-dismissal-active");
  const workspace = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  assert.ok(workspace);
  const planPath = path.join(workspace, "menu-dismissal.plan.md");
  await fs.writeFile(planPath, "---\nplan_id: menu-dismissal\nname: Menu dismissal\nstate: planning\ntodos:\n- id: first\n  content: Keep this preview visible\n  status: pending\n---\n# Menu dismissal\n\nClick this plan content while the session menu is open.\n");
  await api.__testing.openPlanPreview(planPath);
  await waitForPlanPreviewDom(api, planPath, snapshot => snapshot.bodyHasContent);
  const chat = await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  const workbench = await WorkbenchFindDriver.connectFromEnvironment();
  const plan = await SettingsFrameDriver.connectFromEnvironment(".tc-plan-preview__body");
  const artifacts = requireEnv("TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR");
  const observations: Array<{ area: string; focused: boolean; expanded: string | null; menu: boolean; activeSessionId: string | null }> = [];
  const readMenu = async () => ({
    ...await chat.evaluate<{ focused: boolean; expanded: string | null; menu: boolean }>(`({
      focused: document.hasFocus(),
      expanded: document.querySelector('[data-testid="session-select"]')?.getAttribute('aria-expanded') ?? null,
      menu: !!document.querySelector('[data-testid="session-dropdown"]')
    })`),
    activeSessionId: api.__testing.getWebviewState().activeSessionId,
  });
  const openMenu = async () => {
    // Baseline can still be open; use the same real trigger to reset it.
    if ((await readMenu()).menu) await chat.click("session-select");
    await chat.click("session-select");
    const opened = await readMenu();
    assert.equal(opened.menu, true, "Session menu must open before clicking outside");
    assert.equal(opened.focused, true, "Environment failure: the test chat must have real focus");
  };
  const record = async (area: string) => {
    const observation = { area, ...await readMenu() };
    observations.push(observation);
    await fs.writeFile(path.join(artifacts, "session-menu-dismissal.json"), JSON.stringify(observations, null, 2));
    console.log(`Session menu dismissal: ${JSON.stringify(observation)}`);
    return observation;
  };
  try {
    await chat.setViewport(1440, 900);
    for (const area of ["panel-title", "plan-content"] as const) {
      await openMenu();
      if (area === "panel-title") {
        const hit = await workbench.clickAuxiliaryTitleBlank();
        await fs.writeFile(path.join(artifacts, "session-menu-title-hit.json"), JSON.stringify(hit, null, 2));
      } else {
        await plan.click("plan-content");
      }
      // Read and assert focus before any screenshot or explicit focus operation.
      const observation = await record(area);
      assert.equal(observation.focused, false, `${area}: prerequisite failed; actual outside click did not blur chat`);
      assert.equal(observation.activeSessionId, active, "Outside clicks must not switch sessions");
      if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
        await captureWorkbenchArtifacts(path.join(artifacts, `session-menu-${area}.png`));
      }
    }
    await openMenu();
    const title = api.__testing.getWebviewState().sessions.find(session => session.sessionId === target)?.title ?? target;
    const index = await chat.evaluate<number>(`[...document.querySelectorAll('[data-testid="session-option"]')].findIndex(row => row.getAttribute('title') === ${JSON.stringify(title)})`);
    assert.ok(index >= 0, "Target session must be rendered");
    await chat.click("session-option", index);
    await waitFor(() => api.__testing.getWebviewState().activeSessionId === target);
    await record("session-selection");
    assert.deepEqual(observations.map(({ area, menu, expanded }) => ({ area, menu, expanded })), [
      { area: "panel-title", menu: false, expanded: "false" },
      { area: "plan-content", menu: false, expanded: "false" },
      { area: "session-selection", menu: false, expanded: "false" },
    ], "External clicks and session selection must dismiss the menu");
  } finally {
    plan.close();
    workbench.close();
    chat.close();
    await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
  }
}

/** Rendered Host + fake-Serve acceptance; disk/locking/reviewer execution is covered by real-Serve integration tests. */
export async function assertSessionSettingsLanguageFlow(api: TomcatExtensionApi): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const target = await createFreshWebviewSession(api, "locale-pin-target");
  const active = await createFreshWebviewSession(api, "locale-active-draft");
  await waitForWebviewDomSnapshot(api, snapshot => snapshot.activeSessionId === active ? true : undefined);
  const draft = "Draft must survive 中英文切换";
  await api.__testing.sendWebviewDomAction({ kind: "setInputValue", testId: "composer-input", value: draft });
  await waitForWebviewState(api, state => state.sessionViews[active]?.composerDraft?.text === draft ? true : undefined);
  const chat = await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  await chat.setViewport(1440, 900);
  await chat.click("settings-button");
  await waitFor(() => api.__testing.getSettingsPanelState().state.ready && api.__testing.getSettingsPanelState().route === "general");
  const settings = await SettingsFrameDriver.connectFromEnvironment();
  const setLanguage = async (language: "en" | "zh-CN") => {
    await waitForSettingsPanelDom(api, dom => {
      const tag = /<select\b[^>]*data-testid="settings-language"[^>]*>/.exec(dom.html)?.[0];
      return tag && !/\bdisabled\b/.test(tag) ? true : undefined;
    });
    await settings.evaluate(`(() => { const input = document.querySelector('[data-testid="settings-language"]'); if (!input || input.disabled) throw new Error('Language selector unavailable'); input.value = ${JSON.stringify(language)}; input.dispatchEvent(new Event('change', {bubbles:true})); })()`);
    await waitFor(() => api.__testing.getSettingsPanelState().state.uiPreferences?.language === language);
    await waitFor(() => chat.evaluate<boolean>(`document.documentElement.lang === ${JSON.stringify(language)} && Boolean(document.querySelector('[data-testid="settings-button"]'))`));
    if (language === "en") {
      assert.equal(await chat.evaluate<string>(`document.querySelector('[data-testid="settings-button"]')?.getAttribute('aria-label')`), en["settings.title"]);
    }
    assert.equal(await settings.evaluate<string>("document.documentElement.lang"), language);
    assert.equal(await chat.evaluate<string>("document.documentElement.lang"), language);
  };
  const capture = async (driver: SettingsFrameDriver, name: string) => {
    if (process.env.TOMCAT_E2E_SCREENSHOT !== "1") return;
    assert.ok(process.env.TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR, "A resolved project-resource artifact directory is required");
    const targetPath = transcriptVisualArtifactPath(`product-i18n-${name}.png`);
    await fs.mkdir(path.dirname(targetPath), { recursive: true });
    await driver.capture(targetPath);
  };
  const rowAction = async (icon: "pin" | "pinned" | "trash") => {
    if (!await chat.evaluate<boolean>("!!document.querySelector('[data-testid=\"session-dropdown\"]')")) await chat.click("session-select");
    assert.equal(await chat.evaluate<boolean>(`(() => { const row = [...document.querySelectorAll('.tc-session-row')].find(row => row.querySelector('[data-testid="session-option"]')?.getAttribute('title') === ${JSON.stringify(target)}); const button = row?.querySelector('.codicon-${icon}')?.closest('button'); if (!button || button.disabled) return false; button.click(); return true; })()`), true);
  };
  let failed = false;
  try {
    for (const language of ["zh-CN", "en"] as const) {
      await setLanguage(language);
      await capture(settings, `settings-${language}`);
      if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
        await settings.setViewport(1024, 900);
        await settings.waitForSnapshot(snapshot => snapshot.viewport.width >= 300 && snapshot.viewport.width <= 720, "Settings narrow layout must actually be rendered");
        await capture(settings, `settings-${language}-narrow`);
        if (language === "zh-CN") {
          const theme = vscode.workspace.getConfiguration("workbench").get<string>("colorTheme");
          const wasLight = await settings.evaluate<boolean>("document.body.classList.contains('vscode-light')");
          await vscode.workspace.getConfiguration("workbench").update("colorTheme", "Default Light Modern", vscode.ConfigurationTarget.Global);
          try {
            await waitFor(() => settings.evaluate<boolean>("document.body.classList.contains('vscode-light')"));
            await capture(settings, "settings-zh-CN-narrow-light");
          } finally {
            if (theme) {
              await vscode.workspace.getConfiguration("workbench").update("colorTheme", theme, vscode.ConfigurationTarget.Global);
              await waitFor(() => settings.evaluate<boolean>(`document.body.classList.contains('vscode-light') === ${wasLight}`));
            }
          }
        }
        await settings.setViewport(1440, 900);
      }
      if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
        // Presentation fixtures in the real Settings webview. Save/override/failure
        // semantics are separately covered by the real-Serve/Host tests, not this injection.
        const base = api.__testing.getSettingsPanelState().state;
        const showState = async (state: typeof base) => {
          await settings.evaluate(`window.dispatchEvent(new MessageEvent('message', {data:{channel:'state', messageId:'i18n-visual-state', content:${JSON.stringify(state)}}}))`);
        };
        await settings.setViewport(1024, 900);
        try {
          for (const [name, patch, check] of [
            ["saving-fixture", { languageStatus: "saving" }, `document.querySelector('[data-testid="settings-language"]')?.disabled`],
            ["failed-fixture", { languageStatus: "failed", error: "[fixture] storage write failed" }, `document.querySelector('[role="alert"]')?.textContent.includes('[fixture]')`],
            ["disconnected-fixture", { ready: false, languageStatus: undefined }, `document.querySelector('[data-testid="settings-language"]')?.disabled`],
            ["override-fixture", { languageStatus: undefined, uiPreferences: { ...base.uiPreferences!, envOverride: true } }, `document.body.textContent.includes('TOMCAT__UI__LANGUAGE')`],
          ] as const) {
            await showState({ ...base, ...patch });
            await waitFor(() => settings.evaluate<boolean>(`Boolean(${check})`));
            await capture(settings, `settings-${language}-${name}`);
          }
        } finally { await showState(base); await settings.setViewport(1440, 900); }
      }
      await api.__testing.focusWebview();
      assert.equal(await chat.evaluate<string>("document.querySelector('[data-testid=\"composer-input\"]').textContent"), draft);
      await rowAction("pin");
      await waitFor(() => api.__testing.getWebviewState().sessions.some(session => session.sessionId === target && session.isPinned));
      assert.equal(api.__testing.getWebviewState().activeSessionId, active, "Pinning must not switch the active session");
      assert.equal(await chat.evaluate<boolean>("!!document.querySelector('[data-testid=\"session-dropdown\"]')"), true, "Pinning must leave the menu open");
      await waitFor(() => chat.evaluate<boolean>(`(() => { const button = document.querySelector('.codicon-pinned')?.closest('button'); return button?.getAttribute('aria-pressed') === 'true' && button.hasAttribute('title') && !button.textContent.trim(); })()`));
      if (language === "en") assert.equal(await chat.evaluate<string>(`document.querySelector('.codicon-pinned')?.closest('button')?.getAttribute('title')`), en["session.unpin"]);
      await chat.hover("session-option");
      await capture(chat, `pinned-${language}`);
      await rowAction("trash");
      await chat.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "delete-session-cancel"), "Delete confirmation must render");
      assert.equal(await chat.evaluate<string>("document.activeElement?.getAttribute('data-testid')"), "delete-session-cancel");
      await capture(chat, `delete-confirm-${language}`);
      await chat.click("delete-session-cancel");
      assert.ok(api.__testing.getWebviewState().sessions.some(session => session.sessionId === target));
      assert.equal(await chat.evaluate<boolean>("!!document.querySelector('[data-testid=\"session-dropdown\"]') && document.activeElement !== document.body"), true, "Cancelling deletion must preserve the menu and focus");
      await rowAction("pinned");
      await waitFor(() => api.__testing.getWebviewState().sessions.some(session => session.sessionId === target && !session.isPinned));
    }
    await rowAction("trash");
    await chat.click("delete-session-delete");
    await waitFor(() => !api.__testing.getWebviewState().sessions.some(session => session.sessionId === target));
    assert.equal(api.__testing.getWebviewState().activeSessionId, active);
    assert.equal(await chat.evaluate<string>("document.querySelector('[data-testid=\"composer-input\"]').textContent"), draft);
    await chat.focusAndPress("session-select", "Escape");
    await waitFor(() => chat.evaluate<boolean>("!document.querySelector('[data-testid=\"session-dropdown\"]')"));
    await chat.evaluate("window.dispatchEvent(new CustomEvent('tomcat:test:set-composer-value', {detail:{testId:'composer-input',value:''}}))");
    for (const language of ["zh-CN", "en"] as const) {
      await setLanguage(language);
      await api.__testing.focusWebview();
      await api.__testing.sendWebviewIntent({ type: "prompt", messageId: `review-visual-${language}`, data: { sessionId: active, text: "plan review decision showcase" } });
      await chat.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "approval-option-review-plan-skip"), "Fixed review choices must render");
      const approval = api.__testing.getWebviewState().sessionViews[active].timeline.find(item => item.type === "approval" && !item.resolved);
      assert.ok(approval?.type === "approval");
      const parent = api.__testing.getWebviewState().sessionViews[active].timeline.find(item => item.type === "tool" && item.toolCallId === approval.request.toolCallId);
      assert.ok(parent?.type === "tool");
      assert.equal(parent.toolName, "create_plan");
      assert.equal(parent.status, "running");
      const footerBounds = await chat.evaluate<{ modelRight: number; contextLeft: number }>(`(() => ({ modelRight: document.querySelector('[data-testid="model-select"]').getBoundingClientRect().right, contextLeft: document.querySelector('[data-testid="context-ratio"]').getBoundingClientRect().left }))()`);
      assert.ok(footerBounds.modelRight <= footerBounds.contextLeft + 1, `Model label must not overlap Ctx: ${JSON.stringify(footerBounds)}`);
      assert.equal(await chat.evaluate<boolean>("!!document.querySelector('[data-testid=\"approval-option-review-plan-__custom__\"]')"), false);
      await capture(chat, `review-${language}`);
      await api.__testing.sendWebviewIntent({ type: "deleteSession", messageId: `busy-delete-${language}`, data: { sessionId: active } });
      await waitFor(() => api.__testing.getWebviewState().sessionActionFeedback?.code === "busy");
      await waitFor(() => chat.evaluate<boolean>("!!document.querySelector('.tc-session-action-feedback')"));
      assert.ok(api.__testing.getWebviewState().sessions.some(session => session.sessionId === active));
      await capture(chat, `delete-busy-${language}`);
      await chat.evaluate("document.querySelector('.tc-session-action-feedback button').click()");
      if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
        // Maximize before shrinking, otherwise VS Code stores the 159px minimum
        // sidebar width and restores that width for the next desktop capture.
        await vscode.commands.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar");
        await chat.setViewport(390, 844);
        try { await capture(chat, `review-${language}-narrow`); }
        finally { await chat.setViewport(1440, 900); await vscode.commands.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar"); }
      }
      await chat.focusAndPress("approval-option-review-plan-skip", "Enter");
      await chat.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "approval-continue" && !button.disabled), "Selecting the fixed option must enable Continue");
      await capture(chat, `review-${language}-selected`);
      await chat.focusAndPress("approval-continue", "Enter");
      await waitFor(() => !api.__testing.getWebviewState().sessionViews[active]?.busy);
      const completed = api.__testing.getWebviewState().sessionViews[active].timeline.find(item => item.type === "tool" && item.toolCallId === parent.toolCallId);
      assert.ok(completed?.type === "tool");
      assert.equal(completed.toolName, "create_plan");
      assert.equal(completed.status, "complete");
      assert.deepEqual(completed.args, parent.args);
      assert.equal(completed.planActivity?.total, 1);
      await capture(chat, `review-${language}-complete`);
    }
    const workspaceRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
    assert.ok(workspaceRoot);
    const planDirectory = path.join(workspaceRoot, ".agents", "e2e", "product-i18n");
    const planPath = path.join(planDirectory, "locale.plan.md");
    await fs.mkdir(planDirectory, { recursive: true });
    await fs.writeFile(planPath, "---\nplan_id: locale-preview\nname: User plan 用户计划\nstate: planning\ntodos:\n- id: first\n  content: User task 用户任务\n  status: pending\n---\n# User plan 用户计划\n\nKeep this user-authored content unchanged.\n");
    await vscode.commands.executeCommand("vscode.openWith", vscode.Uri.file(planPath), "tomcat.planPreview");
    await waitForPlanPreviewDom(api, planPath, snapshot => snapshot.bodyHasContent);
    const plan = await SettingsFrameDriver.connectFromEnvironment(".tc-plan-preview__body");
    try {
      for (const language of ["zh-CN", "en"] as const) {
        await setLanguage(language);
        await vscode.commands.executeCommand("vscode.openWith", vscode.Uri.file(planPath), "tomcat.planPreview");
        await waitFor(() => plan.evaluate<boolean>(`document.documentElement.lang === ${JSON.stringify(language)}`));
        assert.ok(await plan.evaluate<boolean>("document.body.textContent.includes('Keep this user-authored content unchanged.')"));
        await capture(plan, `plan-${language}`);
        await plan.setViewport(1024, 900);
        try { await capture(plan, `plan-${language}-narrow`); }
        finally { await plan.setViewport(1440, 900); }
      }
    } finally { plan.close(); await vscode.commands.executeCommand("workbench.action.closeActiveEditor"); await fs.unlink(planPath); }
    const imageSession = await createFreshWebviewSession(api, "locale-image-preview");
    const imageIdle = waitForEvent(api, { sessionId: imageSession, type: "agent_idle" });
    await api.__testing.sendWebviewIntent({ type: "prompt", messageId: "locale-image-prompt", data: { sessionId: imageSession, text: "tool image showcase" } });
    await imageIdle;
    await chat.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "tool-row-toggle"), "Image tool row must render");
    await chat.click("tool-row-toggle");
    await waitFor(() => chat.evaluate<boolean>("!!document.querySelector('.tc-tool-row .tc-attachment-strip button')"));
    await chat.evaluate("document.querySelector('.tc-tool-row .tc-attachment-strip button').click()");
    const image = await SettingsFrameDriver.connectFromEnvironment('[data-testid="preview-stage"]');
    try {
      await waitFor(() => image.evaluate<boolean>("Boolean(document.querySelector('[data-testid=\"preview-stage-image\"]')?.naturalWidth)"));
      for (const language of ["zh-CN", "en"] as const) {
        await setLanguage(language);
        // Reuse the thumbnail's real open/reveal path, not an assumed editor tab order.
        await chat.evaluate("document.querySelector('.tc-tool-row .tc-attachment-strip button').click()");
        await waitFor(() => image.evaluate<boolean>(`document.documentElement.lang === ${JSON.stringify(language)}`));
        await capture(image, `image-${language}`);
        await image.setViewport(1024, 900);
        try {
          assert.ok(await image.evaluate<boolean>(`[...document.querySelectorAll('header button')].every(button => { const r=button.getBoundingClientRect(); return r.width > 0 && r.left >= 0 && r.right <= innerWidth + 1; })`), "Image toolbar actions, including Close, must fit the narrow pane");
          await capture(image, `image-${language}-narrow`);
        }
        finally { await image.setViewport(1440, 900); }
      }
    } finally { image.close(); await vscode.commands.executeCommand("workbench.action.closeActiveEditor"); }
    // The fake backend resets language at restart; persistence is covered by real-Serve tests.
    await chat.click("settings-button");
    await setLanguage("zh-CN");
    await api.__testing.restartServe();
    await api.__testing.waitForWebviewReady();
    await waitFor(() => {
      const state = api.__testing.getSettingsPanelState().state;
      return state.ready && state.uiPreferences?.language === "auto" && state.uiPreferences.effective === "en";
    });
    await waitFor(() => settings.evaluate<boolean>(`document.querySelector('[data-testid="settings-language"]')?.value === 'auto' && document.documentElement.lang === 'en'`));
    assert.equal(await chat.evaluate<string>("document.documentElement.lang"), "en");
    await capture(settings, "settings-after-restart");
  } catch (error) {
    failed = true;
    if (process.env.TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR) {
      await chat.capture(path.join(process.env.TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR, "session-language-failure.png")).catch(captureError => console.warn("Failure capture", captureError));
    }
    throw error;
  } finally {
    try { await setLanguage("en"); await chat.setViewport(1440, 900); }
    catch (error) { if (!failed) throw error; console.warn("Language scenario cleanup failed after the primary failure", error); }
    finally { settings.close(); chat.close(); }
  }
}

export async function assertMessageQueueDocksFlow(api: TomcatExtensionApi): Promise<void> {
  await api.__testing.focusWebview(); await api.__testing.waitForWebviewReady();
  const sessionId = await createFreshWebviewSession(api, "message-queue-docks");
  const view = () => api.__testing.getWebviewState().sessionViews[sessionId];
  async function prompt(text: string, userMessageId: string, idle = true) {
    api.__testing.clearObservedEvents();
    const complete = waitForEvent(api, { type: idle ? "agent_idle" : "agent_start", sessionId });
    await api.__testing.sendWebviewIntent({ type: "prompt", messageId: userMessageId, data: { sessionId, text, userMessageId } }); await complete;
  }
  await prompt("session files dock edit", "queue-files");
  await prompt("answer card showcase", "queue-hold", false);
  const driver = await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  const theme = vscode.workspace.getConfiguration("workbench").get<string>("colorTheme");
  try {
    await waitForWebviewDomSnapshot(api, snapshot => snapshot.activeSessionId === sessionId && snapshot.html.includes('contenteditable="true"') ? true : undefined);
    await driver.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "stop-button") && !snapshot.buttons.some(button => button.testId === "send-button"), "Busy empty composer shows only Stop");
    for (const text of ["Queued X — 调整当前任务", "Queued Y — 后续工作"]) {
      if (text.startsWith("Queued X")) {
        await api.__testing.sendWebviewDomAction({ kind: "pasteClipboardFiles", testId: "composer-input", files: ["#6199e6", "#e5ac61"].map((color, index) => ({
          filename: `queue-image-${index}.svg`, mimeType: "image/svg+xml",
          dataBase64: Buffer.from(`<svg xmlns="http://www.w3.org/2000/svg" width="240" height="140"><rect width="240" height="140" fill="#20242b"/><rect x="18" y="20" width="204" height="34" rx="6" fill="${color}"/><rect x="18" y="70" width="90" height="50" rx="6" fill="${color}"/><rect x="132" y="70" width="90" height="50" rx="6" fill="#8794a5"/></svg>`).toString("base64"),
        })) });
        await waitForWebviewState(api, state => state.sessionViews[sessionId]?.pendingAttachments.length === 2 ? true : undefined);
      }
      await api.__testing.sendWebviewDomAction({ kind: "setInputValue", testId: "composer-input", value: text });
      await driver.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "send-button" && !button.disabled) && !snapshot.buttons.some(button => button.testId === "stop-button"), "Busy populated composer shows only Send");
      if (text.startsWith("Queued X")) {
        assert.equal(await driver.evaluate<boolean>(`!!document.querySelector('[data-testid="composer-surface"] .tc-attachment-strip')`), true);
        assert.equal(await driver.evaluate<boolean>(`(() => {
          const surface = document.querySelector('[data-testid="composer-surface"]');
          const notice = surface.querySelector('.tc-composer__notices').getBoundingClientRect();
          const attachments = surface.querySelector('.tc-attachment-strip').getBoundingClientRect();
          const input = surface.querySelector('[data-testid="composer-input"]').getBoundingClientRect();
          return notice.bottom <= attachments.top && attachments.bottom <= input.top;
        })()`), true, "Tip/notice must appear above attachments, then the input");
        if (process.env.TOMCAT_E2E_SCREENSHOT === "1") await driver.capture(transcriptVisualArtifactPath("composer-normal-attachments-chat.png"));
      }
      await api.__testing.sendWebviewDomAction({ kind: "pressKeyOnTestId", testId: "composer-input", value: "Enter" });
      await waitForWebviewState(api, state => state.sessionViews[sessionId]?.messageQueue?.items.some(item => item.text === text) && !state.sessionViews[sessionId]?.composerDraft?.text ? true : undefined);
      await waitForWebviewDomSnapshot(api, snapshot => snapshot.composerText === "" ? true : undefined);
    }
    assert.equal(view().messageQueue?.items.length, 2);
    await api.__testing.injectServeEvent({ type: "session.todos", sessionId, todos: [{ id: "a", content: "保留主草稿，检查消息队列", status: "in_progress" }, { id: "b", content: "验证独立 Dock", status: "pending" }] });
    await driver.click("files-toggle"); await driver.click("todo-widget-toggle");
    await api.__testing.sendWebviewDomAction({ kind: "setInputValue", testId: "composer-input", value: "Main draft must stay" });
    await api.__testing.sendWebviewDomAction({ kind: "pasteClipboardFiles", testId: "composer-input", files: [{
      filename: "main-draft.svg", mimeType: "image/svg+xml",
      dataBase64: Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="240" height="140"><rect width="240" height="140" rx="8" fill="#26372d"/><path d="M20 105L70 65L115 90L170 35L220 55" fill="none" stroke="#79bd94" stroke-width="10"/></svg>').toString("base64"),
    }] });
    await waitForWebviewState(api, state => state.sessionViews[sessionId]?.pendingAttachments.length === 1 ? true : undefined);
    await driver.click("queue-edit");
    await waitForWebviewState(api, state => state.sessionViews[sessionId]?.messageQueue?.editingId ? true : undefined);
    await driver.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "queue-edit-send-button" && !button.disabled), "Queue editor must be rendered before entering text");
    assert.equal(await driver.evaluate<boolean>(`!!document.querySelector('[data-testid="queue-editor"] [data-testid="queue-edit-model-select"]') && !!document.querySelector('[data-testid="composer-area"] [data-testid="queue-editor"]') && !document.querySelector('[data-testid="queue-row"] [data-testid="queue-editor"]')`), true);
    await api.__testing.sendWebviewDomAction({ kind: "setInputValue", testId: "queue-edit-composer-input", value: " edited" });
    await driver.click("queue-edit-send-button");
    await waitForWebviewState(api, state => !state.sessionViews[sessionId]?.messageQueue?.editingId && state.sessionViews[sessionId]?.messageQueue?.items[0].text.includes("edited") ? true : undefined);
    assert.equal(view().pendingAttachments.length, 1, "Saving queued edits must preserve the main draft attachment");
    assert.equal(await driver.evaluate<string>(`document.querySelector('[data-testid="composer-input"]').textContent`), "Main draft must stay");
    const metrics = await driver.evaluate<{ order: string[]; heights: number[]; fonts: string[]; undo: { height: number; width: number }; send: boolean; stop: boolean }>(`(() => {
      const docks = [...document.querySelectorAll('.tc-dock-stack > .tc-dock-section')];
      const undo = document.querySelector('[data-testid="undo-all-files"]').getBoundingClientRect();
      return { order: docks.map(node => node.dataset.testid), heights: docks.map(node => node.querySelector('.tc-session-dock__header').getBoundingClientRect().height), fonts: docks.map(node => getComputedStyle(node.querySelector('.tc-session-dock__toggle')).fontSize), undo: {height:undo.height,width:undo.width}, send:!!document.querySelector('[data-testid="send-button"]'),stop:!!document.querySelector('[data-testid="stop-button"]') };
    })()`);
    assert.deepEqual(metrics.order, ["messages-dock", "files-dock", "todos-dock"]);
    assert.ok(metrics.heights.every(height => height >= 24 && height <= 26), JSON.stringify(metrics));
    assert.ok(metrics.fonts.every(font => font === "12px")); assert.ok(metrics.undo.height >= 24 && metrics.undo.width >= 24);
    assert.ok(metrics.send && !metrics.stop, "Nonempty busy composer must not also show Stop");
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      for (const [width, height, name] of [[1440, 900, "desktop"], [390, 844, "narrow"], [800, 500, "short"]] as const) {
        if (name !== "desktop") await vscode.commands.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar");
        await driver.setViewport(width, height);
        if (name !== "desktop") await driver.waitForSnapshot(snapshot => snapshot.viewport.width >= 300, "Queue capture must use the maximized narrow pane, not the 159px minimum sash");
        for (const [themeName, suffix] of [["Default Dark Modern", "dark"], ["Default Light Modern", "light"]] as const) {
          await vscode.workspace.getConfiguration("workbench").update("colorTheme", themeName, vscode.ConfigurationTarget.Global);
          const target = transcriptVisualArtifactPath(`message-queue-${name}-${suffix}.png`);
          await fs.mkdir(path.dirname(target), { recursive: true });
          // The existing question layout permits shell scrolling in very short windows.
          // Check actual reachability after scrolling, not whether every panel fits at once.
          const bounds = await driver.evaluate<{ footer: number; height: number; actionReachable: boolean }>(`(() => {
            const composer = document.querySelector('[data-testid="composer-area"]');
            composer.scrollIntoView({block:'end'});
            const button = composer.querySelector('.tc-send-button'), r = button.getBoundingClientRect();
            const hit = document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);
            return {footer:composer.getBoundingClientRect().bottom,height:innerHeight,actionReachable:button===hit||button.contains(hit), width:innerWidth, button:r.toJSON(), hit:hit?.outerHTML.slice(0,300)};
          })()`);
          assert.ok(bounds.footer <= bounds.height + 1 && bounds.actionReachable, JSON.stringify(bounds));
          const reachable = await driver.evaluate<boolean>(`(() => {
            const stack = document.querySelector('.tc-dock-stack');
            const content = [...stack.querySelectorAll('.tc-dock-section__content:not([hidden])')];
            if (!content.every(node => node.clientHeight > 0)) return false;
            const button = stack.querySelector('[data-testid="queue-send"]');
            button.scrollIntoView({block:'nearest'});
            const r = button.getBoundingClientRect(), hit = document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);
            const visible = hit === button || button.contains(hit);
            stack.scrollTop = 0;
            return visible;
          })()`);
          assert.ok(reachable, "Expanded Dock content must remain reachable in the shared scroll area");
          await driver.evaluate(`document.querySelector('[data-testid="composer-area"]').scrollIntoView({block:'end'})`);
          await captureWorkbenchArtifacts(target);
          await driver.capture(target.replace(".png", "-chat.png"));
        }
        if (name !== "desktop") { await driver.setViewport(1440, 900); await vscode.commands.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar"); }
      }
      await vscode.commands.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar");
      await driver.setViewport(390, 844);
      await driver.waitForSnapshot(snapshot => snapshot.viewport.width >= 300, "Editor capture needs the actual narrow layout, not a stale 159px sash");
      await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "queue-edit" });
      await driver.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "queue-edit-send-button" && !button.disabled), "Queue editor must be ready for visual capture");
      const layouts = await driver.evaluate<{ normal: string; editing: string; unified: boolean; oneButton: boolean; controlsFit: boolean }>(`(() => {
        const main = document.querySelector('[data-testid="composer-surface"]'), edit = document.querySelector('[data-testid="queue-edit-composer-surface"]');
        const style = node => { const s=getComputedStyle(node); const b=getComputedStyle(node.querySelector('.tc-composer__body')); return [s.borderRadius,s.borderWidth,s.backgroundColor,b.padding,b.gap].join('|'); };
        const controls=[...edit.querySelectorAll('.tc-composer__bar > button, [data-testid="queue-edit-model-select"], [data-testid="queue-edit-mode-select"], [data-testid="queue-edit-cancel"]')];
        return {normal:style(main),editing:style(edit),unified:!!edit.querySelector('.tc-attachment-strip') && !!edit.querySelector('.tc-composer__header'),oneButton:edit.querySelectorAll('.tc-send-button').length===1 && !edit.querySelector('[data-testid="queue-edit-stop-button"]'),controlsFit:controls.every(node=>{const r=node.getBoundingClientRect();return r.x>=0&&r.right<=innerWidth+1&&r.y>=0&&r.bottom<=innerHeight+1;})};
      })()`);
      assert.equal(layouts.normal, layouts.editing, "Normal and edited composer share the same surface and body styles");
      assert.ok(layouts.unified && layouts.oneButton && layouts.controlsFit, JSON.stringify(layouts));
      for (const [themeName, suffix] of [["Default Dark Modern", "dark"], ["Default Light Modern", "light"]] as const) {
        await vscode.workspace.getConfiguration("workbench").update("colorTheme", themeName, vscode.ConfigurationTarget.Global);
        await driver.capture(transcriptVisualArtifactPath(`message-queue-editor-${suffix}-chat.png`));
      }
      await driver.evaluate(`document.querySelector('[data-testid="queue-editor"] [data-testid="attachment-thumb"]').click()`);
      await driver.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "image-lightbox-close"), "Queued editor image opens a large preview");
      await driver.evaluate(`new Promise((resolve, reject) => {
        const timer = setTimeout(() => { clearInterval(check); reject(new Error('Queued SVG full-size preview did not decode')); }, 10000);
        const check = setInterval(() => { const image = document.querySelector('[data-testid="image-lightbox-image"]'); if (image?.complete && image.naturalWidth > 0) { clearInterval(check); clearTimeout(timer); resolve(true); } }, 50);
      })`);
      await driver.capture(transcriptVisualArtifactPath("message-queue-editor-image-chat.png"));
      await driver.click("image-lightbox-close");
      await driver.click("queue-edit-cancel");
      await waitForWebviewState(api, state => !state.sessionViews[sessionId]?.messageQueue?.editingId ? true : undefined);
      await driver.setViewport(1440, 900);
      await vscode.commands.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar");
    }
    await waitForWebviewDomSnapshot(api, snapshot => !snapshot.html.includes('data-testid="queue-editor"') ? true : undefined);
    await driver.click("queue-send");
    await waitForWebviewState(api, state => state.sessionViews[sessionId]?.messageQueue?.items.some(item => item.status === "steering") ? true : undefined);
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      await vscode.workspace.getConfiguration("workbench").update("colorTheme", "Default Dark Modern", vscode.ConfigurationTarget.Global);
      await waitFor(() => driver.evaluate<boolean>("!!document.querySelector('.tc-message-queue__status .tc-codicon-spin')"));
      const animation = await driver.evaluate<{ name: string; duration: string; before: string; after: string; actions: number }>(`(async () => {
        const icon = document.querySelector('.tc-message-queue__status .tc-codicon-spin');
        icon.scrollIntoView({block:'nearest'});
        const style = getComputedStyle(icon);
        const before = style.transform;
        await new Promise(resolve => setTimeout(resolve, 150));
        return {name:style.animationName,duration:style.animationDuration,before,after:getComputedStyle(icon).transform,actions:icon.closest('[data-testid="queue-row"]').querySelectorAll('.tc-message-queue__actions button').length};
      })()`);
      assert.notEqual(animation.name, "none");
      assert.notEqual(animation.before, animation.after, "Sending icon must actually rotate, not just have a spinner class");
      assert.equal(animation.actions, 0, "Sending row is read-only");
      const target = transcriptVisualArtifactPath("message-queue-sending-chat.png");
      await driver.capture(target);
      await fs.writeFile(target.replace(".png", ".animation.json"), JSON.stringify(animation, null, 2));
    }
    // The generic contentEditable setInputValue action pastes at the caret;
    // use Composer's existing replacement hook to actually clear its document.
    await driver.evaluate(`window.dispatchEvent(new CustomEvent('tomcat:test:set-composer-value', {detail:{testId:'composer-input',value:''}}))`);
    await driver.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "send-button" && button.disabled) && !snapshot.buttons.some(button => button.testId === "stop-button"), "An attachment is still input even after clearing the text");
    await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "attachment-remove" });
    await waitForWebviewState(api, state => !state.sessionViews[sessionId]?.pendingAttachments.length ? true : undefined);
    await driver.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "stop-button" && !button.disabled) && !snapshot.buttons.some(button => button.testId === "send-button"), "Clearing the draft restores Stop as the sole action");
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") await driver.capture(transcriptVisualArtifactPath("composer-busy-empty-stop-chat.png"));
    await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "stop-button" });
    await waitForWebviewState(api, state => !state.sessionViews[sessionId]?.busy && state.sessionViews[sessionId]?.messageQueue?.paused ? true : undefined);
    assert.equal(view().messageQueue?.items.length, 1);
    assert.ok(view().messageQueue?.items[0].text.includes("Queued Y"));
    assert.equal(await driver.evaluate<string>(`document.querySelector('[data-testid="composer-input"]').textContent`), "");
    await driver.waitForSnapshot(snapshot => snapshot.buttons.some(button => button.testId === "send-button" && button.disabled) && !snapshot.buttons.some(button => button.testId === "stop-button"), "Idle empty composer keeps a disabled Send");
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") await driver.capture(transcriptVisualArtifactPath("composer-idle-empty-send-chat.png"));
    const retained = view().messageQueue!.items[0].userMessageId;
    await prompt("message queue hold C", "direct-C", false);
    assert.equal(view().messageQueue?.items[0].userMessageId, retained);
    await api.__testing.sendWebviewIntent({ type: "prompt", messageId: "new-D", data: { sessionId, text: "D", userMessageId: "new-D" } });
    await waitForWebviewState(api, state => state.sessionViews[sessionId]?.messageQueue?.items.length === 2 ? true : undefined);
    await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "stop-button" });
    await waitForWebviewState(api, state => !state.sessionViews[sessionId]?.busy ? true : undefined);
    await api.__testing.restartServe(); await api.__testing.waitForWebviewReady();
    assert.ok(Object.values(api.__testing.getWebviewState().sessionViews).every(session => !session.messageQueue?.items.length));
  } catch (error) {
    const target = transcriptVisualArtifactPath("message-queue-failure-chat.png");
    await fs.mkdir(path.dirname(target), { recursive: true });
    await driver.capture(target).catch(captureError => console.warn("Failure capture also failed", captureError));
    throw error;
  } finally {
    if (theme) await vscode.workspace.getConfiguration("workbench").update("colorTheme", theme, vscode.ConfigurationTarget.Global);
    await driver.setViewport(1440, 900); driver.close();
  }
}

export async function assertSessionFilesDockFlow(api: TomcatExtensionApi): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionId = await createFreshWebviewSession(api,"session-files-new");
  async function prompt(text: string, userMessageId: string) {
    api.__testing.clearObservedEvents();
    const done = waitForEvent(api,{type:"agent_idle",sessionId});
    await api.__testing.sendWebviewIntent({messageId:userMessageId,type:"prompt",data:{sessionId,text,userMessageId}});
    await done;
  }
  await prompt("session files dock edit","files-u1");
  const initial = await waitForWebviewState(api,state=>state.sessionViews[sessionId]?.sessionFiles?.files.length ? state.sessionViews[sessionId].sessionFiles : undefined);
  assert.equal(initial.sourceTurnId,"files-u1");
  const filePath = initial.files[0].path;
  const firstAfter = await fs.readFile(filePath,"utf8");
  const driver = await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  try {
    const collapsedUndo = await driver.evaluate<{ height: number; expanded: string }>(`({height:document.querySelector('[data-testid="undo-all-files"]').getBoundingClientRect().height,expanded:document.querySelector('[data-testid="files-toggle"]').getAttribute('aria-expanded')})`);
    assert.ok(collapsedUndo.height >= 24); assert.equal(collapsedUndo.expanded, "false");
    await driver.click("undo-all-files");
    assert.equal(await driver.evaluate<string>(`document.querySelector('[data-testid="files-toggle"]').getAttribute('aria-expanded')`), "false");
    await driver.click("undo-files-cancel");
    await driver.click("files-toggle");
    await driver.hover("session-file-diff");
    assert.equal(await driver.evaluate<string>(`getComputedStyle(document.querySelector('[data-testid="undo-file"]')).opacity`),"1");
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") await captureWorkbenchArtifacts(transcriptVisualArtifactPath("session-files-dock.png"));
    await driver.click("session-file-diff");
    await waitFor(()=>vscode.window.tabGroups.all.some(group=>group.tabs.some(tab=>tab.input instanceof vscode.TabInputTextDiff && tab.input.modified.fsPath===filePath)),15000,"File row must open native diff");
    await waitFor(()=>vscode.workspace.textDocuments.some(document=>document.uri.scheme==="tomcat-diff" && new URLSearchParams(document.uri.query).get("sourceTurnId")==="files-u1" && document.getText()==="first line\noriginal line\n"),15000,"Complete original document must finish resolving");
    let originals = vscode.workspace.textDocuments.filter(document=>document.uri.scheme==="tomcat-diff" && new URLSearchParams(document.uri.query).get("sourceTurnId")==="files-u1");
    assert.ok(originals.some(document=>document.getText()==="first line\noriginal line\n"),"Left side is the full original");
    const oldOriginal = originals[0];
    assert.ok(!oldOriginal.isDirty);
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") await captureWorkbenchArtifacts(transcriptVisualArtifactPath("session-files-native-diff-before-undo.png"));
    await prompt("session files dock question","files-u2");
    assert.equal(api.__testing.getWebviewState().sessionViews[sessionId].sessionFiles?.sourceTurnId,"files-u1");
    await prompt("session files dock edit again","files-u4");
    assert.equal(api.__testing.getWebviewState().sessionViews[sessionId].sessionFiles?.sourceTurnId,"files-u1","Later editing turns retain the cumulative scope");
    await driver.click("session-file-diff");
    assert.equal(oldOriginal.getText(),"first line\noriginal line\n","Follow-up edits still compare against the first original");
    const accepted = await fs.readFile(filePath,"utf8");
    await driver.click("keep-all-files");
    const keepSource = await waitForWebviewState(api,state => {
      const files = state.sessionViews[sessionId]?.sessionFiles;
      return files?.sourceTurnId?.startsWith("keep-") && files.files.length===0 ? files.sourceTurnId : undefined;
    });
    await waitForWebviewDomSnapshot(api,snapshot=>!snapshot.html.includes('data-testid="files-dock"') ? true : undefined);
    assert.equal(await fs.readFile(filePath,"utf8"),accepted,"Keep never changes disk");
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") await captureWorkbenchArtifacts(transcriptVisualArtifactPath("files-keep-all.png"));
    await prompt("session files dock edit","files-u5");
    await waitForWebviewState(api,state=>state.sessionViews[sessionId]?.sessionFiles?.files.length===1 ? true : undefined);
    await driver.click("files-toggle");
    await driver.click("session-file-diff");
    await waitFor(()=>vscode.workspace.textDocuments.some(document=>document.uri.scheme==="tomcat-diff" && new URLSearchParams(document.uri.query).get("sourceTurnId")===keepSource && document.getText()===accepted));
    assert.equal(await fs.readFile(filePath,"utf8"),firstAfter);
    const document=await vscode.workspace.openTextDocument(vscode.Uri.file(filePath));
    // Native diff opened the live document before the fixture's second external write.
    // Wait for VS Code's file watcher to reload it before creating the intentional dirty edit.
    const currentDisk = await fs.readFile(filePath, "utf8");
    await waitFor(() => document.getText() === currentDisk, 15_000, "Live diff document must reload the second write before dirty-buffer protection is tested");
    const edit=new vscode.WorkspaceEdit();edit.insert(document.uri,new vscode.Position(0,0),"unsaved user edit\n");
    assert.ok(await vscode.workspace.applyEdit(edit));assert.equal(document.isDirty,true);
    const diskBefore=await fs.readFile(filePath,"utf8");
    await driver.hover("session-file-diff");await driver.click("undo-file");await driver.click("undo-files-undo");
    await waitForWebviewDomSnapshot(api,snapshot=>snapshot.html.includes("Save or revert unsaved changes") ? true : undefined);
    assert.equal(document.isDirty,true);assert.equal(await fs.readFile(filePath,"utf8"),diskBefore,"Dirty buffer prevented disk restore");
    assert.equal(await document.save(), true, "The intentional user edit must be saved before Undo becomes eligible again");
    await driver.hover("session-file-diff");await driver.click("undo-file");await driver.click("undo-files-undo");
    await waitForWebviewState(api,state=>state.sessionViews[sessionId]?.sessionFiles?.sourceTurnId===keepSource && state.sessionViews[sessionId].sessionFiles?.files.length===0 ? true : undefined);
    assert.equal(await fs.readFile(filePath,"utf8"),accepted,"Undo stops at Keep, not the original session baseline");
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") await captureWorkbenchArtifacts(transcriptVisualArtifactPath("session-files-native-diff.png"));
  } finally { driver.close(); }
}

export async function getTomcatExtensionApi(): Promise<TomcatExtensionApi> {
  const extension =
    vscode.extensions.getExtension<TomcatExtensionApi>(EXTENSION_ID);

  assert.ok(extension, "expected Tomcat extension to be discoverable");
  const exports = await extension.activate();
  void exports.__testing; // Arm event observation before waiting for the panel.
  assert.ok(extension.isActive, "expected Tomcat extension to activate");
  await new Promise((resolve) => setTimeout(resolve, 2_000));
  return exports;
}

async function waitForEvent(
  api: TomcatExtensionApi,
  filter: ObservedEventFilter,
): Promise<void> {
  await api.__testing.waitForEvent({
    timeoutMs: 15_000,
    ...filter,
  });
}

async function waitForSessionState<T>(
  api: TomcatExtensionApi,
  predicate: (
    state: Awaited<
      ReturnType<TomcatExtensionApi["__testing"]["getSessionState"]>
    >,
  ) => T | undefined,
  timeoutMs = 15_000,
): Promise<T> {
  const startedAt = Date.now();
  while (Date.now() - startedAt < timeoutMs) {
    const state = await api.__testing.getSessionState();
    const result = predicate(state);
    if (result !== undefined) {
      return result;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(
    "Timed out waiting for session state to match the expected condition",
  );
}

async function waitForWebviewState<T>(
  api: TomcatExtensionApi,
  predicate: (
    state: ReturnType<TomcatExtensionApi["__testing"]["getWebviewState"]>,
  ) => T | undefined,
  timeoutMs = 15_000,
): Promise<T> {
  const startedAt = Date.now();
  while (Date.now() - startedAt < timeoutMs) {
    const state = api.__testing.getWebviewState();
    const result = predicate(state);
    if (result !== undefined) {
      return result;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  const lastState = api.__testing.getWebviewState();
  const sessions = Object.entries(lastState.sessionViews).map(([sessionId, session]) => ({
    sessionId,
    busy: session.busy,
    approvals: session.timeline.filter((item) => item.type === "approval"),
    queue: session.messageQueue,
    draft: session.composerDraft,
    errors: session.timeline.filter(item => item.type === "message" && item.kind === "error"),
  }));
  throw new Error(
    `Timed out waiting for webview state to match the expected condition; last=${JSON.stringify({
      activeSessionId: lastState.activeSessionId,
      connectionStatus: lastState.connectionStatus,
      sessions,
    })}`,
  );
}

function isDiffPreview(uri: vscode.Uri, sessionId: string, toolCallId: string): boolean {
  const query = new URLSearchParams(uri.query);
  return uri.scheme === "tomcat-diff" &&
    query.get("sessionId") === sessionId && query.get("toolCallId") === toolCallId;
}

async function waitForDiffPreview(
  sessionId: string,
  toolCallId: string,
  expected: readonly { before: string; after: string }[],
): Promise<readonly vscode.TextDocument[]> {
  let documents: vscode.TextDocument[] = [];
  await waitFor(() => {
    documents = vscode.workspace.textDocuments.filter((document) =>
      !document.isClosed && isDiffPreview(document.uri, sessionId, toolCallId));
    return expected.every((fragment, index) =>
      (["original", "proposed"] as const).every((side) => documents.some((document) => {
        const query = new URLSearchParams(document.uri.query);
        return query.get("fragment") === String(index) && query.get("side") === side &&
          stripTerminalNewline(document.getText()) === (side === "original" ? fragment.before : fragment.after);
      })));
  }, 20_000, `Timed out waiting for actual preview documents for ${sessionId}/${toolCallId}`);
  return documents;
}

async function waitForSettingsPanelState<T>(
  api: TomcatExtensionApi,
  predicate: (
    state: ReturnType<TomcatExtensionApi["__testing"]["getSettingsPanelState"]>,
  ) => T | undefined,
  timeoutMs = 15_000,
): Promise<T> {
  const startedAt = Date.now();
  while (Date.now() - startedAt < timeoutMs) {
    const state = api.__testing.getSettingsPanelState();
    const result = predicate(state);
    if (result !== undefined) {
      return result;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(
    "Timed out waiting for settings panel state to match the expected condition",
  );
}

async function waitForSettingsPanelDom<T>(
  api: TomcatExtensionApi,
  predicate: (
    dom: Awaited<
      ReturnType<TomcatExtensionApi["__testing"]["captureSettingsDom"]>
    >,
  ) => T | undefined,
  timeoutMs = 15_000,
): Promise<T> {
  // The invariant here is "the settings webview has mounted and already reflects the
  // exact DOM state this scenario is about to assert on". A one-shot
  // `captureSettingsDom()` races the webview mount and flakes, because the call can
  // happen before the panel exists at all. Call this helper directly for DOM-based
  // assertions; do not wrap it in another retry loop unless you are waiting on a
  // different invariant than the DOM snapshot itself.
  const startedAt = Date.now();
  while (Date.now() - startedAt < timeoutMs) {
    try {
      const dom = await api.__testing.captureSettingsDom();
      const result = predicate(dom);
      if (result !== undefined) {
        return result;
      }
    } catch {
      // The settings webview may still be mounting; retry until the deadline.
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(
    "Timed out waiting for settings panel DOM to match the expected condition",
  );
}

async function waitForVisibleDiffPreviewEditors(
  sessionId: string,
  toolCallId: string,
): Promise<void> {
  await waitFor(() => vscode.window.visibleTextEditors.filter((editor) =>
    isDiffPreview(editor.document.uri, sessionId, toolCallId)).length >= 2,
  20_000, `Timed out waiting for visible diff editors for ${toolCallId}`);
}

async function waitForWebviewBootstrapSettled(
  api: TomcatExtensionApi,
  timeoutMs = 40_000,
): Promise<void> {
  await waitForWebviewState(
    api,
    (state) => {
      if (!state.ready) {
        return undefined;
      }
      const activeSessionId = state.activeSessionId;
      if (!activeSessionId) {
        return state.sessions.length === 0 ? state : undefined;
      }
      const activeSessionInList = state.sessions.some(
        (session) => session.sessionId === activeSessionId,
      );
      return activeSessionInList && state.sessionViews[activeSessionId]
        ? state
        : undefined;
    },
    timeoutMs,
  );
}

async function claimActiveWebviewSession(
  api: TomcatExtensionApi,
  messageId: string,
  timeoutMs = 20_000,
): Promise<string> {
  await waitForWebviewBootstrapSettled(api);
  const bootstrapState = api.__testing.getWebviewState();
  if (!bootstrapState.activeSessionId && bootstrapState.sessions.length === 0) {
    return createFreshWebviewSession(api, `${messageId}-bootstrap`, timeoutMs);
  }
  const sessionId = bootstrapState.activeSessionId;
  assert.ok(
    sessionId,
    "expected a bootstrapped active session before switching sessions",
  );
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId },
      messageId,
      type: "switchSession",
    }),
  );
  await waitForWebviewState(
    api,
    (state) =>
      state.activeSessionId === sessionId &&
      state.sessionViews[sessionId]?.ownedByThisFrontend
        ? state
        : undefined,
    timeoutMs,
  );
  return sessionId;
}

async function claimDifferentWebviewSession(
  api: TomcatExtensionApi,
  currentSessionId: string,
  messageId: string,
  timeoutMs = 20_000,
): Promise<string> {
  await waitForWebviewBootstrapSettled(api);
  const candidate = api.__testing
    .getWebviewState()
    .sessions.find(
      (session) => session.sessionId !== currentSessionId,
    )?.sessionId;
  if (candidate) {
    await api.__testing.sendWebviewIntent(
      buildWebviewIntent({
        data: { sessionId: candidate },
        messageId,
        type: "switchSession",
      }),
    );
    await waitForWebviewState(
      api,
      (state) =>
        state.activeSessionId === candidate &&
        state.sessionViews[candidate]?.ownedByThisFrontend
          ? state
          : undefined,
      timeoutMs,
    );
    return candidate;
  }

  const createdSessionId = await createFreshWebviewSession(
    api,
    messageId,
    timeoutMs,
  );
  assert.notEqual(createdSessionId, currentSessionId);
  return createdSessionId;
}

async function createFreshWebviewSession(
  api: TomcatExtensionApi,
  messageId: string,
  timeoutMs = 20_000,
): Promise<string> {
  await waitForWebviewBootstrapSettled(api);
  const knownSessionIds = new Set(
    api.__testing
      .getWebviewState()
      .sessions.map((session) => session.sessionId),
  );
  const sessionId = await api.__testing.createFreshWebviewSession(null);
  assert.ok(
    !knownSessionIds.has(sessionId),
    `${messageId}: test fixture must create a session distinct from the bootstrap session`,
  );
  await waitForWebviewState(
    api,
    (state) =>
      state.activeSessionId === sessionId &&
      state.sessionViews[sessionId]?.ownedByThisFrontend
        ? state
        : undefined,
    timeoutMs,
  );
  return sessionId;
}

/**
 * Exercise the production new-session draft-fork handshake.
 *
 * All other host scenarios use the isolated fixture helper above. They must not wait for a
 * frontend draft capture they are not testing.
 */
async function createDraftForkWebviewSession(
  api: TomcatExtensionApi,
  messageId: string,
  timeoutMs = 20_000,
): Promise<string> {
  await waitForWebviewBootstrapSettled(api);
  const knownSessionIds = new Set(
    api.__testing
      .getWebviewState()
      .sessions.map((session) => session.sessionId),
  );
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { cwd: null },
      messageId,
      type: "newSession",
    }),
  );
  const sessionId = await waitForWebviewState(
    api,
    (state) => {
      const created = state.sessions.find(
        (session) => !knownSessionIds.has(session.sessionId),
      );
      return created?.sessionId;
    },
    timeoutMs,
  );
  await waitForWebviewState(
    api,
    (state) =>
      state.activeSessionId === sessionId &&
      state.sessionViews[sessionId]?.ownedByThisFrontend
        ? state
        : undefined,
    timeoutMs,
  );
  return sessionId;
}

export async function waitForWebviewDomSnapshot<T>(
  api: TomcatExtensionApi,
  predicate: Awaited<
    ReturnType<TomcatExtensionApi["__testing"]["captureWebviewDom"]>
  > extends infer Snapshot
    ? (snapshot: Snapshot) => T | undefined
    : never,
  timeoutMs = 15_000,
): Promise<T> {
  const startedAt = Date.now();
  let lastSnapshot:
    | Awaited<ReturnType<TomcatExtensionApi["__testing"]["captureWebviewDom"]>>
    | undefined;
  while (Date.now() - startedAt < timeoutMs) {
    const snapshot = await api.__testing.captureWebviewDom();
    lastSnapshot = snapshot;
    const result = predicate(snapshot);
    if (result !== undefined) {
      return result;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  const dbg = lastSnapshot
    ? {
        activeSessionId: lastSnapshot.activeSessionId,
        assistantResponseGroups: lastSnapshot.assistantResponseGroups,
        groupFoldTitles: lastSnapshot.groupFoldTitles,
        userPromptPill: lastSnapshot.userPromptPill,
        assistantNoCard: lastSnapshot.assistantNoCard,
        planCardCount: lastSnapshot.planCardCount,
        planFooterSameRow: lastSnapshot.planFooterSameRow,
        planCardTodoCountText: lastSnapshot.planCardTodoCountText,
        composerFooterPlanStatus: lastSnapshot.composerFooterPlanStatus,
        composerPlanStatusInBarCount: lastSnapshot.composerPlanStatusInBarCount,
        ctxLabel: lastSnapshot.ctxLabel,
        fileChipTopWithinStream: lastSnapshot.fileChipTopWithinStream,
        fileChipVisible: lastSnapshot.fileChipVisible,
        historyLoaderVisible: lastSnapshot.historyLoaderVisible,
        planCardTopWithinStream: lastSnapshot.planCardTopWithinStream,
        planNoticeReplayed: lastSnapshot.planNoticeReplayed,
        planStateText: lastSnapshot.planStateText,
        progressRow: lastSnapshot.progressRow,
        loadingShimmerCount: lastSnapshot.loadingShimmerCount,
        planTodos: lastSnapshot.planTodos,
        standaloneThinkingTitles: lastSnapshot.standaloneThinkingTitles,
        todoWidgetVisible: lastSnapshot.todoWidgetVisible,
        todoWidgetExpanded: lastSnapshot.todoWidgetExpanded,
        todoWidgetItemCount: lastSnapshot.todoWidgetItemCount,
        todoWidgetTitle: lastSnapshot.todoWidgetTitle,
        toolRowFlat: lastSnapshot.toolRowFlat,
        toolRowExpandable: lastSnapshot.toolRowExpandable,
        actionToolRowCount: lastSnapshot.actionToolRowCount,
        editDiffBadgeCount: lastSnapshot.editDiffBadgeCount,
        commandBlockCount: lastSnapshot.commandBlockCount,
        ellipsisAboveGroupHeader: lastSnapshot.ellipsisAboveGroupHeader,
        leftGuideLine: lastSnapshot.leftGuideLine,
        sessionTitleUpdated: lastSnapshot.sessionTitleUpdated,
        timelineKinds: lastSnapshot.timelineKinds,
        messageTexts: lastSnapshot.messageTexts,
        toolTitles: lastSnapshot.toolTitles,
        html: (lastSnapshot.html ?? "").slice(0, 4000),
      }
    : undefined;
  throw new Error(
    `Timed out waiting for webview DOM to match the expected condition. lastSnapshot=${JSON.stringify(dbg)}`,
  );
}

async function waitForContextSearchIntent(
  api: TomcatExtensionApi,
  predicate: (
    intent: Extract<WebviewIntent, { type: "searchContext" }>,
  ) => boolean,
  timeoutMs = 15_000,
): Promise<Extract<WebviewIntent, { type: "searchContext" }>> {
  const startedAt = Date.now();
  while (Date.now() - startedAt < timeoutMs) {
    const intent = api.__testing.getLastContextSearchIntent();
    if (intent && predicate(intent)) {
      return intent;
    }
    await pause(100);
  }
  throw new Error("Timed out waiting for context search intent");
}

async function setComposerInputValue(
  api: TomcatExtensionApi,
  value: string,
): Promise<void> {
  await api.__testing.sendWebviewDomAction({
    kind: "setInputValue",
    value,
  });
}

async function clearComposerDraft(
  api: TomcatExtensionApi,
  sessionId: string,
): Promise<void> {
  await api.__testing.sendWebviewDomAction({
    kind: "setInputValue",
    value: "",
  });
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      !snapshot.html.includes('data-testid="composer-reference-chip"')
        ? snapshot
        : undefined,
    10_000,
  );
}

function buildWebviewIntent(
  intent: Exclude<WebviewIntent, { type: "__test.dom_snapshot" }>,
): Exclude<WebviewIntent, { type: "__test.dom_snapshot" }> {
  return intent;
}

function stripTerminalNewline(value: string): string {
  return value.replace(/\r?\n$/u, "");
}

function buildSettingsIntent(intent: SettingsIntent): SettingsIntent {
  return intent;
}

export async function assertWebviewPlanModeSwitchFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionId = await claimActiveWebviewSession(
    api,
    "webview-plan-mode-claim",
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { action: "enter", planId: "fake-plan-interrupt", sessionId },
      messageId: "webview-plan-mode-enter",
      type: "setPlanMode",
    }),
  );
  await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionId];
      return session?.agentMode === "plan" ? session : undefined;
    },
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { action: "build", planId: "fake-plan-interrupt", sessionId },
      messageId: "webview-plan-mode-build",
      type: "setPlanMode",
    }),
  );
  await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionId];
      return session?.agentMode === "chat" &&
        session.activePlan?.state === "executing" &&
        session.busy
        ? session
        : undefined;
    },
    20_000,
  );
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId },
      messageId: "webview-plan-mode-interrupt",
      type: "interrupt",
    }),
  );
  await waitForEvent(api, { sessionId, type: "agent_end" });
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.planStateText === "Plan: pending"
        ? snapshot
        : undefined,
    20_000,
  );
  await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionId];
      return session?.agentMode === "chat" &&
        session.activePlan?.state === "pending" &&
        !session.busy
        ? session
        : undefined;
    },
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { action: "build", planId: "fake-plan-interrupt", sessionId },
      messageId: "webview-plan-mode-resume",
      type: "setPlanMode",
    }),
  );
  const resumed = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes('data-testid="stop-button"') &&
      snapshot.html.includes(en["state.notePlanBuild"]) &&
      snapshot.planStateText === "Plan: executing"
        ? snapshot
        : undefined,
    20_000,
  );
  assert.ok(
    !resumed.timelineKinds.includes("error"),
    "Resume 回到 Chat 且绑定 executing 计划后不应出现 error 气泡/错误消息",
  );
  await waitForEvent(api, { sessionId, type: "agent_end" });
}

export async function assertWebviewCompletedPlanStaysInChat(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionId = await claimActiveWebviewSession(
    api,
    "webview-plan-completion-claim",
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { action: "enter", planId: "fake-plan-complete", sessionId },
      messageId: "webview-plan-completion-enter",
      type: "setPlanMode",
    }),
  );
  await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionId];
      return session?.agentMode === "plan" ? session : undefined;
    },
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { action: "build", planId: "fake-plan-complete", sessionId },
      messageId: "webview-plan-completion-build",
      type: "setPlanMode",
    }),
  );
  await waitForEvent(api, { sessionId, type: "agent_end" });
  const completed = await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionId];
      return session?.agentMode === "chat" &&
        session.activePlan?.state === "completed"
        ? session
        : undefined;
    },
    20_000,
  );
  assert.equal(completed.agentMode, "chat");
  assert.equal(completed.activePlan?.state, "completed");
}

/**
 * Regression guard for the settings key-slot alignment fix. Measure the visible
 * bordered boxes the user actually sees in a model's advanced fields: the
 * key-slot combobox wrapper and its read-only model-ID peer. The refresh button
 * must keep the label rows aligned, and the peer must share the combobox's 38px
 * control height. Real layout geometry only exists in the host webview, so this
 * assertion runs here rather than in jsdom unit tests.
 */
async function assertSettingsKeyFieldsAligned(
  api: TomcatExtensionApi,
  modelId: string,
): Promise<void> {
  const deadline = Date.now() + 15_000;
  let dom:
    | Awaited<ReturnType<TomcatExtensionApi["__testing"]["captureSettingsDom"]>>
    | undefined;
  while (Date.now() < deadline) {
    await api.__testing.sendSettingsDomAction({
      kind: "clickTestId",
      testId: `settings-edit-${modelId}`,
    });
    await pause(150);
    await api.__testing.sendSettingsDomAction({
      kind: "clickTestId",
      testId: "settings-model-advanced",
    });
    await pause(150);
    try {
      dom = await api.__testing.captureSettingsDom();
    } catch {
      // The settings webview may still be mounting; retry until the deadline.
      await pause(150);
      continue;
    }
    if (dom.rects?.keySlotBox && dom.rects?.aliasInput) {
      break;
    }
  }

  const keySlot = dom?.rects?.keySlotBox;
  const peer = dom?.rects?.aliasInput;
  assert.ok(
    keySlot,
    "expected the settings DOM snapshot to expose the key-slot box rect",
  );
  assert.ok(
    peer,
    "expected the settings DOM snapshot to expose the model-ID input rect",
  );

  const topDelta = Math.abs(keySlot.top - peer.top);
  assert.ok(
    topDelta <= 1,
    `expected key-slot and model-ID inputs to align within 1px, got ${topDelta.toFixed(2)}px ` +
      `(keySlot.top=${keySlot.top.toFixed(2)}, modelId.top=${peer.top.toFixed(2)})`,
  );
  const heightDelta = Math.abs(keySlot.height - peer.height);
  assert.ok(
    heightDelta <= 1,
    `expected key-slot and model-ID controls to share height within 1px, got ${heightDelta.toFixed(2)}px ` +
      `(keySlot.height=${keySlot.height.toFixed(2)}, modelId.height=${peer.height.toFixed(2)})`,
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await pause(400);
    await captureTranscriptVisual("settings-alignment", "window", "Tomcat Settings");
  }

  await api.__testing.sendSettingsDomAction({
    kind: "clickTestId",
    testId: "settings-close-model-form",
  });
  await pause(150);
}

export async function assertWebviewAddModelsFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  await waitForWebviewBootstrapSettled(api);

  const relayProvider = `host-e2e-relay-${Date.now().toString(36)}`;
  const modelName = "gpt-5.4";
  const modelId = `${relayProvider}/${modelName}`;
  const keyEnv = "TOMCAT_ADD_MODELS_E2E_API_KEY";
  const relayBaseUrl = `https://${relayProvider}.example.test/v1`;
  const sessionId = await claimActiveWebviewSession(
    api,
    "webview-add-models-claim",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        route: "models",
      },
      messageId: "webview-open-model-settings",
      type: "openSettings",
    }),
  );

  const settingsSnapshot = await waitForSettingsPanelState(
    api,
    (snapshot) =>
      snapshot.visible &&
      snapshot.route === "models" &&
      snapshot.state.ready &&
      snapshot.state.models.some(model => model.source === "builtin") &&
      snapshot.webviewReady
        ? snapshot
        : undefined,
    20_000,
  );
  const builtinModels = settingsSnapshot.state.models.filter(
    (model) => model.source === "builtin",
  );
  assert.ok(
    builtinModels.length > 0,
    "expected the settings panel to expose builtin models so official presets are available",
  );
  assert.ok(
    settingsSnapshot.state.serverVersion,
    "expected the settings panel state to carry the active serve version",
  );
  assert.strictEqual(
    settingsSnapshot.state.expectedCliVersion,
    settingsSnapshot.state.serverVersion,
    "expected the extension to consider the connected fake serve version current",
  );
  await waitForSettingsPanelDom(
    api,
    (dom) =>
      dom.html.includes(
        `Extension v${settingsSnapshot.state.extensionVersion}`,
      ) && dom.html.includes(`Serve v${settingsSnapshot.state.serverVersion}`)
        ? dom
        : undefined,
    20_000,
  );

  await api.__testing.sendSettingsIntent(
    buildSettingsIntent({
      data: {
        model: {
          api: "openai",
          apiKeyEnv: keyEnv,
          baseUrl: relayBaseUrl,
          capabilities: {
            files: false,
            reasoning: true,
            tools: true,
            vision: false,
          },
          contextWindow: 16_384,
          contextWindowOptions: [16_384, 32_768],
          id: modelId,
          modelName,
          provider: relayProvider,
          thinkingFormat: null,
        },
      },
      messageId: "settings-upsert-model",
      type: "upsertModel",
    }),
  );

  await api.__testing.sendSettingsIntent(
    buildSettingsIntent({
      data: {
        envName: keyEnv,
        value: "host-e2e-key",
      },
      messageId: "settings-set-provider-key",
      type: "setProviderKey",
    }),
  );

  const materializedModel = await waitForSettingsPanelState(
    api,
    (snapshot) => {
      const model = snapshot.state.models.find(
        (candidate) => candidate.id === modelId,
      );
      return model?.keyPresent &&
          model.thinkingFormat === "openai" &&
        model.supportedReasoningLevels?.includes("xhigh") &&
        model.contextWindowOptions?.includes(32_768)
        ? model
        : undefined;
    },
    20_000,
  );
  assert.ok(
    materializedModel.supportedReasoningLevels?.includes("xhigh"),
    "expected the materialized relay model to expose xhigh in supportedReasoningLevels",
  );
  assert.ok(
    materializedModel.contextWindowOptions?.includes(32_768),
    "expected the materialized relay model to expose the second Context tier",
  );

  // This assertion owns the two-column desktop form, not the intentional narrow stack.
  await api.__testing.executeCommand("workbench.action.closeSidebar");
  await api.__testing.executeCommand("workbench.action.closeAuxiliaryBar");
  const settingsLayout = await SettingsFrameDriver.connectFromEnvironment();
  try {
    await settingsLayout.setViewport(1440, 900);
    await settingsLayout.waitForSnapshot(snapshot => snapshot.viewport.width > 720,
      "Key-field alignment requires the desktop Settings layout");
    await assertSettingsKeyFieldsAligned(api, modelId);
  } finally { settingsLayout.close(); }

  await api.__testing.sendSettingsIntent(
    buildSettingsIntent({
      data: {
        model: {
          api: "openai",
          apiKeyEnv: keyEnv,
          baseUrl: relayBaseUrl,
          capabilities: {
            files: false,
            reasoning: true,
            tools: true,
            vision: false,
          },
          contextWindow: 16_384,
          contextWindowOptions: [16_384, 32_768],
          id: modelId,
          modelName,
          provider: relayProvider,
          thinkingFormat: "anthropic",
        },
      },
      messageId: "settings-upsert-model-warning",
      type: "upsertModel",
    }),
  );

  const warningState = await waitForSettingsPanelState(
    api,
    (snapshot) => {
      const model = snapshot.state.models.find(
        (candidate) => candidate.id === modelId,
      );
      return model?.thinkingFormat === "anthropic" &&
        snapshot.state.warnings?.some((warning) =>
          warning.includes("reasoning effort"),
        )
        ? snapshot
        : undefined;
    },
    20_000,
  );
  assert.ok(
    warningState.state.warnings?.some((warning) =>
      warning.includes("reasoning effort"),
    ),
    "expected mismatched anthropic thinking format to surface a reasoning effort warning",
  );

  await api.__testing.sendSettingsIntent(
    buildSettingsIntent({
      data: {
        model: {
          api: "openai",
          apiKeyEnv: keyEnv,
          baseUrl: relayBaseUrl,
          capabilities: {
            files: false,
            reasoning: true,
            tools: true,
            vision: false,
          },
          contextWindow: 16_384,
          contextWindowOptions: [16_384, 32_768],
          id: modelId,
          modelName,
          provider: relayProvider,
          thinkingFormat: null,
          supportedSpeeds: ["fast"],
        },
      },
      messageId: "settings-upsert-model-restored",
      type: "upsertModel",
    }),
  );

  await waitForSettingsPanelState(
    api,
    (snapshot) => {
      const model = snapshot.state.models.find(
        (candidate) => candidate.id === modelId,
      );
      return model?.thinkingFormat === "openai" &&
          (!snapshot.state.warnings || snapshot.state.warnings.length === 0)
        ? model
        : undefined;
    },
    20_000,
  );

  const openListInputs = async (id = modelId) => {
    // The host snapshot can include a newly added model before React has mounted its edit button.
    const editId = `settings-edit-${id}`;
    await waitForSettingsPanelDom(api, (dom) => dom.html.includes(`data-testid="${editId}"`) ? dom : undefined);
    await api.__testing.sendSettingsDomAction({ kind: "clickTestId", testId: editId });
    await waitForSettingsPanelDom(api, (dom) => dom.html.includes('data-testid="settings-model-form"') ? dom : undefined);
    await api.__testing.sendSettingsDomAction({ kind: "clickTestId", testId: "settings-model-advanced" });
    await waitForSettingsPanelDom(api, (dom) => dom.html.includes('data-testid="settings-supported-effort-levels"') ? dom : undefined);
  };
  const capacityId = `${relayProvider}/capacity-probe`;
  await api.__testing.sendSettingsIntent(buildSettingsIntent({
    type:'upsertModel', messageId:'capacity-create', data:{model:{
      api:materializedModel.api, apiKeyEnv:materializedModel.apiKeyEnv, baseUrl:relayBaseUrl,
      capabilities:materializedModel.capabilities, provider:relayProvider, id:capacityId, modelName:'capacity-probe',
      contextWindow:400000, maxOutputTokens:32000,
    }},
  }));
  await waitForSettingsPanelState(api, snapshot => snapshot.state.models.find(m => m.id === capacityId));
  await openListInputs(capacityId);
  const click = (testId:string) => api.__testing.sendSettingsDomAction({kind:'clickTestId',testId});
  await click('capacity-fetch');
  await waitForSettingsPanelDom(api, dom => dom.html.includes('capacity-apply') && dom.html.includes('272K') ? dom : undefined);
  await click('capacity-apply');
  const allocated = () => waitForSettingsPanelDom(api, dom => dom.html.includes('value="232000"') && dom.html.includes('200K') && dom.html.includes('32K') && dom.html.split('data-testid="capacity-allocation"').length === 2 ? dom : undefined);
  await allocated();
  await click('settings-save-model');
  await waitForSettingsPanelState(api, snapshot => snapshot.state.models.find(m => m.id === capacityId && m.contextWindow === 232000 && m.maxOutputTokens === 32000 && m.useGlobalOutputReserve === false));
  await waitForSettingsPanelDom(api, dom => !dom.html.includes('settings-model-form') ? dom : undefined);
  await openListInputs(capacityId);
  assert.ok(!(await allocated()).html.includes('capacity-apply'));
  await click('settings-close-model-form');
  await waitForSettingsPanelDom(api, dom => !dom.html.includes('settings-model-form') ? dom : undefined);
  await openListInputs();
  let levelsText = materializedModel.supportedReasoningLevels?.join(", ") ?? "";
  for (const character of ",max，high,") {
    levelsText += character;
    await api.__testing.sendSettingsDomAction({ kind: "setInputValue", testId: "settings-supported-effort-levels", value: levelsText });
    await waitForSettingsPanelDom(api, (dom) => dom.html.includes(`value="${levelsText}"`) ? dom : undefined);
  }
  // The checkbox opens checked from the saved declaration; clearing it saves Standard only.
  await api.__testing.sendSettingsDomAction({ kind: "clickTestId", testId: "settings-supported-speeds" });
  await api.__testing.sendSettingsDomAction({ kind: "clickTestId", testId: "settings-save-model" });
  await waitForSettingsPanelState(api, (snapshot) => {
    const model = snapshot.state.models.find((candidate) => candidate.id === modelId);
    return model?.supportedReasoningLevels?.includes("max") && !model.supportedSpeeds?.length ? model : undefined;
  });
  await waitForSettingsPanelDom(api, (dom) => !dom.html.includes('data-testid="settings-model-form"') ? dom : undefined);
  await openListInputs();
  const reopened = await api.__testing.captureSettingsDom();
  assert.ok(reopened.html.includes(`value="${materializedModel.supportedReasoningLevels?.join(", ")}, max"`), "typed Max must survive save and reopen");
  await api.__testing.sendSettingsDomAction({ kind: "clickTestId", testId: "settings-supported-speeds" });
  await api.__testing.sendSettingsDomAction({ kind: "clickTestId", testId: "settings-save-model" });
  await waitForSettingsPanelState(api, (snapshot) => {
    const model = snapshot.state.models.find((candidate) => candidate.id === modelId);
    return model?.supportedSpeeds?.join() === "fast" ? model : undefined;
  });
  await waitForSettingsPanelDom(api, (dom) => !dom.html.includes('data-testid="settings-model-form"') ? dom : undefined);
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();

  await waitForWebviewState(
    api,
    (state) =>
      state.availableModels.includes(modelId) &&
      state.availableModelReasoningLevels?.[modelId]?.includes("xhigh") &&
      state.availableModelDetails?.[modelId]?.contextWindowOptions?.includes(
        32_768,
      )
        ? state
        : undefined,
    20_000,
  );
  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: "model-select",
  });
  const dropdown = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.html.includes('data-testid="model-dropdown"') &&
      snapshot.html.includes(modelId) &&
      snapshot.modelDropdownHeight > 0
        ? snapshot
        : undefined,
    10_000,
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await captureTranscriptVisual(
      "model-dropdown-open",
      "window",
      "Extension Development Host",
    );
  }
  const modelSelectTop =
    dropdown.composerControlMetrics["model-select"]?.top ?? null;
  assert.ok(
    dropdown.modelDropdownFullyVisible,
    `expected the model dropdown to be fully visible, got top=${dropdown.modelDropdownTop}, bottom=${dropdown.modelDropdownBottom}, left=${dropdown.modelDropdownLeft}, right=${dropdown.modelDropdownRight}, height=${dropdown.modelDropdownHeight}, triggerTop=${modelSelectTop}`,
  );
  assert.ok(
    dropdown.modelDropdownTop !== null && dropdown.modelDropdownTop >= 0,
    `expected the model dropdown to stay inside the viewport, got top=${dropdown.modelDropdownTop}`,
  );
  assert.ok(
    dropdown.modelDropdownBottom !== null &&
      modelSelectTop !== null &&
      dropdown.modelDropdownBottom <= modelSelectTop,
    `expected the model dropdown to open upward above the trigger, got dropdownBottom=${dropdown.modelDropdownBottom}, triggerTop=${modelSelectTop}`,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        modelId,
        sessionId,
      },
      messageId: "webview-set-added-model",
      type: "setModel",
    }),
  );

  await waitForSessionState(
    api,
    (state) =>
      state.sessionId === sessionId && state.model === modelId
        ? state
        : undefined,
    20_000,
  );
  const editTestId = `model-edit-${modelId}`;
  const beforeOpeningConfig = await api.__testing.captureWebviewDom();
  if (!beforeOpeningConfig.html.includes(`data-testid="${editTestId}"`)) {
    await api.__testing.sendWebviewDomAction({
      kind: "clickTestId",
      testId: "model-select",
    });
  }
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.html.includes('data-testid="model-dropdown"') &&
      snapshot.html.includes(`data-testid="${editTestId}"`)
        ? snapshot
        : undefined,
    10_000,
  );
  // Edit remains mounted while its row is inactive so the checkmark can swap
  // without layout jitter. Focus it here to exercise the same visible action
  // keyboard users receive after focusing a model row.
  await api.__testing.sendWebviewDomAction({
    kind: "focusTestId",
    testId: editTestId,
  });
  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: editTestId,
  });
  const configPopover = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.html.includes('data-testid="thinking-level-dropdown"')
        ? snapshot
        : undefined,
    10_000,
  );
  assert.ok(configPopover.html.includes("Speed") && !configPopover.html.includes("Ultrafast"));
  await api.__testing.sendWebviewDomAction({ index: 1, kind: "clickTestId", testId: "speed-option" });
  await waitForWebviewState(api, (state) => state.availableModelDetails?.[modelId]?.selectedSpeed === "fast" ? state : undefined);
  const speedState = await api.__testing.getSessionState();
  assert.equal(speedState.model, modelId, "setting Speed must not switch the active model");
  assert.ok(
    configPopover.html.includes("Xhigh"),
    "expected the Edit popover to show the resolved Xhigh Effort tier",
  );
  assert.ok(
    configPopover.html.includes("32.8K"),
    "expected the Edit popover to show the second Context tier",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await captureTranscriptVisual(
      "model-config-open",
      "window",
      "Extension Development Host",
    );
  }
  await api.__testing.sendWebviewDomAction({
    index: 1,
    kind: "clickTestId",
    testId: "context-window-option",
  });
  await waitForWebviewState(
    api,
    (state) =>
      state.availableModelDetails?.[modelId]?.selectedContextWindow === 32_768
        ? state
        : undefined,
    20_000,
  );
  // The picker component tests exercise the Xhigh button interaction itself.
  // This host test owns the webview-to-serve route and state refresh, avoiding
  // a brittle test-driver index across dynamically supplied effort tiers.
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        level: "xhigh",
        modelId,
        sessionId,
      },
      messageId: "webview-set-added-model-xhigh",
      type: "setThinkingLevel",
    }),
  );
  await waitForSessionState(
    api,
    (state) =>
      state.sessionId === sessionId &&
        state.model === modelId &&
        state.thinkingLevel === "xhigh"
        ? state
        : undefined,
    20_000,
  );
  const selectedLabel = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes(`${modelId} Xhigh`)
        ? snapshot
        : undefined,
    10_000,
  );
  assert.ok(
    selectedLabel.html.includes(`${modelId} Xhigh`),
    "expected the model trigger to show the selected model and reasoning tier",
  );
  api.__testing.clearObservedEvents();
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        text: "reasoning effort probe",
      },
      messageId: "webview-prompt-added-model",
      type: "prompt",
    }),
  );
  await waitForEvent(api, {
    sessionId,
    textIncludes: "reasoning effort: xhigh",
    type: "message_update",
  });
  await waitForEvent(api, {
    sessionId,
    type: "agent_idle",
  });
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    const driver = await WorkbenchFindDriver.connectFromEnvironment();
    const maximizeAuxiliaryBar = "workbench.action.toggleMaximizedAuxiliaryBar";
    let auxiliaryMaximized = false;
    const openConfigForCapture = async (id: string) => {
      const details = await waitForWebviewState(api, (state) => state.availableModelDetails?.[id]);
      const configLabel = `aria-label="Configure ${details.modelName ?? id}"`;
      const editId = `model-edit-${id}`;
      if (!(await api.__testing.captureWebviewDom()).html.includes(`data-testid="${editId}"`)) {
        await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "model-select" });
      }
      await waitForWebviewDomSnapshot(api, (dom) => dom.html.includes(`data-testid="${editId}"`) ? dom : undefined);
      // Programmatic focus scrolls the model list and queues the popover's
      // intentional close-on-scroll handler. Click directly, as the base flow does.
      await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: editId });
      return waitForWebviewDomSnapshot(api, (dom) =>
        dom.html.includes(configLabel) &&
        dom.html.includes('data-testid="speed-option"') === Boolean(details.supportedSpeeds?.length)
          ? dom : undefined,
      );
    };
    try {
      for (const [width, height, suffix] of [[1440, 900, ""], [448, 844, "-narrow"]] as const) {
        if (suffix) {
          const commands = await vscode.commands.getCommands(true);
          assert.ok(commands.includes(maximizeAuxiliaryBar), "VS Code must provide its native auxiliary-bar maximize command");
          await api.__testing.executeCommand(maximizeAuxiliaryBar);
          auxiliaryMaximized = true;
        }
        // Maximize the chat pane: a 390px window split with Settings is not a
        // 390px chat frame. The native activity bar takes approximately 58px.
        await driver.setViewport(width, height);
        await openConfigForCapture(modelId);
        await captureWorkbenchArtifacts(transcriptVisualArtifactPath(`speed-picker${suffix}.png`));
        await openConfigForCapture("fake-model");
        await captureWorkbenchArtifacts(transcriptVisualArtifactPath(`no-speed-picker${suffix}.png`));
      }
    } finally {
      await driver.setViewport(1440, 900);
      if (auxiliaryMaximized) await api.__testing.executeCommand(maximizeAuxiliaryBar);
      driver.close();
    }
    if ((await api.__testing.captureWebviewDom()).html.includes('data-testid="model-dropdown"')) {
      await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "model-select" });
    }
  }
  await api.__testing.restartServe();
  await api.__testing.waitForWebviewReady();
  const restartedState = api.__testing.getWebviewState();
  if (restartedState.activeSessionId) {
    await api.__testing.sendWebviewIntent(
      buildWebviewIntent({
        data: { sessionId: restartedState.activeSessionId },
        messageId: "webview-refresh-model-prefs-after-serve-restart",
        type: "switchSession",
      }),
    );
  }
  try {
    await waitForWebviewState(
      api,
      (state) =>
        state.availableModelDetails?.[modelId]?.selectedContextWindow ===
          32_768 &&
        state.availableModelDetails?.[modelId]?.selectedReasoningLevel ===
          "xhigh" &&
        state.availableModelDetails?.[modelId]?.selectedSpeed === "fast"
          ? state
          : undefined,
      30_000,
    );
  } catch (error) {
    throw new Error(
      `${String(error)}: ${JSON.stringify(api.__testing.getWebviewState().availableModelDetails?.[modelId])}`,
    );
  }
}

export async function assertWebviewMaxReasoningAndLoadingGapFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-max-loading-gap-session",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        modelId: "claude-4.6-sonnet",
        sessionId,
      },
      messageId: "webview-set-claude-model",
      type: "setModel",
    }),
  );
  await waitForSessionState(
    api,
    (state) =>
      state.sessionId === sessionId && state.model === "claude-4.6-sonnet"
        ? state
        : undefined,
    20_000,
  );

  const editTestId = "model-edit-claude-4.6-sonnet";
  const beforeOpeningModelPicker = await api.__testing.captureWebviewDom();
  if (!beforeOpeningModelPicker.html.includes(`data-testid="${editTestId}"`)) {
    await api.__testing.sendWebviewDomAction({
      kind: "clickTestId",
      testId: "model-select",
    });
  }
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes(`data-testid="${editTestId}"`)
        ? snapshot
        : undefined,
    10_000,
  );
  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: editTestId,
  });
  const dropdown = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes('data-testid="thinking-level-dropdown"') &&
      snapshot.html.includes("Max")
        ? snapshot
        : undefined,
    10_000,
  );
  assert.ok(
    dropdown.html.includes("Max"),
    `expected the reasoning menu to expose Max, got html=${dropdown.html.slice(0, 400)}`,
  );
  await api.__testing.sendWebviewDomAction({
    index: 3,
    kind: "clickTestId",
    testId: "thinking-level-option",
  });
  await waitForSessionState(
    api,
    (state) =>
      state.sessionId === sessionId &&
      state.model === "claude-4.6-sonnet" &&
      state.thinkingLevel === "max"
        ? state
        : undefined,
    20_000,
  );

  api.__testing.clearObservedEvents();
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        text: "reasoning effort probe",
      },
      messageId: "webview-max-probe",
      type: "prompt",
    }),
  );
  await waitForEvent(api, {
    sessionId,
    textIncludes: "reasoning effort: max",
    type: "message_update",
  });
  await waitForEvent(api, {
    sessionId,
    type: "agent_idle",
  });

  api.__testing.clearObservedEvents();
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        text: "loading gap showcase",
      },
      messageId: "webview-loading-gap",
      type: "prompt",
    }),
  );

  const progressSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.progressRow &&
      candidate.html.includes('data-testid="progress-row-dots"') &&
      !candidate.html.includes('data-testid="progress-row-label"') &&
      candidate.html.includes('data-testid="stop-button"')
        ? candidate
        : undefined,
    15_000,
  );
  assert.equal(
    progressSnapshot.progressRow,
    true,
    "expected a pre-stream inline progress row",
  );
  assert.ok(
    progressSnapshot.html.includes('data-testid="progress-row-dots"'),
    "expected the pre-stream gap to render a dots-only progress row",
  );
  assert.ok(
    !progressSnapshot.html.includes('data-testid="progress-row-label"'),
    "expected the pre-stream gap to drop the visible Thinking label",
  );
  assert.ok(
    !progressSnapshot.html.includes("tc-codicon-spin") &&
      !progressSnapshot.html.includes("codicon-loading"),
    "expected the pre-stream gap to avoid loading spinner icons",
  );

  const thinkingSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.progressRow &&
      candidate.loadingShimmerCount > 0 &&
      candidate.standaloneThinkingTitles.includes("Thinking") &&
      !candidate.standaloneThinkingTitles.includes("Tomcat · Thinking")
        ? candidate
        : undefined,
    15_000,
  );
  assert.ok(
    thinkingSnapshot.standaloneThinkingTitles.includes("Thinking"),
    `expected the standalone thinking header to read "Thinking", got ${JSON.stringify(thinkingSnapshot.standaloneThinkingTitles)}`,
  );
  assert.ok(
    !thinkingSnapshot.standaloneThinkingTitles.includes("Tomcat · Thinking"),
    `expected the product prefix to stay removed, got ${JSON.stringify(thinkingSnapshot.standaloneThinkingTitles)}`,
  );
  assert.ok(
    thinkingSnapshot.html.includes("codicon-lightbulb") &&
      !thinkingSnapshot.html.includes("tc-codicon-spin") &&
      !thinkingSnapshot.html.includes("codicon-loading"),
    "expected standalone thinking to use a static lightbulb instead of a spinner",
  );

  await waitForEvent(api, {
    sessionId,
    textIncludes: "loading gap complete",
    type: "message_update",
  });
  await waitForEvent(api, {
    sessionId,
    type: "agent_idle",
  });
}

export async function assertWebviewStreamingFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  await waitForWebviewBootstrapSettled(api);
  api.__testing.clearObservedEvents();
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        text: "hello fake tomcat",
      },
      messageId: "webview-stream-1",
      type: "prompt",
    }),
  );
  await waitForEvent(api, {
    textIncludes: "hello from fake tomcat",
    type: "message_update",
  });
  await waitForEvent(api, { type: "agent_idle" });
  const snapshot = await waitForWebviewDomSnapshot(api, (candidate) =>
    candidate.messageTexts.some((text) =>
      /hello from fake tomcat/i.test(text),
    ) &&
    candidate.html.includes('data-testid="send-button"') &&
    !candidate.html.includes('data-testid="stop-button"')
        ? candidate
        : undefined,
  );
  assert.ok(
    snapshot.messageTexts.some((text) => /hello from fake tomcat/i.test(text)),
    "expected webview DOM to render the streamed assistant text",
  );
  assert.ok(
    snapshot.html.includes('data-testid="send-button"') &&
      !snapshot.html.includes('data-testid="stop-button"'),
    "expected normal completion to return the webview composer to send mode",
  );
  const sessionId = snapshot.activeSessionId;
  assert.ok(
    sessionId,
    "expected an active session after the streaming flow completes",
  );

  await api.__testing.injectServeEvent({
    args: { command: "npm test -- --watch=false" },
    sessionId,
    toolCallId: "streaming-bash-error-1",
    toolName: "bash",
    type: "tool_execution_start",
  });
  await api.__testing.injectServeEvent({
    isError: true,
    result: "npm ERR! missing script: test",
    sessionId,
    toolCallId: "streaming-bash-error-1",
    toolName: "bash",
    type: "tool_execution_end",
  });
  const commandSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.commandBlockCount >= 1 &&
      candidate.html.includes("npm test -- --watch=false") &&
      candidate.html.includes("npm ERR! missing script: test")
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    commandSnapshot.commandBlockCount >= 1,
    `expected an errored bash tool to auto-expand into a terminal block, got ${commandSnapshot.commandBlockCount}`,
  );
  // A failed command shows its failure state; the exact command remains in the body.
  assert.ok(
    commandSnapshot.expandedToolTitles.some((title) => title.startsWith(translate("en", "tool.failed", { name: "bash" }))),
    `expected the errored bash row to auto-expand with a failure header, got ${JSON.stringify(commandSnapshot.expandedToolTitles)}`,
  );
  assert.ok(
    commandSnapshot.html.includes("npm test -- --watch=false"),
    "expected the full command to render in the bash terminal body",
  );

  // A successful bash whose title is asynchronously upgraded by utility-flash via
  // a `tool.summary_updated` event; assert the header adopts the purpose phrase
  // while the full command stays in the terminal body.
  await api.__testing.injectServeEvent({
    args: { command: "git status && echo done" },
    sessionId,
    toolCallId: "streaming-bash-summary-1",
    toolName: "bash",
    type: "tool_execution_start",
  });
  await api.__testing.injectServeEvent({
    isError: false,
    result: "On branch main\ndone",
    sessionId,
    toolCallId: "streaming-bash-summary-1",
    toolName: "bash",
    type: "tool_execution_end",
  });
  await api.__testing.injectServeEvent({
    sessionId,
    summaryTitle: "Check git status",
    toolCallId: "streaming-bash-summary-1",
    type: "tool.summary_updated",
  });
  const summarySnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.toolTitles.some((title) =>
        title.includes("Check git status"),
      ) &&
      candidate.html.includes("git status &amp;&amp; echo done")
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    summarySnapshot.toolTitles.some(
      (title) => title.includes("Check git status") && title.includes("git"),
    ),
    `expected the bash header to show the utility purpose + command tags, got ${JSON.stringify(summarySnapshot.toolTitles)}`,
  );
  assert.ok(
    !summarySnapshot.toolTitles.some((title) =>
      title.includes("git status && echo done"),
    ),
    "expected the full command to stay out of the bash header",
  );

  await api.__testing.injectServeEvent({
    sessionId,
    type: "agent_start",
  });
  await api.__testing.injectServeEvent({
    assistantMessageId: "streaming-context-group-1",
    assistantMessageEvent: {
      delta: "Inspecting the README before wrapping up.",
      kind: "thinking_delta",
    },
    message: {},
    sessionId,
    type: "message_update",
  });
  await api.__testing.injectServeEvent({
    args: { path: "README.md" },
    sessionId,
    toolCallId: "streaming-context-tool-1",
    toolName: "read",
    type: "tool_execution_start",
  });
  const runningGroupSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.progressRow &&
      candidate.html.includes("tc-thinking__title--shimmer") &&
      candidate.groupFoldTitles.some((title) => title.includes("README.md")) &&
      !candidate.html.includes("tc-codicon-spin") &&
      !candidate.html.includes("codicon-loading")
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    runningGroupSnapshot.progressRow,
    "expected the shared progress row to stay mounted while the live context group is running",
  );
  assert.ok(
    runningGroupSnapshot.html.includes("tc-thinking__title--shimmer"),
    "expected the live context group header to shimmer while its tool is running",
  );
  assert.ok(
    runningGroupSnapshot.groupFoldTitles.some((title) =>
      title.includes("README.md"),
    ),
    `expected the live context group title to reflect the README read, got ${JSON.stringify(runningGroupSnapshot.groupFoldTitles)}`,
  );

  await api.__testing.injectServeEvent({
    display: { file: "README.md", kind: "file" },
    isError: false,
    result: "# readme\n",
    sessionId,
    toolCallId: "streaming-context-tool-1",
    toolName: "read",
    type: "tool_execution_end",
  });
  const settledBeforeUpgrade = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.progressRow &&
      candidate.html.includes('data-testid="progress-row-dots"') &&
      !candidate.html.includes("tc-thinking__title--shimmer") &&
      candidate.groupFoldTitles.some((title) =>
        title.includes("Read file README.md"),
      ) &&
      !candidate.html.includes("tc-codicon-spin") &&
      !candidate.html.includes("codicon-loading")
        ? candidate
        : undefined,
    20_000,
  );
  assert.equal(
    settledBeforeUpgrade.html.includes("tc-thinking__title--shimmer"),
    false,
    "expected the group header shimmer to stop as soon as the tool completed",
  );
  assert.equal(
    settledBeforeUpgrade.progressRow,
    true,
    "expected the completed-tool gap to fall back to the shared progress row",
  );

  await api.__testing.injectServeEvent({
    assistantMessageId: "streaming-context-group-1",
    message: {},
    sessionId,
    summaryTitle: "Used 1 tool",
    toolCallIds: ["streaming-context-tool-1"],
    turnIndex: 1,
    type: "turn_end",
  });
  const fallbackSummarySnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.progressRow &&
      candidate.groupFoldTitles.some((title) =>
        title.includes("Used 1 tool"),
      ) &&
      !candidate.html.includes("tc-thinking__title--shimmer")
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    fallbackSummarySnapshot.groupFoldTitles.some((title) =>
      title.includes("Used 1 tool"),
    ),
    `expected the grouped transcript header to show the fallback count title first, got ${JSON.stringify(fallbackSummarySnapshot.groupFoldTitles)}`,
  );
  assert.equal(
    fallbackSummarySnapshot.progressRow,
    true,
    "expected the fallback-title gap to keep using the shared progress row",
  );

  await api.__testing.injectServeEvent({
    sessionId,
    summaryTitle: "Used 1 tool for checking the README",
    toolCallIds: ["streaming-context-tool-1"],
    turnIndex: 1,
    type: "turn.summary_updated",
  });
  const upgradedSummarySnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.progressRow &&
      candidate.groupFoldTitles.some((title) =>
        title.includes("Used 1 tool for checking the README"),
      ) &&
      !candidate.html.includes("tc-thinking__title--shimmer")
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    upgradedSummarySnapshot.groupFoldTitles.some((title) =>
      title.includes("Used 1 tool for checking the README"),
    ),
    `expected turn.summary_updated to upgrade the folded transcript title, got ${JSON.stringify(upgradedSummarySnapshot.groupFoldTitles)}`,
  );
  assert.equal(
    upgradedSummarySnapshot.progressRow,
    true,
    "expected summary upgrades to leave the shared progress row lifecycle untouched",
  );

  await api.__testing.injectServeEvent({
    assistantMessageId: "streaming-context-group-1",
    assistantMessageEvent: {
      delta: "The README checks out.",
      kind: "content_delta",
    },
    message: {},
    sessionId,
    type: "message_update",
  });
  const resumedOutputSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.progressRow &&
      candidate.messageTexts.some((text) =>
        text.includes("The README checks out."),
      )
        ? candidate
        : undefined,
    20_000,
  );
  assert.equal(
    resumedOutputSnapshot.progressRow,
    true,
    "expected the shared progress row to stay mounted while assistant output is still streaming",
  );

  await api.__testing.injectServeEvent({
    messages: [],
    sessionId,
    type: "agent_end",
  });
  await api.__testing.injectServeEvent({
    sessionId,
    type: "agent_idle",
    outcome: "completed",
  });
}

export async function assertWebviewBootstrapDegradedFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  await waitForWebviewState(
    api,
    (state) => state.connectionStatus === "degraded" ? state : undefined,
    20_000,
  );
  const degraded = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.html.includes(en["chat.degraded"]) && snapshot.html.includes('data-testid="retry-connection"')
        ? snapshot
        : undefined,
    20_000,
  );
  assert.ok(
    !degraded.html.includes("tc-conn-light--connected"),
    "a degraded bootstrap must not leave the connection indicator green",
  );
  assert.ok(
    !api.__testing.getPromptHistory().some((entry) => entry.message.includes(en["host.failure.bootstrap"])),
    "a visible panel reports the bootstrap failure inline instead of notifying",
  );
  await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "retry-connection" });
  const recovered = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.html.includes("tc-conn-light--connected") ? snapshot : undefined,
    20_000,
  );
  assert.ok(
    !recovered.html.includes(en["chat.degraded"]),
    "successful Retry must replace the degraded state",
  );
}

export async function assertWebviewInterruptFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionId = await claimActiveWebviewSession(
    api,
    "webview-interrupt-claim",
  );
  api.__testing.clearObservedEvents();
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        text: "interrupt please",
      },
      messageId: "webview-interrupt-1",
      type: "prompt",
    }),
  );
  await waitForEvent(api, {
    textIncludes: "partial",
    type: "message_update",
  });
  await waitForWebviewState(
    api,
    (state) => (state.sessionViews[sessionId]?.busy ? state : undefined),
    20_000,
  );
  await api.__testing.injectServeEvent({
    args: { path: "src/app.ts" },
    sessionId,
    toolCallId: "interrupt-tool-1",
    toolName: "edit",
    type: "tool_execution_start",
  });
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes('data-testid="stop-button"') &&
      snapshot.loadingShimmerCount > 0
        ? snapshot
        : undefined,
    20_000,
  );

  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: "stop-button",
  });
  const stopping = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes('data-testid="stop-button"') &&
      snapshot.html.includes("Stopping…") &&
      snapshot.html.includes("disabled")
        ? snapshot
        : undefined,
    5_000,
  );
  void stopping;
  await waitForEvent(api, { type: "agent_interrupted" });
  await waitForEvent(api, {
    textIncludes: "interrupted",
    type: "agent_end",
  });
  await waitForEvent(api, { type: "agent_idle" });

  const settled = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes('data-testid="send-button"') &&
      !snapshot.html.includes('data-testid="stop-button"') &&
      snapshot.loadingShimmerCount === 0 &&
      snapshot.messageTexts.includes("interrupt please")
        ? snapshot
        : undefined,
    20_000,
  );
  void settled;

  await api.__testing.reloadWebview();
  await api.__testing.waitForWebviewReady();
  const reloadedAfterInterrupt = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes('data-testid="send-button"') &&
      !snapshot.html.includes('data-testid="stop-button"') &&
      snapshot.loadingShimmerCount === 0 &&
      snapshot.messageTexts.includes("interrupt please") &&
      snapshot.messageTexts.filter((text) => text === "Tomcat turn interrupted")
        .length === 1
        ? snapshot
        : undefined,
    20_000,
  );
  void reloadedAfterInterrupt;

  const otherSessionId = await claimDifferentWebviewSession(
    api,
    sessionId,
    "webview-interrupt-switch-away",
    20_000,
  );
  assert.notEqual(otherSessionId, sessionId);

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId },
      messageId: "webview-interrupt-switch-back",
      type: "switchSession",
    }),
  );
  const restored = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes('data-testid="send-button"') &&
      !snapshot.html.includes('data-testid="stop-button"') &&
      snapshot.loadingShimmerCount === 0 &&
      snapshot.messageTexts.includes("interrupt please")
        ? snapshot
        : undefined,
    20_000,
  );
  void restored;
}

export async function assertWebviewAnswerCardFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await claimActiveWebviewSession(
    api,
    "webview-answer-card-claim",
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        text: "answer card showcase",
      },
      messageId: "webview-answer-card-1",
      type: "prompt",
    }),
  );
  const approval = await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionId];
      if (!session) {
        return undefined;
      }
      const pending = session.timeline.find(
        (
          item,
        ): item is Extract<
          (typeof session.timeline)[number],
          { type: "approval" }
        > => item.type === "approval" && !item.resolved,
      );
      return pending ? { pending, timeline: session.timeline } : undefined;
    },
    20_000,
  );
  const liveIds = approval.timeline.map((item) => item.id);
  assert.equal(
    new Set(liveIds).size,
    liveIds.length,
    `live ask_question timeline must have unique ids: ${JSON.stringify(liveIds)}`,
  );
  assert.equal(
    approval.timeline.filter(
      (item) =>
        item.type === "tool" &&
        item.toolName === "ask_question" &&
        item.toolCallId === approval.pending.request.toolCallId,
    ).length,
    1,
    "expected one running ask_question tool next to the live approval card",
  );
  const pendingSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId && candidate.approvalCount >= 1
        ? candidate
        : undefined,
    20_000,
  );
  assert.equal(pendingSnapshot.approvalCount, 1);

  const otherSessionId = await claimDifferentWebviewSession(
    api,
    sessionId,
    "webview-answer-card-switch-away",
    20_000,
  );
  assert.notEqual(otherSessionId, sessionId);
  const switchedAway = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === otherSessionId ? candidate : undefined,
    20_000,
  );
  void switchedAway;

  await api.__testing.reloadWebview();
  await api.__testing.waitForWebviewReady();
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId },
      messageId: "webview-answer-card-switch-back",
      type: "switchSession",
    }),
  );
  await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId && candidate.approvalCount >= 1
        ? candidate
        : undefined,
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        requestId: approval.pending.request.requestId,
        sessionId,
        result: {
          answers: [
            {
              optionIds: ["staging"],
              pickedRecommended: true,
              questionId: approval.pending.request.questions[0].id,
              skipped: false,
            },
          ],
          cancelled: false,
        },
      },
      messageId: "webview-answer-card-approve",
      type: "answerQuestion",
    }),
  );

  await waitForEvent(api, { type: "tool_execution_end" });
  const snapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.actionToolRowCount >= 1 &&
      candidate.toolTitles.some((title) => /Asked question/i.test(title)) &&
      candidate.html.includes('data-testid="answer-card"') &&
      candidate.html.includes("Deploy where?") &&
      candidate.html.includes("Staging")
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    snapshot.actionToolRowCount >= 1,
    `expected the answered ask_question row to stay visible, got ${snapshot.actionToolRowCount}`,
  );
  assert.doesNotMatch(snapshot.html, /"optionIds"\s*:/u);

  await api.__testing.reloadWebview();
  const refreshedHistory = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.html.includes('data-testid="answer-card"') &&
      candidate.html.includes("Deploy where?") &&
      candidate.html.includes("Staging") &&
      !candidate.html.includes('data-testid="pending-question-panel"')
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    refreshedHistory.html.includes('data-outcome="answered"'),
    "expected history hydration to preserve the answered outcome",
  );
}

export async function assertWebviewQuestionDisconnectFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await claimActiveWebviewSession(
    api,
    "webview-question-disconnect-claim",
    20_000,
  );
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId, text: "answer card showcase" },
      messageId: "webview-question-disconnect-prompt",
      type: "prompt",
    }),
  );
  const originalQuestion = await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionId];
      const pending = session?.timeline.find(
        (
          item,
        ): item is Extract<
          (typeof session.timeline)[number],
          { type: "approval" }
        > => item.type === "approval" && !item.resolved,
      );
      return pending ? { requestId: pending.request.requestId } : undefined;
    },
    20_000,
  );

  await api.__testing.restartServe();
  await api.__testing.waitForWebviewReady();
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId },
      messageId: "webview-question-disconnect-reselect",
      type: "switchSession",
    }),
  );
  const resumedState = await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionId];
      const resumedQuestion = session?.timeline.find(
        (
          item,
        ): item is Extract<
          (typeof session.timeline)[number],
          { type: "approval" }
        > => item.type === "approval" && !item.resolved,
      );
      return resumedQuestion ? { resumedQuestion, session } : undefined;
    },
    30_000,
  );
  assert.notEqual(
    resumedState.resumedQuestion.request.requestId,
    originalQuestion.requestId,
    "restart must create a fresh live request id for the durable tool call",
  );
  const resumed = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId && candidate.approvalCount >= 1
        ? candidate
        : undefined,
    30_000,
  );
  assert.equal(resumed.approvalCount, 1);
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        requestId: resumedState.resumedQuestion.request.requestId,
        sessionId,
        result: {
          answers: [],
          cancelled: true,
          outcome: "skipped",
        },
      },
      messageId: "webview-question-disconnect-skip",
      type: "answerQuestion",
    }),
  );
  await waitForEvent(api, { type: "tool_execution_end" });
  await waitForEvent(api, { type: "agent_idle" });
  await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId && candidate.approvalCount === 0
        ? candidate
        : undefined,
    20_000,
  );
}

export async function assertWebviewDiffFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  const editFile = requireEnv("TOMCAT_VSCODE_TEST_EDIT_FILE");
  await fs.writeFile(editFile, "before\n", "utf8");
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(api, "webview-diff-claim");

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        text: "approve edit",
      },
      messageId: "webview-approve-1",
      type: "prompt",
    }),
  );
  const { activeSessionId, approval } = await waitForWebviewState(
    api,
    (state) => {
      for (const [sessionId, session] of Object.entries(state.sessionViews)) {
        const pendingApproval = session.timeline.find(
          (
            item,
          ): item is Extract<
            (typeof session.timeline)[number],
            { type: "approval" }
          > => item.type === "approval" && !item.resolved,
        );
        if (pendingApproval) {
          return {
            activeSessionId: sessionId,
            approval: pendingApproval,
          };
        }
      }
      return undefined;
    },
  );
  assert.ok(activeSessionId, "expected the webview to have an active session");
  assert.ok(approval, "expected a pending webview approval");
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        requestId: approval.request.requestId,
        sessionId: activeSessionId,
        result: {
          answers: [
            {
              optionIds: ["approve"],
              pickedRecommended: true,
              questionId: approval.request.questions[0].id,
              skipped: false,
            },
          ],
          cancelled: false,
        },
      },
      messageId: "webview-approve-answer",
      type: "answerQuestion",
    }),
  );

  const toolEnd = await api.__testing.waitForEvent({
    timeoutMs: 20_000,
    type: "tool_execution_end",
  });
  const diffToolCallId =
    "toolCallId" in toolEnd && typeof toolEnd.toolCallId === "string"
      ? toolEnd.toolCallId
      : undefined;
  assert.ok(
    diffToolCallId,
    "expected tool_execution_end to include a toolCallId",
  );
  const snapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === activeSessionId &&
      candidate.actionToolRowCount >= 1 &&
      candidate.editDiffBadgeCount >= 1 &&
      /\+[0-9]+/.test(candidate.html) &&
      /-[0-9]+/.test(candidate.html)
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    snapshot.editDiffBadgeCount >= 1,
    `expected at least one edit diff badge, got ${snapshot.editDiffBadgeCount}`,
  );
  assert.match(snapshot.html, /\+[0-9]+/u);
  assert.match(snapshot.html, /-[0-9]+/u);
  assert.match(snapshot.html, /View diff/u);
  assert.match(snapshot.html, /before/u);
  assert.match(snapshot.html, /after/u);
  assert.doesNotMatch(snapshot.html, /Apply Edit/u);
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId: activeSessionId, toolCallId: diffToolCallId },
      messageId: "webview-diff-open-intent",
      type: "openDiff",
    }),
  );
  await waitForDiffPreview(activeSessionId, diffToolCallId, [{ before: "before", after: "after" }]);
  await waitForVisibleDiffPreviewEditors(activeSessionId, diffToolCallId);
  assert.equal(
    vscode.workspace
      .getConfiguration("diffEditor")
      .get<number>("renderSideBySideInlineBreakpoint"),
    0,
    "expected Tomcat to force a zero inline breakpoint so narrow diff editors stay side-by-side",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    // Close the primary side bar (Explorer) so the diff editor spans the full
    // window width after the runtime breakpoint fix has already kept the diff in
    // a true left/right double-pane layout.
    await vscode.commands.executeCommand("workbench.action.closeSidebar");
    await pause(500);
    // Anchor to the always-present dev-host window title (the diff editor is the
    // active full-width editor here); a diff-tab-specific title does not reliably
    // resolve to window bounds and would skip the capture.
    await captureTranscriptVisual(
      "diff-double-pane",
      "window",
      "Extension Development Host",
    );
    // Restore the Tomcat webview for the remainder of the flow.
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady();
  }
  assert.equal(await fs.readFile(editFile, "utf8"), "after\n");

  await api.__testing.injectServeEvent({
    assistantMessageId: "assistant-read-standalone",
    assistantMessageEvent: {
      delta: "Inspecting README.md",
      kind: "content_delta",
    },
    message: {},
    sessionId: activeSessionId,
    type: "message_update",
  });
  await api.__testing.injectServeEvent({
    args: { path: "README.md" },
    sessionId: activeSessionId,
    toolCallId: "tool-read-standalone",
    toolName: "read",
    type: "tool_execution_start",
  });
  await api.__testing.injectServeEvent({
    display: { file: "README.md", kind: "file" },
    isError: false,
    result: "# readme\n",
    sessionId: activeSessionId,
    toolCallId: "tool-read-standalone",
    toolName: "read",
    type: "tool_execution_end",
  });
  const readSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === activeSessionId &&
      candidate.fileChipVisible &&
      candidate.toolTitles.some((title) => /Read/u.test(title)) &&
      candidate.html.includes("README.md")
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    readSnapshot.fileChipVisible,
    "expected a standalone read row to render a file chip",
  );
}

export async function assertWebviewEditDisplayReplayFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-edit-display-replay-session",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        text: "edit display replay",
      },
      messageId: "webview-edit-display-replay-prompt",
      type: "prompt",
    }),
  );
  await waitForEvent(api, { sessionId, timeoutMs: 20_000, type: "agent_end" });

  const initial = await waitForWebviewDomSnapshot(
    api,
    (snapshot) => {
      const diffButtons = snapshot.html.match(/View diff/gu) ?? [];
      return snapshot.activeSessionId === sessionId &&
        snapshot.actionToolRowCount >= 3 &&
        snapshot.html.includes("single.ts") &&
        snapshot.html.includes("batch-single.ts") &&
        snapshot.html.includes("Edited 2 files") &&
        snapshot.html.includes("1 applied · 1 failed") &&
        diffButtons.length >= 2
        ? snapshot
        : undefined;
    },
    20_000,
  );
  assert.ok(!initial.html.includes("multi-failed.ts"), "Completed batch edit details start folded");
  const expandBatch = async () => {
    await api.__testing.sendWebviewDomAction({ index: 2, kind: "clickTestId", testId: "tool-row-toggle" });
    const snapshot = await waitForWebviewDomSnapshot(api, snapshot => snapshot.activeSessionId === sessionId &&
      snapshot.html.includes("multi-failed.ts") && snapshot.html.includes("multi-applied.ts") ? snapshot : undefined);
    assert.ok(snapshot.html.includes("第 2 段匹配到 3 处"), "Expanded failure keeps the original reason");
    return snapshot;
  };
  await expandBatch();
  assert.ok(
    (initial.html.match(/View diff/gu) ?? []).length >= 2,
    `expected two single-file diff buttons, got html=${initial.html}`,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId, toolCallId: "tc-edit-display-single" },
      messageId: "webview-edit-display-single-open-diff",
      type: "openDiff",
    }),
  );
  await waitForDiffPreview(sessionId, "tc-edit-display-single", [{
    before: "export const mode = 'before';", after: "export const mode = 'after';",
  }]);
  await waitForVisibleDiffPreviewEditors(sessionId, "tc-edit-display-single");

  await api.__testing.reloadWebview();
  const reloaded = await waitForWebviewDomSnapshot(
    api,
    (snapshot) => {
      const diffButtons = snapshot.html.match(/View diff/gu) ?? [];
      return snapshot.activeSessionId === sessionId &&
        snapshot.actionToolRowCount >= 3 &&
        snapshot.html.includes("single.ts") &&
        snapshot.html.includes("batch-single.ts") &&
        snapshot.html.includes("Edited 2 files") &&
        snapshot.html.includes("1 applied · 1 failed") &&
        diffButtons.length >= 2
        ? snapshot
        : undefined;
    },
    20_000,
  );
  assert.ok(!reloaded.html.includes("multi-failed.ts"), "Restored batch edit details also start folded");
  await expandBatch();

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId, toolCallId: "tc-edit-display-batch-single" },
      messageId: "webview-edit-display-batch-single-open-diff",
      type: "openDiff",
    }),
  );
  await waitForDiffPreview(sessionId, "tc-edit-display-batch-single", [{
    before: "export const batch = 'before';", after: "export const batch = 'after';",
  }]);
  await waitForVisibleDiffPreviewEditors(sessionId, "tc-edit-display-batch-single");

  await api.__testing.sendWebviewDomAction({
    index: 0,
    kind: "clickTestId",
    testId: "tool-row-file-toggle",
  });
  const expanded = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes("export const multi = 'after';")
        ? snapshot
        : undefined,
    20_000,
  );
  assert.match(expanded.html, /export const multi = 'after';/u);
}

export async function assertWebviewCompactDiffFlow(api: TomcatExtensionApi): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionId = await createFreshWebviewSession(api, "compact-diff-session");
  await api.__testing.sendWebviewIntent(buildWebviewIntent({
    type: "prompt", messageId: "compact-diff-prompt", data: { sessionId, text: "compact diff preview" },
  }));
  await waitForEvent(api, { sessionId, type: "agent_end", timeoutMs: 20_000 });
  const waitForCards = () => waitForWebviewDomSnapshot(api, snapshot =>
    snapshot.activeSessionId === sessionId && (snapshot.html.match(/data-testid="tool-row-open-diff"/gu) ?? []).length === 2
      ? snapshot : undefined);
  await waitForCards();
  const fragment = (line: number) => {
    const before = Array.from({ length: 7 }, (_, i) => `const value${line - 3 + i} = 'before';`);
    return { before: before.join("\n"), after: before.map((text, i) => i === 3 ? text.replace("before", "after") : text).join("\n") };
  };
  const driver = await WorkbenchFindDriver.connectFromEnvironment();
  try {
    // A real card click must carry its session and open the native page directly.
    await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "tool-row-open-diff", index: 0 });
    await waitForDiffPreview(sessionId, "tc-compact-single", [fragment(236)]);
    await vscode.commands.executeCommand("workbench.action.closeSidebar");
    await driver.setViewport(1440, 1000);
    const singleLabels = await driver.waitForMultiDiffEntries(1);
    assert.match(singleLabels[0], /233-239/u);

    await api.__testing.focusWebview();
    await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "tool-row-open-diff", index: 1 });
    const documents = await waitForDiffPreview(sessionId, "tc-compact-multiple", [fragment(30), fragment(236)]);
    const originalUris = documents.map(document => document.uri.toString()).sort();
    const labels = await driver.waitForMultiDiffEntries(2);
    assert.match(labels[0], /27-33/u);
    assert.match(labels[1], /233-239/u);
    const savedText = documents.map(document => document.getText());
    for (const side of ["original", "modified"] as const) {
      await driver.tryTypingInMultiDiff(side, "MUST_NOT_EDIT_HISTORY");
      await pause(100);
      assert.deepEqual(documents.map(document => document.getText()), savedText, `${side} must be read-only`);
    }
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      await captureWorkbenchArtifacts(transcriptVisualArtifactPath("compact-diff-expanded.png"));
    }

    const file = path.join(requireEnv(TEST_DEFAULT_CWD_ENV), "test-stuff", "compact-diff", "multiple.ts");
    await fs.writeFile(file, "// disk has changed after the historical edit\n", "utf8");
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    await api.__testing.reloadWebview();
    await waitForCards();
    await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "tool-row-open-diff", index: 1 });
    const replay = await waitForDiffPreview(sessionId, "tc-compact-multiple", [fragment(30), fragment(236)]);
    assert.deepEqual(replay.map(document => document.uri.toString()).sort(), originalUris);
    await driver.waitForMultiDiffEntries(2);
    assert.equal(await fs.readFile(file, "utf8"), "// disk has changed after the historical edit\n");
  } finally {
    driver.close();
  }
}

export async function assertWebviewReviewProgressFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-review-progress-session",
  );
  const workspaceDir = requireEnv(TEST_DEFAULT_CWD_ENV);
  await api.__testing.applyWebviewSessionState({
    busy: true,
    model: "gpt-5.4",
    activePlan: {
      id: "plan-review-progress",
      path: path.join(workspaceDir, "plans", "review-progress.plan.md"),
      state: "executing",
    },
    agentMode: "chat",
    sessionId,
  });

  await api.__testing.injectServeEvent({
    args: { ops: [{ id: "todo-1", kind: "set_status", status: "completed" }] },
    sessionId,
    toolCallId: "tc-update-pass",
    toolName: "update_plan",
    type: "tool_execution_start",
  });
  await api.__testing.injectServeEvent({
    planId: "plan-review-progress",
    reviewAttemptId: "plan-review-progress:2",
    round: 2,
    sessionId,
    toolCallId: "tc-update-pass",
    type: "plan.code_review.started",
  } as never);
  const runningPass = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes("Reviewing code...") &&
      /Round 2 · 00:0\d elapsed/u.test(snapshot.html)
        ? snapshot
        : undefined,
    20_000,
  );
  assert.match(runningPass.html, /Round 2 · 00:0\d elapsed/u);

  await api.__testing.injectServeEvent({
    findings: [],
    planId: "plan-review-progress",
    reviewAttemptId: "plan-review-progress:2",
    round: 2,
    rounds: 2,
    sessionId,
    summary: "Review verified.",
    toolCallId: "tc-update-pass",
    type: "plan.code_review",
    verdict: "pass",
  } as never);
  const passed = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes("PASS") &&
      snapshot.html.includes("Review verified.") &&
      !snapshot.html.includes("Reviewing code...")
        ? snapshot
        : undefined,
    20_000,
  );
  assert.ok(passed.html.includes("PASS"));

  await api.__testing.injectServeEvent({
    args: { ops: [{ id: "todo-2", kind: "set_status", status: "completed" }] },
    sessionId,
    toolCallId: "tc-update-fail",
    toolName: "update_plan",
    type: "tool_execution_start",
  });
  await api.__testing.injectServeEvent({
    planId: "plan-review-progress",
    reviewAttemptId: "plan-review-progress:3",
    round: 3,
    sessionId,
    toolCallId: "tc-update-fail",
    type: "plan.code_review.started",
  } as never);
  const runningFail = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes("Reviewing code...") &&
      /Round 3 · 00:0\d elapsed/u.test(snapshot.html)
        ? snapshot
        : undefined,
    20_000,
  );
  assert.match(runningFail.html, /Round 3 · 00:0\d elapsed/u);

  await api.__testing.injectServeEvent({
    findings: [{ area: "logic", note: "Guard missing", severity: "concern" }],
    planId: "plan-review-progress",
    reviewAttemptId: "plan-review-progress:3",
    round: 3,
    rounds: 3,
    sessionId,
    summary: "Add the missing guard before proceeding.",
    toolCallId: "tc-update-fail",
    type: "plan.code_review",
    verdict: "fail",
  } as never);
  const failed = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes("FAIL") &&
      snapshot.html.includes("Add the missing guard before proceeding.") &&
      !snapshot.html.includes("Reviewing code...")
        ? snapshot
        : undefined,
    20_000,
  );
  assert.ok(failed.html.includes("FAIL"));
}

/** Real Chromium/Provider with scripted events and the shared paginated-history fixture. */
export async function assertRequestRetryAndPaginatedResume(api: TomcatExtensionApi): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  await api.__testing.sendWebviewIntent({ type: "ready", messageId: "retry-feedback-bootstrap" });
  await api.__testing.sendSettingsIntent({ type: "settings.ready", messageId: "retry-feedback-settings", data: { route: "general" } });
  const language = async (value: "en" | "zh-CN") => {
    await api.__testing.sendSettingsIntent({ type: "setUiLanguage", messageId: `retry-feedback-${value}`, data: { language: value } });
    await waitFor(() => api.__testing.getWebviewState().locale === value);
  };
  await language("en");
  const sessionId = await createFreshWebviewSession(api, "retry-feedback-session");
  let chat = await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  const maximize = "workbench.action.toggleMaximizedAuxiliaryBar";
  const capture = async (name: string) => {
    if (process.env.TOMCAT_E2E_SCREENSHOT !== "1") return;
    const target = transcriptVisualArtifactPath(`${name}.png`);
    await fs.mkdir(path.dirname(target), { recursive: true });
    await chat.capture(target);
  };
  await api.__testing.executeCommand(maximize);
  try {
    await chat.setViewport(1440, 900);
    await chat.waitForSnapshot(dom => dom.viewport.width >= 1000, "Expected a wide chat viewport");
    await api.__testing.sendWebviewIntent({ type: "prompt", messageId: "retry-feedback-prompt", data: { sessionId, text: "request retry feedback showcase" } });
    await chat.waitForSnapshot(dom => dom.text.includes(translate("en", "progress.retrying", { attempt: 2, maxAttempts: 10 })), "Live retry feedback must render");
    assert.equal(await chat.evaluate("document.querySelectorAll('[data-testid=progress-row]').length"), 1);
    await capture("request-retry-en-desktop");
    await language("zh-CN");
    await chat.setViewport(448, 844);
    await chat.waitForSnapshot(dom => dom.viewport.width >= 320 && dom.viewport.width <= 390, "Expected a narrow visible chat viewport");
    await api.__testing.injectServeEvent({ type: "auto_retry_start", sessionId, attempt: 10, maxAttempts: 10, delayMs: 1000, errorMessage: "overloaded" });
    await waitFor(() => chat.evaluate<boolean>("document.documentElement.lang === 'zh-CN' && document.querySelector('[data-testid=progress-row-label]')?.textContent.includes('10 / 10')"));
    assert.equal(await chat.evaluate("document.documentElement.scrollWidth <= innerWidth"), true);
    await capture("request-retry-zh-narrow");
    await chat.click("stop-button");
    await waitFor(() => !api.__testing.getWebviewState().sessionViews[sessionId].busy);

    // The failure itself arrives through the fake backend's normal prompt/history path.
    await api.__testing.sendWebviewIntent({ type: "prompt", messageId: "long-recovery-prompt", data: { sessionId, text: "long resume card showcase" } });
    await waitForWebviewState(api, state => state.sessionViews[sessionId]?.errorRecovery ?? undefined);
    await chat.waitForSnapshot(dom => dom.buttons.some(b => b.testId === "recover-error-turn"), "Paginated failure must retain Resume");
    assert.equal(api.__testing.getWebviewState().sessionViews[sessionId].timeline.some(item => item.type === "message" && item.id === "long-error" && item.recoveryAction === "resume"), true);
    await chat.evaluate("document.querySelector('[data-testid=recover-error-turn]').scrollIntoView({block:'center'}); true");
    await capture("paginated-resume-zh-narrow");
    await chat.click("cancel-error-recovery");
    await waitFor(() => !api.__testing.getWebviewState().sessionViews[sessionId].errorRecovery);
    const other = await createFreshWebviewSession(api, "retry-feedback-other");
    assert.notEqual(other, sessionId);
    await api.__testing.sendWebviewIntent({ type: "switchSession", messageId: "long-recovery-return", data: { sessionId } });
    await api.__testing.reloadWebview();
    chat.close();
    await api.__testing.waitForWebviewReady();
    chat = await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
    await language("en");
    await chat.setViewport(1440, 900);
    await chat.waitForSnapshot(dom => dom.viewport.width >= 1000 && dom.buttons.some(b => b.testId === "recover-error-turn" && b.name === en["common.resume"]), "Reopened tail must offer manual Resume without a countdown");
    assert.equal(api.__testing.getWebviewState().sessionViews[sessionId].errorRecovery, undefined);
    assert.equal(await chat.evaluate("document.querySelectorAll('[data-testid=progress-row-label]').length"), 0);
    await chat.evaluate("document.querySelector('[data-testid=recover-error-turn]').scrollIntoView({block:'center'}); true");
    await capture("paginated-resume-en-desktop");
    await chat.focusAndPress("recover-error-turn", "Enter");
    await chat.waitForSnapshot(dom => dom.text.includes("same session Resume continued"), "Manual Resume must reach the backend after reload");
    assert.equal(api.__testing.getWebviewState().activeSessionId, sessionId);
  } finally {
    await chat.setViewport(1440, 900);
    await api.__testing.executeCommand(maximize);
    chat.close();
    await language("en");
  }
}

/** Real extension + Chromium, fake backend; one production five-minute timer (no time override). */
export async function assertAutomaticErrorRecoveryCountdown(api: TomcatExtensionApi): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  // The ready notification precedes async bootstrap; await its existing workflow
  // before creating the fixture session so late bootstrap cannot reselect session 1.
  await api.__testing.sendWebviewIntent({ type: "ready", messageId: "recovery-bootstrap" });
  await api.__testing.sendSettingsIntent({ type: "settings.ready", messageId: "recovery-settings-ready", data: { route: "general" } });
  const setLanguage = async (language: "en" | "zh-CN") => {
    await api.__testing.sendSettingsIntent({ type: "setUiLanguage", messageId: `recovery-language-${language}`, data: { language } });
    await waitFor(() => api.__testing.getWebviewState().locale === language);
  };
  await setLanguage("en");
  const retryId = await createFreshWebviewSession(api, "automatic-error-recovery-retry");
  await api.__testing.sendWebviewIntent({ type: "prompt", messageId: "auto-retry-prompt", data: { sessionId: retryId, text: "automatic error recovery countdown" } });
  await waitForWebviewState(api, state => state.sessionViews[retryId]?.errorRecovery ?? undefined);
  const deadline = api.__testing.getWebviewState().sessionViews[retryId].errorRecovery!.dueAt;
  let chat = await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  const capture = async (name: string) => {
    if (process.env.TOMCAT_E2E_SCREENSHOT !== "1") return;
    const target = transcriptVisualArtifactPath(`error-recovery-${name}.png`);
    await fs.mkdir(path.dirname(target), { recursive: true });
    await chat.capture(target);
  };
  const maximize = "workbench.action.toggleMaximizedAuxiliaryBar";
  let maximized = false;
  try {
    await api.__testing.executeCommand(maximize); maximized = true;
    await chat.setViewport(1440, 900);
    await chat.waitForSnapshot(dom => dom.viewport.width >= 1000, "Desktop evidence must capture a genuinely wide panel");
    await chat.waitForSnapshot(dom => dom.buttons.some(b => b.testId === "recover-error-turn" && /Retry.*0[45]:[0-5][0-9]/.test(b.name)), "Retry countdown must render");
    assert.equal(await chat.evaluate(`document.querySelector('[data-testid="recover-error-turn"]').getAttribute('aria-label')`), en["common.retry"]);
    await capture("retry-en-desktop");

    // Destroy the actual browser document, rather than calling the host-only reload seam.
    await chat.evaluate("globalThis.__recoveryDocumentMarker = true; setTimeout(() => location.reload(), 0); true");
    await pause(300); chat.close();
    chat = await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
    await chat.waitForSnapshot(dom => dom.buttons.some(b => b.testId === "cancel-error-recovery"), "Countdown survives a real document reload");
    assert.equal(await chat.evaluate("globalThis.__recoveryDocumentMarker"), undefined);
    assert.equal(api.__testing.getWebviewState().sessionViews[retryId].errorRecovery?.dueAt, deadline);

    const resumeId = await createFreshWebviewSession(api, "automatic-error-recovery-resume");
    await api.__testing.sendWebviewIntent({ type: "prompt", messageId: "auto-resume-prompt", data: { sessionId: resumeId, text: "resume card showcase" } });
    await waitForWebviewState(api, state => state.sessionViews[resumeId]?.errorRecovery ?? undefined);
    await chat.waitForSnapshot(dom => dom.buttons.some(b => b.testId === "recover-error-turn" && /Resume.*0[45]:[0-5][0-9]/.test(b.name)), "Resume countdown must render in English");
    assert.equal(await chat.evaluate(`document.querySelector('[data-testid="recover-error-turn"]').getAttribute('aria-label')`), en["common.resume"]);
    await capture("resume-en-desktop");
    await setLanguage("zh-CN");
    // A maximized 448px workbench leaves a ~390px chat frame after VS Code chrome.
    // Never force a 390px root inside an unchanged 289px sidebar and crop the evidence.
    await chat.setViewport(448, 844);
    await chat.waitForSnapshot(dom => dom.viewport.width >= 320 && dom.viewport.width <= 390, "Narrow evidence must fit the actual visible panel");
    await waitFor(() => chat.evaluate<boolean>(`document.documentElement.lang === 'zh-CN' && !!document.querySelector('[data-testid="error-recovery-countdown"]')`));
    const fits = await chat.evaluate<boolean>(`(() => {
      const actions = document.querySelector('[data-testid="error-recovery-actions"]');
      const buttons = [...actions.querySelectorAll('button')];
      return document.documentElement.scrollWidth <= innerWidth && actions.scrollWidth <= actions.clientWidth + 1
        && buttons.every(button => { const r = button.getBoundingClientRect(); return r.x >= 0 && r.right <= innerWidth; });
    })()`);
    assert.equal(fits, true);
    await capture("resume-zh-390");
    await chat.click("cancel-error-recovery");
    await waitFor(() => !api.__testing.getWebviewState().sessionViews[resumeId].errorRecovery);
    await chat.waitForSnapshot(dom => !dom.buttons.some(b => b.testId === "cancel-error-recovery") && dom.buttons.some(b => b.testId === "recover-error-turn"), "Cancel retains manual Resume");
    await capture("cancelled-zh-390");
    await chat.focusAndPress("recover-error-turn", "Enter");
    await waitFor(() => api.__testing.getWebviewState().sessionViews[resumeId].timeline.some(item => item.type === "message" && item.text.includes("same session Resume continued")));
    await chat.setViewport(1440, 900);
    await api.__testing.executeCommand(maximize); maximized = false;
    await setLanguage("en");

    const foregroundId = await createFreshWebviewSession(api, "automatic-error-recovery-foreground");
    const editorPath = path.join(requireEnv(TEST_DEFAULT_CWD_ENV), "automatic-recovery-focus.txt");
    await fs.writeFile(editorPath, "Automatic background recovery must not steal this editor.\n");
    const document = await vscode.workspace.openTextDocument(editorPath);
    await vscode.window.showTextDocument(document, { preview: false, preserveFocus: false });
    await waitFor(() => chat.evaluate<boolean>("!document.hasFocus()"));
    assert.ok(Date.now() < deadline, "Test setup must finish before the actual five-minute deadline");
    await waitFor(() => api.__testing.getWebviewState().sessionViews[retryId].timeline.some(item => item.type === "message" && item.text.includes("same session retry succeeded")), Math.max(20_000, deadline - Date.now() + 20_000), "Production five-minute timer did not recover the background session");
    // Assert focus before screenshots, which intentionally bring the test window forward.
    assert.equal(api.__testing.getWebviewState().activeSessionId, foregroundId);
    assert.equal(vscode.window.activeTextEditor?.document, document);
    assert.equal(await chat.evaluate("document.hasFocus()"), false);
    assert.equal(api.__testing.getWebviewState().sessionViews[retryId].errorRecovery, undefined);
    await api.__testing.sendWebviewIntent({ type: "switchSession", messageId: "show-auto-success", data: { sessionId: retryId } });
    await chat.waitForSnapshot(dom => dom.text.includes("same session retry succeeded"), "Recovered transcript is visible");
    await api.__testing.executeCommand(maximize); maximized = true;
    await chat.waitForSnapshot(dom => dom.viewport.width >= 1000, "Success evidence must capture a genuinely wide panel");
    await capture("success-en-desktop");
  } finally {
    await chat.setViewport(1440, 900);
    if (maximized) await api.__testing.executeCommand(maximize);
    chat.close();
    await setLanguage("en");
  }
}

export async function assertWebviewRetryRecoveryFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  const failureSummary =
    "API 错误 403 · aigateway.sunmi.com · Request-Id req-host-retry";
  const successText = "same session retry succeeded";
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-retry-recovery-session",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        text: "retry 403 showcase",
      },
      messageId: "webview-retry-recovery-prompt",
      type: "prompt",
    }),
  );
  await api.__testing.waitForEvent({
    sessionId,
    timeoutMs: 20_000,
    type: "agent_end",
  });
  const failedSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.messageTexts.some((text) => text.includes(failureSummary))
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    failedSnapshot.messageTexts.some((text) => text.includes(failureSummary)),
    "expected the failed turn summary to render in the transcript",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady();
    await pause(700);
    await captureTranscriptVisual(
      "same-session-retry-card",
      "window",
      "Extension Development Host",
    );
  }

  // Must exercise the actual error-card action. Sending a second prompt would only prove that
  // the normal composer path works, not that Retry copy-forwards the failed turn durably.
  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: "recover-error-turn",
  });
  await api.__testing.waitForEvent({
    sessionId,
    timeoutMs: 20_000,
    type: "agent_end",
  });
  const recoveredSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.messageTexts.some((text) => text.includes(successText))
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    recoveredSnapshot.messageTexts.some((text) => text.includes(successText)),
    "expected retrying in the same session to produce a successful assistant reply",
  );
  assert.ok(
    recoveredSnapshot.messageTexts.some((text) =>
      text.includes(failureSummary),
    ),
    "a successful Retry must keep its completed failure card for audit context",
  );
  assert.ok(
    recoveredSnapshot.html.includes(en["message.abandoned"]),
    "Retry must render the abandoned input beside its fresh copy-forward message",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady();
    await pause(700);
    await captureTranscriptVisual(
      "same-session-retry-success",
      "window",
      "Extension Development Host",
    );
  }

  await api.__testing.reloadWebview();
  await api.__testing.waitForWebviewReady();
  await waitForWebviewState(
    api,
    (state) => (state.activeSessionId === sessionId ? state : undefined),
    20_000,
  );
  const rehydratedSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.messageTexts.some((text) => text.includes(successText)) &&
      candidate.messageTexts.some((text) => text.includes(failureSummary))
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    rehydratedSnapshot.html.includes(en["message.abandoned"]),
    "rehydration must retain the abandoned input and its fresh copy-forward message",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady();
    await api.__testing.sendWebviewDomAction({
      edge: "top",
      kind: "scrollToEdge",
      testId: "stream-container",
    });
    await pause(700);
    await captureTranscriptVisual(
      "transcript-current-attempt",
      "window",
      "Extension Development Host",
    );
  }
}

export async function assertWebviewRecoveryRejectionFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  const failureSummary =
    "API 错误 403 · aigateway.sunmi.com · Request-Id req-host-retry";
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-retry-rejection-session",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId, text: "retry rejected showcase" },
      messageId: "webview-retry-rejection-prompt",
      type: "prompt",
    }),
  );
  await api.__testing.waitForEvent({
    sessionId,
    timeoutMs: 20_000,
    type: "agent_idle",
  });
  // Exercise the restored durable error card, not the transient live error row
  // that is still being replaced by the agent_idle history refresh.
  await api.__testing.reloadWebview();
  await api.__testing.waitForWebviewReady();
  await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.messageTexts.some((text) => text.includes(failureSummary)) &&
      candidate.html.includes('data-testid="recover-error-turn"')
        ? candidate
        : undefined,
    20_000,
  );

  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: "recover-error-turn",
  });
  const rejected = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.messageTexts.some((text) => text.includes(failureSummary)) &&
      candidate.html.includes(en["host.recoveryStale"]) &&
      candidate.html.includes('data-testid="recover-error-turn"')
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    rejected.html.includes(en["host.recoveryStale"]),
    "a rejected recovery must show its reason inline on the restored error card",
  );
}

export async function assertWebviewResumeCardFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  const failureSummary = "连接中断 · 可继续";
  const successText =
    "same session Resume continued from the healed tool result";
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-resume-card-session",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        text: "resume card showcase",
      },
      messageId: "webview-resume-card-prompt",
      type: "prompt",
    }),
  );
  await api.__testing.waitForEvent({
    sessionId,
    timeoutMs: 20_000,
    type: "agent_end",
  });
  const failedSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.messageTexts.some((text) => text.includes(failureSummary)) &&
      candidate.html.includes("codicon-debug-continue") &&
      candidate.html.includes(">Resume</span>")
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    failedSnapshot.html.includes("codicon-debug-continue") &&
      failedSnapshot.html.includes(">Resume</span>"),
    "a failed turn with fully paired tool results must show Resume",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady();
    await pause(700);
    await captureTranscriptVisual(
      "same-session-resume-card",
      "window",
      "Extension Development Host",
    );
  }

  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: "recover-error-turn",
  });
  await api.__testing.waitForEvent({
    sessionId,
    timeoutMs: 20_000,
    type: "agent_end",
  });
  const resumedSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.messageTexts.some((text) => text.includes(successText)) &&
      candidate.messageTexts.some((text) => text.includes(failureSummary)) &&
      !candidate.html.includes('data-testid="recover-error-turn"')
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    resumedSnapshot.messageTexts.some((text) => text.includes(successText)),
    "Resume must continue the tool turn from the post-error [pending] placeholder",
  );
  assert.ok(
    resumedSnapshot.messageTexts.some((text) => text.includes(failureSummary)),
    "a successful Resume must retain its completed error card",
  );
  assert.ok(
    !resumedSnapshot.html.includes('data-testid="recover-error-turn"'),
    "a completed recovery must consume the one-shot Resume action",
  );
}

export async function assertWebviewCompactControlFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-compact-control-session",
  );
  const snapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) => {
      const newSessionIndex = candidate.html.indexOf(
        'data-testid="new-session-button"',
      );
      const compactIndex = candidate.html.indexOf(
        'data-testid="settings-button"',
      );
      return candidate.activeSessionId === sessionId &&
        newSessionIndex >= 0 &&
        compactIndex > newSessionIndex &&
        candidate.html.includes("codicon-settings-gear")
        ? candidate
        : undefined;
    },
    20_000,
  );
  const newSessionIndex = snapshot.html.indexOf(
    'data-testid="new-session-button"',
  );
  const compactIndex = snapshot.html.indexOf(
    'data-testid="settings-button"',
  );
  assert.ok(
    compactIndex > newSessionIndex,
    "the settings button must be immediately to the right of the new-session button",
  );
  assert.ok(
    snapshot.html.includes("codicon-settings-gear"),
    "the settings control must use the gear codicon",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady();
    await pause(700);
    await captureTranscriptVisual(
      "settings-control-position-and-icon",
      "window",
      "Extension Development Host",
    );
  }
}

export async function assertWebviewToolImageThumbnailFlow(api: TomcatExtensionApi): Promise<void> {
  await api.__testing.focusWebview(); await api.__testing.waitForWebviewReady();
  const sessionId=await createFreshWebviewSession(api,"tool-image-session");
  const idle=waitForEvent(api,{sessionId,type:"agent_idle"});
  await api.__testing.sendWebviewIntent(buildWebviewIntent({type:"prompt",messageId:"tool-image-prompt",data:{sessionId,text:"tool image showcase"}}));
  await idle;
  const tool=await waitForWebviewState(api,state=>{
    const item=state.sessionViews[sessionId]?.timeline.find(item=>item.type==="tool" && item.attachments?.[0]?.hasThumb);
    return item?.type==="tool" ? item : undefined;
  });
  const imageId=tool.attachments![0].id;
  const driver=await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  try {
    await waitForWebviewDomSnapshot(api,s=>s.html.includes('data-testid="tool-row-media-badge"') ? true:undefined);
    assert.equal(await driver.evaluate<number>(`document.querySelectorAll('.tc-tool-row .tc-attachment-strip').length`),0,"images start folded");
    await driver.click("tool-row-toggle");
    await waitForWebviewDomSnapshot(api,s=>s.html.includes('class="tc-attachment-strip__thumb"') ? true:undefined);
    const source=await driver.evaluate<string>(`document.querySelector('.tc-tool-row .tc-attachment-strip img').getAttribute('src')`);
    assert.ok(source.includes("thumbs"),"only a thumbnail is displayed");
    if(process.env.TOMCAT_E2E_SCREENSHOT==="1") await captureWorkbenchArtifacts(transcriptVisualArtifactPath("tool-card-thumbnail.png"));
    await driver.evaluate(`document.querySelector('.tc-tool-row .tc-attachment-strip button').click()`);
    const preview=await SettingsFrameDriver.connectFromEnvironment('[data-testid="preview-stage"]');
    try {
      const deadline=Date.now()+20_000; let loaded=false;
      while(Date.now()<deadline) { loaded=await preview.evaluate<boolean>(`Boolean(document.querySelector('[data-testid="preview-stage-image"]')?.naturalWidth)`); if(loaded) break; await pause(100); }
      assert.ok(loaded,"preview actually decodes the original");
      assert.ok(await preview.evaluate<boolean>(`document.querySelector('header')?.textContent?.includes('Tool images · read')`),"preview identifies the source tool");
      if(process.env.TOMCAT_E2E_SCREENSHOT==="1") await captureWorkbenchArtifacts(transcriptVisualArtifactPath("tool-card-preview.png"));
    } finally { preview.close(); }
    await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
    await api.__testing.reloadWebview(); await api.__testing.waitForWebviewReady();
    const restored=await waitForWebviewState(api,state=>{
      const item=state.sessionViews[sessionId]?.timeline.find(i=>i.type==="tool" && i.attachments?.[0]?.hasThumb);
      return item?.type==="tool" ? item:undefined;
    });
    assert.equal(restored.attachments![0].id,imageId,"live/history image identity is stable");
    const reopened=await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
    try { await reopened.click("tool-row-toggle"); } finally { reopened.close(); }
    await waitForWebviewDomSnapshot(api,s=>s.html.includes('class="tc-attachment-strip__thumb"') ? true:undefined);
    if(process.env.TOMCAT_E2E_SCREENSHOT==="1") await captureWorkbenchArtifacts(transcriptVisualArtifactPath("tool-card-reloaded.png"));
  } finally { driver.close(); }
}

export async function assertWebviewPersistedMessageKindFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-message-kind-session",
  );
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId, text: "message kind showcase" },
      messageId: "webview-message-kind-prompt",
      type: "prompt",
    }),
  );
  await api.__testing.waitForEvent({
    sessionId,
    timeoutMs: 20_000,
    type: "agent_end",
  });

  await api.__testing.reloadWebview();
  await api.__testing.waitForWebviewReady();
  const snapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.html.includes("please answer in Chinese") &&
      candidate.html.includes(en["state.noteNudge"]) &&
      candidate.html.includes(
        "Finish the remaining plan tasks before stopping.",
      ) &&
      candidate.html.includes(en["state.noteSignal"]) &&
      candidate.html.includes("Background task build-1 finished successfully.")
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    snapshot.html.includes("please answer in Chinese"),
    "Steering remains a visible user bubble after hydration",
  );
  assert.ok(
    snapshot.html.includes(en["state.noteNudge"]) &&
      snapshot.html.includes(en["state.noteSignal"]),
    "Nudge and Signal must rehydrate as named system-note boundaries",
  );
  assert.ok(
    (snapshot.html.match(/class="tc-boundary"/gu) ?? []).length >= 2,
    "Nudge and Signal must not fall back to user bubbles after reload",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await captureWorkbenchArtifacts(transcriptVisualArtifactPath("message-kinds-tool-media.png"));
  }
  assert.equal((snapshot.html.match(/data-kind="user"/gu) ?? []).length, 2,
    "only the real prompt and Steering may render as user bubbles; tool_media must stay hidden");
}

export async function assertWebviewMultiSessionFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionA = await createFreshWebviewSession(
    api,
    "webview-new-session-a",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { text: "thread A" },
      messageId: "webview-thread-a",
      type: "prompt",
    }),
  );
  await waitForEvent(api, { sessionId: sessionA!, type: "agent_end" });

  await setComposerInputValue(api, "draft fork survives immediate new session");
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.html.includes("draft fork survives immediate new session")
      ? snapshot
      : undefined,
    10_000,
  );
  const knownBeforeFork = new Set(
    api.__testing
      .getWebviewState()
      .sessions.map((session) => session.sessionId),
  );
  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: "new-session-button",
  });
  const sessionB = await waitForWebviewState(
    api,
    (state) => {
      const active = state.activeSessionId;
      return active && !knownBeforeFork.has(active) ? active : undefined;
    },
    20_000,
  );
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionB &&
      snapshot.html.includes("draft fork survives immediate new session")
        ? snapshot
        : undefined,
    20_000,
  );
  const stateB = api.__testing.getWebviewState();
  assert.notEqual(sessionA, sessionB);

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { text: "thread B" },
      messageId: "webview-thread-b",
      type: "prompt",
    }),
  );
  await waitForEvent(api, { sessionId: sessionB!, type: "agent_end" });

  // SessionBar renders sessions in a collapsed dropdown; the options only
  // exist in the DOM when the dropdown is open. Assert against webview state
  // (the source of truth for multi-session isolation) instead of the DOM.
  const sessions = stateB.sessions.map((tab) => tab.sessionId);
  assert.ok(
    sessions.length >= 2,
    "expected the webview state to track multiple sessions",
  );
  assert.ok(
    sessions.includes(sessionA!),
    "expected session A to remain tracked",
  );
  assert.ok(sessions.includes(sessionB!), "expected session B to be tracked");

  // This is intentionally a real editor input, not a synthetic state frame: the regression
  // happened between the webview's input event and host snapshots.
  const draftB = "session B keeps its own unsent draft";
  await setComposerInputValue(api, draftB);
  await waitForWebviewState(
    api,
    (state) =>
      state.activeSessionId === sessionB &&
      state.sessionViews[sessionB]?.composerDraft?.text === draftB
        ? state
        : undefined,
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId: sessionA },
      messageId: "webview-draft-fork-source-restore",
      type: "switchSession",
    }),
  );
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionA &&
      snapshot.html.includes("draft fork survives immediate new session")
        ? snapshot
        : undefined,
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId: sessionB },
      messageId: "webview-draft-switch-back-to-b",
      type: "switchSession",
    }),
  );
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionB && snapshot.html.includes(draftB)
        ? snapshot
        : undefined,
    20_000,
  );

  // A new webview document must hydrate the same B draft rather than copy A's text or clear B.
  await api.__testing.reloadWebview();
  await waitForWebviewState(
    api,
    (state) =>
      state.activeSessionId === sessionB &&
      state.sessionViews[sessionB]?.composerDraft?.text === draftB
        ? state
        : undefined,
    20_000,
  );
  const reloaded = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionB && snapshot.html.includes(draftB)
        ? snapshot
        : undefined,
    20_000,
  );
  assert.ok(
    reloaded.html.includes(draftB),
    "expected the real webview DOM to display session B's draft after reload",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await captureTranscriptVisual("draft-switch-reload");
  }
}

export async function assertWebviewSessionSwitchRestoreFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();

  const sessionA = await createFreshWebviewSession(
    api,
    "webview-restore-new-session-a",
  );
  const beforeFirstUsage = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionA && snapshot.ctxLabel === ""
        ? snapshot
        : undefined,
    20_000,
  );
  const reservedContextWidth =
    beforeFirstUsage.composerControlMetrics["context-ratio"]?.width;
  assert.ok(
    reservedContextWidth && reservedContextWidth > 0,
    "an unmeasured context label must retain its reserved layout width",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId: sessionA,
        text: "transcript ui",
      },
      messageId: "webview-restore-plan-seed",
      type: "prompt",
    }),
  );
  const initial = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionA &&
      snapshot.ctxLabel === "Ctx 55%" &&
      snapshot.planCardCount === 1 &&
      snapshot.planStateText === "Plan: planning" &&
      !snapshot.disabledTestIds.includes("build-plan")
        ? snapshot
        : undefined,
    20_000,
  );
  assert.match(initial.html, /data-testid="build-plan"/u);
  assert.ok(
    !initial.disabledTestIds.includes("build-plan"),
    "expected Build to be enabled",
  );
  assert.equal(
    initial.composerControlMetrics["context-ratio"]?.width,
    reservedContextWidth,
    "showing the first measured context ratio must not shift the composer controls",
  );
  assert.ok(
    initial.messageTexts.some((text) => /transcript ui/i.test(text)),
    "expected session A transcript to be visible before switching away",
  );

  api.__testing.clearObservedEvents();
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId: sessionA,
        text: "waterline pending second request",
      },
      messageId: "webview-waterline-second-prompt",
      type: "prompt",
    }),
  );
  await waitForEvent(api, {
    sessionId: sessionA,
    type: "context_metrics_update",
  });
  const estimatedWhileBusy = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionA && snapshot.ctxLabel === "Ctx 53%"
        ? snapshot
        : undefined,
    20_000,
  );
  assert.equal(
    estimatedWhileBusy.composerControlMetrics["context-ratio"]?.width,
    reservedContextWidth,
    "an estimate after a measured waterline must update in place without hiding or shifting controls",
  );
  await waitForEvent(api, { sessionId: sessionA, type: "agent_end" });
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionA && snapshot.ctxLabel === "Ctx 57%"
        ? snapshot
        : undefined,
    20_000,
  );

  const sessionB = await createFreshWebviewSession(
    api,
    "webview-restore-new-session-b",
  );
  assert.notEqual(sessionA, sessionB);

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId: sessionA },
      messageId: "webview-restore-switch-back",
      type: "switchSession",
    }),
  );
  const restored = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionA &&
      snapshot.ctxLabel === "Ctx 57%" &&
      snapshot.planCardCount === 1 &&
      snapshot.planStateText === "Plan: planning" &&
      !snapshot.disabledTestIds.includes("build-plan")
        ? snapshot
        : undefined,
    20_000,
  );
  assert.match(restored.html, /data-testid="build-plan"/u);
  assert.ok(
    !restored.disabledTestIds.includes("build-plan"),
    "expected restored Build to be enabled",
  );
  assert.ok(
    restored.messageTexts.some((text) => /transcript ui/i.test(text)),
    "expected session A transcript to remain visible after switching back",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await captureTranscriptVisual("switch-restore");
  }
}

export async function assertTranscriptSwitchBackOrder(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();

  const sessionA = await createFreshWebviewSession(
    api,
    "webview-switch-order-new-session-a",
  );

  const sessionB = await createFreshWebviewSession(
    api,
    "webview-switch-order-new-session-b",
  );
  assert.notEqual(sessionA, sessionB);

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId: sessionA },
      messageId: "webview-switch-order-prime-a",
      type: "switchSession",
    }),
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId: sessionA,
        text: "transcript ui switch back order",
      },
      messageId: "webview-switch-order-seed",
      type: "prompt",
    }),
  );

  await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionA];
      if (!session || state.activeSessionId !== sessionA || !session.busy) {
        return undefined;
      }
      const thinkingBlocks = session.timeline.filter(
        (item) => item.type === "thinking" && item.text.trim().length > 0,
      );
      const tools = session.timeline.filter((item) => item.type === "tool");
      const warnings = session.timeline.filter(
        (item) =>
          item.type === "message" &&
          item.kind === "warn" &&
          item.text === "Tomcat plan warning: rounds_exhausted",
      );
      return thinkingBlocks.length === 1 &&
        tools.length >= 3 &&
        warnings.length === 1
        ? state
        : undefined;
    },
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId: sessionB },
      messageId: "webview-switch-order-to-b",
      type: "switchSession",
    }),
  );

  const whileViewingB = await waitForWebviewState(
    api,
    (state) =>
      state.activeSessionId === sessionB && state.sessionViews[sessionA]?.busy
        ? state
        : undefined,
    20_000,
  );
  assert.equal(
    whileViewingB.sessionViews[sessionA]?.busy,
    true,
    "expected session A to still be busy when switching away",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId: sessionA },
      messageId: "webview-switch-order-back-to-a-prime-history",
      type: "switchSession",
    }),
  );

  await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionA];
      if (
        !session ||
        state.activeSessionId !== sessionA ||
        !session.busy ||
        !session.hasMoreHistory
      ) {
        return undefined;
      }
      return state;
    },
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId: sessionA },
      messageId: "webview-switch-order-load-older",
      type: "loadOlderHistory",
    }),
  );

  await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionA];
      if (!session || state.activeSessionId !== sessionA || !session.busy) {
        return undefined;
      }
      const ghostCount = session.timeline.filter(
        (item) =>
          item.type === "message" &&
          item.kind === "user" &&
          /^ghost prompt /u.test(item.text),
      ).length;
      return ghostCount >= 5 ? state : undefined;
    },
    20_000,
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId: sessionB },
      messageId: "webview-switch-order-second-to-b",
      type: "switchSession",
    }),
  );
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId: sessionA },
      messageId: "webview-switch-order-second-back-to-a",
      type: "switchSession",
    }),
  );

  // The old page was released on exit. Read it back in the new visit, then
  // verify ordering while busy and after idle without leaving the reading position.
  await api.__testing.sendWebviewDomAction({ kind: "scrollToEdge", testId: "stream-container", edge: "top" });
  await api.__testing.sendWebviewIntent(buildWebviewIntent({ type: "loadOlderHistory", messageId: "switch-order-reload-earlier", data: { sessionId: sessionA } }));
  const busyRestoredState = await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionA];
      if (!session || state.activeSessionId !== sessionA || !session.busy) {
        return undefined;
      }
      const ghostCount = session.timeline.filter(
        (item) =>
          item.type === "message" &&
          item.kind === "user" &&
          /^ghost prompt /u.test(item.text),
      ).length;
      return ghostCount >= 5 ? state : undefined;
    },
    20_000,
  );
  const busyUserMessages = (
    busyRestoredState.sessionViews[sessionA]?.timeline ?? []
  ).flatMap((item) =>
    item.type === "message" && item.kind === "user" ? [item] : [],
  );
  assert.ok(
    busyUserMessages.length > 0,
    "expected user messages after switching back",
  );
  assert.equal(
    busyUserMessages.at(-1)?.text,
    "transcript ui switch back order",
    "expected the current prompt to remain the latest user boundary while busy",
  );
  assert.ok(
    busyUserMessages
      .slice(-5)
      .every((item) => !/^ghost prompt /u.test(item.text)),
    "expected old ghost prompts to stay out of the live tail after switching back",
  );

  const restoredState = await waitForWebviewState(
    api,
    (state) => {
      const session = state.sessionViews[sessionA];
      if (!session || state.activeSessionId !== sessionA || session.busy) {
        return undefined;
      }
      return state;
    },
    20_000,
  );
  const restoredTimeline = restoredState.sessionViews[sessionA]?.timeline ?? [];
  const restoredUserMessages = restoredTimeline.flatMap((item) =>
    item.type === "message" && ("kind" in item ? item.kind === "user" : false)
      ? [item.text]
      : [],
  );
  assert.equal(
    restoredUserMessages.at(-1),
    "transcript ui switch back order",
    "expected the current prompt to remain the latest user message after the turn settles",
  );
  assert.ok(
    restoredUserMessages.filter((text) => /^ghost prompt /u.test(text))
      .length >= 5,
    "expected older ghost prompts to remain loaded after switching back",
  );

  await new Promise((resolve) => setTimeout(resolve, 200));
  const restoredDom = await api.__testing.captureWebviewDom();
  const domCurrentPromptIndex = restoredDom.messageTexts.lastIndexOf(
    "transcript ui switch back order",
  );
  const domGhostFirstIndex = restoredDom.messageTexts.indexOf("ghost prompt 1");
  const domGhostLastIndex =
    restoredDom.messageTexts.lastIndexOf("ghost prompt 5");
  assert.ok(
    domCurrentPromptIndex >= 0,
    "expected the current prompt to remain visible after switching back",
  );
  assert.ok(
    domGhostFirstIndex >= 0 && domGhostFirstIndex < domCurrentPromptIndex,
    "expected old ghost prompts to stay ahead of the current prompt in DOM order",
  );
  assert.ok(
    domGhostLastIndex >= 0 && domGhostLastIndex < domCurrentPromptIndex,
    "expected the last ghost prompt to stay ahead of the current prompt in DOM order",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await captureTranscriptVisual("switch-order");
  }
}

export async function assertWebviewReloadReplayFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-reload-new-session",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        text: "plan replay",
      },
      messageId: "webview-reload-plan-replay",
      type: "prompt",
    }),
  );
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.ctxLabel === "Ctx 62%" &&
      snapshot.planCardCount === 1 &&
      snapshot.planCardTodoCountText === "3 todos" &&
      snapshot.planCardTitleText ===
        "Replay the plan review and verify history" &&
      snapshot.planNoticeReplayed &&
      snapshot.planStateText === "Plan: pending"
        ? snapshot
        : undefined,
    20_000,
  );

  await api.__testing.reloadWebview();
  const reloaded = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.ctxLabel === "Ctx 62%" &&
      snapshot.planCardCount === 1 &&
      snapshot.planCardTodoCountText === "3 todos" &&
      snapshot.planCardTitleText ===
        "Replay the plan review and verify history" &&
      snapshot.planNoticeReplayed &&
      snapshot.planStateText === "Plan: pending"
        ? snapshot
        : undefined,
    20_000,
  );
  assert.equal(
    reloaded.messageTexts.filter(
      (text) => text === "Tomcat plan review: looks good",
    ).length,
    1,
  );
  assert.equal(
    reloaded.messageTexts.filter((text) => text === "Tomcat plan verify: pass")
      .length,
    1,
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await captureTranscriptVisual("reload-replay");
  }
}

export async function assertLongConversationResidency(api: TomcatExtensionApi): Promise<void> {
  const host = api.__testing;
  await host.focusWebview(); await host.waitForWebviewReady();
  const long = await createFreshWebviewSession(api, "memory-long");
  const sample = (stage: string) => {
    const timeline = host.getWebviewState().sessionViews[long].timeline;
    return { stage, items: timeline.length, heapUsed: process.memoryUsage().heapUsed };
  };
  const marks = [sample("start")];
  const text = "Long conversation memory fixture";
  await host.sendWebviewIntent(buildWebviewIntent({ type: "prompt", messageId: "long-prompt", data: { sessionId: long, text } }));
  await waitForEvent(api, { sessionId: long, type: "agent_idle" });
  const switchTo = (sessionId: string) => host.sendWebviewIntent(buildWebviewIntent({ type: "switchSession", messageId: `visit-${sessionId}`, data: { sessionId } }));
  await switchTo(long);
  const longView = () => host.getWebviewState().sessionViews[long];
  for (let i = 0; i < 10; i++) {
    const before = longView().timeline.length;
    await host.sendWebviewDomAction({ kind: "scrollToEdge", edge: "top", testId: "stream-container" });
    await host.sendWebviewIntent(buildWebviewIntent({ type: "loadOlderHistory", messageId: `history-${i}`, data: { sessionId: long } }));
    await waitFor(() => longView().timeline.length >= before + 80);
    marks.push(sample(`page-${i + 1}`));
  }
  await host.sendWebviewDomAction({ kind: "scrollToEdge", edge: "bottom", testId: "stream-container" });
  await host.sendWebviewDomAction({ kind: "setInputValue", testId: "composer-input", value: "Draft survives page release" });
  await waitForWebviewState(api, s => s.sessionViews[long].composerDraft?.text === "Draft survives page release" ? true : undefined);
  for (let i = 0; i < 10; i++) {
    await createFreshWebviewSession(api, `other-${i}`);
    assert.equal(longView().timeline.length, 0, "inactive idle history should be released");
    marks.push(sample(`other-${i + 1}`));
  }
  const chat = await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  try {
    await chat.click("session-select");
    const title = host.getWebviewState().sessions.find(s => s.sessionId === long)?.title ?? long;
    const index = await chat.evaluate<number>(`[...document.querySelectorAll('[data-testid="session-option"]')].findIndex(e => e.getAttribute('title') === ${JSON.stringify(title)})`);
    assert.ok(index >= 0);
    const start = performance.now();
    await chat.click("session-option", index);
    await chat.waitForSnapshot(s => s.text.includes("History row 959"), "latest page reached the renderer");
    const clickToLatestMs = performance.now() - start;
    marks.push(sample("returned"));
    assert.ok(longView().timeline.length <= 80);
    const childId = `${long}-child-worker-fixture`;
    await host.injectServeEvent({ type: "background.updated", sessionId: long, row: { kind: "subagent", type: "worker", id: childId, description: "Inspect history", state: "running", activity: "Reading", startedAt: 42, revision: 1 } });
    await chat.click("dock-subagent-toggle"); await chat.click("dock-child-title");
    await chat.waitForSnapshot(s => s.text.includes("Worker fixture reply"), "read-only Worker history");
    assert.equal(await chat.evaluate(`!!document.querySelector('[data-testid="readonly-child-view"] [contenteditable=true]')`), false);
    await chat.click("child-back");
    await waitFor(() => !host.getWebviewState().sessionViews[childId]);
    await host.executeCommand("workbench.action.closeAuxiliaryBar"); await host.focusWebview();
    await waitForWebviewDomSnapshot(api, d => d.activeSessionId === long && d.composerText === "Draft survives page release" ? true : undefined);
    assert.deepEqual(host.getObservedWebviewErrors(), []);
    const dir = requireEnv("TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR");
    await fs.writeFile(path.join(dir,"memory-journey.json"), JSON.stringify({ marks, clickToLatestMs }, null, 2));
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      await host.executeCommand("workbench.action.maximizeAuxiliaryBar");
      for (const [width,height,label] of [[1440,900,"desktop"],[390,844,"narrow"]] as const) {
        await chat.setViewport(width,height);
        await chat.waitForSnapshot(s => width === 390 ? s.viewport.width >= 300 && s.viewport.width <= width : s.viewport.width >= 1000, "visible chat viewport");
        await chat.capture(path.join(dir,`memory-return-${label}.png`));
      }
    }
  } finally { await chat.setViewport(1440,900); chat.close(); }
}

export async function assertWebviewGiantGroupLazyLoadFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-giant-group-new-session",
  );

  const runPrompt = async (text: string, messageId: string) => {
    api.__testing.clearObservedEvents();
    await api.__testing.sendWebviewIntent(
      buildWebviewIntent({
        data: { sessionId, text },
        messageId,
        type: "prompt",
      }),
    );
    await waitForEvent(api, { sessionId, type: "agent_end" });
  };

  await runPrompt("giant tool history", "webview-giant-group-showcase");
  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.groupFoldTitles.some((title) =>
        title.includes("Giant history tool group"),
      )
        ? snapshot
        : undefined,
    20_000,
  );

  for (let index = 0; index < 12; index += 1) {
    await runPrompt(
      `hello fake tomcat follow up ${index + 1}`,
      `webview-giant-group-follow-up-${index + 1}`,
    );
  }

  const historyGate = path.join(requireEnv(TEST_DEFAULT_CWD_ENV), TEST_HISTORY_PAGE_GATE_FILE);
  // Hold older pages until the real renderer has exposed its pending state.
  // Exclusive creation avoids taking ownership of another run's marker.
  await fs.writeFile(historyGate, "held", { flag: "wx" });
  try {
    await api.__testing.reloadWebview();
    const reloaded = await waitForWebviewDomSnapshot(
      api,
      (snapshot) =>
        snapshot.activeSessionId === sessionId &&
        snapshot.messageTexts.some((text) =>
          text.includes("hello from fake tomcat"),
        ) &&
        snapshot.toolRowCount === 0
          ? snapshot
          : undefined,
      20_000,
    );
    assert.equal(
      reloaded.toolRowCount,
      0,
      "expected no partial tool rows to render before the user expands the recovered group",
    );

    await api.__testing.sendWebviewDomAction({
      edge: "top",
      kind: "scrollToEdge",
      testId: "stream-container",
    });
    const loading = await waitForWebviewDomSnapshot(
      api,
      (snapshot) =>
        snapshot.activeSessionId === sessionId && snapshot.historyLoaderVisible
          ? snapshot
          : undefined,
      5_000,
    );
    assert.equal(
      loading.toolRowCount,
      0,
      "expected no partial tool rows while older pages are still loading",
    );
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      await captureTranscriptVisual("giant-history-loading");
    }
  } finally {
    await fs.rm(historyGate, { force: true });
  }

  const restored = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      !snapshot.historyLoaderVisible &&
      snapshot.groupFoldTitles.some((title) =>
        title.includes("Giant history tool group"),
      )
        ? snapshot
        : undefined,
    20_000,
  );
  assert.ok(
    restored.groupFoldTitles.some((title) =>
      title.includes("Giant history tool group"),
    ),
    "expected the giant tool group header to appear once the head arrives",
  );
  assert.equal(
    restored.toolRowCount,
    0,
    "expected the recovered giant group to remain folded instead of rendering a half-loaded subset",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await captureTranscriptVisual("giant-history-restored");
  }
}

export async function assertWebviewInstructionInvocationFlow(api: TomcatExtensionApi): Promise<void> {
  console.log("[instruction invocation] creating session");
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionId = await createFreshWebviewSession(api,"instruction-invocation-session");
  console.log("[instruction invocation] session ready", sessionId);
  const workspaceDir = requireEnv(TEST_DEFAULT_CWD_ENV);
  const command = path.join(workspaceDir,".cursor/commands/host-review.md");
  await fs.mkdir(path.dirname(command),{recursive:true});
  await fs.writeFile(command,"MODEL_ONLY_INSTRUCTION_BODY","utf8");
  await setComposerInputValue(api,"/host-review");
  console.log("[instruction invocation] requested menu");
  await waitForWebviewDomSnapshot(api,snapshot=>snapshot.html.includes('data-testid="slash-command-option"') && snapshot.html.includes("/host-review") ? snapshot : undefined,20000);
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"slash-command-option",index:0});
  console.log("[instruction invocation] chip selected");
  await waitForWebviewState(api,state=>state.sessionViews[sessionId]?.composerDraft?.segments.some(s=>s.type === "instruction") ? state : undefined,20000);
  await api.__testing.reloadWebview();
  const restored = await waitForWebviewDomSnapshot(api,s=>s.html.includes('data-testid="invocation-chip"') ? s : undefined,20000);
  assert.ok(restored.html.includes("/host-review"));
  console.log("[instruction invocation] draft restored");
  assert.ok(!restored.html.includes("MODEL_ONLY_INSTRUCTION_BODY"));
  api.__testing.clearObservedEvents();
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"send-button"});
  await api.__testing.waitForEvent({sessionId,type:"agent_end",timeoutMs:30000});
  await api.__testing.reloadWebview();
  const history = await waitForWebviewDomSnapshot(api,s=>s.html.includes('data-kind="user"') && s.html.includes('data-testid="invocation-chip"') ? s : undefined,20000);
  assert.ok(!history.html.includes("MODEL_ONLY_INSTRUCTION_BODY"));
  assert.ok(history.messageTexts.some(text=>text.includes("/host-review")));
}

export async function assertMultiRootContextReferences(api: TomcatExtensionApi): Promise<void> {
  const first = vscode.workspace.workspaceFolders?.[0];
  assert.ok(first, "the disposable workspace must have a real first root");
  assert.equal(vscode.workspace.workspaceFolders?.length, 1);
  const second = vscode.Uri.file(await fs.mkdtemp(path.join(path.dirname(first.uri.fsPath), "webrtc-sdk-")));
  const relativeDir = `multi-root-${Date.now().toString(36)}`;
  const directories = [first.uri, second].map(root => path.join(root.fsPath, relativeDir));
  const files = directories.map(dir => vscode.Uri.file(path.join(dir, "webrtc_patch.h")));
  const driver = await WorkbenchFindDriver.connectFromEnvironment();
  const artifacts = requireEnv("TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR");
  const measurements: Array<{ name: string; sidebarWidth: number }> = [];
  let maximized = false;
  let secondRootConfirmed = false;
  async function updateSecondRoot(add: boolean): Promise<void> {
    const index = vscode.workspace.workspaceFolders?.findIndex(folder => folder.uri.toString() === second.toString()) ?? -1;
    if (!add && index < 0) return;
    let observed = false;
    const subscription = vscode.workspace.onDidChangeWorkspaceFolders(event => {
      observed = (add ? event.added : event.removed).some(folder => folder.uri.toString() === second.toString());
    });
    try {
      if (!add) assert.ok(index > 0, "never remove the first workspace root");
      assert.ok(add
        ? vscode.workspace.updateWorkspaceFolders(vscode.workspace.workspaceFolders!.length, 0, { uri: second, name: "webrtc-sdk" })
        : vscode.workspace.updateWorkspaceFolders(index, 1));
      await waitFor(() => observed, 20_000, "workspace-folder change event missing");
    } finally { subscription.dispose(); }
  }
  async function capture(name: string, minimumWidth: number): Promise<void> {
    const snapshot = await waitForWebviewDomSnapshot(api, snapshot => {
      const surface = snapshot.composerControlMetrics["composer-surface"];
      return surface && surface.left + surface.width + surface.right >= minimumWidth ? snapshot : undefined;
    });
    const surface = snapshot.composerControlMetrics["composer-surface"];
    assert.ok(surface?.width > 0, "composer must be laid out");
    measurements.push({ name, sidebarWidth: surface.left + surface.width + surface.right });
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") await captureWorkbenchArtifacts(path.join(artifacts, `${name}.png`));
  }
  try {
    await updateSecondRoot(true);
    secondRootConfirmed = true;
    assert.deepEqual(vscode.workspace.workspaceFolders?.map(folder => folder.uri.fsPath), [first.uri.fsPath, second.fsPath]);
    await api.__testing.reloadWebview();
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady();
    // Ready precedes async bootstrap after a workspace-triggered reload. Await
    // the existing ready workflow before a new fixture session can be selected.
    await api.__testing.sendWebviewIntent({ type: "ready", messageId: "multi-root-bootstrap" });
    api.__testing.clearObservedWebviewErrors();
    const sessionId = await createFreshWebviewSession(api, "multi-root-context-references");
    const originalCwd = (await api.__testing.getSessionState(sessionId)).cwd;
    assert.ok(originalCwd);
    assert.equal(await fs.realpath(originalCwd), await fs.realpath(first.uri.fsPath));
    await clearComposerDraft(api, sessionId);
    for (let index = 0; index < directories.length; index += 1) {
      await fs.mkdir(directories[index]);
      await writeCreatedMentionFixture(files[index].fsPath, `ONLY_${index === 0 ? "A" : "B"}\n`);
    }
    await fs.mkdir(artifacts, { recursive: true });
    await api.__testing.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar");
    maximized = true;
    await driver.setViewport(1000, 900);
    await setComposerInputValue(api, "@webrtc_patch");
    const dropdown = await waitForWebviewDomSnapshot(api, snapshot =>
      files.every(file => snapshot.html.includes(`title="${file.fsPath}"`)) &&
      snapshot.html.includes('data-testid="context-search-dropdown"') ? snapshot : undefined);
    assert.equal((dropdown.html.match(/data-testid="context-search-option"/gu) ?? []).length, 2);
    assert.ok(dropdown.html.includes(`${first.name}/${relativeDir}`));
    assert.ok(dropdown.html.includes(`webrtc-sdk/${relativeDir}`));
    await capture("multi-root-search-desktop", 600);
    await driver.setViewport(448, 844);
    await capture("multi-root-search-narrow", 300);
    assert.ok(measurements[1].sidebarWidth < measurements[0].sidebarWidth, JSON.stringify(measurements));
    // Choose by independently known fixture URI, never by the reference constructor.
    const secondIndex = dropdown.html.indexOf(`title="${files[1].fsPath}"`) < dropdown.html.indexOf(`title="${files[0].fsPath}"`) ? 0 : 1;
    await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "context-search-option", index: secondIndex });
    await waitForWebviewState(api, state => state.sessionViews[sessionId]?.composerDraft?.segments.some(
      segment => segment.type === "reference" && segment.path === files[1].fsPath) ? true : undefined);
    // Opening an editor exits maximized chat. Restore the desktop first so VS Code
    // does not squeeze and persist the ordinary sidebar down to 159px.
    await driver.setViewport(1000, 900);
    await waitForWebviewDomSnapshot(api, snapshot =>
      snapshot.composerControlMetrics["composer-surface"]?.width > 600 ? snapshot : undefined);
    const document = await vscode.workspace.openTextDocument(files[1]);
    const editor = await vscode.window.showTextDocument(document, { preview: false });
    editor.selection = new vscode.Selection(0, 0, 0, document.lineAt(0).text.length);
    await api.__testing.executeCommand(TOMCAT_ADD_SELECTION_TO_CHAT_COMMAND);
    // Intent injection exercises host drop handling; it is not a native mouse-drag test.
    await api.__testing.sendWebviewIntent(buildWebviewIntent({ type: "resolveDrop", messageId: "multi-root-drop", data: {
      sessionId, uris: files.map(file => file.toString()),
    } }));
    const draft = await waitForWebviewState(api, state => {
      const refs = state.sessionViews[sessionId]?.composerDraft?.segments.filter(segment => segment.type === "reference");
      return refs?.length === 4 ? refs : undefined;
    });
    const expectedPaths = [files[0].fsPath, files[1].fsPath, files[1].fsPath, files[1].fsPath].sort();
    assert.deepEqual(draft.map(reference => reference.path).sort(), expectedPaths);
    assert.ok(draft.some(reference => reference.kind === "selection" && reference.path === files[1].fsPath && reference.text === "ONLY_B"));
    await api.__testing.reloadWebview();
    await api.__testing.waitForWebviewReady();
    const restored = await waitForWebviewDomSnapshot(api, snapshot =>
      (snapshot.html.match(/data-testid="composer-reference-chip"/gu) ?? []).length === 4 ? snapshot : undefined);
    await api.__testing.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar");
    await driver.setViewport(448, 844);
    assert.ok(restored.html.includes(`title="${files[1].fsPath}:1"`));
    assert.ok(restored.html.includes(`aria-label="${files[1].fsPath}"`));
    assert.deepEqual(api.__testing.getWebviewState().sessionViews[sessionId].composerDraft?.segments
      .filter(segment => segment.type === "reference").map(reference => reference.path).sort(), expectedPaths);
    await capture("multi-root-draft-narrow", 300);
    await api.__testing.sendWebviewDomAction({ kind: "clickTestId", testId: "send-button" });
    await waitForEvent(api, { sessionId, type: "agent_end" });
    await api.__testing.reloadWebview();
    await api.__testing.waitForWebviewReady();
    const history = await waitForWebviewState(api, state => {
      const message = state.sessionViews[sessionId]?.timeline.find(item => item.type === "message" && item.kind === "user");
      return message?.type === "message" && message.segments?.some(segment => segment.type === "reference") ? message : undefined;
    });
    assert.deepEqual(history.segments?.filter(segment => segment.type === "reference").map(reference => reference.path).sort(), expectedPaths);
    await waitForWebviewDomSnapshot(api, snapshot => snapshot.html.includes('data-testid="history-reference-chip"') ? snapshot : undefined);
    await driver.setViewport(1000, 900);
    await capture("multi-root-history-desktop", 600);
    assert.equal((await api.__testing.getSessionState(sessionId)).cwd, originalCwd);
    assert.deepEqual(api.__testing.getObservedWebviewErrors(), []);
    await fs.writeFile(path.join(artifacts, "multi-root-evidence.json"), JSON.stringify({
      platform: process.platform, vscodeVersion: vscode.version, roots: [first.uri.fsPath, second.fsPath],
      cwd: originalCwd, expectedPaths, measurements, references: draft,
      transport: "real extension host with fixture backend; real Rust read verified separately",
    }, null, 2));
  } finally {
    await driver.setViewport(1200, 900);
    if (maximized) await api.__testing.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar");
    driver.close();
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    // A rejected/timed-out addition must remain the primary failure, not be masked
    // by a second update while VS Code still has an unconfirmed workspace.
    if (secondRootConfirmed) await updateSecondRoot(false);
    for (const file of files) await fs.rm(file.fsPath, { force: true });
    for (const directory of directories) await fs.rmdir(directory).catch(error => { if (error.code !== "ENOENT") throw error; });
    await fs.rmdir(second.fsPath);
  }
}

export async function assertWebviewSelectionReferenceFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-selection-reference-new-session",
  );

  const workspaceDir = requireEnv(TEST_DEFAULT_CWD_ENV);
  const filePath = path.join(workspaceDir, "selection-context.ts");
  const referencePath = vscode.Uri.file(filePath).fsPath;
  await fs.writeFile(
    filePath,
    [
      "const alpha = 1;",
      "const beta = 2;",
      "const gamma = alpha + beta;",
      "",
    ].join("\n"),
    "utf8",
  );

  const document = await vscode.workspace.openTextDocument(
    vscode.Uri.file(filePath),
  );
  const editor = await vscode.window.showTextDocument(document, {
    preview: false,
  });
  await vscode.workspace
    .getConfiguration("editor")
    .update("codeLens", true, vscode.ConfigurationTarget.Global);
  await pause(150);
  editor.selection = new vscode.Selection(
    new vscode.Position(1, 0),
    new vscode.Position(2, document.lineAt(2).text.length),
  );
  await pause(1_100);
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await captureTranscriptVisual(
      "selection-reference-codelens",
      "editor",
      "selection-context.ts",
    );
  }

  await api.__testing.executeCommand(TOMCAT_ADD_SELECTION_TO_CHAT_COMMAND);

  const composerSnapshot = await waitForWebviewDomSnapshot(
    api,
    (snapshot) => {
      const chipCount = (
        snapshot.html.match(/data-testid="composer-reference-chip"/gu) ?? []
      ).length;
      const sendDisabled = /data-testid="send-button"[^>]*disabled/u.test(
        snapshot.html,
      );
      return snapshot.activeSessionId === sessionId &&
        chipCount === 1 &&
        snapshot.html.includes(`title="${referencePath}:2-3"`) &&
        !sendDisabled
        ? snapshot
        : undefined;
    },
    20_000,
  );
  assert.ok(
    composerSnapshot.html.includes("selection-context.ts:2-3"),
    "expected the composer chip label to include the selected file and lines",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await captureTranscriptVisual(
      "selection-reference-composer",
      "sidebar",
      "selection-context.ts",
    );
  }

  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: "send-button",
  });
  await api.__testing.waitForEvent({
    sessionId,
    timeoutMs: 30_000,
    type: "agent_end",
  });

  await api.__testing.reloadWebview();

  type RestoredReferenceSegment = {
    lineEnd?: number | null;
    lineStart?: number | null;
    path?: string;
    type: string;
  };
  const restoredMessage = await waitForWebviewState(
    api,
    (state) => {
      const timeline = state.sessionViews[sessionId]?.timeline ?? [];
      const userMessage = [...timeline]
        .reverse()
        .find(
          (item) =>
            item.type === "message" && "kind" in item && item.kind === "user",
        );
      const segments =
        userMessage && "segments" in userMessage
          ? (userMessage.segments as RestoredReferenceSegment[] | undefined)
          : undefined;
      return segments?.some(
        (segment: RestoredReferenceSegment) =>
          segment.type === "reference" &&
          segment.path === referencePath &&
          segment.lineStart === 2 &&
          segment.lineEnd === 3,
      )
        ? { segments }
        : undefined;
    },
    20_000,
  );
  assert.ok(
    restoredMessage.segments?.some(
      (segment: RestoredReferenceSegment) =>
        segment.type === "reference" &&
        segment.path === referencePath &&
        segment.lineStart === 2 &&
        segment.lineEnd === 3,
    ),
    "expected the reloaded transcript to preserve the selection reference segment",
  );

  const restoredSnapshot = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes('data-testid="history-reference-chip"') &&
      snapshot.html.includes(`title="${referencePath}:2-3"`)
        ? snapshot
        : undefined,
    20_000,
  );
  assert.ok(
    restoredSnapshot.messageTexts.some((text) =>
      text.includes("selection-context.ts:2-3"),
    ),
    "expected the restored transcript bubble to render the selection reference label",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await captureTranscriptVisual(
      "selection-reference-history",
      "sidebar",
      "selection-context.ts",
    );
  }
}

export async function assertWebviewDraftForkPreservesReferenceFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sourceSessionId = await createFreshWebviewSession(
    api,
    "webview-draft-fork-reference-source",
  );
  const workspaceDir = requireEnv(TEST_DEFAULT_CWD_ENV);
  const filePath = path.join(
    workspaceDir,
    `draft-fork-reference-${Date.now().toString(36)}.md`,
  );
  await fs.writeFile(filePath, "# draft fork reference\n", "utf8");
  const referencePath = vscode.Uri.file(filePath).fsPath;

  try {
    await api.__testing.sendWebviewIntent(
      buildWebviewIntent({
        data: {
          sessionId: sourceSessionId,
          uris: [vscode.Uri.file(filePath).toString()],
        },
        messageId: "webview-draft-fork-reference-drop",
        type: "resolveDrop",
      }),
    );
    await waitForWebviewState(
      api,
      (state) =>
        state.sessionViews[sourceSessionId]?.composerDraft?.segments.some(
          (segment) =>
            segment.type === "reference" && segment.path === referencePath,
        )
          ? state
          : undefined,
      20_000,
    );

    const targetSessionId = await createDraftForkWebviewSession(
      api,
      "webview-draft-fork-reference-target",
    );
    assert.notEqual(targetSessionId, sourceSessionId);
    const targetDraft = await waitForWebviewState(
      api,
      (state) =>
        state.sessionViews[targetSessionId]?.composerDraft?.segments.some(
          (segment) =>
            segment.type === "reference" && segment.path === referencePath,
      )
        ? state.sessionViews[targetSessionId].composerDraft
        : undefined,
      20_000,
    );
    assert.ok(
      targetDraft.segments.some(
        (segment) => segment.type === "reference" && segment.path === referencePath,
      ),
      "expected the new session draft to retain the source reference",
    );
  } finally {
    await fs.rm(filePath, { force: true });
  }
}

export async function assertWebviewFileDropReferenceFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-file-drop-reference-new-session",
  );

  const workspaceDir = requireEnv(TEST_DEFAULT_CWD_ENV);
  const filePath = path.join(workspaceDir, "drop-context.md");
  const secondFilePath = path.join(workspaceDir, "drop-context-2.md");
  await fs.writeFile(filePath, "# dropped context\n", "utf8");
  await fs.writeFile(secondFilePath, "## another dropped context\n", "utf8");
  const fileUri = vscode.Uri.file(filePath).toString();
  const secondFileUri = vscode.Uri.file(secondFilePath).toString();

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        uris: [fileUri, secondFileUri],
      },
      messageId: "webview-file-drop-reference-1",
      type: "resolveDrop",
    }),
  );
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        sessionId,
        uris: [fileUri],
      },
      messageId: "webview-file-drop-reference-2",
      type: "resolveDrop",
    }),
  );

  const draft = await waitForWebviewState(
    api,
    (state) => {
      const segments =
        state.sessionViews[sessionId]?.composerDraft?.segments ?? [];
      const references = segments.filter(
        (segment) => segment.type === "reference",
      );
      return references.length === 3 ? references : undefined;
    },
    20_000,
  );
  assert.equal(
    draft.length,
    3,
    "expected two drops of the same file to produce independent occurrences",
  );
  assert.deepEqual(
    draft.map((segment) => segment.path).sort(),
    [filePath, filePath, secondFilePath].map(file => vscode.Uri.file(file).fsPath).sort(),
    "expected both dropped files to be preserved as composer references",
  );
  const rendered = await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes('data-testid="composer-reference-chip"') &&
      snapshot.html.includes("drop-context.md") &&
      snapshot.html.includes("drop-context-2.md")
        ? snapshot
        : undefined,
    20_000,
  );
  assert.ok(
    rendered.html.includes('data-testid="composer-reference-chip"'),
    "expected the dropped references to render as visible composer chips",
  );
}

async function writeCreatedMentionFixture(filePath: string, body: string): Promise<void> {
  const watcher = vscode.workspace.createFileSystemWatcher(
    new vscode.RelativePattern(path.dirname(filePath), path.basename(filePath)),
  );
  let subscription: vscode.Disposable | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const created = new Promise<void>((resolve, reject) => {
      subscription = watcher.onDidCreate((uri) => {
        if (uri.fsPath !== filePath) return;
        clearTimeout(timer); resolve();
      });
      timer = setTimeout(() => reject(new Error("ATMENTION fixture create event did not arrive")), 10000);
    });
    created.catch(() => undefined);
    await fs.writeFile(filePath, body, "utf8");
    await created;
    const found = await vscode.workspace.findFiles(new vscode.RelativePattern(path.dirname(filePath), path.basename(filePath)));
    assert.ok(found.some((uri) => uri.fsPath === filePath), "ATMENTION fixture must be discoverable before typing");
    console.log("[ATMENTION] fixture create event and discovery confirmed", filePath);
  } finally { clearTimeout(timer); subscription?.dispose(); watcher.dispose(); }
}

export async function assertWebviewAtMentionReferenceFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-at-mention-reference-new-session",
  );
  await clearComposerDraft(api, sessionId);

  const workspaceRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  assert.ok(
    workspaceRoot,
    "expected a real workspace folder for @ mention E2E",
  );
  const scratchDir = path.join(
    workspaceRoot,
    `tmp-at-mention-file-${Date.now().toString(36)}`,
  );

  try {
    await fs.mkdir(scratchDir, { recursive: true });
    const stem = `at-mention-target-${Date.now().toString(36)}`;
    const filePath = path.join(scratchDir, `${stem}.ts`);
    // Node writes notify VS Code asynchronously: synchronize both file and directory fixtures.
    await writeCreatedMentionFixture(filePath, "export const atMentionTarget = true;\n");
    const fileReference = { path: vscode.Uri.file(filePath).fsPath, label: path.basename(filePath) };

    await setComposerInputValue(api, `@${stem}`);

    await waitForContextSearchIntent(
      api,
      (intent) =>
        intent.data.sessionId === sessionId && intent.data.query === stem,
      20_000,
    );

    await waitForWebviewDomSnapshot(
      api,
      (snapshot) =>
        snapshot.activeSessionId === sessionId &&
        snapshot.html.includes('data-testid="context-search-dropdown"') &&
        snapshot.html.includes(`title="${fileReference.path}"`)
          ? snapshot
          : undefined,
      20_000,
    ).catch(async (error: Error) => {
      const files = await vscode.workspace.findFiles("**/*", undefined, 20000);
      console.log("[ATMENTION] index diagnostics", JSON.stringify({count:files.length,fixtureIncluded:files.some((uri)=>uri.fsPath === filePath)}));
      throw new Error(`ATMENTION file dropdown stage failed: ${error.message}`);
    });

    await api.__testing.sendWebviewDomAction({
      index: 0,
      kind: "clickTestId",
      testId: "context-search-option",
    });

    const composerSnapshot = await waitForWebviewDomSnapshot(
      api,
      (snapshot) => {
        const chipCount = (
          snapshot.html.match(/data-testid="composer-reference-chip"/gu) ?? []
        ).length;
        const sendDisabled = /data-testid="send-button"[^>]*disabled/u.test(
          snapshot.html,
        );
        return snapshot.activeSessionId === sessionId &&
          chipCount === 1 &&
          snapshot.html.includes(`title="${fileReference.path}"`) &&
          !sendDisabled &&
          !snapshot.html.includes('data-testid="context-search-dropdown"')
          ? snapshot
          : undefined;
      },
      20_000,
    ).catch((error: Error) => {
      throw new Error(`ATMENTION file chip stage failed: ${error.message}`);
    });
    assert.ok(
      composerSnapshot.html.includes(fileReference.label),
      "expected the composer chip label to match the selected @ file reference",
    );

    await api.__testing.sendWebviewDomAction({
      kind: "clickTestId",
      testId: "send-button",
    });
    await waitForEvent(api, { sessionId, type: "agent_end" });

    type RestoredReferenceSegment = {
      kind?: string;
      label?: string;
      lineEnd?: number | null;
      lineStart?: number | null;
      path?: string;
      type: string;
    };
    const restoredMessage = await waitForWebviewState(
      api,
      (state) => {
        const timeline = state.sessionViews[sessionId]?.timeline ?? [];
        const userMessage = [...timeline]
          .reverse()
          .find(
            (item) =>
              item.type === "message" && "kind" in item && item.kind === "user",
          );
        const segments =
          userMessage && "segments" in userMessage
            ? (userMessage.segments as RestoredReferenceSegment[] | undefined)
            : undefined;
        return segments?.some(
          (segment) =>
            segment.type === "reference" &&
            segment.kind === "file" &&
            segment.path === fileReference.path &&
            segment.lineStart == null &&
            segment.lineEnd == null,
        )
          ? { segments }
          : undefined;
      },
      20_000,
    );
    assert.ok(
      restoredMessage.segments?.some(
        (segment) =>
          segment.type === "reference" &&
          segment.path === fileReference.path &&
          segment.lineStart == null &&
          segment.lineEnd == null,
      ),
      "expected the sent @ file reference to stay line-free in user message segments",
    );

    await api.__testing.reloadWebview();
    const restoredSnapshot = await waitForWebviewDomSnapshot(
      api,
      (snapshot) =>
        snapshot.activeSessionId === sessionId &&
        snapshot.html.includes('data-testid="history-reference-chip"') &&
        snapshot.html.includes(`title="${fileReference.path}"`)
          ? snapshot
          : undefined,
      20_000,
    );
    assert.ok(
      restoredSnapshot.messageTexts.some((text) =>
        text.includes(fileReference.label),
      ),
      "expected the reloaded transcript to render the @ file reference chip",
    );
  } finally {
    await fs.rm(scratchDir, { force: true, recursive: true });
  }
}

export async function assertWebviewAtMentionDirectoryAndWarningFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-at-mention-directory-new-session",
  );
  await clearComposerDraft(api, sessionId);

  const workspaceRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  assert.ok(
    workspaceRoot,
    "expected a real workspace folder for @ directory E2E",
  );
  const scratchDir = await fs.mkdtemp(path.join(workspaceRoot, "tmp-at-mention-scratch-"));
  try {
  const dirStem = `directory-target-${Date.now().toString(36)}`;
  const dirPath = path.join(scratchDir, dirStem);
  await fs.mkdir(dirPath, { recursive: true });
  await writeCreatedMentionFixture(path.join(dirPath, "nested.txt"), "nested\n");
  const dirReference = { path: `${vscode.Uri.file(dirPath).fsPath}/`, label: `${path.basename(dirPath)}/` };

  await setComposerInputValue(api, `@${dirReference.label}`);
  await waitForContextSearchIntent(
    api,
    (intent) =>
      intent.data.sessionId === sessionId &&
      intent.data.query === dirReference.label,
    20_000,
  );

  await waitForWebviewDomSnapshot(
    api,
    (snapshot) =>
      snapshot.activeSessionId === sessionId &&
      snapshot.html.includes('data-testid="context-search-dropdown"') &&
      snapshot.html.includes(`title="${dirReference.path}"`)
        ? snapshot
        : undefined,
    20_000,
  ).catch(async (error: Error) => {
    const files = await vscode.workspace.findFiles("**/*", undefined, 20000);
    console.log("[ATMENTION] directory index diagnostics", JSON.stringify({count:files.length,fixtureIncluded:files.some((uri)=>uri.fsPath === path.join(dirPath,"nested.txt"))}));
    throw new Error(
      `ATMENTION directory dropdown stage failed: ${error.message}`,
    );
  });

  await api.__testing.sendWebviewDomAction({
    index: 0,
    kind: "clickTestId",
    testId: "context-search-option",
  });

  const directorySnapshot = await waitForWebviewDomSnapshot(
    api,
    (snapshot) => {
      const chipCount = (
        snapshot.html.match(/data-testid="composer-reference-chip"/gu) ?? []
      ).length;
      return snapshot.activeSessionId === sessionId &&
        chipCount === 1 &&
        snapshot.html.includes(`title="${dirReference.path}"`) &&
        snapshot.html.includes(dirReference.label)
        ? snapshot
        : undefined;
    },
    20_000,
  ).catch((error: Error) => {
    throw new Error(`ATMENTION directory chip stage failed: ${error.message}`);
  });
  assert.ok(
    directorySnapshot.html.includes(dirReference.label),
    "expected the composer chip label to preserve the directory suffix",
  );

  const originalShowWarningMessage = vscode.window.showWarningMessage;
  const warnings: string[] = [];
  Object.defineProperty(vscode.window, "showWarningMessage", {
    configurable: true,
    value: async (message: string, ..._items: string[]) => {
      warnings.push(message);
      return undefined;
    },
  });

  try {
    await api.__testing.reloadWebview();
    await api.__testing.focusWebview();
    await api.__testing.waitForWebviewReady();
    const warningSessionId = await claimActiveWebviewSession(
      api,
      "webview-at-mention-warning-claim",
      20_000,
    );
    await clearComposerDraft(api, warningSessionId);

    await setComposerInputValue(api, "@workspace-missing");
    const searchIntent = await waitForContextSearchIntent(
      api,
      (intent) =>
        intent.data.sessionId === warningSessionId &&
        intent.data.query === "workspace-missing",
      20_000,
    );

    await api.__testing.sendWebviewHostEvent({
      matches: [],
      query: searchIntent.data.query,
      requestId: searchIntent.data.requestId,
      sessionId: warningSessionId,
      truncated: false,
      type: "contextSearchResult",
      workspaceAvailable: false,
    });

    await waitForWebviewDomSnapshot(
      api,
      (snapshot) =>
        snapshot.activeSessionId === warningSessionId &&
        snapshot.html.includes('data-testid="composer"') &&
        !snapshot.html.includes('data-testid="context-search-dropdown"')
          ? snapshot
          : undefined,
      20_000,
    ).catch((error: Error) => {
      throw new Error(`ATMENTION warning stage failed: ${error.message}`);
    });
    assert.equal(
      warnings.at(-1),
      en["chat.contextWorkspace"],
      "expected the no-workspace @ warning to be surfaced once the host reports workspaceAvailable=false",
    );
  } finally {
    Object.defineProperty(vscode.window, "showWarningMessage", {
      configurable: true,
      value: originalShowWarningMessage,
    });
  }
  } finally { await fs.rm(scratchDir, { force: true, recursive: true }); }
}

/** 4x4 truecolour PNG — real bytes, small enough to keep inline. */
const TINY_PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAK0lEQVR4nA3JQREAAAyDsAqrsApDBLK2HxdiYuMiX6mtq7xldm7yN1gcwgElshfBr2E1gwAAAABJRU5ErkJggg==";

export async function assertWebviewPickContextFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-pick-context-new-session",
  );

  const workspaceDir = requireEnv(TEST_DEFAULT_CWD_ENV);
  const imagePath = path.join(workspaceDir, "pick-context-image.png");
  const codePath = path.join(workspaceDir, "pick-context.ts");
  const folderPath = path.join(workspaceDir, "pick-context-folder");
  // Real PNG bytes, because the picked file now travels through ingest and thumbnail
  // generation. A placeholder string would be rejected before it reached the strip.
  await fs.writeFile(imagePath, Buffer.from(TINY_PNG_BASE64, "base64"));
  await fs.writeFile(codePath, "export const pickContext = true;\n", "utf8");
  await fs.mkdir(folderPath, { recursive: true });

  const baseline = api.__testing.getWebviewState().sessionViews[sessionId];
  assert.ok(baseline, "expected the active session to have a webview state");
  const baselineAttachmentCount = baseline.pendingAttachments.length;
  const baselineReferenceCount = (
    baseline.composerDraft?.segments ?? []
  ).filter((segment) => segment.type === "reference").length;

  const chat = await SettingsFrameDriver.connectFromEnvironment(".tc-shell");
  const workbench = await WorkbenchFindDriver.connectFromEnvironment();
  const artifacts = requireEnv("TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR");
  api.__testing.setOpenDialogHandler(options => {
    assert.notEqual(options.canSelectFiles, options.canSelectFolders, "native Windows/Linux dialogs must not combine files and folders");
    assert.equal(options.canSelectMany, true);
    return options.canSelectFolders
      ? [vscode.Uri.file(folderPath)]
      : [vscode.Uri.file(imagePath), vscode.Uri.file(codePath)];
  });

  try {
    for (const kind of ["files", "folders"] as const) {
      await chat.click("attachment-add");
      await workbench.waitForVisibleText(en["host.pickFiles"]);
      await workbench.waitForVisibleText(en["host.pickFolders"]);
      if (kind === "files") await captureWorkbenchArtifacts(path.join(artifacts, "context-picker-menu.png"));
      if (kind === "folders") await vscode.commands.executeCommand("workbench.action.quickOpenSelectNext");
      await vscode.commands.executeCommand("workbench.action.acceptSelectedQuickOpenItem");
      await waitForWebviewState(api, state => {
        const view = state.sessionViews[sessionId];
        const references = view?.composerDraft?.segments.filter(segment => segment.type === "reference");
        return view?.pendingAttachments.length === baselineAttachmentCount + 1 &&
          references?.length === baselineReferenceCount + (kind === "files" ? 1 : 2) ? view : undefined;
      });
    }

    const settled = await waitForWebviewState(
      api,
      (state) => {
        const view = state.sessionViews[sessionId];
        if (
          !view ||
          view.pendingAttachments.length !== baselineAttachmentCount + 1
        ) {
          return undefined;
        }
        const references = (view.composerDraft?.segments ?? []).filter(
          (segment) => segment.type === "reference",
        );
        return references.length === baselineReferenceCount + 2
          ? { attachments: view.pendingAttachments, references }
          : undefined;
      },
      20_000,
    );

    assert.equal(
      settled.attachments.length,
      baselineAttachmentCount + 1,
      "expected the picker to add exactly one pending attachment",
    );
    assert.equal(
      settled.references.length,
      baselineReferenceCount + 2,
      "expected the picker to add two context reference chips",
    );
    assert.equal(
      settled.attachments.at(-1)?.label,
      "pick-context-image.png",
      "expected the picked image to enter the pending attachment strip",
    );
    assert.equal(
      settled.attachments.at(-1)?.kind,
      "image",
      "expected picker classification to retain the image kind",
    );
    assert.deepEqual(
      settled.references
        .map((segment) => segment.label)
        .slice(-2)
        .sort(),
      ["pick-context-folder/", "pick-context.ts"],
      "expected the picked code file and folder to become references",
    );
    const rendered = await waitForWebviewDomSnapshot(
      api,
      (snapshot) =>
        snapshot.activeSessionId === sessionId &&
        snapshot.html.includes('data-testid="composer-reference-chip"') &&
        snapshot.html.includes("pick-context.ts") &&
        snapshot.html.includes("pick-context-folder/")
          ? snapshot
          : undefined,
      20_000,
    );
    assert.ok(
      rendered.html.includes('data-testid="composer-reference-chip"'),
      "expected picker references to render as visible composer chips",
    );
    await chat.capture(path.join(artifacts, "context-picker-result.png"));
    assert.deepEqual(api.__testing.getObservedWebviewErrors(), []);
  } finally {
    chat.close();
    workbench.close();
    api.__testing.setOpenDialogHandler(undefined);
  }
}

export async function assertWebviewSessionTitleFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();

  const plainSessionId = await createFreshWebviewSession(
    api,
    "webview-session-title-plain-new-session",
  );
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        segments: [{ text: "hello", type: "text" }],
        sessionId: plainSessionId,
        text: "hello",
      },
      messageId: "webview-session-title-plain-prompt",
      type: "prompt",
    }),
  );
  const plainTitle = await waitForWebviewState(
    api,
    (state) =>
      state.sessions.find((session) => session.sessionId === plainSessionId)
        ?.title === "hello"
        ? "hello"
        : undefined,
    20_000,
  );
  assert.equal(plainTitle, "hello");
  assert.ok(
    api.__testing
      .getObservedEvents()
      .some(
        (event) =>
          event.sessionId === plainSessionId &&
          event.type === "session.title_updated",
    ),
    "expected a session.title_updated event for the pure-text first message",
  );

  api.__testing.clearObservedEvents();
  const referencedSessionId = await createFreshWebviewSession(
    api,
    "webview-session-title-reference-new-session",
  );
  const workspaceDir = requireEnv(TEST_DEFAULT_CWD_ENV);
  const filePath = path.join(workspaceDir, "title-context.ts");
  await fs.writeFile(filePath, "export const titleContext = true;\n", "utf8");
  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: {
        segments: [
          { text: "before ", type: "text" },
          {
            kind: "file",
            label: "title-context.ts",
            path: filePath,
            type: "reference",
          },
          { text: "after", type: "text" },
        ],
        sessionId: referencedSessionId,
        text: "before title-context.ts after",
      },
      messageId: "webview-session-title-reference-prompt",
      type: "prompt",
    }),
  );
  const referencedTitle = await waitForWebviewState(
    api,
    (state) => {
      const title = state.sessions.find(
        (session) => session.sessionId === referencedSessionId,
      )?.title;
      return title && title !== "New session" ? title : undefined;
    },
    20_000,
  );
  assert.equal(referencedTitle, "before after");
  assert.ok(
    api.__testing
      .getObservedEvents()
      .some(
        (event) =>
          event.sessionId === referencedSessionId &&
          event.type === "session.title_updated",
    ),
    "expected a session.title_updated event for the reference-bearing first message",
  );
}

export async function assertOrdinaryFileMenus(api: TomcatExtensionApi): Promise<void> {
  const host = api.__testing;
  await host.focusWebview();
  await host.waitForWebviewReady();
  const id = await createFreshWebviewSession(api, "ordinary-file-menu");
  const file = path.join(requireEnv(TEST_DEFAULT_CWD_ENV), "ordinary.ts");
  await fs.writeFile(file, "export const value = 1;\n");
  const doc = await vscode.workspace.openTextDocument(file);
  const driver = await WorkbenchFindDriver.connectFromEnvironment();
  try {
    let count = 0;
    for (const surface of ["editor", "tab"] as const) {
      await vscode.window.showTextDocument(doc, { preview: false });
      await driver.addFileMenu(surface, true, transcriptVisualArtifactPath(`ordinary-${surface}.png`));
      count++;
      await waitFor(() => host.getWebviewState().sessionViews[id].composerDraft?.segments.filter(
        s => s.type === "reference" && s.path === doc.uri.fsPath).length === count, 10_000, `Missing reference from ${surface}`);
      // The draft is saved before the composer receives the insertion and takes focus.
      await waitForWebviewDomSnapshot(api, s => (s.html.match(/data-testid="composer-reference-chip"/gu) ?? []).length === count ? s : undefined);
    }
    await captureWorkbenchArtifacts(transcriptVisualArtifactPath("ordinary-references.png"));
    await vscode.window.showTextDocument(await vscode.workspace.openTextDocument({ language: "typescript" }));
    for (const surface of ["tab", "editor"] as const) await driver.addFileMenu(surface, false);
  } finally { driver.close(); }
}

/** Fake service + disposable workspace only. Keep the original editor alive throughout. */
export async function assertOpenPlanRecovery(api: TomcatExtensionApi): Promise<void> {
  const host = api.__testing;
  await host.focusWebview();
  await host.waitForWebviewReady();
  assert.equal(path.basename(requireEnv("TOMCAT_VSCODE_TEST_PATH")), "fake-tomcat.js", "requires disposable fake service");
  const root = requireEnv(TEST_DEFAULT_CWD_ENV);
  const plan = path.join(root, "recovery.plan.md");
  await fs.writeFile(plan, "---\nplan_id: recovery\nstate: pending\ntodos: []\n---\n# Recovery\n\nSelected evidence.\n");
  await host.openPlanPreview(plan);
  await waitForPlanPreviewDom(api, plan, s => s.bodyHasContent);
  await host.restartServe(); // this test is registered only for the fake fixture
  await waitForWebviewBootstrapSettled(api);
  const id = await createFreshWebviewSession(api, "after-reconnect");
  const view = () => host.getWebviewState().sessionViews[id];
  const refs = () => view()?.composerDraft?.segments.filter(s => s.type === "reference" && s.path === plan).length ?? 0;
  const add = async (expected: number) => {
    await host.dispatchPlanPreviewDomAction(plan, { kind: "selectText", selector: ".tc-plan-preview__body p" });
    await waitForPlanPreviewDom(api, plan, s => s.selectionButtonVisible);
    await host.dispatchPlanPreviewDomAction(plan, { kind: "clickSelectionAdd" });
    await waitFor(() => refs() === expected, 10_000, `expected ${expected} references in ${id}`);
  };
  await host.sendWebviewIntent({ type: "prompt", messageId: "original", data: { sessionId: id, text: "original" } });
  await waitFor(() => !view()?.busy && view()?.timeline.some(i => i.type === "message" && i.kind === "assistant"));
  await add(1);
  await host.sendWebviewDomAction({kind:"clickTestId",testId:"edit-user-message", index:0});
  await waitForWebviewDomSnapshot(api, s => s.html.includes('data-testid="edit-composer-input"') ? s : undefined);
  await host.sendWebviewDomAction({kind:"setInputValue",testId:"edit-composer-input",value:"message queue hold"});
  await host.sendWebviewDomAction({kind:"clickTestId",testId:"edit-send-button"});
  await waitFor(() => view()?.busy === true && view().timeline.some(i => i.type === "message" && i.kind === "user" && i.text.includes("message queue hold")));
  await add(2);
  const builds = () => host.getObservedEvents().filter(e => e.type === "plan.build" && e.sessionId === id).length;
  await host.dispatchPlanPreviewDomAction(plan, { kind: "clickBuild" });
  const workbench = await WorkbenchFindDriver.connectFromEnvironment();
  try {
    await workbench.waitForVisibleText(en["host.buildBusy"]);
    assert.equal(builds(), 0);
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") await captureWorkbenchArtifacts(transcriptVisualArtifactPath("open-plan-recovery.png"));
    await host.sendWebviewIntent({type:"interrupt", messageId:"stop-fixture", data:{sessionId:id}});
    await waitFor(() => view()?.busy === false);
    assert.equal(builds(), 0);
    await host.dispatchPlanPreviewDomAction(plan, {kind:"clickBuild"});
    await waitFor(() => builds() === 1 && !view()?.busy);
    assert.equal(refs(), 2);
    assert.equal(host.getWebviewState().activeSessionId, id);
  } finally { workbench.close(); }
}

export async function assertInlineUserMessageEditFlow(api: TomcatExtensionApi): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const driver = await WorkbenchFindDriver.connectFromEnvironment();
  await api.__testing.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar");
  await driver.setViewport(1000, 900);
  try {
  const artifacts = process.env.TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR;
  if (artifacts) await fs.mkdir(artifacts, {recursive:true});
  const capture = async (name: string) => {
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1" && artifacts) {
      await captureWorkbenchArtifacts(path.join(artifacts, `${name}.png`));
    }
  };
  const first = await createFreshWebviewSession(api, "inline-no-write-session");
  await api.__testing.sendWebviewDomAction({kind:"setInputValue",testId:"composer-input",value:"inline original"});
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"send-button"});
  await waitForWebviewState(api,(s)=>!s.sessionViews[first]?.busy && s.sessionViews[first]?.timeline.some((i)=>i.type==="message"&&i.kind==="assistant") ? true:undefined);
  await api.__testing.sendWebviewDomAction({kind:"setInputValue",testId:"composer-input",value:"preserved bottom draft"});
  await waitForWebviewDomSnapshot(api,(s)=>s.html.includes("preserved bottom draft")?s:undefined);
  await capture("00-bubble-no-write");
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-user-message",index:0});
  await waitForWebviewDomSnapshot(api,(s)=>s.html.includes('data-testid="edit-composer-input"')?s:undefined);
  await capture("01-inline-no-write");
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-model-select"});
  await waitForWebviewDomSnapshot(api,(s)=>s.html.includes('data-testid="edit-model-dropdown"')?s:undefined);
  await capture("01b-inline-model-menu");
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-model-select"});
  await api.__testing.sendWebviewDomAction({kind:"setInputValue",testId:"edit-composer-input",value:" edited"});
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-send-button"});
  await waitForWebviewState(api,(s)=>s.sessionViews[first]?.timeline.some((i)=>i.type==="message"&&i.kind==="user"&&i.text.includes("edited"))?true:undefined);
  const afterKeep=await waitForWebviewDomSnapshot(api,(s)=>!s.html.includes('data-testid="inline-message-editor"')?s:undefined);
  assert.ok(!afterKeep.html.includes('data-testid="edit-confirm-dialog"'));
  assert.ok(afterKeep.html.includes("preserved bottom draft"),"editing must not consume the main draft");
  await capture("02-inline-kept");

  const second=await createFreshWebviewSession(api,"inline-write-session");
  await api.__testing.sendWebviewDomAction({kind:"setInputValue",testId:"composer-input",value:"inline edit file fixture"});
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"send-button"});
  await waitForWebviewState(api,(s)=>s.sessionViews[second]?.busy && s.sessionViews[second]?.timeline.some((i)=>i.type==="tool"&&i.display?.kind==="file")?true:undefined);
  await waitForWebviewDomSnapshot(api,(s)=>s.html.includes("tc-message__edit-trigger--revert") && !s.html.includes('data-testid="inline-message-editor"')?s:undefined);
  await capture("02b-bubble-with-writes");
  const oldIds = new Set(api.__testing.getWebviewState().sessionViews[second].timeline.map((item) => item.id));
  await api.__testing.sendWebviewDomAction({kind:"setInputValue",testId:"composer-input",value:"preserved running bottom draft"});
  await waitForWebviewDomSnapshot(api,(s)=>s.html.includes("preserved running bottom draft")?s:undefined);
  await waitForWebviewState(api, (s) => s.sessionViews[second]?.composerDraft?.text.includes("preserved running bottom draft") ? true : undefined);
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-user-message",index:0});
  const runningEdit = await waitForWebviewDomSnapshot(api,(s)=>s.html.includes('data-testid="edit-composer-input"')?s:undefined);
  assert.ok(!runningEdit.html.includes('data-testid="stop-button"'), "Populated busy main input uses the single Send/Queue action");
  assert.ok(/<button[^>]*data-testid="send-button"[^>]*disabled/.test(runningEdit.html), "Historical editing locks main Send without consuming its draft");
  assert.ok(/<button[^>]*data-testid="edit-send-button"(?![^>]*disabled)[^>]*>/.test(runningEdit.html), "Inline resend remains usable");
  assert.ok(runningEdit.html.includes("preserved running bottom draft"));
  const bottomDraftBeforeRevert = structuredClone(api.__testing.getWebviewState().sessionViews[second].composerDraft);
  await driver.setViewport(448, 844);
  await capture("03-inline-running-narrow");
  await api.__testing.sendWebviewDomAction({kind:"setInputValue",testId:"edit-composer-input",value:" edited"});
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-send-button"});
  await waitForWebviewDomSnapshot(api,(s)=>s.html.includes('data-testid="edit-confirm-dialog"')?s:undefined);
  await capture("04-inline-confirm");
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-confirm-cancel"});
  const cancelled=await waitForWebviewDomSnapshot(api,(s)=>!s.html.includes('data-testid="edit-confirm-dialog"')?s:undefined);
  assert.ok(cancelled.html.includes('data-testid="edit-composer-input"'));
  assert.equal(api.__testing.getWebviewState().sessionViews[second]?.busy,true,"Cancel must not interrupt");
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-send-button"});
  await waitForWebviewDomSnapshot(api,(s)=>s.html.includes('data-testid="edit-confirm-dialog"')?s:undefined);
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-confirm-revert"});
  await waitForWebviewState(api,(s)=>!s.sessionViews[second]?.busy && s.sessionViews[second]?.timeline.some((i)=>i.type==="message"&&i.kind==="user"&&i.text.includes("edited"))?true:undefined);
  await waitForWebviewDomSnapshot(api,(s)=>!s.html.includes('data-testid="inline-message-editor"')?s:undefined);
  await driver.setViewport(1000, 900);
  await capture("05-inline-reverted");
  const reverted = api.__testing.getWebviewState().sessionViews[second];
  assert.ok(reverted.timeline.every((item) => !oldIds.has(item.id)), "Revert must remove the old user, tool cards and assistant replies");
  assert.ok(!reverted.timeline.some((item) => item.type === "message" && item.text.includes("Tomcat turn interrupted")), "old interruption notice must not remain");
  assert.deepEqual(reverted.composerDraft, bottomDraftBeforeRevert, "Revert must preserve the bottom draft");
  const legacy=await createFreshWebviewSession(api,"inline-missing-baseline");
  const secondLine = "第二行：检查回退箭头固定在气泡右下角";
  await api.__testing.sendWebviewDomAction({kind:"setInputValue",testId:"composer-input",value:`inline edit file fixture no baseline\n${secondLine}`});
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"send-button"});
  await waitForWebviewState(api,(s)=>s.sessionViews[legacy]?.timeline.some((i)=>i.type==="tool"&&i.display?.kind==="file")?true:undefined);
  await waitForWebviewDomSnapshot(api,(s)=>s.html.includes("tc-message__edit-trigger--revert") && s.html.includes(secondLine)?s:undefined);
  await driver.setViewport(448, 844);
  await capture("05b-bubble-multiline-narrow");
  await driver.setViewport(1000, 900);
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-user-message",index:0});
  await waitForWebviewDomSnapshot(api,(s)=>s.html.includes('data-testid="edit-composer-input"')?s:undefined);
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-send-button"});
  await waitForWebviewDomSnapshot(api,(s)=>/<button[^>]*data-testid="edit-confirm-revert"[^>]*disabled/.test(s.html)?s:undefined);
  await capture("06-inline-revert-unavailable");
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"edit-confirm-cancel"});
  await api.__testing.sendWebviewDomAction({kind:"setInputValue",testId:"edit-composer-input",value:"Inline draft survives Stop"});
  const emptyMainEdit = await waitForWebviewDomSnapshot(api, s => s.html.includes("Inline draft survives Stop") ? s : undefined);
  assert.ok(/<button[^>]*data-testid="stop-button"(?![^>]*disabled)[^>]*>/.test(emptyMainEdit.html), "Busy empty main input keeps Stop during historical editing");
  await api.__testing.sendWebviewDomAction({kind:"clickTestId",testId:"stop-button"});
  await waitForWebviewState(api, s => !s.sessionViews[legacy]?.busy ? true : undefined);
  const stoppedEdit = await waitForWebviewDomSnapshot(api, s => s.html.includes('data-testid="edit-composer-input"') && s.html.includes("Inline draft survives Stop") ? s : undefined);
  assert.ok(stoppedEdit.html.includes("Inline draft survives Stop"), "Stop cannot discard the independent inline draft");
  await capture("07-inline-stop-preserved");
  await api.__testing.sendWebviewDomAction({kind:"pressKeyOnTestId",testId:"edit-composer-input",value:"Escape"});
  } finally {
    await driver.setViewport(1200, 900);
    await api.__testing.executeCommand("workbench.action.toggleMaximizedAuxiliaryBar");
    driver.close();
  }
}

function transcriptVisualArtifactPath(filename: string): string {
  const dir = process.env.TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR || "/tmp";
  return path.join(dir, filename);
}

async function captureTranscriptVisual(
  name:
    | "collapsed"
    | "settings-control-position-and-icon"
    | "diff-double-pane"
    | "draft-switch-reload"
    | "expanded"
    | "file-drop-reference"
    | "file-drop-reference-hover"
    | "file-chip"
    | "giant-history-loading"
    | "giant-history-restored"
    | "model-config-open"
    | "model-dropdown-open"
    | "progress"
    | "reload-replay"
    | "same-session-resume-card"
    | "same-session-retry-card"
    | "rich-render"
    | "same-session-retry-success"
    | "selection-reference-codelens"
    | "selection-reference-composer"
    | "selection-reference-history"
    | "settings-alignment"
    | "switch-order"
    | "switch-restore"
    | "todo-expanded"
    | "transcript-current-attempt"
    | "tool-icons"
    | "tool-icons-bottom"
    | "plan-find-multi"
    | "plan-find-nav"
    | "plan-find-cross-node"
    | "plan-find-no-results",
  _region: CaptureRegion = "window",
  _titleHint?: string,
): Promise<void> {
  // Port belongs to this test launch. Full-frame capture avoids guessing window
  // bounds or accidentally recording the user's foreground editor.
  const targetPath = transcriptVisualArtifactPath(`tomcat-vsix-visual-${name}.png`);
  await captureWorkbenchArtifacts(targetPath);
}

async function capturePlanFindVisual(
  name:
    | "plan-find-multi"
    | "plan-find-nav"
    | "plan-find-cross-node"
    | "plan-find-no-results",
): Promise<void> {
  const targetPath = transcriptVisualArtifactPath(`tomcat-vsix-visual-${name}.png`);
  // Reuse the already-existing PNG/AX/console capture rather than a PNG-only path.
  await pause(250);
  await captureWorkbenchArtifacts(targetPath);
}

export async function assertTranscriptUiFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-transcript-new-session",
  );

  await api.__testing.sendWebviewIntent(
    buildWebviewIntent({
      data: { sessionId, text: "transcript ui showcase" },
      messageId: "webview-transcript-prompt",
      type: "prompt",
    }),
  );
  const requireBusyProgress = process.env.TOMCAT_E2E_CAPTURE_PROGRESS === "1";
  const busyStageTimeoutMs = requireBusyProgress ? 15_000 : 3_000;
  const collapsedPredicate = (
    candidate: Awaited<
      ReturnType<TomcatExtensionApi["__testing"]["captureWebviewDom"]>
    >,
  ) =>
    candidate.assistantResponseGroups >= 1 &&
    candidate.actionToolRowCount >= 1 &&
    candidate.planCardCount >= 1 &&
    !candidate.progressRow &&
    !candidate.todoWidgetVisible &&
    candidate.planFooterSameRow &&
    candidate.userPromptPill &&
    candidate.assistantNoCard &&
    candidate.sessionTitleUpdated &&
    candidate.groupFoldTitles.some((title) => title.trim().length > 0) &&
    candidate.planCardTodoCountText === "4 todos" &&
    candidate.composerFooterPlanStatus === "Plan: planning"
      ? candidate
      : undefined;
  let collapsedFromBusyFallback: Awaited<
    ReturnType<TomcatExtensionApi["__testing"]["captureWebviewDom"]>
  > | null = null;
  try {
    const busyTodo = await waitForWebviewDomSnapshot(
      api,
      (candidate) =>
        candidate.progressRow &&
        candidate.todoWidgetVisible &&
        candidate.planCardCount > 0 &&
        candidate.planFooterSameRow &&
        candidate.composerFooterPlanStatus === "Plan: planning"
          ? candidate
          : undefined,
      busyStageTimeoutMs,
    );
    assert.ok(
      busyTodo.todoWidgetVisible,
      "expected the docked todo widget while the transcript flow is still busy",
    );
    assert.equal(
      busyTodo.composerPlanStatusInBarCount,
      0,
      `expected no inline plan-status chip in composer bar, got ${busyTodo.composerPlanStatusInBarCount}`,
    );
    assert.equal(
      busyTodo.composerFooterPlanStatus,
      "Plan: planning",
      `expected plan status to render in the composer footer, got ${busyTodo.composerFooterPlanStatus}`,
    );
    assert.ok(
      busyTodo.planFooterSameRow,
      "expected View Plan and Build to stay on one row",
    );
    assert.ok(
      !busyTodo.html.includes("Tomcat is responding..."),
      "expected busy hint text to be removed from the composer",
    );
    if (requireBusyProgress) {
      assert.equal(
        busyTodo.progressRow,
        true,
        "expected the inline progress row to stay visible while the docked todo widget owns the busy state",
      );
      await api.__testing.focusWebview();
      await captureTranscriptVisual("progress");
    }
    await api.__testing.sendWebviewDomAction({
      kind: "clickTestId",
      testId: "todo-widget-toggle",
    });
    const expandedTodo = await waitForWebviewDomSnapshot(
      api,
      (candidate) =>
        candidate.todoWidgetVisible &&
        candidate.todoWidgetExpanded &&
        candidate.todoWidgetItemCount >= 4
          ? candidate
          : undefined,
      busyStageTimeoutMs,
    );
    assert.equal(
      expandedTodo.todoWidgetTitle,
      "Todos (2/4)",
      `expected expanded todo widget title, got ${expandedTodo.todoWidgetTitle}`,
    );
    assert.ok(
      expandedTodo.todoWidgetItemCount >= 4,
      `expected at least 4 todo rows, got ${expandedTodo.todoWidgetItemCount}`,
    );
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      await api.__testing.focusWebview();
      await captureTranscriptVisual("todo-expanded");
    }
  } catch (error) {
    if (requireBusyProgress) {
      throw error;
    }
    const snapshot = await api.__testing.captureWebviewDom();
    const collapsed = collapsedPredicate(snapshot);
    if (!collapsed) {
      throw error;
    }
    collapsedFromBusyFallback = collapsed;
  }
  await waitForEvent(api, { type: "agent_end" });

  const collapsed =
    collapsedFromBusyFallback ??
    (await waitForWebviewDomSnapshot(api, collapsedPredicate));
  assert.ok(
    collapsed.assistantResponseGroups >= 1,
    "expected at least one assistant response group",
  );
  assert.ok(
    collapsed.actionToolRowCount >= 1,
    `expected at least one standalone action tool row before expanding context, got ${collapsed.actionToolRowCount}`,
  );
  assert.equal(
    collapsed.commandBlockCount,
    1,
    `expected the successful bash showcase row to render once, got ${collapsed.commandBlockCount}`,
  );
  assert.ok(
    !collapsed.expandedToolTitles.some((title) =>
      title.includes("Ran git status --short"),
    ),
    `expected the successful bash showcase row to stay collapsed, got ${JSON.stringify(collapsed.expandedToolTitles)}`,
  );
  assert.ok(
    collapsed.groupFoldTitles.some((title) => title.trim().length > 0),
    "expected a non-empty group fold title",
  );
  assert.ok(
    collapsed.userPromptPill,
    "expected a right-aligned user prompt pill",
  );
  assert.ok(
    collapsed.assistantNoCard,
    "expected an assistant message without a card border",
  );
  assert.ok(
    collapsed.planCardCount >= 1,
    "expected a visible plan card after the turn completed",
  );
  assert.equal(
    collapsed.planCardTodoCountText,
    "4 todos",
    `expected the merged plan card todo count, got ${collapsed.planCardTodoCountText}`,
  );
  assert.equal(
    collapsed.composerPlanStatusInBarCount,
    0,
    `expected plan status to stay out of the composer bar, got ${collapsed.composerPlanStatusInBarCount}`,
  );
  assert.equal(
    collapsed.composerFooterPlanStatus,
    "Plan: planning",
    `expected plan status footer text, got ${collapsed.composerFooterPlanStatus}`,
  );
  assert.ok(
    collapsed.planFooterSameRow,
    "expected the merged plan footer to stay on one row",
  );
  assert.ok(
    !collapsed.html.includes("Tomcat is responding..."),
    "expected no responding hint after the composer cleanup",
  );
  assert.equal(
    collapsed.todoWidgetVisible,
    false,
    "expected no docked todo widget after the turn completes",
  );
  assert.equal(
    collapsed.progressRow,
    false,
    "expected no inline progress row after the turn completes",
  );
  assert.ok(
    collapsed.html.includes("View Plan"),
    "expected the merged plan card footer to include View Plan",
  );
  assert.ok(
    collapsed.sessionTitleUpdated,
    "expected a session.title_updated event to be observed",
  );
  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await captureTranscriptVisual("collapsed");
  }
  assert.ok(
    collapsed.groupFoldTitles.some((title) =>
      title.includes("Reviewed 1 file"),
    ),
    `expected the first context segment to fold into "Reviewed 1 file", got ${JSON.stringify(collapsed.groupFoldTitles)}`,
  );
  assert.ok(
    collapsed.toolTitles.some((title) =>
      title.includes('Searched "vscode chat thinking collapsible"'),
    ),
    `expected the trailing single web_search context tool to render as a standalone row, got ${JSON.stringify(collapsed.toolTitles)}`,
  );
  assert.equal(
    collapsed.toolRowCount,
    2,
    `expected the standalone bash row plus the trailing single web_search context row while context stays folded, got ${collapsed.toolRowCount}`,
  );
  assert.equal(
    collapsed.toolCardCount,
    0,
    `expected no tool-call cards after grouping fix, got ${collapsed.toolCardCount}`,
  );
  assert.ok(
    collapsed.html.includes("git status --short"),
    "expected the standalone bash action row to keep its command chip visible",
  );
  assert.ok(
    collapsed.html.includes("plans/transcript-ui-showcase.plan.md"),
    "expected the collapsed bash card to show a tail preview of command output",
  );
  assert.equal(
    (collapsed.html.match(/git status --short/g) ?? []).length,
    1,
    "expected the standalone bash command to render once without duplicate fold titles",
  );
}

export async function assertTranscriptRichRenderingFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  await waitForWebviewBootstrapSettled(api);
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-rich-render-session",
  );
  const workspaceRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  assert.ok(
    workspaceRoot,
    "expected a workspace root for transcript rich-render E2E",
  );

  await withRichRenderFixtures(workspaceRoot, (files) =>
    assertTranscriptRichRenderingFiles(api, sessionId, workspaceRoot, files),
  );
}

async function assertTranscriptRichRenderingFiles(
  api: TomcatExtensionApi,
  sessionId: string,
  workspaceRoot: string,
  { richFilePath, inlineLinkPath }: RichRenderFixturePaths,
): Promise<void> {
  const richRelativePath = path.relative(workspaceRoot, richFilePath).split(path.sep).join("/");
  const inlineRelativePath = path.relative(workspaceRoot, inlineLinkPath).split(path.sep).join("/");

  await api.__testing.hydrateWebviewHistory({
    messages: [
      {
        id: "user-rich-render",
        message: {
          content: "Render the streamed markdown sample.",
          role: "user",
        },
        type: "message",
      },
    ],
    sessionId,
  });
  await api.__testing.applyWebviewSessionState({
    busy: true,
    model: "gpt-5.4",
    sessionId,
  });

  const contentDeltas = [
    "## Fix ",
    `plan\n\nStart with \`${inlineRelativePath}:1\`, `,
    `then compare the snippet below.\n\n\`\`\`ts ${richRelativePath}:6\n`,
    "export function otherLine() {\n  return 42;\n}\n```\n\n```text\n",
    "A --> B --> C\n```\n\n```mermaid\nflowchart LR\n",
    "  Start --> Finish\n```",
  ];
  let streamingHighlightSnapshot: { html: string } | null = null;
  for (const [index, delta] of contentDeltas.entries()) {
    await api.__testing.injectServeEvent({
      assistantMessageEvent: {
        delta,
        kind: "content_delta",
      },
      assistantMessageId: "assistant-rich-render",
      message: {},
      sessionId,
      type: "message_update",
    });
    await pause(30);
    if (index === 3) {
      streamingHighlightSnapshot = await waitForWebviewDomSnapshot(
        api,
        (candidate) =>
          candidate.activeSessionId === sessionId &&
          /hljs-[\w-]+/u.test(candidate.html) &&
          candidate.html.includes(">rich-render.ts:6<") &&
          !candidate.html.includes('data-testid="plan-mermaid"')
            ? candidate
            : undefined,
        20_000,
      );
    }
  }
  assert.ok(
    streamingHighlightSnapshot,
    "expected a streaming snapshot after the first code block completed",
  );
  assert.match(streamingHighlightSnapshot.html, /hljs-[\w-]+/u);
  assert.doesNotMatch(
    streamingHighlightSnapshot.html,
    /data-testid="plan-mermaid"/u,
  );
  await api.__testing.injectServeEvent({
    assistantMessageEvent: {
      delta: "## Inspect\n\nStart with `src/thinking/plain.ts:9`.",
      kind: "thinking_delta",
    },
    assistantMessageId: "assistant-rich-render",
    message: {},
    sessionId,
    type: "message_update",
  });
  await api.__testing.injectServeEvent({
    assistantMessageId: "assistant-rich-render",
    message: {},
    sessionId,
    type: "message_end",
  });
  await api.__testing.applyWebviewSessionState({
    busy: false,
    model: "gpt-5.4",
    sessionId,
  });

  const snapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.assistantCodeCardCount >= 2 &&
      candidate.assistantClickablePathCount >= 1 &&
      candidate.html.includes("assistant-code-copy") &&
      candidate.html.includes("Fix plan")
        ? candidate
        : undefined,
    20_000,
  );
  assert.ok(
    snapshot.assistantCodeCardCount >= 2,
    `expected at least two assistant code cards, got ${snapshot.assistantCodeCardCount}`,
  );
  assert.ok(
    snapshot.assistantClickablePathCount >= 1,
    `expected at least one clickable assistant inline path, got ${snapshot.assistantClickablePathCount}`,
  );
  assert.match(snapshot.html, /assistant-code-copy/u);
  assert.match(snapshot.html, />rich-render\.ts:6</u);
  assert.ok(snapshot.html.includes(`title="${richRelativePath}:6"`));
  assert.match(snapshot.html, />inline-link\.ts:1</u);
  assert.ok(snapshot.html.includes(`title="${inlineRelativePath}:1"`));
  assert.match(snapshot.html, /A --&gt; B --&gt; C/u);
  assert.match(snapshot.html, /tc-code-card--bare/u);
  assert.doesNotMatch(snapshot.html, /tc-code-card__lang/u);
  const settledSnapshot = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      /hljs-[\w-]+/u.test(candidate.html) &&
      candidate.html.includes('data-testid="plan-mermaid"') &&
      candidate.html.includes("<svg")
        ? candidate
        : undefined,
    20_000,
  );
  assert.equal(
    settledSnapshot.assistantCodeCardCount,
    snapshot.assistantCodeCardCount,
    "expected assistant code-card count to stay stable across consecutive DOM snapshots",
  );
  assert.equal(
    settledSnapshot.assistantClickablePathCount,
    snapshot.assistantClickablePathCount,
    "expected assistant inline-path count to stay stable across consecutive DOM snapshots",
  );
  assert.equal(
    (settledSnapshot.html.match(/assistant-code-copy/g) ?? []).length,
    (snapshot.html.match(/assistant-code-copy/g) ?? []).length,
    "expected copy-button structure to stay stable across consecutive DOM snapshots",
  );
  assert.equal(
    (settledSnapshot.html.match(/tc-code-card__header/g) ?? []).length,
    1,
    "expected only file-backed code blocks to render a header",
  );
  assert.match(settledSnapshot.html, /hljs-[\w-]+/u);
  assert.match(settledSnapshot.html, /data-testid="plan-mermaid"/u);
  assert.match(settledSnapshot.html, /<svg/u);

  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: "assistant-code-file",
  });
  const fileCardEditor = await waitForActiveTextEditor(
    (editor) =>
      editor?.document.uri.fsPath === richFilePath &&
      editor.selection.start.line === 5,
  );
  assert.equal(
    fileCardEditor.selection.start.line,
    5,
    "expected code-card click to reveal line 6",
  );

  api.__testing.clearObservedEvents();
  await api.__testing.focusWebview();
  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: "assistant-clickable-path",
  });
  const afterInlinePath = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId && candidate.fileChipOpen
        ? candidate
        : undefined,
    10_000,
  );
  assert.equal(
    afterInlinePath.messageTexts.length,
    settledSnapshot.messageTexts.length,
    "expected opening an assistant inline path to avoid appending a transcript error message",
  );
  assert.doesNotMatch(afterInlinePath.html, /Unable to open file/u);
  assert.equal(
    afterInlinePath.assistantClickablePathCount,
    settledSnapshot.assistantClickablePathCount,
    "expected opening an inline path to leave clickable-path structure unchanged",
  );

  await api.__testing.focusWebview();
  await api.__testing.sendWebviewDomAction({
    kind: "clickTestId",
    testId: "thinking-toggle",
  });
  const expandedThinking = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.html.includes("## Inspect") &&
      candidate.html.includes("src/thinking/plain.ts:9")
        ? candidate
        : undefined,
    10_000,
  );
  assert.equal(
    expandedThinking.assistantClickablePathCount,
    1,
    "expected only assistant-body inline paths to remain clickable after thinking expands as plain text",
  );

  if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
    await api.__testing.focusWebview();
    await captureTranscriptVisual("rich-render");
  }
}

export async function assertWebviewPlanToolUxFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-plan-tool-ux-session",
  );
  const planId = "plan-tool-ux";
  const planPath = `/tmp/${planId}.plan.md`;
  const renderPlanMarkdown = (
    todos: Array<{
      content: string;
      id: string;
      status: "completed" | "pending";
    }>,
  ) =>
    [
      "---",
      `plan_id: ${planId}`,
      "name: Plan tool ux",
      "overview: Keep one create card and many update rows.",
      "state: planning",
      "todos:",
      ...todos.flatMap((todo) => [
        `- id: ${todo.id}`,
        `  content: ${todo.content}`,
        `  status: ${todo.status}`,
      ]),
      "---",
      "",
      "# Plan tool ux",
      "",
      "Keep one create card and many update rows.",
      "",
    ].join("\n");
  const initialTodos = [
    {
      content: "Draft the immutable create card",
      id: "todo-1",
      status: "pending" as const,
    },
    { content: "Render update rows", id: "todo-2", status: "pending" as const },
    {
      content: "Guard against drift",
      id: "todo-3",
      status: "pending" as const,
    },
  ];
  const afterFirstUpdateTodos = [
    {
      content: "Draft the immutable create card",
      id: "todo-1",
      status: "completed" as const,
    },
    { content: "Render update rows", id: "todo-2", status: "pending" as const },
    {
      content: "Guard against drift",
      id: "todo-3",
      status: "pending" as const,
    },
  ];
  const afterSecondUpdateTodos = [
    {
      content: "Draft the immutable create card",
      id: "todo-1",
      status: "completed" as const,
    },
    {
      content: "Render update rows",
      id: "todo-2",
      status: "completed" as const,
    },
    {
      content: "Guard against drift",
      id: "todo-3",
      status: "pending" as const,
    },
  ];
  await fs.mkdir(path.dirname(planPath), { recursive: true });
  await fs.writeFile(planPath, renderPlanMarkdown(initialTodos), "utf8");

  await api.__testing.injectServeEvent({
    args: {
      draft: "Keep one create card and many update rows.",
      goal: "Plan tool ux",
      todos: initialTodos,
    },
    sessionId,
    toolCallId: "plan-create-1",
    toolName: "create_plan",
    type: "tool_execution_start",
  });
  await api.__testing.injectServeEvent({
    path: planPath,
    planId,
    sessionId,
    state: "planning",
    type: "plan.create",
  });
  await api.__testing.injectServeEvent({
    planId,
    sessionId,
    todos: initialTodos,
    type: "plan.todos",
  });

  const pending = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.planCardCount === 1 &&
      candidate.html.includes('data-testid="view-plan-pending"')
        ? candidate
        : undefined,
    5_000,
  );
  assert.equal(
    pending.planCardCount,
    1,
    `expected the legacy pending plan card before create_plan completes, got ${pending.planCardCount}`,
  );
  assert.ok(
    pending.html.includes('data-testid="view-plan-pending"'),
    "expected the pending create_plan card to show the dot-state footer",
  );

  await api.__testing.injectServeEvent({
    isError: false,
    result: JSON.stringify({
      path: planPath,
      plan_id: planId,
      state: "planning",
    }),
    sessionId,
    toolCallId: "plan-create-1",
    toolName: "create_plan",
    type: "tool_execution_end",
  });

  await api.__testing.injectServeEvent({
    args: {
      ops: [{ kind: "set_status", status: "completed", todo_id: "todo-1" }],
      path: planPath,
      plan_id: planId,
    },
    sessionId,
    toolCallId: "plan-update-1",
    toolName: "update_plan",
    type: "tool_execution_start",
  });
  await api.__testing.injectServeEvent({
    isError: false,
    result: JSON.stringify({
      applied: 1,
      items: [
        { id: "todo-1", status: "completed" },
        { id: "todo-2", status: "pending" },
        { id: "todo-3", status: "pending" },
      ],
      path: planPath,
      plan_id: planId,
      plan_state_after: "planning",
      plan_state_before: "planning",
    }),
    sessionId,
    toolCallId: "plan-update-1",
    toolName: "update_plan",
    type: "tool_execution_end",
  });
  await fs.writeFile(
    planPath,
    renderPlanMarkdown(afterFirstUpdateTodos),
    "utf8",
  );
  await api.__testing.injectServeEvent({
    planId,
    sessionId,
    todos: afterFirstUpdateTodos,
    type: "plan.todos",
  });

  await api.__testing.injectServeEvent({
    args: {
      ops: [{ kind: "set_status", status: "completed", todo_id: "todo-2" }],
      path: planPath,
      plan_id: planId,
    },
    sessionId,
    toolCallId: "plan-update-2",
    toolName: "update_plan",
    type: "tool_execution_start",
  });
  await api.__testing.injectServeEvent({
    isError: false,
    result: JSON.stringify({
      applied: 1,
      items: [
        { id: "todo-1", status: "completed" },
        { id: "todo-2", status: "completed" },
        { id: "todo-3", status: "pending" },
      ],
      path: planPath,
      plan_id: planId,
      plan_state_after: "planning",
      plan_state_before: "planning",
    }),
    sessionId,
    toolCallId: "plan-update-2",
    toolName: "update_plan",
    type: "tool_execution_end",
  });
  await fs.writeFile(
    planPath,
    renderPlanMarkdown(afterSecondUpdateTodos),
    "utf8",
  );
  await api.__testing.injectServeEvent({
    planId,
    sessionId,
    todos: afterSecondUpdateTodos,
    type: "plan.todos",
  });

  const settled = await waitForWebviewDomSnapshot(
    api,
    (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.planCardCount === 1 &&
      candidate.toolTitles.some((title) => title.includes("Checked 1 · 1/3")) &&
      candidate.toolTitles.some((title) => title.includes("Checked 1 · 2/3")) &&
      candidate.html.includes("View Plan")
        ? candidate
        : undefined,
    20_000,
  );
  assert.equal(
    settled.planCardCount,
    1,
    `expected a single plan card, got ${settled.planCardCount}`,
  );
  assert.ok(
    settled.html.includes("Plan tool ux"),
    "expected the completed create_plan card to keep the original title",
  );
  assert.equal(
    settled.planCardTodoCountText,
    "3 todos",
    `expected the pinned create_plan card to keep its original todo count, got ${settled.planCardTodoCountText}`,
  );
  assert.equal(
    settled.toolTitles.filter((title) => title.includes("Checked 1 ·")).length,
    2,
    `expected two standalone update_plan event rows, got ${JSON.stringify(settled.toolTitles)}`,
  );
  assert.ok(
    !settled.toolTitles.some((title) => title.includes("Creating plan")),
    `expected the completed create_plan row to promote into the plan card, got ${JSON.stringify(settled.toolTitles)}`,
  );
  assert.ok(
    !settled.groupFoldTitles.some(
      (title) =>
        title.includes("Creating plan") ||
        title.includes("Checked 1") ||
        title.includes("Updated plan"),
    ),
    `expected no folded thinking header to echo plan tool labels, got ${JSON.stringify(settled.groupFoldTitles)}`,
  );
  assert.ok(
    settled.html.includes("View Plan"),
    "expected View Plan to return after the plan tool finishes",
  );
  await api.__testing.openPlanPreview(planPath);
  // The preview can be opened after both disk writes have coalesced. Re-emit the
  // terminal plan update now that its panel exists, exercising the production
  // plan-event refresh path instead of relying on a filesystem-watch race.
  await api.__testing.injectServeEvent({
    path: planPath,
    planId,
    sessionId,
    state: "planning",
    type: "plan.update",
  });
  const preview = await waitForPlanPreviewDom(
    api,
    planPath,
    (snapshot) =>
      snapshot.bodyHasContent &&
      snapshot.todoItemCount === 3 &&
      snapshot.todoStatuses.join(",") === "completed,completed,pending",
  );
  assert.deepEqual(
    preview.todoStatuses,
    ["completed", "completed", "pending"],
    `expected the plan preview to reflect the latest todo statuses, got ${JSON.stringify(preview.todoStatuses)}`,
  );
}

export async function assertWebviewStickyHistoryFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  api.__testing.clearObservedEvents();
  const sessionId = await createFreshWebviewSession(
    api,
    "webview-sticky-history-session",
  );

  const prompts = Array.from(
    { length: 20 },
    (_, index) => `第${index + 1}轮 sticky 问题`,
  );
  for (const [index, text] of prompts.entries()) {
    api.__testing.clearObservedEvents();
    await api.__testing.sendWebviewIntent(
      buildWebviewIntent({
        data: { sessionId, text },
        messageId: `webview-sticky-history-prompt-${index + 1}`,
        type: "prompt",
      }),
    );
    await waitForEvent(api, { type: "agent_end" });
  }

  await waitForWebviewDomSnapshot(api, (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.messageTexts.includes(prompts[0]) &&
      candidate.messageTexts.includes(prompts[1]) &&
      candidate.messageTexts.includes(prompts[prompts.length - 1])
        ? candidate
        : undefined,
  );

  await api.__testing.sendWebviewDomAction({
    index: 2,
    kind: "scrollIntoView",
    scrollBlock: "start",
    testId: "message-block",
  });
  await waitForWebviewDomSnapshot(api, (candidate) =>
      candidate.activeSessionId === sessionId && !candidate.stickyPromptText
        ? candidate
        : undefined,
  );

  await api.__testing.sendWebviewDomAction({
    index: 3,
    kind: "scrollIntoView",
    scrollBlock: "start",
    testId: "message-block",
  });
  const historicalTurn = await waitForWebviewDomSnapshot(api, (candidate) =>
      candidate.activeSessionId === sessionId &&
      candidate.stickyPromptText !== null &&
      candidate.stickyPromptText !== prompts[prompts.length - 1]
        ? candidate
        : undefined,
  );
  assert.ok(
    prompts.slice(0, -1).includes(historicalTurn.stickyPromptText ?? ""),
    `expected sticky prompt to switch to a historical turn, got ${historicalTurn.stickyPromptText}`,
  );
}

type PlanPreviewDomSnapshot = Awaited<
  ReturnType<TomcatExtensionApi["__testing"]["capturePlanPreviewDom"]>
>;

async function waitForPlanPreviewDom(
  api: TomcatExtensionApi,
  planPath: string,
  predicate: (snapshot: PlanPreviewDomSnapshot) => boolean,
  timeoutMs = 30_000,
): Promise<PlanPreviewDomSnapshot> {
  const startedAt = Date.now();
  let lastError: unknown;
  let lastSnapshot: PlanPreviewDomSnapshot | undefined;
  while (Date.now() - startedAt < timeoutMs) {
    try {
      const snapshot = await api.__testing.capturePlanPreviewDom(planPath);
      lastSnapshot = snapshot;
      if (predicate(snapshot)) {
        return snapshot;
      }
    } catch (error) {
      lastError = error;
    }
    await pause(200);
  }
  throw new Error(
    `Timed out waiting for plan preview DOM. lastSnapshot=${JSON.stringify(lastSnapshot)} lastError=${String(lastError)}`,
  );
}

/** Poll until the active text editor satisfies `predicate` (used for Markdown → native). */
async function waitForActiveTextEditor(
  predicate: (editor: vscode.TextEditor | undefined) => boolean,
  timeoutMs = 20_000,
): Promise<vscode.TextEditor> {
  const startedAt = Date.now();
  while (Date.now() - startedAt < timeoutMs) {
    const editor = vscode.window.activeTextEditor;
    if (predicate(editor) && editor) {
      return editor;
    }
    await pause(200);
  }
  throw new Error(
    `Timed out waiting for the active text editor. active=${vscode.window.activeTextEditor?.document.uri.fsPath ?? "none"}`,
  );
}

/**
 * The one automated check of the real `.plan.md` custom editor resolve + webview:
 * open a plan file, verify the hybrid (default B) in-body action strip is a fixed
 * header and the Preview four-state checklist renders, open the raw file in the
 * native text editor via the "Markdown" title-bar command, return via "Preview",
 * hot-reload on document edits, persist the build model, add a selection to chat
 * via both entry points (right-click command + floating button), then regress the
 * native (A) toolbar style.
 */
export async function assertPlanPreviewTablesFlow(api: TomcatExtensionApi): Promise<void> {
  const workspaceRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  assert.ok(workspaceRoot);
  const directory = path.join(workspaceRoot, ".agents", "e2e", "plan-tables");
  const planPath = path.join(directory, "tables.plan.md");
  await fs.mkdir(directory, { recursive: true });
  const headings = Array.from({ length: 12 }, (_, index) => `中文列 ${index + 1}`);
  const row = headings.map((_, index) => index === 0 ? "可查找与选择的表格内容" : `long/path/to/source-${index}/filename-without-a-short-alias.ts:42`);
  await fs.writeFile(planPath, `---\nplan_id: table-acceptance\nname: Plan preview tables\nstate: planning\ntodos: []\n---\n# Plan preview tables\n\n| ${headings.join(" | ")} |\n| ${headings.map(() => "---").join(" | ")} |\n| ${row.join(" | ")} |\n`, "utf8");
  await vscode.commands.executeCommand("vscode.openWith", vscode.Uri.file(planPath), "tomcat.planPreview");
  await waitForPlanPreviewDom(api, planPath, snapshot => snapshot.bodyHasContent);
  const commands = await vscode.commands.getCommands(true);
  for (const command of ["workbench.action.closeSidebar", "workbench.action.closeAuxiliaryBar"]) {
    assert.ok(commands.includes(command), `Missing native layout command ${command}`);
    await vscode.commands.executeCommand(command);
  }
  const driver = await SettingsFrameDriver.connectFromEnvironment(".tc-plan-preview__body");
  const theme = vscode.workspace.getConfiguration("workbench").get<string>("colorTheme");
  try {
    for (const [width, height, label] of [[1440, 900, "desktop"], [390, 844, "narrow"]] as const) {
      await driver.setViewport(width, height);
      for (const [name, suffix] of [["Default Dark Modern", "dark"], ["Default Light Modern", "light"]] as const) {
        await vscode.workspace.getConfiguration("workbench").update("colorTheme", name, vscode.ConfigurationTarget.Global);
        const metric = await driver.evaluate<{ cells: Array<{ styles: string[]; widths: number[] }>; tableWidth: number; availableWidth: number; scrollWidth: number; sourceLine: string; }>(`(() => {
          const table = document.querySelector('.tc-plan-preview__body table');
          return { cells: [...table.querySelectorAll('th,td')].map(cell => { const s=getComputedStyle(cell); return {styles:[s.borderTopStyle,s.borderRightStyle,s.borderBottomStyle,s.borderLeftStyle],widths:[s.borderTopWidth,s.borderRightWidth,s.borderBottomWidth,s.borderLeftWidth].map(parseFloat)}; }), tableWidth:table.clientWidth, availableWidth:table.parentElement.clientWidth,scrollWidth:table.scrollWidth,sourceLine:table.dataset.sourceLine };
        })()`);
        assert.equal(metric.cells.length, 24);
        assert.ok(metric.cells.every(cell => cell.styles.every(style => style === "solid") && cell.widths.every(value => value > 0)), JSON.stringify(metric));
        assert.ok(metric.tableWidth <= metric.availableWidth + 1, JSON.stringify(metric));
        assert.ok(metric.scrollWidth > metric.tableWidth, JSON.stringify(metric));
        assert.ok(Number(metric.sourceLine) > 0);
        if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
          const target = transcriptVisualArtifactPath(`plan-preview-tables-${label}-${suffix}.png`);
          await fs.mkdir(path.dirname(target), { recursive: true }); await captureWorkbenchArtifacts(target);
          await driver.capture(target.replace(".png", "-plan.png"));
        }
      }
    }
  } finally {
    if (theme) await vscode.workspace.getConfiguration("workbench").update("colorTheme", theme, vscode.ConfigurationTarget.Global);
    await driver.setViewport(1440, 900); driver.close();
    await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
  }
}

export async function assertPlanPreviewCustomEditorFlow(
  api: TomcatExtensionApi,
): Promise<void> {
  const workspaceRoot = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  assert.ok(
    workspaceRoot,
    "expected a real workspace folder for the plan preview E2E",
  );

  // A live chat session must exist so "add selection to chat" can insert a chip.
  // The chip lands in whichever session `focusWebviewSurface()` reveals (the
  // sidebar's active session), so we don't pin assertions to this id.
  await api.__testing.focusWebview();
  await api.__testing.waitForWebviewReady();
  const sessionId = await createFreshWebviewSession(
    api,
    "plan-preview-selection-session",
  );

  const scratchDir = path.join(
    workspaceRoot,
    `tmp-plan-preview-${Date.now().toString(36)}`,
  );
  const planBasename = "e2e-preview.plan.md";
  const planPath = path.join(scratchDir, planBasename);
  const linkedFilePath = path.join(scratchDir, "fixtures", "preview-target.ts");
  const linkedDisplayPath = path
    .relative(workspaceRoot, linkedFilePath)
    .split(path.sep)
    .join("/");
  const planUri = vscode.Uri.file(planPath);
  const planId = `e2e-plan-${Date.now().toString(36)}`;
  const bodyFindToken = `PLAN_BODY_FIND_${planId}`;
  const todoFindToken = `PLAN_TODO_FIND_${planId}`;
  const sharedFindToken = `PLAN_SHARED_FIND_${planId}`;
  const crossNodeFindToken = `PLAN_CROSS_NODE_FIND_${planId}`;
  const noResultsFindToken = `PLAN_NO_RESULTS_${planId}`;
  const fillerParagraphs = Array.from(
    { length: 24 },
    (_, index) => `Scroll filler paragraph ${index + 1}.`,
  );
  const initialText = [
    "---",
    `plan_id: ${planId}`,
    "name: E2E Plan Preview",
    "overview: Verify the custom editor renders",
    "state: planning",
    "todos:",
    "- id: t1",
    "  content: First task",
    "  status: completed",
    "- id: t2",
    "  content: Second task",
    "  status: in_progress",
    "- id: t3",
    `  content: ${todoFindToken} ${sharedFindToken}`,
    "  status: pending",
    "---",
    "",
    "# E2E heading",
    "",
    `Body paragraph for the preview. ${bodyFindToken} ${sharedFindToken} with \`inline-code\`. Cross-node ${crossNodeFindToken.slice(0, 11)}**${crossNodeFindToken.slice(11)}** match.`,
    "",
    "- First markdown selection",
    "- Second markdown selection",
    "",
    `Open \`${linkedDisplayPath}:2\` before building.`,
    "",
    "```mermaid",
    "flowchart LR",
    "  a[Start] --> b[Finish]",
    "```",
    "",
    ...fillerParagraphs.flatMap((line) => [line, ""]),
  ].join("\n");

  const chipCount = (html: string): number =>
    (html.match(/data-testid="composer-reference-chip"/gu) ?? []).length;
  const captureStableChipCount = async (
    expectedChips: number,
    durationMs = 2_000,
  ): Promise<
    Awaited<ReturnType<TomcatExtensionApi["__testing"]["captureWebviewDom"]>>
  > => {
    const deadline = Date.now() + durationMs;
    let snapshot = await api.__testing.captureWebviewDom();
    do {
      snapshot = await api.__testing.captureWebviewDom();
      assert.equal(
        chipCount(snapshot.html),
        expectedChips,
        `expected exactly ${expectedChips} composer occurrences after the selection settles`,
      );
      await pause(100);
    } while (Date.now() < deadline);
    return snapshot;
  };

  try {
    await fs.mkdir(scratchDir, { recursive: true });
    await fs.mkdir(path.dirname(linkedFilePath), { recursive: true });
    await fs.writeFile(
      linkedFilePath,
      ["export function previewTarget() {", "  return 'ready';", "}"].join(
        "\n",
      ),
      "utf8",
    );
    await fs.writeFile(planPath, initialText, "utf8");

    await api.__testing.injectServeEvent({
      path: planPath,
      planId,
      sessionId,
      state: "planning",
      type: "plan.create",
    });
    await pause(400);
    await assert.rejects(
      () => api.__testing.capturePlanPreviewDom(planPath),
      /No plan preview panel is open/u,
      "expected plan.create alone to record the path but not open the preview before review completes",
    );
    await api.__testing.injectServeEvent({
      planId,
      sessionId,
      summary: "Tomcat plan review: looks good",
      type: "plan.review",
    });

    // Default is now hybrid (B): the slim in-body action strip is present.
    const preview = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) =>
        snapshot.bodyHasContent &&
        snapshot.toolbarStyle === "hybrid" &&
        snapshot.todoItemCount === 3,
    );
    assert.equal(
      preview.hasActionStrip,
      true,
      "expected the hybrid in-body action strip by default",
    );
    assert.equal(
      preview.stripOutsideContent,
      true,
      "expected the action strip to be a fixed header outside the scrolling content",
    );
    assert.ok(
      preview.stripInsetLeft !== null && preview.stripInsetLeft <= 2,
      `expected the action strip to span the full editor width (stripInsetLeft ~0), got ${String(preview.stripInsetLeft)}`,
    );
    assert.ok(
      preview.bodyInsetLeft !== null && preview.bodyInsetLeft >= 12,
      `expected the rendered body to keep left/right breathing room (bodyInsetLeft >= 12), got ${String(preview.bodyInsetLeft)}`,
    );
    assert.equal(
      preview.todoCountText,
      "3 To-dos",
      `expected a "3 To-dos" count header, got ${preview.todoCountText}`,
    );
    assert.equal(
      preview.bodyHasContent,
      true,
      "expected the rendered body to have content",
    );
    assert.ok(
      preview.baseFontSizePx !== null &&
        preview.bodyFontSizePx !== null &&
        Math.abs(preview.bodyFontSizePx - (preview.baseFontSizePx + 1)) <= 0.1,
      `expected Plan body font to equal VS Code base + 1px, base=${String(preview.baseFontSizePx)} body=${String(preview.bodyFontSizePx)}`,
    );
    assert.ok(
      preview.codeFontSizePx !== null &&
        preview.bodyFontSizePx !== null &&
        Math.abs(preview.codeFontSizePx - preview.bodyFontSizePx) <= 0.1,
      `expected inline code to keep the Plan reading size, body=${String(preview.bodyFontSizePx)} code=${String(preview.codeFontSizePx)}`,
    );
    assert.ok(
      preview.todoFontSizePx !== null &&
        preview.bodyFontSizePx !== null &&
        Math.abs(preview.todoFontSizePx - preview.bodyFontSizePx) <= 0.1,
      `expected todo copy to keep the Plan reading size, body=${String(preview.bodyFontSizePx)} todo=${String(preview.todoFontSizePx)}`,
    );

    // The custom webview Find exposes a deterministic "N of M" counter.
    // Drive it through the existing host → webview DOM test channel; Electron
    // cannot reliably inject the macOS Cmd+F accelerator with CDP.
    const instanceBeforeFind = preview.webviewInstanceId;
    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "setFindQuery",
      query: sharedFindToken,
    });
    let afterFind = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) =>
        snapshot.findVisible && snapshot.findCountText === "1 of 2",
    );
    assert.equal(
      afterFind.webviewInstanceId,
      instanceBeforeFind,
      "expected opening Find and matching body/todo text not to rebuild the Plan webview",
    );
    const firstFindScrollTop = afterFind.contentScrollTop;
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      await capturePlanFindVisual("plan-find-multi");
    }

    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "clickSelector",
      selector: '[data-testid="plan-find-next"]',
    });
    afterFind = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.findCountText === "2 of 2",
    );
    assert.equal(
      afterFind.webviewInstanceId,
      instanceBeforeFind,
      "expected navigating Find matches not to rebuild the Plan webview",
    );
    assert.ok(
      afterFind.contentScrollTop !== null &&
        firstFindScrollTop !== null &&
        afterFind.contentScrollTop > firstFindScrollTop + 100,
      `expected Next to centre the lower match, first=${String(firstFindScrollTop)} next=${String(afterFind.contentScrollTop)}`,
    );
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      await capturePlanFindVisual("plan-find-nav");
    }

    // Wrapping from the lower todo back to the first body result must also
    // recenter it. This previously left "1 of N" at the bottom while its
    // highlighted first result was off-screen.
    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "clickSelector",
      selector: '[data-testid="plan-find-next"]',
    });
    afterFind = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) =>
        snapshot.findCountText === "1 of 2" &&
        snapshot.contentScrollTop !== null &&
        firstFindScrollTop !== null &&
        snapshot.contentScrollTop <= firstFindScrollTop + 32,
    );
    assert.ok(
      afterFind.contentScrollTop !== null &&
        firstFindScrollTop !== null &&
        afterFind.contentScrollTop <= firstFindScrollTop + 32,
      `expected wrapping to the first match to restore its centred viewport, initial=${String(firstFindScrollTop)} wrapped=${String(afterFind.contentScrollTop)}`,
    );

    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "setFindQuery",
      query: crossNodeFindToken,
    });
    afterFind = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.findCountText === "1 of 1",
    );
    assert.equal(
      afterFind.webviewInstanceId,
      instanceBeforeFind,
      "expected a split inline Find match not to rebuild the Plan webview",
    );
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      await capturePlanFindVisual("plan-find-cross-node");
    }

    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "setFindQuery",
      query: noResultsFindToken,
    });
    afterFind = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.findCountText === "No results",
    );
    if (process.env.TOMCAT_E2E_SCREENSHOT === "1") {
      await capturePlanFindVisual("plan-find-no-results");
    }


    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "setFindQuery",
      query: bodyFindToken,
    });
    afterFind = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.findCountText === "1 of 1",
    );
    assert.equal(
      afterFind.webviewInstanceId,
      instanceBeforeFind,
      "expected a body-only Find match not to rebuild the Plan webview",
    );

    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "setFindQuery",
      query: todoFindToken,
    });
    afterFind = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.findCountText === "1 of 1",
    );
    assert.equal(
      afterFind.webviewInstanceId,
      instanceBeforeFind,
      "expected a todo-only Find match not to rebuild the Plan webview",
    );

    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "clickSelector",
      selector: '[data-testid="plan-find-close"]',
    });
    afterFind = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => !snapshot.findVisible,
    );
    assert.equal(
      afterFind.webviewInstanceId,
      instanceBeforeFind,
      "expected closing Find after a todo match not to rebuild the Plan webview",
    );

    // The screenshot acceptance only needs the four Find states above. Keep it
    // isolated from the unrelated, lazy Mermaid integration path, which can
    // transiently make the Extension Host unresponsive on macOS.
    if (process.env.TOMCAT_E2E_PLAN_FIND_CAPTURE_ONLY === "1") {
      return;
    }

    // The ```mermaid``` fence renders to an inline SVG diagram (lazy-loaded).
    const mermaid = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.mermaidSvgCount >= 1,
      20_000,
    );
    assert.ok(
      mermaid.mermaidSvgCount >= 1,
      `expected at least one rendered mermaid SVG, got ${mermaid.mermaidSvgCount}`,
    );
    assert.ok(
      mermaid.mermaidFontSizePx !== null &&
        mermaid.bodyFontSizePx !== null &&
        Math.abs(mermaid.mermaidFontSizePx - mermaid.bodyFontSizePx) <= 0.5,
      `expected Mermaid text to use the Plan reading size, body=${String(mermaid.bodyFontSizePx)} mermaid=${String(mermaid.mermaidFontSizePx)}`,
    );

    // The same +1px reading contract must survive VS Code's built-in light,
    // dark and high-contrast theme projections.
    const themeConfig = vscode.workspace.getConfiguration("workbench");
    const originalTheme =
      themeConfig.inspect<string>("colorTheme")?.globalValue;
    const themeCases = [
      { bodyClass: "vscode-light", name: "Default Light Modern" },
      { bodyClass: "vscode-dark", name: "Default Dark Modern" },
      { bodyClass: "vscode-high-contrast", name: "Default High Contrast" },
    ] as const;
    for (const themeCase of themeCases) {
      await themeConfig.update(
        "colorTheme",
        themeCase.name,
        vscode.ConfigurationTarget.Global,
      );
      const themed = await waitForPlanPreviewDom(
        api,
        planPath,
        (snapshot) => snapshot.themeClassName.includes(themeCase.bodyClass),
        20_000,
      );
      assert.ok(
        themed.baseFontSizePx !== null &&
          themed.bodyFontSizePx !== null &&
          Math.abs(themed.bodyFontSizePx - (themed.baseFontSizePx + 1)) <= 0.1,
        `expected ${themeCase.name} to preserve Plan base + 1px, base=${String(themed.baseFontSizePx)} body=${String(themed.bodyFontSizePx)}`,
      );
    }
    await themeConfig.update(
      "colorTheme",
      originalTheme,
      vscode.ConfigurationTarget.Global,
    );

    const inlinePathSnapshot = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.inlinePathCount >= 1,
      20_000,
    );
    assert.ok(
      inlinePathSnapshot.inlinePathCount >= 1,
      `expected at least one clickable inline path in the plan preview, got ${inlinePathSnapshot.inlinePathCount}`,
    );
    api.__testing.clearObservedFileOpens();
    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "clickSelector",
      selector: ".tc-inline-path",
    });
    await waitFor(
      () =>
        api.__testing
          .getObservedFileOpens()
          .some((entry) => entry.path === linkedFilePath && entry.line === 2),
      20_000,
      `expected the inline path click to call ide.showFile(${linkedFilePath}, 2)`,
    );
    const linkedEditor = await waitForActiveTextEditor(
      (editor) => editor?.document.uri.fsPath === linkedFilePath,
    );
    assert.equal(
      linkedEditor.document.uri.fsPath,
      linkedFilePath,
      `expected the inline path click to open ${linkedDisplayPath}`,
    );
    await api.__testing.openPlanPreview(planPath);
    await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.bodyHasContent,
    );

    // Native title-bar command → "Markdown" opens the plain native text editor
    // for the same file (no in-webview source view any more).
    await api.__testing.executeCommand("tomcat.plan.viewAsMarkdown");
    const nativeEditor = await waitForActiveTextEditor(
      (editor) => editor?.document.uri.fsPath === planPath,
    );
    assert.ok(
      nativeEditor.document.getText().includes("# E2E heading"),
      "expected 'Markdown' to open the raw plan file in the native text editor",
    );

    // A user can edit and save only in the native text editor. The preview then
    // renders that disk state without owning a source buffer itself.
    const manuallyEditedText = initialText.replace(
      "Body paragraph for the preview.",
      "User-saved native editor paragraph.",
    );
    const lastLine = nativeEditor.document.lineAt(
      nativeEditor.document.lineCount - 1,
    );
    const edit = new vscode.WorkspaceEdit();
    edit.replace(
      nativeEditor.document.uri,
      new vscode.Range(
        new vscode.Position(0, 0),
        new vscode.Position(
          nativeEditor.document.lineCount - 1,
          lastLine.text.length,
        ),
      ),
      manuallyEditedText,
    );
    const applied = await vscode.workspace.applyEdit(edit);
    assert.equal(applied, true, "expected the native editor change to apply");
    assert.equal(
      await nativeEditor.document.save(),
      true,
      "expected the native editor change to save",
    );

    // "Preview" from the native editor reopens the custom preview; verify that
    // it reads the user-saved disk state, then hot-update it via agent disk write
    // + serve event. The checklist must grow without jumping to the scroll top.
    await api.__testing.executeCommand("tomcat.plan.viewAsPreview");
    await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) =>
        snapshot.bodyHasContent &&
        snapshot.bodyText.includes("User-saved native editor paragraph."),
    );
    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "setContentScrollTop",
      scrollTop: 280,
    });
    const scrollBeforeHotUpdate = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => (snapshot.contentScrollTop ?? 0) >= 200,
    );

    const updatedText = manuallyEditedText.replace(
      "---\n\n# E2E heading",
      [
        "- id: t4",
        "  content: Fourth task",
        "  status: pending",
        "---",
        "",
        "# E2E heading",
      ].join("\n"),
    );
    await fs.writeFile(planPath, updatedText, "utf8");
    await api.__testing.injectServeEvent({
      path: planPath,
      planId,
      sessionId,
      state: "planning",
      type: "plan.update",
    });

    const refreshed = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) =>
        snapshot.refreshCounters.hostRefreshCalls >
        scrollBeforeHotUpdate.refreshCounters.hostRefreshCalls,
    );
    assert.ok(
      refreshed.refreshCounters.hostPostAttempts >
        scrollBeforeHotUpdate.refreshCounters.hostPostAttempts,
      `expected the host to attempt a state frame after refresh; before=${JSON.stringify(scrollBeforeHotUpdate.refreshCounters)} after=${JSON.stringify(refreshed.refreshCounters)}`,
    );
    assert.ok(
      refreshed.refreshCounters.hostPostDeliveries >
        scrollBeforeHotUpdate.refreshCounters.hostPostDeliveries,
      `expected the host to deliver a state frame after refresh; before=${JSON.stringify(scrollBeforeHotUpdate.refreshCounters)} after=${JSON.stringify(refreshed.refreshCounters)}`,
    );
    assert.ok(
      refreshed.refreshCounters.webviewStateFrames >
        scrollBeforeHotUpdate.refreshCounters.webviewStateFrames,
      `expected the visible webview to receive a state frame after refresh; before=${JSON.stringify(scrollBeforeHotUpdate.refreshCounters)} after=${JSON.stringify(refreshed.refreshCounters)}`,
    );

    // Expected 1-based source lines of the rendered blocks, derived from the
    // (post hot-update) document so the assertions can't drift.
    const updatedLines = updatedText.split("\n");
    const headingLine = updatedLines.indexOf("# E2E heading") + 1;
    const paragraphLine =
      updatedLines.findIndex(
        (line) =>
          line.includes("User-saved native editor paragraph.") &&
          line.includes(bodyFindToken),
      ) + 1;
    assert.ok(paragraphLine > 0, "expected the edited body paragraph in the plan source");
    const firstListLine =
      updatedLines.indexOf("- First markdown selection") + 1;
    const secondListLine =
      updatedLines.indexOf("- Second markdown selection") + 1;
    const headingChip = `${planBasename}:${headingLine}`;
    const paragraphChip = `${planBasename}:${paragraphLine}`;
    const firstListChip = `${planBasename}:${firstListLine}`;
    const secondListChip = `${planBasename}:${secondListLine}`;

    const hotUpdated = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.bodyHasContent && snapshot.todoItemCount === 4,
    );
    assert.equal(
      hotUpdated.todoCountText,
      "4 To-dos",
      `expected the count header to hot-update to "4 To-dos", got ${hotUpdated.todoCountText}`,
    );
    assert.ok(
      hotUpdated.contentScrollTop !== null &&
        scrollBeforeHotUpdate.contentScrollTop !== null &&
        Math.abs(
          hotUpdated.contentScrollTop - scrollBeforeHotUpdate.contentScrollTop,
        ) <= 32,
      `expected hot-update to preserve the reading position, before=${String(scrollBeforeHotUpdate.contentScrollTop)} after=${String(hotUpdated.contentScrollTop)}`,
    );
    assert.equal(
      await fs.readFile(planPath, "utf8"),
      updatedText,
      "expected the preview to leave agent-written disk content untouched",
    );
    const planTextDocuments = vscode.workspace.textDocuments.filter(
      (document) => document.uri.fsPath === planPath,
    );
    assert.ok(
      planTextDocuments.every((document) => !document.isDirty),
      "expected no dirty source text buffer after the readonly preview refresh",
    );
    await api.__testing.openPlanPreview(planPath);
    await api.__testing.executeCommand("workbench.action.files.save");
    assert.equal(
      await fs.readFile(planPath, "utf8"),
      updatedText,
      "expected Save from the readonly preview to leave disk content unchanged",
    );
    // `undo` must likewise be unable to alter a plan while its readonly preview
    // is active. This guards against the workbench custom-editor undo route
    // recreating a writable text buffer for the preview.
    await api.__testing.executeCommand("undo");
    assert.equal(
      await fs.readFile(planPath, "utf8"),
      updatedText,
      "expected Undo from the readonly preview to leave disk content unchanged",
    );

    // When the serve exposes ready models, selecting one on the hybrid strip
    // persists it to the global config.
    if (hotUpdated.buildModelOptions.length > 0) {
      const targetModel = hotUpdated.buildModelOptions[0];
      await api.__testing.dispatchPlanPreviewDomAction(planPath, {
        kind: "selectBuildModel",
        modelId: targetModel,
      });
      await waitForPlanPreviewDom(
        api,
        planPath,
        (snapshot) => snapshot.buildModelValue === targetModel,
      );
      await waitFor(
        () =>
          vscode.workspace
            .getConfiguration("tomcat")
            .get<string>("plan.buildModel", "") === targetModel,
        10_000,
        `expected tomcat.plan.buildModel to persist ${targetModel}`,
      );
      const persisted = vscode.workspace
        .getConfiguration("tomcat")
        .get<string>("plan.buildModel", "");
      assert.equal(
        persisted,
        targetModel,
        `expected tomcat.plan.buildModel to persist ${targetModel}, got ${persisted}`,
      );
      await vscode.workspace
        .getConfiguration("tomcat")
        .update("plan.buildModel", "", vscode.ConfigurationTarget.Global);
    }

    // Selection → chat, path 1: the right-click command captures the live
    // selection (heading) inside the focused plan editor. The chip must carry
    // the exact source line derived from the block's data-source-line attribute.
    await api.__testing.openPlanPreview(planPath);
    await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.bodyHasContent,
    );
    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "selectText",
      selector: ".tc-plan-preview__body h1",
    });
    await api.__testing.executeCommand(
      TOMCAT_PLAN_ADD_SELECTION_TO_CHAT_COMMAND,
    );
    const afterCommand = await waitForWebviewDomSnapshot(
      api,
      (snapshot) =>
        snapshot.html.includes(headingChip)
          ? snapshot
          : undefined,
      20_000,
    );
    assert.ok(
      afterCommand.html.includes(headingChip),
      `expected the right-click command to add a plan selection chip with source line (${headingChip})`,
    );

    // Selection → chat, path 2: the floating button on a different selection
    // (body paragraph) yields a second, distinct chip carrying its own line.
    await api.__testing.openPlanPreview(planPath);
    await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.bodyHasContent,
    );
    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "selectText",
      selector: ".tc-plan-preview__body p",
    });
    await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) => snapshot.selectionButtonVisible,
    );
    await api.__testing.dispatchPlanPreviewDomAction(planPath, {
      kind: "clickSelectionAdd",
    });
    const afterFloating = await waitForWebviewDomSnapshot(
      api,
      (snapshot) =>
        snapshot.html.includes(paragraphChip)
          ? snapshot
          : undefined,
      20_000,
    );
    assert.ok(
      afterFloating.html.includes(paragraphChip),
      `expected the floating button to add a plan selection chip with source line (${paragraphChip})`,
    );

    // Each user addition is a distinct occurrence, including the same list item twice.
    // Duplicate delivery of one occurrence must still settle at exactly one new chip.
    for (const index of [1, 2, 1] as const) {
      await api.__testing.openPlanPreview(planPath);
      await waitForPlanPreviewDom(
        api,
        planPath,
        (snapshot) => snapshot.bodyHasContent,
      );
      const chipsBeforeSelection = chipCount(
        (await api.__testing.captureWebviewDom()).html,
      );
      const expectedChip = index === 1 ? firstListChip : secondListChip;
      await api.__testing.dispatchPlanPreviewDomAction(planPath, {
        kind: "selectText",
        selector: `.tc-plan-preview__body ul > li:nth-child(${index})`,
      });
      await api.__testing.executeCommand(
        TOMCAT_PLAN_ADD_SELECTION_TO_CHAT_COMMAND,
      );
      const selectionSnapshot = await waitForWebviewDomSnapshot(
            api,
            (snapshot) =>
              chipCount(snapshot.html) >= chipsBeforeSelection + 1 &&
              snapshot.html.includes(expectedChip)
                ? snapshot
                : undefined,
            20_000,
          );
      assert.ok(
        selectionSnapshot.html.includes(expectedChip),
        `expected the Markdown list item chip to point to ${expectedChip}`,
      );
      await captureStableChipCount(chipsBeforeSelection + 1);
    }

    // A regression: switching to native hides the in-body strip.
    await vscode.workspace
      .getConfiguration("tomcat")
      .update("plan.toolbarStyle", "native", vscode.ConfigurationTarget.Global);
    const native = await waitForPlanPreviewDom(
      api,
      planPath,
      (snapshot) =>
        snapshot.toolbarStyle === "native" && !snapshot.hasActionStrip,
    );
    assert.equal(
      native.hasActionStrip,
      false,
      "expected no in-body action strip in native toolbar style",
    );
  } finally {
    await api.__testing.focusWebview().catch(() => undefined);
    await api.__testing.waitForWebviewReady().catch(() => undefined);
    await clearComposerDraft(api, sessionId).catch(() => undefined);
    await vscode.workspace
      .getConfiguration("tomcat")
      .update(
        "plan.toolbarStyle",
        undefined,
        vscode.ConfigurationTarget.Global,
      );
    await vscode.workspace
      .getConfiguration("tomcat")
      .update("plan.buildModel", "", vscode.ConfigurationTarget.Global);
    await fs
      .rm(scratchDir, { force: true, recursive: true })
      .catch(() => undefined);
  }
}
