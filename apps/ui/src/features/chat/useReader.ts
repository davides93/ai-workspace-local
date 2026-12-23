import { useCallback, useRef, useState } from "react";
import { useApi } from "../../shared/api/context";
import { t } from "../../shared/i18n";
import { toast } from "../../shared/lib/toast";
import { useHotkey } from "../../shared/lib/useHotkey";
import { useConfig } from "../settings/api";
import { cloudMaskingMode } from "../settings/model/privacy";
import { useVoiceStatus } from "./api";
import { playSpeech } from "./voice/playback";
import { type ReaderDeps, readAloud } from "./voice/reader";
import { speak as speakSystem, voiceFor } from "./voice/tts";

// One reading at a time in the whole app: starting another stops the one that speaks.
let active: AbortController | null = null;

export interface ReadAloudOptions {
  /** A controller the caller keeps, to stop the reading (the voice conversation). */
  own?: AbortController;
  /** No notice when the device has no voice at all. */
  quiet?: boolean;
  /** Language of the text, when the caller knows it (otherwise the setting, then a guess). */
  language?: string;
}

/**
 * Reads text aloud: with the engine's neural voice when it speaks the language (sentence by
 * sentence, the next one requested while the current one plays), with the system's local voices
 * otherwise or when the engine fails. `read` resolves when done or stopped. Esc stops a reading started here.
 */
export function useReader() {
  const api = useApi();
  const status = useVoiceStatus();
  const latest = useRef(status.data);
  latest.current = status.data;
  const mine = useRef<AbortController | null>(null);
  const [speaking, setSpeaking] = useState(false);

  const stop = useCallback(() => {
    mine.current?.abort();
  }, []);

  const read = useCallback(
    async (markdown: string, { own, quiet = false, language: forced }: ReadAloudOptions = {}): Promise<void> => {
      const st = latest.current;
      if (!markdown.trim()) return;
      active?.abort();
      const ac = own ?? new AbortController();
      active = ac;
      const ours = !own;
      if (ours) {
        mine.current = ac;
        setSpeaking(true);
      }
      let heard = false;
      const deps: ReaderDeps = {
        synth: (text, language) => api.speak({ text, language: language || undefined }, ac.signal),
        play: (s, signal) => {
          heard = true;
          return playSpeech(s, signal);
        },
        system: async (text, language, voice, signal) => {
          const v = await voiceFor(language, voice);
          if (!text || !v || signal.aborted) return;
          heard = true;
          await speakSystem(text, v, signal);
        },
      };
      try {
        await readAloud(
          markdown,
          {
            tts: st?.tts,
            language: forced ?? (st?.language && st.language !== "auto" ? st.language : undefined),
            voice: st?.tts_voice ?? "",
            fallbackLanguage: navigator.language || "it",
            signal: ac.signal,
            onFallback: (why) => toast(t("chat.voce_neurale_non_disponibile_leggo", { why })),
          },
          deps,
        );
        if (!heard && !quiet && !ac.signal.aborted) toast(t("chat.nessuna_voce_disponibile_su_questo"));
      } finally {
        if (active === ac) active = null;
        if (ours) {
          mine.current = null;
          setSpeaking(false);
        }
      }
    },
    [api],
  );

  useHotkey({ key: "Escape" }, () => {
    if (mine.current) stop();
  });

  const remote = Boolean(status.data?.tts?.neural && status.data?.tts?.remote);
  // Whether the engine masks the text it sends there; unknown until the configuration is read.
  const config = useConfig();
  const masked = config.isSuccess ? cloudMaskingMode(config.data.effective) !== "off" : undefined;

  return { read, stop, speaking, remote, masked };
}
