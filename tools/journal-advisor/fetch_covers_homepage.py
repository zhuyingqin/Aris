"""Collect explicit journal / issue cover images from listed public DOAJ journal sites.
Never use an arbitrary social preview, logo, paper figure, or third-party redirect.
"""
import csv
import sqlite3
import sys
import ipaddress
import socket
import re
from functools import lru_cache
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlsplit, urljoin, urlunsplit
from fetch_covers import get, download, run, blocked


@lru_cache(maxsize=25000)
def public(host):
    if not re.fullmatch(r'[a-z0-9.-]+\.[a-z]{2,}',host or ''):
        return False
    try:
        addresses = socket.getaddrinfo(host,443,type=socket.SOCK_STREAM)
        return bool(addresses) and all(ipaddress.ip_address(a[4][0]).is_global for a in addresses)
    except (OSError,ValueError,UnicodeError):
        return False


def safe_url(url, host=None):
    try:
        u=urlsplit(url)
        if (u.scheme not in ('https','http') or u.username or u.password or u.port not in (None,443,80)
                or not u.hostname or (host and u.hostname!=host) or '\\' in url or not public(u.hostname)):
            return None
        return urlunsplit(('https',u.hostname,u.path,u.query,''))
    except (ValueError,UnicodeError):
        return None


class Covers(HTMLParser):
    def __init__(self,base):
        super().__init__()
        self.base=base
        self.urls=[]

    def handle_starttag(self, tag, attrs):
        if tag!='img':return
        a=dict(attrs)
        src=a.get('data-src') or a.get('src') or ''
        label=' '.join((src,a.get('alt') or '',a.get('class') or ''))
        if re.search(r'logo|favicon|avatar|banner|header|default|placeholder|article_deploy|/articles/',src,re.I):return
        if not re.search(r'cover[_-]?(?:issue|journal)|(?:issue|journal)[ _-]?cover|/covers?/|(?:^|/)cover[_.-]|portada|couverture|kapak|capa[_./-]|封面|обложка',label,re.I):return
        try:
            url=safe_url(urljoin(self.base,src),urlsplit(self.base).hostname)
        except ValueError:return
        if url and url not in self.urls:self.urls.append(url)


def pages():
    urls={}
    with Path('doaj.csv').open(encoding='utf-8-sig',newline='') as f:
        for r in csv.DictReader(f):
            for field in ('Journal ISSN (print version)','Journal EISSN (online version)'):
                k=r[field].replace('-','').upper()
                if k and r['Journal URL']:urls[k]=r['Journal URL']
    return urls


def page(job):
    k,j=job
    raw=redirects.get(k) or next((urls[a] for a in j['issns'] if a in urls),j.get('homepage') or j.get('url',''))
    url=safe_url(raw)
    if not url:return 'page','','unsafe-or-offline',None
    host=urlsplit(url).hostname
    for _ in range(3):
        status,b=get(url,html=True)
        if status=='ok':break
        if status not in ('301','302','303','307','308') or not b:
            return 'page',url,status,None
        try:
            dest=safe_url(urljoin(url,b.decode('utf8')),host)
        except (UnicodeError,ValueError):dest=None
        if not dest or dest==url or re.search(r'(?:login|sign[-_]?in|auth|logout|captcha)',dest,re.I):
            return 'page',url,'redirect-skipped',None
        url=dest
    else:return 'page',url,'too-many-redirects',None
    p=Covers(url)
    try:
        p.feed(b.decode('utf-8','replace'))
    except (ValueError,AssertionError,UnicodeError):return 'page',url,'invalid-html',None
    for candidate in p.urls[:1]:
        status,image=download(candidate)
        return 'issue-cover',candidate,status,image
    return 'page',url,'no-cover-tag',None


redirects={}
if __name__=='__main__':
    urls=pages()
    if '--redirects' in sys.argv:
        sys.argv.remove('--redirects')
        with sqlite3.connect('file:pages.sqlite?mode=ro',uri=True) as db:
            for key,url,status in db.execute('SELECT id,url,status FROM results'):
                if status in ('401','403','429','503'):
                    blocked.add(urlsplit(url).hostname)
                elif status in ('301','302','303','307','308'):
                    redirects[key]=url
        run('redirects',page,lambda k,j:k in redirects,12)
        sys.exit(0)
    def eligible(k,j):
        return any(a in urls for a in j['issns']) or '/index.php/' in (j.get('homepage') or j.get('url',''))
    run('pages',page,eligible,16)
