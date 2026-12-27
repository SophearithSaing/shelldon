import test from "node:test";
import assert from "node:assert/strict";
import {
  initialState as createInitialState,
  escapeHTML,
  prs,
  files,
  reviewProgress,
  demoConversation,
  toggleUnderstood,
} from "./data.js";
import { completeSourceLoad, resultsOutdated } from "./source.js";
import {
  ensureInlineConversation,
  inlineView,
  draftKey,
  conversationRange,
} from "./conversations.js";
import { libraryResults, render } from "./render.js";
import { readFileSync, readdirSync } from "node:fs";
import { symbols } from "../assets/material/symbols.js";
import postcss from "postcss";
const initialState = () => {
  const s = createInitialState();
  s.source.status = "ready";
  s.threadCollapsed = false;
  s.conversations[248] = [demoConversation()];
  return s;
};
const luminance = (hex) =>
  hex
    .slice(1)
    .match(/../g)
    .map((n) => parseInt(n, 16) / 255)
    .map((n) => (n <= 0.04045 ? n / 12.92 : ((n + 0.055) / 1.055) ** 2.4))
    .reduce((sum, n, i) => sum + n * [0.2126, 0.7152, 0.0722][i], 0);

test("asset inventory contains only registered images, used icon sources, fonts and supporting documentation", () => {
  const root = new URL("../", import.meta.url);
  const project = JSON.parse(
    readFileSync(new URL("project.json", root), "utf8"),
  );
  const renderer = readFileSync(new URL("prototype/render.js", root), "utf8");
  const styles = readFileSync(new URL("design-system/ui.css", root), "utf8");
  const walk = (path) =>
    readdirSync(new URL(path, root), { withFileTypes: true }).flatMap(
      (entry) =>
        entry.isDirectory()
          ? walk(`${path}${entry.name}/`)
          : [`${path}${entry.name}`],
    );
  const assets = walk("assets/");
  assert.deepEqual(
    assets.toSorted(),
    project.sources.filter((path) => path.startsWith("assets/")).toSorted(),
  );
  const images = assets.filter((path) =>
    /^assets\/[^/]+\.(png|svg)$/.test(path),
  );
  assert.deepEqual(
    images.toSorted(),
    ["assets/mascot-quiz.svg", "assets/mascot-semantic-review.svg"].toSorted(),
  );
  for (const image of images)
    assert.ok(
      renderer.includes(image.split("/").at(-1)),
      `${image} is rendered`,
    );
  for (const font of assets.filter((path) => /\.(woff2|ttf)$/.test(path)))
    assert.ok(styles.includes(font.split("/").at(-1)), `${font} is loaded`);
  const icons = assets.filter(
    (path) => path.startsWith("assets/material/") && path.endsWith(".svg"),
  );
  assert.deepEqual(
    icons.map((path) => path.split("/").at(-1).replace(".svg", "")).toSorted(),
    Object.keys(symbols).toSorted(),
  );
  for (const [name, svg] of Object.entries(symbols)) {
    assert.equal(
      readFileSync(new URL(`assets/material/${name}.svg`, root), "utf8").trim(),
      svg,
    );
    assert.ok(
      renderer.includes(`"${name}"`) || renderer.includes(`'${name}'`),
      `${name} is referenced by the renderer`,
    );
  }
});

test("library selection previews a matching PR without loading its source", () => {
  const s = createInitialState();
  assert.equal(libraryResults(s).length, prs.length);
  assert.match(render(s), /class="inspector"[\s\S]*Continue review/);
  assert.equal(s.source.status, "idle");
  s.repository = "acme / web";
  s.filter = "Merged";
  s.search = "Alex";
  assert.deepEqual(
    libraryResults(s).map((p) => p.id),
    [239],
  );
  assert.match(
    render(s),
    /class="pr-row active" data-action="preview" data-id="239"/,
  );
  s.search = "#248";
  assert.deepEqual(libraryResults(s), []);
  assert.match(render(s), /No pull request selected/);
  assert.doesNotMatch(render(s), /class="preview-file"/);
});

test("review and library exports preserve source lines and indentation after formatting", () => {
  const rows = files.flatMap((f) => f.lines);
  const source = new Set(rows.map((row) => escapeHTML(row[3])));
  for (const id of [
    "review",
    "review-inline",
    "review-inline-reply",
    "review-dark",
    "semantic-review",
    "pull-requests",
  ]) {
    const html = readFileSync(
      new URL(`../screens/${id}/screen.html`, import.meta.url),
      "utf8",
    );
    const code = Array.from(
      html.matchAll(/<code>(.*?)<\/code>/gs),
      ([, text]) => text.replace(/<[^>]+>/g, ""),
    );
    assert.ok(code.length > 0);
    for (const row of code) {
      assert.ok(
        source.has(row),
        `${id}: unexpected source whitespace: ${JSON.stringify(row)}`,
      );
    }
  }
  const pr = prs.find((p) => p.id === 248);
  assert.equal(pr.plus, rows.filter(([kind]) => kind === "add").length);
  assert.equal(pr.minus, rows.filter(([kind]) => kind === "del").length);
});

test("primary interactions retain theme-specific green and readable labels, excluding disabled buttons", () => {
  const tokens = postcss.parse(
    readFileSync(
      new URL("../design-system/tokens.css", import.meta.url),
      "utf8",
    ),
  );
  const css = postcss.parse(
    readFileSync(new URL("../design-system/ui.css", import.meta.url), "utf8"),
  );
  const themes = [];
  tokens.walkRules((rule) => {
    if (
      rule.selector === ":root" ||
      rule.selector.includes('[data-theme="dark"]')
    ) {
      const values = {};
      rule.walkDecls((d) => (values[d.prop] = d.value));
      themes.push(values);
    }
  });
  assert.equal(themes.length, 2);
  for (const theme of themes) {
    const label = luminance(theme["--ds-on-accent"]);
    let previous = luminance(theme["--ds-accent"]);
    for (const name of ["--ds-accent-hover", "--ds-accent-pressed"]) {
      const fill = luminance(theme[name]);
      assert.ok(fill < previous, `${name} should darken the green`);
      assert.ok(
        (Math.max(fill, label) + 0.05) / (Math.min(fill, label) + 0.05) >= 4.5,
        `${name} label contrast`,
      );
      previous = fill;
    }
  }
  const interactions = [];
  css.walkRules((rule) => {
    if (
      rule.selector.includes(".btn") &&
      /:hover|:active/.test(rule.selector)
    ) {
      assert.ok(rule.selector.includes(":enabled"), rule.selector);
      if (rule.selector.includes(".primary")) {
        const expected = rule.selector.endsWith(":active")
          ? "--ds-accent-pressed"
          : "--ds-accent-hover";
        const values = {};
        rule.walkDecls((d) => (values[d.prop] = d.value));
        assert.equal(values.background, `var(${expected})`);
        assert.equal(values["border-color"], `var(${expected})`);
        interactions.push(expected);
      }
    }
  });
  assert.deepEqual(interactions, ["--ds-accent-hover", "--ds-accent-pressed"]);
});

test("diff-specific fills strengthen changed rows while keeping syntax and gutters readable in both themes", () => {
  const tokens = postcss.parse(
    readFileSync(
      new URL("../design-system/tokens.css", import.meta.url),
      "utf8",
    ),
  );
  const contrast = (a, b) =>
    (Math.max(luminance(a), luminance(b)) + 0.05) /
    (Math.min(luminance(a), luminance(b)) + 0.05);
  tokens.walkRules((rule) => {
    const theme = {};
    rule.walkDecls((d) => (theme[d.prop] = d.value));
    for (const [kind, status] of [
      ["add", "success"],
      ["del", "error"],
    ]) {
      const fill = theme[`--ds-diff-${kind}`],
        gutter = theme[`--ds-diff-${kind}-gutter`];
      assert.ok(
        contrast(fill, theme["--ds-paper"]) >
          contrast(theme[`--ds-${status}-soft`], theme["--ds-paper"]),
        "diff fill should stand apart from unchanged code more than feedback washes",
      );
      for (const foreground of [
        "--ds-ink",
        "--ds-syntax-key",
        "--ds-syntax-str",
      ])
        assert.ok(
          contrast(fill, theme[foreground]) >= 4.5,
          `${rule.selector}: ${foreground} on ${kind}`,
        );
      assert.ok(
        contrast(gutter, theme[`--ds-${status}`]) >= 4.5,
        `${rule.selector}: ${kind} gutter labels`,
      );
    }
  });
});

test("opening an inline conversation repeatedly keeps one canonical transcript", () => {
  const s = initialState();
  s.inline = {
    file: 0,
    start: 9,
    end: 12,
    line: 18,
    anchor: "refresh.ts · L18–21",
    draft: "Question",
  };
  const conversation = ensureInlineConversation(s);
  conversation.messages.push({ role: "You", text: "Question" });
  assert.equal(s.conversations[248].length, 2);
  assert.equal(ensureInlineConversation(s), conversation);
  const index = s.inline.conversationIndex;
  s.inline = inlineView(s, index);
  assert.equal(ensureInlineConversation(s), conversation);
  s.conversations[248][index].messages.push({
    role: "Shelldon",
    text: "Panel reply",
  });
  assert.equal(ensureInlineConversation(s).messages.length, 2);
  assert.equal(s.conversations[248].length, 2);
});

test("fresh workspaces start with Conversations collapsed and no sample transcript", () => {
  const s = createInitialState();
  s.page = "pr";
  s.source.status = "ready";
  assert.equal(s.threadCollapsed, true);
  assert.equal(s.conversations[248].length, 0);
  const html = render(s);
  assert.ok(html.includes("thread-panel collapsed-rail"));
  assert.ok(!html.includes('class="messages"'));
  assert.ok(!html.includes('class="thread-select"'));
  assert.ok(!html.includes('data-form="thread"'));
});

test("an inline question does not automatically open the conversation panel", () => {
  const s = createInitialState();
  s.page = "pr";
  s.source.status = "ready";
  s.inline = {
    file: 0,
    start: 9,
    end: 9,
    line: 18,
    anchor: "refresh.ts · L18",
    draft: "Why?",
  };
  ensureInlineConversation(s).messages.push(
    { role: "You", text: "Why?" },
    { role: "Shelldon", text: "Demo answer" },
  );
  assert.equal(s.threadCollapsed, true);
  assert.equal(s.conversations[248].length, 1);
  assert.ok(render(s).includes("Open in panel"));
  assert.ok(!render(s).includes('data-form="thread"'));
  s.thread = s.inline.conversationIndex;
  s.threadCollapsed = false;
  assert.ok(render(s).includes('data-form="thread"'));
});

test("shared drafts are conversation- and PR-specific", () => {
  const s = initialState();
  const key = draftKey(s, 0);
  s.drafts[key] = "Unsent follow-up";
  s.inline = inlineView(s, 0);
  assert.equal(
    s.drafts[draftKey(s, s.inline.conversationIndex)],
    "Unsent follow-up",
  );
  assert.notEqual(key, draftKey(s, 1));
  s.id = 247;
  assert.notEqual(key, draftKey(s, 0));
});

test("existing source anchors restore the entire selected range", () => {
  const s = initialState();
  assert.deepEqual(conversationRange(s.conversations[248][0]), {
    start: 16,
    end: 18,
  });
  assert.equal(inlineView(s, 0).sent, true);
});

test("both views render the same reply and draft without a move action", () => {
  const s = initialState();
  s.page = "pr";
  s.inline = inlineView(s, 0);
  s.drafts[draftKey(s, 0)] = "Shared draft";
  s.conversations[248][0].messages.push({
    role: "You",
    text: "A synchronized follow-up",
  });
  const html = render(s);
  assert.equal(html.split("A synchronized follow-up").length - 1, 2);
  assert.equal(html.split("Shared draft").length - 1, 2);
  assert.ok(html.includes("Open in panel"));
  assert.ok(html.includes("Show inline"));
  assert.ok(html.includes("Inline conversation"));
  assert.ok(html.includes("Conversations"));
  assert.ok(!html.includes("Move to thread"));
});

test("closing inline leaves a code marker and conversation available", () => {
  const s = initialState();
  s.page = "pr";
  const html = render(s);
  assert.ok(html.includes('class="conversation-marker"'));
  assert.ok(html.includes('data-action="show-inline" data-conversation="0"'));
  assert.equal(s.conversations[248].length, 1);
});

test("inline actions group Cancel beside Ask question while Open in panel stays left", () => {
  const s = initialState();
  s.page = "pr";
  s.inline = {
    file: 0,
    start: 9,
    end: 12,
    line: 18,
    anchor: "refresh.ts · L18–21",
    draft: "",
  };
  const html = render(s);
  const actions = html.match(
    /<div class="composer-submit-actions">([\s\S]*?)<\/div>/,
  )[1];
  assert.ok(actions.includes("Cancel"));
  assert.ok(actions.indexOf("Cancel") < actions.indexOf("Ask question"));
  s.inline = inlineView(s, 0);
  const sent = render(s);
  assert.ok(
    sent.indexOf("Open in panel") < sent.indexOf("composer-submit-actions"),
  );
  assert.ok(!sent.includes(">MY<"));
  assert.ok(sent.includes('aria-label="You"'));
});

test("Files changed keeps all files in order and marks only the chosen hunk", () => {
  const s = initialState();
  s.page = "pr";
  const secondHunk = [26, 27, 28, 29];
  assert.equal(toggleUnderstood(s, 0, secondHunk), true);
  const html = render(s);
  assert.equal((html.match(/class="file-diff"/g) || []).length, 3);
  assert.ok(
    html.indexOf('data-diff-file="0"') < html.indexOf('data-diff-file="1"'),
  );
  assert.ok(
    html.indexOf('data-diff-file="1"') < html.indexOf('data-diff-file="2"'),
  );
  const hunks = [
    ...html.matchAll(
      /data-hunk="([^"]+)"[^>]*><div class="hunk-header">.*?data-action="understood-diff" aria-pressed="(true|false)"/g,
    ),
  ].map(([, key, marked]) => [key, marked === "true"]);
  assert.deepEqual(hunks, [
    ["0-0-25", false],
    ["0-26-29", true],
    ["1-0-7", false],
    ["2-0-13", false],
  ]);
  assert.ok(html.includes("4 of 52 lines understood"));
  assert.match(
    html,
    /<details class="understood-fold"[^>]*><summary>.*4 lines understood/,
  );
});

test("the file checkmark requires all hunks and clears when a row is unmarked", () => {
  const s = initialState();
  s.page = "pr";
  const complete = /aria-label="refresh\.ts, understood"/;
  const split = files[0].hunkStarts[1];
  const rows = [...files[0].lines.keys()];
  toggleUnderstood(s, 0, rows.slice(0, split));
  assert.doesNotMatch(render(s), complete);
  toggleUnderstood(s, 0, rows.slice(split));
  assert.match(render(s), complete);
  assert.match(render(s), /title="All diff lines understood"/);
  toggleUnderstood(s, 0, [0]);
  assert.doesNotMatch(render(s), complete);
});

test("folder disclosure state uses the full path and never removes file diffs", () => {
  const s = initialState();
  s.page = "pr";
  assert.match(render(s), /data-folder="src\/auth" open>/);
  s.collapsedFolders.add("src/auth");
  const html = render(s);
  assert.match(html, /data-folder="src" open>/);
  assert.match(html, /data-folder="src\/auth">/);
  assert.match(html, /data-folder="tests\/auth" open>/);
  assert.equal((html.match(/class="file-diff"/g) || []).length, 3);
});

test("a selected range can be folded without hiding its conversation marker", () => {
  const s = initialState();
  s.page = "pr";
  s.inline = { file: 0, start: 11, end: 25, anchor: "refresh.ts" };
  assert.ok(render(s).includes("Mark 15 lines understood"));
  const rows = Array.from({ length: 15 }, (_, i) => i + 11);
  toggleUnderstood(s, 0, rows);
  assert.ok(render(s).includes("Unmark 15 lines"));
  s.inline = null;
  const html = render(s);
  const fold = html.match(
    /<details class="understood-fold"[^>]*>.*?<\/details>/,
  )?.[0];
  assert.ok(fold);
  assert.equal((fold.match(/class="code-line /g) || []).length, 15);
  assert.ok(!fold.includes("conversation-marker"));
  assert.ok(html.includes('</details><div class="conversation-marker">'));
});

test("understanding counts unique rows and reverses when unmarked", () => {
  const s = initialState();
  assert.deepEqual(reviewProgress(s), { understood: 0, total: 52, percent: 0 });
  toggleUnderstood(s, 0, [1, 2, 3]);
  toggleUnderstood(s, 0, [2, 3, 4]);
  assert.equal(reviewProgress(s).understood, 4);
  assert.equal(toggleUnderstood(s, 0, [2, 3, 4]), false);
  assert.equal(reviewProgress(s).understood, 1);
  for (const [file, { lines }] of files.entries())
    toggleUnderstood(
      s,
      file,
      lines.map((_, index) => index),
    );
  assert.equal(reviewProgress(s).percent, 100);
  toggleUnderstood(s, 0, [1]);
  assert.equal(reviewProgress(s).understood, 51);
});

test("semantic excerpts reuse compact file sections and shared understood state", () => {
  const s = initialState();
  s.page = "pr";
  s.view = "semantic";
  s.generation.semantic = "ready";
  // The same source rows are shared, even when another intent group overlaps.
  toggleUnderstood(s, 0, [0, 1, 12, 13, 14]);
  const html = render(s);
  assert.equal((html.match(/class="file-diff"/g) || []).length, 2);
  assert.match(html, /Head · L15–24<\/span><button .*?aria-pressed="false"/);
  const folded = html.match(
    /<details class="understood-fold"[^>]*>.*?<\/details>/,
  )?.[0];
  assert.equal((folded?.match(/class="code-line /g) || []).length, 3);
  assert.ok(html.includes('data-action="source" data-file="2" data-line="18"'));
  assert.ok(html.includes("5 of 52 lines understood"));
  assert.ok(!html.includes('data-diff-file="1"'));
  assert.ok(!html.includes("Ask about this group"));
  s.group = 2;
  assert.match(
    render(s),
    /Head · L21–23<\/span><button .*?aria-pressed="true"/,
  );
});

test("both generated features start idle and require an explicit generate action", () => {
  const s = initialState();
  s.page = "pr";
  for (const feature of ["quiz", "semantic"]) {
    s.view = feature;
    assert.equal(s.generation[feature], "idle");
    const html = render(s);
    assert.ok(
      html.includes(`data-action="generate" data-feature="${feature}"`),
    );
    assert.ok(!html.includes('data-form="quiz"'));
    assert.ok(!html.includes('class="file-diff"'));
  }
});

test("loading features show status/cancel without duplicate generation or early counts", () => {
  const s = initialState();
  s.page = "pr";
  for (const feature of ["quiz", "semantic"]) {
    s.view = feature;
    s.generation[feature] = "loading";
    const html = render(s);
    assert.ok(html.includes('aria-busy="true"'));
    assert.ok(
      html.includes(
        `data-action="cancel-generation" data-feature="${feature}"`,
      ),
    );
    assert.ok(!html.includes('data-action="generate"'));
    assert.ok(!html.includes('Semantic review <span class="count">'));
  }
});

test("ready feature tabs show actual question and group counts", () => {
  const s = initialState();
  s.page = "pr";
  s.generation = { quiz: "ready", semantic: "ready" };
  const html = render(s);
  assert.ok(html.includes('Quiz <span class="count">5</span>'));
  assert.ok(html.includes('Semantic review <span class="count">3</span>'));
});

test("mascots use local screen-relative assets only for generation views", () => {
  const s = initialState();
  s.page = "pr";
  for (const [feature, name] of [
    ["quiz", "quiz"],
    ["semantic", "semantic-review"],
  ]) {
    s.view = feature;
    for (const state of ["idle", "loading"]) {
      s.generation[feature] = state;
      assert.ok(
        render(s, "../../").includes(`src="../../assets/mascot-${name}.svg"`),
      );
    }
    s.generation[feature] = "ready";
    assert.ok(!render(s).includes('class="generation-mascot"'));
  }
});

test("quiz count, progress, final question and results adapt to returned list length", () => {
  for (const count of [2, 7]) {
    const s = initialState();
    s.page = "pr";
    s.view = "quiz";
    s.generation.quiz = "ready";
    const sample = s.quizQuestions;
    s.quizQuestions = Array.from({ length: count }, (_, i) => ({
      ...sample[i % sample.length],
    }));
    let html = render(s);
    assert.ok(html.includes(`Quiz <span class="count">${count}</span>`));
    assert.ok(html.includes(`Question 1 of ${count}`));
    const progress = html.match(/class="quiz-progress">([\s\S]*?)<\/div>/)[1];
    assert.equal((progress.match(/<span/g) || []).length, count);
    s.quiz = count - 1;
    s.answers[count - 1] = s.quizQuestions[count - 1].correct;
    html = render(s);
    assert.ok(html.includes(`Question ${count} of ${count}`));
    assert.ok(html.includes("See results"));
    s.quiz = count;
    html = render(s);
    assert.ok(html.includes(`1 of ${count} answers correct`));
  }
});

test("first file load shows skeletons without presenting a loaded file count or real diff", () => {
  const s = createInitialState();
  s.page = "pr";
  s.source.status = "loading";
  const html = render(s);
  assert.ok(html.includes("Loading file changes…"));
  assert.ok(html.includes('aria-busy="true"'));
  assert.ok(!html.includes('class="file-diff"'));
  assert.ok(!html.includes('Files changed <span class="count">'));
  completeSourceLoad(s.source, s.understood);
  assert.ok(render(s).includes('class="file-diff"'));
  assert.equal(s.source.version, 1);
});

test("new commits are explicit and refreshing retains the cached diff", () => {
  const s = initialState();
  s.page = "pr";
  s.source.pendingCommits = 2;
  assert.ok(render(s).includes("2 new commits · Refresh"));
  s.source.status = "refreshing";
  const html = render(s);
  assert.ok(html.includes("Refreshing…"));
  assert.equal((html.match(/class="file-diff"/g) || []).length, 3);
});

test("new source revision resets row understanding but does not regenerate or drop history", () => {
  const s = initialState();
  toggleUnderstood(s, 0, [0, 1]);
  s.source.pendingCommits = 2;
  s.generation = {
    quiz: "ready",
    semantic: "ready",
    quizRevision: 1,
    semanticRevision: 1,
  };
  const before = s.conversations[248];
  assert.equal(completeSourceLoad(s.source, s.understood), true);
  assert.equal(s.source.version, 2);
  assert.equal(s.source.commitCount, 5);
  assert.equal(s.source.pendingCommits, 0);
  assert.deepEqual(s.understood, {});
  assert.equal(s.conversations[248], before);
  assert.ok(resultsOutdated(s, "quiz"));
  assert.ok(resultsOutdated(s, "semantic"));
  assert.equal(s.generation.quiz, "ready");
  s.generation.quizRevision = 2;
  assert.equal(resultsOutdated(s, "quiz"), false);
});

test("refresh without new commits preserves understood rows and current generated results", () => {
  const s = initialState();
  toggleUnderstood(s, 1, [1, 2]);
  s.generation.quiz = "ready";
  assert.equal(completeSourceLoad(s.source, s.understood), false);
  assert.equal(s.source.version, 1);
  assert.deepEqual(s.understood[1], new Set([1, 2]));
  assert.equal(resultsOutdated(s, "quiz"), false);
});

test("outdated generated results offer manual refresh buttons", () => {
  const s = initialState();
  s.page = "pr";
  s.source.version = 2;
  s.generation = {
    quiz: "ready",
    semantic: "ready",
    quizRevision: 1,
    semanticRevision: 1,
  };
  for (const feature of ["quiz", "semantic"]) {
    s.view = feature;
    const html = render(s);
    assert.ok(html.includes("from an earlier revision"));
    assert.ok(
      html.includes(`data-action="generate" data-feature="${feature}"`),
    );
    assert.equal(s.generation[feature], "ready");
  }
});

test("theme rendering uses scoped attributes and an accessible switch without changing review state", () => {
  const s = initialState();
  s.page = "pr";
  s.theme = "dark";
  toggleUnderstood(s, 1, [0, 1]);
  const dark = render(s);
  assert.ok(dark.includes('class="sh" data-theme="dark"'));
  assert.ok(dark.includes('aria-label="Switch to light mode"'));
  assert.ok(dark.includes("design-system/brand/mark-dark.svg"));
  assert.ok(dark.includes('<span class="brand-wordmark">Shelldon</span>'));
  assert.ok(dark.includes("2 lines understood"));
  s.theme = "light";
  const light = render(s);
  assert.ok(light.includes('class="sh" data-theme="light"'));
  assert.ok(light.includes('aria-label="Switch to dark mode"'));
  assert.ok(light.includes("design-system/brand/mark-light.svg"));
  assert.ok(!light.includes("design-system/brand/mark-dark.svg"));
  assert.deepEqual(s.understood[1], new Set([0, 1]));
  assert.equal(s.conversations[248].length, 1);
});
