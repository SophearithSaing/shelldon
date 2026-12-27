// Generate script-free gallery snapshots from the same renderer as the prototype.
// Run from the repository root: node public/designs/shelldon/prototype/build-screens.mjs
import { mkdir, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { format } from "prettier";
import { initialState, demoConversation, files } from "./data.js";
import {
  conversationRange,
  ensureInlineConversation,
} from "./conversations.js";
import { render } from "./render.js";
const root = new URL("../", import.meta.url);
for (const id of [
  "pull-requests",
  "review-loading",
  "review",
  "review-inline",
  "review-inline-reply",
  "review-focus",
  "review-new-commits",
  "review-refreshing",
  "quiz-start",
  "quiz-loading",
  "quiz",
  "quiz-outdated",
  "semantic-start",
  "semantic-loading",
  "semantic-review",
  "semantic-outdated",
  "review-dark",
  "quiz-outdated-dark",
]) {
  const s = initialState();
  const baseID = id.replace(/-dark$/, "");
  if (id.endsWith("-dark")) s.theme = "dark";
  s.source.status = "ready";
  if (baseID.startsWith("review")) {
    s.page = "pr";
    s.view = "files";
  }
  if (baseID === "review-focus") {
    s.treeCollapsed = true;
    s.threadCollapsed = true;
  }
  if (id === "review-inline" || id === "review-inline-reply") {
    const anchor = "refresh.ts · old L17–19";
    const draft =
      "What happens if two callers reach requestToken() before the first request finishes?";
    s.inline = {
      file: 0,
      line: 17,
      anchor,
      ...conversationRange({ file: 0, anchor }),
      sourceVersion: s.source.version,
      draft,
    };
    if (id === "review-inline-reply") {
      ensureInlineConversation(s).messages.push(
        { role: "You", text: draft },
        {
          role: "Shelldon",
          text: "Each caller starts a separate request. Both write to the session store, so a slower response can overwrite a newer session. The new inFlight guard lets the second caller reuse the pending request.",
        },
      );
      s.inline.draft = "";
    }
  }
  if (baseID === "review-loading") s.source.status = "loading";
  if (["review-new-commits", "review-refreshing"].includes(baseID)) {
    s.source.pendingCommits = 2;
    s.generation = {
      quiz: "ready",
      semantic: "ready",
      quizRevision: 1,
      semanticRevision: 1,
    };
  }
  if (baseID === "review-refreshing") {
    s.source.status = "refreshing";
    s.understood[0] = new Set([3, 4, 5]);
  }
  if (baseID.startsWith("semantic-")) {
    s.page = "pr";
    s.view = "semantic";
    s.generation.semantic =
      baseID === "semantic-review"
        ? "ready"
        : baseID === "semantic-loading"
          ? "loading"
          : "idle";
  }
  if (baseID.startsWith("quiz")) {
    s.page = "pr";
    s.view = "quiz";
    s.generation.quiz =
      baseID === "quiz"
        ? "ready"
        : baseID === "quiz-loading"
          ? "loading"
          : "idle";
  }
  if (baseID.endsWith("-outdated")) {
    s.source.version = 2;
    s.source.revision = "b72e0d4";
    s.source.commitCount = 5;
    s.generation = {
      quiz: "ready",
      semantic: "ready",
      quizRevision: 1,
      semanticRevision: 1,
    };
  }
  // An explicitly opened later conversation for judging dark code/chat together.
  // This fixture does not change the app's collapsed, empty default.
  if (id === "review-dark") {
    s.conversations[248] = [demoConversation()];
    s.threadCollapsed = false;
    s.collapsedFolders.add("tests");
    // A fifteen-row selection in the first hunk and the entire second hunk.
    s.understood[0] = new Set(Array.from({ length: 19 }, (_, i) => i + 11));
    // Show a complete file beside the partially understood refresh.ts.
    s.understood[1] = new Set(files[1].lines.keys());
  }
  const folder = new URL(`screens/${id}/`, root);
  await mkdir(folder, { recursive: true });
  // Preserve literal source indentation and syntax runs during pre-commit formatting.
  const html = render(s, "../../").replaceAll(
    '<div class="code-line ',
    '<!-- prettier-ignore -->\n<div class="code-line ',
  );
  await writeFile(
    new URL("screen.html", folder),
    await format(html, { parser: "html" }),
  );
  await writeFile(
    new URL("screen.css", folder),
    await format(
      `[data-screen="${id}"] { height: 100%; background: var(--ds-paper); color: var(--ds-ink); font-family: var(--ds-font-sans); }`,
      { parser: "css" },
    ),
  );
  console.log(`Generated ${fileURLToPath(folder)}`);
}
