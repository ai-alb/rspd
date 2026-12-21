//! Which old letter each new letter takes its colour from (v9.57). Pure.

/// Longest side of the table of the changed middle part.
const MAX: usize = 3000;

/// `old` = the letters of the box with a tag each (no white space), `new` = the retyped words. One tag per letter of
/// `new` that is not white space: a kept letter keeps its tag, a new one takes the tag before it (at the start: after it).
pub fn spread(old: &[(char, usize)], new: &str) -> Vec<usize> {
    let new: Vec<char> = new.chars().filter(|c| !c.is_whitespace()).collect();
    let mut hit: Vec<Option<usize>> = vec![None; new.len()];
    let head = old.iter().zip(&new).take_while(|(a, b)| a.0 == **b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a.0 == **b).count();
    for i in 0..head {
        hit[i] = Some(old[i].1);
    }
    for i in 0..tail {
        hit[new.len() - 1 - i] = Some(old[old.len() - 1 - i].1);
    }
    let (a, b) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    if !a.is_empty() && !b.is_empty() && a.len() <= MAX && b.len() <= MAX {
        // longest common subsequence of the middle
        let w = b.len() + 1;
        let mut t = vec![0u16; (a.len() + 1) * w];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                t[i * w + j] = if a[i].0 == b[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            if a[i].0 == b[j] {
                hit[head + j] = Some(a[i].1);
                (i, j) = (i + 1, j + 1);
            } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    let mut last = hit.iter().flatten().next().copied().or_else(|| old.first().map(|o| o.1)).unwrap_or(0);
    hit.into_iter().map(|h| {
        last = h.unwrap_or(last);
        last
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::spread;

    fn old(words: &[&str]) -> Vec<(char, usize)> {
        words.iter().enumerate().flat_map(|(k, w)| w.chars().filter(|c| !c.is_whitespace()).map(move |c| (c, k))).collect()
    }

    #[test]
    fn kept_words_keep_their_colour() {
        assert_eq!(spread(&old(&["red ", "blue"]), "red blue"), vec![0, 0, 0, 1, 1, 1, 1]);
        // a word put in between takes the colour before it, the rest keeps its own
        assert_eq!(spread(&old(&["ab", "cd"]), "ab xx cd"), vec![0, 0, 0, 0, 1, 1]);
    }

    #[test]
    fn changed_and_empty() {
        assert_eq!(spread(&old(&["ab", "cd"]), "zbcz"), vec![0, 0, 1, 1]);
        assert_eq!(spread(&old(&["ab"]), ""), Vec::<usize>::new());
        assert_eq!(spread(&[], "xy"), vec![0, 0]);
    }
}
