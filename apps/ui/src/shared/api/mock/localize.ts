import { getLocale } from "../../i18n";
import type { FieldSchema, RuntimeInfo, SettingsSchema } from "../types";

type FieldText = { title?: string; description?: string };

const CONFIG_EN: Record<string, FieldText> = {
  "ui.mode": {
    title: "Interface mode",
    description: "Simple shows only everyday sections; Developer shows all of them",
  },
  "ui.theme": { title: "Theme" },
  "ui.language": { title: "Language" },
  "agent.default": { title: "Default agent" },
  "approvals.timeout_s": {
    title: "Approval timeout (seconds)",
    description: "0 = no limit. When it expires, the agent's request is rejected",
  },
  "policy.mode": { title: "Approval mode" },
  "sandbox.mode": { title: "Sandbox" },
  "sandbox.shell_network": {
    title: "Shell network",
    description:
      "off = shell commands have no network (set 'on' to install packages or download files); on = network open. Applies to Linux and macOS: on Windows the sandbox cannot block the network. A repository can only close it, never open it",
  },
  "sandbox.shell_network_notice": {
    title: "Show shell network notice",
    description:
      "Set to true by migration for existing installations (network stayed on); the interface shows it once and turns it off",
  },
  "sandbox.deny_read": {
    title: "Folders and files hidden from commands",
    description:
      "Paths (~ is your home folder) that shell commands and isolated MCP servers cannot read or write, and file tools reject. AIW data folders are always hidden. Remove an entry if a workflow needs it (for example ~/.ssh for git over ssh). Has no effect on Windows",
  },
  "sandbox.env_allow": {
    title: "Environment variables commands can inherit",
    description:
      "Shell commands do not inherit variables that look like secrets (*_TOKEN, *_KEY, *_SECRET, *PASSWORD*, AIW_*, cloud credentials). List names (or a prefix ending with *) to allow through",
  },
  "agents.max_parallel_subagents": { title: "Parallel subagents" },
  "agents.budget.max_tokens": { title: "Token budget per run (0 = no limit)" },
  "agents.budget.max_turns": { title: "Turn budget per run (0 = no limit)" },
  "agents.budget.max_seconds": { title: "Max time per run, in seconds (0 = no limit)" },
  "context.compact_at": { title: "Compact context at" },
  "routing.mode": {
    title: "Hybrid routing mode",
    description:
      "local_only = local models only (no data leaves the device); hybrid_ask = try locally first and ask confirmation before sending to the cloud; hybrid_auto = try locally first and escalate to the configured cloud model when local is not enough. A repository can only restrict it, never relax it",
  },
  "network.allow_domains": { title: "Allowed web/browser domains (empty = all public)" },
  "privacy.allow_cloud_models": {
    title: "Allow remote or cloud models",
    description:
      'When off (or with "Local only" enabled), prevents sending conversations to remote runtimes such as OpenAI-compatible servers or paired devices',
  },
  "privacy.cloud_masking_mode": {
    title: "Cloud privacy masking",
    description:
      "Default for remote runtimes and non-local servers (unless overridden per runtime): mask = hides secrets and personal data; strict = masks everything and blocks images; off = no masking",
  },
  "privacy.cloud_image_policy": {
    title: "Images to cloud models",
    description:
      "Default for image attachments sent to remote or non-local runtimes: ask = ask confirmation once; strip = remove images; allow = always send; block = block request",
  },
  "server.lan": { title: "LAN access (requires pairing)" },
  "server.port": { title: "API port" },
  "models.dir": { title: "Models folder" },
  "workspace.root": { title: "Agents working folder" },
  "telemetry.otlp": { title: "OTLP endpoint (empty = disabled)" },
  "update.channel": {
    title: "Update channel",
    description:
      "auto follows the installed version (a beta stays on betas); stable = production; beta and alpha also receive more stable versions",
  },
  "update.auto_check": {
    title: "Check for updates automatically",
    description: "At startup and every 6 hours, from the public GitHub repository releases",
  },
  "update.auto_download": {
    title: "Download updates automatically",
    description:
      "The installer is downloaded and verified (SHA-256) in advance; installation starts only when you confirm",
  },
  "memory.enabled": {
    title: "Memory: the assistant remembers what you teach it",
    description:
      "Things you ask it to remember stay on your device and are recalled in future conversations. When off, the assistant neither uses nor saves memories",
  },
  "runtimes.idle_ttl_minutes": {
    title: "Idle model unload timeout (minutes)",
    description:
      "Minutes of inactivity before unloading local models managed by AIW from RAM and VRAM. 0 = disabled (keep models loaded until manually ejected)",
  },
  "learning.reflect": {
    title: "Agent reflection",
    description:
      "When the agent proposes a lesson for approval: off = never; on_feedback = after a thumbs down; on_failure = also after a failed or budget-stopped run",
  },
  "learning.profile": {
    title: "Profile for reflection and prompt optimization",
    description: "Inference profile that writes lessons and prompt variants; empty = the agent's own profile",
  },
  "proactive.level": {
    title: "Proactive assistant",
    description:
      "Off for now: turn it on once you've tried it. With 'Propose', the assistant checks periodically for updates and leaves ready ideas in Proposals; it never acts on its own, and each proposal runs only if you approve it. With 'Propose and read', it can also consult the web, read-only. An emergency button stops it immediately",
  },
  "proactive.interval_minutes": {
    title: "Check every (minutes)",
    description: "How often the assistant checks what's new while the app is open",
  },
  "proactive.briefing_time": {
    title: "Morning briefing at",
    description:
      "Time of day (HH:MM) to prepare the summary: reminders, open proposals, yesterday, and watched folders",
  },
  "proactive.quiet_hours": {
    title: "Quiet hours",
    description:
      "Window (HH:MM-HH:MM, including across midnight, e.g. 22:00-07:00) during which it does not check or notify you. Empty = no window",
  },
  "proactive.daily_budget_minutes": {
    title: "Daily time limit (minutes)",
    description: "How much compute time per day the proactive assistant can use. Once used up, it waits until tomorrow",
  },
  "proactive.only_on_power": {
    title: "Only when plugged into power",
    description: "Where the system reports battery state; where it does not, this setting has no effect",
  },
  "proactive.agent": { title: "Assistant preparing proposals" },
  "proactive.watch_folders": {
    title: "Watched folders",
    description: "New files in these folders are included in items to review",
  },
  "connectors.calendar.enabled": {
    title: "Calendar: assistant can read your events",
    description: "Read-only: reads the .ics files and calendars you choose, and data stays on the device",
  },
  "connectors.calendar.sources": {
    title: "Calendars to read",
    description: ".ics files, folders with .ics files, or subscription URLs (https:// or webcal://)",
  },
  "connectors.mail.enabled": {
    title: "Mail: assistant can read mail saved on this computer",
    description:
      "Read-only: never sends, deletes, or marks anything; only reads what you choose, and data stays on the device",
  },
  "connectors.mail.sources": {
    title: "Mail to read",
    description: "Maildir folders, .mbox or .eml files",
  },
  "search.provider": {
    title: "Web search engine",
    description:
      "With 'Automatic', uses SearXNG if you set a URL, otherwise Brave if you entered a key, otherwise DuckDuckGo. The search query is sent to the chosen engine. 'Off' removes the search tool from agents",
  },
  "search.searxng_url": {
    title: "SearXNG URL",
    description:
      "SearXNG instance, including on this computer or home network (for example http://localhost:8080). Must allow json format",
  },
  "search.brave_api_key": {
    title: "Brave Search API key",
    description: "Brave Search API key; stays on this device and is never shown in full",
  },
  "voice.language": {
    title: "Voice language",
    description: "ISO 639-1 code (it, en…) or auto to detect it",
  },
  "voice.stt_runtime": {
    title: "Transcription engine",
    description: "auto: whisper.cpp, then a local transcribing server, then a paired device",
  },
  "voice.stt_model": {
    title: "Whisper model",
    description: "Empty = largest installed model that fits in memory",
  },
  "voice.tts_voice": {
    title: "System voice to read replies",
    description: "Name of a local system voice; empty = first voice for the language",
  },
  "voice.tts.engine": {
    title: "Voice engine",
    description:
      "auto: Piper if installed with a voice in the reply's language, then an OpenAI-compatible server if configured, otherwise system voices. 'System' always uses OS voices",
  },
  "voice.tts.voice": {
    title: "Neural voice per language",
    description:
      "For each language (it, en…), the Piper or server voice; languages without a chosen voice use the first available",
  },
  "voice.tts.speed": {
    title: "Voice speed",
    description: "1 = normal, 0.5 = half, 2 = double (neural voices only)",
  },
  "voice.tts.server_url": {
    title: "Voice server (OpenAI-compatible)",
    description:
      "For example Kokoro-FastAPI on http://localhost:8880 or LocalAI: AIW calls /v1/audio/speech. Text to read is sent to that server",
  },
  "voice.tts.server_model": {
    title: "Voice server model",
    description: "Model name to request from the server (kokoro, tts-1…)",
  },
};

const RUNTIME_FIELDS_EN: Record<string, FieldText> = {
  ctx_size: { title: "Context window" },
  gpu_layers: { title: "GPU layers", description: "999 = all on GPU" },
  threads: { title: "CPU threads", description: "0 = automatic" },
  flash_attn: { title: "Flash attention" },
  cache_type: { title: "KV cache quantization" },
  parallel: { title: "Parallel slots" },
  extra_args: { title: "Extra arguments" },
  base_url: { title: "Endpoint" },
  api_key: { title: "API key (optional)" },
  timeout_s: { title: "Timeout (s)" },
  model: { title: "HF model" },
  gpu_memory_utilization: { title: "GPU memory usage" },
  max_model_len: { title: "Max model len" },
  tensor_parallel_size: { title: "Tensor parallel" },
  quantization: { title: "Quantization" },
  temperature: { title: "Temperature" },
  guided_generation: { title: "Structured output (guided generation)" },
};

const RUNTIME_META_EN: Record<string, { name?: string; vendor?: string; description?: string; install_hint?: string }> =
  {
    "llama-server": { description: "OpenAI-compatible llama.cpp server, supervised by the app." },
    "llama-embedded": { description: "llama.cpp linked in-process via FFI: no external process. Default on mobile." },
    ollama: { description: "Detected on this PC. Model management via `ollama pull`." },
    "whisper-server": { description: "Local speech transcription (whisper-server) for voice mode." },
    piper: {
      description:
        "Local neural voice (TTS) to read replies: AIW starts the executable for each sentence using an .onnx voice downloaded from Models.",
      install_hint: "Download the Piper release from https://github.com/rhasspy/piper/releases",
    },
    lmstudio: { description: "Local LM Studio server (`lms server start`)." },
    vllm: { description: "High-throughput serving (PagedAttention). On Windows via WSL2." },
    sglang: { description: "Runtime with RadixAttention, great for multi-turn agents." },
    trtllm: { description: "`trtllm-serve` with engines compiled for NVIDIA GPUs." },
    "foundry-local": { description: "Windows LLM runtime: automatically picks CPU, GPU, or NPU." },
    "windows-ml": { description: "System ONNX Runtime with downloaded execution providers for NPU and GPU." },
    lemonade: { description: "Ryzen AI NPU + iGPU. No AMD NPU detected on this PC." },
    "mlx-lm": { description: "Apple Silicon only. Available on the paired Mac." },
    "apple-fm": { description: "On-device system model (iOS/macOS 26+), with guided generation and tools." },
    "gemini-nano": { description: "Prompt API on AICore. Foreground app only." },
    "litert-lm": { description: "On-device Gemma 3n/4 with MTP and function calling." },
    "remote-macbook": { vendor: "Paired device", description: "Runtime shared from another AIW device on LAN." },
    "remote-openai": {
      name: "OpenAI-compatible endpoint",
      vendor: "Custom",
      description: "Any OpenAI-compatible server on LAN or cloud (vLLM, LocalAI, KoboldCpp…).",
    },
  };

function localizeProperties(
  props: Record<string, FieldSchema>,
  table: Record<string, FieldText>,
): Record<string, FieldSchema> {
  const out: Record<string, FieldSchema> = {};
  for (const [k, field] of Object.entries(props)) {
    const tr = table[k];
    out[k] = tr
      ? {
          ...field,
          ...(tr.title ? { title: tr.title } : {}),
          ...(tr.description ? { description: tr.description } : {}),
        }
      : field;
  }
  return out;
}

export function localizeMockConfigSchema(schema: SettingsSchema): SettingsSchema {
  if (getLocale() !== "en") return schema;
  return { ...schema, properties: localizeProperties(schema.properties, CONFIG_EN) };
}

export function localizeMockRuntime(r: RuntimeInfo): RuntimeInfo {
  const copy = structuredClone(r);
  if (getLocale() !== "en") return copy;
  const meta = RUNTIME_META_EN[copy.id];
  if (meta) {
    if (meta.name) copy.name = meta.name;
    if (meta.vendor) copy.vendor = meta.vendor;
    if (meta.description) copy.description = meta.description;
    if (meta.install_hint) copy.install_hint = meta.install_hint;
  }
  if (copy.settings_schema) {
    copy.settings_schema = {
      ...copy.settings_schema,
      properties: localizeProperties(copy.settings_schema.properties, RUNTIME_FIELDS_EN),
    };
  }
  return copy;
}
