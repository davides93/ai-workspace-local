// English messages of "common". One entry per line; must have exactly the keys of the Italian file.
import type { commonIt } from "../it/common";

export const commonEn: Record<keyof typeof commonIt, string> = {
  "time.now": "now",
  "time.days": "{n} d",
  "common.language": "Language",
  "common.language_auto_short": "Automatic",
  "common.language_hint":
    "Automatic follows the language of your device. It also sets the language of the assistants' replies in new conversations.",
  "common.error_unknown": "Unknown error",
  "common.error_network": "Couldn't reach the workspace. Check your connection.",
  "common.error_timeout": "The request timed out. Please try again.",
  "error.cloud_egress_blocked":
    "Remote cloud models are blocked (Settings → Privacy → Local only): choose a local model or allow remote models to use {runtime_id}.",
  "common.runtime_unloaded": "{name} unloaded from memory",
};
