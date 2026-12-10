#!/usr/bin/env python3
# Sidecar suara NeVa: F5-TTS (suara balasan, kloning dari suara referensi) + distil-whisper (pendengaran, via faster-whisper).
# Dijalankan NeVa memakai Python di venv folder suara. Hanya stdlib + paket yang dipasang NeVa (f5-tts, faster-whisper).
#   serve    : python neva_voice.py serve --port N          -> server HTTP lokal 127.0.0.1
#   prefetch : python neva_voice.py prefetch stt|tts ...    -> unduh model, cetak progres JSON per baris
import argparse, io, json, os, sys, threading, time, wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs

LOCK = threading.Lock()          # satu inferensi pada satu waktu (GPU/CPU)
STATE = {'stt': {'model': None, 'name': None, 'loading': False, 'error': None},
         'tts': {'model': None, 'key': None, 'loading': False, 'error': None}, 'device': None}

# ---- preset model F5-TTS ----------------------------------------------------------------
TTS_PRESETS = {
    # nama berkas ditulis tetap: tidak perlu meminta daftar berkas ke internet setiap memuat model
    'indof5': {'arch': 'F5TTS_v1_Base', 'repo': 'Eempostor/F5-TTS-INDO-FINETUNE-V2',      # bahasa Indonesia
               'ckpt': 'f5_tts_indo_v2.pt', 'vocab': 'vocab.txt'},
    'indovesper': {'arch': 'F5TTS_v1_Base', 'repo': 'VesperGrovemane/f5_indo',            # cadangan Indonesia
                   'ckpt': 'f5_indo/f5_indo.pt', 'vocab': 'f5_indo/vocab.txt'},
    'f5v1': {'arch': 'F5TTS_v1_Base', 'repo': 'SWivid/F5-TTS',                            # Inggris + Mandarin
             'ckpt': 'F5TTS_v1_Base/model_1250000.safetensors', 'vocab': 'F5TTS_v1_Base/vocab.txt'},
}
VOCODER_REPO = 'charactr/vocos-mel-24khz'
STT_CHOICES = ['distil-large-v3', 'distil-medium.en', 'distil-small.en', 'large-v3-turbo']

def emit(**k):
    print(json.dumps(k, ensure_ascii=False), flush=True)

def device_of(pref):
    if pref and pref != 'auto':
        return pref
    try:
        import torch
        if torch.cuda.is_available(): return 'cuda'
        if getattr(torch.backends, 'mps', None) and torch.backends.mps.is_available(): return 'mps'
    except Exception:
        pass
    return 'cpu'

# ---- unduh model dengan progres ---------------------------------------------------------
def make_tqdm(label):
    from tqdm.auto import tqdm
    last = [0.0]
    class P(tqdm):
        def update(self, n=1):
            r = super().update(n)
            if getattr(self, 'unit', '') == 'B' and self.total and time.time() - last[0] > 0.25:
                last[0] = time.time()
                emit(phase='unduh', name=label, done=int(self.n), total=int(self.total))
            return r
    return P

def _no_symlinks():
    """Windows: tautan simbolik di cache HF sering rusak (tanpa mode pengembang, atau setelah folder dipindah) dan berujung
    OSError Errno 22 saat berkas dibuka. Paksa salin berkas biasa. Aman dan hanya memakan sedikit ruang ekstra."""
    if os.name != 'nt': return
    try:
        from huggingface_hub import file_download as fd
        fd.are_symlinks_supported = lambda *a, **k: False
    except Exception:
        pass
_no_symlinks()

def _readable(path):
    try:
        with open(path, 'rb') as f: f.read(1)
        return True
    except OSError:
        return False

def _purge(repo, path, cache):
    """Buang berkas cache yang rusak (dan kalau perlu seluruh folder repo-nya) supaya diunduh ulang bersih."""
    try: os.remove(path)
    except OSError: pass
    if os.path.lexists(path):
        import shutil
        root = os.path.join(cache or os.environ.get('HF_HOME', ''), 'models--' + repo.replace('/', '--'))
        shutil.rmtree(root, ignore_errors=True)

def cached(repo, name, cache=None, **kw):
    """Pakai berkas di cache bila sudah ada dan bisa dibuka (jalan tanpa internet), kalau belum baru unduh."""
    from huggingface_hub import hf_hub_download
    try:
        path = hf_hub_download(repo, name, cache_dir=cache, local_files_only=True)
        if _readable(path): return path
        emit(phase='unduh', name=f'{repo} (memperbaiki cache rusak)', done=0, total=0)
        _purge(repo, path, cache)
    except Exception:
        pass
    path = hf_hub_download(repo, name, cache_dir=cache, **kw)
    if not _readable(path):
        _purge(repo, path, cache)
        path = hf_hub_download(repo, name, cache_dir=cache, force_download=True, **kw)
    return path

def fetch_tts(preset, cache=None):
    p = TTS_PRESETS[preset]
    emit(phase='unduh', name=p['repo'], done=0, total=0)
    c = cached(p['repo'], p['ckpt'], cache, tqdm_class=make_tqdm(p['repo']))
    v = cached(p['repo'], p['vocab'], cache)
    for f in ('config.yaml', 'pytorch_model.bin'):     # vocoder
        cached(VOCODER_REPO, f, cache)
    return c, v

def explain(e):
    n = type(e).__name__; m = str(e)
    if n in ('RepositoryNotFoundError', 'GatedRepoError') or '401 Client Error' in m:
        return 'Repo model di Hugging Face tidak bisa diakses (dihapus, privat, atau token salah). Pilih model lain di Model & kualitas.'
    if n == 'EntryNotFoundError': return 'Berkas model tidak ada lagi di repo. Pilih model lain di Model & kualitas.'
    if n in ('ConnectionError', 'ConnectError', 'ConnectTimeout', 'ReadTimeout', 'LocalEntryNotFoundError'):
        return 'Tidak bisa terhubung ke Hugging Face. Periksa koneksi internet lalu coba lagi.'
    if getattr(e, 'errno', None) == 28: return 'Disk penuh. Kosongkan ruang di drive folder NeVa.'
    if getattr(e, 'errno', None) == 22 or 'Errno 22' in m: return 'Berkas model di cache rusak (tautan Windows tidak valid). Tekan Periksa model untuk mengunduh ulang. ' + m
    return f'{n}: {m}'

def _stt_repo(name):
    try:
        from faster_whisper.utils import _MODELS
        return _MODELS.get(name, name)
    except Exception:
        return name

def _stt_ok(path):
    """Semua berkas model ada dan bisa dibuka; model.bin harus berukuran wajar (bukan tautan/berkas rusak atau terpotong)."""
    try:
        for f in ('config.json', 'model.bin'):
            fp = os.path.join(path, f)
            if not _readable(fp): return False
        return os.path.getsize(os.path.join(path, 'model.bin')) > 1_000_000
    except OSError:
        return False

def fetch_stt(name, cache=None, force=False):
    from huggingface_hub import snapshot_download
    repo = _stt_repo(name)
    kw = dict(cache_dir=cache, tqdm_class=make_tqdm(repo),
              allow_patterns=['config.json', 'preprocessor_config.json', 'model.bin', 'tokenizer.json', 'vocabulary.*'])
    emit(phase='unduh', name=repo, done=0, total=0)
    path = None
    if not force:
        try:
            path = snapshot_download(repo, **kw)
        except Exception as e:
            if type(e).__name__ not in ('OSError', 'FileNotFoundError'): raise
    if path is not None and _stt_ok(path): return path
    # cache rusak (tautan Windows tidak valid / berkas terpotong): buang folder model ini, unduh ulang bersih
    emit(phase='unduh', name=f'{repo} (memperbaiki cache rusak)', done=0, total=0)
    import shutil
    shutil.rmtree(os.path.join(cache or os.environ.get('HF_HOME', ''), 'models--' + repo.replace('/', '--')), ignore_errors=True)
    path = snapshot_download(repo, force_download=True, **kw)
    if not _stt_ok(path): raise RuntimeError(f'Berkas model pendengaran tidak bisa dibuka setelah diunduh ulang: {path}')
    return path

# ---- STT --------------------------------------------------------------------------------
def load_stt(name, device_pref='auto', compute='auto'):
    cur = STATE['stt']
    if cur['model'] is not None and cur['name'] == name: return cur['model']
    cur['loading'] = True; cur['error'] = None
    try:
        from faster_whisper import WhisperModel
        dev = device_of(device_pref); dev = 'cpu' if dev == 'mps' else dev
        path = fetch_stt(name, os.environ.get('HF_HOME'))
        ct = compute if compute != 'auto' else ('float16' if dev == 'cuda' else 'int8')
        try:
            cur['model'] = WhisperModel(path, device=dev, compute_type=ct)
        except RuntimeError as e:
            if 'Unable to open file' not in str(e): raise
            path = fetch_stt(name, os.environ.get('HF_HOME'), force=True)      # sekali saja: unduh ulang bersih
            cur['model'] = WhisperModel(path, device=dev, compute_type=ct)
        cur['name'] = name; STATE['device'] = dev
        return cur['model']
    except Exception as e:
        cur['error'] = str(e); raise
    finally:
        cur['loading'] = False

def transcribe(data, name, lang, prompt='', device='auto', compute='auto'):
    m = load_stt(name, device, compute)
    only_en = name.endswith('.en')
    segs, info = m.transcribe(io.BytesIO(data), language=('en' if only_en else (lang or None)), beam_size=1, temperature=0.0,
                              vad_filter=False, condition_on_previous_text=False, initial_prompt=(prompt or None))
    return ' '.join(s.text.strip() for s in segs).strip(), getattr(info, 'language', lang)

# ---- siapkan suara referensi -------------------------------------------------------------
def decode_audio(data, rate=24000):
    import av, numpy as np
    c = av.open(io.BytesIO(data))
    rs = av.AudioResampler(format='s16', layout='mono', rate=rate)
    out = []
    for fr in c.decode(audio=0):
        for r in rs.resample(fr): out.append(r.to_ndarray().reshape(-1))
    for r in rs.resample(None): out.append(r.to_ndarray().reshape(-1))
    c.close()
    if not out: raise RuntimeError('Tidak ada audio yang bisa dibaca dari berkas itu.')
    return np.concatenate(out).astype('float32') / 32768.0

def prep_reference(data, out_path, max_s=12.0, rate=24000):
    import numpy as np
    x = decode_audio(data, rate)
    total = len(x) / rate
    if total < 2.0: raise RuntimeError(f'Rekaman terlalu pendek ({total:.1f} dtk). Pakai 5–12 detik suara yang jernih.')
    hop = int(rate * 0.02); n = len(x) // hop
    env = np.sqrt(np.mean(x[:n * hop].reshape(n, hop) ** 2, axis=1) + 1e-12)
    thr = max(float(np.percentile(env, 20)) * 2.0, 0.008)
    voiced = np.where(env > thr)[0]
    a = max(0, (voiced[0] if len(voiced) else 0) - 5); b = min(n, (voiced[-1] if len(voiced) else n) + 8)
    seg = env[a:b]
    cut = b
    lim = a + int(max_s / 0.02)
    if b > lim:                              # terlalu panjang: potong di titik paling sepi antara 8 dan 12 dtk
        lo = a + int(8.0 / 0.02); w = env[lo:lim]
        cut = lo + int(np.argmin(w)) if len(w) else lim
    y = x[a * hop:cut * hop]
    pk = float(np.max(np.abs(y)) or 1.0); y = y * (0.89 / pk)   # puncak ≈ -1 dB
    pcm = (np.clip(y, -1, 1) * 32767).astype('<i2')
    with wave.open(out_path, 'wb') as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(rate); w.writeframes(pcm.tobytes())
    return {'seconds': round(len(y) / rate, 2), 'original_seconds': round(total, 2), 'trimmed': bool(cut < b or a > 0), 'peak_before': round(pk, 3)}

# ---- TTS --------------------------------------------------------------------------------
def load_tts(preset, ckpt='', vocab='', device_pref='auto'):
    key = f'{preset}|{ckpt}|{vocab}|{device_pref}'
    cur = STATE['tts']
    if cur['model'] is not None and cur['key'] == key: return cur['model']
    cur['loading'] = True; cur['error'] = None
    try:
        from f5_tts.api import F5TTS
        dev = device_of(device_pref)
        if preset == 'custom':
            if not (ckpt and vocab): raise RuntimeError('Mode kustom butuh berkas model (.safetensors/.pt) dan vocab.txt.')
            arch = 'F5TTS_Base'; ck, vo = ckpt, vocab
        else:
            arch = TTS_PRESETS[preset]['arch']; ck, vo = fetch_tts(preset, os.environ.get('HF_HOME'))
        emit(phase='muat', name='F5-TTS')
        cur['model'] = F5TTS(model=arch, ckpt_file=ck, vocab_file=vo, device=dev, hf_cache_dir=os.environ.get('HF_HOME')); cur['key'] = key; STATE['device'] = dev
        return cur['model']
    except Exception as e:
        cur['error'] = str(e); raise
    finally:
        cur['loading'] = False

def synth(req):
    m = load_tts(req.get('preset', 'indof5'), req.get('ckpt', ''), req.get('vocab', ''), req.get('device', 'auto'))
    import soundfile as sf
    ref = req['ref_audio']
    if not os.path.isfile(ref): raise RuntimeError('Berkas suara referensi hilang. Unggah ulang suaranya.')
    wav, sr, _ = m.infer(ref_file=ref, ref_text=req.get('ref_text', ''), gen_text=req['text'], speed=float(req.get('speed', 1.0)),
                         nfe_step=int(req.get('nfe', 32)), remove_silence=False, show_info=lambda *_: None, progress=None)
    buf = io.BytesIO(); sf.write(buf, wav, sr, format='WAV', subtype='PCM_16')
    return buf.getvalue(), len(wav) / float(sr)

# ---- HTTP ------------------------------------------------------------------------------
class H(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, *a): pass
    def _json(self, code, obj, extra=None):
        b = json.dumps(obj, ensure_ascii=False).encode()
        self.send_response(code); self.send_header('Content-Type', 'application/json; charset=utf-8'); self.send_header('Content-Length', str(len(b)))
        for k, v in (extra or {}).items(): self.send_header(k, v)
        self.end_headers(); self.wfile.write(b)
    def _body(self):
        n = int(self.headers.get('Content-Length') or 0); return self.rfile.read(n) if n else b''
    def do_GET(self):
        if urlparse(self.path).path == '/health':
            return self._json(200, {'ok': True, 'device': STATE['device'],
                'stt': {k: STATE['stt'][k] for k in ('name', 'loading', 'error')} | {'loaded': STATE['stt']['model'] is not None},
                'tts': {k: STATE['tts'][k] for k in ('loading', 'error')} | {'loaded': STATE['tts']['model'] is not None}})
        self._json(404, {'error': 'tidak ada'})
    def do_POST(self):
        u = urlparse(self.path); q = {k: v[0] for k, v in parse_qs(u.query).items()}
        try:
            body = self._body()
            if u.path == '/stt':
                t0 = time.time()
                with LOCK: text, lang = transcribe(body, q.get('model', 'distil-large-v3'), q.get('lang', ''), q.get('prompt', ''), q.get('device', 'auto'), q.get('compute', 'auto'))
                return self._json(200, {'text': text, 'lang': lang, 'ms': int((time.time() - t0) * 1000)})
            if u.path == '/prep':
                out = q['out']
                with LOCK: info = prep_reference(body, out)
                return self._json(200, info)
            if u.path == '/warm':
                r = json.loads(body or b'{}'); t0 = time.time()
                with LOCK:
                    if r.get('what') == 'stt': load_stt(r.get('model', 'distil-large-v3'), r.get('device', 'auto'), r.get('compute', 'auto'))
                    else: load_tts(r.get('preset', 'indof5'), r.get('ckpt', ''), r.get('vocab', ''), r.get('device', 'auto'))
                return self._json(200, {'ok': True, 'ms': int((time.time() - t0) * 1000)})
            if u.path == '/tts':
                r = json.loads(body); t0 = time.time()
                with LOCK: audio, sec = synth(r)
                ms = int((time.time() - t0) * 1000)
                self.send_response(200); self.send_header('Content-Type', 'audio/wav'); self.send_header('Content-Length', str(len(audio)))
                self.send_header('X-Neva-Ms', str(ms)); self.send_header('X-Neva-Audio-Sec', f'{sec:.2f}'); self.end_headers(); self.wfile.write(audio); return
            self._json(404, {'error': 'tidak ada'})
        except Exception as e:
            self._json(500, {'error': explain(e)})

def main():
    ap = argparse.ArgumentParser(); sub = ap.add_subparsers(dest='cmd', required=True)
    s = sub.add_parser('serve'); s.add_argument('--port', type=int, required=True)
    p = sub.add_parser('prefetch'); p.add_argument('what', choices=['stt', 'tts']); p.add_argument('--model', default=''); p.add_argument('--preset', default='indof5')
    sub.add_parser('check')
    a = ap.parse_args()
    if a.cmd == 'check':
        import f5_tts, faster_whisper, soundfile, av  # noqa
        import torch
        emit(ok=True, cuda=bool(torch.cuda.is_available())); return
    if a.cmd == 'prefetch':
        try:
            if a.what == 'stt': fetch_stt(a.model or 'distil-large-v3', os.environ.get('HF_HOME'))
            else: fetch_tts(a.preset, os.environ.get('HF_HOME'))
            emit(phase='selesai')
        except Exception as e:
            emit(phase='gagal', error=explain(e)); sys.exit(1)
        return
    srv = ThreadingHTTPServer(('127.0.0.1', a.port), H); srv.daemon_threads = True
    emit(phase='siap', port=a.port)
    srv.serve_forever()

if __name__ == '__main__':
    main()
