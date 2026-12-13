import { useEffect, useId, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import type { AuxiliaryRole } from "../../../src/serveClient/wire";
import type {
  SettingsStateSnapshot,
  SettingsIntent,
  SubagentRole,
  VsCodeApiLike,
} from "../../../src/shared/settingsProtocol";
import { THINKING_LEVELS } from "../../../src/shared/thinkingLevels";
import { childRoleLabel } from "../../../src/shared/backgroundTasks";
import { useT } from "../i18n/LocaleProvider";
import { thinkingLevelLabel } from "../components/modelLabel";
import { ModelRolePicker } from "./ModelRolePicker";
import type { ProviderCard } from "./providerCards";
import { send } from "./settingsShared";

interface Props {
  role: AuxiliaryRole | SubagentRole;
  state: SettingsStateSnapshot;
  cards: ProviderCard[];
  vscodeApi: VsCodeApiLike<SettingsIntent>;
}

interface EffortOption {
  /** Key shown in the menu and matched against `selectedKey`. */
  key: string;
  /** Payload sent to the host; `null` clears any explicit override back to default. */
  patchValue: string | null;
  label: string;
  meta?: string;
  disabled?: boolean;
  dividerAfter?: boolean;
}

interface EffortSegmentProps {
  id: string;
  ariaLabel: string;
  hintId: string;
  prefixLabel: string;
  selectedKey: string;
  /** Mirrors the persisted host value (`""` when unset) for E2E inspection. */
  persistedValue: string;
  displayValue: string;
  options: EffortOption[];
  disabled: boolean;
  locked: boolean;
  unsupported: boolean;
  lockTitle?: string;
  onSelect(value: string | null): void;
}

/**
 * Right-hand effort segment inside the composite model bar. Uses our own dropdown
 * and codicon chevron so it matches the model combobox across platforms and themes.
 */
function EffortSegment({
  id,
  ariaLabel,
  hintId,
  prefixLabel,
  selectedKey,
  persistedValue,
  displayValue,
  options,
  disabled,
  locked,
  unsupported,
  lockTitle,
  onSelect,
}: EffortSegmentProps) {
  const [open, setOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const reactId = useId().replace(/:/g, "-");
  const listboxId = `${id}-listbox-${reactId}`;

  useEffect(() => {
    if (!open) return;
    const selectedIdx = options.findIndex((opt) => opt.key === selectedKey && !opt.disabled);
    const firstEnabled = options.findIndex((opt) => !opt.disabled);
    setActiveIndex(selectedIdx >= 0 ? selectedIdx : Math.max(0, firstEnabled));
  }, [open, options, selectedKey]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: MouseEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", onPointerDown);
    return () => window.removeEventListener("mousedown", onPointerDown);
  }, [open]);

  function moveActive(delta: number) {
    const enabledIndices = options.map((opt, idx) => (opt.disabled ? -1 : idx)).filter((idx) => idx >= 0);
    if (!enabledIndices.length) return;
    const pos = enabledIndices.indexOf(activeIndex);
    const nextPos = pos < 0 ? 0 : (pos + delta + enabledIndices.length) % enabledIndices.length;
    setActiveIndex(enabledIndices[nextPos]);
  }

  function choose(option: EffortOption | undefined) {
    if (!option || option.disabled || disabled) return;
    setOpen(false);
    const nextPersisted = option.patchValue ?? "";
    if (option.key !== selectedKey || nextPersisted !== persistedValue) {
      onSelect(option.patchValue);
    }
    triggerRef.current?.focus();
  }

  function onKeyDown(event: ReactKeyboardEvent<HTMLButtonElement>) {
    if (disabled) return;
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        if (!open) setOpen(true);
        else moveActive(1);
        return;
      case "ArrowUp":
        event.preventDefault();
        if (!open) setOpen(true);
        else moveActive(-1);
        return;
      case "Enter":
      case " ":
        if (open) {
          event.preventDefault();
          choose(options[activeIndex]);
        }
        return;
      case "Escape":
        if (open) {
          event.preventDefault();
          event.stopPropagation();
          setOpen(false);
        }
        return;
      case "Tab":
        setOpen(false);
        return;
      default:
    }
  }

  return (
    <div
      className={`tc-settings-effort${unsupported ? " tc-settings-effort--warning" : ""}`}
      ref={rootRef}
      title={lockTitle}
    >
      <button
        ref={triggerRef}
        type="button"
        id={id}
        data-testid={id}
        data-value={persistedValue}
        className="tc-settings-effort__trigger"
        role="combobox"
        aria-label={ariaLabel}
        aria-describedby={`${listboxId}-value ${hintId}`}
        aria-activedescendant={open && !disabled && options[activeIndex] ? `${listboxId}-${activeIndex}` : undefined}
        aria-haspopup="listbox"
        aria-expanded={open && !disabled}
        aria-controls={open && !disabled ? listboxId : undefined}
        disabled={disabled}
        onClick={() => setOpen((prev) => !prev)}
        onKeyDown={onKeyDown}
      >
        <span className="tc-settings-effort__prefix">{prefixLabel}</span>
        <span className="tc-settings-effort__value">
          {locked && <span aria-hidden="true" className="codicon codicon-lock" />}
          {!locked && unsupported && <span aria-hidden="true" className="codicon codicon-warning" />}
          <span id={`${listboxId}-value`} className="tc-settings-effort__text">{displayValue}</span>
        </span>
        <span
          aria-hidden="true"
          className={`codicon ${open ? "codicon-chevron-up" : "codicon-chevron-down"} tc-settings-effort__chevron`}
        />
      </button>
      {open && !disabled && (
        <div
          className="tc-session-dropdown tc-settings-effort__dropdown"
          id={listboxId}
          role="listbox"
          aria-label={ariaLabel}
        >
          {options.map((opt, idx) => {
            const selected = opt.key === selectedKey;
            return (
              <div key={opt.key || "__default__"} role="none">
                <button
                  type="button"
                  role="option"
                  id={`${listboxId}-${idx}`}
                  aria-selected={selected}
                  disabled={opt.disabled}
                  tabIndex={-1}
                  data-testid={`${id}-option-${opt.key || "default"}`}
                  className={[
                    "tc-session-item",
                    "tc-settings-effort__option",
                    idx === activeIndex ? "tc-session-item--active" : "",
                    opt.disabled ? "tc-settings-combobox__item--disabled" : "",
                  ]
                    .filter(Boolean)
                    .join(" ")}
                  onMouseEnter={() => {
                    if (!opt.disabled) setActiveIndex(idx);
                  }}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => choose(opt)}
                >
                  <span
                    aria-hidden="true"
                    className={`tc-settings-effort__check codicon ${selected ? "codicon-check" : ""}`}
                  />
                  <span className="tc-session-item__title">{opt.label}</span>
                  {opt.meta && <span className="tc-settings-combobox__meta">{opt.meta}</span>}
                </button>
                {opt.dividerAfter && <div className="tc-settings-effort__divider" role="separator" />}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

/**
 * One task, one row: the model and its reasoning effort form a single composite bar and share
 * one hint line. The host owns the selection; a missing effort means an older CLI, null means reset.
 */
export function TaskSettings({ role, state, cards, vscodeApi }: Props) {
  const t = useT();
  const auxiliary = role === "utility" || role === "compaction";
  const supported = auxiliary ? state.capabilities.updateAuxiliarySettings : state.capabilities.updateSubagentSettings;
  const modelId = auxiliary ? state[`${role}ModelId`] : state.subagentModels?.[role];
  const level = auxiliary
    ? state[`${role}ThinkingLevel`]
    : state.subagentThinkingLevels?.[role] === undefined && role === "worker"
      ? state.workerThinkingLevel
      : state.subagentThinkingLevels?.[role];
  const prefix =
    role === "utility" ? "llm.title_" : role === "compaction" ? "context.compaction_" : `subagents.${role}.`;
  const modelLocked =
    state.lockedModelKeys?.includes(`${prefix}model`) || (role === "plan_reviewer" && state.planReviewerModelLocked);
  const levelLocked = !!state.lockedModelKeys?.includes(`${prefix}thinking_level`);
  const enabled = state.ready && !state.roleSaving && modelId !== undefined;
  const followCompaction = role === "utility" && !modelId && !!state.compactionModelId;
  const effectiveModelId = followCompaction ? state.compactionModelId : modelId;
  const levels: readonly string[] = effectiveModelId
    ? (state.models.find((m) => m.id === effectiveModelId)?.supportedReasoningLevels ?? [])
    : THINKING_LEVELS;
  const showEffort = !!supported && level !== undefined;
  const noLevels = !levels.length && !level;
  const unsupported = !!level && !levels.includes(level);
  const effortId = `settings-${role}-effort`;
  const hintId = `settings-${role}-hint`;

  // Auxiliary roles default to fixed levels (utility -> low, compaction -> medium) rather than a
  // dynamic policy, so show that tier directly when supported instead of duplicating it as "Default".
  const fixedDefault = auxiliary ? (role === "utility" ? "low" : "medium") : null;
  const foldFixedDefault = !!fixedDefault && !noLevels && levels.includes(fixedDefault);

  // Exactly one explanation fits the hint line; the most actionable state wins.
  const note = modelLocked
    ? t("models.modelLocked")
    : showEffort && levelLocked
      ? t("models.effortLocked")
      : showEffort && unsupported
        ? t("models.effortUnsupported")
        : showEffort && !auxiliary && !level && !noLevels
          ? t(role === "worker" ? "worker.effortHint" : "models.autoEffortHint")
          : undefined;
  const fallbackLabel = noLevels
    ? t("models.effortGlobal")
    : auxiliary
      ? t("capacity.default")
      : t(role === "worker" ? "worker.inheritEffort" : "models.autoEffort");
  const taskTitle = auxiliary ? t(`models.${role}.title`) : childRoleLabel[role];

  const selectedKey = !level ? (foldFixedDefault ? fixedDefault : "") : level;
  const displayValue = !level
    ? foldFixedDefault
      ? thinkingLevelLabel(fixedDefault, t)
      : fallbackLabel
    : unsupported
      ? t("models.effortUnavailable", { level: thinkingLevelLabel(level, t) })
      : thinkingLevelLabel(level, t);

  const options: EffortOption[] = [
    ...(!foldFixedDefault
      ? [{ key: "", patchValue: null, label: fallbackLabel, dividerAfter: levels.length > 0 || unsupported }]
      : []),
    ...(unsupported
      ? [
          {
            key: level,
            patchValue: level,
            label: t("models.effortUnavailable", { level: thinkingLevelLabel(level, t) }),
            disabled: true,
          },
        ]
      : []),
    ...levels.map((opt) => ({
      key: opt,
      patchValue: foldFixedDefault && opt === fixedDefault ? null : opt,
      label: thinkingLevelLabel(opt, t),
      meta: foldFixedDefault && opt === fixedDefault ? t("capacity.default") : undefined,
    })),
  ];

  function save(patch: { model?: string | null; thinkingLevel?: string | null }) {
    if (role === "utility" && !supported && patch.model)
      send(vscodeApi, { type: "setUtilityModel", data: { modelId: patch.model } });
    else if (auxiliary) send(vscodeApi, { type: "updateAuxiliarySettings", data: { role, ...patch } });
    else send(vscodeApi, { type: "updateSubagentSettings", data: { role, ...patch } });
  }

  return (
    <ModelRolePicker
      role={role}
      cards={cards}
      models={state.models}
      modelId={modelId ?? ""}
      allowReset={supported}
      hintId={hintId}
      note={note}
      unsetLabel={
        followCompaction ? t("models.utility.followCompaction", { name: state.compactionModelId ?? "" }) : undefined
      }
      canSet={enabled && !modelLocked && (!!supported || (role === "utility" && !!state.capabilities.setUtilityModel))}
      onSelect={(id) => save({ model: id || null })}
      addon={
        showEffort && (
          <EffortSegment
            id={effortId}
            ariaLabel={t("models.effortFor", { task: taskTitle })}
            hintId={hintId}
            prefixLabel={t("models.effortPrefix")}
            selectedKey={selectedKey}
            persistedValue={level ?? ""}
            displayValue={displayValue}
            options={options}
            disabled={!enabled || levelLocked || noLevels}
            locked={levelLocked}
            unsupported={unsupported}
            lockTitle={levelLocked ? t("models.effortLocked") : undefined}
            onSelect={(thinkingLevel) => save({ thinkingLevel })}
          />
        )
      }
    />
  );
}
