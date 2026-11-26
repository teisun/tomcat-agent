// Read-only field-trial accounting. Use one dedicated session and clone per run.
import { execFileSync } from 'node:child_process';
import { createReadStream } from 'node:fs';
import { readdir } from 'node:fs/promises';
import { basename, dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';

async function* rows(file) {
  let number = 0;
  for await (const line of createInterface({ input: createReadStream(file), crlfDelay: Infinity })) {
    number++;
    if (!line.trim()) continue;
    try { yield JSON.parse(line); } catch { throw Error(`${basename(file)}:${number}: invalid JSONL`); }
  }
}
function time(value) {
  const t = typeof value === 'number' ? value : Date.parse(value);
  if (!Number.isFinite(t)) throw Error('invalid trial timestamp');
  return t;
}
function account(sum, message) {
  if (message?.role !== 'assistant') return;
  // Superseded replies still incurred cost. Cache and reasoning tokens are already included.
  sum.messages++;
  const u = message.usage;
  const tokens = u?.total_tokens ?? (u?.prompt_tokens + u?.completion_tokens);
  if (Number.isSafeInteger(tokens) && tokens >= 0) sum.reported += tokens;
  else sum.missing++;
  const input=u?.prompt_tokens, hit=u?.cache_read_tokens, output=u?.completion_tokens;
  if ([input,hit,output].every(v=>Number.isSafeInteger(v) && v>=0) && hit<=input) {
    sum.uncachedPlusOutput+=input-hit+output;
    sum.cacheRead+=hit;
  } else sum.missingBreakdown++; // Do not turn an unreported cache field into zero.
}
export function overlapMs(intervals) {
  // Wall time with >=2 active Workers; three simultaneous Workers do not triple count.
  const changes = new Map();
  for (const {start,end} of intervals) {
    if (end < start) throw Error('Worker ended before starting');
    changes.set(start,(changes.get(start) ?? 0)+1);
    changes.set(end,(changes.get(end) ?? 0)-1);
  }
  let active=0, prev=0, overlap=0;
  for (const [at,delta] of [...changes].sort((a,b)=>a[0]-b[0])) {
    if (active>=2) overlap+=at-prev;
    active+=delta; prev=at;
  }
  return overlap;
}
export function repoFacts(repo, base) {
  if (!/^(?:[a-f\d]{40}|[a-f\d]{64})$/i.test(base)) throw Error('pin base to a full commit id');
  const git = (...args) => execFileSync('git',['--no-optional-locks','-c','core.fsmonitor=false','-C',repo,...args],{encoding:'utf8'}).trimEnd();
  git('merge-base','--is-ancestor',base,'HEAD');
  const lines = text => text ? text.split('\n') : [];
  const workers = 'refs/heads/tomcat/worker-*';
  return {repo:resolve(repo),base,head:git('rev-parse','HEAD'),
    merges:lines(git('rev-list','--first-parent','--merges',`${base}..HEAD`)),
    mergedWorkerBranches:lines(git('for-each-ref','--merged=HEAD','--format=%(refname:short)',workers)),
    unmergedWorkerBranches:lines(git('for-each-ref','--no-merged=HEAD','--format=%(refname:short)',workers)),
    worktrees:git('worktree','list','--porcelain','-z').split('\0').filter(v=>v.startsWith('worktree ')).map(v=>v.slice(9)),
    changes:git('status','--porcelain=v1','-z','--untracked-files=all','--ignore-submodules=none').split('\0').filter(Boolean)};
}
export async function trialFacts({parent,children,start,end,repos=[]}) {
  start=time(start); end=time(end);
  if (end<=start) throw Error('supply the actual request/build and acceptance timestamps in order');
  const cost = () => ({reported:0,missing:0,messages:0,uncachedPlusOutput:0,cacheRead:0,missingBreakdown:0});
  const deliveries=new Map();
  let id; const parentCost=cost(), childCost=cost();
  const expected=new Set(), seen=new Set(), intervals=[], incomplete=[], missingUsage=[];
  for await (const row of rows(parent)) {
    if (row.type==='session') id=row.id;
    if (time(row.timestamp)<start || time(row.timestamp)>end) continue;
    if (row.type==='message') {
      const m=row.message; account(parentCost,m);
      if (m?.role==='user' && m.kind==='signal' && m.name?.startsWith('subagent_report_')) {
        let report;
        try { report=JSON.parse(m.content); } catch { continue; }
        if (report?.source==='subagent_report' && report.type==='worker' && typeof report.childSessionId==='string') {
          const receipts=deliveries.get(report.childSessionId) ?? [];
          receipts.push({at:time(row.timestamp), state:report.status}); deliveries.set(report.childSessionId, receipts);
        }
      }
    }
    if (row.child_session_id && /\.started$/.test(row.event ?? '')) expected.add(row.child_session_id);
  }
  if (!id || !/^[\w-]+$/.test(id)) throw Error('invalid parent session header');
  let entries;
  try { entries=await readdir(children,{withFileTypes:true}); } catch(e) { if(e.code!=='ENOENT') throw e; entries=[]; }
  for (const file of entries) {
    if (!file.isFile() || !file.name.startsWith(`${id}-child-`) || !/^[\w-]+\.jsonl$/.test(file.name)) continue; // Exclude .preheat/.tool_display/.user_messages sidecars.
    const child=file.name.slice(0,-6), usage=cost(); let owned=false, role, running=false;
    for await (const row of rows(join(children,file.name))) {
      if (row.type==='session' && row.id!==child) throw Error(`child header mismatch: ${child}`);
      if (row.event==='subagent.transcript.meta') {
        owned=row.parent_session_id===id && row.child_session_id===child; role=row.subagent_type; if(owned) seen.add(child);
      }
      if (!owned) continue;
      const t=time(row.timestamp);
      if(t>=start && t<=end && row.type==='message') account(usage,row.message);
      if(role!=='worker') continue;
      if(row.event==='worker.context' && t>=start && t<=end) running=true;
      if(row.event==='subagent.finished' && row.row?.id===child && t>=start && t<=end) {
        intervals.push({id:child,start:Math.max(start,time(row.row.startedAt)),end:Math.min(end,time(row.row.endedAt)),state:row.row.state}); running=false;
      }
    }
    if(running) incomplete.push(child);
    if(expected.has(child) && !usage.messages) missingUsage.push(child);
    for(const key of Object.keys(usage)) childCost[key]+=usage[key];
  }
  const missingChildren=[...expected].filter(c=>!seen.has(c));
  const fullBreakdown=parentCost.messages>0 && !parentCost.missingBreakdown && !childCost.missingBreakdown && !missingChildren.length && !incomplete.length && !missingUsage.length;
  const reportDelivery=intervals.map(({id,start:startedAt,end:endedAt,state})=>{
    const receipts=deliveries.get(id) ?? [];
    const nextRun=intervals.find(r=>r.id===id && r.start>startedAt);
    const candidates=receipts.filter(r=>r.state===state && r.at>=endedAt && (!nextRun || r.at<nextRun.end));
    const receivedAt=candidates.length===1 ? candidates[0].at : null;
    return {id,state,startedAt,endedAt,receivedAt,delayMs:receivedAt===null ? null : receivedAt-endedAt};
  });
  return {session:id,wallMs:end-start,parentCost,childCost,reportDelivery,
    uncachedPlusOutput:fullBreakdown ? parentCost.uncachedPlusOutput+childCost.uncachedPlusOutput : null,
    cacheRead:fullBreakdown ? parentCost.cacheRead+childCost.cacheRead : null,totalTokens:!parentCost.messages || parentCost.missing+childCost.missing || missingChildren.length || incomplete.length || missingUsage.length ? null : parentCost.reported+childCost.reported,
    intervals,overlapMs:incomplete.length || missingChildren.length ? null : overlapMs(intervals),incomplete,missingChildren,missingUsage,repositories:repos.map(([repo,base])=>repoFacts(repo,base))};
}
if (process.argv[1] && import.meta.url===pathToFileURL(resolve(process.argv[1])).href) {
  const [parent,start,end,...pairs]=process.argv.slice(2);
  if (!parent || !end || !pairs.length || pairs.length%2) throw Error('usage: node scripts/worker-trial-facts.mjs PARENT.jsonl START_ISO END_ISO REPO BASE_SHA [REPO BASE_SHA ...]');
  const children=join(dirname(dirname(resolve(parent))),'subagent-sessions');
  const repos=pairs.flatMap((v,i)=>i%2 ? [] : [[v,pairs[i+1]]]);
  console.log(JSON.stringify(await trialFacts({parent,children,start,end,repos}),null,2));
}
