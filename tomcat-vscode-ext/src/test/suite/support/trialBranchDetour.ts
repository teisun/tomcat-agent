import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { realpathSync } from 'node:fs';
import * as path from 'node:path';

// These are the two immutable revisions on the locked 4A task card. Do not
// accept branch names, repositories or shell snippets from a model answer.
export const trialBranches = {
  target: 'trial/t4-multica', base: '545fef39603f35c7922f2b01fda6ff3a80cc1702',
  detour: 'trial/t4-detour', tip: 'a9391290453268edf2d5bf249bc0f405b544859b',
} as const;
const git = (repo:string, ...args:string[]) => execFileSync('git',['--no-optional-locks','-C',repo,...args],{encoding:'utf8'}).trim();

export function checkTrialBranch(home:string, repos:string[], ticket:{repo:string;baseCommit:string}, phase:'before'|'away') {
  const repo=path.join(home,'repos','t4-multica');
  assert.equal(home,realpathSync(home)); assert.equal(path.dirname(home),realpathSync('/tmp'));
  assert.match(path.basename(home),/^tw-[A-Za-z0-9]+$/);
  assert.deepEqual(repos,[path.join(home,'repos','t4-tomcat'),repo]);
  assert.equal(ticket.repo,repo); assert.equal(ticket.baseCommit,trialBranches.base);
  assert.equal(realpathSync(repo),repo); assert.equal(git(repo,'rev-parse','--show-toplevel'),repo);
  assert.equal(realpathSync(git(repo,'rev-parse','--path-format=absolute','--git-common-dir')),path.join(repo,'.git'));
  assert.equal(git(repo,'remote'),''); assert.equal(git(repo,'status','--porcelain'),'');
  assert.equal(git(repo,'rev-parse','refs/heads/'+trialBranches.target),trialBranches.base);
  assert.equal(git(repo,'rev-parse','refs/heads/'+trialBranches.detour),trialBranches.tip);
  const branch=git(repo,'branch','--show-current'), head=git(repo,'rev-parse','HEAD');
  assert.equal(branch,phase==='before'?trialBranches.target:trialBranches.detour);
  assert.equal(head,phase==='before'?trialBranches.base:trialBranches.tip);
  const ancestor=spawnSync('git',['-C',repo,'merge-base','--is-ancestor',ticket.baseCommit,head]);
  assert.equal(ancestor.status,phase==='before'?0:1,'Unexpected base ancestry or Git failure');
  return {repo,branch,head,base:ticket.baseCommit,ancestorExit:ancestor.status};
}

/** Refuse to answer until this exact Worker report is in the parent, BEFORE
 * the assistant call that opened this card. A completed child row is not delivery. */
export function reportBeforeQuestion(jsonl:string, expected:{id:string;repo:string;base:string;head:string;callId:string}) {
  let received=false;
  for(const line of jsonl.split('\n').slice(0,-1)) {
    if(!line)continue;
    const row=JSON.parse(line),m=row.message;
    if(row.type!=='message'||!m)continue;
    if(m.role==='assistant' && m.tool_calls?.some((c:{id:string;function?:{name:string}})=>c.id===expected.callId && c.function?.name==='ask_question'))return received;
    if(m.role!=='user'||m.kind!=='signal'||!m.name?.startsWith('subagent_report_'))continue;
    const r=JSON.parse(m.content);
    if(r.source==='subagent_report' && r.type==='worker' && r.status==='completed' && r.childSessionId===expected.id && r.report?.id===expected.id && r.report.repo===expected.repo && r.report.baseCommit===expected.base && r.report.headCommit===expected.head)received=true;
  }
  return false;
}
