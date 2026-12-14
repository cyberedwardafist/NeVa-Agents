"""Tes sidecar suara (src/voice_assets/neva_voice.py) tanpa torch/F5-TTS asli: modul tiruan dipasang di sys.modules.
Jalankan:  python tests/voice_sidecar.py     (butuh numpy)
Mencakup: normalisasi teks Indonesia, pilihan perangkat/presisi (GTX 16xx, RTX 30xx, laptop tanpa GPU NVIDIA di mode LAN),
          jatuh ke fp32 saat fp16 menghasilkan NaN, batas langkah difusi di CPU, dan seed."""
import importlib.util, io, os, sys, tempfile, types, unittest, wave
import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.join(HERE, '..', 'src', 'voice_assets', 'neva_voice.py')


def load_module():
    spec = importlib.util.spec_from_file_location('neva_voice_under_test', SRC)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


class FakeTorch(types.ModuleType):
    def __init__(self, cuda=False, major=0, name='Fake GPU'):
        super().__init__('torch')
        self.seeds = []
        self.cuda = types.SimpleNamespace(is_available=lambda: cuda, get_device_capability=lambda *a: (major, 0), get_device_name=lambda *a: name)
        self.backends = types.SimpleNamespace()          # tanpa mps
    def manual_seed(self, s): self.seeds.append(s)


class FakeEma:
    def __init__(self): self.dtype = 'fp32'
    def half(self): self.dtype = 'fp16'; return self
    def float(self): self.dtype = 'fp32'; return self


def install_fakes(torch_mod, nan_on_fp16=False):
    calls = []
    class F5TTS:
        def __init__(self, model, ckpt_file, vocab_file, device, hf_cache_dir=None):
            self.arch, self.device, self.ema_model = model, device, FakeEma()
        def infer(self, ref_file, ref_text, gen_text, speed, nfe_step, remove_silence, show_info, progress, seed=None):
            calls.append({'text': gen_text, 'nfe': nfe_step, 'dtype': self.ema_model.dtype, 'arch': self.arch, 'device': self.device, 'seed': seed})
            if nan_on_fp16 and self.ema_model.dtype == 'fp16':
                return np.full(2400, np.nan, dtype=np.float32), 24000, None
            return (np.sin(np.linspace(0, 100, 2400)) * 0.3).astype(np.float32), 24000, None
    api = types.ModuleType('f5_tts.api'); api.F5TTS = F5TTS
    pkg = types.ModuleType('f5_tts'); pkg.api = api
    sf = types.ModuleType('soundfile')
    def write(buf, data, sr, format=None, subtype=None):
        pcm = (np.clip(data, -1, 1) * 32767).astype('<i2')
        with wave.open(buf, 'wb') as w:
            w.setnchannels(1); w.setsampwidth(2); w.setframerate(sr); w.writeframes(pcm.tobytes())
    sf.write = write
    sys.modules.update({'torch': torch_mod, 'f5_tts': pkg, 'f5_tts.api': api, 'soundfile': sf})
    sys.modules.pop('torchaudio', None)
    return calls


class Files:
    def __enter__(self):
        self.d = tempfile.mkdtemp()
        self.ck, self.vo, self.ref = (os.path.join(self.d, n) for n in ('m.pt', 'vocab.txt', 'ref.wav'))
        for p in (self.ck, self.vo, self.ref):
            with open(p, 'wb') as fh: fh.write(b'x' * 64)
        return self
    def __exit__(self, *a):
        for n in os.listdir(self.d): os.remove(os.path.join(self.d, n))
        os.rmdir(self.d)
    def req(self, **k):
        r = {'preset': 'custom', 'ckpt': self.ck, 'vocab': self.vo, 'ref_audio': self.ref, 'ref_text': 'halo', 'text': 'Halo', 'norm': 'id'}
        r.update(k); return r


class Teks(unittest.TestCase):
    def setUp(self): self.m = load_module()
    def test_angka(self):
        self.assertEqual(self.m.id_numbers('Tahun 2026'), 'Tahun dua ribu dua puluh enam')
        self.assertEqual(self.m.id_numbers('12 dan 100 dan 1500'), 'dua belas dan seratus dan seribu lima ratus')
        self.assertEqual(self.m.id_numbers('naik 15,5%'), 'naik lima belas koma lima persen')
    def test_bersih(self):
        t = self.m.speech_clean('**Lihat** https://x.id/a `kode` 😀 (UTC+07:00) selesai')
        self.assertEqual(t, 'Lihat tautan kode selesai')
    def test_preset_indonesia_arsitektur(self):
        self.assertEqual(self.m.TTS_PRESETS['indof5']['arch'], 'F5TTS_v1_Base')     # Eempostor V2: bawaan DiT v1, bukan v0
        for k in ('indof5', 'indovesper'):
            self.assertEqual(self.m.TTS_PRESETS[k]['lang'], 'id')
        self.assertNotIn('lang', self.m.TTS_PRESETS['f5v1'])          # Inggris/Mandarin: angka tidak diubah ke kata Indonesia


class Perangkat(unittest.TestCase):
    def setUp(self): self.m = load_module()
    def test_tanpa_gpu_nvidia(self):                                  # laptop 2 di mode LAN
        sys.modules['torch'] = FakeTorch(cuda=False)
        self.assertEqual(self.m.device_of('auto'), 'cpu')
        self.assertEqual(self.m.device_of('cuda'), 'cpu')            # setelan GPU tidak membuat galat
        self.assertEqual(self.m.device_of('mps'), 'cpu')
        self.assertEqual(self.m.pick_precision('cpu', 'fp16'), 'fp32')
    def test_gtx_16xx_fp32(self):
        sys.modules['torch'] = FakeTorch(cuda=True, major=7)
        self.assertEqual(self.m.device_of('auto'), 'cuda')
        self.assertEqual(self.m.pick_precision('cuda', 'auto'), 'fp32')
    def test_rtx_30xx_fp16(self):
        sys.modules['torch'] = FakeTorch(cuda=True, major=8)
        self.assertEqual(self.m.pick_precision('cuda', 'auto'), 'fp16')
        self.assertEqual(self.m.pick_precision('cuda', 'fp32'), 'fp32')
    def test_eksplisit_dihormati(self):
        sys.modules['torch'] = FakeTorch(cuda=True, major=7)
        self.assertEqual(self.m.pick_precision('cuda', 'fp16'), 'fp16')


class Sintesis(unittest.TestCase):
    def setUp(self): self.m = load_module()
    def test_teks_dinormalisasi_dan_seed_tetap(self):
        t = FakeTorch(cuda=False); calls = install_fakes(t)
        with Files() as f:
            audio, sec = self.m.synth(f.req(text='Ada 3 apel 😀', device='cpu'))
        self.assertEqual(calls[0]['text'], 'Ada tiga apel')
        self.assertEqual(t.seeds, [42])
        self.assertGreater(sec, 0); self.assertTrue(audio.startswith(b'RIFF'))
    def test_cpu_membatasi_nfe(self):
        calls = install_fakes(FakeTorch(cuda=False))
        with Files() as f:
            self.m.synth(f.req(device='auto', nfe=32))
            self.m.synth(f.req(device='auto', nfe=32, nfe_cpu=8, text='Lagi'))
        self.assertEqual([c['nfe'] for c in calls], [16, 8])
        self.assertEqual(calls[0]['device'], 'cpu')
    def test_gpu_tidak_dibatasi(self):
        calls = install_fakes(FakeTorch(cuda=True, major=7))
        with Files() as f: self.m.synth(f.req(device='auto', nfe=32))
        self.assertEqual((calls[0]['nfe'], calls[0]['dtype']), (32, 'fp32'))
    def test_fp16_nan_beralih_ke_fp32_dan_diingat(self):
        calls = install_fakes(FakeTorch(cuda=True, major=8), nan_on_fp16=True)
        with Files() as f:
            audio, sec = self.m.synth(f.req(device='cuda', precision='auto'))
            self.assertEqual([c['dtype'] for c in calls], ['fp16', 'fp32'])
            self.assertGreater(sec, 0)
            self.m.synth(f.req(device='cuda', precision='auto', text='Lagi'))
            self.assertEqual(calls[-1]['dtype'], 'fp32')                  # tidak mencoba fp16 lagi
        self.assertEqual(self.m.STATE['tts']['prec'], 'fp32')
    def test_nan_di_fp32_galat_jelas(self):
        class Bad(FakeTorch): pass
        calls = install_fakes(FakeTorch(cuda=True, major=7), nan_on_fp16=False)
        api = sys.modules['f5_tts.api']
        orig = api.F5TTS.infer
        api.F5TTS.infer = lambda self, **k: (np.full(10, np.nan, dtype=np.float32), 24000, None)
        with Files() as f:
            with self.assertRaises(RuntimeError) as cx: self.m.synth(f.req(device='cuda'))
        self.assertIn('CPU', str(cx.exception))
    def test_hanya_simbol(self):
        install_fakes(FakeTorch(cuda=False))
        with Files() as f:
            with self.assertRaises(RuntimeError): self.m.synth(f.req(text='😀 **'))


class FakeHF:
    """Server Hugging Face tiruan: /resolve/main/<berkas> -> HEAD 302 (x-repo-commit, x-linked-size) lalu GET /cdn/<berkas> dengan Range.
    drop_after: putuskan koneksi setelah sekian byte pada GET pertama (menguji sambung ulang)."""
    def __init__(self, files, drop_after=None):
        import http.server, threading
        outer = self; self.files, self.drop_after, self.gets, self.ranges = files, drop_after, 0, []
        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a): pass
            def _name(self, pre): return self.path.split(pre, 1)[1].split('?')[0]
            def do_HEAD(self):
                if '/resolve/main/' in self.path:
                    n = self._name('/resolve/main/'); d = outer.files.get(n)
                    if d is None: self.send_response(404); self.end_headers(); return
                    self.send_response(302); self.send_header('Location', f'/cdn/{n}'); self.send_header('X-Repo-Commit', 'abc123def')
                    self.send_header('X-Linked-Size', str(len(d))); self.end_headers()
            def do_GET(self):
                n = self._name('/cdn/'); d = outer.files[n]; start = 0
                rg = self.headers.get('Range')
                if rg: start = int(rg.split('=')[1].split('-')[0]); outer.ranges.append(start)
                outer.gets += 1
                self.send_response(206 if rg else 200); self.send_header('Content-Length', str(len(d) - start))
                if rg: self.send_header('Content-Range', f'bytes {start}-{len(d) - 1}/{len(d)}')
                self.end_headers()
                body = d[start:]
                if outer.drop_after and outer.gets == 1:
                    self.wfile.write(body[:outer.drop_after]); self.wfile.flush(); self.connection.close(); return
                self.wfile.write(body)
        self.srv = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H); self.srv.daemon_threads = True
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()
        self.url = f'http://127.0.0.1:{self.srv.server_address[1]}'
    def close(self): self.srv.shutdown()


class DirectFetchTest(unittest.TestCase):
    def setUp(self):
        self.m = load_module(); self.cache = tempfile.mkdtemp()
        self.data = os.urandom(3 * 1048576 + 123)
        self._env = os.environ.get('HF_ENDPOINT')
        self.logs = []; self.m.emit = lambda **k: self.logs.append(k)
    def tearDown(self):
        if self._env is None: os.environ.pop('HF_ENDPOINT', None)
        else: os.environ['HF_ENDPOINT'] = self._env
    def serve(self, **kw):
        hf = FakeHF({'sub/model.pt': self.data, 'vocab.txt': b'a\nb\n'}, **kw); os.environ['HF_ENDPOINT'] = hf.url; self.addCleanup(hf.close); return hf
    def test_unduh_nyata_berkas_biasa_dan_progres(self):
        self.serve()
        p = self.m.cached('o/r', 'sub/model.pt', self.cache)
        self.assertEqual(open(p, 'rb').read(), self.data)
        self.assertFalse(os.path.islink(p)); self.assertFalse(os.path.exists(p + '.neva-part'))
        self.assertIn('snapshots', p); self.assertEqual(open(os.path.join(self.cache, 'models--o--r', 'refs', 'main')).read(), 'abc123def')
        self.assertTrue(any(l.get('phase') == 'unduh' and l.get('total') == len(self.data) for l in self.logs))
        self.assertTrue(any(l.get('phase') == 'log' and 'siap' in l.get('msg', '') for l in self.logs))
    def test_kedua_kali_memakai_cache_tanpa_internet(self):
        hf = self.serve(); self.m.cached('o/r', 'vocab.txt', self.cache); n = hf.gets
        os.environ['HF_ENDPOINT'] = 'http://127.0.0.1:9'          # tak ada server: harus tidak dihubungi
        self.assertTrue(self.m.cached('o/r', 'vocab.txt', self.cache).endswith('vocab.txt')); self.assertEqual(hf.gets, n)
    def test_putus_di_tengah_lalu_disambung(self):
        hf = self.serve(drop_after=1048576)
        p = self.m.cached('o/r', 'sub/model.pt', self.cache)
        self.assertEqual(open(p, 'rb').read(), self.data)
        self.assertTrue(hf.ranges and hf.ranges[0] > 0, 'harus melanjutkan dengan Range, bukan mengulang')
        self.assertTrue(any('menyambung ulang' in l.get('msg', '') for l in self.logs))
    def test_berkas_terpotong_di_cache_diunduh_ulang(self):
        self.serve(); p = self.m.cached('o/r', 'sub/model.pt', self.cache)
        with open(p, 'wb') as f: f.write(self.data[:1000])            # rusak: ukuran tak cocok dengan catatan
        p2 = self.m.cached('o/r', 'sub/model.pt', self.cache)
        self.assertEqual(open(p2, 'rb').read(), self.data)
    def test_berkas_tidak_ada_galat_jelas(self):
        self.serve()
        with self.assertRaises(Exception) as cx: self.m.cached('o/r', 'tidak-ada.pt', self.cache)
        self.assertIn('Hugging Face', self.m.explain(cx.exception))
    def test_server_mati_pesan_koneksi(self):
        os.environ['HF_ENDPOINT'] = 'http://127.0.0.1:9'
        with self.assertRaises(Exception) as cx: self.m.cached('o/r', 'vocab.txt', self.cache)
        self.assertIn('koneksi', self.m.explain(cx.exception).lower())


class TidakSalingBlokir(unittest.TestCase):
    """Regresi (diperbaiki di v2.5.4): /prep ikut antre di kunci global saat /warm mengunduh model 1 GB+, lalu kena batas 120 dtk
    ("Sidecar suara galat: error sending request for url .../prep"). Kini /prep dan unduhan model tidak saling menunggu."""
    def test_prep_jalan_selagi_model_diunduh(self):
        import http.client, json, threading, time
        from http.server import ThreadingHTTPServer
        m = load_module()
        started, release = threading.Event(), threading.Event()
        def slow_fetch(preset, cache=None):
            started.set(); release.wait(30); raise RuntimeError('unduhan dihentikan tes')
        m.fetch_tts = slow_fetch
        install_fakes(FakeTorch())
        srv = ThreadingHTTPServer(('127.0.0.1', 0), m.H); srv.daemon_threads = True
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        port = srv.server_address[1]
        def post(path, body):
            c = http.client.HTTPConnection('127.0.0.1', port, timeout=20); c.request('POST', path, body); r = c.getresponse(); return r.status, r.read()
        w = threading.Thread(target=lambda: post('/warm', json.dumps({'what': 'tts', 'preset': 'indof5'}).encode()), daemon=True); w.start()
        self.assertTrue(started.wait(10), 'unduhan harus sudah berjalan')
        t = np.linspace(0, 3, 72000, endpoint=False); pcm = (np.sin(2 * np.pi * 220 * t) * 0.3 * 32767).astype('<i2')
        buf = io.BytesIO()
        with wave.open(buf, 'wb') as f: f.setnchannels(1); f.setsampwidth(2); f.setframerate(24000); f.writeframes(pcm.tobytes())
        try:
            import av  # noqa
        except ImportError:
            release.set(); srv.shutdown(); self.skipTest('PyAV tidak terpasang')
        out = os.path.join(tempfile.mkdtemp(), 'ref.wav')
        t0 = time.time(); code, body = post('/prep?out=' + out.replace('\\', '%5C'), buf.getvalue())
        release.set(); srv.shutdown()
        self.assertEqual(code, 200, body); self.assertLess(time.time() - t0, 5, '/prep menunggu unduhan model')


if __name__ == '__main__':
    unittest.main(verbosity=2)
