//! Scoring against a truth file (same rules as bench.py): CER by Levenshtein, word bag.
//! Pure functions, no dependencies. Quotes are normalised so curly vs straight is not an error.
use std::collections::HashMap;

fn fix_quotes(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{201C}' | '\u{201D}' | '\u{201E}' => '"',
            '\u{2018}' | '\u{2019}' => '\'',
            _ => c,
        })
        .collect()
}

/// Collapse all white space to single spaces, trim, normalise quotes.
pub fn norm(s: &str) -> String {
    fix_quotes(&s.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Levenshtein distance over chars (two rows, O(n*m) time, O(m) memory).
pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Character error rate of `text` against `reference`, both already normalised.
pub fn cer(text: &str, reference: &str) -> f64 {
    levenshtein(text, reference) as f64 / reference.chars().count().max(1) as f64
}

/// Share of reference words found in `text`, order ignored (multiset overlap).
pub fn words_found(text: &str, reference: &str) -> f64 {
    let mut have: HashMap<&str, usize> = HashMap::new();
    for w in text.split_whitespace() {
        *have.entry(w).or_insert(0) += 1;
    }
    let mut total = 0usize;
    let mut hit = 0usize;
    let mut want: HashMap<&str, usize> = HashMap::new();
    for w in reference.split_whitespace() {
        *want.entry(w).or_insert(0) += 1;
        total += 1;
    }
    for (w, n) in want {
        hit += n.min(have.get(w).copied().unwrap_or(0));
    }
    hit as f64 / total.max(1) as f64
}

/// Reference words missing from `text` (multiset), in reference order, at most `max`.
pub fn missed_words(text: &str, reference: &str, max: usize) -> Vec<String> {
    let mut have: HashMap<&str, usize> = HashMap::new();
    for w in text.split_whitespace() {
        *have.entry(w).or_insert(0) += 1;
    }
    let mut out = Vec::new();
    for w in reference.split_whitespace() {
        match have.get_mut(w) {
            Some(n) if *n > 0 => *n -= 1,
            _ => {
                if out.len() < max {
                    out.push(w.to_string());
                }
            }
        }
    }
    out
}

/// Parse `=== PAGE n ...` sections: page number -> lines joined with a space.
pub fn parse_truth(src: &str) -> HashMap<usize, String> {
    let mut out: HashMap<usize, String> = HashMap::new();
    let mut cur: Option<usize> = None;
    for line in src.lines() {
        if let Some(rest) = line.strip_prefix("=== PAGE ") {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            cur = digits.parse().ok();
            if let Some(n) = cur {
                out.insert(n, String::new());
            }
        } else if let Some(n) = cur {
            let e = out.entry(n).or_default();
            e.push(' ');
            e.push_str(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lev_basic() {
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("", "abc"), 3);
        assert_eq!(levenshtein("abc", ""), 3);
        assert_eq!(levenshtein("same", "same"), 0);
    }

    #[test]
    fn words_bag_ignores_order() {
        assert_eq!(words_found("b a", "a b"), 1.0);
        assert_eq!(words_found("a c b x", "a b c d"), 0.75);
        assert_eq!(words_found("", ""), 0.0);
    }

    #[test]
    fn missed_list() {
        assert_eq!(missed_words("a c", "a b c d b", 9), vec!["b", "d", "b"]);
        assert_eq!(missed_words("a c", "a b c d b", 2), vec!["b", "d"]);
    }

    #[test]
    fn quotes_and_space() {
        assert_eq!(norm("  \u{201C}A\u{201D}  b\n c "), "\"A\" b c");
        assert_eq!(cer(&norm("\"A\" b"), &norm("\u{201C}A\u{201D} b")), 0.0);
    }

    #[test]
    fn truth_parse() {
        let t = parse_truth("head line\n=== PAGE 1: x\nfoo\nbar\n=== PAGE 2: y\nbaz\n");
        assert_eq!(norm(&t[&1]), "foo bar");
        assert_eq!(norm(&t[&2]), "baz");
        assert!(!t.contains_key(&0));
    }
}
