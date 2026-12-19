import { createContext, type ReactNode, useContext } from "react";
import { cx } from "../lib/cx";
import "./FormSection.css";

/** Heading level of the sections: 3 under a level-2 panel title, 2 when the title above is the page's `h1` (phones). */
const SectionLevel = createContext<2 | 3>(3);

/** Stack of titled sections of a long form, separated by a rule. */
export function FormSections({
  children,
  className,
  headingLevel = 3,
}: {
  children: ReactNode;
  className?: string;
  headingLevel?: 2 | 3;
}) {
  return (
    <SectionLevel.Provider value={headingLevel}>
      <div className={cx("form-sections", className)}>{children}</div>
    </SectionLevel.Provider>
  );
}

/** One titled part of a form: a heading, a one-line hint and the fields. */
export function FormSection({
  id,
  title,
  hint,
  actions,
  children,
}: {
  id: string;
  title: string;
  hint?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
}) {
  const Heading = `h${useContext(SectionLevel)}` as const;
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
