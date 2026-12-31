// Italian messages of "integrations" (source of truth). One entry per line.
export const integrationsIt = {
  "integrations.integrazioni": "Integrazioni",
  "integrations.gli_endpoint_con_cui_altri":
    "Gli endpoint con cui altri programmi usano i tuoi modelli, i tuoi tool e i tuoi agenti.",
  "integrations.accesso_e_sicurezza": "Accesso e sicurezza",
  "integrations.da_dove_si_collega_il": "Da dove si collega il client",
  "integrations.da_questo_computer": "Da questo computer",
  "integrations.da_un_altro_dispositivo": "Da un altro dispositivo",
  "integrations.impostazioni": "Impostazioni",
  "integrations.sicurezza_accessi_e_rete": "Sicurezza → Accessi e rete",
  "integrations.aiw_serve_lan": "aiw serve --lan",
  "integrations.il_server_ascolta_solo_su":
    "Il server ascolta solo su questo computer. Attiva «Accesso dalla LAN» e la cifratura TLS in {link} (o avvia {code}): gli esempi qui sotto usano un indirizzo da sostituire.",
  "integrations.host": "Host",
  "integrations.origin": "Origin",
  "integrations.script_curl_e_sdk_rispondono":
    "Script, curl e SDK rispondono senza token. Il server controlla anche {code} e {code2}: una pagina web di un altro sito che prova a chiamare {code3} riceve 403.",
  "integrations.pagine_web_nel_browser": "Pagine web nel browser",
  "integrations.localhost": "localhost",
  "integrations.anche_le_richieste_da_localhost":
    "Anche le richieste da localhost passano dal controllo dell'{code} (protegge da CSRF e DNS rebinding). Sono ammessi l'app desktop, {code2} e {code3} su qualsiasi porta e l'indirizzo LAN di questo dispositivo. Con il token la richiesta è autorizzata, ma una pagina di un'altra origine non ne legge la risposta (CORS). I webhook accettano ogni origine: il loro segreto è la credenziale.",
  "integrations.da_altri_dispositivi": "Da altri dispositivi",
  "integrations.lan_attiva": "LAN attiva",
  "integrations.solo_locale": "solo locale",
  "integrations.authorization_bearer": "Authorization: Bearer",
  "integrations.x_api_key": "x-api-key",
  "integrations.dispositivi": "Dispositivi",
  "integrations.servono_l_accesso_dalla_lan":
    "Servono l'accesso dalla LAN (configurabile con TLS in {link2}) e il token del pairing, da inviare come {code} oppure {code2}. Il token si ottiene accoppiando il dispositivo da {link}.",
  "integrations.richiede_il_token": "richiede il token",
  "integrations.usa_il_segreto_del_workflow": "usa il segreto del workflow",
  "integrations.url_di_base": "URL di base",
  "integrations.url": "URL",
  "integrations.esempi_per": "Esempi per {title}",
  "integrations.agenti_remoti": "Agenti remoti",
  "integrations.aggiungi": "Aggiungi",
  "integrations.agenti_a2a_che_lavorano_altrove":
    "Agenti A2A che lavorano altrove: li scegli come membri di un team o li lasci usare agli altri agenti come subagenti. Si parla solo con gli indirizzi registrati qui, e ogni delega finisce nel registro delle attività.",
  "integrations.nessun_agente_remoto": "Nessun agente remoto",
  "integrations.aggiungine_uno_oppure_accoppia_un":
    "Aggiungine uno, oppure accoppia un altro dispositivo dalla pagina Dispositivi.",
  "integrations.agente": " · agente {skill}",
  "integrations.dispositivo_accoppiato": "dispositivo accoppiato",
  "integrations.token_impostato": "token impostato",
  "integrations.modifica": "Modifica",
  "integrations.elimina": "Elimina {name}",
  "integrations.elimina_l_agente_remoto": "Elimina l'agente remoto",
  "integrations.elimina_2": "Elimina",
  "integrations.nuovo_agente_remoto": "Nuovo agente remoto",
  "integrations.modifica_2": "Modifica {name}",
  "integrations.annulla": "Annulla",
  "integrations.salva": "Salva",
  "integrations.nome": "Nome",
  "integrations.indirizzo": "Indirizzo",
  "integrations.l_indirizzo_a2a_es_http":
    "L'indirizzo A2A (es. http://192.168.1.20:7777) o quello della sua Agent Card.",
  "integrations.token": "Token",
  "integrations.impostato_lascialo_cosi_per_tenerlo":
    "Impostato: lascialo così per tenerlo, scrivine un altro per cambiarlo.",
  "integrations.il_token_di_accesso_se": "Il token di accesso, se l'agente lo richiede.",
  "integrations.agente_da_chiamare": "Agente da chiamare",
  "integrations.facoltativo_l_agente_da_usare":
    "Facoltativo: l'agente da usare su quel dispositivo (vuoto: quello predefinito).",
  "integrations.operator": "operator",
  "integrations.descrizione": "Descrizione",
  "integrations.aiuta_gli_agenti_a_capire": "Aiuta gli agenti a capire quando delegargli del lavoro.",
  "integrations.agente_remoto_salvato": 'Agente remoto "{name}" salvato',
  "integrations.agente_remoto_eliminato": "Agente remoto eliminato",
  "integrations.dai_un_nome_all_agente": "Dai un nome all'agente.",
  "integrations.indica_l_indirizzo_dell_agente": "Indica l'indirizzo dell'agente.",
  "integrations.l_indirizzo_deve_iniziare_con": "L'indirizzo deve iniziare con http:// o https://.",
  "integrations.api_compatibile_openai": "API compatibile OpenAI",
  "integrations.usa_i_modelli_locali_da":
    "Usa i modelli locali da qualsiasi client o SDK OpenAI: cambia solo la base URL.",
  "integrations.elenco_dei_modelli": "Elenco dei modelli",
  "integrations.python_sdk_openai": "Python (SDK openai)",
  "integrations.javascript_fetch": "JavaScript (fetch)",
  "integrations.api_compatibile_anthropic": "API compatibile Anthropic",
  "integrations.messages_api_per_gli_sdk":
    "Messages API per gli SDK e gli strumenti che parlano il protocollo Anthropic (`/v1/messages`).",
  "integrations.conteggio_dei_token": "Conteggio dei token",
  "integrations.python_sdk_anthropic": "Python (SDK anthropic)",
  "integrations.server_mcp": "Server MCP",
  "integrations.espone_i_tool_e_gli":
    "Espone i tool e gli agenti di AI Workspace a client MCP (editor, altri agenti) via streamable HTTP.",
  "integrations.configurazione_del_client": "Configurazione del client",
  "integrations.a2a_agent_to_agent": "A2A (agent to agent)",
  "integrations.altri_agenti_scoprono_ai_workspace":
    "Altri agenti scoprono AI Workspace dalla agent card e gli affidano task sull'endpoint A2A.",
  "integrations.agent_card": "Agent card",
  "integrations.python_requests": "Python (requests)",
  "integrations.webhook_dei_workflow": "Webhook dei workflow",
  "integrations.servizi_esterni_avviano_un_workflow":
    "Servizi esterni avviano un workflow con una POST: il JSON ricevuto diventa gli input. Sostituisci l'id con quello del workflow; il segreto del workflow è la credenziale.",
  "integrations.vuoi_eliminare_l_agente_remoto":
    "Vuoi eliminare {name}? L'agente remoto non viene toccato: smetti solo di poterlo usare da qui.",
  "integrations.agenti_ag_ui": "Agenti AG-UI (CopilotKit)",
  "integrations.un_agente_di_ai_workspace":
    "Un agente di AI Workspace, con i suoi strumenti e le sue approvazioni, per i client AG-UI (CopilotKit, @ag-ui/client): una POST con il messaggio e la risposta torna in streaming. L'ultima parte dell'indirizzo è l'id dell'agente (assistant, operator, planner…).",
  "integrations.javascript_ag_ui_client": "JavaScript (@ag-ui/client)",
  "integrations.copilotkit_runtime": "CopilotKit (runtime)",
  "integrations.sicurezza": "Sicurezza",
  "integrations.guida_titolo": "Guida: modelli su /v1, agenti su /agui",
  "integrations.guida_intro":
    "Due ingressi con scopi diversi. I modelli stanno su {code}: API compatibile OpenAI (Chat Completions, embeddings, voce; non l'API Responses). Gli agenti stanno su {code2}: il protocollo AG-UI, con l'agente di AI Workspace, i suoi strumenti, le sue regole e le sue approvazioni, non il modello nudo.",
  "integrations.guida_token_titolo": "Token",
  "integrations.guida_token_testo":
    "Da questo computer non serve nessun token. Da un altro dispositivo {code} accetta un token «gateway» (per le app di terzi) o «device»; {code2} vuole un token «device»: uno «gateway» riceve 403, perché l'agente usa i suoi strumenti. I token si creano in {link}. I segreti e le conferme degli strumenti di gestione restano del solo proprietario: da un token «device» non si danno.",
  "integrations.guida_cors_titolo": "CORS e origini",
  "integrations.guida_cors_testo":
    "Un client che gira su un server (il runtime di CopilotKit, OpenBot, uno script) non è toccato dal controllo delle origini. Una pagina nel browser può chiamare {code} e {code2} solo dalle origini ammesse (l'app, localhost e l'indirizzo LAN di questo dispositivo): da un altro sito riceve 403, anche con il token. Fai passare la chiamata dal tuo server e tieni il token lì, mai nella pagina.",
  "integrations.guida_rete_titolo": "Rete",
  "integrations.guida_rete_testo":
    "Dagli altri dispositivi serve l'accesso dalla LAN ({code}), con la cifratura attiva se la rete non è fidata. In un container {code2} è il container stesso, non questo computer: usa l'indirizzo LAN di questo dispositivo.",
  "integrations.guida_limiti_titolo": "Limiti",
  "integrations.guida_limiti_testo":
    "Un run alla volta per sessione (409 se ce n'è uno in corso). Chiudere la connessione annulla il run. Un thread è una sessione e sopravvive ai riavvii; lo stesso messaggio rimandato non si rifà. Gli allegati vanno inline (al massimo 8 file, 10 MB l'uno, 25 MB in tutto). Gli strumenti definiti dal client non sono supportati. L'Assistente e gli agenti in modalità `ask` chiedono conferma: un client che non sa mostrarla resta fermo finché non rispondi dall'app, a meno che dichiari le interruzioni in `forwardedProps.aiw.interactive` (vedi docs/agui.md). Negli esempi l'id del messaggio è fisso: cambialo a ogni prova, altrimenti ti rimandiamo la risposta di prima.",
  "integrations.guida_terzi_titolo": "Programmi di terzi",
  "integrations.guida_terzi_testo":
    "OpenBot e OpenDots sono due progetti di CopilotKit (applicazioni con licenza MIT; non sono la suite RPA OpenBots). Le configurazioni qui sotto sono lette dai loro README e dalla guida di CopilotKit il 15 novembre 2026: non sono state eseguite, perché richiedono un account CopilotKit e CopilotKit Intelligence (licenza a parte). Quello che è stato provato davvero, con test che puoi rifare ({code}), è il client {code2} nelle versioni 1.0.4 e 1.0.2 e il runtime di CopilotKit 1.88.0 (lato server: non i suoi componenti React).",
  "integrations.guida_openbot_nota":
    "OpenBot usa AI Workspace come gateway OpenAI: l'URL di base (con /v1 in fondo, come per gli SDK OpenAI: da confermare nella guida di OpenBot) e COPILOTKIT_OPENAI_API=chat, perché AI Workspace non ha l'API Responses. Come agente: in /bots un Bot con l'endpoint AG-UI e l'header di autorizzazione (non si rilegge); un indirizzo privato va ammesso con AGENT_ENDPOINT_ALLOWED_HOSTS.",
  "integrations.guida_openbot_modello": "Modello",
  "integrations.guida_openbot_rete": "Indirizzo privato dell'agente: solo host e porta, mai un URL",
  "integrations.guida_openbot_agente": "Poi, in OpenBot → /bots → nuovo Bot:",
  "integrations.guida_openbot_endpoint": "endpoint AG-UI",
  "integrations.guida_openbot_header": "header di autorizzazione",
  "integrations.guida_opendots_nota":
    "OpenDots è un template ancora alpha. Il suo README e la guida di setup documentano solo il modello (OPENAI_BASE_URL, OPENAI_API_KEY, OPENAI_MODEL); non descrivono come registrare un agente AG-UI esterno, e qui non lo si dice.",
  "integrations.guida_opendots_env": "Nel .env di OpenDots",
  "integrations.snippet_hello": "Ciao!",
  "integrations.snippet_workflow_secret": "<segreto-del-workflow>",
  "integrations.snippet_card_public": "La agent card è pubblica",
  "integrations.snippet_send_message": "Invia un messaggio",
  "integrations.snippet_a2a_prompt": "Riordina i PDF in Downloads",
  "integrations.l_agente_remoto": "l'agente remoto «{name}»",
  "integrations.il_nuovo_agente_remoto": "il nuovo agente remoto",
} as const;
