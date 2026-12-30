"""Optional public input download for the 2026-12 builder. Never uploads local records."""
import argparse
import json
from pathlib import Path
import time
from urllib.parse import urlencode
from urllib.request import Request, urlopen

IEEE = 'https://open.ieee.org/wp-content/uploads/IEEE-Title-List-December-2026.xlsx'
ZENODO = 'https://zenodo.org/api/records/{}/files/{}/content'
FILES = {
    'ieee.xlsx': IEEE,
    'active.xlsx': 'https://www.elsevier.com/__data/promis_misc/sd-content/journals/jnlactive.xlsx',
    'mdpi': 'https://www.mdpi.com/about/journals',
    'doaj.csv': 'https://doaj.org/csv',
    'journal-data-2026.11.json': ZENODO.format(23966001, 'journal-data-2026.11.json'),
    'SHA256SUMS.txt': ZENODO.format(23966001, 'SHA256SUMS.txt'),
    'journals.csv': ZENODO.format(25667970, 'journals.csv'),
}
# OpenAlex publisher IDs, not ordinal positions in its changing publisher ranking.
GROUPS = {
    'ieee': 'P4310319808|P4310319798',
    'engineering': ('P4310320006|P4310320083|P4310320257|P4310320556|P4310320261|P4310315543|'
                    'P4310315679|P4310321320|P4310315709|P4310315747|P4310315706|P4310320527|P4310310987'),
    'springer': 'P4310319965|P4310319900|P4310319908|P4310320256|P4310319972|P4310319703',
    'wiley': 'P4310320595|P4310320259',
    'taylor': 'P4310320547|P4310319847',
    'more': ('P4310311648|P4310320017|P4310311721|P4310313990|P4310319945|P4310319811|'
             'P4310319815|P4310315823|P4310320262|P4310320263|P4310318547'),
}
SELECT = ('id,display_name,issn,issn_l,host_organization,host_organization_name,host_organization_lineage,'
          'summary_stats,topics,apc_usd,is_oa,is_in_doaj,works_count,homepage_url,counts_by_year')


def fetch(name, url):
    path = Path(name)
    if not path.exists():
        print('GET', url, flush=True)
        req = Request(url, headers={'User-Agent':'SomniQ-JournalCatalog/1.0 (metadata curation)'})
        with urlopen(req, timeout=60) as response:
            raw = response.read()
        if not raw or b'<html' in raw[:4096].lower() and name != 'mdpi':
            raise ValueError('Unexpected response: '+name)
        if name.endswith('.json'):
            json.loads(raw)
        path.write_bytes(raw)
        time.sleep(1)
    return path


def collect():
    for name, url in FILES.items():
        fetch(name, url)
    Path('ieee.url').write_text(IEEE, encoding='utf8')
    for group, ids in GROUPS.items():
        for page in range(1, 51):
            params = urlencode({'filter':f'host_organization_lineage:{ids},type:journal', 'per_page':200,
                                'page':page, 'sort':'works_count:desc', 'select':SELECT})
            file = fetch(f'{group}-{page:03}.json', 'https://api.openalex.org/sources?'+params)
            if page * 200 >= json.loads(file.read_bytes())['meta']['count']:
                break


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--download', action='store_true', required=True,
                        help='Read public publisher directories, Zenodo data, DOAJ and OpenAlex into the current directory.')
    parser.parse_args()
    collect()
