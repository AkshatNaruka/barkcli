import type { Metadata } from "next";
import { SiteNav } from "@/components/home/primitives";

export const metadata: Metadata = {
  title: {
    default: "Documentation",
    template: "%s · barkcli Docs",
  },
  description:
    "Complete documentation for barkcli — the management layer for AI agents. Commands, guides, API reference, and AI agent integration.",
  keywords: [
    "barkcli documentation",
    "ai agent management docs",
    "agent CLI reference",
    "barkcli commands",
    "barkcli API",
    "MCP server setup",
  ],
  openGraph: {
    title: "barkcli Documentation",
    description: "Complete documentation for barkcli — the management layer for AI agents.",
    url: "https://akshatnaruka.github.io/barkcli/docs",
    siteName: "barkcli",
    type: "website",
  },
};

export default function DocsLayout({
  children,
}: {
  children: React.ReactNode;
}) {
  return (
    <div className="min-h-screen bg-black text-white">
      <SiteNav />
      <main id="main-content" tabIndex={-1} className="mx-auto max-w-4xl px-6 py-12">{children}</main>
    </div>
  );
}
