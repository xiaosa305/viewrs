use std::cmp::Ordering;

/// Compare digit runs by value, breaking ties only after all runs match.
pub fn natural_cmp(left: &str, right: &str) -> Ordering {
    let mut a = left;
    let mut b = right;
    while !a.is_empty() && !b.is_empty() {
        let (x, tail_a) = split_run(a);
        let (y, tail_b) = split_run(b);
        let order = if x.starts_with(is_digit) && y.starts_with(is_digit) {
            let x = x.trim_start_matches('0');
            let y = y.trim_start_matches('0');
            x.len().cmp(&y.len()).then_with(|| x.cmp(y))
        } else {
            x.chars()
                .flat_map(char::to_lowercase)
                .cmp(y.chars().flat_map(char::to_lowercase))
        };
        if order != Ordering::Equal {
            return order;
        }
        (a, b) = (tail_a, tail_b);
    }
    a.cmp(b).then_with(|| left.cmp(right))
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit()
}

fn split_run(text: &str) -> (&str, &str) {
    let numeric = text.starts_with(is_digit);
    let end = text
        .find(|c: char| c.is_ascii_digit() != numeric)
        .unwrap_or(text.len());
    text.split_at(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_value_precedes_spelling_and_case() {
        let mut names = ["a10", "A2", "a02", "A0011", "a2", "a0", "a000"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["a0", "a000", "A2", "a02", "a2", "a10", "A0011"]);
        assert_eq!(natural_cmp("x02a1", "X2a10"), Ordering::Less);
        assert_eq!(natural_cmp("相册É2图9", "相册é2图10"), Ordering::Less);
        assert_eq!(natural_cmp("İ2", "i\u{307}10"), Ordering::Less);
    }

    #[test]
    fn compares_values_beyond_u128_by_length_and_then_digits() {
        let nines = "9".repeat(50);
        let larger = format!("1{}", "0".repeat(50));
        assert_eq!(natural_cmp(&nines, &larger), Ordering::Less);
        assert_eq!(
            natural_cmp(&format!("0{nines}2"), &format!("{nines}1")),
            Ordering::Greater
        );
    }

    #[test]
    fn sample_has_a_strict_total_order() {
        let samples = [
            "", "0", "00", "1", "01", "10", "2a", "002A", "-", ":", "a", "A", "a0", "A00", "a01B",
            "a1b", "a2", "a-1", "图2", "图10", "İ", "i\u{307}", "２",
        ];
        for a in samples {
            assert_eq!(natural_cmp(a, a), Ordering::Equal);
            for b in samples {
                let ab = natural_cmp(a, b);
                assert_eq!(ab == Ordering::Equal, a == b);
                assert_eq!(ab, natural_cmp(b, a).reverse());
                for c in samples {
                    if ab.is_le() && natural_cmp(b, c).is_le() {
                        assert!(natural_cmp(a, c).is_le(), "{a:?} <= {b:?} <= {c:?}");
                    }
                }
            }
        }
    }
}
