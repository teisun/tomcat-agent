import assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { execFileSync } from 'node:child_process';
import { runTests } from '@vscode/test-electron';
import { seedChatUserSettings, resolveVsCodeCli, resolveVsCodeExecutable } from './e2eHostFixture';
import { packageVsix } from './package-vsix';
import { runVsCodeGuiTests } from './vscodeLaunchEnv';
import { fixture, repo } from './magpieFixture';

type Fixture = Awaited<ReturnType<typeof fixture>>;
async function agentsScreenshot(f:Fixture) {
  // Use the pinned Playwright from the repo's verify skill (bootstrap once).
  const { chromium } = require(process.env.MAGPIE_ACCEPT_PLAYWRIGHT ?? path.join(repo,'.agents/verify/scripts/node_modules/playwright'));
  const browser = await chromium.launch({channel:'chromium',env:Object.fromEntries(Object.entries(f.env).filter(([,v])=>v!==undefined))});
  try {
    const page = await browser.newPage({viewport:{width:1440,height:900},locale:'en-US'});
    const errors:string[]=[];page.on('pageerror',(e:Error)=>errors.push(e.message));
    page.on('console',(msg:{type():string;text():string})=>{if(msg.type()==='error') errors.push(msg.text());});
    await page.route('**/*',(r:{request():{url():string};abort():Promise<void>;continue():Promise<void>})=>{
      const url=new URL(r.request().url());return url.protocol.startsWith('http')&&url.host!==f.web ? r.abort():r.continue();
    });
    await page.goto(`http://${f.web}/?k=${f.env.MAGPIE_WEB_KEY}&view=agents`);
    const body=page.locator('body');
    try {
      const news=page.getByRole('dialog',{name:/What's new/});
      // Release notes appear asynchronously on a fresh local profile. Dismiss
      // them before opening the picker: closing a modal also closes its menu.
      await news.waitFor({state:'visible',timeout:12000});
      await news.getByRole('button',{name:'Close',exact:true}).click();
      await news.waitFor({state:'hidden'});
      await page.getByRole('navigation').getByRole('button',{name:'Plugins',exact:true}).click();
      await page.getByRole('tab',{name:/^Installed/}).click();
      const plugin=page.getByRole('main');
      await plugin.getByText(/tomcat-magpie|tomcat ai agent/i).first().waitFor({state:'visible'});
      const installed=await plugin.ariaSnapshot();
      await fs.writeFile(path.join(f.artifacts,'installed.aria.txt'),installed);
      await page.screenshot({path:path.join(f.artifacts,'installed.png')});
      await f.receipt('installed.console',errors);
      assert.match(installed,/\bAgent\b/i);
      await page.getByRole('navigation').getByRole('button',{name:'Agents',exact:true}).click({timeout:15000});
      await page.getByText('Tomcat AI Agent',{exact:true}).first().waitFor({state:'visible',timeout:15000});
      // Exercise the public Agents picker, not just its underlying CLI action.
      for (const [from,to,id] of [['vendor/alpha','beta','fixture-b/beta'],['beta','vendor/alpha','fixture-a/vendor/alpha']]) {
        await page.getByRole('button',{name:from,exact:true}).click();
        await page.getByRole('listitem').filter({hasText:new RegExp(`${to}.*via magpie`,'s')}).click();
        await page.getByRole('main').getByRole('button',{name:to,exact:true}).waitFor({state:'visible'});
        assert.ok((await f.mp('ls')).includes('magpie/'+id));
      }
    }
    finally {
      await page.screenshot({path:path.join(f.artifacts,'agents.png')});
      await fs.writeFile(path.join(f.artifacts,'agents.aria.txt'),await body.ariaSnapshot());
      await f.receipt('agents.console',errors);
    }
    assert.deepEqual(errors,[]);
  } finally {await browser.close();}
}
async function launchInstalled(f:Fixture, vsix:string, cold=false) {
  const ext=path.join(repo,'tomcat-vscode-ext'), harness=path.join(ext,'e2e-harness');
  const user=path.join(f.home,'u'), extensions=path.join(f.home,'e');
  await fs.mkdir(extensions); await seedChatUserSettings(user);
  const settings=path.join(user,'User/settings.json');
  await fs.writeFile(settings,JSON.stringify({...JSON.parse(await fs.readFile(settings,'utf8')),
    'tomcat.path':f.binary,'tomcat.session.defaultCwd':f.workspace,'extensions.autoUpdate':false,
    'extensions.autoCheckUpdates':false,'security.workspace.trust.enabled':false,'update.mode':'none','telemetry.telemetryLevel':'off'}));
  const args=[`--user-data-dir=${user}`,`--extensions-dir=${extensions}`,'--use-inmemory-secretstorage'];
  execFileSync(resolveVsCodeCli(),[...args,'--install-extension',vsix,'--force'],{env:{...f.env,ELECTRON_RUN_AS_NODE:'1'},cwd:f.workspace,stdio:'pipe'});
    await runVsCodeGuiTests(runTests,{extensionDevelopmentPath:harness,extensionTestsPath:path.join(harness,'out/test/magpie-acceptance.index.js'),
      vscodeExecutablePath:resolveVsCodeExecutable(),reuseMachineInstall:true,launchArgs:[f.workspace,...args],extensionTestsEnv:{...f.env,
        TOMCAT_MAGPIE_COLD_DISCOVERY:cold?'1':'',
        TOMCAT_VSCODE_TEST_PATH:f.binary,TOMCAT_VSCODE_TEST_EXTRA_ARGS:'',TOMCAT_VSCODE_TEST_DEFAULT_CWD:f.workspace,
        TOMCAT_VSCODE_TEST_SUPPRESS_EXIT_PROMPT:'1', TOMCAT_MAGPIE_SCENARIO_HOME:f.home, TOMCAT_MAGPIE_SCENARIO_BIN:f.magpie,
        TOMCAT_ACCEPT_SCREENSHOTS_DIR:f.artifacts,TOMCAT_VSIX_VISUAL_ARTIFACTS_DIR:f.artifacts}});
}
export async function vscodeAcceptance(f:Fixture) {
  let agentsFailure: unknown;
  try { await agentsScreenshot(f); } catch (error) { agentsFailure=error; }
  // Start VS Code disconnected; the first connection must update an already running host.
  await f.mp('tomcat','default');
  const ext=path.join(repo,'tomcat-vscode-ext'), vsix=path.join(f.artifacts,'tomcat.vsix');
  packageVsix({extensionRoot:ext,outPath:vsix,skipBuild:true});
  const cold=await fixture(); let coldFailure: unknown;
  try {
    await assert.rejects(fs.access(path.join(cold.home,'.tomcat')), {code:'ENOENT'});
    await launchInstalled(cold,vsix,true);
  } catch (error) { coldFailure=error; } finally { await cold.cleanup(); }
  let failure:unknown;
  try { await launchInstalled(f,vsix); } catch (error) { failure=error; }
  const captures=f.captures(); await f.receipt('vscode-requests',captures);
  const usage=await f.mp('usage','--csv','all');await f.receipt('vscode-usage',usage);
  if(failure || agentsFailure || coldFailure) throw new AggregateError([agentsFailure,coldFailure,failure].filter(Boolean),'Magpie/VS Code visual acceptance failed');
  assert.deepEqual(captures.map(r=>r.model),['vendor/alpha','beta','original']);
  for(const id of ['fixture-a/vendor/alpha','fixture-b/beta']) assert.ok(usage.includes(`,tomcat,${id},`));
}
