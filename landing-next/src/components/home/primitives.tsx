"use client";

import Link from "next/link";
import React, { useEffect, useId, useRef, useState } from "react";
export { NativeDialog } from "@/components/NativeDialog";

export const INSTALL_CLI =
  "curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install.sh | sh";
export const MAC_DMG = "https://github.com/AkshatNaruka/barkcli/releases/latest/download/Bark.dmg";
export const GITHUB = "https://github.com/AkshatNaruka/barkcli";

export function ScrollRegion({
  as = "pre",
  label,
  className = "",
  children,
}: {
  as?: "pre" | "code" | "div";
  label: string;
  className?: string;
  children: React.ReactNode;
}) {
  const Tag = as;
  return (
    <Tag
      tabIndex={0}
      role="region"
      aria-label={label}
      className={`overflow-x-auto ${className}`.trim()}
    >
      {children}
    </Tag>
  );
}

export function BarkMark({ className = "h-5 w-5" }: { className?: string }) {
  return (
    <svg viewBox="0 0 100 100" className={className} fill="none" stroke="currentColor" strokeWidth="6.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M 30 25 C 42 18, 58 18, 70 25" />
      <path d="M 30 25 C 16 27, 11 39, 12 51 C 13 60, 21 61, 27 53 C 30 48, 30 41, 30 35" />
      <path d="M 70 25 C 84 27, 89 39, 88 51 C 87 60, 79 61, 73 53 C 70 48, 70 41, 70 35" />
      <path d="M 30 43 C 26 56, 28 67, 35 74 C 41 79.5, 59 79.5, 65 74 C 72 67, 74 56, 70 43" />
      <path d="M 43.5 55 C 47 52.5, 53 52.5, 56.5 55 C 55 59.5, 52 63, 50 64 C 48 63, 45 59.5, 43.5 55 Z" fill="currentColor" stroke="none" />
      <path d="M 50 64 L 50 70 M 44.5 70 C 47.5 72.5, 52.5 72.5, 55.5 70" strokeWidth="5" />
    </svg>
  );
}

export function GitHubMark({ className = "h-4 w-4" }: { className?: string }) {
  return (
    <svg viewBox="0 0 16 16" className={className} fill="currentColor" aria-hidden="true">
      <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z" />
    </svg>
  );
}

export function SiteNav() {
  const [menuOpen, setMenuOpen] = useState(false);
  const menuId = useId();
  const toggleRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!menuOpen) return;
    function onKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape") {
        setMenuOpen(false);
        toggleRef.current?.focus();
      }
    }
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [menuOpen]);

  const links = [
    { href: "/docs", label: "Docs" },
    { href: "/features", label: "Features" },
    { href: "/benchmark", label: "Benchmark" },
    { href: "/compare", label: "Compare" },
  ];
  return (
    <header className="sticky top-0 z-40 border-b border-rule/70 bg-ink/85 backdrop-blur-md">
      <nav className="mx-auto max-w-[1120px] px-6" aria-label="Main">
        <div className="flex h-14 items-center justify-between">
          <Link href="/" className="flex items-center gap-2 text-paper">
            <BarkMark className="h-5 w-5 text-signal" />
            <span className="font-mono text-[15px] font-medium tracking-tight">barkcli</span>
          </Link>
          <div className="flex items-center gap-1 sm:gap-2">
            {links.map((l) => (
              <Link key={l.href} href={l.href} className="hidden rounded-md px-3 py-1.5 text-sm text-fog transition-colors hover:text-paper sm:block">
                {l.label}
              </Link>
            ))}
            <button
              ref={toggleRef}
              type="button"
              aria-expanded={menuOpen}
              aria-controls={menuId}
              aria-label="Toggle navigation menu"
              onClick={() => setMenuOpen((prev) => !prev)}
              className="inline-flex items-center gap-1.5 rounded-md border border-rule px-3 py-1.5 text-sm text-fog transition-colors hover:border-fog/60 hover:text-paper sm:hidden cursor-pointer"
            >
              <span>{menuOpen ? "Close" : "Menu"}</span>
            </button>
            <a href={GITHUB} className="flex items-center gap-2 rounded-md border border-rule px-3 py-1.5 text-sm text-paper transition-colors hover:border-fog/60">
              <GitHubMark />
              <span>GitHub</span>
            </a>
          </div>
        </div>
        <div
          id={menuId}
          hidden={!menuOpen}
          className={menuOpen ? "border-t border-rule/70 py-3 sm:hidden" : "hidden"}
        >
          <div className="flex flex-col gap-1">
            {links.map((l) => (
              <Link
                key={l.href}
                href={l.href}
                onClick={() => setMenuOpen(false)}
                className="rounded-md px-3 py-2 text-sm text-fog transition-colors hover:bg-white/5 hover:text-paper"
              >
                {l.label}
              </Link>
            ))}
          </div>
        </div>
      </nav>
    </header>
  );
}

/** The install line with a copy button. The `$` is the page's one accent here. */
export function CopyCommand({ command, label }: { command: string; label: string }) {
  const [copied, setCopied] = useState(false);
  async function copy() {
    try {
      await navigator.clipboard.writeText(command);
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    } catch {
      setCopied(false);
    }
  }
  return (
    <div className="flex w-full items-stretch overflow-hidden rounded-lg border border-rule bg-graphite">
      <ScrollRegion
        as="code"
        label={label}
        className="flex min-w-0 flex-1 items-center gap-3 whitespace-nowrap px-4 py-3 font-mono text-[13px] text-paper [scrollbar-width:none] [mask-image:linear-gradient(to_right,black_85%,transparent)] [&::-webkit-scrollbar]:hidden"
      >
        <span className="select-none text-signal">$</span>
        <span>{command}</span>
      </ScrollRegion>
      <button
        type="button"
        onClick={copy}
        className="shrink-0 border-l border-rule px-4 font-mono text-xs text-fog transition-colors hover:bg-white/[0.03] hover:text-paper"
        aria-live="polite"
      >
        {copied ? "Copied" : "Copy"}
      </button>
    </div>
  );
}

/** Section heading: a mono label naming the section, then the claim. */
export function SectionHead({ label, title, children }: { label: string; title: string; children?: React.ReactNode }) {
  return (
    <div className="max-w-[640px]">
      <p className="font-mono text-xs text-fog">{label}</p>
      <h2 className="mt-3 text-[28px] font-semibold leading-[1.15] tracking-[-0.02em] text-paper sm:text-[34px]">{title}</h2>
      {children ? <div className="mt-4 text-[15px] leading-relaxed text-fog">{children}</div> : null}
    </div>
  );
}
