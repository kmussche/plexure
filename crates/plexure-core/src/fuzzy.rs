//! Fuzzy matching of paths, as in fzf.

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// A path which matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match<'a> {
    pub path: &'a str,
    /// The characters (not bytes) which matched, in order.
    pub chars: Vec<u32>,
}

/// The paths which match `pattern`, the best first. The pattern is that of fzf:
/// words which all have to match, each as a subsequence, or as written after `\'`,
/// at the start after `^`, at the end before `$`, and not at all after `!`. Case
/// matters only for words which have capitals.
pub fn rank<'a>(pattern: &str, paths: impl IntoIterator<Item = &'a str>) -> Vec<Match<'a>> {
    let pattern = Pattern::parse(pattern, CaseMatching::Smart, Normalization::Smart);
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let mut buffer = Vec::new();
    let mut scored: Vec<(u32, Match)> = paths
        .into_iter()
        .filter_map(|path| {
            let mut chars = Vec::new();
            let haystack = Utf32Str::new(path, &mut buffer);
            let score = pattern.indices(haystack, &mut matcher, &mut chars)?;
            chars.sort_unstable();
            chars.dedup();
            Some((score, Match { path, chars }))
        })
        .collect();
    // Of equally good ones the shortest first.
    scored.sort_by(|(a, x), (b, y)| {
        b.cmp(a)
            .then_with(|| x.path.len().cmp(&y.path.len()))
            .then_with(|| x.path.cmp(y.path))
    });
    scored.into_iter().map(|(_, found)| found).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(pattern: &str) -> Vec<&'static str> {
        let all = [
            "train/model.py",
            "tools/make_old_labels.py",
            "model.py",
            "data/Loader.py",
            "über/plot.py",
        ];
        rank(pattern, all).into_iter().map(|m| m.path).collect()
    }

    #[test]
    fn matches_subsequences_best_first() {
        assert_eq!(
            paths("model"),
            ["model.py", "train/model.py", "tools/make_old_labels.py"]
        );
        assert_eq!(paths("trmod"), ["train/model.py"]);
        assert_eq!(paths("mod train"), ["train/model.py"]);
        assert_eq!(paths("model !tools !train"), ["model.py"]);
        assert_eq!(paths("loader"), ["data/Loader.py"]);
        assert!(paths("LOADER").is_empty());
        assert!(paths("xyz").is_empty());
    }

    #[test]
    fn tells_which_characters_matched() {
        let found = rank("plot uber", ["über/plot.py"]);
        assert_eq!(found[0].chars, [0, 1, 2, 3, 5, 6, 7, 8]);
    }
}
