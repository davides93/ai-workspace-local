import { useCallback, useRef, useState } from "react";
import type { KbFetchUrlResult } from "../../shared/api/types";
import { addWithLimits } from "../../shared/lib/attachments";
import { toast } from "../../shared/lib/toast";
import { type PendingFile, toPending } from "./model/pending";

function webpageFilename(title: string): string {
  const cleaned = title
    .replace(/[\\/:*?"<>|\r\n]+/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 80);
  const base = cleaned || "webpage";
  return /\.(txt|md)$/i.test(base) ? base : `${base}.txt`;
}

/**
 * Files chosen for the next message. `add` keeps what fits the limits (the same as the server's)
 * and tells the person, in Italian, about everything else. They are not part of the draft: they
 * go away with the send and come back if it fails.
 */
export function useAttachments() {
  const [files, setFilesState] = useState<PendingFile[]>([]);
  // The latest list, so that the limits are checked (and said) once per batch, outside any state updater.
  const latest = useRef(files);
  const setFiles = useCallback((next: PendingFile[]) => {
    latest.current = next;
    setFilesState(next);
  }, []);

  const add = useCallback(
    (picked: File[], opts: { pasted?: boolean } = {}) => {
      if (picked.length === 0) return;
      const { files: next, errors } = addWithLimits(
        latest.current,
        picked.map((f) => toPending(f, opts.pasted)),
      );
      setFiles(next);
      for (const e of errors) toast(e, "crit");
    },
    [setFiles],
  );
  const addWebpage = useCallback(
    (page: KbFetchUrlResult): boolean => {
      const content = `Source: ${page.url}\nTitle: ${page.title}\n\n${page.text}`;
      const file = new File([content], webpageFilename(page.title), { type: "text/plain" });
      const { files: next, errors } = addWithLimits(latest.current, [toPending(file, false, page.url)]);
      setFiles(next);
      for (const e of errors) toast(e, "crit");
      return errors.length === 0;
    },
    [setFiles],
  );
  const remove = useCallback((key: string) => setFiles(latest.current.filter((f) => f.key !== key)), [setFiles]);
  const clear = useCallback(() => setFiles([]), [setFiles]);
  /** Puts back the files of a message that could not be sent, before anything chosen since. */
  const restore = useCallback((back: PendingFile[]) => setFiles(addWithLimits(back, latest.current).files), [setFiles]);

  /** The files as they are now, also before the next render. */
  const peek = useCallback(() => latest.current, []);

  return { files, add, addWebpage, remove, clear, restore, peek };
}
