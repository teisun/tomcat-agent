import { useLayoutEffect, useRef } from 'react';
import { useT } from '../i18n/LocaleProvider';
import { activeTask, type ChildTask } from '../../../src/shared/backgroundTasks';
import type { WebviewSessionSnapshot } from '../types';
import { useAutoScroll } from '../useAutoScroll';
import { useHistoryPagination } from '../useHistoryPagination';
import { TranscriptView } from './TranscriptView';
import { roleLabel, taskActivity, TaskStatusIcon, TaskLine, TasksContext } from './BackgroundTasks';

import { DockSection } from './DockSection';
import { TodoItems } from './TodoListWidget';
import { thinkingLevelLabel } from './modelLabel';

const noop = () => {};
type Props = { row: ChildTask; view?: WebviewSessionSnapshot; pending: boolean; back(): void; older(): void; openFile(path: string): void };

export function ChildConversation({row, view, pending, back, older, openFile}: Props) {
  const t = useT();
  const shells = activeTask(row) ? (view?.backgroundTasks ?? []).filter(r => r.kind === 'shell' && activeTask(r)) : [];
  const todos = view?.sessionTodos ?? [];
  const title = useRef<HTMLHeadingElement>(null);
  const streamRef = useRef<HTMLElement>(null);
  const transcriptRef = useRef<HTMLElement>(null);
  const timeline = view?.timeline.filter(i => i.type !== 'approval' && i.type !== 'plan' && i.type !== 'checkpoint') ?? [];
  const users = timeline.filter(i => i.type === 'message' && i.kind === 'user');
  const oldestItemId = timeline[0]?.id ?? null;
  useLayoutEffect(() => { title.current?.focus({preventScroll: true}); }, [row.id]);
  const { bottomSpacerHeight } = useAutoScroll({
    containerRef: streamRef, contentRef: transcriptRef, contentKey: `${row.id}:${timeline.length}`,
    contentMounted: !!view, latestUserMessageId: users.at(-1)?.id ?? null,
    oldestItemKey: oldestItemId, resetKey: row.id, userMessageCount: users.length,
  });
  const loadEarlier = useHistoryPagination({streamRef, sessionId: row.id, hasMore: view?.hasMoreHistory, loading: view?.historyLoading,
    itemCount: timeline.length, oldestItemId, request: older});
  return <main className="tc-shell" data-testid="readonly-child-view">
    <header className="tc-child-header">
      <div className="tc-child-header__bar">
        <button type="button" className="tc-child-header__back" data-testid="child-back" onClick={back}>
          <span aria-hidden="true" className="codicon codicon-arrow-left"/>{t('child.parent')}
          {pending && <><span aria-hidden="true" className="tc-child-header__pending"/><span className="tc-visually-hidden">{t('child.parentPending')}</span></>}
        </button>
        <small><TaskStatusIcon state={row.state}/>{[row.name, roleLabel(row.type), row.model, thinkingLevelLabel(row.thinkingLevel, t), taskActivity(row)].filter(Boolean).join(' · ')}</small>
      </div>
      <h2 ref={title} tabIndex={-1} title={row.description}>{row.description}</h2>
    </header>
    <div className="tc-stream-shell"><section className="tc-stream" ref={streamRef}>
      <div className="tc-history-loader-slot">{(!view || view.historyLoading) && <span role="status" className="tc-history-loader">{t('chat.loadingHistory')}</span>}{loadEarlier && <button type="button" className="tc-link-button" onClick={loadEarlier}>{t('chat.loadEarlier')}</button>}</div>
      {view && <TranscriptView readOnly busy={row.state === 'running'} timeline={timeline} transcriptRef={transcriptRef}
        bottomSpacerHeight={bottomSpacerHeight} canBuildPlan={false} onOpenFile={openFile} onOpenPlanFile={openFile}
        onAnswer={noop} onBuildPlan={noop} onApprovalDraftChange={noop} onSetBuildModel={noop}
        onSelectSpeed={noop} onSelectContextWindow={noop} onSelectThinkingLevel={noop}/>}
    </section></div>
    {row.type === 'worker' && <div key={row.id} className="tc-dock-stack" data-testid="worker-dock">
      <DockSection label="shell" title={`${t('dock.label.shell')} · ${shells.length}`} testId="worker-shells">
        {shells.length ? <TasksContext.Provider value={{rows:shells}}><ul className="tc-task-list">{shells.map(shell => <TaskLine key={shell.id} row={shell}/>)}</ul></TasksContext.Provider> : <small>{t('worker.noShell')}</small>}
      </DockSection>
      <DockSection label="todos" title={`${t('dock.label.todos')} · ${todos.length}`} testId="worker-todos">
        {todos.length ? <TodoItems todos={todos}/> : <small>{t('worker.noTodos')}</small>}
      </DockSection>
    </div>}
    <footer className="tc-observer-notice"><span aria-hidden="true" className="codicon codicon-lock"/> {t('child.readOnly')}</footer>
  </main>;
}
