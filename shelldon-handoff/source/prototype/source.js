// Fictional source-loading state, deliberately separate from agent generation.
export const createSourceState = () => ({
  status: "idle",
  version: 1,
  revision: "a91c7e2",
  commitCount: 3,
  pendingCommits: 0,
});
export const resultsOutdated = (s, feature) =>
  s.generation[feature] === "ready" &&
  (s.generation[`${feature}Revision`] ?? 1) !== s.source.version;

export function completeSourceLoad(source, understood) {
  const changed = source.pendingCommits > 0;
  if (changed) {
    source.commitCount += source.pendingCommits;
    source.version++;
    source.revision =
      source.version === 2 ? "b72e0d4" : `demo-${source.version}`;
    source.pendingCommits = 0;
    // A self-report on an earlier change is not automatically valid for new changes.
    for (const file of Object.keys(understood)) delete understood[file];
  }
  source.status = "ready";
  return changed;
}
