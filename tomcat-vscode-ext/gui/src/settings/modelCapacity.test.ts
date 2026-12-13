import { describe, expect, it } from "vitest";
import { capacity, suggestion, tokenCount } from "./modelCapacity";
import type { SettingsModelView } from "../../../src/shared/settingsProtocol";

const defaults = {
  contextWindowFallback: 400000,
  outputReserveTokens: 128000,
  anthropicMaxOutputTokens: 32000,
  estimateCap: 128000,
  estimateDivisor: 4,
};
const model: SettingsModelView = {
  id: "test",
  provider: "fixture",
  api: "openai",
  apiKeyEnv: "KEY",
  keyPresent: true,
  source: "builtin",
  capabilities: { files: false, tools: true, vision: false, reasoning: true },
  contextWindow: 400000,
  defaultContextWindow: 400000,
  contextWindowOverridden: false,
  maxOutputTokens: 32000,
  defaultMaxOutputTokens: 32000,
  outputOverridden: false,
  useGlobalOutputReserve: true,
};

describe("capacity editor arithmetic", () => {
  it("parses exact decimal units without rounding or exponent syntax", () => {
    expect(["128k", "1M", "1.05M", "65536", "1048576", "4294967295", "1.000001M"].map(tokenCount)).toEqual([
      128000, 1000000, 1050000, 65536, 1048576, 4294967295, 1000001,
    ]);
    for (const value of ["", "0", "-1", "1e3", "1.3", "1.0001K", "4294967296", "1M/2M"])
      expect(tokenCount(value)).toBeUndefined();
  });
  it("distinguishes inheritance, legacy values and explicit re-selection", () => {
    expect(capacity(model, model.api, defaults, { window: "1M" }).fields).toEqual({
      contextWindow: 1000000,
      contextWindowOptions: null,
      maxOutputTokens: null,
    });
    const old = { ...model, outputOverridden: true };
    expect(capacity(old, model.api, defaults, { window: "1M" }).input).toBe(872000);
    expect(capacity(old, model.api, defaults, { window: "1M", output: "32K" }).input).toBe(968000);
    expect(
      capacity(
        { ...model, defaultMaxOutputTokens: null, maxOutputTokens: null },
        model.api,
        { ...defaults, outputReserveTokens: 0 },
        { window: "1M" },
      ).reserve,
    ).toBe(128000);
    expect(capacity(model, model.api, defaults, { output: null }).fields).toMatchObject({
      maxOutputTokens: null,
      useGlobalOutputReserve: true,
    });
  });
  it("keeps the restored tier set on subsequent edits and provider suggestions", () => {
    const tiers = [400000, 1000000];
    const single = {...model,contextWindow:512000,contextWindowOverridden:true,defaultContextWindowOptions:tiers};
    const restored = capacity(single, model.api, defaults, {window:null});
    expect(restored.tiers).toEqual(tiers);
    const draft = {window:'1M',tierSource:restored.tierSource};
    expect(capacity(single,model.api,defaults,draft).fields).toMatchObject({contextWindow:1000000,contextWindowOptions:tiers});
    expect(suggestion({id:'test',contextWindow:232000},single,defaults,draft).patch).toBeUndefined();
    const custom = {...single,contextWindowOptions:[512000,1000000],optionsOverridden:true};
    expect(capacity(custom,model.api,defaults,{window:null}).fields.contextWindowOptions).toEqual(custom.contextWindowOptions);
  });
  it("does not exceed shared or independent ceilings or partially accept a conflict", () => {
    const both = { id: "test", maxInputTokens: 200000, maxOutputTokens: 32000 };
    for (const [hint, expected] of [
      [both, 200000],
      [{ ...both, contextWindow: 400000 }, 200000],
      [{ ...both, contextWindow: 200000 }, 168000],
      [{ id: "test", contextWindow: 200000, maxOutputTokens: 32000 }, 168000],
    ] as const) {
      const patch = suggestion(hint, model, defaults, {}).patch!;
      expect(capacity(model, model.api, defaults, patch).input).toBe(expected);
    }
    for (const hint of [
      { id: "x" },
      { id: "x", maxInputTokens: 200000 },
      { ...both, contextWindow: 32000 },
      { ...both, maxInputTokens: 4294967295 },
      { id: "x", contextWindow: 400000, maxInputTokens: 200000 },
    ])
      expect(suggestion(hint, model, defaults, {}).patch).toBeUndefined();
    expect(suggestion(both, { ...model, contextWindowOptions: [400000, 1000000] }, defaults, {}).patch).toBeUndefined();
    expect(suggestion({ id: "x", maxOutputTokens: 32000 }, model, defaults, {}).patch).toMatchObject({ output: "32000", mode: { output: "preset" } });
    expect(suggestion({ id: "x", contextWindow: 200000 }, model, defaults, {}).patch).toMatchObject({ window: "200000", mode: { window: "preset" } });
  });
});
