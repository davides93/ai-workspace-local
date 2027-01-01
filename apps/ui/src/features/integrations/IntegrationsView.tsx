import { useMemo, useState } from "react";
import { useApi } from "../../shared/api/context";
import { t } from "../../shared/i18n";
import { serviceBaseUrl } from "../../shared/lib/baseUrl";
import { Page, PageHeader, TabPanel, Tabs } from "../../shared/ui";
import { useLanAddress } from "./api";
import { AccessPanel, type Audience } from "./components/AccessPanel";
import { ClientsGuide } from "./components/ClientsGuide";
import { EndpointCard } from "./components/EndpointCard";
import { LiveTrafficPanel } from "./components/LiveTrafficPanel";
import { RemoteAgentsPanel } from "./components/RemoteAgentsPanel";
import { buildEndpoints, lanBaseUrl, type SnippetLang } from "./model/snippets";
import "./integrations.css";

type IntegrationsTab = "endpoints" | "live";

/** `#/integrations` — the endpoints other programs use to reach models, tools and agents, plus live `/v1/*` traffic. */
export function IntegrationsView() {
  const api = useApi();
  const lan = useLanAddress();
  const [tab, setTab] = useState<IntegrationsTab>("endpoints");
  const [audience, setAudience] = useState<Audience>("local");
  const [lang, setLang] = useState<SnippetLang>("curl");
  const base = audience === "lan" ? lanBaseUrl(lan.data) : serviceBaseUrl({ native: api.capabilities.native });
  const endpoints = useMemo(() => buildEndpoints(base, { token: audience === "lan" }), [base, audience]);

  return (
    <Page>
      <PageHeader
        eyebrow={t("nav.group_capabilities")}
        title={t("integrations.integrazioni")}
        subtitle={t("integrations.gli_endpoint_con_cui_altri")}
      />
      <Tabs<IntegrationsTab>
        idPrefix="integrations"
        label={t("integrations.tab_label")}
        value={tab}
        onChange={setTab}
        tabs={[
          { id: "endpoints", label: t("integrations.tab_endpoints") },
          { id: "live", label: t("integrations.tab_live_traffic") },
        ]}
      />
      {tab === "endpoints" ? (
        <TabPanel idPrefix="integrations" id="endpoints">
          <div className="stack stack-lg">
            <AccessPanel audience={audience} onAudience={setAudience} lanAddress={lan.data} />
            {endpoints.map((e) => (
              <EndpointCard key={e.id} endpoint={e} lang={lang} onLang={setLang} needsToken={audience === "lan"} />
            ))}
            <ClientsGuide base={base} token={audience === "lan"} />
            <RemoteAgentsPanel />
          </div>
        </TabPanel>
      ) : (
        <TabPanel idPrefix="integrations" id="live">
          <LiveTrafficPanel />
        </TabPanel>
      )}
    </Page>
  );
}
