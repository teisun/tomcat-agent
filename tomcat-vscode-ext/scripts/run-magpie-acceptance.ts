import assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { TomcatMessenger } from '../src/serveClient/TomcatMessenger';
import { initializeServe } from '../src/serveClient/initialize';
import { baseline, fixture, repo, sha } from './magpieFixture';

type Fixture = Awaited<ReturnType<typeof fixture>>;
const pkg = path.join(repo, 'tomcat-magpie-plugin');
const A = 'fixture-a/vendor/alpha', B = 'fixture-b/beta', G = 'group/fixture-order';
const local = (id: string) => `magpie/${id}`;
const model = (f: Fixture, id: string) => f.mp('tomcat', id);
async function tree(dir: string): Promise<Record<string,string>> {
  const files: Record<string,string> = {};
  for (const entry of await fs.readdir(dir,{withFileTypes:true})) {
    const file = path.join(dir,entry.name);
    if(entry.isFile()) files[file]=await sha(file);
    if(entry.isDirectory()) Object.assign(files,await tree(file));
  }
  return files;
}
async function assertNotDetected(f: Fixture) {
  const output = await f.mp('ls').catch(error => {
    if (!String(error).includes('no supported agents found on this machine')) throw error;
    return '';
  });
  assert.doesNotMatch(output,/Tomcat AI Agent/);
}
async function discovery() {
  const f = await fixture();
  try {
    const bin=path.join(f.home,'bin'); await fs.mkdir(bin);
    await fs.writeFile(path.join(bin,'tomcat'),'#!/bin/sh\nexit 0\n',{mode:0o700});
    f.env.PATH=bin+':/usr/bin:/bin'; await f.mp('plugin','add',pkg);
    await assertNotDetected(f);
    await assert.rejects(fs.access(path.join(f.home,'.tomcat')), {code:'ENOENT'});
    await f.receipt('path-only',{detected:false});
  } finally {await f.cleanup();}
}
async function seed(f: Fixture) {
  await f.init(); await f.manual('mine','original',f.server.baseUrl,'own');
  await f.tc('model','default','mine');
  const dir = path.join(f.home,'.tomcat'); const before=await tree(dir);
  await f.mp('plugin','add',pkg); const ls=await f.mp('ls');
  assert.deepEqual(await tree(dir),before); assert.equal(ls.match(/Tomcat AI Agent/g)?.length,1);
  await f.receipt('discovery',{ls, tomcatFilesUnchanged:Object.keys(before).length});
  await f.gateway();
}
async function stage(f:Fixture, name:string) {
  const config=await fs.readFile(path.join(f.home,'.tomcat/tomcat.config.toml'),'utf8');
  const fragment=JSON.parse(await fs.readFile(path.join(f.home,'.tomcat/models.d/magpie.json'),'utf8'));
  const selected=/^default_model\s*=\s*["']([^"']*)["']/m.exec(config)?.[1];
  await f.receipt(name,{default_model:selected??null,fragment:{...fragment,...(fragment.api_key?{api_key:'[redacted]'}:{})}});
  return {selected,fragment,config};
}
async function preserved(f:Fixture) {return Promise.all(['models.toml','assets/.env'].map(file=>sha(path.join(f.home,'.tomcat',file))));}
async function restore(action:'off'|'rm'|'default', start:'absent'|'own-pick'|'external-pick'|'untouched') {
  const f=await fixture();
  try {
    await seed(f); const file=path.join(f.home,'.tomcat/tomcat.config.toml');
    if(start==='absent') await fs.writeFile(file,(await fs.readFile(file,'utf8')).replace(/^default_model\s*=.*\n/m,''));
    const before=await preserved(f), original=await fs.readFile(file,'utf8');
    await model(f,A); await stage(f,'connect'); await model(f,B); await stage(f,'switch');
    if(start==='external-pick'||start==='own-pick') {
      await f.tc('model','default',local(G)); assert.ok((await f.mp('ls')).includes(local(G)));
      if(start==='own-pick') {await f.manual('another','original',f.server.baseUrl,'own'); await f.tc('model','default','another');}
    }
    const protectedBytes=await preserved(f);
    if(action==='default') await model(f,'default'); else await f.mp('plugin',action,pkg);
    const after=await stage(f,action);
    assert.deepEqual(after.fragment,{}); assert.equal(after.selected,start==='absent'?undefined:start==='own-pick'?'another':'mine');
    const {warnings = []}=JSON.parse(await f.tc('serve','models'));
    assert.deepEqual(warnings,[],'an empty disconnected fragment is not a catalog warning');
    await f.receipt('restored-warnings',warnings);
    if(start==='untouched') assert.equal(after.config,original);
    assert.deepEqual(await preserved(f),protectedBytes);
    if(start!=='own-pick') assert.deepEqual(protectedBytes,before);
    if(action!=='default') await assertNotDetected(f);
    if(after.selected) {
      assert.match(await f.run(f.binary,['code'],'restored request\n'),/fixture-reply/);
      assert.equal(f.captures().at(-1)?.model,'original'); await f.receipt('restored-route',f.captures());
    }
  } finally {await f.cleanup();}
}
async function cliServe() {
  const f=await fixture(); let messenger:TomcatMessenger|undefined;
  try {
    await seed(f);
    // Transition from a usable manual gateway route; the generated catalog
    // must coexist with it and with this user's independent credential slot.
    await f.manual('manual-demo',A,`http://${f.addr}/v1`,'magpie');
    await f.tc('model','default','manual-demo');
    assert.match(await f.run(f.binary,['code'],'manual route\n'),/fixture-reply/);
    await f.tc('model','default','mine');
    const before=await preserved(f);
    await model(f,A); const first=await stage(f,'connect'); await model(f,A);
    assert.deepEqual((await stage(f,'reapply')).fragment,first.fragment);
    assert.deepEqual(first.fragment.models.map((m:{id:string})=>m.id).sort(),[A,B,G].map(local).sort());
    const offline=await f.tc('serve','models'); assert.ok(!offline.includes(first.fragment.api_key));
    assert.ok(!((await f.tc('model','list')).includes(first.fragment.api_key)));
    assert.ok(JSON.parse(offline).models.some((m:{id:string;source:string})=>m.id===local(A)&&m.source==='managed'));
    const doctor=await f.tc('doctor');
    assert.match(doctor,/An external program supplies the key/);
    assert.ok(doctor.includes(local(A)));
    assert.doesNotMatch(doctor,/MAGPIE_API_KEY|API key is not configured/);
    await f.receipt('doctor-managed',{model:local(A),externalKeyReported:true});
    messenger=new TomcatMessenger({executable:f.binary,cwd:f.workspace,env:f.env}); await initializeServe(messenger);
    const pid=async()=>JSON.parse(await f.tc('serve','status')).pid as number;
    const initialPid=await pid(); assert.ok(initialPid>1);
    const session=async()=>{const r=await messenger!.request({type:'new_session',params:{cwd:f.workspace}}); assert.ok(r.success && r.sessionId,r.error); return r.sessionId;};
    const available=await session();
    assert.ok((await messenger.request({type:'set_model',model:local(G),sessionId:available})).success);
    assert.ok((await messenger.request({type:'update_subagent_settings',role:'explorer',model:local(G)})).success);
    const pinned=await session(); assert.ok((await messenger.request({type:'set_model',model:'mine',sessionId:pinned})).success);
    const send=async(id:string,expected:string,text:string)=>{
      const start=f.captures().length;
      let idle=false; const events:string[]=[];
      const sub=messenger!.onEvent(e=>{if(e.sessionId===id){ events.push(JSON.stringify(e)); if(e.type==='agent_idle') idle=true; }});
      try {const result=await messenger!.request({type:'prompt',sessionId:id,text}); assert.ok(result.success,result.error);
        for(let i=0;i<300&&!idle;i++) await delay(100);
        assert.ok(idle,'no agent_idle'); assert.match(events.join(''),/fixture-reply|fixture-/);
        const rows=f.captures().slice(start); assert.ok(rows.length && rows.every(r=>r.model===expected && r.stream),JSON.stringify(rows));
        if(text.includes('fixture-tool-round')) assert.ok(rows.some(r=>String(r.toolResult).includes('fixture-marker.txt')));
      } finally {sub.dispose();}
    };
    for(const [ref,wire] of [[A,'vendor/alpha'],[B,'beta'],[G,'beta'],['default','original']]) {
      let held: Promise<void> | undefined;
      if (ref === B) {
        const begin=f.captures().length;
        held=send(await session(),'vendor/alpha','fixture-held-request');
        // Wait until the *upstream* has received A, not merely for prompt ACK.
        void held.catch(()=>{});
        for(let i=0;i<150 && f.captures().length===begin;i++) await delay(100);
        assert.equal(f.captures()[begin]?.model,'vendor/alpha');
      }
      if(ref!==A) await model(f,ref);
      const current=await stage(f,ref.replaceAll('/','-'));
      const list=await messenger.request({type:'list_models'}); assert.ok(list.success,list.error);
      if(held) { f.releaseHeld(); await held; }
      assert.ok(!JSON.stringify(list).includes(first.fragment.api_key));
      assert.equal(current.selected,ref==='default'?'mine':local(ref));
      // code resumes the current project session; do not accidentally test
      // the pinned Serve conversation as the new CLI default.
      await f.tc('session','new','--scope','code');
      const begin=f.captures().length;
      assert.match(await f.run(f.binary,['code'],`CLI ${ref}\n`),/fixture-reply/);
      assert.equal(f.captures()[begin]?.model,wire);
      await send(await session(),wire,ref===A?'fixture-tool-round':'Serve '+ref);
      await send(pinned,'original','unchanged pinned session');
      await f.receipt('routes',f.captures()); assert.equal(await pid(),initialPid);
    }
    await f.receipt('serve-identity',{pid:initialPid,after:await pid()});
    const usage=await f.mp('usage','--csv','all'); await f.receipt('usage',usage);
    for(const ref of [A,B,G]) assert.ok(usage.includes(`,tomcat,${ref},`),ref);
    assert.deepEqual(await preserved(f),before);
  } finally {try{await messenger?.disposeAsync();} finally {await f.cleanup();}}
}
// Count utility traffic too: corrupt catalogs must never silently reroute.
async function failureIsolation() {
  const f=await fixture();
  try {
    await seed(f); await model(f,A);
    const file=path.join(f.home,'.tomcat/models.d/magpie.json');
    const fragment=await fs.readFile(file,'utf8');
    f.env.MAGPIE_API_KEY='wrong-fixture-tag';
    f.env.TOMCAT__LOG__FILE_ENABLED='true'; f.env.RUST_LOG='debug';
    assert.match(await f.run(f.binary,['code'],'environment collision\n'),/fixture-reply/);
    assert.ok((await f.mp('usage','--csv','all')).includes(`,tomcat,${A},`));
    const logDir=path.join(f.home,'.tomcat/agents/main/logs');
    const logs=Object.keys(await tree(logDir)); assert.ok(logs.length);
    for(const log of logs) assert.ok(!(await fs.readFile(log,'utf8')).includes(JSON.parse(fragment).api_key));
    await f.receipt('log-scan',{filesScanned:logs.length,leaked:false});
    const count=f.server.capturedRequests().length;
    for (const corrupt of [true,false]) {
      if(corrupt) await fs.writeFile(file,'{');
      else {
        await fs.writeFile(file,fragment);
        f.env.TOMCAT__STORAGE__WORK_DIR=path.join(f.home,'other-work-dir');
        await fs.mkdir(f.env.TOMCAT__STORAGE__WORK_DIR);
      }
      const list=JSON.parse(await f.tc('serve','models'));
      assert.ok(!list.models.some((m:{id:string})=>m.id===local(A)));
      if(corrupt) assert.ok(list.warnings.some((w:string)=>w.includes('invalid JSON')));
      await assert.rejects(f.run(f.binary,['code'],'do not reroute\n'),/not in the catalog/);
      assert.equal(f.server.capturedRequests().length,count);
      await f.receipt(corrupt?'corrupt':'custom-work-dir',{defaultModel:list.defaultModelId,newRequests:0});
    }
  } finally {f.env.TOMCAT__STORAGE__WORK_DIR=path.join(f.home,'.tomcat'); await f.cleanup();}
}
async function main() {
  const phase=process.argv[2];
  const phases: Record<string,()=>Promise<void>>={baseline, failures:failureIsolation, 'cli-serve':async()=>{
    await discovery(); await cliServe(); await failureIsolation(); await restore('default','untouched'); await restore('off','absent'); await restore('rm','external-pick'); await restore('default','own-pick');
  }, vscode:async()=>{const f=await fixture(); try {await seed(f); await model(f,A); const {vscodeAcceptance}=await import('./magpieVisual'); await vscodeAcceptance(f); } finally {await f.cleanup();}}};
  if(phase) {assert.ok(phases[phase],'unknown phase: '+phase); await phases[phase]();}
  else {await phases['cli-serve'](); await phases.vscode();}
}
main().catch(e=>{console.error(e);process.exitCode=1;});
