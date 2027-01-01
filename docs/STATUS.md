# Stato dell'app e come procedere

> Aggiornamento 31 dicembre 2026 · versione v0.5.0-beta.18, build store 5020 (le novità sono provate solo con test automatici). Le sezioni storiche v0.4 sotto restano riferimenti alla prima beta.

## Coda di messaggi per sessione (schema v21, provata con test automatici)

- Implementata la coda FIFO per sessione in `aiw-engine` (`queued_messages` in SQLite v21 con `ON DELETE CASCADE`, in memoria dentro `TemporarySession` con promozione su «Salva nella cronologia»), gli endpoint REST `/api/sessions/{id}/queue` e il pannello ancorato sopra il composer (`QueuedMessagesTray`) con «Invia ora», «Modifica» in linea, «Elimina» e aggancio automatico allo stream del turno successivo. Al massimo 20 messaggi per chat, con un limite alla dimensione totale; un messaggio il cui run non parte torna in coda, e quello accodato mentre la risposta finiva parte da solo.
- **Provato**: test automatici Rust (migrazione v21, persistenza, cascata, chat temporanea, limiti allegati, auto-drain FIFO, pausa su annullamento/errore, `send_now` con preemption, REST), test unitari UI e demo interattiva. **Non provato**: con un modello locale reale o su dispositivo mobile.

## Catalogo: Inkling 2 Mini, Saluki e Poodle (scritto, non provato)

Nel catalogo ci sono Inkling 2 Mini (Apache 2.0, tag `preferred`), Underdog Saluki 27B e Underdog Poodle 4B (CC BY-NC 4.0, `commercial_use: false`, mai proposti dal consigliere). **Provato**: test automatici del catalogo e del consigliere. **Non provato**: nessun download, nessun avvio con un runtime vero; non è verificato che il llama.cpp incorporato carichi l'architettura `inkling2_loop`; la parte per le immagini di Inkling (`mmproj`) non è nel catalogo; la quantizzazione di Poodle è di terzi. Il campo `commercial_use` è solo registrato: nessuna regola o schermata lo usa finché Dave non decide sulla licenza commerciale.

## Harness semplice: una sola chat agentica in modalità semplice (issue #105)

Stato: **unito in `main` il 15 novembre 2026 (PR #113–#120, issue #105–#112 chiuse), non ancora in una release** (l'ultima, v0.5.0-beta.11, è precedente). Il filone porta la modalità semplice a una sola
chat con un agente, l'Assistente, che risponde, delega agli altri agenti e gestisce l'app dalla conversazione. La modalità Sviluppatore non cambia, tranne un agente
e circa 18 strumenti in più negli elenchi.

**Che cosa c'è (verificato nel codice e con test automatici):**

- **Agente `assistant`** («Assistente»): predefinito dal codice (`crates/aiw-engine/src/defaults.rs`), modalità `ask`, profilo `auto:agent`, 40 turni, 26 strumenti. Arriva
  anche nelle installazioni esistenti. `agent.default` resta `operator`: è l'interfaccia semplice a creare le sessioni con `assistant`. Gli agenti predefiniti sono ora **7**
  (`operator`, `coder`, `browser`, `desktop`, `planner`, `teacher`, `assistant`).
- **`delegate_tools`** (nuovo campo di `AgentProfile`): strumenti che un agente può concedere ai sottoagenti senza usarli. L'Assistente ha `["*"]`, quindi `browser` e
  `desktop` ricevono i propri strumenti; un `*` non copre gli strumenti a concessione esplicita, modalità e sandbox del sottoagente restano al più quelle del padre, e un
  sottoagente non riceve mai uno strumento di gestione. Con `delegate_tools` vuoto il comportamento è quello di prima.
- **Strumenti di gestione** (`crates/aiw-engine/src/management/`): `aiw_inspect`, `aiw_model_search`, `aiw_model_download`, `aiw_model_use`, `aiw_model_delete`,
  `aiw_runtime_control`, `aiw_runtime_install`, `aiw_setting_set`, `aiw_setting_set_protected`, `aiw_connector_save`, `aiw_connector_remove`, `aiw_agent_save`,
  `aiw_agent_delete`, `aiw_memory_review`, `aiw_memory_delete`, `aiw_secret_request`, `aiw_secret_clear` e `ask_user`. Sono strumenti del registro: passano da policy,
  hook, audit e approvazioni. Le 14 modifiche chiedono **sempre** conferma (regola `ask` incorporata, anche in `auto` e `yolo`, mai «Consenti per la sessione») e la
  conferma vale solo dal proprietario (`respond_approval_as`: un token `device` o il token `owner` dalla LAN senza TLS ricevono 403, la risposta di un canale è rifiutata, e la
  richiesta resta aperta). Funzionano solo in un run di primo livello avviato dal server (`RunOrigin`); un subagente, un workflow, il server MCP di AIW (che non li elenca), un
  canale, l'assistente proattivo, A2A e `aiw run` sul terminale li rifiutano.
- **Chiavi di impostazione**: `aiw_setting_set` cambia solo chiavi classificate per nome come ordinarie (un test fallisce se una chiave nuova dello schema non è
  classificata); `aiw_setting_set_protected` accetta sei chiavi di macchina (`workspace.root`, `models.dir`, `server.lan`, `update.channel`, `update.auto_check`,
  `update.auto_download`); le protezioni (modalità di approvazione, sandbox, rete, TLS, `approvals.timeout_s`, porta, telemetria) l'agente non le cambia.
- **Domande e segreti**: `ask_user` (scelta singola o multipla, conferma, modulo), `GET/POST /api/questions`, eventi `aiw.question` e `aiw.question_resolved`;
  `aiw_secret_request` e `GET/POST /api/secret-requests` (il POST richiede accesso completo), eventi `aiw.secret_request` e `aiw.secret_resolved`. Il valore di un
  segreto passa solo dal corpo di quel POST e dalla funzione che già scriveva la destinazione: non compare in argomenti, risultati, eventi, messaggi salvati, audit,
  conferme né prompt (un test lo cerca in tutti). Forme e codici di errore in `docs/agui.md`.
- **AG-UI**: `POST /agui/assistant` legge `forwardedProps.aiw.interactive` (`questions`, `secrets`); senza dichiarazione `ask_user` e `aiw_secret_request` rispondono
  subito `unsupported` e l'agente chiede in testo. Giro completo provato in-process da `crates/aiw-server/src/tests_harness.rs`.
- **Interfaccia**: in modalità semplice resta visibile solo la chat, il pannello «Per iniziare» sta dentro la chat, le nuove sessioni usano `assistant`, schede di domanda
  e di richiesta di segreto con centro globale (`AskCenter`), scheda di conferma degli strumenti `aiw_*` senza «Consenti per la sessione» e con un avviso dopo la lettura di
  contenuti esterni, avviso nel compositore quando il testo sembra un segreto. Il mockup parte in Sviluppatore con `?ui=developer`.

**Misura del contesto** (test `the_assistant_sends_the_model_a_prompt_and_tool_schemas_of_a_size_that_is_measured_and_bounded` in `crates/aiw-engine/src/management/mod.rs`,
da rilanciare con `cargo test -p aiw-engine the_assistant_sends -- --nocapture`): prompt del profilo 2287 caratteri; messaggio di sistema della prima chiamata 2999
caratteri; **25 strumenti offerti** nella prima chiamata (26 elencati: `kb_search` compare solo se esiste una raccolta di documenti), con 22 509 caratteri di schemi;
in tutto circa **26 500 caratteri, circa 7 600 token** (misurati 25 508 caratteri e 7 300 token prima di `aiw_task`, più circa 1 000 caratteri stimati dopo; stima: caratteri / 3,5, non il conteggio di un tokenizer vero; un modello diverso conta diversamente). I più grandi:
`aiw_connector_save` (2 471 caratteri), `ask_user` (2 193), `aiw_agent_save` (1 712). Il calcolo che decide quando compattare la conversazione (`estimate_tokens` in
`crates/aiw-agent/src/runner.rs`) guarda solo i messaggi, non gli schemi degli strumenti. Un profilo Ollama o un profilo «da scaricare» parte con una finestra di 8 192 token
(`defaults.rs`): la parte fissa di una chiamata dell'Assistente ne occuperebbe circa l'89 %, prima ancora del primo messaggio. **Non è stato provato come si comportano i
modelli locali piccoli con questi 25-26 strumenti** (se sbagliano le chiamate, se rispettano le istruzioni, se la finestra basta): se risulta insufficiente la leva è
accorciare le descrizioni o unire strumenti, non togliere le conferme.

**Che cosa non c'è, e i residui dell'issue #105:**

- **Segreti cifrati a riposo (#121, PR #126)**: dove c'è un portachiavi del sistema (macOS, Windows, Linux con Secret Service) i segreti dello store sono cifrati con una chiave
  custodita nel portachiavi; altrove restano in chiaro e lo stato è dichiarato (`aiw doctor`, Sicurezza → Accessi e rete, scheda del segreto). Provato con test e con i portachiavi dei runner di CI
  (macOS, Windows, Ubuntu) e su un Mac; **non** su un PC Windows vero né con l'app macOS firmata. La cifratura non protegge da un processo dello stesso utente; `token` e chiavi TLS restano
  in chiaro (#24). La issue #121 resta aperta fino a quella prova. Dettagli in `docs/segreti.md` e `SECURITY.md`.
- **Sezioni senza sostituto nella chat** (solo vista Sviluppatore, candidate a una seconda fase): raccolte di documenti, canali e posta, aggiornamento dell'app, dispositivi e token, workflow, valutazioni, addestramento, backup, regole di sicurezza e hook. Chi usa la modalità semplice le raggiunge solo
  passando a Sviluppatore.
- **Senza un modello funzionante nulla di agentico gira**: nel primo avvio e quando il modello sparisce vale solo il pannello deterministico «Per iniziare» dentro la chat.
- **Mai provato con un modello vero, con un client AG-UI reale né con l'app compilata**: i test usano backend a copione, provider finti, il mockup nel browser e un client
  simulato. Il comportamento dei modelli locali piccoli è sconosciuto (vedi la misura sopra). Non si sa che cosa faccia `@ag-ui/client` o CopilotKit con gli eventi `CUSTOM aiw.*`.
- **AG-UI non è human-in-the-loop interoperabile**: domande, segreti e conferme sono eventi `CUSTOM aiw.*` con risposta su endpoint REST; `resume` e gli strumenti del client
  restano ignorati; una connessione che cade annulla il run.
- **Dispositivi accoppiati** (token `device`): possono conversare, leggere lo stato e rispondere alle domande e alle conferme degli strumenti ordinari, ma non confermare strumenti
  di gestione, dare segreti né cambiare `ui.mode` (è un'impostazione condivisa con il computer: il passaggio a Sviluppatore si fa dal computer). Decisione del 15 novembre 2026. Un run
  avviato da un dispositivo che chiama uno strumento di gestione che modifica qualcosa è rifiutato subito, prima della conferma (prima apriva una conferma a cui nessuno poteva
  dare esito e, con `approvals.timeout_s = 0`, il predefinito, restava in attesa senza limite).
- **Configurazione illeggibile** (decisione del 15 novembre 2026): se la configurazione non si legge, decide l'ultima modalità nota del dispositivo, la stessa con cui la shell è già
  disegnata: in semplice (anche quando nessuna modalità è mai stata salvata) ogni indirizzo va alla chat; con Sviluppatore salvato si apre l'indirizzo richiesto. Caso accettato:
  Sviluppatore su un dispositivo mai usato con configurazione che fallisce atterra nella chat.
- **Prompt injection**: le mitigazioni sono la conferma sempre richiesta e solo dal proprietario, l'assenza di strumenti di lettura di web, file e posta nell'Assistente,
  l'assenza di strumenti di gestione nei subagenti, le protezioni che l'agente non può toccare, la destinazione del segreto calcolata dal motore, l'avviso nella scheda e la
  regola nel prompt. Non c'è un blocco automatico degli strumenti di gestione dopo contenuto non fidato; il rischio residuo è chi approva senza leggere.
- **Checkpoint e rewind** coprono solo i file del workspace: impostazioni, assistenti, connettori, modelli eliminati e segreti non si annullano. Gli strumenti riportano il valore
  precedente dove ha senso e l'audit registra tutto.
- **Kill switch**: chiude run, conferme, domande e richieste di segreto in attesa, addestramenti, canali, sidecar e browser; **non è verificato** che interrompa download di
  modelli e installazioni di motori già avviati (non sono run; nel codice di `kill` non si annullano). Pausa e ripresa esplicite dei download non esistono: annullare conserva il `.part`.
- **Terminale**: `aiw run` non dà un'origine al run, quindi un'Assistente avviato dal terminale non usa gli strumenti di gestione (decisione del 15 novembre 2026: resta così, perché
  `--yes` approverebbe da solo installazioni e cancellazioni e da terminale non ci sono domande né segreti). Il rifiuto è immediato, senza chiedere conferma, e l'aiuto di `aiw run`
  dice che da terminale restano `aiw models`, `aiw runtimes` e `aiw profile` (per modelli e motori); per connettori, segreti e impostazioni non c'è un comando equivalente: si usa l'app.
- **`delegate_tools` dell'Assistente** (decisione del 15 novembre 2026): resta `["*"]`. I vincoli non dipendono da quel valore: un subagente non riceve mai uno strumento di gestione,
  non supera modalità e sandbox del padre e `*` non copre gli strumenti a concessione esplicita (un test fissa che ogni strumento di gestione registrato la richiede). Uno strumento
  nuovo e delicato registrato senza concessione esplicita diventerebbe delegabile.
- **Testo incollato nella chat** resta nella sessione (messaggi, eventi, prompt delle chiamate successive); `render_ui` con un campo `obscured` salva e invia al modello ciò che vi
  si digita. L'avviso nel compositore non blocca l'invio. L'export delle tracce nasconde per valore esatto tutti i segreti salvati nell'app (anche un token incollato in chat e poi
  salvato), non quelli incollati e mai salvati, a parte gli schemi noti (`sk-…`, `ghp_…`, `Bearer …`).

## Aggiornamento: cartelle consentite nella build Mac App Store

- Nella build TestFlight/Mac App Store (`--features mas`, App Sandbox) l'utente sceglie una o più cartelle del Mac da Impostazioni → *Cartelle consentite* (pannello `NSOpenPanel`, security-scoped bookmark che resta dopo il riavvio, riaperto all'avvio prima dei canali). Gli strumenti file le usano in lettura e scrittura (`ToolContext::write_roots`); `delete_file` rifiuta fuori dal workspace e il ripristino (`rewind`) non copre quelle cartelle. Solo l'utente le aggiunge: nessuna rotta, impostazione o strumento lo fa. Dettagli, limiti e rischi per la revisione Apple in `docs/store/README.md` («Cartelle consentite»).
- **Provato**: test automatici Rust (confinamento, elenco, persistenza, rinnovo, rifiuti, nessuna via per allargare i permessi), UI (E2E, accessibilità, scenario demo `mas`) e `macos-folders/selftest.sh` in un'app di prova firmata ad hoc in App Sandbox (creazione, riapertura anche in un secondo avvio, rilascio, errori). **Non provato**: il clic sul pannello vero (`selftest.sh --pick`), una build firmata con i certificati dello store, la prova da Telegram su TestFlight; `shell` e MCP non ricevono le cartelle (non provato che i figli le erediterebbero).

## Aggiornamento dopo le PR #90–#97

- Integrati fix delle porte sidecar, aggiornamenti Actions/UI, primo endpoint AG-UI, copia/cancellazione con checkpoint e recupero delle catture della chat dopo il ricaricamento.
- AG-UI è provato con `@ag-ui/client` 1.0.4 e 1.0.2 e con il runtime di CopilotKit lato server (PR #128, job CI «AG-UI (real client)»): thread durevoli, stato e contesto del client, `MESSAGES_SNAPSHOT` e `STATE_DELTA`, interruzioni con `resume`. **Non** implementati i `tools` del client e la riconnessione a metà run; non provati i componenti React di CopilotKit, OpenBot e OpenDots. Requisiti residui nella issue #69, guida in `docs/agui.md`.
- Spazi condivisi: decisione di discovery approvata, non implementazione. Prima si misurano due settimane di utilizzo; dettagli in `docs/design/spazi-condivisi.md` e follow-up #101.
- Verifica combinata locale macOS: fmt/clippy, 1139 test Rust passati (8 ignorati), 999 test UI, typecheck/build, 8 E2E e 221 test di accessibilità. Questo non sostituisce i test con servizi/modelli/dispositivi reali.
- Issue completate chiuse tramite merge: #8, #70, #73, #74 e task #98–#100. #18, #28, #69, #71, #72, #75, #76, #121 e la roadmap #5 restano aperte per i requisiti residui (canali e caselle veri, siti reali, dispositivi, un PC Windows vero).
- TypeScript: l’aggiornamento a 7 (#84) è stato unito il 15 novembre 2026 (7.0.2) con la CI verde (aggiornamento successivo a questa nota).

> 2026-11-03 · v0.4 · Basato su un audit del codice (non della documentazione) eseguito per layer, con
> verifica avversariale di ogni lacuna e riferimenti `file:riga`, aggiornato dopo i giri di verifica
> end to end, la revisione di sicurezza e la revisione dell'agent loop. Le voci **v0.4** indicano cosa
> è stato chiuso in questa versione.

## 1. Sintesi

AI Workspace Local è un core Rust solido (11 crate) con una UI React unica per desktop, mobile e web.
L'infrastruttura comune è reale e testata: AG-UI, policy e approvazioni, sandbox per OS, gateway
OpenAI/Anthropic, server MCP, A2A e mesh. Il divario era tra ciò che README e manifest dichiaravano
e ciò che il codice faceva davvero, soprattutto in tre punti:

1. **Inferenza**: 33 manifest di runtime, ma 20 passano tutti dallo stesso adapter OpenAI e 6
   (Windows ML, MLX Swift, Core AI, ExecuTorch, MLC, Phi Silica) erano solo JSON. Le feature
   Metal, CUDA e Vulkan del motore llama.cpp in-process **non lo registravano**, quindi su macOS e
   iOS il motore embedded non partiva.
2. **Modelli**: catalogo statico di 18 voci, download di un solo file da Hugging Face, nessuna
   ricerca, nessun altro provider e la voce MLX non scaricabile.
3. **Sicurezza dell'API locale**: CORS permissivo e richieste da loopback senza token permettevano
   a qualunque pagina web di registrare hook o server MCP stdio, cioè di eseguire comandi.

La v0.4 chiude questi tre punti e rifà la UI. Test Rust: da 82 a 357 (con la voce della 0.3). Test UI: da 0 a 629 (Vitest),
più uno smoke test Playwright (29 rotte × 2 larghezze × 2 temi).

Dopo la bozza sono entrati cinque giri di correzioni, descritti nel §2.8: difetti emersi dal giro
end to end di `aiw serve` con la UI reale, poi una revisione avversariale del codice Rust (sicurezza,
agent loop, inferenza, model hub). La revisione ha confermato 32 difetti su 46 segnalati; gli ultimi due (SEC-03 e SEC-05) sono
chiusi dal quinto giro.

## 2. Copertura per layer

Legenda: ✅ implementato end to end · 🟡 parziale · 📄 solo manifest o dichiarato · ❌ assente.

### 2.1 Layer applicativo e agentico (L5)

| Funzione | Stato | Note |
|---|---|---|
| Agenti (7 predefiniti: operator, coder, browser, desktop, planner, teacher, assistant) e loop con streaming AG-UI | ✅ | tool read-only in parallelo, max turni, self-check sugli errori dei tool; **budget per run** (token, turni del modello, secondi) condiviso con i subagenti, per agente (`budget`) o dalle impostazioni `agents.budget.*`: a limite esaurito il run si chiude con l'avviso `aiw.budget_exceeded`; **output strutturato**: un agente può avere `output_schema` (sottoinsieme di JSON Schema), la risposta finale viene estratta e validata con un tentativo di correzione, il JSON valido è in `RunFinished.result.json`; nessun `response_format` verso i runtime |
| Subagenti (tool `agent`, contesto isolato, profondità 2) | ✅ | modalità di approvazione, sandbox e tool del subagente non sono mai più ampi di quelli del padre; più chiamate `agent` nello stesso turno girano in parallelo (limite `agents.max_parallel_subagents`, default 3; attenzione a subagenti che scrivono negli stessi file) |
| Agenti isolati: workspace, rete della shell e credenziali per agente (#71) | 🟡 | `AgentProfile.isolation` (`dedicated_workspace`, `close_shell_network`) e credenziali per agente (`agent_credential`, cifrate dal vault, strumento `web_fetch_auth` a concessione esplicita). Cartella `<dati>/agents/<id>/workspace` dentro la cartella dei dati, già nascosta a tutti: un altro agente non la raggiunge (file tool e comandi), l'agente dedicato non vede il workspace condiviso; sotto-agenti e team lavorano nella cartella del genitore e con le sue credenziali, handoff da/verso un agente isolato rifiutato, rimuovere l'agente toglie le credenziali e sposta la cartella in `.removed`. Credenziale solo verso i suoi host, solo https, ambito ricontrollato a ogni redirect, revoca alla chiamata successiva, mai nel modello, nei log, nelle tracce né nel backup predefinito; la riceve solo il run avviato dal proprietario dalla chat (non workflow, `aiw run`, A2A, MCP, telefoni, background, canali). CLI `aiw agents`, rotte `/api/agents/{id}/credentials` (solo `full`). I file di una cartella dedicata non sono nel backup. **Mai provato** con Docker/Podman, su Windows (la shell non nasconde cartelle), su Linux con bubblewrap (test scritto, non eseguito), con un modello vero o con TLS vero; nessuna interfaccia grafica; la shell non riceve credenziali. Guida e valutazione dei contenitori: `docs/agenti-isolati.md` |
| Contenitori: rilevamento di Docker/Podman e procedura guidata (agenti proattivi OpenBot/OpenDots, strada A) | 🟡 | `aiw containers [--json]` e `GET /api/containers` (ambito `device`): installato, attivo, compose, versione, CPU/memoria, rootless; `state` e un solo `hint`. Nel menu della chat in Semplice la finestra «Un computer per i tuoi agenti» spiega il passo e controlla da sola ogni 3 secondi. Sola lettura: **non installa, non avvia, non scarica nulla**. Provato con un lanciatore di comandi finto, a mano con `docker` installato e demone spento, test del modello UI e un flusso e2e sulla demo. **Mai con un demone attivo, con Podman, su Mac, Windows o telefono.** Manca ancora il pacchetto del computer dell'agente (Chromium, shell, volume), l'interfaccia OpenDots opzionale, i collaboratori in Semplice, il catalogo aggiornabile, il telefono come «cloud personale» e la vista sul computer dell'agente |
| Il computer dell'agente: container col browser (strada A) | 🟡 | `aiw containers up/down/status <agente>`, rotte `/api/containers/computers/{agente}` (solo `full`): Chromium in un container per agente, cartella dell'agente come `/workspace`, porta di debug solo su loopback, non root, sola lettura, capacità tolte, nessuna variabile d'ambiente; avvio solo su richiesta, in background. **Mai eseguito con un Docker che gira** (esecutore finto, test sul file compose); `--no-sandbox` di Chromium; base per etichetta, non per digest. Il browser dell'agente non lo usa ancora da solo (`browser.attach_url` a mano), niente shell nel container, niente vista dal telefono. `docs/computer-dell-agente.md` |
| Skill `SKILL.md`, memoria `AGENTS.md` | ✅ | nessuna UI per le skill |
| Hook (SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, Stop, SubagentStart, SubagentStop, PreCompact) | ✅ | SessionStart parte al primo messaggio di una conversazione e aggiunge contesto al prompt di sistema; SubagentStart/SubagentStop usano il filtro sul nome dell'agente; PreCompact può saltare la compattazione; **v0.4** editor degli hook nella UI; un prompt bloccato da `UserPromptSubmit` resta visibile in chat ma non arriva al modello |
| Policy (plan/ask/auto-edit/auto/yolo), regole, approvazioni, audit, kill switch | ✅ | regole solo globali; **v0.4** editor delle regole, kill switch raggiungibile da telefono; una conferma in attesa viene ritirata quando il run smette di aspettarla e uno stop durante la conferma conta come annullamento, non come rifiuto; validazione di policy, hook e agenti prima del salvataggio |
| Code mode (Rhai), A2UI `render_ui`, worktree git per sessione | ✅ | |
| Messaggi dei run annullati o falliti | ✅ **v0.4** | prima andavano persi; l'errore resta nella cronologia (messaggio `aiw.run_error`, mai inviato al modello) |
| Esecuzione dei run | ✅ **v0.4** | un solo run per sessione (il secondo risponde 409); eliminare la sessione ferma il run; agente, profilo o runtime spariti → 409; i run rimasti `running` dopo un crash sono segnati falliti all'avvio; senza il profilo `default` il gateway ripiega sul profilo dell'agente predefinito |
| Checkpoint prima delle scritture e rewind | ✅ | `aiw rewind <run>` (`--dry-run`), `GET /api/runs/{id}/checkpoint`, `POST /api/runs/{id}/rewind` e «Ripristina i file» nella chat; i file fuori dal workspace sono solo elencati |
| Workflow (tool, agent, team, llm, approval, condition, foreach, parallel, sotto-workflow) e trigger (manuale, cron, intervallo, file, webhook) | ✅ | retry, timeout e `on_error` per passo, approvazioni con scadenza, segnaposto JSON, stato salvato a ogni passo e ripresa dopo il riavvio (passo in corso rieseguito: almeno una volta); **v0.4** editor visuale dei passi |
| A2A 1.0 server, server MCP, delega ai peer via MCP | 🟡 | Streaming: `SendStreamingMessage`/`message/stream` e `SubscribeToTask`/`tasks/resubscribe` in SSE (`TaskStatusUpdateEvent`, `TaskArtifactUpdateEvent` dal bus degli eventi del run), `capabilities.streaming: true`. Provato solo tra due istanze di questo stesso programma e con server finti, mai con client A2A di terzi; niente notifiche push, niente ripresa dal punto di interruzione (una nuova sottoscrizione riparte dallo stato attuale); i task sono in SQLite (`a2a_tasks`) e scadono dopo 24 ore |
| Agenti remoti A2A | ✅ | registro `remote_agent` in Integrazioni (token mascherato come i segreti MCP) e dispositivi accoppiati, usabili come `remote:<id>` nei team e come subagenti; client A2A in `aiw-engine` (Agent Card, streaming con `SendStreamingMessage` se la card lo annuncia — ripiego su `SendMessage` e polling di `GetTask` — e avanzamenti nella traccia del run, polling di `GetTask` con attesa crescente e timeout `a2a.timeout_seconds`, default 10 minuti, `CancelTask` se il run padre viene annullato); si parla solo con gli indirizzi registrati (l'Agent Card deve restare sulla stessa origine, nessun redirect) e ogni delega è nel registro delle attività |
| Tracce e valutazione (export delle traiettorie, feedback, suite di valutazione) | 🟡 | export NDJSON delle sessioni con segreti mascherati (`aiw traces export`, `GET /api/traces/export`); **feedback** pollice su/giù sulle risposte finali, con nota, esportato con le tracce; **suite di valutazione** (crate `aiw-eval`): task con file iniziali e grader `file_exists`, `file_contains`, `output_matches`, `json_schema`, `command`, `judge` (un modello valuta il lavoro), eseguiti in una cartella temporanea con `aiw eval run`, con ripetizioni, report salvato e confronto A/B (`aiw eval compare`, `--profile` ripetuto); pagina **Valutazioni** nella UI con editor delle suite, esecuzione in background, report e confronto |
| Apprendimento senza pesi (lezioni proposte dall'agente) | 🟡 | dopo un pollice giù (o un run fallito, secondo `learning.reflect`) l'agente propone una **lezione**: una memoria per `~/.aiw/AGENTS.md` o una skill per `~/.aiw/skills`. Resta in attesa finché l'utente non la approva (anche modificata) o la scarta, e solo allora viene scritta, mai nella cartella del workspace; `aiw lessons`, `GET /api/lessons`, `POST /api/lessons/{id}/approve|reject`, `POST /api/sessions/{id}/reflect`; pannello «Lezioni da rivedere» nella Panoramica e voce «Rifletti su questa conversazione» nell'elenco delle sessioni. Una lezione approvata non si può ritirare dalla UI: si modifica il file. **Ottimizzazione del prompt guidata dalla valutazione**: `aiw eval optimize <suite> --agent X` (o «Ottimizza il prompt» nella pagina Valutazioni) esegue la suite col prompt attuale, chiede al modello delle varianti guardando i task falliti, le prova e propone la migliore solo se batte l'attuale, con il diff del prompt; applicarla all'agente è sempre una scelta esplicita (`--apply` con conferma, pulsante «Applica all'agente») |
| Team multi-agente | ✅ | team (`/api/teams`, pagina Team, sessione `team:<id>`) con strategie supervisor, parallelo e catena, budget e schema di risposta, 1-8 membri locali o remoti; **handoff** (tool `handoff`: la conversazione passa a un altro agente, al massimo 3 passaggi per messaggio, mai verso una modalità più permissiva), **stato condiviso** (tool `team_state`, 64 chiavi e 32 KB, visibile nell'Inspector) e traccia annidata dei subagenti in chat (`GET /api/runs/{id}/events.json`). Limite: dopo un ricaricamento la traccia annidata non c'è più (la cronologia mostra le schede dei tool); un team di soli agenti remoti non si apre in chat |
| Addestramento (fine-tuning locale con trainer esterni) | 🟡 | trainer come manifest (`trainers.json`: mlx-lm su Apple Silicon, TRL/PEFT e Unsloth su CUDA) con rilevamento nel venv di AIW e installazione `pip`; `aiw train doctor` (classe del dispositivo, memoria, cosa si può addestrare, dispositivi accoppiati che potrebbero). SFT LoRA dalle traiettorie: dataset da feedback, sessioni riuscite e task superati (segreti mascherati), job in background con log, avanzamento e annullamento, registro degli adapter, confronto opzionale con una suite; `aiw train sft`, API e pagina Addestramento (`#/training`). DPO dalle coppie di preferenza (pollice su/giù sulla stessa domanda, tentativi di eval riusciti/falliti): `aiw train dpo`, solo TRL/Unsloth. GRPO con reward dai grader di una suite (`aiw train grpo`, `POST /api/evals/{id}/reward`), solo TRL su dispositivi di classe L o superiore. Router a bandit tra i profili candidati di un agente (`routing.bandit`, UCB1 su pollici e task di valutazione; `GET`/`DELETE /api/agents/{id}/routing`, tabella nell'editor dell'agente). Mai provato con un trainer vero (mlx-lm, TRL, Unsloth; DPO e GRPO compresi) né col formato dati reale di mlx-lm: i test usano trainer finti. Guida: `docs/training.md` |
| Bot e canali (Telegram, Slack, email) | 🟡 | `aiw-engine/src/channels/`: Telegram (long polling, abbinamento con codice, allegati, pulsanti), Slack (Socket Mode, pulsanti), email (IMAP + SMTP, solo mittenti autenticati), elenco dei mittenti, modalità `read_only`/`ask` (mai yolo), strumento `channel_send`, riepilogo del mattino sui canali, pagina «Canali», `aiw channels`. **Conversazioni collegate** (#72: un contesto condiviso scelto dal proprietario, solo messaggi diretti, mai più libero del canale più restrittivo, conferme decise dove sono state fatte, messaggi duplicati scartati) e **bozze email** (#76: revisione, invio solo con l'impronta del contenuto approvato, una volta sola, esito incerto, rifiuto e annullamento) — `docs/design/canali-contesto-e-bozze.md`; OAuth di Gmail e Microsoft non fatto (`docs/design/oauth-posta.md`). Spenti di serie. Provato solo contro server finti (Telegram e Slack in-process, IMAP/SMTP finti con TLS autofirmato), **mai contro i servizi veri**. Mancano WhatsApp, Discord, Matrix, webhook, allegati su Slack; i canali girano solo con l'app o il servizio accesi (sul telefono no); nei gruppi Telegram basta stare nel gruppo messo in elenco |
| Documenti e RAG (knowledge base) | 🟡 | raccolte, documenti e passaggi in SQLite (`kb_*` + FTS5); caricamento dall'app o da cartella (solo da questo computer; fino a 2.000 file da 10 MB), sha256 per non duplicare, sostituzione per percorso, passaggi da ~1.200 caratteri con 150 di sovrapposizione, lavoro in background interrompibile con avanzamento; ricerca ibrida parole chiave + coseno (RRF); strumento `kb_search` e `AgentProfile.knowledge`; API `/api/kb/*`, `aiw kb`, pagina «Documenti». **Mai provato con un vero modello di embedding** (i test usano un servizio finto): senza un runtime di embedding già avviato cerca per parole chiave; il llama.cpp incorporato non offre ancora embedding; niente docx, xlsx, OCR |
| Memoria a lungo termine | 🟡 | tabella `memories` (tipi, ambito per agente, «ricorda sempre», proposte da confermare, eliminazione morbida annullabile); ricerca ibrida FTS5 + coseno sugli embedding con rank fusion; strumenti `memory_save/search/update/forget` senza richiesta di conferma per i salvataggi espliciti; iniezione nel prompt (fissi ~1.500 token + 5 richiamati); `memory.enabled`; `GET/POST/PATCH/DELETE /api/memories`. Embedding solo via `/v1/embeddings` (runtime già avviato); il motore llama.cpp interno non li calcola; senza modello di embedding resta la ricerca per parole chiave. Mai provato con un modello di embedding vero (i test usano un finto). Pagina «Insegna» (`#/teach`) con l'agente `teacher` e il pannello «Cosa so»; scheda «Vuoi che lo ricordi?» nelle altre chat. UI provata solo con la demo (trasporto simulato), non con un modello vero |
| Ruoli dei modelli in un run | 🟡 | `AgentProfile.roles` (`"auto"` o `{plan, act, check, summarize}`): modello per chiamata nello stesso ciclo (plan alla prima chiamata e dopo un fallimento, act dopo risultati riusciti, check = verifica PASS/FAIL prima di concludere solo dopo strumenti che agiscono, al massimo un giro in più, summarize per la compattazione); decisione `auto` dalla classe del dispositivo in una funzione pura testata (`adviser::plan_auto_roles`); riduzione a un solo modello se un runtime ne regge uno solo per volta; etichette nel run e sezione «Ruoli dei modelli» solo in vista Sviluppatore. Provato solo con backend scriptati (test del ciclo e dell'engine) e con la demo, mai con due modelli veri; i titoli delle sessioni non usano un modello (sono il testo del primo messaggio), quindi `summarize` riguarda la sola compattazione; il dispositivo accoppiato come `plan` non è mai stato provato con un dispositivo vero |
| Assistente proattivo | 🟡 | spento di serie (`proactive.level`); battito (intervallo, ora del riepilogo, promemoria scaduti, `POST /api/proactive/tick`) con orario di silenzio, budget giornaliero, solo a corrente dove il sistema lo dice, kill switch, un controllo alla volta; filtro a una domanda JSON al modello più piccolo (mai chiamato a contesto vuoto), proposta preparata in sola lettura, tabella `proposals`, approvazione = run normale in una sessione nuova con la policy abituale; riepilogo del mattino senza modello; `GET /api/proposals`, `/api/proactive/status`; pagina «Proposte» (`#/inbox`), pannello in Panoramica, sezione nelle Impostazioni; suite `docs/evals/proattivo-filtro.yaml`. Provato con modello finto e orologio finto, mai con un modello vero né a lungo termine; la notifica del desktop (`apps/desktop/src-tauri/src/desktop.rs`) non è stata compilata. Il livello `act_readonly` aggiunge solo la rete in sola lettura: nessuna azione che scrive parte senza approvazione. Il riepilogo del mattino è stato provato anche con calendario e posta realistici (doppioni: ricorrenze, tutto il giorno, annullati, intestazioni codificate, Maildir, mbox, IMAP finto in sola lettura) e ora dice quando una fonte non si legge; **mai con calendari e posta veri** (`docs/lavori-in-background.md`) |
| Connettori locali (calendario e posta) | 🟡 | strumenti incorporati di sola lettura `calendar_today`, `calendar_upcoming`, `mail_recent`, `mail_search` (`aiw-tools/src/connectors`), spenti di serie, elencati solo con `connectors.*.enabled`; calendario da `.ics`, cartelle e sottoscrizioni (ricorrenze DAILY/WEEKLY/MONTHLY/YEARLY con INTERVAL, COUNT, UNTIL, BYDAY settimanale; fusi da una tabella interna, non il database IANA completo), posta da Maildir, `.mbox` e `.eml`; eventi di oggi e posta nuova nel riepilogo e nel battito. Provato su file di prova e con orologio finto, non su cassette vere né su sottoscrizioni reali. IMAP in sola lettura (`EXAMINE`/`BODY.PEEK`, solo TLS, password nell'archivio e mascherata nella API) provato solo su un server IMAP finto, mai su una casella vera. Mancano Google/Microsoft via OAuth (serve una «password per le app»), regole `BYSETPOS`/`BYMONTHDAY` e ordinali in `BYDAY` |
| Lavori in background (pausa, istruzioni, ripresa) | 🟡 | l'approvazione di una proposta (o `POST /api/tasks`) crea un lavoro: record durevole sopra i run di una sessione (`crates/aiw-engine/src/bgtasks.rs`). Osservabile (`/api/tasks`: stato, avanzamento, conferma in attesa, istruzioni, cronologia), con **pausa** a fine passo, **istruzioni** durante il lavoro (anche con la sessione in pausa), **ripresa** senza doppioni, annulla; mai più libero di `ask`; si ferma e riparte da solo con orario di silenzio, batteria e tempo del giorno (condiviso con il battito), «Riprendi comunque», pulsante di emergenza, budget del lavoro sommato sui passi; dopo un riavvio torna in pausa e non parte nulla da solo. Dalla chat (modalità semplice): `aiw_inspect` topic `tasks` e `aiw_task` (conferma sempre). Dettagli, limiti e che cosa non è provato: `docs/lavori-in-background.md`. **Provato con modello a copione, orologio e regole costruite nei test; mai con modello vero, app compilata, desktop e telefono veri, voce vera** |
| Assistente proattivo in background (telefono) | 🟡 | motore e API provati con test (`proactive_background_tick`, tetto 25 s, filtro delegato a un dispositivo accoppiato o saltato con motivo registrato, `POST /api/proactive/background-tick`) e interfaccia con la demo. **Non compilati né provati su un telefono**: Android (WorkManager, canale, `POST_NOTIFICATIONS`), iOS (BGTaskScheduler, notifiche locali, App Intents) e i comandi della shell Tauri; da verificare in CI e a mano. Il sistema decide quando il lavoro parte (iOS soprattutto): l'ora precisa del riepilogo su iPhone passa da un Comando. Vedi `docs/mobile/BACKGROUND.md` |
| Voce (STT/TTS) | ✅ STT · 🟡 TTS | STT con `whisper-server` (whisper.cpp, `POST /inference`) o con un server OpenAI-compatibile (`/v1/audio/transcriptions`: LocalAI, Nexa, remoto, dispositivo accoppiato); scelta automatica del motore e del modello Whisper più grande che sta in memoria, impostazioni `voice.*`, modelli ggml nel catalogo e nella scansione, `GET /api/voice`, `POST /api/voice/transcribe` (audio grezzo o base64 per l'IPC), `POST /v1/audio/transcriptions` (mai inoltrato a un peer). In chat: dettatura dal microfono e conversazione a voce (ascolto con rilevamento della pausa, conferme annunciate, Esc termina). **TTS neurale** (`aiw-engine/src/tts.rs`): Piper (eseguibile + voce `.onnx`, WAV) o un server OpenAI-compatibile (`POST /v1/audio/speech`, per Kokoro-FastAPI), `voice.tts.engine` = auto \| system \| piper \| openai, voce per lingua, velocità, testo diviso in frasi (tetto 4000 caratteri), una sintesi alla volta e annullabile; `POST /api/voice/speak` (JSON con WAV in base64), gateway `POST /v1/audio/speech` (mai inoltrato); 4 voci Piper nel catalogo (tipo di modello `piper`, scaricabili e riconosciute dalla scansione); in chat «Leggi ad alta voce» su ogni risposta e voce neurale nella conversazione, frase per frase, con ripiego sulle voci di sistema. **Mai provato con Piper o Kokoro veri** (solo con un eseguibile e un server finti); **le dimensioni delle voci nel catalogo sono indicative e non verificate**; Piper parte una volta per frase (non resta caldo); trascrizione nativa su mobile assente; nel browser il microfono richiede `localhost` o HTTPS |
| Allegati dell'utente (immagini, file) in chat | 🟡 | Fino a 8 file per messaggio (10 MB ciascuno, 25 MB in tutto) con graffetta, trascinamento e incolla di immagini; `POST /api/sessions/{id}/runs` accetta `attachments: [{name, mime, data}]` (base64, per essere uguale su HTTP e IPC) e `GET /api/sessions/{id}/attachments/{id}` li restituisce. Salvati in `~/.aiw/attachments/<sessione>/` (mai nel workspace; spariscono con la sessione). Il tipo si decide dal contenuto: immagini (png, jpeg, webp, gif), testo UTF-8 e PDF con testo (estratto con `pdf-extract`, in un thread a parte con tetto di 30 s) finiscono nel messaggio al modello (fino a 40.000 caratteri per file e 120.000 per messaggio, poi un avviso «troncato» con il percorso da leggere); gli altri file e i PDF senza testo sono solo descritti, con il percorso leggibile dall'agente (`read_file`, `grep`, in sola lettura). Modello con `vision` noto: le immagini partono come `image_url`; senza visione una riga lo dice e la chat mostra un avviso; modello sconosciuto: partono e vale il ripiego «riprova senza immagini». Nei turni successivi il testo degli allegati resta, le immagini si rimandano solo per gli ultimi 2 messaggi che ne hanno. **Mai provato con un modello con visione vero né su un telefono** (solo con modello finto e interfaccia demo). Niente OCR per i PDF scansionati, niente estrazione da docx/xlsx (restano «file»), niente allegati via A2A, gateway OpenAI/Anthropic, workflow, voce o assistente proattivo (solo testo). Le tracce e i dataset non esportano gli allegati (né il contenuto né i metadati). Con una squadra a copione e con i sotto-agenti le immagini non arrivano: il testo degli allegati e i percorsi sì |

### 2.2 Tool (L4) e interfacce (L6)

| Funzione | Stato | Note |
|---|---|---|
| File: read, write, edit, list, glob, grep, move, copy, delete | ✅ | **v0.4** confinamento anche rispetto ai symlink; radici di lettura che sono symlink ignorate; `read_file` limitato a 16 MB, `grep` controlla la dimensione prima di leggere; copia/cancellazione hanno checkpoint e rewind, `delete_file` richiede concessione esplicita |
| Shell in sandbox: bwrap (Linux), sandbox-exec (macOS), integrità bassa + job object (Windows) | 🟡 | Linux: rete chiusa di default (`sandbox.shell_network`), cartella dei dati e credenziali (`sandbox.deny_read`) nascoste, variabili segrete tolte: **provato con bwrap vero**. macOS: stessa cosa con un profilo Seatbelt, **solo il testo del profilo è provato**, mai eseguito su un Mac. Windows: **rete non chiudibile e letture non nascondibili** (integrità bassa limita solo le scritture); le variabili segrete sono tolte. Le regole di policy leggono ogni comando di una riga composta |
| `web_fetch` anti-SSRF | ✅ **v0.4** | redirect rivalidati a ogni salto, DNS fissato, IPv6 e range speciali bloccati; lettura limitata a 5 MB |
| Ricerca web | 🟡 | strumento `web_search` (`aiw-tools/src/search.rs`) con `search.provider` = `auto` \| `duckduckgo` \| `searxng` \| `brave` \| `off`; chiave di Brave mascherata dall'API e solo a livello di macchina, indirizzo di SearXNG validato; sezione «Ricerca web» nelle Impostazioni; l'assistente proattivo la usa solo a `act_readonly`. **Mai provata contro i provider veri da questo ambiente**: i test usano un server locale con risposte scritte a mano nella forma attesa. Il parser di DuckDuckGo dipende dall'HTML della pagina `html.duckduckgo.com` e può smettere di funzionare se cambia; DuckDuckGo può chiedere una verifica anti-bot (l'errore lo dice). Gli agenti predefiniti già salvati non ricevono `web_search` da soli (solo le nuove installazioni) |
| Browser via CDP: navigate, snapshot (elementi, albero di accessibilità, testo), click, type, scroll, back, press, wait, screenshot, schede, select, hover, upload, download, console, eval | 🟡 | `browser.rs` + `browser/cdp.rs`: connessione al browser intero con auto-attach in pausa, quindi la policy di rete (`Fetch.requestPaused`) copre anche le schede aperte dal sito; limiti: 8 schede, 10 download per run da 200 MB, console da 100 voci; download solo con permesso di scrittura, in `<workspace>/downloads/<run>/`; `browser_eval` è `exec` con permesso esplicito. **Provato solo con un CDP finto (test sempre attivi) e con Chromium headless 153 su pagine di un server locale (test `#[ignore]`); mai su siti reali.** Mancano PDF della pagina e iframe nell'albero di accessibilità. **Vista live e presa di controllo umana (#73)**: fotogramma nella chat, pausa, presa di controllo, restituzione, `browser_handover` per login e 2FA dell'utente, esclusione reciproca agente/utente, ref scaduti e indirizzi senza query dopo la restituzione, password e codici mai negli snapshot, rotte `/api/browser/*` solo ambito `full` (un token `device` non vede il browser); `confirm` e `prompt` interattivi (`browser_dialog`); collegamento a un Chrome già aperto dall'utente (`browser.attach_url`, solo loopback, schede proprie, Chrome non chiuso). Provato con CDP finto e Chromium headless su pagine locali; **non su siti reali, con lettori di schermo veri, WebAuthn, Windows o Wayland**. Dettagli e limiti: `docs/browser-live.md`. Sul telefono (WebView) solo snapshot elementi/testo, select, hover, eval, attese su testo/selettore: **mai compilato per mobile né provato**; **v0.4** screenshot visibili nella chat |
| Computer-use: screenshot, mouse, tastiera | 🟡 | 5 azioni, solo build desktop Windows e macOS; **v0.4** screenshot visibili nella chat |
| Client MCP: stdio e streamable HTTP, strumenti, risorse, prompt, campionamento, domande del server, OAuth, `list_changed`, riconnessione | 🟡 | Provato **solo con server e server di autorizzazione finti in locale** (script Python su stdio, axum su HTTP): mai con server MCP di terzi né con provider OAuth veri, e il ritorno OAuth su indirizzo locale non è stato verificato nell'app Tauri né sul telefono. Mancano: trasporto HTTP+SSE della revisione 2024-11-05, sottoscrizioni alle risorse, ripresa dei flussi SSE, OAuth con endpoint su un'altra origine dell'issuer (rifiutato di proposito) e senza metadati della risorsa (server 2025-03-26), campionamento con immagini o strumenti, `roots` (risposta sempre vuota), una prova di salute periodica dei server HTTP; i server stdio girano ancora fuori dalla sandbox. Le richieste del server (campionamento, domande) sono attribuite al run con una chiamata in corso sul server (se ce ne sono più di uno, all'ultimo). **v0.4** env e header dalla UI, validazione prima del salvataggio, segreti (header ed env) mascherati nelle risposte e conservati se la maschera viene rimandata |
| API locale: token, CORS, Origin/Host | ✅ **v0.4** · 🟡 **token e TLS** | allowlist delle origini, protezione da DNS rebinding e CSRF; pairing con limite globale ai tentativi; header anti-framing; token legato all'origine che l'ha rilasciato. **Token per dispositivo e per app** con ambiti (`full`, `device`, `gateway`, `a2a`, `mcp`), revoca immediata (chiude gli SSE aperti), rotazione, scadenza, registro delle attività e limite ai token errati per indirizzo; `aiw tokens`, Sicurezza → Accessi e rete. **TLS per la LAN** (`server.tls`: `self_signed` o `files`, rustls) con impronta nel pairing e fissaggio del certificato nei client Rust; Sicurezza → Accessi e rete. Provato con test su un listener TLS vero e con handshake in memoria; **mai provato su due computer reali né da un telefono**. Un browser su un altro dispositivo non può fissare il certificato: serve installare l'autorità (avviso altrimenti). Il token `owner` usato da un'altra macchina senza TLS vale solo come dispositivo |
| Gateway OpenAI `/v1/responses`, `/v1/chat/completions`, `/v1/models` e `/v1/embeddings`, gateway Anthropic `/v1/messages` | ✅ | `/v1/responses` (`POST`, `GET`/`DELETE /v1/responses/{id}`) con streaming SSE, reasoning, tool function, output strutturato e stato durevole `previous_response_id` (opt-out `store: false`, niente `background: true`, tool ospitati remoti o `tool_choice` diverso da `auto`/`none`). Ogni token legge, continua ed elimina solo le proprie risposte (il proprietario su questo computer le vede tutte); durano 7 giorni, al massimo 500 e 64 MiB per token, 2000 e 256 MiB in tutto, 8 MiB l'una (oltre: `store: false` nella risposta), e non entrano nei backup. Provato solo con test automatici e backend finti: **mai con un motore o un client veri**; `/v1/embeddings` usa un runtime di embedding già in esecuzione (503 in italiano altrimenti) ed è provato solo con un servizio finto |
| Registro dal vivo del gateway (`/api/gateway/logs`, pannello in Integrazioni, `aiw logs stream`) | 🟡 | ultime 500 richieste `/v1/*`, solo in memoria e solo per l'ambito `full`; testi e dettaglio degli errori solo con la cattura attiva (64 KiB per corpo, cancellati quando si spegne; di una richiesta in corso mentre la si cambia non resta nulla), intestazioni da un elenco di quelle innocue, interruzioni del client segnate 499. Una richiesta senza streaming interrotta dal client non compare. Provato solo con test automatici e motori finti: **mai con un client, un motore o un terminale veri** |
| Errori e rotte sconosciute dell'API | ✅ **v0.4** | 404 e 405 in JSON sotto `/api`, `/v1`, `/mcp`, `/a2a`, `/hooks`, `/.well-known`; rifiuti degli extractor come 400 JSON; errori solo in italiano, senza prefissi inglesi; `GET /api/tools` elenca anche i tool interni (todo, agent, skill, render_ui, code), non attivabili |
| Configurazione a strati del workspace | ✅ **v0.4** | lo strato nel repository può solo restringere `policy.mode` e `sandbox.mode`; non può impostare rete, server, percorsi, telemetria |
| Workflow del workspace (`<workspace>/.aiw/workflows`) | ✅ **v0.4** | importati disattivati; restano attivi solo se il file non cambia dopo l'abilitazione |

### 2.3 Inferenza: runtime (L2–L3)

| Gruppo | Runtime | Stato |
|---|---|---|
| Sidecar con adapter OpenAI | llama-server, LM Studio, vLLM, SGLang, TensorRT-LLM, mlx-lm, mlx-vlm, Foundry Local, Lemonade, OpenVINO, LocalAI, koboldcpp, llamafile, Nexa, mistral.rs, TabbyAPI, exo | ✅ avvio, health check e chat; il binario lo installa l'utente. **v0.4**: contesto del profilo inoltrato (`-c`, `--max-model-len`…), percorso reale dei modelli locali per MLX, vLLM, SGLang, TRT-LLM e mistral.rs |
| Ollama | `ollama` | ✅ **v0.4** elenco dei modelli installati da `/api/tags`, `OLLAMA_CONTEXT_LENGTH` e `OLLAMA_KEEP_ALIVE` |
| Distribuito | llama.cpp RPC worker, exo | ✅ |
| Embedded in-process | llama.cpp (FFI), ONNX Runtime GenAI (dlopen) | ✅ **v0.4** llama.cpp ora registrato anche con Metal/CUDA/Vulkan; ORT GenAI richiede la libreria installata |
| Di sistema | Apple Foundation Models (iOS e macOS), Gemini Nano e LiteRT-LM (Android) | 🟡 plugin Swift e Kotlin reali ma minimi; **macOS desktop** tramite il helper Swift `aiw-apple-fm` (processo, JSON per riga); strumenti e cronologia nativi (`Tool` e `Transcript` di Foundation Models, codice Swift condiviso con iOS in `AppleFMCore.swift`), provati su un Mac con macOS 27 e Apple Intelligence; il percorso iOS compila ma non è stato eseguito su un dispositivo |
| Solo manifest | Windows ML, MLX Swift, Core AI, ExecuTorch, MLC LLM, Phi Silica | 📄 la UI li mostra come "non ancora implementato" |
| Voce | whisper-server, piper | ✅ trascrizione (sidecar `whisper-server` o già avviato, modelli ggml) · 🟡 `piper` (manifest sidecar senza server: l'eseguibile parte per frase, voci `.onnx`; mai provato con un Piper vero) |
| Router automatico e fallback | `runtime_id: "auto"` | 🟡 `aiw-engine/src/router.rs`: ordinamento puro (`rank`) con tabella di preferenze documentata, risoluzione all'avvio del run (anche per i profili `auto:*`), evento `aiw.runtime`, fallback a catena (al massimo 2, mai a metà risposta, memoria dei fallimenti per 10 minuti, contesto ridotto sugli errori di memoria), stima della memoria anche per i dispositivi accoppiati (saltata con nota se manca il dato), `GET /api/route`, opzione «Runtime: Automatico» nei profili. Provato solo con runtime e dispositivi finti; **mai su GPU vere**; `gpu_layers` riportato ma non applicato |
| Remoti | OpenAI-compatibile, peer AIW | ✅ |

### 2.4 Acceleratori

| Acceleratore | Come viene usato | Stato |
|---|---|---|
| CPU (AVX2/AVX-512/NEON/dotprod/i8mm) | tutti i backend | ✅ |
| Metal | llama.cpp embedded (automatico su macOS/iOS), llama-server, mlx-lm | ✅ **v0.4** (prima il motore embedded non veniva registrato); non eseguito su hardware reale |
| CUDA | sidecar con `-ngl 999`, vLLM/SGLang/TRT-LLM, embedded con feature `llama-cuda` | 🟡 il lavoro facoltativo `cuda` di `release.yml` (daemon, Linux e Windows x64, CUDA 12.8) è scritto ma mai eseguito; nessun binario CUDA provato su una GPU; le release di default non lo includono |
| Vulkan | sidecar, embedded con `llama-vulkan` | 🟡 il lavoro facoltativo `vulkan` di `release.yml` (daemon, Linux e Windows x64) è tornato dopo la rimozione con il commit 3cb23ae: compila e collega su GitHub (esecuzione 43606831203, 14 novembre 2026), ma nessun binario è provato su una GPU e le release di default non lo includono |
| ROCm | solo sidecar | 🟡 **v0.4** rilevamento con `rocm-smi`/`rocminfo` |
| MLX | solo sidecar `mlx-lm` (Python) | 🟡 MLX Swift in-process assente; **v0.4** MLX riservato ai Mac Apple Silicon, repository MLX scaricabili |
| DirectML, QNN, OpenVINO, Core ML | tramite gli execution provider di ORT GenAI o i server che li gestiscono (Foundry, Lemonade, OVMS) | 🟡 AIW non li pilota direttamente |
| NPU (ANE, Hexagon, Ryzen AI, Intel NPU) | solo tramite modelli di sistema o server di terze parti | 🟡 |

### 2.5 Modelli e provider (v0.4)

| Provider | Ricerca | Varianti | Download |
|---|---|---|---|
| Consigliati (catalogo curato) | filtro locale | dalla voce | ✅ (anche la voce MLX, come repository intero) |
| Hugging Face | ✅ live, paginata | quantizzazioni GGUF con shard e `mmproj`, repository MLX/safetensors, cartelle ONNX GenAI | ✅ con token per i repo gated, mirror configurabile |
| ModelScope | 🟡 best effort (API del sito non documentata), nome esatto sempre accettato | ✅ | ✅ |
| Registry Ollama | indice locale di 48 modelli + nome esatto `name:tag` | ✅ GGUF + projector | ✅ |
| URL diretto | — | — | ✅ con sha256 opzionale |
| Modelli già presenti in Ollama, LM Studio, cache HF | scansione in sola lettura, nessuna copia | — | — |
| GitHub Releases, Kaggle | ❌ roadmap | | |

Downloader comune: coda con 2 job attivi, ripresa con Range, sha256 verificato in streaming,
controllo dello spazio disco, timeout di lettura, retry con backoff, annullamento ed eliminazione.
Il token di un provider viene inviato solo al suo host. La compatibilità modello → runtime è
calcolata dai manifest e dallo stato reale dei runtime su questo device.

Gli endpoint di HF, ModelScope e Ollama non erano raggiungibili dall'ambiente di sviluppo: i
provider sono testati con server HTTP locali che riproducono le risposte documentate. La ricerca di
ModelScope è quella con più incertezza.

Gli id logici, i sidecar `.aiw-model.json` e i percorsi dei file remoti usano sempre `/`; le
destinazioni di download sono costruite componente per componente e rifiutano `..`, percorsi
assoluti e prefissi di unità (correzione per Windows). Ogni URL diretto ha una cartella propria
(`url/<host>/<nome>-<hash>`), quindi due URL dello stesso host sono due modelli distinti.

### 2.6 UI (v0.4)

Struttura per dominio (`app/`, `shared/`, `features/`), TanStack Query con polling mirato, router
su hash con parametri (sessione, agente e workflow nell'URL), nuova architettura dell'informazione
(Panoramica, Capacità, Integrazioni, Sicurezza), palette comandi Ctrl/Cmd+K, design system
estratto, contrasto AA in entrambi i temi, layout corretti su telefono e tablet. Dettagli in
[UI-ARCHITECTURE.md](design/UI-ARCHITECTURE.md). La UI mostra l'errore di un run salvato come quello
dal vivo, raggruppa i tool interni, mostra i segreti MCP mascherati e riporta a `#/chat` se la
sessione aperta è stata eliminata altrove. Il profilo ha `thinking`/`thinking_budget` (Ragionamento spento, automatico o approfondito, risolto a ogni chiamata del ciclo agente e traducibile per runtime dal campo `thinking` del manifest; override per run nella richiesta di avvio) e la UI semplice parla di «Stile» e «Ragionamento». L'impostazione `ui.mode` (default `simple`) riduce l'interfaccia
alla **sola chat** con l'agente Assistente e la prima esecuzione a un solo pulsante dentro la chat (ogni altro indirizzo, vecchi hash compresi, porta a `/chat`; prima del filone «Harness semplice» le sezioni visibili erano nove, non cinque come scriveva questo documento); `developer` (vista «Sviluppatore») mostra tutto, come prima. Dettagli e limiti nella sezione «Harness semplice» in cima a questo documento. Il consigliere dei modelli (`aiw-engine::adviser`, `GET /api/recommend`) sceglie per compito il modello installato e quello da scaricare; i profili `auto:chat|agent|reasoning|vision` (usati dagli agenti nuovi) sono risolti da lui all'avvio del run, e la UI semplice nasconde i modelli che non girano sul dispositivo (interruttore «Mostra tutti»). La shell desktop (`apps/desktop/src-tauri/src/desktop.rs`, plugin ufficiali tray-icon, notification, autostart e single-instance) tiene l'app viva: icona nel tray, chiusura nel tray, avvio all'accesso, avvisi per approvazioni, run finiti e download (logica in `aiw_engine::notices`, testata); da verificare in CI e a mano perché non compilata in locale.

### 2.7 Piattaforme e build

| | Windows x64 | macOS arm64 | Linux x64 | Android arm64 | iOS |
|---|---|---|---|---|---|
| App Tauri + motore in-process | ✅ | ✅ | ✅ | ✅ APK non firmato | 🟡 solo simulatore in CI |
| llama.cpp embedded | CPU | Metal **v0.4** | CPU | CPU | Metal **v0.4** |
| Computer-use | ✅ | ✅ | ❌ escluso in CI | ❌ | ❌ |
| Firma e notarizzazione | 🟡 flusso pronto, attivo solo con i segreti (PFX o Azure), mai eseguito | 🟡 flusso pronto (Developer ID + notarizzazione), attivo solo con i segreti, mai eseguito | — | ❌ | ❌ (lo store firma a parte, `store.yml`) |

Facoltativi (`release.yml`, target `linux`, `arm64`, `cuda`, `vulkan` o `all`): app Linux x64 e arm64 (deb/AppImage/rpm; build e rpm con versione `0.5.0` e release `0.beta.N` provati su GitHub il 14 novembre 2026, esecuzione 43606831203, mai installati su una distribuzione), daemon Vulkan Linux e Windows (compilano, esecuzione 43606831203), app Windows arm64 (NSIS, solo CPU, senza computer-use), daemon arm64 e daemon CUDA 12 (verificare nelle esecuzioni manuali di `release.yml` quali siano passate: questa riga non è stata ricontrollata); `release-check.yml` (`cargo check` arm64 su Linux e Windows) invece è passato sulle pull request il 13 novembre 2026: non prova il packaging né CUDA. Non costruiti: Android x86_64/armv7 (`store.yml` fa solo aarch64). Dalla release di default non escono l'app Linux x64 né i daemon x64/macOS (commit 3cb23ae): l'app Linux x64 è tornata come target facoltativo `linux-x64`.

### 2.8 Correzioni dopo la bozza

| Giro | Esito |
|---|---|
| Fix Windows | percorsi indipendenti dal separatore dell'OS negli id e nei sidecar dei modelli; `prune_empty` confronta le forme canoniche (`\\?\C:\...` contro i nomi 8.3) |
| Verifica end to end di `aiw serve` | download da URL diretto con cartella propria; errori dei run nella cronologia; 404/405 JSON; errori in italiano; validazione di policy, hook, agenti e server MCP; segreti MCP mascherati; tool interni elencati |
| Revisione di sicurezza | strato di configurazione del workspace ristretto; workflow del workspace disattivati; symlink nelle radici di lettura; limiti di 5 MB (`web_fetch`) e 16 MB (`read_file`); header anti-framing; token legato all'origine |
| Revisione dell'agent loop | prompt bloccati da hook non inviati al modello; conferme ritirate e stop distinto dal rifiuto; un run per sessione; eliminazione della sessione che ferma il run; 409 per agente o profilo mancanti; run interrotti segnati falliti all'avvio; profilo di ripiego del gateway |
| Revisione dell'inferenza | vLLM e SGLang servono il modello con l'id del profilo (`--served-model-name`) e il backend usa il nome che il sidecar elenca in `/v1/models` (mlx-lm con un percorso locale); un solo avvio per runtime anche con richieste concorrenti; lo stop termina l'intero gruppo di processi del sidecar; nessun riavvio per un contesto più grande mentre altre richieste sono in corso; budget di compattazione = minimo tra contesto del profilo e contesto servito; memoria unificata senza doppio conteggio della RAM; VRAM oltre 4 GB su Windows dal valore a 64 bit del registro |
| Revisione del model hub | nessuna eliminazione mentre un'altra variante della stessa cartella si scarica (409) e niente più `remove_dir_all`; pagine HTML rifiutate e magic byte GGUF/safetensors verificati; installazioni in corso o fallite non elencate come modelli; eliminazione dell'intero set di shard e pulizia dei `.part` orfani; ripresa con `If-Range` e validatori salvati; retry azzerati quando il download avanza; sidecar con lock per cartella; lettura degli header GGUF senza seek inutili; immagini degli eventi limitate a 1,5 MB e 4 per risultato |
| Chiusura dei limiti di rete (SEC-03, SEC-05) | la policy di rete del browser si applica a ogni richiesta (documenti, XHR/fetch, iframe, script, immagini, WebSocket, target figli) con `Fetch.enable`/`Fetch.requestPaused` e `failRequest BlockedByClient` (verdetto con timeout, mai richieste appese), oltre al controllo dopo la navigazione; dietro un proxy HTTP(S) (rispettando `NO_PROXY`) `web_fetch` blocca IP letterali e `localhost`, richiede indirizzi pubblici se il nome si risolve in locale e rifiuta i nomi non risolvibili salvo `network.allow_domains`. Resta la finestra del DNS rebinding tra verifica e connessione di Chrome |

### 2.9 Limiti noti

- Backup, diagnostica e migrazioni (pacchetto P3): **scritti e provati con test automatici** (archivio, manomissioni, percorsi pericolosi, schema più nuovo, migrazioni da schemi storici congelati, ambiti dei token, segreti finti nella diagnostica) e con un `aiw serve` e una CLI veri su Linux (il ripristino con il demone acceso viene rifiutato). **Non provati**: Windows e macOS (il rifiuto «dati in uso» si basa sul lock esclusivo di SQLite, verificato solo su Linux), l'interfaccia in un browser vero oltre allo smoke test su dati finti, il download dell'archivio dall'app Tauri (viaggia come base64 in JSON, tetto 64 MiB), backup di cartelle di dati grandi (tutto l'archivio passa in memoria per l'API). Il ripristino è **solo CLI con il demone fermo**: non c'è un ripristino via API. I modelli non sono mai nel backup (si riscaricano). Lo schema ha ora un numero di versione (`user_version` = 6); le migrazioni future dopo il 6 devono essere idempotenti.
- Canale `auto`: provato da un test (vedi `docs/release/RELEASE.md` §6), mai contro le release vere su GitHub. `Channel::parse` accetta `rc`, `production` e `nightly` che l'impostazione non ammette; `-beta8` conta come alpha.
- Sandbox della shell, dopo questo pacchetto:
  - **Linux**: rete chiusa di default (`sandbox.shell_network` = `off`), cartella dei dati di AIW e cartelle di credenziali (`sandbox.deny_read`) nascoste, `--unshare-pid` (senza, `/proc/<pid del demone>/root` aggirerebbe il nascondiglio), variabili segrete tolte. Provato con bubblewrap vero (test che saltano da soli se bwrap o i namespace utente mancano).
  - **macOS**: stesse regole con `sandbox-exec` (`(deny network*)`, rifiuto di lettura sui percorsi nascosti). Il testo del profilo e gli argomenti sono provati; dal lavoro #71 un test gira anche con comandi veri sotto Seatbelt su un Mac (una cartella nascosta è rifiutata, il workspace dentro una cartella nascosta funziona), una sola macchina e una sola versione.
  - **Windows**: la rete dei comandi **non si può chiudere** e le cartelle **non si possono nascondere in lettura** (un token a integrità bassa limita le scritture, non le letture; servirebbero un AppContainer o regole del firewall, non implementati). Restano valide le scritture limitate al workspace e le variabili segrete tolte. Mai eseguito qui: compilato solo per `x86_64-pc-windows-gnu`.
  - Con la sandbox «Nessun contenimento», su Linux senza bwrap e su Android i comandi girano coi privilegi dell'utente (si tolgono comunque le variabili segrete).
  - Non coperti: socket dell'agente SSH e `/run/user` (su Linux restano visibili se l'utente li ha); wrapper che nascondono il comando vero (`ssh host «…»`, `docker run …`, interpreti con script propri) non vengono aperti dall'analisi della riga e una regola «Consenti» non li copre; hook, valutatori degli eval e browser controllato non passano dalla sandbox.
  - Rete per singolo agente: da #71 un agente può chiudere la rete della shell per sé (`isolation.close_shell_network`), mai aprirla; non c'è un elenco di domini per agente. L'argomento `network` del tool può soltanto chiudere ancora di più.
- Server MCP stdio: ora hanno un campo `sandbox` (`off` | `read-only` | `workspace-write`) e chiedono conferma al primo avvio di un comando nuovo o cambiato (solo con il token `owner`). Linux provato con bwrap vero, macOS solo il profilo, **Windows non disponibile** (il server resta «non isolato»; un nuovo server con isolamento richiesto non parte). I server già presenti restano `off` («non isolato», pulsante «Isola») e sono stati approvati una volta sola in blocco alla migrazione; un server `off` eredita ancora tutto l'ambiente dell'app.
- Dipendenze (controllo di oggi): `cargo audit` 0 vulnerabilità dopo l'aggiornamento di `rusqlite` 0.37 → 0.42 (`libsqlite3-sys` 0.35 → 0.40, RUSTSEC-2026-0459) e di `async-executor` 1.14.0 → 1.14.1 (ritirata dal registro). Restano avvisi senza correzione, tutti nel ramo Tauri/GTK o in dipendenze transitive e **non ignorati**: `proc-macro-error`, `smartstring`, `ttf-parser`, `zbus_names`, `zvariant`, `zvariant_derive` (non mantenuti) e `glib` 0.18.5 (RUSTSEC-2024-0429, serve glib ≥ 0.20: richiede un aggiornamento di Tauri/GTK). `npm audit --omit=dev`: 0 vulnerabilità in `apps/ui` e `apps/desktop`.
- Token e TLS: il token `owner` di questo computer sta in chiaro nel file `token` (permessi 0600, serve alla
  CLI e alla shell desktop); il database ne tiene solo l'hash e non si cambia dall'API (cancella il file e riavvia).
  I dispositivi che si erano accoppiati prima dei token per dispositivo hanno in mano il token `owner`: il server non ha mai
  registrato chi sono, quindi non si possono migrare uno per uno; senza TLS funzionano con i soli permessi di un dispositivo e
  vanno accoppiati di nuovo per avere un token loro (revocabile). Con TLS un token `owner` remoto è `full`: finché non si
  ruota il file `token`, quei dispositivi restano onnipotenti.
- TLS: un browser su un altro dispositivo mostra un avviso finché non si installa l'autorità locale (non c'è fissaggio nel
  browser). Sul telefono la shell Tauri parla con il computer accoppiato dal motore Rust (reqwest/rustls: il fissaggio vale),
  ma aprire l'interfaccia del computer nel browser del telefono (QR) è come ogni altro browser; il codice Kotlin/Swift non fa
  richieste HTTP verso il computer. Niente di mobile è stato compilato qui. I pin dei server MCP, agenti remoti A2A inseriti a mano
  e provider esterni non esistono: usano le radici di sistema (un certificato autofirmato non funziona).
- I flussi IPC della shell Tauri non hanno token (sono il proprietario): la chiusura alla revoca vale per SSE/HTTP.
- Gli endpoint dei provider (HF, ModelScope, Ollama) non sono mai stati raggiunti dall'ambiente di
  sviluppo: i test usano server locali finti.
- Le build GPU (CUDA, Vulkan) e i percorsi nativi Apple e Android non sono stati eseguiti su
  hardware reale; lo stesso vale per il router automatico dei runtime.
- Piper e Kokoro non sono mai stati eseguiti dall'ambiente di sviluppo (solo un eseguibile e un server finti); le dimensioni delle voci Piper nel catalogo sono indicative.

### 2.10 Prove automatiche della UI, benchmark e CI mobile (13 novembre 2026)

| Cosa | Stato |
|---|---|
| E2E Playwright (`apps/ui/e2e/flows`) | ✅ 8 test sui flussi principali: primo avvio con download simulato e prima chat in streaming, chat (allegato, stop, nuova sessione), documenti (aggiunta e ricerca), approvazioni (una approvata, una negata), impostazioni (lingua it→en, modalità Sviluppatore, backup scaricato), token delle app (creazione e revoca). **Provati solo contro la demo** (trasporto finto, dati in memoria): non dicono nulla sul server vero, sui modelli veri o sull'app Tauri. Provati due volte di fila in locale; in CI (job `ui-e2e`) mai ancora eseguiti. |
| Accessibilità (`e2e/a11y`) | ✅ axe-core su tutte le rotte dello smoke, chiaro e scuro, 390 e 1440 px, più schermate con overlay, la prima esecuzione, la chat in attesa di conferma e sei pagine in inglese; prova da tastiera (Tab, focus visibile, dialoghi che intrappolano il focus e si chiudono con Esc, palette comandi). Falliscono le violazioni `critical` e `serious`. Nessuna regola disattivata. Non è una verifica con uno screen reader vero; axe segnala anche contrasti «da rivedere» (testo su sfondi non uniformi) che non sono verificabili in automatico. |
| Benchmark | ✅ criterion in `aiw-agent`, `aiw-engine`, `aiw-server` (`docs/benchmarks.md`); numeri di una sola macchina Linux virtuale, indicativi. Non misurati: token/s dei modelli veri, embedding, Windows, macOS, telefoni. |
| Budget del bundle | ✅ `npm run check:bundle`, +15 % sulla build del 13/11. |
| `mobile-check.yml` | 🟡 eseguito su GitHub il 13 novembre 2026 con Android e iOS verdi; compila soltanto, nessuna prova su dispositivo o simulatore. Compila Kotlin/Android (APK debug arm64) e Swift/iOS (debug senza firma, e un tentativo per il simulatore) con `continue-on-error`. I progetti Android e Xcode non sono nel repository: li genera `tauri android init` / `tauri ios init` nel job, come `store.yml`. I comandi sono quelli già provati a mano il 12/11 (`docs/mobile/BACKGROUND.md`); il target simulatore non è provato e potrebbe fallire per l'SDK non rilevato. |

## 3. Come procedere

Ordine consigliato: prima ciò che sblocca l'uso reale su hardware, poi i layer agentici mancanti.

**P0 · Verifica su hardware reale**
1. Eseguire una volta i lavori facoltativi di `release.yml` (targets = `arm64`, `cuda`) e correggere ciò che l'immagine `windows-11-arm` o l'installazione di CUDA non permettono; poi provare una build CUDA su una GPU NVIDIA vera. (Il job `daemon-gpu`/Vulkan non è più nel flusso: vedi §2.4.) Verificare llama.cpp Metal su un Mac Apple Silicon e su iPhone.
2. Provare i provider del model hub contro i servizi reali (HF, ModelScope, Ollama) e
   rigenerare l'indice Ollama da CI. Le build GPU e i percorsi nativi Apple e Android vanno
   provati su hardware reale (vedi §2.9).
3. Selezionare Xcode 26 nella CI iOS (stesso accorgimento del linker llama.cpp del job macOS), così il ramo Foundation Models viene compilato davvero.
   Il build macOS desktop usa già Xcode 26 e fallisce se il helper Swift non si compila
   (`AIW_REQUIRE_APPLE_FM=1`): provare `aiw-apple-fm` su un Mac con macOS 26 e Apple Intelligence attiva.

**P1 · Inferenza**
4. Router automatico modello → runtime → acceleratore con fallback tra runtime e stima della KV cache
   anche per le varianti remote: **fatto in gran parte** (`router.rs`, vedi §2.3). Resta da provarlo su
   hardware vero (GPU, Apple Silicon, dispositivi accoppiati reali), applicare `gpu_layers` ai runtime
   (oggi è solo riportato) e stimare la memoria dei server remoti semplici (che non la dichiarano).
5. MLX in-process con MLX Swift (macOS/iOS) al posto del solo sidecar Python.
6. Embeddings end to end: `ChatBackend::embed`, `/v1/embeddings` nel gateway, client per i runtime
   che li offrono.
7. Provisioning dei binari dei runtime (llama-server con la build giusta per l'acceleratore).

**P2 · Layer agentici**
8. Knowledge base locale (documenti → embeddings → ricerca) come tool degli agenti, poi memoria a
   lungo termine.
9. Browser: scroll, attese, schede, download, albero di accessibilità, eval e intercettazione CDP per la policy di rete ci sono (riga «Browser via CDP»); resta da provarlo su siti reali, aggiungere la stampa in PDF e gli iframe nell'albero. Vista live, presa di controllo, dialoghi interattivi, collegamento a un Chrome già aperto e scritture di file atomiche (#73, #18): `docs/browser-live.md`. La ricerca web (`web_search`: SearXNG, Brave, DuckDuckGo)
   c'è, ma va provata contro i provider veri.
10. Client MCP: resources, prompts, sampling, elicitation, OAuth e riconnessione ci sono (riga «Client MCP»);
    resta da provarli con server MCP e provider OAuth veri.
11. Rewind dei checkpoint, workflow durevoli (ripresa, foreach, retry, timeout), approvazioni con
    timeout e notifiche desktop.
12. Canali (Telegram, Slack, email: fatti, vedi §2.1) e voce neurale locale: **fatta con Piper e con
    un server OpenAI-compatibile (Kokoro-FastAPI)**, ma mai provata con binari o server veri; restano da
    verificare le dimensioni delle voci nel catalogo, tenere Piper «caldo» tra una frase e l'altra e la
    voce neurale sui telefoni.

**P3 · Sicurezza e distribuzione**
13. Rete della shell chiusa di default, `~/.aiw` fuori dalla sandbox, server MCP stdio in sandbox e
    con conferma, regole di policy sulla shell che non si aggirano con comandi concatenati: **fatti**
    (vedi riga «Shell in sandbox» e §2.9; Linux provato con bwrap vero, macOS solo il testo del profilo,
    Windows senza chiusura della rete né nascondiglio in lettura né isolamento MCP). Restano: provare macOS su un Mac,
    rete chiusa e nascondiglio su Windows (AppContainer o firewall), isolare hook, valutatori e browser controllato,
    socket dell'agente SSH, protezione SSRF anche dietro proxy.
14. Token per dispositivo con revoca e TLS per la LAN: **fatti** (vedi riga «API locale» e §2.9). Restano: prova su due computer e telefoni reali, installazione guidata dell'autorità nei browser, fissaggio per i server MCP e gli agenti A2A inseriti a mano, token `owner` ruotabile senza riavvio, migrazione dei dispositivi già accoppiati (oggi si accoppiano di nuovo).
15. Firma e notarizzazione delle release (il flusso c'è, mancano i segreti e una prima prova: `docs/release/FIRMA.md`), pubblicazione su GitHub Releases (procedura in `docs/release/RELEASE.md`); target arm64 e CUDA di `release.yml` scritti ma mai eseguiti (`release-check.yml` passa: solo `cargo check` arm64).
16. Font inclusi nell'app invece di Google Fonts: **fatto** (woff2 latin e latin-ext nella build, CSP senza origini esterne, controllo `scripts/check-no-external.mjs` nella build). i18n it/en: **fatto per l'interfaccia, inglese non rivisto**. Il livello c'è (`shared/i18n`, impostazione `ui.language`, selettore in Impostazioni, «Altro» e primo avvio, test di parità dei cataloghi, smoke in entrambe le lingue a 390 px senza scroll orizzontale) e tutte le schermate, con le etichette e le validazioni dei moduli `model/*.ts`, sono nei cataloghi: `npm run i18n:scan` conta 58 letterali JSX, tutti tasti, comandi, segnaposto e frammenti di codice (erano 1878). Restano in italiano gli errori e i testi che arrivano dal backend (prompt degli agenti, nomi degli agenti predefiniti, riepilogo, avvisi), il menu e le notifiche del guscio desktop e i dati demo. **Nessun madrelingua ha rivisto l'inglese** e non è stato provato su dispositivo.

## iOS e iPadOS (v0.5)

- Una sola base per macOS (binario universale), iOS e iPadOS: Tauri 2 + la stessa UI React.
- iPad: tutti gli orientamenti, niente schermo intero obbligatorio (Split View e Stage Manager), iOS 17+.
  Il layout a icone laterali parte da 701 px, quindi l'iPad mini 7 (744 pt in verticale) usa la barra
  laterale, non quella da telefono. Sui dispositivi touch il tema scuro usa il nero vero (OLED).
- Modelli: Apple Foundation Models (iOS 26+, Apple Intelligence attiva) e i GGUF locali con llama.cpp
  Metal (Gemma 3 1B, Gemma 3n E2B, Llama 3.2 1B/3B, Qwen3 0.6B/1.7B nel catalogo, scaricabili dal model hub).
- Fallback: se il modello di sistema Apple fallisce prima di rispondere, la richiesta prosegue sul più
  piccolo GGUF scaricato, con una nota in chat. Senza GGUF scaricati resta l'errore originale.
- Galleria (Modelli → Galleria): schede dei modelli di sistema e dei GGUF "mobile" con Scarica, Prova (messaggio di prova, anche sui modelli scaricati) e Usa nel profilo.
- Da provare su iPad mini 7 reale: Apple FM e prestazioni Metal, nessun test su dispositivo finora.
- Browser dell'agente su iOS, iPadOS e Android: WebView in-app visibile, solo https, rete filtrata da un proxy locale in Rust (iOS 17+). Scritto ma mai eseguito su dispositivo né compilato in CI mobile. Computer use mobile: non previsto (Google Play, e iOS lo vieta).
