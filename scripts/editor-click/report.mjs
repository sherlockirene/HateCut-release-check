const percentile = (values, q) => [...values].sort((a, b) => a - b)[Math.ceil(values.length * q) - 1];
export function summary(subset) {
  const fields = {
    toHandler: r => r.handler - r.start, toActive: r => r.active - r.start, toDown: r => r.down - r.start,
    toFrame: r => r.frame - r.start, afterHandler: r => r.frame - r.handler,
    layout: r => r.layout, style: r => r.style, script: r => r.script,
    rtt: r => r.rtt, delivery: r => r.start - r.signal,
    statsRequest: r => r.timings - r.start, saveFrame: r => r.textFrame - r.saved, responseFrame: r => r.textFrame - r.response,
    parse: r => r.parse, decode: r => r.decode, project: r => r.project,
    projection: r => r.projection, splice: r => r.splice, cueMapSort: r => r.cue + (r.map ?? 0) + (r.sort ?? 0), blocks: r => r.blocks,
    walk: r => r.walk, pm: r => r.pm, decorations: r => r.decorations, cliDocument: r => r.native?.documentMs,
    cliChanges: r => r.native?.changesMs, cliPut: r => r.native?.writeMs,
  };
  const statistics = { n: subset.length, overlap: subset.filter(r => r.start >= r.response && r.start < r.committed).length };
  for (const [field, value] of Object.entries(fields)) {
    const numbers = subset.map(value).filter(Number.isFinite);
    if (numbers.length) statistics[field] = [.5, .95, 1].map(q => +percentile(numbers, q).toFixed(1));
  }
  return statistics;
}

// Report the overlap count even if the input reaches a very short refresh too late.
// Keep the individual rows for stratification by expanded and collapsed sidebar.
export function groups(rows) {
  const out = {};
  for (const row of rows) {
    const key = [row.initial, row.phase, row.kind].join(":");
    (out[key] ??= []).push(row);
  }
  return Object.fromEntries(Object.entries(out).map(([key, values]) => [key, summary(values)]));
}
