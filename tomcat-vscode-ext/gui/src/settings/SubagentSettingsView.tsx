import {useEffect} from 'react';
import {childRoles, childRoleLabel} from '../../../src/shared/backgroundTasks';
import type {SettingsStateSnapshot,SettingsIntent,VsCodeApiLike} from '../../../src/shared/settingsProtocol';
import { THINKING_LEVELS } from '../../../src/shared/thinkingLevels';
import {useT} from '../i18n/LocaleProvider';
import {thinkingLevelLabel} from '../components/modelLabel';
import {ModelRolePicker} from './ModelRolePicker';
import type {ProviderCard} from './providerCards';
import {SettingsShell} from './SettingsShell';
import {send} from './settingsShared';

export function SubagentSettingsView({state,cards,vscodeApi}:{state:SettingsStateSnapshot;cards:ProviderCard[];vscodeApi:VsCodeApiLike<SettingsIntent>}) {
  const t=useT();
  useEffect(()=>{
    if (state.focusRole) document.getElementById(`subagent-${state.focusRole.role}`)?.focus();
  },[state.focusRole?.role,state.focusRole?.revision]);
  const workerModel = state.subagentModels?.worker;
  const levels: readonly string[] = workerModel ? state.models.find(m => m.id === workerModel)?.supportedReasoningLevels ?? [] : THINKING_LEVELS;
  return <SettingsShell state={state} vscodeApi={vscodeApi}><main className="tc-settings-shell__content">
    <header className="tc-settings-shell__header"><h1>{t('settings.subagents')}</h1></header>
    {state.error && <div className="tc-banner tc-banner--warning" role="alert">{state.error}</div>}{state.warnings?.map(w=><div className="tc-banner tc-banner--warning" key={w} role="alert">{w}</div>)}{state.status && <p role="status">{state.status}</p>}
    <div className="tc-settings-groups">{childRoles.filter(role=>role !== 'worker' || state.subagentModels?.worker !== undefined).map(role=>{const locked=role==='plan_reviewer' && state.planReviewerModelLocked;
      return <section className="tc-settings-group" key={role} id={`subagent-${role}`} tabIndex={-1}>
        <h2 className="tc-settings-group__title">{childRoleLabel[role]}</h2><p className="tc-muted">{t(`subagent.${role}`)}</p>
        <ModelRolePicker role={role} canSet={!!state.ready && !!state.subagentModels && !!state.capabilities.updateSubagentSettings && !locked} cards={cards} models={state.models} modelId={state.subagentModels?.[role] ?? ''} onSelect={id=>send(vscodeApi,{type:'updateSubagentSettings',data:{role,model:id || null}})}/>
        {role === 'worker' && state.workerThinkingLevel !== undefined && <section className="tc-settings-role">
          <label className="tc-settings-role__label" htmlFor="settings-worker-effort">{t('model.effort')}</label>
          <div className="tc-settings-role__control"><select className="tc-input" id="settings-worker-effort" aria-describedby="settings-worker-effort-hint" value={state.workerThinkingLevel ?? ''} disabled={!state.ready || !state.capabilities.updateSubagentSettings}
            onChange={e=>send(vscodeApi,{type:'updateSubagentSettings',data:{role,thinkingLevel:e.currentTarget.value || null}})}>
            <option value="">{t('worker.inheritEffort')}</option>
            {state.workerThinkingLevel && !levels.includes(state.workerThinkingLevel) && <option disabled value={state.workerThinkingLevel}>{thinkingLevelLabel(state.workerThinkingLevel,t)}</option>}
            {levels.map(level=><option key={level} value={level}>{thinkingLevelLabel(level,t)}</option>)}
          </select><small className="tc-field__hint" id="settings-worker-effort-hint">{t('worker.effortHint')}</small></div>
        </section>}
        {locked && <p className="tc-muted">{t('subagent.envLocked')}</p>}
      </section>;
    })}</div>
  </main></SettingsShell>;
}
