import * as path from "node:path";

import { beforeEach, describe, expect, it, vi } from "vitest";
import * as vscode from "vscode";

import type { DiffPresentation } from "../../shared/diffPresentation";
import { VsCodeIde } from "../VsCodeIde";
import { resolvePlanPath } from "../../shared/homePath";
import { setLocale, translate } from "../../shared/i18n";

const __testing = (
  vscode as typeof vscode & {
    __testing: {
      registerDirectory(dirPath: string): void;
      lastDiffCommand?: { modified: vscode.Uri; original: vscode.Uri; title?: string; options?: unknown };
      lastChangesCommand?: { title: string; changes: [vscode.Uri, vscode.Uri, vscode.Uri][] };
      lastRevealRange?: { range: vscode.Range; revealType?: number };
      registerFile(filePath: string, text: string): void;
      reset(): void;
      setConfiguration(key: string, value: unknown): void;
    };
  }
).__testing;

describe("VsCodeIde session file diff", () => {
  beforeEach(() => __testing.reset());
  it("opens one complete file with editable real right side and isolates turns", async () => {
    const ide = new VsCodeIde();
    __testing.registerFile("/workspace/a.ts", "current\n");
    const execute = vi.spyOn(vscode.commands, "executeCommand");
    await ide.openSessionFileDiff("s", "u1", "/workspace/a.ts", "A\n");
    const first = __testing.lastDiffCommand!;
    expect(first.modified.scheme).toBe("file");
    expect((await vscode.workspace.openTextDocument(first.original)).getText()).toBe("A\n");
    await ide.openSessionFileDiff("s", "u4", "/workspace/a.ts", "B\n");
    const second = __testing.lastDiffCommand!;
    expect(second.original.toString()).not.toBe(first.original.toString());
    expect((await vscode.workspace.openTextDocument(first.original)).getText()).toBe("A\n");
    expect((await vscode.workspace.openTextDocument(second.original)).getText()).toBe("B\n");
    expect(execute.mock.calls.filter((args) => args[0] === "vscode.diff")).toHaveLength(2);
    expect(execute.mock.calls.some((args) => args[0] === "vscode.changes")).toBe(false);
    execute.mockRestore(); ide.dispose();
  });
  it("uses an empty virtual right side for deleted files", async () => {
    const ide = new VsCodeIde();
    vi.spyOn(vscode.workspace.fs, "stat").mockRejectedValueOnce(Object.assign(new vscode.FileSystemError("Deleted"), { code: "FileNotFound" }));
    await ide.openSessionFileDiff("s", "u", "/workspace/deleted.ts", "before");
    expect(__testing.lastDiffCommand!.modified.scheme).toBe("tomcat-diff");
    expect((await vscode.workspace.openTextDocument(__testing.lastDiffCommand!.modified)).getText()).toBe("");
    ide.dispose();
  });
});

describe("VsCodeIde files", () => {
  it("expands only full home prefixes and keeps native absolute paths", () => {
    const home = path.resolve("workspace", "隔离 home");
    vi.stubEnv("HOME", home);
    try {
      const expected = path.join(home, "计划 1.md");
      for (const value of [expected, "~/计划 1.md", "$HOME/计划 1.md"]) expect(resolvePlanPath(value)).toBe(expected);
      for (const value of ["~other/test", "$HOMELESS/test", "./test"]) expect(resolvePlanPath(value)).toBeUndefined();
      if (process.platform === "win32") {
        expect(resolvePlanPath("~\\计划 1.md")).toBe(expected);
        for (const absolute of ["C:\\Plans\\Title.md", "\\\\server\\share\\Plan.md"]) expect(resolvePlanPath(absolute)).toBe(absolute);
      }
    } finally { vi.unstubAllEnvs(); }
  });
  // `/workspace` has no drive letter on Windows, so anchor it like a real fsPath.
  const root = path.resolve("/workspace");
  beforeEach(() => {
    __testing.reset();
    (vscode.workspace as { workspaceFolders?: Array<{ uri: vscode.Uri }> }).workspaceFolders = [
      { uri: vscode.Uri.file(root) },
    ];
  });

  it("distinguishes a home plan from same-name files in the workspace", async () => {
    const ide = new VsCodeIde();
    const home = path.resolve("isolated home");
    const plan = path.join(".tomcat", "plans", "计划 1.md");
    const expected = path.join(home, plan);
    vi.stubEnv("HOME", home);
    try {
      __testing.registerFile(expected, "home plan");
      __testing.registerFile(path.join(root, "~", plan), "literal tilde");
      __testing.registerFile(path.join(root, plan), "workspace file");
      await ide.showFile("~/.tomcat/plans/计划 1.md");
      expect(vscode.window.activeTextEditor?.document.getText()).toBe("home plan");
      await ide.showFile(plan);
      expect(vscode.window.activeTextEditor?.document.getText()).toBe("workspace file");
    } finally {
      vi.unstubAllEnvs();
      ide.dispose();
    }
  });

  it("does not overwrite an existing inline breakpoint", async () => {
    const ide = new VsCodeIde();
    __testing.setConfiguration("diffEditor.renderSideBySideInlineBreakpoint", 400);
    await ide.openDiffPreview("session-1", "tool-custom-breakpoint", "src/custom-breakpoint.ts", {
      kind: "full",
      fragments: [{ before: "before\n", after: "after\n" }],
    });

    expect(
      vscode.workspace.getConfiguration("diffEditor").get<number>("renderSideBySideInlineBreakpoint"),
    ).toBe(400);
  });

  it("uses the default editor for a worktree image rejected by the text editor", async () => {
    const ide = new VsCodeIde();
    const image = path.resolve(root, "..", "worktree", "进度 100%.png");
    __testing.registerFile(image, "binary");
    const openText = vi.spyOn(vscode.workspace, "openTextDocument").mockRejectedValueOnce(new Error("binary"));
    const execute = vi.spyOn(vscode.commands, "executeCommand").mockResolvedValue(undefined);
    try {
      await ide.showFile(image);
      expect(execute).toHaveBeenCalledExactlyOnceWith("vscode.open", vscode.Uri.file(image), { preview: false });
    } finally { execute.mockRestore(); openText.mockRestore(); ide.dispose(); }
  });

  it("opens files at a specific line and reveals the selection", async () => {
    const ide = new VsCodeIde();
    __testing.registerFile(path.join(root, "src", "reveal.ts"), "alpha\nbeta\ngamma\n");

    await ide.showFile("src/reveal.ts", 2);

    expect(vscode.window.activeTextEditor?.document.uri.fsPath).toBe(path.join(root, "src", "reveal.ts"));
    expect(vscode.window.activeTextEditor?.selection.start.line).toBe(1);
    expect(vscode.window.activeTextEditor?.selection.end.line).toBe(1);
    expect(__testing.lastRevealRange?.range.start.line).toBe(1);
  });

  it("reveals a resolved directory in the explorer instead of opening it as text", async () => {
    const ide = new VsCodeIde();
    __testing.registerDirectory(path.join(root, "src", "components"));
    const executeCommand = vi.spyOn(vscode.commands, "executeCommand").mockResolvedValue(undefined);

    await ide.showFile("src/components");

    expect(executeCommand).toHaveBeenCalledWith(
      "revealInExplorer",
      vscode.Uri.file(path.join(root, "src", "components")),
    );
    executeCommand.mockRestore();
  });
});

describe("VsCodeIde read-only history preview", () => {
  it("localizes native diff titles while preserving the original file contents", async () => {
    const ide = new VsCodeIde();
    setLocale("en");
    try {
      const presentation = { kind: "full" as const, fragments: [{ before: "original text", after: "changed text" }] };
      await ide.openDiffPreview("s", "tool", "sample.ts", presentation);
      expect(__testing.lastDiffCommand!.title).toBe(translate("en", "ide.originalTitle", { file: "sample.ts" }));
      const original = __testing.lastDiffCommand!.original;
      setLocale("zh-CN");
      await ide.openDiffPreview("s", "tool", "sample.ts", presentation);
      expect(ide.provideTextDocumentContent(original)).toBe("original text");
      expect(ide.provideTextDocumentContent(__testing.lastDiffCommand!.modified)).toBe("changed text");
    } finally { setLocale("en"); ide.dispose(); }
  });

  beforeEach(() => {
    __testing.reset();
  });

  async function readPair(original: vscode.Uri, proposed: vscode.Uri): Promise<string[]> {
    return Promise.all([original, proposed].map(async (uri) => (
      await vscode.workspace.openTextDocument(uri)
    ).getText()));
  }

  it("opens saved full contents without reading disk", async () => {
    const ide = new VsCodeIde();
    __testing.registerFile("/workspace/src/example.ts", "newer disk contents");
    const readFile = vi.spyOn(vscode.workspace.fs, "readFile");
    const stat = vi.spyOn(vscode.workspace.fs, "stat");

    await ide.openDiffPreview("session-1", "tool-1", "src/example.ts", {
      kind: "full",
      fragments: [{ before: "old\n", after: "new\n" }],
    });

    const diff = __testing.lastDiffCommand!;
    expect(diff.title).toBe("example.ts: Original ↔ Tomcat");
    expect(diff.options).toEqual({ preview: false });
    expect(diff.original.path).toBe("/example.ts");
    expect(diff.modified.path).toBe(diff.original.path);
    expect(diff.modified.query).not.toBe(diff.original.query);
    expect(await readPair(diff.original, diff.modified)).toEqual(["old\n", "new\n"]);
    expect(readFile).not.toHaveBeenCalled();
    expect(stat).not.toHaveBeenCalled();
    expect(__testing.lastChangesCommand).toBeUndefined();
    expect(vscode.workspace.getConfiguration("diffEditor").get("renderSideBySideInlineBreakpoint")).toBe(0);
  });

  it("opens all fragments in one native changes page with distinct source ranges", async () => {
    const ide = new VsCodeIde();
    const executeCommand = vi.spyOn(vscode.commands, "executeCommand");
    const presentation: DiffPresentation = {
      kind: "fragments",
      fragments: [
        { before: "alpha\nold", after: "alpha\nnew", oldRange: { start: 25, end: 26 }, newRange: { start: 25, end: 26 } },
        { before: "new\nbeta", after: "old\nbeta", oldRange: { start: 235, end: 236 }, newRange: { start: 235, end: 236 } },
      ],
    };

    await ide.openDiffPreview("session-1", "tool-1", "src/example.ts", presentation);

    const changes = __testing.lastChangesCommand!;
    expect(executeCommand).toHaveBeenCalledExactlyOnceWith("vscode.changes", changes.title, changes.changes);
    expect(changes.title).toBe("example.ts · This change (2 fragments)");
    expect(changes.changes).toHaveLength(2);
    for (const [index, [resource, original, proposed]] of changes.changes.entries()) {
      expect(resource).toEqual(proposed);
      expect(original.path).toBe(proposed.path);
      expect(original.path).toContain(`Fragment ${index + 1}/2`);
      expect(original.path).toMatch(/\.ts$/);
      expect(original.path).not.toContain("session-1");
      expect(original.path).not.toContain("tool-1");
      expect(original.query).not.toBe(proposed.query);
      expect(Object.fromEntries(new URLSearchParams(original.query))).toEqual({
        sessionId: "session-1", toolCallId: "tool-1", fragment: String(index), side: "original",
      });
      expect(new URLSearchParams(proposed.query).get("side")).toBe("proposed");
      expect(await readPair(original, proposed)).toEqual([
        presentation.fragments[index].before,
        presentation.fragments[index].after,
      ]);
    }
    expect(changes.changes[0][1].path).toContain("Old L25-26 → New L25-26");
    expect(changes.changes[1][1].path).toContain("Old L235-236 → New L235-236");
    expect(__testing.lastDiffCommand).toBeUndefined();
  });

  it.each(["full", "fragments"] as const)("isolates reused tool IDs between sessions for %s previews", async (kind) => {
    const ide = new VsCodeIde();
    const toolCallId = "toolu_01AbC/with?reserved=chars";
    const pairs: [vscode.Uri, vscode.Uri][] = [];
    for (const sessionId of ["session-A/with?reserved=chars", "session-B"]) {
      await ide.openDiffPreview(sessionId, toolCallId, "src/example.ts", {
        kind,
        fragments: [{ before: `${sessionId}: before`, after: `${sessionId}: after` }],
      });
      pairs.push(kind === "full"
        ? [__testing.lastDiffCommand!.original, __testing.lastDiffCommand!.modified]
        : [__testing.lastChangesCommand!.changes[0][1], __testing.lastChangesCommand!.changes[0][2]]);
    }

    expect(pairs[0][0].path).toBe(pairs[1][0].path);
    expect(pairs[0][0].toString()).not.toBe(pairs[1][0].toString());
    expect(await readPair(...pairs[0])).toEqual([
      "session-A/with?reserved=chars: before", "session-A/with?reserved=chars: after",
    ]);
    expect(await readPair(...pairs[1])).toEqual(["session-B: before", "session-B: after"]);
    expect(new URLSearchParams(pairs[0][0].query).get("toolCallId")).toBe(toolCallId);
  });

  it("keeps both read-only sides for added or deleted fragments and labels missing positions honestly", async () => {
    const ide = new VsCodeIde();
    await ide.openDiffPreview("session-1", "tool-1", "new.ts", {
      kind: "fragments",
      fragments: [
        { before: "", after: "added", newRange: { start: 4, end: 4 } },
        { before: "deleted", after: "", oldRange: { start: 10, end: 10 } },
        { before: "legacy old", after: "legacy new" },
      ],
    });

    const changes = __testing.lastChangesCommand!.changes;
    expect(await readPair(changes[0][1], changes[0][2])).toEqual(["", "added"]);
    expect(await readPair(changes[1][1], changes[1][2])).toEqual(["deleted", ""]);
    expect(changes[0][1].path).toBe("/new · Fragment 1/3 · New L4.ts");
    expect(changes[1][1].path).toBe("/new · Fragment 2/3 · Old L10.ts");
    expect(changes[2][1].path).toBe("/new · Fragment 3/3.ts");
  });

  it.each(["full", "fragments"] as const)("reuses stable %s preview URIs after the disk file changes", async (kind) => {
    const ide = new VsCodeIde();
    const presentation: DiffPresentation = { kind, fragments: [{ before: "before", after: "after" }] };
    await ide.openDiffPreview("session-1", "tool-1", "src/example.ts", presentation);
    const first = kind === "full" ? __testing.lastDiffCommand!.modified : __testing.lastChangesCommand!.changes[0][2];
    __testing.registerFile("/workspace/src/example.ts", "unrelated new contents");

    await ide.openDiffPreview("session-1", "tool-1", "src/example.ts", presentation);
    const second = kind === "full" ? __testing.lastDiffCommand!.modified : __testing.lastChangesCommand!.changes[0][2];

    expect(second.toString()).toBe(first.toString());
    expect((await vscode.workspace.openTextDocument(first)).getText()).toBe("after");
  });

  it("reports missing preview documents and clears their contents on disposal", async () => {
    const ide = new VsCodeIde();
    await ide.openDiffPreview("session-1", "tool-1", "src/example.ts", {
      kind: "full", fragments: [{ before: "old", after: "new" }],
    });
    const original = __testing.lastDiffCommand!.original;
    const unknown = original.with({ query: `${original.query}&unknown=1` });
    expect(() => ide.provideTextDocumentContent(unknown)).toThrow("Change preview is no longer available");

    ide.dispose();

    expect(() => ide.provideTextDocumentContent(original)).toThrow("Change preview is no longer available");
  });

  it("rejects an empty preview without opening an editor", async () => {
    const ide = new VsCodeIde();
    const executeCommand = vi.spyOn(vscode.commands, "executeCommand");
    await expect(ide.openDiffPreview("session-1", "tool-1", "src/example.ts", {
      kind: "fragments", fragments: [],
    })).rejects.toThrow("No changes are available to preview");
    expect(executeCommand).not.toHaveBeenCalled();
  });

  it.each(["full", "fragments"] as const)("respects explicit inline rendering for %s previews", async (kind) => {
    const ide = new VsCodeIde();
    __testing.setConfiguration("diffEditor.renderSideBySide", false);
    await ide.openDiffPreview("session-1", "tool-1", "src/example.ts", {
      kind, fragments: [{ before: "old", after: "new" }],
    });
    expect(vscode.workspace.getConfiguration("diffEditor").get("renderSideBySideInlineBreakpoint")).toBeUndefined();
  });
});
