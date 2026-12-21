import React from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";

export interface HighlightedMarkdownProps {
  children: string;
  gfm?: boolean;
  highlightOptions?: Record<string, unknown>;
  skipHtml?: boolean;
  disallowedElements?: string[];
  components?: Components;
}

export function HighlightedMarkdownInner({
  children,
  gfm = false,
  highlightOptions,
  skipHtml,
  disallowedElements,
  components,
}: HighlightedMarkdownProps) {
  const remarkPlugins = gfm ? [remarkGfm] : undefined;
  const rehypePlugins = highlightOptions
    ? ([[rehypeHighlight, highlightOptions]] as any)
    : [rehypeHighlight];

  return (
    <ReactMarkdown
      remarkPlugins={remarkPlugins}
      rehypePlugins={rehypePlugins}
      skipHtml={skipHtml}
      disallowedElements={disallowedElements}
      components={components}
    >
      {children}
    </ReactMarkdown>
  );
}
