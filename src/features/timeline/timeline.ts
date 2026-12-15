export type Span = { start: number; end: number };
export type Clip = Span & {
  id: string;
  text?: string;
  group?: number;
  risk?: string;
};
export type Edit = { order: string[]; deleted: string[] };

export function duration(spans: Span[]) {
  return spans.reduce((total, span) => total + span.end - span.start, 0);
}

export function editSpans(clips: Clip[], edit: Edit): Span[] {
  const byId = new Map(clips.map((clip) => [clip.id, clip]));
  const deleted = new Set(edit.deleted);
  const result: Span[] = [];
  for (const id of edit.order) {
    const clip = byId.get(id);
    if (!clip || deleted.has(id)) continue;
    const last = result[result.length - 1];
    if (last && Math.abs(last.end - clip.start) < 0.0001) {
      last.end = clip.end;
    } else {
      result.push({ start: clip.start, end: clip.end });
    }
  }
  return result;
}

export function reviewOffset(clips: Clip[], edit: Edit, id: string) {
  const index = edit.order.indexOf(id);
  return duration(editSpans(clips, { ...edit, order: edit.order.slice(0, Math.max(0, index)) }));
}

export function moveClip(order: string[], id: string, delta: number) {
  const at = order.indexOf(id);
  const target = at + delta;
  if (at < 0 || target < 0 || target >= order.length) return order;
  const next = [...order];
  next.splice(at, 1);
  next.splice(target, 0, id);
  return next;
}

export function sliceSpans(spans: Span[], start: number, end: number): Span[] {
  let cursor = 0;
  return spans.flatMap((span) => {
    const length = span.end - span.start;
    const left = Math.max(0, start - cursor);
    const right = Math.min(length, end - cursor);
    cursor += length;
    return right > left ? [{ start: span.start + left, end: span.start + right }] : [];
  });
}

export function renderChannel(buffer: AudioBuffer, spans: Span[], channel = 0) {
  const rate = buffer.sampleRate;
  const source = buffer.getChannelData(channel);
  const sections = spans.map(({ start, end }) =>
    source.subarray(Math.max(0, Math.round(start * rate)), Math.min(source.length, Math.round(end * rate))),
  );
  const result = new Float32Array(sections.reduce((size, part) => size + part.length, 0));
  let cursor = 0;
  for (const part of sections) {
    result.set(part, cursor);
    const fade = Math.min(Math.floor(rate * 0.005), Math.floor(part.length / 2));
    for (let i = 0; i < fade; i++) {
      result[cursor + i] *= i / fade;
      result[cursor + part.length - 1 - i] *= i / fade;
    }
    cursor += part.length;
  }
  return result;
}

export function waveFile(channels: Float32Array[], rate: number) {
  const length = channels[0].length * channels.length * 2;
  const bytes = new ArrayBuffer(44 + length);
  const view = new DataView(bytes);
  const tag = (offset: number, text: string) => {
    for (let i = 0; i < text.length; i++) view.setUint8(offset + i, text.charCodeAt(i));
  };
  tag(0, "RIFF");
  view.setUint32(4, 36 + length, true);
  tag(8, "WAVEfmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, channels.length, true);
  view.setUint32(24, rate, true);
  view.setUint32(28, rate * channels.length * 2, true);
  view.setUint16(32, channels.length * 2, true);
  view.setUint16(34, 16, true);
  tag(36, "data");
  view.setUint32(40, length, true);
  let offset = 44;
  for (let sample = 0; sample < channels[0].length; sample++) {
    for (const channel of channels) {
      const value = Math.max(-1, Math.min(1, channel[sample]));
      view.setInt16(offset, value * (value < 0 ? 32768 : 32767), true);
      offset += 2;
    }
  }
  return bytes;
}
