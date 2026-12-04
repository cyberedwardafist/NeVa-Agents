import sys, json
from playwright.sync_api import sync_playwright
url=sys.argv[1]; base=url.split('?')[0]
with sync_playwright() as p:
    b=p.chromium.launch(args=['--use-fake-ui-for-media-stream','--use-fake-device-for-media-stream','--use-file-for-fake-audio-capture=tests/helpers/fake-mic.wav','--autoplay-policy=no-user-gesture-required'])
    ctx=b.new_context(viewport={'width':1100,'height':800},permissions=['microphone','camera'])
    pg=ctx.new_page(); errs=[]
    pg.on('pageerror',lambda e:errs.append('PAGE '+str(e))); pg.on('console',lambda m: errs.append('CON '+m.text) if m.type=='error' else None)
    pg.goto(url); pg.wait_for_timeout(4200)
    # ---- LIVE
    pg.get_by_role('button',name='Live').click(); pg.wait_for_timeout(1500)
    pg.screenshot(path='/tmp/l1.png')
    pg.locator('.vo-mic').click()
    for i in range(30):
        pg.wait_for_timeout(500)
    pg.screenshot(path='/tmp/l2.png')
    cid=pg.evaluate("location.hash.split('/')[2]")
    chat=pg.evaluate("async (id)=>await (await fetch('/api/chats/'+id)).json()",cid)
    u=[m for m in chat['messages'] if m['role']=='user']
    print('LIVE user msgs',len(u),'with images',[len(m.get('images',[])) for m in u])
    pg.locator('.vo-b.end').click(); pg.wait_for_timeout(600)
    print('thumb in chat:',pg.locator('.msg.user img.shot').count())
    # ---- STANDBY (kata panggil)
    pg.get_by_role('button',name='Standby').click(); pg.wait_for_timeout(1000)
    pg.screenshot(path='/tmp/s1.png')
    n0=pg.locator('.msg.user').count()
    for i in range(24):
        pg.wait_for_timeout(500)
        if pg.locator('.msg.user').count()>n0: break
    print('STANDBY new user msgs:',pg.locator('.msg.user').count()-n0)
    pg.wait_for_timeout(1500); pg.screenshot(path='/tmp/s2.png')
    print('island sub:',pg.locator('.sbi').get_attribute('data-sub'),'| cap:',pg.locator('.sbi-cap').inner_text()[:80])
    pg.keyboard.press('Escape'); pg.locator('.sbi').click(position={'x':20,'y':20}); pg.wait_for_timeout(600)
    pg.screenshot(path='/tmp/s3.png')
    print('ERR',errs)
