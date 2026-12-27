import { initialState, files, toggleUnderstood } from "./data.js";
import { libraryResults, render } from "./render.js";
import {
  draftKey,
  ensureInlineConversation,
  inlineView,
} from "./conversations.js";
import { completeSourceLoad, resultsOutdated } from "./source.js";

const app = document.querySelector("#app");
const s = initialState();
// Keep this version's theme choice independent of the archived prototype.
const themePreference = "shelldon-glass-theme";
try {
  const saved = localStorage.getItem(themePreference);
  s.theme = ["light", "dark"].includes(saved) ? saved : "dark";
} catch {
  s.theme = "dark";
}
const workspaces = {};
const inlineCache = {};
let drag = null;
const generationTimers = new Map();
const sourceTimers = new Map();
const workspaceKeys = [
  "view",
  "source",
  "generation",
  "file",
  "quiz",
  "quizQuestions",
  "selected",
  "answers",
  "group",
  "understood",
  "thread",
  "inline",
  "treeCollapsed",
  "collapsedFolders",
  "threadCollapsed",
  "panelScroll",
];
function draw() {
  app.innerHTML = render(s);
}
function drawKeepingScroll() {
  const openFolds = [...app.querySelectorAll(".understood-fold[open]")].map(
    (fold) => fold.dataset.fold,
  );
  const positions = [
    "diff-pane",
    "messages",
    "file-tree",
    "pr-results",
    "inspector",
    "content-page",
  ].map((name) => {
    const el = app.querySelector(
      name === "pr-results" ? "#pr-results" : `.${name}`,
    );
    return { name, top: el?.scrollTop || 0, left: el?.scrollLeft || 0 };
  });
  draw();
  for (const key of openFolds) {
    const fold = app.querySelector(`[data-fold="${key}"]`);
    if (fold) fold.open = true;
  }
  for (const { name, top, left } of positions) {
    const el = app.querySelector(
      name === "pr-results" ? "#pr-results" : `.${name}`,
    );
    if (el) {
      el.scrollTop = top;
      el.scrollLeft = left;
    }
  }
}
function remember() {
  workspaces[s.id] = Object.fromEntries(workspaceKeys.map((k) => [k, s[k]]));
}
function open(id, view) {
  if (s.page === "pr") remember();
  if (!s.tabs.includes(id)) s.tabs.push(id);
  const fresh = initialState();
  Object.assign(
    s,
    Object.fromEntries(workspaceKeys.map((k) => [k, fresh[k]])),
    workspaces[id] || { view: "overview" },
  );
  s.page = "pr";
  s.id = id;
  if (view) s.view = view;
  if (s.view === "files") ensureFilesLoaded();
  draw();
}
function loadFiles(refresh = false) {
  if (s.id !== 248 || sourceTimers.has(s.id)) return;
  const id = s.id,
    source = s.source,
    understood = s.understood;
  source.status =
    refresh && source.status === "ready" ? "refreshing" : "loading";
  sourceTimers.set(
    id,
    setTimeout(() => {
      completeSourceLoad(source, understood);
      sourceTimers.delete(id);
      if (s.id === id && s.source === source && s.page === "pr") {
        drawKeepingScroll();
        if (s.view === "files") {
          if (source.pendingFile !== undefined) {
            jumpToFile(source.pendingFile);
            delete source.pendingFile;
          } else if (source.pendingAnchor) {
            const { file, line } = source.pendingAnchor;
            delete source.pendingAnchor;
            highlightSource(file, line);
          } else
            app
              .querySelector(".inline-question")
              ?.scrollIntoView({ block: "nearest" });
        }
      }
    }, 1400),
  );
}
function ensureFilesLoaded() {
  if (s.source.status === "idle") loadFiles();
}
function enterFiles() {
  s.view = "files";
  ensureFilesLoaded();
  draw();
}
function saveInline() {
  inlineCache[`${s.id}-${s.inline?.file ?? s.file}`] = s.inline;
}
function highlightFile(file) {
  s.file = file;
  app.querySelectorAll(".file[data-file]").forEach((el) => {
    const selected = Number(el.dataset.file) === file;
    el.classList.toggle("active", selected);
    if (selected) el.setAttribute("aria-current", "true");
    else el.removeAttribute("aria-current");
  });
}
function jumpToFile(file) {
  highlightFile(file);
  app
    .querySelector(`[data-diff-file="${file}"]`)
    ?.scrollIntoView({ block: "start" });
}
function setConversationDraft(index, value) {
  s.drafts[draftKey(s, index)] = value;
  for (const [selector, selected] of [
    ["#inline-text", s.inline?.conversationIndex],
    ["#thread-text", s.thread],
  ]) {
    const field = app.querySelector(selector);
    if (selected === index && field && field.value !== value)
      field.value = value;
  }
}
function showInline(index) {
  if (
    s.inline &&
    !s.inline.sent &&
    s.inline.draft &&
    !confirm("Discard this unsent question?")
  )
    return;
  saveInline();
  s.inline = inlineView(s, index);
  s.file = s.inline.file;
  s.view = "files";
  saveInline();
  ensureFilesLoaded();
  draw();
  for (const fold of app.querySelectorAll(
    ".understood-fold:has(.code-line.selected)",
  ))
    fold.open = true;
  app.querySelector(".inline-question")?.scrollIntoView({ block: "nearest" });
  app.querySelector("#inline-text")?.focus({ preventScroll: true });
}
function togglePanel(panel) {
  for (const name of ["diff-pane", "messages", "file-tree"]) {
    const el = app.querySelector(`.${name}:not(.collapsed-rail)`);
    if (el) s.panelScroll[name] = { top: el.scrollTop, left: el.scrollLeft };
  }
  const key = panel === "tree" ? "treeCollapsed" : "threadCollapsed";
  s[key] = !s[key];
  draw();
  for (const [name, pos] of Object.entries(s.panelScroll)) {
    const el = app.querySelector(`.${name}`);
    if (el) {
      el.scrollTop = pos.top;
      el.scrollLeft = pos.left;
    }
  }
  app
    .querySelector(`[data-action="toggle-panel"][data-panel="${panel}"]`)
    ?.focus({ preventScroll: true });
}
function source(file, line) {
  saveInline();
  s.file = file;
  s.view = "files";
  s.inline = inlineCache[`${s.id}-${file}`] || null;
  if (["idle", "loading"].includes(s.source.status))
    s.source.pendingAnchor = { file, line };
  ensureFilesLoaded();
  draw();
  highlightSource(file, line);
}
function highlightSource(file, line) {
  const row = files[file].lines.findIndex((l) => l[2] === line);
  const el = app.querySelector(
    `.code-line[data-file="${file}"][data-line-index="${row}"]`,
  );
  if (el) {
    const fold = el.closest(".understood-fold");
    if (fold) fold.open = true;
    el.classList.add("selected");
    el.scrollIntoView({ block: "center" });
  }
}
function markUnderstanding(button) {
  const hunk = button.closest(".diff-hunk");
  const file = Number(hunk.dataset.file);
  const selection =
    button.dataset.action === "understood-range" ? s.inline : null;
  const rows = [...hunk.querySelectorAll(".code-line")]
    .map((row) => Number(row.dataset.lineIndex))
    .filter(
      (row) => !selection || (row >= selection.start && row <= selection.end),
    );
  const marked = toggleUnderstood(s, file, rows);
  const closeSelection =
    marked && selection && !selection.sent && !selection.draft;
  if (closeSelection) {
    s.inline = null;
    inlineCache[`${s.id}-${file}`] = null;
  }
  drawKeepingScroll();
  const nextHunk = app.querySelector(`[data-hunk="${hunk.dataset.hunk}"]`);
  const focus = closeSelection
    ? nextHunk
        ?.querySelector(`.code-line[data-line-index="${rows.at(-1)}"]`)
        ?.closest(".understood-fold")
        ?.querySelector("summary")
    : nextHunk?.querySelector(`[data-action="${button.dataset.action}"]`);
  focus?.scrollIntoView({ block: "nearest", inline: "nearest" });
  focus?.focus({ preventScroll: true });
}
function reply(text, file = s.file) {
  if (/finally|fail|reject|retry|clear/i.test(text))
    return "Demo explanation: finally clears inFlight after either success or failure. A later caller can then start a new request instead of receiving an old rejected operation. The retry test in refresh.test.ts exercises that failure path.\nThis is a scripted example, not a response from your agent.";
  if (/concurr|share|same|request|flight/i.test(text))
    return "Demo explanation: refreshSession checks inFlight before calling requestToken. Concurrent callers reuse the pending operation. The test checks one network call and that both callers receive the same session.\nThis is a scripted example; a connected harness would investigate your exact question and source.";
  if (file === 1)
    return "Demo explanation: the store saves the new session and notifies each subscribed listener. The refresh path updates it inside the shared success callback.\nThis is a scripted example, not live analysis of your question.";
  return "This prototype does not run an agent. In the real app, your installed harness would receive this question with the selected source, file path, and PR revision.\nFor this demo, inspect the shared refresh in refresh.ts and the concurrency and retry assertions in refresh.test.ts. No live answer was generated.";
}
app.addEventListener(
  "toggle",
  (event) => {
    const folder = event.target;
    if (!folder.matches(".tree-disclosure")) return;
    const path = folder.dataset.folder;
    if (folder.open) s.collapsedFolders.delete(path);
    else s.collapsedFolders.add(path);
  },
  true,
);
function selectPreview(id) {
  s.previewId = id;
  drawKeepingScroll();
  const row = app.querySelector(".pr-row.active");
  row?.focus({ preventScroll: true });
  row?.scrollIntoView({ block: "nearest" });
  app.querySelector(".inspector").scrollTop = 0;
}
function openPreview(id) {
  open(id, id === 248 ? "files" : "overview");
}
app.addEventListener("click", (event) => {
  const b = event.target.closest("[data-action]");
  if (!b) return;
  if (b.closest("form")) event.preventDefault();
  const a = b.dataset.action;
  if (a === "home") {
    if (s.page === "pr") remember();
    s.page = "home";
    draw();
  } else if (a === "toggle-theme") {
    s.theme = s.theme === "dark" ? "light" : "dark";
    try {
      localStorage.setItem(themePreference, s.theme);
    } catch {
      /* Theme works without persistence. */
    }
    drawKeepingScroll();
    app
      .querySelector('[data-action="toggle-theme"]')
      ?.focus({ preventScroll: true });
  } else if (a === "preview") {
    const id = Number(b.dataset.id);
    if (event.detail > 1) openPreview(id);
    else if (id !== s.previewId || !b.classList.contains("active"))
      selectPreview(id);
  } else if (a === "preview-file") {
    const file = Number(b.dataset.file);
    open(248, "files");
    if (s.source.status === "loading") s.source.pendingFile = file;
    else jumpToFile(file);
  } else if (a === "open") open(Number(b.dataset.id));
  else if (a === "continue") open(248, "files");
  else if (a === "close") {
    const id = Number(b.dataset.id);
    if (s.page === "pr" && s.id === id) {
      remember();
      s.page = "home";
    }
    s.tabs = s.tabs.filter((t) => t !== id);
    draw();
  } else if (a === "filter" || a === "repository") {
    if (a === "filter") s.filter = b.dataset.filter;
    else s.repository = b.dataset.repo;
    s.previewId = libraryResults(s)[0]?.id;
    draw();
    app
      .querySelector(`[data-action="${a}"].active`)
      ?.focus({ preventScroll: true });
  } else if (a === "view") {
    if (b.dataset.view === "files") enterFiles();
    else {
      s.view = b.dataset.view;
      draw();
    }
  } else if (a === "refresh-files") {
    if (["loading", "refreshing"].includes(s.source.status)) return;
    loadFiles(true);
    drawKeepingScroll();
  } else if (a === "simulate-commits") {
    if (["loading", "refreshing"].includes(s.source.status)) return;
    s.source.pendingCommits = 2;
    drawKeepingScroll();
  } else if (a === "generate") {
    const feature = b.dataset.feature;
    if (
      !["quiz", "semantic"].includes(feature) ||
      !(s.generation[feature] === "idle" || resultsOutdated(s, feature))
    )
      return;
    const id = s.id,
      generation = s.generation,
      revision = s.source.version,
      answers = s.answers,
      key = `${id}-${feature}`;
    generation[`${feature}Previous`] = generation[feature];
    generation[feature] = "loading";
    draw();
    // Prototype only: no harness call, token usage, or fabricated percentage.
    generationTimers.set(
      key,
      setTimeout(() => {
        generation[feature] = "ready";
        generation[`${feature}Revision`] = revision;
        generationTimers.delete(key);
        if (feature === "quiz") {
          for (const answer of Object.keys(answers)) delete answers[answer];
          for (const context of [s.id === id ? s : null, workspaces[id]])
            if (context) {
              context.quiz = 0;
              context.selected = null;
            }
        }
        if (s.page === "pr" && s.id === id && s.generation === generation)
          drawKeepingScroll();
      }, 1600),
    );
  } else if (a === "cancel-generation") {
    const feature = b.dataset.feature,
      key = `${s.id}-${feature}`;
    if (!["quiz", "semantic"].includes(feature)) return;
    clearTimeout(generationTimers.get(key));
    generationTimers.delete(key);
    s.generation[feature] = s.generation[`${feature}Previous`] || "idle";
    draw();
  } else if (a === "read-files") enterFiles();
  else if (a === "toggle-panel") togglePanel(b.dataset.panel);
  else if (a === "file") jumpToFile(Number(b.dataset.file));
  else if (a === "understood-diff" || a === "understood-range")
    markUnderstanding(b);
  else if (a === "cancel-inline") {
    if (
      !s.inline?.sent &&
      s.inline?.draft &&
      !confirm("Discard this unsent question?")
    )
      return;
    const file = s.inline?.file;
    s.inline = null;
    if (file !== undefined) inlineCache[`${s.id}-${file}`] = null;
    drawKeepingScroll();
  } else if (a === "open-panel") {
    s.thread = s.inline.conversationIndex;
    s.threadCollapsed = false;
    drawKeepingScroll();
    app.querySelector("#thread-text")?.focus({ preventScroll: true });
  } else if (a === "show-inline") showInline(Number(b.dataset.conversation));
  else if (a === "source")
    source(Number(b.dataset.file), Number(b.dataset.line));
  else if (a === "next-quiz") {
    s.quiz++;
    s.selected = null;
    draw();
  } else if (a === "restart-quiz") {
    s.quiz = 0;
    s.answers = {};
    s.selected = null;
    draw();
  } else if (a === "group") {
    s.group = Number(b.dataset.group);
    draw();
  }
});
app.addEventListener(
  "scroll",
  (event) => {
    const pane = event.target;
    if (!pane.matches?.(".review-layout > .diff-pane")) return;
    const sections = [...pane.querySelectorAll("[data-diff-file]")];
    const top = pane.getBoundingClientRect().top;
    const headerHeight =
      pane.querySelector(".diff-toolbar")?.getBoundingClientRect().height || 0;
    let current = sections[0];
    for (const section of sections) {
      if (section.getBoundingClientRect().top <= top + headerHeight + 1)
        current = section;
    }
    // The final short file may not reach the sticky header before scrolling ends.
    if (
      pane.scrollTop > 0 &&
      pane.scrollTop + pane.clientHeight >= pane.scrollHeight - 1
    )
      current = sections.at(-1);
    if (current) highlightFile(Number(current.dataset.diffFile));
  },
  true,
);
app.addEventListener("input", (event) => {
  const el = event.target;
  if (el.dataset.field === "search") {
    s.search = el.value;
    s.previewId = libraryResults(s)[0]?.id;
    const start = el.selectionStart;
    draw();
    const search = app.querySelector('[data-field="search"]');
    search.focus();
    search.setSelectionRange(start, start);
  }
  if (el.dataset.draft === "inline" && s.inline) {
    if (s.inline.sent)
      setConversationDraft(s.inline.conversationIndex, el.value);
    else s.inline.draft = el.value;
  }
  if (el.dataset.draft === "thread") setConversationDraft(s.thread, el.value);
});
app.addEventListener("change", (event) => {
  if (event.target.dataset.field === "thread") {
    s.thread = Number(event.target.value);
    drawKeepingScroll();
  }
  if (event.target.name === "answer") s.selected = Number(event.target.value);
});
app.addEventListener("submit", (event) => {
  event.preventDefault();
  const form = event.target;
  if (form.dataset.form === "quiz") {
    const answer = new FormData(form).get("answer");
    if (answer === null) return;
    s.answers[s.quiz] = Number(answer);
    draw();
    return;
  }
  const el = form.querySelector("textarea"),
    text = el.value.trim();
  if (!text) {
    el.setCustomValidity("Write a question first.");
    el.reportValidity();
    el.oninput = () => el.setCustomValidity("");
    return;
  }
  if (form.dataset.form === "inline") {
    const conversation = ensureInlineConversation(s);
    conversation.messages.push(
      { role: "You", text },
      { role: "Shelldon", text: reply(text, s.inline.file) },
    );
    s.inline.draft = "";
    setConversationDraft(s.inline.conversationIndex, "");
    saveInline();
    drawKeepingScroll();
    app.querySelector(".inline-question")?.scrollIntoView({ block: "nearest" });
  } else if (form.dataset.form === "thread") {
    const all = s.conversations[s.id];
    if (!all.length) {
      all.push({
        anchor: "Whole PR · #" + s.id,
        file: s.file,
        line: files[s.file].lines[0][2],
        sourceVersion: s.source.version,
        messages: [],
      });
      s.thread = 0;
    }
    all[s.thread].messages.push(
      { role: "You", text },
      { role: "Shelldon", text: reply(text, all[s.thread].file) },
    );
    setConversationDraft(s.thread, "");
    drawKeepingScroll();
    const area = app.querySelector(".messages");
    if (area) area.scrollTop = area.scrollHeight;
  }
});
function selectRange(file, start, end) {
  const lo = Math.min(start, end),
    hi = Math.max(start, end);
  if (
    s.inline &&
    !s.inline.sent &&
    s.inline.draft &&
    !confirm("Discard this unsent question?")
  )
    return;
  const a = files[file].lines[lo],
    b = files[file].lines[hi];
  const old = a[2] === null && b[2] === null;
  const from = a[2] ?? a[1],
    to = b[2] ?? b[1];
  s.inline = {
    file,
    start: lo,
    end: hi,
    line: from,
    sourceVersion: s.source.version,
    anchor: `${files[file].name} · ${old ? "old " : ""}L${from}${from === to ? "" : "–" + to}`,
    draft: "",
  };
  s.file = file;
  drawKeepingScroll();
  app.querySelector("#inline-text")?.focus({ preventScroll: true });
  app.querySelector(".inline-question")?.scrollIntoView({ block: "nearest" });
}
function extendRangeFrom(row, extend) {
  const file = Number(row.dataset.file);
  if (
    extend &&
    s.inline?.file === file &&
    row
      .closest(".diff-hunk")
      .querySelector(`.code-line[data-line-index="${s.inline.start}"]`)
  )
    return s.inline.start;
  return Number(row.dataset.lineIndex);
}
app.addEventListener("pointerdown", (event) => {
  if (event.button !== 0) return;
  const row = event.target.closest(".code-line");
  if (!row?.closest(".diff-hunk")) return;
  event.preventDefault();
  const index = Number(row.dataset.lineIndex),
    file = Number(row.dataset.file);
  drag = {
    file,
    hunk: row.closest(".diff-hunk"),
    start: extendRangeFrom(row, event.shiftKey),
    end: index,
  };
});
app.addEventListener("pointerover", (event) => {
  if (!drag) return;
  const row = event.target.closest(".code-line");
  if (!row || !drag.hunk.contains(row)) return;
  drag.end = Number(row.dataset.lineIndex);
  app
    .querySelectorAll(".code-line")
    .forEach((el) =>
      el.classList.toggle(
        "selected",
        drag.hunk.contains(el) &&
          Number(el.dataset.lineIndex) >= Math.min(drag.start, drag.end) &&
          Number(el.dataset.lineIndex) <= Math.max(drag.start, drag.end),
      ),
    );
});
document.addEventListener("pointerup", () => {
  if (drag) {
    const d = drag;
    drag = null;
    selectRange(d.file, d.start, d.end);
  }
});
document.addEventListener("keydown", (event) => {
  if (event.isComposing) return;
  if (s.page === "home") {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.key === "/" && !event.target.matches("input")) {
      event.preventDefault();
      app.querySelector(".search").focus();
    }
    const rows = libraryResults(s);
    if (!rows.length) return;
    const index = Math.max(
      0,
      rows.findIndex((p) => p.id === s.previewId),
    );
    if (["ArrowUp", "ArrowDown"].includes(event.key)) {
      event.preventDefault();
      selectPreview(
        rows[
          Math.max(
            0,
            Math.min(
              rows.length - 1,
              index + (event.key === "ArrowDown" ? 1 : -1),
            ),
          )
        ].id,
      );
    }
    if (event.key === "Enter" && event.target.matches("body,.pr-row,.search")) {
      event.preventDefault();
      openPreview(rows[index].id);
    }
    return;
  }
  if (
    (event.key === "Enter" || event.key === " ") &&
    event.target.matches(".line-number")
  ) {
    event.preventDefault();
    const file = Number(event.target.dataset.file),
      index = Number(event.target.dataset.lineIndex);
    selectRange(file, extendRangeFrom(event.target, event.shiftKey), index);
  }
  if (event.key === "Escape" && s.inline && !s.inline.sent && !s.inline.draft) {
    s.inline = null;
    draw();
  }
});
draw();
