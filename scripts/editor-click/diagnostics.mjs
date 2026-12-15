// Drive the actual packaged-feature UI, but never access clipboard, files,
// installed agents, audio or Tauri. Only the in-page mock receives requests.
import assert from "node:assert/strict";
import { setTimeout as wait } from "node:timers/promises";

export async function checkDiagnostics({ send, run, poll }, open) {
  const key = async (key, code, windowsVirtualKeyCode) => {
    for (const type of ["keyDown", "keyUp"]) {
      const text = type !== "keyDown" ? "" : code === "Space" ? " " : code === "Enter" ? "\r" : "";
      await send("Input.dispatchKeyEvent", { type, key, code, text, windowsVirtualKeyCode });
    }
  };
  const focus = selector => run('document.querySelector("' + selector + '").focus()');
  const click = selector => run('document.querySelector("' + selector + '").click()');
  const escape = () => key("Escape", "Escape", 27);
  const calls = () => run("testEditor.counts().calls");
  if (!open) {
    await send("Emulation.setDeviceMetricsOverride", { width: 480, height: 360, deviceScaleFactor: 1, mobile: false });
    await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] });
    await focus(".project-more");
    assert.equal(await run('document.activeElement.className'), "project-more");
    await key("Enter", "Enter", 13);
    await poll('document.querySelector(".project-diagnostics:popover-open") !== null', 2500);
    assert.equal(await run('document.querySelector(".project-capture input").checked'), false);
    assert.equal(await run(`(() => {
      const p=document.querySelector(".project-diagnostics"), r=p.getBoundingClientRect();
      return r.x>=0 && r.y>=0 && r.right<=innerWidth && r.bottom<=innerHeight && p.scrollWidth<=p.clientWidth;
    })()`), true);
    assert.equal((await calls()).copy_startup, undefined);
    await click(".project-startup");
    await poll('document.querySelector(".project-startup").textContent.includes("已复制")');
    assert.equal((await calls()).copy_startup, 1);
    await focus(".project-capture input");
    await key(" ", "Space", 32);
    await poll('document.querySelector(".project-capture input").checked');
    await escape();
    await poll('!document.querySelector(".project-diagnostics:popover-open")');
    assert.equal((await calls()).speech_performance, undefined);
    await send("Emulation.setDeviceMetricsOverride", { width: 960, height: 660, deviceScaleFactor: 1, mobile: false });
    return;
  }
  assert.deepEqual(await run("testEditor.entry()"), ["start", "ready", "audio"]);
  assert.equal((await calls()).project_test_timing, undefined);
  assert.equal(await run('document.querySelectorAll(".agent-debug-panel").length'), 0);
  await click(".speech-progress-toggle");
  await poll('document.querySelector(".task-performance") !== null');
  await poll('testEditor.counts().calls["speech_action.timings"] > 0');
  assert.equal((await calls()).speech_performance, 1); // start only
  await focus(".task-performance summary");
  await key("Enter", "Enter", 13);
  await poll('document.querySelector(".task-performance table") !== null');
  assert.equal((await calls()).speech_performance, 2);
  assert.equal(await run('document.querySelector(".speech-progress-panel").scrollWidth <= document.querySelector(".speech-progress-panel").clientWidth'), true);
  await escape();
  await poll('!document.querySelector(".task-performance")');
  await wait(2150);
  assert.equal((await calls()).speech_performance, 2);
  await click(".speech-progress-toggle");
  await poll('document.querySelector(".task-performance summary") !== null');
  assert.equal(await run('document.querySelector(".task-performance").open'), false);
  await click(".task-performance summary");
  await poll('document.querySelector(".speech-performance")?.textContent.includes("停止本次采集")');
  await click(".speech-performance button:last-child");
  await poll('document.querySelector(".speech-performance").textContent.includes("已复制性能统计")');
  await click(".speech-performance button:first-child");
  await poll('document.querySelector(".speech-performance").textContent.includes("已停止采集")');
  assert.equal(await run('localStorage.getItem("podcast-speech-capture-v1")'), "1");
  assert.equal(await run('document.querySelector(".speech-performance").textContent.includes("P95")'), true);
  await click(".speech-performance button:first-child");
  await poll('document.querySelector(".speech-performance").textContent.includes("已清空当前工程统计")');
  assert.deepEqual(await run("testEditor.entry()"), ["start", "ready", "audio", "read", "read", "copy", "stop", "clear"]);
  await escape();
  // Use the empty directory immediately after a poll, then an active halo.
  const first = await run('testEditor.receipt("complete")');
  const second = await run('testEditor.receipt("failed")');
  console.error("CLI receipts, idle then active (mock bridge, ms):", first, second);
}
