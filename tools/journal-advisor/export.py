"""Export the staged plugin's actual merged view, not raw or inferred dates."""
import csv
import json
import os
import sys
from collections import Counter, defaultdict
from pathlib import Path

sys.path.insert(0, str(Path('draft').resolve()))
os.environ['SOMNIQ_PLUGIN_DATA'] = str(Path('stage').resolve())
import server
from letpub import STAGES


def safe(value):
    if isinstance(value, str) and value.lstrip().startswith(('=', '+', '-', '@')):
        return "'" + value
    return value


def write(file, headers, records):
    with file.open('w', encoding='utf-8-sig', newline='') as f:
        writer = csv.writer(f)
        writer.writerow(headers)
        for record in records:
            writer.writerow([safe(v) for v in record])


def flatten(j):
    sample = j.get('acceptanceSample', {})
    note = j.get('publisherGuidance', {})
    feedback = server.report_in_days(j.get('communityReview', {}))
    examples = j.get('acceptedExamples', {})
    result = server.present(j)
    return [j['title'], j.get('acronym'), j.get('publisherGroup'), j.get('publisher'), j['issn'],
            '; '.join(i[:4]+'-'+i[4:] for i in j['issns']), j.get('launchWindow'), j.get('primaryField'),
            '; '.join(j.get('subfields', [])), j.get('jcrImpactFactor2025'), j.get('casZone2025'),
            *(j.get(k) for k in server.SPEED_FIELDS), j.get('submissionToPublicationWeeks'),
            j.get('acceptanceToPublicationDays'), j.get('updatedAt'), j.get('source'), j.get('timelineSnapshot'),
            result.get('acceptanceSource'), sample.get('median'), sample.get('p25'), sample.get('p75'), sample.get('n'),
            sample.get('url'), j.get('doajUrl'), j.get('doajUpdatedAt'), j.get('publicationSource'), note.get('cn'),
            note.get('url'), j.get('timelineWarning'), j['catalogSource'], j.get('openalex'), j['url'],
            '是' if j.get('reviewReference') else '', note.get('stage'), note.get('checked'),
            feedback.get('cn'), feedback.get('snapshot'), feedback.get('url'), feedback.get('archive'),
            examples.get('median'), examples.get('n'), examples.get('url'), examples.get('source'),
            j.get('letpubFirstDays'), j.get('communityTimeline',{}).get('stats',{}).get('first',{}).get('n'),
            feedback.get('minDays'), feedback.get('maxDays'), feedback.get('approxDays')]


HEADERS = ['期刊','简称','出版方分组','出版方','主 ISSN','全部 ISSN','新刊计划','主要学科','细分方向',
           'JCR IF 2025','中科院分区 2025','投稿至首次决定（天）','投稿至外审后决定（天）','投稿至录用（天）',
           '录用至在线发表（天）','投稿至出版均值（周，非审稿）','录用至出版中位数（天）','周期记录日期或快照日',
           '周期来源','ScienceDirect 核验链接','录用统计来源','历史录用中位数（天）','历史录用 P25','历史录用 P75',
           '历史样本数（2024–25）','历史样本来源','DOAJ 来源','DOAJ 条目更新','录用至出版来源','出版方说明（未参与排序）',
           '说明来源','待核验','目录来源','OpenAlex','期刊链接',
           '有审稿参考（含经验）','说明阶段','说明核查日','LetPub 作者经验（阶段未注明）','经验快照日','经验来源','历史快照链接',
           '收稿至录用个例中位数（天，含返修）','个例篇数','个例来源','个例署名与许可',
           'LetPub 首轮中位天数','首轮 n','经验下限（天）','经验上限（天）','经验约数（天）']


def main(out):
    out.mkdir(exist_ok=True, parents=True)
    journals = [j for j in server.journals() if j['inCatalog']]
    groups = defaultdict(list)
    for j in journals:
        groups[j.get('publisherGroup') or '未核实'].append(j)
    order = sorted(groups, key=lambda k: (-len(groups[k]), k))
    metrics = [*server.SPEED_FIELDS, 'submissionToPublicationWeeks','acceptanceSample','publisherGuidance','communityReview','acceptedExamples','reviewReference']

    def summary(name, rows):
        return [name, len(rows), *(sum(j.get(k) is not None for j in rows) for k in metrics)]

    write(out/'publishers.csv', ['出版方分组','期刊数','首次决定','外审后决定','录用','录用至上线','投稿至出版','历史录用样本','补充说明','作者经验','录用个例','有审稿参考（含经验）'],
          [summary('全部', journals), *(summary(name,groups[name]) for name in order)])
    for name, group in [('journals', journals), ('ieee', groups['IEEE']), ('elsevier', groups['Elsevier'])]:
        write(out/(name+'.csv'), HEADERS, map(flatten, sorted(group, key=lambda j:j['title'].casefold())))
    ieee = sorted(groups['IEEE'], key=lambda j: j['title'].casefold())
    posts = [(j['issn'], j['communityTimeline']) for j in ieee if 'communityTimeline' in j]
    events = dict(accepted='录用但首轮不明',major='大修', minor='小修', RR='拒稿重投', pending='未见首轮决定', unclear='拒稿（是否外审不明）',
                  desk='桌拒或行政退稿', reject='有评审意见的拒稿', revision='修改（级别未注明）')
    write(out/'letpub-cases.csv', ['刊名','ISSN','主帖编号（a/b为同帖不同稿）','发帖日','采集页','首轮事件','初投','首次UR状态',
          '首轮决定','首次修回或重投','下一决定','录用','观察截止','作者直接报天数',
          *(v+'（天）' for v in STAGES.values()),'核对说明','快照日','评论区'],
          ([t['label'],issn,c['id'],c['posted'],c['page'],events[c['event']],
            *(c.get(k) for k in ('submitted','ur','decision','returned','next','accepted','observed','reportedDays')),
            *(c['days'].get(k) for k in STAGES),c['note'],t['snapshot'],c.get('source',t['url'])] for issn,t in posts for c in t['cases']))
    write(out/'letpub-summary.csv', ['刊名','ISSN','抽查主帖','纳入主帖','案例','阶段','有效数','中位天数','均值','P25','P75','最短','最长','快照日','评论区'],
          ([t['label'],issn,t['posts'],t['includedPosts'],t['caseCount'],STAGES[k],
            *(s.get(f) for f in ('n','median','mean','p25','p75','min','max')),t['snapshot'],t['url']]
           for issn,t in posts for k,s in t['stats'].items()))
    def audit_row(j):
        a = j['letpubAudit']
        t = j.get('communityTimeline', {})
        stats = t.get('stats', {})
        return [j['title'], j['acronym'], j['issn'],'; '.join(x[:4]+'-'+x[4:] for x in j['issns']),j.get('launchWindow'),
                a['status'],a['issn'],a.get('matched'),'; '.join(a.get('ids',[])),a['posts'],t.get('includedPosts',0),t.get('caseCount',0),
                *(v for k in ('first','revision','second','accept','pending') for v in (stats.get(k,{}).get('n',0),stats.get(k,{}).get('median'))),
                stats.get('desk',{}).get('n',0),stats.get('unclear',{}).get('n',0),server.report_in_days(j.get('communityReview',{})).get('cn'),
                j.get('firstDecisionDays'),j.get('publisherGuidance',{}).get('cn'),a['checked'],a['url']]
    write(out/'ieee-letpub-audit.csv', ['期刊','简称','主 ISSN','全部刊号','新刊计划','核查状态','检索或匹配 ISSN','匹配刊名','LetPub 编号',
          '抽查主帖','可用主帖','案例','首轮 n','首轮中位天数','返修 n','返修中位天数','二轮 n','二轮中位天数','录用 n','全程录用中位天数',
          '等待 n','已观察中位天数（非决定）','桌拒 n','拒稿阶段不明 n','LetPub 概览（阶段未知）','官方首次决定均值（天）','期刊说明','核查日','来源'],map(audit_row,ieee))
    def review_row(j):
        note = j.get('publisherGuidance', {})
        feedback = server.report_in_days(j.get('communityReview', {}))
        examples = j.get('acceptedExamples', {})
        return [j.get('acronym'), j['title'], j['issn'], '是' if j.get('reviewReference') else '否',
                j.get('firstDecisionDays'),j.get('firstDecisionSource'),note.get('cn'),note.get('url'),
                feedback.get('cn'),feedback.get('snapshot'),feedback.get('url'),feedback.get('archive'),
                examples.get('median'), examples.get('n'),examples.get('url'),examples.get('source')]
    write(out/'ieee-review.csv',['简称','期刊','主 ISSN','有审稿参考（含经验）','首次决定均值（天）','统计来源',
          '期刊说明／历史资料（非筛选值）','说明来源','LetPub 经验（阶段未知）','经验快照日','经验来源','历史快照',
          '收稿至录用个例中位数（天，含返修）','样本数','样本来源','署名与许可'],map(review_row, ieee))
    write(out/'ieee-examples.csv', ['期刊','主 ISSN','收稿','录用','收稿至录用（天，含返修）','DOI','来源','署名与许可'],
          ([j['title'],j['issn'],p['received'],p['accepted'],p['days'],p['doi'],j['acceptedExamples']['url'],
            j['acceptedExamples']['source']] for j in ieee for p in j.get('acceptedExamples',{}).get('papers',[])))
    write(out/'ieee-gaps.csv', ['期刊','简称','主 ISSN','期刊链接','已有录用或出版数据不代表审稿时间'],
          ([j['title'],j.get('acronym'),j['issn'],j['url'],j.get('launchWindow') or '缺少审稿参考']
           for j in ieee if not j.get('reviewReference')))
    catalog = server.load_catalog()
    manifest = {k:catalog[k] for k in ('edition','syncedAt','sources','announced')}
    manifest['ieeeReview'] = {
        'journals': len(ieee), 'withReviewReference': sum(bool(j.get('reviewReference')) for j in ieee),
        'journalReviewGuidance': sum(j.get('publisherGuidance',{}).get('stage')=='review' for j in ieee),
        'letpubPosts': sum(j['letpubAudit']['posts'] for j in ieee),
        'letpubAudit': Counter(j['letpubAudit']['status'] for j in ieee),
        'letpubFirstJournals': sum(t['stats']['first']['n'] > 0 for _,t in posts),
        'letpubIncludedPosts': sum(t['includedPosts'] for _,t in posts),
        'letpubStageCounts': {k:sum(t['stats'][k]['n'] for _,t in posts) for k in STAGES},
        'letpubCases': sum(t['caseCount'] for _,t in posts),
        'communityBySnapshot': Counter(j['communityReview']['snapshot'] for j in ieee if 'communityReview' in j),
        'acceptedExamples': sum(j.get('acceptedExamples',{}).get('n',0) for j in ieee),
        'coverage':server.coverage(ieee)['counts']}
    manifest.update(coverage=server.coverage(journals), uniqueIssns=sum(len(j['issns']) for j in journals),
                    decisionOrReview=sum(any(j.get(k) is not None for k in list(server.SPEED_FIELDS)[:2]) for j in journals),
                    sourceCounts=Counter(j['catalogSource'] for j in journals), omittedSourceRows=json.loads(Path('conflicts.json').read_bytes()))
    (out/'coverage.json').write_text(json.dumps(manifest, ensure_ascii=False, indent=2),encoding='utf8')
    print(manifest['coverage'], manifest['decisionOrReview'], manifest['uniqueIssns'])


if __name__ == '__main__':
    main(Path(sys.argv[1]))
