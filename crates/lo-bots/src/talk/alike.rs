//! How alike two texts are, as Python's `difflib` counts it.

use std::collections::HashMap;

/// The longest common run: where it starts in both, its length; the first one of the longest.
fn longest(a: &[char], b: &[char]) -> (usize, usize, usize) {
    let mut best = (0, 0, 0);
    let mut ends: HashMap<usize, usize> = HashMap::new();
    for (i, x) in a.iter().enumerate() {
        let mut now = HashMap::new();
        for (j, _) in b.iter().enumerate().filter(|(_, y)| *y == x) {
            let before = j.checked_sub(1).and_then(|j| ends.get(&j));
            let k = before.map_or(1, |k| k + 1);
            now.insert(j, k);
            if k > best.2 {
                best = (i + 1 - k, j + 1 - k, k);
            }
        }
        ends = now;
    }
    best
}

fn matched(a: &[char], b: &[char]) -> usize {
    let (i, j, k) = longest(a, b);
    if k == 0 {
        return 0;
    }
    k + matched(&a[..i], &b[..j]) + matched(&a[i + k..], &b[j + k..])
}

/// `SequenceMatcher(None, a, b).ratio()`, for texts shorter than 200 letters.
pub fn ratio(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    match a.len() + b.len() {
        0 => 1.0,
        n => 2.0 * matched(&a, &b) as f64 / n as f64,
    }
}

/// `get_close_matches(word, all, n=1, cutoff)`.
pub fn closest<'a>(word: &str, all: impl Iterator<Item = &'a str>, cutoff: f64) -> Option<&'a str> {
    // difflib compares the candidate with the word, in this order.
    let near = all.map(|x| (ratio(x, word), x)).filter(|x| x.0 >= cutoff);
    let best = near.max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    best.map(|x| x.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_python() {
        // The values of Python's difflib.
        assert_eq!(ratio("", ""), 1.0);
        assert_eq!(ratio("abcd", "bcde"), 0.75);
        let r = ratio("lf 2 5te kas", "2 5 te kasan");
        assert!((r - 0.75).abs() < 1e-9, "{r}");
        let all = ["kristallon", "kristallin", "boss kristallon"];
        assert_eq!(
            closest("kristalon", all.into_iter(), 0.82),
            Some("kristallon")
        );
        assert_eq!(closest("goliath", all.into_iter(), 0.82), None);
    }
}
