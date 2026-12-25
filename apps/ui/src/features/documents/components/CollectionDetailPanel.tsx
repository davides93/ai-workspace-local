import { useState } from "react";
import type { KbCollection, KbJob } from "../../../shared/api/types";
import { t } from "../../../shared/i18n";
import { Button } from "../../../shared/ui";
import { coverageText, isRunning } from "../model/kb";
import { AddDocuments } from "./AddDocuments";
import { DocumentList } from "./DocumentList";
import { LinkedFolders } from "./LinkedFolders";
import { RagSettingsDrawer } from "./RagSettingsDrawer";
import { SearchBox } from "./SearchBox";

interface Props {
  collection: KbCollection;
  jobs: KbJob[];
  /** True when talking to the local machine; paired remote devices see the linked folders read-only. */
  local: boolean;
  developer: boolean;
  showHeading: boolean;
}

/** Shared collection metadata, upload controls, linked folders, document list, and search box for both document surfaces. */
export function CollectionDetailPanel({ collection, jobs, local, developer, showHeading }: Props) {
  const [ragOpen, setRagOpen] = useState(false);
  const coverage = coverageText(collection);
  const showTitle = showHeading || Boolean(collection.description || coverage);

  return (
    <>
      {showTitle && (
        <div className="kb-title">
          {showHeading && (
            <div className="kb-title-row">
              <h2>{collection.name}</h2>
              <Button icon="sliders" size="sm" onClick={() => setRagOpen(true)}>
                {t("documents.rag_settings")}
              </Button>
            </div>
          )}
          {collection.description && <p className="muted text-sm">{collection.description}</p>}
          {coverage && <p className="faint text-xs">{coverage}</p>}
        </div>
      )}
      <AddDocuments collectionId={collection.id} jobs={jobs} developer={developer} />
      <LinkedFolders collectionId={collection.id} jobs={jobs} local={local} />
      <DocumentList collectionId={collection.id} />
      <SearchBox collectionName={collection.name} topK={collection.top_k} />
      {ragOpen && (
        <RagSettingsDrawer
          key={collection.id}
          collection={collection}
          running={jobs.some((j) => j.collection_id === collection.id && isRunning(j))}
          onClose={() => setRagOpen(false)}
        />
      )}
    </>
  );
}
