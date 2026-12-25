import { useCallback, useEffect } from "react";
import { useConfig, useSetConfig } from "../features/settings/api";
import { configUiMode, uiModeLayer, type WritableLayer } from "../features/settings/model/config";
import { t } from "../shared/i18n";
import { setStoredUiMode, type UiMode, useStoredUiMode } from "../shared/lib/uiMode";
import { type ConfigMode, configModeOf } from "./routeGate";

/** The last value the configuration reported for `ui.mode` (shared by every consumer of the hook). */
let lastFromConfig: UiMode | undefined;
/**
 * The interface mode, a setter and what the configuration says. The configuration (`ui.mode`) decides;
 * the last known value is kept on the device so the shell does not flash the wrong sections while the
 * configuration loads. The third element is what the configuration says (`configModeOf`): the mode it
 * reported, `undefined` until it has answered, `"unreadable"` if it cannot be read at all. The shell redirects
 * on that (`routeGate`), never on the value kept on the device alone: only when the configuration cannot be
 * read does the value kept on the device decide (simple: the chat; Developer: the route asked for).
 */
export function useUiMode(): [UiMode, (mode: UiMode, targetLayer?: WritableLayer) => void, ConfigMode] {
  const mode = useStoredUiMode();
  const cfg = useConfig();
  const setConfig = useSetConfig();
  const fromConfig = configUiMode(cfg.data);

  // Follow the configuration when it says something else (another device changed it, or the
  // value was edited in the Impostazioni list).
  // Only when the configuration *changes*: a consumer that mounts later (the rail draws the device card in Developer
  // mode only) must not drag the mode back to a configuration value that has not caught up with a switch yet.
  useEffect(() => {
    if (fromConfig && fromConfig !== lastFromConfig) {
      lastFromConfig = fromConfig;
      setStoredUiMode(fromConfig);
    }
  }, [fromConfig]);

  const view = cfg.data;
  const set = useCallback(
    (next: UiMode, targetLayer?: WritableLayer) => {
      const before = configUiMode(view) ?? mode;
      setStoredUiMode(next);
      setConfig.mutate(
        {
          layer: targetLayer ?? uiModeLayer(view),
          key: "ui.mode",
          value: next,
          title: t("shell.modalita_dell_interfaccia"),
        },
        { onError: () => setStoredUiMode(before) },
      );
    },
    [view, mode, setConfig],
  );
  return [mode, set, configModeOf({ fromConfig, status: cfg.status, error: cfg.error })];
}
