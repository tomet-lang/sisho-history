//! Plain line-by-line diffing based on Longest Common Subsequence (LCS).

/// Classification of one line in a [`LineDiff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineTag {
    /// Line present unchanged in both versions.
    Context,
    /// Line removed from the older version.
    Removed,
    /// Line added in the newer version.
    Added,
}

/// One entry in a line-by-line diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    /// Whether this line was kept, removed, or added.
    pub tag: LineTag,
    /// Line text without its trailing newline.
    pub text: String,
    /// 1-based line number in the older version, when applicable.
    pub old_line: Option<usize>,
    /// 1-based line number in the newer version, when applicable.
    pub new_line: Option<usize>,
}

/// Plain line-by-line difference between two text versions of a note.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineDiff {
    /// Ordered sequence of context, removed, and added lines.
    pub lines: Vec<DiffLine>,
    /// Optional reason why structural diffing fell back to line diffing.
    pub fallback_reason: Option<String>,
}

impl LineDiff {
    /// Computes a line-by-line diff between `old` and `new`.
    ///
    /// Trims common leading and trailing lines before running LCS so typical
    /// localized edits remain fast even on large notes.
    pub fn compute(old: &str, new: &str) -> Self {
        let old_lines: Vec<&str> = old.lines().collect();
        let new_lines: Vec<&str> = new.lines().collect();

        let prefix_len = old_lines
            .iter()
            .zip(new_lines.iter())
            .take_while(|(a, b)| a == b)
            .count();

        let old_rem = &old_lines[prefix_len..];
        let new_rem = &new_lines[prefix_len..];

        let suffix_len = old_rem
            .iter()
            .rev()
            .zip(new_rem.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();

        let old_mid = &old_rem[..old_rem.len() - suffix_len];
        let new_mid = &new_rem[..new_rem.len() - suffix_len];

        let mut lines = Vec::with_capacity(old_lines.len().max(new_lines.len()));

        for (idx, text) in old_lines[..prefix_len].iter().enumerate() {
            let line_no = idx + 1;
            lines.push(DiffLine {
                tag: LineTag::Context,
                text: (*text).to_owned(),
                old_line: Some(line_no),
                new_line: Some(line_no),
            });
        }

        append_lcs_middle(old_mid, new_mid, prefix_len + 1, prefix_len + 1, &mut lines);

        let old_suffix_start = old_lines.len() - suffix_len;
        let new_suffix_start = new_lines.len() - suffix_len;
        for idx in 0..suffix_len {
            lines.push(DiffLine {
                tag: LineTag::Context,
                text: old_lines[old_suffix_start + idx].to_owned(),
                old_line: Some(old_suffix_start + idx + 1),
                new_line: Some(new_suffix_start + idx + 1),
            });
        }

        Self {
            lines,
            fallback_reason: None,
        }
    }

    /// Attaches a human-readable fallback reason to this line diff.
    pub fn with_fallback_reason(mut self, reason: impl Into<String>) -> Self {
        self.fallback_reason = Some(reason.into());
        self
    }

    /// Number of added lines.
    pub fn added_count(&self) -> usize {
        self.lines
            .iter()
            .filter(|line| line.tag == LineTag::Added)
            .count()
    }

    /// Number of removed lines.
    pub fn removed_count(&self) -> usize {
        self.lines
            .iter()
            .filter(|line| line.tag == LineTag::Removed)
            .count()
    }

    /// Returns `true` when there are no added or removed lines.
    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|line| line.tag == LineTag::Context)
    }

    /// Returns only the changed lines (`Removed` / `Added`) with up to `context`
    /// surrounding unchanged lines grouped into contiguous hunks.
    pub fn hunks(&self, context: usize) -> Vec<&[DiffLine]> {
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for (idx, line) in self.lines.iter().enumerate() {
            if line.tag == LineTag::Context {
                continue;
            }
            let start = idx.saturating_sub(context);
            let end = (idx + context + 1).min(self.lines.len());
            if let Some(last) = ranges.last_mut()
                && start <= last.1
            {
                last.1 = last.1.max(end);
            } else {
                ranges.push((start, end));
            }
        }
        ranges
            .into_iter()
            .map(|(start, end)| &self.lines[start..end])
            .collect()
    }
}

fn append_lcs_middle(
    old: &[&str],
    new: &[&str],
    old_start_no: usize,
    new_start_no: usize,
    out: &mut Vec<DiffLine>,
) {
    let m = old.len();
    let n = new.len();

    if m == 0 && n == 0 {
        return;
    }

    // Guard against quadratic memory blowup on massive unstructured files.
    if m.saturating_mul(n) > 4_000_000 {
        for (i, line) in old.iter().enumerate() {
            out.push(DiffLine {
                tag: LineTag::Removed,
                text: (*line).to_owned(),
                old_line: Some(old_start_no + i),
                new_line: None,
            });
        }
        for (j, line) in new.iter().enumerate() {
            out.push(DiffLine {
                tag: LineTag::Added,
                text: (*line).to_owned(),
                old_line: None,
                new_line: Some(new_start_no + j),
            });
        }
        return;
    }

    let stride = n + 1;
    let mut dp = vec![0usize; (m + 1) * stride];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * stride + j] = if old[i] == new[j] {
                dp[(i + 1) * stride + (j + 1)] + 1
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
            };
        }
    }

    let mut i = 0;
    let mut j = 0;
    while i < m && j < n {
        if old[i] == new[j] {
            out.push(DiffLine {
                tag: LineTag::Context,
                text: old[i].to_owned(),
                old_line: Some(old_start_no + i),
                new_line: Some(new_start_no + j),
            });
            i += 1;
            j += 1;
        } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
            out.push(DiffLine {
                tag: LineTag::Removed,
                text: old[i].to_owned(),
                old_line: Some(old_start_no + i),
                new_line: None,
            });
            i += 1;
        } else {
            out.push(DiffLine {
                tag: LineTag::Added,
                text: new[j].to_owned(),
                old_line: None,
                new_line: Some(new_start_no + j),
            });
            j += 1;
        }
    }

    while i < m {
        out.push(DiffLine {
            tag: LineTag::Removed,
            text: old[i].to_owned(),
            old_line: Some(old_start_no + i),
            new_line: None,
        });
        i += 1;
    }

    while j < n {
        out.push(DiffLine {
            tag: LineTag::Added,
            text: new[j].to_owned(),
            old_line: None,
            new_line: Some(new_start_no + j),
        });
        j += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_texts_produce_empty_diff() {
        let diff = LineDiff::compute("a\nb\nc\n", "a\nb\nc\n");
        assert!(diff.is_empty());
        assert_eq!(diff.added_count(), 0);
        assert_eq!(diff.removed_count(), 0);
        assert!(diff.hunks(1).is_empty());
    }

    #[test]
    fn computes_minimal_add_remove_and_context_hunks() {
        let old = "one\ntwo\nthree\nfour\n";
        let new = "one\ntwo\nTHREE\nfour\nfive\n";
        let diff = LineDiff::compute(old, new);
        assert!(!diff.is_empty());
        assert_eq!(diff.removed_count(), 1);
        assert_eq!(diff.added_count(), 2);
        assert_eq!(
            diff.lines
                .iter()
                .map(|l| (l.tag, l.text.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (LineTag::Context, "one"),
                (LineTag::Context, "two"),
                (LineTag::Removed, "three"),
                (LineTag::Added, "THREE"),
                (LineTag::Context, "four"),
                (LineTag::Added, "five"),
            ]
        );
        let hunks = diff.hunks(1);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].len(), 5);
    }
}
