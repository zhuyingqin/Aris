"""Paired offline PTC replay. No logs, credentials, model or project files are opened.

The only historical inputs are anonymous file types and window shapes. All file
contents, tasks, and expected answers below are generated independently of JS.
"""
import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess

ROOT = Path(__file__).resolve().parents[2]
BINARY = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')) / 'debug/examples/token_replay'


def invoke(request):
    p = subprocess.run([str(BINARY)], input=json.dumps(request)+'\n', capture_output=True,
                       check=True, timeout=45, text=True, encoding='utf-8')
    return json.loads(p.stdout)


def script(code):
    return {'paths':['docs'], 'code':code}


def windows(name, task, extensions, spans, reuse=False):
    docs, requests, answer = [], [], []
    for i, ext in enumerate(extensions):
        lines = [f'section {n+1}: ' + ('PASS' if (n+3*i) % 7 == 0 else 'pending')
                 for n in range(600)]
        docs.append('\n'.join(lines))
    for i, start, size in spans:
        request = dict(path=f'docs/doc{i}.{extensions[i]}')
        if size is not None:
            request.update(offset=start,limit=size)
        requests.append(request)
        lines = docs[i].splitlines()[start:None if size is None else start+size]
        answer.append([start+1,len(lines),sum(line.endswith('PASS') for line in lines)])
    base = dict(mode='script',files=[[]],documents=docs,extensions=extensions)
    arms = []
    for async_mode in (False,True):
        get = ('await Promise.all(req.map(tools.async.read))' if async_mode else 'req.map(tools.read)')
        compute = 'const req='+json.dumps(requests)+';const r='+get+''';
        const counts=r.map((item,i)=>{
            if(item.isError || item.status==='unverified') throw Error('missing window');
            const f=item.data.file;
            if(f.truncated || f.filePath!==req[i].path) throw Error('bad read');
            const lines=f.content.split('\\n');
            return [f.startLine,lines.length,lines.filter(x=>x.endsWith('PASS')).length];
        });'''
        if reuse:
            # Controlled extension to a historical 5-file read, not a claim
            # that the original user asked for the second calculation.
            first = compute + ("store('scores',counts);" if async_mode else '') + 'return counts.length;'
            follow = "return load('scores');" if async_mode else compute+'return counts;'
            arms.append(dict(base,input=script(first),next=[script(follow)]))
        else:
            arms.append(dict(base,input=script(compute+'return counts;')))
    return name, task, answer, arms


def cases():
    # The three windows in the first file do not overlap. No writes in either arm.
    docs = ['学号：待填\n正文\n学号：待填\n正文\n学号：待填'] + ['正文\n学号：待填']*5
    code = """const g=tools.grep({path:'docs',pattern:'学号',output_mode:'content'});
    if(g.status!=='complete')throw Error('incomplete search');
    const req=g.data.matches.map(m=>({path:m.path,offset:m.line-1,limit:1}));
    const hits=READS;
    return hits.map(x=>{if(x.isError||x.data.file.content!=='学号：待填')throw Error('bad anchor');
        return [x.data.file.filePath,x.data.file.startLine]}).sort();"""
    answer = [['docs/doc0.md',n] for n in (1,3,5)] + [[f"docs/doc{i}.{'md' if i<4 else 'html'}",2] for i in range(1,6)]
    yield 'student-id', '只读核对六份材料中学号待填的位置，按文件汇总行号', answer, [
        dict(mode='script',files=[[]],documents=docs,input=script(code.replace('READS',reads)))
        for reads in ['req.map(tools.read)','await Promise.all(req.map(tools.async.read))']]
    yield windows('html', '只读统计一个 HTML 文件的五个窗口中每段通过的条数', ['html'],
                  [(0,350,80),(0,458,35),(0,390,18),(0,391,5),(0,445,25)])
    yield windows('tex', '核对两份文件中论文源码与说明的分段结果，汇总通过数', ['tex','md'],
                  [(0,0,160),(0,160,200),(0,360,130),(0,489,100),(1,0,70)])
    yield windows('code', '只读对比三个文件中指定代码片段，按窗口汇总通过数', ['ts','ts','js'],
                  [(0,0,26),(1,39,13),(2,522,27)])
    yield windows('diff-ts', '只读统计五个文件中八个检查项的通过数，保留重复项顺序',
                  ['diff','diff','ts','ts','ts'], [(i,0,None) for i in [0,1,2,3,3,4,4,4]])
    yield windows('reuse', '核对五份文件，先汇总文件数，再返回各文件通过数',
                  ['md','py','py','py','py'], [(i,0,None) for i in range(5)], reuse=True)


def measure(repeat):
    for name,task,expected,arms in cases():
        route=invoke(dict(mode='route',text=task,optimized=True,model='deepseek-v4.1-flash'))
        labels=['serial','p1']
        expected_calls={'student-id':[9,9,1], 'diff-ts':[8,5], 'reuse':[10,5]}.get(name,[len(expected)]*2)
        if name=='student-id':
            # Strategy ablation: if complete matching lines suffice, no window reads are needed.
            direct="""const g=tools.grep({path:'docs',pattern:'学号',output_mode:'content'});
            if(g.status!=='complete')throw Error('partial');
            return g.data.matches.map(m=>{if(m.text!=='学号：待填')throw Error('bad anchor');
                return [m.path,m.line]}).sort();"""
            arms.append(dict(arms[0],input=script(direct)))
            labels.append('reuseHits')
        results=[[] for _ in arms]
        for i in range(repeat):
            for j in [(i+k)%len(arms) for k in range(len(arms))]:
                result=invoke(arms[j])
                reports=result['earlier']+[result['output']]
                if result['isError'] or any(r.get('errors') for r in reports) or reports[-1].get('result')!=expected:
                    raise AssertionError((name,j,reports))
                if name=='reuse' and reports[0]['result']!=5:
                    raise AssertionError('wrong file count')
                native=sum(r['metrics']['executed'] for r in reports)
                logical=sum(r['metrics']['logical'] for r in reports)
                if native!=result['nativeCalls'] or logical!=len(result['audit']):
                    raise AssertionError('inconsistent native or audit counters')
                if native != expected_calls[j]:
                    raise AssertionError((name,j,native))
                results[j].append(dict(native=native,logical=logical,iterations=result['iterations'],
                                       resultTokens=result['totalTokens'],ms=round(result['elapsedUs']/1000,2)))
        print(json.dumps(dict(case=name,repeat=repeat,scriptRouted='DataScript' in route['active'],
                              **{label:{k:statistics.median(r[k] for r in rows) for k in rows[0]}
                                 for label,rows in zip(labels,results)})),flush=True)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--repeat',type=int,default=3,choices=range(1,21))
    measure(parser.parse_args().repeat)
