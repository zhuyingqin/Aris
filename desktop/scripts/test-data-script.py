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
BINARY = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'debug/examples/token_replay'


def replay(files, code, sources=None, **opts):
    names = [f'f{i}.json' for i in range(len(files))] if sources is None else sources
    paths = opts.pop('paths', None)
    req = dict(mode='script', files=files, input=dict(sources=names, code=code), **opts)
    if paths is not None:
        req['input']['paths'] = paths
    proc = subprocess.run([str(BINARY)], input=json.dumps(req) + '\n', text=True, encoding='utf8',
                          capture_output=True, check=True, timeout=14)
    return json.loads(proc.stdout)


class SandboxTests(unittest.TestCase):
    def test_async_order_merge_refresh_and_wave_boundaries(self):
        r = replay([[]], """
            const path='docs/doc0.md';
            const a=await Promise.all([{path,limit:1},{limit:1,path},{path,offset:1},
                {path,refresh:true},{path,refresh:true}].map(tools.async.read));
            const b=await tools.async.read({path,limit:1});
            return [...a,b].map(x=>[x.data.file.content,x.evidenceId]);
        """, paths=['docs'],documents=['a\nb'])
        self.assertFalse(r['isError'],r)
        self.assertEqual(r['nativeCalls'],5)
        self.assertEqual(r['output']['metrics']['merged'],1)
        self.assertEqual(r['output']['result'],[[x,f'script:read_file:{i+1}']
                         for i,x in enumerate(['a','a','b','a\nb','a\nb','a'])])
        self.assertEqual(len(r['audit']),6)

    def test_async_scopes_mixed_tools_errors_and_limits(self):
        r = replay([[{'x':7}]], """
            const q=await Promise.all([tools.async.query({source:'f0.json'}),
                tools.async.read({path:'docs/doc0.md'}),tools.async.read({path:'f0.json'}),
                tools.async.batch({operations:[{kind:'read',path:'f0.json'}]}),
                tools.async.glob({path:'docs',pattern:'**/*'})]);
            return [q[0].data.items[0].data.x,q[1].data.file.content,q[2].isError,q[3].isError,q[4].data.filenames];
        """,paths=['docs'],documents=['ok'])
        self.assertTrue(r['isError'])
        self.assertEqual(r['output']['result'],[7,'ok',True,True,['docs/doc0.md']])
        self.assertEqual([a['error'] for a in r['audit']],[False,False,True,True,False])
        self.assertEqual(r['nativeCalls'],3)
        r=replay([[]],"return await Promise.all(Array.from({length:33},()=>tools.async.read({path:'docs/doc0.md'})))",paths=['docs'],documents=['x'])
        self.assertTrue(r['isError'])
        self.assertEqual(r['nativeCalls'],0)
        self.assertIn('limit',str(r['output']['errors']))
        r=replay([[]],"const a=await Promise.all([0,1,2,3].map(i=>tools.async.read({path:`docs/doc${i}.md`})));return a.map(r=>r.data.file.content.length)",paths=['docs'],documents=['x'*300000]*4)
        self.assertEqual(r['output']['result'],[300000]*4,r['output']['errors'])

    def test_store_load_scope_rollback_revision_and_size(self):
        code="store('n',tools.read({path:'docs/doc0.md'}).data.file.content.length);return true;"
        def run(first=code,scope='docs',**opts):
            return replay([[]],first,paths=['docs'],documents=['olddata'],sources=[],
                          next=[dict(paths=[scope],code="return load('n')")],**opts)
        r=run()
        self.assertFalse(r['isError'],r)
        self.assertEqual((r['nativeCalls'],r['output']['result'],r['output']['loadedFrom']),(1,7,['script']))
        for r in [run(scope='.'),run(changeDocument=True),run(code.replace('return true;',"throw Error('fail')")),
                  run(code.replace('return true;',"tools.read({path:'bad'}); return true;")),
                  run(code.replace('return true;',"store('n','x'.repeat(4097));return true;")),
                  run("tools.glob({path:'docs',pattern:'*'});store('n',7);return true;")]:
            self.assertTrue(r['isError'],r)
            self.assertIsNone(r['output']['result'])
        r=replay([[{'x':7}]],"store('score',rows('f0.json')[0].data);return true;",
                 next=[dict(sources=['f0.json'],code="return load('score').x")])
        self.assertEqual(r['output']['result'],7,r)

    def test_workspace_six_files_eight_occurrences(self):
        docs = ['学号：待填 学号：待填', '学号：待填\n学号：待填'] + ['学号：待填'] * 4
        r = replay([[]], """
            const files = tools.glob({path:'docs',pattern:'**/*'});
            const hits = tools.grep({path:'docs',pattern:'学号',output_mode:'content'});
            if ([files,hits].some(r => r.status!=='complete')) throw Error('incomplete');
            const byFile = new Map(files.data.filenames.map(p=>[p,[]]));
            for(const m of hits.data.matches) {
                for (const _ of m.text.match(/学号/g)) byFile.get(m.path).push(m.line);
            }
            return [...byFile].sort();
        """, paths=['docs'], sources=[], documents=docs)
        self.assertFalse(r['isError'],r)
        self.assertEqual([entry['tool'] for entry in r['audit']],['glob_search','grep_search'])
        self.assertEqual([lines for path,lines in r['output']['result']],[[1,1],[1,2]]+[[1]]*4)
        self.assertNotIn('待填',str(r))

    def test_workspace_six_tool_chain_and_large_intermediate(self):
        docs = ['a'*120000+'END','SCORE=3']
        r = replay([[{'x':3}]], """
            const files = tools.glob({path:'docs',pattern:'*.md'}).data.filenames.sort();
            const a = tools.read({path:files[0]});
            const matches = tools.grep({path:'docs',pattern:'SCORE',output_mode:'count'}).data.counts;
            const b = tools.readMany({requests:matches.map(({path})=>({path}))});
            const batch = tools.batch({operations:[{kind:'search_context',path:'docs',patterns:['SCORE']}]});
            const score = tools.query({source:'f0.json'}).data.items[0].data.x;
            return [a.status,a.data.file.content.length,a.data.file.content.endsWith('END'),
                b.data.results[0].result.file.content===('SCORE='+score),
                batch.data.results[0].result.files[0].matchedLines, batch.data.readMetrics.snapshotHits];
        """, paths=['docs'], documents=docs)
        self.assertFalse(r['isError'],r)
        self.assertEqual(r['output']['result'][:5], ['complete',120003,True,True,[1]])
        self.assertGreater(r['output']['result'][5],0)
        self.assertLess(len(str(r['output'])),1600)
        self.assertEqual(len(r['audit']),6)
        self.assertEqual(len(set(q['id'] for q in r['audit'])),6)

    def test_workspace_scope_catalog_and_no_nested_writes(self):
        for expr in ["tools.read({path:'f0.json'})", "tools.read({path:'docs/../f0.json'})",
                     "tools.readMany({requests:[{path:'f0.json'}]})",
                     "tools.batch({operations:[{kind:'read',path:'f0.json'}]})",
                     "tools.batch({operations:[{kind:'write',path:'docs/doc0.md'}]})",
                     "tools.grep({pattern:'private'})", "tools.glob({path:'docs',pattern:'../*'})",
                     "tools.query({source:'f0.json'})"]:
            with self.subTest(expr=expr):
                r=replay([[{'private':123}]], 'return '+expr+';', sources=[],paths=['docs'],documents=['ok'])
                self.assertTrue(r['isError'],r)
                self.assertTrue(r['audit'][0]['error'])
                self.assertNotIn('private', str(r['output']))
        r=replay([[]],"return tools.read({path:'docs/doc0.md'});",paths=['docs'],documents=['private'],omitTool='read_file')
        self.assertTrue(r['isError'],r)
        self.assertNotIn('private',str(r))

    def test_workspace_pagination_and_limits(self):
        r=replay([[]],"""
            const input={pattern:'hit',path:'docs',output_mode:'content',head_limit:1};
            const a=tools.grep(input),b=tools.grep({...input,offset:a.data.nextOffset});
            return [a.status,a.data.matches[0].line,b.status,b.data.matches[0].line];
        """,paths=['docs'],documents=['hit\nhit'])
        self.assertEqual(r['output']['result'],['truncated',1,'complete',2],r)
        r=replay([[]],"tools.read({path:'docs/doc0.md'});return 'x'.repeat(17000);",paths=['docs'],documents=['ok'])
        self.assertTrue(r['isError'],r)
        self.assertIn('16384',str(r['output']['errors']))

    def test_workspace_partial_errors_are_audited_and_not_silenced(self):
        r = replay([[]], """
            const r=tools.readMany({requests:[{path:'docs/doc0.md'},{path:'docs/missing.md'}]});
            return [r.evidenceId,r.status,r.data.results[0].result.file.content,r.data.results[1].error];
        """, paths=['docs'], documents=['kept'])
        self.assertTrue(r['isError'],r)
        self.assertTrue(r['audit'][0]['error'])
        self.assertEqual(r['output']['result'],['script:read_files:1','unverified','kept','item failed'])
        for code in ["tools.batch({operations:[{kind:'read',path:'docs/doc0.md'}]})",
                     "tools.readMany({requests:[{path:'docs/doc0.md'}]})"]:
            r=replay([[]],'return '+code+';',paths=['docs'],documents=['private'],omitTool='read_file')
            self.assertTrue(r['isError'],r)
            self.assertNotIn('private',str(r))

    def test_workspace_window_reuse_and_capabilities(self):
        r=replay([[]],"""
            const path='docs/doc0.md';
            const a=tools.read({path, limit:1});
            const b=tools.read({path, offset:a.data.file.nextOffset});
            return [a.status,a.data.file.nextOffset,b.data.file.content,a.data.file.revision===b.data.file.revision,
                    Object.keys(tools).sort(),typeof require,typeof fetch];
        """,paths=['docs/doc0.md'],documents=['one\ntwo'])
        self.assertFalse(r['isError'],r)
        self.assertEqual(r['output']['result'],['truncated',1,'two',True,
                         ['batch','glob','grep','query','read','readMany'],'undefined','undefined'])
        r=replay([[]],"for(let i=0;i<33;i++) tools.read({path:'undeclared.md'}); return true;",paths=['docs'])
        self.assertTrue(r['isError'])
        self.assertEqual(len(r['audit']),32)
        self.assertIn('limit',str(r['output']['errors']))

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
