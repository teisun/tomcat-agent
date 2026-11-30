import assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { execFileSync } from 'node:child_process';
import { setTimeout as delay } from 'node:timers/promises';
import * as vscode from 'vscode';

const root=path.resolve(__dirname,'../../../');
const {getTomcatExtensionApi}=require(path.join(root,'out/test/suite/support/hostE2eScenario.js'));
const {SettingsFrameDriver}=require(path.join(root,'out/test/suite/support/workbenchFindDriver.js'));
async function wait(description:string,fn:()=>boolean) {
  for(let i=0;i<300;i++){if(fn()) return; await delay(100);} throw new Error(`timeout: ${description}`);
}
export async function run():Promise<void> {
  const home=process.env.TOMCAT_MAGPIE_SCENARIO_HOME!;
  assert.ok(/^\/tmp\/tcm-[\w-]+$/.test(home)&&home===process.env.HOME&&process.env.MAGPIE_NO_ACCOUNTS==='1','not a disposable scenario');
  const out=process.env.TOMCAT_ACCEPT_SCREENSHOTS_DIR!;
  const api=(await getTomcatExtensionApi()).__testing;
  assert.equal((await api.getResolvedExecutable()).executable,process.env.TOMCAT_VSCODE_TEST_PATH);
  if(process.env.TOMCAT_MAGPIE_COLD_DISCOVERY==='1') {
    // The launcher did not call tomcat init or create ~/.tomcat. Only the
    // freshly installed extension ran its normal activation/bootstrap.
    await vscode.commands.executeCommand('tomcat.openSettings','models');
    // reveal() does not await the handshake; wait on the installed client's
    // real initialize/list_sessions path, not a timeout or a planted folder.
    await api.listSessions('live');
    assert.ok((await fs.stat(path.join(home,'.tomcat'))).isDirectory());
    assert.throws(()=>execFileSync('/usr/bin/which',['tomcat'],{stdio:'pipe'}),(e:unknown)=>(e as {status?:number}).status===1);
    const magpie=process.env.TOMCAT_MAGPIE_SCENARIO_BIN!;
    execFileSync(magpie,['plugin','add',path.join(root,'../tomcat-magpie-plugin')],{cwd:home});
    const listed=execFileSync(magpie,['ls'],{cwd:home,encoding:'utf8'});
    assert.equal(listed.match(/Tomcat AI Agent/g)?.length,1);
    await fs.writeFile(path.join(out,'vscode-first-discovery.json'),JSON.stringify({listed,path:process.env.PATH}));
    return;
  }
  const chatState=()=>api.getWebviewState();
  const isMagpie=(id:string)=>id.startsWith('magpie/');
  await vscode.commands.executeCommand('tomcat.ui.focus');
  await api.waitForWebviewReady();
  await wait('chat loaded the original catalog',()=>chatState().availableModels.includes('mine'));
  assert.ok(!chatState().availableModels.some(isMagpie),'chat must initialize before the first connection');
  await fs.writeFile(path.join(out,'vscode-before-connect.json'),JSON.stringify({models:chatState().availableModels}));

  const failures:string[]=[];
  for(const [i,[ref,wire]] of [['fixture-a/vendor/alpha','vendor/alpha'],['fixture-b/beta','beta'],['default','original']].entries()) {
    await vscode.commands.executeCommand('tomcat.ui.focus');
    execFileSync(process.env.TOMCAT_MAGPIE_SCENARIO_BIN!,['tomcat',ref],{cwd:home,timeout:20000});
    const id=ref==='default'?'mine':'magpie/'+ref;
    const old=chatState().activeSessionId;
    await vscode.commands.executeCommand('tomcat.session.new');
    await wait('fresh conversation',()=>!!chatState().activeSessionId&&chatState().activeSessionId!==old);
    const sessionId=chatState().activeSessionId;
    const idle=api.waitForEvent({type:'agent_idle',sessionId,timeoutMs:45000});
    const text=`magpie-visual-${i}`;
    await api.sendWebviewIntent({type:'prompt',messageId:text,data:{sessionId,text}}); await idle;
    const {timeline}=chatState().sessionViews[sessionId];
    assert.ok(JSON.stringify(timeline).includes(`fixture-reply [${wire}]`),`upstream did not reply as ${wire}`);
    assert.ok(chatState().availableModels.includes(id),'chat model list did not refresh');
    if(ref==='default') assert.ok(!chatState().availableModels.some(isMagpie),'chat still lists disconnected models');
    await fs.writeFile(path.join(out,`chat-${i}.json`),JSON.stringify({id,sessionId,timeline}));

    // Settings must not refresh Serve until after the first real request above.
    await vscode.commands.executeCommand('tomcat.openSettings','models');
    await wait('settings default '+id,()=>api.getSettingsPanelState().state.defaultModelId===id);
    const driver=await SettingsFrameDriver.connectFromEnvironment();
    try {
      await driver.waitForSnapshot((d:{text:string})=>d.text.includes(id),'model row visible');
      const dom=await driver.capture(path.join(out,`settings-${i}.png`));
      const state=api.getSettingsPanelState().state;
      await fs.writeFile(path.join(out,`settings-state-${i}.json`),JSON.stringify(state,null,2));
      if(ref==='default') {
        assert.ok(!state.models.some((m:{id:string})=>isMagpie(m.id)));
        assert.deepEqual(state.warnings ?? [],[],'the disconnected fragment must not create a Settings warning');
        // Ignore the independent default/utility picker hints; no catalog banner should remain.
        assert.deepEqual(await driver.evaluate(`Array.from(document.querySelectorAll('.tc-banner--warning:not([data-testid$="-model-problem"])'), node => node.textContent)`),[]);
      } else {
        const card=await driver.evaluate(`(() => {
          const card=document.querySelector('[data-testid="settings-card-managed:magpie"]');
          const header=card?.querySelector('.tc-settings-card__key')?.textContent;
          const rowBadges=[...card?.querySelectorAll('.tc-settings-card__row .tc-chip') ?? []].map(chip=>chip.textContent);
          return {header,rowBadges};
        })()`);
        const managedLabel=/^(Externally managed|外部管理)$/i;
        if(!state.models.some((m:{id:string;source:string;keySource:string})=>m.id===id&&m.source==='managed'&&m.keySource==='managed') ||
            !managedLabel.test(card.header ?? '') || card.rowBadges.some((label:string)=>managedLabel.test(label)) ||
            dom.buttons.some((b:{testId:string|null})=>/^settings-(edit|delete)-magpie\//.test(b.testId ?? ''))) failures.push(id);
      }
    } finally {driver.close();}
  }
  assert.deepEqual(failures,[],'managed cards must preserve both sources, label only the header, and offer no row mutations');
}
