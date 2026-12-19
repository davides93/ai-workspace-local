import { QueryClientProvider } from "@tanstack/react-query";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { ApiProvider } from "../shared/api/context";
import type { Transport } from "../shared/api/transport";
import { useLocale } from "../shared/i18n";
import { createQueryClient } from "../shared/query/client";
import { qk } from "../shared/query/keys";

/**
 * Everything the tree needs from the outside: the TanStack Query client and the transport.
 * Toasts, theme and the kill switch are small stores/hooks in `shared/` and need no provider.
 */
export function Providers({ api, children }: { api: Transport; children: ReactNode }) {
  const [client] = useState(createQueryClient);
  const locale = useLocale();
  const prevLocale = useRef(locale);

  // Server-localized schemas and built-in runtime manifests depend on Accept-Language:
  // invalidate their cached queries whenever the resolved locale changes (Providers stays
  // mounted above LocaleBoundary, which remounts App on locale change).
  useEffect(() => {
    if (prevLocale.current === locale) return;
    prevLocale.current = locale;
    void client.invalidateQueries({ queryKey: qk.config() });
    void client.invalidateQueries({ queryKey: qk.runtimes.all() });
  }, [locale, client]);

  return (
    <QueryClientProvider client={client}>
      <ApiProvider api={api}>{children}</ApiProvider>
    </QueryClientProvider>
  );
}
