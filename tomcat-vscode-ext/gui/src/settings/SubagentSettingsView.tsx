import {useEffect, useState} from 'react';
import {isWorkerLimit} from '../../../src/shared/settingsProtocol';
import {childRoles, childRoleLabel} from '../../../src/shared/backgroundTasks';
import type {SettingsStateSnapshot,SettingsIntent,VsCodeApiLike} from '../../../src/shared/settingsProtocol';
import { TaskSettings } from './TaskSettings';
import {useT} from '../i18n/LocaleProvider';
import type {ProviderCard} from './providerCards';
import {SettingsShell} from './SettingsShell';
import {send} from './settingsShared';

function WorkerLimitFields({limits, disabled, vscodeApi}: {
  limits: NonNullable<SettingsStateSnapshot['workerLimits']>; disabled:boolean; vscodeApi:VsCodeApiLike<SettingsIntent>;
}) {
  const t = useT();
  const fields = ['maxPerSession', 'maxTotal'] as const;
  const [draft, setDraft] = useState({maxPerSession:String(limits.maxPerSession), maxTotal:String(limits.maxTotal)});
  const valid = (field:typeof fields[number]) => /^\d+$/.test(draft[field]) && isWorkerLimit(Number(draft[field]));
  const changed = fields.filter(field => Number(draft[field]) !== limits[field]);
  return <div>
    {fields.map(field => <section className="tc-settings-role" key={field}>
      <label className="tc-settings-role__label" htmlFor={`worker-${field}`}>{t(`worker.${field}`)}</label>
      <div className="tc-settings-role__control"><input id={`worker-${field}`} className="tc-input" inputMode="numeric" value={draft[field]}
        aria-invalid={!valid(field)} aria-describedby={valid(field) ? 'worker-limit-hint' : `worker-${field}-error`} disabled={disabled}
        onChange={e => setDraft({...draft, [field]:e.currentTarget.value})}/>
        {!valid(field) && <small className="tc-field__hint" id={`worker-${field}-error`}>{t('worker.limitInvalid')}</small>}
      </div></section>)}
    <p className="tc-field__hint" id="worker-limit-hint">{t('worker.limitsHint')}</p>
    <button type="button" className="tc-button" disabled={disabled || !fields.every(valid) || !changed.length}
      onClick={() => send(vscodeApi, {type:'updateSubagentSettings', data:{role:'worker', ...Object.fromEntries(changed.map(f => [f, Number(draft[f])]))}})}>{t('worker.saveLimits')}</button>
  </div>;
}

export function SubagentSettingsView({state,cards,vscodeApi}:{state:SettingsStateSnapshot;cards:ProviderCard[];vscodeApi:VsCodeApiLike<SettingsIntent>}) {
  const t=useT();
  useEffect(()=>{
    if (state.focusRole) document.getElementById(`subagent-${state.focusRole.role}`)?.focus();
  },[state.focusRole?.role,state.focusRole?.revision]);
  return <SettingsShell state={state} vscodeApi={vscodeApi}><main className="tc-settings-shell__content">
    <header className="tc-settings-shell__header"><h1>{t('settings.subagents')}</h1></header>
    {state.error && <div className="tc-banner tc-banner--warning" role="alert">{state.error}</div>}{state.warnings?.map(w=><div className="tc-banner tc-banner--warning" key={w} role="alert">{w}</div>)}{state.status && <p role="status">{state.status}</p>}
    <div className="tc-settings-groups">{childRoles.filter(role=>role !== 'worker' || state.subagentModels?.worker !== undefined).map(role=>{
      return <section className="tc-settings-group" key={role} id={`subagent-${role}`} tabIndex={-1}>
        <h2 className="tc-settings-group__title">{childRoleLabel[role]}</h2><p className="tc-muted">{t(`subagent.${role}`)}</p>
        <TaskSettings role={role} state={state} cards={cards} vscodeApi={vscodeApi}/>
        {role === 'worker' && state.workerLimits && state.capabilities.updateSubagentSettings && <WorkerLimitFields
          key={`${state.workerLimits.maxPerSession}/${state.workerLimits.maxTotal}`} limits={state.workerLimits}
          disabled={!state.ready || !!state.workerLimitsSaving || !!state.roleSaving} vscodeApi={vscodeApi}/>}
      </section>;
    })}</div>
  </main></SettingsShell>;
}
