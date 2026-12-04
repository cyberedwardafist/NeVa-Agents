import { fsTools } from './fs.js';
import { shellTools } from './shell.js';
import { webTools } from './web.js';
import { computerTools } from './computer.js';
import { miscTools } from './misc.js';
import { knowledgeTools } from './knowledge.js';
import { mcpTools } from '../mcp/manager.js';
import { connectorTools } from '../connectors/index.js';

export const builtinTools = () => [...miscTools, ...knowledgeTools, ...fsTools, ...shellTools, ...webTools, ...computerTools];
export const allTools = () => [...builtinTools(), ...connectorTools(), ...mcpTools()];
export const findTool = (name) => allTools().find((t) => t.name === name);

export function toolSpecs(tools = allTools()) {
  return tools.map((t) => ({ type: 'function', function: { name: t.name, description: t.description, parameters: t.schema || { type: 'object', properties: {} } } }));
}
