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
  const failures:string[]=[];
  for(const [i,ref] of ['fixture-a/vendor/alpha','fixture-b/beta','default'].entries()) {
    if(i) execFileSync(process.env.TOMCAT_MAGPIE_SCENARIO_BIN!,['tomcat',ref],{cwd:home,timeout:20000});
    const id=ref==='default'?'mine':'magpie/'+ref;
    // User-facing reveal refreshes even an already open Models page.
    await vscode.commands.executeCommand('tomcat.openSettings','models');
    await wait('settings default '+id,()=>api.getSettingsPanelState().state.defaultModelId===id);
    const driver=await SettingsFrameDriver.connectFromEnvironment();
    try {
      await driver.waitForSnapshot((d:{text:string})=>d.text.includes(id),'model row visible');
      const dom=await driver.capture(path.join(out,`settings-${i}.png`));
      const state=api.getSettingsPanelState().state;
      await fs.writeFile(path.join(out,`settings-state-${i}.json`),JSON.stringify(state,null,2));
      if(i<2 && !(state.models.some((m:{id:string;source:string;keySource:string})=>m.id===id&&m.source==='managed'&&m.keySource==='managed')&&
          /Externally managed|外部管理/i.test(dom.text)&&!dom.buttons.some((b:{testId:string|null})=>b.testId===`settings-edit-${id}`))) failures.push(id);
      if(i===2) assert.ok(!state.models.some((m:{id:string})=>m.id.startsWith('magpie/')));
    } finally {driver.close();}
    await vscode.commands.executeCommand('tomcat.ui.focus');
    const old=api.getWebviewState().activeSessionId;
    await vscode.commands.executeCommand('tomcat.session.new');
    await wait('fresh conversation',()=>!!api.getWebviewState().activeSessionId&&api.getWebviewState().activeSessionId!==old);
    const sessionId=api.getWebviewState().activeSessionId;
    const idle=api.waitForEvent({type:'agent_idle',sessionId,timeoutMs:45000});
    await api.sendWebviewIntent({type:'prompt',messageId:`visual-${i}`,data:{sessionId,text:`visual-${i}`}}); await idle;
    const view=api.getWebviewState().sessionViews[sessionId];assert.match(JSON.stringify(view.timeline),/fixture-reply/);
    await fs.writeFile(path.join(out,`chat-${i}.json`),JSON.stringify({id,sessionId,timeline:view.timeline}));
  }
  assert.deepEqual(failures,[],'managed row must retain both sources, show its label, and have no Edit action');
}
