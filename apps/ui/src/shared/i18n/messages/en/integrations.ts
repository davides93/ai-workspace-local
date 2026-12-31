// English messages of "integrations". One entry per line; must have exactly the keys of the Italian file.
import type { integrationsIt } from "../it/integrations";

export const integrationsEn: Record<keyof typeof integrationsIt, string> = {
  "integrations.integrazioni": "Integrations",
  "integrations.gli_endpoint_con_cui_altri":
    "The endpoints other programs use to reach your models, your tools and your agents.",
  "integrations.accesso_e_sicurezza": "Access and security",
  "integrations.da_dove_si_collega_il": "Where the client connects from",
  "integrations.da_questo_computer": "From this computer",
  "integrations.da_un_altro_dispositivo": "From another device",
  "integrations.impostazioni": "Settings",
  "integrations.sicurezza_accessi_e_rete": "Security → Access & network",
  "integrations.aiw_serve_lan": "aiw serve --lan",
  "integrations.il_server_ascolta_solo_su":
    "The server only listens on this computer. Turn on “LAN access” and TLS encryption in {link} (or start {code}): the examples below use a placeholder address you'll need to replace.",
  "integrations.host": "Host",
  "integrations.origin": "Origin",
  "integrations.script_curl_e_sdk_rispondono":
    "Scripts, curl and SDKs work without a token. The server also checks {code} and {code2}: a web page from another site that tries to call {code3} gets a 403.",
  "integrations.pagine_web_nel_browser": "Web pages in the browser",
  "integrations.localhost": "localhost",
  "integrations.anche_le_richieste_da_localhost":
    "Requests from localhost also go through the {code} check (it protects against CSRF and DNS rebinding). The desktop app, {code2} and {code3} on any port, and this device's LAN address are allowed. With the token the request is authorized, but a page from another origin can't read the response (CORS). Webhooks accept any origin: their secret is the credential.",
  "integrations.da_altri_dispositivi": "From other devices",
  "integrations.lan_attiva": "LAN on",
  "integrations.solo_locale": "local only",
  "integrations.authorization_bearer": "Authorization: Bearer",
  "integrations.x_api_key": "x-api-key",
  "integrations.dispositivi": "Devices",
  "integrations.servono_l_accesso_dalla_lan":
    "They need LAN access (configured with TLS in {link2}) and the pairing token, sent as {code} or {code2}. You get the token by pairing the device from {link}.",
  "integrations.richiede_il_token": "requires the token",
  "integrations.usa_il_segreto_del_workflow": "uses the workflow's secret",
  "integrations.url_di_base": "Base URL",
  "integrations.url": "URL",
  "integrations.esempi_per": "Examples for {title}",
  "integrations.agenti_remoti": "Remote agents",
  "integrations.aggiungi": "Add",
  "integrations.agenti_a2a_che_lavorano_altrove":
    "A2A agents that work elsewhere: you can choose them as team members or let other agents use them as subagents. Only the addresses registered here are contacted, and every delegation is recorded in the activity log.",
  "integrations.nessun_agente_remoto": "No remote agents",
  "integrations.aggiungine_uno_oppure_accoppia_un": "Add one, or pair another device from the Devices page.",
  "integrations.agente": " · agent {skill}",
  "integrations.dispositivo_accoppiato": "paired device",
  "integrations.token_impostato": "token set",
  "integrations.modifica": "Edit",
  "integrations.elimina": "Delete {name}",
  "integrations.elimina_l_agente_remoto": "Delete the remote agent",
  "integrations.elimina_2": "Delete",
  "integrations.nuovo_agente_remoto": "New remote agent",
  "integrations.modifica_2": "Edit {name}",
  "integrations.annulla": "Cancel",
  "integrations.salva": "Save",
  "integrations.nome": "Name",
  "integrations.indirizzo": "Address",
  "integrations.l_indirizzo_a2a_es_http": "The A2A address (e.g. http://192.168.1.20:7777) or that of its agent card.",
  "integrations.token": "Token",
  "integrations.impostato_lascialo_cosi_per_tenerlo":
    "Already set: leave it as is to keep it, or type a new one to change it.",
  "integrations.il_token_di_accesso_se": "The access token, if the agent requires one.",
  "integrations.agente_da_chiamare": "Agent to call",
  "integrations.facoltativo_l_agente_da_usare":
    "Optional: the agent to use on that device (leave empty for the default).",
  "integrations.operator": "operator",
  "integrations.descrizione": "Description",
  "integrations.aiuta_gli_agenti_a_capire": "It helps the agents understand when to delegate work to it.",
  "integrations.agente_remoto_salvato": "Remote agent “{name}” saved",
  "integrations.agente_remoto_eliminato": "Remote agent deleted",
  "integrations.dai_un_nome_all_agente": "Give the agent a name.",
  "integrations.indica_l_indirizzo_dell_agente": "Enter the agent's address.",
  "integrations.l_indirizzo_deve_iniziare_con": "The address must start with http:// or https://.",
  "integrations.api_compatibile_openai": "OpenAI-compatible API",
  "integrations.usa_i_modelli_locali_da":
    "Use the local models from any OpenAI client or SDK: just change the base URL.",
  "integrations.elenco_dei_modelli": "List of models",
  "integrations.python_sdk_openai": "Python (openai SDK)",
  "integrations.javascript_fetch": "JavaScript (fetch)",
  "integrations.api_compatibile_anthropic": "Anthropic-compatible API",
  "integrations.messages_api_per_gli_sdk":
    "Messages API for the SDKs and tools that speak the Anthropic protocol (`/v1/messages`).",
  "integrations.conteggio_dei_token": "Token count",
  "integrations.python_sdk_anthropic": "Python (anthropic SDK)",
  "integrations.server_mcp": "MCP server",
  "integrations.espone_i_tool_e_gli":
    "Exposes AI Workspace's tools and agents to MCP clients (editors, other agents) via streamable HTTP.",
  "integrations.configurazione_del_client": "Client configuration",
  "integrations.a2a_agent_to_agent": "A2A (agent to agent)",
  "integrations.altri_agenti_scoprono_ai_workspace":
    "Other agents discover AI Workspace from the agent card and hand it tasks on the A2A endpoint.",
  "integrations.agent_card": "Agent card",
  "integrations.python_requests": "Python (requests)",
  "integrations.webhook_dei_workflow": "Workflow webhooks",
  "integrations.servizi_esterni_avviano_un_workflow":
    "External services start a workflow with a POST request: the JSON received becomes the inputs. Replace the ID with your workflow's ID; the workflow's secret is the credential.",
  "integrations.vuoi_eliminare_l_agente_remoto":
    "Delete {name}? The remote agent itself isn't affected: you just won't be able to use it from here anymore.",
  "integrations.agenti_ag_ui": "AG-UI agents (CopilotKit)",
  "integrations.un_agente_di_ai_workspace":
    "An AI Workspace agent, with its tools and its approvals, for AG-UI clients (CopilotKit, @ag-ui/client): one POST with the message, the answer streams back. The last part of the address is the agent id (assistant, operator, planner…).",
  "integrations.javascript_ag_ui_client": "JavaScript (@ag-ui/client)",
  "integrations.copilotkit_runtime": "CopilotKit (runtime)",
  "integrations.sicurezza": "Security",
  "integrations.guida_titolo": "Guide: models on /v1, agents on /agui",
  "integrations.guida_intro":
    "Two entry points with different jobs. Models live on {code}: an OpenAI-compatible API (Chat Completions, embeddings, voice; not the Responses API). Agents live on {code2}: the AG-UI protocol, with the AI Workspace agent, its tools, its rules and its approvals, not the bare model.",
  "integrations.guida_token_titolo": "Token",
  "integrations.guida_token_testo":
    "From this computer no token is needed. From another device {code} takes a «gateway» token (for third-party apps) or a «device» one; {code2} needs a «device» token: a «gateway» one gets 403, because the agent uses its tools. Tokens are created in {link}. Secrets and the confirmations of management tools stay with the owner alone: a «device» token cannot give them.",
  "integrations.guida_cors_titolo": "CORS and origins",
  "integrations.guida_cors_testo":
    "A client that runs on a server (the CopilotKit runtime, OpenBot, a script) is not touched by the origin check. A page in the browser can call {code} and {code2} only from the allowed origins (the app, localhost and the LAN address of this device): from another site it gets 403, even with the token. Send the call through your own server and keep the token there, never in the page.",
  "integrations.guida_rete_titolo": "Network",
  "integrations.guida_rete_testo":
    "Other devices need LAN access ({code}), with encryption on if the network is not trusted. Inside a container {code2} is the container itself, not this computer: use the LAN address of this device.",
  "integrations.guida_limiti_titolo": "Limits",
  "integrations.guida_limiti_testo":
    "One run at a time per session (409 if one is going). Closing the connection cancels the run. A thread is a session and survives restarts; the same message sent again is not run again. Attachments go inline (at most 8 files, 10 MB each, 25 MB in all). Tools defined by the client are not supported. The Assistant and the agents in `ask` mode ask for confirmation: a client that cannot show it stays stopped until you answer in the app, unless it declares interrupts in `forwardedProps.aiw.interactive` (see docs/agui.md). The message id in the examples is fixed: change it on every try, or you get the previous answer sent again.",
  "integrations.guida_terzi_titolo": "Programs of others",
  "integrations.guida_terzi_testo":
    "OpenBot and OpenDots are two CopilotKit projects (MIT-licensed applications; not the OpenBots RPA suite). The configurations below were read from their READMEs and the CopilotKit guide on 15 November 2026: they were not run, because they need a CopilotKit account and CopilotKit Intelligence (licensed separately). What was really tried, with tests you can repeat ({code}), is the {code2} client in versions 1.0.4 and 1.0.2 and the CopilotKit 1.88.0 runtime (server side: not its React components).",
  "integrations.guida_openbot_nota":
    "OpenBot uses AI Workspace as an OpenAI gateway: the base URL (ending in /v1, as for the OpenAI SDKs: to be confirmed in the OpenBot guide) and COPILOTKIT_OPENAI_API=chat, because AI Workspace has no Responses API. As an agent: in /bots a Bot with the AG-UI endpoint and the authorization header (it is never shown again); a private address must be allowed with AGENT_ENDPOINT_ALLOWED_HOSTS.",
  "integrations.guida_openbot_modello": "Model",
  "integrations.guida_openbot_rete": "Private address of the agent: host and port only, never a URL",
  "integrations.guida_openbot_agente": "Then, in OpenBot → /bots → new Bot:",
  "integrations.guida_openbot_endpoint": "AG-UI endpoint",
  "integrations.guida_openbot_header": "authorization header",
  "integrations.guida_opendots_nota":
    "OpenDots is still an alpha template. Its README and setup guide only document the model (OPENAI_BASE_URL, OPENAI_API_KEY, OPENAI_MODEL); they do not describe how to register an external AG-UI agent, and this page does not say so either.",
  "integrations.guida_opendots_env": "In the OpenDots .env",
  "integrations.snippet_hello": "Hello!",
  "integrations.snippet_workflow_secret": "<workflow-secret>",
  "integrations.snippet_card_public": "The agent card is public",
  "integrations.snippet_send_message": "Send a message",
  "integrations.snippet_a2a_prompt": "Sort the PDFs in Downloads",
  "integrations.l_agente_remoto": 'remote agent "{name}"',
  "integrations.il_nuovo_agente_remoto": "the new remote agent",
};
