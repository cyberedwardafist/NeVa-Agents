#!/usr/bin/env python3
# Sidecar suara NeVa: F5-TTS (suara balasan, kloning dari suara referensi) + distil-whisper (pendengaran, via faster-whisper).
# Dijalankan NeVa memakai Python di venv folder suara. Hanya stdlib + paket yang dipasang NeVa (f5-tts, faster-whisper).
#   serve    : python neva_voice.py serve --port N          -> server HTTP lokal 127.0.0.1
#   prefetch : python neva_voice.py prefetch stt|tts ...    -> unduh model, cetak progres JSON per baris
import argparse, io, json, os, re, sys, threading, time, wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs

LOCK = threading.Lock()          # satu inferensi pada satu waktu (GPU/CPU)
STATE = {'stt': {'model': None, 'name': None, 'loading': False, 'error': None},
         'tts': {'model': None, 'key': None, 'loading': False, 'error': None}, 'device': None}

# ---- preset model F5-TTS ----------------------------------------------------------------
TTS_PRESETS = {
    # nama berkas ditulis tetap: tidak perlu meminta daftar berkas ke internet setiap memuat model
    # Catatan arsitektur: checkpoint Indonesia diuji di Neural Agents dengan konfigurasi F5TTS_Base (bukan v1_Base).
    # Bila suatu saat terdengar aneh, kirim 'arch' di permintaan (/tts atau /warm) untuk mencoba yang lain.
    'indof5': {'arch': 'F5TTS_Base', 'repo': 'Eempostor/F5-TTS-INDO-FINETUNE-V2',         # bahasa Indonesia
               'ckpt': 'f5_tts_indo_v2.pt', 'vocab': 'vocab.txt', 'lang': 'id'},
    'indovesper': {'arch': 'F5TTS_Base', 'repo': 'VesperGrovemane/f5_indo',               # cadangan Indonesia
                   'ckpt': 'f5_indo/f5_indo.pt', 'vocab': 'f5_indo/vocab.txt', 'lang': 'id'},
    'f5v1': {'arch': 'F5TTS_v1_Base', 'repo': 'SWivid/F5-TTS',                            # Inggris + Mandarin
             'ckpt': 'F5TTS_v1_Base/model_1250000.safetensors', 'vocab': 'F5TTS_v1_Base/vocab.txt'},
}
VOCODER_REPO = 'charactr/vocos-mel-24khz'
STT_CHOICES = ['distil-large-v3', 'distil-medium.en', 'distil-small.en', 'large-v3-turbo']

def emit(**k):
    print(json.dumps(k, ensure_ascii=False), flush=True)

def device_of(pref):
    """Pilihan perangkat -> perangkat yang benar-benar ada di laptop ini. Meminta 'cuda'/'mps' tanpa perangkatnya (mis. laptop 2 di
    mode LAN tidak punya GPU NVIDIA) jatuh ke CPU, bukan galat."""
    has = {'cuda': False, 'mps': False}
    try:
        import torch
        has['cuda'] = bool(torch.cuda.is_available())
        has['mps'] = bool(getattr(torch.backends, 'mps', None) and torch.backends.mps.is_available())
    except Exception:
        pass
    if pref and pref != 'auto':
        return pref if (pref not in has or has[pref]) else 'cpu'
    return 'cuda' if has['cuda'] else ('mps' if has['mps'] else 'cpu')

def pick_precision(dev, pref='auto'):
    """fp16 hanya di GPU NVIDIA generasi Ampere ke atas (compute capability >= 8). GTX 16xx / RTX 20xx / CPU / Apple -> fp32.
    GTX 16xx memberi NaN (suara kosong) bila fp16. 'fp16'/'fp32' eksplisit dihormati, kecuali fp16 di luar CUDA (tidak berguna)."""
    pref = (pref or 'auto').lower()
    if pref == 'fp32' or dev != 'cuda': return 'fp32'
    if pref == 'fp16': return 'fp16'
    try:
        import torch
        return 'fp16' if torch.cuda.get_device_capability()[0] >= 8 else 'fp32'
    except Exception:
        return 'fp32'

_AUDIO_FB = {'done': False}
def audio_loader_fallback():
    """torchaudio >= 2.9 memuat audio lewat torchcodec yang butuh FFmpeg shared (sering tidak ada di Windows). Bila pemuat bawaan
    gagal, baca WAV dengan soundfile dan kembalikan (tensor[ch, n], sample_rate). Dipasang sekali sebelum f5_tts dipakai."""
    if _AUDIO_FB['done']: return
    _AUDIO_FB['done'] = True
    try:
        import torch, torchaudio, soundfile as sf
    except Exception:
        return
    orig = torchaudio.load; st = {'ok': True}
    def load(uri, *a, **k):
        if st['ok']:
            try: return orig(uri, *a, **k)
            except Exception: st['ok'] = False
        data, sr = sf.read(str(uri), dtype='float32', always_2d=True)
        return torch.from_numpy(data.T.copy()), sr
    torchaudio.load = load

# ---- teks bahasa Indonesia: angka -> kata, bersihkan Markdown/tautan/emoji sebelum disintesis ------
_EMOJI = re.compile('[\U0001F300-\U0001FAFF\u2600-\u27BF\uFE0F]')
_S = ['nol', 'satu', 'dua', 'tiga', 'empat', 'lima', 'enam', 'tujuh', 'delapan', 'sembilan', 'sepuluh', 'sebelas']

def id_words(n):
    if n < 12: return _S[n]
    if n < 20: return _S[n - 10] + ' belas'
    if n < 100: return _S[n // 10] + ' puluh' + (' ' + _S[n % 10] if n % 10 else '')
    if n < 200: return 'seratus' + (' ' + id_words(n - 100) if n > 100 else '')
    if n < 1000: return _S[n // 100] + ' ratus' + (' ' + id_words(n % 100) if n % 100 else '')
    if n < 2000: return 'seribu' + (' ' + id_words(n - 1000) if n > 1000 else '')
    for size, name in ((10**12, 'triliun'), (10**9, 'miliar'), (10**6, 'juta'), (10**3, 'ribu')):
        if n >= size: return id_words(n // size) + ' ' + name + (' ' + id_words(n % size) if n % size else '')
    return str(n)

def id_numbers(t):
    t = re.sub(r'(\d+),(\d+)', lambda m: f"{m.group(1)} koma {' '.join(_S[int(c)] for c in m.group(2))}", t)
    t = t.replace('%', ' persen').replace('&', ' dan ')
    return re.sub(r'\d+', lambda m: id_words(int(m.group(0))) if len(m.group(0)) < 13 else ' '.join(_S[int(c)] for c in m.group(0)), t)

def speech_clean(t):
    t = re.sub(r'```[\s\S]*?```', ' ', t)
    t = re.sub(r'`([^`]*)`', r'\1', t)
    t = re.sub(r'https?://\S+', ' tautan ', t)
    t = re.sub(r'[*_#>|~]+', ' ', t)
    t = _EMOJI.sub('', t)
    t = re.sub(r'\s\([^()]{0,80}\)', ' ', t)
    return re.sub(r'\s+', ' ', t).strip()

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

def _longpath(p):
    """Windows: jalur absolut + awalan \\\\?\\ bila panjang (batas 260 karakter membuat berkas 'hilang' bagi pustaka tertentu)."""
    if not p or os.name != 'nt': return p
    p = os.path.abspath(p)
    return ('\\\\?\\' + p) if len(p) > 230 and not p.startswith('\\\\?\\') else p

def _readable(path):
    try:
        with open(path, 'rb') as f: f.read(1)
        return True
    except OSError:
        return False

def _repo_dir(repo, cache=None):
    return os.path.join(cache or os.environ.get('HF_HOME', ''), 'models--' + repo.replace('/', '--'))

def _quarantine(repo, cache=None):
    """Singkirkan folder cache repo yang rusak. Kalau tidak bisa dihapus (mis. WinError 448: tautan/mount point tak tepercaya),
    ganti namanya: rename tidak perlu menelusuri isi folder, jadi tetap berhasil. Unduhan berikutnya masuk ke folder baru."""
    import shutil
    root = _repo_dir(repo, cache)
    if not os.path.lexists(root): return
    shutil.rmtree(root, ignore_errors=True)
    if not os.path.lexists(root): return
    bad = f'{root}.rusak-{int(time.time())}'
    try:
        os.rename(root, bad)
    except OSError as e:
        raise RuntimeError(f'Cache model rusak dan tidak bisa dihapus atau diganti namanya. Hapus folder ini lewat File Explorer (atau cmd: rmdir /s /q "{root}"), '
                           f'lalu coba lagi. Detail: {e}')
    shutil.rmtree(bad, ignore_errors=True)       # coba bersihkan sisanya; kalau gagal biarkan saja, tidak mengganggu

def _purge(repo, path, cache):
    """Buang berkas cache yang rusak supaya diunduh ulang bersih."""
    try: os.remove(path)
    except OSError: pass
    if os.path.lexists(path): _quarantine(repo, cache)

def cached(repo, name, cache=None, **kw):
    """Pakai berkas di cache bila sudah ada dan bisa dibuka (jalan tanpa internet), kalau belum baru unduh."""
    from huggingface_hub import hf_hub_download
    try:
        path = hf_hub_download(repo, name, cache_dir=cache, local_files_only=True)
        if _readable(path): return path
        emit(phase='unduh', name=f'{repo} (memperbaiki cache rusak)', done=0, total=0)
        _purge(repo, path, cache)
    except OSError:
        _quarantine(repo, cache)
    except Exception:
        pass
    path = hf_hub_download(repo, name, cache_dir=cache, **kw)
    if not _readable(path):
        _purge(repo, path, cache)
        path = hf_hub_download(repo, name, cache_dir=cache, force_download=True, **kw)
    return path

# ---- perbaikan mandiri ------------------------------------------------------------------
# Tujuan: error cache/model rusak (tautan Windows tidak valid, berkas terpotong, dsb.) diperbaiki NeVa sendiri tanpa campur tangan pengguna.
_WINERR = (448, 1920, 1921, 4390, 4393)
HEAL_RE = re.compile(r"Errno 22|WinError (?:448|1920|1921|4390|4393)|Unable to open file|SafetensorsError|PytorchStreamReader|"
                     r"invalid load key|unexpected EOF|EOFError|HeaderTooLarge|MetadataIncompleteBuffer|failed finding central directory|Ran out of input", re.I)

def _missing_in_cache(e):
    """Berkas di dalam cache model HF (folder 'models--…') tidak ditemukan: tautan putus, folder dipindah, atau dihapus antivirus."""
    return (isinstance(e, FileNotFoundError) or getattr(e, 'errno', None) == 2 or getattr(e, 'winerror', None) in (2, 3)) and 'models--' in str(e)

def _is_cache_error(e):
    return (getattr(e, 'errno', None) == 22 or getattr(e, 'winerror', None) in _WINERR or _missing_in_cache(e)
            or bool(HEAL_RE.search(f'{type(e).__name__}: {e}')))

def scan_cache(cache=None):
    """Cari repo di cache yang punya berkas tak bisa dibuka (tautan rusak/hilang). Mengembalikan daftar 'pemilik/nama'. Murah: hanya membuka 1 byte per berkas."""
    root = cache or os.environ.get('HF_HOME', ''); bad = []
    try: names = os.listdir(root)
    except OSError: return bad
    import shutil
    for n in names:
        if not n.startswith('models--'): continue
        if '.rusak-' in n:                                   # sisa karantina sebelumnya: bersihkan bila bisa
            shutil.rmtree(os.path.join(root, n), ignore_errors=True); continue
        ok = True
        try:
            snaps = os.path.join(root, n, 'snapshots')
            for rev in (os.listdir(snaps) if os.path.isdir(snaps) else []):
                for dp, _, fs in os.walk(os.path.join(snaps, rev)):
                    if any(not _readable(os.path.join(dp, f)) for f in fs): ok = False; break
                if not ok: break
        except OSError:
            ok = False
        if not ok: bad.append(n[len('models--'):].replace('--', '/', 1))
    return bad

def _heal(e, fallback, cache=None):
    """Kalau `e` bercirikan cache/model rusak: karantina repo terkait. True = sudah diperbaiki, boleh diulang sekali."""
    if not _is_cache_error(e): return False
    targets = [m.replace('--', '/', 1) for m in re.findall(r"models--([^\\/'\"\s]+)", str(e))] + scan_cache(cache)
    targets = list(dict.fromkeys(t.split('.rusak-')[0] for t in targets)) or list(fallback)
    for r in targets:
        emit(phase='perbaiki', name=f'Memperbaiki otomatis: {r}', done=0, total=0)
        _quarantine(r, cache)
    STATE.setdefault('repairs', []).append({'t': int(time.time()), 'repos': targets, 'why': str(e)[:200]})
    return True

def healed(fn, fallback, cache=None):
    """Jalankan fn; bila gagal karena cache rusak, perbaiki lalu ulangi satu kali. Gagal lagi = error apa adanya."""
    try:
        return fn()
    except Exception as e:
        if not _heal(e, fallback, cache or os.environ.get('HF_HOME')): raise
    return fn()

def startup_repair():
    """Dipanggil saat mesin suara mulai: perbaiki cache yang rusak sebelum ada yang mencoba memakainya."""
    try:
        for r in scan_cache():
            emit(phase='perbaiki', name=f'Memperbaiki otomatis: {r}', done=0, total=0)
            _quarantine(r)
            STATE.setdefault('repairs', []).append({'t': int(time.time()), 'repos': [r], 'why': 'pindai awal'})
    except Exception:
        pass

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
    if n == 'TypeError' and 'metadata_errors' in m:
        return ('Paket PyAV (av) di mesin suara ini terlalu lama untuk faster-whisper. Perbarui lewat Pengaturan → Suara → pasang ulang mesin suara, '
                'atau jalankan: pip install -U av. Detail: ' + m)
    if n in ('RepositoryNotFoundError', 'GatedRepoError') or '401 Client Error' in m:
        return 'Repo model di Hugging Face tidak bisa diakses (dihapus, privat, atau token salah). Pilih model lain di Model & kualitas.'
    if n == 'EntryNotFoundError': return 'Berkas model tidak ada lagi di repo. Pilih model lain di Model & kualitas.'
    if n in ('ConnectionError', 'ConnectError', 'ConnectTimeout', 'ReadTimeout', 'LocalEntryNotFoundError'):
        return 'Tidak bisa terhubung ke Hugging Face. Periksa koneksi internet lalu coba lagi.'
    if getattr(e, 'errno', None) == 28: return 'Disk penuh. Kosongkan ruang di drive folder NeVa.'
    if _missing_in_cache(e): return ('Berkas model hilang dari cache dan unduhan ulang otomatis belum berhasil. Tutup NeVa, hapus folder model terkait di '
                                     'data\\\\cache\\\\huggingface (folder yang namanya diawali models--), lalu tekan Periksa model agar diunduh ulang. Detail: ' + m)
    if getattr(e, 'errno', None) == 22 or 'Errno 22' in m: return 'Berkas model di cache rusak dan perbaikan otomatis belum berhasil (tautan Windows tidak valid). Tutup NeVa, hapus folder model terkait di data\\cache\\huggingface, lalu tekan Periksa model. ' + m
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
    _quarantine(repo, cache)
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
        ct = compute if compute != 'auto' else ('float16' if dev == 'cuda' else 'int8')
        def build():
            path = fetch_stt(name, os.environ.get('HF_HOME'))
            try:
                return WhisperModel(path, device=dev, compute_type=ct)
            except RuntimeError as e:
                if 'Unable to open file' not in str(e): raise
                return WhisperModel(fetch_stt(name, os.environ.get('HF_HOME'), force=True), device=dev, compute_type=ct)
        cur['model'] = healed(build, [_stt_repo(name)])
        cur['name'] = name; STATE['device'] = dev
        return cur['model']
    except Exception as e:
        cur['error'] = str(e); raise
    finally:
        cur['loading'] = False

def transcribe(data, name, lang, prompt='', device='auto', compute='auto'):
    m = load_stt(name, device, compute)
    only_en = name.endswith('.en')
    # Audio didekode sendiri (16 kHz mono) lalu diberikan sebagai array. faster-whisper memanggil av.open(..., metadata_errors=...)
    # untuk berkas/BytesIO; argumen itu tidak dikenal PyAV versi lama dan menghasilkan
    # "TypeError: open() got an unexpected keyword argument 'metadata_errors'". Jalur array tidak memakainya sama sekali.
    audio = decode_audio(data, 16000)
    if audio.size < 1600:                                   # < 0,1 dtk: tidak ada yang bisa didengar
        return '', lang
    segs, info = m.transcribe(audio, language=('en' if only_en else (lang or None)), beam_size=1, temperature=0.0,
                              vad_filter=False, condition_on_previous_text=False, initial_prompt=(prompt or None))
    return ' '.join(s.text.strip() for s in segs).strip(), getattr(info, 'language', lang)

# ---- siapkan suara referensi -------------------------------------------------------------
def decode_audio(data, rate=24000):
    import av, numpy as np
    if not data: raise RuntimeError('Rekaman kosong. Coba rekam lagi dan pastikan mikrofon menangkap suara.')
    try:
        c = av.open(io.BytesIO(data))
    except Exception as e:
        raise RuntimeError(f'Format audio tidak bisa dibaca ({type(e).__name__}: {e}). Coba rekam ulang atau pakai wav/mp3.')
    rs = av.AudioResampler(format='s16', layout='mono', rate=rate)
    out = []
    try:
        for fr in c.decode(audio=0):
            for r in rs.resample(fr): out.append(r.to_ndarray().reshape(-1))
        for r in rs.resample(None): out.append(r.to_ndarray().reshape(-1))
    finally:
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
def load_tts(preset, ckpt='', vocab='', device_pref='auto', precision='auto', arch=''):
    cur = STATE['tts']
    dev = device_of(device_pref)
    prec = 'fp32' if cur.get('force32') else pick_precision(dev, precision)     # force32: fp16 sempat menghasilkan NaN di mesin ini
    key = f'{preset}|{ckpt}|{vocab}|{dev}|{prec}|{arch}'
    if cur['model'] is not None and cur['key'] == key: return cur['model']
    cur['loading'] = True; cur['error'] = None
    try:
        audio_loader_fallback()
        from f5_tts.api import F5TTS
        if preset == 'custom':
            if not (ckpt and vocab): raise RuntimeError('Mode kustom butuh berkas model (.safetensors/.pt) dan vocab.txt.')
            arch = arch or 'F5TTS_Base'
        else:
            arch = arch or TTS_PRESETS[preset]['arch']
        def build():
            c, v = (ckpt, vocab) if preset == 'custom' else fetch_tts(preset, os.environ.get('HF_HOME'))
            c, v = _longpath(c), _longpath(v)
            for f in (c, v):
                if not _readable(f): raise FileNotFoundError(2, 'No such file or directory', f)     # memicu perbaikan otomatis
            emit(phase='muat', name='F5-TTS')
            m = F5TTS(model=arch, ckpt_file=c, vocab_file=v, device=dev, hf_cache_dir=os.environ.get('HF_HOME'))
            try:                                    # presisi diputuskan di sini, bukan oleh bawaan pustaka (fp16 otomatis di GPU modern)
                m.ema_model = m.ema_model.half() if prec == 'fp16' else m.ema_model.float()
            except Exception:
                pass
            return m
        fb = [VOCODER_REPO] + ([TTS_PRESETS[preset]['repo']] if preset in TTS_PRESETS else [])
        cur['model'] = healed(build, fb); cur['key'] = key; cur['prec'] = prec; STATE['device'] = dev
        return cur['model']
    except Exception as e:
        cur['error'] = str(e); raise
    finally:
        cur['loading'] = False

def _load_for(req):
    return load_tts(req.get('preset', 'indof5'), req.get('ckpt', ''), req.get('vocab', ''), req.get('device', 'auto'),
                    req.get('precision', 'auto'), req.get('arch', ''))

def synth(req):
    import numpy as np
    import soundfile as sf
    preset = req.get('preset', 'indof5')
    m = _load_for(req)
    ref = req['ref_audio']
    if not os.path.isfile(ref): raise RuntimeError('Berkas suara referensi hilang. Unggah ulang suaranya.')
    text = speech_clean(str(req.get('text', '')))
    if (req.get('norm') or TTS_PRESETS.get(preset, {}).get('lang', '')) == 'id': text = id_numbers(text)
    if not re.search(r'\w', text): raise RuntimeError('Tidak ada teks yang bisa diucapkan (hanya simbol/emoji).')
    nfe = int(req.get('nfe', 32))
    if STATE['device'] == 'cpu': nfe = min(nfe, int(req.get('nfe_cpu', 16)))     # CPU (mis. laptop 2 tanpa GPU): langkah difusi dibatasi agar tidak berjam-jam
    seed = int(req.get('seed', 42))                                              # benih tetap: warna suara konsisten antar kalimat
    def run(model):
        try:
            import torch; torch.manual_seed(seed)
        except Exception:
            pass
        w, sr, _ = model.infer(ref_file=ref, ref_text=req.get('ref_text', ''), gen_text=text, speed=float(req.get('speed', 1.0)),
                               nfe_step=nfe, remove_silence=False, show_info=lambda *_: None, progress=None)
        return np.asarray(w, dtype=np.float32).reshape(-1), int(sr)
    wav, sr = run(m)
    if wav.size == 0 or not np.isfinite(wav).all():
        if STATE['tts'].get('prec') == 'fp16':           # fp16 menghasilkan NaN (GTX 16xx dsb.): ingat, muat ulang fp32, ulangi sekali
            STATE['tts']['force32'] = True; STATE['tts']['model'] = None
            emit(phase='perbaiki', name='fp16 menghasilkan suara kosong, beralih ke fp32', done=0, total=0)
            wav, sr = run(_load_for(req))
        if wav.size == 0 or not np.isfinite(wav).all():
            raise RuntimeError('Keluaran F5-TTS kosong (NaN). ' + ('Coba perangkat CPU di Pengaturan → Suara.' if STATE['device'] == 'cuda' else 'Periksa suara referensi dan teksnya.'))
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
                'tts': {k: STATE['tts'][k] for k in ('loading', 'error')} | {'loaded': STATE['tts']['model'] is not None, 'precision': STATE['tts'].get('prec')},
                'repairs': STATE.get('repairs', [])[-3:]})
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
                    else: _load_for(r)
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
        emit(ok=True, cuda=bool(torch.cuda.is_available()), gpu=(torch.cuda.get_device_name(0) if torch.cuda.is_available() else '')); return
    if a.cmd == 'prefetch':
        try:
            startup_repair()
            if a.what == 'stt': healed(lambda: fetch_stt(a.model or 'distil-large-v3', os.environ.get('HF_HOME')), [_stt_repo(a.model or 'distil-large-v3')])
            else: healed(lambda: fetch_tts(a.preset, os.environ.get('HF_HOME')), [VOCODER_REPO, TTS_PRESETS[a.preset]['repo']])
            emit(phase='selesai')
        except Exception as e:
            emit(phase='gagal', error=explain(e)); sys.exit(1)
        return
    startup_repair()
    srv = ThreadingHTTPServer(('127.0.0.1', a.port), H); srv.daemon_threads = True
    emit(phase='siap', port=a.port)
    srv.serve_forever()

if __name__ == '__main__':
    main()
