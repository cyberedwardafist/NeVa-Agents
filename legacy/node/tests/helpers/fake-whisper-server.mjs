// whisper-server tiruan untuk tes: GET / → 200, POST /inference → {text}
import http from 'node:http';
const a = process.argv.slice(2); const port = Number(a[a.indexOf('--port') + 1]);
http.createServer((req, res) => {
  if (req.method === 'POST' && req.url === '/inference') {
    let n = 0; req.on('data', (d) => { n += d.length; }); req.on('end', () => { res.setHeader('content-type', 'application/json'); res.end(JSON.stringify({ text: ` Hai Neva, tolong buka folder proyek. [BLANK_AUDIO] (${n > 800 ? 'ok' : 'kecil'})` })); });
  } else res.end('<html>whisper</html>');
}).listen(port, '127.0.0.1');
