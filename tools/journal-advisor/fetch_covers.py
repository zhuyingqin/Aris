"""Offline candidate cache and resumable ISSN lookup. Run from a staging directory with draft/.
Never write unreviewed responses into an installed plugin. Use pack_covers after fetching.
"""
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor, as_completed
from datetime import date
from pathlib import Path
from threading import Lock, local
from urllib.parse import urlsplit
from zipfile import ZipFile
import argparse, gzip, hashlib, io, json, re, sqlite3, time
import requests
from PIL import Image, ImageOps, ImageStat

# Manually compared with title + ISSN in the initial Third Iron snapshot.
# Keep only these specific square/landscape covers, not the many square journal logos.
REVIEWED_ASPECTS = set('''24682330 22107622 22113797 15358593 14601176 23795077
22006133 01918575 03915107 01696726 13842935 1059986X 13807412 13861972 18768814
20534701 26330040 10726349 18077692'''.split())

UA = 'SomniQ-JournalAdvisor/0.8.9 (journal cover curation)'
state = local()
blocked = set()
gate = Lock()
next_request = defaultdict(float)


def get(url, html=False):
    host = urlsplit(url).hostname
    if not hasattr(state, 'session'):
        state.session = requests.Session()
    with gate:
        if host in blocked:
            return 'paused', b''
        start = max(time.monotonic(), next_request[host])
        next_request[host] = start + (0.08 if host == 'assets.thirdiron.com' else 0.6)
    time.sleep(max(0, start-time.monotonic()))
    if host in blocked:
        return 'paused', b''
    accept = 'text/html' if html else 'image/gif,image/jpeg,image/png,image/webp,image/*'
    try:
        state.session.cookies.clear()
        with state.session.get(url, stream=True, timeout=(4, 9), allow_redirects=False,
                               headers={'User-Agent': UA, 'Accept': accept}) as res:
            if res.status_code in (401, 403, 429, 503):
                with gate:
                    blocked.add(host)
            if html and res.is_redirect:
                return str(res.status_code), res.headers['Location'].encode('utf8')
            if res.status_code != 200:
                return str(res.status_code), b''
            buf = bytearray()
            for chunk in res.iter_content(65536):
                buf.extend(chunk)
                if len(buf) > 2_500_000:
                    return 'oversize', b''
            return 'ok', bytes(buf)
    except requests.RequestException as e:
        return type(e).__name__, b''


def thumbnail(raw):
    with Image.open(io.BytesIO(raw), formats=('JPEG','PNG','WEBP','GIF')) as im:
        w,h = im.size
        if not (w*h <= 12000000 and min(w,h)>=50 and .49 <= w/h <= .93):
            return None
        im = ImageOps.exif_transpose(im).convert('RGBA')
        im.thumbnail((180,260),Image.Resampling.LANCZOS)
        back = Image.new('RGB',im.size,'white')
        back.paste(im,mask=im.getchannel('A'))
        buf = io.BytesIO()
        back.save(buf, 'WEBP', quality=80)
        return buf.getvalue()


def download(url):
    status,raw = get(url)
    if status != 'ok':
        return status, None
    try:
        image = thumbnail(raw)
        return ('image',image) if image else ('shape',None)
    except (OSError,ValueError,Image.DecompressionBombError):
        return 'invalid',None


def catalog():
    return json.loads(gzip.decompress(Path('draft/data/catalog.json.gz').read_bytes()))['journals']


def candidates():
    # The original LetPub mapping has alternate ISSNs and some lowercase check digits.
    if Path('soc-urls.json').exists():
        urls=json.loads(Path('soc-urls.json').read_bytes())
        # Confirmed visually against the actual cover title, not spotlight graphics.
        for k in ('25763180','26928388','2694085X'):
            if k in urls:
                yield k,'IEEE',urls[k],'2026-12-28',Path('soc-'+k+'.webp').read_bytes()
    letpub=Path('draft/data/cover-index.json')
    if letpub.exists():
        for key,r in json.loads(letpub.read_bytes()).items():
            if 'coverId' not in r:continue
            path=Path('draft/data/covers')/Path(r['path']).name
            yield key.upper(), 'LetPub',r['source'],r['checked'],path.read_bytes()
    if Path('raw89.zip').exists():
        with ZipFile('raw89.zip') as z:
            for key,r in json.loads(z.read('cover-index.json')).items():
                if 'coverSource' in r:
                    yield key.upper(),r['coverSource'],r['coverUrl'],r['coverChecked'],z.read(key+'.webp')
    for file in ('serial.sqlite','pages.sqlite','mdpi.sqlite','redirects.sqlite','primary.sqlite'):
        if Path(file).exists():
            with sqlite3.connect(file) as db:
                yield from db.execute('SELECT id,source,url,checked,image FROM results WHERE image IS NOT NULL ORDER BY id')


def select(rows):
    owners={k.upper():k for k in rows}
    aliases={a.upper():k for k,j in rows.items() for a in j['issns']}
    owners={**aliases,**owners}
    chosen={}; bad={}; seen=defaultdict(set); pool=[]
    for key,src,url,day,data in candidates():
        k=owners.get(key)
        if not k:continue
        sig=hashlib.sha256(data).digest()
        seen[sig].add(k)
        pool.append((k,src,url,day,data,sig))
    for k,src,url,day,data,sig in pool:
        if k in chosen:continue
        if 'vicino-oriente-journal.it/public/journals/1/cover_issue_49_it_IT.jpg' in url:
            bad[k]='forthcoming-not-cover';continue
        if len(seen[sig])>1:
            bad[k]='shared-image';continue
        if src=='homepage-og' and not re.search(r'cover|portada|capa[_./-]|kapak|couverture',urlsplit(url).path,re.I):
            bad[k]='unverified-preview';continue
        try:
            with Image.open(io.BytesIO(data)) as im:
                w,h=im.size
                reviewed = src == 'thirdiron' and k in REVIEWED_ASPECTS
                if min(w,h)<45 or not (reviewed or .49<=w/h<=.93):
                    bad[k]='not-portrait';continue
                im.load()
                if ImageStat.Stat(im.convert('L')).stddev[0] < 1.0:
                    bad[k]='blank-image';continue
        except (OSError,ValueError):
            bad[k]='invalid-image';continue
        chosen[k]=(src,url,day,data)
    return chosen,bad


def primary(job):
    key,j=job
    if not re.fullmatch(r'[0-9]{7}[0-9X]',key):return 'thirdiron','','invalid-issn',None
    url=f'https://assets.thirdiron.com/images/covers/{key[:4]}-{key[4:]}.png'
    status,image=download(url)
    return 'thirdiron',url,status,image


def serial(job):
    k,j=job
    attempts=[]
    for a in dict.fromkeys(j['issns']):
        if not re.fullmatch('[0-9]{7}[0-9X]',a):continue
        urls=[]
        if a!=k:
            urls.append(('thirdiron',f'https://assets.thirdiron.com/images/covers/{a[:4]}-{a[4:]}.png'))
        if j['publisherGroup']=='Elsevier':
            urls.append(('elsevier-serial-cover','https://api.elsevier.com/content/serial/title/issn/'+a))
        for src,url in urls:
            status,image=download(url)
            attempts.append(status)
            if image:return src,url,status,image
    return 'serial','',','.join(attempts) or 'no-alias',None


def run(name, worker, eligible, workers):
    args=argparse.ArgumentParser(description=__doc__)
    args.add_argument('--download',action='store_true',required=True)
    args.add_argument('--limit',type=int)
    opt=args.parse_args()
    rows=catalog(); chosen,_=select(rows)
    db=sqlite3.connect(name+'.sqlite')
    db.execute('CREATE TABLE IF NOT EXISTS results(id TEXT PRIMARY KEY, source TEXT,url TEXT,checked TEXT,status TEXT,image BLOB)')
    done={r[0] for r in db.execute('SELECT id FROM results')}
    jobs=[(k,j) for k,j in rows.items() if k not in chosen and k not in done and eligible(k,j)][:opt.limit]
    print('usable',len(chosen),'jobs',len(jobs),flush=True)
    counts=Counter()
    with ThreadPoolExecutor(workers) as pool:
        pending={pool.submit(worker,job):job[0] for job in jobs}
        for n,future in enumerate(as_completed(pending),1):
            k=pending[future]
            src,url,status,image=future.result()
            counts[status]+=1
            db.execute('INSERT OR REPLACE INTO results VALUES(?,?,?,?,?,?)',(k,src,url,str(date.today()),status,image))
            if n%100==0:db.commit()
            if n%1000==0:print(n,counts.most_common(5),flush=True)
    db.commit();db.close();print('finished',counts.most_common(15),flush=True)


if __name__=='__main__':
    import sys
    if '--primary' in sys.argv:
        sys.argv.remove('--primary')
        run('primary',primary,lambda k,j:True,8)
    else:
        run('serial',serial,lambda k,j:len(j['issns'])>1 or j['publisherGroup']=='Elsevier',8)
