import { afterEach, describe, expect, it, vi } from "vitest";
import * as vscode from "vscode";
import { reopenerForHostRestart } from "../extension";
import { consumeHostRestart, reopenStaleTabs } from "./hostRestart";

const { __testing } = vscode as typeof vscode & {
  __testing: { reset(): void; fireDidChangeTabs(event: vscode.TabChangeEvent): void };
};
const groups = vscode.window.tabGroups;
const plan = (name: string) => new vscode.TabInputCustom(vscode.Uri.file(`/${name}.plan.md`), "tomcat.planPreview");

function makeGroup(viewColumn: vscode.ViewColumn) {
  const group = { viewColumn, isActive: false, activeTab: undefined as vscode.Tab | undefined, tabs: [] as vscode.Tab[] };
  (groups.all as vscode.TabGroup[]).push(group);
  return group;
}
function add(group: ReturnType<typeof makeGroup>, input: unknown, isPreview = false): vscode.Tab {
  const tab: vscode.Tab = {
    group, input, isPreview, isPinned: false, isDirty: false, label: "tab",
    get isActive(): boolean { return group.activeTab === this; },
  };
  group.tabs.push(tab);
  group.activeTab = tab;
  return tab;
}
function fire(event: Partial<vscode.TabChangeEvent>) {
  __testing.fireDidChangeTabs({ closed: [], opened: [], changed: [], ...event });
}
const settle = () => new Promise<void>(resolve => setImmediate(resolve));
function start(reveal = vi.fn()) {
  return reopenStaleTabs(reopenerForHostRestart({ reveal }));
}

afterEach(() => __testing.reset());

describe("consumeHostRestart", () => {
  it.each([
    [undefined, false],
    [vscode.env.sessionId, true],
    ["previous-window", false],
  ] as const)("compares and replaces the workspace marker (%s)", (previous, expected) => {
    const state = { get: vi.fn().mockReturnValue(previous), update: vi.fn().mockResolvedValue(undefined), keys: () => [] };
    expect(consumeHostRestart(state)).toBe(expected);
    expect(state.get).toHaveBeenCalledWith("tomcat.hostSessionId");
    expect(state.update).toHaveBeenCalledWith("tomcat.hostSessionId", vscode.env.sessionId);
  });
});

describe("reopenStaleTabs", () => {
  it("awaits close and preserves the visible preview's column even if closing removes its group", async () => {
    const split = makeGroup(3);
    const input = plan("a");
    const a = add(split, input, true);
    let finishClose!: (closed: boolean) => void;
    const close = vi.spyOn(groups, "close").mockImplementation(() => {
      (groups.all as vscode.TabGroup[]).pop();
      split.viewColumn = 1;
      return new Promise<boolean>(resolve => { finishClose = resolve; });
    });
    const open = vi.spyOn(vscode.commands, "executeCommand");
    const subscription = start();
    const dispose = vi.spyOn(subscription, "dispose");
    expect(close).toHaveBeenCalledExactlyOnceWith(a, true);
    expect(open).not.toHaveBeenCalled();
    finishClose(true);
    await settle();
    expect(open).toHaveBeenCalledExactlyOnceWith("vscode.openWith", input.uri, "tomcat.planPreview", { preserveFocus: true, preview: true, viewColumn: 3 });
    expect(dispose).toHaveBeenCalledOnce();
  });

  it("waits until a background plan becomes visible and ignores replacement tabs for the same URI", async () => {
    const split = makeGroup(2);
    const input = plan("b");
    const b = add(split, input);
    add(split, new vscode.TabInputWebview("unrelated"));
    const close = vi.spyOn(groups, "close");
    const open = vi.spyOn(vscode.commands, "executeCommand");
    start();
    expect(close).not.toHaveBeenCalled();
    const fresh = add(split, input);
    fire({ opened: [fresh] });
    expect(close).not.toHaveBeenCalled();
    split.activeTab = b;
    fire({ changed: [b] });
    fire({ changed: [b] });
    await settle();
    expect(close).toHaveBeenCalledExactlyOnceWith(b, true);
    expect(open).toHaveBeenCalledExactlyOnceWith("vscode.openWith", input.uri, "tomcat.planPreview", { preserveFocus: true, preview: false, viewColumn: 2 });
  });

  it("does not replace a neighbor temporarily exposed while reopening the visible plan", async () => {
    const split = makeGroup(1);
    const b = add(split, plan("b"));
    const input = plan("a");
    const a = add(split, input);
    const close = vi.spyOn(groups, "close").mockImplementation(async () => {
      split.tabs.pop();
      split.activeTab = b;
      fire({ closed: [a], changed: [b] });
      return true;
    });
    let finishOpen!: () => void;
    vscode.commands.registerCommand("vscode.openWith", () => new Promise<void>(resolve => {
      finishOpen = () => {
        const replacement = add(split, input);
        fire({ opened: [replacement] });
        resolve();
      };
    }));
    start();
    await settle();
    fire({ changed: [b] });
    finishOpen();
    await settle();
    expect(close).toHaveBeenCalledExactlyOnceWith(a, true);
    expect(split.activeTab).not.toBe(a);
    expect(split.activeTab?.input).toBe(input);
    expect(split.tabs).toContain(b);
  });

  it("forgets manually closed tabs and unsubscribes as soon as none remain", () => {
    const split = makeGroup(1);
    const b = add(split, plan("b"));
    add(split, new vscode.TabInputWebview("mainThreadWebview-other.tomcat.settings"));
    const close = vi.spyOn(groups, "close");
    const subscription = start();
    const dispose = vi.spyOn(subscription, "dispose");
    split.tabs.splice(0, 1);
    fire({ closed: [b] });
    expect(dispose).toHaveBeenCalledOnce();
    fire({ opened: [add(split, plan("b"))] });
    expect(close).not.toHaveBeenCalled();
  });

  it("restores General in the inherited settings tab's column even if its group disappears", async () => {
    const split = makeGroup(2);
    const settings = add(split, new vscode.TabInputWebview("mainThreadWebview-tomcat.settings"));
    const close = vi.spyOn(groups, "close").mockImplementation(async () => {
      (groups.all as vscode.TabGroup[]).pop();
      split.viewColumn = 1;
      return true;
    });
    const reveal = vi.fn();
    start(reveal);
    expect(close).toHaveBeenCalledExactlyOnceWith(settings, true);
    expect(reveal).not.toHaveBeenCalled();
    await settle();
    expect(reveal).toHaveBeenCalledExactlyOnceWith("general", undefined, 2);
  });

  it("does not reopen if VS Code declined to close the old tab", async () => {
    add(makeGroup(1), plan("a"));
    vi.spyOn(groups, "close").mockResolvedValue(false);
    const open = vi.spyOn(vscode.commands, "executeCommand");
    start();
    await settle();
    expect(open).not.toHaveBeenCalled();
  });
});
