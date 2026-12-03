import { Footer } from "@/components/Footer";
import { Capabilities } from "@/components/home/Capabilities";
import { Hero } from "@/components/home/Hero";
import { Install } from "@/components/home/Install";
import { KernelFigure } from "@/components/home/KernelFigure";
import { Memory } from "@/components/home/Memory";
import { Pipeline } from "@/components/home/Pipeline";
import { SiteNav } from "@/components/home/primitives";
import { Proof } from "@/components/home/Proof";

// Homepage per spec §10: seven sections, real product output as the hero,
// proof as numbers (or an honest "not run yet"), one diagram.
export default function Home() {
  return (
    <div className="min-h-screen bg-ink text-paper">
      <SiteNav />
      <main>
        <Hero />
        <Proof />
        <KernelFigure />
        <Pipeline />
        <Memory />
        <Capabilities />
        <Install />
      </main>
      <Footer />
    </div>
  );
}
