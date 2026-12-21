import React, { Suspense, lazy } from "react";
import type { HighlightedMarkdownProps } from "./HighlightedMarkdownInner";

const HighlightedMarkdownInner = lazy(() =>
  import("./HighlightedMarkdownInner").then((m) => ({
    default: m.HighlightedMarkdownInner,
  }))
);

export interface LazyMarkdownProps extends HighlightedMarkdownProps {
  fallback?: React.ReactNode;
}

function PlainMarkdownFallback({ text }: { text: string }) {
  const blocks = text.split(/\n{2,}/);
  return (
    <div className="whitespace-pre-wrap">
      {blocks.map((block, index) => (
        <p key={index}>{block}</p>
      ))}
    </div>
  );
}

export function LazyMarkdown({ fallback, ...props }: LazyMarkdownProps) {
  return (
    <Suspense fallback={fallback ?? <PlainMarkdownFallback text={props.children} />}>
      <HighlightedMarkdownInner {...props} />
    </Suspense>
  );
}
