import { expect, it } from "vitest";
import { isSettingsIntent } from "./settingsProtocol";

it("accepts only typed role patches and keeps saved provider lookup separate", () => {
  const valid = (type: string, data: unknown) => isSettingsIntent({ type, data, messageId: "test" });
  expect(valid("listRemoteModels", { modelId: "alias" })).toBe(true);
  for (const bad of [{ apiKey: "key" }, { api: "openai", baseUrl: "https://changed.example" }, { apiKeyEnv: "other" }])
    expect(valid("listRemoteModels", { modelId: "alias", ...bad })).toBe(false);
  for (const role of ["explorer", "plan_reviewer", "worker"])
    expect(valid("updateSubagentSettings", { role, thinkingLevel: "low" })).toBe(true);
  for (const role of ["compaction", "utility"]) {
    expect(valid("updateAuxiliarySettings", { role, thinkingLevel: null })).toBe(true);
    for (const patch of [
      {},
      { model: "" },
      { thinkingLevel: "invalid" },
      { maxTotal: 4 },
      { key: "llm.proxy", model: null },
    ])
      expect(valid("updateAuxiliarySettings", { role, ...patch })).toBe(false);
  }
  expect(valid("updateSubagentSettings", { role: "explorer", maxTotal: 4 })).toBe(false);
});
