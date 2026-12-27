import { prs, files, groups, reviewProgress, escapeHTML as e } from "./data.js";
import { symbols } from "../assets/material/symbols.js";
import { conversationRange, draftKey } from "./conversations.js";
import { resultsOutdated } from "./source.js";

const icon = (name) =>
  symbols[name].replace(
    "<svg ",
    '<svg class="material-icon" aria-hidden="true" focusable="false" fill="currentColor" ',
  );
const btn = (text, action, extra = "", symbol = "") =>
  `<button type="button" class="btn ${extra}" data-action="${action}">${text}${symbol ? icon(symbol) : ""}</button>`;
const active = (yes) => (yes ? " active" : "");
const prIcon = icon("merge");
export function topbar(s, assetBase) {
  return `<header class="topbar"><button class="brand" data-action="home" aria-label="Shelldon home"><img src="${assetBase}design-system/brand/mark-${s.theme === "dark" ? "dark" : "light"}.svg" alt="" width="26" height="26"><span class="brand-wordmark">Shelldon</span></button>
    <nav class="workspace-tabs" aria-label="Open workspaces"><div class="workspace-tab${active(s.page === "home")}"><button data-action="home">${icon("list_alt")} &nbsp; Pull requests</button></div>
    ${s.tabs
      .map(
        (id) =>
          `<div class="workspace-tab${active(s.page === "pr" && s.id === id)}"><button data-action="open" data-id="${id}">${prIcon} &nbsp; #${id} <span class="count">${
            id === 248
              ? "Session refresh"
              : prs
                  .find((p) => p.id === id)
                  .title.split(" ")
                  .slice(0, 2)
                  .join(" ")
          }</span></button><button class="close-tab" data-action="close" data-id="${id}" aria-label="Close PR ${id} tab">${icon("close")}</button></div>`,
      )
      .join("")}</nav>
    <span class="agent-indicator">${icon("circle")} Local harness <span class="badge neutral">Demo</span></span><button type="button" class="theme-toggle" data-action="toggle-theme" aria-label="Switch to ${s.theme === "dark" ? "light" : "dark"} mode" title="Switch to ${s.theme === "dark" ? "light" : "dark"} mode">${icon(s.theme === "dark" ? "light_mode" : "dark_mode")}</button><span class="avatar" aria-label="You">${icon("person")}</span></header>`;
}
export function libraryResults(s) {
  return prs.filter(
    (p) =>
      (s.filter === "All" || p.state === s.filter) &&
      (!s.repository || p.repo === s.repository) &&
      `${p.title} ${p.repo} #${p.id} ${p.author}`
        .toLowerCase()
        .includes(s.search.trim().toLowerCase()),
  );
}
function changes(plus, minus) {
  return `<span class="changes mono"><span class="added">+${plus}</span><span class="removed">−${minus}</span></span>`;
}
function fileChanges(file) {
  const count = (kind) => file.lines.filter(([type]) => type === kind).length;
  return changes(count("add"), count("del"));
}
function preview(p) {
  if (!p)
    return `<section class="inspector empty">No pull request selected</section>`;
  const full = p.id === 248;
  return `<section class="inspector" aria-label="Pull request preview">
    <div class="inspector-head">${icon("folder_code")} ${e(p.repo)} <span class="mono">#${p.id}</span>
      <button class="btn primary" data-action="${full ? "continue" : "open"}" data-id="${p.id}">${full ? "Continue review" : "Open overview"} ${icon("arrow_forward")}</button>
    </div>
    <div class="preview-body">
      <h2>${e(p.title)}</h2>
      <div class="preview-byline"><span class="badge">${prIcon} ${p.state}</span><strong>${p.author}</strong> opened ${p.time.toLowerCase()}</div>
      <div class="branches">${icon("account_tree")}<span class="mono">${e(p.branch)}</span>${icon("arrow_forward")}<span class="mono">main</span></div>
      <p>${e(p.summary)}</p>
      ${
        full
          ? `<div class="check-line">${icon("check_circle")} All checks passed <span class="muted">24 tests</span></div>
        <div class="preview-section"><strong>Files changed <span class="count">${files.length}</span></strong>${changes(p.plus, p.minus)}</div>
        ${files.map((file, index) => `<button class="preview-file" data-action="preview-file" data-file="${index}">${icon("description")}<span class="mono">${file.path}</span>${fileChanges(file)}${icon("north_east")}</button>`).join("")}
        <div class="preview-section"><strong>Diff preview</strong><span class="mono muted">${files[0].name}</span></div>
        <div class="sample-diff">${files[0].lines
          .slice(5, 15)
          .map(
            ([kind, old, line, text]) =>
              `<div class="code-line ${kind}"><span class="line-number">${line ?? old}</span><span class="line-sign">${kind === "add" ? "+" : kind === "del" ? "−" : ""}</span><code>${syntax(text)}</code></div>`,
          )
          .join("")}</div>`
          : `<div class="preview-section"><strong>Changes</strong>${changes(p.plus, p.minus)}</div>
        <p class="muted">This sample includes the overview only. Open #248 to explore code review.</p>${btn("Review #248", "continue")}`
      }
    </div>
  </section>`;
}
export function home(s) {
  const results = libraryResults(s);
  const current = results.find((p) => p.id === s.previewId) ?? results[0];
  const scopes = [
    ["All", "inbox"],
    ["Open", "merge"],
    ["Merged", "check_circle"],
  ];
  const repositories = [...new Set(prs.map((p) => p.repo))];
  return `<section class="home">
    <aside class="library-nav">
      <h1>Pull requests</h1>
      <nav aria-label="PR status">${scopes
        .map(([state, symbol]) => {
          const count = prs.filter(
            (p) =>
              (!s.repository || p.repo === s.repository) &&
              (state === "All" || state === p.state),
          ).length;
          return `<button class="filter${active(s.filter === state)}" data-action="filter" data-filter="${state}" aria-pressed="${s.filter === state}">${icon(symbol)}${state}<span class="count">${count}</span></button>`;
        })
        .join("")}</nav>
      <h2>Repositories</h2>
      <nav aria-label="Repositories">${["", ...repositories].map((repo) => `<button class="filter${active(s.repository === repo)}" data-action="repository" data-repo="${e(repo)}" aria-pressed="${s.repository === repo}">${icon(repo ? "folder_code" : "view_list")}${e(repo || "All repositories")}</button>`).join("")}</nav>
    </aside>
    <section class="pr-list" aria-label="Pull request list">
      <label class="search-box">${icon("search")}<input class="search" type="search" data-field="search" aria-label="Search pull requests" placeholder="Search pull requests…" value="${e(s.search)}"><kbd>/</kbd></label>
      <div class="list-head">${results.length} ${results.length === 1 ? "result" : "results"}<span>Newest first</span></div>
      <div id="pr-results">${
        results
          .map(
            (
              p,
            ) => `<button class="pr-row${active(current === p)}" data-action="preview" data-id="${p.id}" aria-pressed="${current === p}" tabindex="${current === p ? 0 : -1}">
        <span class="pr-meta">${icon(p.state === "Open" ? "merge" : "check_circle")} ${e(p.repo)} <span class="mono">#${p.id}</span><span class="pr-time">${p.time}</span></span>
        <span class="pr-title" title="${e(p.title)}">${e(p.title)}</span>
        <span class="pr-meta">${p.author} <span>·</span> ${p.state}${s.conversations[p.id].length ? ` ${icon("forum")} ${s.conversations[p.id].length}` : ""}${changes(p.plus, p.minus)}</span>
      </button>`,
          )
          .join("") || '<p class="empty">No pull requests match.</p>'
      }</div>
    </section>${preview(current)}</section>`;
}
function sourceControls(s) {
  if (s.id !== 248) return "";
  const busy = ["loading", "refreshing"].includes(s.source.status);
  const label = busy
    ? s.source.status === "loading"
      ? "Loading…"
      : "Refreshing…"
    : s.source.pendingCommits
      ? `${s.source.pendingCommits} new commits · Refresh`
      : "Refresh";
  return `<div class="source-controls"><button type="button" class="btn${s.source.pendingCommits ? " new-commits" : ""}" data-action="refresh-files" ${busy ? "disabled" : ""} title="Refresh PR source · ${e(s.source.revision)}" aria-label="${busy ? label : s.source.pendingCommits ? `Refresh PR with ${s.source.pendingCommits} new commits` : "Refresh PR source"}">${icon("refresh")}<span ${busy ? 'role="status"' : ""}>${label}</span></button></div>`;
}
function prHeader(s) {
  const p = prs.find((p) => p.id === s.id);
  return `<section class="pr-header"><div class="title-row"><span class="breadcrumb">${e(p.repo)} <span>/</span></span><h1 title="${e(p.title)} · #${p.id}">${e(p.title)} <span class="muted">#${p.id}</span></h1><span class="badge">${prIcon} ${p.state}</span>${sourceControls(s)}</div>
    <nav class="pr-nav" aria-label="PR features">${[
      ["overview", "Overview"],
      [
        "files",
        `Files changed${["ready", "refreshing"].includes(s.source.status) ? ` <span class="count">${files.length}</span>` : ""}`,
      ],
      [
        "quiz",
        `Quiz${s.generation.quiz === "ready" ? ` <span class="count">${s.quizQuestions.length}</span>` : ""}`,
      ],
      [
        "semantic",
        `Semantic review${s.generation.semantic === "ready" ? ` <span class="count">${groups.length}</span>` : ""}`,
      ],
    ]
      .map(
        ([id, label]) =>
          `<button data-action="view" data-view="${id}" class="${active(s.view === id)}" aria-current="${s.view === id ? "page" : "false"}">${icon({ overview: "library_books", files: "difference", quiz: "quiz", semantic: "account_tree" }[id])}${label}</button>`,
      )
      .join("")}</nav></section>`;
}
function syntax(text) {
  return text
    .split(
      /("[^"]*"|\b(?:import|from|let|null|export|async|function|const|await|return|if)\b)/g,
    )
    .map((t) =>
      /^(import|from|let|null|export|async|function|const|await|return|if)$/.test(
        t,
      )
        ? `<span class="syntax-key">${e(t)}</span>`
        : t.startsWith('"')
          ? `<span class="syntax-str">${e(t)}</span>`
          : e(t),
    )
    .join("");
}
function lines(s, fileIndex, rows) {
  const f = files[fileIndex];
  const understood = s.understood[fileIndex];
  const selection = s.inline?.file === fileIndex ? s.inline : null;
  const selectedRows = selection
    ? rows.filter((index) => index >= selection.start && index <= selection.end)
    : [];
  const renderRow = (index) => {
    const [kind, old, n, text] = f.lines[index];
    const label = `Ask about ${f.name}, ${n === null ? "old " : ""}line ${n ?? old}`;
    return `<div class="code-line ${kind}${selectedRows.includes(index) ? " selected" : ""}" data-line-index="${index}" data-file="${fileIndex}"><button class="line-number" data-line-index="${index}" data-file="${fileIndex}" aria-label="${e(label)}">${old ?? ""}</button><button class="line-number" data-line-index="${index}" data-file="${fileIndex}" aria-label="${e(label)}">${n ?? ""}</button><span class="line-sign">${kind === "add" ? "+" : kind === "del" ? "−" : ""}</span><code>${syntax(text)}</code></div>`;
  };
  const notesAfter = (index) => {
    const markers = (s.conversations[s.id] || []).map((conversation, i) =>
      conversation.file === fileIndex &&
      conversationRange(conversation).end === index &&
      s.inline?.conversationIndex !== i
        ? `<div class="conversation-marker"><button class="link" data-action="show-inline" data-conversation="${i}">${icon("expand_more")} Conversation <span class="count">${conversation.messages.length} messages</span></button></div>`
        : "",
    );
    const composer =
      selection?.end === index ? inlineComposer(s, selectedRows) : "";
    return composer + markers.join("");
  };
  const blocks = [];
  for (let start = 0; start < rows.length;) {
    if (!understood?.has(rows[start])) {
      blocks.push(renderRow(rows[start]) + notesAfter(rows[start]));
      start++;
      continue;
    }
    let end = start + 1;
    while (end < rows.length && understood.has(rows[end])) end++;
    const folded = rows.slice(start, end);
    const count = folded.length;
    const key = `${fileIndex}-${rows[0]}-${rows.at(-1)}-${folded[0]}-${folded.at(-1)}`;
    blocks.push(
      `<details class="understood-fold" data-fold="${key}"><summary>${icon("expand_more")}<span>${count} ${count === 1 ? "line" : "lines"} understood</span><span class="fold-show">Show lines</span><span class="fold-hide">Hide lines</span></summary>${folded.map(renderRow).join("")}</details>${folded.map(notesAfter).join("")}`,
    );
    start = end;
  }
  return `<div class="code-lines">${blocks.join("")}</div>`;
}
function messages(items) {
  return items
    .map(
      (m) =>
        `<article class="message"><div class="message-author"><span class="avatar">${icon(m.role === "You" ? "person" : "smart_toy")}</span>${e(m.role)}${m.role === "Shelldon" ? '<span class="badge neutral">Demo reply</span>' : ""}</div>${m.text
          .split("\n")
          .map((p) => `<p>${e(p)}</p>`)
          .join("")}</article>`,
    )
    .join("");
}
function inlineComposer(s, rows) {
  const q = s.inline;
  const conversation = q.sent
    ? s.conversations[s.id][q.conversationIndex]
    : null;
  const draft = q.sent ? s.drafts[draftKey(s, q.conversationIndex)] : q.draft;
  const earlier =
    (conversation?.sourceVersion ?? q.sourceVersion ?? 1) < s.source.version;
  const marked = rows.every((index) => s.understood[q.file]?.has(index));
  const rangeAction = `${marked ? "Unmark" : "Mark"} ${rows.length} ${rows.length === 1 ? "line" : "lines"}${marked ? "" : " understood"}`;
  return `<section class="inline-question" aria-label="Inline conversation"><div class="panel-heading"><span>${q.sent ? "Inline conversation" : "Ask about this code"}</span><div class="range-actions"><button type="button" class="understood-toggle${marked ? " is-understood" : ""}" data-action="understood-range"${s.source.status === "refreshing" ? " disabled" : ""}>${icon(marked ? "check_circle" : "circle")}${rangeAction}</button><button data-action="cancel-inline" aria-label="Close inline conversation">${icon("close")}</button></div></div><span class="anchor">${e(q.anchor)}</span>${earlier ? '<span class="badge amber">Earlier revision</span>' : ""}${conversation ? messages(conversation.messages) : ""}<form data-form="inline"><textarea id="inline-text" data-draft="inline" aria-label="${q.sent ? "Follow up" : "Your question"}" placeholder="${q.sent ? "Ask a follow-up…" : "What would you like to understand?"}" required>${e(draft || "")}</textarea><div class="composer-actions"><span>${q.sent ? btn("Open in panel", "open-panel", "", "north_east") : ""}</span><div class="composer-submit-actions">${q.sent ? "" : btn("Cancel", "cancel-inline")}<button class="btn primary" type="submit">${q.sent ? "Reply" : "Ask question"} ${icon("arrow_upward")}</button></div></div></form><p class="demo-note">Simulated reply · No harness connected</p></section>`;
}
const layoutClasses = (s) =>
  `${s.treeCollapsed ? " tree-collapsed" : ""}${s.threadCollapsed ? " thread-collapsed" : ""}`;
function panelToggle(panel, collapsed, label) {
  const direction = (panel === "tree") === collapsed ? "right" : "left";
  return `<button type="button" class="panel-toggle points-${direction}" data-action="toggle-panel" data-panel="${panel}" aria-label="${collapsed ? "Expand" : "Collapse"} ${label}" title="${collapsed ? "Expand" : "Collapse"} ${label}" aria-expanded="${!collapsed}">${icon("expand_more")}</button>`;
}
function fileBranch(branch, s, parent = "") {
  const rows = [...branch].map(([name, entry]) => {
    const label = e(name);
    if (entry instanceof Map) {
      const path = parent ? `${parent}/${name}` : name;
      const open = s.collapsedFolders.has(path) ? "" : " open";
      return `<li><details class="tree-disclosure" data-folder="${e(path)}"${open}><summary class="tree-folder" aria-label="${e(path)} folder"><span class="folder-chevron">${icon("expand_more")}</span><span class="folder-open">${icon("folder_open")}</span><span class="folder-closed">${icon("folder")}</span><span class="tree-name" title="${e(path)}">${label}</span></summary>${fileBranch(entry, s, path)}</details></li>`;
    }

    const selected = s.file === entry;
    const understood = s.understood[entry]?.size === files[entry].lines.length;
    const status = understood
      ? `<span class="file-status" title="All diff lines understood">${icon("check")}</span>`
      : '<span class="file-status">M</span>';
    return `<li><button class="file${active(selected)}" data-action="file" data-file="${entry}" title="${e(files[entry].path)}" aria-label="${label}${understood ? ", understood" : ""}"${selected ? ' aria-current="true"' : ""}>${icon("description")}<span class="tree-name">${label}</span>${status}</button></li>`;
  });
  return `<ul class="tree-branch" role="list">${rows.join("")}</ul>`;
}
function changedFilesTree(s) {
  const root = new Map();
  for (const [index, file] of files.entries()) {
    const folders = file.path.split("/");
    const name = folders.pop();
    let branch = root;
    for (const folder of folders) {
      if (!branch.has(folder)) branch.set(folder, new Map());
      branch = branch.get(folder);
    }
    branch.set(name, index);
  }
  return fileBranch(root, s);
}
function filePanel(s, semanticView = false) {
  const label = semanticView ? "review groups" : "file panel";
  const progress = reviewProgress(s);
  const explanation =
    "Self-reported understanding: marked lines / total diff lines. Not a code-safety assessment.";
  const summary = `<div class="understanding-summary" title="${explanation}" aria-live="polite"><div class="understanding-heading"><span>Understanding</span><strong>${progress.percent}%</strong></div><progress class="understanding-meter" max="100" value="${progress.percent}" aria-label="Understanding: ${progress.percent} percent, ${progress.understood} of ${progress.total} lines understood"></progress><span class="understanding-caption">${progress.understood} of ${progress.total} lines understood</span></div>`;
  if (s.treeCollapsed)
    return `<aside class="file-tree collapsed-rail">${panelToggle("tree", true, label)}${icon(semanticView ? "account_tree" : "folder")}<span class="rail-understanding" title="${explanation}" aria-label="Understanding ${progress.percent} percent">${progress.percent}%</span></aside>`;
  const content = semanticView
    ? `<p class="pr-meta">Related changes, together.</p>${groups.map((g, i) => `<button class="group${active(i === s.group)}" data-action="group" data-group="${i}" title="${e(g.title)}"><span class="eyebrow">0${i + 1}</span><strong>${e(g.title)}</strong><small>${new Set(g.hunks.map((h) => h.file)).size} files</small></button>`).join("")}<div class="tree-note">Demo grouping · 6 related excerpts<br>Groups may share a hunk. This is a reading order, not a safety score.</div>`
    : changedFilesTree(s);
  return `<aside class="file-tree"><div class="panel-heading"><span>${semanticView ? "Review by intent" : "Files changed"} <span class="count">3</span></span>${panelToggle("tree", false, label)}</div>${summary}<div id="tree-panel-content">${content}</div></aside>`;
}
function thread(s) {
  const items = s.conversations[s.id] || [];
  const q = items[s.thread];
  if (s.threadCollapsed)
    return `<aside class="thread-panel collapsed-rail" aria-label="Conversations">${panelToggle("thread", true, "conversation panel")}${icon("forum")}<span class="rail-understanding" aria-label="${items.length} conversations">${items.length}</span></aside>`;
  return `<aside class="thread-panel" aria-label="Conversations"><div class="thread-header"><div class="panel-heading"><span>Conversations <span class="count">${items.length}</span></span>${panelToggle("thread", false, "conversation panel")}</div>${items.length ? `<select class="thread-select" aria-label="Select conversation" data-field="thread">${items.map((t, i) => `<option value="${i}" ${i === s.thread ? "selected" : ""}>${e(t.messages[0].text.slice(0, 48))}</option>`).join("")}</select>` : '<span class="muted">Ask from a line, or start here.</span>'}</div><div class="thread-content" id="thread-panel-content"><div class="messages">${q ? `<div class="conversation-actions"><button class="anchor" data-action="source" data-file="${q.file}" data-line="${q.line}">${icon("north_east")} ${e(q.anchor)}</button><button class="link" data-action="show-inline" data-conversation="${s.thread}">Show inline</button></div>${messages(q.messages)}` : '<div class="empty">Select a line or drag a range to ask a question.</div>'}</div>
    <div class="thread-footer"><form class="composer" data-form="thread"><textarea id="thread-text" data-draft="thread" aria-label="${q ? "Continue the conversation" : "Ask about this PR"}" placeholder="${q ? "Ask a follow-up…" : "Ask about this PR…"}" required>${e(s.drafts[draftKey(s, s.thread)] || "")}</textarea><div class="composer-actions"><span class="muted">Local harness · Demo</span><button class="btn primary" type="submit" aria-label="Send follow-up">Send ${icon("arrow_upward")}</button></div></form><p class="demo-note">Simulated replies · No harness connected</p></div></div></aside>`;
}
function fileHeader(index, sourceLine) {
  const file = files[index];
  const source =
    sourceLine === undefined
      ? ""
      : `<button type="button" class="link file-source-link" data-action="source" data-file="${index}" data-line="${sourceLine}" aria-label="Open full file ${e(file.path)}">Full file ${icon("north_east")}</button>`;
  return `<div class="diff-toolbar">${icon("code")}<span class="mono">${e(file.path)}</span>${source || fileChanges(file)}</div>`;
}
function diffHunk(s, file, rows, label) {
  if (!rows.length) return "";
  const marked = rows.every((row) => s.understood[file]?.has(row));
  const key = `${file}-${rows[0]}-${rows.at(-1)}`;
  return `<section class="diff-hunk" data-hunk="${key}" data-file="${file}"><div class="hunk-header"><span>${e(label)}</span><button type="button" class="understood-toggle${marked ? " is-understood" : ""}" data-action="understood-diff" aria-pressed="${marked}" aria-label="${e(`Mark block understood: ${files[file].name}, ${label}`)}" title="${marked ? "Unmark this block" : "Mark this block understood"}"${s.source.status === "refreshing" ? " disabled" : ""}>${icon(marked ? "check_circle" : "circle")}${marked ? "Block understood" : "Mark block understood"}</button></div>${lines(s, file, rows)}</section>`;
}
function fullFileDiff(s, file, index) {
  const hunks = file.hunkStarts.map((start, i) => {
    const end = file.hunkStarts[i + 1] ?? file.lines.length;
    const rows = Array.from(
      { length: end - start },
      (_, offset) => start + offset,
    );
    const [, old, head] = file.lines[start];
    return diffHunk(s, index, rows, `@@ −${old ?? 0} +${head ?? 0} @@`);
  });
  return `<article class="file-diff" data-diff-file="${index}" aria-label="${e(file.path)}">${fileHeader(index)}${hunks.join("")}</article>`;
}
function filesLoading(s) {
  const tree = s.treeCollapsed
    ? `<aside class="file-tree collapsed-rail">${panelToggle("tree", true, "file panel")}${icon("folder")}</aside>`
    : `<aside class="file-tree"><div class="panel-heading"><span>Files changed</span>${panelToggle("tree", false, "file panel")}</div><div class="loading-tree" aria-hidden="true">${"<span></span>".repeat(4)}</div></aside>`;
  return `<section class="review-layout${layoutClasses(s)}">${tree}<section class="diff-pane file-loading-pane" aria-busy="true" aria-label="Loading file changes"><div class="file-loading-status" role="status"><strong>Loading file changes…</strong><span>Fetching the PR diff</span><progress aria-label="Loading PR source"></progress></div><div class="diff-skeleton" aria-hidden="true"><div class="skeleton-file-header"></div>${'<div class="skeleton-code-line"></div>'.repeat(12)}</div></section>${thread(s)}</section>`;
}
function review(s) {
  if (["idle", "loading"].includes(s.source.status)) return filesLoading(s);
  const diffs = files.map((file, i) => fullFileDiff(s, file, i)).join("");
  return `<section class="review-layout${layoutClasses(s)}" aria-busy="${s.source.status === "refreshing"}">${filePanel(s)}<section class="diff-pane" aria-label="Code diff">${diffs}<div class="diff-hint">End of changes · Select lines to ask a question or mark them understood.</div></section>${thread(s)}</section>`;
}
function overview(s) {
  const full = s.id === 248;
  const p = prs.find((p) => p.id === s.id);
  return `<section class="content-page"><div class="overview-grid"><div><div class="card"><div class="message-author"><span class="avatar">${p.author.slice(0, 2).toUpperCase()}</span>${e(p.author)} <span class="muted">opened this pull request</span></div><h2>${full ? "Share the work. Not the requests." : "Pull request overview"}</h2><p>${full ? "Multiple requests can trigger a token refresh at the same time. This change shares one pending refresh and clears it when the operation settles." : "This PR demonstrates opening and switching workspaces. The full code, conversation, quiz, and semantic review demo lives in #248."}</p>${full ? "<h3>What changed</h3><ul><li>Reuse the in-flight refresh operation.</li><li>Publish the refreshed session once.</li><li>Test concurrent callers and retries after failure.</li></ul>" : ""}<p>${btn(full ? "Read the changes" : "Open full demo #248", full ? "read-files" : "continue", "primary", "arrow_forward")}</p></div><div class="timeline">${icon("commit")} &nbsp; ${s.source.commitCount} commits pushed &nbsp; <span class="mono">${e(s.source.revision)}</span><br><br>${icon("check_circle")} &nbsp; All checks passed &nbsp; · &nbsp; 24 tests</div></div><aside class="card"><h3>Review details</h3><p class="muted">Author<br><strong>${e(p.author)}</strong></p><p class="muted">Repository<br><strong>${e(p.repo)}</strong></p><p class="muted">Merge into<br><span class="mono">main</span></p><p class="muted">From branch<br><span class="mono">${e(p.branch)}</span></p><p class="muted">${s.source.commitCount} commits</p><p class="muted">Review tools</p><p>Files changed<br>Quiz<br>Semantic review</p><div class="feedback">Your harness is the brain.<br><span class="muted">OpenCode, pi, Claude Code, or your existing agent. No hosted AI required.</span></div><p class="pr-meta">Static demo · No GitHub or agent connection</p>${full ? `<p><button type="button" class="btn" data-action="simulate-commits" ${["loading", "refreshing"].includes(s.source.status) ? "disabled" : ""}>Demo: add 2 commits</button></p>` : ""}</aside></div></section>`;
}
function outdatedNotice(s, feature) {
  if (!resultsOutdated(s, feature)) return "";
  const name = feature === "quiz" ? "quiz" : "semantic review";
  return `<div class="outdated-notice" role="status"><span>New commits · This ${name} is from an earlier revision.</span><button type="button" class="btn" data-action="generate" data-feature="${feature}">${icon("refresh")}Refresh ${name}</button></div>`;
}
function generationState(s, feature, assetBase) {
  const quiz = feature === "quiz";
  const loading = s.generation[feature] === "loading";
  const title = quiz ? "Quiz" : "Semantic review";
  const description = quiz
    ? "Check your understanding with questions about this PR."
    : "Review related changes together, grouped across files by intent.";
  const name = quiz ? "quiz" : "semantic review";
  const mascot = quiz ? "mascot-quiz.svg" : "mascot-semantic-review.svg";
  const verb =
    s.generation[`${feature}Previous`] === "ready"
      ? "Refreshing"
      : "Generating";
  return `<section class="content-page generation-page"><div class="generation-card" aria-busy="${loading}"><div class="generation-copy"><h2>${loading ? `${verb} ${name}…` : title}</h2><p class="muted">${loading ? (quiz ? "Preparing questions and source-backed explanations." : "Connecting related code changes across files.") : description}</p></div><img class="generation-mascot" src="${assetBase}assets/${mascot}" alt="" width="144" height="144">${loading ? `<div class="generation-status" role="status"><progress aria-label="${verb} ${name}"></progress><span>Demo generation in progress</span></div><button type="button" class="btn" data-action="cancel-generation" data-feature="${feature}">Cancel</button><p class="demo-note">Simulated generation · No harness connected</p>` : `<button type="button" class="btn primary" data-action="generate" data-feature="${feature}">Generate ${name}</button>`}</div></section>`;
}
function quiz(s, assetBase) {
  if (s.generation.quiz !== "ready")
    return generationState(s, "quiz", assetBase);
  const questions = s.quizQuestions;
  const notice = outdatedNotice(s, "quiz");
  if (s.quiz >= questions.length) {
    const score = questions.filter((q, i) => s.answers[i] === q.correct).length;
    return `${notice}<section class="content-page"><div class="quiz-wrap"><div class="page-top"><div><span class="eyebrow">Practice complete</span><h2>You made time to understand.</h2><p>${score} of ${questions.length} answers correct. This is practice, not a safety verdict.</p></div></div><div class="card">${questions.map((q, i) => `<p><strong>${i + 1}. ${e(q.q)}</strong><br><span class="${s.answers[i] === q.correct ? "added" : "removed"}">${s.answers[i] === q.correct ? "Correct" : "Revisit"}</span> · ${e(q.why)}</p>`).join("")}${btn("Try again", "restart-quiz")} ${btn("Back to code", "read-files", "primary")}</div></div></section>`;
  }
  const q = questions[s.quiz],
    checked = s.answers[s.quiz] !== undefined;
  return `${notice}<section class="content-page"><div class="quiz-wrap"><div class="page-top"><div><h2>Know what you’re reviewing.</h2><p>Source-backed explanations. No pressure.</p></div><span class="badge neutral">Practice</span></div><div class="quiz-progress">${questions.map((_, i) => `<span class="${i <= s.quiz ? "done" : ""}"></span>`).join("")}</div><form class="card" data-form="quiz"><span class="eyebrow">Question ${s.quiz + 1} of ${questions.length}</span><h3 class="quiz-title">${e(q.q)}</h3>${q.options.map((o, i) => `<label class="option"><input type="radio" name="answer" value="${i}" required ${checked ? "disabled" : ""} ${(checked ? s.answers[s.quiz] : s.selected) === i ? "checked" : ""}><span>${e(o)}</span></label>`).join("")}${checked ? `<div class="feedback"><strong>${s.answers[s.quiz] === q.correct ? "That’s right." : "Not quite. Here’s the reasoning."}</strong><br>${e(q.why)}<br><strong>Correct answer:</strong> ${e(q.options[q.correct])}<br><button type="button" class="link" data-action="source" data-file="${q.file}" data-line="${q.line}">View source ${icon("north_east")} ${files[q.file].name}:${q.line}</button></div>` : ""}<div class="composer-actions"><span class="muted">Based on demo PR #248</span>${checked ? btn(s.quiz === questions.length - 1 ? "See results" : "Next question", "next-quiz", "primary", "arrow_forward") : '<button type="submit" class="btn primary">Check answer</button>'}</div></form></div></section>`;
}
function semantic(s, assetBase) {
  if (s.generation.semantic !== "ready")
    return generationState(s, "semantic", assetBase);
  const g = groups[s.group];
  const excerpts = g.hunks
    .map(({ file, from, to }) => {
      const entry = files[file];
      const rows = entry.lines.flatMap((line, index) => {
        // Keep removals with their following head line in an excerpt.
        const head =
          line[2] ??
          entry.lines.slice(index + 1).find((next) => next[2] !== null)?.[2];
        return head >= from && head <= to ? [index] : [];
      });
      return `<article class="file-diff" aria-label="${e(entry.path)} lines ${from} to ${to}">${fileHeader(file, from)}${diffHunk(s, file, rows, `Head · L${from}–${to}`)}</article>`;
    })
    .join("");
  return `${outdatedNotice(s, "semantic")}<section class="semantic-layout${layoutClasses(s)}">${filePanel(s, true)}<section class="diff-pane" aria-label="Grouped code changes"><div class="semantic-explanation"><span class="eyebrow">Group 0${s.group + 1}</span><h2>${g.title}</h2><p>${g.why}</p></div>${excerpts}</section>${thread(s)}</section>`;
}
export function render(s, assetBase = "") {
  const body =
    s.page === "home"
      ? home(s)
      : prHeader(s) +
        (s.id !== 248
          ? overview(s)
          : s.view === "files"
            ? review(s)
            : s.view === "quiz"
              ? quiz(s, assetBase)
              : s.view === "semantic"
                ? semantic(s, assetBase)
                : overview(s));
  const status =
    s.page === "home"
      ? `<span><kbd>${icon("keyboard_arrow_up")}</kbd><kbd>${icon("keyboard_arrow_down")}</kbd> Select</span><span><kbd>${icon("keyboard_return")}</kbd> Open</span><span><kbd>/</kbd> Search</span>`
      : `<span>${icon("account_tree")} ${e(prs.find((p) => p.id === s.id).branch)}</span>${s.id === 248 ? `<span>${icon("commit")} ${e(s.source.revision)}</span>` : ""}`;
  return `<div class="sh" data-theme="${s.theme === "dark" ? "dark" : "light"}">${topbar(s, assetBase)}${body}<footer class="status-line">${status}<span class="status-end">Demo workspace · Sample data</span></footer></div>`;
}
