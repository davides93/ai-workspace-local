import { ProfilesPanel } from "../agents/components/ProfilesPanel";
import "../agents/agents.css";
import { navigate, useParams } from "../../app/router";
import { useUiMode } from "../../app/useUiMode";
import { formatBytes, formatMb } from "../../shared/lib/format";
import { isApplePhoneOrTablet } from "../../shared/lib/platform";
import { useSystem } from "../../shared/query/system";
import { Page, PageHeader, QueryState, TabPanel, Tabs } from "../../shared/ui";
import { isActiveDownload, useDownloads, useModels } from "./api";
import { ActiveDownloadsStrip } from "./components/ActiveDownloadsStrip";
import { DownloadsTab } from "./components/DownloadsTab";
import { ExploreTab } from "./components/ExploreTab";
import { InstalledTab } from "./components/InstalledTab";
import "./models.css";

import { t as tr } from "../../shared/i18n";

type Tab = "installed" | "explore" | "downloads" | "profiles";
const TABS: Tab[] = ["installed", "explore", "downloads", "profiles"];
/** Tab of `/models`: Explore (with device picks) on iPhone and iPad, installed models elsewhere. */
const defaultTab = (): Tab => (isApplePhoneOrTablet() ? "explore" : "installed");

/** Modelli: installed models, unified Explore (curated + online providers), download queue, and inference profiles. */
export function ModelsView() {
  const [uiMode] = useUiMode();
  const simple = uiMode === "simple";
  const models = useModels();
  const downloads = useDownloads();
  const system = useSystem();
  const rawTab = useParams().tab;
  const visibleTabs = simple ? TABS.filter((id) => id !== "profiles") : TABS;
  const tab: Tab = visibleTabs.includes(rawTab as Tab) ? (rawTab as Tab) : defaultTab();
  const jobs = downloads.data ?? [];

  const totalInstalled = models.data?.reduce((s, m) => s + m.size_bytes, 0) ?? 0;
  const vram = system.data?.device.accelerators.find((a) => a.memory_mb)?.memory_mb;

  return (
    <Page>
      <PageHeader
        eyebrow={simple ? tr("nav.group_inference_simple") : tr("nav.group_inference")}
        title={tr("models.modelli")}
        subtitle={tr("models.disponibili_su_disco_memoria_disponibile", {
          p: models.data?.length ?? 0,
          p2: formatBytes(totalInstalled),
          p3: formatMb(system.data?.device.memory_mb),
          p4: vram ? `, VRAM ${formatMb(vram)}` : "",
        })}
      />
      <Tabs
        idPrefix="models"
        label={tr("models.sezioni_dei_modelli")}
        value={tab}
        onChange={(t) => navigate(t === defaultTab() ? "/models" : `/models/${t}`)}
        tabs={[
          { id: "installed", label: tr("models.disponibili_qui"), count: models.data?.length },
          { id: "explore", label: tr("models.esplora") },
          { id: "downloads", label: tr("models.download"), count: jobs.filter(isActiveDownload).length || undefined },
          ...(!simple ? [{ id: "profiles" as const, label: tr("models.profili") }] : []),
        ]}
      />
      {tab !== "downloads" && <ActiveDownloadsStrip jobs={jobs} />}
      <TabPanel idPrefix="models" id={tab}>
        {tab === "installed" && <InstalledTab />}
        {tab === "explore" && <ExploreTab jobs={jobs} />}
        {tab === "downloads" && <QueryState query={downloads}>{(list) => <DownloadsTab jobs={list} />}</QueryState>}
        {tab === "profiles" && <ProfilesPanel />}
      </TabPanel>
    </Page>
  );
}
