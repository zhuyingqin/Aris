"""Every network request this plugin makes goes through here, under four rules.

1. Say who we are. One honest User-Agent, never a browser's.
2. Ask first. Read the host's robots.txt before the first request to it and
   do not fetch any path it disallows for us.
3. Take no for an answer. 401, 403, 429, 451 or a bot challenge stops the
   whole run at once: no retry, no other address, no other identity.
4. Go slowly. Honor Crawl-delay, and never more than one request a second to a host.

The system proxy is used as configured; nothing rotates. A refusal is reported
as it is, and that is the answer: the plugin does not look for a way around it.
"""

import time
import urllib.error
import urllib.parse
import urllib.request
import urllib.robotparser

USER_AGENT = "SomniQ-elsevier-journals/0.3 (local research plugin; honors robots.txt; stops when refused)"
ROBOTS_NAME = "SomniQ-elsevier-journals"
MIN_INTERVAL = 1.0
REFUSALS = {401, 403, 429, 451}


class Refused(Exception):
    """The site said no: by robots.txt, by status, or with a challenge page."""

    def __init__(self, url, reason):
        super().__init__(f"{urllib.parse.urlsplit(url).netloc} refused: {reason}")
        self.url = url
        self.reason = reason


_robots = {}
_last = {}


def _open(url, timeout):
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, "Accept": "*/*"})
    return urllib.request.urlopen(request, timeout=timeout)


def robots(url):
    """The host's robots.txt rules, read once per run. No robots.txt (404) means no rules."""
    parts = urllib.parse.urlsplit(url)
    base = f"{parts.scheme}://{parts.netloc}"
    if base not in _robots:
        parser = urllib.robotparser.RobotFileParser()
        try:
            with _open(base + "/robots.txt", 30) as response:
                parser.parse(response.read().decode("utf-8", "replace").splitlines())
        except urllib.error.HTTPError as exc:
            if exc.code in REFUSALS:
                raise Refused(url, f"robots.txt answered HTTP {exc.code}") from None
            parser.parse([])  # 404 and the like: nothing is disallowed.
        _robots[base] = parser
    return _robots[base]


def allowed(url):
    """Whether robots.txt lets this plugin fetch the URL, and why not if it does not."""
    rules = robots(url)
    if rules.can_fetch(ROBOTS_NAME, url):
        return True, None
    return False, "robots.txt disallows this path for agents like this one"


def get(url, timeout=60):
    """The body of one GET, or Refused. Only a failed connection or a 5xx is tried again, once."""
    ok, why = allowed(url)
    if not ok:
        raise Refused(url, why)
    host = urllib.parse.urlsplit(url).netloc
    delay = max(MIN_INTERVAL, float(robots(url).crawl_delay(ROBOTS_NAME) or 0))
    for attempt in range(2):
        wait = _last.get(host, 0) + delay - time.monotonic()
        if wait > 0:
            time.sleep(wait)
        _last[host] = time.monotonic()
        try:
            with _open(url, timeout) as response:
                body = response.read()
        except urllib.error.HTTPError as exc:
            if exc.code in REFUSALS:
                raise Refused(url, f"HTTP {exc.code}") from None
            if exc.code >= 500 and attempt == 0:
                time.sleep(5)
                continue
            raise
        except urllib.error.URLError:
            if attempt == 0:
                time.sleep(5)
                continue
            raise
        head = body[:4096].lower()
        if b"cf-chl" in head or b"challenge-platform" in head or b"captcha" in head:
            raise Refused(url, "a bot challenge page instead of content")
        return body
    raise RuntimeError(f"no answer from {host}")
