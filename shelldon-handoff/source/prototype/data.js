import { createSourceState } from "./source.js";

export const prs = [
  {
    id: 248,
    title: "Deduplicate concurrent session refreshes",
    repo: "acme / platform",
    author: "maya",
    time: "24 min ago",
    plus: 32,
    minus: 5,
    summary:
      "Share one in-flight refresh across concurrent callers. Clear the pending request after success or failure so the next caller can retry.",
    state: "Open",
    branch: "fix/single-flight-refresh",
    progress: "Not started",
  },
  {
    id: 247,
    title: "Add cursor pagination to the activity feed",
    summary:
      "Use a cursor for the next page of events so activity arriving during a request does not shift the current page.",
    repo: "acme / platform",
    author: "alex",
    time: "1 hour ago",
    plus: 124,
    minus: 18,
    state: "Open",
    branch: "feat/feed-cursor",
    progress: "Not started",
  },
  {
    id: 245,
    title: "Respect reduced motion in transitions",
    summary:
      "Read the system motion preference and skip animated transitions when reduced motion is enabled.",
    repo: "acme / web",
    author: "jules",
    time: "2 hours ago",
    plus: 42,
    minus: 12,
    state: "Open",
    branch: "fix/reduced-motion",
    progress: "Not started",
  },
  {
    id: 243,
    title: "Validate webhook signatures before parsing",
    summary:
      "Verify the original request body before parsing the event or passing it to a handler.",
    repo: "acme / platform",
    author: "sam",
    time: "Yesterday",
    plus: 68,
    minus: 9,
    state: "Open",
    branch: "fix/webhook-signature",
    progress: "Not started",
  },
  {
    id: 241,
    title: "Normalize timestamps at the API boundary",
    summary:
      "Convert incoming timestamps to UTC before passing values on to the rest of the application.",
    repo: "acme / platform",
    author: "maya",
    time: "Yesterday",
    plus: 31,
    minus: 20,
    state: "Merged",
    branch: "fix/timestamps",
    progress: "Reviewed",
  },
  {
    id: 239,
    title: "Move feature flags into typed configuration",
    summary:
      "Keep flag names and defaults together and validate their values when loading the application configuration.",
    repo: "acme / web",
    author: "alex",
    time: "2 days ago",
    plus: 94,
    minus: 56,
    state: "Merged",
    branch: "refactor/flags",
    progress: "Reviewed",
  },
];
export const files = [
  {
    name: "refresh.ts",
    path: "src/auth/refresh.ts",
    hunkStarts: [0, 26],
    lines: [
      ["ctx", 12, 12, 'import { sessionStore } from "./store";'],
      ["ctx", 13, 13, 'import { requestToken } from "./client";'],
      ["ctx", 14, 14, ""],
      ["add", null, 15, "let inFlight: Promise<Session> | null = null;"],
      ["ctx", 15, 16, ""],
      ["ctx", 16, 17, "export async function refreshSession() {"],
      ["del", 17, null, "  const session = await requestToken();"],
      ["del", 18, null, "  sessionStore.set(session);"],
      ["del", 19, null, "  return session;"],
      ["add", null, 18, "  if (inFlight) return inFlight;"],
      ["add", null, 19, ""],
      ["add", null, 20, "  inFlight = requestToken()"],
      ["add", null, 21, "    .then((session) => {"],
      ["add", null, 22, "      sessionStore.set(session);"],
      ["add", null, 23, "      return session;"],
      ["add", null, 24, "    })"],
      ["add", null, 25, "    .finally(() => {"],
      ["add", null, 26, "      inFlight = null;"],
      ["add", null, 27, "    });"],
      ["add", null, 28, ""],
      ["add", null, 29, "  return inFlight;"],
      ["ctx", 20, 30, "}"],
      ["ctx", 21, 31, ""],
      ["ctx", 22, 32, "export function getSession() {"],
      ["ctx", 23, 33, "  return sessionStore.get();"],
      ["ctx", 24, 34, "}"],
      ["ctx", 82, 92, "export function getCachedSession() {"],
      ["del", 83, null, "  return sessionStore.get() || null;"],
      ["add", null, 93, "  return sessionStore.get() ?? null;"],
      ["ctx", 84, 94, "}"],
    ],
  },
  {
    name: "store.ts",
    path: "src/auth/store.ts",
    hunkStarts: [0],
    lines: [
      ["ctx", 8, 8, "export const sessionStore = {"],
      ["ctx", 9, 9, "  get: () => currentSession,"],
      ["del", 10, null, "  set: (session) => currentSession = session,"],
      ["add", null, 10, "  set: (session: Session) => {"],
      ["add", null, 11, "    currentSession = session;"],
      ["add", null, 12, "    listeners.forEach((fn) => fn(session));"],
      ["add", null, 13, "  },"],
      ["ctx", 11, 14, "};"],
    ],
  },
  {
    name: "refresh.test.ts",
    path: "tests/auth/refresh.test.ts",
    hunkStarts: [0],
    lines: [
      ["add", null, 18, 'it("shares one refresh request", async () => {'],
      ["add", null, 19, "  const [a, b] = await Promise.all(["],
      ["add", null, 20, "    refreshSession(), refreshSession(),"],
      ["add", null, 21, "  ]);"],
      ["add", null, 22, "  expect(requestToken).toHaveBeenCalledTimes(1);"],
      ["add", null, 23, "  expect(a).toBe(b);"],
      ["add", null, 24, "});"],
      ["add", null, 25, ""],
      ["add", null, 26, 'it("can retry after rejection", async () => {'],
      ["add", null, 27, "  requestToken.mockRejectedValueOnce(error);"],
      ["add", null, 28, "  await expect(refreshSession()).rejects.toThrow();"],
      ["add", null, 29, "  await refreshSession();"],
      ["add", null, 30, "  expect(requestToken).toHaveBeenCalledTimes(2);"],
      ["add", null, 31, "});"],
    ],
  },
];
export const quizzes = [
  {
    q: "What happens when two callers refresh at the same time?",
    options: [
      "Each starts a separate network request.",
      "Both await the same in-flight refresh operation.",
      "The second request is rejected.",
      "The first request is cancelled.",
    ],
    correct: 1,
    why: "The inFlight guard returns the pending operation to later callers, so only one requestToken call is made.",
    file: 0,
    line: 18,
  },
  {
    q: "Why is inFlight cleared in finally?",
    options: [
      "To clear it only after success.",
      "To discard the returned session.",
      "To allow another refresh after success or failure.",
      "To cancel other callers.",
    ],
    correct: 2,
    why: "finally runs on both settlement paths. A rejected request must not leave a rejected operation cached forever.",
    file: 0,
    line: 25,
  },
  {
    q: "When is the session store updated?",
    options: [
      "Once when the shared request succeeds.",
      "Before the network request starts.",
      "Separately for every caller.",
      "Only when all callers disconnect.",
    ],
    correct: 0,
    why: "The store update is inside the shared request’s then callback, not in each caller.",
    file: 0,
    line: 22,
  },
  {
    q: "What does the concurrent-call test verify?",
    options: [
      "Refreshes never fail.",
      "Tokens have no expiry.",
      "The store is persistent.",
      "One request runs and both callers receive the same session.",
    ],
    correct: 3,
    why: "The test checks the request count and returned session identity. It does not prove all concurrency behavior is safe.",
    file: 2,
    line: 22,
  },
  {
    q: "Which regression does the retry test protect against?",
    options: [
      "A missing event listener.",
      "A rejected operation permanently blocking future refreshes.",
      "An expired cookie being deleted.",
      "A pagination cursor being reused.",
    ],
    correct: 1,
    why: "After one rejection, a later call must start a new request. Clearing inFlight is what allows this.",
    file: 2,
    line: 26,
  },
];
export const groups = [
  {
    title: "One refresh, many callers",
    why: "The request guard and its concurrency test describe the same single-flight contract.",
    hunks: [
      { file: 0, from: 15, to: 24 },
      { file: 2, from: 18, to: 24 },
    ],
  },
  {
    title: "Recover after a failed refresh",
    why: "The cleanup and retry test belong together: a rejected operation must not block future refreshes.",
    hunks: [
      { file: 0, from: 25, to: 29 },
      { file: 2, from: 26, to: 31 },
    ],
  },
  {
    title: "Publish the refreshed session",
    why: "The successful response updates the store, which notifies subscribers.",
    hunks: [
      { file: 0, from: 21, to: 23 },
      { file: 1, from: 10, to: 13 },
    ],
  },
];
export const escapeHTML = (s) =>
  String(s).replace(
    /[&<>"']/g,
    (c) =>
      ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[
        c
      ],
  );
export function reviewProgress(s) {
  let understood = 0;
  let total = 0;
  for (const [file, { lines }] of files.entries()) {
    understood += s.understood[file]?.size ?? 0;
    total += lines.length;
  }
  return {
    understood,
    total,
    percent: total ? Math.round((understood / total) * 100) : 0,
  };
}
export function toggleUnderstood(s, file, rows) {
  const understood = (s.understood[file] ??= new Set());
  const mark = !rows.every((row) => understood.has(row));
  for (const row of rows) {
    if (mark) understood.add(row);
    else understood.delete(row);
  }
  if (!understood.size) delete s.understood[file];
  return mark;
}
export function initialState() {
  return {
    page: "home",
    theme: "light",
    id: 248,
    tabs: [248, 247],
    view: "files",
    source: createSourceState(),
    generation: { quiz: "idle", semantic: "idle" },
    file: 0,
    filter: "All",
    repository: "",
    previewId: 248,
    search: "",
    quiz: 0,
    quizQuestions: quizzes,
    selected: null,
    answers: {},
    group: 0,
    understood: {},
    inline: null,
    thread: 0,
    treeCollapsed: false,
    collapsedFolders: new Set(),
    threadCollapsed: true,
    panelScroll: {},
    conversations: {
      248: [],
      247: [],
      245: [],
      243: [],
      241: [],
      239: [],
    },
    drafts: {},
  };
}

// An explicit later-state fixture for gallery/tests, never seeded in a fresh workspace.
export function demoConversation() {
  return {
    anchor: "refresh.ts · L25–27",
    file: 0,
    line: 25,
    sourceVersion: 1,
    messages: [
      { role: "You", text: "Why clear inFlight in finally instead of then?" },
      {
        role: "Shelldon",
        text: "A failed refresh needs cleanup too. finally runs whether requestToken resolves or rejects, so the next caller can start a fresh request.\nIf cleanup only lived in then, a rejection would leave inFlight pointing to a rejected operation. Every later caller would receive that same failure.\nThe retry test covers this: after one rejection, a second call makes a new request.",
      },
    ],
  };
}
