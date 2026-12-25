import type { WritableLayer } from "../features/settings/model/config";
import { LANGUAGE_NAME, t } from "../shared/i18n";
import { Segmented } from "../shared/ui";
import { useLanguage } from "./useLanguage";

/** The language choice (`ui.language`): automatic, Italiano, English. Used in Settings, the "Altro" sheet and the first-run screen. */
export function LanguageSelect({ label, layer }: { label?: string; layer?: WritableLayer }) {
  const [language, setLanguage] = useLanguage();
  return (
    <Segmented
      label={label ?? t("common.language")}
      value={language}
      onChange={(next) => setLanguage(next, layer)}
      options={[
        { id: "auto", label: t("common.language_auto_short") },
        { id: "it", label: LANGUAGE_NAME.it },
        { id: "en", label: LANGUAGE_NAME.en },
      ]}
    />
  );
}
