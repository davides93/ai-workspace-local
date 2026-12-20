import { useQueryClient } from "@tanstack/react-query";
import { type FormEvent, type KeyboardEvent, useState } from "react";
import { useApi } from "../../shared/api/context";
import { t, tNode } from "../../shared/i18n";
import { errorMessage } from "../../shared/lib/errors";
import { toast } from "../../shared/lib/toast";
import { qk } from "../../shared/query/keys";
import { Button, Field, Icon, Input, Panel } from "../../shared/ui";
/** Shown when this browser talks to another device's AIW over the LAN without a token. */
export function PairingScreen() {
  const api = useApi();
  const qc = useQueryClient();
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | undefined>(undefined);
  const [pending, setPending] = useState(false);
  const valid = code.replace(/\D/g, "").length === 6;

  const submit = async () => {
    if (!valid) {
      setError(t("devices.il_codice_e_di_6"));
      return;
    }
    setPending(true);
    setError(undefined);
    try {
      if (!api.pair) throw new Error(t("pairing.questo_carrier_non_supporta_il"));
      await api.pair(code);
      toast(t("pairing.dispositivo_accoppiato"));
      await qc.invalidateQueries({ queryKey: qk.system() });
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setPending(false);
    }
  };

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    void submit();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter" && !valid) {
      e.preventDefault();
      setError(t("devices.il_codice_e_di_6"));
    }
  };

  return (
    <div className="page page-center">
      <Panel className="pairing-card">
        <form className="stack" onSubmit={onSubmit} noValidate>
          <div className="row">
            <Icon name="link" size={22} />
            <h1>{t("pairing.accoppia_questo_dispositivo")}</h1>
          </div>
          <Field
            label={t("pairing.codice_di_pairing")}
            htmlFor="pair-code"
            hint={tNode("shell.pair_help", { devices: <b>{t("pairing.dispositivi")}</b> })}
            error={error}
          >
            <Input
              className="pair-input"
              mono
              id="pair-code"
              inputMode="numeric"
              autoComplete="one-time-code"
              placeholder="000 000"
              value={code}
              onChange={(e) => {
                setCode(e.target.value);
                if (error) setError(undefined);
              }}
              onKeyDown={onKeyDown}
            />
          </Field>
          <Button type="submit" variant="primary" disabled={pending || !valid}>
            {t("pairing.accoppia")}
          </Button>
        </form>
      </Panel>
    </div>
  );
}
