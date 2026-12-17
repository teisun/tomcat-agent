import { describe, expect, it } from "vitest";

import {
  coerceContextSearchResultEvent,
  isHostToWebviewFrame,
  isWebviewIntent,
  PendingMessageTracker,
  THINKING_LEVELS,
} from "../protocol";

describe("shared slash intents", () => {
  it("accepts only the parameterless Multica intent", () => {
    const intent = {type:"enableMultica",messageId:"local"};
    expect(isWebviewIntent(intent)).toBe(true);
    expect(isWebviewIntent({...intent,data:{args:["disable"]}})).toBe(false);
  });
  it.each([{text:"/reload",sessionId:"s1"},{text:"/install './p' agent",sessionId:null},{text:"/reload"}])("accepts a text-only command shape: %j", (data) => {
    expect(isWebviewIntent({type:"runSlashCommand",messageId:"slash-1",data})).toBe(true);
  });
  it.each([{}, {text:42}, {text:"/reload",sessionId:42}, null])("rejects malformed data: %j", (data) => {
    expect(isWebviewIntent({type:"runSlashCommand",messageId:"slash-1",data})).toBe(false);
  });
});

describe("webview protocol helpers", () => {
  it("accepts parameterless liveness frames with the normal message envelope", () => {
    expect(isWebviewIntent({ type: "pong", messageId: "pong-1" })).toBe(true);
    expect(isWebviewIntent({ type: "pong" })).toBe(false);
    expect(isHostToWebviewFrame({ channel: "event", content: { type: "ping" }, messageId: "ping-1" })).toBe(true);
  });

  it("accepts a bounded webview crash report", () => {
    expect(
      isWebviewIntent({
        data: {
          message: "render exploded",
          stack: "Error: render exploded",
        },
        messageId: "webview-error-1",
        type: "webviewError",
      }),
    ).toBe(true);
    expect(
      isWebviewIntent({
        data: { stack: "missing message" },
        messageId: "webview-error-invalid",
        type: "webviewError",
      }),
    ).toBe(false);
  });

  it("accepts the HTML-only fallback snapshot after App unmounts", () => {
    expect(
      isWebviewIntent({
        data: { html: '<main data-testid="webview-error-fallback"></main>' },
        messageId: "webview-error-fallback-snapshot-1",
        type: "__test.dom_fallback_snapshot",
      }),
    ).toBe(true);
    expect(
      isWebviewIntent({
        data: {},
        messageId: "webview-error-fallback-snapshot-invalid",
        type: "__test.dom_fallback_snapshot",
      }),
    ).toBe(false);
  });

  it("accepts valid host and webview frames", () => {
    expect(
      isHostToWebviewFrame({
        channel: "event",
        content: {
          reference: {
            kind: "selection",
            label: "app.ts:1-2",
            lineEnd: 2,
            lineStart: 1,
            path: "app.ts",
            text: "const x = 1;",
            type: "reference",
          },
          sessionId: "s1",
          type: "insertReference",
        },
        messageId: "event-1",
      }),
    ).toBe(true);
    expect(
      isHostToWebviewFrame({
        channel: "event",
        content: {
          references: [
            {
              kind: "file",
              label: "app.ts",
              lineEnd: null,
              lineStart: null,
              path: "app.ts",
              text: null,
              type: "reference",
            },
            {
              kind: "file",
              label: "folder/",
              lineEnd: null,
              lineStart: null,
              path: "folder/",
              text: null,
              type: "reference",
            },
          ],
          sessionId: "s1",
          type: "insertReferences",
        },
        messageId: "event-batch-1",
      }),
    ).toBe(true);
    expect(
      isHostToWebviewFrame({
        channel: "sessionView",
        content: {
          sessionId: "s1",
          view: {
            busy: false,
            ownedByThisFrontend: true,
            pendingAttachments: [],
            planTodos: [],
            sessionId: "s1",
            sessionTodos: [],
            timeline: [],
          },
        },
        messageId: "session-view-1",
      }),
    ).toBe(true);
    expect(
      isHostToWebviewFrame({
        channel: "sessionPatch",
        content: {
          ops: [{ id: "m1", text: "hello", type: "appendText" }],
          seq: 1,
          sessionId: "s1",
        },
        messageId: "session-patch-1",
      }),
    ).toBe(true);

    expect(
      isWebviewIntent({
        data: {
          sessionId: "s1",
        },
        messageId: "pick-1",
        type: "pickContext",
      }),
    ).toBe(true);

    expect(
      isWebviewIntent({
        data: { paths: ["src/app.ts", "src"], requestId: "paths-1" },
        messageId: "resolve-paths-1",
        type: "resolvePaths",
      }),
    ).toBe(true);
    expect(
      isWebviewIntent({
        data: { href: "https://example.com/docs" },
        messageId: "open-link-1",
        type: "openLink",
      }),
    ).toBe(true);
    expect(
      isWebviewIntent({
        data: { sessionId: "s1" },
        messageId: "compact-1",
        type: "compact",
      }),
    ).toBe(true);

    expect(
      isWebviewIntent({
        data: {
          cwd: "/workspace",
          operationId: "fork-op-1",
          segments: [
            { text: "Inspect ", type: "text" },
            { kind: "file", label: "app.ts", path: "app.ts", type: "reference" },
          ],
          sourceSessionId: "s1",
          text: "Inspect app.ts",
        },
        messageId: "fork-1",
        type: "forkSession",
      }),
    ).toBe(true);

    expect(
      isWebviewIntent({
        data: {
          segments: [
            { text: "Inspect ", type: "text" },
            {
              kind: "file",
              label: "app.ts",
              path: "app.ts",
              type: "reference",
            },
          ],
          text: "Inspect app.ts",
        },
        messageId: "prompt-1",
        type: "prompt",
      }),
    ).toBe(true);

    expect(
      isWebviewIntent({
        data: {
          sessionId: "s1",
          uris: ["file:///workspace/app.ts"],
        },
        messageId: "drop-1",
        type: "resolveDrop",
      }),
    ).toBe(true);

    expect(
      isWebviewIntent({
        data: {
          files: [
            {
              dataBase64: "UERG",
              filename: "brief.pdf",
              mimeType: "application/pdf",
            },
          ],
          sessionId: "s1",
        },
        messageId: "attach-1",
        type: "attachFiles",
      }),
    ).toBe(true);

    expect(
      isWebviewIntent({
        data: {
          kind: "file",
          query: "app",
          requestId: "req-1",
          sessionId: "s1",
        },
        messageId: "search-1",
        type: "searchContext",
      }),
    ).toBe(true);

    expect(
      isWebviewIntent({
        data: {
          route: "models",
        },
        messageId: "settings-1",
        type: "openSettings",
      }),
    ).toBe(true);

    expect(
      isWebviewIntent({
        data: {
          sessionId: "s1",
          toolCallId: "tool-1",
        },
        messageId: "open-diff-1",
        type: "openDiff",
      }),
    ).toBe(true);
    expect(
      isWebviewIntent({
        data: {
          sessionId: "s1",
        },
        messageId: "resync-session-1",
        type: "resyncSessionView",
      }),
    ).toBe(true);
  });

  it.each([
    { toolCallId: "tool-1" },
    { sessionId: null, toolCallId: "tool-1" },
    { sessionId: 1, toolCallId: "tool-1" },
    { sessionId: "s1" },
    { sessionId: "s1", toolCallId: null },
  ])("rejects openDiff without an explicit session and tool identity: %j", (data) => {
    expect(isWebviewIntent({ data, messageId: "open-diff-invalid", type: "openDiff" })).toBe(false);
  });

  it("strictly rejects malformed or oversized draft fork captures", () => {
    const base = {
      cwd: "/workspace",
      operationId: "fork-op",
      segments: [{ text: "draft", type: "text" }],
      sourceSessionId: "s1",
      text: "draft",
    };
    for (const data of [
      { ...base, operationId: "" },
      { ...base, sourceSessionId: "" },
      { ...base, text: "x".repeat(1024 * 1024 + 1) },
      { ...base, segments: [{ bytes: "raw", type: "image" }] },
      { ...base, cwd: 42 },
    ]) {
      expect(isWebviewIntent({ data, messageId: "fork-bad", type: "forkSession" })).toBe(false);
    }
  });

  it("accepts every supported thinking level from the shared source of truth", () => {
    for (const level of THINKING_LEVELS) {
      expect(
        isWebviewIntent({
          data: {
            level,
            modelId: "claude-4.6-sonnet",
            sessionId: "s1",
          },
          messageId: `thinking-${level}`,
          type: "setThinkingLevel",
        }),
      ).toBe(true);
    }
  });

  it("rejects malformed intents", () => {
    expect(
      isWebviewIntent({
        data: { paths: ["src/app.ts", 42], requestId: "paths-bad" },
        messageId: "resolve-paths-bad",
        type: "resolvePaths",
      }),
    ).toBe(false);
    expect(
      isWebviewIntent({
        data: {},
        messageId: "search-missing",
        type: "searchContext",
      }),
    ).toBe(false);
    expect(
      isWebviewIntent({
        data: {
          kind: "folder",
          query: "app",
          requestId: "req-2",
        },
        messageId: "search-bad-kind",
        type: "searchContext",
      }),
    ).toBe(false);
    expect(
      isWebviewIntent({
        data: {},
        messageId: "legacy-pick-1",
        type: "pickAttachment",
      }),
    ).toBe(false);
    expect(
      isWebviewIntent({
        data: {},
        messageId: "prompt-1",
        type: "prompt",
      }),
    ).toBe(false);
    expect(
      isWebviewIntent({
        data: {
          segments: [
            {
              kind: "file",
              label: 123,
              path: "app.ts",
              type: "reference",
            },
          ],
          text: "bad",
        },
        messageId: "prompt-2",
        type: "prompt",
      }),
    ).toBe(false);
    expect(
      isWebviewIntent({
        data: {
          level: "ultra",
          modelId: "claude-4.6-sonnet",
          sessionId: "s1",
        },
        messageId: "thinking-bad-level",
        type: "setThinkingLevel",
      }),
    ).toBe(false);
    expect(
      isWebviewIntent({
        data: {
          uris: ["file:///workspace/app.ts", 42],
        },
        messageId: "drop-2",
        type: "resolveDrop",
      }),
    ).toBe(false);
    expect(
      isWebviewIntent({
        data: {
          files: [
            {
              dataBase64: "AA==",
              filename: "archive.zip",
              mimeType: "application/zip",
            },
          ],
          sessionId: "s1",
        },
        messageId: "attach-bad-mime",
        type: "attachFiles",
      }),
    ).toBe(false);
    expect(
      isHostToWebviewFrame({
        channel: "state",
        content: null,
        messageId: "state-1",
      }),
    ).toBe(false);
  });

  it("filters malformed context search matches before the frontend consumes them", () => {
    expect(
      coerceContextSearchResultEvent({
        matches: [],
        query: "app",
        truncated: false,
        type: "contextSearchResult",
      }),
    ).toBeNull();

    expect(
      coerceContextSearchResultEvent({
        matches: [
          {
            description: "src",
            reference: {
              kind: "file",
              label: "app.ts",
              path: "src/app.ts",
              type: "reference",
            },
          },
          {
            description: "src",
            reference: {
              kind: "file",
              label: 123,
              path: "src/bad.ts",
              type: "reference",
            },
          },
          {
            description: 42,
            reference: {
              kind: "file",
              label: "also-bad.ts",
              path: "src/also-bad.ts",
              type: "reference",
            },
          },
        ],
        query: "app",
        requestId: "req-3",
        truncated: false,
        type: "contextSearchResult",
        workspaceAvailable: true,
      }),
    ).toEqual({
      matches: [
        {
          description: "src",
          reference: {
            kind: "file",
            label: "app.ts",
            path: "src/app.ts",
            type: "reference",
          },
        },
      ],
      query: "app",
      requestId: "req-3",
      truncated: false,
      type: "contextSearchResult",
      workspaceAvailable: true,
    });
  });

  it("drops unknown pending message ids", async () => {
    const tracker = new PendingMessageTracker<string>();
    const pending = tracker.create("known", 1_000);

    expect(tracker.resolve("unknown", "ignored")).toBe(false);
    expect(tracker.resolve("known", "done")).toBe(true);
    await expect(pending).resolves.toBe("done");
  });
});
