import { useMemo, useState } from "react";
import { setQuery, useQueryParams } from "../../../app/router";
import type { CatalogModel, DownloadProgress, LocalModel } from "../../../shared/api/types";
import { t, tNode, t as tr } from "../../../shared/i18n";
import { formatContext, formatParams, formatPercent, formatSpeed } from "../../../shared/lib/format";
import { isApplePhoneOrTablet } from "../../../shared/lib/platform";
import { matchesQuery } from "../../../shared/lib/text";
import { toast } from "../../../shared/lib/toast";
import {
  Button,
  EmptyState,
  Field,
  Icon,
  Input,
  Meter,
  Pill,
  QueryState,
  Segmented,
  Skeleton,
} from "../../../shared/ui";
import { useCancelDownload, useCatalog, useModelProviders, useModels, usePullModel } from "../api";
import { hiddenCount } from "../model/adviser";
import { catalogSize, catalogState, findCatalogJob } from "../model/catalog";
import { etaSeconds, formatEta, progressRatio } from "../model/downloads";
import { filterCatalog } from "../model/filters";
import { findInstalled, findSystem, galleryModels } from "../model/gallery";
import { discoverProviders, hasSettings, isUrlProvider, pickProvider, providerNote } from "../model/providers";
import { useQueryText } from "../useQueryText";
import { CatalogCard } from "./CatalogCard";
import { FitPill } from "./common";
import { InlineError } from "./HubError";
import { SystemPreview } from "./InstalledCard";
import { ModelSearch } from "./ModelSearch";
import { useProviderAuthDialog } from "./ProviderAuthDialog";
import { ProviderPicker } from "./ProviderPicker";
import { ShowAllToggle, useRunnableFilter } from "./ShowAll";
import { UrlPullForm } from "./UrlPullForm";
import { UseInProfileDialog } from "./UseInProfileDialog";

type ExploreSource = "curated" | "providers";
type CuratedPreset = "all" | "fit" | "device";

function resolveSource(query: Record<string, string>): ExploreSource {
  if (query.source === "providers") return "providers";
  if (query.source === "curated") return "curated";
  if (query.provider || query.url) return "providers";
  return "curated";
}

function resolvePreset(query: Record<string, string>, appleMobile: boolean): CuratedPreset {
  if (query.preset === "device") return "device";
  if (query.preset === "all") return "all";
  if (query.preset === "fit" || query.compat === "1") return "fit";
  return appleMobile ? "device" : "all";
}

/** Unified model discovery: curated catalog (with device-ready picks) and live online providers (including direct URL pull). */
export function ExploreTab({ jobs }: { jobs: DownloadProgress[] }) {
  const query = useQueryParams();
  const source = resolveSource(query);

  const switchSource = (next: ExploreSource) => {
    if (next === "providers") {
      setQuery({ source: "providers", preset: "", compat: "", tutti: "" });
    } else {
      setQuery({ source: "", provider: "", format: "", sort: "", url: "" });
    }
  };

  return (
    <div className="stack stack-lg">
      <div className="mh-explore-source">
        <Segmented
          label={t("models.sorgente_modelli")}
          value={source}
          onChange={switchSource}
          options={[
            { id: "curated", label: t("models.curati") },
            { id: "providers", label: t("models.provider_online") },
          ]}
        />
      </div>
      {source === "providers" ? <ProvidersExplore /> : <CuratedExplore jobs={jobs} />}
    </div>
  );
}

function CuratedExplore({ jobs }: { jobs: DownloadProgress[] }) {
  const catalog = useCatalog();
  const models = useModels();
  return (
    <QueryState
      query={catalog}
      skeleton={
        <div className="mh-grid">
          {Array.from({ length: 6 }, (_, i) => (
            <Skeleton key={i} height={260} className="skeleton-card" />
          ))}
        </div>
      }
    >
      {(list) => <CuratedList list={list} jobs={jobs} installed={models.data ?? []} />}
    </QueryState>
  );
}

function CuratedList({
  list,
  jobs,
  installed,
}: {
  list: CatalogModel[];
  jobs: DownloadProgress[];
  installed: LocalModel[];
}) {
  const query = useQueryParams();
  const appleMobile = isApplePhoneOrTablet();
  const preset = resolvePreset(query, appleMobile);
  const [text, setText] = useQueryText("q");
  const { simple, showAll } = useRunnableFilter();
  const auth = useProviderAuthDialog();
  const [use, setUse] = useState<LocalModel | null>(null);

  const fitOnly = simple ? !showAll : preset === "fit";
  const deviceList = useMemo(() => galleryModels(list), [list]);

  const shown = useMemo(() => {
    if (preset === "device") {
      if (!text.trim()) return deviceList;
      return deviceList.filter((c) =>
        matchesQuery(
          `${c.name} ${c.family} ${c.publisher} ${c.format} ${c.quant} ${c.tags.join(" ")} ${c.capabilities.join(" ")}`,
          text,
        ),
      );
    }
    return filterCatalog(list, { q: text, fitOnly });
  }, [preset, deviceList, list, text, fitOnly]);

  const setPreset = (next: CuratedPreset) => {
    if (next === "device") {
      setQuery({ preset: appleMobile ? "" : "device", compat: "" });
    } else if (next === "fit") {
      setQuery({ preset: appleMobile ? "fit" : "", compat: "1" });
    } else {
      setQuery({ preset: appleMobile ? "all" : "", compat: "" });
    }
  };

  const totalForCount = preset === "device" ? deviceList.length : list.length;

  return (
    <div className="stack stack-lg">
      <h2 className="sr-only">
        {preset === "device" ? t("models.galleria_dei_modelli") : t("models.catalogo_consigliato")}
      </h2>
      <p className="muted text-sm">
        {preset === "device" ? t("models.modelli_che_girano_sul_dispositivo") : t("models.modelli_scelti_e_provati_la")}
      </p>
      <div className="mh-toolbar" role="search">
        <Field label={t("models.cerca_nel_catalogo")} htmlFor="cat-q" className="mh-search">
          <Input
            id="cat-q"
            type="search"
            placeholder={t("models.agent_vision_mobile_coding")}
            value={text}
            onChange={(e) => setText(e.target.value)}
          />
        </Field>
        {simple ? (
          <ShowAllToggle showAll={showAll} hidden={hiddenCount(list)} />
        ) : (
          <div className="field">
            <span className="field-label">{t("models.mostra")}</span>
            <Segmented
              label={t("models.filtro_di_compatibilita")}
              value={preset}
              onChange={setPreset}
              options={[
                { id: "all", label: t("models.tutti") },
                { id: "fit", label: t("models.che_ci_stanno") },
                { id: "device", label: t("models.scelti_per_dispositivo") },
              ]}
            />
          </div>
        )}
      </div>
      <p className="mh-count" role="status" aria-live="polite">
        {shown.length === totalForCount
          ? t("models.modelli_2", { length: totalForCount })
          : t("models.di_modelli", { length: shown.length, length2: totalForCount })}
      </p>
      {shown.length === 0 ? (
        preset === "device" && !text.trim() ? (
          <EmptyState
            icon="cube"
            title={t("models.nessun_modello_in_galleria")}
            description={t("models.apri_il_catalogo_per_vedere")}
            action={<Button onClick={() => setPreset("all")}>{t("models.apri_il_catalogo")}</Button>}
          />
        ) : (
          <EmptyState
            icon="search"
            title={t("models.nessun_modello_corrisponde")}
            description={t("models.cambia_la_ricerca_o_mostra")}
          />
        )
      ) : preset === "device" ? (
        <div className="mh-grid mh-gallery">
          {shown.map((c) => (
            <GalleryCard
              key={c.id}
              model={c}
              job={findCatalogJob(jobs, c)}
              local={findInstalled(c, installed) ?? findSystem(c, installed)}
              onUse={setUse}
              onSetToken={() => auth.open("hf")}
            />
          ))}
        </div>
      ) : (
        <div className="mh-grid">
          {shown.map((c) => (
            <CatalogCard
              key={c.id}
              model={c}
              job={findCatalogJob(jobs, c)}
              local={findInstalled(c, installed) ?? findSystem(c, installed)}
              onUse={setUse}
              onSetToken={() => auth.open("hf")}
            />
          ))}
        </div>
      )}
      {use && <UseInProfileDialog model={use} onClose={() => setUse(null)} />}
      {auth.dialog}
    </div>
  );
}

function ProvidersExplore() {
  const providers = useModelProviders();
  const requested = useQueryParams().provider;
  const auth = useProviderAuthDialog();
  return (
    <QueryState query={providers}>
      {(all) => {
        const offered = discoverProviders(all);
        const provider = pickProvider(offered, requested);
        const info = offered.find((p) => p.id === provider);
        const note = providerNote(provider);
        const thin = !!info && !note && !info.homepage && !hasSettings(info);
        return (
          <div className="stack stack-lg">
            <h2 className="sr-only">{t("models.scopri_nuovi_modelli")}</h2>
            <ProviderPicker
              providers={offered}
              value={provider}
              onChange={(id) => setQuery({ source: "providers", provider: id, q: "", format: "", sort: "", url: "" })}
            />
            {info && (
              <section
                className={thin ? "mh-provider-bar thin" : "mh-provider-bar"}
                aria-label={t("models.informazioni_su", { name: info.name })}
              >
                <div className="grow stack stack-sm">
                  {/* The cards carry the description on wide screens; on phones they are too small for it. */}
                  <p className="text-sm mh-bar-desc">{info.description}</p>
                  {note && <p className="faint text-sm">{note}</p>}
                  {info.homepage && (
                    <a className="link-more text-sm" href={info.homepage} target="_blank" rel="noreferrer noopener">
                      {tNode(
                        "models.sito_di",
                        {
                          el: <Icon name="external" size={13} />,
                          span: <span className="sr-only">{t("models.si_apre_in_una_nuova")}</span>,
                        },
                        { name: info.name },
                      )}
                    </a>
                  )}
                </div>
                {hasSettings(info) && (
                  <Button size="sm" icon="key" onClick={() => auth.open(info.id)}>
                    {info.auth !== "none" ? t("models.token_e_impostazioni") : t("models.impostazioni")}
                  </Button>
                )}
              </section>
            )}
            {isUrlProvider(provider) ? (
              <UrlPullForm />
            ) : (
              <ModelSearch key={provider} provider={provider} info={info} onSetToken={() => auth.open(provider)} />
            )}
            {auth.dialog}
          </div>
        );
      }}
    </QueryState>
  );
}

function GalleryCard({
  model: c,
  job,
  local,
  onUse,
  onSetToken,
}: {
  model: CatalogModel;
  job?: DownloadProgress;
  local?: LocalModel;
  onUse: (m: LocalModel) => void;
  onSetToken: () => void;
}) {
  const pull = usePullModel({ handled: true });
  const cancel = useCancelDownload();
  const [preview, setPreview] = useState(false);
  const state = catalogState(c, job);
  const eta = job ? etaSeconds(job) : null;
  const system = state === "system";
  return (
    <article
      className="mh-card mh-gallery-card"
      data-fit={!system ? c.fit || undefined : undefined}
      aria-label={c.name}
    >
      <header className="mh-card-head">
        <div className="mh-title">
          <h3 className="ellipsis" title={c.name}>
            {c.name}
          </h3>
          <span className="faint text-xs ellipsis">
            {c.publisher} · {formatParams(c.params_b)} · {formatContext(c.context_length)}
          </span>
        </div>
        {system ? (
          <Pill tone="info" title={tr("models.fornito_dal_sistema_operativo")}>
            {t("models.di_sistema")}
          </Pill>
        ) : (
          <FitPill fit={c.fit} detail={c.fit_detail} />
        )}
      </header>
      <p className="mh-desc">{c.description}</p>
      {!system && c.fit_detail && <p className="faint text-xs">{c.fit_detail}</p>}

      <footer className="mh-card-foot">
        {state === "downloading" && job ? (
          <div className="grow stack stack-sm">
            <Meter label={t("models.download_di", { name: c.name })} value={job.received} max={job.total} />
            <div className="row row-between text-xs faint num">
              <span>
                {job.status === "queued"
                  ? t("models.in_coda")
                  : job.status === "verifying"
                    ? t("models.verifica")
                    : formatPercent(progressRatio(job))}
                {job.status === "running" && job.speed_bps > 0 && ` · ${formatSpeed(job.speed_bps)}`}
                {eta !== null && t("models.mancano", { p: formatEta(eta) })}
              </span>
              <Button size="sm" variant="ghost" onClick={() => cancel.mutate(job.id)} disabled={cancel.isPending}>
                {t("models.annulla")}
              </Button>
            </div>
          </div>
        ) : (
          <>
            {(state === "ready" || state === "blocked") && (
              <Button
                variant="primary"
                icon="download"
                disabled={state === "blocked" || pull.isPending}
                title={state === "blocked" ? c.fit_detail : undefined}
                onClick={() =>
                  pull.mutate(c.id, { onSuccess: () => toast(t("models.download_avviato", { name: c.name })) })
                }
              >
                {pull.isPending
                  ? t("models.avvio")
                  : state === "blocked"
                    ? t("models.non_compatibile")
                    : catalogSize(c)
                      ? t("models.scarica_2", { p: catalogSize(c)! })
                      : t("models.scarica")}
              </Button>
            )}
            {local && (
              <Button variant="primary" onClick={() => setPreview(true)}>
                {t("models.prova")}
              </Button>
            )}
            {local && (
              <Button icon="link" onClick={() => onUse(local)}>
                {t("models.usa_nel_profilo")}
              </Button>
            )}
            {state === "installed" && !local && (
              <Pill tone="ok">
                <Icon name="check" size={13} /> {t("models.installato")}
              </Pill>
            )}
            {system && !local && (
              <span className="faint text-xs">{t("models.non_disponibile_su_questo_dispositivo")}</span>
            )}
          </>
        )}
      </footer>
      {preview && local && <SystemPreview model={local} onClose={() => setPreview(false)} />}
      {pull.isError && <InlineError error={pull.error} onSetToken={onSetToken} />}
    </article>
  );
}
