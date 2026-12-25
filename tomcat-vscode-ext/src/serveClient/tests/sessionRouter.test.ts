import { describe, expect, it, vi } from "vitest";

import { SessionRouter } from "../sessionRouter";

describe("SessionRouter session access", () => {
  it("preserves worktree identity and the current availability of its directory", async () => {
    const row = { sessionId: "task", cwd: "/job", worktree: true };
    const request = vi.fn().mockResolvedValueOnce({ success: true, payload: { sessions: [row] } })
      .mockResolvedValueOnce({ success: true, payload: { ...row, cwdMissing: true } });
    const router = new SessionRouter({ request } as never, () => "/main");
    expect((await router.listSessions("disk")).sessions[0]).toMatchObject(row);
    expect(await router.getState("task")).toMatchObject({ cwd: "/job", cwdMissing: true });
  });
  it("preserves a project-boundary refusal instead of reporting a malformed state or history", async () => {
    const refused = { success: false, error: "unknown_session" };
    const messenger = { request: vi.fn().mockResolvedValue(refused), sendGetMessages: vi.fn().mockResolvedValue(refused) };
    const router = new SessionRouter(messenger as never, () => undefined);
    await expect(router.getState("foreign")).rejects.toThrow("unknown_session");
    await expect(router.getMessages("foreign")).rejects.toThrow("unknown_session");
  });

  it("keeps the server's access and origin through ordinary open and disk listing", async () => {
    const origin = { kind: "acp", clientName: "paperclip" };
    const messenger = { request: vi.fn().mockResolvedValue({ success: true, sessionId: "host", payload: { access: "observe", origin, controllerName: "current host" } }) };
    const router = new SessionRouter(messenger as never, () => "/workspace");
    await expect(router.switchSession("host")).resolves.toEqual({ sessionId: "host", access: "observe", origin, controllerName: "current host" });
    messenger.request.mockResolvedValueOnce({ success: true, payload: { sessionKey: "project-A", sessions: [{ sessionId: "host", access: "observe", origin }] } });
    expect((await router.listSessions("disk")).sessions[0]).toMatchObject({ sessionId: "host", access: "observe", origin });
    expect(messenger.request).toHaveBeenLastCalledWith({ type: "list_sessions", scope: "disk" });
    // Display provenance must not be used to guess access.
    messenger.request.mockResolvedValueOnce({ success: true, sessionId: "host", payload: { access: "control", origin } });
    expect(await router.switchSession("host")).toMatchObject({ access: "control", controllerName: null });
  });

  it("preserves private stdio compatibility but rejects malformed access and failed opens", async () => {
    const messenger = { request: vi.fn().mockResolvedValue({ success: true, sessionId: "old", payload: {} }) };
    const router = new SessionRouter(messenger as never, () => undefined);
    await expect(router.switchSession("old")).resolves.toEqual({ sessionId: "old", access: "control", origin: null, controllerName: null });
    messenger.request.mockResolvedValueOnce({ success: true, sessionId: "old", payload: { access: false } });
    await expect(router.switchSession("old")).rejects.toThrow("Invalid session access");
    messenger.request.mockResolvedValueOnce({ success: false, error: "unknown_session" });
    await expect(router.switchSession("other-project")).rejects.toThrow("unknown_session");
  });
});

describe("SessionRouter usage", () => {
  it("keeps token totals when cache counts are missing or invalid, without inventing a miss", async () => {
    const messenger = { request: vi.fn() };
    const router = new SessionRouter(messenger as never, () => undefined);
    const totals = { input_tokens: 200, output_tokens: 40 };
    const lastTurn = { input: 40, output: 7, complete: true, cacheRead: 10 };
    for (const [read, observed] of [[undefined, undefined], [undefined, 100], [1.5, 80], [10, -1], [90, 80], [0, 201]]) {
      const session = { ...totals, cache_read_tokens: read, cache_observed_input_tokens: observed };
      messenger.request.mockResolvedValue({ success: true, payload: { sessionId: "s", usage: { session, lastTurn } } });
      expect((await router.getState("s")).usage).toEqual({
        session: { ...totals, cache_read_tokens: 0, cache_observed_input_tokens: 0 }, lastTurn,
      });
    }
  });
});

describe("SessionRouter model readiness", () => {
  it("passes booleans through and leaves legacy or malformed values undefined", async () => {
    const messenger = { request: vi.fn() };
    const router = new SessionRouter(messenger as never, () => undefined);
    for (const [modelReady, expected] of [[true, true], [false, false], [undefined, undefined], ["false", undefined]] as const) {
      messenger.request.mockResolvedValue({ success: true, payload: { sessionId: "s", modelReady } });
      expect((await router.getState("s")).modelReady).toBe(expected);
    }
  });
});

describe("SessionRouter session files", () => {
  const payload = {sessionId:"s",sourceTurnId:"u",files:[{path:"/a",status:"modified",added:1,removed:1,restorable:true}]};
  it("validates list identity and entries rather than silently dropping invalid files", async () => {
    const messenger={request:vi.fn().mockResolvedValue({sessionId:"s",success:true,payload})};
    const router=new SessionRouter(messenger as never,()=>undefined);
    await expect(router.getSessionFiles("s")).resolves.toEqual(payload);
    expect(messenger.request).toHaveBeenCalledWith({type:"get_session_files",sessionId:"s"});
    messenger.request.mockResolvedValueOnce({success:true,sessionId:"other",payload});
    await expect(router.getSessionFiles("s")).rejects.toThrow("mismatch");
    messenger.request.mockResolvedValueOnce({success:true,sessionId:"s",payload:{...payload,files:[{...payload.files[0],added:-1}]}});
    await expect(router.getSessionFiles("s")).rejects.toThrow("entry");
  });
  it("keeps against the current source and validates the new source and session", async () => {
    const messenger = { request: vi.fn().mockResolvedValue({ sessionId: "s", success: true, payload: { sessionId: "s", sourceTurnId: "keep-1" } }) };
    const router = new SessionRouter(messenger as never, () => undefined);
    await expect(router.keepSessionFiles("s", "u")).resolves.toEqual({ sessionId: "s", sourceTurnId: "keep-1" });
    expect(messenger.request).toHaveBeenCalledWith({ type: "keep_session_files", sessionId: "s", sourceTurnId: "u" });
    for (const sourceTurnId of [null, "", "u"]) {
      messenger.request.mockResolvedValueOnce({ sessionId: "s", success: true, payload: { sessionId: "s", sourceTurnId } });
      await expect(router.keepSessionFiles("s", "u")).rejects.toThrow("Invalid");
    }
    messenger.request.mockResolvedValueOnce({ sessionId: "other", success: true, payload: { sessionId: "s", sourceTurnId: "keep-2" } });
    await expect(router.keepSessionFiles("s", "u")).rejects.toThrow("mismatch");
    messenger.request.mockResolvedValueOnce({ sessionId: "s", success: true, payload: { ...payload, files: [{ ...payload.files[0], blockedReason: "head_moved" }] } });
    await expect(router.getSessionFiles("s")).rejects.toThrow("entry");
  });
  it("binds baseline and restore payloads to the exact turn/path", async () => {
    const messenger={request:vi.fn().mockResolvedValue({sessionId:"s",success:true,payload:{sessionId:"s",sourceTurnId:"u",path:"/a",existed:true,text:"before"}})};
    const router=new SessionRouter(messenger as never,()=>undefined);
    expect((await router.getSessionFileBaseline("s","u","/a")).text).toBe("before");
    expect(messenger.request).toHaveBeenCalledWith({type:"get_session_file_baseline",sessionId:"s",sourceTurnId:"u",path:"/a"});
    messenger.request.mockResolvedValueOnce({sessionId:"s",success:true,payload:{sessionId:"s",sourceTurnId:"wrong",restored:["/a"]}});
    await expect(router.restoreSessionFiles("s","u",["/a"])).rejects.toThrow("Invalid");
    messenger.request.mockResolvedValueOnce({sessionId:"s",success:false,error:"restore_failed",payload:{path:"/a",reason:"disk full"}});
    await expect(router.restoreSessionFiles("s","u",["/a"])).rejects.toThrow("restore_failed: /a: disk full");
  });
});

describe("SessionRouter shared slash commands", () => {
  it("sends original text and session identity with a ten-minute wait", async () => {
    const messenger = {request:vi.fn().mockResolvedValue({success:true, payload:{ok:true, text:"done"}})};
    const router = new SessionRouter(messenger as never, () => "/workspace");
    const text = "  /install './folder with space' agent\n";
    await expect(router.runSlashCommand("s1", text)).resolves.toEqual({ok:true, text:"done"});
    expect(messenger.request).toHaveBeenCalledWith({type:"run_slash_command", sessionId:"s1", text}, 600_000);
  });
  it("preserves usage errors and rejects invalid payloads or a transport-level busy", async () => {
    const text = "用法";
    const messenger = {request:vi.fn().mockResolvedValue({success:true, payload:{ok:false, text}})};
    const router = new SessionRouter(messenger as never, () => undefined);
    await expect(router.runSlashCommand("s1", "/install")).resolves.toEqual({ok:false, text});
    messenger.request.mockResolvedValueOnce({success:true, payload:{ok:"true", text:"bad"}});
    await expect(router.runSlashCommand("s1", "/reload")).rejects.toThrow("payload is invalid");
    messenger.request.mockResolvedValueOnce({success:false, error:"busy"});
    await expect(router.runSlashCommand("s1", "/reload")).rejects.toThrow("busy");
  });
});

describe("SessionRouter checkpoint methods", () => {
  it("parses listCheckpoints payloads", async () => {
    const messenger = {
      request: vi.fn().mockResolvedValue({
        payload: {
          checkpoints: [
            {
              changedFiles: ["src/app.ts"],
              createdAt: "2026-07-12T12:00:00Z",
              id: "ck-1",
              kind: "turn_end",
              label: null,
              messageAnchor: "assistant-1",
              sessionId: "s1",
            },
          ],
          sessionId: "s1",
        },
        success: true,
      }),
    };
    const router = new SessionRouter(messenger as never, () => "/workspace");

    await expect(router.listCheckpoints("s1")).resolves.toEqual({
      checkpoints: [
        {
          changedFiles: ["src/app.ts"],
          createdAt: "2026-07-12T12:00:00Z",
          id: "ck-1",
          kind: "turn_end",
          label: null,
          messageAnchor: "assistant-1",
        },
      ],
      sessionId: "s1",
    });
    expect(messenger.request).toHaveBeenCalledWith(
      expect.objectContaining({
        sessionId: "s1",
        type: "list_checkpoints",
      }),
    );
  });

  it("parses restoreCheckpoint payloads with revertFiles", async () => {
    const messenger = {
      request: vi.fn().mockResolvedValue({
        payload: {
          changedPaths: ["src/app.ts"],
          checkpointId: "ck-2",
          createdAt: "2026-07-12T12:05:00Z",
          dryRun: false,
          kind: "turn_end",
          label: "after edit",
          messageAnchor: "assistant-2",
          reloadedPlanId: "plan-1",
          restoredPaths: ["src/app.ts"],
          revertFiles: false,
          sessionId: "s2",
          summary: " src/app.ts | 2 +-\n 1 file changed, 1 insertion(+), 1 deletion(-)\n",
          transcriptTruncated: true,
          warnings: ["other sessions also changed this file"],
        },
        success: true,
      }),
    };
    const router = new SessionRouter(messenger as never, () => "/workspace");

    await expect(router.restoreCheckpoint("s2", "ck-2", false)).resolves.toEqual({
      changedPaths: ["src/app.ts"],
      checkpointId: "ck-2",
      createdAt: "2026-07-12T12:05:00Z",
      dryRun: false,
      kind: "turn_end",
      label: "after edit",
      messageAnchor: "assistant-2",
      reloadedPlanId: "plan-1",
      restoredPaths: ["src/app.ts"],
      revertFiles: false,
      sessionId: "s2",
      summary: " src/app.ts | 2 +-\n 1 file changed, 1 insertion(+), 1 deletion(-)\n",
      transcriptTruncated: true,
      warnings: ["other sessions also changed this file"],
    });
    expect(messenger.request).toHaveBeenCalledWith(
      expect.objectContaining({
        checkpointId: "ck-2",
        revertFiles: false,
        sessionId: "s2",
        type: "restore_checkpoint",
      }),
    );
  });

  it("sends compact and validates its usage report", async () => {
    const messenger = {
      request: vi.fn().mockResolvedValue({
        payload: {
          afterUsageRatio: 0.21,
          beforeUsageRatio: 0.93,
          coveredMessageCount: 42,
        },
        success: true,
      }),
    };
    const router = new SessionRouter(messenger as never, () => "/workspace");

    await expect(router.compact("s1")).resolves.toEqual({
      afterUsageRatio: 0.21,
      beforeUsageRatio: 0.93,
      coveredMessageCount: 42,
    });
    expect(messenger.request).toHaveBeenCalledWith(
      expect.objectContaining({ sessionId: "s1", type: "compact" }),
    );
  });
});
