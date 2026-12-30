//! Independent exact anchors, unlike multi_edit whose ordered edits can build
//! on each other. Preflight owns no locks; publish checks the original under
//! the same writer lock, including on every Windows replacement retry.
use super::*;
use crate::change_ledger::MAX_REVERT_BLOB_BYTES;

/// A resolved destination can be checked for aliases before parsing any
/// revision references. An invalid second item must not make an alias safe.
pub struct PatchTarget(PathBuf);

pub struct PreparedPatch {
    path: PathBuf,
    original: String,
    updated: String,
    revision: String,
    count: usize,
}

impl PatchTarget {
    pub fn resolve(path: &str) -> io::Result<Self> {
        normalize_path(path).map(Self)
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn prepare(
        self,
        ledger: &FileContext,
        revision: &str,
        edits: &[MultiEditOperation],
    ) -> io::Result<PreparedPatch> {
        validate_edit_parameters(edits)?;
        let path = self.0;
        let meta = fs::metadata(&path)?;
        if !meta.is_file() || meta.len() > MAX_REVERT_BLOB_BYTES as u64 {
            return Err(io::Error::other(
                "Patch needs a regular file within the reversible text limit",
            ));
        }
        let original = ledger.patch_source(&path, revision)?;
        if original.len() > MAX_REVERT_BLOB_BYTES {
            return Err(io::Error::other(
                "Patch target exceeds reversible text limit",
            ));
        }
        // Search once in normalized coordinates, then splice *original* bytes.
        // Check even overlapping occurrences ("aa" in "aaa" is ambiguous).
        let (normalized, offsets) = normalized_haystack(&original);
        let mut ranges = Vec::new();
        for (index, edit) in edits.iter().enumerate() {
            let invalid = |code: &str| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("edit {}: {code}", index + 1),
                )
            };
            if edit.replace_all {
                return Err(invalid("use multi_edit for replace_all"));
            }
            if edit.new_string.contains('\0') {
                return Err(invalid("NUL in text replacement"));
            }
            let needle = normalize_newlines(&edit.old_string);
            if needle == normalize_newlines(&edit.new_string) {
                return Err(invalid("unchanged replacement"));
            }
            let needle = needle.strip_prefix('\u{feff}').unwrap_or(&needle);
            let first = needle
                .chars()
                .next()
                .ok_or_else(|| invalid("empty_old_string"))?;
            let pos = normalized
                .find(needle)
                .ok_or_else(|| invalid("old_string_not_found"))?;
            if normalized[pos + first.len_utf8()..].contains(needle) {
                return Err(invalid("ambiguous_match"));
            }
            let mut start = offsets[pos];
            if start > 0
                && original.as_bytes()[start] == b'\n'
                && original.as_bytes()[start - 1] == b'\r'
            {
                start -= 1;
            }
            let end = offsets[pos + needle.len() - 1] + 1;
            ranges.push((start, end, index));
        }
        ranges.sort_unstable();
        let mut updated = String::new();
        let mut cursor = 0;
        for (start, end, index) in ranges {
            if start < cursor {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "overlapping patch anchors; combine overlapping edits",
                ));
            }
            updated.push_str(&original[cursor..start]);
            let replacement = edits[index].new_string.as_str();
            // The original BOM was already copied in the unchanged prefix.
            // A model copying both sides from the first window may include it.
            let replacement = if &original[..start] == "\u{feff}" {
                replacement.strip_prefix('\u{feff}').unwrap_or(replacement)
            } else {
                replacement
            };
            if replacement.contains('\n') {
                updated.push_str(&match_eol(
                    replacement,
                    eol_for_range(&original, start, end),
                ));
            } else {
                // For a field value there are no newlines to infer or convert.
                updated.push_str(replacement);
            }
            cursor = end;
        }
        updated.push_str(&original[cursor..]);
        if updated == original || updated.len() > MAX_REVERT_BLOB_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no net change or patch output exceeds reversible text limit",
            ));
        }
        Ok(PreparedPatch {
            path,
            original,
            updated,
            revision: revision.trim().into(),
            count: edits.len(),
        })
    }
}

impl PreparedPatch {
    pub fn publish(self, context: &FileMutationContext) -> io::Result<MultiEditOutput> {
        let path = &self.path;
        crate::atomic_file::with_path_lock(path, || {
            replace_file_contents_checked_unlocked(path, &self.updated, || {
                if normalize_path(&display_path(path))? != *path {
                    return Err(io::Error::other("Patch destination changed"));
                }
                let current = read_optional_utf8(path)?;
                validate_expected_revision(path, Some(&self.revision), current.as_deref())
            })
        })?;
        edit_receipt(
            self.path,
            self.original,
            self.updated,
            self.count,
            Vec::new(),
            self.count,
            context,
        )
    }
}
