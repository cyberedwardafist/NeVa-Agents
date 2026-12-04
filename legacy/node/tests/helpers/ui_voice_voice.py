import sys
from playwright.sync_api import sync_playwright
url=sys.argv[1]; base=url.split('?')[0]
with sync_playwright() as p:
    b=p.chromium.launch(args=['--use-fake-ui-for-media-stream','--use-fake-device-for-media-stream','--use-file-for-fake-audio-capture=tests/helpers/fake-mic.wav','--autoplay-policy=no-user-gesture-required'])
    ctx=b.new_context(viewport={'width':1100,'height':800},permissions=['microphone','camera'])
    pg=ctx.new_page(); errs=[]
    pg.on('pageerror',lambda e:errs.append('PAGE '+str(e))); pg.on('console',lambda m: errs.append('CON '+m.text) if m.type=='error' else None)
    pg.goto(url); pg.wait_for_timeout(4200)
    pg.screenshot(path='/tmp/v0.png')
    pg.get_by_role('button',name='Voice').click(); pg.wait_for_timeout(800)
    pg.screenshot(path='/tmp/v1.png')
    pg.locator('.vo-mic').click()           # mulai dengar
    states=[]
    for i in range(40):
        pg.wait_for_timeout(500); s=pg.locator('.vo').get_attribute('data-s'); 
        if not states or states[-1]!=s: states.append(s)
        if i==8: pg.screenshot(path='/tmp/v2.png')
    print('STATES',states)
    print('USER:',pg.locator('.vo-user').inner_text(),'| AI:',pg.locator('.vo-ai').inner_text()[:120])
    pg.screenshot(path='/tmp/v3.png')
    pg.get_by_label('Selesai — kembali ke chat').click() if False else pg.locator('.vo-b.end').click(); pg.wait_for_timeout(500)
    print('THREAD:',pg.locator('.msg').all_inner_texts()[:4])
    print('ERR',errs)
