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
  Icon,
  Input,
  LiveStatus,
  Page,
  PageHeader,
  Pill,
  QueryState,
  Section,
  Segmented,
} from "../../shared/ui";
import { useMailAccounts } from "../channels/api";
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
  hasOwn,
  isSimpleSetting,
  isTheme,
  LAYER_LABEL,
  matchInlineEditors,
  matchTopLevelPanels,
  optionLabel,
  overriddenBy,
  panelOwnedKeys,
  SECTIONS,
  type SettingEntry,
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
  const hasFolders = Boolean(system.data?.folder_access);
  const phone = isPhoneOs(os);

  const simple = uiMode === "simple";
  const mailAccounts = useMailAccounts();
  // Simple mode hides the IMAP editor only when there is nothing to see or to lose: no saved account and no unsaved edit.
  const showMail = !simple || mailDirty || (mailAccounts.data?.length ?? 0) > 0;
  const trimmedQuery = query.trim();
  const ownedKeys = useMemo(() => panelOwnedKeys({ sandboxed }), [sandboxed]);
  const includeSchemaEntry = useMemo(
    () => (entry: SettingEntry) =>
      !ownedKeys.has(entry.key) &&
      entry.key !== "voice.tts.voice" &&
      entry.key !== "connectors.mail.imap" &&
      (!simple || isSimpleSetting(entry.key)),
    [ownedKeys, simple],
  );
  const allGroups = useMemo(() => {
    if (!cfg.data) return [];
    return groupSettings(cfg.data.schema, "")
      .map((group) => ({
        ...group,
        entries: group.entries.filter(includeSchemaEntry),
      }))
      .filter((group) => group.entries.length > 0);
  }, [cfg.data, includeSchemaEntry]);
  const filteredGroups = useMemo(() => {
    if (!cfg.data) return [];
    if (!trimmedQuery) return allGroups;
    return groupSettings(cfg.data.schema, query)
      .map((group) => ({
        ...group,
        entries: group.entries.filter(includeSchemaEntry),
      }))
      .filter((group) => group.entries.length > 0);
  }, [cfg.data, query, trimmedQuery, allGroups, includeSchemaEntry]);

  const matchedTopPanels = useMemo(
    () => matchTopLevelPanels(query, { simple, hasFolders }),
    [query, simple, hasFolders],
  );
  const visiblePanels = useMemo(() => new Set(matchedTopPanels), [matchedTopPanels]);
  const matchedInlineEditors = useMemo(
    () => matchInlineEditors(query, { simple, isPhone: phone, showMail }),
    [query, simple, phone, showMail],
  );
  const inlineMatchesBySection = useMemo(() => {
    const bySection = new Map<string, Set<string>>();
    for (const editor of matchedInlineEditors) {
      const set = bySection.get(editor.sectionId) ?? new Set<string>();
      set.add(editor.id);
      bySection.set(editor.sectionId, set);
    }
    return bySection;
  }, [matchedInlineEditors]);

  const allSectionList = useMemo(() => {
    const known = new Set(allGroups.map((g) => g.section.id));
    const extra = SECTIONS.filter((s) => !known.has(s.id) && inlineMatchesBySection.has(s.id));
    return [...allGroups.map((g) => g.section), ...extra];
  }, [allGroups, inlineMatchesBySection]);

  const totalSearchableSections = (hasFolders ? 7 : 6) + allSectionList.length;
  const matchCount = useMemo(() => {
    const schemaCount = filteredGroups.reduce((n, g) => n + g.entries.length, 0);
    return schemaCount + matchedTopPanels.length + matchedInlineEditors.length;
  }, [filteredGroups, matchedTopPanels, matchedInlineEditors]);

  const connectorsVisible =
    !trimmedQuery ||
    filteredGroups.some((g) => g.section.id === "connectors") ||
    inlineMatchesBySection.has("connectors");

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
          if (!phone || !changesSchedule(key)) return;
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
  const modeOverriddenBy = !simple && cfg.data ? overriddenBy(cfg.data, layer, "ui.mode") : null;
  const langOverriddenBy = !simple && cfg.data ? overriddenBy(cfg.data, layer, "ui.language") : null;
  const clearSearch = () => {
    setFiltered(true);
    setQuery("");
  };

  return (
    <Page>
      <PageHeader
        eyebrow={tr("nav.group_control")}
        title={tr("settings.impostazioni")}
        subtitle={simple ? tr("settings.subtitle_simple") : tr("settings.configurazione_a_strati_default_globale")}
        actions={
          visiblePanels.has("theme") ? (
            <div className="set-head-theme">
              <Segmented
                label={tr("settings.tema")}
                value={theme}
                onChange={chooseTheme}
                options={THEMES.map((t) => ({ id: t, label: THEME_LABEL[t] }))}
              />
              {!simple && <Pill tone="neutral">{tr("settings.writes_to_layer", { layer: LAYER_LABEL[layer] })}</Pill>}
            </div>
          ) : undefined
        }
      />

      <div className="panel set-search-panel">
        <div className="set-search-head">
          <label htmlFor="set-search" className="field-label">
            {tr("settings.cerca_un_impostazione")}
          </label>
          <span className="faint text-xs" data-testid="settings-search-count">
            {trimmedQuery
              ? matchCount === 0
                ? tr("settings.nessuna_impostazione_corrisponde")
                : t("ui.risultati_trovati", { n: matchCount })
              : tr("settings.tutte_le_sezioni_ricercabili", { n: totalSearchableSections })}
          </span>
        </div>
        <Input
          id="set-search"
          type="search"
          placeholder={simple ? tr("settings.cerca_placeholder_simple") : tr("settings.nome_chiave_o_descrizione")}
          value={query}
          onChange={(e) => {
            setFiltered(true);
            setQuery(e.target.value);
          }}
        />
      </div>

      {!simple && cfg.data && <LayerBar view={cfg.data} layer={layer} onLayer={setLayer} />}

      <LiveStatus message={live.message} />

      {!connectorsVisible && mailDirty && (
        <p className="set-note text-sm" role="status">
          <Icon name="info" size={15} />
          <span>{tr("settings.modifiche_non_salvate_nascoste_posta")}</span>
          <Button size="sm" onClick={clearSearch}>
            {tr("settings.mostra_sezione")}
          </Button>
        </p>
      )}

      {trimmedQuery && matchCount === 0 && (
        <EmptyState
          icon="search"
          title={tr("settings.nessuna_impostazione_corrisponde")}
          description={tr("settings.prova_con_un_altro_termine")}
          action={<Button onClick={clearSearch}>{tr("settings.cancella_la_ricerca")}</Button>}
        />
      )}

      {visiblePanels.has("theme") && !simple && cfg.data && wanted && wanted !== theme && (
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

      {visiblePanels.has("uiMode") && (
        <div className="panel set-mode">
          <div className="set-mode-main">
            <div className="set-mode-text">
              <div className="set-title-row">
                <b>{tr("settings.modalita_dell_interfaccia")}</b>
                {!simple && <Pill tone="neutral">{tr("settings.writes_to_layer", { layer: LAYER_LABEL[layer] })}</Pill>}
              </div>
              <span className="faint text-sm">
                {uiMode === "simple"
                  ? tr("settings.semplice_mostra_solo_panoramica_chat")
                  : tr("settings.la_vista_sviluppatore_mostra_tutte")}
              </span>
            </div>
            <Segmented
              label={tr("settings.modalita_dell_interfaccia")}
              value={uiMode}
              onChange={(next) => setUiMode(next, simple ? undefined : layer)}
              options={UI_MODES.map((m) => ({ id: m, label: UI_MODE_LABEL[m] }))}
            />
          </div>
          {modeOverriddenBy && cfg.data && (
            <p className="set-warn text-xs">
              <Icon name="alert" size={13} />
              <span>
                {hasOwn(cfg.data, layer, "ui.mode")
                  ? tr("settings.lo_strato_lo_sovrascrive", { p: LAYER_LABEL[modeOverriddenBy] })
                  : tr("settings.lo_strato_definisce_gia_un", { p: LAYER_LABEL[modeOverriddenBy] })}
                {tr("settings.il_valore_effettivo_resta")}
                <b>{optionLabel("ui.mode", String(cfg.data.effective["ui.mode"] ?? uiMode))}</b>.
              </span>
            </p>
          )}
        </div>
      )}

      {visiblePanels.has("language") && (
        <div className="panel set-mode">
          <div className="set-mode-main">
            <div className="set-mode-text">
              <div className="set-title-row">
                <b>{t("common.language")}</b>
                {!simple && <Pill tone="neutral">{tr("settings.writes_to_layer", { layer: LAYER_LABEL[layer] })}</Pill>}
              </div>
              <span className="faint text-sm">{t("common.language_hint")}</span>
            </div>
            <LanguageSelect layer={simple ? undefined : layer} />
          </div>
          {langOverriddenBy && cfg.data && (
            <p className="set-warn text-xs">
              <Icon name="alert" size={13} />
              <span>
                {hasOwn(cfg.data, layer, "ui.language")
                  ? tr("settings.lo_strato_lo_sovrascrive", { p: LAYER_LABEL[langOverriddenBy] })
                  : tr("settings.lo_strato_definisce_gia_un", { p: LAYER_LABEL[langOverriddenBy] })}
                {tr("settings.il_valore_effettivo_resta")}
                <b>{optionLabel("ui.language", String(cfg.data.effective["ui.language"] ?? "auto"))}</b>.
              </span>
            </p>
          )}
        </div>
      )}

      {visiblePanels.has("privacy") && <PrivacyPanel layer={layer} simple={simple} showLayerScope={!simple} />}
      {visiblePanels.has("updates") && <UpdatePanel />}
      {hasFolders && visiblePanels.has("folders") && <FoldersPanel workspace={system.data!.workspace_root} />}
      {visiblePanels.has("backup") && <BackupPanel />}

      <QueryState query={cfg}>
        {(view) => {
          const byId = new Map(filteredGroups.map((g) => [g.section.id, g]));
          return (
            <>
              {allSectionList.map((section) => {
                const matched = byId.get(section.id);
                const inlineMatched = inlineMatchesBySection.get(section.id);
                const sectionVisible = Boolean(matched || inlineMatched);
                if (!sectionVisible && (!showMail || section.id !== "connectors")) return null;
                const showHarness =
                  !simple && section.id === "proactive" && (!trimmedQuery || matched || inlineMatched?.has("harness"));
                const showVoice = section.id === "voice" && (!trimmedQuery || matched || inlineMatched?.has("voice"));
                const showBackground =
                  section.id === "proactive" && (!trimmedQuery || matched || inlineMatched?.has("background"));
                const content = (
                  <Section title={section.title} hint={section.description}>
                    {showHarness && (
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
                    {showMail && section.id === "connectors" && <MailAccountsEditor onDirtyChange={setMailDirty} />}
                    {showVoice && (
                      <VoiceBlock
                        picks={view.effective["voice.tts.voice"]}
                        onPick={(v) => commit("voice.tts.voice", t("settings.voce_neurale"), v)}
                      />
                    )}
                    {showBackground && <BackgroundBlock os={os} level={view.effective["proactive.level"] as never} />}
                  </Section>
                );
                return showMail && section.id === "connectors" ? (
                  <div key={section.id} hidden={!sectionVisible}>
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
