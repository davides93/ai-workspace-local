import { useMemo, useState } from "react";
import { LanguageSelect } from "../../app/LanguageSelect";
import { useUiMode } from "../../app/useUiMode";
import { t, t as tr } from "../../shared/i18n";
import { useLiveAnnouncement } from "../../shared/lib/liveStatus";
import { useTheme } from "../../shared/lib/theme";
import { UI_MODE_LABEL, UI_MODES } from "../../shared/lib/uiMode";
import { useSystem } from "../../shared/query/system";
import {
  Button,
  EmptyState,
  Field,
  Icon,
  Input,
  LiveStatus,
  Page,
  PageHeader,
  QueryState,
  Section,
  Segmented,
} from "../../shared/ui";
import { MailAccountsEditor } from "../channels/components/MailAccountsEditor";
import { useBackgroundActions, useConfig, useSetConfig } from "./api";
import { BackgroundBlock } from "./components/BackgroundBlock";
import { BackupPanel } from "./components/BackupPanel";
import { FoldersPanel } from "./components/FoldersPanel";
import { HarnessControls } from "./components/HarnessControls";
import { LayerBar } from "./components/LayerBar";
import { PrivacyPanel } from "./components/PrivacyPanel";
import { SettingRow } from "./components/SettingRow";
import { UpdatePanel } from "./components/UpdatePanel";
import { VoiceBlock } from "./components/VoiceBlock";
import { changesSchedule, isPhoneOs, shouldAskNotifications } from "./model/background";
import {
  configTheme,
  groupSettings,
  isSimpleSetting,
  isTheme,
  LAYER_LABEL,
  THEME_LABEL,
  THEMES,
  type WritableLayer,
  winningLayer,
  writeLayerFor,
} from "./model/config";
import "./settings.css";

/** `#/settings` — the layered configuration (default → global → device → workspace) with the winning layer of every value. */
export function SettingsView() {
  const cfg = useConfig();
  const setConfig = useSetConfig();
  const [theme, setTheme] = useTheme();
  const [uiMode, setUiMode] = useUiMode();
  const [layer, setLayer] = useState<WritableLayer>("global");
  const [query, setQuery] = useState("");
  const [filtered, setFiltered] = useState(false);
  const [mailDirty, setMailDirty] = useState(false);
  const system = useSystem();
  const bg = useBackgroundActions();
  const os = system.data?.device.os;
  // The Mac App Store build works in the app's own folder, and the person grants more folders below: the workspace setting does nothing there.
  const sandboxed = system.data?.sandboxed === true;

  const simple = uiMode === "simple";
  const allGroups = useMemo(() => {
    if (!cfg.data) return [];
    return groupSettings(cfg.data.schema, "")
      .map((group) => ({
        ...group,
        entries: group.entries.filter(
          (entry) =>
            entry.key !== "update.channel" &&
            entry.key !== "voice.tts.voice" &&
            entry.key !== "connectors.mail.imap" &&
            !(sandboxed && entry.key === "workspace.root") &&
            (!simple || isSimpleSetting(entry.key)),
        ),
      }))
      .filter((group) => group.entries.length > 0);
  }, [cfg.data, sandboxed, simple]);
  const filteredGroups = useMemo(() => {
    if (!cfg.data) return [];
    if (!query.trim()) return allGroups;
    return groupSettings(cfg.data.schema, query)
      .map((group) => ({
        ...group,
        entries: group.entries.filter(
          (entry) =>
            entry.key !== "update.channel" &&
            entry.key !== "voice.tts.voice" &&
            entry.key !== "connectors.mail.imap" &&
            !(sandboxed && entry.key === "workspace.root") &&
            (!simple || isSimpleSetting(entry.key)),
        ),
      }))
      .filter((group) => group.entries.length > 0);
  }, [cfg.data, query, allGroups, sandboxed, simple]);
  const matchCount = useMemo(() => filteredGroups.reduce((n, g) => n + g.entries.length, 0), [filteredGroups]);
  const filterStatus = filtered
    ? matchCount === 0
      ? tr("settings.nessuna_impostazione_corrisponde")
      : t("ui.risultati_trovati", { n: matchCount })
    : null;
  const live = useLiveAnnouncement(filterStatus, { enabled: cfg.data !== undefined });
  const commit = (key: string, title: string, value: unknown) => {
    const before = cfg.data?.effective["proactive.level"];
    const targetLayer = simple ? writeLayerFor(cfg.data, key) : layer;
    setConfig.mutate(
      { layer: targetLayer, key, value, title, simple },
      {
        onSuccess: () => {
          if (!isPhoneOs(os) || !changesSchedule(key)) return;
          // The phone is told again what to schedule; the notification permission is asked only when the assistant is turned on.
          if (key === "proactive.level" && shouldAskNotifications(before, value))
            bg.askNotifications.mutate(undefined, { onSettled: () => bg.configure.mutate() });
          else bg.configure.mutate();
        },
      },
    );
    // The theme is applied here as well: the choice shows at once, whatever the layer says.
    if (key === "ui.theme" && isTheme(value)) setTheme(value);
  };
  const chooseTheme = (next: typeof theme) => {
    setTheme(next);
    commit("ui.theme", t("settings.tema"), next);
  };
  const wanted = configTheme(cfg.data);

  return (
    <Page>
      <PageHeader
        eyebrow={tr("nav.group_control")}
        title={tr("settings.impostazioni")}
        subtitle={simple ? tr("settings.subtitle_simple") : tr("settings.configurazione_a_strati_default_globale")}
        actions={
          <Segmented
            label={tr("settings.tema")}
            value={theme}
            onChange={chooseTheme}
            options={THEMES.map((t) => ({ id: t, label: THEME_LABEL[t] }))}
          />
        }
      />
      {!simple && cfg.data && wanted && wanted !== theme && (
        <p className="set-note text-sm">
          <Icon name="info" size={15} />
          <span>
            {tr("settings.la_configurazione_indica_il_tema", {
              p: LAYER_LABEL[winningLayer(cfg.data, "ui.theme")],
              p2: THEME_LABEL[wanted],
              p3: THEME_LABEL[theme],
            })}
          </span>
          <Button size="sm" onClick={() => setTheme(wanted)}>
            {tr("settings.usa_la_configurazione")}
          </Button>
        </p>
      )}

      <div className="panel set-mode">
        <div className="set-mode-text">
          <b>{tr("settings.modalita_dell_interfaccia")}</b>
          <span className="faint text-sm">
            {uiMode === "simple"
              ? tr("settings.semplice_mostra_solo_panoramica_chat")
              : tr("settings.la_vista_sviluppatore_mostra_tutte")}
          </span>
        </div>
        <Segmented
          label={tr("settings.modalita_dell_interfaccia")}
          value={uiMode}
          onChange={setUiMode}
          options={UI_MODES.map((m) => ({ id: m, label: UI_MODE_LABEL[m] }))}
        />
      </div>

      <div className="panel set-mode">
        <div className="set-mode-text">
          <b>{t("common.language")}</b>
          <span className="faint text-sm">{t("common.language_hint")}</span>
        </div>
        <LanguageSelect />
      </div>

      <PrivacyPanel />
      <UpdatePanel />
      {system.data?.folder_access && <FoldersPanel workspace={system.data.workspace_root} />}
      <BackupPanel />

      <LiveStatus message={live.message} />

      <QueryState query={cfg}>
        {(view) => {
          const byId = new Map(filteredGroups.map((g) => [g.section.id, g]));
          const connectorsVisible = byId.has("connectors");
          return (
            <>
              {!simple && <LayerBar view={view} layer={layer} onLayer={setLayer} />}
              <Field label={tr("settings.cerca_un_impostazione")} htmlFor="set-search" className="set-search">
                <Input
                  id="set-search"
                  type="search"
                  placeholder={
                    simple ? tr("settings.cerca_placeholder_simple") : tr("settings.nome_chiave_o_descrizione")
                  }
                  value={query}
                  onChange={(e) => {
                    setFiltered(true);
                    setQuery(e.target.value);
                  }}
                />
              </Field>
              {!connectorsVisible && mailDirty && (
                <p className="set-note text-sm" role="status">
                  <Icon name="info" size={15} />
                  <span>{tr("settings.modifiche_non_salvate_nascoste_posta")}</span>
                  <Button
                    size="sm"
                    onClick={() => {
                      setFiltered(true);
                      setQuery("");
                    }}
                  >
                    {tr("settings.mostra_sezione")}
                  </Button>
                </p>
              )}
              {filteredGroups.length === 0 && (
                <EmptyState
                  icon="search"
                  title={tr("settings.nessuna_impostazione_corrisponde")}
                  description={tr("settings.prova_con_un_altro_termine")}
                  action={
                    <Button
                      onClick={() => {
                        setFiltered(true);
                        setQuery("");
                      }}
                    >
                      {tr("settings.cancella_la_ricerca")}
                    </Button>
                  }
                />
              )}
              {allGroups.map(({ section }) => {
                const matched = byId.get(section.id);
                if (!matched && section.id !== "connectors") return null;
                const content = (
                  <Section title={section.title} hint={section.description}>
                    {!simple && section.id === "proactive" && (
                      <HarnessControls view={view} layer={layer} pending={setConfig.isPending} commit={commit} />
                    )}
                    {matched && (
                      <div className="panel">
                        <ul className="set-list">
                          {matched.entries.map((e) => (
                            <SettingRow
                              key={e.key}
                              view={view}
                              entry={e}
                              layer={layer}
                              simple={simple}
                              onCommit={commit}
                            />
                          ))}
                        </ul>
                      </div>
                    )}
                    {section.id === "connectors" && <MailAccountsEditor onDirtyChange={setMailDirty} />}
                    {section.id === "voice" && (
                      <VoiceBlock
                        picks={view.effective["voice.tts.voice"]}
                        onPick={(v) => commit("voice.tts.voice", t("settings.voce_neurale"), v)}
                      />
                    )}
                    {section.id === "proactive" && (
                      <BackgroundBlock os={os} level={view.effective["proactive.level"] as never} />
                    )}
                  </Section>
                );
                return section.id === "connectors" ? (
                  <div key={section.id} hidden={!matched}>
                    {content}
                  </div>
                ) : (
                  <div key={section.id}>{content}</div>
                );
              })}
            </>
          );
        }}
      </QueryState>
    </Page>
  );
}
