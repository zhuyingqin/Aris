// Compiled into the host. Executed ONLY in a WebView2 isolated main-frame world.
// No page callbacks, selectors from a model, synthetic input or credential APIs.
async function researchPage({origin, action, approved, limit}, browserPage) {
  const visible = e => !!e && e.getClientRects().length > 0 &&
    !e.closest('[hidden],[aria-hidden="true"]') && getComputedStyle(e).visibility === 'visible' &&
    (!e.checkVisibility || e.checkVisibility({opacityProperty: true, visibilityProperty: true}));
  const blocked = () => window.top !== window || location.origin !== origin || location.protocol !== 'https:' ||
    location.username || location.password || document.readyState === 'loading' ||
    /(?:^|[\/._-])(?:log[-_]?in|signin|sign-in|oauth2?|sso|captcha|challenge|mfa|2fa|verify|password)(?:[\/._-]|$)/i.test(location.pathname) ||
    [...document.querySelectorAll('input[type=password],input[autocomplete="username"],input[autocomplete="one-time-code"],input[name*="otp" i],input[name*="captcha" i],iframe[src*="captcha" i],iframe[src*="challenge" i],[role=dialog],dialog[open]')].some(visible) ||
    /验证码|安全验证|two.factor|verification code|verify (?:your|you are)|one.time (?:code|password)|captcha/i.test(document.title);
  if (blocked()) return null;
  const clean = (s, max) => {
    const text = (s || '').replace(/\s+/g, ' ').trim();
    return text.length <= max && !/[\u0000-\u001f\u202a-\u202e\u2066-\u2069]|:\/\/|@|(?:bearer |token=|password=)|[A-Za-z0-9_]{40}/i.test(text) ? text : '';
  };
  if (action === 'observe') return browserPage(visible,clean);
  const cell = (e, max) => visible(e) && !e.querySelector('input,textarea,select,button,[contenteditable],table') ? clean(e.innerText, max) : '';
  if (action === 'status') {
    const rows = [];
    for (const table of [...document.querySelectorAll("table")].slice(0, 30)) {
      if (!visible(table)) continue;
      const lines = [...table.rows].slice(0, 100);
      for (const [i, header] of lines.slice(0, 4).entries()) {
        const labels = [...header.cells].map(c => cell(c, 60).toLowerCase().replace(/[↓↑▲▼*:#]/g, '').trim());
        const status = labels.findIndex(x => /^(?:(?:current|manuscript|submission|article|paper|review) )?status$|^(?:当前状态|稿件状态|投稿状态|状态)$/.test(x));
        const id = labels.findIndex(x => /^(?:manuscript|article|paper|submission|ms)\s*(?:id|number|no\.?|code)$|^(?:稿号|稿件编号|编号)$/.test(x));
        const title = labels.findIndex(x => /^(?:(?:manuscript|article|paper|submission) )?title$|^(?:标题|稿件标题|题目)$/.test(x));
        const date = labels.findIndex(x => /^(?:status date|last updated?|date updated|updated|更新时间|状态日期)$/.test(x));
        if (status < 0 || (id < 0 && title < 0)) continue;
        for (const line of lines.slice(i+1)) {
          if (line.cells.length !== labels.length || !visible(line)) continue;
          const value = cell(line.cells[status], 90);
          const number = cell(line.cells[id], 64);
          const name = cell(line.cells[title], 260);
          const updated = cell(line.cells[date], 40);
          if (value && (number || name)) rows.push({number, title:name, status:value, updated});
          if (rows.length === 10) return {rows};
        }
        break;
      }
    }
    return rows.length ? {rows} : null;
  }
  if (action !== 'pdf') return null;
  // A unique visible, direct article link. When publisher metadata is present
  // the link must match it; never follow arbitrary buttons or signed redirects.
  const meta = key => document.querySelector(`meta[name="citation_${key}" i]`)?.content;
  const title = clean(meta('title') || cell(document.querySelector('h1'), 260), 260);
  if (!title) return null;
  const canonical = meta('pdf_url');
  const links = new Set();
  for (const link of [...document.links].slice(0, 1500)) {
    if (!visible(link) || link.tagName !== 'A') continue;
    const url = new URL(link.href, location.href);
    if (url.origin !== origin || url.protocol !== 'https:' || url.username || url.password || url.search || url.hash ||
        !/^[a-z0-9_./()+-]+$/i.test(url.pathname) || url.pathname.length > 512 ||
        !/\.pdf$|^\/doi\/pdf\/10\.\d{4,9}\//i.test(url.pathname)) continue;
    if (canonical && new URL(canonical, document.baseURI).href !== url.href) continue;
    if (!canonical && !/\bpdf\b/i.test(link.innerText + ' ' + (link.getAttribute('aria-label') || ''))) continue;
    links.add(url.href);
  }
  if (links.size !== 1) return null;
  const [target] = links;
  const fingerprint = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(JSON.stringify([location.href, target, title]))))).join('-');
  if (!approved) return {title, fingerprint};
  if (approved !== fingerprint || blocked()) return null;
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 11000);
  try {
    const response = await fetch(target, {method:'GET', mode:'same-origin', credentials:'same-origin', redirect:'error',
      referrerPolicy:'no-referrer', cache:'no-store', signal:controller.signal});
    if (response.status !== 200 || response.redirected || response.url !== target ||
        !/^application\/pdf(?:\s*;|$)/i.test(response.headers.get('content-type') || '') ||
        Number(response.headers.get('content-length')) > limit || !response.body) return null;
    const reader = response.body.getReader();
    const chunks = [];
    let size = 0;
    for (;;) {
      const {done, value} = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > limit || blocked()) return null;
      for (let i = 0; i < value.length; i += 16384) chunks.push(String.fromCharCode(...value.subarray(i,i+16384)));
    }
    return {data:btoa(chunks.join(''))};
  } finally { clearTimeout(timer); controller.abort(); }
}
