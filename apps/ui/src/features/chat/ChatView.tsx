import { useQueryClient } from "@tanstack/react-query";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { chatSessionPath, Link, navigate, useParams, useQueryParams } from "../../app/router";
import { openMenu } from "../../app/shell/openMenu";
import { useUiMode } from "../../app/useUiMode";
import { useApi } from "../../shared/api/context";
import type {
  AgentProfile,
  BranchSessionInput,
  KbCollection,
  SavedPrompt,
  Session,
  SessionPatchInput,
  TeamDef,
} from "../../shared/api/types";
import { newSessionAgentId } from "../../shared/lib/agents";
import { errorMessage } from "../../shared/lib/errors";
import { useLiveAnnouncement } from "../../shared/lib/liveStatus";
import { profileRoleLabel } from "../../shared/lib/modelRole";
import { lastChatSession, rememberChatSession } from "../../shared/lib/navMemory";
import { chatRoutingCeiling, effectiveRoutingMode, isCloudModelsBlocked } from "../../shared/lib/routing";
import { forgetSessionRuns } from "../../shared/lib/runIndex";
import { resolveSelectedAgent, useSelectedAgent } from "../../shared/lib/selectedAgent";
import { canReason } from "../../shared/lib/thinking";
import { toast } from "../../shared/lib/toast";
import { useDismissFocus } from "../../shared/lib/useDismissFocus";
import { useMediaQuery } from "../../shared/lib/useMediaQuery";
import { useUnsavedGuard } from "../../shared/lib/useUnsavedGuard";
import { qk } from "../../shared/query/keys";
import { useSystem } from "../../shared/query/system";
import {
  Button,
  Dialog,
  Drawer,
  Icon,
  IconButton,
  LiveStatus,
  ModalShell,
  Sheet,
  SkeletonLines,
} from "../../shared/ui";
import { useAgents, useProfiles } from "../agents/api";
import { canRequestSecret } from "../ask/model";
import { useBrowserState } from "../browser/api";
import { BrowserUiContext } from "../browser/context";
import { shortStatus, showsBrowser } from "../browser/model";
import { useKbCollections } from "../documents/api";
import { onOpenDocumentsDrawer } from "../documents/openDocumentsDrawer";
import { ProactiveDrawer } from "../inbox/components/ProactiveDrawer";
import { onOpenProactiveDrawer } from "../inbox/openProactiveDrawer";
import { useLessons } from "../learning/api";
import { RememberCard } from "../learning/components/RememberCard";
import { memoryPendingFor, pendingFor } from "../learning/model/lessons";
import { useMcpPrompts } from "../mcp/api";
import { McpPromptPicker } from "../mcp/McpPromptPicker";
import { useModels, useRecommend } from "../models/api";
import { autoProfileFromAdvice, autoSummary, isAutoProfile } from "../models/model/adviser";
import { useRuntimeAction, useRuntimes } from "../runtimes/api";
import { useConfig } from "../settings/api";
import {
  cloudMaskingMode,
  cloudPrivacySummary,
  isExternalRuntime,
  isLocalOnly,
  isMaskingActiveForRuntime,
} from "../settings/model/privacy";
import { useTeams } from "../teams/api";
import { teamAsAgent, teamIdOf } from "../teams/model/teams";
import {
  useArchiveSession,
  useBranchSession,
  useCreateSession,
  useDismissTopicSuggestion,
  usePatchSession,
  usePinSession,
  useSavedPrompts,
  useSaveSession,
  useSession,
  useSessionSearch,
  useSessions,
  useSetSessionMode,
  useSetSessionProfile,
  useSetSessionRoutingMode,
} from "./api";
import { type ChatActions, ChatActionsContext } from "./ChatActions";
import { ChatEmpty } from "./components/ChatEmpty";
import { BROWSER_BUTTON_ID, ChatHeader } from "./components/ChatHeader";
import { CitationDrawer } from "./components/CitationDrawer";
import { Composer, PROMPTS_BUTTON_ID } from "./components/Composer";
import { ConversationLog, type ConversationLogHandle } from "./components/ConversationLog";
import { ConversationOptions } from "./components/ConversationOptions";
import { DownloadsStrip } from "./components/DownloadsStrip";
import { DraftsStrip } from "./components/DraftsStrip";
import { InspectorBody } from "./components/Inspector";
import { ProactiveStrip } from "./components/ProactiveStrip";
import { PromptLibraryDrawer } from "./components/PromptLibraryDrawer";
import { type PendingPromptFill, PromptVariablesDialog, savedPromptFill } from "./components/PromptVariablesDialog";
import { SecretWarning } from "./components/SecretWarning";
import { type NewSessionInput, SessionList } from "./components/SessionList";
import { NoSessionState, SimpleEmpty } from "./components/SimpleEmpty";
import type { SlashPromptItem } from "./components/SlashCommandPopover";
import { StreamStatusBanner } from "./components/StreamStatusBanner";
import { onComposerSeed, takeComposerSeed } from "./model/composerSeed";
import { appendDraft, getAside, getDraft, giveBack, setAside, setDraft, showComposer, withTyped } from "./model/drafts";
import { forgetSessionImages } from "./model/imageCache";
import type { KbCitation } from "./model/items";
import { findLocalModel, memoryFitNotice } from "./model/memoryFit";
import { toUploads } from "./model/pending";
import { extractPromptVariables, replaceSlashToken, type SlashTrigger } from "./model/prompts";
import { describeRunError, lastRunNotice } from "./model/runNotice";
import { resolveSecretWarningState } from "./model/secretWarning";
import { resolveOpenSession } from "./model/sessions";
import { forgetThinkingChoice, setThinkingChoice } from "./model/thinkingChoice";
import { forgetWebSearchChoice, getWebSearchChoice, setWebSearchChoice } from "./model/webSearchChoice";
import {
  consumePendingTemporaryChat,
  hasTemporaryChatParam,
  markEphemeralSession,
  onOpenTemporaryChat,
  unmarkEphemeralSession,
} from "./openTemporaryChat";
import { holdStart, useStartHeld } from "./runWrites";
import { useAttachments } from "./useAttachments";
import { useConversation } from "./useConversation";
import { useFeedback } from "./useFeedback";
import { COMPACT_SESSIONS_QUERY, useInspectorMode, useInspectorOpen } from "./useLayout";
import { useThinking } from "./useThinking";
import { useVoice } from "./useVoice";
import { useWebSearch } from "./useWebSearch";
import "./chat.css";

import { t, t as tr } from "../../shared/i18n";

const chatPath = (id: string, messageId?: string | null) => chatSessionPath(id, messageId);
/** A start that was waiting for the approval mode to be saved, and the save failed. */
const startFailed = (e: unknown) => toast(tr("chat.impossibile_avviare_il_run", { error: errorMessage(e) }), "crit");
const EMPTY_AGENTS: AgentProfile[] = [];
const EMPTY_TEAMS: TeamDef[] = [];
// The lessons panel is only opened from the note about a proposed lesson, in the simple interface.
const LessonsPanel = lazy(() =>
  import("../learning/components/LessonsPanel").then((m) => ({ default: m.LessonsPanel })),
);
// The live view of the controlled browser (image, keyboard, controls) is only loaded when the panel is opened, or a request for help shows its card.
const BrowserPanel = lazy(() => import("../browser/BrowserPanel").then((m) => ({ default: m.BrowserPanel })));
// The inline Documents drawer is only loaded when opened in Simple mode.
const DocumentsDrawer = lazy(() =>
  import("../documents/components/DocumentsDrawer").then((m) => ({ default: m.DocumentsDrawer })),
);

/**
 * Workspace: sessions on the left, the conversation in the middle, the run panel on the right.
 * In the simple interface this is the whole app: new sessions are with the Assistente (no agent to choose),
 * the details of the setup are fewer, the first-run panel and the downloads live here, and nothing leads to a hidden section.
 */
export function ChatView() {
  const [uiMode] = useUiMode();
  const simple = uiMode === "simple";
  const developer = uiMode === "developer";
  const [searchQuery, setSearchQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [showArchived, setShowArchived] = useState(false);
  const [lazySending, setLazySending] = useState(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  const [temporaryDraft, setTemporaryDraft] = useState(
    () => hasTemporaryChatParam(location.search, location.hash) || consumePendingTemporaryChat(),
  );
  const [temporaryAgentId, setTemporaryAgentId] = useState<string | null>(null);
  useEffect(() => {
    const trimmed = searchQuery.trim();
    if (!trimmed) {
      setDebouncedQuery("");
      return;
    }
    const timer = setTimeout(() => setDebouncedQuery(trimmed), 180);
    return () => clearTimeout(timer);
  }, [searchQuery]);
  const sessionsQuery = useMemo(
    () =>
      debouncedQuery || showArchived
        ? { ...(debouncedQuery ? { q: debouncedQuery } : {}), ...(showArchived ? { include_archived: true } : {}) }
        : undefined,
    [debouncedQuery, showArchived],
  );
  const sessions = useSessions(sessionsQuery);
  const sidebarSearch = useSessionSearch(searchQuery, {
    limit: 50,
    includeArchived: showArchived,
    debounceMs: 180,
    enabled: searchQuery.trim().length > 0,
  });
  const searchHitsMap = useMemo(() => {
    if (!searchQuery.trim() || sidebarSearch.hits.length === 0) return undefined;
    const map = new Map<string, (typeof sidebarSearch.hits)[number]>();
    for (const hit of sidebarSearch.hits) map.set(hit.session_id, hit);
    return map;
  }, [searchQuery, sidebarSearch.hits]);
  const agents = useAgents();
  const profiles = useProfiles();
  const runtimes = useRuntimes();
  const runtimeAction = useRuntimeAction();
  const runtimeActionMutate = runtimeAction.mutate;
  const ejectPending = runtimeAction.isPending;
  const config = useConfig();
  const createSession = useCreateSession();
  const saveSession = useSaveSession();
  const setSessionProfile = useSetSessionProfile();
  const setSessionMode = useSetSessionMode();
  const setSessionRoutingMode = useSetSessionRoutingMode();
  const patchSession = usePatchSession();
  const pinSession = usePinSession();
  const archiveSession = useArchiveSession();
  const branchSession = useBranchSession();
  const dismissTopicSuggestion = useDismissTopicSuggestion();
  // Mobile and Mac App Store: bring back the agent's native browser after the user closes it.
  const api = useApi();
  const system = useSystem();
  const showBrowserButton =
    !!api.openBrowser &&
    (system.data?.device.os === "ios" ||
      system.data?.device.os === "android" ||
      (system.data?.device.os === "macos" && system.data.sandboxed));
  const openBrowserHandler = useCallback(() => {
    void api
      .openBrowser?.()
      .catch((e: unknown) => toast(e instanceof Error ? e.message : tr("chat.non_riesco_ad_aprire_il"), "crit"));
  }, [api]);
  const browserButton = showBrowserButton ? openBrowserHandler : undefined;

  // The open session lives in the URL (#/chat/:sessionId): back/forward, links and view switches keep it.
  const urlId = useParams().sessionId ?? null;
  const targetMessageId = useQueryParams().message || null;
  const qc = useQueryClient();
  const list = sessions.data;
  const inSessionList = !!(
    urlId &&
    (list?.some((s) => s.id === urlId) || qc.getQueryData<Session[]>(qk.sessions.list())?.some((s) => s.id === urlId))
  );
  // Temporary sessions are intentionally excluded from GET /api/sessions, so fetch them directly by ID.
  const sessionDetail = useSession(urlId && !inSessionList ? urlId : null);
  const lastActiveRef = useRef<Session | null>(null);
  const resolvedActive =
    resolveOpenSession(urlId, list, qc.getQueryData<Session[]>(qk.sessions.list()), lastActiveRef.current) ??
    (sessionDetail.data && sessionDetail.data.id === urlId ? sessionDetail.data : null);
  const active = temporaryDraft && !urlId ? null : resolvedActive;
  if (active) {
    lastActiveRef.current = active;
    if (active.ephemeral) markEphemeralSession(active.id);
  } else if (!urlId) {
    lastActiveRef.current = null;
  }
  const openId = active?.id ?? null;
  const hasTopicSuggestion = Boolean(openId && active?.topic_suggestion);
  const { regionRef: topicBarRef, markDismissed: markTopicDismissed } = useDismissFocus<HTMLDivElement>({
    active: hasTopicSuggestion,
    onFallback: () => document.getElementById("composer")?.focus({ preventScroll: true }),
  });
  const isTemporary = temporaryDraft || !!active?.ephemeral;
  const draftKey = openId ?? (temporaryDraft ? "__temp__" : "__new__");
  const noSessions =
    !temporaryDraft && !debouncedQuery && !searchQuery.trim() && !!list && list.length === 0 && !openId;
  const defaultAgent = newSessionAgentId(agents.data ?? [], config.data?.effective["agent.default"], uiMode);
  // In Simple mode we do not fetch developer-only teams unless an existing team session is opened.
  const teams = useTeams(developer || !!teamIdOf(active?.agent_id ?? (temporaryDraft ? (temporaryAgentId ?? "") : "")));
  const [storedAgent, setStoredAgent] = useSelectedAgent();
  const selectedAgent = resolveSelectedAgent(
    storedAgent,
    agents.data ?? EMPTY_AGENTS,
    developer ? (teams.data ?? EMPTY_TEAMS) : EMPTY_TEAMS,
    config.data?.effective["agent.default"],
    uiMode,
  );
  const selectedAgentObj = useMemo(
    () => (agents.data ?? EMPTY_AGENTS).find((a) => a.id === selectedAgent) ?? null,
    [agents.data, selectedAgent],
  );
  const selectAgent = useCallback(
    (id: string) => {
      setStoredAgent(id);
      // An unsent temporary draft follows the assistant picked in the list.
      if (temporaryDraft) setTemporaryAgentId(id);
    },
    [setStoredAgent, temporaryDraft],
  );
  // A team session (`team:<id>`) shows the profile the engine runs it with, under the team's name.
  const effectiveAgentId = active?.agent_id ?? (temporaryDraft ? temporaryAgentId || selectedAgent : undefined);
  const sessionTeamId = effectiveAgentId ? teamIdOf(effectiveAgentId) : null;
  const sessionTeam = sessionTeamId ? teams.data?.find((t) => t.id === sessionTeamId) : undefined;
  const agent = useMemo(
    () =>
      sessionTeamId
        ? sessionTeam
          ? teamAsAgent(sessionTeam, agents.data ?? EMPTY_AGENTS)
          : null
        : (agents.data?.find((a) => a.id === effectiveAgentId) ?? null),
    [sessionTeamId, sessionTeam, agents.data, effectiveAgentId],
  );
  // The model chosen for this conversation (from its options) wins over the agent's own.
  const profileId = active?.profile ?? agent?.inference_profile;
  // An `auto:*` profile is not stored: show what the adviser resolves it to.
  const recommend = useRecommend(isAutoProfile(profileId) && !profiles.data?.some((p) => p.id === profileId));
  const profile = useMemo(
    () =>
      profiles.data?.find((p) => p.id === profileId) ??
      (profileId ? autoProfileFromAdvice(profileId, recommend.data) : null),
    [profiles.data, profileId, recommend.data],
  );
  // No session in the URL (or a stale one): open the last used one, else the most recent.
  // Never auto-redirect away from a temporary chat draft or an open ephemeral session.
  useEffect(() => {
    if (temporaryDraft || active?.ephemeral) return;
    if (urlId && sessionDetail.isPending) return;
    if (!list || list.length === 0) return;
    if (debouncedQuery || searchQuery.trim()) return;
    if (urlId && list.some((s) => s.id === urlId)) return;
    const target = list.find((s) => s.id === lastChatSession()) ?? list[0];
    navigate(chatPath(target.id), { replace: true });
  }, [list, urlId, debouncedQuery, searchQuery, temporaryDraft, active?.ephemeral, sessionDetail.isPending]);
  useEffect(() => {
    if (openId && !active?.ephemeral) rememberChatSession(openId);
  }, [openId, active?.ephemeral]);

  // The open session was deleted from another client (404): forget it, go back to the list and say so.
  const gone = useCallback(
    (id: string) => {
      forgetSessionImages(id);
      forgetSessionRuns(id);
      setDraft(id, "");
      forgetThinkingChoice(id);
      forgetWebSearchChoice(id);
      if (lastChatSession() === id) rememberChatSession(null);
      // Out of the list at once, so the redirect below never picks it again.
      qc.setQueryData<Session[]>(qk.sessions.list(), (l) => l?.filter((x) => x.id !== id));
      void qc.invalidateQueries({ queryKey: qk.sessions.all() });
      toast(tr("chat.questa_sessione_non_esiste_piu"));
      navigate("/chat", { replace: true });
    },
    [qc],
  );
  // "Ragionamento": offered only when the model of the session's profile can reason; the choice goes with every run.
  const models = useModels();
  const profileModel = findLocalModel(models.data, profile?.model);
  const reasons = canReason(profileModel);
  const [thinking, setThinking] = useThinking(openId, profile?.params.thinking);
  const [webSearch, setWebSearch] = useWebSearch(openId);
  const searchProviderOff = config.data?.effective["search.provider"] === "off";
  const cloudBlocked = isCloudModelsBlocked(config.data);
  const strictPrivacy = cloudMaskingMode(config.data?.effective) === "strict";
  const workspaceRoutingDefault = effectiveRoutingMode(config.data);
  const routingCeiling = chatRoutingCeiling(config.data);
  const effectiveChatRouting = effectiveRoutingMode(config.data, active?.routing_mode);
  const routingOverridden = active?.routing_mode !== undefined;
  const webSearchLockReason: "provider_off" | "strict_privacy" | "local_only" | undefined = searchProviderOff
    ? "provider_off"
    : strictPrivacy
      ? "strict_privacy"
      : cloudBlocked || effectiveChatRouting === "local_only"
        ? "local_only"
        : undefined;
  const webSearchLocked = webSearchLockReason !== undefined;
  const activeWebSearch = webSearchLocked || webSearch === "auto" ? undefined : webSearch;
  const conv = useConversation(openId, {
    onGone: gone,
    thinking: reasons ? thinking : undefined,
    webSearch: activeWebSearch,
  });
  const feedback = useFeedback(openId, conv.items, conv.running);
  // After a thumbs down the agent may have proposed a lesson: point to it (never in temporary mode).
  const pendingLessons = useLessons("pending").data;
  // A memory lesson is a small card in the conversation; a skill lesson still points to the Panoramica.
  const memoryToConfirm = isTemporary ? undefined : memoryPendingFor(pendingLessons, openId);
  const lessonToReview = isTemporary || memoryToConfirm ? undefined : pendingFor(pendingLessons, openId);
  // Personal saved prompts (available in both Simple and Developer modes) + MCP prompts (Developer mode).
  const savedPrompts = useSavedPrompts();
  const mcpPrompts = useMcpPrompts(developer);
  const [promptPicker, setPromptPicker] = useState(false);
  const [promptsOpen, setPromptsOpen] = useState(false);
  const [pendingPromptFill, setPendingPromptFill] = useState<{
    target: PendingPromptFill;
    replaceRange?: SlashTrigger;
  } | null>(null);
  const [focusTick, setFocusTick] = useState(0);
  const [showLessons, setShowLessons] = useState(false);
  const [showProactive, setShowProactive] = useState(false);
  const [showDocuments, setShowDocuments] = useState(false);
  const [selectedCollectionIds, setSelectedCollectionIds] = useState<string[]>([]);
  const [knowledgePickerOpen, setKnowledgePickerOpen] = useState(false);
  const [attachingUrl, setAttachingUrl] = useState(false);
  const [activeCitation, setActiveCitation] = useState<KbCitation | null>(null);
  const kbCollections = useKbCollections();
  const collections = useMemo(() => kbCollections.data ?? [], [kbCollections.data]);
  // Intersect with the active agent's allow-list (`knowledge: []` means all collections).
  const availableCollections = useMemo(() => {
    const allowed = agent?.knowledge;
    if (!allowed || allowed.length === 0) return collections;
    return collections.filter((c) => allowed.includes(c.id));
  }, [collections, agent?.knowledge]);
  const selectedCollections = useMemo(
    () =>
      selectedCollectionIds
        .map((id) => availableCollections.find((c) => c.id === id))
        .filter((c): c is KbCollection => !!c),
    [selectedCollectionIds, availableCollections],
  );
  const hasDocuments = useMemo(() => collections.some((c) => c.documents > 0), [collections]);
  const [seedTick, setSeedTick] = useState(0);
  const [showSessions, setShowSessions] = useState(false);
  const [showOptions, setShowOptions] = useState(false);
  const [optionsSection, setOptionsSection] = useState<"technical" | undefined>(undefined);
  const [focusModelTick, setFocusModelTick] = useState(0);
  const [compareProfileIds, setCompareProfileIds] = useState<string[]>([]);
  const compactSessions = useMediaQuery(COMPACT_SESSIONS_QUERY);
  const mode = useInspectorMode();
  const panel = useInspectorOpen(mode);
  const log = useRef<ConversationLogHandle>(null);

  // The controlled browser: the «Browser» button shows while one runs (or the agent asks for help), the panel is opened from it. A 403 (a paired
  // device) or a 404 (an older backend) hide it all, quietly. Whether the panel is open is not remembered: it shows a page.
  const browserState = useBrowserState();
  const browser = showsBrowser(browserState.data) ? browserState.data : null;
  const [browserOpen, setBrowserOpen] = useState(false);
  const browserShown = browserOpen && !!browserState.data;
  const closeBrowser = useCallback(() => {
    setBrowserOpen(false);
    // The panel took the focus with it: back to the button (a dialog does that by itself), or to the message box when the button is gone
    // (the browser closed while the panel was open).
    requestAnimationFrame(() => {
      const active = document.activeElement;
      if (!active || active === document.body)
        (document.getElementById(BROWSER_BUTTON_ID) ?? document.getElementById("composer"))?.focus({
          preventScroll: true,
        });
    });
  }, []);
  useEffect(() => setBrowserOpen(false), [mode]);
  const toggleBrowser = useCallback(() => {
    if (browserShown) return closeBrowser();
    if (mode !== "inline") panel.close();
    setPromptsOpen(false);
    setBrowserOpen(true);
  }, [browserShown, closeBrowser, mode, panel]);
  const browserUi = useMemo(() => ({ panelOpen: browserShown, openPanel: () => setBrowserOpen(true) }), [browserShown]);
  // One side panel at a time: the browser or prompt library takes the place of the run panel while open, and the run panel's button brings it back.
  const inspectorVisible =
    !simple && panel.open && !(browserShown && mode === "inline") && !(promptsOpen && mode === "inline");
  const toggleInspector = useCallback(() => {
    if (browserShown) {
      setBrowserOpen(false);
      panel.show();
    } else if (promptsOpen && mode === "inline") {
      setPromptsOpen(false);
      panel.show();
    } else panel.toggle();
  }, [browserShown, promptsOpen, mode, panel]);
  const closePrompts = useCallback(() => {
    setPromptsOpen(false);
    // Restore focus to the Prompts toggle button (or composer fallback) when the inline panel unmounts.
    requestAnimationFrame(() => {
      const active = document.activeElement;
      if (!active || active === document.body) {
        (document.getElementById(PROMPTS_BUTTON_ID) ?? document.getElementById("composer"))?.focus({
          preventScroll: true,
        });
      }
    });
  }, []);
  const togglePrompts = useCallback(() => {
    setPromptsOpen((was) => {
      const next = !was;
      if (next && browserShown) setBrowserOpen(false);
      return next;
    });
  }, [browserShown]);

  const pinnedPrompts = useMemo(() => (savedPrompts.data ?? []).filter((p) => p.pinned), [savedPrompts.data]);

  const slashPrompts = useMemo<SlashPromptItem[]>(() => {
    const builtin: SlashPromptItem[] = [
      {
        kind: "builtin",
        key: "builtin:temporary",
        slug: "temporary",
        title: t("chat.prompts_builtin_temporary_title"),
        description: t("chat.prompts_builtin_temporary_desc"),
        varCount: 0,
        command: "temporary",
      },
    ];
    const personal: SlashPromptItem[] = (savedPrompts.data ?? []).map((p) => ({
      kind: "saved",
      key: `saved:${p.id}`,
      slug: p.slug,
      title: p.title,
      description: p.description,
      varCount: extractPromptVariables(p.body).length,
      prompt: p,
    }));
    if (!developer || !mcpPrompts.data?.length) return [...builtin, ...personal];
    const mcpItems: SlashPromptItem[] = mcpPrompts.data.map((m) => ({
      kind: "mcp",
      key: `mcp:${m.server_id}:${m.name}`,
      slug: m.name,
      title: m.description || `${m.server} · ${m.name}`,
      description: m.description,
      varCount: m.arguments.length,
      mcp: m,
    }));
    return [...builtin, ...personal, ...mcpItems];
  }, [savedPrompts.data, developer, mcpPrompts.data]);

  const insertPromptText = useCallback(
    (text: string, replaceRange?: SlashTrigger) => {
      if (replaceRange) {
        const { nextValue, nextCursor } = replaceSlashToken(getDraft(draftKey), replaceRange, text);
        setDraft(draftKey, nextValue);
        requestAnimationFrame(() => {
          const el = document.getElementById("composer") as HTMLTextAreaElement | null;
          if (el) {
            el.focus({ preventScroll: true });
            el.setSelectionRange(nextCursor, nextCursor);
          }
        });
      } else {
        appendDraft(draftKey, text, "\n\n");
        setFocusTick((n) => n + 1);
        requestAnimationFrame(() => {
          document.getElementById("composer")?.focus({ preventScroll: true });
        });
      }
    },
    [draftKey],
  );

  const pickSavedPrompt = useCallback(
    (prompt: SavedPrompt, replaceRange?: SlashTrigger) => {
      const fill = savedPromptFill(prompt);
      if (fill) {
        setPendingPromptFill({ target: fill, replaceRange });
        return;
      }
      insertPromptText(prompt.body, replaceRange);
    },
    [insertPromptText],
  );

  const openModelControls = useCallback(() => {
    if (browserShown) setBrowserOpen(false);
    panel.show();
    setFocusModelTick((n) => n + 1);
  }, [browserShown, panel]);
  const { mutateAsync: mutateSessionPatch } = patchSession;
  const handlePatchSession = useCallback(
    (patch: SessionPatchInput) => {
      if (!openId) return;
      return mutateSessionPatch({ id: openId, patch });
    },
    [openId, mutateSessionPatch],
  );

  // Say in a polite live region when a reply starts and ends; the log itself stays silent while it streams.
  const [announce, setAnnounce] = useState("");
  const wasRunning = useRef(false);
  const convItemsRef = useRef(conv.items);
  convItemsRef.current = conv.items;
  // Leaving a conversation is not the end of its run.
  useEffect(() => {
    wasRunning.current = false;
    setAnnounce("");
  }, [openId]);
  useEffect(() => {
    if (conv.running && !wasRunning.current) setAnnounce(t("chat.risposta_in_corso"));
    if (!conv.running && wasRunning.current) {
      const last = convItemsRef.current[convItemsRef.current.length - 1];
      setAnnounce(last?.kind === "error" ? describeRunError(last.code).title : t("chat.risposta_completata"));
    }
    wasRunning.current = conv.running;
  }, [conv.running]);

  const bannerLive = useLiveAnnouncement();
  const tempBannerText = isTemporary ? tr("chat.chat_temporanea_avviso") : "";
  const lessonBannerText = lessonToReview
    ? `${tr("chat.ho_proposto_una_lezione_da")} ${tr("chat.non_viene_scritta_finche_non", { title: lessonToReview.title })}`
    : "";
  const topicBannerText =
    openId && active?.topic_suggestion
      ? `${tr("chat.cambio_argomento_rilevato")}${active.topic_suggestion.topic ? ` · ${active.topic_suggestion.topic}` : ""}`
      : "";
  const prevBannersRef = useRef({
    temp: tempBannerText,
    lesson: lessonBannerText,
    topic: topicBannerText,
  });
  useEffect(() => {
    const prev = prevBannersRef.current;
    const newlyShown = [
      tempBannerText && tempBannerText !== prev.temp ? tempBannerText : "",
      lessonBannerText && lessonBannerText !== prev.lesson ? lessonBannerText : "",
      topicBannerText && topicBannerText !== prev.topic ? topicBannerText : "",
    ].filter(Boolean);
    prevBannersRef.current = { temp: tempBannerText, lesson: lessonBannerText, topic: topicBannerText };
    if (newlyShown.length > 0) {
      bannerLive.announce(newlyShown.join(". "));
    } else if (!tempBannerText && !lessonBannerText && !topicBannerText) {
      bannerLive.clear();
    }
  }, [tempBannerText, lessonBannerText, topicBannerText, bannerLive.announce, bannerLive.clear]);

  const attachments = useAttachments();
  // Files and selected Knowledge Base collections belong to the conversation they were chosen in.
  const { clear: clearAttachments, addWebpage } = attachments;
  useEffect(() => {
    clearAttachments();
    setSelectedCollectionIds([]);
    setKnowledgePickerOpen(false);
    setActiveCitation(null);
    setCompareProfileIds([]);
  }, [openId, clearAttachments]);

  // A message that does not start goes back to the chat it was written in. A chat left while a message waits keeps
  // its files and collections aside; so does one they were given back to, until they are sent or removed.
  const { peek: peekAttachments, restore: restoreAttachments } = attachments;
  const waiting = useRef(new Set<string>());
  const chosen = useRef(selectedCollectionIds);
  chosen.current = selectedCollectionIds;
  useEffect(() => {
    const kept = getAside(draftKey);
    if (kept) {
      restoreAttachments(kept.files);
      chosen.current = kept.collections;
      setSelectedCollectionIds(kept.collections);
    }
    const leave = showComposer(draftKey, (back) => {
      setDraft(draftKey, withTyped(back.text, getDraft(draftKey)));
      restoreAttachments(back.files);
      setSelectedCollectionIds((now) => [...new Set([...back.collections, ...now])]);
    });
    return () => {
      leave();
      if (getAside(draftKey) || waiting.current.has(draftKey))
        setAside(draftKey, { files: peekAttachments(), collections: chosen.current });
    };
  }, [draftKey, peekAttachments, restoreAttachments]);

  const primaryProfileId = profile?.id ?? profileId;
  useEffect(() => {
    if (!primaryProfileId) return;
    setCompareProfileIds((prev) =>
      prev.includes(primaryProfileId) ? prev.filter((id) => id !== primaryProfileId) : prev,
    );
  }, [primaryProfileId]);

  const toggleCompareProfile = useCallback(
    (id: string) => {
      if (id === primaryProfileId) return;
      setCompareProfileIds((prev) => {
        if (prev.includes(id)) return prev.filter((x) => x !== id);
        if (prev.length >= 2) return prev;
        return [...prev, id];
      });
    },
    [primaryProfileId],
  );
  const clearCompare = useCallback(() => setCompareProfileIds([]), []);
  const handleSelectCompareCandidate = useCallback(
    (groupId: string, candidateId: string) => {
      void conv.selectCompareCandidate(groupId, candidateId).then((ok) => {
        if (ok) setCompareProfileIds([]);
      });
    },
    [conv.selectCompareCandidate],
  );
  const handleMergeCompare = useCallback(
    (groupId: string) => {
      void conv.mergeCompareResponses(groupId).then((ok) => {
        if (ok) setCompareProfileIds([]);
      });
    },
    [conv.mergeCompareResponses],
  );

  useEffect(() => {
    setSelectedCollectionIds((prev) => {
      if (prev.length === 0) return prev;
      const valid = prev.filter((id) => availableCollections.some((c) => c.id === id));
      return valid.length === prev.length ? prev : valid;
    });
  }, [availableCollections]);

  // Text asked for from outside (the palette's «Scarica un modello»): into the box of the open conversation, once.
  useEffect(() => onComposerSeed(() => setSeedTick((n) => n + 1)), []);
  useEffect(() => (simple ? onOpenProactiveDrawer(() => setShowProactive(true)) : undefined), [simple]);
  useEffect(() => (simple ? onOpenDocumentsDrawer(() => setShowDocuments(true)) : undefined), [simple]);
  useEffect(() => {
    if (!openId && !noSessions) return;
    const seed = takeComposerSeed();
    if (seed === null) return;
    appendDraft(draftKey, seed, "\n");
    setFocusTick((n) => n + 1);
  }, [openId, noSessions, draftKey, seedTick]);
  // What the notes of the conversation can do (see `NoticeAction`).
  const actions = useMemo<ChatActions>(
    () => ({
      askAssistant: (text) => {
        appendDraft(draftKey, text, "\n");
        setFocusTick((n) => n + 1);
      },
      retryRun: () => {
        log.current?.scrollToBottom();
        void conv.retryRun();
      },
    }),
    [draftKey, conv.retryRun],
  );

  const evictTemporarySession = useCallback(
    (id: string) => {
      if (conv.running) conv.stop();
      forgetSessionImages(id);
      forgetSessionRuns(id);
      setDraft(id, "");
      forgetThinkingChoice(id);
      forgetWebSearchChoice(id);
      unmarkEphemeralSession(id);
      qc.removeQueries({ queryKey: qk.sessions.detail(id) });
      void api.deleteSession(id).catch(() => {});
    },
    [api, conv, qc],
  );

  const hasActiveTempMessages = !!active?.ephemeral && (conv.items.length > 0 || conv.running);
  const navGuard = useUnsavedGuard(hasActiveTempMessages, {
    onDiscard: () => {
      if (openId && active?.ephemeral) evictTemporarySession(openId);
    },
    keep: (from, to) => from === to,
  });
  const { guardAction: guardNavAction, go: goNav, stay: stayNav } = navGuard;

  const stayInTemporary = useCallback(() => {
    setTemporaryDraft(false);
    setTemporaryAgentId(null);
    stayNav();
  }, [stayNav]);

  const enterTemporaryDraft = useCallback(
    (agentId?: string) => {
      const enter = () => {
        setSearchQuery("");
        setDebouncedQuery("");
        setShowSessions(false);
        setTemporaryAgentId(agentId || null);
        setTemporaryDraft(true);
        setFocusTick((n) => n + 1);
        if (urlId) goNav("/chat?temporary-chat=true");
      };
      if (hasActiveTempMessages) {
        guardNavAction(enter);
        return;
      }
      enter();
    },
    [urlId, hasActiveTempMessages, guardNavAction, goNav],
  );

  useEffect(() => onOpenTemporaryChat(() => enterTemporaryDraft()), [enterTemporaryDraft]);

  const selectSlashPrompt = useCallback(
    (item: SlashPromptItem, range: SlashTrigger) => {
      if (item.kind === "builtin") {
        if (item.command === "temporary") {
          const { nextValue } = replaceSlashToken(getDraft(draftKey), range, "");
          setDraft(draftKey, nextValue.trim() ? nextValue : "");
          enterTemporaryDraft();
        }
        return;
      }
      if (item.kind === "saved") {
        pickSavedPrompt(item.prompt, range);
        return;
      }
      if (item.mcp.arguments.length > 0) {
        setPendingPromptFill({ target: { kind: "mcp", mcp: item.mcp }, replaceRange: range });
        return;
      }
      void api
        .mcpPromptGet(item.mcp.server_id, item.mcp.name, {})
        .then((res) => insertPromptText(res.text, range))
        .catch((err) => toast(errorMessage(err)));
    },
    [api, draftKey, enterTemporaryDraft, insertPromptText, pickSavedPrompt],
  );

  const saveTemporary = useCallback(() => {
    if (!openId || !active?.ephemeral || saveSession.isPending) return;
    saveSession.mutate(openId, {
      onSuccess: (saved) => {
        unmarkEphemeralSession(saved.id);
        setTemporaryDraft(false);
        setTemporaryAgentId(null);
        lastActiveRef.current = saved;
        rememberChatSession(saved.id);
        toast(tr("chat.salvata_nella_cronologia"));
      },
      onError: (e) => toast(errorMessage(e), "crit"),
    });
  }, [openId, active?.ephemeral, saveSession]);

  const closeTemporary = useCallback(() => {
    if (openId && active?.ephemeral) {
      if (hasActiveTempMessages) {
        guardNavAction(() => {
          setTemporaryDraft(false);
          setTemporaryAgentId(null);
          goNav("/chat", { replace: true });
        });
        return;
      }
      evictTemporarySession(openId);
      setTemporaryDraft(false);
      setTemporaryAgentId(null);
      toast(tr("chat.chat_temporanea_chiusa"));
      goNav("/chat", { replace: true });
      return;
    }
    setTemporaryDraft(false);
    setTemporaryAgentId(null);
    setDraft(draftKey, "");
    goNav("/chat", { replace: true });
  }, [openId, active?.ephemeral, hasActiveTempMessages, evictTemporarySession, guardNavAction, goNav, draftKey]);

  // Cmd+R regenerates the latest persisted assistant reply when no run is active and focus is not in an editable field.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.key.toLowerCase() !== "r") return;
      if (!openId || isTemporary || conv.running) return;
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)) return;
      let lastAssistantId: string | null = null;
      for (let i = conv.items.length - 1; i >= 0; i--) {
        const it = conv.items[i];
        if (it.kind === "text" && !it.streaming && it.id && !it.id.startsWith("m-")) {
          lastAssistantId = it.id;
          break;
        }
      }
      if (!lastAssistantId) return;
      e.preventDefault();
      log.current?.scrollToBottom();
      void conv.regenerateMessage(lastAssistantId);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [openId, isTemporary, conv.running, conv.items, conv.regenerateMessage]);

  const latestSendRef = useRef({
    draftKey,
    attachments,
    openId,
    selectedAgent,
    lazySending,
    running: conv.running,
    compareRunning: conv.compareRunning,
    hasOpenPrompt: conv.hasOpenPrompt,
    sendConv: conv.send,
    enqueueConv: conv.enqueue,
    sendCompare: conv.sendCompare,
    compareProfileIds,
    primaryProfileId,
    reasons,
    thinking,
    webSearch,
    activeWebSearch,
    api,
    qc,
    selectedCollections,
    temporaryDraft,
    temporaryAgentId,
    enterTemporaryDraft,
    navGuard,
  });
  latestSendRef.current = {
    draftKey,
    attachments,
    openId,
    selectedAgent,
    lazySending,
    running: conv.running,
    compareRunning: conv.compareRunning,
    hasOpenPrompt: conv.hasOpenPrompt,
    sendConv: conv.send,
    enqueueConv: conv.enqueue,
    sendCompare: conv.sendCompare,
    compareProfileIds,
    primaryProfileId,
    reasons,
    thinking,
    webSearch,
    activeWebSearch,
    api,
    qc,
    selectedCollections,
    temporaryDraft,
    temporaryAgentId,
    enterTemporaryDraft,
    navGuard,
  };

  const send = useCallback((submittedText?: string) => {
    const {
      draftKey: curDraftKey,
      attachments: curAttachments,
      openId: curOpenId,
      selectedAgent: curSelectedAgent,
      lazySending: curLazySending,
      running: curRunning,
      compareRunning: curCompareRunning,
      hasOpenPrompt: curHasOpenPrompt,
      sendConv,
      reasons: curReasons,
      thinking: curThinking,
      sendCompare,
      compareProfileIds: curCompareIds,
      primaryProfileId: curPrimaryProfileId,
      webSearch: curWebSearch,
      activeWebSearch: curActiveWebSearch,
      api: curApi,
      qc: curQc,
      selectedCollections: curSelectedCollections,
      temporaryDraft: curTemporaryDraft,
      temporaryAgentId: curTemporaryAgentId,
      enterTemporaryDraft: curEnterTemporaryDraft,
      navGuard: curNavGuard,
    } = latestSendRef.current;
    const curInput = submittedText ?? getDraft(curDraftKey);
    const rawText = curInput.trim();
    const files = curAttachments.files;
    if (!rawText && files.length === 0) return;
    // `/temporary` slash command opens an in-memory temporary chat from any conversation.
    if (rawText.toLowerCase() === "/temporary" && files.length === 0) {
      setDraft(curDraftKey, "");
      curEnterTemporaryDraft();
      return;
    }
    const pickedIds = curSelectedCollections.map((c) => c.id);
    if (!curOpenId) {
      const targetAgentId = curTemporaryDraft ? curTemporaryAgentId || curSelectedAgent : curSelectedAgent;
      if (!targetAgentId || curLazySending) return;
      const createAsTemp = curTemporaryDraft;
      const draftThinking = curReasons ? curThinking : undefined;
      setLazySending(true);
      setDraft(curDraftKey, "");
      curAttachments.clear();
      setSelectedCollectionIds([]);
      setKnowledgePickerOpen(false);
      void (async () => {
        try {
          const uploads = files.length > 0 ? await toUploads(files) : [];
          const s = await curApi.createSession({
            agent_id: targetAgentId,
            isolation: "none",
            ...(createAsTemp ? { temporary: true } : {}),
          });
          if (s.ephemeral) {
            markEphemeralSession(s.id);
            curQc.setQueryData<Session>(qk.sessions.detail(s.id), s);
          } else {
            curQc.setQueryData<Session[]>(qk.sessions.list(), (prev) => [
              s,
              ...(prev ?? []).filter((x) => x.id !== s.id),
            ]);
            void curQc.invalidateQueries({ queryKey: qk.sessions.all() });
          }
          if (draftThinking && draftThinking !== "auto") setThinkingChoice(s.id, draftThinking);
          if (curWebSearch !== "auto") setWebSearchChoice(s.id, curWebSearch);
          await curApi.startRun(
            s.id,
            rawText,
            undefined,
            draftThinking,
            uploads.length > 0 ? uploads : undefined,
            pickedIds.length > 0 ? pickedIds : undefined,
            curActiveWebSearch,
          );
          if (createAsTemp) {
            void curQc.invalidateQueries({ queryKey: qk.sessions.detail(s.id) });
            setTemporaryDraft(false);
            setTemporaryAgentId(null);
            curNavGuard.go(chatPath(s.id), { replace: true });
          } else {
            navigate(chatPath(s.id));
          }
        } catch (e) {
          giveBack(curDraftKey, { text: rawText, files, collections: pickedIds });
          toast(tr("chat.impossibile_avviare_il_run", { error: errorMessage(e) }), "crit");
        } finally {
          setLazySending(false);
        }
      })();
      return;
    }
    if (curLazySending || curCompareRunning || (curRunning && !curHasOpenPrompt)) return;
    // The approval mode just chosen is still being saved: the message stays in the box until it is.
    const hold = holdStart(curQc, curOpenId);
    if (hold === false) return;
    if (hold) {
      waiting.current.add(curDraftKey);
      void hold.then(
        () => {
          waiting.current.delete(curDraftKey);
          // Only what was asked: the same page, chat, text and files (switching chat empties the files).
          const now = latestSendRef.current;
          if (
            alive.current &&
            now.openId === curOpenId &&
            getDraft(curDraftKey) === curInput &&
            now.attachments.files === files
          )
            send();
        },
        (e) => {
          waiting.current.delete(curDraftKey);
          startFailed(e);
        },
      );
      return;
    }
    setDraft(curDraftKey, "");
    curAttachments.clear();
    setSelectedCollectionIds([]);
    setKnowledgePickerOpen(false);
    log.current?.scrollToBottom();
    // A message that could not start gives its text, files, and selected collections back.
    const restore = () => giveBack(curDraftKey, { text: rawText, files, collections: pickedIds });
    if (curCompareIds.length > 0 && curPrimaryProfileId) {
      void sendCompare(rawText, [curPrimaryProfileId, ...curCompareIds], restore, files, pickedIds);
      return;
    }
    void sendConv(rawText, restore, files, pickedIds);
  }, []);

  const queueMessage = useCallback((submittedText?: string) => {
    const {
      draftKey: curDraftKey,
      attachments: curAttachments,
      openId: curOpenId,
      lazySending: curLazySending,
      running: curRunning,
      compareRunning: curCompareRunning,
      hasOpenPrompt: curHasOpenPrompt,
      enqueueConv,
      selectedCollections: curSelectedCollections,
    } = latestSendRef.current;
    const curInput = submittedText ?? getDraft(curDraftKey);
    const rawText = curInput.trim();
    const files = curAttachments.files;
    if ((!rawText && files.length === 0) || !curOpenId || curLazySending || curCompareRunning) return;
    if (!curRunning || curHasOpenPrompt) return;
    const pickedIds = curSelectedCollections.map((c) => c.id);
    setDraft(curDraftKey, "");
    curAttachments.clear();
    setSelectedCollectionIds([]);
    setKnowledgePickerOpen(false);
    const restore = () => giveBack(curDraftKey, { text: rawText, files, collections: pickedIds });
    void enqueueConv(rawText, restore, files, pickedIds).then((queued) => {
      if (queued) setAnnounce(tr("chat.coda_messaggio_aggiunto", { n: queued.seq }));
    });
  }, []);

  const sendInNewBranch = useCallback((submittedText?: string) => {
    const {
      draftKey: curDraftKey,
      attachments: curAttachments,
      openId: curOpenId,
      lazySending: curLazySending,
      reasons: curReasons,
      thinking: curThinking,
      webSearch: curWebSearch,
      activeWebSearch: curActiveWebSearch,
      api: curApi,
      qc: curQc,
      selectedCollections: curSelectedCollections,
    } = latestSendRef.current;
    const curInput = submittedText ?? getDraft(curDraftKey);
    const rawText = curInput.trim();
    const files = curAttachments.files;
    if ((!rawText && files.length === 0) || !curOpenId || curLazySending) return;
    const pickedIds = curSelectedCollections.map((c) => c.id);
    // As in `send`, and before the branch is made: it copies mode, model and routing.
    const hold = holdStart(curQc, curOpenId);
    if (hold === false) return;
    if (hold) {
      waiting.current.add(curDraftKey);
      void hold.then(
        () => {
          waiting.current.delete(curDraftKey);
          const now = latestSendRef.current;
          if (
            alive.current &&
            now.openId === curOpenId &&
            getDraft(curDraftKey) === curInput &&
            now.attachments.files === files
          )
            sendInNewBranch();
        },
        (e) => {
          waiting.current.delete(curDraftKey);
          startFailed(e);
        },
      );
      return;
    }
    setLazySending(true);
    setDraft(curDraftKey, "");
    curAttachments.clear();
    setSelectedCollectionIds([]);
    setKnowledgePickerOpen(false);
    void (async () => {
      try {
        const uploads = files.length > 0 ? await toUploads(files) : [];
        const child = await curApi.branchSession(curOpenId, { title: rawText.slice(0, 60) || undefined });
        if (curWebSearch !== "auto") setWebSearchChoice(child.id, curWebSearch);
        await curApi.startRun(
          child.id,
          rawText,
          undefined,
          curReasons ? curThinking : undefined,
          uploads.length > 0 ? uploads : undefined,
          pickedIds.length > 0 ? pickedIds : undefined,
          curActiveWebSearch,
        );
        if (child.ephemeral) {
          markEphemeralSession(child.id);
          curQc.setQueryData<Session>(qk.sessions.detail(child.id), child);
        } else {
          curQc.setQueryData<Session[]>(qk.sessions.list(), (prev) => [
            child,
            ...(prev ?? []).filter((x) => x.id !== child.id),
          ]);
          void curQc.invalidateQueries({ queryKey: qk.sessions.all() });
        }
        setSearchQuery("");
        setDebouncedQuery("");
        navigate(chatPath(child.id));
      } catch (e) {
        giveBack(curDraftKey, { text: rawText, files, collections: pickedIds });
        toast(tr("chat.impossibile_avviare_il_run", { error: errorMessage(e) }), "crit");
      } finally {
        setLazySending(false);
      }
    })();
  }, []);

  const latestSessionOpsRef = useRef({
    branchSession,
    createSession,
    pinSession,
    archiveSession,
    openId,
    showArchived,
  });
  latestSessionOpsRef.current = { branchSession, createSession, pinSession, archiveSession, openId, showArchived };

  const branchFrom = useCallback((sessionId: string, opts?: BranchSessionInput) => {
    const sourceWebSearch = getWebSearchChoice(sessionId);
    latestSessionOpsRef.current.branchSession.mutate(
      { id: sessionId, ...opts },
      {
        onSuccess: (child) => {
          if (sourceWebSearch && sourceWebSearch !== "auto") setWebSearchChoice(child.id, sourceWebSearch);
          setSearchQuery("");
          setDebouncedQuery("");
          navigate(chatPath(child.id));
          setShowSessions(false);
          setFocusTick((n) => n + 1);
        },
      },
    );
  }, []);

  const create = useCallback((input: NewSessionInput) => {
    latestSessionOpsRef.current.createSession.mutate(input, {
      onSuccess: (s) => {
        setTemporaryDraft(false);
        setTemporaryAgentId(null);
        setSearchQuery("");
        setDebouncedQuery("");
        navigate(chatPath(s.id));
        setShowSessions(false);
      },
    });
  }, []);

  const onDeleted = useCallback(
    (id: string) => {
      forgetSessionImages(id);
      forgetSessionRuns(id);
      setDraft(id, "");
      forgetThinkingChoice(id);
      forgetWebSearchChoice(id);
      unmarkEphemeralSession(id);
      qc.removeQueries({ queryKey: qk.sessions.detail(id) });
      if (id === latestSessionOpsRef.current.openId) {
        rememberChatSession(null);
        navigate("/chat", { replace: true });
      }
    },
    [qc],
  );

  const onToggleArchived = useCallback(() => setShowArchived((v) => !v), []);
  const onPinSession = useCallback(
    (s: Session) => latestSessionOpsRef.current.pinSession.mutate({ id: s.id, pinned: !s.pinned_at }),
    [],
  );
  const onArchiveSession = useCallback((s: Session) => {
    const nextArchived = !s.archived_at;
    latestSessionOpsRef.current.archiveSession.mutate(
      { id: s.id, archived: nextArchived },
      {
        onSuccess: () => {
          if (
            nextArchived &&
            s.id === latestSessionOpsRef.current.openId &&
            !latestSessionOpsRef.current.showArchived
          ) {
            rememberChatSession(null);
            navigate("/chat", { replace: true });
          }
        },
      },
    );
  }, []);
  const onBranchSession = useCallback((s: Session) => branchFrom(s.id), [branchFrom]);
  const onSelectSession = useCallback((id: string, messageId?: string) => {
    setTemporaryDraft(false);
    setTemporaryAgentId(null);
    navigate(chatPath(id, messageId));
    setShowSessions(false);
  }, []);
  const openSessionsDrawer = useCallback(() => setShowSessions(true), []);
  const closeSessionsDrawer = useCallback(() => setShowSessions(false), []);
  const refetchModels = models.refetch;
  const openOptionsDialog = useCallback(() => {
    setOptionsSection(undefined);
    setShowOptions(true);
    void refetchModels();
  }, [refetchModels]);
  const openTechnicalOptionsDialog = useCallback(() => {
    setOptionsSection("technical");
    setShowOptions(true);
    void refetchModels();
  }, [refetchModels]);
  const openPromptPicker = useCallback(() => setPromptPicker(true), []);
  const openPrivacyMenu = useCallback(() => openMenu("privacy"), []);
  const openDocumentsDrawer = useCallback(() => setShowDocuments(true), []);
  const openDocumentsPage = useCallback(() => navigate("/documents"), []);

  const sessionsProp = useMemo(
    () => sessions,
    // TanStack Query returns a new tracked result wrapper on every render; stabilize on the fields SessionList/QueryState read.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [sessions.data, sessions.isPending, sessions.isError, sessions.error, sessions.isFetching, sessions.refetch],
  );

  const sessionList = (onClose?: () => void) => (
    <SessionList
      sessions={sessionsProp}
      agents={agents.data ?? EMPTY_AGENTS}
      teams={teams.data ?? EMPTY_TEAMS}
      defaultAgent={defaultAgent}
      selectedAgent={selectedAgent}
      onSelectAgent={selectAgent}
      simple={simple}
      activeId={openId}
      creating={createSession.isPending}
      query={searchQuery}
      onQueryChange={setSearchQuery}
      searchHits={searchHitsMap}
      showArchived={showArchived}
      onToggleArchived={onToggleArchived}
      onCreate={create}
      onCreateTemporary={enterTemporaryDraft}
      temporaryActive={isTemporary}
      onDeleted={onDeleted}
      onClose={onClose}
      onPin={onPinSession}
      onArchive={onArchiveSession}
      onBranch={onBranchSession}
      onSelect={onSelectSession}
    />
  );

  // Until there is a session to show: loading while the list loads (or the redirect to one runs), the list's own error if it failed.
  const listFailed = sessions.isError && !list;
  const listHasItems = !!list?.length;
  const listErrorTitle = tr("chat.impossibile_caricare_le_sessioni");
  const logState = useMemo(
    () =>
      temporaryDraft && !openId
        ? { status: "ready" as const }
        : listFailed
          ? { status: "error" as const, error: sessions.error, title: listErrorTitle }
          : sessions.isPending || (urlId && !openId && sessionDetail.isPending) || (listHasItems && !openId)
            ? { status: "loading" as const }
            : conv.history,
    [
      temporaryDraft,
      openId,
      listFailed,
      sessions.error,
      listErrorTitle,
      sessions.isPending,
      urlId,
      sessionDetail.isPending,
      listHasItems,
      conv.history,
    ],
  );
  const startHeld = useStartHeld(openId);
  const refetchSessions = sessions.refetch;
  const onLogRetry = useCallback(() => {
    if (listFailed) void refetchSessions();
    else conv.reload();
  }, [listFailed, refetchSessions, conv.reload]);
  const voice = useVoice({
    sessionId: openId,
    ready: !!openId && logState.status === "ready",
    running: conv.running,
    items: conv.items,
    pending: conv.pending,
    send: (text, onRejected) => {
      log.current?.scrollToBottom();
      void conv.send(text, onRejected);
    },
    insertText: (text) => appendDraft(draftKey, text, " "),
  });

  const pick = useCallback(
    (text: string) => {
      setDraft(draftKey, text);
      setFocusTick((n) => n + 1);
    },
    [draftKey],
  );
  const pickDocuments = useCallback(
    (text: string) => {
      setDraft(draftKey, text);
      setKnowledgePickerOpen(true);
    },
    [draftKey],
  );
  const askProtectedField = useCallback(() => {
    setDraft(draftKey, tr("chat.segreto_richiesta_testo"));
    setFocusTick((n) => n + 1);
  }, [draftKey]);
  const onBranchMessage = useMemo(
    () =>
      openId && !isTemporary ? (messageId: string) => branchFrom(openId, { fork_message_id: messageId }) : undefined,
    [openId, isTemporary, branchFrom],
  );
  const onEditMessage = useMemo(
    () =>
      openId && !isTemporary
        ? (messageId: string, content: string) => {
            log.current?.scrollToBottom();
            return conv.editMessage(messageId, content);
          }
        : undefined,
    [openId, isTemporary, conv.editMessage],
  );
  const onRegenerateMessage = useMemo(
    () =>
      openId && !isTemporary
        ? (messageId: string) => {
            log.current?.scrollToBottom();
            void conv.regenerateMessage(messageId);
          }
        : undefined,
    [openId, isTemporary, conv.regenerateMessage],
  );
  const onSwitchVersion = useMemo(
    () =>
      openId && !isTemporary
        ? (messageId: string, versionId: string) => conv.switchVersion(messageId, versionId)
        : undefined,
    [openId, isTemporary, conv.switchVersion],
  );
  const toggleCollection = useCallback((col: KbCollection) => {
    setSelectedCollectionIds((prev) =>
      prev.includes(col.id) ? prev.filter((id) => id !== col.id) : [...prev, col.id],
    );
  }, []);
  const removeCollection = useCallback((id: string) => {
    setSelectedCollectionIds((prev) => prev.filter((x) => x !== id));
  }, []);
  const attachWebpage = useCallback(
    async (url: string) => {
      setAttachingUrl(true);
      try {
        const page = await api.fetchKbUrl(url);
        if (addWebpage(page)) {
          toast(tr("chat.pagina_web_allegata", { title: page.title }));
        }
      } catch (e) {
        toast(tr("chat.impossibile_allegare_pagina_web", { error: errorMessage(e) }), "crit");
      } finally {
        setAttachingUrl(false);
      }
    },
    [api, addWebpage],
  );
  const notice = useMemo(
    () => lastRunNotice(active?.last_status, conv.items, conv.running, simple),
    [active?.last_status, conv.items, conv.running, simple],
  );
  const logFooter = useMemo(
    () =>
      memoryToConfirm && !conv.running ? <RememberCard key={memoryToConfirm.id} lesson={memoryToConfirm} /> : undefined,
    [memoryToConfirm, conv.running],
  );
  const emptyAgent = agent ?? selectedAgentObj;
  const logEmpty = useMemo(
    () =>
      isTemporary ? (
        <div className="ws-hero ws-temp-empty">
          <div className="ws-temp-empty-icon">
            <Icon name="clock" size={24} />
          </div>
          <h2>{tr("chat.chat_temporanea_vuota_titolo")}</h2>
          <p className="muted">{tr("chat.chat_temporanea_vuota_desc")}</p>
        </div>
      ) : simple ? (
        <SimpleEmpty
          noSession={false}
          agent={emptyAgent}
          selectedAgentId={selectedAgent}
          onPick={pick}
          pinnedPrompts={pinnedPrompts}
          onPickPrompt={(p) => pickSavedPrompt(p)}
          hasDocuments={hasDocuments}
          onOpenDocuments={openDocumentsDrawer}
          onPickDocuments={pickDocuments}
        />
      ) : (
        <ChatEmpty
          agent={emptyAgent}
          onPick={pick}
          pinnedPrompts={pinnedPrompts}
          onPickPrompt={(p) => pickSavedPrompt(p)}
        />
      ),
    [
      isTemporary,
      simple,
      emptyAgent,
      selectedAgent,
      pick,
      pinnedPrompts,
      pickSavedPrompt,
      hasDocuments,
      openDocumentsDrawer,
      pickDocuments,
    ],
  );
  const compactAt = Number(config.data?.effective["context.compact_at"]) || 0.8;
  const activeRuntimeId = conv.runState.runtime ?? (profile?.runtime_id !== "auto" ? profile?.runtime_id : undefined);
  const activeRuntime = activeRuntimeId ? runtimes.data?.find((r) => r.id === activeRuntimeId) : undefined;
  const localOnly = config.data?.effective ? isLocalOnly(config.data.effective) : undefined;
  const privacySummary = config.data?.effective ? cloudPrivacySummary(config.data.effective) : undefined;
  const routing: "local" | "hybrid" | "cloud" | undefined = profile
    ? activeRuntime && isExternalRuntime(activeRuntime)
      ? "cloud"
      : effectiveChatRouting !== "local_only"
        ? "hybrid"
        : "local"
    : undefined;
  const localRuntimeState: "loaded" | "unloaded" | undefined =
    routing && routing !== "cloud" && activeRuntime
      ? activeRuntime.status === "running" && activeRuntime.loaded_models.length > 0
        ? "loaded"
        : "unloaded"
      : undefined;
  const idleTtlRaw = config.data?.effective["runtimes.idle_ttl_minutes"];
  const idleTtlMinutes = typeof idleTtlRaw === "number" ? idleTtlRaw : undefined;
  const handleEjectLocal = useCallback(() => {
    if (!activeRuntime) return;
    runtimeActionMutate({ runtime: activeRuntime, action: "unload" });
  }, [activeRuntime, runtimeActionMutate]);
  const cloudMasked = isMaskingActiveForRuntime(activeRuntime, config.data?.effective);
  const secretWarningState = useMemo(
    () =>
      resolveSecretWarningState({
        primaryProfile: profile,
        activeRuntime,
        compareProfileIds,
        profiles: profiles.data,
        runtimes: runtimes.data,
        effectiveChatRouting,
        effectiveConfig: config.data?.effective,
      }),
    [
      profile,
      activeRuntime,
      compareProfileIds,
      profiles.data,
      runtimes.data,
      effectiveChatRouting,
      config.data?.effective,
    ],
  );
  const composerRuntimeId = conv.runState.runtime ?? profile?.runtime_id;
  const composerModel = conv.runState.model ?? profile?.model;
  const headerRoutingMode = useMemo(
    () => ({ effective: effectiveChatRouting, overridden: routingOverridden, locked: cloudBlocked }),
    [effectiveChatRouting, routingOverridden, cloudBlocked],
  );
  const headerTemporary = useMemo(
    () =>
      isTemporary
        ? {
            canSave: !!openId && !!active?.ephemeral,
            saving: saveSession.isPending,
            onSave: saveTemporary,
            onClose: closeTemporary,
          }
        : undefined,
    [isTemporary, openId, active?.ephemeral, saveSession.isPending, saveTemporary, closeTemporary],
  );
  const headerSessionsButton = useMemo(
    () => (compactSessions ? { onClick: openSessionsDrawer, expanded: showSessions } : undefined),
    [compactSessions, openSessionsDrawer, showSessions],
  );
  const browserStatus = browser ? shortStatus(browser) : "";
  const browserAttention = !!browser && browser.handover !== null && !browserShown;
  const browserOverlay = mode !== "inline";
  const headerBrowserLive = useMemo(
    () =>
      browser
        ? {
            open: browserShown,
            onToggle: toggleBrowser,
            status: browserStatus,
            attention: browserAttention,
            overlay: browserOverlay,
          }
        : undefined,
    [browser, browserShown, toggleBrowser, browserStatus, browserAttention, browserOverlay],
  );
  const composerAttachments = useMemo(
    () => ({ items: attachments.files, onAdd: attachments.add, onRemove: attachments.remove }),
    [attachments.files, attachments.add, attachments.remove],
  );
  const composerKnowledge = useMemo(
    () => ({
      collections,
      selected: selectedCollections,
      onToggle: toggleCollection,
      onRemove: removeCollection,
      onAttachUrl: attachWebpage,
      attachingUrl,
      onManage: simple ? openDocumentsDrawer : openDocumentsPage,
      pickerOpen: knowledgePickerOpen,
      onPickerOpenChange: setKnowledgePickerOpen,
    }),
    [
      simple,
      collections,
      selectedCollections,
      toggleCollection,
      removeCollection,
      attachWebpage,
      attachingUrl,
      openDocumentsDrawer,
      openDocumentsPage,
      knowledgePickerOpen,
    ],
  );
  const composerThinking = useMemo(
    () => (reasons ? { value: thinking, onChange: setThinking } : undefined),
    [reasons, thinking, setThinking],
  );
  const webSearchDisabledReason =
    webSearchLockReason === "strict_privacy"
      ? tr("chat.ricerca_web_disabilitata_strict")
      : webSearchLockReason === "local_only"
        ? tr("chat.ricerca_web_disabilitata_local_only")
        : webSearchLockReason === "provider_off"
          ? tr("chat.ricerca_web_disabilitata_provider")
          : tr("chat.ricerca_web_disabilitata");
  const composerWebSearch = useMemo(
    () => ({
      value: webSearch,
      onChange: setWebSearch,
      disabled: webSearchLocked,
      disabledReason: webSearchDisabledReason,
    }),
    [webSearch, setWebSearch, webSearchLocked, webSearchDisabledReason],
  );
  const handleSendQueuedNow = useCallback(
    (id: string) => {
      log.current?.scrollToBottom();
      void conv.sendQueuedNow(id).then((ok) => {
        if (ok) setAnnounce(tr("chat.coda_messaggio_avviato"));
      });
    },
    [conv.sendQueuedNow],
  );
  const handleEditQueued = useCallback(
    async (id: string, input: string) => {
      const ok = await conv.updateQueued(id, input);
      if (ok) setAnnounce(tr("chat.coda_messaggio_aggiornato"));
      return ok;
    },
    [conv.updateQueued],
  );
  const handleDeleteQueued = useCallback(
    (id: string) => {
      void conv.deleteQueued(id).then((ok) => {
        if (ok) setAnnounce(tr("chat.coda_messaggio_eliminato"));
      });
    },
    [conv.deleteQueued],
  );
  const composerQueue = useMemo(
    () =>
      openId && conv.queuedMessages.length > 0
        ? {
            items: conv.queuedMessages,
            ephemeral: isTemporary,
            busyId: conv.queueBusyId,
            onSendNow: handleSendQueuedNow,
            onEdit: handleEditQueued,
            onDelete: handleDeleteQueued,
          }
        : undefined,
    [
      openId,
      conv.queuedMessages,
      isTemporary,
      conv.queueBusyId,
      handleSendQueuedNow,
      handleEditQueued,
      handleDeleteQueued,
    ],
  );
  const anyRunning = conv.running || conv.compareRunning;
  const headerCompare = useMemo(
    () =>
      openId && !isTemporary && !sessionTeamId && (profiles.data?.length ?? 0) > 0
        ? {
            activeIds: compareProfileIds,
            profiles: profiles.data ?? [],
            primaryProfileId,
            disabled: anyRunning,
            onToggleProfile: toggleCompareProfile,
            onClear: clearCompare,
          }
        : undefined,
    [
      openId,
      isTemporary,
      sessionTeamId,
      profiles.data,
      compareProfileIds,
      primaryProfileId,
      anyRunning,
      toggleCompareProfile,
      clearCompare,
    ],
  );
  const inspector = !simple ? (
    <InspectorBody
      runState={conv.runState}
      agent={agent}
      profile={profile}
      profiles={profiles.data}
      runtime={activeRuntime}
      session={active}
      pending={conv.pending}
      running={anyRunning || lazySending}
      respondingId={conv.respondingId}
      compactAt={compactAt}
      focusModelTick={focusModelTick}
      compareIds={compareProfileIds}
      onToggleCompareProfile={openId && !isTemporary && !sessionTeamId ? toggleCompareProfile : undefined}
      onPatchSession={openId ? handlePatchSession : undefined}
      onRespond={conv.respond}
    />
  ) : null;

  return (
    <ChatActionsContext value={actions}>
      <BrowserUiContext value={browserUi}>
        <div className="ws">
          <h1 className="sr-only">{tr("chat.workspace")}</h1>
          {!compactSessions && (
            <aside className="ws-sessions" aria-label={tr("chat.sessioni")}>
              {sessionList()}
            </aside>
          )}

          <section className="ws-main" aria-label={tr("chat.workspace")}>
            <ChatHeader
              session={active}
              agent={agent}
              profile={profile}
              role={simple ? profileRoleLabel(profile, models.data ?? []) : undefined}
              routing={routing}
              cloudMasked={cloudMasked}
              localRuntimeState={localRuntimeState}
              onEjectLocal={activeRuntime?.managed ? handleEjectLocal : undefined}
              ejectPending={ejectPending}
              idleTtlMinutes={activeRuntime?.managed ? idleTtlMinutes : undefined}
              routingMode={headerRoutingMode}
              usage={conv.runState.usage}
              running={anyRunning}
              simple={simple}
              temporary={headerTemporary}
              compare={headerCompare}
              onOpenMenu={simple ? openMenu : undefined}
              onOpenOptions={simple ? openOptionsDialog : undefined}
              onOpenStructuredOutput={simple ? openTechnicalOptionsDialog : undefined}
              onOpenModelControls={!simple ? openModelControls : undefined}
              sessionsButton={headerSessionsButton}
              inspectorOpen={inspectorVisible}
              onToggleInspector={toggleInspector}
              onOpenWorktree={panel.show}
              onOpenBrowser={browserButton}
              browserLive={headerBrowserLive}
            />
            {isTemporary && (
              <div className="ws-temp-banner">
                <Icon name="clock" size={15} />
                <span>{tr("chat.chat_temporanea_avviso")}</span>
              </div>
            )}
            {noSessions ? (
              <div className="ws-nosession">
                {(() => {
                  const first = (
                    <NoSessionState
                      action={
                        <Button
                          variant="primary"
                          icon="plus"
                          disabled={!selectedAgent || createSession.isPending}
                          onClick={() => create({ agent_id: selectedAgent, isolation: "none" })}
                        >
                          {tr("chat.nuova_sessione")}
                        </Button>
                      }
                    />
                  );
                  return simple ? (
                    <SimpleEmpty
                      noSession
                      agent={selectedAgentObj}
                      selectedAgentId={selectedAgent}
                      onPick={pick}
                      pinnedPrompts={pinnedPrompts}
                      onPickPrompt={(p) => pickSavedPrompt(p)}
                      hasDocuments={hasDocuments}
                      onOpenDocuments={() => setShowDocuments(true)}
                      onPickDocuments={pickDocuments}
                      fallback={first}
                    />
                  ) : (
                    first
                  );
                })()}
              </div>
            ) : (
              <ConversationLog
                ref={log}
                items={conv.items}
                state={logState}
                onRetry={onLogRetry}
                busy={anyRunning}
                respondingId={conv.respondingId}
                onRespond={conv.respond}
                onAction={conv.sendAction}
                notice={notice}
                sessionKey={openId ?? (temporaryDraft ? "__temp__" : null)}
                targetMessageId={targetMessageId}
                feedback={feedback}
                onBranch={onBranchMessage}
                onSelectCitation={setActiveCitation}
                onEdit={onEditMessage}
                onRegenerate={onRegenerateMessage}
                versions={conv.versions}
                onSwitchVersion={onSwitchVersion}
                compares={conv.compares}
                compareResolving={conv.compareResolving}
                onStopCompareCandidate={conv.stopCompareCandidate}
                onSelectCompareCandidate={handleSelectCompareCandidate}
                onMergeCompare={handleMergeCompare}
                footer={logFooter}
                empty={logEmpty}
              />
            )}
            {lessonToReview && (
              <div className="ws-note ws-lesson">
                <Icon name="sparkle" size={18} />
                <div className="ws-note-body">
                  <b>{tr("chat.ho_proposto_una_lezione_da")}</b>
                  <span className="ws-note-hint">
                    {tr("chat.non_viene_scritta_finche_non", { title: lessonToReview.title })}
                  </span>
                  {simple ? (
                    <button
                      type="button"
                      className="ws-note-link"
                      aria-haspopup="dialog"
                      onClick={() => setShowLessons(true)}
                    >
                      {t("chat.rivedi_la_lezione")} <Icon name="forward" size={12} />
                    </button>
                  ) : (
                    <Link to="/" className="ws-note-link">
                      {t("chat.rivedila_nella_panoramica")} <Icon name="forward" size={12} />
                    </Link>
                  )}
                </div>
              </div>
            )}
            {simple && <DownloadsStrip />}
            {simple && <DraftsStrip />}
            {simple && <ProactiveStrip onOpenDrawer={() => setShowProactive(true)} />}
            {/* Shown in both Simple and Developer modes. The protected field is a tool (`aiw_secret_request`): the button that asks for it
            is shown only when the agent of this session has it (an old session of the Coder or the Operatore has not, and the button
            would ask for something it cannot do); the warning is shown anyway. */}
            <SecretWarning
              draftKey={draftKey}
              remote={secretWarningState.remote}
              hybrid={secretWarningState.hybrid}
              maskingActive={secretWarningState.maskingActive}
              onAskProtectedField={canRequestSecret(agent) ? askProtectedField : undefined}
            />
            {openId && !isTemporary && active?.topic_suggestion && (
              <div ref={topicBarRef} className="ws-topic-bar">
                <Icon name="sparkle" size={14} className="ws-topic-bar-icon" />
                <span className="ws-topic-bar-text">
                  {tr("chat.cambio_argomento_rilevato")}
                  {active.topic_suggestion.topic ? ` · ${active.topic_suggestion.topic}` : ""}
                </span>
                <Button
                  size="sm"
                  variant="ghost"
                  className="ws-topic-bar-btn"
                  disabled={branchSession.isPending}
                  onClick={() => {
                    markTopicDismissed();
                    branchFrom(openId, {
                      mode: "suffix_extract",
                      fork_message_id: active.topic_suggestion?.message_id,
                      title: active.topic_suggestion?.topic,
                      topic: active.topic_suggestion?.topic,
                    });
                  }}
                >
                  {tr("chat.separa_thread")}
                </Button>
                <IconButton
                  icon="close"
                  size={14}
                  aria-label={tr("chat.ignora_suggerimento")}
                  title={tr("chat.ignora_suggerimento")}
                  onClick={() => {
                    markTopicDismissed();
                    dismissTopicSuggestion.mutate(openId);
                  }}
                />
              </div>
            )}
            <StreamStatusBanner status={conv.streamStatus} onRetry={conv.retryStream} onReload={conv.reload} />
            <Composer
              attachments={composerAttachments}
              knowledge={composerKnowledge}
              queue={composerQueue}
              draftKey={draftKey}
              onSend={send}
              onQueue={openId && conv.running && !conv.hasOpenPrompt && !conv.compareRunning ? queueMessage : undefined}
              onBranchSend={!simple && openId && !isTemporary ? sendInNewBranch : undefined}
              onStop={conv.compareRunning ? conv.stopAllCompares : conv.stop}
              running={anyRunning}
              waitingPrompt={conv.hasOpenPrompt}
              disabled={
                openId
                  ? logState.status !== "ready" || lazySending || startHeld
                  : !selectedAgent || listFailed || (!temporaryDraft && sessions.isPending) || lazySending
              }
              onOpenPrompts={togglePrompts}
              promptsOpen={promptsOpen}
              slashPrompts={slashPrompts}
              onSelectSlashPrompt={selectSlashPrompt}
              onMcpPrompt={developer && (mcpPrompts.data?.length ?? 0) > 0 ? openPromptPicker : undefined}
              focusKey={`${draftKey}:${focusTick}`}
              voice={voice}
              simple={simple}
              thinking={composerThinking}
              webSearch={composerWebSearch}
              routing={routing}
              cloudMasked={cloudMasked}
              localOnly={localOnly}
              privacySummary={privacySummary}
              onOpenPrivacy={simple ? openPrivacyMenu : undefined}
              modelLabel={
                profile
                  ? `${composerRuntimeId ?? profile.runtime_id} · ${composerModel || t("chat.nessun_modello")}`
                  : undefined
              }
              placeholder={
                !openId
                  ? temporaryDraft
                    ? tr("chat.chat_temporanea_placeholder")
                    : tr("chat.scrivi_per_iniziare")
                  : logState.status === "loading"
                    ? tr("chat.carico_la_conversazione")
                    : conv.hasOpenPrompt
                      ? tr("chat.rispondi_o_cambia_argomento")
                      : tr("chat.scrivi_a", { p: agent?.name ?? "l'agente" })
              }
            />
            {promptPicker && mcpPrompts.data && (
              <McpPromptPicker
                prompts={mcpPrompts.data}
                onClose={() => setPromptPicker(false)}
                onInsert={(text) => {
                  appendDraft(draftKey, text, "\n\n");
                  setFocusTick((n) => n + 1);
                }}
              />
            )}
            {pendingPromptFill && (
              <PromptVariablesDialog
                target={pendingPromptFill.target}
                onInsert={(text) => insertPromptText(text, pendingPromptFill.replaceRange)}
                onClose={() => {
                  setPendingPromptFill(null);
                  setFocusTick((n) => n + 1);
                }}
              />
            )}
            <LiveStatus message={announce} />
            <LiveStatus message={bannerLive.message} />
          </section>

          {mode === "inline" && inspectorVisible && (
            <aside className="ws-inspector" aria-label={tr("chat.pannello_del_run")}>
              {inspector}
            </aside>
          )}
          {promptsOpen && (
            <PromptLibraryDrawer
              mode={mode}
              prompts={savedPrompts.data ?? []}
              isPending={savedPrompts.isPending}
              isError={savedPrompts.isError}
              error={savedPrompts.error}
              isFetching={savedPrompts.isFetching}
              refetch={() => void savedPrompts.refetch()}
              draftKey={draftKey}
              onInsert={(p) => {
                if (mode !== "inline") setPromptsOpen(false);
                pickSavedPrompt(p);
              }}
              onClose={closePrompts}
            />
          )}
          {browserShown && (
            <Suspense fallback={mode === "inline" ? <aside className="ws-browser" aria-busy="true" /> : null}>
              <BrowserPanel mode={mode} onClose={closeBrowser} />
            </Suspense>
          )}
          {mode === "drawer" && !simple && panel.open && !browserShown && (
            <Drawer title={tr("chat.pannello_del_run")} onClose={panel.close}>
              {inspector}
            </Drawer>
          )}
          {mode === "sheet" && !simple && panel.open && !browserShown && (
            <Sheet title={tr("chat.pannello_del_run")} onClose={panel.close}>
              {inspector}
            </Sheet>
          )}
          {compactSessions && showSessions && (
            <ModalShell
              variant="drawer"
              title={tr("chat.sessioni")}
              className="ws-drawer-left"
              onClose={closeSessionsDrawer}
            >
              {sessionList(closeSessionsDrawer)}
            </ModalShell>
          )}
          {simple && showOptions && (
            <ConversationOptions
              session={active}
              profile={profile}
              runtime={activeRuntime}
              profileId={profileId}
              modelStatus={!profile && profileId ? autoSummary(profileId, recommend.data) : undefined}
              role={profileRoleLabel(profile, models.data ?? [])}
              agent={agent}
              usage={conv.runState.usage}
              compactAt={compactAt}
              memoryFit={memoryFitNotice(profileModel)}
              thinking={reasons ? { value: thinking, onChange: setThinking } : undefined}
              webSearch={{
                value: webSearch,
                onChange: setWebSearch,
                privacyLocked: webSearchLocked,
                lockReason: webSearchLockReason,
              }}
              voice={voice}
              models={profiles.data}
              chosenProfile={active?.profile}
              onChooseProfile={(id) =>
                openId ? setSessionProfile.mutateAsync({ id: openId, profile: id }) : undefined
              }
              chosenMode={active?.mode}
              onChooseMode={(m) => (openId ? setSessionMode.mutateAsync({ id: openId, mode: m }) : undefined)}
              routing={{
                override: active?.routing_mode,
                workspaceDefault: workspaceRoutingDefault,
                ceiling: routingCeiling,
                privacyLocked: cloudBlocked,
                onChange: (routingMode) => openId && setSessionRoutingMode.mutate({ id: openId, routingMode }),
              }}
              running={conv.running || lazySending}
              preparingChat={lazySending}
              initialSection={optionsSection}
              onPatchSession={openId ? handlePatchSession : undefined}
              onDeleted={onDeleted}
              onClose={() => {
                setShowOptions(false);
                setOptionsSection(undefined);
              }}
            />
          )}
          {simple && showLessons && (
            <Drawer title={tr("learning.lezioni_da_rivedere")} onClose={() => setShowLessons(false)}>
              <Suspense fallback={<SkeletonLines lines={4} />}>
                <LessonsPanel />
              </Suspense>
            </Drawer>
          )}
          {simple && showProactive && <ProactiveDrawer onClose={() => setShowProactive(false)} />}
          {activeCitation && <CitationDrawer citation={activeCitation} onClose={() => setActiveCitation(null)} />}
          {simple && showDocuments && (
            <Drawer
              title={tr("documents.documenti")}
              subtitle={tr("documents.i_file_che_l_assistente")}
              onClose={() => setShowDocuments(false)}
            >
              <Suspense fallback={<SkeletonLines lines={4} />}>
                <DocumentsDrawer onClose={() => setShowDocuments(false)} />
              </Suspense>
            </Drawer>
          )}
          {navGuard.isPending && (
            <Dialog
              title={tr("chat.chat_temporanea_lascia_titolo")}
              size="sm"
              onClose={stayInTemporary}
              footer={
                <>
                  <Button variant="ghost" onClick={stayInTemporary} data-autofocus>
                    {tr("chat.chat_temporanea_resta")}
                  </Button>
                  <Button variant="danger" onClick={navGuard.leave}>
                    {tr("chat.chat_temporanea_scarta_esci")}
                  </Button>
                  {openId && active?.ephemeral && (
                    <Button
                      variant="primary"
                      icon="download"
                      disabled={saveSession.isPending || conv.running}
                      onClick={() => {
                        if (!navGuard.isPending) return;
                        saveSession.mutate(openId, {
                          onSuccess: (saved) => {
                            unmarkEphemeralSession(saved.id);
                            setTemporaryDraft(false);
                            setTemporaryAgentId(null);
                            lastActiveRef.current = saved;
                            toast(tr("chat.salvata_nella_cronologia"));
                            navGuard.proceed();
                          },
                          onError: (e) => toast(errorMessage(e), "crit"),
                        });
                      }}
                    >
                      {saveSession.isPending ? tr("chat.salvataggio_in_corso") : tr("chat.chat_temporanea_salva_esci")}
                    </Button>
                  )}
                </>
              }
            >
              <p className="muted">{tr("chat.chat_temporanea_lascia_testo")}</p>
            </Dialog>
          )}
        </div>
      </BrowserUiContext>
    </ChatActionsContext>
  );
}
