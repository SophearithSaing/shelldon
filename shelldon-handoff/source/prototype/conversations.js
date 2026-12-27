import { files } from "./data.js";

export const draftKey = (s, index) => `conversation-${s.id}-${index}`;

export function conversationRange(conversation) {
  if (
    Number.isInteger(conversation.start) &&
    Number.isInteger(conversation.end)
  )
    return { start: conversation.start, end: conversation.end };
  const side = conversation.anchor.includes("old L") ? 1 : 2;
  const match = conversation.anchor.match(/L(\d+)(?:–(\d+))?/);
  const first = Number(match?.[1] ?? conversation.line);
  const last = Number(match?.[2] ?? first);
  const start = files[conversation.file].lines.findIndex(
    (line) => line[side] === first,
  );
  const end = files[conversation.file].lines.findIndex(
    (line) => line[side] === last,
  );
  return { start: Math.max(0, start), end: Math.max(start, end, 0) };
}

// An inline view points to a single canonical conversation, never a copied transcript.
export function ensureInlineConversation(s) {
  const inline = s.inline;
  if (Number.isInteger(inline.conversationIndex))
    return s.conversations[s.id][inline.conversationIndex];
  const conversation = {
    anchor: inline.anchor,
    file: inline.file,
    line: inline.line,
    start: inline.start,
    end: inline.end,
    sourceVersion: inline.sourceVersion ?? s.source.version,
    messages: [],
  };
  inline.conversationIndex = s.conversations[s.id].push(conversation) - 1;
  inline.sent = true;
  return conversation;
}

export function inlineView(s, index) {
  const conversation = s.conversations[s.id][index];
  return {
    file: conversation.file,
    line: conversation.line,
    anchor: conversation.anchor,
    sourceVersion: conversation.sourceVersion ?? 1,
    ...conversationRange(conversation),
    sent: true,
    conversationIndex: index,
  };
}
