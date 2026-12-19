import { useEffect, useRef, useState, type ReactNode } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { ApiProvider } from "../shared/api/context";
import type { Transport } from "../shared/api/transport";
import type { ConfigView, SystemInfo } from "../shared/api/types";
import { useLocale } from "../shared/i18n";
import { createQueryClient } from "../shared/query/client";
import { qk } from "../shared/query/keys";

/**
 * Everything the tree needs from the outside: the TanStack Query client and the transport.
 * Toasts, theme and the kill switch are small stores/hooks in `shared/` and need no provider.
 */
export function Providers({
  api,
  initialSystem,
  initialConfig,
  children,
}: {
  api: Transport;
  initialSystem?: SystemInfo;
  initialConfig?: ConfigView;
  children: ReactNode;
}) {
  const [client] = useState(() => {
    const qc = createQueryClient();
    if (initialSystem !== undefined) qc.setQueryData(qk.system(), initialSystem);
    if (initialConfig !== undefined) qc.setQueryData(qk.config(), initialConfig);
    return qc;
  });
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
