"""Compute independent, descriptive intervals from curated public LetPub posts (offline)."""
from datetime import date
import json
from pathlib import Path
from statistics import mean, median, quantiles


STAGES = {'first': '投稿至首轮决定（修改、重投或有评审意见的拒稿）', 'desk': '桌拒或行政拒稿', 'unclear': '是否外审不明的拒稿',
          'revision': '首轮决定至修回或重投', 'second': '首次修回或重投至下一决定',
          'accept': '初投至录用（含返修及重投）', 'pending': '未见首轮决定：已观察天数',
          'status': '首次报告UR至首轮决定（非外审时长，不含桌拒）'}


def days(a, b):
    if a and b:
        value = (date.fromisoformat(b) - date.fromisoformat(a)).days
        if value < 0:
            raise ValueError((a, b))
        return value


def intervals(c):
    sub, first, revised = c.get('submitted'), c.get('decision'), c.get('returned')
    separate = c['event'] in ('desk', 'unclear')
    if c['event'] == 'pending':
        assert sub and c.get('observed') and not (first or revised or c.get('accepted') or c.get('reportedDays'))
    else:
        assert not c.get('observed') and (first or c.get('reportedDays') or c.get('accepted'))
    dates = [c[k] for k in ('submitted','ur','decision','returned','next','accepted','observed') if k in c]
    assert dates == sorted(dates) and all(date.fromisoformat(v) <= date.fromisoformat(SNAPSHOT) for v in dates)
    values = {c['event'] if separate else 'first': c.get('reportedDays', days(sub, first)),
              'revision': days(first, revised), 'second': days(revised, c.get('next')),
              'accept': days(sub, c.get('accepted')), 'pending': days(sub, c.get('observed')),
              'status': None if separate else days(c.get('ur'), first)}
    return {k:v for k,v in values.items() if v is not None}


def describe(values):
    if not values:
        return {'n':0}
    result = dict(n=len(values), median=median(values), mean=round(mean(values),1),
                  min=min(values), max=max(values))
    if len(values) >= 4:
        q = quantiles(values, n=4, method='inclusive')
        result.update(p25=q[0], p75=q[2])
    return result


SNAPSHOT = '2026-12-28'


def timelines():
    data = json.loads(Path(__file__).with_name('letpub-cases.json').read_bytes())
    for key, group in data.items():
        cases = group['cases']
        assert len(set(c['id'] for c in cases)) == len(cases)
        for c in cases:
            c['days'] = intervals(c)
            assert c['days'], c
        group['stats'] = {k:describe([c['days'][k] for c in cases if k in c['days']]) for k in STAGES}
        group['snapshot'] = SNAPSHOT
        group['includedPosts'] = len({c['id'].rstrip('ab') for c in cases})
        group['caseCount'] = len(cases)
    return data
