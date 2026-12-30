"""Match MDPI's linked journal issues by ISSN and download the small issue cover."""
import re
from fetch_covers import get,download,run


def site(j):
    for url in (j.get('url'),j.get('homepage')):
        match=re.fullmatch(r'https?://(?:www\.)?mdpi\.com/journal/([a-zA-Z0-9_-]+)/?',url or '')
        if match:return match[1]


def issue(job):
    key,j=job
    slug=site(j)
    url='https://www.mdpi.com/journal/'+slug
    status,raw=get(url,html=True)
    if status!='ok':return 'MDPI',url,status,None
    issues=re.findall(r'href="/(\d{4}-\d{3}[\dX])/(\d+)/(\d+)"',raw.decode('utf8','ignore'))
    status='no-matching-issue'
    for issn,vol,num in reversed(issues[:2]):
        if issn.replace('-','') not in j['issns']:continue
        url=f'https://mdpi-res.com/data/covers/{slug}/cover-{slug}-v{vol}-i{num}.png'
        status,image=download(url)
        if image:return 'MDPI',url,status,image
        if status!='404':break
    return 'MDPI',url,status,None


if __name__=='__main__':
    run('mdpi',issue,lambda k,j:bool(site(j)),4)
