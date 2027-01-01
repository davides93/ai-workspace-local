import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { SecretWarning } from "./SecretWarning";

// The markup of the warning (the project has no DOM test environment; the behaviour is in the end-to-end tests).
// An obviously fake key, built from parts so that no scanner takes it for a credential.
const FAKE_KEY = ["sk", "TEST_ONLY_not_a_real_key_0000"].join("-");
const FAKE_HF = ["hf", "9aK2xLmQp7vR4sT8wN1zB"].join("_");
const BUTTON = "Togli il testo e chiedi il campo protetto";
const WARNING = "Sembra una chiave o un token";

const render = (
  text: string,
  onAskProtectedField?: () => void,
  remote?: boolean,
  maskingActive?: boolean,
  hybrid?: boolean,
) => renderToStaticMarkup(createElement(SecretWarning, { text, onAskProtectedField, remote, hybrid, maskingActive }));

describe("SecretWarning", () => {
  it("a secret: the warning and, when the agent can ask for the protected field, the button", () => {
    const html = render(`Usa ${FAKE_KEY}`, () => {});
    expect(html).toContain(WARNING);
    expect(html).toContain(BUTTON);
  });
  it("a secret targeting a remote cloud model with masking off: warns that it will be sent to a cloud model", () => {
    const html = render(`Usa ${FAKE_HF}`, () => {}, true);
    expect(html).toContain("modello cloud remoto");
    expect(html).toContain(BUTTON);
  });
  it("a secret targeting a remote cloud model with masking active: says that local privacy masking tries to redact it, without promising it", () => {
    const html = render(`Usa ${FAKE_HF}`, () => {}, true, true);
    expect(html).toContain(
      "mascheramento locale prova a oscurarlo prima dell&#x27;invio al cloud, ma può non riconoscerlo",
    );
    expect(html).toContain('data-masked=""');
    expect(html).toContain(BUTTON);
  });
  it("a secret in a hybrid conversation with masking off: warns that hybrid routing may send it to a cloud model", () => {
    const html = render(`Usa ${FAKE_HF}`, () => {}, false, false, true);
    expect(html).toContain("routing ibrido può inviare il messaggio a un modello cloud remoto");
    expect(html).toContain('data-remote=""');
    expect(html).not.toContain('data-masked=""');
    expect(html).toContain(BUTTON);
  });
  it("a secret in a hybrid conversation with masking active: explains hybrid cloud risk and local privacy masking", () => {
    const html = render(`Usa ${FAKE_HF}`, () => {}, false, true, true);
    expect(html).toContain("routing ibrido può inviare il messaggio a un modello cloud");
    expect(html).toContain("mascheramento locale prova a oscurarlo, ma può non riconoscerlo");
    expect(html).toContain('data-remote=""');
    expect(html).toContain('data-masked=""');
    expect(html).toContain(BUTTON);
  });
  it("a secret and an agent that cannot ask for the field: the warning stays, the button does not come", () => {
    const html = render(`Usa ${FAKE_KEY}`);
    expect(html).toContain(WARNING);
    expect(html).toContain("Chiedi all&#x27;assistente di usare il campo protetto");
    expect(html).not.toContain(BUTTON);
    expect(html).not.toContain("<button");
  });
  it("an ordinary text: only the live region, empty", () => {
    for (const onAsk of [undefined, () => {}]) {
      const html = render("Riordina i PDF in Downloads", onAsk);
      expect(html).toContain('role="status"');
      expect(html).not.toContain(WARNING);
      expect(html).not.toContain("<button");
    }
  });
});
