// Paid, opt-in: never inherit the launcher's credentials or target its checkout/service.
import assert from 'node:assert/strict';
import { spawnSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { constants } from 'node:fs';
import * as fs from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import { parseEnv } from 'node:util';
import { resolveVsCodeCli, resolveVsCodeExecutable, seedChatUserSettings } from './e2eHostFixture';
import { reserveLoopbackPort } from './vscodeLaunchEnv';
import type { TrialJourney } from '../src/test/workerTrial';

const ext = path.resolve(__dirname, '..');
const model = 'nickmjiang/gpt-6.2-sol';
interface Spec {
  cli: string; cliSha: string; vsix: string; vsixSha: string;
  repos: {source: string; base: string; arm: string; detour?: string}[];
  journey: TrialJourney;
  frozenPlan?: {file: string; sha: string};
  // Independent prepared caches only. Never import ~/.cargo/credentials, npmrc or gitconfig.
  cargoRegistry?: string; targetSeed?: string;
}
function command(bin: string, args: string[], cwd: string, env: NodeJS.ProcessEnv) {
  const r = spawnSync(bin, args, {cwd, env, encoding:'utf8', timeout:120_000, stdio:['ignore','pipe','pipe']});
  if (r.status !== 0) throw Error(`${path.basename(bin)} ${args[0]} failed (${r.status ?? r.signal}); raw process output withheld`);
  return r.stdout.trim();
}
async function pin(source: string, dest: string, expected: string) {
  assert.match(expected,/^[a-f0-9]{64}$/);
  await fs.copyFile(source,dest,constants.COPYFILE_EXCL | constants.COPYFILE_FICLONE);
  const digest=createHash('sha256').update(await fs.readFile(dest)).digest('hex');
  assert.equal(digest, expected, `Candidate bytes do not match: ${dest}`);
}
async function main() {
  assert.equal(process.argv.length,3,'usage: tsx scripts/run-vscode-worker-trial.ts SPEC.json');
  const spec: Spec=JSON.parse(await fs.readFile(process.argv[2],'utf8'));
  assert.ok(spec.repos.length>=1 && spec.repos.length<=2);
  assert.ok(Array.isArray(spec.journey.steps));
  // Use short socket paths, including on Darwin where os.tmpdir() can be very long.
  const home=await fs.realpath(await fs.mkdtemp(path.join(process.platform==='win32'?os.tmpdir():'/tmp','tw-')));
  process.umask(0o077);
  const sub=(...s:string[])=>path.join(home,...s);
  const out=sub('evidence'),profile=sub('profile'),extensions=sub('extensions'),assets=sub('.tomcat','assets');
  const cli=sub('candidate',process.platform==='win32'?'tomcat.exe':'tomcat'),vsix=sub('candidate','candidate.vsix');
  const dirs=[out,profile,extensions,assets,path.dirname(cli),sub('tmp'),sub('cargo'),sub('npm'),sub('target')];
  for (const dir of dirs) await fs.mkdir(dir,{recursive:true, mode:0o700});
  console.log('Private Worker trial:',out);
  const scopeEnv: NodeJS.ProcessEnv={HOME:home,USERPROFILE:home,TMPDIR:sub('tmp'),TEMP:sub('tmp'),TMP:sub('tmp'),
    SHELL:'/bin/sh',PATH:process.env.PATH, LANG:'en_US.UTF-8', TOMCAT_HOST_LOCALE:'en',GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:sub('gitconfig'),
    GIT_AUTHOR_NAME:'Worker Trial',GIT_COMMITTER_NAME:'Worker Trial',GIT_AUTHOR_EMAIL:'trial@example.invalid',GIT_COMMITTER_EMAIL:'trial@example.invalid',
    CARGO_HOME:sub('cargo'),CARGO_BUILD_JOBS:'2',CARGO_NET_OFFLINE:'true',npm_config_cache:sub('npm'),npm_config_userconfig:sub('npmrc')};
  if (process.platform==='win32') throw Error('This trial runner currently requires POSIX 0600 files and the POSIX trial toolchains.');
  // Use real toolchain executables instead of rustup looking for a toolchain under a new HOME.
  const tool=spawnSync('rustup',['which','cargo'],{encoding:'utf8'});
  if(tool.status===0) scopeEnv.PATH=path.dirname(tool.stdout.trim())+path.delimiter+scopeEnv.PATH;
  await pin(spec.cli,cli,spec.cliSha); await fs.chmod(cli,0o500);await pin(spec.vsix,vsix,spec.vsixSha);
  for(const [src,dst] of [[spec.cargoRegistry,sub('cargo','registry')],[spec.targetSeed,sub('target','baseline')]] as const) {
    if(src) await fs.cp(src,dst,{recursive:true,errorOnExist:true,force:false,mode:constants.COPYFILE_FICLONE});
  }
  await fs.writeFile(sub('npmrc'),'');
  const repos:string[]=[];
  for(const r of spec.repos) {
    assert.match(r.arm,/^[a-z][a-z0-9-]{0,31}$/);assert.match(r.base,/^[a-f0-9]{40}$/);
    const repo=sub('repos',r.arm); await fs.mkdir(repo,{recursive:true});const git=(...args:string[])=>command('git',args,repo,scopeEnv);
    git('init','-q','-b','trial/'+r.arm);git('fetch','--no-tags','--no-recurse-submodules',await fs.realpath(r.source),r.base);
    git('switch','--detach',r.base);git('switch','-c','trial/'+r.arm);
    if(r.detour) {assert.match(r.detour,/^[a-f0-9]{40}$/);git('fetch','--no-tags',await fs.realpath(r.source),r.detour);git('branch','trial/t4-detour',r.detour);}
    assert.equal(git('rev-parse','HEAD'),r.base);assert.equal(git('remote'),'');assert.equal(git('status','--porcelain'),'');repos.push(repo);
  }
  const cwd=repos[0];
  if(spec.targetSeed) { await fs.rename(sub('target','baseline'),path.join(cwd,'tomcat','target')); }
  const baseEnv={...scopeEnv,TOMCAT_VSCODE_TEST_DEFAULT_CWD:cwd,TOMCAT_VSCODE_TEST_SUPPRESS_EXIT_PROMPT:'1'};
  await seedChatUserSettings(profile);const settings=sub('profile','User','settings.json');
  await fs.writeFile(settings,JSON.stringify({...JSON.parse(await fs.readFile(settings,'utf8')),'tomcat.path':cli,'tomcat.plan.buildModel':model,
    'window.dialogStyle':'custom','telemetry.telemetryLevel':'off','extensions.autoUpdate':false,'extensions.autoCheckUpdates':false,'update.mode':'none','security.workspace.trust.enabled':false}));
  const write=(name:string,body:string)=>fs.writeFile(sub('.tomcat',name),body,{mode:0o600,flag:'wx'});
  await write('mcp.json','{"mcpServers":{}}');
  await write('tomcat.config.toml',`[llm]\ndefault_model = "${model}"\ntitle_model = "${model}"\n[llm.thinking]\nenabled = true\nlevel = "high"\n[context]\ncompaction_model = "${model}"\n[subagents.worker]\nmodel = "${model}"\n[workspace]\nworkspace_roots = ${JSON.stringify(repos)}\n`);
  await write('models.toml',`[[models]]\nid = "${model}"\nmodel_name = "gpt-6.2-sol"\nprovider = "nickmjiang"\napi = "openai-responses"\napi_key_env = "NICKMJIANG_API_KEY"\nbase_url = "https://sub2api.nickmjiang.online/v1"\ncontext_window = 400000\ncontext_window_options = [400000,1050000]\nmax_output_tokens = 128000\nthinking_format = "openai"\nsupported_reasoning_levels = ["low","medium","high","xhigh","max"]\ncapabilities = {vision=true,files=true,tools=true,reasoning=true,web_search=false}\n`);
  let plan:string|undefined;
  if(spec.frozenPlan){const src=spec.frozenPlan.file;const id=(await fs.readFile(src,'utf8')).match(/^plan_id: ([a-z0-9_-]+)$/m)?.[1];assert.ok(id);await fs.mkdir(sub('.tomcat','plans'));plan=sub('.tomcat','plans',id+'.plan.md');await pin(src,plan,spec.frozenPlan.sha);const fm=(await fs.readFile(plan,'utf8')).split('\n---\n')[0];assert.match(fm,/^state: planning$/m);assert.doesNotMatch(fm,/^session_(key|id): (?!null$).+/m);}
  const flags=[`--user-data-dir=${profile}`,`--extensions-dir=${extensions}`];
  command(resolveVsCodeCli(),[...flags,'--install-extension',vsix],cwd,baseEnv);
  const installed=command(resolveVsCodeCli(),[...flags,'--list-extensions','--show-versions'],cwd,baseEnv);
  assert.match(installed,/tomcat-agent\.tomcat-vscode-ext@/);
  const port=await reserveLoopbackPort();
  const metadata={home,out,cdpPort:port,cli,cliSha:spec.cliSha,vsixSha:spec.vsixSha,version:command(cli,['--version'],cwd,baseEnv),installed,extensions,repos,baselines:spec.repos.map(r=>r.base),model,plan,journey:spec.journey};
  const manifest=path.join(out,'run.json');await fs.writeFile(manifest,JSON.stringify(metadata,null,2));
  const bin=resolveVsCodeExecutable();const tests=path.join(ext,'out','test','workerTrial.js');await fs.access(tests);
  // --extensionTestsPath suppresses real VS Code permission dialogs. Load only
  // the observer as a development extension; Tomcat remains the installed VSIX.
  // Its entry point is ours, never a module named by the spec or the test repo.
  const observer=sub('trial-observer');
  await fs.mkdir(observer);
  await fs.writeFile(path.join(observer,'package.json'),JSON.stringify({name:'trial-observer',publisher:'tomcat',version:'0.0.1',engines:{vscode:'^1.106.0'},main:'./entry.cjs',activationEvents:['onStartupFinished']}));
  const receipt=path.join(out,'observer-exit.json');
  await fs.writeFile(path.join(observer,'entry.cjs'),`const fs=require('node:fs/promises');\nexports.activate=()=>{void fs.writeFile(${JSON.stringify(path.join(out,'observer-started'))},'started').then(()=>require(${JSON.stringify(tests)}).run()).then(()=>finish(true),()=>finish(false));};\nasync function finish(ok){const file=${JSON.stringify(receipt)};await fs.writeFile(file+'.tmp',JSON.stringify({ok}));await fs.rename(file+'.tmp',file);}`);
  const file=path.join(assets,'.env');let created=false,attempted=false,cancelled=false;
  const serve=(verb:string)=>JSON.parse(command(cli,['serve',verb],cwd,baseEnv));
  const status=serve('status');assert.equal(status.running,false);assert.ok(String(status.endpoint).includes(home+'/') || String(status.endpoint).includes(home.replace(/^\/private\//,'/')+'/'));
  const ctrl=new AbortController();const cancel=()=>{cancelled=true; ctrl.abort();};process.on('SIGINT',cancel);process.on('SIGTERM',cancel);
  try {
    if(spec.journey.steps.some(s=>s.action==='say'||s.action==='build')) {
      const key=parseEnv(await fs.readFile(path.join(ext,'../tomcat/.env'),'utf8')).NICKMJIANG_API_KEY;
      if(!key || !/^[-A-Za-z0-9._~+=/]+$/.test(key)) throw Error('Missing or unusable project trial key');
      const fd=await fs.open(file,'wx',0o600);created=true;try{await fd.writeFile(`NICKMJIANG_API_KEY=${key}\n`);assert.equal((await fd.stat()).mode&0o777,0o600);}finally{await fd.close();}
    }
    ctrl.signal.throwIfAborted();attempted=true;const up=serve('start');assert.equal(up.endpoint,status.endpoint);assert.ok(up.running && up.instanceId);
    const args=[cwd,...flags,'--new-window','--locale=en','--disable-updates','--skip-welcome','--skip-release-notes','--disable-workspace-trust','--password-store=basic','--use-inmemory-secretstorage',`--remote-debugging-port=${port}`,`--extensionDevelopmentPath=${observer}`];
    const sig=AbortSignal.any([ctrl.signal,AbortSignal.timeout(3*60*60*1000)]);
    const child=spawn(bin,args,{env:{...baseEnv,TOMCAT_WORKER_TRIAL_MANIFEST:manifest,TOMCAT_E2E_CDP_PORT:String(port)},cwd,stdio:'ignore'});
    let force:NodeJS.Timeout|undefined;
    const stop=()=>{child.kill('SIGTERM');force=setTimeout(()=>child.kill('SIGKILL'),5000);};sig.addEventListener('abort',stop,{once:true});if(sig.aborted)stop();
    const exited=new Promise<void>((resolve,reject)=>{child.once('error',reject);child.once('exit',()=>resolve());});
    const observerDeadline=Date.now()+90_000;
    try {
      for (;;) {
        sig.throwIfAborted();
        const result=await fs.readFile(receipt,'utf8').catch((err:NodeJS.ErrnoException)=>{if(err.code!=='ENOENT')throw err;return '';});
        if(result){assert.equal(JSON.parse(result).ok,true,'VS Code journey failed; inspect evidence');break;}
        assert.ok(child.exitCode===null && child.signalCode===null,'Trial window exited without a result');
        if(Date.now()>observerDeadline)await fs.access(path.join(out,'observer-started'));
        await new Promise<void>(resolve=>setTimeout(resolve,1000));
      }
    } finally {if(child.exitCode===null && child.signalCode===null && !child.killed)stop();await exited.finally(()=>{clearTimeout(force);sig.removeEventListener('abort',stop);});}
    await fs.access(path.join(out,'journey-complete.json'));
  } finally {
    try{if(attempted){const current=serve('status');assert.equal(current.endpoint,status.endpoint);if(current.running)serve('stop');assert.equal(serve('status').running,false);}}
    finally{if(created)await fs.unlink(file);await assert.rejects(fs.lstat(file),{code:'ENOENT'});process.removeListener('SIGINT',cancel);process.removeListener('SIGTERM',cancel);}
    await fs.writeFile(path.join(out,'cleanup.json'),JSON.stringify({credentialRemoved:true,privateServiceStopped:true,cancelled}));
  }
}
main().catch(err=>{console.error(err instanceof Error?err.message:'Worker trial failed');process.exitCode=1;});
