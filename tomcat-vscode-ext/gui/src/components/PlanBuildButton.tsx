import type { PlanBuildMode, PlanFileState } from "../../../src/shared/planPreviewProtocol";
import { useT } from "../i18n/LocaleProvider";
import "./planBuildButton.css";

export function PlanBuildButton({ state, parallel, buildMode = "parallel", disabled, testId, onBuild, onSetMode }: {
  state: PlanFileState | null; parallel: boolean; buildMode?: PlanBuildMode;
  disabled: boolean; testId: string; onBuild(): void; onSetMode?(mode: PlanBuildMode): void;
}) {
  const t = useT();
  const label = state === "pending" ? "common.resume" : parallel && buildMode === "parallel" ? "plan.buildParallel" : "plan.build";
  return <span className="tc-plan-build-split">
    <button className="tc-button tc-plan-build-button" data-testid={testId} disabled={disabled} onClick={onBuild} type="button">{t(label)}</button>
    {parallel && state === "planning" && onSetMode && <label className="tc-plan-build-split__mode">
      <span aria-hidden="true">▾</span>
      <select aria-label={`${t("plan.buildParallel")} / ${t("plan.build")}`} data-testid={`${testId}-mode`} disabled={disabled} value={buildMode}
        onChange={event => onSetMode(event.currentTarget.value === "sequential" ? "sequential" : "parallel")}>
        <option value="parallel">{t("plan.buildParallel")}</option>
        <option value="sequential">{t("plan.build")}</option>
      </select>
    </label>}
  </span>;
}
