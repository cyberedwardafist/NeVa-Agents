import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { z } from 'zod';
const s = new McpServer({ name: 'echo', version: '1.0.0' });
s.tool('echo', 'Mengembalikan teks yang sama', { text: z.string() }, async ({ text }) => ({ content: [{ type: 'text', text: `echo:${text}` }] }));
s.tool('baca', 'Alat hanya-baca', {}, { readOnlyHint: true }, async () => ({ content: [{ type: 'text', text: 'ok' }] }));
await s.connect(new StdioServerTransport());
