import type { ReactNode } from "react";
import type { KbCollection, KbJob } from "../../../shared/api/types";
import { coverageText } from "../model/kb";
import { AddDocuments } from "./AddDocuments";
import { DocumentList } from "./DocumentList";
import { SearchBox } from "./SearchBox";

interface Props {
  collection: KbCollection;
  jobs: KbJob[];
  developer: boolean;
  showHeading: boolean;
  headingAction?: ReactNode;
}

/** Shared collection metadata, upload controls, document list, and search box for both document surfaces. */
export function CollectionDetailPanel({ collection, jobs, developer, showHeading, headingAction }: Props) {
  const coverage = coverageText(collection);
  const showTitle = showHeading || Boolean(collection.description || coverage);

  return (
    <>
      {showTitle && (
        <div className="kb-title">
          {showHeading &&
            (headingAction ? (
              <div className="kb-title-row">
                <h2>{collection.name}</h2>
                {headingAction}
              </div>
            ) : (
              <h2>{collection.name}</h2>
            ))}
          {collection.description && <p className="muted text-sm">{collection.description}</p>}
          {coverage && <p className="faint text-xs">{coverage}</p>}
        </div>
      )}
      <AddDocuments collectionId={collection.id} jobs={jobs} developer={developer} />
      <DocumentList collectionId={collection.id} />
      <SearchBox collectionName={collection.name} topK={collection.top_k} />
    </>
  );
}
