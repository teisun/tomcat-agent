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
  const label = building ? "plan.building" : state === "completed" ? "plan.built" : state === "pending" ? "common.resume" : "plan.build";
  return (
    <button className="tc-button tc-plan-build-button" data-testid={testId} aria-busy={building || undefined} disabled={disabled || building || state === "completed"} onClick={onBuild} type="button">
      {t(label)}{building && <span className="codicon codicon-loading codicon-modifier-spin" aria-hidden="true" />}
    </button>
  );
}
