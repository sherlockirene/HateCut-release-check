import { useCallback, useEffect, useRef, useState } from "react";
import { renderChannel, type Span } from "../timeline/timeline";

export function useAudio(supplied?: AudioBuffer, active = true) {
  const context = useRef<AudioContext | null>(null);
  const node = useRef<AudioBufferSourceNode | null>(null);
  const frame = useRef(0);
  const request = useRef(0);
  const buffer = supplied ?? null;
  const [error, setError] = useState("");
  const [playing, setPlaying] = useState("");
  const [position, setPosition] = useState(0);

  useEffect(() => {
    if (!active) {
      setPlaying("");
      return;
    }
    return () => {
      request.current++;
      cancelAnimationFrame(frame.current);
      if (context.current) void context.current.close();
      context.current = null;
      node.current = null;
    };
  }, [active, supplied]);

  const stop = useCallback(() => {
    request.current++;
    cancelAnimationFrame(frame.current);
    if (node.current) {
      node.current.onended = null;
      node.current.stop();
      node.current = null;
    }
    setPlaying("");
  }, []);

  async function play(key: string, spans: Span[], offset = 0) {
    stop();
    if (!buffer || !spans.length) return;
    const run = request.current;
    try {
      const audio = context.current ?? new AudioContext();
      context.current = audio;
      await audio.resume();
      if (run !== request.current) return;
      const samples = renderChannel(buffer, spans);
      if (!samples.length) return;
      const clip = audio.createBuffer(buffer.numberOfChannels, samples.length, buffer.sampleRate);
      clip.copyToChannel(samples, 0);
      for (let channel = 1; channel < buffer.numberOfChannels; channel++) {
        clip.copyToChannel(renderChannel(buffer, spans, channel), channel);
      }
      const player = audio.createBufferSource();
      player.buffer = clip;
      player.connect(audio.destination);
      node.current = player;
      player.onended = stop;
      const started = audio.currentTime;
      setPlaying(key);
      setPosition(offset);
      function follow() {
        setPosition(offset + audio.currentTime - started);
        frame.current = requestAnimationFrame(follow);
      }
      frame.current = requestAnimationFrame(follow);
      player.start();
    } catch {
      if (run === request.current) setError("播放失败。请重新加载后再试。");
    }
  }

  return { buffer, error, playing, position, play, stop };
}
