import type { ComponentPropsWithoutRef, ReactNode } from "react";
import Link from "next/link";

type ActionButtonVariant = "primary" | "secondary";
type ActionButtonShape = "rounded" | "pill";
type ActionButtonSize = "sm" | "md";

interface ActionButtonBaseProps {
  variant?: ActionButtonVariant;
  shape?: ActionButtonShape;
  size?: ActionButtonSize;
  className?: string;
  children: ReactNode;
}

type ActionButtonLinkProps = ActionButtonBaseProps &
  Omit<ComponentPropsWithoutRef<typeof Link>, "className" | "children"> & {
    href: string;
  };

type ActionButtonNativeProps = ActionButtonBaseProps &
  Omit<ComponentPropsWithoutRef<"button">, "className" | "children"> & {
    href?: undefined;
  };

export type ActionButtonProps = ActionButtonLinkProps | ActionButtonNativeProps;

const VARIANT_CLASSES: Record<ActionButtonVariant, string> = {
  primary: "bg-signal text-ink hover:bg-signal-hover",
  secondary: "border border-white/15 text-paper hover:bg-white/5",
};

const SHAPE_CLASSES: Record<ActionButtonShape, string> = {
  rounded: "rounded-lg",
  pill: "rounded-full",
};

const SIZE_CLASSES: Record<ActionButtonSize, string> = {
  sm: "px-4 py-2 text-xs",
  md: "px-5 py-2.5 text-xs",
};

export function ActionButton(props: ActionButtonProps) {
  const {
    variant = "primary",
    shape = "rounded",
    size = "sm",
    className = "",
    children,
    ...rest
  } = props;

  const classes = [
    "inline-flex items-center justify-center gap-1.5 font-medium transition-colors cursor-pointer",
    VARIANT_CLASSES[variant],
    SHAPE_CLASSES[shape],
    SIZE_CLASSES[size],
    className,
  ]
    .filter(Boolean)
    .join(" ");

  if ("href" in rest && typeof rest.href === "string") {
    const { href, ...linkProps } = rest;
    return (
      <Link href={href} className={classes} {...linkProps}>
        {children}
      </Link>
    );
  }

  const { type = "button", ...buttonProps } = rest as Omit<
    ActionButtonNativeProps,
    keyof ActionButtonBaseProps
  >;

  return (
    <button type={type} className={classes} {...buttonProps}>
      {children}
    </button>
  );
}
