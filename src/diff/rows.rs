use std::{collections::BTreeMap, sync::Arc};

use shelldon::model::{Anchor, ConversationId, DiffFile, RowState, Snapshot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    File {
        file: usize,
        excerpt: usize,
    },
    Block {
        range: Anchor,
        excerpt: usize,
    },
    Code {
        line: Anchor,
        excerpt: usize,
    },
    Fold {
        range: Anchor,
        excerpt: usize,
        open: bool,
    },
    Thread {
        index: usize,
        range: Anchor,
        excerpt: usize,
    },
    Inline {
        range: Anchor,
        excerpt: usize,
    },
    Space {
        file: usize,
        excerpt: usize,
    },
}

impl Row {
    pub(super) fn file(self) -> usize {
        match self {
            Self::File { file, .. } | Self::Space { file, .. } => file,
            Self::Code { line, .. } => line.file,
            Self::Block { range, .. }
            | Self::Fold { range, .. }
            | Self::Thread { range, .. }
            | Self::Inline { range, .. } => range.file,
        }
    }

    pub(super) fn excerpt(self) -> usize {
        match self {
            Self::File { excerpt, .. }
            | Self::Block { excerpt, .. }
            | Self::Code { excerpt, .. }
            | Self::Fold { excerpt, .. }
            | Self::Thread { excerpt, .. }
            | Self::Inline { excerpt, .. }
            | Self::Space { excerpt, .. } => excerpt,
        }
    }

    pub(super) fn source(self) -> Option<Anchor> {
        match self {
            Self::Code { line, .. } => Some(line),
            Self::Block { range, .. }
            | Self::Fold { range, .. }
            | Self::Thread { range, .. }
            | Self::Inline { range, .. } => Some(range),
            _ => None,
        }
    }

    pub(super) fn contains_line(self, line: Anchor) -> bool {
        let range = match self {
            Self::Code { line, .. } => line,
            Self::Fold {
                range, open: false, ..
            } => range,
            _ => return false,
        };
        contains(range, line)
    }
}

pub(super) fn contains(range: Anchor, inner: Anchor) -> bool {
    range.file == inner.file
        && range.hunk == inner.hunk
        && range.start <= inner.start
        && inner.end <= range.end
}

pub(super) fn between(a: Anchor, b: Anchor) -> Option<Anchor> {
    if a.file != b.file || a.hunk != b.hunk {
        return None;
    }
    Some(Anchor {
        start: a.start.min(b.start),
        end: a.end.max(b.end),
        ..a
    })
}

pub(super) fn point_at(range: Anchor, row: usize) -> Anchor {
    Anchor {
        start: row,
        end: row,
        ..range
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct InlinePlacement {
    pub(super) range: Anchor,
    pub(super) excerpt: usize,
    /// A draft has no saved conversation id, even at an existing anchor.
    pub(super) thread: Option<ConversationId>,
}

pub(super) fn flatten(
    source: &Snapshot,
    excerpts: Option<&[Anchor]>,
    inline: Option<InlinePlacement>,
    threads: &[(ConversationId, Anchor)],
    state: impl Fn(Anchor) -> RowState,
) -> Vec<Row> {
    // Index notes by block, ordered by their final line, so even large diffs
    // never scan every conversation for every code row.
    let mut by_block = BTreeMap::<_, Vec<_>>::new();
    for &(index, range) in threads {
        by_block
            .entry((range.file, range.hunk))
            .or_default()
            .push((index, range));
    }
    for notes in by_block.values_mut() {
        notes.sort_by_key(|&(index, range)| (range.end, index));
    }

    let mut rows = Vec::new();
    let block = |rows: &mut Vec<Row>, range: Anchor, excerpt| {
        rows.push(Row::Block { range, excerpt });
        let notes = by_block
            .get(&(range.file, range.hunk))
            .map_or(&[][..], Vec::as_slice);
        let mut note = notes.partition_point(|&(_, note)| note.end < range.start);
        let inline =
            inline.filter(|inline| inline.excerpt == excerpt && contains(range, inline.range));
        let mut ix = range.start;
        let mut shown_run_end = None;
        while ix <= range.end {
            let line = point_at(range, ix);
            let row_state = state(line);
            let end = if row_state == RowState::Folded {
                let end = run_end(range, ix, row_state, &state);
                rows.push(Row::Fold {
                    range: Anchor {
                        start: ix,
                        end,
                        ..range
                    },
                    excerpt,
                    open: false,
                });
                end
            } else {
                if row_state == RowState::Revealed && shown_run_end.is_none_or(|end| ix > end) {
                    let end = run_end(range, ix, row_state, &state);
                    shown_run_end = Some(end);
                    rows.push(Row::Fold {
                        range: Anchor {
                            start: ix,
                            end,
                            ..range
                        },
                        excerpt,
                        open: true,
                    });
                }
                rows.push(Row::Code { line, excerpt });
                ix
            };
            if let Some(inline) = inline.filter(|inline| (ix..=end).contains(&inline.range.end)) {
                rows.push(Row::Inline {
                    range: inline.range,
                    excerpt,
                });
            }
            while let Some(&(index, thread)) =
                notes.get(note).filter(|(_, thread)| thread.end <= end)
            {
                if contains(range, thread) && inline.and_then(|inline| inline.thread) != Some(index)
                {
                    rows.push(Row::Thread {
                        index,
                        range: thread,
                        excerpt,
                    });
                }
                note += 1;
            }
            ix = end + 1;
        }
        rows.push(Row::Space {
            file: range.file,
            excerpt,
        });
    };

    if let Some(excerpts) = excerpts {
        for (ix, &range) in excerpts.iter().enumerate() {
            // Keep each occurrence unique when semantic groups reuse a hunk.
            let excerpt = ix + 1;
            if source.resolve(range).is_some() {
                rows.push(Row::File {
                    file: range.file,
                    excerpt,
                });
                block(&mut rows, range, excerpt);
            }
        }
    } else {
        for (file, diff) in source.files.iter().enumerate() {
            rows.push(Row::File { file, excerpt: 0 });
            for range in (0..diff.hunks.len()).filter_map(|hunk| source.hunk_anchor(file, hunk)) {
                block(&mut rows, range, 0);
            }
        }
    }
    rows
}

fn run_end(
    range: Anchor,
    start: usize,
    value: RowState,
    state: &impl Fn(Anchor) -> RowState,
) -> usize {
    (start + 1..=range.end)
        .take_while(|&row| state(point_at(range, row)) == value)
        .last()
        .unwrap_or(start)
}

#[derive(Default)]
pub(super) struct Folder {
    // The second component allows a deleted file and a new directory of the
    // same name to coexist in the diff.
    pub(super) entries: BTreeMap<(String, bool), Entry>,
}

pub(super) enum Entry {
    Directory { path: String, folder: Folder },
    File(usize),
}

impl Folder {
    pub(super) fn from_files(files: &[DiffFile]) -> Self {
        let mut root = Self::default();
        for (ix, file) in files.iter().enumerate() {
            let mut parts = file.path.split('/').peekable();
            let mut folder = &mut root;
            let mut path = String::new();
            while let Some(name) = parts.next() {
                if parts.peek().is_none() {
                    folder.entries.insert((name.into(), true), Entry::File(ix));
                    break;
                }
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(name);
                let entry = folder
                    .entries
                    .entry((name.into(), false))
                    .or_insert_with(|| Entry::Directory {
                        path: path.clone(),
                        folder: Self::default(),
                    });
                let Entry::Directory { folder: nested, .. } = entry else {
                    unreachable!()
                };
                folder = nested;
            }
        }
        root
    }
}

pub(super) struct Source {
    pub(super) snapshot: Arc<Snapshot>,
    pub(super) tree: Folder,
    pub(super) counts: Vec<(usize, usize)>,
    pub(super) widest: Vec<Anchor>,
}

impl Source {
    pub(super) fn new(snapshot: Arc<Snapshot>) -> Self {
        let mut candidates = Vec::new();
        let counts = snapshot
            .files
            .iter()
            .enumerate()
            .map(|(file, diff)| {
                let (mut added, mut removed) = (0, 0);
                for (hunk, block) in diff.hunks.iter().enumerate() {
                    for (row, line) in block.lines.iter().enumerate() {
                        added += usize::from(line.old.is_none() && line.new.is_some());
                        removed += usize::from(line.old.is_some() && line.new.is_none());
                        // Byte count is a cheap conservative ordering for wide
                        // glyphs and avoids shaping every row just for overflow.
                        let width = line.text.len()
                            + 3 * line.text.bytes().filter(|&byte| byte == b'\t').count();
                        let pos = candidates.partition_point(|&(length, _)| length >= width);
                        if pos < 8 {
                            candidates.insert(
                                pos,
                                (
                                    width,
                                    Anchor {
                                        file,
                                        hunk,
                                        start: row,
                                        end: row,
                                    },
                                ),
                            );
                            candidates.truncate(8);
                        }
                    }
                }
                (added, removed)
            })
            .collect();
        let tree = Folder::from_files(&snapshot.files);
        Self {
            snapshot,
            tree,
            counts,
            widest: candidates.into_iter().map(|(_, a)| a).collect(),
        }
    }
}

/// Resolve the reading position after new source arrives without reusing an
/// old file index. Prefer matching old and new line identities within the file.
pub(super) fn relocate(
    previous: &Snapshot,
    next: &Snapshot,
    row: Row,
) -> Option<(usize, Option<Anchor>)> {
    let old_file = previous.files.get(row.file())?;
    let file = next.files.iter().position(|file| {
        file.path == old_file.path || file.old_path.as_deref() == Some(&old_file.path)
    })?;
    let point = row.source().and_then(|anchor| {
        let old_line = old_file.hunks.get(anchor.hunk)?.lines.get(anchor.start)?;
        let mut candidate = None;
        for (hunk, block) in next.files[file].hunks.iter().enumerate() {
            for (row, line) in block.lines.iter().enumerate() {
                let a = Anchor {
                    file,
                    hunk,
                    start: row,
                    end: row,
                };
                if (line.old, line.new) == (old_line.old, old_line.new) {
                    return Some(a);
                }
                if old_line.new.is_some() && line.new == old_line.new && line.text == old_line.text
                {
                    candidate = Some(a);
                }
            }
        }
        candidate
    });
    Some((file, point))
}
