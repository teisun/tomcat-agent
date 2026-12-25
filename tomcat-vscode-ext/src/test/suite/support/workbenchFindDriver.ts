import { fetch, WebSocket } from "undici";
import * as fs from "node:fs/promises";
import { basename } from "node:path";

const CDP_PORT_ENV = "TOMCAT_E2E_CDP_PORT";

type CdpTarget = {
  title?: string;
  type?: string;
  url?: string;
  webSocketDebuggerUrl?: string;
};

type CdpReply = {
  method?: string;
  params?: unknown;
  error?: { code: number; message: string };
  id?: number;
  result?: unknown;
};

type FindWidgetState = {
  hasMatch: boolean;
  open: boolean;
  text: string;
  value: string;
};

class CdpClient {
  readonly events: CdpReply[] = [];
  private nextId = 1;
  private readonly pending = new Map<
    number,
    { reject(error: Error): void; resolve(value: unknown): void }
  >();

  private constructor(private readonly socket: WebSocket) {
    socket.addEventListener("message", (event) => {
      if (typeof event.data !== "string") {
        return;
      }
      let reply: CdpReply;
      try {
        reply = JSON.parse(event.data) as CdpReply;
      } catch {
        return;
      }
      if (reply.id === undefined) {
        this.events.push(reply);
        return;
      }
      const waiter = this.pending.get(reply.id);
      if (!waiter) {
        return;
      }
      this.pending.delete(reply.id);
      if (reply.error) {
        waiter.reject(new Error(`CDP ${reply.error.code}: ${reply.error.message}`));
      } else {
        waiter.resolve(reply.result);
      }
    });
    socket.addEventListener("close", () => {
      for (const waiter of this.pending.values()) {
        waiter.reject(new Error("CDP websocket closed"));
      }
      this.pending.clear();
    });
  }

  static async connect(url: string): Promise<CdpClient> {
    const socket = new WebSocket(url);
    await new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(() => {
        socket.close();
        reject(new Error("Timed out opening CDP websocket"));
      }, 10_000);
      socket.addEventListener("open", () => {
        clearTimeout(timeout);
        resolve();
      }, { once: true });
      socket.addEventListener("error", () => {
        clearTimeout(timeout);
        reject(new Error("Failed to open CDP websocket"));
      }, { once: true });
    });
    return new CdpClient(socket);
  }

  async send(method: string, params: Record<string, unknown> = {}): Promise<unknown> {
    const id = this.nextId++;
    const result = new Promise<unknown>((resolve, reject) => {
      this.pending.set(id, { reject, resolve });
    });
    let timer: NodeJS.Timeout | undefined;
    try {
      this.socket.send(JSON.stringify({ id, method, params }));
      return await Promise.race([result, new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error(`CDP ${method} timed out`)), 10_000);
      })]);
    } finally {
      clearTimeout(timer);
      this.pending.delete(id);
    }
  }

  close(): void {
    this.socket.close();
  }
}

async function waitFor<T>(
  read: () => Promise<T>,
  accept: (value: T) => boolean,
  errorMessage: string,
  timeoutMs = 10_000,
): Promise<T> {
  const startedAt = Date.now();
  let lastValue: T | undefined;
  while (Date.now() - startedAt < timeoutMs) {
    lastValue = await read();
    if (accept(lastValue)) {
      return lastValue;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`${errorMessage}; lastValue=${JSON.stringify(lastValue)}`);
}

async function discoverWorkbenchTarget(port: number): Promise<CdpTarget> {
  const response = await fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(10_000) });
  if (!response.ok) {
    throw new Error(`CDP target discovery failed: HTTP ${response.status}`);
  }
  const targets = (await response.json()) as CdpTarget[];
  const pages = targets.filter(
    (target) => target.type === "page" && typeof target.webSocketDebuggerUrl === "string",
  );
  const selected =
    pages.find((target) => /Extension Development Host/iu.test(target.title ?? ""))
    ?? pages.find((target) => !/^devtools:/u.test(target.url ?? ""))
    ?? pages[0];
  if (!selected?.webSocketDebuggerUrl) {
    throw new Error(`No VS Code workbench CDP target found: ${JSON.stringify(targets)}`);
  }
  return selected;
}

function findWidgetExpression(): string {
  return `(() => {
    const visible = (element) => {
      const style = getComputedStyle(element);
      const rect = element.getBoundingClientRect();
      return style.display !== "none" && style.visibility !== "hidden" && rect.width > 0 && rect.height > 0;
    };
    const inputs = Array.from(document.querySelectorAll("input"));
    const input = inputs.find((candidate) => {
      if (!visible(candidate)) return false;
      const ownText = [candidate.getAttribute("aria-label"), candidate.getAttribute("placeholder"), candidate.title]
        .filter(Boolean).join(" ").toLowerCase();
      let parent = candidate;
      let classText = "";
      for (let index = 0; index < 7 && parent; index += 1, parent = parent.parentElement) {
        classText += " " + String(parent.className || "").toLowerCase();
      }
      return ownText.includes("find") || classText.includes("find-widget") || classText.includes("find-part");
    });
    if (!input) return { hasMatch: false, open: false, text: "", value: "" };
    let widget = input.parentElement || input;
    let parent = input.parentElement;
    for (let index = 0; index < 10 && parent; index += 1, parent = parent.parentElement) {
      const classText = String(parent.className || "").toLowerCase();
      if (
        classText.includes("find-widget")
        || classText.includes("simple-find-part")
        || classText.includes("webview-find")
      ) {
        widget = parent;
      }
    }
    const searchableText = [
      widget.textContent,
      ...Array.from(widget.querySelectorAll("[aria-label], [title]"), (element) =>
        [element.getAttribute("aria-label"), element.getAttribute("title")].filter(Boolean).join(" ")
      ),
    ].filter(Boolean).join(" ");
    const matchNavigation = Array.from(widget.querySelectorAll("button, [role=button], .action-item"))
      .filter((element) => /(?:previous|next) match/i.test(
        [element.getAttribute("aria-label"), element.getAttribute("title")].filter(Boolean).join(" ")
      ));
    const hasMatch = matchNavigation.some((element) =>
      !element.hasAttribute("disabled")
      && element.getAttribute("aria-disabled") !== "true"
      && !String(element.className || "").toLowerCase().includes("disabled")
    );
    return {
      hasMatch,
      open: true,
      text: String(searchableText).replace(/\\s+/g, " ").trim(),
      value: String(input.value || ""),
    };
  })()`;
}

/** Capture the test process's renderer, never whichever macOS window is frontmost. */
export async function captureWorkbenchArtifacts(targetPath: string): Promise<void> {
  const port = Number(process.env[CDP_PORT_ENV]);
  if (!Number.isInteger(port) || port <= 0) throw new Error(`${CDP_PORT_ENV} is required for visual evidence`);
  const workbench = await discoverWorkbenchTarget(port);
  const main = await CdpClient.connect(workbench.webSocketDebuggerUrl!);
  const structures: unknown[] = [];
  const reports: unknown[] = [];
  try {
    const response = await fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(10_000) });
    if (!response.ok) throw new Error(`CDP target discovery failed: ${response.status}`);
    const targets = await response.json() as CdpTarget[];
    for (const target of [workbench, ...targets.filter((t) => t.type === "iframe" && t.webSocketDebuggerUrl)]) {
      const client = target === workbench ? main : await CdpClient.connect(target.webSocketDebuggerUrl!);
      try {
        // Runtime.enable and Log.enable replay the renderer's buffered console/log
        // records. This is a capture-time report, not a claim of full-run tracing.
        await client.send("Runtime.enable");
        await client.send("Log.enable");
        if (target.type === "iframe") {
          type FrameTree = { frame: { id: string; url: string }; childFrames?: FrameTree[] };
          const { frameTree } = await client.send("Page.getFrameTree") as { frameTree: FrameTree };
          const frames = (node: FrameTree): FrameTree[] => [node, ...(node.childFrames ?? []).flatMap(frames)];
          // VS Code puts the actual app in a same-process inner frame; the outer
          // webview's AX tree alone contains only its wrapper and is insufficient.
          for (const frame of frames(frameTree)) {
            const tree = await client.send("Accessibility.getFullAXTree", { frameId: frame.frame.id });
            structures.push({ title: target.title, url: target.url, frameUrl: frame.frame.url, tree });
          }
        } else {
          const tree = await client.send("Accessibility.getFullAXTree");
          structures.push({ title: target.title, url: target.url, tree });
        }
        reports.push({ title: target.title, url: target.url, events: client.events.filter((event) =>
          /^(Runtime\.(consoleAPICalled|exceptionThrown)|Log\.entryAdded)$/.test(event.method ?? "")) });
      } finally { if (client !== main) client.close(); }
    }
    const shot = await main.send("Page.captureScreenshot", { format: "png", fromSurface: true }) as { data?: string };
    if (!shot.data) throw new Error("CDP did not return a PNG");
    await fs.writeFile(targetPath, shot.data, "base64");
    const stem = targetPath.replace(/\.png$/, "");
    await fs.writeFile(`${stem}.aria.txt`, JSON.stringify(structures, null, 2));
    await fs.writeFile(`${stem}.console.json`, JSON.stringify({ scope: "capture-time buffered renderer records", targets: reports }, null, 2));
  } finally { main.close(); }
}

export type SettingsDomEvidence = {
  title: string;
  url: string;
  viewport: { width: number; height: number };
  text: string;
  buttons: Array<{ name: string; testId: string | null; disabled: boolean; busy: string | null; x: number; y: number; width: number; height: number }>;
  feedback: Array<{ text: string; width: number; scrollWidth: number }>;
};

/** Only Settings' execution context (or its exact loaded asset directory) owns
 * these records. The chat provider's error list is deliberately not consulted. */
export function settingsConsoleReport(events: CdpReply[], contextId: number, assets: string[]) {
  const ownsAsset = (url?: string): boolean => Boolean(url && assets.some((asset) => url.startsWith(asset.slice(0, asset.lastIndexOf("/") + 1))));
  const selected = events.filter((event) => {
    const params = event.params as { executionContextId?: number; exceptionDetails?: { executionContextId?: number }; entry?: { url?: string } } | undefined;
    if (event.method === "Runtime.consoleAPICalled") return params?.executionContextId === contextId;
    if (event.method === "Runtime.exceptionThrown") return params?.exceptionDetails?.executionContextId === contextId;
    return event.method === "Log.entryAdded" && ownsAsset(params?.entry?.url);
  });
  const errors = selected.filter((event) => {
    const params = event.params as { type?: string; entry?: { level?: string } };
    return event.method === "Runtime.exceptionThrown" || params.type === "error" || params.entry?.level === "error";
  });
  return { events: selected, errors };
}

export function assertCleanSettingsConsole(report: ReturnType<typeof settingsConsoleReport>): void {
  if (report.errors.length) throw new Error(`Settings browser errors: ${JSON.stringify(report.errors)}`);
}

/** Read-only discovery may lose a document between Runtime.enable and this probe.
 * Never retry general evaluate(), which also executes user-visible mutations. */
export async function probeRenderedContext(
  client: { send(method: string, params: Record<string, unknown>): Promise<unknown> },
  contextId: number,
  rootSelector: string,
  visibleOnly = false,
): Promise<{ assets: string[] } | null> {
  try {
    const result = await client.send("Runtime.evaluate", {
      contextId, returnByValue: true,
      expression: `(() => { if (${visibleOnly} && document.visibilityState !== 'visible') return null; const assets = [...document.scripts].map(script => script.src).filter(Boolean); return document.querySelector(${JSON.stringify(rootSelector)}) && assets.length ? { assets } : null; })()`,
    }) as { result?: { value?: { assets: string[] } }; exceptionDetails?: unknown };
    return result.exceptionDetails ? null : result.result?.value ?? null;
  } catch (error) {
    if (error instanceof Error && (
      error.message === "CDP -32000: Cannot find context with specified id" ||
      error.message === "CDP -32000: Execution context was destroyed."
    )) return null;
    throw error;
  }
}

/** A real installed Settings frame, not a mocked state page or the chat frame. */
export class SettingsFrameDriver {
  private constructor(
    private readonly main: CdpClient,
    private readonly frame: CdpClient,
    private readonly contextId: number,
    private readonly frameId: string,
    private readonly target: CdpTarget,
    private readonly assets: string[],
  ) {}

  static async connectFromEnvironment(rootSelector = ".tc-settings-shell", options: { visibleOnly?: boolean } = {}): Promise<SettingsFrameDriver> {
    const port = Number(process.env[CDP_PORT_ENV]);
    if (!Number.isInteger(port) || port <= 0) throw new Error(`${CDP_PORT_ENV} is required`);
    const found = await waitFor(async () => {
      const workbench = await discoverWorkbenchTarget(port);
      const main = await CdpClient.connect(workbench.webSocketDebuggerUrl!);
      let retained = false;
      try {
        const response = await fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(10_000) });
        if (!response.ok) throw new Error(`CDP targets: HTTP ${response.status}`);
        const targets = await response.json() as CdpTarget[];
        for (const target of [workbench, ...targets.filter((entry) => entry.type === "iframe" && entry.webSocketDebuggerUrl)]) {
          const client = target === workbench ? main : await CdpClient.connect(target.webSocketDebuggerUrl!);
          let selected = false;
          try {
            await client.send("Runtime.enable");
            await client.send("Log.enable");
            const contexts = client.events.filter((event) => event.method === "Runtime.executionContextCreated").map((event) =>
              (event.params as { context: { id: number; auxData?: { frameId?: string; isDefault?: boolean } } }).context);
            for (const context of contexts) {
              if (!context.auxData?.isDefault || !context.auxData.frameId) continue;
              const rendered = await probeRenderedContext(client, context.id, rootSelector, options.visibleOnly);
              if (rendered) {
                retained = selected = true;
                return new SettingsFrameDriver(main, client, context.id, context.auxData.frameId, target, rendered.assets);
              }
            }
          } finally { if (!selected && client !== main) client.close(); }
        }
        return null;
      } finally { if (!retained) main.close(); }
    }, (value) => value !== null, `Rendered installed frame not found: ${rootSelector} (visibleOnly=${!!options.visibleOnly})`, 20_000);
    if (!found) throw new Error("Settings frame not found");
    return found;
  }

  async evaluate<T>(expression: string): Promise<T> {
    const result = await this.frame.send("Runtime.evaluate", { contextId: this.contextId, expression, awaitPromise: true, returnByValue: true }) as { exceptionDetails?: unknown; result?: { value?: T } };
    if (result.exceptionDetails) throw new Error(`Settings evaluation failed: ${JSON.stringify(result.exceptionDetails)}`);
    return result.result?.value as T;
  }

  snapshot(): Promise<SettingsDomEvidence> {
    return this.evaluate(`(() => ({ title: document.title, url: location.href,
      viewport: {width: innerWidth, height: innerHeight}, text: document.body.innerText,
      buttons: [...document.querySelectorAll('button')].map(button => { const r = button.getBoundingClientRect(); return {name: button.textContent.trim(), testId: button.getAttribute('data-testid'), disabled: button.disabled, busy: button.getAttribute('aria-busy'), x:r.x, y:r.y, width:r.width, height:r.height}; }),
      feedback: [...document.querySelectorAll('.tc-connector-feedback')].map(node => ({text: node.textContent, width: node.clientWidth, scrollWidth: node.scrollWidth}))
    }))()`);
  }

  waitForSnapshot(predicate: (snapshot: SettingsDomEvidence) => boolean, description: string): Promise<SettingsDomEvidence> {
    return waitFor(() => this.snapshot(), predicate, description, 15_000);
  }

  async setViewport(width: number, height: number): Promise<void> {
    await this.main.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
    // Electron can retain the old workbench grid after a device-metrics override.
    // Notify its normal layout listener; assertions still use the rendered iframe dimensions.
    await this.main.send("Runtime.evaluate", { expression: "window.dispatchEvent(new Event('resize'))" });
    // VS Code webview iframe layout update can lag significantly; wait and retry
    for (let attempt = 0; attempt < 5; attempt++) {
      await new Promise((resolve) => setTimeout(resolve, 500));
      const viewport = await this.snapshot().then(s => s.viewport).catch(() => ({ width: 0, height: 0 }));
      if (viewport.width > 0) return;
    }
    // Final wait if still not ready
    await new Promise((resolve) => setTimeout(resolve, 500));
  }

  async focusAndPress(testId: string, key: "Enter" | "Escape"): Promise<void> {
    const focused = await this.evaluate<boolean>(`(() => { const button = [...document.querySelectorAll('button')].find(node => node.dataset.testid === ${JSON.stringify(testId)}); if (!button || button.disabled) return false; button.focus(); return document.activeElement === button; })()`);
    if (!focused) throw new Error(`Cannot focus Settings button ${testId}`);
    const keyCode = key === "Enter" ? 13 : 27;
    // Enter's character event activates native buttons; keyDown without text
    // only delivers keydown and does not emulate a real Enter keypress.
    const text = key === "Enter" ? "\r" : undefined;
    await this.main.send("Input.dispatchKeyEvent", { type: "keyDown", key, code: key, text, unmodifiedText: text, windowsVirtualKeyCode: keyCode, nativeVirtualKeyCode: keyCode });
    await this.main.send("Input.dispatchKeyEvent", { type: "keyUp", key, code: key, windowsVirtualKeyCode: keyCode, nativeVirtualKeyCode: keyCode });
  }
  async hover(testId: string): Promise<void> {
    const point = await this.evaluate<{ x: number; y: number } | null>(`(() => {
      const button = [...document.querySelectorAll('button')].find(node => node.dataset.testid === ${JSON.stringify(testId)});
      if (!button) return null;
      const rect = button.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0 ? { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 } : null;
    })()`);
    if (!point) throw new Error(`Cannot hover Settings button ${testId}`);
    await this.frame.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: point.x, y: point.y });
  }


  async click(testId: string, index = 0, rowId?: string): Promise<void> {
    if (rowId !== undefined && !/^[\w-]+$/.test(rowId)) throw new Error('Invalid task row id');
    const selector = `${rowId ? `li[data-task-id="${rowId}"] ` : ''}[data-testid="${testId}"]`;
    const button = `document.querySelectorAll(${JSON.stringify(selector)})[${index}]`;
    const point = await waitFor(() => this.evaluate<{x:number;y:number} | null>(`(() => { const node = ${button}; if (!node || node.disabled) return null; node.scrollIntoView({block:'nearest',inline:'nearest'}); const r=node.getBoundingClientRect(); return r.width > 0 && r.height > 0 ? {x:r.x+r.width/2,y:r.y+r.height/2} : null; })()`), value => value !== null, `Rendered enabled button unavailable: ${testId}`, 15_000);
    if (!point) throw new Error(`Button unavailable: ${testId}`);
    await this.frame.send("Input.dispatchMouseEvent",{type:"mouseMoved",x:point.x,y:point.y});
    // Hover can reveal/reflow row actions; use their post-hover, hit-testable position.
    const target = await waitFor(() => this.evaluate<{x:number;y:number} | null>(`(() => { const node=${button}; if (!node || node.disabled) return null; const r=node.getBoundingClientRect(), x=r.x+r.width/2, y=r.y+r.height/2, hit=document.elementFromPoint(x,y); return r.width>0 && r.height>0 && (hit===node || node.contains(hit)) ? {x,y} : null; })()`), value => value !== null, `Button is covered or outside the viewport: ${testId}`, 15_000);
    if (!target) throw new Error(`Button not reachable: ${testId}`);
    await this.frame.send("Input.dispatchMouseEvent",{type:"mousePressed",x:target.x,y:target.y,button:"left",clickCount:1});
    await this.frame.send("Input.dispatchMouseEvent",{type:"mouseReleased",x:target.x,y:target.y,button:"left",clickCount:1});
  }

  async fill(selector: string, value: string): Promise<void> {
    const focused = await this.evaluate<boolean>(`(() => {
      const node = document.querySelector(${JSON.stringify(selector)});
      if (!node || node.disabled || node.readOnly) return false;
      node.focus();
      if (node instanceof HTMLInputElement || node instanceof HTMLTextAreaElement) node.select();
      else if (node.isContentEditable) { const range = document.createRange(); range.selectNodeContents(node); const selection = getSelection(); selection.removeAllRanges(); selection.addRange(range); }
      else return false;
      return document.activeElement === node;
    })()`);
    if (!focused) throw new Error(`Cannot fill rendered field ${selector}`);
    await this.frame.send("Input.insertText", { text: value });
  }

  async capture(targetPath: string): Promise<SettingsDomEvidence> {
    await this.main.send("Page.bringToFront");
    // Electron can throttle frame callbacks even after Page.bringToFront. Probe
    // layout synchronously; let the actual compositor screenshot verify painting.
    const dom = await waitFor(() => this.snapshot(),
      value => value.viewport.width > 0 && value.viewport.height > 0,
      `No rendered viewport for ${basename(targetPath)}`);
    const tree = await this.frame.send("Accessibility.getFullAXTree", { frameId: this.frameId });
    // Clip the workbench's compositor surface to this webview's visible owner.
    // Looking up its unique origin prevents accidentally screenshotting chat.
    const owner = await this.main.send("Runtime.evaluate", { returnByValue: true, expression: `(() => {
      const urls = ${JSON.stringify([this.target.url, dom.url].filter(Boolean))};
      const identity = url => { const parsed = new URL(url); return parsed.protocol + '//' + parsed.host; };
      const origins = urls.map(identity);
      const collect = root => [...root.querySelectorAll('iframe'), ...[...root.querySelectorAll('*')].filter(node => node.shadowRoot).flatMap(node => collect(node.shadowRoot))];
      const frame = collect(document).find(node => { const r = node.getBoundingClientRect(); return r.width > 0 && r.height > 0 && (urls.includes(node.src) || origins.includes(identity(node.src))); });
      if (!frame) return null; const r = frame.getBoundingClientRect(); return {x:r.x, y:r.y, width:r.width, height:r.height, scale:1};
    })()` }) as { result?: { value?: { x: number; y: number; width: number; height: number; scale: number } } };
    const clip = owner.result?.value;
    if (!clip || clip.width <= 0 || clip.height <= 0) throw new Error(`Cannot locate the visible Settings frame owner: ${dom.url}`);
    const shot = await this.main.send("Page.captureScreenshot", { format: "png", fromSurface: true, clip }) as { data?: string };
    if (!shot.data) throw new Error("Settings PNG was not returned");
    const report = settingsConsoleReport(this.frame.events, this.contextId, this.assets);
    const metadata = { target: this.target, frameId: this.frameId, executionContextId: this.contextId, assets: this.assets, clip };
    const stem = targetPath.replace(/\.png$/, "");
    await Promise.all([
      fs.writeFile(targetPath, shot.data, "base64"),
      fs.writeFile(`${stem}.aria.txt`, JSON.stringify({ metadata, dom, tree }, null, 2)),
      fs.writeFile(`${stem}.console.json`, JSON.stringify({ scope: "Settings context: buffered records plus events since attachment (not full-run monitoring)", metadata, ...report }, null, 2)),
    ]);
    assertCleanSettingsConsole(report);
    return dom;
  }

  close(): void { if (this.frame !== this.main) this.frame.close(); this.main.close(); }
}

export class WorkbenchFindDriver {
  private constructor(private readonly cdp: CdpClient) {}

  static async connectFromEnvironment(): Promise<WorkbenchFindDriver> {
    const rawPort = process.env[CDP_PORT_ENV];
    const port = Number(rawPort);
    if (!Number.isInteger(port) || port <= 0) {
      throw new Error(`${CDP_PORT_ENV} must contain the Dev Host CDP port`);
    }
    const target = await waitFor(
      async () => discoverWorkbenchTarget(port).catch(() => null),
      (candidate): candidate is CdpTarget => candidate !== null,
      "Timed out discovering the VS Code workbench CDP target",
      20_000,
    );
    if (!target?.webSocketDebuggerUrl) {
      throw new Error("Discovered VS Code workbench target has no websocket URL");
    }
    return new WorkbenchFindDriver(await CdpClient.connect(target.webSocketDebuggerUrl));
  }

  private async evaluate<T>(expression: string): Promise<T> {
    const raw = await this.cdp.send("Runtime.evaluate", {
      awaitPromise: true,
      expression,
      returnByValue: true,
    }) as { exceptionDetails?: unknown; result?: { value?: T } };
    if (raw.exceptionDetails) {
      throw new Error(`Workbench evaluation failed: ${JSON.stringify(raw.exceptionDetails)}`);
    }
    return raw.result?.value as T;
  }

  /** Interact only with the currently rendered workbench modal. Re-check its
   * identity in the same DOM turn as the click; never respond to a control frame. */
  async dialog(): Promise<{message:string;detail:string;buttons:string[]} | null> {
    return this.evaluate(`(() => {const box=[...document.querySelectorAll('.monaco-dialog-box')].find(e=>e.getBoundingClientRect().width>0);return box?{message:box.querySelector('.dialog-message-text')?.innerText??'',detail:box.querySelector('.dialog-message-detail')?.innerText??'',buttons:[...box.querySelectorAll('.dialog-buttons .monaco-button')].map(e=>e.innerText.trim())}:null;})()`);
  }

  async clickDialog(message:string,detail:string,label:string):Promise<void>{
    const clicked=await this.evaluate<boolean>(`(() => {const box=[...document.querySelectorAll('.monaco-dialog-box')].find(e=>e.getBoundingClientRect().width>0);if(!box || box.querySelector('.dialog-message-text')?.innerText!==${JSON.stringify(message)} || box.querySelector('.dialog-message-detail')?.innerText!==${JSON.stringify(detail)})return false;const buttons=[...box.querySelectorAll('.dialog-buttons .monaco-button')].filter(e=>e.innerText.trim()===${JSON.stringify(label)}&&e.getBoundingClientRect().width>0&&!e.classList.contains('disabled'));if(buttons.length!==1)return false;buttons[0].click();return true;})()`);
    if(!clicked)throw Error('Workbench dialog changed; no action taken');
  }

  private async readFindWidget(): Promise<FindWidgetState> {
    return this.evaluate<FindWidgetState>(findWidgetExpression());
  }

  private async dispatchKey(
    type: "keyDown" | "keyUp" | "rawKeyDown",
    key: string,
    code: string,
    modifiers = 0,
  ): Promise<void> {
    await this.cdp.send("Input.dispatchKeyEvent", { code, key, modifiers, type });
  }

  async findUniqueText(query: string): Promise<FindWidgetState> {
    const accelerator = process.platform === "darwin" ? 4 : 2;
    const current = await this.readFindWidget();
    if (!current.open) {
      await this.dispatchKey("rawKeyDown", "f", "KeyF", accelerator);
      await this.dispatchKey("keyUp", "f", "KeyF", accelerator);
    }
    await waitFor(
      () => this.readFindWidget(),
      (state) => state.open,
      "Platform Find shortcut did not open VS Code's native Find Widget",
    );

    await this.dispatchKey("rawKeyDown", "a", "KeyA", accelerator);
    await this.dispatchKey("keyUp", "a", "KeyA", accelerator);
    await this.cdp.send("Input.insertText", { text: query });

    return waitFor(
      () => this.readFindWidget(),
      (state) => state.open && state.value === query && state.hasMatch,
      `Native Find Widget did not report the unique match for ${query}`,
    );
  }

  async closeFind(): Promise<void> {
    await this.cdp.send("Input.dispatchKeyEvent", {
      code: "Escape",
      key: "Escape",
      nativeVirtualKeyCode: 27,
      type: "keyDown",
      windowsVirtualKeyCode: 27,
    });
    await this.cdp.send("Input.dispatchKeyEvent", {
      code: "Escape",
      key: "Escape",
      nativeVirtualKeyCode: 27,
      type: "keyUp",
      windowsVirtualKeyCode: 27,
    });
    await waitFor(
      () => this.readFindWidget(),
      (state) => !state.open,
      "Escape did not close VS Code's native Find Widget",
    );
  }

  /** Use VS Code's custom context menu in the disposable test profile. */
  async addFileMenu(surface: "tab" | "editor", expected: boolean, screenshot?: string): Promise<void> {
    const selector = surface === "tab" ? ".tabs-container .tab.active" : ".editor-instance .monaco-editor .view-lines";
    const point = await waitFor(() => this.evaluate<{x: number; y: number} | null>(`(() => {
      const node = [...document.querySelectorAll(${JSON.stringify(selector)})].find(n => n.getBoundingClientRect().width);
      if (!node) return null;
      const r = node.getBoundingClientRect();
      return { x: r.left + Math.min(45, r.width / 2), y: r.top + Math.min(10, r.height / 2) };
    })()`), Boolean, `No ${surface} to right-click`);
    if (!point) throw new Error(`Missing ${surface}`);
    await this.cdp.send("Input.dispatchMouseEvent", { type: "mouseMoved", ...point });
    if (surface === "editor") {
      for (const type of ["mousePressed", "mouseReleased"]) {
        await this.cdp.send("Input.dispatchMouseEvent", { type, ...point, button: "left", clickCount: 1 });
      }
      await waitFor(() => this.evaluate<boolean>(`!!document.activeElement?.closest('.monaco-editor')`), Boolean, "Editor did not take focus");
    }
    for (const type of ["mousePressed", "mouseReleased"]) {
      await this.cdp.send("Input.dispatchMouseEvent", { type, ...point, button: "right", clickCount: 1 });
    }
    // Monaco can host its context menu inside a shadow root. The accessibility
    // tree exposes both that menu and the workbench tab menu by their real labels.
    const readMenu = async () => {
      type Node = { role?: { value: string }; name?: { value: string }; backendDOMNodeId?: number };
      const { nodes } = await this.cdp.send("Accessibility.getFullAXTree") as { nodes: Node[] };
      return nodes.filter(node => node.role?.value === "menuitem");
    };
    const items = await waitFor(readMenu, nodes => nodes.length > 0, `No visible context menu on ${surface}`);
    const item = items.find(node => node.name?.value === "Add File to Tomcat Chat");
    if (!!item !== expected) throw new Error(`Unexpected ${surface} menu: ${items.map(node => node.name?.value).join(', ')}`);
    if (screenshot) await captureWorkbenchArtifacts(screenshot);
    if (!item) {
      await this.closeFind();
      await waitFor(readMenu, nodes => nodes.length === 0, "Context menu stayed open");
      return;
    }
    const { model } = await this.cdp.send("DOM.getBoxModel", { backendNodeId: item.backendDOMNodeId }) as { model: { border: number[] } };
    const [left, top, , , right, bottom] = model.border;
    const target = { x: (left + right) / 2, y: (top + bottom) / 2 };
    for (const type of ["mousePressed", "mouseReleased"]) {
      await this.cdp.send("Input.dispatchMouseEvent", { type, ...target, button: "left", clickCount: 1 });
    }
  }

  async waitForVisibleText(text: string): Promise<void> {
    await waitFor(
      () => this.evaluate<boolean>(`document.body.innerText.includes(${JSON.stringify(text)})`),
      (found) => found,
      `Test window did not display ${text}`,
    );
  }

  async clickAuxiliaryTitleBlank(): Promise<{ x: number; y: number; tag: string; className: string }> {
    const point = await this.evaluate<{ x: number; y: number; tag: string; className: string }>(`(() => {
      const title = document.querySelector('.part.auxiliarybar > .composite.title');
      if (!title || !title.textContent.includes('TOMCAT')) throw new Error('Tomcat auxiliary title is not visible');
      const rect = title.getBoundingClientRect();
      if (!rect.width || !rect.height) throw new Error('Auxiliary title has no visible bounds');
      const y = rect.y + rect.height / 2;
      for (const fraction of [0.5, 0.65, 0.8, 0.35]) {
        const x = rect.x + rect.width * fraction;
        const hit = document.elementFromPoint(x, y);
        if (hit && title.contains(hit) && !hit.closest('button, a, [role="tab"], [role="button"], .action-item')
          && (hit === title || hit.matches('.composite-bar-container, .composite-bar, .monaco-action-bar, .actions-container, .title-actions'))) {
          return { x, y, tag: hit.tagName, className: hit.className };
        }
      }
      throw new Error('No hit-testable title blank: ' + title.outerHTML);
    })()`);
    await this.cdp.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: point.x, y: point.y });
    await this.cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", x: point.x, y: point.y, button: "left", clickCount: 1 });
    await this.cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: point.x, y: point.y, button: "left", clickCount: 1 });
    return point;
  }

  /** Choose the locked local branch in the visible native Git checkout picker. */
  async chooseTrialDetour(checkBeforeClick: () => void): Promise<void> {
    const point = await waitFor(() => this.evaluate<{x:number;y:number} | null>(`(() => {
      const rows = [...document.querySelectorAll('.quick-input-widget .quick-input-list .monaco-list-row')].filter(row => {
        const label = row.querySelector('.label-name');
        return label?.textContent.trim() === 'trial/t4-detour' && row.getBoundingClientRect().width > 0;
      });
      if (rows.length !== 1) return null;
      const row=rows[0], r=row.getBoundingClientRect(), x=r.x+r.width/2, y=r.y+r.height/2;
      return row.contains(document.elementFromPoint(x,y)) ? {x,y} : null;
    })()`), p=>p!==null, 'Unique visible trial/t4-detour Git branch');
    if(!point) throw Error('Detour branch is not selectable');
    checkBeforeClick();
    await this.cdp.send('Input.dispatchMouseEvent',{type:'mousePressed',...point,button:'left',clickCount:1});
    await this.cdp.send('Input.dispatchMouseEvent',{type:'mouseReleased',...point,button:'left',clickCount:1});
  }

  async clickVisibleButton(label: string): Promise<void> {
    await waitFor(
      () => this.evaluate<boolean>(`(() => {
        const matches = [...document.querySelectorAll('button, [role="button"], a.monaco-button')].filter(element => {
          const rect = element.getBoundingClientRect();
          return element.textContent.trim() === ${JSON.stringify(label)} && rect.width > 0 && rect.height > 0
            && getComputedStyle(element).visibility !== 'hidden';
        });
        const button = matches.at(-1);
        if (!button) return false;
        button.click();
        return true;
      })()`),
      (clicked) => clicked,
      `Test window did not expose button ${label}`,
    );
  }

  async setViewport(width: number, height: number): Promise<void> {
    await this.cdp.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
    await new Promise((resolve) => setTimeout(resolve, 500));
  }

  async waitForMultiDiffEntries(count: number): Promise<string[]> {
    return waitFor(
      () => this.evaluate<string[]>(`(() => {
        const editor = [...document.querySelectorAll('.multiDiffEditor')].find(node => node.getBoundingClientRect().height > 0);
        if (!editor) return [];
        return [...editor.querySelectorAll('.multiDiffEntry')].filter(node => node.getBoundingClientRect().height > 0)
          .map(node => node.querySelector('.header')?.textContent || '');
      })()`),
      (labels) => labels.length === count,
      `Expected ${count} native diff entries`,
    );
  }

  async tryTypingInMultiDiff(side: "original" | "modified", text: string): Promise<void> {
    const point = await this.evaluate<{ x: number; y: number } | null>(`(() => {
      const editor = [...document.querySelectorAll('.multiDiffEditor')].find(node => node.getBoundingClientRect().height > 0);
      const lines = editor?.querySelector('.multiDiffEntry .editor.${side} .view-lines');
      if (!lines) return null;
      const rect = lines.getBoundingClientRect();
      return { x: rect.x + 30, y: rect.y + 10 };
    })()`);
    if (!point) throw new Error(`Native diff has no ${side} text editor`);
    await this.cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...point, button: "left", clickCount: 1 });
    await this.cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...point, button: "left", clickCount: 1 });
    const focused = await this.evaluate<boolean>(`!!document.activeElement?.closest('.multiDiffEntry .editor.${side}')`);
    if (!focused) throw new Error(`Native diff ${side} text editor did not receive focus`);
    await this.cdp.send("Input.insertText", { text });
  }

  async bringToFront(): Promise<void> {
    await this.cdp.send("Page.bringToFront");
  }

  async captureScreenshot(): Promise<string> {
    const result = await this.cdp.send("Page.captureScreenshot", {
      format: "png",
      fromSurface: true,
    }) as { data?: unknown };
    if (typeof result.data !== "string" || result.data.length === 0) {
      throw new Error("CDP did not return a PNG screenshot");
    }
    return result.data;
  }

  close(): void {
    this.cdp.close();
  }
}
