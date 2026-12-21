import type { Metadata } from "next";
import { SiteNav } from "@/components/home/primitives";

export const metadata: Metadata = {
  title: {
    default: "Compare",
    template: "%s · barkcli Compare",
  },
  description:
    "See how barkcli compares to Linear, Jira, Trello, Notion, and other trackers.",
};

export default function CompareLayout({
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
