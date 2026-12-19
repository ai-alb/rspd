//! File name order as the html's `localeCompare(.., {numeric: true})`: digit runs compare as numbers, case is
//! ignored, punctuation comes before digits and digits before letters.

use std::cmp::Ordering;
use std::iter::Peekable;
use std::str::Chars;

pub fn compare(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let order = match (x.peek().copied(), y.peek().copied()) {
            // equal so far: lower case first, as localeCompare does
            (None, None) => return b.cmp(a),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let (m, n) = (number(&mut x), number(&mut y));
                // without leading zeros a longer run is a larger number
                m.len().cmp(&n.len()).then_with(|| m.cmp(&n))
            }
            (Some(p), Some(q)) => {
                x.next();
                y.next();
                key(p).cmp(&key(q))
            }
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// The digit run at the front, leading zeros dropped.
fn number(chars: &mut Peekable<Chars<'_>>) -> String {
    let mut digits = String::new();
    while let Some(d) = chars.next_if(char::is_ascii_digit) {
        if d != '0' || !digits.is_empty() {
            digits.push(d);
        }
    }
    digits
}

fn key(c: char) -> (u8, char) {
    let class = if c.is_alphabetic() {
        2
    } else if c.is_numeric() {
        1
    } else {
        0
    };
    (class, c.to_lowercase().next().unwrap_or(c))
}
