import { useState } from "react";
import { useUiMode } from "../../app/useUiMode";
import { t, t as tr } from "../../shared/i18n";
import { profileRoleLabel } from "../../shared/lib/modelRole";
import { useSystem } from "../../shared/query/system";
import { Page, PageHeader } from "../../shared/ui";
import { useAgents, useProfiles } from "../agents/api";
import { useApprovals } from "../approvals/api";
import { useSessions } from "../chat/api";
import { BriefingPanel } from "../inbox/components/BriefingPanel";
import { useLessons } from "../learning/api";
import { LessonsPanel } from "../learning/components/LessonsPanel";
import { useModels } from "../models/api";
import { useRuntimes } from "../runtimes/api";
import { useConfig } from "../settings/api";
import { ApprovalsPanel } from "./components/ApprovalsPanel";
import { AssistantCard } from "./components/AssistantCard";
import { DevicePanel } from "./components/DevicePanel";
import { DownloadsPanel } from "./components/DownloadsPanel";
import { FirstRun } from "./components/FirstRun";
import { ModelPanel } from "./components/ModelPanel";
import { QuickActions } from "./components/QuickActions";
import { RecentSessions } from "./components/RecentSessions";
import { RuntimesPanel } from "./components/RuntimesPanel";
import { SimpleFirstRunPanel } from "./components/SimpleFirstRun";
import { checklist, defaultProfile, firstRunPending, simpleFirstRunPending } from "./model/overview";
import { assistantModelName, simpleSections } from "./model/simple";
import { useSimpleFirstRun } from "./useSimpleFirstRun";
import "./home.css";

const DISMISSED_KEY = "aiw.home.firstrun";

function readDismissed(): boolean {
  try {
    return localStorage.getItem(DISMISSED_KEY) === "dismissed";
  } catch {
    return false;
  }
}

interface HomeBodyProps {
  dismissed: boolean;
  onDismiss: () => void;
}

function SimpleHomeBody({ dismissed, onDismiss }: HomeBodyProps) {
  const first = useSimpleFirstRun(!dismissed);
  const approvals = useApprovals();
  const lessons = useLessons("pending");

  const showFirstRun = !dismissed && !!first.state && simpleFirstRunPending(first.state, first.sessionCount);
  const modelName = assistantModelName(first.profile, first.models);
  const show = simpleSections({
    modelName,
    approvals: approvals.data?.length ?? 0,
    sessions: first.sessionCount,
    lessons: lessons.data?.length ?? 0,
  });

  return (
    <>
      {showFirstRun && first.state && (
        <SimpleFirstRunPanel
          state={first.state}
          models={first.models}
          runtimes={first.runtimes}
          profile={first.profile}
          device={first.device}
          onDismiss={onDismiss}
          followsAdviser={first.followsAdviser}
        />
      )}
      <div className="hm-grid">
        {show.assistant && <AssistantCard name={modelName!} role={profileRoleLabel(first.profile, first.models)} />}
        <BriefingPanel />
        {show.approvals && <ApprovalsPanel />}
        {show.recent && <RecentSessions simple />}
        {show.lessons && <LessonsPanel />}
      </div>
    </>
  );
}

function DeveloperHomeBody({ dismissed, onDismiss }: HomeBodyProps) {
  const system = useSystem();
  const runtimes = useRuntimes();
  const models = useModels();
  const agents = useAgents();
  const profiles = useProfiles();
  const sessions = useSessions();
  const config = useConfig();

  // The checklist needs every answer: until they are all in, nothing flashes in and out.
  const ready = !!(runtimes.data && models.data && profiles.data && sessions.data);
  const steps = ready
    ? checklist({
        runtimes: runtimes.data!,
        models: models.data!,
        profiles: profiles.data!,
        sessions: sessions.data!.length,
      })
    : [];
  const profile = defaultProfile(agents.data ?? [], profiles.data ?? [], config.data?.effective["agent.default"]);
  const showFirstRun = ready && !dismissed && firstRunPending(steps);

  return (
    <>
      {showFirstRun && (
        <FirstRun
          steps={steps}
          runtimes={runtimes.data!}
          models={models.data!}
          profile={profile}
          device={system.data?.device}
          onDismiss={onDismiss}
        />
      )}
      <div className="hm-grid">
        <BriefingPanel />
        <DevicePanel />
        <RuntimesPanel />
        <ModelPanel />
        <ApprovalsPanel />
        <LessonsPanel />
        <RecentSessions />
        <DownloadsPanel />
      </div>
    </>
  );
}

/** Panoramica: quick actions, the first-run checklist while something is missing, and the state of the workspace. */
export function HomeView() {
  const [mode] = useUiMode();
  const [dismissed, setDismissed] = useState(readDismissed);

  const dismiss = () => {
    setDismissed(true);
    try {
      localStorage.setItem(DISMISSED_KEY, "dismissed");
    } catch {
      /* storage unavailable: hidden until the page is reloaded */
    }
  };

  return (
    <Page className="hm">
      <PageHeader
        eyebrow={tr("home.panoramica")}
        title={t("home.il_tuo_workspace")}
        subtitle={mode === "simple" ? t("home.il_tuo_assistente_e_il") : t("home.dispositivo_runtime_modelli_e_lavoro")}
      />
      <QuickActions simple={mode === "simple"} />
      {mode === "simple" ? (
        <SimpleHomeBody dismissed={dismissed} onDismiss={dismiss} />
      ) : (
        <DeveloperHomeBody dismissed={dismissed} onDismiss={dismiss} />
      )}
    </Page>
  );
}
