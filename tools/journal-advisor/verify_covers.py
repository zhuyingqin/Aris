"""Offline audit of issued package and bridge-rendered cover tiles. Run next to stage/."""
import base64
import csv
from collections import Counter
import hashlib
import io
import json
from pathlib import Path
from zipfile import ZipFile
from PIL import Image, ImageChops, ImageStat, ImageOps
from verify_ui import root, server, TOOLS, sync_playwright

out=root.parent


def audit():
    manifest=json.loads((out/'files.json').read_bytes())
    info=json.loads((out/'cover-coverage.json').read_bytes())
    assert len(manifest)<=2048 and not any('__pycache__' in k for k in manifest)
    with ZipFile(out/'journal-advisor.zip') as package:
        assert set(package.namelist())==set(manifest) and package.testzip() is None
        assert sum(e.file_size for e in package.infolist())<=32*1024*1024
        assert sum(e.file_size for e in package.infolist() if not e.filename.endswith(('.gz','.py','.yml')))<=12*1024*1024
        for name,h in manifest.items():
            assert hashlib.sha256((root/name).read_bytes()).hexdigest()==h==hashlib.sha256(package.read(name)).hexdigest()
    index=server.COVER_INDEX
    assert sorted(v['slot'] for v in index.values())==list(range(info['matched']))
    rows={j['issn'].replace('-',''):j for j in server.journals() if j['inCatalog']}
    assert len(rows)==info['total'] and set(index)<=set(rows)
    assert server.coverage(rows.values())['counts']['cover']==len(index)
    assert server.tool_search({'activeOnly':True,'missingField':'cover','limit':1})['total']==len(rows)-len(index)
    with (out/'missing-covers.csv').open(encoding='utf-8-sig',newline='') as f:
        assert {r['ISSN'].replace('-','') for r in csv.DictReader(f)}==rows.keys()-index.keys()
    assert all(server.cover_for(j)==index.get(k) for k,j in rows.items())
    assert server.cover_for({'issn':'2162-237x'})==index['2162237X']
    assert server.SERVER_VERSION==json.loads((root/'package.json').read_bytes())['version']
    w,h,_=info['tile'];sheet_id=-1;max_err=0
    with ZipFile(out/'thumbnails-by-issn.zip') as z:
        assert set(z.namelist())=={k+'.webp' for k in index}|{'covers.csv'} and z.testzip() is None
        for key,rec in index.items():
            slot=rec['slot'];n,pos=divmod(slot,400)
            if n!=sheet_id:
                sheet=Image.open(root/f'data/covers/{n}.webp').convert('RGB');sheet_id=n
                assert sheet.size==(w*20,h*20)
            x=pos%20*w;y=pos//20*h
            tile=sheet.crop((x,y,x+w,y+h))
            orig=ImageOps.pad(Image.open(io.BytesIO(z.read(key+'.webp'))).convert('RGB'),(w,h),Image.Resampling.LANCZOS,color='white')
            diff=ImageStat.Stat(ImageChops.difference(tile,orig)).mean
            max_err=max(max_err,sum(diff)/3)
            assert sum(diff)/3<34,(key,diff)
    print('PASS: all files, ISSNs, coverage, missing list, every atlas crop vs individual WebP',len(index),round(max_err,2),flush=True)


def test_ui(browser):
    page=browser.new_page(offline=True,viewport={'width':1600,'height':940})
    errors=[];page.on('pageerror',lambda e:errors.append(str(e)))
    page.expose_function('localQuery',lambda n,a:{'structured':TOOLS[n](a)})
    # Supply data: assets, as the sandboxed plugin frame does. No access to local file URLs.
    assets={'../data/covers/'+p.name:'data:image/webp;base64,'+base64.b64encode(p.read_bytes()).decode('ascii') for p in (root/'data/covers').glob('*.webp')}
    page.evaluate('''files=>{window.somniq={ready:async()=>({locale:'cn'}),set:async()=>{},tool:window.localQuery,
        asset:path=>{if(!files[path] || window.failAsset)throw Error('No such asset');return files[path]}}}''',assets)
    page.set_content((root/'page/index.html').read_text(encoding='utf8'))
    page.wait_for_selector('.jtitle');page.wait_for_selector('#scroll[aria-busy=false]')
    page.select_option('#publisherFilter','Elsevier');page.wait_for_selector('#scroll[aria-busy=false]')
    page.wait_for_selector('.cover-list[data-loaded=true]');page.screenshot(path=out/'cover-table.png')
    page.select_option('#publisherFilter','IEEE');page.wait_for_selector('#scroll[aria-busy=false]')
    page.click('#vCard');page.wait_for_selector('.cover-card[data-loaded=true]');page.screenshot(path=out/'cover-card.png')
    page.fill('#q','TNNLS');page.wait_for_selector('.jtitle:has-text("Neural Networks and Learning")')
    page.wait_for_selector('.cover-card[data-loaded=true]');page.click('.jtitle');page.wait_for_selector('.cover-detail[data-loaded=true]')
    assert '75' in page.inner_text('#detail')
    assert page.evaluate('''()=>{let a=document.querySelector('.cover-card'),b=document.querySelector('.cover-detail');return a.toDataURL()===b.toDataURL() && a.width>30}''')
    page.screenshot(path=out/'cover-detail.png');page.keyboard.press('Escape')
    page.click('#audit');page.locator('dialog .gaprow',has_text='期刊封面').click();page.wait_for_selector('#scroll[aria-busy=false]')
    page.wait_for_selector('#results .cover-generated');assert page.locator('#results canvas').count()==0
    page.evaluate('''()=>{window.failAsset=true;const box=coverElement({title:'Offline test',coverSlot:999999},'cover-card');box.id='missing-test';document.body.append(box)}''')
    page.wait_for_selector('body > .cover-generated');assert page.locator('#missing-test').count()==0
    assert not errors,errors
    page.close();print('PASS: offline bridge, table, cards, detail, gap filter')


if __name__=='__main__':
    audit()
    with sync_playwright() as pw:
        browser=pw.chromium.launch(channel='msedge');test_ui(browser);browser.close()
