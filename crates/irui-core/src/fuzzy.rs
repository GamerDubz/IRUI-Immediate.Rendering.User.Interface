//! Fuzzy matching for command palettes, pickers and filter boxes.
//!
//! [`fuzzy_match`] finds the best way to match a query as a subsequence of a
//! candidate and scores it: consecutive letters, letters at word starts
//! (after a space, `_`, `-`, `/`, `.`, `:` or a camelCase hump) and an early
//! first match score higher; gaps cost a little. Matching is smart-case:
//! case-insensitive unless the query has an upper-case letter.
//!
//! ```
//! use irui_core::fuzzy::{fuzzy_filter, fuzzy_match};
//!
//! let m = fuzzy_match("ofi", "Open File").unwrap();
//! assert_eq!(m.indices, [0, 5, 6]);
//! let items = ["Close Window", "Open File", "Open Folder", "Find in Files"];
//! let hits = fuzzy_filter("opf", &items);
//! assert_eq!(items[hits[0].0], "Open File");
//! ```
//!
//! The scorer is O(query × candidate) per item with no allocation beyond
//! two score rows and the backtrack table, fast enough to filter thousands
//! of commands on every keystroke.

use alloc::vec;
use alloc::vec::Vec;

/// One successful match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzyMatch {
    /// Higher is better. Only comparable between matches of the same query.
    pub score: i32,
    /// Char (not byte) indices of the matched candidate characters, ascending.
    /// Use them to highlight the match.
    pub indices: Vec<usize>,
}

const MATCH: i32 = 16;
const CONSECUTIVE: i32 = 12;
const WORD_START: i32 = 10;
const CAMEL: i32 = 8;
const GAP_OPEN: i32 = 3;
const GAP_EXTEND: i32 = 1;
const LEADING_MAX: i32 = 12;
const NEG: i32 = i32::MIN / 4;

fn is_sep(c: char) -> bool {
    matches!(
        c,
        ' ' | '_' | '-' | '/' | '\\' | '.' | ':' | ',' | '(' | '['
    )
}

fn bonus(cand: &[char], j: usize) -> i32 {
    if j == 0 {
        return WORD_START;
    }
    let (p, c) = (cand[j - 1], cand[j]);
    if is_sep(p) && !is_sep(c) {
        WORD_START
    } else if (p.is_lowercase() && c.is_uppercase()) || (!p.is_numeric() && c.is_numeric()) {
        CAMEL
    } else {
        0
    }
}

fn fold(c: char) -> char {
    // Single-char lowercase covers the scripts a palette usually shows;
    // multi-char expansions (ß -> ss) are left alone.
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// Score `query` against `candidate`. `None` when the query is not a
/// subsequence of the candidate. An empty query matches everything with
/// score 0.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<FuzzyMatch> {
    let ignore_case = !query.chars().any(char::is_uppercase);
    let norm = |c: char| if ignore_case { fold(c) } else { c };
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(norm)
        .collect();
    if q.is_empty() {
        return Some(FuzzyMatch {
            score: 0,
            indices: Vec::new(),
        });
    }
    let raw: Vec<char> = candidate.chars().collect();
    let c: Vec<char> = raw.iter().map(|&ch| norm(ch)).collect();
    let (n, m) = (q.len(), c.len());
    if n > m {
        return None;
    }
    // Quick reject: subsequence check.
    {
        let mut it = c.iter();
        if !q.iter().all(|qc| it.any(|cc| cc == qc)) {
            return None;
        }
    }
    // dp[i][j]: best score with q[i] matched at c[j]; back[i][j]: j of q[i-1].
    let mut prev = vec![NEG; m];
    let mut cur = vec![NEG; m];
    let mut back = vec![u32::MAX; n * m];
    for i in 0..n {
        // Best `prev[k] + k` over k <= j-2 (gapped predecessor), with argmax.
        let mut run = (NEG, usize::MAX);
        for j in 0..m {
            cur[j] = NEG;
            if j >= 2 && i > 0 && prev[j - 2] > NEG {
                let v = prev[j - 2] + (j - 2) as i32;
                if v > run.0 {
                    run = (v, j - 2);
                }
            }
            if c[j] != q[i] || j < i {
                continue;
            }
            let b = bonus(&raw, j);
            if i == 0 {
                cur[j] = MATCH + b * 2 - (j as i32 * GAP_EXTEND).min(LEADING_MAX);
                continue;
            }
            let mut best = NEG;
            let mut from = usize::MAX;
            if j >= 1 && prev[j - 1] > NEG {
                best = prev[j - 1] + MATCH + b.max(CONSECUTIVE);
                from = j - 1;
            }
            if run.0 > NEG {
                // prev[k] - GAP_OPEN - (j-k-1)*GAP_EXTEND == run - j + 1 - GAP_OPEN
                let v = run.0 - j as i32 + 1 - GAP_OPEN + MATCH + b;
                if v > best {
                    best = v;
                    from = run.1;
                }
            }
            cur[j] = best;
            back[i * m + j] = from as u32;
        }
        core::mem::swap(&mut prev, &mut cur);
    }
    let (mut j, score) = prev.iter().enumerate().filter(|(_, &s)| s > NEG).fold(
        (usize::MAX, NEG),
        |acc, (j, &s)| if s > acc.1 { (j, s) } else { acc },
    );
    if j == usize::MAX {
        return None;
    }
    let mut indices = vec![0; n];
    for i in (0..n).rev() {
        indices[i] = j;
        if i > 0 {
            j = back[i * m + j] as usize;
        }
    }
    Some(FuzzyMatch { score, indices })
}

/// Match `query` against every item and return `(item index, match)` for
/// the hits, best first. Ties go to the shorter candidate, then to the
/// earlier item, so the order is stable.
pub fn fuzzy_filter<S: AsRef<str>>(query: &str, items: &[S]) -> Vec<(usize, FuzzyMatch)> {
    let mut hits: Vec<(usize, FuzzyMatch)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, s)| fuzzy_match(query, s.as_ref()).map(|m| (i, m)))
        .collect();
    hits.sort_by(|a, b| {
        b.1.score
            .cmp(&a.1.score)
            .then_with(|| items[a.0].as_ref().len().cmp(&items[b.0].as_ref().len()))
            .then_with(|| a.0.cmp(&b.0))
    });
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_subsequence_and_accepts_empty() {
        assert_eq!(fuzzy_match("xyz", "Open File"), None);
        assert_eq!(fuzzy_match("toolong", "short"), None);
        assert_eq!(fuzzy_match("", "anything").unwrap().score, 0);
        assert_eq!(fuzzy_match("  ", "").unwrap().indices, Vec::<usize>::new());
    }

    #[test]
    fn prefers_word_starts_over_first_occurrence() {
        // Greedy matching would take the 'f' in "of"; the scorer picks "File".
        let m = fuzzy_match("ofi", "Open of File").unwrap();
        assert_eq!(m.indices, [0, 8, 9]);
        let m = fuzzy_match("gs", "getString").unwrap();
        assert_eq!(m.indices, [0, 3]);
    }

    #[test]
    fn consecutive_and_prefix_score_higher() {
        let a = fuzzy_match("save", "Save As").unwrap().score;
        let b = fuzzy_match("save", "Show all views everywhere")
            .unwrap()
            .score;
        assert!(a > b, "{a} <= {b}");
        let early = fuzzy_match("x", "x______").unwrap().score;
        let late = fuzzy_match("x", "______x").unwrap().score;
        assert!(early > late);
    }

    #[test]
    fn smart_case() {
        assert!(fuzzy_match("of", "Open File").is_some());
        assert!(fuzzy_match("OF", "Open File").is_some());
        assert!(fuzzy_match("Of", "open file").is_none());
        assert!(fuzzy_match("ÄB", "äb").is_none());
        assert!(fuzzy_match("äb", "ÄB").is_some());
    }

    #[test]
    fn indices_are_chars_not_bytes() {
        let m = fuzzy_match("éf", "café file").unwrap();
        assert_eq!(m.indices, [3, 5]);
    }

    #[test]
    fn filter_orders_best_first_stably() {
        let items = [
            "Toggle Sidebar",
            "Open File",
            "Open Folder",
            "Find in Files",
            "Format File",
        ];
        let hits = fuzzy_filter("of", &items);
        let names: Vec<&str> = hits.iter().map(|(i, _)| items[*i]).collect();
        assert_eq!(names[0], "Open File");
        assert!(!names.contains(&"Toggle Sidebar"));
        let all = fuzzy_filter("", &items);
        assert_eq!(all.len(), items.len());
        assert_eq!(all[0].0, 1, "empty query keeps shortest first");
    }
}
