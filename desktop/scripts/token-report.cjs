// Offline only. Read the usage event once, never its duplicate in chat-done.
const { createReadStream } = require("node:fs");
const { createInterface } = require("node:readline");

async function summarize(lines) {
  const input = { system: 0, instructions: 0, skills: 0, tools: 0, messages: 0, calls: 0, results: 0 };
  const changes = Object.create(null);
  const afterCompaction = {
    compactions: 0, requests: 0, measured: 0, commonPrefixEstimate: 0,
    prompt: 0, cacheRead: 0, cacheReadRate: null,
  };
  const totals = {
    usageEvents: 0, failedOrInterrupted: 0, missingDiagnostics: 0, malformed: 0,
    attempts: 0, unmeasuredAttempts: 0, reportedTokens: 0, reviewerTokens: 0,
    cacheRead: 0, cacheWrite: 0, reportedOutput: 0, inputEstimates: input, changes, afterCompaction,
  };
  const count = value => Number.isSafeInteger(value) && value >= 0 ? value : 0;
  const sum = rows => rows.reduce((sum, row) => sum + count(row?.totalTokens), 0);
  for await (const line of lines) {
    if (!line.trim()) continue;
    let event;
    try { event = JSON.parse(line); } catch { totals.malformed++; continue; }
    if (!["usage", "token_diagnostics"].includes(event?.kind)) continue;
    const p = event.payload || {};
    if (event.kind === "usage") totals.usageEvents++;
    else totals.failedOrInterrupted++;
    if (Array.isArray(p.reviewerUsages)) totals.reviewerTokens += sum(p.reviewerUsages);
    const rows = p.tokenReport?.attempts;
    if (!Array.isArray(rows) || !rows.length) {
      totals.missingDiagnostics++;
      if (Array.isArray(p.turnUsages)) totals.reportedTokens += sum(p.turnUsages);
      continue;
    }
    // Logical request numbers are local to one turn. The first send carries
    // the prefix comparison, but usage may arrive on a transport retry.
    const boundary = new Set();
    for (const row of rows) {
      totals.attempts++;
      const request = count(row?.request);
      if (request && row.hasTools && count(row.compactionsSinceSend) && !boundary.has(request)) {
        boundary.add(request);
        afterCompaction.compactions += row.compactionsSinceSend;
        afterCompaction.requests++;
        afterCompaction.commonPrefixEstimate += count(row.estimate?.commonPrefix);
      }
      if (!row?.usage) totals.unmeasuredAttempts++;
      else {
        if (boundary.delete(request)) {
          afterCompaction.measured++;
          afterCompaction.prompt += count(row.usage.prompt);
          afterCompaction.cacheRead += count(row.usage.read);
        }
        totals.reportedTokens += count(row.usage.prompt) + count(row.usage.output);
        totals.cacheRead += count(row.usage.read);
        totals.cacheWrite += count(row.usage.write);
        totals.reportedOutput += count(row.usage.output);
      }
      for (const key of Object.keys(input)) input[key] += count(row?.estimate?.[key]);
      const change = row?.estimate?.change;
      const key = Object.hasOwn(input, change) || ["images", "append", "initial", "identical", "shortened", "protocol"].includes(change)
        ? change : "unknown";
      changes[key] = (changes[key] || 0) + 1;
    }
  }
  if (afterCompaction.prompt) {
    afterCompaction.cacheReadRate = afterCompaction.cacheRead / afterCompaction.prompt;
  }
  return totals;
}

module.exports = { summarize };
if (require.main === module) {
  (async () => {
    if (process.argv.length < 3) throw new Error("Provide one or more *.events.jsonl files.");
    for (const file of process.argv.slice(2)) {
      const rows = createInterface({ input: createReadStream(file, "utf8"), crlfDelay: Infinity });
      console.log(JSON.stringify(await summarize(rows), null, 2));
    }
  })().catch(error => { console.error(error.message); process.exitCode = 1; });
}
