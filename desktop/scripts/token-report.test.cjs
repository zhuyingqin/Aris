const test = require("node:test");
const assert = require("node:assert/strict");
const { summarize } = require("./token-report.cjs");

test("separates first post-compaction requests from summaries, retries and later turns", async () => {
  const event = attempts => JSON.stringify({ kind: "usage", payload: { tokenReport: { attempts } } });
  const out = await summarize([
    event([
      { request: 1, hasTools: false, usage: { prompt: 33, read: 0 } },
      { request: 2, hasTools: true, compactionsSinceSend: 2, outcome: "resent", estimate: { commonPrefix: 4 } },
      { request: 2, hasTools: true, usage: { prompt: 10, read: 6 }, estimate: { commonPrefix: 10 } },
      { request: 3, hasTools: true, usage: { prompt: 20, read: 19 } },
    ]),
    event([{ request: 1, hasTools: true, compactionsSinceSend: 1, outcome: "error" }]),
    event([{ request: 1, hasTools: true, usage: { prompt: 120, read: 0 } }]),
    event([{ request: 1, hasTools: true, compactionsSinceSend: 1, usage: { prompt: 30, read: 2 } }]),
  ]);
  assert.deepEqual(out.afterCompaction, {
    compactions: 4, requests: 3, measured: 2, commonPrefixEstimate: 4,
    prompt: 40, cacheRead: 8, cacheReadRate: 0.2,
  });
  assert.equal(out.reportedTokens, 213);
  assert.equal((await summarize([])).afterCompaction.cacheReadRate, null);
});

test("reports retries and legacy usage without double charging cache or done", async () => {
  const payload = {
    turnUsages: [{ totalTokens: 30 }], reviewerUsages: [{ totalTokens: 8 }],
    tokenReport: { attempts: [
      { estimate: { tools: 5, change: "initial" } },
      { usage: { prompt: 20, read: 10, output: 10 }, estimate: { tools: 5, change: "identical" } },
    ] },
  };
  const out = await summarize([
    JSON.stringify({ kind: "usage", payload }),
    JSON.stringify({ kind: "done", payload }),
    JSON.stringify({ kind: "usage", payload: { turnUsages: [{ totalTokens: 12 }] } }),
    JSON.stringify({ kind: "token_diagnostics", payload: { tokenReport: { attempts: [{estimate:{change:"private"}}] } } }),
    "{",
  ]);
  assert.equal(out.reportedTokens, 42);
  assert.equal(out.reviewerTokens, 8);
  assert.equal(out.cacheRead, 10);
  assert.equal(out.unmeasuredAttempts, 2);
  assert.equal(out.inputEstimates.tools, 10);
  assert.equal(out.missingDiagnostics, 1);
  assert.equal(out.malformed, 1);
  assert(!JSON.stringify(out).includes("private"));
});
