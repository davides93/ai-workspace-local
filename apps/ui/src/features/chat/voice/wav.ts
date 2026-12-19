/**
 * Audio helpers for voice mode, all pure: concatenation, resampling and WAV encoding of the
 * microphone samples (whisper.cpp wants 16 kHz mono 16-bit PCM).
 */

export const TARGET_RATE = 16_000;

export function concat(parts: Float32Array[]): Float32Array {
  const out = new Float32Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

/** Box-filter resampling: averaging each output window also removes most aliasing. */
export function resample(input: Float32Array, from: number, to: number): Float32Array {
  if (from === to) return input;
  const ratio = from / to;
  const out = new Float32Array(Math.floor(input.length / ratio));
  for (let i = 0; i < out.length; i++) {
    const start = Math.floor(i * ratio);
    const end = Math.min(input.length, Math.max(start + 1, Math.floor((i + 1) * ratio)));
    let sum = 0;
    for (let j = start; j < end; j++) sum += input[j];
    out[i] = sum / (end - start);
  }
  return out;
}

/** 16-bit PCM mono WAV, header included. */
export function wavBytes(samples: Float32Array, rate: number): Uint8Array<ArrayBuffer> {
  const buf = new ArrayBuffer(44 + samples.length * 2);
  const v = new DataView(buf);
  const ascii = (at: number, s: string) => {
    [...s].forEach((c, i) => {
      v.setUint8(at + i, c.charCodeAt(0));
    });
  };
  ascii(0, "RIFF");
  v.setUint32(4, 36 + samples.length * 2, true);
  ascii(8, "WAVE");
  ascii(12, "fmt ");
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true); // PCM
  v.setUint16(22, 1, true); // mono
  v.setUint32(24, rate, true);
  v.setUint32(28, rate * 2, true);
  v.setUint16(32, 2, true);
  v.setUint16(34, 16, true);
  ascii(36, "data");
  v.setUint32(40, samples.length * 2, true);
  for (let i = 0; i < samples.length; i++) {
    const x = Math.max(-1, Math.min(1, samples[i]));
    v.setInt16(44 + i * 2, x < 0 ? x * 0x8000 : x * 0x7fff, true);
  }
  return new Uint8Array(buf);
}

export function encodeWav(samples: Float32Array, rate: number): Blob {
  return new Blob([wavBytes(samples, rate)], { type: "audio/wav" });
}

/** Duration of a WAV made by [`wavBytes`] (16-bit mono), in milliseconds. */
export function wavDurationMs(sizeBytes: number, rate = TARGET_RATE): number {
  return Math.round((Math.max(0, sizeBytes - 44) / 2 / rate) * 1000);
}
