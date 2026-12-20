// Pemeriksaan keamanan: tampil (di layar penuh, bukan pop-up) hanya bila server menemukan sesuatu (409 UNSAFE).
// Lanjutkan = dikirim ulang apa adanya (force); Batal = tidak ada yang dipasang atau diubah.
import { safetyScreen } from './flow.js';
import { api, post } from './api.js';

/** Tampilkan laporan di layar penuh (bukan pop-up); resolve true = Setujui, false = Tolak. */
export const safetyDialog = (report) => safetyScreen(report);

/**
 * POST yang melewati pemeriksaan keamanan. Aman → langsung jalan seperti biasa.
 * Tidak aman → dialog; Lanjutkan mengirim ulang dengan force. Batal mengembalikan null (tidak ada yang berubah).
 */
export const postGuarded = (path, body = {}) => sendGuarded('POST', path, body);
export const patchGuarded = (path, body = {}) => sendGuarded('PATCH', path, body);
export const putGuarded = (path, body = {}) => sendGuarded('PUT', path, body);
async function sendGuarded(method, path, body) {
  try { return await api(method, path, body); } catch (e) {
    if (e.code !== 'UNSAFE' || !e.data?.report) throw e;
    const { report, token } = e.data;
    if (!(await safetyDialog(report))) {
      if (token) post(path.startsWith('/api/repos') ? '/api/repos/discard' : '/api/skills/discard', { token }).catch(() => {});
      return null;
    }
    return api(method, path, { ...body, token, force: true });
  }
}
