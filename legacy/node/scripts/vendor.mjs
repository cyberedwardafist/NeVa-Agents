// Membundel marked + DOMPurify + highlight.js jadi satu berkas statis (web/vendor/vendor.js) agar UI jalan offline.
import { build } from 'esbuild';
import fs from 'node:fs';
const entry = `
import { marked } from 'marked';
import DOMPurify from 'dompurify';
import hljs from 'highlight.js/lib/core';
${['javascript','typescript','python','json','bash','css','xml','php','sql','powershell','yaml','markdown','java','go','rust','csharp','cpp','c','diff','ini','shell','plaintext'].map((l) => `import ${l.replace(/\W/g,'_')} from 'highlight.js/lib/languages/${l}';\nhljs.registerLanguage('${l}', ${l.replace(/\W/g,'_')});`).join('\n')}
hljs.registerAliases(['js','jsx','mjs'], { languageName: 'javascript' });
hljs.registerAliases(['ts','tsx'], { languageName: 'typescript' });
hljs.registerAliases(['sh','zsh'], { languageName: 'bash' });
hljs.registerAliases(['ps1','pwsh'], { languageName: 'powershell' });
hljs.registerAliases(['html','vue','svg'], { languageName: 'xml' });
hljs.registerAliases(['py'], { languageName: 'python' });
hljs.registerAliases(['yml'], { languageName: 'yaml' });
hljs.registerAliases(['md'], { languageName: 'markdown' });
hljs.registerAliases(['cs'], { languageName: 'csharp' });
window.NV = { marked, DOMPurify, hljs };
`;
fs.mkdirSync('web/vendor', { recursive: true });
await build({ stdin: { contents: entry, resolveDir: process.cwd() }, bundle: true, minify: true, format: 'iife', outfile: 'web/vendor/vendor.js', logLevel: 'error' });
console.log('web/vendor/vendor.js', (fs.statSync('web/vendor/vendor.js').size / 1024).toFixed(0), 'KB');
