import Link, { type LinkProps } from "next/link";
import type { AnchorHTMLAttributes, ButtonHTMLAttributes, ReactNode } from "react";

export type ActionButtonVariant = "primary" | "secondary";
export type ActionButtonShape = "pill" | "rounded";

interface BaseActionButtonProps {
  variant?: ActionButtonVariant;
  shape?: ActionButtonShape;
  className?: string;
  children: ReactNode;
}

type NativeButtonProps = BaseActionButtonProps &
  Omit<ButtonHTMLAttributes<HTMLButtonElement>, "className" | "children"> & {
    href?: undefined;
  };

type NextLinkProps = BaseActionButtonProps &
  LinkProps &
  Omit<AnchorHTMLAttributes<HTMLAnchorElement>, keyof LinkProps | "className" | "children"> & {
    href: LinkProps["href"];
  };

export type ActionButtonProps = NativeButtonProps | NextLinkProps;

const VARIANT_CLASSES: Record<ActionButtonVariant, string> = {
  primary: "bg-signal text-ink hover:bg-signal-hover font-medium",
  secondary: "border border-white/15 text-paper hover:bg-white/5 font-medium",
};

const SHAPE_CLASSES: Record<ActionButtonShape, string> = {
  pill: "rounded-full",
  rounded: "rounded-lg",
};

const BASE_CLASSES =
  "inline-flex items-center justify-center gap-1.5 transition-colors cursor-pointer";

export function ActionButton(props: ActionButtonProps) {
  if ("href" in props && props.href !== undefined) {
    const {
      variant = "primary",
      shape = "rounded",
      className = "",
      children,
      href,
      ...linkProps
    } = props;
    const classes = [BASE_CLASSES, SHAPE_CLASSES[shape], VARIANT_CLASSES[variant], className]
      .filter(Boolean)
      .join(" ");
    return (
      <Link href={href} className={classes} {...linkProps}>
        {children}
      </Link>
    );
  }

  const {
    variant = "primary",
    shape = "rounded",
    className = "",
    children,
    type = "button",
    ...buttonProps
  } = props;
  const classes = [BASE_CLASSES, SHAPE_CLASSES[shape], VARIANT_CLASSES[variant], className]
    .filter(Boolean)
    .join(" ");
  return (
    <button type={type} className={classes} {...buttonProps}>
      {children}
    </button>
  );
}
