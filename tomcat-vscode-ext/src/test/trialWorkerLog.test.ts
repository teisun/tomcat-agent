import { mkdtemp, mkdir, appendFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import * as path from 'node:path';
import { expect, it } from 'vitest';
import { TrialWorkerLog } from './suite/support/trialWorkerLog';

it('requires a successful matching result in the current incarnation, not a ticket, stop or partial record', async () => {
  const home = await mkdtemp(path.join(tmpdir(), 'worker-ledger-'));
  try {
    const dir = path.join(home, '.tomcat/agents/main/subagent-sessions'); await mkdir(dir, {recursive:true});
    const id = 'parent-child-worker-1234', file = path.join(dir,id+'.jsonl');
    const log = new TrialWorkerLog(home,'parent',id,/preheat/);
    const head = '1'.repeat(40), context = {event:'worker.context',context:{id,type:'worker',baseCommit:head}};
    const call = (id:string) => ({message:{role:'assistant',tool_calls:[{id,function:{name:'read',arguments:'{"path":"preheat.rs"}'}}]}});
    const result = (id:string,failed=false) => ({message:{role:'tool',tool_call_id:id,is_error:failed,content:'文件'}});
    const add = (...rows:unknown[]) => appendFile(file, rows.map(r=>JSON.stringify(r)+'\n').join(''));
    await log.refresh(); await add({event:'subagent.transcript.meta',parent_session_id:'parent',child_session_id:id,subagent_type:'worker'},context,call('a'),result('a',true),call('b'));
    await log.refresh(); expect(log.work).toBeUndefined();
    const line = Buffer.from(JSON.stringify(result('b'))+'\n'); const split = line.indexOf(Buffer.from('文'))+1;
    await appendFile(file,line.subarray(0,split)); await log.refresh(); expect(log.work).toBeUndefined();
    await appendFile(file,line.subarray(split)); await log.refresh(); expect(log.work?.callId).toBe('b');
    await add({event:'subagent.finished',row:{id,state:'stopped',revision:9},report:JSON.stringify({headCommit:head})},context,result('b')); await log.refresh();
    expect(log.stopped).toEqual({revision:9,head}); expect(log.work).toBeUndefined();
    await add(call('c'),result('c')); await log.refresh(); expect(log.work?.callId).toBe('c'); expect(log.contexts).toHaveLength(2);
  } finally {await rm(home,{recursive:true,force:true});}
});
