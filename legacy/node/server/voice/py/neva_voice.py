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
    'indof5': {'arch': 'F5TTS_Base', 'repo': 'Wikidepia/IndoF5', 'prefix': ''},          # bahasa Indonesia
    'f5v1': {'arch': 'F5TTS_v1_Base', 'repo': 'SWivid/F5-TTS', 'prefix': 'F5TTS_v1_Base/'},  # Inggris + Mandarin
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

def pick_files(repo, prefix):
    from huggingface_hub import list_repo_files
    files = [f for f in list_repo_files(repo) if f.startswith(prefix)]
    ck = [f for f in files if f.endswith('.safetensors')] or [f for f in files if f.endswith('.pt')]
    if not ck: raise RuntimeError(f'Berkas model tidak ditemukan di {repo}')
    def step(f):
        d = ''.join(c for c in os.path.basename(f) if c.isdigit()); return int(d) if d else 0
    ck.sort(key=step)
    vocab = [f for f in files if os.path.basename(f).lower() in ('vocab.txt', 'vocab.json')]
    if not vocab: raise RuntimeError(f'vocab.txt tidak ditemukan di {repo}')
    return ck[-1], vocab[0]

def fetch_tts(preset, cache=None):
    from huggingface_hub import hf_hub_download
    p = TTS_PRESETS[preset]
    ck, vocab = pick_files(p['repo'], p['prefix'])
    emit(phase='unduh', name=p['repo'], done=0, total=0)
    c = hf_hub_download(p['repo'], ck, cache_dir=cache, tqdm_class=make_tqdm(p['repo']))
    v = hf_hub_download(p['repo'], vocab, cache_dir=cache)
    from huggingface_hub import snapshot_download
    snapshot_download(VOCODER_REPO, cache_dir=cache, tqdm_class=make_tqdm('vocos'))
    return c, v

def fetch_stt(name, cache=None):
    from huggingface_hub import snapshot_download
    try:
        from faster_whisper.utils import _MODELS
        repo = _MODELS.get(name, name)
    except Exception:
        repo = name
    emit(phase='unduh', name=repo, done=0, total=0)
    return snapshot_download(repo, cache_dir=cache, tqdm_class=make_tqdm(repo),
                             allow_patterns=['config.json', 'preprocessor_config.json', 'model.bin', 'tokenizer.json', 'vocabulary.*'])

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
        cur['model'] = WhisperModel(path, device=dev, compute_type=ct); cur['name'] = name; STATE['device'] = dev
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
        cur['model'] = F5TTS(model=arch, ckpt_file=ck, vocab_file=vo, device=dev); cur['key'] = key; STATE['device'] = dev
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
            self._json(500, {'error': f'{type(e).__name__}: {e}'})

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
            emit(phase='gagal', error=f'{type(e).__name__}: {e}'); sys.exit(1)
        return
    srv = ThreadingHTTPServer(('127.0.0.1', a.port), H); srv.daemon_threads = True
    emit(phase='siap', port=a.port)
    srv.serve_forever()

if __name__ == '__main__':
    main()
