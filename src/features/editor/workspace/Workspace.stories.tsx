import type { Meta, StoryObj } from "@storybook/react-vite";
import { useEffect, useMemo, useRef, useState } from "react";
import App from "../App";
import { workspaceSample } from "./workspaceSample";
import { makeImportedWorkspace, parseSrt, type ImportedMedia } from "../../projects/import/importMedia";
import { projectTrack, type AudioTrack, type MediaAsset, type SourceTrack } from "../../../shared/multitrack";
import type { SavedEdit } from "../../../platform/projects";

type FixtureTrack = AudioTrack & { audio: string; peaks: number[] };
type Fixture = { name: string; duration: number; tracks: FixtureTrack[]; primary: number };
type Scene = "three-tracks" | "selected" | "awaiting-alignment";
declare const __LOCAL_WORKBENCH_AUDIO__: boolean;

async function loadFixture(urls: string[]): Promise<{ value: Fixture; captions: string }> {
  if (__LOCAL_WORKBENCH_AUDIO__) {
    const base = "/workbench-audio";
    const [res, subtitles] = await Promise.all([fetch(`${base}/fixture.json`), fetch(`${base}/source.srt`)]);
    if (!res.ok || !subtitles.ok) throw new Error("本机试听目录缺少音频清单或字幕。");
    const value: Fixture = await res.json();
    for (const track of value.tracks) track.audio = `${base}/${track.audio}`;
    return { value, captions: await subtitles.text() };
  }

  const sample = workspaceSample();
  const tracks = sample.tracks.map(track => {
    const audio = URL.createObjectURL(new Blob([track.audio], { type: "audio/wav" }));
    urls.push(audio);
    return { ...track, audio };
  });
  const value = { name: "虚构样稿 · 机器人的小雨伞", duration: sample.seconds, primary: 0, tracks };
  return { value, captions: sample.captions };
}

function Studio({ scene }: { scene: Scene }) {
  const [fixture, setFixture] = useState<{ value: Fixture; media: ImportedMedia }>();
  const [error, setError] = useState("");
  const [material, setMaterial] = useState("full");
  const [take, setTake] = useState<number>();
  const [cursor, setCursor] = useState(scene === "selected" ? 18 : 0);
  const [playing, setPlaying] = useState(false);
  const player = useRef<HTMLAudioElement | null>(null);
  const saved = useRef<Record<string, SavedEdit>>({});

  useEffect(() => {
    let active = true;
    const urls: string[] = [];
    async function load() {
      const { value, captions } = await loadFixture(urls);
      if (!active) return;
      const primary = value.tracks.find((track) => track.streamIndex === value.primary);
      if (!primary) throw new Error("样稿没有主轨。");
      const audio = await fetch(primary.audio);
      const buffer = await new OfflineAudioContext(1, 1, 24000).decodeAudioData(await audio.arrayBuffer());
      const cues = parseSrt(captions, buffer.duration);
      const workspace = makeImportedWorkspace(buffer.duration, cues);
      if (active) setFixture({ value, media: { name: value.name, subtitleName: "配套字幕.srt", buffer, workspace } });
    }
    void load().catch((failure: Error) => { if (active) setError(failure.message); });
    return () => {
      active = false;
      player.current?.pause();
      urls.forEach(url => URL.revokeObjectURL(url));
    };
  }, []);

  const items = useMemo<MediaAsset[]>(() => {
    if (!fixture) return [];
    const { value } = fixture;
    return [
      { id: "full", path: `${value.name}.mkv`, alignmentStatus: "partial", alignedStreams: [],
        media: { durationUs: Math.round(value.duration * 1e6), startUs: 0, primaryStreamIndex: value.primary, tracks: value.tracks } },
      { id: "opening", path: "下集开场节选.wav", alignmentStatus: "partial", alignedStreams: [],
        media: { durationUs: 15_000_000, startUs: 0, primaryStreamIndex: value.primary, tracks: value.tracks.filter((track) => track.streamIndex === value.primary) } },
    ];
  }, [fixture]);

  const waveforms = useMemo(() => fixture && Object.fromEntries(fixture.value.tracks.map((track) => [track.streamIndex,
    material === "full" ? track.peaks : track.peaks.slice(0, Math.round(track.peaks.length * 15 / fixture.value.duration))])), [fixture, material]);

  if (!fixture) return <main style={{ padding: 32 }} role={error ? "alert" : "status"}>{error || "正在加载访谈与试听音频…"}</main>;

  const { value, media } = fixture;
  const asset = items.find((item) => item.id === material)!;
  const alternate = value.tracks.find((track) => track.streamIndex !== value.primary);
  const stream = take ?? (scene === "awaiting-alignment" && material === "full" ? alternate?.streamIndex : undefined) ?? value.primary;
  const extent = asset.media.durationUs! / 1e6;
  const edited = stream === value.primary;
  const openCut: ImportedMedia = material === "full" ? media : {
    ...media, name: "下集开场节选",
    workspace: makeImportedWorkspace(15, [...media.workspace.clipMap.values()].filter((clip) => clip.end <= 15 && clip.text)),
  };
  const projection = projectTrack(asset);

  function stop() {
    player.current?.pause();
    player.current = null;
    setPlaying(false);
  }

  function switchTrack(next: number, from = cursor) {
    stop();
    setCursor(from);
    setTake(next);
  }

  function play(next = stream, from = cursor) {
    stop();
    const recording = value.tracks.find((track) => track.streamIndex === next);
    if (!recording) return;
    const audio = new Audio(recording.audio);
    player.current = audio;
    audio.currentTime = Math.max(0, Math.min(extent, from));
    audio.ontimeupdate = () => {
      if (player.current !== audio) return;
      setCursor(Math.min(extent, audio.currentTime));
      if (audio.currentTime >= extent) stop();
    };
    audio.onended = () => { if (player.current === audio) stop(); };
    audio.onplaying = () => { if (player.current === audio) setPlaying(true); };
    void audio.play().catch(() => { if (player.current === audio) stop(); });
  }

  const audioTrack: SourceTrack = {
    name: material === "full" ? value.name : "下集开场节选",
    tracks: asset.media.tracks, track: stream, primary: value.primary, position: cursor, duration: extent, playing, error: "",
    waveforms,
    select: switchTrack,
    seek: (at) => { stop(); setCursor(at); },
    play: (at) => { if (playing && at === undefined) stop(); else play(stream, at); },
    solo: (next, at) => {
      if (playing && next === stream) { stop(); return; }
      switchTrack(next, at);
      play(next, at);
    },
  };

  const focus = scene === "selected" && edited && material === "full" ? [...openCut.workspace.clipMap.values()]
    .find((clip) => !clip.untranscribed && clip.end > 18)?.id : undefined;
  return <App saveStatus={__LOCAL_WORKBENCH_AUDIO__ ? "本机样稿" : "虚构样稿 · 合成提示音，非人声"}
    review={!edited && <section className="untimed-document">
      <h2>独立轨文稿待对齐</h2>
      <p>可单独试听当前音轨，切回主轨即可剪辑配套字幕。</p>
      {!__LOCAL_WORKBENCH_AUDIO__ && <p>合并轨字幕参考：{[...openCut.workspace.clipMap.values()].map(clip => clip.text).join("")}</p>}
    </section>}
    initialSelection={focus ? [focus] : undefined} key={`${material}:${stream}`} demo={edited ? openCut.workspace : projection.workspace}
    media={edited ? openCut : undefined} sourceTrack={edited ? undefined : audioTrack}
    trackControl={edited ? audioTrack : undefined} startAtSource={cursor} savedEdit={saved.current[material]}
    onSave={edited ? (edit) => { saved.current[material] = edit; } : undefined}
    sourceLibrary={{ assets: items, selected: material, busy: false, choose: (id) => {
      if (id === material) return;
      stop(); setTake(value.primary); setCursor(0); setMaterial(id);
    }, add: () => { stop(); setTake(value.primary); setCursor(0); setMaterial("opening"); } }} />;
}

const meta = { title: "文稿工作区", component: Studio } satisfies Meta<typeof Studio>;
export default meta;
type Story = StoryObj<typeof meta>;

export const ThreeTracks: Story = { name: "三轨访谈｜配套字幕", args: { scene: "three-tracks" } };
export const Selection: Story = { name: "从一处剪口开始", args: { scene: "selected" } };
export const MissingDocument: Story = { name: "独立轨｜文稿待对齐", args: { scene: "awaiting-alignment" } };
