import { SiteNav } from "@/components/home/primitives";

export default function SectionLayout({ children }: { children: React.ReactNode }) {
  return (
    <>
      <SiteNav />
      {children}
    </>
  );
}
