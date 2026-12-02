import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { agent, connect } from '../tomcat.agent.js';
const gateway = { v1: 'http://127.0.0.1:31337/v1', key: 'attribution-only' };

test('loadable package, dir-only detection and exactly two declared write destinations', async () => {
  const pkg = JSON.parse(await readFile(new URL('../package.json', import.meta.url)));
  assert.equal((await import(new URL('../' + pkg.magpie.agent, import.meta.url))).agent, agent);
  assert.deepEqual(Object.keys(agent).sort(), ['config','dir','icon','id','name','notice','prefix','startup']);
  assert.equal(pkg.magpie.icon, agent.icon);
  assert.match(agent.icon, /^https:\/\/raw\.githubusercontent\.com\/teisun\/tomcat-agent\/[0-9a-f]{40}\/tomcat-vscode-ext\/media\/icon\.png$/);
  assert.equal(agent.id, 'tomcat'); assert.equal(agent.name, 'Tomcat AI Agent');
  assert.equal(agent.dir, '~/.tomcat'); assert.equal(agent.config, '~/.tomcat/models.d/magpie.json');
  assert.deepEqual(agent.startup, {config:'~/.tomcat/tomcat.config.toml',model:'llm.default_model'});
});
test('full catalog, even on sync without a selected model; preserves nested wire names', () => {
  const models = [{id:'provider/vendor/model',context:64000,output:8000,images:true,efforts:['none','high','unknown','high']}, {id:'group/team/a',context:0,output:0}];
  const expected = {provider:'magpie',api:'openai',base_url:gateway.v1,api_key:gateway.key,models:[
    {id:'magpie/provider/vendor/model',model_name:'provider/vendor/model',context_window:64000,max_input_tokens:64000,max_output_tokens:8000,capabilities:{vision:true,reasoning:true},supported_reasoning_levels:['off','high']},
    {id:'magpie/group/team/a',model_name:'group/team/a'},
  ]};
  assert.deepEqual(connect({gateway,models}),expected);
  assert.deepEqual(connect({gateway,models,model:models[1]}),expected);
});
test('an off-only model keeps its reasoning level without an empty capabilities object', () => {
  const { models } = connect({ gateway, models: [{ id: 'm', efforts: ['none'] }] });
  assert.deepEqual(models, [{ id: 'magpie/m', model_name: 'm', supported_reasoning_levels: ['off'] }]);
});
test('forwards prompt capacity independent of route, separately from output capacity', () => {
  const models = [
    { id: 'cursor/a@300k', context: 300000, output: 0 },
    { id: 'codex/c', context: 272000, output: 128000 },
    { id: 'copilot/d', context: 128000, output: 16000 },
    { id: 'group/team/a', context: 0, output: 0 },
  ];
  const rows = connect({ gateway, models }).models;
  assert.deepEqual(rows.map(r => [r.context_window, r.max_input_tokens, r.max_output_tokens]), [
    [300000, 300000, undefined], [272000, 272000, 128000], [128000, 128000, 16000],
    [undefined, undefined, undefined],
  ]);
});
test('invalid and unknown limits do not create an invalid catalog entry', () => {
  for(const [context,output] of [[0,1],[null,-1],[1.5,1],[2**32,32],[1,2]]) {
    const [row] = connect({gateway,models:[{id:'m',context,output}]}).models;
    assert.equal(row.max_input_tokens, context === 1 ? 1 : undefined);
    assert.equal(row.max_output_tokens,undefined); assert.equal(row.capabilities,undefined);
  }
  assert.deepEqual(connect({gateway,models:null}).models,[]);
});
