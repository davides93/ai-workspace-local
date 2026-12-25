import { useEffect, useRef, useState } from "react";
import { t } from "../../../shared/i18n";
import { errorMessage } from "../../../shared/lib/errors";
import { useLiveAnnouncement } from "../../../shared/lib/liveStatus";
import { Button, Field, Input, LiveStatus } from "../../../shared/ui";
import { useKbSearch } from "../api";
/** Tries the search the assistant uses: shows the passages found, with the document they come from. */
export function SearchBox({ collectionName, topK }: { collectionName?: string; topK?: number }) {
  const search = useKbSearch();
  const [q, setQ] = useState("");
  const live = useLiveAnnouncement();
  const activeCollectionRef = useRef<{ mounted: boolean; collectionName: string | undefined }>({
    mounted: true,
    collectionName,
  });
  useEffect(() => {
    activeCollectionRef.current = { mounted: true, collectionName };
    return () => {
      activeCollectionRef.current = { mounted: false, collectionName: undefined };
    };
  }, [collectionName]);
  const result = search.data;
  return (
    <section className="kb-search" aria-label={t("documents.cerca_nei_documenti")}>
      <h3>{t("documents.prova_a_cercare")}</h3>
      <form
        className="kb-search-form"
        onSubmit={(e) => {
          e.preventDefault();
          const trimmed = q.trim();
          if (!trimmed) return;
          const targetCollection = collectionName;
          search.mutate(
            { query: trimmed, collection: targetCollection, max_results: topK ?? 5 },
            {
              onSuccess: (data) => {
                if (
                  !activeCollectionRef.current.mounted ||
                  activeCollectionRef.current.collectionName !== targetCollection
                ) {
                  return;
                }
                live.announce(
                  data.hits.length === 0
                    ? t("documents.non_ho_trovato_nulla_in")
                    : t("ui.risultati_trovati", { n: data.hits.length }),
                );
              },
            },
          );
        }}
      >
        <Field label={t("documents.cosa_cerchi")} htmlFor="kb-q" className="grow">
          <Input
            id="kb-q"
            type="search"
            value={q}
            placeholder={t("documents.ad_esempio_quanto_costa_l")}
            onChange={(e) => setQ(e.target.value)}
          />
        </Field>
        <Button type="submit" icon="search" disabled={!q.trim() || search.isPending}>
          {t("documents.cerca")}
        </Button>
      </form>
      <LiveStatus message={live.message} />
      {search.isError && (
        <p className="kb-error text-sm" role="alert">
          {errorMessage(search.error)}
        </p>
      )}
      {result && result.hits.length === 0 && <p className="muted text-sm">{t("documents.non_ho_trovato_nulla_in")}</p>}
      {result && result.hits.length > 0 && (
        <ol className="kb-hits">
          {result.hits.map((h) => (
            <li key={h.chunk_id} className="kb-hit">
              <p className="kb-hit-title">
                <b>{h.document_name}</b>{" "}
                <span className="faint text-xs">
                  {t("documents.parte", { part: h.part, collection_name: h.collection_name })}
                </span>
              </p>
              <p className="kb-hit-text text-sm">{h.text}</p>
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}
