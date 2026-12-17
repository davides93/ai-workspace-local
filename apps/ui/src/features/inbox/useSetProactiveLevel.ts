import type { ProactiveLevel } from "../../shared/api/types";
import { t } from "../../shared/i18n";
import { useSystem } from "../../shared/query/system";
import { useBackgroundActions, useConfig, useSetConfig } from "../settings/api";
import { changesSchedule, isPhoneOs, shouldAskNotifications } from "../settings/model/background";

/**
 * Updates `proactive.level` in the global layer and mirrors `SettingsView` by asking for phone
 * notifications when turning proactivity on and re-syncing the native background schedule.
 * Setting `proactive.level` also clears the engine's Kill Switch halt (`proactive_level_set`).
 */
export function useSetProactiveLevel() {
  const cfg = useConfig();
  const setConfig = useSetConfig();
  const system = useSystem();
  const bg = useBackgroundActions();
  const os = system.data?.device.os;

  const setLevel = (next: ProactiveLevel) => {
    const before = cfg.data?.effective["proactive.level"];
    setConfig.mutate(
      { layer: "global", key: "proactive.level", value: next, title: t("inbox.proactive_title") },
      {
        onSuccess: () => {
          if (!isPhoneOs(os) || !changesSchedule("proactive.level")) return;
          if (shouldAskNotifications(before, next))
            bg.askNotifications.mutate(undefined, { onSettled: () => bg.configure.mutate() });
          else bg.configure.mutate();
        },
      },
    );
  };

  /** Restores the prior non-off proactive level (or `propose`) to clear a Kill Switch halt. */
  const resume = (currentLevel?: ProactiveLevel) => {
    const target: ProactiveLevel = currentLevel && currentLevel !== "off" ? currentLevel : "propose";
    setLevel(target);
  };

  return { setLevel, resume, isPending: setConfig.isPending };
}
