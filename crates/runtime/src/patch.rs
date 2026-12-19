//! Line-level patch construction shared by file edits (`file_ops`) and the
//! change ledger (`change_ledger`).
//!
//! Both must describe the same edit the same way: what an edit tool reports to
//! the model, what the ledger audits, and what a rollback replays are all
//! derived here. Each caller keeps its own size bounds and omission wording
//! through [`PatchBounds`].

use crate::file_ops::StructuredPatchHunk;

/// How large a single structured patch may grow before it is elided.
pub(crate) struct PatchBounds {
    /// Changed lines kept per hunk; beyond this the middle of each side is
    /// replaced by one omission line.
    pub max_lines: usize,
    /// Characters kept per changed line before it is compacted.
    pub max_line_chars: usize,
    /// Renders the omission line from the number of changed lines dropped.
    pub omitted_note: fn(usize) -> String,
}

/// One hunk spanning everything between the common prefix and common suffix
/// of `original` and `updated`, or no hunks when they are equal.
pub(crate) fn make_patch(
    original: &str,
    updated: &str,
    bounds: &PatchBounds,
) -> Vec<StructuredPatchHunk> {
    if original == updated {
        return Vec::new();
    }

    let original_lines = original.lines().collect::<Vec<_>>();
    let updated_lines = updated.lines().collect::<Vec<_>>();
    let mut start = 0usize;
    while start < original_lines.len()
        && start < updated_lines.len()
        && original_lines[start] == updated_lines[start]
    {
        start += 1;
    }

    let mut old_end = original_lines.len();
    let mut new_end = updated_lines.len();
    while old_end > start
        && new_end > start
        && original_lines[old_end - 1] == updated_lines[new_end - 1]
    {
        old_end -= 1;
        new_end -= 1;
    }

    let lines = bounded_patch_lines(
        &original_lines[start..old_end],
        &updated_lines[start..new_end],
        bounds,
    );

    vec![StructuredPatchHunk {
        old_start: start + 1,
        old_lines: old_end.saturating_sub(start),
        new_start: start + 1,
        new_lines: new_end.saturating_sub(start),
        lines,
    }]
}

/// `make_patch` rendered as a unified diff with `file_path` in both headers;
/// empty when nothing changed.
pub(crate) fn make_unified_diff(
    file_path: &str,
    original: &str,
    updated: &str,
    bounds: &PatchBounds,
) -> String {
    let hunks = make_patch(original, updated, bounds);
    if hunks.is_empty() {
        return String::new();
    }

    let mut diff = format!("--- {file_path}\n+++ {file_path}");
    for hunk in hunks {
        diff.push('\n');
        diff.push_str(&format!(
            "@@ -{} +{} @@",
            unified_range(hunk.old_start, hunk.old_lines),
            unified_range(hunk.new_start, hunk.new_lines),
        ));
        for line in hunk.lines {
            diff.push('\n');
            diff.push_str(&line);
        }
    }
    diff
}

fn unified_range(start: usize, lines: usize) -> String {
    if lines == 1 {
        start.to_string()
    } else {
        format!("{start},{lines}")
    }
}

fn bounded_patch_lines(removed: &[&str], added: &[&str], bounds: &PatchBounds) -> Vec<String> {
    let total = removed.len().saturating_add(added.len());
    if total <= bounds.max_lines {
        return removed
            .iter()
            .map(|line| compact_patch_line('-', line, bounds.max_line_chars))
            .chain(
                added
                    .iter()
                    .map(|line| compact_patch_line('+', line, bounds.max_line_chars)),
            )
            .collect();
    }

    let head = bounds.max_lines / 4;
    let tail = bounds.max_lines / 4;
    let captured_removed = removed.len().min(head + tail);
    let captured_added = added.len().min(head + tail);
    let omitted = total.saturating_sub(captured_removed + captured_added);
    let mut lines = Vec::with_capacity(captured_removed + captured_added + 1);
    extend_bounded_patch_side(&mut lines, '-', removed, head, tail, bounds.max_line_chars);
    lines.push((bounds.omitted_note)(omitted));
    extend_bounded_patch_side(&mut lines, '+', added, head, tail, bounds.max_line_chars);
    lines
}

fn extend_bounded_patch_side(
    output: &mut Vec<String>,
    prefix: char,
    lines: &[&str],
    head: usize,
    tail: usize,
    max_line_chars: usize,
) {
    if lines.len() <= head + tail {
        output.extend(
            lines
                .iter()
                .map(|line| compact_patch_line(prefix, line, max_line_chars)),
        );
        return;
    }
    output.extend(
        lines
            .iter()
            .take(head)
            .map(|line| compact_patch_line(prefix, line, max_line_chars)),
    );
    output.extend(
        lines[lines.len() - tail..]
            .iter()
            .map(|line| compact_patch_line(prefix, line, max_line_chars)),
    );
}

fn compact_patch_line(prefix: char, line: &str, max_line_chars: usize) -> String {
    let total = line.chars().count();
    if total <= max_line_chars {
        return format!("{prefix}{line}");
    }
    let preview = line.chars().take(max_line_chars).collect::<String>();
    format!("{prefix}{preview}… [line compacted from {total} chars]")
}
