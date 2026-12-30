"""Offline verification. Run in prepared staging folder, with Python -B (no bytecode)."""
from datetime import date
from statistics import median
import gzip
import json
import os
import sys
import unittest
from pathlib import Path

STAGE = Path('stage').resolve()
ROOT = Path(os.environ.get('JOURNAL_TEST_PACKAGE', 'draft')).resolve()
sys.path.insert(0, str(ROOT))
os.environ['SOMNIQ_PLUGIN_ROOT'] = str(ROOT)
os.environ['SOMNIQ_PLUGIN_DATA'] = str(STAGE)
import server
import catalog


class CatalogTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rows = [j for j in server.journals() if j['inCatalog']]
        cls.by_id = {i: j for j in cls.rows for i in j['issns']}

    def test_letpub_day_units(self):
        reports = [j for j in self.rows if j.get('communityReview')]
        self.assertEqual(len(reports), 97)
        for j in reports:
            r = server.present(j, brief=True)['communityReview']
            self.assertEqual(r, server.present(j)['communityReview'])
            self.assertTrue(r['en'].endswith(' d') and r['cn'].endswith('天'))
            self.assertEqual(r['url'], j['communityReview']['url'])
            self.assertTrue('approxDays' in r or 0 < r['minDays'] <= r['maxDays'])
        t = server.present(self.by_id['2162237X'])
        self.assertEqual(t['communityReview']['en'], '21–56 d')
        self.assertEqual(t['communityTimeline']['stats']['first']['median'], 75)
        self.assertNotIn('firstDecisionDays', t)
        self.assertEqual(server.report_in_days({'en':'~4.5 mo'})['approxDays'], 135)

    def test_post_sort_and_limit(self):
        for cap in (0, 74, 75, 90, 365):
            result = server.tool_search(dict(publisher='IEEE', maxLetpubFirstDays=cap, sortBy='letpubFirstDays',limit=100))
            medians = sorted(j['communityTimeline']['stats']['first']['median'] for j in self.rows
                             if j.get('communityTimeline',{}).get('stats',{}).get('first',{}).get('n')
                             and j['communityTimeline']['stats']['first']['median']<=cap)
            self.assertEqual(result['total'],len(medians))
            self.assertEqual([j['letpubFirstDays'] for j in result['matches']],medians[:100])

    def test_snapshot(self):
        self.assertEqual(gzip.decompress((ROOT / 'data/catalog.json.gz').read_bytes()),
                         (STAGE / 'elsevier-catalog.json').read_bytes())
        self.assertEqual(len(self.rows), server.catalog_state()['journals'])
        self.assertEqual(len(self.by_id), sum(len(j['issns']) for j in self.rows))
        self.assertEqual(len({r['title'].casefold() for r in self.rows}), len(self.rows))
        self.assertGreater(len(self.rows), 40000)
        self.assertEqual(len([r for r in self.rows if r['catalogSource']=='ieee']), 248)
        self.assertEqual(len([r for r in self.rows if r['catalogSource']=='activeList']), 3476)
        self.assertIs(self.by_id['20973829'], self.by_id['29505771'])
        self.assertTrue(all(r['url'].startswith(('https://', 'http://')) for r in self.rows))

    def test_lookup(self):
        rows = server.tool_lookup({'journals':['TNNLS','2162-2388','T-FUZZ','TPAMI','Applied Energy']})['journals']
        self.assertEqual(rows[0]['issn'], '2162-237X')
        self.assertEqual(rows[0]['title'], rows[1]['title'])
        self.assertEqual(rows[2]['issn'], '1063-6706')
        self.assertEqual(rows[3]['issn'], '0162-8828')
        self.assertEqual(rows[4]['publisher'], 'Elsevier')
        for r in rows:
            self.assertTrue(r['fields'])
        for term in ['IEEE Access','Neural Networks','Applied Energy']:
            self.assertEqual(server.tool_search({'text':term})['matches'][0]['title'],term)
        self.assertNotIn('matchEvidence', server.tool_lookup({'journal':'IEEE Access'})['journals'][0])

    def test_no_stage_substitution(self):
        access = self.by_id['21693536']
        self.assertEqual(access['submissionToPublicationWeeks'], 6)
        self.assertFalse(set(server.SPEED_FIELDS).intersection(access))
        self.assertEqual(self.by_id['00189456']['firstDecisionDays'],33.1)
        self.assertEqual(self.by_id['27687236']['firstDecisionDays'],28.1)
        self.assertNotIn('decisionAfterReviewDays',self.by_id['27687236'])
        self.assertEqual(self.by_id['14248220']['firstDecisionDays'],17.82)
        self.assertEqual(self.by_id['14248220']['acceptanceToPublicationDays'],2.84)
        self.assertNotIn('onlinePublicationDays',self.by_id['14248220'])
        self.assertEqual(sum('acceptanceSample' in j for j in self.rows),6684)
        self.assertTrue(all(j.get('decisionAfterReviewDays',1)>0 for j in self.rows))
        self.assertTrue(all(j.get('acceptanceSample',{'n':30})['n']>=30 for j in self.rows))
        for field in server.SPEED_FIELDS:
            self.assertTrue(all(j.get('source') and j.get('updatedAt') for j in self.rows if field in j))

    def test_ieee_review_evidence(self):
        rows = [j for j in self.rows if j['catalogSource']=='ieee']
        self.assertEqual(sum('decisionAfterReviewDays' in j for j in self.rows), 1962)
        self.assertEqual(sum('firstDecisionDays' in j for j in rows), 4)
        self.assertEqual(self.by_id['02780062']['firstDecisionDays'],35)
        self.assertEqual(self.by_id['23274662']['firstDecisionDays'],48.3)
        self.assertEqual(server.tool_search({'publisher':'IEEE','maxFirstDecisionDays':49})['total'],4)
        self.assertIn('7–10',self.by_id['21682267']['publisherGuidance']['cn'])
        self.assertIn('目标',self.by_id['21682216']['publisherGuidance']['cn'])
        self.assertEqual(self.by_id['2162237X']['communityReview']['cn'],'3–8 周')
        self.assertTrue(self.by_id['21693536']['reviewReference'])
        self.assertIn('4 周', self.by_id['21693536']['publisherGuidance']['cn'])
        self.assertFalse(any(j.get('reviewReference') for j in rows if j.get('submissionToPublicationWeeks') and not any(j.get(f) for f in ['publisherGuidance','communityReview','firstDecisionDays','communityTimeline'])))
        self.assertIn('IEEE IMS', self.by_id['00189456']['source'])
        found = server.tool_search({'publisher':'IEEE','reviewReferenceOnly':True,'activeOnly':True})
        self.assertEqual(found['total'],sum(bool(j.get('reviewReference')) for j in rows))
        self.assertGreater(found['total'],100)
        self.assertTrue(all(j.get('reviewReference') for j in found['matches']))
        self.assertEqual(server.tool_search({'text':'TNNLS','maxFirstDecisionDays':999})['total'],0)
        self.assertNotIn('papers',server.present(self.by_id['21693536'],brief=True)['acceptedExamples'])
        seen = set()
        for j in rows:
            self.assertNotIn('timelineSnapshot',j)
            if 'communityReview' in j:
                r = j['communityReview']
                self.assertTrue(r['url'].startswith('https://www.letpub.com.cn/'))
                self.assertEqual('archive' in r,r['snapshot'].startswith('2023'))
            sample = j.get('acceptedExamples')
            if not sample: continue
            self.assertEqual(sample['n'],len(sample['papers']))
            self.assertEqual(sample['median'],median(p['days'] for p in sample['papers']))
            for p in sample['papers']:
                self.assertTrue(p['doi'].startswith('https://doi.org/10.1109/'))
                self.assertNotIn(p['doi'],seen)
                seen.add(p['doi'])
                self.assertEqual(p['days'],(date.fromisoformat(p['accepted'])-date.fromisoformat(p['received'])).days)
                self.assertGreater(p['days'],0)
        self.assertEqual(len(seen),129)

    def test_public_posts(self):
        rows = [j for j in self.rows if j.get('communityTimeline')]
        self.assertGreater(len(rows),100)
        ieee = [j for j in self.rows if j['catalogSource']=='ieee']
        self.assertEqual(len(ieee),248)
        for j in ieee:
            a = j['letpubAudit']
            self.assertIn(a['status'], ('已抽查','无公开主帖','未匹配'))
            self.assertIn(a['issn'].replace('-',''),j['issns'])
            self.assertEqual(a['posts']>0,a['status']=='已抽查')
            self.assertTrue(a['url'].startswith('https://www.letpub.com.cn/'))
            if 'communityTimeline' in j:
                self.assertEqual(j['communityTimeline']['posts'],a['posts'])
                self.assertLessEqual(j['communityTimeline']['includedPosts'],a['posts'])
        filtered = server.tool_search({'publisher':'IEEE','letpubFirstOnly':True})
        self.assertEqual(filtered['total'],sum(bool(j['communityTimeline']['stats']['first']['n']) for j in rows))
        self.assertTrue(all(j['communityTimeline']['stats']['first']['n'] for j in filtered['matches']))
        self.assertTrue(all(j['reviewReference'] for j in filtered['matches']))
        self.assertEqual(sum('firstDecisionDays' in j for j in ieee),4)
        original = [j for j in rows if j['issn'] in ('2162-237X','1063-6706','2168-2267','2168-2216','1551-3203','0278-0046','0162-8828')]
        self.assertEqual(len(original),7)
        groups = [j['communityTimeline'] for j in rows]
        baseline = [j['communityTimeline'] for j in original]
        self.assertEqual(sum(t['posts'] for t in baseline),270)
        self.assertEqual(sum(t['includedPosts'] for t in baseline),83)
        self.assertEqual(sum(len(t['cases']) for t in baseline),84)
        self.assertEqual(sum(t['stats']['first']['n'] for t in baseline),38)
        for t in groups:
            for k, stats in t['stats'].items():
                values = [c['days'][k] for c in t['cases'] if k in c['days']]
                self.assertEqual(len(values), stats['n'])
                self.assertEqual(median(values) if values else None,stats.get('median'))
            for c in t['cases']:
                if c['event'] in ('pending','desk','unclear'):
                    self.assertEqual(list(c['days']), [c['event']])
                if 'first' in c['days'] and not c.get('reportedDays'):
                    self.assertEqual(c['days']['first'],(date.fromisoformat(c['decision'])-date.fromisoformat(c['submitted'])).days)
                if 'accept' in c['days']:
                    self.assertEqual(c['days']['accept'],(date.fromisoformat(c['accepted'])-date.fromisoformat(c['submitted'])).days)
        for name, med in [('TII',26),('TSMCS',175),('TNNLS',75),('TCYB',79),('TIE',61),('TPAMI',138),('T-FUZZ',119)]:
            matches = server.tool_search({'text':name, 'publisher':'IEEE'})['matches']
            self.assertEqual(len(matches),1,name)
            self.assertNotIn('cases', matches[0]['communityTimeline'])
            row = server.tool_lookup({'journal':name})['journals'][0]
            self.assertEqual(row['communityTimeline']['stats']['first']['median'],med)
            self.assertTrue(row['communityTimeline']['cases'])
            self.assertNotIn('firstDecisionDays',row)
            self.assertNotIn('decisionAfterReviewDays',row)

    def test_filter(self):
        def search(**kw):
            return server.tool_search({'publisher':'IEEE', 'activeOnly':True, **kw})
        self.assertEqual(search()['total'],248)
        self.assertEqual(search(maxFirstDecisionDays=30)['total'],1)
        self.assertEqual(search(maxDecisionAfterReviewDays=365)['total'],0)
        self.assertEqual(search(text='TNNLS')['total'],1)
        self.assertEqual(search(text='2162-2388')['total'],1)
        self.assertEqual(search(text='0306-2619')['total'],0)
        self.assertEqual(search(text='IEEE Access')['matches'][0]['publisher'],'IEEE')
        self.assertEqual(search(text='IEEE Access', maxFirstDecisionDays=100)['total'],0)

    def test_manual_records_preserved(self):
        for f in ('elsevier-journals.json','showjcr-2025.json'):
            self.assertEqual(Path('original',f).read_bytes(), (STAGE / f).read_bytes())
        mine = server.load()['journals']
        self.assertEqual({j['recordKey'] for j in server.journals() if 'recordKey' in j}, set(mine))
        for j in self.rows:
            if 'recordKey' in j:
                for field in server.SPEED_FIELDS:
                    value = mine[j['recordKey']].get(field)
                    if value:
                        self.assertEqual(j[field], value)

    def test_classic_refresh(self):
        old = json.loads(Path('original/elsevier-catalog.json').read_bytes())
        fresh = catalog.merge_refresh(catalog.bundled(), old)
        self.assertEqual(len(fresh['journals']),len(self.rows))
        self.assertEqual(fresh['journals']['2162237X']['acronym'],'T-NNLS')
        self.assertIn('timelineSnapshot',fresh['journals']['00014575'])
        self.assertIn('29505771',fresh['journals']['20973829']['issns'])
        self.assertEqual(fresh['journals']['14248220']['firstDecisionDays'],17.82)
        with self.assertRaises(ValueError):
            catalog.merge_refresh(fresh,{'journals':{}})


if __name__ == '__main__':
    unittest.main()
