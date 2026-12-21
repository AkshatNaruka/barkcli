import type { Metadata } from "next";
import { SiteNav } from "@/components/home/primitives";

export const metadata: Metadata = {
  title: {
    default: "Integrations",
    template: "%s · barkcli Integrations",
  },
  description:
    "Integrate barkcli with GitHub, VS Code, MCP agents, CI/CD pipelines, and more.",
};

export default function IntegrationsLayout({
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
