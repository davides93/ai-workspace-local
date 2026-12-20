import type { RunStatus } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import type { Item } from "./items";
export type NoticeTone = "neutral" | "warn" | "crit";

/**
 * What a note offers: retrying a failed/cancelled run in place, or (in the simple interface, where a
 * section link would lead somewhere hidden) putting a sentence in the message box for the assistant.
 */
export type NoticeAction = { kind: "ask"; label: string; text: string } | { kind: "retry"; label: string };

export interface RunNoticeInfo {
  tone: NoticeTone;
  icon: string;
  title: string;
  hint?: string;
  /** Developer mode: a link to the section that helps. */
  link?: { to: string; label: string };
  /** Inline actions on the notice (retry in both modes, or ask-assistant in Simple mode). */
  actions?: NoticeAction[];
}

const askAssistant = (text: string): NoticeAction => ({ kind: "ask", label: t("chat.chiedi_all_assistente"), text });
const retryRunAction = (): NoticeAction => ({ kind: "retry", label: t("chat.riprova_run") });

/**
 * How a failed run is told. The backend marks the end of a run with `RUN_ERROR` and a code:
 * `cancelled` (the user stopped it: not an error), `runtime` (the model backend failed),
 * `hook_blocked` (a UserPromptSubmit hook refused the prompt). Anything else is a generic failure.
 * `simple`: the simple interface has none of the sections the links point to, so it offers inline retry.
 */
export function describeRunError(code?: string, simple = false): RunNoticeInfo {
  switch (code) {
    case "cancelled":
      return {
        tone: "neutral",
        icon: "stop",
        title: t("chat.run_interrotto"),
        hint: t("chat.hai_fermato_l_esecuzione_quello"),
        actions: [retryRunAction()],
      };
    case "runtime":
      return simple
        ? {
            tone: "crit",
            icon: "alert",
            title: t("chat.errore_del_runtime"),
            hint: t("chat.il_modello_non_ha_risposto_semplice"),
            actions: [retryRunAction()],
          }
        : {
            tone: "crit",
            icon: "alert",
            title: t("chat.errore_del_runtime"),
            hint: t("chat.il_modello_non_ha_risposto"),
            actions: [retryRunAction()],
            link: { to: "/runtimes", label: t("chat.apri_i_runtime") },
          };
    case "hook_blocked":
      return simple
        ? {
            tone: "warn",
            icon: "shield",
            title: t("chat.bloccato_da_un_hook"),
            hint: t("chat.un_hook_di_sicurezza_ha"),
          }
        : {
            tone: "warn",
            icon: "shield",
            title: t("chat.bloccato_da_un_hook"),
            hint: t("chat.un_hook_di_sicurezza_ha"),
            link: { to: "/security/hooks", label: t("chat.vedi_gli_hook") },
          };
    default:
      return { tone: "crit", icon: "alert", title: t("chat.run_non_riuscito"), actions: [retryRunAction()] };
  }
}

/** The small note under a message whose images the model cannot see. */
export const attachmentsNotice = (simple = false): RunNoticeInfo =>
  simple
    ? {
        tone: "warn",
        icon: "alert",
        title: t("chat.questo_modello_non_vede_le"),
        hint: t("chat.l_immagine_e_stata_allegata_semplice"),
        actions: [askAssistant(t("chat.richiesta_modello_con_visione"))],
      }
    : {
        tone: "warn",
        icon: "alert",
        title: t("chat.questo_modello_non_vede_le"),
        hint: t("chat.l_immagine_e_stata_allegata"),
        link: { to: "/models", label: t("chat.apri_modelli") },
      };

/** The standard texts of the backend need no repeating under a title that already says it. */
export const isStandardErrorMessage = (code: string | undefined, message: string): boolean =>
  (code === "cancelled" && /^Run annullato/i.test(message)) || message.trim() === "";

/**
 * Error code of a run error that was stored in the history. The live `RUN_ERROR` event carries a `code`, the stored
 * `system` message (`aiw.run_error`) only the text, so the code is read back from the wording of the runner
 * (crates/aiw-agent/src/runner.rs); anything else is a generic failure.
 */
export function runErrorCode(message: string): string | undefined {
  const m = message.trim();
  if (/^Run annullato/i.test(m)) return "cancelled";
  if (/^(Errore del runtime|Runtime non disponibile)\b/.test(m)) return "runtime";
  if (/^Prompt bloccato da un hook\b/.test(m)) return "hook_blocked";
  return undefined;
}

/** Prefixes that only repeat the title of the row ("Errore del runtime: …" under "Errore del runtime"). */
const TITLE_PREFIX: Record<string, RegExp> = {
  runtime: /^Errore del runtime:\s*/,
  hook_blocked: /^Prompt bloccato da un hook:\s*/,
};

/** The text shown under the title of an error row, or undefined when the title already says everything. */
export function errorDetail(
  code: string | undefined,
  message: string,
  params?: Record<string, unknown>,
): string | undefined {
  if (params) {
    if (code === "cancelled") return undefined;
    if (code === "hook_blocked" && typeof params.reason === "string") {
      const reason = params.reason.trim();
      return reason === "" ? undefined : reason.charAt(0).toUpperCase() + reason.slice(1);
    }
    if (code === "runtime" && typeof params.detail === "string") {
      const detail = params.detail.trim();
      if (detail === "") return undefined;
      if (params.kind === "unavailable") return t("error.run.runtime_unavailable", { detail });
      return detail.charAt(0).toUpperCase() + detail.slice(1);
    }
    if (typeof params.detail === "string") {
      const detail = params.detail.trim();
      return detail === "" ? undefined : detail;
    }
  }
  if (isStandardErrorMessage(code, message)) return undefined;
  const prefix = code ? TITLE_PREFIX[code] : undefined;
  const text = (prefix ? message.replace(prefix, "") : message).trim();
  // What follows the prefix starts a sentence of its own.
  return text === "" ? undefined : prefix ? text.charAt(0).toUpperCase() + text.slice(1) : text;
}

/**
 * Note under a history that ends with a stopped or failed run: the stored messages hold what the
 * run produced, but not how it ended (that came with the live events, which are gone).
 */
export function lastRunNotice(
  status: RunStatus | undefined,
  items: Item[],
  running: boolean,
  simple = false,
): RunNoticeInfo | null {
  if (running || items.length === 0 || items[items.length - 1].kind === "error") return null;
  if (status === "cancelled") {
    return {
      tone: "neutral",
      icon: "stop",
      title: t("chat.l_ultimo_run_e_stato"),
      hint: t("chat.il_lavoro_gia_svolto_e"),
      actions: [retryRunAction()],
    };
  }
  if (status === "failed") {
    return simple
      ? {
          tone: "crit",
          icon: "alert",
          title: t("chat.l_ultimo_run_non_e"),
          hint: t("chat.qui_sopra_c_e_quello_semplice"),
          actions: [retryRunAction()],
        }
      : {
          tone: "crit",
          icon: "alert",
          title: t("chat.l_ultimo_run_non_e"),
          hint: t("chat.qui_sopra_c_e_quello"),
          actions: [retryRunAction()],
          link: { to: "/runtimes", label: t("chat.apri_i_runtime") },
        };
  }
  return null;
}
