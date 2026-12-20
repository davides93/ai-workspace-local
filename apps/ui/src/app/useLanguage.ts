import { useCallback, useEffect, useRef } from "react";
import { useConfig, useSetConfig } from "../features/settings/api";
import { winningLayer } from "../features/settings/model/config";
import { isLanguageSetting, type LanguageSetting, setLanguageSetting, t, useLanguageSetting } from "../shared/i18n";

/** Keeps a remounted App from reverting an in-flight language switch to the stale cached config value. */
let pendingLanguageSave: LanguageSetting | null = null;

/**
 * The language setting (`ui.language`: `auto`, `it`, `en`) and a setter. Like the interface mode,
 * the configuration decides; the last known value is kept on the device so the first paint is
 * already in the right language. `auto` follows the browser / operating system language.
 */
export function useLanguage(): [LanguageSetting, (next: LanguageSetting) => void] {
  const stored = useLanguageSetting();
  const cfg = useConfig();
  const setConfig = useSetConfig();
  const view = cfg.data;
  const fromConfig = view?.effective["ui.language"];
  const seqRef = useRef(0);

  // Follow the configuration when it says something else (another device, or the Impostazioni list).
  useEffect(() => {
    if (isLanguageSetting(fromConfig) && pendingLanguageSave === null) {
      void setLanguageSetting(fromConfig).catch(() => {});
    }
  }, [fromConfig]);

  const set = useCallback(
    (next: LanguageSetting) => {
      const before = isLanguageSetting(fromConfig) ? fromConfig : stored;
      const winner = view ? winningLayer(view, "ui.language") : "global";
      const seq = ++seqRef.current;
      pendingLanguageSave = next;
      void setLanguageSetting(next)
        .then(() => {
          if (seq !== seqRef.current) return;
          return setConfig
            .mutateAsync({
              layer: winner === "defaults" ? "global" : winner,
              key: "ui.language",
              value: next,
              title: t("common.language"),
            })
            .catch(() => setLanguageSetting(before).catch(() => {}));
        })
        .catch(() => {})
        .finally(() => {
          if (pendingLanguageSave === next) pendingLanguageSave = null;
        });
    },
    [view, fromConfig, stored, setConfig],
  );
  return [stored, set];
}
