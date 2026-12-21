import type { ComponentPropsWithRef, MouseEventHandler, ReactNode, Ref } from "react";
import { cx } from "../lib/cx";
import { Icon } from "./Icon";

export interface ButtonProps extends Omit<ComponentPropsWithRef<"button">, "className"> {
  variant?: "default" | "primary" | "ghost" | "danger";
  size?: "sm" | "md";
  /** Leading icon name. */
  icon?: string;
  /** Soft-disables clicks (preserving focus), marks the control busy for assistive tech, and shows an inline spinner. */
  pending?: boolean;
  /** Optional label displayed instead of `children` while `pending` is true. */
  pendingLabel?: string;
  /** Extra context announced after `children` by assistive technology (keeps visible label at the start of the accessible name). */
  srSuffix?: string;
  className?: string;
  children?: ReactNode;
}

export function Button({
  variant = "default",
  size = "md",
  icon,
  pending = false,
  pendingLabel,
  srSuffix,
  className,
  children,
  type = "button",
  disabled,
  "aria-busy": ariaBusy,
  "aria-disabled": ariaDisabled,
  onClick,
  ...rest
}: ButtonProps) {
  const softDisabled = pending || ariaDisabled === true || ariaDisabled === "true";
  const handleClick: MouseEventHandler<HTMLButtonElement> = (event) => {
    if (softDisabled) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    onClick?.(event);
  };

  return (
    <button
      type={type}
      className={cx("btn", variant !== "default" && variant, size === "sm" && "sm", pending && "is-pending", className)}
      disabled={Boolean(disabled)}
      aria-disabled={softDisabled ? true : undefined}
      aria-busy={pending ? true : ariaBusy}
      onClick={handleClick}
      {...rest}
    >
      {pending ? (
        <span className="btn-spinner" aria-hidden="true" />
      ) : (
        icon && <Icon name={icon} size={size === "sm" ? 14 : 15} />
      )}
      {pending && pendingLabel ? pendingLabel : children}
      {srSuffix && (
        <>
          {" "}
          <span className="sr-only">{srSuffix}</span>
        </>
      )}
    </button>
  );
}

export interface IconButtonProps
  extends Omit<ComponentPropsWithRef<"button">, "className" | "aria-label" | "children"> {
  /** An icon-only control needs an accessible name. */
  "aria-label": string;
  icon: string;
  size?: number;
  className?: string;
  ref?: Ref<HTMLButtonElement>;
}

export function IconButton({ icon, size = 18, className, type = "button", title, ref, ...rest }: IconButtonProps) {
  return (
    <button ref={ref} type={type} className={cx("icon-btn", className)} title={title ?? rest["aria-label"]} {...rest}>
      <Icon name={icon} size={size} />
    </button>
  );
}
