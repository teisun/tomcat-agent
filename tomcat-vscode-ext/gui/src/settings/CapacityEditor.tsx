import type { LimitDefaults } from "../../../src/serveClient/wire";
import type { SettingsModelView, SettingsRemoteModelsReceipt } from "../../../src/shared/settingsProtocol";
import { useT } from "../i18n/LocaleProvider";
import { type CapacityDraft, type CapacityField, capacity, suggestion, tokens } from "./modelCapacity";

interface Props {
  model: SettingsModelView;
  api: string;
  defaults: LimitDefaults;
  draft: CapacityDraft;
  change(value: CapacityDraft): void;
  lookup?: () => void;
  bindingChanged: boolean;
  loading: boolean;
  receipt?: SettingsRemoteModelsReceipt;
}

export function ModelCapacity({
  model,
  api,
  defaults,
  draft,
  change,
  lookup,
  bindingChanged,
  loading,
  receipt,
}: Props) {
  const t = useT();
  const view = capacity(model, api, defaults, draft);
  const { currentWindow, max, tiers, fixed, input, reserve, invalid } = view;
  const hint = receipt?.capacity;
  const offer = hint && suggestion(hint, model, defaults, draft);
  const applied = offer?.patch && offer.patch.output === draft.output && offer.patch.window === draft.window;
  const problem = receipt?.failure
    ? receipt.failure === "timeout"
      ? "capacity.timeout"
      : "capacity.failed"
    : receipt && !hint
      ? "capacity.notFound"
      : offer?.error;

  function row(field: CapacityField) {
    const isWindow = field === "window";
    const title = t(isWindow ? "models.contextWindow" : "capacity.output");
    const value = isWindow ? currentWindow : max;
    const hasTiers = isWindow && tiers.length > 0;
    const choices = view.choices[field];
    const specified = isWindow ? view.specified : view.outputSpecified;
    const mode = view.mode[field];
    const expanded = !hasTiers && mode === "custom";
    const source = specified
      ? expanded
        ? "capacity.custom"
        : "capacity.fixed"
      : (isWindow ? model.defaultContextWindow : model.defaultMaxOutputTokens)
        ? "capacity.builtin"
        : isWindow
          ? "capacity.global"
          : "capacity.tomcat";
    function select(next: string | null | undefined) {
      change({
        ...draft,
        ...(next === undefined ? {} : { [field]: next }),
        mode: { ...draft.mode, [field]: next === undefined ? "custom" : next === null ? "default" : "preset" },
        tierSource: view.tierSource,
      });
    }
    const defaultTier = isWindow ? view.defaultTier : undefined;
    return (
      <div className="tc-capacity__row" role="group" aria-label={title}>
        <div className="tc-capacity__line">
          <span>{title}</span>
          <span className="tc-muted">
            {value ? `${tokens(value)} · ${t(source)}` : !isWindow && !specified ? t("capacity.provider") : "—"}
          </span>
        </div>
        <div className="tc-capacity__pills">
          <button
            type="button"
            className="tc-chip"
            aria-pressed={mode === "default"}
            data-testid={`capacity-${field}-default`}
            onClick={() => select(null)}
          >
            {defaultTier && `${tokens(defaultTier)} · `}
            {t("capacity.default")}
          </button>
          {choices
            .filter((n) => n !== defaultTier)
            .map((n) => (
              <button
                type="button"
                className="tc-chip"
                key={n}
                aria-pressed={mode === "preset" && value === n}
                data-testid={`capacity-${field}-${n}`}
                onClick={() => select(String(n))}
              >
                {tokens(n)}
              </button>
            ))}
          {!hasTiers && (
            <button
              type="button"
              className="tc-chip"
              data-testid={`capacity-${field}-custom`}
              aria-expanded={expanded}
              aria-pressed={expanded}
              onClick={() => select(undefined)}
            >
              {t("capacity.custom")}
            </button>
          )}
        </div>
        {expanded && (
          <input
            className="tc-input"
            aria-label={title}
            placeholder="128K, 1.05M, 65536"
            autoFocus
            data-testid={isWindow ? "settings-context-window" : "settings-max-output-tokens"}
            value={draft[field] ?? (value == null ? "" : String(value))}
            onChange={(event) => change({ ...draft, [field]: event.target.value, mode: { ...draft.mode, [field]: "custom" } })}
          />
        )}
      </div>
    );
  }
  return (
    <section className="tc-capacity" data-testid="model-capacity">
      <div className="tc-capacity__line">
        <strong>{t("capacity.title")}</strong>
        {lookup && (
          <button
            className="tc-link-button"
            type="button"
            data-testid="capacity-fetch"
            disabled={loading || bindingChanged}
            onClick={lookup}
          >
            {t(loading ? "capacity.loading" : "capacity.fetch")}
          </button>
        )}
      </div>
      {lookup && bindingChanged && <small className="tc-field__hint">{t("capacity.saveFirst")}</small>}
      {receipt && (
        <div className="tc-capacity__card" role="status">
          <strong>{t("capacity.remote")}</strong>
          {hint && (
            <div className="tc-capacity__line">
              {hint.contextWindow && (
                <span>
                  {t("capacity.total")} {tokens(hint.contextWindow)}
                </span>
              )}
              {hint.maxInputTokens && (
                <span>
                  {t("capacity.inputLimit")} {tokens(hint.maxInputTokens)}
                </span>
              )}
              {hint.maxOutputTokens && (
                <span>
                  {t("capacity.output")} {tokens(hint.maxOutputTokens)} {hint.topProviderOutput && t("capacity.top")}
                </span>
              )}
            </div>
          )}
          {problem ? (
            <small>{t(problem)}</small>
          ) : (
            offer?.patch && (
              <div className="tc-capacity__line">
                <small>
                  {offer.sum && offer.sum === offer.window
                    ? t("capacity.sum", {
                        input: tokens(hint!.maxInputTokens!),
                        output: tokens(hint!.maxOutputTokens!),
                        window: tokens(offer.sum),
                      })
                    : offer.window
                      ? t(hint?.maxOutputTokens ? "capacity.both" : "capacity.onlyWindow", {
                          window: tokens(offer.window),
                        })
                      : t("capacity.onlyOutput")}
                </small>
                <button
                  className="tc-button tc-button--secondary"
                  type="button"
                  data-testid="capacity-apply"
                  disabled={applied}
                  onClick={() => change(offer.patch!)}
                >
                  {t(applied ? "capacity.applied" : "capacity.apply")}
                </button>
              </div>
            )
          )}
          {input && hint?.maxInputTokens && input > hint.maxInputTokens && <small>{t("capacity.exceeds")}</small>}
        </div>
      )}
      {row("window")}
      {model.contextWindowExplicit && model.selectedContextWindow &&
        model.selectedContextWindow !== currentWindow &&
        tiers.includes(model.selectedContextWindow) && (
          <small className="tc-field__hint">
            {t("capacity.chat", { window: tokens(model.selectedContextWindow) })}
          </small>
        )}
      {row("output")}
      {invalid ? (
        <small className="tc-banner tc-banner--warning" role="alert">
          {t(invalid, { window: tokens(view.min ?? 0) })}
        </small>
      ) : (
        currentWindow &&
        input &&
        reserve !== undefined && (
          <>
            <small className="tc-field__hint">
              {fixed
                ? t("capacity.link", { value: tokens(reserve) })
                : max && view.global > max
                  ? t("capacity.floor", { value: tokens(reserve), output: tokens(max) })
                  : max
                    ? t("capacity.rule")
                    : t("capacity.estimate")}
            </small>
            <div className="tc-capacity__row" data-testid="capacity-allocation" aria-live="polite">
              <div className="tc-capacity__line">
                <span>{t("capacity.allocation")}</span>
                <span className="tc-muted">{t("capacity.basis", { window: tokens(currentWindow) })}</span>
              </div>
              <div className="tc-capacity__bar" aria-hidden="true">
                <div style={{ width: `${(100 * input) / currentWindow}%` }} />
              </div>
              <div className="tc-capacity__line">
                <span>
                  {t("capacity.input")} {tokens(input)}
                </span>
                <span>
                  {t("capacity.reserve")} {tokens(reserve)}
                </span>
              </div>
            </div>
          </>
        )
      )}
    </section>
  );
}
