// Runs in Magpie's embedded JS engine. Magpie owns all detection, writes,
// stashing and restoration; importing this module never touches the filesystem.
export const agent = {
  id: 'tomcat', name: 'Tomcat AI Agent', dir: '~/.tomcat',
  icon: 'https://raw.githubusercontent.com/teisun/tomcat-agent/c5ee76443884823a3630663945f3824d87fe6a8e/tomcat-vscode-ext/media/icon.png',
  config: '~/.tomcat/models.d/magpie.json', prefix: 'magpie/',
  startup: { config: '~/.tomcat/tomcat.config.toml', model: 'llm.default_model' },
  notice: 'New Tomcat conversations use this model. 新建 Tomcat 会话即生效。',
};

function positiveLimit(n) { return Number.isInteger(n) && n > 0 && n <= 0xffffffff; }
function entry(m) {
  const row = { id: agent.prefix + m.id, model_name: m.id };
  if (positiveLimit(m.context)) {
    row.context_window = m.context;
    row.max_input_tokens = m.context; // Magpie's prompt capacity; Tomcat owns compaction headroom.
    if (positiveLimit(m.output) && m.output <= m.context) row.max_output_tokens = m.output;
  }
  const efforts = (m.efforts || []).map(e => e === 'none' ? 'off' : e);
  const levels = ['off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'].filter(e => efforts.includes(e));
  if (levels.length) row.supported_reasoning_levels = levels;
  const vision = m.images === true;
  const reasoning = levels.some(e => e !== 'off');
  if (vision || reasoning) {
    row.capabilities = { ...(vision ? { vision } : {}), ...(reasoning ? { reasoning } : {}) };
  }
  return row;
}

export function connect({ gateway, models }) {
  return { provider: 'magpie', api: 'openai', base_url: gateway.v1, api_key: gateway.key, models: (models || []).map(entry) };
}
