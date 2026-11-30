import * as vscode from "vscode";

const HOST_SESSION_KEY = "tomcat.hostSessionId";

/** A window reload changes sessionId; restarting just the extension host doesn't. */
export function consumeHostRestart(state: vscode.Memento): boolean {
  const sessionId = vscode.env.sessionId;
  const restarted = state.get<string>(HOST_SESSION_KEY) === sessionId;
  void state.update(HOST_SESSION_KEY, sessionId);
  return restarted;
}

/** Identify an owned tab and capture how to reopen it before its group disappears. */
export type Reopener = (tab: vscode.Tab) => (() => Thenable<unknown>) | undefined;

/** Rebind only tabs inherited from the old host, and only when they are visible. */
export function reopenStaleTabs(reopenerFor: Reopener): vscode.Disposable {
  const groups = vscode.window.tabGroups;
  const stale = new Set(groups.all.flatMap(group => group.tabs).filter(tab => reopenerFor(tab)));
  let busy = false;
  const sweep = async (): Promise<void> => {
    if (busy) return;
    busy = true;
    try {
      while (stale.size) {
        const tab = groups.all.map(group => group.activeTab).find(tab => tab && stale.has(tab));
        if (!tab) return;
        stale.delete(tab);
        // Read current placement, not placement at startup or after close.
        const reopen = reopenerFor(tab);
        if (!reopen) continue;
        try {
          if (await groups.close(tab, true)) await reopen();
        } catch (error) {
          console.warn("Tomcat could not reopen a tab after the extension restarted", error);
        }
        // Closing can briefly expose a stale neighbor. Recheck after reopen settles.
      }
      subscription.dispose();
    } finally {
      busy = false;
    }
  };
  const subscription = groups.onDidChangeTabs(event => {
    for (const tab of event.closed) stale.delete(tab);
    void sweep();
  });
  void sweep();
  return subscription;
}
