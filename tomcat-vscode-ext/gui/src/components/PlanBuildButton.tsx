import type { PlanFileState } from "../../../src/shared/planPreviewProtocol";
import { useT } from "../i18n/LocaleProvider";

export function PlanBuildButton({ state, disabled, testId, onBuild }: {
  state: PlanFileState | null;
  disabled: boolean;
  testId: string;
  onBuild(): void;
}) {
  const t = useT();
  return (
    <button className="tc-button tc-plan-build-button" data-testid={testId} disabled={disabled} onClick={onBuild} type="button">
      {t(state === "pending" ? "common.resume" : "plan.build")}
    </button>
  );
}
