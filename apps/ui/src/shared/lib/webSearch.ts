import type { WebSearchMode } from "../api/types";
import { t } from "../i18n";

/** The per-chat web search choices, in the order they are shown. */
export const WEB_SEARCH_MODES: WebSearchMode[] = ["auto", "on", "off"];

export const WEB_SEARCH_LABEL: Record<WebSearchMode, string> = {
  get auto() {
    return t("lib.web_search_auto");
  },
  get on() {
    return t("lib.web_search_attiva");
  },
  get off() {
    return t("lib.web_search_spenta");
  },
};

/** One sentence per choice, for option hints and tooltips. */
export const WEB_SEARCH_HINT: Record<WebSearchMode, string> = {
  get auto() {
    return t("lib.web_search_hint_auto");
  },
  get on() {
    return t("lib.web_search_hint_on");
  },
  get off() {
    return t("lib.web_search_hint_off");
  },
};

export const isWebSearchMode = (v: unknown): v is WebSearchMode => v === "auto" || v === "on" || v === "off";

/** What the chat uses for a run: the choice made in this session, else automatic. */
export const effectiveWebSearch = (chosen: WebSearchMode | undefined): WebSearchMode => chosen ?? "auto";
