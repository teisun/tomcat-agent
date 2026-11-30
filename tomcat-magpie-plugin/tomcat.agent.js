// Runs in Magpie's embedded JS engine. Magpie owns all detection, writes,
// stashing and restoration; importing this module never touches the filesystem.
export const agent = {
  id: 'tomcat', name: 'Tomcat AI Agent', dir: '~/.tomcat',
  config: '~/.tomcat/models.d/magpie.json', prefix: 'magpie/',
  startup: { config: '~/.tomcat/tomcat.config.toml', model: 'llm.default_model' },
  notice: 'Start a fresh CLI conversation or refresh the model list in Serve. 在新 CLI 会话中使用，或刷新 Serve 模型列表。',
};

function positiveLimit(n) { return Number.isInteger(n) && n > 0 && n <= 0xffffffff; }
function entry(m) {
  const row = { id: agent.prefix + m.id, model_name: m.id };
  if (positiveLimit(m.context)) {
    row.context_window = m.context;
    if (positiveLimit(m.output) && m.output <= m.context) row.max_output_tokens = m.output;
  }
  const efforts = (m.efforts || []).map(e => e === 'none' ? 'off' : e);
  const levels = ['off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'].filter(e => efforts.includes(e));
  if (levels.length) row.supported_reasoning_levels = levels;
  if (m.images || levels.length) {
    row.capabilities = {};
    if (m.images === true) row.capabilities.vision = true;
    if (levels.some(e => e !== 'off')) row.capabilities.reasoning = true;
  }
  return row;
}

export function connect({ gateway, models }) {
  return { provider: 'magpie', api: 'openai', base_url: gateway.v1, api_key: gateway.key, models: (models || []).map(entry) };
}
