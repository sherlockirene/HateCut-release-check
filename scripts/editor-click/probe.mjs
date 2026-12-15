// Vite pre-transform ONLY for this temporary build. Fail on moved probes.
// Neither these hooks nor the bridge are imported by the shipping application.
export function probes() {
  return {
    name: "editor-click-timing", enforce: "pre",
    transform(source, id) {
      function edit(anchor, replacement) {
        if (source.split(anchor).length !== 2) throw Error("Update diagnostic hook: " + anchor);
        source = source.replace(anchor, () => replacement);
      }
      const wrap = (label, expr) => edit(expr, 'window.measure.span("' + label + '", () => ' + expr + ')');
      if (id.endsWith("/SharedSourceEditor.tsx")) {
        edit("return JSON.parse(new TextDecoder().decode(bytes))",
          'const text = window.measure.decode(bytes); return window.measure.parse(text)');
        wrap("project", "projectMainSequence(mainDocument, assets)");
        wrap("cue", "projectCueAlignment(mainDocument, assets, speech.issues, active, pausedSpeechTracks, pendingWords)");
        wrap("map", "new Map(mainDocument?.words.map((word) => [word.id, word]))");
        wrap("splice", "applyManuscriptChanges(base, feed.changes)");
      } else if (id.endsWith("/useManuscriptProjection.ts")) {
        const enter = "const { groups, order: sourceOrder, clipMap, paragraphs, editTraces } = workspace;";
        const leave = "return { order, place, clipOf, visible, blocks, filters, emotionGroups, emotionNotes, wordTiming };";
        edit(enter, "const projectionStart = performance.now();" + enter);
        edit(leave, 'window.measure.duration("projection", projectionStart);' + leave);
      } else if (id.endsWith("/EditorWorkspace.tsx")) {
        edit("function toggleLibrary() {", 'function toggleLibrary() { window.measure.handler("sidebar");');
      } else if (id.endsWith("/TranscriptSurface.tsx")) {
        edit("const records = new Map", 'const beginProjection = performance.now(); const records = new Map');
        edit("index.update(transaction.doc);", 'window.measure.duration("blocks", beginProjection); const beforeWalk = performance.now(); index.update(transaction.doc);');
        edit("const resolveAnchor = (point:", 'window.measure.duration("walk", beforeWalk); const resolveAnchor = (point:');
        edit("editor.view.dispatch(transaction);", 'window.measure.span("pm", () => editor.view.dispatch(transaction));window.measure.applied(editor.view.dom);');
        edit("const selected = new Set(props.selected);", 'const beforeDecorations = performance.now(); const selected = new Set(props.selected);');
        const dispatch = "editor.view.dispatch(editor.state.tr.setMeta(highlights, DecorationSet.create(editor.state.doc, decorations)));";
        edit(dispatch, dispatch + 'window.measure.duration("decorations", beforeDecorations);');
      } else return null;
      return { code: source, map: null };
    },
  };
}

// Injected before application scripts in a disposable browser context.
export function install() {
  let k = 0, current, emit, buffer, row;
  let calls = Object.create(null);
  let since = 0, collecting = false, cleared = false;
  const entry = [], activity = [];
  let nextReceipt;
  const q = selector => document.querySelector(selector);
  const now = () => performance.now();
  const frame = callback => requestAnimationFrame(() => requestAnimationFrame(callback));
  const sidebar = () => q(".editor-sidebar-toggle");
  const tasks = () => q(".speech-progress-toggle");
  const panel = () => q(".speech-progress-panel");
  const state = kind => kind === "sidebar"
    ? sidebar().getAttribute("aria-expanded") === "true" : panel().matches(":popover-open");
  const duration = (key, start) => {
    if (row) row[key] = (row[key] ?? 0) + now() - start;
  };
  function signal(phase) {
    if (row && row.phase === phase && !row.signal) {
      row.signal = now();
      // Runtime.bindingCalled goes over the pipe to the external input driver.
      window.externalClick(phase);
    }
  }
  function span(label, fn) {
    signal(label);
    const start = now();
    const result = fn();
    duration(label, start);
    return result;
  }
  function handler(kind) {
    if (row?.kind !== kind || row.handler) return;
    const sample = row;
    sample.handler = now();
    requestAnimationFrame(function check() {
      if (sample.before === state(kind)) return requestAnimationFrame(check);
      sample.active = now();
      requestAnimationFrame(() => { sample.frame = now(); });
    });
  }
  window.addEventListener("beforetoggle", event => {
    if (event.target === panel() && event.newState === "open") handler("tasks");
  }, true);
  window.addEventListener("pointerdown", event => {
    if (!row || row.down) return;
    const button = row.kind === "sidebar" ? sidebar() : tasks();
    row.target = button?.contains(event.target) && event.isTrusted;
    row.input = event.timeStamp;
    row.down = now();
  }, true);
  window.addEventListener("click", event => {
    if (row && !row.click && event.isTrusted) row.click = now();
  }, true);
  window.measure = {
    span, duration, handler,
    decode: bytes => span("decode", () => new TextDecoder().decode(bytes)),
    parse(text) {
      const doc = span("parse", () => JSON.parse(text));
      if (doc.change !== current.change || doc.words.length !== current.count) throw Error("Unexpected snapshot");
      return doc;
    },
    applied(dom) {
      const latest = dom.lastElementChild?.lastElementChild;
      if (latest?.dataset.piece !== current.endId || latest.textContent !== current.endText) return;
      const completed = row;
      if (completed) completed.committed = now();
      const change = current.change;
      frame(() => {
        if (change !== current.change) throw Error("Projection overtaken");
        if (completed) completed.textFrame = now();
        window.applied = change;
      });
    },
  };
  // Never contact Tauri. Real CLI data is staged before each interval, not
  // transported during it. The timers below do not purport to measure IPC.
  window.isTauri = true;
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWebview: { label: "main" }, currentWindow: { label: "main" } },
    transformCallback: () => ++k, unregisterCallback() {}, convertFileSrc: () => "",
    async invoke(command, args) {
      const name = command === "speech_action" ? command + "." + args.action.op : command;
      calls[name] = (calls[name] ?? 0) + 1;
      const { asset, revision, change, feed, after } = current ?? {};
      switch (command) {
        case "plugin:event|listen": return ++k;
        case "plugin:dialog|open": return "/Synthetic/test.podedit";
        case "project_files": return { title: "合成试验", missingMedia: [], cacheBytes: 0 };
        case "project_audio": if (args.action.op === "open") entry.push("audio"); return 1;
        case "speech_performance":
          entry.push(args.action);
          if (args.action === "start") {
            await new Promise(resolve => setTimeout(resolve, 80));
            collecting = true;
            entry.push("ready");
          }
          if (args.action === "stop") collecting = false;
          if (args.action === "clear") cleared = true;
          return { collecting, limit: 128, rows: cleared ? [] : [{
            label: "转写", backend: "模拟原生 ONNX", count: 120, firstCount: 1, meanMs: 715.3,
            warmMeanMs: 703.9, p95Ms: 1512.6, rtf: 0.052,
          }] };
        case "speech_run":
          emit = event => args.speechEvents.onmessage(event);
          return new Promise(() => {});
        case "speech_action":
          if (args.action.op === "status") return [{
            assetId: asset.id, stream: 0, running: 1, queued: 1, done: 0, failed: 0,
            cancelled: 0, review: 0, runningKind: "transcribe",
          }];
          if (args.action.op === "cues") return [];
          if (args.action.op === "timings") {
            if (row?.kind === "tasks") row.timings ??= now();
            return { state: "running", elapsedMs: 20000, stages: {}, waveform: {} };
          }
          return null;
        case "multitrack_assets": return args.known === change ? null :
          { change, revision, assets: [asset], intents: [] };
        case "project_cli_activity": {
          // Fire a synthetic external CLI receipt *after* the sampled scan.
          // Retain it like the native 10-second store, never read real projects.
          const receipt = nextReceipt;
          nextReceipt = undefined;
          if (receipt) setTimeout(receipt, 0);
          return activity.slice();
        }
        case "wave_cache_read": return { ready: [] };
        case "timeline_changes":
          if (!row || args.after !== after || !(current.delta || feed?.reset)) throw Error("Unverified feed");
          row.reset = now();
          if (current.delta) {
            row.response = now();
            const text = window.measure.decode(buffer);
            return span("parse", () => JSON.parse(text));
          }
          return feed;
        case "timeline_document":
          if (current.delta) throw Error("Unexpected snapshot fallback");
          if (row) row.response = now();
          return buffer;
        case "startup_clock": return 1;
        default: return null;
      }
    },
  };
  let staged, held;
  window.testEditor = {
    entry: () => entry,
    receipt(status) {
      return new Promise((resolve, reject) => {
        const timeout = setTimeout(() => reject(Error("No CLI feedback: " + status)), 2800);
        nextReceipt = () => {
          const start = now(), t = Date.now();
          activity.push({ id: String(t), command: "document read", source: "cli", status, startedAt: t, finishedAt: t });
          const observer = new MutationObserver(() => {
            if (q(".agent-preview-halo")?.dataset.phase === status) {
              observer.disconnect();
              clearTimeout(timeout);
              resolve(now() - start);
            }
          });
          observer.observe(q(".agent-preview-halo"), { attributes: true });
        };
      });
    },
    resetCounts() { calls = Object.create(null); since = now(); },
    counts() { return { durationMs: now() - since, calls }; },
    async stage(meta) {
      const bytes = await (await fetch("/_fixture", { cache: "no-store" })).arrayBuffer();
      if (current) staged = { bytes, meta };
      else { current = meta; buffer = bytes; }
    },
    hold() {
      if (state("tasks")) panel().hidePopover();
      q(".editor-manuscript").scrollTop = 0;
      const block = q(".ProseMirror").firstElementChild;
      const word = block.querySelector("[data-piece]");
      const selection = getSelection(), range = document.createRange();
      range.selectNodeContents(word);
      selection.removeAllRanges();
      selection.addRange(range);
      held = { id: word.dataset.piece, block, text: selection.toString() };
      word.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
    },
    held() {
      const piece = q(".ProseMirror [data-selected-id]");
      return piece?.dataset?.selectedId === held.id && piece.textContent === held.text &&
        q(".ProseMirror").firstElementChild === held.block;
    },
    async confirmHeld() {
      if (window.applied !== current.change) return false;
      const first = q(".ProseMirror").firstElementChild;
      if (!this.held() || row.first !== first || row.nearTail || q(".editor-manuscript").scrollTop > 1)
        throw Error("Early selection or viewport lost while applying distant update");
      row = undefined;
      const last = q(".ProseMirror").lastElementChild.lastElementChild;
      last.scrollIntoView({ block: "center", behavior: "instant" });
      await new Promise(frame);
      const view = q(".editor-manuscript").getBoundingClientRect();
      const rect = last.getBoundingClientRect();
      if (rect.top >= view.bottom || rect.bottom <= view.top || last.dataset.piece !== current.endId)
        throw Error("Latest text not reachable after jumping");
      return true;
    },
    ready: () => Boolean(emit && current && window.applied === current.change && sidebar() && tasks()),
    prepare(kind, tail) {
      const editor = q(".editor-manuscript");
      if (tail) editor.scrollTop = editor.scrollHeight;
      if (state("tasks")) panel().hidePopover();
      const b = kind === "tasks" ? tasks() : sidebar();
      const { x, y, width, height } = b.getBoundingClientRect();
      if (!width || !height) throw Error("Control hidden");
      return { x: x + width / 2, y: y + height / 2 };
    },
    start(kind, phase) {
      row = { kind, phase, before: state(kind) };
      const viewport = q(".editor-manuscript").getBoundingClientRect();
      const tail = q(".ProseMirror").lastElementChild.getBoundingClientRect();
      row.nearTail = tail.top < viewport.bottom && tail.bottom > viewport.top;
      row.first = q(".ProseMirror").firstElementChild;
      if (phase === "idle") return signal(phase);
      current = staged.meta;
      buffer = staged.bytes;
      staged = undefined;
      row.saved = now();
      if (phase === "held") emit({ phase: "transcriptSaved", revision: current.revision - 1, change: current.after });
      emit({ phase: "transcriptSaved", revision: current.revision, change: current.change });
      if (phase === "held") emit({ phase: "transcriptSaved", revision: current.revision - 1, change: current.after });
    },
    read() {
      if (!row?.frame || (row.kind === "tasks" && !row.timings) ||
        (row.saved && (!row.textFrame || !row.reset))) return;
      row.replacedHead = row.first !== q(".ProseMirror").firstElementChild;
      delete row.first;
      const result = row;
      row = undefined;
      return result;
    },
    debug: () => ({
      current: current?.change, applied: window.applied, row, emit: !!emit,
      end: q(".ProseMirror")?.lastElementChild?.lastElementChild?.dataset?.piece,
      buttons: [!!sidebar(), !!tasks()], panel: panel()?.matches(":popover-open"),
    }),
  };
}
