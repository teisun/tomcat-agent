import { describe, expect, it } from "vitest";
import { applySessionPatchFrame } from "./statePatch";

import type {
  WebviewSessionSnapshot,
  WebviewSessionTab,
  WebviewStateSnapshot,
} from "./types";
import {
  mergeSessionViewSnapshot,
  reconcileStateSnapshot,
} from "./stateReconcile";

function sessionTab(sessionId: string, overrides: Partial<WebviewSessionTab> = {}): WebviewSessionTab {
  return {
    busy: false,
    isCurrent: sessionId === "s1",
    ownedByThisFrontend: true,
    sessionId,
    title: sessionId,
    updatedAt: 1,
    ...overrides,
  };
}

function session(
  sessionId: string,
  timelineText: string[],
  overrides: Partial<WebviewSessionSnapshot> = {},
): WebviewSessionSnapshot {
  return {
    activePlan: null,
    agentMode: "chat",
    busy: false,
    checkpoints: [],
    contextRatio: null,
    hasMoreHistory: false,
    historyLoading: false,
    model: "gpt-5.4",
    ownedByThisFrontend: true,
    pendingAttachments: [],
    planTodos: [],
    sessionId,
    sessionTodos: [],
    thinkingLevel: "high",
    timeline: timelineText.map((text, index) => ({
      id: `${sessionId}-m${index + 1}`,
      kind: index % 2 === 0 ? "user" : "assistant",
      text,
      type: "message" as const,
    })),
    ...overrides,
  };
}

function snapshot(): WebviewStateSnapshot {
  return {
    activeSessionId: "s1",
    availableModelCapabilities: {},
    availableModelReasoningLevels: {},
    availableModels: ["gpt-5.4"],
    modelAdminSupported: false,
    ready: true,
    sessions: [sessionTab("s1"), sessionTab("s2")],
    sessionViews: {
      s1: session("s1", ["hello", "world"]),
      s2: session("s2", ["other"]),
    },
  };
}

function review(id: string, summary = "Looks good") {
  return {
    findings: [],
    id,
    planId: "plan-1",
    reviewAttemptId: `${id}:attempt-1`,
    status: "done" as const,
    summary,
    type: "review" as const,
    verdict: "pass" as const,
  };
}

describe("stateReconcile", () => {
  it("propagates changes to just the working directory or its availability", () => {
    const before = snapshot();
    const next = snapshot();
    next.sessionViews.s1.cwd = "/job";
    const active = reconcileStateSnapshot(before, next);
    expect(active.sessionViews.s1.cwd).toBe("/job");
    const removed = snapshot();
    Object.assign(removed.sessionViews.s1, { cwd: "/job", cwdMissing: true });
    expect(reconcileStateSnapshot(active, removed).sessionViews.s1.cwdMissing).toBe(true);
  });
  it("keeps a usage-only refresh isolated and reuses an identical snapshot", () => {
    const previous = snapshot();
    const usage = { session: { input_tokens: 200, output_tokens: 40 }, lastTurn: { input: 200, output: 40, complete: true } };
    const next = mergeSessionViewSnapshot(previous, { sessionId: "s1", view: { ...previous.sessionViews.s1, usage } });
    expect(next.sessionViews.s1.usage).toEqual(usage);
    expect(next.sessionViews.s2).toBe(previous.sessionViews.s2);
    expect(reconcileStateSnapshot(next, structuredClone(next))).toBe(next);
  });

  it("updates and clears live attempts through full and session frames without changing the transcript", () => {
    for (const mode of ["full", "session"]) {
      let state = snapshot();
      const timeline = state.sessionViews.s1.timeline;
      for (const requestRetry of [{ attempt: 2, maxAttempts: 10 }, { attempt: 3, maxAttempts: 10 }, undefined]) {
        const view = { ...state.sessionViews.s1, requestRetry };
        state = mode === "full"
          ? reconcileStateSnapshot(state, { ...state, sessionViews: { ...state.sessionViews, s1: view } })
          : mergeSessionViewSnapshot(state, { sessionId: "s1", view });
        expect(state.sessionViews.s1.requestRetry).toEqual(requestRetry);
        expect(state.sessionViews.s1.timeline).toBe(timeline);
        expect(reconcileStateSnapshot(state, structuredClone(state))).toBe(state);
      }
    }
  });

  it("clears a cancelled question deadline without a timeline change", () => {
    const previous = snapshot();
    const view = previous.sessionViews.s1;
    view.questionDeadlines = { question: 12345 };
    const next = mergeSessionViewSnapshot(previous, { sessionId: "s1", view: { ...view, questionDeadlines: {} } });
    expect(next.sessionViews.s1.questionDeadlines).toEqual({});
  });

  it("publishes and removes only the session-level countdown, preserving timeline references and patches", () => {
    const previous = snapshot();
    const next = snapshot();
    next.sessionViews.s1.errorRecovery = { errorId: "error-1", dueAt: 12345 };
    for (const scheduled of [reconcileStateSnapshot(previous, next), mergeSessionViewSnapshot(previous, { sessionId: "s1", view: next.sessionViews.s1 })]) {
      expect(scheduled.sessionViews.s1.errorRecovery).toEqual(next.sessionViews.s1.errorRecovery);
      expect(scheduled.sessionViews.s1.timeline).toBe(previous.sessionViews.s1.timeline);
      expect(reconcileStateSnapshot(scheduled, structuredClone(scheduled))).toBe(scheduled);
      const cleared = mergeSessionViewSnapshot(scheduled, { sessionId: "s1", view: previous.sessionViews.s1 });
      expect(cleared.sessionViews.s1.errorRecovery).toBeUndefined();
      expect(cleared.sessionViews.s1.timeline).toBe(previous.sessionViews.s1.timeline);
      for (const state of [scheduled, cleared]) {
        const patch = applySessionPatchFrame(state, { sessionId: "s1", ops: [{ type: "appendText", id: "s1-m2", text: " delta" }] });
        expect(patch.ok).toBe(true);
        if (patch.ok) expect(patch.state.sessionViews.s1.errorRecovery).toEqual(state.sessionViews.s1.errorRecovery);
      }
    }
  });

  it("publishes access and provenance changes even without a timeline change", () => {
    const previous = snapshot();
    const next = snapshot();
    next.sessionViews.s1.access = "observe";
    next.sessionViews.s1.origin = { kind: "acp", clientName: "paperclip" };
    for (const result of [reconcileStateSnapshot(previous, next), mergeSessionViewSnapshot(previous, { sessionId: "s1", view: next.sessionViews.s1 })]) {
      expect(result.sessionViews.s1.access).toBe("observe");
      expect(result.sessionViews.s1.origin).toEqual(next.sessionViews.s1.origin);
      expect(result.sessionViews.s1.timeline).toBe(previous.sessionViews.s1.timeline);
    }
    const changedOrigin = structuredClone(next);
    changedOrigin.sessionViews.s1.origin = { kind: "acp", clientName: null };
    expect(reconcileStateSnapshot(next, changedOrigin).sessionViews.s1.origin?.clientName).toBeNull();
  });

  it("updates and clears the current host without changing access or the timeline", () => {
    for (const mode of ["full", "session"]) {
      let state = snapshot();
      state.sessionViews.s1.access = "observe";
      state.sessionViews.s1.origin = { kind: "acp", clientName: "original host" };
      const timeline = state.sessionViews.s1.timeline;
      for (const controllerName of ["first host", "second host", null]) {
        const view = { ...state.sessionViews.s1, controllerName };
        state = mode === "full"
          ? reconcileStateSnapshot(state, { ...state, sessionViews: { ...state.sessionViews, s1: view } })
          : mergeSessionViewSnapshot(state, { sessionId: "s1", view });
        expect(state.sessionViews.s1.controllerName).toBe(controllerName);
        expect(state.sessionViews.s1.timeline).toBe(timeline);
        expect(reconcileStateSnapshot(state, structuredClone(state))).toBe(state);
      }
    }
  });

  it("returns the previous state when the full snapshot is structurally unchanged", () => {
    const previous = snapshot();
    const reconciled = reconcileStateSnapshot(previous, snapshot());

    expect(reconciled).toBe(previous);
  });

  it("propagates a connection-status change when both states are not ready", () => {
    const previous: WebviewStateSnapshot = {
      ...snapshot(),
      connectionStatus: "reconnecting",
      ready: false,
    };
    const next: WebviewStateSnapshot = {
      ...snapshot(),
      connectionStatus: "degraded",
      ready: false,
    };

    const reconciled = reconcileStateSnapshot(previous, next);

    expect(reconciled).not.toBe(previous);
    expect(reconciled.connectionStatus).toBe("degraded");
  });

  it.each<Partial<WebviewStateSnapshot>>([
    { pinSupported: true }, { deleteSupported: true }, { locale: "zh-CN" },
  ])("propagates locale and session feature changes alone: %j", (patch) => {
    const previous = snapshot();
    const next = reconcileStateSnapshot(previous, { ...snapshot(), ...patch });
    expect(next).not.toBe(previous);
    expect(next).toMatchObject(patch);
    expect(next.sessionViews.s1).toBe(previous.sessionViews.s1);
  });

  it("publishes and clears session actions without requiring a timeline change", () => {
    const previous = snapshot();
    const feedback = { id: "delete-rejected", code: "busy" as const };
    const next = reconcileStateSnapshot(previous, { ...snapshot(), sessionActionFeedback: feedback });
    expect(next).not.toBe(previous);
    expect(next.sessionActionFeedback).toEqual(feedback);
    expect(next.sessionViews.s1).toBe(previous.sessionViews.s1);
    expect(reconcileStateSnapshot(next, { ...snapshot(), sessionActionFeedback: { ...feedback } })).toBe(next);
    const cleared = reconcileStateSnapshot(next, { ...snapshot(), sessionActionFeedback: null });
    expect(cleared).not.toBe(next);
    expect(cleared.sessionActionFeedback).toBeNull();
  });

  it("keeps deleting state changes in full and per-session frames", () => {
    const previous = snapshot();
    const next = snapshot();
    next.sessionViews.s1.deleting = true;
    for (const result of [reconcileStateSnapshot(previous, next), mergeSessionViewSnapshot(previous, { sessionId: "s1", view: next.sessionViews.s1 })]) {
      expect(result.sessionViews.s1.deleting).toBe(true);
      expect(result.sessionViews.s1.timeline).toBe(previous.sessionViews.s1.timeline);
    }
  });

  it("keeps a session draft change when everything else is unchanged", () => {
    const previous = snapshot();
    const next = snapshot();
    next.sessionViews.s2.composerDraft = {
      segments: [{ text: "B draft", type: "text" }],
      text: "B draft",
    };

    const full = reconcileStateSnapshot(previous, next);
    const single = mergeSessionViewSnapshot(previous, {
      sessionId: "s2",
      view: next.sessionViews.s2,
    });

    expect(full.sessionViews.s2).not.toBe(previous.sessionViews.s2);
    expect(full.sessionViews.s2.composerDraft?.text).toBe("B draft");
    expect(single.sessionViews.s2).not.toBe(previous.sessionViews.s2);
    expect(single.sessionViews.s2.composerDraft?.text).toBe("B draft");
  });

  it("reuses unchanged timeline entries and untouched sessions", () => {
    const previous = snapshot();
    const next = snapshot();
    const previousMessage = next.sessionViews.s1.timeline[1];
    if (previousMessage?.type !== "message") {
      throw new Error("Expected a message timeline item");
    }
    next.sessionViews.s1.timeline[1] = {
      ...previousMessage,
      text: "updated",
    };

    const reconciled = reconcileStateSnapshot(previous, next);

    expect(reconciled.sessionViews.s1.timeline[0]).toBe(
      previous.sessionViews.s1.timeline[0],
    );
    expect(reconciled.sessionViews.s1.timeline[1]).not.toBe(
      previous.sessionViews.s1.timeline[1],
    );
    expect(reconciled.sessionViews.s2).toBe(previous.sessionViews.s2);
    expect(reconciled.sessions).toBe(previous.sessions);
  });

  it("keeps order-only timeline updates while reusing unchanged entries", () => {
    const previous = snapshot();
    const next = snapshot();
    next.sessionViews.s1.timeline.reverse();
    for (const reconciled of [
      reconcileStateSnapshot(previous, next),
      mergeSessionViewSnapshot(previous, { sessionId: "s1", view: next.sessionViews.s1 }),
    ]) {
      expect(reconciled.sessionViews.s1.timeline.map(item => item.id)).toEqual(["s1-m2", "s1-m1"]);
      expect(reconciled.sessionViews.s1.timeline[0]).toBe(previous.sessionViews.s1.timeline[1]);
      expect(reconciled.sessionViews.s1.timeline[1]).toBe(previous.sessionViews.s1.timeline[0]);
      expect(reconciled.sessionViews.s2).toBe(previous.sessionViews.s2);
    }
  });

  it("only swaps the streaming tail reference when the tail text changes", () => {
    const previous = snapshot();
    const next = snapshot();
    next.sessionViews.s1.timeline.push({
      id: "s1-m3",
      kind: "assistant",
      text: "tail",
      type: "message",
    });
    const previousWithTail = reconcileStateSnapshot(previous, next);

    const nextDelta = snapshot();
    nextDelta.sessionViews.s1.timeline.push({
      id: "s1-m3",
      kind: "assistant",
      text: "tail + delta",
      type: "message",
    });

    const reconciled = reconcileStateSnapshot(previousWithTail, nextDelta);

    expect(reconciled.sessionViews.s1.timeline[0]).toBe(
      previousWithTail.sessionViews.s1.timeline[0],
    );
    expect(reconciled.sessionViews.s1.timeline[1]).toBe(
      previousWithTail.sessionViews.s1.timeline[1],
    );
    expect(reconciled.sessionViews.s1.timeline[2]).not.toBe(
      previousWithTail.sessionViews.s1.timeline[2],
    );
  });

  it("preserves surviving references when entries are removed", () => {
    const previous = snapshot();
    previous.sessionViews.s1.timeline.push({
      id: "s1-m3",
      kind: "assistant",
      text: "tail",
      type: "message",
    });
    const removed = snapshot();
    removed.sessionViews.s1.timeline = [
      removed.sessionViews.s1.timeline[0],
      {
        id: "s1-m3",
        kind: "assistant",
        text: "tail",
        type: "message",
      },
    ];

    const reconciled = reconcileStateSnapshot(previous, removed);

    expect(reconciled.sessionViews.s1.timeline).toHaveLength(2);
    expect(reconciled.sessionViews.s1.timeline[0]).toBe(
      previous.sessionViews.s1.timeline[0],
    );
    expect(reconciled.sessionViews.s1.timeline[1]).toBe(
      previous.sessionViews.s1.timeline[2],
    );
  });

  it("uses type-prefixed keys so review rows do not collide with other item kinds", () => {
    const previous = snapshot();
    previous.sessionViews.s1.timeline = [
      {
        id: "shared-1",
        kind: "assistant",
        text: "message",
        type: "message",
      },
      review("shared-1"),
    ];
    const next = snapshot();
    next.sessionViews.s1.timeline = [
      {
        id: "shared-1",
        kind: "assistant",
        text: "message",
        type: "message",
      },
      review("shared-1"),
    ];

    const reconciled = reconcileStateSnapshot(previous, next);

    expect(reconciled.sessionViews.s1.timeline[0]).toBe(
      previous.sessionViews.s1.timeline[0],
    );
    expect(reconciled.sessionViews.s1.timeline[1]).toBe(
      previous.sessionViews.s1.timeline[1],
    );
  });

  it("merges one sessionView without disturbing sibling sessions or tabs", () => {
    const previous = snapshot();
    const nextSession = session("s2", ["other", "delta"], { busy: true });
    const nextTab = sessionTab("s2", { busy: true, updatedAt: 2 });

    const merged = mergeSessionViewSnapshot(previous, {
      sessionId: "s2",
      tab: nextTab,
      view: nextSession,
    });

    expect(merged.sessionViews.s1).toBe(previous.sessionViews.s1);
    expect(merged.sessions[0]).toBe(previous.sessions[0]);
    expect(merged.sessionViews.s2).not.toBe(previous.sessionViews.s2);
    expect(merged.sessions[1]).not.toBe(previous.sessions[1]);
    expect(merged.sessionViews.s2.timeline).toHaveLength(2);
    expect(merged.sessions[1]).toMatchObject({ busy: true, updatedAt: 2 });
  });

  it("returns the previous state when a sessionView is structurally unchanged", () => {
    const previous = snapshot();
    const merged = mergeSessionViewSnapshot(previous, {
      sessionId: "s1",
      tab: sessionTab("s1"),
      view: session("s1", ["hello", "world"]),
    });

    expect(merged).toBe(previous);
  });
});
