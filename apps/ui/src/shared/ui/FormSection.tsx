import { createContext, useContext, type ReactNode } from "react";
import { cx } from "../lib/cx";
import "./FormSection.css";

type SectionHeadingLevel = 2 | 3;

const SectionHeadingContext = createContext<SectionHeadingLevel>(3);

/** Stack of titled sections of a long form, separated by a rule. */
export function FormSections({ children, className, headingLevel = 3 }: { children: ReactNode; className?: string; headingLevel?: SectionHeadingLevel }) {
  return (
    <SectionHeadingContext.Provider value={headingLevel}>
      <div className={cx("form-sections", className)}>{children}</div>
    </SectionHeadingContext.Provider>
  );
}

/** One titled part of a form: a heading, a one-line hint and the fields. */
export function FormSection({ id, title, hint, actions, children, headingLevel }: { id: string; title: string; hint?: ReactNode; actions?: ReactNode; children: ReactNode; headingLevel?: SectionHeadingLevel }) {
  const ctxLevel = useContext(SectionHeadingContext);
  const Heading = (headingLevel ?? ctxLevel) === 2 ? "h2" : "h3";
  return (
    <section className="form-section" aria-labelledby={`fs-${id}`}>
      <div className="form-section-head">
        <Heading id={`fs-${id}`}>{title}</Heading>
        {hint && <span className="muted text-sm">{hint}</span>}
        {actions && <div className="form-section-actions">{actions}</div>}
      </div>
      {children}
    </section>
  );
}
