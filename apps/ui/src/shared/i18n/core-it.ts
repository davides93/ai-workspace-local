// Boot-critical Italian core catalog: the 9 shell/common namespaces plus the cross-namespace keys
// referenced by eager shell files. Tested against `it.ts` in `i18n.test.ts` to prevent drift.
import type { MessageKey } from "./it";
import { approvalsIt } from "./messages/it/approvals";
import { askIt } from "./messages/it/ask";
import { commonIt } from "./messages/it/common";
import { errorsIt } from "./messages/it/errors";
import { libIt } from "./messages/it/lib";
import { mcpIt } from "./messages/it/mcp";
import { navIt } from "./messages/it/nav";
import { pairingIt } from "./messages/it/pairing";
import { shellIt } from "./messages/it/shell";
import { uiIt } from "./messages/it/ui";

export const coreIt: Partial<Record<MessageKey, string>> = {
  ...approvalsIt,
  ...askIt,
  ...commonIt,
  ...errorsIt,
  ...libIt,
  ...mcpIt,
  ...navIt,
  ...pairingIt,
  ...shellIt,
  ...uiIt,
  // Cross-namespace keys referenced by eager shell files (MoreSheet, Rail, InboxBadge,
  // ViewRequestPrompt, PairingScreen, shared/lib/routing, models/api, ApprovalCard, ask/model).
  "inbox.dal_tuo_assistente": "Dal tuo assistente",
  "documents.documenti": "Documenti",
  "browser.view_title": "Il computer dell'agente",
  "collab.open": "Lavori in background",
  "containers.voce_menu": "Un computer per i tuoi agenti",
  "settings.privacy_solo_locale": "Modalità offline rigorosa",
  "settings.privacy_solo_locale_dettaglio":
    "Blocca i modelli cloud, la ricerca sul web, gli aggiornamenti automatici e la lettura del web dell'assistente proattivo.",
  "settings.privacy_cosa_esce": "Cosa può uscire da questo dispositivo",
  "settings.privacy_e_controllo": "Privacy e controllo",
  "settings.notifiche": "Notifiche",
  "inbox.1_proposta_in_attesa": "1 proposta in attesa",
  "inbox.proposte_in_attesa": "{n} proposte in attesa",
  "browser.ask_title": "Un dispositivo vuole guardare",
  "browser.ask_allow": "Consenti per 10 minuti",
  "browser.ask_deny": "Non ora",
  "browser.ask_body": "«{device}» chiede di vedere il browser dell'agente.",
  "browser.ask_hint":
    "Vedrà solo le immagini, per 10 minuti, e non potrà toccare nulla. La richiesta scade tra {left}.",
  "browser.viewing_now": "Ti stanno guardando il browser: {devices}",
  "browser.viewing_stop": "Basta",
  "devices.il_codice_e_di_6": "Il codice è di 6 cifre",
  "chat.routing_pill_local": "Solo sul dispositivo",
  "chat.routing_pill_ask": "Cloud: Chiedi",
  "chat.routing_pill_auto": "Cloud: Auto",
  "models.download_completato": "Download completato: {name}",
  "models.download_non_riuscito": "Download non riuscito: {reason}",
  "models.download_riavviato": "Download riavviato",
  "models.download_rimosso_dalla_lista": "Download rimosso dalla lista",
  "models.download_rimossi_dalla_lista": "{n} download rimossi dalla lista",
  "models.modello_eliminato_dal_disco": "Modello eliminato dal disco",
  "models.load_config_salvato": "Impostazioni di caricamento salvate",
  "models.load_config_ripristinato": "Impostazioni di caricamento ripristinate ai valori del runtime",
  "chat.privacy_image_consent_title": "Privacy cloud · Immagine in attesa",
  "chat.privacy_image_allowed": "Immagine consentita una volta",
  "chat.privacy_image_kept_stripped": "Immagine rimossa",
  "chat.privacy_image_consent_body":
    "{n, plural, one {# immagine allegata è stata fermata dalla politica per le immagini cloud prima di inviarla a {target}.} other {# immagini allegate sono state fermate dalla politica per le immagini cloud prima di inviarla a {target}.}}",
  "chat.privacy_allow_image_once": "Consenti immagine una volta",
  "chat.privacy_keep_stripped": "Mantieni rimossa",
  "browser.handover_chiuso_non_finito": "Non hai completato il passaggio nel browser.",
  "browser.handover_chiuso_restituito": "Hai restituito il browser all'agente.",
  "browser.handover_chiuso_non_posso": "Hai detto che non potevi intervenire ora.",
};
