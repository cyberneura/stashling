import { createClaudeProtocol } from '$ai-chat/claude.ts';
import { createCodexProtocol } from '$ai-chat/codex.ts';
import type { ChatHost, ChatProtocol, ProtocolOptions } from '$ai-chat/types.ts';

export type ChatAgent = 'claude' | 'codex';

const CLIENT_INFO = { name: 'stashling', title: 'Stashling', version: '0' };

export function mcpToolsRemainMessage(servers: string[]): string {
  return `Some MCP servers could not be turned off (${servers.join(', ')}). Turn on "Use my CLI settings" to start with MCP servers enabled.`;
}

export function createProtocol(agent: ChatAgent, host: ChatHost, options: ProtocolOptions): ChatProtocol {
  return agent === 'codex'
    ? createCodexProtocol(host, { clientInfo: CLIENT_INFO, mcpToolsRemainMessage, ...options })
    : createClaudeProtocol(host, options);
}
