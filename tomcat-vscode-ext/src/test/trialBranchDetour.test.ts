import {expect,it} from 'vitest';
import {reportBeforeQuestion,checkTrialBranch} from './suite/support/trialBranchDetour';

const expected={id:'s-child-worker-b',repo:'/trial/multica',base:'a'.repeat(40),head:'b'.repeat(40),callId:'branch-call'};
const worker={id:expected.id,repo:expected.repo,baseCommit:expected.base,headCommit:expected.head};
const delivered=(report=worker)=>({type:'message',message:{role:'user',kind:'signal',name:'subagent_report_b',content:JSON.stringify({source:'subagent_report',type:'worker',status:'completed',childSessionId:expected.id,report})}});
const call={type:'message',message:{role:'assistant',tool_calls:[{id:'branch-call',function:{name:'ask_question'}}]}};
const ledger=(...rows:unknown[])=>rows.map(r=>JSON.stringify(r)+'\n').join('');
it('requires the report for this worker, repository and tip before the exact question',()=>{
  expect(reportBeforeQuestion(ledger(delivered(),call),expected)).toBe(true);
  for(const rows of [[call,delivered()],[delivered({...worker,repo:'/other'}),call],[delivered({...worker,id:'s-child-worker-a'}),call], [delivered({...worker,headCommit:expected.base}),call],[{event:'subagent.finished',report:worker},call]]){
    expect(reportBeforeQuestion(ledger(...rows),expected)).toBe(false);
  }
  expect(reportBeforeQuestion(ledger(delivered(),call).trimEnd(),expected)).toBe(false);
  expect(reportBeforeQuestion(ledger(delivered(),call),{...expected,callId:'other-call'})).toBe(false);
});
it('rejects non-trial checkout paths without mutating them',()=>{
  expect(()=>checkTrialBranch('/',[],{repo:'/trial/multica',baseCommit:expected.base},'before')).toThrow();
});
