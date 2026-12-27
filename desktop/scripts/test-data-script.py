"""End-to-end tests. Build with cargo build -p aris-chat --example token_replay."""
import json
import math
import os
import statistics
import subprocess
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BINARY = ROOT / 'target/debug/examples/token_replay'


def replay(files, code, sources=None, **opts):
    names = [f'f{i}.json' for i in range(len(files))] if sources is None else sources
    req = dict(mode='script', files=files, input=dict(sources=names, code=code), **opts)
    proc = subprocess.run([str(BINARY)], input=json.dumps(req) + '\n', text=True, encoding='utf8',
                          capture_output=True, check=True, timeout=14)
    return json.loads(proc.stdout)


class SandboxTests(unittest.TestCase):
    def test_default_script_route_and_explicit_opt_out(self):
        request = dict(mode='route', model='deepseek-v4.1-flash', optimized=True,
                       text='Compare f0.json and f1.json')
        env = os.environ.copy()
        for key in ('ARIS_DATA_SCRIPT', 'ARIS_TOKEN_POLICY', 'ARIS_SCHEMA_TOKENS'):
            env.pop(key, None)
        for flag in (None, '0', '1'):
            with self.subTest(flag=flag):
                result = subprocess.run(
                    [str(BINARY)], input=json.dumps(request) + '\n', text=True,
                    env=env if flag is None else dict(env, ARIS_DATA_SCRIPT=flag),
                    capture_output=True, encoding='utf8', check=True, timeout=10)
                route = json.loads(result.stdout)
                names = {tool['name'] for tool in route['tools']}
                self.assertIn('DataQuery', names)
                self.assertEqual('DataScript' in names, flag != '0')
                self.assertEqual('DataScript' in (route['hint'] or ''), flag != '0')

    def test_dependent_pages_and_trace(self):
        r = replay([[{'x': i} for i in range(12)]], '''
            let page=query({source:'f0.json',limit:4}), n=0;
            const id=page.id;
            while(true){
              n+=page.items.reduce((acc,x)=>acc+x.data.x,0);
              if(page.nextOffset==null) break;
              page=query({source:id,offset:page.nextOffset,limit:4});
            }
            return [n,query({source:id,view:'trace',row:11}).items];
        ''', verify=True)
        self.assertFalse(r['isError'], r['output'])
        self.assertEqual(r['output']['result'], [66, [12]])
        self.assertEqual(r['output']['calls'], [0]*4)
        self.assertEqual(len(r['proofs']), 1)
        self.assertEqual(r['proofs'][0]['rows'][-1]['sourceRows'], [12])
        self.assertEqual([q['id'] for q in r['audit']], [f'script:query:{i}' for i in range(1,5)])
        self.assertTrue(all(q['parent']=='script' and not q['error'] for q in r['audit']))

    def test_rows_pages_and_preserves_source_indexes(self):
        files = [[{'score': i} for i in range(120)], [{'score': 5}]]
        r = replay(files, """
          const a=rows('f0.json',[{op:'filter',field:'score',gte:10}]);
          const b=rows('f1.json');
          return [a.length, a[0].sourceRows[0], a[a.length-1].sourceRows[0],
                  a.reduce((s,x)=>s+x.data.score,0)+b[0].data.score];
        """)
        self.assertFalse(r['isError'],r['output'])
        self.assertEqual(r['output']['result'],[110,11,120,sum(range(10,120))+5])
        self.assertGreater(len(r['audit']),2)
        self.assertEqual(len(r['output']['tables']),2)
        r = replay([[{'score':'x'*16000}]], "return rows('f0.json').length;")
        self.assertTrue(r['isError'])

    def test_no_io_or_nested_execution(self):
        r = replay([[{'x':1}]], '''query({source:'f0.json'});
            return [typeof process,typeof fetch,typeof require,typeof WebSocket,typeof DataScript,
                    typeof readFile,typeof os,typeof DataPublish,typeof console,typeof eval('globalThis.process')];''')
        self.assertEqual(r['output']['result'], ['undefined']*10)
        for name in ['.env', '../escape.json','/private/file.csv','https://example.org/a.csv','.somniq/secret.json']:
            r = replay([[{'x':1}]], 'return 1;', [name])
            self.assertTrue(r['isError'])
            self.assertFalse(r['audit'])

    def test_partial_error_cannot_be_hidden_by_js(self):
        for request in ["{source:'f1.json'}", "{source:'f0.json',tool:'DataPublish'}", "{source:'f0.json',steps:[{op:'run'}]}"]:
            code = "const ok=query({source:'f0.json'}); try{query("+request+")}catch{} return ok.rowCount;"
            r = replay([[{'x':1}],[{'x':2}]], code, ['f0.json'])
            self.assertTrue(r['isError'])
            self.assertEqual(r['output']['result'], 1)
            self.assertEqual(r['output']['calls'], [0,None])
            self.assertEqual(r['output']['errors'][0]['call'], 2)
            self.assertTrue(r['audit'][1]['error'])

    def test_child_permission(self):
        r = replay([[{'x':1}]], "return query({source:'f0.json'});", denyQuery=True)
        self.assertTrue(r['isError'])
        self.assertEqual(r['output']['tables'], [])
        self.assertTrue(r['audit'][0]['error'])

    def test_limits_and_cleanup(self):
        files = [[{'x':1}]]
        r = replay([[{'x':i} for i in range(17)]], "for(let i=0;i<17;i++) query({source:'f0.json',offset:i,limit:1}); return true;")
        self.assertTrue(r['isError'])
        self.assertEqual(len(r['audit']),16)
        self.assertIn('limit', str(r['output']['errors']))
        for code in ["return 'x'.repeat(9000)","return 'x'.repeat(32*1024*1024)",
                     "function recurse(){return 1+recurse()} return recurse();", "return 0/0", "throw Error('stop')"]:
            r = replay(files, "query({source:'f0.json'});" + code)
            self.assertTrue(r['isError'])
            self.assertEqual(r['output']['calls'], [0])
            self.assertLess(len(json.dumps(r['output'])), 2048)
        start=time.monotonic()
        r=replay(files, 'while(true){}', cancelMs=150)
        self.assertTrue('error' in r or r.get('isError'))
        self.assertLess(time.monotonic()-start,5)
        r=replay(files,"query({source:'f0.json'}); while(true){}")
        self.assertTrue(r['isError'])
        self.assertEqual(r['output']['calls'], [0])
        self.assertFalse(replay(files,"return query({source:'f0.json'}).rowCount;")['isError'])

    def test_research_configurations_against_raw_observations(self):
        for name in ['recall', 'recall_extra', 'relearn']:
            with self.subTest(dataset=name):
                path = ROOT / 'experiments/memory/results' / (name + '.json')
                vectors = json.loads(path.read_text('utf8'))['vectors']
                files = [[{'model': k, 'hit': x} for k, v in vectors.items() for x in v[split]]
                         for split in ['dev', 'test']]
                r = replay(files, """
                    const load = source => new Map(rows(source, [
                      {op:'aggregate',field:'hit',group_by:['model']}
                    ]).map(r=>[r.data.model,r.data]));
                    const dev=load('f0.json'), test=load('f1.json');
                    return [...dev].map(([k,d])=>[k,test.get(k).mean-d.mean,test.get(k).sampleStdDev]);
                """, verify=True)
                self.assertFalse(r['isError'], r['output'])
                self.assertEqual(set(vectors),{x[0] for x in r['output']['result']})
                for model, gap, sd in r['output']['result']:
                    dev, test = (vectors[model][k] for k in ['dev', 'test'])
                    self.assertAlmostEqual(gap, statistics.mean(test)-statistics.mean(dev))
                    self.assertAlmostEqual(sd, statistics.stdev(test))
                self.assertEqual(len(r['proofs']),2)
                for raw, proof in zip(files, r['proofs']):
                    for row in proof['rows']:
                        ids = [i for i, x in enumerate(raw,1) if x['model']==row['data']['model']]
                        self.assertEqual(row['sourceRows'],ids)

    def test_multi_file_experiment_exclusions(self):
        files=[[{'loss':x, 'status':'ok'} for x in [1,2,3]] + [{'loss':100,'status':'failed'}],
               [{'loss':x} for x in [1,1,2,None]]]
        r=replay(files, '''let [a,b]=['f0.json','f1.json'].map(source=>query({source,
          steps:[{op:'aggregate',field:'loss'}]}).items[0].data);
          return [a.excluded,b.excluded,b.sampleStdDev,(a.mean-b.mean)/a.mean];''',verify=True)
        self.assertFalse(r['isError'])
        a,b,sd,lift=r['output']['result']
        self.assertEqual((a,b),(1,1))
        self.assertTrue(math.isclose(sd,statistics.stdev([1,1,2])))
        self.assertAlmostEqual(lift,1/3)
        for proof in r['proofs']:
            self.assertEqual(proof['rows'][0]['sourceRows'],[1,2,3])
            self.assertEqual(proof['issues'][0]['sourceRows'],[4])

if __name__=='__main__':
    unittest.main()
