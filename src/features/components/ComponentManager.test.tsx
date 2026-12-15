import { NativeProfileControl, type NativeProfiles } from "./NativeProfileControl";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import ComponentManager, { modelQueue, speechReady } from "./ComponentManager";

test.each([true, false])("首次和日常使用相同模型行 %s", suggest => {
  const html = renderToStaticMarkup(<ComponentManager suggest={suggest} />);
  for (const name of ["SenseVoiceSmall","fa-zh","Silero VAD","CT-Transformer","FFmpeg","运行库","一键安装","来源"]) expect(html).toContain(name);
  expect(html.match(/class="component-row"/g)).toHaveLength(6);
  expect(html).not.toMatch(/checkbox|同时安装/);
});

test("批量安装只补缺项，修复覆盖所有模型，标点不下载其他权重", () => {
  expect(modelQueue("punctuate", [])).toEqual(["runtime","punctuate"]);
  expect(modelQueue("vad", ["runtime"])).toEqual(["vad"]);
  expect(modelQueue("all", ["runtime","sensevoice","vad"])).toEqual(["align","punctuate"]);
  expect(modelQueue("all", ["runtime","sensevoice","align","vad","punctuate"])).toEqual(["runtime","sensevoice","align","vad","punctuate"]);
});

test("基础语音就绪不等待标点或 FFmpeg", () => {
  expect(speechReady(["runtime", "sensevoice", "align", "vad"])).toBe(true);
  expect(speechReady(["runtime", "sensevoice", "align", "punctuate"])).toBe(false);
});

const profile = { id: "a".repeat(64), name: "原生 ONNX · CPU", version: "1.0.4", worker: "31ddc3a6", managed: true, punctuation: true };
const second = { ...profile, id: "b".repeat(64), version: "1.0.5", managed: false, punctuation: false };
function control(data: Partial<NativeProfiles>, busy = false) {
  return renderToStaticMarkup(<NativeProfileControl data={{ profiles: [profile], current: profile.id, ...data }}
    busy={busy} onChange={() => {}} />);
}

test("仅在有至少两个独立可用原生方案时提供选择，优先显式配置", () => {
  expect(control({})).not.toContain("<select");
  expect(control({ profiles: [profile, profile] })).not.toContain("<select");
  const custom = control({ override: true, profiles: [profile, second] });
  expect(custom).not.toContain("<select");
  expect(custom).toContain("指定的语音配置");
  const choices = control({ profiles: [profile, second] });
  expect(choices).toContain('aria-label="推理后端"');
  expect(choices.match(/<option /g)).toHaveLength(2);
  expect(choices).toContain("1.0.4");
  expect(choices).toContain("1.0.5");
  expect(choices).not.toMatch(/Core ML|Python/);
  expect(control({ profiles:[profile,second] }, true)).toMatch(/<select[^>]*disabled/);
});

test("首选项失效时说明回退，不假称已切换", () => {
  const page = control({ fallback: true, profiles: [profile] });
  expect(page).toContain("不可用");
  expect(page).toContain("恢复自动");
  expect(page).not.toContain("<select");
});

test("推理后端使用组件列表内的选择行，不把 Python 算成原生套件", () => {
  const python = { available: true };
  const choices = control({ profiles: [], current: "python", automatic: "原生 ONNX · CPU · 1.0.4", python });
  expect(choices).toContain("推理后端");
  expect(choices).toContain('aria-label="推理后端"');
  expect(choices).not.toMatch(/原生语音方案|component-profiles|Core ML/);
  expect(choices).toContain('value="python" selected=""');
  expect(choices).toContain("原生 ONNX");
  expect(choices.match(/<option /g)).toHaveLength(2);
  const absent = control({ python: { available: false, reason: "Python 对齐模型不可用" } });
  expect(absent).not.toContain("<select");
  expect(absent).toContain("Python 对齐模型不可用");
  const overridden = control({ override: true, python });
  expect(overridden).not.toContain("<select");
  expect(overridden).toContain("指定");
});
