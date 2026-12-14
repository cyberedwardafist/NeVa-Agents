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
        def infer(self, ref_file, ref_text, gen_text, speed, nfe_step, remove_silence, show_info, progress):
            calls.append({'text': gen_text, 'nfe': nfe_step, 'dtype': self.ema_model.dtype, 'arch': self.arch, 'device': self.device})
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
    def test_preset_indonesia_memakai_arsitektur_base(self):
        for k in ('indof5', 'indovesper'):
            self.assertEqual(self.m.TTS_PRESETS[k]['arch'], 'F5TTS_Base')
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


if __name__ == '__main__':
    unittest.main(verbosity=2)
