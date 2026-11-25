// Extension test entry. All mutations use rendered controls, not the testing intent API.
import * as vscode from 'vscode';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import * as assert from 'node:assert/strict';
import type {TomcatExtensionApi} from '../extension';
import {SettingsFrameDriver,WorkbenchFindDriver} from './suite/support/workbenchFindDriver';

type Step = {action:'say';text:string} | {action:'plan'} | {action:'build';parallel:boolean} |
  {action:'wait';until:'idle'|'plan'|'completed'|'worker-running'|'worker-stopped';worker?:string} |
  {action:'stop';worker:string} | {action:'capture';name:string};
export interface TrialJourney {steps:Step[]; answers?:Record<string,string>; forbidWorkers?:boolean}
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
    await wait(async()=>{const dlg=await workbench.dialog();if(!dlg)return false;
      await fs.writeFile(path.join(m.out,'project-dialog.json'),JSON.stringify(dlg));
      assert.equal(dlg.message,'Trust this project?');assert.equal(dlg.detail,m.repos[0]);
      await fs.writeFile(path.join(m.out,'project-dialog.png'),await workbench.captureScreenshot(),'base64');
      await workbench.clickDialog(dlg.message,dlg.detail,'Not now');return true;},'project trust dialog',45_000);
  } finally {workbench.close();}
  await host.waitForWebviewReady();
  assert.equal((await host.getResolvedExecutable()).executable,m.cli);
  await wait(()=>!!host.getWebviewState().activeSessionId&&host.getWebviewState().ready,'initial session');
  const id=host.getWebviewState().activeSessionId!;const view=()=>host.getWebviewState().sessionViews[id];
  assert.equal(view().model,m.model);assert.equal(view().thinkingLevel,'high');
  let d=await SettingsFrameDriver.connectFromEnvironment('.tc-shell', {visibleOnly:true});
  async function refocusChat(){
    await host.focusWebview();
    const visible=await SettingsFrameDriver.connectFromEnvironment('.tc-shell',{visibleOnly:true});
    d.close();d=visible;
    assert.equal(host.getWebviewState().activeSessionId,id);
  }
  const record=(file:string,obj:unknown)=>fs.appendFile(path.join(m.out,file),JSON.stringify({time:new Date().toISOString(),session:id,...obj as object})+'\n');
  const answered=new Set<string>();const revisions=new Map<string,string>();
  // Never silently approve native permission dialogs. These need a reviewed operation,
  // unlike ask_question design choices, for which the script can use the marked recommendation.
  async function observe(){const v=view();assert.equal(host.getWebviewState().activeSessionId,id);
    for(const r of v.backgroundTasks??[]){if(r.kind!=='subagent'||r.type!=='worker')continue;assert.ok(!m.journey.forbidWorkers,'Serial arm dispatched a Worker');if(revisions.get(r.id)!==r.state){revisions.set(r.id,r.state);await record('workers.jsonl',{id:r.id,name:r.name,state:r.state,revision:r.revision,startedAt:r.startedAt});}}
    const q=v.timeline.find(t=>t.type==='approval'&&t.live&&!t.resolved);
    if(!q||q.type!=='approval'||answered.has(q.id))return;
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
        let text=s.text;for(const [i,repo] of m.repos.entries())text=text.replaceAll(`{repo${i+1}}`,repo);
        const count=view().timeline.length;await d.fill('[data-testid="composer-input"]',text);await record('actions.jsonl',{action:'send',text});await d.click('send-button');await wait(()=>view().busy||view().timeline.length>count,'message accepted');
      }else if(s.action==='plan'){
        await d.click('mode-select');const idx=await d.evaluate<number>(`[...document.querySelectorAll('[data-testid="mode-option"]')].findIndex(b=>/^plan$/i.test(b.textContent.trim()))`);assert.ok(idx>=0);await d.click('mode-option',idx);await wait(()=>view().agentMode==='plan','Plan mode selected');
      }else if(s.action==='build'){
        // Opening a file through the normal VS Code editor is equivalent to opening the Plan card.
        let build=d;
        if(m.plan){await vscode.commands.executeCommand('vscode.openWith',vscode.Uri.file(m.plan),'tomcat.planPreview');build=await SettingsFrameDriver.connectFromEnvironment('.tc-plan-preview__body');}
        try{const snap=await build.waitForSnapshot(s=>s.buttons.some(b=>b.testId==='plan-build'&&!b.disabled),'enabled Build');assert.equal(/parallel/i.test(snap.buttons.find(b=>b.testId==='plan-build')!.name),s.parallel);await build.capture(path.join(m.out,'before-build.png'));await record('actions.jsonl',{action:'build',parallel:s.parallel});await build.click('plan-build');}finally{if(build!==d)build.close();}
        await wait(()=>view().activePlan?.state==='executing','Build bound to this session');await refocusChat();
      }else if(s.action==='wait'){
        await wait(async()=>{await observe();const v=view();switch(s.until){
          case 'idle':return !v.busy;
          case 'plan':return !v.busy&&v.planTodos.length>0;
          case 'completed':if(!v.busy && v.activePlan?.state==='pending')throw Error('Build interrupted; examine parent transcript before resuming');return !v.busy && (v.activePlan?.state==='completed'||(v.planTodos.length>0 && v.planTodos.every(t=>t.status==='completed')));
          case 'worker-stopped':case 'worker-running':return (v.backgroundTasks??[]).some(r=>r.kind==='subagent'&&r.type==='worker'&&r.name===s.worker&&r.state===(s.until==='worker-running'?'running':'stopped'));
          default: throw Error('Unknown wait condition');}},s.until,150*60_000);
      }else if(s.action==='capture'){assert.match(s.name,/^[a-z0-9-]+$/);await d.capture(path.join(m.out,s.name+'.png'));
      }else if(s.action==='stop'){
        const row=view().backgroundTasks?.find(r=>r.kind==='subagent'&&r.type==='worker'&&r.name===s.worker&&r.state==='running');assert.ok(row);assert.match(row.id,/^[\w-]+$/);
        if(await d.evaluate(`document.querySelector('[data-testid="dock-subagent-toggle"]')?.getAttribute('aria-expanded')==='false'`))await d.click('dock-subagent-toggle');
        const ix=await d.evaluate<number>(`[...document.querySelectorAll('[data-testid="dock-stop-subagent"]')].findIndex(b=>b.closest('li').dataset.taskId===${JSON.stringify(row.id)})`);assert.ok(ix>=0);await d.click('dock-stop-subagent',ix);await record('actions.jsonl',{action:'stop',id:row.id});
      }else{throw Error('Unrecognized trial step');}
    }
    await observe();
    const result={id,end:new Date().toISOString(),workers:[...revisions],todos:view().planTodos};
    // Preserve the measured end independently of screenshot/console verification.
    await fs.writeFile(path.join(m.out,'steps-finished.json'),JSON.stringify(result));
    await refocusChat();await d.capture(path.join(m.out,'end.png'));
    await fs.writeFile(path.join(m.out,'journey-complete.json'),JSON.stringify(result));
  }catch(e){await record('failure.jsonl',{error:String(e),busy:view()?.busy,tools:view()?.timeline.filter(t=>t.type==='tool').map(t=>t.toolName).slice(-8)});throw e;}finally{d.close();}
}
