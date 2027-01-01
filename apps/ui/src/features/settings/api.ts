import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApi } from "../../shared/api/context";
import type { BackgroundStatus, ConfigView, FoldersAdded, FoldersInfo } from "../../shared/api/types";
import { t } from "../../shared/i18n";
import { errorMessage } from "../../shared/lib/errors";
import { toast } from "../../shared/lib/toast";
import { qk } from "../../shared/query/keys";
import { closeMaskingWrite, maskingChanged, openMaskingWrite } from "../../shared/query/runtimes";
import { LAYER_LABEL, overriddenBy, type WritableLayer } from "./model/config";
import { cloudMaskingMode } from "./model/privacy";

export interface SetConfigInput {
  layer: WritableLayer;
  key: string;
  value: unknown;
  title: string;
  simple?: boolean;
  /** Suppresses the per-key toast (e.g. when orchestrated by a caller with its own feedback). */
  silent?: boolean;
}

export interface ConfigBatchEntry {
  layer: WritableLayer;
  key: string;
  value: unknown;
}

export interface SetConfigBatchInput {
  entries: ReadonlyArray<ConfigBatchEntry>;
  title: string;
  simple?: boolean;
}

function valuesEqual(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  try {
    return JSON.stringify(a) === JSON.stringify(b);
  } catch {
    return false;
  }
}

function shadowingLayer(view: ConfigView, layer: WritableLayer, key: string, value: unknown): WritableLayer | null {
  if (value === null) return null;
  const above = overriddenBy(view, layer, key);
  if (!above) return null;
  return valuesEqual(view.effective[key], value) ? null : above;
}

const isPrivacy = (v: { key: string }) => v.key.startsWith("privacy.");

/**
 * Every view of the settings goes through here before it replaces the known one. The general masking may have been changed
 * from elsewhere (another window, the terminal), and any answer can reveal it: what each runtime said about its own is old.
 */
function noteMasking(qc: QueryClient, view: ConfigView) {
  const known = qc.getQueryData<ConfigView>(qk.config());
  if (known && cloudMaskingMode(known.effective) !== cloudMaskingMode(view.effective)) maskingChanged(qc);
}

function storeConfig(qc: QueryClient, view: ConfigView) {
  noteMasking(qc, view);
  qc.setQueryData(qk.config(), view);
}

export function useConfig() {
  const api = useApi();
  const qc = useQueryClient();
  return useQuery({
    queryKey: qk.config(),
    queryFn: async () => {
      const view = await api.config();
      noteMasking(qc, view);
      return view;
    },
  });
}

/**
 * Writes one setting in one layer. `value: null` removes the key from the layer (the setting goes
 * back to what the layers below, or the default, say). The server answers with the whole view.
 */
export function useSetConfig() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (v: SetConfigInput) => api.setConfig(v.layer, v.key, v.value),
    // Each runtime says the masking it applies, which follows the general setting.
    onMutate: (v) => {
      if (isPrivacy(v)) openMaskingWrite(qc);
    },
    onSettled: (_view, _error, v) => {
      if (isPrivacy(v)) closeMaskingWrite(qc);
    },
    onSuccess: (view: ConfigView, v) => {
      storeConfig(qc, view);
      // The voice settings (language, engine, model) change what the chat's microphone uses.
      if (v.key.startsWith("voice.")) void qc.invalidateQueries({ queryKey: qk.voice() });
      if (v.key.startsWith("proactive.")) void qc.invalidateQueries({ queryKey: qk.proactive() });
      if (v.silent) return;
      const shadowed = shadowingLayer(view, v.layer, v.key, v.value);
      if (shadowed) {
        toast(
          t("settings.salvato_ma_sovrascritto", {
            title: v.title,
            layer: LAYER_LABEL[v.layer],
            overriddenBy: LAYER_LABEL[shadowed],
          }),
        );
        return;
      }
      if (v.simple) {
        toast(
          v.value === null
            ? t("settings.ripristinato_semplice", { title: v.title })
            : t("settings.salvato_semplice", { title: v.title }),
        );
      } else {
        toast(
          v.value === null
            ? t("settings.ripristinato_nello_strato", { title: v.title, layer: LAYER_LABEL[v.layer] })
            : t("settings.salvato_nello_strato", { title: v.title, layer: LAYER_LABEL[v.layer] }),
        );
      }
    },
  });
}

/**
 * Writes multiple settings sequentially, stopping on the first error and emitting a single summary toast.
 */
export function useSetConfigBatch() {
  const api = useApi();
  const qc = useQueryClient();
  return useMutation({
    onMutate: (v) => {
      if (v.entries.some(isPrivacy)) openMaskingWrite(qc);
    },
    onSettled: (_view, _error, v) => {
      if (v.entries.some(isPrivacy)) closeMaskingWrite(qc);
    },
    mutationFn: async (v: SetConfigBatchInput) => {
      let lastView: ConfigView | undefined;
      let touchVoice = false;
      let touchProactive = false;
      try {
        for (const entry of v.entries) {
          lastView = await api.setConfig(entry.layer, entry.key, entry.value);
          storeConfig(qc, lastView);
          if (entry.key.startsWith("voice.")) touchVoice = true;
          if (entry.key.startsWith("proactive.")) touchProactive = true;
        }
      } finally {
        if (touchVoice) void qc.invalidateQueries({ queryKey: qk.voice() });
        if (touchProactive) void qc.invalidateQueries({ queryKey: qk.proactive() });
      }
      return lastView;
    },
    onSuccess: (view: ConfigView | undefined, v) => {
      if (!view || v.entries.length === 0) return;
      for (const entry of v.entries) {
        const shadowed = shadowingLayer(view, entry.layer, entry.key, entry.value);
        if (shadowed) {
          toast(
            t("settings.salvato_ma_sovrascritto", {
              title: v.title,
              layer: LAYER_LABEL[entry.layer],
              overriddenBy: LAYER_LABEL[shadowed],
            }),
          );
          return;
        }
      }
      const layers = new Set(v.entries.map((entry) => entry.layer));
      if (v.simple || layers.size !== 1) {
        toast(t("settings.salvato_semplice", { title: v.title }));
      } else {
        const [onlyLayer] = layers;
        toast(t("settings.salvato_nello_strato", { title: v.title, layer: LAYER_LABEL[onlyLayer] }));
      }
    },
    onError: (err) => {
      toast(errorMessage(err), "crit");
    },
  });
}

/** The phone's side of the background checks (notification permission, what is scheduled). Desktop answers "not supported". */
export function useBackgroundStatus(enabled: boolean) {
  const api = useApi();
  return useQuery({
    queryKey: ["background"] as const,
    queryFn: () =>
      api.backgroundStatus ? api.backgroundStatus() : Promise.reject(new Error(t("settings.non_disponibile"))),
    enabled: enabled && api.backgroundStatus !== undefined,
    retry: false,
  });
}

export function useBackgroundActions() {
  const api = useApi();
  const qc = useQueryClient();
  const done = (s: BackgroundStatus) => qc.setQueryData(["background"], s);
  return {
    askNotifications: useMutation({
      mutationFn: async () => (api.backgroundRequestNotifications ? api.backgroundRequestNotifications() : undefined),
      onSuccess: (s) => s && done(s),
    }),
    configure: useMutation({
      mutationFn: async () => (api.backgroundConfigure ? api.backgroundConfigure() : undefined),
      onSuccess: (s) => s && done(s),
    }),
    checkNow: useMutation({
      mutationFn: async () => (api.backgroundCheckNow ? api.backgroundCheckNow() : undefined),
      onSuccess: (s) => {
        if (s) done(s);
        void qc.invalidateQueries({ queryKey: qk.config() });
        toast(t("settings.controllo_avviato"));
      },
    }),
  };
}

/** The folders of the computer handed to the agents besides the workspace (the Mac App Store build; empty elsewhere). */
export function useFolders(enabled: boolean) {
  const api = useApi();
  return useQuery({ queryKey: qk.folders(), queryFn: () => api.folders(), enabled });
}

/**
 * Add and take off folders. Only the native app can: the macOS panel and the permission that lasts belong to the shell,
 * and the API has no route that changes the list (so a model cannot widen its own access).
 */
export function useFolderActions() {
  const api = useApi();
  const qc = useQueryClient();
  const set = (info: FoldersInfo) => {
    qc.setQueryData(qk.folders(), { supported: info.supported, folders: info.folders } satisfies FoldersInfo);
    // The agents' tools were handed the folders: nothing else of the snapshot changes, but the hint of the chat follows it.
    void qc.invalidateQueries({ queryKey: qk.system() });
  };
  return {
    add: useMutation({
      mutationFn: (): Promise<FoldersAdded> => {
        if (!api.addFolders) throw new Error(t("settings.cartelle_solo_app"));
        return api.addFolders(t("settings.cartelle_pannello_messaggio"), t("settings.cartelle_pannello_pulsante"));
      },
      onSuccess: (r) => {
        set(r);
        if (r.added > 0) toast(t("settings.cartelle_aggiunte", { n: r.added }));
      },
      onError: (e) => toast(errorMessage(e), "crit"),
    }),
    remove: useMutation({
      mutationFn: (v: { id: string; name: string }) => {
        if (!api.removeFolder) throw new Error(t("settings.cartelle_solo_app"));
        return api.removeFolder(v.id);
      },
      onSuccess: (info, v) => {
        set(info);
        toast(t("settings.cartella_tolta", { name: v.name }));
      },
      onError: (e) => toast(errorMessage(e), "crit"),
    }),
  };
}
