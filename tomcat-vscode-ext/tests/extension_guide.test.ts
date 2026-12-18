import * as fs from "node:fs/promises";
import * as os from "node:os";
import * as path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as vscode from "vscode";
import { multicaAction, openExtensionGuide } from "../src/extension";
import { setLocale, t } from "../src/shared/i18n";

vi.mock("node:fs/promises", async importOriginal => {
  const actual = await importOriginal<typeof import("node:fs/promises")>();
  return { ...actual, access: vi.fn(actual.access) };
});

const native = (vscode as typeof vscode & { __testing: typeof import("./stubs/vscode").__testing }).__testing;
const originalOpen = vscode.workspace.openTextDocument.bind(vscode.workspace);
let root: string;
let open: ReturnType<typeof vi.spyOn>;
let show: ReturnType<typeof vi.spyOn>;
const context = () => ({ extensionPath: root }) as vscode.ExtensionContext;

beforeEach(async () => {
  root = await fs.mkdtemp(path.join(os.tmpdir(), "tomcat-guide-test-"));
  native.reset();
  const actual = await vi.importActual<typeof import("node:fs/promises")>("node:fs/promises");
  vi.mocked(fs.access).mockReset().mockImplementation(actual.access);
  // The lightweight VS Code stub would otherwise open absent files as empty
  // documents. Read the real fixture first so missing files cannot falsely pass.
  open = vi.spyOn(vscode.workspace, "openTextDocument").mockImplementation(async input => {
    const uri = input as unknown as vscode.Uri;
    native.registerFile(uri.fsPath, await fs.readFile(uri.fsPath, "utf8"));
    return originalOpen(uri);
  });
  show = vi.spyOn(vscode.window, "showTextDocument");
});

afterEach(async () => {
  setLocale("en");
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  native.reset();
  await fs.rm(root, { recursive: true, force: true });
});

describe("Multica local command", () => {
  it("only enables on submission, without a confirmation or duplicate call", async () => {
    vi.stubEnv("HOME", root);
    const history: Parameters<typeof multicaAction>[1] = [];
    const summary = "Tomcat provides kiro-cli. Undo with tomcat multica disable.";
    const warning = vi.spyOn(vscode.window, "showWarningMessage");
    const run = vi.fn().mockResolvedValue({stdout:`${summary}\nstep 1`});
    let finish!: () => void;
    const installation = new Promise<void>(resolve => { finish = resolve; });
    const enable = multicaAction(context(), history, installation, run, "darwin");
    const first = enable(); await enable();
    expect(run).not.toHaveBeenCalled();
    finish(); await first;
    expect(run).toHaveBeenCalledTimes(1);
    expect(run).toHaveBeenCalledWith(path.join(root,".local/bin/tomcat"), ["multica"], expect.objectContaining({timeout:10_000}));
    expect(warning).not.toHaveBeenCalled();
    expect(history).toEqual([{severity:"info",message:summary,actions:[t("host.multica.steps")]}]);
    run.mockRejectedValueOnce({stderr:"conflict\nsecond line"}).mockRejectedValueOnce({killed:true});
    await enable(); await enable();
    expect(history.slice(1).map(item=>item.message)).toEqual(["conflict",t("host.multica.check")]);
  });
  it("does not route Kiro just because installation finished", async () => {
    const run = vi.fn();
    const installation = Promise.resolve();
    multicaAction(context(), [], installation, run, "darwin");
    await installation;
    expect(run).not.toHaveBeenCalled();
  });
  it("runs the Windows user executable directly with the VS Code locale and no console", async () => {
    const home = path.join(root, "中文 user & 100%");
    vi.stubEnv("HOME", undefined);
    vi.stubEnv("USERPROFILE", home);
    setLocale("zh-CN");
    const history: Parameters<typeof multicaAction>[1] = [];
    const run = vi.fn().mockResolvedValue({ stdout: "设置已保存\r\n下一步\r\n" });
    await multicaAction(context(), history, Promise.resolve(), run, "win32")();
    expect(run).toHaveBeenCalledOnce();
    expect(run).toHaveBeenCalledWith(path.join(home, ".local", "bin", "tomcat.exe"), ["multica"], expect.objectContaining({
      windowsHide: true, env: expect.objectContaining({ TOMCAT__UI__LANGUAGE: "zh-CN" }),
    }));
    expect(run.mock.calls[0][2].shell).toBeUndefined();
    expect(history).toEqual([{severity: "info", message: "设置已保存", actions: ["查看步骤"]}]);
  });
  it.each(["darwin", "win32"] as const)("does not configure a remote %s extension host", async (platform) => {
    const run = vi.fn();
    const old = vscode.env.remoteName;
    try {
      Object.assign(vscode.env, {remoteName:"ssh-remote"});
      await multicaAction(context(), [], Promise.resolve(), run, platform)();
      expect(run).not.toHaveBeenCalled();
    } finally { Object.assign(vscode.env, {remoteName:old}); }
  });
  it.each([["zh-CN", "README.zh.md"], ["en", "readme.md"]] as const)("selects the offline %s steps", async (locale, file) => {
    setLocale(locale);
    await fs.writeFile(path.join(root,file),"# guide\n\n## Multica (macOS / Windows)\nsteps");
    await openExtensionGuide(context(), "multica");
    expect((open.mock.calls[0][0] as vscode.Uri).fsPath).toBe(path.join(root,file));
    expect(show.mock.calls[0][1].selection.start.line).toBe(2);
  });
});

describe("installed extension guide", () => {
  it("opens the exact lowercase filename declared by the published VSIX", async () => {
    await fs.writeFile(path.join(root, "readme.md"), "packaged guide");
    await openExtensionGuide(context());
    const uri = open.mock.calls[0][0] as vscode.Uri;
    expect(uri.scheme).toBe("file");
    expect(uri.fsPath).toBe(path.join(root, "readme.md"));
    expect(vscode.window.activeTextEditor?.document.getText()).toBe("packaged guide");
    expect(show).toHaveBeenCalledWith(expect.anything(), { preview: true });
  });

  it("preserves source-checkout guides when the lowercase file is absent", async () => {
    await fs.writeFile(path.join(root, "README.md"), "source guide");
    // Simulate Linux's case-sensitive absence even on a case-insensitive Mac.
    vi.mocked(fs.access).mockRejectedValueOnce(Object.assign(new Error("missing packaged guide"), { code: "ENOENT" }));
    await openExtensionGuide(context());
    expect(fs.access).toHaveBeenCalledWith(path.join(root, "readme.md"));
    expect((open.mock.calls[0][0] as vscode.Uri).fsPath).toBe(path.join(root, "README.md"));
    expect(vscode.window.activeTextEditor?.document.getText()).toBe("source guide");
  });

  it("reports inaccessible packaged guides instead of silently falling back", async () => {
    await fs.writeFile(path.join(root, "README.md"), "must not mask access errors");
    const error = Object.assign(new Error("guide access denied"), { code: "EACCES" });
    vi.mocked(fs.access).mockRejectedValueOnce(error);
    await expect(openExtensionGuide(context())).rejects.toBe(error);
    expect(open).not.toHaveBeenCalled();
    expect(show).not.toHaveBeenCalled();
  });

  it("fails honestly when neither guide exists", async () => {
    await expect(openExtensionGuide(context())).rejects.toMatchObject({ code: "ENOENT" });
    expect(show).not.toHaveBeenCalled();
  });
});
