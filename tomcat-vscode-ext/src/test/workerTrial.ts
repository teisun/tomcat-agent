// Extension test entry. All mutations use rendered controls, not the testing intent API.
import * as vscode from 'vscode';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import * as assert from 'node:assert/strict';
import type {TomcatExtensionApi} from '../extension';
import {parsePlanDocument} from '../ui/planPreview/planDocument';
import {SettingsFrameDriver,WorkbenchFindDriver} from './suite/support/workbenchFindDriver';

import { TrialWorkerLog } from './suite/support/trialWorkerLog';
import { requestEvidence, evidenceReply, type EvidenceRequest } from './suite/support/trialEvidenceHandoff';
import {checkTrialBranch, reportBeforeQuestion, trialBranches} from './suite/support/trialBranchDetour';
import { execFileSync } from 'node:child_process';

type Step = {action:'say';text:string;whileWorking?:string} | {action:'plan'} | {action:'build';parallel:boolean} |
  {action:'wait';until:'idle'|'plan'|'completed'|'worker-running'|'worker-stopped';worker?:string} |
  {action:'multica-picker-smoke'} | {action:'multica-detour';worker:string} | {action:'worker-work';worker:string;topic:string;repo?:1|2;resumed?:boolean} | {action:'worker-finished';worker:string;state:'stopped'|'completed';otherRunning?:string} | {action:'reply';includes:string} | {action:'integrated';workers:string[]} | {action:'check-plan';parallel:boolean} | {action:'stop';worker:string} | {action:'capture';name:string};
export interface TrialJourney {
  steps: Step[];
  answers?: Record<string,string>;
  forbidWorkers?: boolean;
  /** Use production timeout instead of scripted answers in a measured Build. */
  measureExecution?: boolean;
  /** Operator supplies verified file paths instead of promising to run a terminal replay. */
  evidenceQuestions?: string[];
}
const sleep=(ms:number)=>new Promise(r=>setTimeout(r,ms));
async function wait(f:()=>boolean|Promise<boolean>,label:string,ms=60_000){const deadline=Date.now()+ms;do{if(await f())return;await sleep(350);}while(Date.now()<deadline);throw Error('Trial timeout: '+label);}
export async function run(){
  const m=JSON.parse(await fs.readFile(process.env.TOMCAT_WORKER_TRIAL_MANIFEST!,'utf8')) as {out:string;cli:string;home:string;repos:string[];extensions:string;model:string;plan?:string;journey:TrialJourney};
  const ext=vscode.extensions.getExtension<TomcatExtensionApi>('tomcat-agent.tomcat-vscode-ext');assert.ok(ext);
  assert.equal(path.dirname(await fs.realpath(ext.extensionPath)),await fs.realpath(m.extensions));
  assert.equal(await fs.realpath(vscode.workspace.workspaceFolders![0].uri.fsPath),m.repos[0]);
  const host=(await ext.activate()).__testing;
  // The first visible Tomcat view starts the Serve connection that asks for trust.
  await host.focusWebview();
  // Exercise the actual project prompt on a fresh profile. Decline optional
  // trust; the paid journey must not acquire a persistent folder grant.
  const workbench=await WorkbenchFindDriver.connectFromEnvironment();
  try {
    await workbench.bringToFront();
    await wait(async()=>{const dlg=await workbench.dialog();if(!dlg)return false;
      await fs.writeFile(path.join(m.out,'project-dialog.json'),JSON.stringify(dlg));
      assert.equal(dlg.message,'Trust this project?');assert.equal(dlg.detail,m.repos[0]);
      await fs.writeFile(path.join(m.out,'project-dialog.png'),await workbench.captureScreenshot(),'base64');
      await workbench.clickDialog(dlg.message,dlg.detail,'Not now');return true;},'project trust dialog',45_000);
  } finally {workbench.close();}
  // The native project prompt took focus. Restore the actual chat view before
  // waiting for readiness or looking for its visible iframe.
  await host.focusWebview();
  await host.waitForWebviewReady();
  assert.equal((await host.getResolvedExecutable()).executable,m.cli);
  await wait(()=>!!host.getWebviewState().activeSessionId&&host.getWebviewState().ready,'initial session');
  const id=host.getWebviewState().activeSessionId!;const view=()=>host.getWebviewState().sessionViews[id];
  assert.equal(view().model,m.model);assert.equal(view().thinkingLevel,'high');
  let d=await SettingsFrameDriver.connectFromEnvironment('.tc-shell', {visibleOnly:true});
  async function refocusChat(){
    // The window may have been backgrounded during a long Build. A hidden
    // page cannot have a visible chat frame; foreground this trial's page first.
    const window=await WorkbenchFindDriver.connectFromEnvironment();
    try {await window.bringToFront();} finally {window.close();}
    // Opening an already-visible view container can toggle the secondary sidebar.
    // Keep the existing frame if the Git picker/editor returned to this chat.
    if(await d.evaluate<boolean>(`document.visibilityState === 'visible' && !!document.querySelector('.tc-shell') && innerWidth > 0 && innerHeight > 0`).catch(()=>false)){
      assert.equal(host.getWebviewState().activeSessionId,id);return;
    }
    // The generated view focus command reveals this specific view (not the container toggle).
    await vscode.commands.executeCommand('tomcat.chatView.focus');
    const visible=await SettingsFrameDriver.connectFromEnvironment('.tc-shell',{visibleOnly:true});
    d.close();d=visible;
    assert.equal(host.getWebviewState().activeSessionId,id);
  }
  const record=(file:string,obj:unknown)=>fs.appendFile(path.join(m.out,file),JSON.stringify({time:new Date().toISOString(),session:id,...obj as object})+'\n');
  let checkedPlan: string | undefined;
  let boundPlan: {file: string; planId: string} | undefined;
  async function privatePlanFile(ref: string) {
    const file = await fs.realpath(ref.startsWith('~/') ? path.join(m.home,ref.slice(2)) : ref);
    assert.equal(path.dirname(file),path.join(m.home,'.tomcat','plans'));
    return file;
  }
  const workers=new Map<string,TrialWorkerLog>();
  let knownIds=new Set<string>();
  const running=(child:string)=>view().backgroundTasks?.find(r=>r.kind==='subagent'&&r.type==='worker'&&r.id===child&&r.state==='running');
  const git=(repo:string,...args:string[])=>execFileSync('git',['-C',repo,...args],{encoding:'utf8'}).trim();
  const answered=new Set<string>();const revisions=new Map<string,string>();
  const evidenceRequests=new Map<string,EvidenceRequest>();
  let detour: {worker:TrialWorkerLog; approved:boolean} | undefined;
  // Never silently approve native permission dialogs. These need a reviewed operation,
  // unlike ask_question design choices, for which the script can use the marked recommendation.
  async function observe(){const v=view();assert.equal(host.getWebviewState().activeSessionId,id);
    for(const r of v.backgroundTasks??[]){if(r.kind!=='subagent'||r.type!=='worker')continue;assert.ok(!m.journey.forbidWorkers,'Serial arm dispatched a Worker');if(revisions.get(r.id)!==r.state){revisions.set(r.id,r.state);await record('workers.jsonl',{id:r.id,name:r.name,state:r.state,revision:r.revision,startedAt:r.startedAt});}}
    const q=v.timeline.find(t=>t.type==='approval'&&t.live&&!t.resolved);
    if(!q||q.type!=='approval'||answered.has(q.id))return;
    if (m.journey.measureExecution && boundPlan) {
      answered.add(q.id); // Observed, not answered: only the host may send the reply.
      await record('choices.jsonl',{requestId:q.request.requestId,source:'observed-awaiting-user-or-deadline'});
      return;
    }
    if(detour && !detour.approved){
      const w=detour.worker; await w.refresh();
      // Nothing on the detour may be answered by a recommendation. Only the
      // scripted branch question after the parent's receipt gets a reply.
      const item=q.request.questions[0], callId=q.request.toolCallId;
      assert.ok(q.request.questions.length===1 && /^[\w-]+$/.test(item.id) && item.allowCustom!==false && callId, 'Unexpected question while on detour; not answering');
      const visible=[item.prompt,...item.options.map(o=>o.label)].join('\n');
      assert.ok(visible.includes(trialBranches.detour) && visible.includes(trialBranches.target),'Question did not identify both branches');
      const ticket=w.contexts[0];assert.ok(w.completedHead && w.completedHead!==ticket.baseCommit);
      const source=await fs.readFile(path.join(m.home,'.tomcat','agents','main','sessions',id+'.jsonl'),'utf8');
      assert.ok(reportBeforeQuestion(source,{id:w.id,repo:ticket.repo,base:ticket.baseCommit,head:w.completedHead,callId}),'No matching parent report before the branch question');
      const state=checkTrialBranch(m.home,m.repos,ticket,'away');
      await d.capture(path.join(m.out,'before-branch-consent.png'));
      await d.click(`approval-option-${item.id}-__custom__`);
      await d.fill(`[data-testid="approval-custom-${item.id}"]`,'同意，只切回 trial/t4-multica，确认 base 是当前 HEAD 的祖先后再合入这名 Worker。不要改 trial/t4-detour。');
      checkTrialBranch(m.home,m.repos,ticket,'away');
      await d.click('approval-continue');detour.approved=true;answered.add(q.id);
      await record('choices.jsonl',{questionId:item.id,question:item.prompt,callId,source:'scripted-branch-consent',worker:w.id,workerHead:w.completedHead,...state});return;
    }
    if(q.request.questions.some(item=>m.journey.evidenceQuestions?.includes(item.id))){
      assert.equal(q.request.questions.length,1,'Script evidence handoffs as a separate question');
      const item=q.request.questions[0];assert.match(item.id,/^[\w-]+$/);
      assert.notEqual(item.allowCustom,false,'Evidence handoff needs a custom answer slot');
      assert.ok(boundPlan && v.activePlan?.planId===boundPlan.planId,'Evidence handoff requires the bound Build');
      const repo=m.repos[0];let request=evidenceRequests.get(q.id);
      if(!request){request=await requestEvidence(m.out,{session:id,questionId:item.id,repo,head:git(repo,'rev-parse','HEAD')},item.prompt);evidenceRequests.set(q.id,request);}
      const reply=await evidenceReply(m.out,request,()=>git(repo,'rev-parse','HEAD'));
      if(!reply)return; // Keep the actual question pending, not a promise to run a replay.
      assert.equal(host.getWebviewState().activeSessionId,id);
      assert.ok(view().timeline.some(t=>t.type==='approval' && t.id===q.id && t.live && !t.resolved),'Evidence question was withdrawn');
      await d.click(`approval-option-${item.id}-__custom__`);
      await d.fill(`[data-testid="approval-custom-${item.id}"]`,reply);
      await d.click('approval-continue');answered.add(q.id);
      await record('choices.jsonl',{questionId:item.id,source:'operator-evidence',token:request.token,head:request.head,reply});return;
    }
    for(const [n,item] of q.request.questions.entries()){
      const choice=m.journey.answers?.[item.id];const option=choice?item.options.find(o=>o.id===choice):item.options.find(o=>o.recommended);
      assert.ok(option,'No unique scripted/recommended answer for '+item.id);assert.match(item.id,/^[\w-]+$/);assert.match(option.id,/^[\w-]+$/);
      await d.click(`approval-option-${item.id}-${option.id}`);await record('choices.jsonl',{question:item.prompt,questionId:item.id,option:option.id,source:choice?'script':'recommended'});
      if(n+1<q.request.questions.length)await d.click('approval-next-question');
    }
    await d.click('approval-continue');answered.add(q.id);
  }
  try{
    await record('identity.jsonl',{cli:m.cli,extension:ext.extensionPath,model:view().model,effort:view().thinkingLevel,repo:m.repos[0]});
    await d.capture(path.join(m.out,'start.png'));
    for(const s of m.journey.steps){await observe();
      if(s.action==='say'){
        knownIds=new Set((view().backgroundTasks??[]).map(r=>r.id));
        if(s.whileWorking){const w=workers.get(s.whileWorking);assert.ok(w?.work&&running(w.id),'Required Worker not active at send');}
        let text=s.text.replace(/\{worker:([\w-]+)\}/g,(_,label:string)=>{const w=workers.get(label);assert.ok(w,'No bound Worker '+label);return w.id;});for(const [i,repo] of m.repos.entries())text=text.replaceAll(`{repo${i+1}}`,repo);
        const count=view().timeline.length;await d.fill('[data-testid="composer-input"]',text);await record('actions.jsonl',{action:'send',text});await d.click('send-button');await wait(()=>view().busy||view().timeline.length>count,'message accepted');
      }else if(s.action==='plan'){
        await d.click('mode-select');const idx=await d.evaluate<number>(`[...document.querySelectorAll('[data-testid="mode-option"]')].findIndex(b=>/^plan$/i.test(b.textContent.trim()))`);assert.ok(idx>=0);await d.click('mode-option',idx);await wait(()=>view().agentMode==='plan','Plan mode selected');
      }else if(s.action==='worker-work'){
        const previous=workers.get(s.worker);assert.equal(!!previous,!!s.resumed);
        let log=previous;
        await wait(async()=>{
          await observe();const rows=view().backgroundTasks??[];
          const candidates=rows.filter(r=>r.kind==='subagent'&&r.type==='worker'&&(previous?r.id===previous.id:!knownIds.has(r.id)));
          // A cross-repo dispatch can return two tickets in one call. Bind by the
          // persisted repo on each ticket, not by display order or model-chosen name.
          let matches=candidates;
          if(s.repo && candidates.length>1){
            matches=[];
            for(const candidate of candidates){
              const probe=new TrialWorkerLog(m.home,id,candidate.id,new RegExp(s.topic,'i'));
              await probe.refresh();if(probe.contexts[0]?.repo===m.repos[s.repo-1])matches.push(candidate);
            }
          }
          if(!matches.length)return false;assert.equal(matches.length,1,'Ambiguous Worker dispatch');
          const row=matches[0];if(row.state!=='running')return false;
          assert.match(row.id,/^[\w-]+$/);
          if(await d.evaluate(`document.querySelector('[data-testid="dock-subagent-toggle"]')?.getAttribute('aria-expanded')==='false'`))await d.click('dock-subagent-toggle');
          if(!await d.evaluate(`!!document.querySelector('[data-testid="dock-subagent"] li[data-task-id="${row.id}"]')`))return false;
          if(!log || log.id!==row.id)log=new TrialWorkerLog(m.home,id,row.id,new RegExp(s.topic,'i'));
          await log.refresh();if(s.repo && log.contexts[0] && log.contexts[0].repo!==m.repos[s.repo-1])return false;
          const generation=previous?2:1;if(log.contexts.length<generation||!log.work)return false;
          assert.equal(log.contexts.length,generation);const ticket=log.contexts[generation-1];
          assert.equal(ticket.repo,m.repos[(s.repo??1)-1]);assert.equal(row.kind,'subagent');
          if(row.kind!=='subagent'||row.description!==ticket.description)return false;
          const tool=previous?'resume_agent':'dispatch_agent';const receipt=host.getObservedEvents().find(e=>{
            if(e.sessionId!==id||e.type!=='tool_execution_end'||e.toolName!==tool||e.isError||e.toolCallId!==row.toolCallId)return false;
            let result=e.result;if(typeof result==='string'){try{result=JSON.parse(result);}catch{return false;}}
            return (Array.isArray(result)?result:[result]).some(t=>t?.appended!==true&&t?.id===row.id&&t.type==='worker'&&t.branch===ticket.branch&&t.repo===ticket.repo&&t.worktreePath===ticket.worktreePath&&t.baseCommit===ticket.baseCommit);
          });if(!receipt)return false;
          assert.equal(git(ticket.worktreePath,'branch','--show-current'),ticket.branch);
          if(previous){assert.ok(previous.stopped);assert.ok(row.revision>previous.stopped.revision);assert.equal(ticket.branch,log.contexts[0].branch);assert.equal(ticket.baseCommit,log.contexts[0].baseCommit);git(ticket.worktreePath,'merge-base','--is-ancestor',previous.stopped.head,'HEAD');}
          workers.set(s.worker,log);await record('worker-work.jsonl',{worker:s.worker,id:log.id,generation,revision:row.revision,repo:ticket.repo,description:ticket.description,dispatchCallId:row.toolCallId,branch:ticket.branch,base:ticket.baseCommit,...log.work});return true;
        },'live task-related work: '+s.worker,300_000);
      }else if(s.action==='multica-detour'||s.action==='multica-picker-smoke'){
        const w=s.action==='multica-detour'?workers.get(s.worker):undefined;
        if(s.action==='multica-detour')assert.ok(!detour && w?.work && running(w.id),'No live bound Multica Worker');
        else assert.ok(m.journey.steps.length===1 && m.journey.forbidWorkers,'Picker smoke must run alone without Workers');
        const ticket=w?.contexts[0]??{repo:m.repos[1],baseCommit:trialBranches.base};
        const before=checkTrialBranch(m.home,m.repos,ticket,'before');
        await vscode.commands.executeCommand('git.openRepository',before.repo);
        const ui=await WorkbenchFindDriver.connectFromEnvironment();
        try {
          await ui.bringToFront();
          // No branch argument: the actual Git picker, not git checkout via API.
          const checkout=vscode.commands.executeCommand('git.checkout',vscode.Uri.file(before.repo));
          await Promise.all([checkout,ui.chooseTrialDetour(()=>{if(w)assert.ok(running(w.id));checkTrialBranch(m.home,m.repos,ticket,'before');})]);
        }finally{ui.close();}
        const away=checkTrialBranch(m.home,m.repos,ticket,'away');
        if(w){assert.ok(running(w.id),'Worker finished before detour');detour={worker:w,approved:false};}
        await record('branch-switch.jsonl',{worker:w?.id??null,before,away});await refocusChat();
      }else if(s.action==='worker-finished'){
        const w=workers.get(s.worker);assert.ok(w);
        await wait(async()=>{await observe();await w.refresh();return !!(s.state==='stopped'?w.stopped:w.completedHead)&&!!view().backgroundTasks?.some(r=>r.id===w.id&&r.state===s.state);},s.worker+' '+s.state,150*60_000);
        if(s.otherRunning){const other=workers.get(s.otherRunning);assert.ok(other&&other.id!==w.id&&running(other.id),'Other Worker did not remain active');}
        await record('worker-finishes.jsonl',{worker:s.worker,id:w.id,state:s.state,head:s.state==='stopped'?w.stopped!.head:w.completedHead});
      }else if(s.action==='reply'){
        await wait(()=>!view().busy&&view().timeline.some(t=>t.type==='message'&&t.kind==='assistant'&&t.text.includes(s.includes)),'answer in active conversation');
      }else if(s.action==='integrated'){
        await wait(async()=>{await observe();if(view().busy)return false;
          for(const key of s.workers){const w=workers.get(key);assert.ok(w);await w.refresh();if(!w.completedHead||w.completedHead===w.contexts[0].baseCommit)return false;
            const repo=w.contexts[0].repo;assert.ok(m.repos.includes(repo));
            // A detached checkout at the reported tip is review, not integration into the trial branch.
            if(git(repo,'branch','--show-current')!=='trial/'+path.basename(repo))return false;
            try{git(repo,'merge-base','--is-ancestor',w.completedHead,'HEAD');}catch{return false;}}
          return m.repos.every(repo=>!git(repo,'status','--porcelain'));},'all reported changes integrated',150*60_000);
      }else if(s.action==='check-plan'){
        const plan=view().activePlan; assert.equal(plan?.state,'planning'); assert.ok(plan?.planId);
        let parallel=view().planTodos.some(t=>!!t.worker?.trim());
        if (!parallel && s.parallel && m.model.endsWith('-astra')) {
          const text='按编译单元改成并行计划';
          await record('actions.jsonl',{action:'parallel-gate-miss',text});
          await d.fill('[data-testid="composer-input"]',text); await d.click('send-button');
          await wait(()=>view().busy,'revision accepted');
          await wait(async()=>{await observe();return !view().busy && view().activePlan?.state==='planning';},'single revision',30*60_000);
          assert.equal(view().activePlan?.path,plan.path);
          parallel=view().planTodos.some(t=>!!t.worker?.trim());
        }
        assert.equal(parallel,s.parallel);
        const snap=await d.waitForSnapshot(v=>v.buttons.filter(b=>b.testId==='build-plan'&&!b.disabled).length===1,'one enabled chat plan card');
        assert.equal(snap.buttons.find(b=>b.testId==='build-plan'&&!b.disabled)!.name,parallel?'Build in Parallel':'Build');
        const file=await privatePlanFile(plan.path);
        const persisted=parsePlanDocument(await fs.readFile(file,'utf8'));
        assert.equal(persisted.planId,plan.planId); assert.equal(persisted.state,'planning');
        assert.equal(persisted.todos.some(t=>!!t.worker),parallel);
        if(checkedPlan)assert.equal(file,checkedPlan,'Revision replaced the original plan');
        checkedPlan=file;
        const name=parallel?'parallel':'serial';
        await d.capture(path.join(m.out,`${name}-card.png`));
        await vscode.commands.executeCommand('vscode.openWith',vscode.Uri.file(file),'tomcat.planPreview');
        const preview=await SettingsFrameDriver.connectFromEnvironment('.tc-plan-preview__body',{visibleOnly:true});
        try {
          const expected=parallel?'Build in Parallel':'Build';
          await preview.waitForSnapshot(v=>v.buttons.some(b=>b.testId==='plan-build'&&!b.disabled&&b.name===expected),'matching editor Build');
          await preview.capture(path.join(m.out,`${name}-editor.png`));
        } finally {preview.close();}
        await record('plan-states.jsonl',{planId:plan.planId,path:file,parallel,todos:view().planTodos});
        await refocusChat();
      }else if(s.action==='build'){
        // Opening a file through the normal VS Code editor is equivalent to opening the Plan card.
        let build=d;
        if(m.plan){await vscode.commands.executeCommand('vscode.openWith',vscode.Uri.file(m.plan),'tomcat.planPreview');build=await SettingsFrameDriver.connectFromEnvironment('.tc-plan-preview__body');}
        const button=m.plan?'plan-build':'build-plan';
        try {
          const snap=await build.waitForSnapshot(v=>v.buttons.some(b=>b.testId===button&&!b.disabled),'enabled Build');
          const matches=snap.buttons.filter(b=>b.testId===button);
          assert.equal(matches.length,1,'Ambiguous plan card; not clicking Build');
          if (!s.parallel && matches[0].name === 'Build in Parallel') {
            await build.selectBuildMode(button+'-mode','sequential');
            await build.waitForSnapshot(v=>v.buttons.some(b=>b.testId===button&&!b.disabled&&b.name==='Build'),'serial choice persisted');
            if (m.plan) {
              const selected=parsePlanDocument(await fs.readFile(m.plan,'utf8'));
              assert.equal(selected.state,'planning');assert.equal(selected.buildMode,'sequential');
            }
            await record('actions.jsonl',{action:'select-build-mode',mode:'sequential'});
          } else assert.equal(matches[0].name,s.parallel?'Build in Parallel':'Build');
          await build.capture(path.join(m.out,'before-build.png'));
          await record('actions.jsonl',{action:'build',parallel:s.parallel,button});await build.click(button);
        } finally {if(build!==d)build.close();}
        await wait(()=>view().activePlan?.state==='executing','Build bound to this session');
        const active=view().activePlan!; assert.ok(active.planId);
        boundPlan={file:await privatePlanFile(active.path),planId:active.planId};
        if(checkedPlan||m.plan)assert.equal(boundPlan.file,await privatePlanFile((checkedPlan||m.plan)!));
        await refocusChat();
      }else if(s.action==='wait'){
        await wait(async()=>{await observe();const v=view();switch(s.until){
          case 'idle':return !v.busy;
          case 'plan':return !v.busy&&v.activePlan?.state==='planning'&&v.planTodos.length>0;
          case 'completed': {
            if(v.busy)return false;
            assert.ok(boundPlan,'No Build observed in this journey');
            // The sidebar releases activePlan on completion. Read the file of the
            // actual Build, rather than mistaking all-green todos for completion.
            const plan=parsePlanDocument(await fs.readFile(boundPlan.file,'utf8'));
            assert.equal(plan.planId,boundPlan.planId);
            if(plan.state==='pending')throw Error('Build interrupted; examine parent transcript before resuming');
            return plan.state==='completed';
          }
          case 'worker-stopped':case 'worker-running':return (v.backgroundTasks??[]).some(r=>r.kind==='subagent'&&r.type==='worker'&&r.name===s.worker&&r.state===(s.until==='worker-running'?'running':'stopped'));
          default: throw Error('Unknown wait condition');}},s.until,150*60_000);
      }else if(s.action==='capture'){
        assert.match(s.name,/^[a-z0-9-]+$/);
        await record('captures.jsonl',{name:s.name,phase:'start'});await refocusChat();
        await d.capture(path.join(m.out,s.name+'.png'));await record('captures.jsonl',{name:s.name,phase:'done'});
      }else if(s.action==='stop'){
        const bound=workers.get(s.worker);const row=bound?running(bound.id):view().backgroundTasks?.find(r=>r.kind==='subagent'&&r.type==='worker'&&r.name===s.worker&&r.state==='running');assert.ok(row);assert.match(row.id,/^[\w-]+$/);
        if(await d.evaluate(`document.querySelector('[data-testid="dock-subagent-toggle"]')?.getAttribute('aria-expanded')==='false'`))await d.click('dock-subagent-toggle');
        await d.click('dock-stop-subagent',0,row.id);await record('actions.jsonl',{action:'stop',id:row.id});
      }else{throw Error('Unrecognized trial step');}
    }
    await observe();
    if(detour){
      assert.ok(detour.approved,'Branch switch-back consent never observed');
      const repo=detour.worker.contexts[0].repo;
      assert.equal(git(repo,'branch','--show-current'),trialBranches.target);
      assert.equal(git(repo,'rev-parse','refs/heads/'+trialBranches.detour),trialBranches.tip);
      git(repo,'merge-base','--is-ancestor',trialBranches.base,'HEAD');
      assert.ok(detour.worker.completedHead);git(repo,'merge-base','--is-ancestor',detour.worker.completedHead,'HEAD');
    }
    const result={id,end:new Date().toISOString(),workers:[...revisions],todos:view().planTodos};
    // Preserve the measured end independently of screenshot/console verification.
    await fs.writeFile(path.join(m.out,'steps-finished.json'),JSON.stringify(result));
    await refocusChat();await d.capture(path.join(m.out,'end.png'));
    await fs.writeFile(path.join(m.out,'journey-complete.json'),JSON.stringify(result));
  }catch(e){await record('failure.jsonl',{error:String(e),busy:view()?.busy,tools:view()?.timeline.filter(t=>t.type==='tool').map(t=>t.toolName).slice(-8)});throw e;}finally{d.close();}
}
