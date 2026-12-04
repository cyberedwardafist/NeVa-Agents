import sys, re, time, json
from playwright.sync_api import sync_playwright
url, hfbase, out = sys.argv[1], sys.argv[2], sys.argv[3]
errors = []
with sync_playwright() as p:
    b = p.chromium.launch()
    ctx = b.new_context(viewport={'width': 1360, 'height': 860}, device_scale_factor=1)
    pg = ctx.new_page()
    pg.on('console', lambda m: errors.append(f'console.{m.type}: {m.text}') if m.type in ('error',) else None)
    pg.on('pageerror', lambda e: errors.append(f'pageerror: {e}'))
    pg.goto(url)
    time.sleep(0.9); pg.screenshot(path=f'{out}/01-splash-early.png')
    time.sleep(1.5); pg.screenshot(path=f'{out}/02-splash-late.png')
    pg.wait_for_selector('#app:not([hidden])', timeout=8000)
    time.sleep(1.0)
    pg.screenshot(path=f'{out}/03-dashboard-nomodel.png')
    pg.evaluate("location.hash='#/baru'"); time.sleep(0.6)
    pg.screenshot(path=f'{out}/03-home-nomodel.png')
    # kirim pesan tanpa model -> dialog + perintah tertunda
    pg.fill('.composer textarea', 'halo, jelaskan apa itu NeVa dalam dua kalimat')
    pg.keyboard.press('Enter')
    pg.wait_for_selector('.modal', timeout=5000)
    hf = f'{hfbase}/huihui-ai/Qwen-Demo-GGUF/resolve/main/Qwen3.6-35B-A3B-Q4_K.gguf'
    pg.fill('.modal input.inp', hf)
    pg.keyboard.press('Enter')
    pg.wait_for_selector('.variant', timeout=8000)
    time.sleep(0.3); pg.screenshot(path=f'{out}/04-dialog-inspect.png')
    pg.click('text=Pasang model')
    pg.wait_for_selector('.job', timeout=8000)
    time.sleep(2.5); pg.screenshot(path=f'{out}/05-download.png')
    pg.wait_for_selector('.job .tag.ok', timeout=60000)
    time.sleep(0.8); pg.screenshot(path=f'{out}/06-ready.png')
    # buka chat: perintah tertunda sudah jalan sendiri
    pg.click('.sb-actions .nav:has-text("Model")') if False else None
    pg.click('.chat-item >> nth=0')
    pg.wait_for_selector('.msg.ai .md', timeout=15000)
    time.sleep(1.5); pg.screenshot(path=f'{out}/07-chat-auto.png')
    txt = pg.inner_text('.msg.ai')
    # chat baru + tool dengan izin
    pg.click('text=Percakapan baru')
    time.sleep(0.4)
    pg.fill('.composer textarea', 'tolong buat file catatan')
    pg.keyboard.press('Enter')
    pg.wait_for_selector('.approve', timeout=15000)
    time.sleep(0.3); pg.screenshot(path=f'{out}/08-approval.png')
    pg.click('.approve >> text=Izinkan')
    pg.locator('.msg.ai').nth(1).locator('.acts').wait_for(timeout=15000)
    time.sleep(0.8)
    pg.click('.tool >> nth=0 >> summary')
    time.sleep(0.3); pg.screenshot(path=f'{out}/09-tool-done.png')
    # tugas
    pg.click('text=Percakapan baru'); time.sleep(0.3)
    pg.fill('.composer textarea', 'buat tugas'); pg.keyboard.press('Enter')
    pg.wait_for_selector('.tasks', timeout=15000); time.sleep(1.2)
    pg.screenshot(path=f'{out}/10-tasks.png')
    for name, h in [('model', '#/model'), ('ekstensi', '#/ekstensi/skill'), ('pengaturan', '#/pengaturan/umum'), ('tampilan', '#/pengaturan/tampilan')]:
        pg.evaluate(f"location.hash='{h}'"); time.sleep(0.9); pg.screenshot(path=f'{out}/11-{name}.png')
    # model picker + tema gelap
    pg.evaluate("location.hash='#/baru'"); time.sleep(0.6)
    pg.click('.composer .pill >> nth=2'); time.sleep(0.3); pg.screenshot(path=f'{out}/12-picker.png')
    pg.keyboard.press('Escape'); pg.mouse.click(700, 300)
    pg.evaluate("document.documentElement.dataset.theme='dark'"); pg.evaluate("location.hash='#/model'"); time.sleep(0.8)
    pg.screenshot(path=f'{out}/13-dark-model.png')
    pg.set_viewport_size({'width': 420, 'height': 820}); pg.evaluate("location.hash='#/'"); time.sleep(0.6)
    pg.screenshot(path=f'{out}/14-mobile.png')
    b.close()
print('AUTO_REPLY:', txt[:200].replace('\n', ' '))
print('ERRORS:', json.dumps(errors, ensure_ascii=False, indent=1))
