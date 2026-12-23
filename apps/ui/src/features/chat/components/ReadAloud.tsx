import { t } from "../../../shared/i18n";
import { Icon } from "../../../shared/ui";
import { useReader } from "../useReader";
/**
 * Reads a reply aloud (the engine's neural voice, else the system's); the same button stops it,
 * and so does Esc. Only one reply speaks at a time.
 */
export function ReadAloud({ text }: { text: string }) {
  const { read, stop, speaking, remote, masked } = useReader();
  const cloud =
    masked === undefined ? "chat.leggi_server" : masked ? "chat.leggi_ad_alta_voce_cloud" : "chat.leggi_chiaro";
  const idle = t(remote ? cloud : "chat.leggi_ad_alta_voce");
  return (
    <button
      type="button"
      className={remote ? "icon-btn ws-read-aloud-btn is-remote" : "icon-btn"}
      data-remote={remote ? "true" : undefined}
      aria-pressed={speaking}
      aria-label={speaking ? t("chat.ferma_la_lettura") : idle}
      title={speaking ? t("chat.ferma_la_lettura_esc") : idle}
      onClick={() => (speaking ? stop() : void read(text))}
    >
      <Icon name={speaking ? "stop" : "speaker"} size={15} />
      {remote && <Icon name="cloud" size={10} className="ws-read-aloud-cloud" aria-hidden="true" />}
    </button>
  );
}
