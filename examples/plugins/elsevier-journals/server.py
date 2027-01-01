"""Elsevier journal submission facts, kept on this computer for the agent to look up.

A stdio MCP server using only the Python standard library. It keeps one small
database of Elsevier journals (review speed, impact, open access, links) in the
plugin's data directory, so that when the user asks where to submit, the agent
can ask this plugin for the numbers instead of guessing them.

Where the facts come from:
* the catalog (catalog.py): every active Elsevier journal from Elsevier's own
  list, with research fields, topics and impact figures from OpenAlex,
  downloaded when the user or the agent asks for a sync;
* review speed: the metrics block of each journal's ScienceDirect page. That
  site refuses automated requests and reserves text and data mining, so this
  server never fetches it; the figures arrive as text the user pasted, CSV or
  fields, and every record keeps where and when it came from.

Diagnostics go to stderr only; stdout carries the protocol.
"""

import csv
import io
import json
import math
import os
import re
import sys
import tempfile
import unicodedata
from datetime import date

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import catalog  # noqa: E402  (the package directory is not on the path by itself)
import polite  # noqa: E402

SERVER_NAME = "elsevier"
SERVER_VERSION = "0.4.0"
STALE_DAYS = 365

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.environ.get("SOMNIQ_PLUGIN_ROOT") or HERE
DATA = os.environ.get("SOMNIQ_PLUGIN_DATA") or os.getcwd()
DB_PATH = os.path.join(DATA, "elsevier-journals.json")
SEED_PATH = os.path.join(ROOT, "data", "seed.json")

# The speed metrics a ScienceDirect journal page shows, in days.
SPEED_FIELDS = {
    "firstDecisionDays": "Submission to first decision",
    "decisionAfterReviewDays": "Submission to decision after review",
    "acceptanceDays": "Submission to acceptance",
    "onlinePublicationDays": "Acceptance to online publication",
}
NUMBER_FIELDS = {
    "impactFactor": "Impact factor",
    "fiveYearImpactFactor": "5-year impact factor",
    "citeScore": "CiteScore",
    "acceptanceRatePercent": "Acceptance rate (%)",
    "apcUsd": "Article publishing charge (USD)",
}
TEXT_FIELDS = {
    "issn": "ISSN (print or online)",
    "url": "Journal page URL",
    "openAccess": "Access model: gold (fully open access), hybrid, or subscription",
    "subjects": "Subject areas, comma separated",
    "scope": "One or two sentences on what the journal publishes",
    "notes": "Anything else worth knowing when submitting",
}
ALL_FIELDS = list(SPEED_FIELDS) + list(NUMBER_FIELDS) + list(TEXT_FIELDS)

# Labels as ScienceDirect shows them, in English and as browsers translate them.
# Longer, more specific phrases come first so "acceptance to online publication"
# is never read as "submission to acceptance".
LABELS = [
    ("onlinePublicationDays", [
        "acceptance to online publication", "accepted to online publication",
        "被在线出版物接收", "接受至在线出版", "接受到在线出版", "录用至在线出版", "录用到在线出版", "接收至在线出版",
        "接受后在线出版", "在线出版",
    ]),
    ("decisionAfterReviewDays", [
        "submission to decision after review", "decision after review",
        "提交审查后的决定", "提交至审稿后决定", "提交到审稿后决定", "审稿后决定", "审查后的决定", "审查后决定",
    ]),
    ("firstDecisionDays", [
        "submission to first decision", "first decision",
        "提交至第一决定", "提交到第一决定", "提交至首次决定", "提交到首次决定", "第一决定", "首次决定", "初审决定",
    ]),
    ("acceptanceDays", [
        "submission to acceptance", "提交接受", "提交至接受", "提交到接受", "提交至录用", "提交到录用", "投稿至录用",
    ]),
    ("fiveYearImpactFactor", ["5-year impact factor", "five-year impact factor", "5 年影响因子", "5年影响因子", "五年影响因子"]),
    ("impactFactor", ["impact factor", "影响因子"]),
    ("citeScore", ["citescore", "引用分数"]),
    ("acceptanceRatePercent", ["acceptance rate", "录用率", "接受率", "录取率"]),
]

NUMBER = r"(\d+(?:[.,]\d+)?)"
DAYS = re.compile(NUMBER + r"\s*(days?|天|日|weeks?|周|星期|months?|个月|月)?", re.IGNORECASE)


def today():
    return date.today().isoformat()


def key_of(title):
    """A journal's identity: its title without case, accents, punctuation or a leading 'the'."""
    text = unicodedata.normalize("NFKD", str(title)).encode("ascii", "ignore").decode().lower()
    text = text.replace("&", " and ")
    text = re.sub(r"[^a-z0-9]+", " ", text).strip()
    return re.sub(r"^the ", "", text)


def slug_from_url(url):
    match = re.search(r"sciencedirect\.com/journal/([a-z0-9-]+)", str(url or ""), re.IGNORECASE)
    return match.group(1).lower() if match else None


def title_from_slug(slug):
    small = {"and", "of", "in", "for", "the", "on", "a", "an", "to", "with"}
    words = slug.split("-")
    return " ".join(w if (i and w in small) else w[:1].upper() + w[1:] for i, w in enumerate(words))


# ── Storage ────────────────────────────────────────────────────────────────
#
# Two files in the plugin's data directory: the catalog every sync rewrites
# (catalog.py) and the user's own records (review speed and anything else they
# gave), which a sync never touches. A journal is the two merged, the user's
# figures on top.

_catalog_cache = {"mtime": None, "value": None}


def load():
    if os.path.exists(DB_PATH):
        with open(DB_PATH, encoding="utf-8") as handle:
            return json.load(handle)
    database = {"schema": 1, "journals": {}}
    if os.path.exists(SEED_PATH):
        with open(SEED_PATH, encoding="utf-8") as handle:
            for record in json.load(handle).get("journals", []):
                database["journals"][key_of(record["title"])] = record
    save(database)
    return database


def save(database):
    os.makedirs(DATA, exist_ok=True)
    fd, temporary = tempfile.mkstemp(dir=DATA, prefix=".journals-", suffix=".json")
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        json.dump(database, handle, ensure_ascii=False, indent=2, sort_keys=True)
    os.replace(temporary, DB_PATH)


def load_catalog():
    path = os.path.join(DATA, "elsevier-catalog.json")
    try:
        mtime = os.path.getmtime(path)
    except OSError:
        return None
    if _catalog_cache["mtime"] != mtime:
        _catalog_cache.update(mtime=mtime, value=catalog.load(DATA))
    return _catalog_cache["value"]


def journals():
    """Every journal: the catalog's, then records the catalog does not know, each merged with the user's figures."""
    database = load()
    records = dict(database["journals"])
    by_issn, by_title = {}, {}
    for key, record in records.items():
        issn = catalog.issn_key(record.get("issn"))
        if issn:
            by_issn[issn] = key
        by_title[key_of(record["title"])] = key
    merged, claimed = [], set()
    listed = (load_catalog() or {}).get("journals", {})
    for entry in listed.values():
        own = next((by_issn[i] for i in entry.get("issns", []) if i in by_issn), None) or by_title.get(key_of(entry["title"]))
        journal = dict(entry)
        if own:
            claimed.add(own)
            mine = records[own]
            for field, value in mine.items():
                if value not in (None, "") and field not in ("title",):
                    # The user's link to the journal page beats the catalog's ISSN link.
                    journal[field] = value
            journal["recordKey"] = own
        journal["inCatalog"] = True
        merged.append(journal)
    for key, record in records.items():
        if key not in claimed:
            merged.append({**record, "recordKey": key, "inCatalog": False})
    return merged


def find(query, everything=None):
    """The journal a title, ISSN or ScienceDirect URL names, or the closest titles when none does."""
    query = str(query or "").strip()
    if not query:
        raise ValueError("Name the journal: a title, an ISSN or its ScienceDirect URL.")
    everything = everything if everything is not None else journals()
    slug = slug_from_url(query)
    issn = catalog.issn_key(query) or catalog.issn_key(re.sub(r".*/science/journal/", "", query))
    for journal in everything:
        if slug and slug_from_url(journal.get("url")) == slug:
            return journal, []
        if issn and (issn in journal.get("issns", []) or catalog.issn_key(journal.get("issn")) == issn):
            return journal, []
    wanted = key_of(title_from_slug(slug) if slug else query)
    for journal in everything:
        if key_of(journal["title"]) == wanted:
            return journal, []
    words = set(wanted.split())
    scored = []
    for journal in everything:
        title_words = set(key_of(journal["title"]).split())
        overlap = len(words & title_words)
        if overlap:
            scored.append((overlap / max(len(words), len(title_words)), journal["title"]))
    scored.sort(reverse=True)
    return None, [title for _, title in scored[:5]]


def age_days(record):
    try:
        return (date.today() - date.fromisoformat(str(record.get("updatedAt", ""))[:10])).days
    except ValueError:
        return None


CATALOG_FIELDS = ["primaryField", "fields", "subfields", "domains", "topics", "meanCitedness2y", "hIndex", "worksCount", "apcUsd", "goldOpenAccess", "homepage"]


def present(journal, brief=False):
    """A journal as the agent reads it: values, how old the user's figures are and what is missing."""
    shown = {"title": journal["title"]}
    for field in ALL_FIELDS + CATALOG_FIELDS:
        value = journal.get(field)
        if value not in (None, "", []):
            shown[field] = value[:4] if brief and isinstance(value, list) else value
    if any(journal.get(field) is not None for field in SPEED_FIELDS):
        shown["speedRecordedAt"] = journal.get("updatedAt")
        shown["speedSource"] = journal.get("source")
        age = age_days(journal)
        if age is not None and age > STALE_DAYS:
            shown["warning"] = f"The review-speed figures are {age} days old; ScienceDirect updates them. Say so, or ask the user for the current page."
    else:
        shown["speed"] = "not recorded"
    if journal.get("meanCitedness2y") is not None:
        shown["meanCitedness2yNote"] = "OpenAlex two-year mean citedness, an impact-factor-like figure; not the Clarivate impact factor"
    return shown


def facets(rows):
    """Counts by domain, field and subfield, for the browse page."""
    counts = {"domains": {}, "fields": {}, "subfields": {}}
    for row in rows:
        for level in counts:
            for name in row.get(level, []):
                counts[level][name] = counts[level].get(name, 0) + 1
    return {level: sorted(({"name": name, "count": n} for name, n in values.items()), key=lambda item: -item["count"]) for level, values in counts.items()}


def catalog_state():
    listed = load_catalog()
    if not listed:
        return {"synced": False, "hint": "The full Elsevier catalog has not been downloaded on this computer yet: call elsevier_catalog_sync (about half a minute)."}
    return {"synced": True, "syncedAt": listed.get("syncedAt"), **listed.get("counts", {})}


# ── Reading pasted text ────────────────────────────────────────────────────


def to_days(value, unit):
    number = float(value.replace(",", "."))
    unit = (unit or "").lower()
    if unit.startswith("week") or unit in ("周", "星期"):
        number *= 7
    elif unit.startswith("month") or unit in ("个月", "月"):
        number *= 30.4
    return round(number)


def parse_metrics(text):
    """The metrics in text copied from a journal's ScienceDirect page, in English or translated.

    The page prints each value next to its label, the value usually first
    ("54 days" then "Submission to decision after review"); a copy may put
    them on one line or the other way round. Each label takes the value on its
    own line, else the line just before it, else the line just after it.
    """
    lines = [re.sub(r"\s+", " ", line).strip() for line in re.split(r"[\r\n;；|]+", str(text))]
    lines = [line for line in lines if line]
    lowered = [line.lower() for line in lines]
    found, used = {}, set()

    def value_in(index, field, label=None):
        if index < 0 or index >= len(lines) or (label is None and index in used):
            return None
        line = lines[index]
        if label is not None:
            line = re.sub(re.escape(label), " ", line, flags=re.IGNORECASE)
        # A line that is itself another label holds no value for this one.
        if label is None and any(any(o in line.lower() for o in others) for _, others in LABELS):
            return None
        if field in SPEED_FIELDS:
            match = DAYS.search(line)
            return to_days(match.group(1), match.group(2)) if match else None
        numbers = [float(n.replace(",", ".")) for n in re.findall(NUMBER, line)]
        # "Impact factor (2024) 10.1": the year is not the value.
        values = [n for n in numbers if not (n.is_integer() and 1990 <= n <= 2100)] or numbers
        return values[0] if values else None

    def label_at(index):
        line = lowered[index]
        for field, labels in LABELS:
            label = next((label for label in labels if label in line), None)
            if label is not None:
                return field, label
        return None

    labelled = [(index, label_at(index)) for index in range(len(lines))]
    labelled = [(index, hit) for index, hit in labelled if hit]
    # The page prints values before or after their labels, the same way throughout.
    before = bool(labelled) and labelled[0][0] > 0 and label_at(labelled[0][0] - 1) is None         and re.search(r"\d", lines[labelled[0][0] - 1]) is not None
    for index, (field, label) in labelled:
        if field in found:
            continue
        near = (index - 1, index + 1) if before else (index + 1, index - 1)
        for candidate, own in ((index, label), (near[0], None), (near[1], None)):
            value = value_in(candidate, field, own)
            if value is not None:
                found[field] = value
                used.update({index, candidate})
                break

    issn = re.search(r"\b(\d{4}-\d{3}[\dXx])\b", str(text))
    if issn:
        found["issn"] = issn.group(1).upper()
    url = re.search(r"https?://www\.sciencedirect\.com/journal/[a-z0-9-]+", str(text), re.IGNORECASE)
    if url:
        found["url"] = url.group(0)
    return found


def clean_fields(fields):
    cleaned = {}
    for field, value in (fields or {}).items():
        if field not in ALL_FIELDS:
            raise ValueError(f"Unknown field {field}; use one of {', '.join(ALL_FIELDS)}")
        if value in (None, ""):
            continue
        if field in SPEED_FIELDS:
            cleaned[field] = int(round(float(value)))
        elif field in NUMBER_FIELDS:
            cleaned[field] = float(value)
        elif field == "subjects" and isinstance(value, list):
            cleaned[field] = ", ".join(str(item) for item in value)
        else:
            cleaned[field] = str(value).strip()
    return cleaned


def upsert(database, journal, fields, source):
    """Save the user's figures for a journal, bound to the catalog entry by ISSN when there is one."""
    found, _ = find(journal)
    key = found.get("recordKey") if found else None
    if found and not key:
        key = key_of(found["title"])
        record = {"title": found["title"], "issn": found.get("issn")}
    elif key:
        record = dict(database["journals"].get(key) or {"title": found["title"]})
    else:
        slug = slug_from_url(journal)
        title = title_from_slug(slug) if slug else str(journal).strip()
        key, record = key_of(title), {"title": title}
        if slug:
            record["url"] = f"https://www.sciencedirect.com/journal/{slug}"
    changed = {field: value for field, value in fields.items() if record.get(field) != value}
    record.update(fields)
    record["updatedAt"] = today()
    record["source"] = source
    database["journals"][key] = record
    return record, changed


# ── Tools ──────────────────────────────────────────────────────────────────


def tool_sync(arguments):
    try:
        listed = catalog.sync(DATA, lambda message: print(message, file=sys.stderr, flush=True))
    except polite.Refused as exc:
        # A site said no: report it as the answer, keep the last catalog, try nothing else.
        return {"synced": False, "refused": exc.reason, "url": exc.url, "catalog": catalog_state(),
                "note": "The sync stopped at the first refusal and will not work around it. Tell the user which site refused."}
    _catalog_cache["mtime"] = None
    return {"synced": True, "syncedAt": listed["syncedAt"], **listed["counts"],
            "reviewSpeedSource": listed.get("reviewSpeedSource"),
            "note": "Review speed is not in these sources; it stays as recorded by the user."}


def tool_fetch_speed(arguments):
    """Read one journal's review speed from its ScienceDirect page, only if ScienceDirect allows it."""
    journal, near = find(arguments.get("journal"))
    if journal is None:
        raise ValueError(f"No such journal. Closest: {', '.join(near) or 'none'}")
    slug = slug_from_url(journal.get("url")) or re.sub(r"[^a-z0-9]+", "-", key_of(journal["title"])).strip("-")
    url = f"https://www.sciencedirect.com/journal/{slug}"
    try:
        body = polite.get(url)
    except polite.Refused as exc:
        return {"journal": journal["title"], "fetched": False, "refused": exc.reason, "url": url,
                "nextStep": "ScienceDirect does not allow this plugin to read the page. Do not try another way; ask the user to open it and paste the metrics block, then call elsevier_journal_record."}
    text = re.sub(r"<script.*?</script>|<style.*?</style>", " ", body.decode("utf-8", "replace"), flags=re.S | re.I)
    text = re.sub(r"<[^>]+>", "\n", text)
    fields = {f: v for f, v in parse_metrics(text).items() if f in SPEED_FIELDS or f in NUMBER_FIELDS}
    if not fields:
        return {"journal": journal["title"], "fetched": True, "found": False, "url": url}
    database = load()
    record, changed = upsert(database, journal["title"], fields, f"fetched from {url}")
    save(database)
    return {"journal": journal["title"], "fetched": True, "saved": present(find(journal["title"])[0] or record), "changed": sorted(changed)}


def tool_lookup(arguments):
    everything = journals()
    queries = arguments.get("journals") or [arguments.get("journal")]
    answers = []
    for query in queries:
        journal, near = find(query, everything)
        if journal:
            answers.append(present(journal))
        else:
            answers.append({
                "query": query,
                "found": False,
                "closest": near,
                "nextStep": "Not an active Elsevier journal on this computer's list (or the list was not downloaded). Do not estimate its figures. Check the name, or sync the catalog; for review speed ask the user to paste the journal's ScienceDirect metrics block, then call elsevier_journal_record.",
            })
    return {"journals": answers, "catalog": catalog_state()}


def resolve_field(name, table):
    """An OpenAlex field or domain from its English or Chinese name."""
    if not name:
        return None
    text = str(name).strip()
    for english, chinese in table.items():
        if text.lower() == english.lower() or text == chinese:
            return english
    return text


def words_of(text):
    return [word for word in key_of(text).split() if len(word) > 2 and word not in {"and", "the", "for", "with"}]


def has_speed(journal):
    return any(journal.get(field) is not None for field in SPEED_FIELDS)


def matching(everything, arguments):
    """The journals the filters keep (every argument but the search words)."""
    domain = resolve_field(arguments.get("domain"), catalog.DOMAINS_CN)
    field = resolve_field(arguments.get("field"), catalog.FIELDS_CN)
    subfield = str(arguments.get("subfield") or "").strip().lower()
    limits = {
        "firstDecisionDays": arguments.get("maxFirstDecisionDays"),
        "decisionAfterReviewDays": arguments.get("maxDecisionAfterReviewDays"),
        "acceptanceDays": arguments.get("maxAcceptanceDays"),
    }
    minimum = arguments.get("minMeanCitedness")
    gold = arguments.get("goldOpenAccess")
    speed_only = arguments.get("speedRecorded")
    speed_missing = arguments.get("speedMissing")
    candidates = []
    for journal in everything:
        if domain and domain not in journal.get("domains", []):
            continue
        if field and field not in journal.get("fields", []) and field != journal.get("primaryField"):
            continue
        if subfield and not any(subfield == name.lower() for name in journal.get("subfields", [])):
            continue
        if any(limit is not None and (journal.get(f) is None or journal[f] > limit) for f, limit in limits.items()):
            continue
        if minimum is not None and (journal.get("meanCitedness2y") is None or journal["meanCitedness2y"] < minimum):
            continue
        if gold is not None and bool(journal.get("goldOpenAccess")) != bool(gold):
            continue
        if speed_only and journal.get("acceptanceDays") is None and journal.get("firstDecisionDays") is None:
            continue
        if speed_missing and has_speed(journal):
            continue
        candidates.append(journal)
    return candidates


def tool_search(arguments):
    everything = journals()
    words = words_of(arguments.get("text", ""))
    raw_text = str(arguments.get("text") or "")
    if raw_text.strip() and not words:
        return {"matches": [], "total": 0, "offset": 0, "catalog": catalog_state(),
                "hint": "Research topics are in English: search with English words (e.g. 'lithium battery' rather than '锂电池')."}
    candidates = matching(everything, arguments)
    rows = []
    if words:
        # Rare words count most ("protein" over "design"), research topics more
        # than titles, and a journal that covers more of the words comes first.
        texts = []
        for journal in everything:
            texts.append((
                key_of(" ".join(journal.get("topics", []))),
                key_of(journal["title"]),
                key_of(" ".join(journal.get("subfields", []) + journal.get("fields", []) + [str(journal.get(f, "")) for f in ("subjects", "scope", "notes")])),
            ))
        idf = {}
        for word in words:
            df = sum(1 for parts in texts if any(word in part for part in parts))
            idf[word] = math.log((len(texts) + 1) / (df + 1)) + 0.1
        for journal in candidates:
            shares = journal.get("topicShares") or []
            topic_keys = [key_of(name) for name in journal.get("topics", [])]
            title = key_of(journal["title"])
            areas = key_of(" ".join(journal.get("subfields", []) + journal.get("fields", []) + [str(journal.get(f, "")) for f in ("subjects", "scope", "notes")]))
            score, covered = 0.0, 0
            for word in words:
                # A topic counts by how much of the journal it is.
                topical = sum(1.0 + 10.0 * (shares[i] if i < len(shares) else 0.02) for i, topic in enumerate(topic_keys) if word in topic)
                weight = topical + 1.0 * (word in title) + 0.5 * (word in areas)
                if weight:
                    covered += 1
                    score += idf[word] * weight
            if covered:
                rows.append((score * (covered / len(words)) ** 2, journal))
    else:
        rows = [(0, journal) for journal in candidates]
    sort_by = arguments.get("sortBy") or ("relevance" if words else "meanCitedness2y")
    if sort_by == "relevance":
        rows.sort(key=lambda item: (-item[0], -(item[1].get("meanCitedness2y") or 0)))
    elif sort_by == "title":
        rows.sort(key=lambda item: key_of(item[1]["title"]))
    else:
        descending = sort_by in ("meanCitedness2y", "hIndex", "impactFactor", "citeScore", "worksCount")
        rows.sort(key=lambda item: (item[1].get(sort_by) is None,
                                    -(item[1].get(sort_by) or 0) if descending else (item[1].get(sort_by) or 0)))
    offset = max(0, int(arguments.get("offset") or 0))
    limit = max(1, min(int(arguments.get("limit") or 20), 100))
    found = [journal for _, journal in rows]
    reply = {
        "matches": [present(journal, brief=True) for journal in found[offset:offset + limit]],
        "total": len(found),
        "offset": offset,
        "catalog": catalog_state(),
    }
    if arguments.get("facets"):
        # Facets of everything the other filters keep, so the page can narrow step by step.
        reply["facets"] = facets(found)
    return reply


MAX_ITEMS = 5000


def item_key(journal):
    """A journal's stable key: its first ISSN, else its title."""
    issns = journal.get("issns") or []
    return catalog.issn_key(journal.get("issn")) or (issns[0] if issns else None) or journal["title"]


def tool_catalog_items(arguments):
    """Journals as a work list: one compact row each, for a bulk job or a table."""
    everything = journals()
    rows = sorted(matching(everything, arguments), key=lambda journal: key_of(journal["title"]))
    limit = max(1, min(int(arguments.get("limit") or MAX_ITEMS), MAX_ITEMS))
    items = []
    for journal in rows[:limit]:
        item = {"key": item_key(journal), "title": journal["title"]}
        for field in ("issn", "url", "homepage", "primaryField"):
            if journal.get(field) not in (None, ""):
                item[field] = journal[field]
        if journal.get("issns"):
            item["issns"] = journal["issns"]
        item["speedRecorded"] = has_speed(journal)
        items.append(item)
    reply = {"items": items, "total": len(rows), "catalog": catalog_state()}
    if len(rows) > limit:
        reply["truncated"] = f"Only the first {limit} of {len(rows)}; narrow the filters."
    return reply


def tool_fields(arguments):
    everything = journals()
    counted = facets(everything)
    return {
        "domains": [{**item, "cn": catalog.DOMAINS_CN.get(item["name"])} for item in counted["domains"]],
        "fields": [{**item, "cn": catalog.FIELDS_CN.get(item["name"])} for item in counted["fields"]],
        "subfields": counted["subfields"],
        "catalog": catalog_state(),
    }


def tool_record(arguments):
    journal = arguments.get("journal") or ""
    text = arguments.get("text") or ""
    fields = parse_metrics(text) if text else {}
    if not journal:
        journal = fields.get("url") or fields.get("issn") or ""
    fields.update(clean_fields(arguments.get("fields")))
    if not journal:
        raise ValueError("Name the journal (title, ISSN or ScienceDirect URL).")
    if not fields:
        raise ValueError("Found no figures in that text. Pass the journal page's metrics block as text, or the values as fields.")
    database = load()
    source = str(arguments.get("source") or ("pasted from the journal's ScienceDirect page" if text else "entered")).strip()
    record, changed = upsert(database, journal, fields, source)
    save(database)
    saved, _ = find(record.get("issn") or record["title"])
    return {"saved": present(saved or record), "changed": sorted(changed), "readFromText": sorted(parse_metrics(text)) if text else []}


def tool_import_csv(arguments):
    """Many journals at once: a header row naming `title` and any of the fields."""
    reader = csv.DictReader(io.StringIO(str(arguments.get("csv") or "").lstrip("﻿")))
    if not reader.fieldnames or "title" not in [name.strip() for name in reader.fieldnames]:
        raise ValueError(f"The first row must name the columns, including title; others may be {', '.join(ALL_FIELDS)}.")
    database = load()
    source = str(arguments.get("source") or "imported CSV").strip()
    saved, skipped = 0, []
    for number, row in enumerate(reader, start=2):
        row = {(key or "").strip(): (value or "").strip() for key, value in row.items()}
        title = row.pop("title", "")
        if not title:
            skipped.append(f"row {number}: no title")
            continue
        try:
            fields = clean_fields({key: value for key, value in row.items() if key in ALL_FIELDS})
        except ValueError as exc:
            skipped.append(f"row {number}: {exc}")
            continue
        upsert(database, row.get("issn") or title, fields, source)
        saved += 1
    save(database)
    return {"saved": saved, "skipped": skipped}


def tool_list(arguments):
    """The user's own records (review speed and the like), not the whole catalog."""
    rows = [present(journal) for journal in journals() if journal.get("recordKey")]
    return {"journals": sorted(rows, key=lambda row: row["title"]), "catalog": catalog_state()}


def tool_remove(arguments):
    journal, near = find(arguments.get("journal"))
    if journal is None or not journal.get("recordKey"):
        raise ValueError(f"No figures recorded for that journal. Closest: {', '.join(near) or 'none'}")
    database = load()
    database["journals"].pop(journal["recordKey"], None)
    save(database)
    return {"removed": journal["title"], "note": "Only the figures you recorded were removed; the journal stays in the catalog."}


JOURNAL_ARG = {"type": "string", "description": "Journal title, ISSN, or ScienceDirect URL."}
FIELD_PROPS = {
    **{field: {"type": "number", "description": f"{label}, in days."} for field, label in SPEED_FIELDS.items()},
    **{field: {"type": "number", "description": label} for field, label in NUMBER_FIELDS.items()},
    **{field: {"type": "string", "description": label} for field, label in TEXT_FIELDS.items()},
}
FILTER_PROPS = {
    "domain": {"type": "string"},
    "field": {"type": "string"},
    "subfield": {"type": "string"},
    "goldOpenAccess": {"type": "boolean"},
    "minMeanCitedness": {"type": "number", "description": "Minimum OpenAlex two-year mean citedness."},
    "speedRecorded": {"type": "boolean", "description": "Only journals with recorded review speed."},
    "speedMissing": {"type": "boolean", "description": "Only journals without any recorded review speed."},
    "maxFirstDecisionDays": {"type": "number"},
    "maxDecisionAfterReviewDays": {"type": "number"},
    "maxAcceptanceDays": {"type": "number"},
}
SORTS = ["relevance", "meanCitedness2y", "hIndex", "worksCount", "apcUsd", "title"] + list(SPEED_FIELDS) + ["impactFactor", "citeScore"]

TOOLS = {
    "elsevier_journal_search": {
        "description": "Find active Elsevier journals for a manuscript among all of them (about 3,500): by research direction in English words matched against each journal's OpenAlex topics, subfields and title (e.g. 'protein design diffusion model'), by field or domain (English OpenAlex names or Chinese, e.g. 'Energy' / '能源'; list them with elsevier_journal_fields), by subfield, gold open access, two-year mean citedness, and, where the user recorded them, review-speed limits. Returns journals with fields, topics, OpenAlex impact figures, APC and any recorded review speed. Shortlist with this, then look up the ones you name.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "text": {"type": "string", "description": "Research direction in English words."},
                **FILTER_PROPS,
                "sortBy": {"type": "string", "enum": SORTS},
                "limit": {"type": "integer", "minimum": 1, "maximum": 100},
                "offset": {"type": "integer", "minimum": 0},
                "facets": {"type": "boolean", "description": "Also count the matches by domain, field and subfield."},
            },
            "additionalProperties": False,
        },
        "handler": tool_search,
    },
    "elsevier_journal_lookup": {
        "description": "Before naming an Elsevier journal in advice, look it up: its fields and research topics, OpenAlex impact figures, APC, open access, link, and the review speed the user recorded from its ScienceDirect page (days to first decision, to decision after review, to acceptance, and acceptance to online publication) with the date. Takes one journal or a list. Missing figures are missing: never estimate them.",
        "inputSchema": {
            "type": "object",
            "properties": {"journal": JOURNAL_ARG, "journals": {"type": "array", "items": JOURNAL_ARG, "maxItems": 30}},
            "additionalProperties": False,
        },
        "handler": tool_lookup,
    },
    "elsevier_catalog_items": {
        "description": "Every catalog journal the filters keep, as a work list: one compact row each (key = first ISSN, title, ISSN, link, primary field, whether review speed is recorded), sorted by title, up to 5,000. Use it as the items of a bulk job (JobStart itemsFromPluginTool with itemsPath 'items' and keyField 'key'), e.g. speedMissing: true for the journals still without review speed. For advice, search instead.",
        "inputSchema": {
            "type": "object",
            "properties": {**FILTER_PROPS, "limit": {"type": "integer", "minimum": 1, "maximum": MAX_ITEMS}},
            "additionalProperties": False,
        },
        "handler": tool_catalog_items,
    },
    "elsevier_journal_fields": {
        "description": "The domains, fields (with Chinese names) and subfields the Elsevier journals cover, with how many journals each has. Use it to turn the user's area into a field or subfield for elsevier_journal_search.",
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False},
        "handler": tool_fields,
    },
    "elsevier_catalog_sync": {
        "description": "Download the list of every active Elsevier journal (Elsevier's own list) and their research fields and impact figures (OpenAlex), about half a minute. Needed once before searching, then now and then to stay current; the user's recorded review speed is kept.",
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False},
        "handler": tool_sync,
    },
    "elsevier_journal_fetch_speed": {
        "description": "Try to read one journal's review speed from its ScienceDirect page. The plugin first reads ScienceDirect's robots.txt and stops if it is not allowed (as of late 2026 ScienceDirect disallows all but named search engines, so expect refused). A refusal is the answer: never retry another way; ask the user to paste the page's metrics instead.",
        "inputSchema": {"type": "object", "properties": {"journal": JOURNAL_ARG}, "required": ["journal"], "additionalProperties": False},
        "handler": tool_fetch_speed,
    },
    "elsevier_journal_record": {
        "description": "Save one journal's review speed or other figures the user gave. Pass the metrics block exactly as copied from its ScienceDirect page as `text` (English or browser-translated, e.g. '54天 提交审查后的决定'); it is read for the four review-speed figures, impact factor, CiteScore, acceptance rate, ISSN and URL. Values you were told directly go in `fields`. The reply lists what was read so you can check it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "journal": JOURNAL_ARG,
                "text": {"type": "string", "description": "The copied metrics block."},
                "fields": {"type": "object", "properties": FIELD_PROPS, "additionalProperties": False},
                "source": {"type": "string"},
            },
            "additionalProperties": False,
        },
        "handler": tool_record,
    },
    "elsevier_journal_import_csv": {
        "description": "Save figures for many journals at once from CSV text whose first row names the columns: title (or issn) plus any of " + ", ".join(ALL_FIELDS) + ".",
        "inputSchema": {
            "type": "object",
            "properties": {"csv": {"type": "string"}, "source": {"type": "string"}},
            "required": ["csv"],
            "additionalProperties": False,
        },
        "handler": tool_import_csv,
    },
    "elsevier_journal_list": {
        "description": "The journals the user recorded figures for (review speed and the like).",
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False},
        "handler": tool_list,
    },
    "elsevier_journal_remove": {
        "description": "Delete the figures the user recorded for one journal (the journal stays in the catalog).",
        "inputSchema": {"type": "object", "properties": {"journal": JOURNAL_ARG}, "required": ["journal"], "additionalProperties": False},
        "handler": tool_remove,
    },
}


# ── Protocol ───────────────────────────────────────────────────────────────


def result(request_id, value):
    return {"jsonrpc": "2.0", "id": request_id, "result": value}


def error(request_id, code, message):
    return {"jsonrpc": "2.0", "id": request_id, "error": {"code": code, "message": message}}


def handle(message):
    request_id = message.get("id")
    if request_id is None:
        return None
    method = message.get("method")
    params = message.get("params") or {}
    if method == "initialize":
        return result(request_id, {
            "protocolVersion": params.get("protocolVersion", "2025-03-26"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SERVER_NAME, "version": SERVER_VERSION},
        })
    if method == "ping":
        return result(request_id, {})
    if method == "tools/list":
        return result(request_id, {"tools": [
            {"name": name, "description": tool["description"], "inputSchema": tool["inputSchema"]}
            for name, tool in TOOLS.items()
        ]})
    if method == "tools/call":
        name = params.get("name")
        tool = TOOLS.get(name)
        if tool is None:
            return error(request_id, -32602, f"Unknown tool: {name}")
        try:
            value = tool["handler"](params.get("arguments") or {})
        except Exception as exc:  # The agent reads the reason instead of the server dying.
            return result(request_id, {"content": [{"type": "text", "text": f"{type(exc).__name__}: {exc}"}], "isError": True})
        return result(request_id, {
            "content": [{"type": "text", "text": json.dumps(value, ensure_ascii=False, indent=2)}],
            "structuredContent": value,
            "isError": False,
        })
    return error(request_id, -32601, f"Method not found: {method}")


def main():
    for raw in iter(sys.stdin.buffer.readline, b""):
        line = raw.decode("utf-8").strip()
        if not line:
            continue
        try:
            message = json.loads(line)
        except json.JSONDecodeError as exc:
            print(f"invalid JSON-RPC line: {exc}", file=sys.stderr, flush=True)
            continue
        reply = handle(message)
        if reply is not None:
            sys.stdout.write(json.dumps(reply) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    main()
