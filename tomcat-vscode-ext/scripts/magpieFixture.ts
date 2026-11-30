import assert from 'node:assert/strict';
import { createHash, randomUUID } from 'node:crypto';
import { execFile, spawn } from 'node:child_process';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { serveFixtureEnvironment, spawnScriptedOpenAiStreamServer, sseDelta, sseDone, sseFinish, sseToolCall } from './realServeFixture';
import { reserveLoopbackPort } from './vscodeLaunchEnv';

export const repo = path.resolve(__dirname, '../..');
export const releaseHash = '5a676c8c78804461ab9ffe3fed0eece721695f01e1d9c5634ae2e438dd6ae5ea';
export const sha = async (p: string) => createHash('sha256').update(await fs.readFile(p)).digest('hex');
export async function fixture(baseline = false) {
  assert.equal(process.platform + '/' + process.arch, 'darwin/x64');
  const binary = path.join(repo, 'tomcat/target/debug', baseline ? 'tomcat-baseline' : 'tomcat');
  const magpie = process.env.MAGPIE_ACCEPT_BINARY;
  assert.ok(magpie && path.isAbsolute(magpie), 'Set MAGPIE_ACCEPT_BINARY to the verified official v0.1.5183 magpie-cli-darwin-amd64');
  assert.equal(await sha(magpie), releaseHash);
  const cliHash = await sha(binary);
  const home = await fs.mkdtemp('/tmp/tcm-');
  const workspace = path.join(home, 'work');
  await fs.mkdir(workspace);
  await fs.writeFile(path.join(workspace, 'fixture-marker.txt'), 'fixture');
  const addr = `127.0.0.1:${await reserveLoopbackPort()}`;
  const web = `127.0.0.1:${await reserveLoopbackPort()}`;
  // Do not let Magpie discover other agents through inherited configuration,
  // keys, executable overrides or the developer's PATH.
  // The native client and test-electron merge process.env a second time.
  // Mask every inherited variable before admitting the fixture allowlist.
  const blank = Object.fromEntries(Object.keys(process.env).map(k => [k, undefined]));
  const env: NodeJS.ProcessEnv = { ...serveFixtureEnvironment(home, { ...blank, PATH: '/usr/bin:/bin', LANG: 'en_US.UTF-8', SHELL: '/bin/sh' }, true),
    PI_SKIP_SEARCH_TOOLS_PREFLIGHT: '1', MAGPIE_NO_ACCOUNTS: '1', MAGPIE_NO_STATS: '1', MAGPIE_WEB_KEY: randomUUID(), MAGPIE_ADDR: addr,
    MAGPIE_UPDATE_FEED: 'http://127.0.0.1:1/updates', XDG_CONFIG_HOME: home+'/config', XDG_CACHE_HOME: home+'/cache',
    XDG_STATE_HOME: home+'/state', XDG_DATA_HOME: home+'/data', XDG_RUNTIME_DIR: home+'/run' };
  await fs.mkdir(env.XDG_RUNTIME_DIR!, { mode: 0o700 });
  const artifactsDir = path.join(repo, '.agents/acceptance/magpie');
  await fs.mkdir(artifactsDir, { recursive: true });
  const artifacts = await fs.mkdtemp(path.join(artifactsDir, baseline ? 'baseline-' : 'scenario-'));
  console.log(`Magpie fixture evidence: ${artifacts}`);
  const run = (bin: string, args: string[], input?: string) => new Promise<string>((resolve, reject) => {
    const child = execFile(bin, args, { env, cwd: workspace, timeout: 45_000, maxBuffer: 8<<20 }, (err, out, stderr) => {
      if (err) reject(new Error(`${path.basename(bin)} ${args[0]} failed: ${stderr.slice(-1500)} ${out.slice(-1500)}`)); else resolve(out);
    });
    child.stdin?.on('error', () => {}); child.stdin?.end(input);
  });
  const tc = (...args: string[]) => run(binary, args);
  const mp = (...args: string[]) => run(magpie, args);
  let releaseHeld!: () => void;
  const held = new Promise<void>(resolve => { releaseHeld = resolve; });
  const server = await spawnScriptedOpenAiStreamServer(body => {
    const { messages, model } = JSON.parse(body);
    const tool = messages.some((m: { role: string }) => m.role === 'tool');
    const reply = messages.some((m: { role: string; content: unknown }) =>
      m.role === 'user' && JSON.stringify(m.content)?.includes('magpie-visual-'))
      ? `reply [${model}]` : 'reply';
    return { parts: !tool && body.includes('fixture-tool-round')
      ? [sseToolCall('call_local', 'list_dir', JSON.stringify({path:'.'})), sseFinish('tool_calls'), sseDone()]
      : [{ ...sseDelta('fixture-'), waitFor:body.includes('fixture-held-request') ? held : undefined }, sseDelta(reply), sseFinish('stop'), sseDone()] };
  }, ['vendor/alpha','beta','original']);
  const receipt = async (name: string, data: unknown) => fs.writeFile(path.join(artifacts,name+'.json'), JSON.stringify(data,null,2));
  let gw: ReturnType<typeof spawn> | undefined;
  async function gateway() {
    await mp('provider','add','fixture-a','id=fixture-a',`url=${server.baseUrl}/v1`,'key=dummy','models=vendor/alpha');
    await mp('provider','add','fixture-b','id=fixture-b',`url=${server.baseUrl}/v1`,'key=dummy-b','models=beta');
    await mp('group','add','fixture-order','models=fixture-b/beta,fixture-a/vendor/alpha','routing=order');
    gw = spawn(magpie!, ['web','--no-open','--addr',web], { cwd: workspace, env, stdio: 'ignore' });
    for(let i=0;i<100;i++) {
      assert.equal(gw.exitCode,null,'isolated gateway exited');
      const res=await fetch(`http://${addr}/v1/models`).catch(()=>undefined);
      if(res?.ok) {
        const ids=(await res.json() as {data:{id:string}[]}).data.map(x=>x.id);
        await receipt('gateway-models',ids);
        assert.ok(ids.includes('fixture-a/vendor/alpha'),JSON.stringify(ids)); return;
      }
      await delay(150);
    }
    throw new Error('isolated gateway did not become ready');
  }
  async function init() { await tc('init'); await fs.writeFile(path.join(home,'.tomcat/mcp.json'),'{"mcpServers":{}}'); }
  const manual = async (id: string, model: string, url: string, provider: string) => {
    await tc('model','add',id,'--api','openai','--provider',provider,'--model-name',model,'--base-url',url);
    await tc('model','key','set',provider,provider==='magpie'?'magpie-tomcat':'dummy');
  };
  const captures = () => server.capturedNonTitleRequests().map(raw => {
    const body = JSON.parse(raw.split('\r\n\r\n')[1]);
    return { url:server.baseUrl+raw.split(' ')[1],model:body.model,stream:body.stream,toolResult:body.messages?.find((m:{role:string})=>m.role==='tool')?.content };
  });
  async function cleanup() {
    if(gw && gw.exitCode===null && gw.signalCode===null) {
      const exited = new Promise<void>(r=>gw!.once('exit',()=>r())); gw.kill('SIGTERM');
      const timer=setTimeout(()=>gw?.kill('SIGKILL'),5000); try {await exited;} finally {clearTimeout(timer);}
    }
    releaseHeld(); await server.close();
    await tc('serve','stop');
    try { assert.equal(await sha(binary),cliHash); assert.equal(await sha(magpie!),releaseHash); }
    finally { await fs.rm(home,{recursive:true,force:true,maxRetries:3}); }
  }
  return { home, workspace, env, binary, magpie, artifacts, server, mp, tc, run, gateway, init, manual, captures, receipt, cleanup, addr, web, cliHash, releaseHeld };
}
export async function baseline() {
  const f=await fixture(true);
  try {
    await f.init(); await f.gateway(); await f.manual('manual-demo','fixture-a/vendor/alpha',`http://${f.addr}/v1`,'magpie');
    await f.tc('model', 'default', 'manual-demo');
    const output=await f.run(f.binary,['code'],'fixture-tool-round\n');
    const captured=f.captures(); await f.receipt('requests',captured); await f.receipt('cli',output);
    assert.match(output,/fixture-reply/); assert.ok(captured.some(r=>r.model==='vendor/alpha' && r.stream && String(r.toolResult).includes('fixture-marker.txt')));
    const usage=await f.mp('usage','--csv','all'); await f.receipt('usage',usage); assert.match(usage,/,tomcat,fixture-a\/vendor\/alpha,/);
    await f.receipt('hashes',{tomcat:f.cliHash,magpie:releaseHash});
  } finally { await f.cleanup(); }
}
