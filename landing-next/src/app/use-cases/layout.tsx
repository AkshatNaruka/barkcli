import type { Metadata } from "next";
import { SiteNav } from "@/components/home/primitives";

export const metadata: Metadata = {
  title: {
    default: "Use Cases",
    template: "%s · barkcli Use Cases",
  },
  description:
    "Discover how developers, teams, and AI agents use barkcli for task management.",
};

export default function UseCasesLayout({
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
