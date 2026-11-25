// Run the already-built integration-test binary. No build script, shell or GUI receives a key.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {readFile} from 'node:fs/promises';
import {resolve,isAbsolute} from 'node:path';
import {fileURLToPath} from 'node:url';
import {parseEnv} from 'node:util';
const [binary,out,models,only]=process.argv.slice(2);
assert.ok(binary && out && models && [binary,out,models].every(isAbsolute),'usage: node scripts/run-worker-probes.mjs TEST_BINARY NEW_OUTPUT_DIR MODELS_TOML [1..5]');
if(only)assert.match(only,/^[1-5]$/);
const target=process.env.TOMCAT_WORKER_PROBE_MODEL ?? 'nickmjiang/gpt-6.2-sol';
assert.ok(['nickmjiang/gpt-6.2-sol','nickmjiang/gpt-6.2-astra'].includes(target));
const key=parseEnv(await readFile(new URL('../tomcat/.env',import.meta.url),'utf8')).NICKMJIANG_API_KEY;
if(!key?.trim())throw Error('Missing trial credential in tomcat/.env');
const env={PATH:process.env.PATH,HOME:process.env.HOME,LANG:'en_US.UTF-8',NICKMJIANG_API_KEY:key,TOMCAT_TEST_EXPORTED_ENV_ONLY:'1',TOMCAT_WORKER_PROBE_ARTIFACTS:out,TOMCAT_E2E_MODELS_TOML:models,TOMCAT_WORKER_PROBE_MODEL:target};
if(only)env.TOMCAT_WORKER_PROBE_CASE=only;
const child=spawn(resolve(binary),['worker_decision_probes','--exact','--ignored'],{cwd:fileURLToPath(new URL('../tomcat',import.meta.url)),env,stdio:'ignore'});
const stop=()=>child.kill('SIGTERM');process.on('SIGINT',stop);process.on('SIGTERM',stop);
try{
  const code=await new Promise((ok,fail)=>{child.once('error',fail);child.once('exit',ok);});
  const sessions=new Set();let failed=false;
  for(const c of only?[Number(only)]:[1,2,3,4,5]){
    let passed=0;
    for(let n=1;n<=3;n++){
      const f=resolve(out,`P${c}-${n}.json`);let r;try{r=JSON.parse(await readFile(f,'utf8'));}catch{failed=true;continue;}
      assert.ok(r.session && !sessions.has(r.session));sessions.add(r.session);
      if(r.passed && r.model===target && r.requests.length && r.requests.every(q=>q.wireModel===target.slice('nickmjiang/'.length) && q.reasoning==='high'))passed++;
    }
    console.log(`P${c}: ${passed}/3`);failed ||= passed!==3;
  }
  console.log('Evidence:',out,'exit:',code);process.exitCode=code===0&&!failed?0:1;
}finally{process.removeListener('SIGTERM',stop);process.removeListener('SIGINT',stop);}
