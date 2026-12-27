// Browser regression for the real composer and project-summary token statistics.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const http = require('node:http');
const esbuild = require('esbuild');
const { chromium } = require(process.env.SOMNIQ_BROWSER_TEST_NODE_MODULES
  ? path.join(process.env.SOMNIQ_BROWSER_TEST_NODE_MODULES, 'playwright') : 'playwright');
const desktop = path.resolve(__dirname, '..');
const output = path.resolve(process.env.SOMNIQ_TOKEN_REPORT_OUTPUT || path.join(desktop, '../.somniq/runtime/token-report-layout'));
const fixture = `
import React,{useEffect,useState} from 'react';
import {createRoot} from 'react-dom/client';
import ChatComposer from './src/chat/ChatComposer';
import ProjectBriefCard from './src/chat/ProjectBriefCard';
import {useStore} from './src/store';
import './src/styles.css';
const estimate={tools:4500,skills:1200,instructions:200,system:4200,messages:4500,calls:0,
  results:10000,images:0,commonPrefix:10000,change:'tools'};
const report={tokens:80000,measured:1,estimatedUsd:0.0123,attempts:[
  {request:1,send:1,protocol:'chat',outcome:'resent',estimate},
  {request:1,send:2,protocol:'chat',model:'MiniMax-M3.1-Flash-with-a-very-long-model-name',outcome:'ok',
    estimate:{...estimate,change:'identical'},usage:{prompt:70000,output:10000,read:30000,write:0,fresh:40000}}
]};
function Fixture(){
  const [width,setWidth]=useState(1024),[summary,setSummary]=useState(false),[input,setInput]=useState('');
  const language=useStore(state=>state.language);
  useEffect(()=>{window.fixture={width:setWidth,summary:setSummary,
    language:value=>useStore.setState({language:value}),theme:value=>useStore.getState().setTheme(value),
    font:value=>document.documentElement.style.fontSize=value+'px'};},[]);
  return <main className="chat" style={{width,maxWidth:'100%'}}>
    <ChatComposer input={input} onInputChange={setInput} commands={[]} skills={[]}
      attachments={[]} onAttachmentsChange={()=>{}} busy ready editing={false}
      permission={{mode:'workspace-write',label:'Auto-approve'}} onPermissionChange={()=>{}}
      modelName="MiniMax-M3.1-Flash"
      onSubmit={()=>{}} onStop={()=>{}} onCancelEdit={()=>{}} onHeightChange={()=>{}}/>
    {summary&&<aside className="fixture-summary"><ProjectBriefCard brief={null} language={language}
      onHide={()=>setSummary(false)} reviewEnabled onReviewEnabledChange={()=>{}}
      contextUsed={80000} contextMax={200000} tokenReport={report}/></aside>}
  </main>;
}
useStore.setState({language:'cn'});useStore.getState().setTheme('dark');
createRoot(document.getElementById('root')).render(<Fixture/>);
`;
(async () => {
  fs.mkdirSync(output, { recursive: true });
  const bundle = await esbuild.build({
    stdin: { contents: fixture, resolveDir: desktop, loader: 'tsx' }, bundle: true, write: false,
    outfile: 'preview.js', format: 'esm', jsx: 'automatic', define: { 'import.meta.env': '{}' },
    loader: { '.png': 'dataurl', '.svg': 'dataurl', '.woff': 'dataurl', '.woff2': 'dataurl', '.ttf': 'dataurl', '.tex': 'text' },
    plugins: [{ name: 'unused-preview-url', setup(build) {
      build.onResolve({ filter: /\?url$/ }, args => ({ path: args.path, namespace: 'preview-url' }));
      build.onLoad({ filter: /.*/, namespace: 'preview-url' }, () => ({ contents: 'export default "/unused-preview";' }));
    } }],
  });
  const javascript = bundle.outputFiles.find(file => file.path.endsWith('.js')).contents;
  const css = bundle.outputFiles.find(file => file.path.endsWith('.css')).text;
  const server = http.createServer((request, response) => {
    if (request.url === '/preview.js') { response.setHeader('content-type', 'text/javascript'); response.end(javascript); return; }
    if (request.url === '/preview.css') { response.setHeader('content-type', 'text/css'); response.end(css); return; }
    response.setHeader('content-type', 'text/html; charset=utf-8');
    response.end('<!doctype html><html><head><link rel="stylesheet" href="/preview.css"><style>html,body,#root{height:100%;margin:0}#root{display:flex;justify-content:flex-end;overflow:hidden}.chat{flex:0 0 auto;height:100%;min-width:0;position:relative}.fixture-summary{position:absolute;top:18px;right:18px;width:min(320px,calc(100% - 36px));max-height:calc(100% - 170px);overflow:auto}</style></head><body><div id="root"></div><script type="module" src="/preview.js"></script></body></html>');
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  let browser;
  try {
    browser = await chromium.launch({ headless: true, executablePath: process.env.SOMNIQ_BROWSER_TEST_EXECUTABLE || undefined });
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
    page.setDefaultTimeout(5000);
    const errors = [], scenarios = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto('http://127.0.0.1:' + server.address().port);
    await page.waitForFunction(() => window.fixture && document.querySelector('.chat-model-pill'));
    for (const scenario of [
      { width: 1024, font: 14, language: 'cn', theme: 'dark', height: 800 },
      { width: 544, font: 14, language: 'en', theme: 'light', height: 720 },
      { width: 320, font: 14, language: 'cn', theme: 'dark', height: 720 },
      { width: 320, font: 20, language: 'es', theme: 'light', height: 720 },
      { width: 544, font: 14, language: 'en', theme: 'dark', height: 360 },
    ]) {
      await page.setViewportSize({ width: Math.max(360, scenario.width + 100), height: scenario.height });
      await page.evaluate(value => {
        window.fixture.width(value.width); window.fixture.font(value.font);
        window.fixture.language(value.language); window.fixture.theme(value.theme);
      }, scenario);
      await page.waitForFunction(width => document.querySelector('.chat').offsetWidth === width, scenario.width);
      assert.equal(await page.locator('.chat-input-footer .token-report-trigger').count(), 0);
      const geometry = await page.evaluate(() => {
        const rect = selector => {
          const { x, y, width, height, right, bottom } = document.querySelector(selector).getBoundingClientRect();
          return { x, y, width, height, right, bottom };
        };
        return { footer: rect('.chat-input-footer'), model: rect('.chat-model-pill'), send: rect('.chat-send-btn') };
      });
      assert(geometry.model.x >= geometry.footer.x && geometry.model.right <= geometry.send.x + 1, 'model fits beside the action button');
      assert(geometry.send.right <= geometry.footer.right + 1, 'action button fits inside the toolbar');
      scenarios.push({ ...scenario, geometry });
      if (scenario.width === 1024) await page.screenshot({ path: path.join(output, 'composer-dark.png') });
      if (scenario.width === 320 && scenario.font === 20) await page.screenshot({ path: path.join(output, 'composer-narrow.png') });
    }
    await page.setViewportSize({ width: 1100, height: 900 });
    await page.evaluate(() => {
      window.fixture.width(1024); window.fixture.font(14); window.fixture.language('cn');
      window.fixture.theme('dark'); window.fixture.summary(true);
    });
    const summary = page.locator('.fixture-summary');
    await summary.getByText('上一轮 Token 统计').waitFor();
    await summary.getByText('80,000', { exact: true }).waitFor();
    await summary.getByText('≈ $0.0123').waitFor();
    assert.equal(await summary.getByRole('combobox').isVisible(), false, 'summary details start collapsed');
    await summary.screenshot({ path: path.join(output, 'summary-collapsed.png') });
    await summary.getByText('查看请求明细').click();
    await summary.getByRole('combobox').waitFor();
    await summary.getByText('70,000 / 10,000').waitFor();
    assert(await summary.evaluate(element => element.scrollWidth <= element.clientWidth + 1), 'inline statistics fit the summary');
    await summary.screenshot({ path: path.join(output, 'summary-expanded.png') });
    await summary.getByRole('combobox').selectOption('0');
    await summary.getByText('此请求未返回用量，不计入合计。').waitFor();
    assert.deepEqual(errors, [], 'browser renders without runtime errors');
    fs.writeFileSync(path.join(output, 'verification.json'), JSON.stringify({ scenarios, summary: 'passed', errors }, null, 2));
    console.log('Passed 5 token-report layout scenarios and collapsed/expanded project summary checks.');
    console.log('Evidence: ' + output);
  } finally {
    if (browser) await browser.close();
    await new Promise(resolve => server.close(resolve));
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
