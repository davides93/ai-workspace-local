// Italian messages for structured backend error codes and router exclusion codes.
export const errorsIt = {
  "error.wait_seconds": "{n, plural, one {# secondo} other {# secondi}}",
  "error.wait_minutes": "{n, plural, one {# minuto} other {# minuti}}",
  "error.wait_hours": "{n, plural, one {# ora} other {# ore}}",

  "error.auth.token_rate_limited": "Troppi token non validi da questo indirizzo: riprova tra {wait}.",
  "error.auth.token_expired": "Il token è scaduto: ne serve uno nuovo.",
  "error.auth.token_revoked": "Il token è stato revocato: accoppia di nuovo il dispositivo o crea un nuovo token.",
  "error.auth.pairing_token_required": "Serve il token di pairing per l'accesso dalla rete.",
  "error.auth.no_token_to_leave": "Nessun token da lasciare: questa richiesta non ne usa uno.",
  "error.auth.owner_token_over_lan":
    "Il token di questo computer, usato da un altro dispositivo senza TLS, ha solo i permessi di un dispositivo accoppiato: per questa funzione apri AI Workspace su questo computer, oppure attiva TLS (server.tls) o accoppia di nuovo il dispositivo.",
  "error.auth.gateway_scope_denied":
    "Questo token di app non ha il permesso per questo servizio: crealo con l'ambito giusto in Sicurezza → Accessi e rete.",
  "error.auth.insufficient_scope":
    "Questo token non ha il permesso per questa funzione: serve l'accesso completo di questo computer.",
  "error.auth.direct_url_denied":
    "Questo token non ha il permesso per ispezionare URL diretti: serve l'accesso completo di questo computer.",

  "error.pair.invalid_code": "Codice di pairing non valido.",
  "error.pair.rate_limited": "Troppi tentativi di pairing falliti: riprova tra {wait}.",

  "error.http.not_found": "Percorso non trovato.",
  "error.http.method_not_allowed": "Metodo non consentito per questo percorso.",

  "error.request.invalid_data": "Dati non validi: {detail}",
  "error.request.invalid_json": "JSON non valido: {detail}",
  "error.request.missing_json_content_type": "Serve l'intestazione Content-Type: application/json.",
  "error.request.payload_too_large": "Il corpo della richiesta è troppo grande.",
  "error.request.unreadable_body": "Impossibile leggere il corpo della richiesta.",
  "error.request.invalid_query": "Parametri non validi: {detail}",
  "error.request.invalid_path": "Indirizzo non valido: {detail}",

  "error.run.runtime_unavailable": "Runtime non disponibile: {detail}",

  "error.router.insufficient_memory":
    "memoria insufficiente: servono ~{need} anche con contesto {min_context}, ne restano ~{have}",
  "error.router.remote_disallowed": "è un altro dispositivo o un server remoto: il profilo non lo consente",
  "error.router.not_implemented": "non ancora implementato in questa versione",
  "error.router.unsupported": "non supportato su questo sistema",
  "error.router.unsupported_detail": "{detail}",
  "error.router.native_plugin_required": "serve il plugin nativo dell'app",
  "error.router.not_installed": "non installato",
  "error.router.not_installed_hint": "non installato ({hint})",
  "error.router.unreachable": "non raggiungibile",
  "error.router.stopped_detail": "{detail}",
  "error.router.error": "in errore",
  "error.router.error_detail": "{detail}",
  "error.router.recent_failure": "ha già fallito da poco con questo modello: {detail}",
  "error.router.missing_accelerator": "serve {required}, che qui non c'è",
  "error.router.incompatible_accelerator": "serve {required}, che qui non è tra quelli presenti ({available})",
  "error.router.no_paired_devices": "nessun dispositivo accoppiato",
  "error.router.no_paired_device_for_model": "nessun dispositivo accoppiato offre questo modello",
  "error.router.peer_insufficient_memory":
    "nessun dispositivo accoppiato ha memoria per il modello: servono ~{need}, il maggiore ne ha ~{best}",
  "error.router.no_remote_model": "nessun modello remoto configurato o rilevato sull'endpoint",
} as const;
