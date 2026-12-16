// Tests assert the Italian wording: run them with the Italian locale whatever the machine says.
import { en } from "./shared/i18n/en";
import { it } from "./shared/i18n/it";
import { forceLocale } from "./shared/i18n/locale";
import { registerCatalog } from "./shared/i18n/t";

registerCatalog("it", it);
registerCatalog("en", en);
forceLocale("it");
