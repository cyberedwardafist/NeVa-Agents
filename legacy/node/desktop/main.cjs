// Pembungkus desktop (Electron): menjalankan server NeVa di dalam proses ini dan membuka jendelanya.
const { app, BrowserWindow, shell } = require('electron');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const fs = require('node:fs');
const { resolveLocations } = require('../server/home.cjs');

// Cache, sesi, log, dan berkas sementara Electron ikut masuk ke lokasi penyimpanan pilihan pengguna, bukan ke AppData di disk sistem.
// Sebelum lokasi dipilih (jalan pertama) dipakai folder kecil di samping aplikasi; jalan berikutnya sudah di lokasi pilihan.
{
  const L = resolveLocations();
  const boot = path.join(L.appRoot, '.neva-boot');
  const where = {
    userData: L.configured ? path.join(L.root, 'app') : path.join(boot, 'app'),
    sessionData: L.configured ? path.join(L.root, 'app', 'sesi') : path.join(boot, 'sesi'),
    temp: L.configured ? L.kinds.tmp : path.join(boot, 'tmp'),
    logs: L.configured ? L.kinds.logs : path.join(boot, 'log'),
    crashDumps: L.configured ? path.join(L.root, 'app', 'crash') : path.join(boot, 'crash'),
  };
  for (const [name, dir] of Object.entries(where)) { try { fs.mkdirSync(dir, { recursive: true }); app.setPath(name, dir); } catch {} }
}

let srv = null;
if (!app.requestSingleInstanceLock()) app.quit();
app.on('second-instance', () => { const w = BrowserWindow.getAllWindows()[0]; if (w) { if (w.isMinimized()) w.restore(); w.focus(); } });

app.whenReady().then(async () => {
  const { startServer } = await import(pathToFileURL(path.join(__dirname, '..', 'server', 'index.js')).href);
  srv = await startServer({ quiet: true });
  const win = new BrowserWindow({
    width: 1280, height: 840, minWidth: 900, minHeight: 600, backgroundColor: '#F7F3EA', autoHideMenuBar: true, title: 'NeVa Agents',
    icon: path.join(__dirname, '..', 'build', 'icon.png'),
    webPreferences: { contextIsolation: true, sandbox: true, nodeIntegration: false },
  });
  win.loadURL(srv.url);
  win.webContents.setWindowOpenHandler(({ url }) => { shell.openExternal(url); return { action: 'deny' }; });
  win.webContents.on('will-navigate', (e, url) => { if (!url.startsWith(`http://127.0.0.1:${srv.port}`)) { e.preventDefault(); shell.openExternal(url); } });
});
app.on('window-all-closed', () => app.quit());
app.on('before-quit', () => { srv?.close().catch(() => {}); });
