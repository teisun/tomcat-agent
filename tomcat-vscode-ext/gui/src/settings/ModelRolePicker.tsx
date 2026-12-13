import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from "react";

import type { SettingsModelView } from "../../../src/shared/settingsProtocol";
import { useT } from "../i18n/LocaleProvider";
import type { ProviderCard } from "./providerCards";
import { findPresetByKeyEnv, humanizeProviderLabel } from "./providerPresets";

interface Candidate {
  cardTitle: string;
  id: string;
}

interface ModelRolePickerProps {
  /** Task-scoped control (reasoning effort) placed beside the model on the same row. */
  addon?: ReactNode;
  allowReset?: boolean;
  /** Stable id for the single hint line, so the addon can be described by it too. */
  hintId?: string;
  /** Replaces the purpose hint with a state explanation; the row keeps one hint line. */
  note?: string;
  /** Overrides the unset label when the caller knows which model is followed. */
  unsetLabel?: string;
  role: "default" | "utility" | "compaction" | import('../../../src/shared/settingsProtocol').SubagentRole;
  canSet: boolean;
  cards: readonly ProviderCard[];
  models: readonly SettingsModelView[];
  onSelect(modelId: string): void;
  modelId: string;
}

/** Points a model role at a connected catalog entry; saved values remain host-owned. */
export function ModelRolePicker({
  addon, role, allowReset, canSet, cards, hintId: hintIdProp, models, note, onSelect, modelId, unsetLabel: unsetLabelProp,
}: ModelRolePickerProps) {
  const t = useT();
  const isChild = role !== 'default' && role !== 'utility' && role !== 'compaction';
  const labelRole = isChild ? 'child' : role;
  const reset = isChild || allowReset;
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const reactId = useId().replace(/:/g, "-");
  const listboxId = `${role}-model-listbox-${reactId}`;
  const hintId = hintIdProp ?? `${role}-model-hint-${reactId}`;

  const candidates = useMemo<Candidate[]>(
    () => cards.flatMap((card) => card.rows
      .filter((row) => row.model.keyPresent)
      .map((row) => ({ cardTitle: card.title, id: row.model.id }))),
    [cards],
  );
  const unsetLabel = unsetLabelProp ?? t(`models.${labelRole}.unset`);
  // An empty legacy title model borrows the compaction model. Reset removes the key instead.
  const resetLabel = role === "utility" ? t("models.utility.reset") : unsetLabel;
  const matches = useMemo(() => {
    const needle = query.trim().toLowerCase();
    const choices = reset ? [{ id: "", cardTitle: "" }, ...candidates] : candidates;
    return needle
      ? choices.filter((entry) => (entry.id || resetLabel).toLowerCase().includes(needle) || entry.cardTitle.toLowerCase().includes(needle))
      : choices;
  }, [candidates, query, reset, resetLabel]);
  const current = candidates.find((entry) => entry.id === modelId) ?? null;
  const currentModel = models.find((model) => model.id === modelId) ?? null;

  let problem: string | null = null;
  if (modelId && !currentModel) {
    problem = t(`models.${labelRole}.missing`, { name: modelId });
  } else if (currentModel && !currentModel.keyPresent) {
    const preset = findPresetByKeyEnv(currentModel.apiKeyEnv);
    const providerName = cards.find((card) => card.keyEnv === currentModel.apiKeyEnv)?.title
      ?? (preset ? t(preset.labelKey) : humanizeProviderLabel(currentModel.provider));
    problem = t(`models.${labelRole}.notConnected`, { name: providerName });
  }
  const display = !modelId
    ? unsetLabel
    : current ? `${current.id} · ${current.cardTitle}` : modelId;

  useEffect(() => {
    setActiveIndex(0);
  }, [open, query]);

  useEffect(() => {
    if (!open) return;
    const handlePointerDown = (event: MouseEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) close();
    };
    window.addEventListener("mousedown", handlePointerDown);
    return () => window.removeEventListener("mousedown", handlePointerDown);
  }, [open]);

  function close(): void {
    setOpen(false);
    setQuery("");
  }

  function commit(entry: Candidate | undefined): void {
    if (!canSet || !entry) return;
    if (entry.id !== modelId || (role === "utility" && !entry.id)) onSelect(entry.id);
    close();
    inputRef.current?.blur();
  }

  function handleKeyDown(event: ReactKeyboardEvent<HTMLInputElement>): void {
    switch (event.key) {
      case "ArrowDown":
      case "ArrowUp": {
        event.preventDefault();
        if (!open) {
          setOpen(true);
          return;
        }
        if (matches.length === 0) return;
        const offset = event.key === "ArrowDown" ? 1 : -1;
        setActiveIndex((index) => (index + offset + matches.length) % matches.length);
        return;
      }
      case "Enter":
        if (open) {
          event.preventDefault();
          commit(matches[activeIndex]);
        }
        return;
      case "Escape":
        if (open) {
          event.preventDefault();
          event.stopPropagation();
          close();
        }
        return;
      case "Tab":
        close();
        return;
      default:
    }
  }

  const optionId = (index: number) => `${listboxId}-${index}`;
  return (
    <section className="tc-settings-role" data-testid={`settings-${role}-model`}>
      <label className="tc-settings-role__label" htmlFor={`${listboxId}-input`}>{t(`models.${labelRole}.title`)}</label>
      <div className="tc-settings-role__control">
        <div className={`tc-settings-role__bar${addon ? " tc-settings-role__bar--split" : ""}`}>
        <div className="tc-settings-combobox" ref={rootRef}>
          <input
            aria-activedescendant={open && matches[activeIndex] ? optionId(activeIndex) : undefined}
            aria-autocomplete="list"
            aria-controls={open ? listboxId : undefined}
            aria-describedby={hintId}
            aria-expanded={open}
            autoComplete="off"
            className="tc-settings-combobox__input"
            data-testid={`settings-${role}-model-input`}
            disabled={!canSet}
            id={`${listboxId}-input`}
            onChange={(event) => {
              setQuery(event.target.value);
              setOpen(true);
            }}
            onFocus={() => setOpen(true)}
            onKeyDown={handleKeyDown}
            placeholder={open ? t("models.rolePicker.search") : undefined}
            ref={inputRef}
            role="combobox"
            title={canSet ? undefined : t(`models.${labelRole}.readOnly`)}
            value={open ? query : display}
          />
          <button
            aria-controls={open ? listboxId : undefined}
            aria-expanded={open}
            aria-label={t(`models.${labelRole}.title`)}
            className="tc-settings-combobox__toggle"
            data-testid={`settings-${role}-model-toggle`}
            disabled={!canSet}
            onClick={() => {
              if (open) {
                close();
              } else {
                setOpen(true);
                inputRef.current?.focus();
              }
            }}
            onMouseDown={(event) => event.preventDefault()}
            tabIndex={-1}
            type="button"
          >
            <span aria-hidden="true" className={`codicon ${open ? "codicon-chevron-up" : "codicon-chevron-down"}`} />
          </button>
          {open ? (
            <div className="tc-session-dropdown tc-settings-combobox__dropdown" id={listboxId} role="listbox">
              {matches.length === 0 ? (
                <div className="tc-session-dropdown__empty">{t("models.rolePicker.none")}</div>
              ) : matches.map((entry, index) => (
                <button
                  aria-selected={index === activeIndex}
                  className={`tc-session-item tc-settings-combobox__item${index === activeIndex ? " tc-session-item--active" : ""}`}
                  data-testid={`settings-${role}-option-${entry.id}`}
                  id={optionId(index)}
                  key={entry.id}
                  onClick={() => commit(entry)}
                  onMouseDown={(event) => event.preventDefault()}
                  role="option"
                  tabIndex={-1}
                  type="button"
                >
                  <span className="tc-session-item__title">{entry.id || resetLabel}</span>
                  <span className="tc-settings-combobox__meta">
                    {[entry.cardTitle, entry.id === modelId && (entry.id || role !== "utility") && t("models.rolePicker.current")].filter(Boolean).join(" · ")}
                  </span>
                </button>
              ))}
            </div>
          ) : null}
        </div>
        {addon}
        </div>
        <small className="tc-field__hint" id={hintId}>
          {open ? t("models.rolePicker.keys") : note ?? (canSet ? t(`models.${labelRole}.hint`) : t(`models.${labelRole}.readOnly`))}
        </small>
        {problem ? (
          <div className="tc-banner tc-banner--warning" data-testid={`settings-${role}-model-problem`}>{problem}</div>
        ) : null}
      </div>
    </section>
  );
}
