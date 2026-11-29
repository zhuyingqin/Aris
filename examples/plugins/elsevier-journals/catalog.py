"""The catalog of every active Elsevier journal, with its research fields.

Two public sources, fetched only when someone asks for a sync:

* Elsevier's own list of active journals on ScienceDirect
  (jnlactive.xlsx: title, ISSN, ScienceDirect link), the authority on which
  journals exist now;
* OpenAlex (api.openalex.org, CC0), for every journal whose host is Elsevier:
  the research topics its papers are classified under, each with its
  subfield, field and domain, plus the two-year mean citedness, h-index,
  article publishing charge and whether it is fully open access.

Review speed is not in either source; it stays with the records the user pastes.
Each request follows polite.py: robots.txt first, and a refusal ends the sync.
"""

import json
import os
import re
import tempfile
import time
import urllib.parse
import zipfile
from datetime import datetime, timezone
from io import BytesIO

import polite

ACTIVE_LIST_URL = "https://www.elsevier.com/__data/promis_misc/sd-content/journals/jnlactive.xlsx"
OPENALEX_SOURCES = "https://api.openalex.org/sources"
ELSEVIER_OPENALEX_ID = "P4310320990"
SELECT = "id,display_name,issn,issn_l,summary_stats,topics,apc_usd,is_oa,is_in_doaj,works_count,homepage_url"
PAGE_SIZE = 200
TOPICS_KEPT = 12
# A field counts for a journal when this share of its classified papers is in it.
FIELD_SHARE = 0.15

# OpenAlex's four domains and 26 fields, with the names Chinese readers use.
DOMAINS_CN = {
    "Physical Sciences": "自然科学与工程", "Life Sciences": "生命科学",
    "Health Sciences": "医学与健康", "Social Sciences": "人文社科",
}
FIELDS_CN = {
    "Agricultural and Biological Sciences": "农业与生物科学", "Arts and Humanities": "艺术与人文",
    "Biochemistry, Genetics and Molecular Biology": "生物化学、遗传与分子生物学",
    "Business, Management and Accounting": "商业、管理与会计", "Chemical Engineering": "化学工程",
    "Chemistry": "化学", "Computer Science": "计算机科学", "Decision Sciences": "决策科学",
    "Dentistry": "口腔医学", "Earth and Planetary Sciences": "地球与行星科学",
    "Economics, Econometrics and Finance": "经济、计量与金融", "Energy": "能源",
    "Engineering": "工程", "Environmental Science": "环境科学", "Health Professions": "健康职业",
    "Immunology and Microbiology": "免疫与微生物", "Materials Science": "材料科学",
    "Mathematics": "数学", "Medicine": "医学", "Neuroscience": "神经科学", "Nursing": "护理",
    "Pharmacology, Toxicology and Pharmaceutics": "药理、毒理与药剂", "Physics and Astronomy": "物理与天文",
    "Psychology": "心理学", "Social Sciences": "社会科学", "Veterinary": "兽医学",
}


def now_iso():
    return datetime.now(timezone.utc).replace(microsecond=0).isoformat()


def issn_key(value):
    text = re.sub(r"[^0-9Xx]", "", str(value or "")).upper()
    return text if len(text) == 8 else None


def fetch(url):
    # Every request goes through polite.py: honest name, robots.txt, stop when refused.
    return polite.get(url)

def read_active_list(raw):
    """Rows of jnlactive.xlsx by column header, read with zipfile alone."""
    book = zipfile.ZipFile(BytesIO(raw))
    shared = []
    if "xl/sharedStrings.xml" in book.namelist():
        text = book.read("xl/sharedStrings.xml").decode("utf-8")
        for item in re.findall(r"<si>(.*?)</si>", text, re.S):
            shared.append("".join(re.findall(r"<t[^>]*>(.*?)</t>", item, re.S)))
    sheet = book.read("xl/worksheets/sheet1.xml").decode("utf-8")
    rows = []
    for row in re.findall(r"<row[^>]*>(.*?)</row>", sheet, re.S):
        cells = {}
        for column, attrs, body in re.findall(r'<c r="([A-Z]+)\d+"([^>]*)>(.*?)</c>', row, re.S):
            inline = re.search(r"<t[^>]*>(.*?)</t>", body, re.S)
            value = re.search(r"<v>(.*?)</v>", body, re.S)
            if inline:
                cells[column] = inline.group(1)
            elif value and 't="s"' in attrs:
                cells[column] = shared[int(value.group(1))]
            elif value:
                cells[column] = value.group(1)
        rows.append(cells)
    if not rows:
        return []
    header = {column: unescape(name).strip().lower() for column, name in rows[0].items()}
    out = []
    for cells in rows[1:]:
        record = {header.get(column, column): unescape(value).strip() for column, value in cells.items()}
        if record.get("full title"):
            out.append(record)
    return out


def unescape(text):
    return (str(text).replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
            .replace("&quot;", '"').replace("&apos;", "'"))


def openalex_pages(progress):
    # Numbered pages: OpenAlex wants an API key for cursor paging, not for these
    # (up to 10 000 results, twice what Elsevier hosts).
    page = 1
    while True:
        query = urllib.parse.urlencode({
            "filter": f"host_organization_lineage:{ELSEVIER_OPENALEX_ID},type:journal",
            "per-page": PAGE_SIZE, "page": page, "select": SELECT, "sort": "works_count:desc",
        })
        data = json.loads(fetch(f"{OPENALEX_SOURCES}?{query}").decode("utf-8"))
        results = data.get("results") or []
        total = (data.get("meta") or {}).get("count") or 0
        progress(f"OpenAlex {min(page * PAGE_SIZE, total)}/{total}")
        yield from results
        if not results or page * PAGE_SIZE >= total or page >= 50:
            break
        page += 1


def classify(topics):
    """A journal's topics, subfields, fields and domains, weighted by how many of its papers each covers."""
    total = sum(topic.get("count") or 0 for topic in topics) or 1
    weights = {"subfield": {}, "field": {}, "domain": {}}
    for topic in topics:
        share = (topic.get("count") or 0) / total
        for level in weights:
            name = (topic.get(level) or {}).get("display_name")
            if name:
                weights[level][name] = weights[level].get(name, 0) + share
    ranked = {level: sorted(values.items(), key=lambda item: -item[1]) for level, values in weights.items()}
    fields = [name for name, share in ranked["field"] if share >= FIELD_SHARE] or [name for name, _ in ranked["field"][:1]]
    return {
        "topics": [topic["display_name"] for topic in topics[:TOPICS_KEPT] if topic.get("display_name")],
        # How much of the journal each kept topic is, for ranking a search.
        "topicShares": [round((topic.get("count") or 0) / total, 3) for topic in topics[:TOPICS_KEPT] if topic.get("display_name")],
        "subfields": [name for name, share in ranked["subfield"] if share >= 0.08][:6] or [name for name, _ in ranked["subfield"][:2]],
        "fields": fields,
        "domains": [name for name, share in ranked["domain"] if share >= FIELD_SHARE] or [name for name, _ in ranked["domain"][:1]],
        "primaryField": ranked["field"][0][0] if ranked["field"] else None,
    }


def sync(data_dir, progress=lambda message: None):
    """Download both sources and write the catalog; returns what it holds."""
    progress("Elsevier active journal list")
    active = read_active_list(fetch(ACTIVE_LIST_URL))
    journals = {}
    for row in active:
        key = issn_key(row.get("unformatted issn") or row.get("issn"))
        if not key:
            continue
        journals[key] = {
            "title": row["full title"],
            "issn": row.get("issn") or f"{key[:4]}-{key[4:]}",
            "url": row.get("shortcut url") or f"https://www.sciencedirect.com/science/journal/{key}",
            "issns": [key],
        }
    by_issn = {}
    for key, journal in journals.items():
        by_issn[key] = key
    matched = 0
    for source in openalex_pages(progress):
        keys = [issn_key(value) for value in (source.get("issn") or []) + [source.get("issn_l")]]
        hit = next((by_issn[key] for key in keys if key and key in by_issn), None)
        if hit is None:
            continue
        journal = journals[hit]
        if journal.get("openalex"):
            continue
        matched += 1
        stats = source.get("summary_stats") or {}
        journal.update(classify(source.get("topics") or []))
        journal.update({
            "openalex": source.get("id"),
            "meanCitedness2y": round(stats["2yr_mean_citedness"], 2) if stats.get("2yr_mean_citedness") is not None else None,
            "hIndex": stats.get("h_index"),
            "worksCount": source.get("works_count"),
            "apcUsd": source.get("apc_usd"),
            "goldOpenAccess": bool(source.get("is_oa") or source.get("is_in_doaj")),
            "homepage": source.get("homepage_url"),
        })
        journal["issns"] = sorted({k for k in keys if k} | set(journal["issns"]))
    catalog = {
        "schema": 1,
        "reviewSpeedSource": speed_source_status(),
        "syncedAt": now_iso(),
        "sources": {"activeList": ACTIVE_LIST_URL, "openalex": OPENALEX_SOURCES},
        "counts": {"journals": len(journals), "withFields": matched},
        "journals": journals,
    }
    path = os.path.join(data_dir, "elsevier-catalog.json")
    os.makedirs(data_dir, exist_ok=True)
    fd, temporary = tempfile.mkstemp(dir=data_dir, prefix=".catalog-", suffix=".json")
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        json.dump(catalog, handle, ensure_ascii=False)
    os.replace(temporary, path)
    return catalog


def load(data_dir):
    path = os.path.join(data_dir, "elsevier-catalog.json")
    if not os.path.exists(path):
        return None
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


SPEED_SOURCE = "https://www.sciencedirect.com/journal/applied-energy"


def speed_source_status():
    """Whether ScienceDirect lets this plugin read journal pages (where review speed is), by its robots.txt."""
    checked = now_iso()
    try:
        ok, why = polite.allowed(SPEED_SOURCE)
    except polite.Refused as exc:
        return {"host": "www.sciencedirect.com", "allowed": False, "reason": exc.reason, "checkedAt": checked}
    except Exception as exc:  # Unreachable is not a yes.
        return {"host": "www.sciencedirect.com", "allowed": False, "reason": f"robots.txt unreadable: {exc}", "checkedAt": checked}
    return {"host": "www.sciencedirect.com", "allowed": ok, "reason": why, "checkedAt": checked}
