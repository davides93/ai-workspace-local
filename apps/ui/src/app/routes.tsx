import { type ComponentType, type LazyExoticComponent, lazy } from "react";
import { ensureNamespaces, getLocale, type I18nNamespace, type MessageKey } from "../shared/i18n";
import { lastChatSession } from "../shared/lib/navMemory";
import type { IconName } from "../shared/ui";
import type { RoutePattern } from "./router";

/**
 * THE route table. Rail, tab bar, "Altro" sheet, command palette and view rendering are all
 * generated from it: adding a section means adding one entry here (and its view folder).
 */

export type RouteId =
  | "home"
  | "chat"
  | "inbox"
  | "agents"
  | "teach"
  | "documents"
  | "channels"
  | "teams"
  | "workflows"
  | "evals"
  | "training"
  | "capabilities"
  | "integrations"
  | "models"
  | "runtimes"
  | "devices"
  | "security"
  | "activity"
  | "settings";

export type GroupId = "overview" | "work" | "capabilities" | "inference" | "control";

export interface AppRoute extends RoutePattern {
  id: RouteId;
  /** Message key of the section name. */
  label: MessageKey;
  icon: IconName;
  group: GroupId;
  /** Position in the phone tab bar (the fifth slot is always "Altro"). */
  tab?: number;
  /**
   * Shown in simple mode (`ui.mode`); developer mode shows every route. Simple mode keeps five
   * sections (Home, Chat, Assistants, Models, Settings); any other address redirects to `/` (`routeGate`).
   */
  simple?: boolean;
  /** Plainer name used in simple mode. */
  simpleLabel?: MessageKey;
  /** Message key of the extra words (comma separated) the command palette matches. */
  keywords: MessageKey;
  /** Non-core i18n namespaces fetched in parallel with this route's code chunk. */
  namespaces: readonly I18nNamespace[];
  View: LazyExoticComponent<ComponentType>;
  /** Starts loading the route chunk early, sharing the in-flight promise with `View`. */
  preload: () => Promise<unknown>;
}

export const GROUPS: { id: GroupId; icon: IconName; label?: MessageKey; simpleLabel?: MessageKey }[] = [
  { id: "overview", icon: "home" },
  { id: "work", icon: "chat", label: "nav.group_work" },
  { id: "capabilities", icon: "tool", label: "nav.group_capabilities" },
  { id: "inference", icon: "chip", label: "nav.group_inference", simpleLabel: "nav.group_inference_simple" },
  { id: "control", icon: "settings", label: "nav.group_control" },
];

export function createLazyView<K extends string>(
  load: () => Promise<Record<K, ComponentType>>,
  name: K,
  namespaces: readonly I18nNamespace[] = [],
): { View: LazyExoticComponent<ComponentType>; preload: () => Promise<{ default: ComponentType }> } {
  let pending: Promise<{ default: ComponentType }> | undefined;
  const preload = () => {
    if (!pending) {
      pending = Promise.all([load(), ensureNamespaces(getLocale(), namespaces)])
        .then(([m]) => ({ default: m[name] }))
        .catch((error) => {
          pending = undefined;
          throw error;
        });
    }
    return pending;
  };
  return { View: lazy(preload), preload };
}

const route = <K extends string>(
  def: Omit<AppRoute, "View" | "preload">,
  load: () => Promise<Record<K, ComponentType>>,
  name: K,
): AppRoute => ({
  ...def,
  ...createLazyView(load, name, def.namespaces),
});

export const ROUTES: AppRoute[] = [
  route(
    {
      id: "home",
      path: "/",
      label: "nav.home",
      icon: "home",
      group: "overview",
      tab: 0,
      simple: true,
      keywords: "nav.home_keywords",
      namespaces: ["home", "chat", "inbox", "learning"],
    },
    () => import("../features/home/HomeView"),
    "HomeView",
  ),
  route(
    {
      id: "chat",
      path: "/chat/:sessionId?",
      label: "nav.chat",
      simpleLabel: "nav.chat_simple",
      icon: "chat",
      group: "work",
      tab: 1,
      simple: true,
      keywords: "nav.chat_keywords",
      namespaces: ["chat", "browser", "channels", "documents", "home", "inbox", "learning", "settings"],
    },
    () => import("../features/chat/ChatView"),
    "ChatView",
  ),
  route(
    {
      id: "inbox",
      path: "/inbox/:tab?",
      label: "nav.inbox",
      icon: "sparkle",
      group: "work",
      keywords: "nav.inbox_keywords",
      namespaces: ["inbox", "chat", "workflows"],
    },
    () => import("../features/inbox/InboxView"),
    "InboxView",
  ),
  route(
    {
      id: "agents",
      path: "/agents/:agentId?",
      label: "nav.agents",
      simpleLabel: "nav.agents_simple",
      icon: "agent",
      group: "work",
      simple: true,
      keywords: "nav.agents_keywords",
      namespaces: ["agents", "documents", "models", "settings"],
    },
    () => import("../features/agents/AgentsView"),
    "AgentsView",
  ),
  route(
    {
      id: "teach",
      path: "/teach",
      label: "nav.teach",
      icon: "bulb",
      group: "work",
      keywords: "nav.teach_keywords",
      namespaces: ["teach", "browser", "chat", "documents", "settings"],
    },
    () => import("../features/teach/TeachView"),
    "TeachView",
  ),
  route(
    {
      id: "documents",
      path: "/documents",
      label: "nav.documents",
      icon: "file",
      group: "work",
      keywords: "nav.documents_keywords",
      namespaces: ["documents", "settings"],
    },
    () => import("../features/documents/DocumentsView"),
    "DocumentsView",
  ),
  route(
    {
      id: "channels",
      path: "/channels",
      label: "nav.channels",
      simpleLabel: "nav.channels_simple",
      icon: "send",
      group: "work",
      keywords: "nav.channels_keywords",
      namespaces: ["channels", "agents"],
    },
    () => import("../features/channels/ChannelsView"),
    "ChannelsView",
  ),
  route(
    {
      id: "teams",
      path: "/teams/:teamId?",
      label: "nav.teams",
      icon: "team",
      group: "work",
      keywords: "nav.teams_keywords",
      namespaces: ["teams", "agents", "models"],
    },
    () => import("../features/teams/TeamsView"),
    "TeamsView",
  ),
  route(
    {
      id: "workflows",
      path: "/workflows/:workflowId?",
      label: "nav.workflows",
      icon: "flow",
      group: "work",
      keywords: "nav.workflows_keywords",
      namespaces: ["workflows", "inbox"],
    },
    () => import("../features/workflows/WorkflowsView"),
    "WorkflowsView",
  ),
  route(
    {
      id: "evals",
      path: "/evals/:tab?",
      label: "nav.evals",
      icon: "check",
      group: "work",
      keywords: "nav.evals_keywords",
      namespaces: ["evals", "inbox", "workflows"],
    },
    () => import("../features/evals/EvalsView"),
    "EvalsView",
  ),
  route(
    {
      id: "capabilities",
      path: "/capabilities/:tab?",
      label: "nav.capabilities",
      icon: "tool",
      group: "capabilities",
      keywords: "nav.capabilities_keywords",
      namespaces: ["capabilities"],
    },
    () => import("../features/capabilities/CapabilitiesView"),
    "CapabilitiesView",
  ),
  route(
    {
      id: "integrations",
      path: "/integrations",
      label: "nav.integrations",
      icon: "plug",
      group: "capabilities",
      keywords: "nav.integrations_keywords",
      namespaces: ["integrations"],
    },
    () => import("../features/integrations/IntegrationsView"),
    "IntegrationsView",
  ),
  route(
    {
      id: "models",
      path: "/models/:tab?",
      label: "nav.models",
      icon: "cube",
      group: "inference",
      tab: 2,
      simple: true,
      keywords: "nav.models_keywords",
      namespaces: ["models", "agents", "runtimes", "settings"],
    },
    () => import("../features/models/ModelsView"),
    "ModelsView",
  ),
  route(
    {
      id: "runtimes",
      path: "/runtimes/:runtimeId?",
      label: "nav.runtimes",
      icon: "chip",
      group: "inference",
      tab: 3,
      keywords: "nav.runtimes_keywords",
      namespaces: ["runtimes", "models"],
    },
    () => import("../features/runtimes/RuntimesView"),
    "RuntimesView",
  ),
  route(
    {
      id: "devices",
      path: "/devices",
      label: "nav.devices",
      icon: "device",
      group: "inference",
      keywords: "nav.devices_keywords",
      namespaces: ["devices", "security"],
    },
    () => import("../features/devices/DevicesView"),
    "DevicesView",
  ),
  route(
    {
      id: "training",
      path: "/training/:tab?",
      label: "nav.training",
      icon: "bolt",
      group: "inference",
      keywords: "nav.training_keywords",
      namespaces: ["training", "agents", "evals", "models", "workflows"],
    },
    () => import("../features/training/TrainingView"),
    "TrainingView",
  ),
  route(
    {
      id: "security",
      path: "/security/:tab?",
      label: "nav.security",
      icon: "shield",
      group: "control",
      keywords: "nav.security_keywords",
      namespaces: ["security", "settings"],
    },
    () => import("../features/security/SecurityView"),
    "SecurityView",
  ),
  route(
    {
      id: "activity",
      path: "/activity",
      label: "nav.activity",
      icon: "activity",
      group: "control",
      keywords: "nav.activity_keywords",
      namespaces: ["activity"],
    },
    () => import("../features/activity/ActivityView"),
    "ActivityView",
  ),
  route(
    {
      id: "settings",
      path: "/settings",
      label: "nav.settings",
      icon: "settings",
      group: "control",
      simple: true,
      keywords: "nav.settings_keywords",
      namespaces: ["settings", "channels", "chat", "runtimes"],
    },
    () => import("../features/settings/SettingsView"),
    "SettingsView",
  ),
];

export const routeById = (id: RouteId): AppRoute => ROUTES.find((r) => r.id === id)!;

/** Phone tab bar entries, in order. */
export const TAB_ROUTES: AppRoute[] = ROUTES.filter((r) => r.tab !== undefined).sort(
  (a, b) => (a.tab ?? 0) - (b.tab ?? 0),
);

/** Where a navigation entry for this route leads: the chat reopens the last active session. */
export function routeHref(r: Pick<AppRoute, "id" | "path">): string {
  if (r.id === "chat") {
    const last = lastChatSession();
    return last ? `/chat/${encodeURIComponent(last)}` : "/chat";
  }
  return r.path.replace(/\/:[A-Za-z]+\?$/, "") || "/";
}
