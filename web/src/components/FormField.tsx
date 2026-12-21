import React, { useId } from "react";

export interface FormFieldBindings {
  id: string;
  labelId: string;
  "aria-labelledby": string;
}

export interface FormFieldProps {
  /** Visible label text associated programmatically with the control. */
  label: string;
  /** Optional secondary hint text displayed alongside the label. */
  hint?: string;
  /** Optional explicit control ID; defaults to a stable React.useId() value. */
  id?: string;
  /** Container classes (defaults to "block"). */
  className?: string;
  /** Classes for the label header row. */
  headerClassName?: string;
  /** Classes for the <label> text element. */
  labelClassName?: string;
  /** Classes for the optional hint element. */
  hintClassName?: string;
  /**
   * Either a form control element (cloned with `id` for native inputs or
   * `aria-labelledby` for custom controls) or a render function receiving
   * `{ id, labelId, "aria-labelledby" }`.
   */
  children: React.ReactNode | ((bindings: FormFieldBindings) => React.ReactNode);
}

const NATIVE_CONTROL_TAGS = new Set(["input", "textarea", "select"]);

export function FormField({
  label,
  hint,
  id,
  className = "block",
  headerClassName = "flex items-baseline justify-between mb-1",
  labelClassName = "text-[10px] uppercase tracking-[0.12em] text-muted-strong",
  hintClassName = "text-[9.5px] text-muted-subtle",
  children,
}: FormFieldProps) {
  const generatedId = useId();
  const baseControlId = id ?? generatedId;
  const labelId = `${baseControlId}-label`;

  let resolvedControlId = baseControlId;
  let renderedChild: React.ReactNode;

  if (typeof children === "function") {
    renderedChild = children({
      id: baseControlId,
      labelId,
      "aria-labelledby": labelId,
    });
  } else if (
    React.isValidElement<{
      id?: string;
      "aria-label"?: string;
      "aria-labelledby"?: string;
    }>(children)
  ) {
    const childId = children.props.id ?? baseControlId;
    resolvedControlId = childId;

    if (typeof children.type === "string" && NATIVE_CONTROL_TAGS.has(children.type)) {
      renderedChild = React.cloneElement(children, { id: childId });
    } else {
      const nextProps: { id: string; "aria-labelledby"?: string } = { id: childId };
      if (!children.props["aria-label"] && !children.props["aria-labelledby"]) {
        nextProps["aria-labelledby"] = labelId;
      }
      renderedChild = React.cloneElement(children, nextProps);
    }
  } else {
    renderedChild = children;
  }

  return (
    <div className={className}>
      {hint ? (
        <div className={headerClassName}>
          <label id={labelId} htmlFor={resolvedControlId} className={labelClassName}>
            {label}
          </label>
          <span className={hintClassName}>{hint}</span>
        </div>
      ) : (
        <label
          id={labelId}
          htmlFor={resolvedControlId}
          className={`block ${labelClassName}`}
        >
          {label}
        </label>
      )}
      {renderedChild}
    </div>
  );
}
