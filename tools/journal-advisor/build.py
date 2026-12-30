"""Build the offline Journal Advisor snapshot. Run in a staging directory, not live plugin data."""
import csv
import gzip
import hashlib
import json
import re
import sys
from collections import Counter
from pathlib import Path
from urllib.parse import urlsplit

import openpyxl
from letpub import timelines

sys.path.insert(0, str(Path('draft').resolve()))
import catalog

MANUSIGHTS = 'https://doi.org/10.5281/zenodo.23966001'
FRONTIER = 'https://doi.org/10.5281/zenodo.25667970'
DATA = 'elsevier-catalog.json'
SPEED = ('firstDecisionDays', 'decisionAfterReviewDays', 'acceptanceDays', 'onlinePublicationDays')


def read(name):
    return json.loads(Path(name).read_bytes())


def issns(values):
    result = []
    for value in values:
        key = catalog.issn_key(value)
        if not key or key in result or not re.fullmatch(r'\d{7}[\dX]', key):
            continue
        if sum((10 if c == 'X' else int(c)) * w for c, w in zip(key, range(8, 0, -1))) % 11 == 0:
            result.append(key)
    return result


def web(url):
    try:
        parts = urlsplit(url or '')
        if parts.scheme in ('http', 'https') and parts.hostname and not parts.username:
            return url
    except ValueError:
        pass
    return None


class Index:
    def __init__(self):
        self.rows = {}
        self.owner = {}
        self.conflicts = []

    def join(self, ids, title, publisher, source, url=None, create=True):
        hits = {self.owner[i] for i in ids if i in self.owner}
        if not ids or len(hits) > 1:
            self.conflicts.append((source, title, ids))
            return None
        if not hits:
            if not create or not title:
                return None
            k = ids[0]
            self.rows[k] = dict(title=title.strip(), issn=k[:4]+'-'+k[4:], issns=[], publisher=publisher,
                                catalogSource=source, url=web(url) or 'https://portal.issn.org/resource/ISSN/'+k[:4]+'-'+k[4:])
        else:
            k = hits.pop()
        row = self.rows[k]
        for i in ids:
            if i not in self.owner:
                self.owner[i] = k
                row['issns'].append(i)
        return row


def official(index):
    base = read(Path('original') / DATA)
    rows = base['journals']
    active = openpyxl.load_workbook('active.xlsx', read_only=True, data_only=True).active
    if {r[2] for r in list(active.values)[1:] if r[0]} != set(rows):
        raise ValueError('Refresh the staged Elsevier catalog before rebuilding')
    # DOAJ lists this title's print and online identifiers together. ScienceDirect
    # has separate rows. Preserve both lookups but only one result in the shortlist.
    paired = rows.pop('29505771')
    assert paired['title'] == rows['20973829']['title']
    rows['20973829']['issns'].append('29505771')
    for k, j in rows.items():
        # An ISSN reassigned to its own listing outranks a historical OpenAlex alias.
        ids = [k] + [i for i in issns(j['issns']) if i not in rows]
        row = index.join(ids, j['title'], 'Elsevier', 'activeList', j['url'])
        row.update({f: v for f, v in j.items() if f not in row and v is not None})
    sheet = openpyxl.load_workbook('ieee.xlsx', read_only=True, data_only=True).worksheets[0]
    base['announced'] = []
    for acronym, name, model, paper, online, _, jif, five, *rest in list(sheet.values)[2:]:
        if not model:
            continue
        title = re.sub(r'\s+NEW for \d{4}', '', name).strip(' †‡§‖')
        if 'Coming in' in name:
            base['announced'].append(dict(title=name, acronym=acronym, issns=issns([paper, online])))
            if not issns([paper, online]):
                continue
            title, launch = name.split('Coming in')
        j = index.join(issns([paper, online]), title, 'IEEE', 'ieee', rest[-1])
        if not j or j['publisher'] != 'IEEE' or 'acronym' in j:
            raise ValueError(f'Conflicting IEEE title: {name}')
        if 'Coming in' in name:
            j['launchWindow'] = launch.strip()
        j.update(acronym=acronym, goldOpenAccess=model.startswith('Full'),
                 openAccess={'Full':'gold', 'Hybrid':'hybrid', 'Subscriber':'subscription'}[model.split()[0]])
        # Footnoted figures refer to predecessor journals. Never silently transfer them.
        if not re.search(r'[†‡§‖]', str(name)+str(jif)+str(rest[-2])):
            for f, value in [('impactFactor', jif), ('fiveYearImpactFactor', five), ('citeScore', rest[-2])]:
                if re.fullmatch(r'\d+(?:\.\d+)?', str(value)):
                    j[f] = float(value)
    return base


def add_openalex(index):
    for group in ('ieee', 'engineering', 'springer', 'wiley', 'taylor', 'more'):
        pages = sorted(Path('.').glob(group+'-???.json'))
        seen = set()
        for file in pages:
            page = read(file)
            for s in page['results']:
                seen.add(s['id'])
                lineage = [v.split('/')[-1] for v in s['host_organization_lineage'] or []]
                ieee = 'P4310319808' in lineage
                pub = s['host_organization_name']
                group_name = next((name for code, name in GROUPS.items() if code in lineage), pub)
                works = sum(w['works_count'] for w in s['counts_by_year'] if 2025 <= w['year'] <= 2026)
                if not ieee and works < 5:
                    continue
                ids = issns([s['issn_l'], *(s['issn'] or [])])
                j = index.join(ids, s['display_name'], pub, 'openalex', web(s['homepage_url']) or s['id'], not ieee)
                if not j or j.get('openalex'):
                    continue
                if j['catalogSource'] == 'openalex':
                    j['publisherGroup'] = group_name
                stats = s['summary_stats'] or {}
                j.update(catalog.classify(s['topics'] or []))
                j.update(openalex=s['id'], worksCount=s['works_count'], hIndex=stats.get('h_index'), apcUsd=s['apc_usd'])
                j.setdefault('goldOpenAccess', bool(s['is_oa'] or s['is_in_doaj']))
                if stats.get('2yr_mean_citedness') is not None:
                    j['meanCitedness2y'] = round(stats['2yr_mean_citedness'], 2)
        if not pages or len(seen) != page['meta']['count']:
            raise ValueError(f'Incomplete OpenAlex pages for {group}: {len(seen)}')


GROUPS = {'P4310319808':'IEEE', 'P4310319798':'ACM', 'P4310319965':'Springer Nature',
          'P4310319900':'Springer Nature', 'P4310320595':'Wiley', 'P4310320547':'Taylor & Francis',
          'P4310310987':'MDPI', 'P4310320006':'ACS', 'P4310320527':'Frontiers', 'P4310320556':'RSC',
          'P4310320261':'APS', 'P4310320257':'AIP', 'P4310315706':'PLOS', 'P4310320083':'IOP Publishing'}


def other_titles(index):
    # Frontier also covers proceedings and working papers. Require independent
    # journal evidence before creating a new title from this source.
    verified = {i for j in read('original/showjcr-2025.json')['tables']['jcr'] for i in j['issns']}
    verified.update(i for j in read('journal-data-2026.11.json') for i in issns(j['issns'].split(';')))
    with open('journals.csv', encoding='utf-8-sig', newline='') as f:
        for r in csv.DictReader(f):
            ids = issns([r['issn_l'], *r['issns'].split()])
            if not verified.intersection(ids) or r['publisher'] in ('IEEE','Elsevier'):
                continue
            url = 'https://openalex.org/'+r['openalex_id']
            j = index.join(ids, r['journal'], r['publisher'], 'frontier', url)
            if j and j['catalogSource'] == 'frontier':
                j.update(openalex=url, goldOpenAccess=r['open_access']=='yes',
                         subfields=[r['field_'+str(i)] for i in (1,2,3) if r['field_'+str(i)]])
                if r['h_index'].isdigit():
                    j['hIndex'] = int(r['h_index'])
    with open('doaj.csv', encoding='utf-8-sig', newline='') as f:
        for r in csv.DictReader(f):
            ids = issns([r['Journal ISSN (print version)'], r['Journal EISSN (online version)']])
            j = index.join(ids, r['Journal title'], r['Publisher'], 'doaj', r['Journal URL'])
            if not j:
                continue
            if not j.get('publisher'):
                j['publisher'] = r['Publisher']
            if j['catalogSource'] == 'doaj':
                j.update(goldOpenAccess=True, subjects=r['Keywords'] or r['Subjects'])
            weeks = r['Average number of weeks between article submission and publication']
            if weeks.isdigit() and int(weeks) > 0 and web(r['URL in DOAJ']):
                j.update(submissionToPublicationWeeks=int(weeks), doajUrl=r['URL in DOAJ'],
                         doajUpdatedAt=r['Last updated Date'][:10])


def timing(index):
    data = Path('journal-data-2026.11.json')
    if hashlib.sha256(data.read_bytes()).hexdigest()+'  '+data.name not in Path('SHA256SUMS.txt').read_text():
        raise ValueError('Manusights checksum mismatch')
    for r in read(data):
        n = r.get('submission_to_acceptance_n', 0)
        if n < 30:
            continue
        ids = issns([r['issn_l'], *r['issns'].split(';')])
        j = index.join(ids, r['title'], r.get('publisher'), 'manusights')
        if not j or j.get('acceptanceSample'):
            continue
        sample = dict(n=n, median=r['submission_to_acceptance_median_days'], p25=r['submission_to_acceptance_p25_days'],
                      p75=r['submission_to_acceptance_p75_days'], method=r['times_method'], start=r['times_period_start'],
                      end=r['times_period_end'], observed=r['times_observed_on'], url=MANUSIGHTS, id=r['journal_id'])
        if not 0 <= sample['p25'] <= sample['median'] <= sample['p75']:
            raise ValueError(sample)
        j['acceptanceSample'] = sample
        if not j.get('publisher') and r.get('publisher'):
            j['publisher'] = r['publisher']
        if j['catalogSource'] != 'activeList':
            j.update(acceptanceDays=sample['median'], updatedAt=sample['observed'],
                     source=f'Manusights 2026.11 · {sample["method"]} 2024–25 median, n={n} · {MANUSIGHTS}')
    for k, days, filename in [('00189456',33.1,'metrics-2026-11.pdf'), ('27687236',28.1,'11-2026-ojim-metrics.pdf')]:
        j = index.rows[k]
        assert j['publisher']=='IEEE'
        j.update(firstDecisionDays=days, updatedAt='2026-11-30',
                 firstDecisionSource='https://ieee-ims.org/files/ieeeims/2026-12/'+filename)
        j['source'] = 'IEEE IMS · regular papers, mean, 2025-12-01 – 2026-11-30 · '+j['firstDecisionSource']
    tmi = index.rows['02780062']
    assert tmi['title'] == 'IEEE Transactions on Medical Imaging'
    tmi.update(firstDecisionDays=35, firstDecisionSource='https://ieeetmi.org/journal-stats/',
               updatedAt='2026-06-17', source='IEEE TMI · prior 12 months, mean · https://ieeetmi.org/journal-stats/')
    iot = index.rows['23274662']
    assert iot['title'] == 'IEEE Internet of Things Journal'
    iot.update(firstDecisionDays=round(6.9 * 7, 1), firstDecisionSource='https://ieee-iotj.org/',
               updatedAt='2026-12-28', source='IEEE IoT-J · submission to first decision, mean 6.9 weeks · https://ieee-iotj.org/')
    for k, (cn, en, url, stage) in read(Path(__file__).with_name('ieee-guidance.json')).items():
        j = index.rows[k]
        assert j['catalogSource'] == 'ieee'
        assert stage in ('review','publication')
        j['publisherGuidance'] = dict(cn=cn, en=en, url=url, stage=stage, checked='2026-12-28')
    for key, evidence in read(Path(__file__).with_name('ieee-reviews.json')).items():
        j = index.rows[key]
        assert j['catalogSource'] == 'ieee' and j['title'] == evidence['title']
        for field in ('communityReview', 'acceptedExamples'):
            if field in evidence:
                j[field] = evidence[field]
    checks = read(Path(__file__).with_name('letpub-audit.json'))
    assert set(checks) == {k for k,j in index.rows.items() if j['catalogSource']=='ieee'}
    for key, check in checks.items():
        j = index.rows[key]
        assert j['title'] == check['title'] and check['issn'].replace('-', '') in j['issns']
        j['letpubAudit'] = check
    for key, timeline in timelines().items():
        assert checks[key]['posts'] == timeline['posts'] and checks[key]['url'] == timeline['url']
        j = index.rows[key]
        assert j['catalogSource'] == 'ieee' and j['issn'].replace('-', '') == key
        j['communityTimeline'] = timeline
    for r in read('catalog-speed-checkpoint.json').values():
        if r.get('status') != 'ok':
            continue
        j = index.rows.get(catalog.issn_key(r['issn']))
        if not j or j['catalogSource'] != 'activeList' or j['title'] != r['title']:
            continue
        values = {k:v for k,v in r['values'].items() if k in SPEED and isinstance(v,(int,float)) and v >= 0}
        if values and r['url'].startswith('https://www.sciencedirect.com/journal/'):
            j.update(values, source=r['url'], updatedAt='2026-12-14', timelineSnapshot=r['url'])


def mdpi(index):
    # The public directory embeds its journal table as Nuxt indexed JSON.
    html = Path('mdpi').read_text(encoding='utf-8')
    data = json.loads(next(body for body in re.findall(r'<script[^>]*>(.*?)</script>', html, re.S)
                           if 'medianSubmissionToFirstDecision' in body))
    for item in data:
        if not isinstance(item, dict) or 'medianSubmissionToFirstDecision' not in item:
            continue
        if data[item['proceedingsJournal']]:
            continue
        name = data[item['name']]
        slug = data[name['system']]
        if not re.fullmatch('[a-zA-Z0-9_-]+', slug):
            raise ValueError(slug)
        url = 'https://www.mdpi.com/journal/'+slug
        row = index.join(issns([data[item['issn']]]), data[name['full']], 'MDPI', 'mdpi', url)
        if not row or row['catalogSource'] in ('ieee','activeList'):
            continue
        row.update(publisher='MDPI', publisherGroup='MDPI', goldOpenAccess=True, url=url)
        first = data[item['medianSubmissionToFirstDecision']]
        publication = data[item['medianAcceptanceToPublication']]
        # Zero is a placeholder on new titles. Publication is not necessarily online publication.
        if first and first > 0:
            row.update(firstDecisionDays=first, firstDecisionSource=url, updatedAt='2026-12-28',
                       source='MDPI · submission to first decision, median · '+url)
        if publication and publication > 0:
            row.update(acceptanceToPublicationDays=publication, publicationSource=url)


def missing_imprints(index):
    for path in sorted(Path('.').glob('fill-???.json')):
        for r in read(path)['results']:
            j = index.join(issns(r['issn']), r['display_name'], None, 'openalex', create=False)
            if not j or j.get('openalex', r['id']) != r['id']:
                continue
            j.update(openalex=r['id'], **catalog.classify(r.get('topics') or []))
            if not j.get('publisher') and r.get('host_organization_name'):
                j.update(publisher=r['host_organization_name'], publisherSource=r['id'])
    for path in sorted(Path('crossref').glob('*.json')):
        r = read(path)
        j = index.rows.get(path.stem.replace('-', ''))
        if j and not j.get('publisher') and r.get('publisher') and path.stem in r['ISSN']:
            j.update(publisher=r['publisher'], publisherSource='https://api.crossref.org/journals/'+path.stem)


def main():
    index = Index()
    base = official(index)
    add_openalex(index)
    other_titles(index)
    timing(index)
    missing_imprints(index)
    mdpi(index)
    rows = index.rows
    for j in rows.values():
        sample = j.get('acceptanceSample')
        if sample and not j.get('timelineSnapshot') and not j.get('acceptanceDays'):
            j.update(acceptanceDays=sample['median'], updatedAt=sample['observed'],
                     source=f'Manusights 2026.11 · {sample["method"]} 2024–25 median, n={sample["n"]} · {MANUSIGHTS}')
        if j['catalogSource'] in ('doaj','manusights') and j.get('publisher') in ('IEEE','Elsevier'):
            j['publisherGroup'] = j['publisher'] + ' (' + j['catalogSource'].upper() + ')'
        if not j.get('publisherGroup'):
            j['publisherGroup'] = j['publisher']
    assert len(index.owner) == sum(len(j['issns']) for j in rows.values())
    assert all(k in j['issns'] and j['title'].strip() for k,j in rows.items())
    base['sources'].update(mdpi='https://www.mdpi.com/about/journals', ieee=Path('ieee.url').read_text().strip(), doaj='https://doaj.org/csv',
                           manusights=MANUSIGHTS, frontier=FRONTIER)
    base['sources'].update(letpub='https://www.letpub.com.cn/index.php?page=journalapp',
                           crushsci='https://github.com/wangshunqi2020-commits/CrushSCI-Journal-Review-Time')
    base.update(journals=rows, syncedAt=catalog.now_iso(), edition='2026-12.3',
                counts=dict(journals=len(rows), withFields=sum(bool(j.get('fields')) for j in rows.values())))
    raw = json.dumps(base, ensure_ascii=False, separators=(',', ':'),allow_nan=False).encode()
    Path('stage', DATA).write_bytes(raw)
    Path('draft/data/catalog.json.gz').write_bytes(gzip.compress(raw, compresslevel=6, mtime=0))
    Path('conflicts.json').write_text(json.dumps(index.conflicts,ensure_ascii=False,indent=2),encoding='utf8')
    print(base['counts'], Counter(j['catalogSource'] for j in rows.values()), 'conflicts',len(index.conflicts))
    print(Counter(j.get('publisherGroup') for j in rows.values()).most_common(20))


if __name__ == '__main__':
    main()
