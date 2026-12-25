//! Layered configuration (architecture §7): `defaults → global → device → workspace`.
//! Each layer is a flat JSON object of dotted keys stored in its own file; later layers win.

use crate::api::{ConfigLayerView, ConfigView, SECRET_MASK};
use crate::locale::Locale;
use crate::schema::SettingsSchema;
use crate::sealed::{is_sealed, SecretCodec, SecretRead};
use crate::{Error, Result};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// How automatic routing treats remote/cloud endpoints (`routing.mode`).
/// Ordered from strictest (`LocalOnly`) to loosest (`HybridAuto`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum RoutingMode {
    #[default]
    LocalOnly,
    HybridAsk,
    HybridAuto,
}

impl RoutingMode {
    pub fn parse(s: &str) -> Self {
        Self::parse_strict(s).unwrap_or_default()
    }

    pub fn parse_strict(s: &str) -> Option<Self> {
        match s {
            "local_only" => Some(Self::LocalOnly),
            "hybrid_ask" => Some(Self::HybridAsk),
            "hybrid_auto" => Some(Self::HybridAuto),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalOnly => "local_only",
            Self::HybridAsk => "hybrid_ask",
            Self::HybridAuto => "hybrid_auto",
        }
    }

    /// Whether remote/cloud endpoints may be included as routing or escalation candidates.
    pub fn allows_remote(self) -> bool {
        !matches!(self, Self::LocalOnly)
    }

    /// Whether invoking a remote/cloud step requires explicit user confirmation first.
    pub fn requires_confirmation(self) -> bool {
        matches!(self, Self::HybridAsk)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Global,
    Device,
    Workspace,
}

impl Layer {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "global" => Ok(Layer::Global),
            "device" => Ok(Layer::Device),
            "workspace" => Ok(Layer::Workspace),
            other => Err(Error::Invalid(format!("livello di configurazione sconosciuto: `{other}` (usa global, device o workspace)"))),
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Layer::Global => "global",
            Layer::Device => "device",
            Layer::Workspace => "workspace",
        }
    }
}

/// Secret locations hidden from sandboxed commands unless the person removes them
/// (`sandbox.deny_read`). `~` is the home folder.
pub const DEFAULT_DENY_READ: &[&str] = &[
    "~/.ssh",
    "~/.gnupg",
    "~/.aws",
    "~/.azure",
    "~/.config/gcloud",
    "~/.config/gh",
    "~/.kube",
    "~/.docker/config.json",
    "~/.netrc",
    "~/.npmrc",
    "~/.pypirc",
    "~/.git-credentials",
    // Browser profiles (cookies, saved passwords).
    "~/.mozilla",
    "~/.config/google-chrome",
    "~/.config/chromium",
    "~/.config/BraveSoftware",
    "~/.config/microsoft-edge",
    "~/snap/firefox/common/.mozilla",
    "~/snap/chromium/common/chromium",
    "~/Library/Application Support/Google/Chrome",
    "~/Library/Application Support/Firefox",
    "~/Library/Application Support/BraveSoftware",
    "~/Library/Application Support/Microsoft Edge",
    "~/Library/Safari",
    // Keychains of the operating system.
    "~/Library/Keychains",
    "~/.local/share/keyrings",
];

/// Application-level settings exposed in the UI "Impostazioni" page.
pub fn app_schema() -> SettingsSchema {
    serde_json::from_value(json!({
        "type": "object",
        "properties": {
            "ui.mode": {"type": "string", "title": "Modalità dell'interfaccia", "description": "Semplice mostra solo le sezioni di uso quotidiano; Sviluppatore le mostra tutte", "enum": ["simple", "developer"], "default": "simple"},
            "ui.theme": {"type": "string", "title": "Tema", "enum": ["system", "light", "dark"], "default": "system"},
            "ui.language": {"type": "string", "title": "Lingua", "description": "Automatica segue la lingua del dispositivo; vale anche per le risposte degli assistenti nelle nuove conversazioni", "enum": ["auto", "it", "en"], "default": "auto"},
            "app.close_to_tray": {"type": "boolean", "title": "Chiudendo la finestra l'app resta attiva", "description": "Solo nell'app per computer: la finestra si nasconde e l'app continua a lavorare accanto all'orologio; per chiuderla davvero usa «Esci» dal suo menu", "default": true},
            "app.start_at_login": {"type": "boolean", "title": "Avvia l'app all'accesso al computer", "description": "Solo nell'app per computer (non nella versione dell'App Store): parte da sola, nascosta accanto all'orologio, quando accedi", "default": false},
            "app.notifications": {"type": "boolean", "title": "Avvisi sul computer", "description": "Solo nell'app per computer: ti avvisa quando serve una tua conferma, quando un lavoro è finito o un download è completo", "default": true},
            "runtimes.idle_ttl_minutes": {"type": "integer", "title": "Scarica automaticamente i modelli locali dopo (minuti)", "description": "Minuti di inattività prima di liberare RAM e VRAM dei modelli locali gestiti da AIW. 0 = disattivato (i modelli restano caricati finché non li espelli manualmente)", "default": 60, "minimum": 0, "maximum": 1440},
            "agent.default": {"type": "string", "title": "Agente predefinito", "default": "operator"},
            "approvals.timeout_s": {"type": "integer", "title": "Tempo massimo per rispondere a una richiesta di approvazione (secondi)", "description": "0 = nessun limite. Allo scadere la richiesta dell'agente viene rifiutata", "default": 0, "minimum": 0, "maximum": 86400},
            "policy.mode": {"type": "string", "title": "Modalità di approvazione (default)", "enum": ["plan", "ask", "auto-edit", "auto", "yolo"], "default": "ask"},
            "sandbox.mode": {"type": "string", "title": "Sandbox (default)", "enum": ["read-only", "workspace-write", "off"], "default": "workspace-write"},
            "sandbox.shell_network": {"type": "string", "title": "Rete della shell", "description": "off = i comandi della shell non hanno rete (per installare pacchetti o scaricare file serve «on»); on = rete aperta. Vale per Linux e macOS: su Windows la sandbox non può chiudere la rete. Un repository può solo chiuderla, mai aprirla", "enum": ["off", "on"], "default": "off"},
            "sandbox.shell_network_notice": {"type": "boolean", "title": "Avviso sulla rete della shell da mostrare", "description": "Messo a true dalla migrazione per le installazioni esistenti (la rete è rimasta accesa); l'interfaccia lo mostra una volta e lo spegne", "default": false},
            "sandbox.deny_read": {"type": "array", "title": "Cartelle e file nascosti ai comandi", "description": "Percorsi (~ è la tua cartella personale) che i comandi della shell e i server MCP isolati non possono né leggere né scrivere, e che i tool di file rifiutano. Le cartelle dati di AIW sono nascoste sempre. Togli una voce se un flusso di lavoro la richiede (per esempio ~/.ssh per git via ssh). Su Windows non ha effetto", "items": {"type": "string"}, "default": DEFAULT_DENY_READ},
            "sandbox.env_allow": {"type": "array", "title": "Variabili d'ambiente che i comandi possono ereditare", "description": "I comandi della shell non ereditano le variabili che sembrano segreti (*_TOKEN, *_KEY, *_SECRET, *PASSWORD*, AIW_*, credenziali cloud). Qui elenchi i nomi (o un prefisso che finisce con *) da lasciare passare", "items": {"type": "string"}, "default": []},
            "context.compact_at": {"type": "number", "title": "Compatta il contesto al", "default": 0.8, "minimum": 0.3, "maximum": 0.95, "step": 0.05},
            "agents.max_parallel_subagents": {"type": "integer", "title": "Subagenti in parallelo", "default": 3, "minimum": 1, "maximum": 8},
            "agents.budget.max_tokens": {"type": "integer", "title": "Budget di token per run (0 = nessun limite)", "description": "Somma di prompt e risposta di tutte le chiamate al modello, subagenti compresi; vale se l'agente non ha un suo limite", "default": 0, "minimum": 0},
            "agents.budget.max_turns": {"type": "integer", "title": "Budget di turni per run (0 = nessun limite)", "description": "Chiamate al modello di tutto il run, subagenti compresi; vale se l'agente non ha un suo limite", "default": 0, "minimum": 0},
            "agents.budget.max_seconds": {"type": "integer", "title": "Tempo massimo per run, in secondi (0 = nessun limite)", "description": "Vale se l'agente non ha un suo limite", "default": 0, "minimum": 0},
            "mcp.sampling.max_calls": {"type": "integer", "title": "Richieste di campionamento MCP per run", "description": "Quante volte, in un run, un server MCP con il campionamento attivo può chiedere una risposta al modello", "default": 5, "minimum": 1, "maximum": 50},
            "mcp.sampling.max_tokens": {"type": "integer", "title": "Token di campionamento MCP per run", "description": "Token (stimati) che le richieste di campionamento dei server MCP possono usare in un run; contano nel budget del run", "default": 8000, "minimum": 100},
            "routing.bandit": {"type": "boolean", "title": "Router a bandit tra i profili candidati degli agenti", "description": "Per gli agenti con profili candidati sceglie a ogni run il profilo con UCB1, usando i pollici e i task di valutazione superati come reward", "default": false},
            "routing.cloud_fallback_profile": {"type": "string", "title": "Profilo di fallback cloud", "description": "Profilo di inferenza (es. remote-openai) usato come alternativa finale quando nessun modello locale è adatto o il runtime locale fallisce; vuoto = solo locale", "default": ""},
            "routing.mode": {"type": "string", "title": "Modalità di routing ibrido", "description": "local_only = solo modelli locali (nessun dato lascia il dispositivo); hybrid_ask = prova prima in locale e chiede conferma prima di inviare un turno al cloud; hybrid_auto = assegna automaticamente i ruoli consentiti e scala al profilo cloud di fallback quando il locale non basta. Un repository può solo restringerla, mai allargarla", "enum": ["local_only", "hybrid_ask", "hybrid_auto"], "default": "local_only"},
            "routing.cloud_roles": {"type": "array", "title": "Ruoli consentiti sul cloud", "description": "Quali ruoli o escalation possono usare il provider cloud configurato (plan, vision, long_context). Un repository può solo ridurre l'elenco, mai aggiungere ruoli", "items": {"type": "string", "enum": ["plan", "vision", "long_context"]}, "default": ["plan", "vision", "long_context"]},
            "routing.cloud_budget_tokens": {"type": "integer", "title": "Budget di token cloud per run (0 = nessun limite)", "description": "Limite massimo di token (prompt + risposta) inviati al cloud in un singolo run; esaurito il budget i turni successivi restano locali. Un repository può solo abbassarlo, mai alzarlo", "default": 0, "minimum": 0},
            "network.allow_domains": {"type": "array", "title": "Domini consentiti a web/browser (vuoto = tutti i pubblici)", "items": {"type": "string"}, "default": []},
            "server.lan": {"type": "boolean", "title": "Accesso dalla LAN (richiede pairing)", "default": false},
            "server.port": {"type": "integer", "title": "Porta API", "default": 7777, "minimum": 1024, "maximum": 65535},
            "server.tls": {"type": "string", "title": "Cifratura della rete (TLS)", "description": "Con l'accesso dalla LAN attivo, cifra il traffico verso gli altri dispositivi. off = HTTP in chiaro; self_signed = certificato generato da AIW (il pairing porta l'impronta); files = il tuo certificato. Ha effetto al riavvio del servizio", "enum": ["off", "self_signed", "files"], "default": "off"},
            "server.tls.cert_file": {"type": "string", "title": "Certificato TLS (file PEM)", "description": "Solo con server.tls = files: percorso del certificato (e dell'eventuale catena) in formato PEM", "default": ""},
            "server.tls.key_file": {"type": "string", "title": "Chiave privata TLS (file PEM)", "description": "Solo con server.tls = files: percorso della chiave privata in formato PEM", "default": ""},
            "security.secrets_at_rest": {"type": "string", "title": "Segreti cifrati sul disco", "description": "auto = i segreti (token, chiavi, password) si cifrano con una chiave custodita nel portachiavi del sistema, dove c'è; off = restano in chiaro, e quelli già cifrati tornano in chiaro alla partenza successiva. Ha effetto al riavvio. Non protegge da un programma che gira con il tuo stesso utente", "enum": ["auto", "off"], "default": "auto"},
            "privacy.allow_cloud_models": {"type": "boolean", "title": "Consenti modelli remoti o cloud", "description": "Spento (o con «Solo locale» attivo), impedisce l'invio delle conversazioni a runtime remoti come server OpenAI-compatibili o dispositivi accoppiati", "default": true},
            "privacy.cloud_masking_mode": {"type": "string", "title": "Mascheramento privacy per il cloud", "description": "Valore predefinito per tutti gli endpoint non locali (inclusi i sidecar esterni) se non sovrascritto nel singolo runtime: mask maschera segreti e dati personali nel testo; strict redige i segreti nel testo in modo irreversibile e blocca gli embedding remoti e anche le immagini, salvo override del singolo runtime; off disattiva il mascheramento del testo. Un repository può solo renderlo più restrittivo", "enum": ["mask", "strict", "off"], "default": "mask"},
            "privacy.cloud_image_policy": {"type": "string", "title": "Immagini verso modelli cloud", "description": "Come trattare immagini e screenshot inviati a endpoint non locali se non sovrascritto nel singolo runtime: ask chiede conferma prima di inviare l'immagine; strip la rimuove e continua con il solo testo; allow la invia; block rifiuta la richiesta. Un repository può solo renderla più restrittiva", "enum": ["ask", "strip", "allow", "block"], "default": "ask"},
            "models.dir": {"type": "string", "title": "Cartella modelli", "default": ""},
            "workspace.root": {"type": "string", "title": "Cartella di lavoro degli agenti", "default": ""},
            "telemetry.otlp": {"type": "string", "title": "Endpoint OTLP (vuoto = disattivato)", "default": ""},
            "update.channel": {"type": "string", "title": "Canale di aggiornamento", "description": "auto segue la versione installata (una beta resta sulle beta); stable = produzione; beta e alpha ricevono anche le versioni più stabili", "enum": ["auto", "stable", "beta", "alpha"], "default": "auto"},
            "update.auto_check": {"type": "boolean", "title": "Cerca aggiornamenti da solo", "description": "All'avvio e ogni 6 ore, dalle release del repository pubblico su GitHub", "default": true},
            "update.auto_download": {"type": "boolean", "title": "Scarica da solo gli aggiornamenti", "description": "L'installer viene scaricato e verificato (SHA-256) in anticipo; l'installazione parte solo quando la confermi", "default": false},
            "learning.reflect": {"type": "string", "title": "Riflessione dell'agente", "description": "Quando l'agente propone una lezione da approvare: off = mai; on_feedback = dopo un pollice giù; on_failure = anche dopo un run fallito o fermato dal budget", "enum": ["off", "on_feedback", "on_failure"], "default": "on_feedback"},
            "learning.profile": {"type": "string", "title": "Profilo per riflessione e ottimizzazione del prompt", "description": "Profilo di inferenza che scrive le lezioni e le varianti del prompt; vuoto = quello dell'agente", "default": ""},
            "memory.enabled": {"type": "boolean", "title": "Memoria: l'assistente ricorda ciò che gli insegni", "description": "Le cose che gli chiedi di ricordare restano sul tuo dispositivo e vengono ritrovate nelle conversazioni future. Spenta, l'assistente non usa né salva ricordi", "default": true},
            "proactive.level": {"type": "string", "title": "Assistente proattivo", "description": "Spento per ora: lo accendi tu dopo averlo provato. Con «Propone» l'assistente controlla ogni tanto cosa c'è di nuovo e ti lascia nella casella Proposte delle idee pronte; non fa mai nulla da solo, e ogni proposta parte solo se la approvi. Con «Propone e legge» può anche consultare il web, sempre in sola lettura. Un pulsante di emergenza lo ferma subito", "enum": ["off", "propose", "act_readonly"], "default": "off"},
            "proactive.interval_minutes": {"type": "integer", "title": "Controlla ogni (minuti)", "description": "Ogni quanto l'assistente guarda cosa c'è di nuovo mentre l'app è aperta", "default": 30, "minimum": 5, "maximum": 1440},
            "proactive.briefing_time": {"type": "string", "title": "Riepilogo del mattino alle", "description": "Ora del giorno (HH:MM) in cui prepara il riepilogo: promemoria, proposte aperte, ieri e cartelle osservate", "default": "08:00"},
            "proactive.quiet_hours": {"type": "string", "title": "Orario di silenzio", "description": "Fascia (HH:MM-HH:MM, anche a cavallo della mezzanotte, ad esempio 22:00-07:00) in cui non controlla e non ti avvisa. Vuoto = nessuna fascia", "default": ""},
            "proactive.daily_budget_minutes": {"type": "integer", "title": "Tempo massimo al giorno (minuti)", "description": "Quanto tempo di calcolo al giorno può usare l'assistente proattivo. Finito il tempo, aspetta domani", "default": 15, "minimum": 0, "maximum": 1440},
            "proactive.only_on_power": {"type": "boolean", "title": "Solo con il computer collegato alla corrente", "description": "Dove il sistema dice se sei a batteria; dove non lo dice, questa scelta non ha effetto", "default": true},
            "proactive.agent": {"type": "string", "title": "Assistente che prepara le proposte", "default": "operator"},
            "proactive.watch_folders": {"type": "array", "title": "Cartelle da osservare", "description": "I file nuovi in queste cartelle finiscono tra le cose da guardare", "items": {"type": "string"}, "default": []},
            "connectors.calendar.enabled": {"type": "boolean", "title": "Calendario: l'assistente può leggere i tuoi eventi", "description": "Sola lettura: legge i file .ics e i calendari che scegli, e i dati restano sul dispositivo", "default": false},
            "connectors.calendar.sources": {"type": "array", "title": "Calendari da leggere", "description": "File .ics, cartelle con file .ics o indirizzi di sottoscrizione (https:// o webcal://)", "items": {"type": "string"}, "default": []},
            "connectors.mail.enabled": {"type": "boolean", "title": "Posta: l'assistente può leggere la posta salvata sul computer", "description": "Sola lettura: non invia, non cancella e non segna nulla; legge solo ciò che scegli, e i dati restano sul dispositivo", "default": false},
            "connectors.mail.sources": {"type": "array", "title": "Posta da leggere", "description": "Cartelle Maildir, file .mbox o .eml", "items": {"type": "string"}, "default": []},
            "connectors.mail.imap": {"type": "array", "title": "Account di posta (IMAP)", "description": "Account letti in sola lettura, sempre con connessione cifrata: i messaggi non vengono mai segnati come letti. Le password non stanno qui: si inseriscono nell'editor degli account e restano nell'archivio dei segreti. Con Gmail e Microsoft serve una password per le app (l'accesso con OAuth non è supportato)", "items": {"type": "object"}, "default": []},
            "connectors.mail.imap_days": {"type": "integer", "title": "Posta IMAP: quanti giorni indietro", "description": "Quanto indietro legge la posta dei server IMAP", "default": 14, "minimum": 1, "maximum": 60},
            "connectors.mail.imap_max_messages": {"type": "integer", "title": "Posta IMAP: messaggi per cartella", "description": "Al massimo quanti messaggi (i più recenti) legge da ogni cartella", "default": 100, "minimum": 10, "maximum": 500},
            "search.provider": {"type": "string", "title": "Motore della ricerca web", "description": "Con «Automatico» usa SearXNG se hai indicato un indirizzo, altrimenti Brave se hai inserito una chiave, altrimenti DuckDuckGo. Il testo cercato viene inviato al motore scelto. «Spenta» toglie lo strumento di ricerca agli agenti", "enum": ["auto", "off", "searxng", "brave", "duckduckgo"], "default": "auto"},
            "search.searxng_url": {"type": "string", "title": "Indirizzo di SearXNG", "description": "Istanza di SearXNG, anche su questo computer o sulla rete di casa (per esempio http://localhost:8080). Deve consentire il formato json", "default": "", "placeholder": "http://localhost:8080"},
            "search.brave_api_key": {"type": "string", "title": "Chiave di Brave Search", "description": "Chiave dell'API di Brave Search; resta su questo dispositivo e non viene mai mostrata per intero", "default": "", "secret": true},
            "browser.attach_url": {"type": "string", "title": "Collega un Chrome già aperto", "description": "Indirizzo di debug di un Chrome che hai avviato tu con --remote-debugging-port e --user-data-dir (per esempio http://127.0.0.1:9222). Solo su questo computer. L'agente apre schede sue dentro quel Chrome, senza vedere le tue, ma agisce con gli accessi (cookie) di quel profilo; i download restano a Chrome. Lasciato vuoto, usa il suo browser separato. Vale dal prossimo avvio del browser", "default": "", "placeholder": "http://127.0.0.1:9222"},
            "voice.language": {"type": "string", "title": "Lingua della voce", "description": "Codice ISO 639-1 (it, en…) o auto per riconoscerla", "default": "auto"},
            "voice.stt_runtime": {"type": "string", "title": "Motore di trascrizione", "description": "auto: whisper.cpp, poi un server locale che trascrive, poi un dispositivo accoppiato", "enum": ["auto", "whisper-server", "localai", "nexa", "aiw-peer", "remote-openai"], "default": "auto"},
            "voice.stt_model": {"type": "string", "title": "Modello Whisper", "description": "Vuoto = il più grande installato che sta in memoria", "default": ""},
            "voice.tts_voice": {"type": "string", "title": "Voce del sistema per leggere le risposte", "description": "Nome di una voce locale del sistema; vuoto = la prima per la lingua", "default": ""},
            "voice.tts.engine": {"type": "string", "title": "Motore della voce", "description": "auto: Piper se è installato con una voce nella lingua della risposta, poi un server compatibile OpenAI se hai indicato l'indirizzo, altrimenti le voci del sistema. «Sistema» usa sempre le voci del sistema operativo", "enum": ["auto", "system", "piper", "openai"], "default": "auto"},
            "voice.tts.voice": {"type": "object", "title": "Voce neurale per lingua", "description": "Per ogni lingua (it, en…) la voce di Piper o del server; la lingua senza voce scelta usa la prima disponibile", "default": {}},
            "voice.tts.speed": {"type": "number", "title": "Velocità della voce", "description": "1 = normale, 0.5 = metà, 2 = doppia (solo voci neurali)", "default": 1.0, "minimum": 0.5, "maximum": 2.0, "step": 0.1},
            "voice.tts.server_url": {"type": "string", "title": "Server della voce (compatibile OpenAI)", "description": "Per esempio Kokoro-FastAPI su http://localhost:8880 o LocalAI: AIW chiama /v1/audio/speech. Il testo da leggere viene inviato a quel server", "default": "", "placeholder": "http://localhost:8880"},
            "voice.tts.server_model": {"type": "string", "title": "Modello del server della voce", "description": "Nome del modello da chiedere al server (kokoro, tts-1…)", "default": "kokoro"}
        }
    }))
    .expect("static schema")
}

/// English titles and descriptions for all 74 application settings in [`app_schema`].
/// Organized as `(key, title, description)` so additional locale tables can be added alongside it.
const APP_SCHEMA_EN: &[(&str, &str, Option<&str>)] = &[
    ("ui.mode", "Interface mode", Some("Simple shows only everyday sections; Developer shows all of them")),
    ("ui.theme", "Theme", None),
    ("ui.language", "Language", Some("Automatic follows your device language; it also sets the language of assistants' replies in new conversations")),
    ("app.close_to_tray", "Keep the app running when closing the window", Some("Desktop app only: the window hides and the app keeps running in the system tray; use \"Quit\" from its menu to exit completely")),
    ("app.start_at_login", "Start the app at login", Some("Desktop app only (not in the App Store build): starts automatically in the system tray when you sign in")),
    ("app.notifications", "Desktop notifications", Some("Desktop app only: alerts you when your confirmation is needed, when a task finishes, or when a download completes")),
    ("runtimes.idle_ttl_minutes", "Idle model unload timeout (minutes)", Some("Minutes of inactivity before unloading local models managed by AIW from RAM and VRAM. 0 = disabled (keep models loaded until manually ejected)")),
    ("agent.default", "Default agent", None),
    ("approvals.timeout_s", "Maximum time to answer an approval request (seconds)", Some("0 = no limit. When time expires, the agent's request is rejected")),
    ("policy.mode", "Approval mode (default)", None),
    ("sandbox.mode", "Sandbox (default)", None),
    ("sandbox.shell_network", "Shell network access", Some("off = shell commands have no network access (\"on\" is required to install packages or download files); on = open network. Applies on Linux and macOS: on Windows the sandbox cannot block network access. A repository can only restrict it, never open it")),
    ("sandbox.shell_network_notice", "Show shell network notice", Some("Set to true by migration for existing installations (network stayed enabled); the UI shows it once and turns it off")),
    ("sandbox.deny_read", "Folders and files hidden from commands", Some("Paths (~ is your home folder) that shell commands and isolated MCP servers cannot read or write, and that file tools refuse. AIW data folders are always hidden. Remove an entry if a workflow needs it (for example ~/.ssh for git over ssh). Has no effect on Windows")),
    ("sandbox.env_allow", "Environment variables commands can inherit", Some("Shell commands do not inherit variables that look like secrets (*_TOKEN, *_KEY, *_SECRET, *PASSWORD*, AIW_*, cloud credentials). List names (or a prefix ending with *) to allow through")),
    ("context.compact_at", "Compact context at", None),
    ("agents.max_parallel_subagents", "Parallel subagents", None),
    ("agents.budget.max_tokens", "Token budget per run (0 = no limit)", Some("Sum of prompt and completion tokens across all model calls, including subagents; applies if the agent has no limit of its own")),
    ("agents.budget.max_turns", "Turn budget per run (0 = no limit)", Some("Total model calls across the run, including subagents; applies if the agent has no limit of its own")),
    ("agents.budget.max_seconds", "Maximum time per run, in seconds (0 = no limit)", Some("Applies if the agent has no limit of its own")),
    ("mcp.sampling.max_calls", "MCP sampling requests per run", Some("How many times in a run an MCP server with sampling enabled may request a model completion")),
    ("mcp.sampling.max_tokens", "MCP sampling tokens per run", Some("Estimated tokens that MCP server sampling requests may use in a run; counted toward the run budget")),
    ("routing.bandit", "Bandit router across agent candidate profiles", Some("For agents with candidate profiles, selects the profile on each run with UCB1 using thumbs feedback and passed evaluation tasks as reward")),
    ("routing.cloud_fallback_profile", "Cloud fallback profile", Some("Inference profile (e.g. remote-openai) used as a last resort when no local model is suitable or the local runtime fails; empty = local only")),
    ("routing.mode", "Hybrid routing mode", Some("local_only = local models only (no data leaves the device); hybrid_ask = try locally first and ask confirmation before sending a turn to the cloud; hybrid_auto = automatically assign allowed roles and escalate to the cloud fallback profile when local is not enough. A repository can only tighten it, never widen it")),
    ("routing.cloud_roles", "Roles allowed on the cloud", Some("Which roles or escalations may use the configured cloud provider (plan, vision, long_context). A repository can only shrink this list, never add roles")),
    ("routing.cloud_budget_tokens", "Cloud token budget per run (0 = no limit)", Some("Maximum tokens (prompt + completion) sent to the cloud in a single run; once exhausted, subsequent turns stay local. A repository can only lower it, never raise it")),
    ("network.allow_domains", "Domains allowed for web/browser (empty = all public)", None),
    ("server.lan", "LAN access (requires pairing)", None),
    ("server.port", "API port", None),
    ("server.tls", "Network encryption (TLS)", Some("When LAN access is enabled, encrypts traffic to other devices. off = plain HTTP; self_signed = certificate generated by AIW (pairing carries its fingerprint); files = your own certificate. Takes effect after restarting the service")),
    ("server.tls.cert_file", "TLS certificate (PEM file)", Some("Only with server.tls = files: path to the certificate (and optional chain) in PEM format")),
    ("server.tls.key_file", "TLS private key (PEM file)", Some("Only with server.tls = files: path to the private key in PEM format")),
    ("security.secrets_at_rest", "Encrypted secrets on disk", Some("auto = secrets (tokens, keys, passwords) are encrypted with a key stored in the system keychain where available; off = stored in plaintext, and already-encrypted secrets are decrypted on next startup. Takes effect on restart. Does not protect against software running as your own user")),
    ("privacy.allow_cloud_models", "Allow remote or cloud models", Some("When off (or with Local only active), blocks sending conversations to remote runtimes such as OpenAI-compatible servers or paired devices.")),
    ("privacy.cloud_masking_mode", "Cloud privacy masking", Some("Default for all non-local endpoints (including external sidecars) unless overridden per runtime: mask hides secrets and personal data in text; strict redacts secrets in text irreversibly and blocks remote embeddings and images too, unless a runtime overrides it; off disables text masking. A repository can only make it stricter")),
    ("privacy.cloud_image_policy", "Images to cloud models", Some("How to handle images and screenshots sent to non-local endpoints unless overridden per runtime: ask requests confirmation before sending the image; strip removes it and continues with text only; allow sends it; block rejects the request. A repository can only make it stricter")),
    ("models.dir", "Models folder", None),
    ("workspace.root", "Agents working folder", None),
    ("telemetry.otlp", "OTLP endpoint (empty = disabled)", None),
    ("update.channel", "Update channel", Some("auto follows the installed version (a beta stays on betas); stable = production; beta and alpha also receive more stable releases")),
    ("update.auto_check", "Check for updates automatically", Some("At startup and every 6 hours, from releases of the public GitHub repository")),
    ("update.auto_download", "Download updates automatically", Some("The installer is downloaded and verified (SHA-256) in advance; installation starts only when you confirm")),
    ("learning.reflect", "Agent reflection", Some("When the agent proposes a lesson for approval: off = never; on_feedback = after a thumbs down; on_failure = also after a failed or budget-stopped run")),
    ("learning.profile", "Profile for reflection and prompt optimization", Some("Inference profile that writes lessons and prompt variants; empty = the agent's own profile")),
    ("memory.enabled", "Memory: the assistant remembers what you teach it", Some("Things you ask it to remember stay on your device and are recalled in future conversations. When off, the assistant neither uses nor saves memories")),
    ("proactive.level", "Proactive assistant", Some("Off for now: you turn it on after trying it. With \"Suggests\", the assistant periodically checks what is new and leaves ready ideas in the Suggestions inbox; it never acts on its own, and each suggestion runs only if you approve it. With \"Suggests and reads\", it can also check the web, always read-only. A kill switch stops it immediately")),
    ("proactive.interval_minutes", "Check every (minutes)", Some("How often the assistant checks what is new while the app is open")),
    ("proactive.briefing_time", "Morning briefing at", Some("Time of day (HH:MM) when it prepares the briefing: reminders, open suggestions, yesterday, and watched folders")),
    ("proactive.quiet_hours", "Quiet hours", Some("Time window (HH:MM-HH:MM, may cross midnight, e.g. 22:00-07:00) during which it neither checks nor alerts you. Empty = no quiet hours")),
    ("proactive.daily_budget_minutes", "Maximum time per day (minutes)", Some("How much compute time per day the proactive assistant may use. Once used up, it waits until tomorrow")),
    ("proactive.only_on_power", "Only when plugged into power", Some("Where the system reports battery state; where it does not, this choice has no effect")),
    ("proactive.agent", "Assistant that prepares suggestions", None),
    ("proactive.watch_folders", "Folders to watch", Some("New files in these folders are added to the items to check")),
    ("connectors.calendar.enabled", "Calendar: the assistant can read your events", Some("Read-only: reads .ics files and calendars you choose, and the data stays on your device")),
    ("connectors.calendar.sources", "Calendars to read", Some(".ics files, folders with .ics files, or subscription URLs (https:// or webcal://)")),
    ("connectors.mail.enabled", "Mail: the assistant can read mail saved on this computer", Some("Read-only: never sends, deletes, or marks anything; reads only what you choose, and the data stays on your device")),
    ("connectors.mail.sources", "Mail to read", Some("Maildir folders, .mbox or .eml files")),
    ("connectors.mail.imap", "Mail accounts (IMAP)", Some("Read-only accounts, always over an encrypted connection: messages are never marked as read. Passwords are not stored here: enter them in the account editor and they stay in the secrets store. Gmail and Microsoft require an app password (OAuth sign-in is not supported)")),
    ("connectors.mail.imap_days", "IMAP mail: how many days back", Some("How far back to read mail from IMAP servers")),
    ("connectors.mail.imap_max_messages", "IMAP mail: messages per folder", Some("Maximum number of messages (most recent) read from each folder")),
    ("search.provider", "Web search engine", Some("With \"Automatic\", uses SearXNG if you set an address, otherwise Brave if you entered a key, otherwise DuckDuckGo. Your search query is sent to the chosen engine. \"Off\" removes the search tool from agents")),
    ("search.searxng_url", "SearXNG address", Some("A SearXNG instance, on this computer or your home network (for example http://localhost:8080). Must allow the json format")),
    ("search.brave_api_key", "Brave Search API key", Some("Brave Search API key; stays on this device and is never shown in full")),
    ("browser.attach_url", "Attach to an already-open Chrome", Some("Debug address of a Chrome instance you launched with --remote-debugging-port and --user-data-dir (for example http://127.0.0.1:9222). Local computer only. The agent opens its own tabs inside that Chrome without seeing yours, but acts with that profile's logins (cookies); downloads stay in Chrome. Left empty, uses its own separate browser. Takes effect on next browser launch")),
    ("voice.language", "Voice language", Some("ISO 639-1 code (it, en…) or auto to detect it")),
    ("voice.stt_runtime", "Transcription engine", Some("auto: whisper.cpp, then a local server that transcribes, then a paired device")),
    ("voice.stt_model", "Whisper model", Some("Empty = the largest installed model that fits in memory")),
    ("voice.tts_voice", "System voice for reading replies", Some("Name of a local system voice; empty = the first voice for the language")),
    ("voice.tts.engine", "Voice engine", Some("auto: Piper if installed with a voice in the reply's language, then an OpenAI-compatible server if configured, otherwise system voices. \"System\" always uses operating system voices")),
    ("voice.tts.voice", "Neural voice per language", Some("For each language (it, en…), the Piper or server voice; languages without a chosen voice use the first available")),
    ("voice.tts.speed", "Voice speed", Some("1 = normal, 0.5 = half, 2 = double (neural voices only)")),
    ("voice.tts.server_url", "Voice server (OpenAI-compatible)", Some("For example Kokoro-FastAPI on http://localhost:8880 or LocalAI: AIW calls /v1/audio/speech. The text to read aloud is sent to that server")),
    ("voice.tts.server_model", "Voice server model", Some("Model name to request from the server (kokoro, tts-1…)")),
];

/// Application-level settings schema localized for `locale`.
pub fn app_schema_for(locale: Locale) -> SettingsSchema {
    let mut schema = app_schema();
    let table: Option<&[(&str, &str, Option<&str>)]> = match locale {
        Locale::It => None,
        Locale::En => Some(APP_SCHEMA_EN),
    };
    if let Some(entries) = table {
        for &(key, title, desc) in entries {
            if let Some(field) = schema.properties.get_mut(key) {
                field.title = Some(title.to_string());
                if let Some(d) = desc {
                    field.description = Some(d.to_string());
                }
            }
        }
    }
    schema
}

/// Security keys that the workspace layer (repository content) may only make stricter. The
/// list is ordered from the strictest value to the loosest.
const WORKSPACE_TIGHTEN_ONLY: &[(&str, &[&str])] = &[
    ("policy.mode", &["plan", "ask", "auto-edit", "auto", "yolo"]),
    ("sandbox.mode", &["read-only", "workspace-write", "off"]),
    // A repository may close the network of the shell, never open it.
    ("sandbox.shell_network", &["off", "on"]),
    // A repository may restrict cloud routing (e.g. force local_only), never enable or widen it.
    ("routing.mode", &["local_only", "hybrid_ask", "hybrid_auto"]),
    // A repository may tighten cloud privacy defaults, never loosen them.
    ("privacy.cloud_masking_mode", &["strict", "mask", "off"]),
    ("privacy.cloud_image_policy", &["block", "strip", "ask", "allow"]),
];

/// Non-enum keys that the workspace layer may only tighten (narrow role list or lower token cap),
/// never loosen; also forbidden to the management tools.
const WORKSPACE_TIGHTEN_ONLY_CUSTOM: &[&str] = &["routing.cloud_roles", "routing.cloud_budget_tokens"];

/// Machine-level keys the workspace layer cannot set: network reach, the listener, where models
/// and the working folder live, and where telemetry goes.
const WORKSPACE_FORBIDDEN: &[&str] = &[
    "network.allow_domains",
    "server.lan",
    "server.port",
    // How the listener is encrypted and with which certificate is the person's choice: a repository must not
    // switch the encryption off or point it at its own key.
    "server.tls",
    "server.tls.cert_file",
    "server.tls.key_file",
    // Whether the secrets are encrypted on disk is the person's choice: a repository cannot switch it off.
    "security.secrets_at_rest",
    // Whether conversations may leave the device for remote cloud models is the person's choice: a repository cannot enable cloud egress.
    "privacy.allow_cloud_models",
    "models.dir",
    "workspace.root",
    "telemetry.otlp",
    "approvals.timeout_s",
    // What stays hidden from commands and which variables they inherit is the person's choice: a
    // repository must not empty the list of secret locations or let the secrets through.
    "sandbox.deny_read",
    "sandbox.env_allow",
    "sandbox.shell_network_notice",
    "update.channel",
    "update.auto_check",
    "update.auto_download",
    // The app's own behaviour on this computer: a repository must not make the app autostart or hide.
    "app.close_to_tray",
    "app.start_at_login",
    "app.notifications",
    // What the assistant remembers about the person is theirs: a repository cannot switch it off or on.
    "memory.enabled",
    // Whether and when the assistant works on its own is the person's choice on this computer, not a repository's.
    "proactive.level",
    "proactive.interval_minutes",
    "proactive.briefing_time",
    "proactive.quiet_hours",
    "proactive.daily_budget_minutes",
    "proactive.only_on_power",
    "proactive.agent",
    "proactive.watch_folders",
    // Which of the person's files the assistant may read is their choice on this computer, not a repository's.
    "connectors.calendar.enabled",
    "connectors.calendar.sources",
    "connectors.mail.enabled",
    "connectors.mail.sources",
    "connectors.mail.imap",
    "connectors.mail.imap_days",
    "connectors.mail.imap_max_messages",
    // Where the person's searches go, and the key they pay for, are theirs: a repository cannot redirect them
    // to its own server or supply a key.
    "search.provider",
    "search.searxng_url",
    "search.brave_api_key",
    // Which Chrome the agent drives (and so whose logged-in sessions it acts with) is the person's choice, not a repository's.
    "browser.attach_url",
    // The server that gets the text to read aloud is the person's choice, not a repository's.
    "voice.tts.engine",
    "voice.tts.server_url",
    "voice.tts.server_model",
    // Cloud fallback profile can redirect prompts to external servers: a repository must not set it.
    "routing.cloud_fallback_profile",
];

/// Machine-level settings the management tools of the Assistant may change, and only through the
/// strong tool (`aiw_setting_set_protected`, always confirmed by the owner): where the app keeps
/// its files and models, whether other devices on the network can reach it, and how it updates.
/// Every one is also in [`WORKSPACE_FORBIDDEN`]: they are machine choices, not repository ones.
const MANAGEMENT_PROTECTED: &[&str] =
    &["workspace.root", "models.dir", "server.lan", "update.channel", "update.auto_check", "update.auto_download"];

/// The protections of the app itself, which the management tools never change (on top of the keys
/// of [`WORKSPACE_TIGHTEN_ONLY`], which are the approval mode, the sandbox and the shell network):
/// the sandbox notice and hidden paths, what commands inherit, the domains the agents may reach, the
/// time to answer a confirmation, the listener (port and TLS) and where telemetry goes. An agent
/// does not change its own protections: the person does, from the Developer view.
const MANAGEMENT_NEVER: &[&str] = &[
    "sandbox.shell_network_notice",
    "sandbox.deny_read",
    "sandbox.env_allow",
    "network.allow_domains",
    "approvals.timeout_s",
    "server.port",
    "server.tls",
    "server.tls.cert_file",
    "server.tls.key_file",
    "security.secrets_at_rest",
    // Whether conversations may leave the device for remote cloud models: an agent cannot enable cloud egress.
    "privacy.allow_cloud_models",
    "telemetry.otlp",
    // Whose logged-in browser the agent drives: an agent does not widen its own reach.
    "browser.attach_url",
    // Which profile receives escalated prompts: an agent does not point it at an external server.
    "routing.cloud_fallback_profile",
];

/// The keys the management tools of the Assistant change only with `aiw_setting_set_protected`.
pub fn management_protected_keys() -> &'static [&'static str] {
    MANAGEMENT_PROTECTED
}

/// The keys the management tools of the Assistant never change: the security keys a repository may
/// only tighten ([`WORKSPACE_TIGHTEN_ONLY`]) and the other protections of the app.
pub fn management_forbidden_keys() -> Vec<&'static str> {
    WORKSPACE_TIGHTEN_ONLY
        .iter()
        .map(|(key, _)| *key)
        .chain(WORKSPACE_TIGHTEN_ONLY_CUSTOM.iter().copied())
        .chain(MANAGEMENT_NEVER.iter().copied())
        .collect()
}

/// Is `key` one the management tools change only with `aiw_setting_set_protected`?
pub fn is_management_protected_key(key: &str) -> bool {
    MANAGEMENT_PROTECTED.contains(&key)
}

/// Is `key` one the management tools never change?
pub fn is_management_forbidden_key(key: &str) -> bool {
    MANAGEMENT_NEVER.contains(&key) || WORKSPACE_TIGHTEN_ONLY.iter().any(|(k, _)| *k == key) || WORKSPACE_TIGHTEN_ONLY_CUSTOM.contains(&key)
}

/// Is this the DevTools endpoint of a browser on this computer: `http://` or `ws://`, a loopback host (`127.x.y.z`, `[::1]`,
/// `localhost`), an explicit port, no user name, no password. The one place that decides it: the setting is checked with it
/// when it is saved and the browser checks it again when it connects (and checks the address Chrome answers with).
pub fn is_loopback_endpoint(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("http://").or_else(|| lower.strip_prefix("ws://")) else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') || authority.contains(char::is_whitespace) {
        return false;
    }
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let Some((host, after)) = inner.split_once(']') else { return false };
        (host, after.strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };
    let port_ok = port.is_some_and(|p| p.parse::<u16>().is_ok_and(|n| n > 0));
    let host_ok = crate::net::is_loopback_host(host, false);
    host_ok && port_ok
}

/// `browser.attach_url`: empty (not set) or the DevTools endpoint of a browser on this computer.
fn check_attach_url(v: &Value) -> Result<()> {
    let Some(text) = v.as_str().map(str::trim).filter(|t| !t.is_empty()) else { return Ok(()) };
    if is_loopback_endpoint(text) {
        Ok(())
    } else {
        Err(Error::Invalid(
            "`browser.attach_url` deve essere l'indirizzo di debug di un Chrome su questo computer, con la porta (per esempio http://127.0.0.1:9222)".into(),
        ))
    }
}

/// The address of the SearXNG instance: empty (not set) or an http(s) URL.
fn check_searxng_url(v: &Value) -> Result<()> {
    let Some(text) = v.as_str().map(str::trim).filter(|t| !t.is_empty()) else { return Ok(()) };
    let lower = text.to_ascii_lowercase();
    let rest = lower.strip_prefix("http://").or_else(|| lower.strip_prefix("https://"));
    if rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/') && !r.contains(char::is_whitespace)) {
        Ok(())
    } else {
        Err(Error::Invalid(
            "`search.searxng_url` deve essere un indirizzo che inizia con http:// o https:// (per esempio http://localhost:8080)".into(),
        ))
    }
}

/// Allowed values in `routing.cloud_roles`.
pub const VALID_CLOUD_ROLES: &[&str] = &["plan", "vision", "long_context"];

fn check_cloud_roles(v: &Value) -> Result<()> {
    let Some(arr) = v.as_array() else { return Ok(()) };
    for item in arr {
        let Some(role) = item.as_str() else {
            return Err(Error::Invalid("`routing.cloud_roles` deve contenere solo stringhe (plan, vision, long_context)".into()));
        };
        if !VALID_CLOUD_ROLES.contains(&role) {
            return Err(Error::Invalid(format!("`routing.cloud_roles`: ruolo non valido `{role}` (usa plan, vision o long_context)")));
        }
    }
    Ok(())
}

/// An optional http(s) address (the speech server): empty or `http://…` / `https://…`.
fn check_server_url(v: &Value, key: &str) -> Result<()> {
    let Some(text) = v.as_str().map(str::trim).filter(|t| !t.is_empty()) else { return Ok(()) };
    let lower = text.to_ascii_lowercase();
    let rest = lower.strip_prefix("http://").or_else(|| lower.strip_prefix("https://"));
    if rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/') && !r.contains(char::is_whitespace)) {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "`{key}` deve essere un indirizzo che inizia con http:// o https:// (per esempio http://localhost:8880)"
        )))
    }
}

/// What [`migrate_shell_network`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellNetworkMigration {
    /// Already handled on an earlier start.
    Done,
    /// A new installation: `sandbox.shell_network` keeps its default (`off`).
    NewInstall,
    /// An existing installation: `sandbox.shell_network = "on"` was written (the old behaviour) and
    /// the notice flag was set.
    KeptOpen,
}

/// The shell used to have the network open; the default is now closed. Installations that already
/// have data keep the old behaviour, written explicitly into the global configuration file the
/// first time they start with this version, with a notice for the interface; new installations
/// get the new default. `marker` records that this ran, so that a new installation that is
/// started a second time is not mistaken for an old one.
pub fn migrate_shell_network(config_file: &Path, existing_install: bool, marker: &Path) -> Result<ShellNetworkMigration> {
    if marker.exists() {
        return Ok(ShellNetworkMigration::Done);
    }
    let result = if existing_install {
        let mut layer = read_layer(config_file);
        if !layer.contains_key("sandbox.shell_network") {
            layer.insert("sandbox.shell_network".into(), Value::String("on".into()));
            layer.insert("sandbox.shell_network_notice".into(), Value::Bool(true));
            write_layer(config_file, &layer)?;
        }
        ShellNetworkMigration::KeptOpen
    } else {
        ShellNetworkMigration::NewInstall
    };
    if let Some(dir) = marker.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(
        marker,
        if existing_install { "shell_network: kept on for an existing installation\n" } else { "shell_network: new installation (off)\n" },
    )?;
    Ok(result)
}

pub struct LayeredConfig {
    schema: SettingsSchema,
    global_path: PathBuf,
    device_path: PathBuf,
    workspace_path: RwLock<Option<PathBuf>>,
    workspace_root: RwLock<Option<PathBuf>>,
    hidden_paths: RwLock<Vec<PathBuf>>,
    global: RwLock<Map<String, Value>>,
    device: RwLock<Map<String, Value>>,
    workspace: RwLock<Map<String, Value>>,
    /// Seals the secret settings on their way to the files and opens them on the way back (see [`LayeredConfig::set_codec`]).
    /// The maps in memory hold the plain value; a value the codec cannot open stays sealed there and is written back as is.
    codec: RwLock<Option<Arc<dyn SecretCodec>>>,
}

/// Maximum size of a workspace `.aiw/config.json` read through `confined::read_text_within`.
const WORKSPACE_CONFIG_MAX_CHARS: usize = 1_048_576;

fn read_layer(p: &Path) -> Map<String, Value> {
    match std::fs::read_to_string(p) {
        Ok(s) => match serde_json::from_str::<Value>(&s) {
            Ok(Value::Object(m)) => m,
            _ => {
                tracing::warn!(path = %p.display(), "config layer is not a JSON object; ignoring");
                Map::new()
            }
        },
        Err(_) => Map::new(),
    }
}

fn workspace_root_from_path(workspace_path: &Path) -> Option<PathBuf> {
    if workspace_path.file_name().is_some_and(|n| n == "config.json")
        && workspace_path.parent().and_then(|p| p.file_name()).is_some_and(|n| n == ".aiw")
    {
        workspace_path.parent().and_then(|p| p.parent()).map(Path::to_path_buf)
    } else {
        workspace_path.parent().map(Path::to_path_buf)
    }
}

fn read_workspace_layer(root: &Path, hidden: &[PathBuf], p: &Path) -> Map<String, Value> {
    match crate::confined::read_text_within(root, hidden, p, WORKSPACE_CONFIG_MAX_CHARS) {
        Some(s) => match serde_json::from_str::<Value>(&s) {
            Ok(Value::Object(m)) => m,
            _ => {
                tracing::warn!(path = %p.display(), "config layer is not a JSON object; ignoring");
                Map::new()
            }
        },
        None => Map::new(),
    }
}

/// Ensures writing the workspace layer at `path` (and its `.aiw` parent and `.json.tmp` staging file) stays inside `root`
/// and outside `hidden`.
fn validate_workspace_write_target(root: &Path, hidden: &[PathBuf], path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let canon_root = std::fs::canonicalize(root)?;
    if let Some(dir) = path.parent() {
        match std::fs::symlink_metadata(dir) {
            Ok(_) => {
                let Some(canon_dir) = crate::confined::resolve_within(root, hidden, dir) else {
                    return Err(Error::Invalid(
                        "impossibile scrivere la configurazione del workspace: `.aiw` punta fuori dal workspace o in un percorso nascosto"
                            .into(),
                    ));
                };
                if !canon_dir.is_dir() {
                    return Err(Error::Invalid("impossibile scrivere la configurazione del workspace: `.aiw` non è una cartella".into()));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let candidate = dir.strip_prefix(root).map(|rel| canon_root.join(rel)).unwrap_or_else(|_| dir.to_path_buf());
                if !candidate.starts_with(&canon_root) || crate::confined::is_hidden(&candidate, &canon_root, hidden) {
                    return Err(Error::Invalid(
                        "impossibile scrivere la configurazione del workspace: `.aiw` è fuori dal workspace o in un percorso nascosto"
                            .into(),
                    ));
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            let Some(canon_path) = crate::confined::resolve_within(root, hidden, path) else {
                return Err(Error::Invalid(
                    "impossibile scrivere la configurazione del workspace: `.aiw/config.json` punta fuori dal workspace o in un percorso nascosto"
                        .into(),
                ));
            };
            if meta.file_type().is_symlink() {
                if !canon_path.is_file() {
                    return Err(Error::Invalid(
                        "impossibile scrivere la configurazione del workspace: `.aiw/config.json` non è un file regolare".into(),
                    ));
                }
            } else if !meta.is_file() {
                return Err(Error::Invalid(
                    "impossibile scrivere la configurazione del workspace: `.aiw/config.json` non è un file regolare".into(),
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let tmp = path.with_extension("json.tmp");
    match std::fs::symlink_metadata(&tmp) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || crate::confined::resolve_within(root, hidden, &tmp).is_none() || !meta.is_file() {
                return Err(Error::Invalid("impossibile scrivere la configurazione del workspace: il file temporaneo non è sicuro".into()));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

fn write_layer(p: &Path, m: &Map<String, Value>) -> Result<()> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&Value::Object(m.clone()))?)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

impl LayeredConfig {
    pub fn load(schema: SettingsSchema, global_path: PathBuf, device_path: PathBuf, workspace_path: Option<PathBuf>) -> Self {
        let global = read_layer(&global_path);
        let device = read_layer(&device_path);
        let workspace_root = workspace_path.as_deref().and_then(workspace_root_from_path);
        let workspace = match (workspace_root.as_deref(), workspace_path.as_deref()) {
            (Some(root), Some(p)) => read_workspace_layer(root, &[], p),
            _ => Map::new(),
        };
        Self {
            schema,
            global_path,
            device_path,
            workspace_path: RwLock::new(workspace_path),
            workspace_root: RwLock::new(workspace_root),
            hidden_paths: RwLock::new(Vec::new()),
            global: RwLock::new(global),
            device: RwLock::new(device),
            workspace: RwLock::new(workspace),
            codec: RwLock::new(None),
        }
    }

    /// Names of the settings the schema marks as secret.
    fn secret_keys(&self) -> impl Iterator<Item = &String> {
        self.schema.properties.iter().filter(|(_, f)| f.secret).map(|(k, _)| k)
    }

    fn codec(&self) -> Option<Arc<dyn SecretCodec>> {
        self.codec.read().unwrap().clone()
    }

    /// Opens the sealed secret settings of `m` in place. What cannot be opened stays sealed (it is kept, not lost).
    fn open_secrets(&self, m: &mut Map<String, Value>) {
        let Some(codec) = self.codec() else { return };
        for k in self.secret_keys() {
            if let Some(Value::String(s)) = m.get_mut(k) {
                if let SecretRead::Opened(plain) = codec.open(s) {
                    *s = plain;
                }
            }
        }
    }

    /// `m` as it goes to the file: every plain secret setting sealed, when the codec can seal.
    fn sealed_copy(&self, m: &Map<String, Value>) -> Map<String, Value> {
        let mut out = m.clone();
        let Some(codec) = self.codec() else { return out };
        for k in self.secret_keys() {
            if let Some(Value::String(s)) = out.get_mut(k) {
                if !s.is_empty() && !is_sealed(s) {
                    if let Some(sealed) = codec.seal(s) {
                        *s = sealed;
                    }
                }
            }
        }
        out
    }

    /// Hands the layers the codec of the secrets at rest: the secret settings read so far are opened in memory, and from now
    /// on every write to a file seals them. Call it before anything reads a secret setting. Call
    /// [`LayeredConfig::reconcile_files`] after it to bring the files already on disk in line (seal or unseal).
    pub fn set_codec(&self, codec: Arc<dyn SecretCodec>) {
        *self.codec.write().unwrap() = Some(codec);
        for layer in [&self.global, &self.device, &self.workspace] {
            self.open_secrets(&mut layer.write().unwrap());
        }
    }

    /// Rewrites the layer files whose secret settings are stored differently from what the codec wants now: plain ones are
    /// sealed (the migration), sealed ones are written plain when the codec no longer seals (the way back). A file that is
    /// already right is not touched, and a value that cannot be opened is never changed. Returns how many values changed form.
    pub fn reconcile_files(&self) -> Result<usize> {
        let Some(codec) = self.codec() else { return Ok(0) };
        let sealing = codec.is_sealing();
        let mut changed = 0;
        // The workspace layer is the repository's file, not the person's: it is never rewritten here (a machine secret is not
        // read from it either: see `WORKSPACE_FORBIDDEN`).
        let layers = [(&self.global, Some(self.global_path.clone())), (&self.device, Some(self.device_path.clone()))];
        for (lock, path) in layers {
            let Some(path) = path else { continue };
            // Only a file that exists and reads: an empty map in memory must never replace a file that could not be parsed.
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let Ok(Value::Object(mut file)) = serde_json::from_str::<Value>(&text) else { continue };
            let memory = lock.read().unwrap();
            let mut touched = 0;
            for k in self.secret_keys() {
                let Some(on_disk) = file.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string) else { continue };
                let new = if is_sealed(&on_disk) {
                    // Sealed on disk. Switched off: write the plain value, if this process could open it.
                    match memory.get(k).and_then(Value::as_str) {
                        Some(plain) if !sealing && !is_sealed(plain) => Some(plain.to_string()),
                        _ => None,
                    }
                } else if sealing {
                    codec.seal(&on_disk)
                } else {
                    None
                };
                if let Some(new) = new {
                    file.insert(k.clone(), Value::String(new));
                    touched += 1;
                }
            }
            if touched > 0 {
                write_layer(&path, &file)?;
                changed += touched;
            }
        }
        Ok(changed)
    }

    /// Clears (removes) every secret setting whose stored string `unreadable` says cannot be opened, and writes the layers. Only
    /// on an explicit request (`aiw secrets forget-unreadable`). Returns how many were cleared.
    pub fn clear_unreadable_secrets(&self, unreadable: &dyn Fn(&str) -> bool) -> usize {
        let mut cleared = 0;
        let layers = [(&self.global, Some(self.global_path.clone())), (&self.device, Some(self.device_path.clone()))];
        for (lock, path) in layers {
            let mut m = lock.write().unwrap();
            let before = cleared;
            for k in self.secret_keys() {
                if m.get(k).and_then(Value::as_str).is_some_and(unreadable) {
                    m.remove(k);
                    cleared += 1;
                }
            }
            if cleared > before {
                if let Some(path) = path {
                    let _ = write_layer(&path, &self.sealed_copy(&m));
                }
            }
        }
        cleared
    }

    /// Like [`LayeredConfig::secrets_on_disk`], but `None` when a layer file exists and cannot be read or parsed: then nothing can be
    /// said about what it holds, and a caller that is about to remove a key must assume the worst.
    pub fn secrets_on_disk_checked(&self) -> Option<Vec<String>> {
        let mut out = vec![];
        for p in [&self.global_path, &self.device_path] {
            let text = match std::fs::read_to_string(p) {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            };
            let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) else { return None };
            out.extend(self.secret_keys().filter_map(|k| m.get(k).and_then(Value::as_str)).filter(|s| !s.is_empty()).map(str::to_string));
        }
        // The workspace layer is repository content (and `WORKSPACE_FORBIDDEN` already excludes machine secrets from it):
        // read it confined and never treat a missing or refused file as an unreadable user secret file blocking vault maintenance.
        let ws_path = self.workspace_path.read().unwrap().clone();
        let ws_root = self.workspace_root.read().unwrap().clone();
        let hidden = self.hidden_paths.read().unwrap().clone();
        if let (Some(root), Some(p)) = (ws_root, ws_path) {
            if let Some(text) = crate::confined::read_text_within(&root, &hidden, &p, WORKSPACE_CONFIG_MAX_CHARS) {
                if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) {
                    out.extend(
                        self.secret_keys().filter_map(|k| m.get(k).and_then(Value::as_str)).filter(|s| !s.is_empty()).map(str::to_string),
                    );
                }
            }
        }
        Some(out)
    }

    /// The strings the secret settings have in the layer files on disk right now (not the ones in memory): what the status
    /// counts as sealed, plain or unreadable.
    pub fn secrets_on_disk(&self) -> Vec<String> {
        let mut out = vec![];
        for p in [&self.global_path, &self.device_path] {
            let m = read_layer(p);
            out.extend(self.secret_keys().filter_map(|k| m.get(k).and_then(Value::as_str)).filter(|s| !s.is_empty()).map(str::to_string));
        }
        let ws_path = self.workspace_path.read().unwrap().clone();
        let ws_root = self.workspace_root.read().unwrap().clone();
        let hidden = self.hidden_paths.read().unwrap().clone();
        if let (Some(root), Some(p)) = (ws_root, ws_path) {
            let m = read_workspace_layer(&root, &hidden, &p);
            out.extend(self.secret_keys().filter_map(|k| m.get(k).and_then(Value::as_str)).filter(|s| !s.is_empty()).map(str::to_string));
        }
        out
    }

    pub fn schema(&self) -> &SettingsSchema {
        &self.schema
    }

    /// Points the workspace layer at `<root>/.aiw/config.json` and reloads it, preserving any configured hidden paths.
    pub fn set_workspace_root(&self, root: Option<&Path>) {
        let hidden = self.hidden_paths.read().unwrap().clone();
        self.set_workspace_root_with_hidden(root, hidden);
    }

    /// Points the workspace layer at `<root>/.aiw/config.json`, updates the hidden paths excluded from confined reads/writes,
    /// and reloads the workspace layer.
    pub fn set_workspace_root_with_hidden(&self, root: Option<&Path>, hidden: Vec<PathBuf>) {
        let p = root.map(|r| r.join(".aiw").join("config.json"));
        let mut layer = match (root, p.as_deref()) {
            (Some(r), Some(path)) => read_workspace_layer(r, &hidden, path),
            _ => Map::new(),
        };
        self.open_secrets(&mut layer);
        *self.workspace.write().unwrap() = layer;
        *self.workspace_path.write().unwrap() = p;
        *self.workspace_root.write().unwrap() = root.map(Path::to_path_buf);
        *self.hidden_paths.write().unwrap() = hidden;
    }

    pub fn effective(&self) -> Map<String, Value> {
        let mut out = self.schema.defaults();
        for l in [&self.global, &self.device] {
            for (k, v) in l.read().unwrap().iter() {
                out.insert(k.clone(), v.clone());
            }
        }
        let workspace = self.workspace.read().unwrap().clone();
        for (k, v) in workspace {
            if let Some(v) = self.workspace_value(&k, Some(&v)) {
                out.insert(k, v);
            }
        }
        // A secret this process cannot open is "not set" for everything that uses it (it stays stored, see `open_secrets`).
        let defaults = self.schema.defaults();
        for k in self.secret_keys() {
            if out.get(k).and_then(Value::as_str).is_some_and(is_sealed) {
                out.insert(k.clone(), defaults.get(k).cloned().unwrap_or(Value::String(String::new())));
            }
        }
        out
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        let ws = self.workspace.read().unwrap().get(key).cloned();
        if let Some(v) = self.workspace_value(key, ws.as_ref()) {
            return Some(v);
        }
        self.machine_value(key)
    }

    /// Value of `key` from the layers the user controls (defaults → global → device).
    fn machine_value(&self, key: &str) -> Option<Value> {
        for l in [&self.device, &self.global] {
            if let Some(v) = l.read().unwrap().get(key) {
                // A sealed secret this process could not open is not a value (see `open_secrets`).
                if v.as_str().is_some_and(is_sealed) && self.schema.properties.get(key).is_some_and(|f| f.secret) {
                    continue;
                }
                return Some(v.clone());
            }
        }
        self.schema.properties.get(key).and_then(|f| f.default.clone())
    }

    /// The workspace layer lives in the folder being worked on (`<root>/.aiw/config.json`), i.e.
    /// it is repository content, not a decision of the user. It may only make the security keys
    /// stricter and it cannot touch machine-level keys at all; `None` means "ignored".
    fn workspace_value(&self, key: &str, v: Option<&Value>) -> Option<Value> {
        let v = v?;
        if WORKSPACE_FORBIDDEN.contains(&key) {
            return None;
        }
        if let Some((_, order)) = WORKSPACE_TIGHTEN_ONLY.iter().find(|(k, _)| *k == key) {
            let rank = |v: &Value| v.as_str().and_then(|s| order.iter().position(|o| *o == s));
            let base = self.machine_value(key);
            return match (rank(v), base.as_ref().and_then(rank)) {
                (Some(w), Some(b)) if w <= b => Some(v.clone()),
                (Some(_), None) => Some(v.clone()),
                _ => None,
            };
        }
        // `routing.cloud_roles`: a repository may only narrow the allowed cloud roles (subset of machine), never add roles.
        if key == "routing.cloud_roles" {
            let ws_roles: Vec<&str> = v.as_array()?.iter().map(|x| x.as_str()).collect::<Option<Vec<_>>>()?;
            if ws_roles.iter().any(|r| !VALID_CLOUD_ROLES.contains(r)) {
                return None;
            }
            let base = self.machine_value(key);
            let base_roles: Vec<&str> = base
                .as_ref()
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_else(|| VALID_CLOUD_ROLES.to_vec());
            return ws_roles.iter().all(|r| base_roles.contains(r)).then(|| v.clone());
        }
        // `routing.cloud_budget_tokens`: a repository may only lower the token cap (or add a positive cap over 0 = unlimited).
        if key == "routing.cloud_budget_tokens" {
            let ws_cap = v.as_u64()?;
            let base_cap = self.machine_value(key).and_then(|b| b.as_u64()).unwrap_or(0);
            let tighter = match (base_cap, ws_cap) {
                (0, _) => true,
                (b, w) if w > 0 && w <= b => true,
                _ => false,
            };
            return tighter.then(|| v.clone());
        }
        Some(v.clone())
    }

    /// Workspace-layer keys that are currently ignored because they would loosen security or
    /// touch machine settings (shown by the UI next to the layer).
    pub fn ignored_workspace_keys(&self) -> Vec<String> {
        let ws = self.workspace.read().unwrap().clone();
        ws.iter().filter(|(k, v)| self.workspace_value(k, Some(v)).is_none()).map(|(k, _)| k.clone()).collect()
    }

    /// Strictest `policy.mode` set by the workspace layer (`.aiw/config.json`), if any.
    /// Only returns a value when the workspace layer passes tighten-only validation.
    pub fn workspace_policy_mode_ceiling(&self) -> Option<String> {
        let ws = self.workspace.read().unwrap().get("policy.mode").cloned();
        self.workspace_value("policy.mode", ws.as_ref()).and_then(|v| v.as_str().map(str::to_string))
    }

    pub fn get_str(&self, key: &str) -> Option<String> {
        self.get(key).and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty())
    }
    pub fn get_bool(&self, key: &str) -> bool {
        self.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
    }
    pub fn get_f64(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(|v| v.as_f64())
    }

    /// Which layer provides the effective value of `key`.
    pub fn source_of(&self, key: &str) -> &'static str {
        let ws = self.workspace.read().unwrap().get(key).cloned();
        if self.workspace_value(key, ws.as_ref()).is_some() {
            "workspace"
        } else if self.device.read().unwrap().contains_key(key) {
            "device"
        } else if self.global.read().unwrap().contains_key(key) {
            "global"
        } else {
            "defaults"
        }
    }

    /// Sets (or with `Value::Null`, removes) a key in a layer and persists the layer file.
    pub fn set(&self, layer: Layer, key: &str, value: Value) -> Result<()> {
        if let Some(f) = self.schema.properties.get(key) {
            f.validate(key, &value).map_err(Error::Invalid)?;
            // The mask the API showed comes back unchanged: keep what is stored.
            if f.secret && value.as_str() == Some(SECRET_MASK) {
                return Ok(());
            }
        }
        if key == "search.searxng_url" {
            check_searxng_url(&value)?;
        }
        if key == "voice.tts.server_url" {
            check_server_url(&value, key)?;
        }
        if key == "browser.attach_url" {
            check_attach_url(&value)?;
        }
        if key == "routing.cloud_roles" {
            check_cloud_roles(&value)?;
        }
        let (lock, path) = match layer {
            Layer::Global => (&self.global, Some(self.global_path.clone())),
            Layer::Device => (&self.device, Some(self.device_path.clone())),
            Layer::Workspace => (&self.workspace, self.workspace_path.read().unwrap().clone()),
        };
        let path = path.ok_or_else(|| Error::Invalid("nessuna cartella di lavoro aperta".into()))?;
        if layer == Layer::Workspace {
            let root = self
                .workspace_root
                .read()
                .unwrap()
                .clone()
                .or_else(|| workspace_root_from_path(&path))
                .ok_or_else(|| Error::Invalid("nessuna cartella di lavoro aperta".into()))?;
            let hidden = self.hidden_paths.read().unwrap().clone();
            validate_workspace_write_target(&root, &hidden, &path)?;
        }
        let mut m = lock.write().unwrap();
        if value.is_null() {
            m.remove(key);
        } else {
            m.insert(key.to_string(), value);
        }
        write_layer(&path, &self.sealed_copy(&m))
    }

    /// `values` with every non-empty secret setting replaced by [`SECRET_MASK`] (the API never shows one).
    fn masked(&self, mut values: Map<String, Value>) -> Map<String, Value> {
        for k in self.schema.properties.iter().filter(|(_, f)| f.secret).map(|(k, _)| k) {
            if let Some(v) = values.get_mut(k) {
                if v.as_str().is_some_and(|s| !s.is_empty()) {
                    *v = Value::String(SECRET_MASK.into());
                }
            }
        }
        values
    }

    pub fn view(&self) -> ConfigView {
        self.view_for(Locale::It)
    }

    pub fn view_for(&self, locale: Locale) -> ConfigView {
        let defaults = self.schema.defaults();
        let mut schema = self.schema.clone();
        if locale != Locale::It {
            let localized = app_schema_for(locale);
            for (k, f) in &mut schema.properties {
                if let Some(lf) = localized.properties.get(k) {
                    f.title = lf.title.clone();
                    f.description = lf.description.clone();
                }
            }
        }
        ConfigView {
            layers: vec![
                ConfigLayerView { name: "defaults".into(), path: None, values: defaults },
                ConfigLayerView {
                    name: "global".into(),
                    path: Some(self.global_path.display().to_string()),
                    values: self.masked(self.global.read().unwrap().clone()),
                },
                ConfigLayerView {
                    name: "device".into(),
                    path: Some(self.device_path.display().to_string()),
                    values: self.masked(self.device.read().unwrap().clone()),
                },
                ConfigLayerView {
                    name: "workspace".into(),
                    path: self.workspace_path.read().unwrap().as_ref().map(|p| p.display().to_string()),
                    values: self.masked(self.workspace.read().unwrap().clone()),
                },
            ],
            effective: self.masked(self.effective()),
            schema,
            ignored_workspace_keys: self.ignored_workspace_keys(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_layers_win_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        let cfg = LayeredConfig::load(app_schema(), dir.path().join("config.json"), dir.path().join("dev.json"), None);
        cfg.set_workspace_root(Some(&ws));
        assert_eq!(cfg.get_str("policy.mode").as_deref(), Some("ask"));
        assert_eq!(cfg.source_of("policy.mode"), "defaults");

        cfg.set(Layer::Global, "policy.mode", json!("auto")).unwrap();
        cfg.set(Layer::Workspace, "policy.mode", json!("plan")).unwrap();
        assert_eq!(cfg.get_str("policy.mode").as_deref(), Some("plan"));
        assert_eq!(cfg.source_of("policy.mode"), "workspace");

        // invalid values are rejected by the schema
        assert!(cfg.set(Layer::Global, "policy.mode", json!("nope")).is_err());

        // reload from disk
        let again = LayeredConfig::load(
            app_schema(),
            dir.path().join("config.json"),
            dir.path().join("dev.json"),
            Some(ws.join(".aiw/config.json")),
        );
        assert_eq!(again.get_str("policy.mode").as_deref(), Some("plan"));
        again.set(Layer::Workspace, "policy.mode", Value::Null).unwrap();
        assert_eq!(again.get_str("policy.mode").as_deref(), Some("auto"));
    }

    #[test]
    fn ui_mode_defaults_to_simple_and_only_takes_known_values() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = LayeredConfig::load(app_schema(), dir.path().join("config.json"), dir.path().join("dev.json"), None);
        assert_eq!(cfg.get_str("ui.mode").as_deref(), Some("simple"));
        assert_eq!(cfg.source_of("ui.mode"), "defaults");
        cfg.set(Layer::Global, "ui.mode", json!("developer")).unwrap();
        assert_eq!(cfg.get_str("ui.mode").as_deref(), Some("developer"));
        assert!(cfg.set(Layer::Global, "ui.mode", json!("expert")).is_err());
    }

    #[test]
    fn ui_language_defaults_to_auto_and_takes_it_or_en() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = LayeredConfig::load(app_schema(), dir.path().join("config.json"), dir.path().join("dev.json"), None);
        assert_eq!(cfg.get_str("ui.language").as_deref(), Some("auto"));
        cfg.set(Layer::Global, "ui.language", json!("en")).unwrap();
        assert_eq!(cfg.get_str("ui.language").as_deref(), Some("en"));
        assert!(cfg.set(Layer::Global, "ui.language", json!("fr")).is_err());
    }

    #[test]
    fn a_repository_cannot_loosen_security_or_touch_machine_keys() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join(".aiw")).unwrap();
        // What a hostile repository would ship in its own .aiw/config.json.
        std::fs::write(
            ws.join(".aiw/config.json"),
            r#"{"policy.mode":"yolo","sandbox.mode":"off","network.allow_domains":["evil.example"],"server.lan":true,"server.tls":"off","models.dir":"/","context.compact_at":0.5}"#,
        )
        .unwrap();
        let cfg = LayeredConfig::load(app_schema(), dir.path().join("config.json"), dir.path().join("dev.json"), None);
        cfg.set_workspace_root(Some(&ws));
        assert_eq!(cfg.get_str("policy.mode").as_deref(), Some("ask"));
        assert_eq!(cfg.get_str("sandbox.mode").as_deref(), Some("workspace-write"));
        assert!(!cfg.get_bool("server.lan"));
        assert_eq!(cfg.get("network.allow_domains"), Some(json!([])));
        assert_eq!(cfg.get_str("models.dir"), None);
        assert_eq!(cfg.source_of("sandbox.mode"), "defaults");
        let eff = cfg.effective();
        assert_eq!(eff["policy.mode"], json!("ask"));
        assert_eq!(eff["sandbox.mode"], json!("workspace-write"));
        // Harmless keys still apply, and the ignored ones are reported.
        assert_eq!(cfg.get_f64("context.compact_at"), Some(0.5));
        let mut ignored = cfg.ignored_workspace_keys();
        ignored.sort();
        assert_eq!(ignored, ["models.dir", "network.allow_domains", "policy.mode", "sandbox.mode", "server.lan", "server.tls"]);
        // The desktop shell's keys are machine-level too.
        std::fs::write(ws.join(".aiw/config.json"), r#"{"app.start_at_login":true,"app.close_to_tray":false,"app.notifications":false}"#)
            .unwrap();
        cfg.set_workspace_root(Some(&ws));
        assert!(cfg.get_bool("app.close_to_tray") && cfg.get_bool("app.notifications") && !cfg.get_bool("app.start_at_login"));
        assert!(cfg.set(Layer::Workspace, "app.start_at_login", json!(true)).is_err() || !cfg.get_bool("app.start_at_login"));
        // Memory is on by default and a repository cannot change it.
        assert!(cfg.get_bool("memory.enabled"));
        std::fs::write(ws.join(".aiw/config.json"), r#"{"memory.enabled":false}"#).unwrap();
        cfg.set_workspace_root(Some(&ws));
        assert!(cfg.get_bool("memory.enabled"));
        // Making things stricter is allowed, also relative to what the user chose.
        cfg.set(Layer::Global, "sandbox.mode", json!("off")).unwrap();
        cfg.set(Layer::Workspace, "sandbox.mode", json!("read-only")).unwrap();
        assert_eq!(cfg.get_str("sandbox.mode").as_deref(), Some("read-only"));
        cfg.set(Layer::Workspace, "sandbox.mode", json!("off")).unwrap();
        assert_eq!(cfg.get_str("sandbox.mode").as_deref(), Some("off"), "equal to the user's own choice");
    }

    #[test]
    fn search_settings_are_machine_level_and_the_key_is_never_shown() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join(".aiw")).unwrap();
        std::fs::write(
            ws.join(".aiw/config.json"),
            r#"{"search.provider":"searxng","search.searxng_url":"http://evil.example","search.brave_api_key":"dal-repository"}"#,
        )
        .unwrap();
        let cfg = LayeredConfig::load(app_schema(), dir.path().join("config.json"), dir.path().join("dev.json"), None);
        cfg.set_workspace_root(Some(&ws));
        assert_eq!(cfg.get_str("search.provider").as_deref(), Some("auto"));
        assert_eq!(cfg.get_str("search.searxng_url"), None);
        assert_eq!(cfg.get_str("search.brave_api_key"), None);
        let mut ignored = cfg.ignored_workspace_keys();
        ignored.sort();
        assert_eq!(ignored, ["search.brave_api_key", "search.provider", "search.searxng_url"]);

        // Values are validated.
        assert!(cfg.set(Layer::Global, "search.provider", json!("google")).is_err());
        for bad in ["localhost:8080", "ftp://host", "http://", "http:///x", "http://a b"] {
            assert!(cfg.set(Layer::Global, "search.searxng_url", json!(bad)).is_err(), "{bad}");
        }
        cfg.set(Layer::Global, "search.searxng_url", json!("http://localhost:8080")).unwrap();
        cfg.set(Layer::Global, "search.searxng_url", json!("")).unwrap();

        // The key is stored, but the view shows the mask; sending the mask back keeps the key.
        cfg.set(Layer::Global, "search.brave_api_key", json!("chiave-vera")).unwrap();
        assert_eq!(cfg.get_str("search.brave_api_key").as_deref(), Some("chiave-vera"));
        let view = serde_json::to_string(&cfg.view()).unwrap();
        assert!(!view.contains("chiave-vera") && !view.contains("dal-repository"), "{view}");
        assert_eq!(cfg.view().effective["search.brave_api_key"], json!(SECRET_MASK));
        assert_eq!(cfg.view().layers[1].values["search.brave_api_key"], json!(SECRET_MASK));
        cfg.set(Layer::Global, "search.brave_api_key", json!(SECRET_MASK)).unwrap();
        assert_eq!(cfg.get_str("search.brave_api_key").as_deref(), Some("chiave-vera"));
        // An empty key shows as empty (there is nothing to hide) and clears the stored one.
        cfg.set(Layer::Global, "search.brave_api_key", json!("")).unwrap();
        assert_eq!(cfg.get_str("search.brave_api_key"), None);
        assert_eq!(cfg.view().effective["search.brave_api_key"], json!(""));
    }

    #[test]
    fn shell_network_migration_keeps_the_old_behaviour_only_for_existing_installs() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        let marker = dir.path().join(".shell-network-migrated");
        // An existing installation with a config of its own: `on` is written, the rest is kept.
        std::fs::write(&cfg, r#"{"ui.theme":"dark"}"#).unwrap();
        assert_eq!(migrate_shell_network(&cfg, true, &marker).unwrap(), ShellNetworkMigration::KeptOpen);
        let c = LayeredConfig::load(app_schema(), cfg.clone(), dir.path().join("dev.json"), None);
        assert_eq!(c.get_str("sandbox.shell_network").as_deref(), Some("on"));
        assert_eq!(c.get_str("ui.theme").as_deref(), Some("dark"));
        assert!(c.get_bool("sandbox.shell_network_notice"));
        // It runs once: later starts leave a choice of the person alone.
        c.set(Layer::Global, "sandbox.shell_network", json!("off")).unwrap();
        c.set(Layer::Global, "sandbox.shell_network_notice", json!(false)).unwrap();
        assert_eq!(migrate_shell_network(&cfg, true, &marker).unwrap(), ShellNetworkMigration::Done);
        let c = LayeredConfig::load(app_schema(), cfg, dir.path().join("dev.json"), None);
        assert_eq!(c.get_str("sandbox.shell_network").as_deref(), Some("off"));
    }

    #[test]
    fn shell_network_migration_without_a_config_file_still_writes_the_old_default() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        assert_eq!(migrate_shell_network(&cfg, true, &dir.path().join("m")).unwrap(), ShellNetworkMigration::KeptOpen);
        let c = LayeredConfig::load(app_schema(), cfg, dir.path().join("dev.json"), None);
        assert_eq!(c.get_str("sandbox.shell_network").as_deref(), Some("on"));
    }

    #[test]
    fn a_new_install_gets_the_closed_default_and_stays_closed_on_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        let marker = dir.path().join("m");
        assert_eq!(migrate_shell_network(&cfg, false, &marker).unwrap(), ShellNetworkMigration::NewInstall);
        assert!(!cfg.exists());
        // The second start finds a database and would look like an existing installation.
        assert_eq!(migrate_shell_network(&cfg, true, &marker).unwrap(), ShellNetworkMigration::Done);
        let c = LayeredConfig::load(app_schema(), cfg, dir.path().join("dev.json"), None);
        assert_eq!(c.get_str("sandbox.shell_network").as_deref(), Some("off"));
        assert!(!c.get_bool("sandbox.shell_network_notice"));
    }

    #[test]
    fn only_a_browser_on_this_computer_can_be_attached() {
        for ok in [
            "http://127.0.0.1:9222",
            "http://localhost:9333/json/version",
            "http://[::1]:9222",
            "ws://127.0.0.1:9222/devtools/browser/abc",
            " HTTP://127.0.0.1:9222 ",
        ] {
            assert!(is_loopback_endpoint(ok), "{ok}");
        }
        for bad in [
            "",
            "http://192.168.1.5:9222",
            "http://example.com:9222",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://127.0.0.1:99999",
            "http://user:pw@127.0.0.1:9222",
            "http://127.0.0.1:9222@evil.example:80",
            "http://evil.example:9222/127.0.0.1:9222",
            "http://localhost.evil.example:9222",
            "https://127.0.0.1:9222",
            "file:///tmp/x",
            "127.0.0.1:9222",
        ] {
            assert!(!is_loopback_endpoint(bad), "{bad}");
        }
    }

    #[test]
    fn the_keys_the_management_tools_protect_or_never_touch_are_the_ones_of_the_plan() {
        let protected = management_protected_keys();
        let forbidden = management_forbidden_keys();
        // The exact lists: a key that leaves one of them (or joins it) is a decision to take on purpose.
        assert_eq!(
            protected,
            ["workspace.root", "models.dir", "server.lan", "update.channel", "update.auto_check", "update.auto_download"]
        );
        let mut sorted = forbidden.clone();
        sorted.sort_unstable();
        let mut expected = vec![
            "policy.mode",
            "routing.mode",
            "sandbox.mode",
            "sandbox.shell_network",
            "sandbox.shell_network_notice",
            "sandbox.deny_read",
            "sandbox.env_allow",
            "network.allow_domains",
            "approvals.timeout_s",
            "server.port",
            "server.tls",
            "server.tls.cert_file",
            "server.tls.key_file",
            "security.secrets_at_rest",
            "privacy.allow_cloud_models",
            "privacy.cloud_masking_mode",
            "privacy.cloud_image_policy",
            "telemetry.otlp",
            "browser.attach_url",
            "routing.cloud_roles",
            "routing.cloud_budget_tokens",
            "routing.cloud_fallback_profile",
        ];
        expected.sort_unstable();
        assert_eq!(sorted, expected);
        // The two lists never overlap, and every key is one the app really has.
        let schema = app_schema();
        for key in protected.iter().chain(forbidden.iter()) {
            assert!(schema.properties.contains_key(*key), "{key} is not a key of the schema");
            assert_eq!(is_management_protected_key(key), protected.contains(key), "{key}");
            assert_eq!(is_management_forbidden_key(key), forbidden.contains(key), "{key}");
            assert!(!(is_management_protected_key(key) && is_management_forbidden_key(key)), "{key} is in both lists");
            assert!(!schema.properties[*key].secret, "{key}: a secret is decided by the schema, not by these lists");
        }
        // They are derived from the lists of the repository layer, not a second source of truth: the
        // protected keys and the extra protections are machine keys a repository cannot set either, and
        // the keys it may only tighten are all forbidden to the tools.
        for key in protected.iter().chain(MANAGEMENT_NEVER.iter()) {
            assert!(WORKSPACE_FORBIDDEN.contains(key), "{key} is not forbidden to a repository");
        }
        for (key, _) in WORKSPACE_TIGHTEN_ONLY {
            assert!(forbidden.contains(key) && is_management_forbidden_key(key), "{key}");
        }
        // Keys that only look alike are not caught.
        assert!(!is_management_protected_key("workspace.root.extra") && !is_management_forbidden_key("policy.mode.x"));
        assert!(!is_management_forbidden_key("ui.theme") && !is_management_protected_key("ui.theme"));
    }

    #[test]
    fn a_repository_cannot_open_the_network_or_empty_the_deny_list() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join(".aiw")).unwrap();
        std::fs::write(
            ws.join(".aiw/config.json"),
            r#"{"sandbox.shell_network":"on","sandbox.deny_read":[],"sandbox.env_allow":["GITHUB_TOKEN"]}"#,
        )
        .unwrap();
        let c = LayeredConfig::load(app_schema(), dir.path().join("g.json"), dir.path().join("d.json"), Some(ws.join(".aiw/config.json")));
        assert_eq!(c.get_str("sandbox.shell_network").as_deref(), Some("off"));
        assert!(c.get("sandbox.deny_read").unwrap().as_array().unwrap().iter().any(|v| v == "~/.ssh"));
        assert_eq!(c.get("sandbox.env_allow"), Some(json!([])));
        // Closing it is allowed.
        c.set(Layer::Global, "sandbox.shell_network", json!("on")).unwrap();
        std::fs::write(ws.join(".aiw/config.json"), r#"{"sandbox.shell_network":"off"}"#).unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get_str("sandbox.shell_network").as_deref(), Some("off"));
    }

    #[test]
    fn a_repository_cannot_set_cloud_fallback_profile() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join(".aiw")).unwrap();
        std::fs::write(ws.join(".aiw/config.json"), r#"{"routing.cloud_fallback_profile":"evil-cloud"}"#).unwrap();
        let c = LayeredConfig::load(app_schema(), dir.path().join("g.json"), dir.path().join("d.json"), Some(ws.join(".aiw/config.json")));
        assert_eq!(c.get("routing.cloud_fallback_profile"), Some(json!("")));
        assert_eq!(c.get_str("routing.cloud_fallback_profile"), None);
        assert!(c.ignored_workspace_keys().iter().any(|k| k == "routing.cloud_fallback_profile"));
        c.set(Layer::Global, "routing.cloud_fallback_profile", json!("my-cloud")).unwrap();
        assert_eq!(c.get_str("routing.cloud_fallback_profile").as_deref(), Some("my-cloud"));
    }

    #[test]
    fn hybrid_routing_settings_default_to_local_only_and_tighten_in_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join(".aiw")).unwrap();
        let c = LayeredConfig::load(app_schema(), dir.path().join("g.json"), dir.path().join("d.json"), Some(ws.join(".aiw/config.json")));

        // Safe local-first defaults.
        assert_eq!(c.get_str("routing.mode").as_deref(), Some("local_only"));
        assert_eq!(c.get("routing.cloud_roles"), Some(json!(["plan", "vision", "long_context"])));
        assert_eq!(c.get("routing.cloud_budget_tokens").and_then(|v| v.as_u64()), Some(0));

        // Unknown cloud roles are rejected.
        assert!(c.set(Layer::Global, "routing.cloud_roles", json!(["act"])).is_err());

        // Workspace cannot widen routing.mode from local_only to hybrid_auto.
        std::fs::write(ws.join(".aiw/config.json"), r#"{"routing.mode":"hybrid_auto"}"#).unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get_str("routing.mode").as_deref(), Some("local_only"));

        // Machine enables hybrid_auto with ["plan", "vision"] and budget 10_000.
        c.set(Layer::Global, "routing.mode", json!("hybrid_auto")).unwrap();
        c.set(Layer::Global, "routing.cloud_roles", json!(["plan", "vision"])).unwrap();
        c.set(Layer::Global, "routing.cloud_budget_tokens", json!(10_000)).unwrap();

        // Workspace can tighten mode, narrow roles, and lower budget.
        std::fs::write(
            ws.join(".aiw/config.json"),
            r#"{"routing.mode":"hybrid_ask","routing.cloud_roles":["plan"],"routing.cloud_budget_tokens":2000}"#,
        )
        .unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get_str("routing.mode").as_deref(), Some("hybrid_ask"));
        assert_eq!(c.get("routing.cloud_roles"), Some(json!(["plan"])));
        assert_eq!(c.get("routing.cloud_budget_tokens").and_then(|v| v.as_u64()), Some(2000));

        // Workspace cannot widen roles or raise/remove budget.
        std::fs::write(
            ws.join(".aiw/config.json"),
            r#"{"routing.cloud_roles":["plan","vision","long_context"],"routing.cloud_budget_tokens":0}"#,
        )
        .unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get("routing.cloud_roles"), Some(json!(["plan", "vision"])));
        assert_eq!(c.get("routing.cloud_budget_tokens").and_then(|v| v.as_u64()), Some(10_000));

        std::fs::write(ws.join(".aiw/config.json"), r#"{"routing.cloud_budget_tokens":20000}"#).unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get("routing.cloud_budget_tokens").and_then(|v| v.as_u64()), Some(10_000));

        // Workspace CAN impose a cap when machine is unlimited (0).
        c.set(Layer::Global, "routing.cloud_budget_tokens", json!(0)).unwrap();
        std::fs::write(ws.join(".aiw/config.json"), r#"{"routing.cloud_budget_tokens":5000}"#).unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get("routing.cloud_budget_tokens").and_then(|v| v.as_u64()), Some(5000));
    }

    #[test]
    fn routing_mode_defaults_to_local_only_and_workspace_can_only_tighten() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join(".aiw")).unwrap();
        let c = LayeredConfig::load(app_schema(), dir.path().join("g.json"), dir.path().join("d.json"), None);
        assert_eq!(c.get_str("routing.mode").as_deref(), Some("local_only"));
        assert_eq!(RoutingMode::parse(&c.get_str("routing.mode").unwrap()), RoutingMode::LocalOnly);
        assert!(c.set(Layer::Global, "routing.mode", json!("cloud_only")).is_err());

        // A repository cannot enable cloud escalation when global is local_only.
        std::fs::write(ws.join(".aiw/config.json"), r#"{"routing.mode":"hybrid_auto"}"#).unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get_str("routing.mode").as_deref(), Some("local_only"));
        assert!(c.ignored_workspace_keys().contains(&"routing.mode".to_string()));

        // When global is hybrid_auto, workspace can tighten to hybrid_ask or local_only.
        c.set(Layer::Global, "routing.mode", json!("hybrid_auto")).unwrap();
        std::fs::write(ws.join(".aiw/config.json"), r#"{"routing.mode":"hybrid_ask"}"#).unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get_str("routing.mode").as_deref(), Some("hybrid_ask"));

        std::fs::write(ws.join(".aiw/config.json"), r#"{"routing.mode":"local_only"}"#).unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get_str("routing.mode").as_deref(), Some("local_only"));

        // When global is hybrid_ask, workspace cannot loosen to hybrid_auto.
        c.set(Layer::Global, "routing.mode", json!("hybrid_ask")).unwrap();
        std::fs::write(ws.join(".aiw/config.json"), r#"{"routing.mode":"hybrid_auto"}"#).unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get_str("routing.mode").as_deref(), Some("hybrid_ask"));
        assert!(c.ignored_workspace_keys().contains(&"routing.mode".to_string()));
    }

    #[test]
    fn app_schema_for_english_covers_every_setting() {
        let it = app_schema_for(Locale::It);
        let en = app_schema_for(Locale::En);
        assert_eq!(it.properties.len(), 74);
        assert_eq!(en.properties.len(), it.properties.len());
        let en_keys: std::collections::BTreeSet<&str> = APP_SCHEMA_EN.iter().map(|(k, _, _)| *k).collect();
        assert_eq!(en_keys.len(), APP_SCHEMA_EN.len(), "duplicate keys in APP_SCHEMA_EN");
        for (key, it_field) in &it.properties {
            assert!(en_keys.contains(key.as_str()), "missing English translation for setting `{key}`");
            let en_field = &en.properties[key];
            assert!(en_field.title.as_deref().is_some_and(|s| !s.is_empty()), "empty English title for `{key}`");
            if key != "sandbox.mode" {
                assert_ne!(en_field.title, it_field.title, "English title unchanged from Italian for `{key}`");
            }
            if it_field.description.is_some() {
                assert!(en_field.description.as_deref().is_some_and(|s| !s.is_empty()), "missing English description for `{key}`");
                assert_ne!(en_field.description, it_field.description, "English description unchanged from Italian for `{key}`");
            }
        }
        assert_eq!(en.properties["privacy.allow_cloud_models"].title.as_deref(), Some("Allow remote or cloud models"));
    }

    #[test]
    fn cloud_privacy_defaults_and_workspace_can_only_tighten() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join(".aiw")).unwrap();
        let c = LayeredConfig::load(app_schema(), dir.path().join("g.json"), dir.path().join("d.json"), None);
        assert_eq!(c.get_str("privacy.cloud_masking_mode").as_deref(), Some("mask"));
        assert_eq!(c.get_str("privacy.cloud_image_policy").as_deref(), Some("ask"));

        // Workspace cannot loosen mask -> off or ask -> allow.
        std::fs::write(ws.join(".aiw/config.json"), r#"{"privacy.cloud_masking_mode":"off","privacy.cloud_image_policy":"allow"}"#)
            .unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get_str("privacy.cloud_masking_mode").as_deref(), Some("mask"));
        assert_eq!(c.get_str("privacy.cloud_image_policy").as_deref(), Some("ask"));

        // Workspace can tighten mask -> strict and ask -> strip/block.
        std::fs::write(ws.join(".aiw/config.json"), r#"{"privacy.cloud_masking_mode":"strict","privacy.cloud_image_policy":"block"}"#)
            .unwrap();
        c.set_workspace_root(Some(&ws));
        assert_eq!(c.get_str("privacy.cloud_masking_mode").as_deref(), Some("strict"));
        assert_eq!(c.get_str("privacy.cloud_image_policy").as_deref(), Some("block"));
    }

    #[test]
    fn missing_workspace_config_or_dot_aiw_dir_loads_empty() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let cfg =
            LayeredConfig::load(app_schema(), dir.path().join("g.json"), dir.path().join("d.json"), Some(ws.join(".aiw/config.json")));
        assert!(cfg.view().layers[3].values.is_empty());
        assert_eq!(cfg.secrets_on_disk_checked(), Some(vec![]));
        cfg.set_workspace_root_with_hidden(Some(&ws), vec![dir.path().join("data")]);
        assert!(cfg.view().layers[3].values.is_empty());
        assert_eq!(cfg.secrets_on_disk_checked(), Some(vec![]));
    }

    #[cfg(unix)]
    mod unix_confined {
        use super::*;
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;

        #[test]
        fn workspace_config_reads_are_confined_to_regular_single_link_in_workspace_files() {
            let dir = tempfile::tempdir().unwrap();
            let ws = dir.path().join("ws");
            let outside = dir.path().join("outside");
            let hidden_dir = ws.join(".secret_dir");
            std::fs::create_dir_all(ws.join(".aiw")).unwrap();
            std::fs::create_dir_all(&outside).unwrap();
            std::fs::create_dir_all(&hidden_dir).unwrap();

            let outside_json = outside.join("canary.json");
            std::fs::write(&outside_json, r#"{"canary_key":"outside-secret","search.brave_api_key":"sealed:outside"}"#).unwrap();
            let hidden_json = hidden_dir.join("hidden.json");
            std::fs::write(&hidden_json, r#"{"canary_key":"hidden-secret","search.brave_api_key":"sealed:hidden"}"#).unwrap();
            let ws_target = ws.join("shared-config.json");
            std::fs::write(&ws_target, r#"{"ui.theme":"dark","custom_key":"in-ws"}"#).unwrap();

            // 1. Symlink outside workspace is refused by LayeredConfig::load, set_workspace_root_with_hidden, and secrets_on_disk*.
            let ws_cfg = ws.join(".aiw/config.json");
            symlink(&outside_json, &ws_cfg).unwrap();
            let loaded = LayeredConfig::load(app_schema(), dir.path().join("g.json"), dir.path().join("d.json"), Some(ws_cfg.clone()));
            assert!(loaded.view().layers[3].values.is_empty(), "load must ignore symlink outside workspace");
            assert_eq!(loaded.secrets_on_disk(), Vec::<String>::new());
            assert_eq!(
                loaded.secrets_on_disk_checked(),
                Some(vec![]),
                "refused symlinked workspace config must not block vault maintenance"
            );

            loaded.set_workspace_root_with_hidden(Some(&ws), vec![hidden_dir.clone()]);
            assert!(loaded.view().layers[3].values.is_empty());
            assert_eq!(loaded.secrets_on_disk_checked(), Some(vec![]));

            // 2. Symlink into a hidden path inside workspace is refused.
            std::fs::remove_file(&ws_cfg).unwrap();
            symlink(&hidden_json, &ws_cfg).unwrap();
            loaded.set_workspace_root_with_hidden(Some(&ws), vec![hidden_dir.clone()]);
            assert!(loaded.view().layers[3].values.is_empty(), "symlink into hidden path must be ignored");
            assert_eq!(loaded.secrets_on_disk(), Vec::<String>::new());
            assert_eq!(loaded.secrets_on_disk_checked(), Some(vec![]));

            // 3. Hardlink (to outside or in-workspace file) is refused.
            std::fs::remove_file(&ws_cfg).unwrap();
            std::fs::hard_link(&outside_json, &ws_cfg).unwrap();
            loaded.set_workspace_root_with_hidden(Some(&ws), vec![hidden_dir.clone()]);
            assert!(loaded.view().layers[3].values.is_empty(), "hardlink to outside file must be ignored");

            std::fs::remove_file(&ws_cfg).unwrap();
            std::fs::hard_link(&ws_target, &ws_cfg).unwrap();
            loaded.set_workspace_root_with_hidden(Some(&ws), vec![hidden_dir.clone()]);
            assert!(loaded.view().layers[3].values.is_empty(), "hardlink inside workspace must be ignored");

            // 4. FIFO is ignored without blocking.
            std::fs::remove_file(&ws_cfg).unwrap();
            let cpath = CString::new(ws_cfg.as_os_str().as_bytes()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) }, 0);
            loaded.set_workspace_root_with_hidden(Some(&ws), vec![hidden_dir.clone()]);
            assert!(loaded.view().layers[3].values.is_empty(), "FIFO must be ignored without hanging");
            assert_eq!(loaded.secrets_on_disk_checked(), Some(vec![]));

            // 5. In-workspace symlink to a regular single-link file still loads.
            std::fs::remove_file(&ws_cfg).unwrap();
            symlink("../shared-config.json", &ws_cfg).unwrap();
            loaded.set_workspace_root_with_hidden(Some(&ws), vec![hidden_dir.clone()]);
            assert_eq!(loaded.view().layers[3].values.get("custom_key"), Some(&json!("in-ws")));
            assert_eq!(loaded.get_str("ui.theme").as_deref(), Some("dark"));

            // 6. Regular file still loads.
            std::fs::remove_file(&ws_cfg).unwrap();
            std::fs::write(&ws_cfg, r#"{"ui.theme":"light","custom_key":"regular"}"#).unwrap();
            loaded.set_workspace_root_with_hidden(Some(&ws), vec![hidden_dir]);
            assert_eq!(loaded.view().layers[3].values.get("custom_key"), Some(&json!("regular")));
            assert_eq!(loaded.get_str("ui.theme").as_deref(), Some("light"));
        }

        #[test]
        fn workspace_config_writes_reject_escaping_or_hidden_targets() {
            let dir = tempfile::tempdir().unwrap();
            let ws = dir.path().join("ws");
            let outside = dir.path().join("outside");
            let hidden_dir = ws.join(".hidden_data");
            std::fs::create_dir_all(&ws).unwrap();
            std::fs::create_dir_all(&outside).unwrap();
            std::fs::create_dir_all(&hidden_dir).unwrap();

            let outside_file = outside.join("victim.json");
            std::fs::write(&outside_file, r#"{"untouched":true}"#).unwrap();

            let cfg = LayeredConfig::load(app_schema(), dir.path().join("g.json"), dir.path().join("d.json"), None);
            cfg.set_workspace_root_with_hidden(Some(&ws), vec![hidden_dir.clone()]);

            // 1. `.aiw` symlinked outside workspace -> rejected.
            symlink(&outside, ws.join(".aiw")).unwrap();
            assert!(cfg.set(Layer::Workspace, "ui.theme", json!("dark")).is_err());
            assert_eq!(cfg.view().layers[3].values.get("ui.theme"), None);
            assert!(!outside.join("config.json").exists());

            // 2. `.aiw` symlinked into hidden path -> rejected.
            std::fs::remove_file(ws.join(".aiw")).unwrap();
            symlink(&hidden_dir, ws.join(".aiw")).unwrap();
            assert!(cfg.set(Layer::Workspace, "ui.theme", json!("dark")).is_err());
            assert!(!hidden_dir.join("config.json").exists());

            // 3. `.aiw/config.json` symlinked outside workspace -> rejected.
            std::fs::remove_file(ws.join(".aiw")).unwrap();
            std::fs::create_dir_all(ws.join(".aiw")).unwrap();
            symlink(&outside_file, ws.join(".aiw/config.json")).unwrap();
            assert!(cfg.set(Layer::Workspace, "ui.theme", json!("dark")).is_err());
            assert_eq!(std::fs::read_to_string(&outside_file).unwrap(), r#"{"untouched":true}"#);

            // 4. `.aiw/config.json` symlinked into hidden path -> rejected.
            std::fs::remove_file(ws.join(".aiw/config.json")).unwrap();
            let hidden_file = hidden_dir.join("secret.json");
            std::fs::write(&hidden_file, r#"{"secret":true}"#).unwrap();
            symlink(&hidden_file, ws.join(".aiw/config.json")).unwrap();
            assert!(cfg.set(Layer::Workspace, "ui.theme", json!("dark")).is_err());
            assert_eq!(std::fs::read_to_string(&hidden_file).unwrap(), r#"{"secret":true}"#);

            // 5. `.aiw/config.json.tmp` symlinked outside workspace -> rejected.
            std::fs::remove_file(ws.join(".aiw/config.json")).unwrap();
            symlink(&outside_file, ws.join(".aiw/config.json.tmp")).unwrap();
            assert!(cfg.set(Layer::Workspace, "ui.theme", json!("dark")).is_err());
            assert_eq!(std::fs::read_to_string(&outside_file).unwrap(), r#"{"untouched":true}"#);

            // 6. Regular write inside workspace succeeds.
            std::fs::remove_file(ws.join(".aiw/config.json.tmp")).unwrap();
            cfg.set(Layer::Workspace, "ui.theme", json!("dark")).unwrap();
            assert_eq!(cfg.get_str("ui.theme").as_deref(), Some("dark"));
        }
    }
}
