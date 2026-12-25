import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { t as tr } from "../../shared/i18n";
import { toast } from "../../shared/lib/toast";
import { useHotkey } from "../../shared/lib/useHotkey";
import { useTranscribe, useVoiceStatus } from "./api";
import type { ApprovalItem, Item } from "./model/items";
import { approvalAnnouncement, type Convo, replyToSpeak } from "./model/voiceReply";
import { useReader } from "./useReader";
import { micSupported, type Recording, record, voiceError } from "./voice/capture";
export type Dictation = "off" | "rec" | "busy";

export interface VoiceInput {
  /** Open session (voice needs one to talk to). */
  sessionId: string | null;
  /** The conversation can take a message. */
  ready: boolean;
  running: boolean;
  items: Item[];
  /** Confirmations the agent is waiting for. */
  pending: ApprovalItem[];
  /** Sends a message; `onRejected` runs when the run could not start. */
  send: (text: string, onRejected?: () => void) => void;
  /** Adds dictated text to the message box. */
  insertText: (text: string) => void;
}

/**
 * Voice in the chat: dictation into the message box, and the hands-free conversation (listen →
 * send → read the reply aloud with the neural voice or a local system voice → listen again). Esc, or leaving the
 * session, ends the conversation. Audio capture, speech and the reply text live in `voice/` and
 * `model/voiceReply.ts`; this hook only sequences them.
 */
export function useVoice(input: VoiceInput) {
  const status = useVoiceStatus();
  const transcribe = useTranscribe();
  const reader = useReader();
  const [dictation, setDictation] = useState<Dictation>("off");
  const [convo, setConvo] = useState<Convo>("off");
  const [level, setLevel] = useState(0);
  const recording = useRef<Recording | null>(null);
  const speaking = useRef<AbortController | null>(null);
  // Monotonic token invalidated whenever the session changes or the hook unmounts, so stale
  // dictation recordings or transcriptions never write into a different chat.
  const dictationToken = useRef(0);
  // The async loop reads the state from here: it changes together with `setConvo`, not one render later.
  const convoRef = useRef<Convo>("off");
  // "sent": the message was handed to the conversation; "running": its run has started (so its end is the reply).
  const turn = useRef<"idle" | "sent" | "running">("idle");
  const latest = useRef(input);
  latest.current = input;

  const available = status.data?.available ?? true;
  const language = status.data?.language && status.data.language !== "auto" ? status.data.language : undefined;

  const goto = useCallback((c: Convo) => {
    convoRef.current = c;
    setConvo(c);
  }, []);

  const unavailable = () => {
    if (status.data && !status.data.available) {
      toast(tr("chat.voce_non_disponibile", { p: status.data.detail ?? "nessun motore di trascrizione" }), "crit");
      return true;
    }
    return false;
  };

  const stopDictation = useCallback(() => {
    dictationToken.current += 1;
    recording.current?.cancel();
    recording.current = null;
    setDictation("off");
    setLevel(0);
  }, []);

  const stopConvo = useCallback(() => {
    goto("off");
    turn.current = "idle";
    recording.current?.cancel();
    recording.current = null;
    speaking.current?.abort();
    speaking.current = null;
    setLevel(0);
  }, [goto]);

  const fail = useCallback(
    (e: unknown) => {
      stopConvo();
      toast(voiceError(e), "crit");
    },
    [stopConvo],
  );

  /** Reads `text` aloud with the engine's neural voice, else the preferred local system voice, if there is one. */
  const say = useCallback(
    (text: string, abort?: AbortController) => reader.read(text, { own: abort ?? new AbortController(), quiet: true }),
    [reader.read],
  );

  const dictate = async () => {
    if (dictation === "rec") return recording.current?.stop();
    if (dictation === "busy" || unavailable()) return;
    const token = ++dictationToken.current;
    const originSessionId = latest.current.sessionId;
    const stale = () => dictationToken.current !== token || latest.current.sessionId !== originSessionId;
    try {
      const rec = await record({ silenceMs: 2500, onLevel: setLevel });
      if (stale()) {
        rec.cancel();
        return;
      }
      recording.current = rec;
      setDictation("rec");
      const wav = await rec.result;
      if (recording.current === rec) recording.current = null;
      if (stale()) return;
      if (!wav) return toast(tr("chat.non_ho_sentito_nulla_riprova"));
      setDictation("busy");
      const t = await transcribe.mutateAsync({ wav, language });
      if (stale()) return;
      if (!t.text) return toast(tr("chat.nessuna_parola_riconosciuta"));
      latest.current.insertText(t.text);
    } catch (e) {
      if (!stale()) toast(voiceError(e), "crit");
    } finally {
      if (dictationToken.current === token) {
        recording.current = null;
        setDictation("off");
        setLevel(0);
      }
    }
  };

  /** One conversation turn: listen until a pause, transcribe, send. The reply is read in an effect. */
  const listen = async () => {
    // A function, so TypeScript does not narrow the ref across the awaits below.
    const stopped = () => convoRef.current === "off";
    try {
      goto("listening");
      const rec = await record({ silenceMs: 1100, noSpeechMs: 9000, maxMs: 60_000, onLevel: setLevel });
      if (stopped()) return rec.cancel();
      recording.current = rec;
      const wav = await rec.result;
      recording.current = null;
      if (stopped()) return;
      if (!wav) {
        stopConvo();
        return toast(tr("chat.conversazione_a_voce_in_pausa"));
      }
      goto("transcribing");
      const t = await transcribe.mutateAsync({ wav, language });
      if (stopped()) return;
      if (!t.text) return void listen();
      goto("thinking");
      turn.current = "sent";
      latest.current.send(t.text, stopConvo);
    } catch (e) {
      fail(e);
    }
  };

  const toggleConvo = () => {
    if (convo !== "off") return stopConvo();
    if (!input.sessionId || !input.ready) return toast(tr("chat.apri_o_crea_una_sessione"));
    if (unavailable() || input.running) return;
    void listen();
  };

  // The voice turn's run ended: read the reply aloud, then listen again.
  useEffect(() => {
    if (convo !== "thinking") return;
    if (input.running) {
      if (turn.current === "sent") turn.current = "running";
      return;
    }
    if (turn.current !== "running") return;
    turn.current = "idle";
    const text = replyToSpeak(latest.current.items);
    goto("speaking");
    void (async () => {
      const ac = new AbortController();
      speaking.current = ac;
      await say(text, ac);
      speaking.current = null;
      if (convoRef.current === "speaking") void listen();
    })();
    // `listen` and `say` read everything through refs: only the run and the conversation state matter here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [input.running, convo]);

  // Hands-free: say that the agent waits for a confirmation (answering it stays a deliberate tap).
  const announced = useRef<string | null>(null);
  const firstPending = input.pending[0]?.req;
  useEffect(() => {
    if (convo !== "thinking" || !firstPending || announced.current === firstPending.id) return;
    announced.current = firstPending.id;
    void say(approvalAnnouncement(firstPending));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [convo, firstPending?.id]);

  // Leaving the session (or the page) ends the conversation and discards any in-flight dictation.
  useEffect(() => {
    return () => {
      stopConvo();
      stopDictation();
    };
  }, [input.sessionId, stopConvo, stopDictation]);
  useHotkey({ key: "Escape" }, () => {
    if (convoRef.current !== "off") stopConvo();
  });

  const dictateRef = useRef(dictate);
  dictateRef.current = dictate;
  const toggleConvoRef = useRef(toggleConvo);
  toggleConvoRef.current = toggleConvo;
  const stableToggleDictation = useCallback(() => void dictateRef.current(), []);
  const stableToggleConvo = useCallback(() => toggleConvoRef.current(), []);
  const supported = micSupported();
  const hasSession = !!input.sessionId;
  const canConvo = hasSession && input.ready && !input.running && available;
  const waitingApproval = convo === "thinking" && input.pending.length > 0;

  return useMemo(
    () => ({
      status: status.data,
      supported,
      available,
      hasSession,
      canConvo,
      dictation,
      convo,
      level,
      waitingApproval,
      toggleDictation: stableToggleDictation,
      toggleConvo: stableToggleConvo,
      stopConvo,
    }),
    [
      status.data,
      supported,
      available,
      hasSession,
      canConvo,
      dictation,
      convo,
      level,
      waitingApproval,
      stableToggleDictation,
      stableToggleConvo,
      stopConvo,
    ],
  );
}

export type VoiceController = ReturnType<typeof useVoice>;
