import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { trialFacts, overlapMs } from './worker-trial-facts.mjs';

test('cost includes children once; overlaps are wall time; merge and residue come from real Git',async t=>{
  const root=await mkdtemp(join(tmpdir(),'worker-facts-')); t.after(()=>rm(root,{recursive:true,force:true}));
  const git=(...args)=>execFileSync('git',['-C',root,...args],{encoding:'utf8'}).trim();
  git('init','-q','-b','main');git('config','user.name','fixture');git('config','user.email','fixture@example.invalid');git('commit','--allow-empty','-qm','base');const base=git('rev-parse','HEAD');
  git('switch','-qc','tomcat/worker-a');git('commit','--allow-empty','-qm','a');git('switch','-q','main');git('merge','--no-ff','-qm','integrate','tomcat/worker-a');
  const m=60_000, timestamp=i=>new Date(i*m).toISOString(),children=join(root,'children'),parent=join(root,'p.jsonl');await mkdir(children);
  const save=(file,rows)=>writeFile(file,rows.map(r=>JSON.stringify(r)).join('\n')+'\n');
  const used=(minutes,n)=>({timestamp:timestamp(minutes),type:'message',message:{role:'assistant',usage:{prompt_tokens:n-1,completion_tokens:1,total_tokens:n,cache_read_tokens:2}}});
  const receipt=(suffix,minutes,status='completed')=>({type:'message',timestamp:timestamp(minutes),message:{role:'user',kind:'signal',name:'subagent_report_batch',content:JSON.stringify({source:'subagent_report',type:'worker',status,childSessionId:`p-child-worker-${suffix}`})}});
  await save(parent,[{type:'session',id:'p',timestamp:timestamp(0)},used(0,99),used(13,9),receipt('a',22+1/3),receipt('b',38)]);
  for(const [suffix,a,b,n] of [['a',2,22,12],['b',12,32,19]]) {
    const id=`p-child-worker-${suffix}`;await save(join(children,`${id}.jsonl`),[{type:'session',id,timestamp:timestamp(a)},
      {type:'custom',event:'subagent.transcript.meta',parent_session_id:'p',child_session_id:id,subagent_type:'worker',timestamp:timestamp(a)},used(a+1,n),
      {type:'custom',event:'subagent.finished',row:{id,startedAt:a*m,endedAt:b*m,state:'completed'},timestamp:timestamp(b)}]);
  }
  // Sidecars are not child ledgers and may use a different header/format.
  await save(join(children,'p-child-worker-a.preheat.jsonl'),[{type:'session',id:'p-child-worker-a'}]);
  const facts=await trialFacts({parent,children,start:timestamp(1),end:timestamp(41),repos:[[root,base]]});
  assert.equal(facts.wallMs,40*m);assert.equal(facts.overlapMs,10*m);assert.equal(facts.totalTokens,40);assert.equal(facts.intervals.length,2);
  assert.equal(facts.uncachedPlusOutput,34);assert.equal(facts.cacheRead,6);
  assert.deepEqual(facts.reportDelivery.map(r=>r.delayMs),[20_000,6*m]);
  assert.equal(facts.repositories[0].merges.length,1);assert.deepEqual(facts.repositories[0].mergedWorkerBranches,['tomcat/worker-a']);assert.equal(facts.repositories[0].worktrees.length,1);
  assert.equal(overlapMs([{start:0,end:10},{start:3,end:8},{start:5,end:12}]),7);
  await save(parent,[{type:'session',id:'p',timestamp:timestamp(0)},{type:'message',message:{role:'assistant'},timestamp:timestamp(3)}]);
  const collect=()=>trialFacts({parent,children,start:timestamp(1),end:timestamp(41)});
  const noUsage=await collect();assert.equal(noUsage.totalTokens,null);assert.equal(noUsage.uncachedPlusOutput,null);
  assert.ok(noUsage.reportDelivery.every(r=>r.delayMs===null));
  const header={type:'session',id:'p',timestamp:timestamp(0)};
  await save(parent,[header,receipt('a',23,'stopped')]);
  assert.equal((await collect()).reportDelivery.find(r=>r.id.endsWith('-a')).receivedAt,null,'a stop notification does not acknowledge completed work');
  await save(parent,[header]);assert.equal((await collect()).totalTokens,null);
  const id='p-child-worker-c';await save(parent,[header,used(3,1),{type:'custom',event:'worker.started',child_session_id:id,timestamp:timestamp(2)}]);
  assert.deepEqual((await collect()).missingChildren,[id]);
  await save(join(children,`${id}.jsonl`),[{...header,id},{type:'custom',event:'subagent.transcript.meta',parent_session_id:'p',child_session_id:id,subagent_type:'worker',timestamp:timestamp(2)},{type:'custom',event:'worker.context',timestamp:timestamp(2)}]);
  const partial=await collect();assert.deepEqual(partial.incomplete,[id]);assert.deepEqual(partial.missingUsage,[id]);assert.equal(partial.totalTokens,null);assert.equal(partial.overlapMs,null);
});
