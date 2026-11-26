//! Farm arithmetic: item rates, hopper sorters, allays and seeded random numbers.

use crate::types::*;

/// Items in one shulker box of 64-stackable items: 27 slots of 64.
const ITEMS_PER_SB: f64 = 1728.0;
/// Items one hopper sorts per hour.
const HOPPER_SORT_PER_HOUR: f64 = 9000.0;
/// Non-stackable items one allay carries per hour (3 s cooldown per trip).
const ALLAY_PER_HOUR: f64 = 1200.0;

fn finite(value: f64) -> Result<f64, CalcError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(CalcError::new("not_finite"))
    }
}

fn non_negative(value: f64) -> Result<f64, CalcError> {
    finite(value)?;
    if value < 0.0 {
        Err(CalcError::new("negative"))
    } else {
        Ok(value)
    }
}

/// Item rate over a measured time: items per hour and per minute, plus shulker boxes per hour.
pub fn rates(items: f64, seconds: f64, in_items: &str, in_seconds: &str) -> Reply {
    let items = non_negative(items)?;
    let seconds = finite(seconds)?;
    if seconds <= 0.0 {
        return Err(CalcError::new("bad_time"));
    }
    let per_hour = finite(items * 3600.0 / seconds)?;
    let per_min = finite(items * 60.0 / seconds)?;
    Ok(vec![
        Line::new(
            "rates",
            vec![
                Arg::Input(in_items.to_owned()),
                Arg::Input(in_seconds.to_owned()),
                Arg::Value(num(per_hour)),
                Arg::Value(num(per_min)),
            ],
        ),
        Line::new("rates_sbs", vec![Arg::Value(num(per_hour / ITEMS_PER_SB))]),
    ])
}

/// Hoppers needed to sort `per_hour` items with a sorter running at `speed` times hopper speed.
pub fn sorters(per_hour: f64, input: &str, speed: f64) -> Reply {
    let per_hour = non_negative(per_hour)?;
    let speed_count = count(speed)?;
    if speed_count == 0 {
        return Err(CalcError::with("not_a_count", num(speed)));
    }
    let speed = speed_count as f64;
    let needed = finite((per_hour / (HOPPER_SORT_PER_HOUR * speed) - 1e-9).ceil())?;
    Ok(vec![
        Line::new(
            "sorters",
            vec![
                Arg::Input(num(speed)),
                Arg::Input(input.to_owned()),
                Arg::Value(num(needed)),
            ],
        ),
        Line::new("sorter_sbs", vec![Arg::Value(num(per_hour / ITEMS_PER_SB))]),
    ])
}

/// Allays needed to carry `per_hour` non-stackable items to a chest.
pub fn allays(per_hour: f64, input: &str) -> Reply {
    let per_hour = non_negative(per_hour)?;
    let needed = finite((per_hour / ALLAY_PER_HOUR - 1e-9).ceil())?;
    Ok(vec![Line::new(
        "allays",
        vec![Arg::Input(input.to_owned()), Arg::Value(num(needed))],
    )])
}

/// A bound of `random`: a whole number within 1e-6, at most 1e15 in size.
fn whole_bound(value: f64) -> Result<i64, CalcError> {
    let rounded = value.round();
    if !value.is_finite() || (value - rounded).abs() > 1e-6 || rounded.abs() > 1e15 {
        return Err(CalcError::with("not_a_count", num(value)));
    }
    Ok(rounded as i64)
}

/// splitmix64: a small, well-mixed 64-bit generator with a full period.
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// A uniform number in `0..span` (`span` at least 1) by rejection sampling: raw values
/// past the last full multiple of `span` are drawn again, so no residue is favoured.
fn draw(span: u64, mut next: impl FnMut() -> u64) -> u64 {
    let range = 1u128 << 64;
    let n = u128::from(span);
    let limit = range - range % n;
    loop {
        let raw = next();
        if u128::from(raw) < limit {
            return raw % span;
        }
    }
}

/// A seeded random whole number in `min..=max`.
pub fn random(min: f64, max: f64, seed: u64) -> Reply {
    let low = whole_bound(min)?;
    let high = whole_bound(max)?;
    if low > high {
        return Err(CalcError::new("bad_range"));
    }
    let span = (high - low) as u64 + 1;
    let mut rng = SplitMix64 { state: seed };
    let offset = draw(span, || rng.next_u64());
    let value = low + offset as i64;
    Ok(vec![Line::new(
        "random",
        vec![
            Arg::Input(num(min)),
            Arg::Input(num(max)),
            Arg::Value(num(value as f64)),
        ],
    )])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(reply: &Reply) -> Vec<(&'static str, Vec<String>)> {
        reply
            .as_ref()
            .expect("expected Ok")
            .iter()
            .map(|line| {
                let args = line
                    .args
                    .iter()
                    .map(|arg| match arg {
                        Arg::Input(s) | Arg::Value(s) | Arg::Item(s) => s.clone(),
                    })
                    .collect();
                (line.key, args)
            })
            .collect()
    }

    fn error_key(reply: Reply) -> &'static str {
        reply.expect_err("expected Err").key
    }

    #[test]
    fn rates_per_hour_minute_and_boxes() {
        // 100 items in 60 s: 6000 per hour, 100 per minute, 6000 / 1728 boxes.
        let got = values(&rates(100.0, 60.0, "100", "60"));
        assert_eq!(
            got[0],
            (
                "rates",
                vec!["100".into(), "60".into(), "6,000".into(), "100".into()]
            )
        );
        assert_eq!(got[1], ("rates_sbs", vec!["3.4722".into()]));
    }

    #[test]
    fn rates_rejects_bad_input() {
        assert_eq!(error_key(rates(5.0, 0.0, "5", "0")), "bad_time");
        assert_eq!(error_key(rates(5.0, -1.0, "5", "-1")), "bad_time");
        assert_eq!(error_key(rates(-5.0, 10.0, "-5", "10")), "negative");
        assert_eq!(error_key(rates(f64::NAN, 10.0, "x", "10")), "not_finite");
    }

    #[test]
    fn sorters_round_up_and_exact_multiples_stay() {
        // 20000 / 9000 = 2.22 -> 3 sorters at speed 1.
        assert_eq!(values(&sorters(20000.0, "20000", 1.0))[0].1[2], "3");
        // 18000 / (9000 * 2) = exactly 1 -> 1 sorter, not 2.
        let got = values(&sorters(18000.0, "18000", 2.0));
        assert_eq!(
            got[0],
            ("sorters", vec!["2".into(), "18000".into(), "1".into()])
        );
        // 18000 / 1728 = 10.4166... boxes per hour.
        assert_eq!(got[1], ("sorter_sbs", vec!["10.4167".into()]));
    }

    #[test]
    fn sorters_rejects_bad_speed() {
        assert_eq!(error_key(sorters(100.0, "100", 0.0)), "not_a_count");
        assert_eq!(error_key(sorters(100.0, "100", 1.5)), "not_a_count");
    }

    #[test]
    fn allays_round_up() {
        // 3600 / 1200 = exactly 3; 3601 needs a fourth allay.
        assert_eq!(values(&allays(3600.0, "3600"))[0].1[1], "3");
        assert_eq!(values(&allays(3601.0, "3601"))[0].1[1], "4");
    }

    #[test]
    fn splitmix_matches_reference_vector() {
        // First output of splitmix64 seeded with 0, from the reference implementation.
        let mut rng = SplitMix64 { state: 0 };
        assert_eq!(rng.next_u64(), 0xE220_A839_7B1D_CDAF);
    }

    #[test]
    fn random_is_seeded_and_in_range() {
        // splitmix64 seed 0 gives 0xE220A8397B1DCDAF = 16294208416658607535; it is 5 mod 10 and
        // below the rejection limit 2^64 - 6, so 0..=9 yields 5.
        assert_eq!(values(&random(0.0, 9.0, 0))[0].1[2], "5");
        assert_eq!(values(&random(7.0, 7.0, 123))[0].1[2], "7");
    }

    #[test]
    fn random_covers_the_whole_inclusive_range() {
        let mut seen = [false; 7];
        for seed in 0..500u64 {
            let value: i64 = values(&random(-3.0, 3.0, seed))[0].1[2].parse().unwrap();
            assert!((-3..=3).contains(&value));
            seen[(value + 3) as usize] = true;
        }
        assert!(seen.iter().all(|&s| s), "every value -3..=3 should occur");
    }

    #[test]
    fn random_handles_the_full_allowed_range() {
        let got = values(&random(-1e15, 1e15, 42));
        let value: f64 = got[0].1[2].replace(',', "").parse().unwrap();
        assert!((-1e15..=1e15).contains(&value));
    }

    #[test]
    fn random_rejects_bad_bounds() {
        assert_eq!(error_key(random(5.0, 4.0, 0)), "bad_range");
        assert_eq!(error_key(random(0.5, 3.0, 0)), "not_a_count");
        assert_eq!(error_key(random(0.0, 1e16, 0)), "not_a_count");
        assert_eq!(error_key(random(f64::INFINITY, 1.0, 0)), "not_a_count");
    }

    #[test]
    fn draw_rejects_values_past_the_last_full_block() {
        // span = 3 * 2^62: raw values from 3 * 2^62 up to 2^64 are rejected (a plain modulo
        // would accept 3 * 2^62 as 0), so the first accepted value 5 comes out.
        let span = 3u64 << 62;
        let mut raws = vec![span, span + 7, 5].into_iter();
        assert_eq!(draw(span, || raws.next().unwrap()), 5);
    }
}
