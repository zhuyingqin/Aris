"""Build an offline source package, journal-by-journal audit and original-size thumbnail archive.
Run in the prepared journal-advisor staging directory. Output must be a new directory.
"""
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import argparse, csv, gzip, hashlib, io, json, sqlite3
from PIL import Image, ImageChops, ImageOps
from fetch_covers import catalog, select

SIDE = 20
CELLS = SIDE * SIDE
BUDGET = 12 * 1024 * 1024
LABELS = {'IEEE':'IEEE','thirdiron':'Third Iron', 'LetPub':'LetPub', 'elsevier-serial-cover':'Elsevier',
          'issue-cover':'Journal issue', 'homepage-og':'Journal cover', 'MDPI':'MDPI'}


def save_json(p, obj):
    p.write_text(json.dumps(obj, ensure_ascii=False, indent=2)+'\n',encoding='utf8')


def reject_logos(chosen, bad):
    # Manually identified shared publisher logos and "cover not available" art.
    examples = ['23242426','16643224','03905551','00319007','13468022','10586180',
                '2561326X','15427730','10453873','21683603','00794740']
    def signature(data):
        with Image.open(io.BytesIO(data)) as im:
            return im.convert('RGB').resize((16,22), Image.Resampling.BOX)
    if not Path('raw89.zip').exists():return
    with ZipFile('raw89.zip') as z:
        templates = [signature(z.read(k+'.webp')) for k in examples if k+'.webp' in z.NameToInfo]
    for key,(_,_,_,data) in list(chosen.items()):
        thumb = signature(data)
        if any(max(v[1] for v in ImageChops.difference(thumb,ref).getextrema()) < 16 for ref in templates):
            bad[key]='known-placeholder'
            del chosen[key]


def atlas(block, w, h, q):
    sheet = Image.new('RGB',(SIDE*w,SIDE*h),'white')
    for n,data in enumerate(block):
        with Image.open(io.BytesIO(data)) as im:
            tile=ImageOps.pad(im.convert('RGB'),(w,h),Image.Resampling.LANCZOS,color='white')
            sheet.paste(tile,((n%SIDE)*w,(n//SIDE)*h))
    stream=io.BytesIO()
    sheet.save(stream, 'WEBP', quality=q, method=4)
    return stream.getvalue()


def sheets(chosen, budget):
    images=[rec[-1] for rec in chosen.values()]
    blocks=[images[i:i+CELLS] for i in range(0,len(images),CELLS)]
    for w,h,q in [(48,64,50),(48,64,40),(42,56,37),(36,48,35)]:
        with ThreadPoolExecutor(5) as pool:
            result=list(pool.map(lambda block:atlas(block,w,h,q),blocks))
        size=sum(map(len,result))
        print('atlas', w,h,q,size,'budget',budget,flush=True)
        if size<=budget:return result, [w,h,q]
    raise ValueError('UI asset budget exceeded')


def missing_reason(key, bad, attempts):
    if key in bad:
        return bad[key]
    status = {s for db in attempts.values() for s in db.get(key, '').split(',') if s}
    if status & {'401','403','429','paused'}:return 'access-restricted'
    if status & {'503','502','SSLError','ConnectTimeout','ReadTimeout','ConnectionError','unsafe-or-offline'}:
        return 'unreachable'
    if status & {'too-many-redirects','redirect-skipped','301','302','307','308'}:return 'unresolved-redirect'
    if status & {'shape','invalid','oversize'}:return 'no-usable-image'
    if 'no-cover-tag' in status:return 'no-cover-tag'
    if '404' in status:return 'source-not-found'
    return 'no-verified-cover'


def audit(out, rows, chosen, bad):
    stats=defaultdict(Counter)
    attempts={}
    for name in ('serial','pages','mdpi','redirects','primary'):
        if Path(name+'.sqlite').exists():
            with sqlite3.connect(name+'.sqlite') as db:
                attempts[name]=dict(db.execute('select id,status from results'))
    with (out/'covers.csv').open('w',newline='',encoding='utf-8-sig') as allfile, (out/'missing-covers.csv').open('w',newline='',encoding='utf-8-sig') as gapfile:
        full,gaps=csv.writer(allfile),csv.writer(gapfile)
        for writer in [full,gaps]:writer.writerow(['ISSN','期刊','出版集团','状态','来源','来源地址','采集日期','备用刊号/出版商','公开卷期页','MDPI','站内跳转','主刊号补查'])
        for key,j in rows.items():
            group=j['publisherGroup'];stats[group]['total']+=1
            if key in chosen:
                src,url,day,_=chosen[key];stats[group]['matched']+=1
                status='matched';src=LABELS[src]
            else:
                src=url=day='';status=missing_reason(key,bad,attempts)
            row=[j['issn'],j['title'],group,status,src,url,day]+[attempts.get(n,{}).get(key,'') for n in ('serial','pages','mdpi','redirects','primary')]
            row=["'"+s if s.startswith(('=','+','-','@','\t','\r')) else s for s in row]
            full.writerow(row)
            if key not in chosen:gaps.writerow(row)
    with (out/'publisher-covers.csv').open('w',newline='',encoding='utf-8-sig') as stream:
        wr=csv.writer(stream);wr.writerow(['出版集团','目录','已匹配','未匹配'])
        for group,s in sorted(stats.items(),key=lambda item:-item[1]['total']):
            wr.writerow([group,s['total'],s['matched'],s['total']-s['matched']])
    print('publishers',[(k,dict(stats[k])) for k in ('IEEE','Elsevier','Springer Nature','Wiley','MDPI')],flush=True)


def main(out):
    rows=catalog();chosen,bad=select(rows);reject_logos(chosen,bad)
    chosen={k:chosen[k] for k in rows if k in chosen}
    print('covers',len(chosen),Counter(c[0] for c in chosen.values()),flush=True)
    root=out/'journal-advisor';root.mkdir(parents=True,exist_ok=False)
    audit(out,rows,chosen,bad)
    index={}
    with ZipFile(out/'thumbnails-by-issn.zip','x') as z:
        for n,(key,(src,url,day,data)) in enumerate(chosen.items()):
            index[key]=dict(slot=n,source=LABELS[src],url=url,checked=day)
            z.writestr(key+'.webp',data)
        z.write(out/'covers.csv','covers.csv',compress_type=ZIP_DEFLATED)
    files={}
    for path in Path('draft').rglob('*'):
        if not path.is_file():continue
        name=path.relative_to('draft').as_posix()
        if name.startswith(('__pycache__/','data/covers/','data/cover-index.')) or name.endswith('.pyc'):continue
        files[name]=path.read_bytes()
    doc=files['DATA.md'].decode().split('## 期刊缩略图')[0].rstrip().replace('0.8.8','0.8.9').replace('由 0.8.7 加载','由 0.8.9 加载')
    doc=doc.replace('1. 可直接打开导出的', '1. 本次封面更新包的用法见文末。此前目录数据包中，可直接打开导出的')
    doc+=f'''\n\n## 期刊封面 · 0.8.9\n\n{len(rows):,} 本中，{len(chosen):,} 本有离线封面缩略图，{len(rows)-len(chosen):,} 本未匹配。缩写色块不计为封面。可在“数据覆盖”中点击“期刊封面”列出缺图期刊。详情页显示来源和采集日；图片可能是历史卷期，不表示最新一期。\n\n封面按目录刊号及别名或明确的卷期页封面标记匹配，剔除不符合比例、已识别的占位图与跨刊内容完全相同的图片，目视确认的方形和横版封面除外。自动匹配加抽查，不代表人工逐张核验。来自 IEEE 学会、Third Iron、Elsevier、LetPub、MDPI 及期刊站点，权利归原权利人。本地研究使用，未确认再分发许可。运行时不联网加载图片。\n\n`covers.csv` 包含来源、日期和补查结果；`missing-covers.csv` 中未命中不表示该刊没有封面。空白表示本轮无该来源记录。状态列给出一个主要原因，后续各列为各来源的响应，`image` 仅代表下载候选，`matched` 才计入封面。`thumbnails-by-issn.zip` 是按无连字符 ISSN 命名的独立 WebP 缩略图，不需要安装。插件使用 `data/cover-index.json.gz` 与每张 20×20 格的 WebP 图集。请从插件管理预览并确认更新本地 `journal-advisor` 目录。\n'''
    files['DATA.md']=doc.encode();(out/'README.md').write_bytes(files['DATA.md'])
    files['data/cover-index.json.gz']=gzip.compress(json.dumps(index,ensure_ascii=False,separators=(',',':')).encode(),mtime=0)
    fixed=sum(len(b) for k,b in files.items() if not k.endswith(('.gz','.py','.yml')))
    images,setting=sheets(chosen,BUDGET-fixed-65536)
    for i,b in enumerate(images):files[f'data/covers/{i}.webp']=b
    size=sum(map(len,files.values()));ui=fixed+sum(map(len,images))
    assert size<=32*1024*1024 and ui<=BUDGET and len(files)<=2048
    assert len(files['page/index.html'])<=1024*1024
    manifest={}
    with ZipFile(out/'journal-advisor.zip','x',ZIP_DEFLATED) as archive:
        for key,b in sorted(files.items()):
            f=root/key;f.parent.mkdir(parents=True,exist_ok=True);f.write_bytes(b)
            archive.writestr(key,b);manifest[key]=hashlib.sha256(b).hexdigest()
    save_json(out/'files.json',manifest)
    with (out/'missing-covers.csv').open(encoding='utf-8-sig',newline='') as f:
        reasons=Counter(row['状态'] for row in csv.DictReader(f))
    save_json(out/'cover-coverage.json',dict(total=len(rows),matched=len(chosen),missing=len(rows)-len(chosen),
        sources=Counter(LABELS[c[0]] for c in chosen.values()),missingReasons=reasons,tile=setting,files=len(files),uiBytes=ui,bytes=size,
        zipBytes=(out/'journal-advisor.zip').stat().st_size))
    print('package',len(files),size,'ui',ui,flush=True)


if __name__=='__main__':
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('output',type=Path)
    main(ap.parse_args().output)
