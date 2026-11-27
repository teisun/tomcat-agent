import * as assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { randomUUID } from 'node:crypto';

/** Opt-in operator step, not a test verdict. Never execute a command proposed in a question. */
export interface EvidenceRequest {
  token: string; session: string; questionId: string; repo: string; head: string;
}

export async function requestEvidence(out:string, identity:Omit<EvidenceRequest,'token'>, prompt:string):Promise<EvidenceRequest> {
  const request={...identity,token:randomUUID()};
  await fs.appendFile(path.join(out,'operator-requests.jsonl'), JSON.stringify({...request,prompt,time:new Date().toISOString()})+'\n',{mode:0o600});
  return request;
}

/** The operator publishes a single JSON receipt by rename after running/reviewing the replay.
 * An absent receipt leaves the real question open. Reject stale replies and path escapes.
 * Send paths only: the parent must read the files and decide what passed. */
export async function evidenceReply(out:string, request:EvidenceRequest, currentHead:()=>string):Promise<string|undefined> {
  const receipt=path.join(out,`reply-${request.token}.json`);
  const stat=await fs.lstat(receipt).catch((e:NodeJS.ErrnoException)=>{if(e.code==='ENOENT')return undefined;throw e;});
  if(!stat)return undefined;
  assert.ok(stat.isFile() && stat.size>0 && stat.size<=16_384,'Invalid operator receipt');
  const reply=JSON.parse(await fs.readFile(receipt,'utf8'));
  for(const key of ['token','session','questionId','head'] as const)assert.equal(reply[key],request[key],`Stale operator receipt: ${key}`);
  assert.equal(currentHead(),request.head,'Trial HEAD changed during the replay');
  assert.ok(Array.isArray(reply.files) && reply.files.length>0 && reply.files.length<=32,'Supply 1–32 evidence files');
  const paths:string[]=[];
  for(const name of reply.files){
    assert.ok(typeof name==='string' && name.length<=400 && /^\.agents\/acceptance\/(?:[\w.-]+\/)*[\w.-]+$/.test(name) && !name.split('/').some(p=>p==='.'||p==='..'),'Invalid evidence path');
    const file=path.join(request.repo,name);
    assert.equal(await fs.realpath(file),file,'Evidence must not traverse symlinks');
    const s=await fs.stat(file);assert.ok(s.isFile() && s.size>0,'Missing or empty evidence');
    paths.push(name);
  }
  return `Independent terminal evidence for ${request.head} (review the files before deciding acceptance):\n`+paths.join('\n');
}
