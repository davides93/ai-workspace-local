// Boot-critical English core catalog: the 9 shell/common namespaces plus the cross-namespace keys
// referenced by eager shell files. Tested against `en.ts` in `i18n.test.ts` to prevent drift.
import type { MessageKey } from "./it";
import { approvalsEn } from "./messages/en/approvals";
import { askEn } from "./messages/en/ask";
import { commonEn } from "./messages/en/common";
import { errorsEn } from "./messages/en/errors";
import { libEn } from "./messages/en/lib";
import { mcpEn } from "./messages/en/mcp";
import { navEn } from "./messages/en/nav";
import { pairingEn } from "./messages/en/pairing";
import { shellEn } from "./messages/en/shell";
import { uiEn } from "./messages/en/ui";

export const coreEn: Partial<Record<MessageKey, string>> = {
  ...approvalsEn,
  ...askEn,
  ...commonEn,
  ...errorsEn,
  ...libEn,
  ...mcpEn,
  ...navEn,
  ...pairingEn,
  ...shellEn,
  ...uiEn,
  // Cross-namespace keys referenced by eager shell files (MoreSheet, Rail, InboxBadge,
  // ViewRequestPrompt, PairingScreen, shared/lib/routing, models/api, ApprovalCard, ask/model).
  "inbox.dal_tuo_assistente": "From your assistant",
  "documents.documenti": "Documents",
  "browser.view_title": "The agent's computer",
  "collab.open": "Background tasks",
  "containers.voce_menu": "A computer for your agents",
  "settings.privacy_solo_locale": "Strict offline mode",
  "settings.privacy_solo_locale_dettaglio":
    "Blocks cloud models, web search, automatic updates, and proactive web reading.",
  "settings.privacy_cosa_esce": "What can leave this device",
  "settings.privacy_e_controllo": "Privacy and control",
  "settings.notifiche": "Notifications",
  "inbox.1_proposta_in_attesa": "1 suggestion waiting",
  "inbox.proposte_in_attesa": "{n} suggestions waiting",
  "browser.ask_title": "A device wants to watch",
  "browser.ask_allow": "Allow for 10 minutes",
  "browser.ask_deny": "Not now",
  "browser.ask_body": "“{device}” asks to see the agent's browser.",
  "browser.ask_hint":
    "It will see images only, for 10 minutes, and cannot touch anything. The request expires in {left}.",
  "browser.viewing_now": "Someone is watching your browser: {devices}",
  "browser.viewing_stop": "Stop",
  "devices.il_codice_e_di_6": "The code is 6 digits",
  "chat.routing_pill_local": "On-device only",
  "chat.routing_pill_ask": "Cloud: Ask",
  "chat.routing_pill_auto": "Cloud: Auto",
  "models.download_completato": "Download complete: {name}",
  "models.download_non_riuscito": "Download failed: {reason}",
  "models.download_riavviato": "Download restarted",
  "models.download_rimosso_dalla_lista": "Download removed from the list",
  "models.download_rimossi_dalla_lista": "{n} downloads removed from the list",
  "models.modello_eliminato_dal_disco": "Model deleted from disk",
  "models.load_config_salvato": "Load defaults saved",
  "models.load_config_ripristinato": "Load defaults reset to runtime defaults",
  "chat.privacy_image_consent_title": "Cloud privacy · Image held",
  "chat.privacy_image_allowed": "Image allowed once",
  "chat.privacy_image_kept_stripped": "Kept stripped",
  "chat.privacy_image_consent_body":
    "{n, plural, one {# attached image was held by your cloud image policy before sending to {target}.} other {# attached images were held by your cloud image policy before sending to {target}.}}",
  "chat.privacy_allow_image_once": "Allow image once",
  "chat.privacy_keep_stripped": "Keep stripped",
  "browser.handover_chiuso_non_finito": "You did not finish the step in the browser.",
  "browser.handover_chiuso_restituito": "You gave the browser back to the agent.",
  "browser.handover_chiuso_non_posso": "You said you could not step in right now.",
};
