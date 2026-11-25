// Supervised operator for ONE rendered worker.env dialog in the private trial.
// No control frames, shell execution, grants for folders, or unattended approval loop.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import {execFileSync} from 'node:child_process';
import {WorkbenchFindDriver} from '../src/test/suite/support/workbenchFindDriver';

async function main() {
  const [run, worker, sha] = process.argv.slice(2);
  assert.ok(run && worker && process.argv.length <= 5, 'usage: review-worker-trial-dialog.ts /path/to/evidence/run.json WORKER [REVIEWED_SHA256]');
  assert.match(worker, /^[a-zA-Z0-9_-]{1,32}$/);
  if (sha !== undefined) assert.match(sha, /^[a-f0-9]{64}$/);
  const file = await fs.realpath(run);
  const home = path.dirname(path.dirname(file));
  assert.equal(path.dirname(home), await fs.realpath('/tmp'));
  assert.match(path.basename(home), /^tw-[a-zA-Z0-9]+$/);
  const out = path.join(home, 'evidence');
  assert.equal(file,path.join(out,'run.json'));
  const m = JSON.parse(await fs.readFile(file,'utf8'));
  assert.equal(m.home,home); assert.equal(m.out,out);
  assert.ok(Number.isInteger(m.cdpPort) && m.cdpPort>0 && m.cdpPort<65536);
  process.env.TOMCAT_E2E_CDP_PORT=String(m.cdpPort);
  const ui=await WorkbenchFindDriver.connectFromEnvironment();
  try {
    const dialog=await ui.dialog(); assert.ok(dialog,'No visible workbench dialog');
    assert.ok(dialog.message.startsWith(`Worker: ${worker} · `),'Not the requested Worker');
    const match=/^Run ([^\n]+) as a shell script to initialize this Worker's environment \(cwd: ([^\n]+)\)\.$/.exec(dialog.detail);
    assert.ok(match && dialog.buttons.includes('Allow once'),'Not a one-time Worker initialization request');
    const [,hook,cwd]=match;
    assert.equal(await fs.realpath(hook),hook); assert.equal(await fs.realpath(cwd),cwd);
    const repo=path.dirname(path.dirname(hook));
    assert.equal(path.dirname(repo),path.join(home,'repos'));assert.ok(m.repos.includes(repo));
    assert.equal(hook,path.join(repo,'.agents','worker.env'));
    assert.ok(cwd.startsWith(home+path.sep));
    const git=(dir:string,args:string[])=>execFileSync('git',['--no-optional-locks','-C',dir,...args],{maxBuffer:64*1024});
    assert.equal(git(cwd,['rev-parse','--show-toplevel']).toString().trim(),cwd);
    assert.equal(await fs.realpath(git(cwd,['rev-parse','--path-format=absolute','--git-common-dir']).toString().trim()),path.join(repo,'.git'));
    assert.match(git(cwd,['branch','--show-current']).toString().trim(),/^tomcat\/worker-[a-f0-9]+$/);
    const bytes=await fs.readFile(hook);assert.ok(bytes.length <= 64*1024);
    assert.ok(bytes.equals(git(cwd,['show','HEAD:.agents/worker.env'])),'Source and worker commit disagree');
    const digest=createHash('sha256').update(bytes).digest('hex');
    if(sha === undefined){console.log(JSON.stringify({source:dialog.message,hook,cwd,sha256:digest}));return;}
    assert.equal(digest,sha,'The reviewed bytes changed; no action taken');
    const name=worker+'-'+Date.now();
    await fs.writeFile(path.join(out,name+'-approval.png'),await ui.captureScreenshot(),'base64');
    await ui.clickDialog(dialog.message,dialog.detail,'Allow once');
    await fs.appendFile(path.join(out,'native-choices.jsonl'),JSON.stringify({time:new Date().toISOString(),source:dialog.message,hook,cwd,digest,choice:'Allow once',screenshot:name+'-approval.png'})+'\n');
    console.log('Clicked Allow once for',worker);
  } finally {ui.close();}
}
main().catch(e=>{console.error(e instanceof Error?e.message:'Dialog review failed');process.exitCode=1;});
