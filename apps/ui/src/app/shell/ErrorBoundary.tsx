import { Component, type ErrorInfo, type ReactNode } from "react";
import { t } from "../../shared/i18n";
import { errorMessage } from "../../shared/lib/errors";
import { Button, ErrorState, Icon } from "../../shared/ui";

type ErrorBoundaryProps = {
  children: ReactNode;
  scope?: "route" | "app" | "overlay";
  onReload?: () => void;
};

/** Catches render errors (and failed lazy chunks) of one view, an overlay, or the full shell. */
export class ErrorBoundary extends Component<ErrorBoundaryProps, { error: unknown }> {
  state = { error: null as unknown };

  static getDerivedStateFromError(error: unknown) {
    return { error };
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    const label =
      this.props.scope === "app"
        ? "Errore nel workspace"
        : this.props.scope === "overlay"
          ? "Errore nell'overlay"
          : "Errore nella vista";
    console.error(label, error, info.componentStack);
  }

  render() {
    if (this.state.error === null) return this.props.children;
    if (this.props.scope === "overlay") return null;
    if (this.props.scope === "app") {
      return (
        <div className="boot" role="alert">
          <Icon name="alert" size={24} />
          <h1>{t("shell.errore_inatteso_workspace")}</h1>
          <p className="muted">{errorMessage(this.state.error)}</p>
          <div className="row">
            <Button
              variant="primary"
              icon="refresh"
              onClick={() => (this.props.onReload ? this.props.onReload() : window.location.reload())}
            >
              {t("shell.ricarica")}
            </Button>
          </div>
        </div>
      );
    }
    return (
      <div className="page">
        <ErrorState
          headingLevel={1}
          title={t("shell.questa_pagina_non_si_e")}
          error={this.state.error}
          onRetry={() => this.setState({ error: null })}
        />
      </div>
    );
  }
}
