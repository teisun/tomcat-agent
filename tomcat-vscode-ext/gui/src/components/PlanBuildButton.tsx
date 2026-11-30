import type { PlanFileState } from "../../../src/shared/planPreviewProtocol";
import { useT } from "../i18n/LocaleProvider";

export function PlanBuildButton({ state, disabled, testId, onBuild }: {
  state: PlanFileState | null;
  disabled: boolean;
  testId: string;
  onBuild(): void;
}) {
  const t = useT();
  const building = state === "executing";
  const built = state === "completed";
  const label = building ? "plan.building" : built ? "plan.built" : state === "pending" ? "common.resume" : "plan.build";
  return (
    <button className="tc-button tc-plan-build-button" data-state={state ?? undefined} data-testid={testId} aria-busy={building || undefined} disabled={disabled || building || built} onClick={onBuild} type="button">
      {t(label)}
      {building && <span className="tc-spinner" aria-hidden="true" />}
      {built && <span className="codicon codicon-check" aria-hidden="true" />}
    </button>
  );
}
