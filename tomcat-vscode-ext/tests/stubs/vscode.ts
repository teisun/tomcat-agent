import type { Tab, TabChangeEvent, TabGroup } from "vscode";

export const env = { language: "en", sessionId: "test-window-session" };
export enum ExtensionMode { Production = 1, Development = 2, Test = 3 }

type CommandHandler = (...args: any[]) => any;
type Provider = { provideTextDocumentContent(uri: Uri): string };
type FileEntry = { text: string; type: number };

const commandHandlers = new Map<string, CommandHandler>();
const contentProviders = new Map<string, Provider>();
const files = new Map<string, FileEntry>();
const configuration = new Map<string, unknown>();
const configurationListeners = new Set<
  (event: { affectsConfiguration(section: string): boolean }) => void
>();
const textDocumentChangeListeners = new Set<(event: { document: TextDocument }) => void>();
const textDocumentSaveListeners = new Set<(document: TextDocument) => void>();
const fileWatchers = new Set<{
  changeListeners: Set<(uri: Uri) => void>;
  createListeners: Set<(uri: Uri) => void>;
  deleteListeners: Set<(uri: Uri) => void>;
  glob: string | RelativePattern;
}>();
const textDocuments: TextDocument[] = [];

let quickPickHandler: ((items: QuickPickItem[]) => any) | undefined;
let inputBoxHandler: ((options: InputBoxOptions) => any) | undefined;
type MessageChoice = string | { title: string; isCloseAffordance?: boolean };
let errorMessageHandler: ((message: string, items: string[]) => any) | undefined;
let infoMessageHandler: ((message: string, items: MessageChoice[]) => any) | undefined;
let warningMessageHandler:
  | ((message: string, items: MessageChoice[], options?: MessageOptionsLike) => any)
  | undefined;

/** Subset of `vscode.MessageOptions` the extension actually uses. */
export interface MessageOptionsLike {
  detail?: string;
  modal?: boolean;
}
let openDialogHandler: ((options: unknown) => Uri[] | Promise<Uri[] | undefined> | undefined) | undefined;
let lastDiffCommand:
  | {
      original: Uri;
      modified: Uri;
      options?: unknown;
      title?: string;
    }
  | undefined;
let lastChangesCommand:
  | {
      title: string;
      changes: [Uri, Uri, Uri][];
    }
  | undefined;
let lastRevealRange:
  | {
      range: Range;
      revealType?: number;
    }
  | undefined;

export class Disposable {
  constructor(private readonly callback: () => void = () => undefined) {}

  dispose(): void {
    this.callback();
  }
}

function escapeRegex(value: string): string {
  return value.replace(/[|\\{}()[\]^$+?.]/g, "\\$&");
}

function normalizePath(value: string): string {
  return value.replace(/\\/g, "/");
}

function globToRegExp(glob: string): RegExp {
  const normalized = normalizePath(glob);
  let result = "^";
  for (let index = 0; index < normalized.length; index += 1) {
    const char = normalized[index];
    const next = normalized[index + 1];
    const nextNext = normalized[index + 2];
    if (char === "*" && next === "*" && nextNext === "/") {
      result += "(?:.*/)?";
      index += 2;
      continue;
    }
    if (char === "*" && next === "*") {
      result += ".*";
      index += 1;
      continue;
    }
    if (char === "*") {
      result += "[^/]*";
      continue;
    }
    if (char === "?") {
      result += ".";
      continue;
    }
    result += escapeRegex(char);
  }
  result += "$";
  return new RegExp(result);
}

function matchesAnyGlob(candidatePath: string, globs: readonly string[]): boolean {
  return globs.some((glob) => globToRegExp(glob).test(candidatePath));
}

function collectWorkspaceExcludeGlobs(): string[] {
  const result: string[] = [];
  for (const key of ["files.exclude", "search.exclude"]) {
    const raw = configuration.get(key);
    if (!raw || typeof raw !== "object") {
      continue;
    }
    for (const [pattern, enabled] of Object.entries(raw as Record<string, unknown>)) {
      if (enabled === true) {
        result.push(pattern);
      }
    }
  }
  return result;
}

function isInWorkspace(uri: Uri): boolean {
  const normalized = normalizePath(uri.fsPath);
  return workspace.workspaceFolders.some((folder) => {
    const root = normalizePath(folder.uri.fsPath);
    return normalized === root || normalized.startsWith(`${root}/`);
  });
}

function matchesWatcherGlob(
  glob: string | RelativePattern,
  candidateUri: Uri,
): boolean {
  if (typeof glob === "string") {
    return globToRegExp(glob).test(normalizePath(candidateUri.fsPath));
  }

  const basePath = normalizePath(
    typeof glob.base === "string" ? glob.base : glob.base.fsPath,
  ).replace(/\/+$/u, "");
  const candidatePath = normalizePath(candidateUri.fsPath);
  if (candidatePath === basePath) {
    return globToRegExp(glob.pattern).test(
      candidatePath.slice(candidatePath.lastIndexOf("/") + 1),
    );
  }
  if (!candidatePath.startsWith(`${basePath}/`)) {
    return false;
  }
  return globToRegExp(glob.pattern).test(
    candidatePath.slice(basePath.length + 1),
  );
}

function notifyWatchers(kind: "change" | "create" | "delete", uri: Uri): void {
  for (const watcher of fileWatchers) {
    if (!matchesWatcherGlob(watcher.glob, uri)) {
      continue;
    }
    const listeners =
      kind === "change"
        ? watcher.changeListeners
        : kind === "create"
          ? watcher.createListeners
          : watcher.deleteListeners;
    for (const listener of listeners) {
      listener(uri);
    }
  }
}

export class EventEmitter<T = void> {
  private readonly listeners = new Set<(value: T) => void>();

  readonly event = (listener: (value: T) => void): Disposable => {
    this.listeners.add(listener);
    return new Disposable(() => {
      this.listeners.delete(listener);
    });
  };

  fire(value: T): void {
    for (const listener of this.listeners) {
      listener(value);
    }
  }

  dispose(): void {
    this.listeners.clear();
  }
}

export interface CancellationToken {
  isCancellationRequested: boolean;
  onCancellationRequested(listener: () => void): Disposable;
}

export class CancellationTokenSource {
  private cancelled = false;
  private readonly listeners = new Set<() => void>();

  get token(): CancellationToken {
    return {
      isCancellationRequested: this.cancelled,
      onCancellationRequested: (listener: () => void): Disposable => {
        if (this.cancelled) {
          listener();
          return new Disposable();
        }
        this.listeners.add(listener);
        return new Disposable(() => {
          this.listeners.delete(listener);
        });
      },
    };
  }

  cancel(): void {
    if (this.cancelled) {
      return;
    }
    this.cancelled = true;
    for (const listener of this.listeners) {
      listener();
    }
    this.listeners.clear();
  }

  dispose(): void {
    this.cancel();
  }
}

export class FileSystemError extends Error {}

export class Position {
  constructor(
    public readonly line: number,
    public readonly character: number,
  ) {}
}

export class Range {
  public readonly start: Position;
  public readonly end: Position;

  constructor(
    startLine: number | Position,
    startCharacter: number | Position,
    endLine?: number,
    endCharacter?: number,
  ) {
    if (startLine instanceof Position && startCharacter instanceof Position) {
      this.start = startLine;
      this.end = startCharacter;
      return;
    }

    this.start = new Position(startLine as number, startCharacter as number);
    this.end = new Position(endLine ?? 0, endCharacter ?? 0);
  }
}

export class Selection extends Range {}

export class ThemeIcon {
  constructor(public readonly id: string) {}
}

export class CodeLens {
  constructor(
    public readonly range: Range,
    public readonly command?: { command: string; title: string },
  ) {}
}

export class Uri {
  constructor(
    public readonly scheme: string,
    public readonly authority: string,
    public readonly path: string,
    public readonly query: string = "",
  ) {}

  static file(filePath: string): Uri {
    return new Uri("file", "", filePath, "");
  }

  static from(parts: {
    authority?: string;
    path?: string;
    query?: string;
    scheme: string;
  }): Uri {
    return new Uri(
      parts.scheme,
      (parts.authority ?? "").toLowerCase(),
      parts.path ?? "",
      parts.query ?? "",
    );
  }

  static parse(value: string): Uri {
    const match = value.match(/^([^:]+):(?:\/\/([^/]*))?([^?]*)(?:\?(.*))?$/);
    if (!match) {
      return new Uri("file", "", value, "");
    }
    return new Uri(match[1], (match[2] ?? "").toLowerCase(), match[3] ?? "", match[4] ?? "");
  }

  static joinPath(base: Uri, ...pathSegments: string[]): Uri {
    const joined = [
      base.path.replace(/\/+$/u, ""),
      ...pathSegments.map((segment) => segment.replace(/^\/+|\/+$/gu, "")),
    ]
      .filter((segment) => segment.length > 0)
      .join("/");
    return new Uri(base.scheme, base.authority, joined.startsWith("/") ? joined : `/${joined}`, base.query);
  }

  with(change: {
    authority?: string;
    path?: string;
    query?: string;
    scheme?: string;
  }): Uri {
    return new Uri(
      change.scheme ?? this.scheme,
      change.authority ?? this.authority,
      change.path ?? this.path,
      change.query ?? this.query,
    );
  }

  get fsPath(): string {
    return this.path;
  }

  toString(): string {
    const authority = this.authority ? `//${this.authority}` : "";
    const query = this.query ? `?${this.query}` : "";
    return `${this.scheme}:${authority}${this.path}${query}`;
  }
}

export class TabInputCustom {
  constructor(public readonly uri: Uri, public readonly viewType: string) {}
}

export class TabInputWebview {
  constructor(public readonly viewType: string) {}
}

export class RelativePattern {
  constructor(
    public readonly base: Uri | string,
    public readonly pattern: string,
  ) {}
}

export const FileType = {
  File: 1,
  Directory: 2,
} as const;

export const ConfigurationTarget = {
  Global: 1,
  Workspace: 2,
  WorkspaceFolder: 3,
} as const;

export const TextEditorRevealType = {
  Default: 0,
  InCenter: 1,
  InCenterIfOutsideViewport: 2,
  AtTop: 3,
} as const;

export class WorkspaceEdit {
  readonly entries: Array<
    | { type: "replace"; uri: Uri; range: Range; text: string }
    | { type: "insert"; uri: Uri; position: Position; text: string }
    | { type: "createFile"; uri: Uri }
  > = [];

  replace(uri: Uri, range: Range, text: string): void {
    this.entries.push({ type: "replace", uri, range, text });
  }

  insert(uri: Uri, position: Position, text: string): void {
    this.entries.push({ type: "insert", uri, position, text });
  }

  createFile(uri: Uri, _options?: { ignoreIfExists?: boolean; overwrite?: boolean }): void {
    this.entries.push({ type: "createFile", uri });
  }
}

export interface QuickPickItem {
  description?: string;
  label: string;
}

export interface InputBoxOptions {
  ignoreFocusOut?: boolean;
  prompt?: string;
  title?: string;
}

class TextDocument {
  constructor(
    public readonly uri: Uri,
    private text: string,
  ) {}

  getText(): string {
    return this.text;
  }

  setText(text: string): void {
    this.text = text;
    files.set(this.uri.toString(), { text, type: FileType.File });
  }

  get lineCount(): number {
    return this.text.split("\n").length;
  }

  lineAt(line: number): { text: string } {
    return { text: this.text.split("\n")[line] ?? "" };
  }

  get isDirty(): boolean {
    return false;
  }

  async save(): Promise<boolean> {
    files.set(this.uri.toString(), { text: this.text, type: FileType.File });
    for (const listener of textDocumentSaveListeners) {
      listener(this);
    }
    return true;
  }
}

export class ChatRequestTurn {
  constructor(public readonly prompt: string) {}
}

export class ChatResponseTurn {
  constructor(
    public readonly participant: string,
    public readonly result: { metadata?: Record<string, unknown> },
  ) {}
}

export const commands = {
  async executeCommand<T>(command: string, ...args: any[]): Promise<T> {
    if (command === "vscode.diff") {
      lastDiffCommand = {
        modified: args[1] as Uri,
        options: args[3],
        original: args[0] as Uri,
        title: args[2] as string,
      };
      return undefined as T;
    }
    if (command === "vscode.changes") {
      lastChangesCommand = {
        title: args[0] as string,
        changes: args[1] as [Uri, Uri, Uri][],
      };
      return undefined as T;
    }

    const handler = commandHandlers.get(command);
    if (!handler) {
      return undefined as T;
    }

    return handler(...args) as T;
  },
  registerCommand(command: string, handler: CommandHandler): Disposable {
    commandHandlers.set(command, handler);
    return new Disposable(() => {
      commandHandlers.delete(command);
    });
  },
};

export const workspace = {
  asRelativePath(resource: string | Uri, includeWorkspaceFolder?: boolean): string {
    const raw = typeof resource === "string" ? resource : resource.fsPath;
    const normalized = normalizePath(raw);
    const containing = workspace.workspaceFolders
      .map((folder) => ({ folder, root: normalizePath(folder.uri.fsPath).replace(/\/+$/u, "") }))
      .filter(({ root }) => normalized.startsWith(`${root}/`))
      .sort((a, b) => b.root.length - a.root.length)[0];
    if (!containing) {
      return raw;
    }
    const { folder, root } = containing;
    const relative = normalized.slice(root.length + 1);
    const includeRoot = includeWorkspaceFolder ?? workspace.workspaceFolders.length > 1;
    const name = folder.name ?? root.split("/").at(-1);
    return includeRoot && name ? `${name}/${relative}` : relative;
  },
  fs: {
    async readFile(uri: Uri): Promise<Uint8Array> {
      const entry = files.get(uri.toString());
      if (!entry) {
        throw Object.assign(new FileSystemError(`File not found: ${uri.toString()}`), { code: "FileNotFound" });
      }
      return Buffer.from(entry.text, "utf8");
    },
    async stat(uri: Uri): Promise<{ size: number; type: number }> {
      const entry = files.get(uri.toString());
      if (!entry) {
        throw Object.assign(new FileSystemError(`File not found: ${uri.toString()}`), { code: "FileNotFound" });
      }
      return { size: entry.text.length, type: entry.type };
    },
    async createDirectory(uri: Uri): Promise<void> {
      files.set(uri.toString(), { text: "", type: FileType.Directory });
    },
    async writeFile(uri: Uri, content: Uint8Array): Promise<void> {
      files.set(uri.toString(), {
        text: Buffer.from(content).toString("utf8"),
        type: FileType.File,
      });
    },
    async delete(uri: Uri): Promise<void> {
      if (!files.delete(uri.toString())) {
        throw Object.assign(new FileSystemError(`File not found: ${uri.toString()}`), { code: "FileNotFound" });
      }
    },
    async rename(
      source: Uri,
      target: Uri,
      options?: { overwrite?: boolean },
    ): Promise<void> {
      const entry = files.get(source.toString());
      if (!entry) {
        throw Object.assign(new FileSystemError(`File not found: ${source.toString()}`), { code: "FileNotFound" });
      }
      if (files.has(target.toString()) && options?.overwrite !== true) {
        throw Object.assign(new FileSystemError(`File exists: ${target.toString()}`), { code: "FileExists" });
      }
      files.delete(source.toString());
      files.set(target.toString(), entry);
    },
    async copy(source: Uri, target: Uri, options?: { overwrite?: boolean }): Promise<void> {
      const entry = files.get(source.toString());
      if (!entry) {
        throw Object.assign(new FileSystemError(`File not found: ${source.toString()}`), { code: "FileNotFound" });
      }
      if (files.has(target.toString()) && options?.overwrite !== true) {
        throw Object.assign(new FileSystemError(`File exists: ${target.toString()}`), { code: "FileExists" });
      }
      files.set(target.toString(), { ...entry });
    },
  },
  async applyEdit(edit: WorkspaceEdit): Promise<boolean> {
    for (const entry of edit.entries) {
      if (entry.type === "createFile") {
        files.set(entry.uri.toString(), { text: "", type: FileType.File });
        continue;
      }

      if (entry.type === "insert") {
        const current = files.get(entry.uri.toString())?.text ?? "";
        files.set(entry.uri.toString(), {
          text: `${entry.text}${current}`,
          type: FileType.File,
        });
        continue;
      }

      files.set(entry.uri.toString(), { text: entry.text, type: FileType.File });
    }
    return true;
  },
  getConfiguration(section: string) {
    return {
      get<T>(key: string, defaultValue?: T): T {
        const value = configuration.get(`${section}.${key}`);
        return (value as T | undefined) ?? (defaultValue as T);
      },
      inspect<T>(key: string): {
        defaultValue?: T;
        globalValue?: T;
        workspaceFolderValue?: T;
        workspaceValue?: T;
      } {
        const value = configuration.get(`${section}.${key}`) as T | undefined;
        return {
          globalValue: value,
        };
      },
      async update<T>(key: string, value: T): Promise<void> {
        const configKey = `${section}.${key}`;
        if (value === undefined) {
          configuration.delete(configKey);
        } else {
          configuration.set(configKey, value);
        }
        for (const listener of configurationListeners) {
          listener({
            affectsConfiguration(changedSection: string): boolean {
              return configKey === changedSection || configKey.startsWith(`${changedSection}.`);
            },
          });
        }
      },
    };
  },
  async findFiles(
    include: string,
    exclude?: string,
    maxResults?: number,
    token?: CancellationToken,
  ): Promise<Uri[]> {
    if (token?.isCancellationRequested) {
      return [];
    }
    const includeMatcher = globToRegExp(include);
    const excludeGlobs = exclude ? [exclude] : collectWorkspaceExcludeGlobs();
    const results: Uri[] = [];
    for (const [rawUri, entry] of files) {
      if (entry.type !== FileType.File) {
        continue;
      }
      const uri = Uri.parse(rawUri);
      if (!isInWorkspace(uri)) {
        continue;
      }
      const relativePath = normalizePath(workspace.asRelativePath(uri, false));
      if (!includeMatcher.test(relativePath)) {
        continue;
      }
      if (matchesAnyGlob(relativePath, excludeGlobs)) {
        continue;
      }
      results.push(uri);
      if (typeof maxResults === "number" && results.length >= maxResults) {
        break;
      }
    }
    return results;
  },
  createFileSystemWatcher(glob: string | RelativePattern): {
    dispose(): void;
    onDidChange(listener: (uri: Uri) => void): Disposable;
    onDidCreate(listener: (uri: Uri) => void): Disposable;
    onDidDelete(listener: (uri: Uri) => void): Disposable;
  } {
    const watcher = {
      changeListeners: new Set<(uri: Uri) => void>(),
      createListeners: new Set<(uri: Uri) => void>(),
      deleteListeners: new Set<(uri: Uri) => void>(),
      glob,
    };
    fileWatchers.add(watcher);
    return {
      dispose() {
        fileWatchers.delete(watcher);
        watcher.changeListeners.clear();
        watcher.createListeners.clear();
        watcher.deleteListeners.clear();
      },
      onDidChange(listener: (uri: Uri) => void): Disposable {
        watcher.changeListeners.add(listener);
        return new Disposable(() => {
          watcher.changeListeners.delete(listener);
        });
      },
      onDidCreate(listener: (uri: Uri) => void): Disposable {
        watcher.createListeners.add(listener);
        return new Disposable(() => {
          watcher.createListeners.delete(listener);
        });
      },
      onDidDelete(listener: (uri: Uri) => void): Disposable {
        watcher.deleteListeners.add(listener);
        return new Disposable(() => {
          watcher.deleteListeners.delete(listener);
        });
      },
    };
  },
  onDidChangeConfiguration(
    listener: (event: { affectsConfiguration(section: string): boolean }) => void,
  ): Disposable {
    configurationListeners.add(listener);
    return new Disposable(() => {
      configurationListeners.delete(listener);
    });
  },
  onDidChangeTextDocument(
    listener: (event: { document: TextDocument }) => void,
  ): Disposable {
    textDocumentChangeListeners.add(listener);
    return new Disposable(() => {
      textDocumentChangeListeners.delete(listener);
    });
  },
  onDidSaveTextDocument(listener: (document: TextDocument) => void): Disposable {
    textDocumentSaveListeners.add(listener);
    return new Disposable(() => {
      textDocumentSaveListeners.delete(listener);
    });
  },
  openTextDocument: async (uri: Uri): Promise<TextDocument> => {
    const existing = textDocuments.find((document) => document.uri.toString() === uri.toString());
    if (existing) {
      return existing;
    }
    const provider = contentProviders.get(uri.scheme);
    if (provider) {
      const document = new TextDocument(uri, provider.provideTextDocumentContent(uri));
      textDocuments.push(document);
      return document;
    }

    const text = files.get(uri.toString())?.text ?? "";
    const document = new TextDocument(uri, text);
    textDocuments.push(document);
    return document;
  },
  registerTextDocumentContentProvider(scheme: string, provider: Provider): Disposable {
    contentProviders.set(scheme, provider);
    return new Disposable(() => {
      contentProviders.delete(scheme);
    });
  },
  textDocuments,
  workspaceFolders: [{ uri: Uri.file("/workspace") }] as Array<{ uri: Uri; name?: string }>,
};

const tabChanges = new EventEmitter<TabChangeEvent>();

export const window = {
  activeTextEditor: undefined as
    | {
        document: TextDocument;
        revealRange(range: Range, revealType?: number): void;
        selection: Selection;
      }
    | undefined,
  visibleTextEditors: [] as Array<{
    document: TextDocument;
    revealRange(range: Range, revealType?: number): void;
    selection: Selection;
  }>,
  async showErrorMessage(message: string, ...items: string[]): Promise<string | undefined> {
    return errorMessageHandler?.(message, items);
  },
  async showInformationMessage(message: string, ...items: MessageChoice[]): Promise<MessageChoice | undefined> {
    return infoMessageHandler?.(message, items);
  },
  // 真实 API 有 (message, options, ...items) 的重载，模态确认框走的就是这一支。
  async showWarningMessage(
    message: string,
    ...rest: Array<MessageOptionsLike | MessageChoice>
  ): Promise<MessageChoice | undefined> {
    const [first, ...others] = rest;
    const options = typeof first === "object" && first !== null && !("title" in first) ? first : undefined;
    const items = (options ? others : rest) as MessageChoice[];
    return warningMessageHandler?.(message, items, options);
  },
  async showOpenDialog(options: unknown): Promise<Uri[] | undefined> {
    return openDialogHandler?.(options);
  },
  async showQuickPick<T extends QuickPickItem>(
    items: readonly T[],
    _options?: unknown,
  ): Promise<T | undefined> {
    return quickPickHandler?.(items as QuickPickItem[]) as T | undefined;
  },
  async showInputBox(options: InputBoxOptions): Promise<string | undefined> {
    return inputBoxHandler?.(options);
  },
  async showTextDocument(
    document: TextDocument,
    _options?: unknown,
  ): Promise<{
    document: TextDocument;
    revealRange(range: Range, revealType?: number): void;
    selection: Selection;
  }> {
    const editor = {
      document,
      revealRange(range: Range, revealType?: number) {
        lastRevealRange = { range, revealType };
      },
      selection: new Selection(new Position(0, 0), new Position(0, 0)),
    };
    window.activeTextEditor = editor;
    window.visibleTextEditors = [editor];
    if (!textDocuments.some((entry) => entry.uri.toString() === document.uri.toString())) {
      textDocuments.push(document);
    }
    return { document };
  },
  createOutputChannel(_name: string): { appendLine(line: string): void; dispose(): void } {
    return {
      appendLine: () => undefined,
      dispose: () => undefined,
    };
  },
  tabGroups: {
    all: [] as TabGroup[],
    onDidChangeTabs: tabChanges.event,
    async close(_tab: Tab, _preserveFocus?: boolean): Promise<boolean> { return true; },
  },
};

export const chat = {
  createChatParticipant(id: string, requestHandler: unknown) {
    return {
      dispose() {},
      id,
      iconPath: undefined,
      onDidReceiveFeedback: () => new Disposable(),
      requestHandler,
    };
  },
};

export const __testing = {
  fireDidChangeTabs(event: TabChangeEvent): void {
    tabChanges.fire(event);
  },
  deleteFile(filePath: string): void {
    const uri = Uri.file(filePath);
    files.delete(uri.toString());
    notifyWatchers("delete", uri);
  },
  fireDidChangeFile(filePath: string): void {
    notifyWatchers("change", Uri.file(filePath));
  },
  get lastDiffCommand() {
    return lastDiffCommand;
  },
  get lastChangesCommand() {
    return lastChangesCommand;
  },
  get lastRevealRange() {
    return lastRevealRange;
  },
  readFile(filePath: string): string | undefined {
    return files.get(Uri.file(filePath).toString())?.text;
  },
  registerFile(filePath: string, text: string): void {
    const uri = Uri.file(filePath);
    files.set(uri.toString(), { text, type: FileType.File });
    notifyWatchers("create", uri);
  },
  registerDirectory(dirPath: string): void {
    const uri = Uri.file(dirPath);
    files.set(uri.toString(), { text: "", type: FileType.Directory });
    notifyWatchers("create", uri);
  },
  reset(): void {
    commandHandlers.clear();
    contentProviders.clear();
    files.clear();
    fileWatchers.clear();
    configuration.clear();
    configurationListeners.clear();
    textDocumentChangeListeners.clear();
    textDocumentSaveListeners.clear();
    quickPickHandler = undefined;
    inputBoxHandler = undefined;
    errorMessageHandler = undefined;
    infoMessageHandler = undefined;
    warningMessageHandler = undefined;
    openDialogHandler = undefined;
    lastDiffCommand = undefined;
    lastChangesCommand = undefined;
    lastRevealRange = undefined;
    textDocuments.length = 0;
    window.activeTextEditor = undefined;
    window.visibleTextEditors = [];
    window.tabGroups.all = [];
    tabChanges.dispose();
    workspace.workspaceFolders = [{ uri: Uri.file("/workspace") }];
  },
  setConfiguration(key: string, value: unknown): void {
    configuration.set(key, value);
    for (const listener of configurationListeners) {
      listener({
        affectsConfiguration(section: string): boolean {
          return key === section || key.startsWith(`${section}.`);
        },
      });
    }
  },
  fireDidChangeTextDocument(document: TextDocument): void {
    for (const listener of textDocumentChangeListeners) {
      listener({ document });
    }
  },
  fireDidSaveTextDocument(document: TextDocument): void {
    for (const listener of textDocumentSaveListeners) {
      listener(document);
    }
  },
  setErrorMessageHandler(handler: typeof errorMessageHandler): void {
    errorMessageHandler = handler;
  },
  setInfoMessageHandler(handler: typeof infoMessageHandler): void {
    infoMessageHandler = handler;
  },
  setInputBoxHandler(handler: typeof inputBoxHandler): void {
    inputBoxHandler = handler;
  },
  setQuickPickHandler(handler: typeof quickPickHandler): void {
    quickPickHandler = handler;
  },
  setOpenDialogHandler(handler: typeof openDialogHandler): void {
    openDialogHandler = handler;
  },
  setWarningMessageHandler(handler: typeof warningMessageHandler): void {
    warningMessageHandler = handler;
  },
};
