import type { LimitDefaults, RemoteModelView } from "../../../src/serveClient/wire";
import { isPositiveU32, type SettingsModelView } from "../../../src/shared/settingsProtocol";

export type CapacityField = "window" | "output";
type Mode = "default" | "preset" | "custom";
// Values preserve write intent: undefined = unchanged, null = reset. Opening
// the custom editor changes only the interaction mode, not the saved value.
export interface CapacityDraft {
  window?: string | null;
  output?: string | null;
  mode?: Partial<Record<CapacityField, Mode>>;
  tierSource?: "builtin" | "original" | "single";
}

const windows = [128000, 200000, 256000, 400000, 512000, 1000000];
const outputs = [8000, 16000, 32000, 64000, 128000];

function initialMode(value: number | undefined, specified: boolean, choices: number[]): Mode {
  if (!specified) return "default";
  return value && choices.includes(value) ? "preset" : "custom";
}

export function tokenCount(text: string): number | undefined {
  const match = /^(\d+)(?:\.(\d+))?([km]?)$/i.exec(text.trim());
  if (!match) return;
  const decimals = match[3].toLowerCase() === "m" ? 6 : match[3] ? 3 : 0;
  const fraction = (match[2] ?? "").replace(/0+$/, "");
  if (fraction.length > decimals || (match[2] && !decimals)) return;
  const value = Number(match[1] + fraction.padEnd(decimals, "0"));
  return isPositiveU32(value) ? value : undefined;
}

export function tokens(value: number) {
  if (value >= 1_000_000 && value % 10_000 === 0) return `${value / 1_000_000}M`;
  if (value >= 1000 && value % 100 === 0) return `${value / 1000}K`;
  return String(value);
}

export function capacity(model: SettingsModelView, api: string, defaults: LimitDefaults, draft: CapacityDraft) {
  const { window, output } = draft;
  const originalTiers = model.contextWindowOptions ?? [];
  const builtinTiers = model.defaultContextWindowOptions ?? [];
  const customTiers =
    model.optionsOverridden &&
    originalTiers.length > 0 &&
    (originalTiers.length !== builtinTiers.length || originalTiers.some((n, i) => builtinTiers[i] !== n));
  const tierSource = window === null && !customTiers ? "builtin"
    : draft.tierSource ?? (originalTiers.length ? "original" : "single");
  const tiers = tierSource === "builtin" ? builtinTiers : tierSource === "original" ? originalTiers : [];
  const defaultWindow = customTiers
    ? model.defaultContextWindow && tiers.includes(model.defaultContextWindow)
      ? model.defaultContextWindow
      : tiers[0]
    : (model.defaultContextWindow ?? defaults.contextWindowFallback);
  const currentWindow =
    window === undefined
      ? (model.contextWindow ?? defaultWindow)
      : window === null
        ? defaultWindow
        : tokenCount(window);
  const defaultOutput =
    model.defaultMaxOutputTokens ?? (api === "anthropic-messages" ? defaults.anthropicMaxOutputTokens : undefined);
  const max =
    output === undefined
      ? (model.maxOutputTokens ?? defaultOutput)
      : output === null
        ? defaultOutput
        : tokenCount(output);
  const fixed =
    output === undefined ? model.useGlobalOutputReserve === false && model.maxOutputTokens != null : output !== null;
  const global = fixed ? 0 : (defaults.outputReserveTokens ?? 0);
  const min = tiers.length ? Math.min(...tiers) : currentWindow;
  const reserveAt = (n: number) =>
    Math.max(global, max ?? Math.min(Math.floor(n / defaults.estimateDivisor), defaults.estimateCap));
  const reserve = currentWindow && reserveAt(currentWindow);
  const invalid =
    !currentWindow || (output != null && !max) || !min || (tiers.length && !tiers.includes(currentWindow))
      ? "capacity.invalid"
      : reserveAt(min) >= min
        ? global >= min && (!max || max < min)
          ? "capacity.globalConflict"
          : "capacity.conflict"
        : undefined;
  const specified =
    window === undefined ? (model.contextWindowOverridden ?? model.contextWindow != null) : window !== null;
  const outputSpecified =
    output === undefined ? (model.outputOverridden ?? model.maxOutputTokens != null) : output !== null;
  const keepTiers = tiers.length && (specified || customTiers || (window === undefined && model.optionsOverridden));
  const fields = {
    contextWindow: specified || customTiers ? currentWindow : null,
    contextWindowOptions: keepTiers ? [...tiers] : null,
    maxOutputTokens: outputSpecified ? max : null,
    ...(output === undefined ? {} : { useGlobalOutputReserve: output === null }),
  };
  const input = !invalid && currentWindow && reserve !== undefined ? currentWindow - reserve : undefined;
  const choices = { window: tiers.length ? tiers : windows, output: outputs };
  const defaultTier = tiers.includes(defaultWindow) ? defaultWindow : undefined;
  const mode = {
    window: draft.mode?.window ?? initialMode(currentWindow, specified && currentWindow !== defaultTier, choices.window),
    output: draft.mode?.output ?? initialMode(max, outputSpecified, choices.output),
  };
  return {
    choices,
    mode,
    defaultTier,
    tierSource,
    currentWindow,
    max,
    defaultWindow,
    fixed,
    specified,
    outputSpecified,
    tiers,
    fields,
    reserve,
    input,
    invalid,
    global,
    min,
  } as const;
}

/** Convert independent ceilings exactly once, never treating input as a shared window. */
export function suggestion(
  hint: RemoteModelView,
  model: SettingsModelView,
  defaults: LimitDefaults,
  draft: CapacityDraft,
) {
  const { contextWindow: total, maxInputTokens: input, maxOutputTokens: output } = hint;
  const values = [total, input, output].filter((v) => v != null);
  if (hint.invalidCapacity || values.some((v) => !isPositiveU32(v))) return { error: "capacity.badHint" } as const;
  if (!total && !output) return { error: input ? "capacity.inputOnly" : "capacity.empty" } as const;
  const sum = input && output ? input + output : undefined;
  if (sum && !isPositiveU32(sum)) return { error: "capacity.badHint" } as const;
  const window = sum ? Math.min(total ?? sum, sum) : total;
  const patch: CapacityDraft = { ...draft, mode: { ...draft.mode } };
  if (window) {
    patch.window = String(window);
    // A provider suggestion is a fresh selection, not a previous custom edit.
    delete patch.mode!.window;
  }
  if (output) {
    patch.output = String(output);
    delete patch.mode!.output;
  }
  const preview = capacity(model, model.api, defaults, patch);
  if (preview.invalid || !preview.input || (input && preview.input > input))
    return { error: "capacity.badHint" } as const;
  patch.mode = preview.mode;
  patch.tierSource = preview.tierSource;
  return { patch, window, sum };
}
