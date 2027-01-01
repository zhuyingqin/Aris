// Isolated-world observation only. The host keeps navigation targets private.
// No page methods, click handlers, form serialization, storage or input values.
function browserPage(visible, clean) {
  // Stop on credential/challenge pages rather than redacting a single node:
  // the label and the secret can be in different elements.
  const sensitive = /api[_ -]?key|access[_ -]?token|secret key|recovery codes?|verification code|one.time (?:code|password)|验证码|安全验证|恢复码|访问令牌|密钥|(?:enter|current|new|reset) password|输入密码/i;
  if (!document.body || sensitive.test(document.title) || sensitive.test(document.body.innerText || '')) return null;
  const intersects = r => r.right > 0 && r.bottom > 0 && r.left < innerWidth && r.top < innerHeight;
  const inView = el => {
    if (!visible(el)) return false;
    return intersects(el.getBoundingClientRect());
  };
  const skip = 'script,style,template,noscript,svg,canvas,iframe,form,textarea,select,option,pre,code,[contenteditable],[role=textbox],[aria-hidden=true]';
  const elements = [];
  const text = [];
  let size = 0;
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let i=0; i<15000 && size < 5000 && walker.nextNode(); ++i) {
    const node = walker.currentNode, el = node.parentElement;
    if (!el || !node.data.trim() || el.closest(skip) || !inView(el)) continue;
    const range = document.createRange();
    range.selectNodeContents(node);
    if (!intersects(range.getBoundingClientRect())) continue;
    const value = clean(node.data, 1500);
    if (value && !/(?:api[_ -]?key|password|验证码|one.time code|access token|secret key)/i.test(value)) {
      text.push(value);
      size += value.length + 1;
    }
  }
  for (const el of document.querySelectorAll('a[href],form input[name]')) {
    if (elements.length >= 60) break;
    if (!inView(el) || el.closest('[contenteditable],[inert],[aria-disabled=true],pre,code')) continue;
    if (el.tagName === 'A') {
      if (el.hasAttribute('download') || el.hasAttribute('onclick') || el.getAttribute('href').startsWith('#')) continue;
      const label = clean(el.innerText || el.getAttribute('aria-label') || el.title, 180);
      if (/\b(?:delete|pay|buy|confirm|remove|submit|withdraw|approve|reject|logout|sign out|unsubscribe|subscribe|send|save|publish|cancel)\b|删除|支付|购买|确认|提交|撤稿|撤销|拒绝|退出|注销|订阅|发送|保存|发布|取消/i.test(label)) continue;
      if (label && !sensitive.test(label) && el.href.length < 2048) elements.push({kind:'link',label,target:el.href});
    } else {
      const form = el.form;
      if (!form || el.matches(':disabled') || el.readOnly || form.method !== 'get' || form.hasAttribute('onsubmit') || !['text','search'].includes(el.type) ||
          !/^(q|query|keywords?|search|term|s|searchTerm)$/i.test(el.name) ||
          form.querySelector('input[type=password],input[type=file]')) continue;
      const label = clean(el.placeholder || el.getAttribute('aria-label'),120) || 'Search';
      if (!sensitive.test(label)) elements.push({kind:'search',label,target:form.action,field:el.name});
    }
  }
  return {title:clean(document.title,180),text:text.join(' ').slice(0,5000),elements,
    scroll:Math.round(scrollY),more:scrollY+innerHeight < document.documentElement.scrollHeight-2};
}
