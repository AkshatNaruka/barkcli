export type PromptIntent = "question" | "build" | "unknown";

/**
 * Lightweight prompt-intent classifier (Copilot-Fusion-style routing).
 * Mirrors barkcli-core runtime::intent. Conservative: obvious questions => chat;
 * obvious actions => build; ambiguous => unknown.
 */
export function classifyPrompt(text: string): PromptIntent {
  const t = text.trim();
  if (!t) return "unknown";
  const lower = t.toLowerCase();
  const words = lower.split(/[^a-z0-9_\/-]+/).filter(Boolean);

  const greetingSet = new Set(["hi", "hello", "hey", "yo", "sup", "hola", "thanks", "ok", "okay"]);
  if (greetingSet.has(lower)) return "question";
  if (words.length <= 4 && words.every((w) => ["hi","hello","hey","yo","there","good","morning","afternoon","evening","thanks","thank","you"].includes(w))) {
    return "question";
  }

  const questionStarts = ["what","how","why","where","who","when","which","can you","could you","would you","do you","does","is ","are ","am ","tell me","explain","describe","show me","help me understand","walk me through","summarize","summary","give me an overview","overview","what's","whats","did we"];
  const actionMarkers = ["fix","add","implement","create","build","make","refactor","update","change","remove","delete","rename","move","migrate","upgrade","install","configure","setup","set up","wire","integrate","enable","disable","optimize","improve","rewrite","ship","deploy","commit","push","merge","write tests","add test","test","debug","solve","patch","support","generate","scaffold","convert","replace","cleanup","clean up"];
  const hasQuestionMark = t.includes("?");
  const startsLikeQuestion = questionStarts.some((p) => lower.startsWith(p));
  const hasQuestionPhrase = ["tell me about","what is","what are","how does","how do","can you explain","explain ","overview of","status of"].some((p) => lower.includes(p));
  const actionHits = actionMarkers.filter((p) => lower.includes(p)).length;
  const hasCodeRef = [".rs",".ts",".tsx",".js",".py",".go","src/","api/","error","bug","stack trace","panic"].some((p) => lower.includes(p));

  const imperativeAction = (lower.startsWith("please ") || lower.startsWith("pls ")) && actionHits > 0;
  const directAction = actionHits > 0 && ["fix ","add ","implement ","create ","build ","make ","refactor ","update ","remove ","delete ","rename ","move ","change ","wire ","integrate ","set up ","setup ","optimize ","improve "].some((p) => lower.startsWith(p));
  const politeAction = (lower.startsWith("can you ") || lower.startsWith("could you ") || lower.startsWith("please ") || lower.startsWith("pls ")) && actionHits > 0;
  if (directAction || imperativeAction || politeAction) return "build";

  if ((startsLikeQuestion || hasQuestionPhrase || hasQuestionMark) && actionHits === 0) return "question";
  if (hasQuestionMark && actionHits <= 1 && !hasCodeRef) return "question";
  if (actionHits >= 2) return "build";
  if (actionHits === 1 && hasCodeRef) return "build";
  if (words.length <= 12 && actionHits === 0) return "question";
  return "unknown";
}

export function isSimpleQuestion(text: string): boolean {
  return classifyPrompt(text) === "question";
}
