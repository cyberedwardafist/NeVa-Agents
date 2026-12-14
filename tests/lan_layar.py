"""Tes statis layar pembantu (LAN): dialog konfirmasi dan toast harus berada DI ATAS layar penuh pembantu, kalau tidak tombol
'Putuskan' tampak mati (dialognya tersembunyi di balik layar). Jalankan: python tests/lan_layar.py"""
import os, re, unittest
W = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'web')
css = lambda n: open(os.path.join(W, 'css', n), encoding='utf-8').read()
def z(sel_regex, text):
    m = re.search(sel_regex + r'\s*\{[^}]*?z-index:\s*(\d+)', text); return int(m.group(1)) if m else None

class Layar(unittest.TestCase):
    def test_dialog_dan_toast_di_atas_layar_pembantu(self):
        lan, app = css('lan.css'), css('app.css')
        overlay = z(r'\.lan-overlay', lan)
        self.assertEqual(overlay, 5000)
        self.assertLess(z(r'\.scrim', app), overlay)                                  # bawaan: tertutup (itulah bug-nya)
        self.assertGreater(z(r'html\.lan-helper-on \.scrim', lan), overlay)           # perbaikan
        self.assertGreater(z(r'html\.lan-helper-on #toasts', lan), z(r'html\.lan-helper-on \.scrim', lan))
    def test_kelas_penanda_dipasang_dan_dilepas(self):
        js = open(os.path.join(W, 'js', 'lan-screen.js'), encoding='utf-8').read()
        self.assertIn("classList.add('lan-helper-on')", js)
        self.assertIn("classList.remove('lan-helper-on')", js)
    def test_klik_putuskan_berulang_tidak_menumpuk_dialog(self):
        js = open(os.path.join(W, 'js', 'settings-lan.js'), encoding='utf-8').read()
        self.assertIn('if (asking) return;', js)
        self.assertIn('finally { asking = false; }', js)

if __name__ == '__main__': unittest.main(verbosity=2)
