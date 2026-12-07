import { HomeSections } from "@/components/landing/HomeSections";
import { FAQ } from "@/lib/siteSections";

// FAQ schema is kept at the page boundary so search engines and AI answer
// engines see the same questions the visitor sees, without client hydration.
const faqSchema = {
  "@context": "https://schema.org",
  "@type": "FAQPage",
  mainEntity: FAQ.map((item) => ({
    "@type": "Question",
    name: item.question,
    acceptedAnswer: { "@type": "Answer", text: item.answer },
  })),
};

export default function Home() {
  return (
    <>
      <script
        type="application/ld+json"
        dangerouslySetInnerHTML={{ __html: JSON.stringify(faqSchema) }}
      />
      <HomeSections />
    </>
  );
}
