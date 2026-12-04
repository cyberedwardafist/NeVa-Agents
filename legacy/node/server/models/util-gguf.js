import fs from 'node:fs';
export function isGgufSync(file) {
  let fd;
  try { fd = fs.openSync(file, 'r'); const b = Buffer.alloc(4); fs.readSync(fd, b, 0, 4, 0); return b.toString('latin1') === 'GGUF'; } catch { return false; } finally { if (fd != null) try { fs.closeSync(fd); } catch {} }
}
