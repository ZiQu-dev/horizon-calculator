//! Coordinates: Overworld and Nether positions, and the distance and heading between two positions.
//! Positions are `[x, y, z]`; block coordinates are the floor of each one.

use crate::types::*;

/// Largest absolute coordinate accepted; anything beyond is `not_finite`.
const LIMIT: f64 = 3e7;

/// Compass words, starting at north and going clockwise by 45 degrees.
const WORDS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];

/// Validates a position and returns its block coordinates (floor of each value).
fn blocks(pos: [f64; 3]) -> Result<[i64; 3], CalcError> {
    if pos.iter().all(|c| c.is_finite() && c.abs() <= LIMIT) {
        Ok(pos.map(|c| c.floor() as i64))
    } else {
        Err(CalcError::new("not_finite"))
    }
}

/// Block coordinates as plain integers: `x y z`.
fn text(block: [i64; 3]) -> String {
    format!("{} {} {}", block[0], block[1], block[2])
}

/// Overworld to Nether: x and z divided by 8 (flooring), y unchanged.
pub fn nether(pos: [f64; 3]) -> Reply {
    let [x, y, z] = blocks(pos)?;
    let out = [x.div_euclid(8), y, z.div_euclid(8)];
    Ok(vec![Line::new(
        "nether",
        vec![Arg::Input(text([x, y, z])), Arg::Value(text(out))],
    )])
}

/// Nether to Overworld: x and z multiplied by 8, y unchanged.
pub fn overworld(pos: [f64; 3]) -> Reply {
    let [x, y, z] = blocks(pos)?;
    let out = [x * 8, y, z * 8];
    Ok(vec![Line::new(
        "overworld",
        vec![Arg::Input(text([x, y, z])), Arg::Value(text(out))],
    )])
}

/// Distance between two positions, with the heading from `a` to `b` and, from 128 blocks
/// on, the horizontal distance in Nether blocks.
pub fn distance(a: [f64; 3], b: [f64; 3], three_d: bool) -> Reply {
    let a = blocks(a)?;
    let b = blocks(b)?;
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    let flat_sq = dx * dx + dz * dz;
    let flat = (flat_sq as f64).sqrt();
    let total = if three_d {
        ((flat_sq + dy * dy) as f64).sqrt()
    } else {
        flat
    };

    let key = if three_d { "distance_3d" } else { "distance" };
    let mut lines = vec![Line::new(
        key,
        vec![
            Arg::Input(text(a)),
            Arg::Value(text(b)),
            Arg::Value(num(total)),
        ],
    )];

    if flat_sq > 0 {
        // Minecraft's yaw: 0 is +z (south), 90 is -x (west), so the facing is (-sin, cos).
        // Compass bearing: north is -z, east is +x, measured clockwise from north.
        let compass = (dx as f64).atan2((-dz) as f64).to_degrees();
        let sector = ((compass / 45.0).round() as i64).rem_euclid(8);

        let yaw = ((-dx) as f64).atan2(dz as f64).to_degrees();
        let mut tenths = (yaw * 10.0).round() / 10.0;
        if tenths <= -180.0 {
            tenths = 180.0;
        }
        let yaw_text = if tenths == 0.0 {
            "0.0".to_owned()
        } else {
            format!("{tenths:.1}")
        };
        lines.push(Line::new(
            "bearing",
            vec![
                Arg::Value(WORDS[sector as usize].to_owned()),
                Arg::Value(yaw_text),
            ],
        ));
    }

    if flat_sq >= 128 * 128 {
        lines.push(Line::new("via_nether", vec![Arg::Value(num(flat / 8.0))]));
    }

    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(s: &str) -> Arg {
        Arg::Value(s.to_owned())
    }

    fn input(s: &str) -> Arg {
        Arg::Input(s.to_owned())
    }

    fn lines(reply: Reply) -> Vec<Line> {
        reply.expect("expected a reply")
    }

    #[test]
    fn nether_floors_negative_blocks() {
        // Block -8 is Nether -1, block -9 is -2 (floor, not truncation); block -1 is -1.
        assert_eq!(
            lines(nether([-8.0, 64.0, -9.0])),
            vec![Line::new(
                "nether",
                vec![input("-8 64 -9"), value("-1 64 -2")]
            )]
        );
        assert_eq!(
            lines(nether([-0.5, 0.0, -1.0])),
            vec![Line::new(
                "nether",
                vec![input("-1 0 -1"), value("-1 0 -1")]
            )]
        );
    }

    #[test]
    fn nether_positive_blocks() {
        assert_eq!(
            lines(nether([7.9, 0.0, 8.0])),
            vec![Line::new("nether", vec![input("7 0 8"), value("0 0 1")])]
        );
    }

    #[test]
    fn overworld_multiplies_by_eight_and_keeps_y() {
        // Block -2 times 8 is -16; block 3 times 8 is 24.
        assert_eq!(
            lines(overworld([-1.5, 70.0, 3.9])),
            vec![Line::new(
                "overworld",
                vec![input("-2 70 3"), value("-16 70 24")]
            )]
        );
    }

    #[test]
    fn conversion_accepts_the_limit_and_rejects_beyond() {
        assert_eq!(
            lines(nether([3e7, 0.0, -3e7])),
            vec![Line::new(
                "nether",
                vec![input("30000000 0 -30000000"), value("3750000 0 -3750000")]
            )]
        );
        assert_eq!(
            nether([f64::NAN, 0.0, 0.0]),
            Err(CalcError::new("not_finite"))
        );
        assert_eq!(
            overworld([0.0, 3e7 + 1.0, 0.0]),
            Err(CalcError::new("not_finite"))
        );
    }

    #[test]
    fn distance_2d_with_heading_south_east() {
        // Offset (3, 4): 2D distance 5. Facing (0.6, 0.8): sin(yaw) = -0.6, so yaw -36.87 -> -36.9.
        // Compass 143.13 degrees, which is SE.
        assert_eq!(
            lines(distance([0.0, 64.0, 0.0], [3.0, 200.0, 4.0], false)),
            vec![
                Line::new(
                    "distance",
                    vec![input("0 64 0"), value("3 200 4"), value("5")]
                ),
                Line::new("bearing", vec![value("SE"), value("-36.9")]),
            ]
        );
    }

    #[test]
    fn distance_2d_and_3d_differ_by_height() {
        // Offset (2, 3, 6): 2D sqrt(40) = 6.3246 (rounded), 3D sqrt(49) = 7.
        // Offset (2, 6) on x and z: compass 161.57 (S), yaw atan(-2/6) = -18.4.
        assert_eq!(
            lines(distance([0.0, 0.0, 0.0], [2.0, 3.0, 6.0], false)),
            vec![
                Line::new(
                    "distance",
                    vec![input("0 0 0"), value("2 3 6"), value("6.3246")]
                ),
                Line::new("bearing", vec![value("S"), value("-18.4")]),
            ]
        );
        assert_eq!(
            lines(distance([0.0, 0.0, 0.0], [2.0, 3.0, 6.0], true)),
            vec![
                Line::new(
                    "distance_3d",
                    vec![input("0 0 0"), value("2 3 6"), value("7")]
                ),
                Line::new("bearing", vec![value("S"), value("-18.4")]),
            ]
        );
    }

    #[test]
    fn purely_vertical_has_no_bearing() {
        assert_eq!(
            lines(distance([0.0, 0.0, 0.0], [0.0, 12.0, 0.0], true)),
            vec![Line::new(
                "distance_3d",
                vec![input("0 0 0"), value("0 12 0"), value("12")]
            )]
        );
        assert_eq!(
            lines(distance([5.0, 5.0, 5.0], [5.0, 5.0, 5.0], false)),
            vec![Line::new(
                "distance",
                vec![input("5 5 5"), value("5 5 5"), value("0")]
            )]
        );
    }

    #[test]
    fn four_cardinal_directions() {
        // North is -z (yaw 180), south is +z (yaw 0), east is +x (yaw -90), west is -x (yaw 90).
        let cases = [
            ([0.0, 0.0, -10.0], "N", "180.0"),
            ([0.0, 0.0, 10.0], "S", "0.0"),
            ([10.0, 0.0, 0.0], "E", "-90.0"),
            ([-10.0, 0.0, 0.0], "W", "90.0"),
        ];
        for (b, word, yaw) in cases {
            let got = lines(distance([0.0, 0.0, 0.0], b, false));
            assert_eq!(got.len(), 2, "{word}");
            assert_eq!(
                got[1],
                Line::new("bearing", vec![value(word), value(yaw)]),
                "{word}"
            );
        }
    }

    #[test]
    fn diagonals_north_east_and_north_west() {
        // NE: offset (10, -10), yaw -135. NW: offset (-5, -5), yaw 135.
        assert_eq!(
            lines(distance([0.5, 64.0, 0.5], [10.9, 64.0, -9.1], false))[1],
            Line::new("bearing", vec![value("NE"), value("-135.0")])
        );
        assert_eq!(
            lines(distance([0.0, 0.0, 0.0], [-5.0, 0.0, -5.0], false)),
            vec![
                Line::new(
                    "distance",
                    vec![input("0 0 0"), value("-5 0 -5"), value("7.0711")]
                ),
                Line::new("bearing", vec![value("NW"), value("135.0")]),
            ]
        );
    }

    #[test]
    fn negative_fraction_starts_from_block_below() {
        // a = (-0.5, -0.5) is block (-1, -1), so the offset to (0, 0) is (1, 1): SE, yaw -45.
        assert_eq!(
            lines(distance([-0.5, 0.0, -0.5], [0.0, 0.0, 0.0], false)),
            vec![
                Line::new(
                    "distance",
                    vec![input("-1 0 -1"), value("0 0 0"), value("1.4142")]
                ),
                Line::new("bearing", vec![value("SE"), value("-45.0")]),
            ]
        );
    }

    #[test]
    fn via_nether_from_128_blocks() {
        let at_128 = lines(distance([0.0, 0.0, 0.0], [128.0, 0.0, 0.0], false));
        assert_eq!(at_128.len(), 3);
        assert_eq!(at_128[2], Line::new("via_nether", vec![value("16")]));

        let at_127 = lines(distance([0.0, 0.0, 0.0], [127.0, 0.0, 0.0], false));
        assert_eq!(at_127.len(), 2);
    }

    #[test]
    fn yaw_never_reads_minus_180_or_minus_zero() {
        // Offset (1, -3e7): yaw -179.9999981 rounds to -180.0, reported as 180.0.
        assert_eq!(
            lines(distance([0.0, 0.0, 0.0], [1.0, 0.0, -3e7], false))[1],
            Line::new("bearing", vec![value("N"), value("180.0")])
        );
        // Offset (1, 3e7): yaw -0.0000019 rounds to zero, reported as 0.0 (south).
        assert_eq!(
            lines(distance([0.0, 0.0, 0.0], [1.0, 0.0, 3e7], false))[1],
            Line::new("bearing", vec![value("S"), value("0.0")])
        );
    }

    #[test]
    fn non_finite_and_out_of_range_are_errors() {
        assert_eq!(
            distance([f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0], false),
            Err(CalcError::new("not_finite"))
        );
        assert_eq!(
            distance([0.0, 0.0, 0.0], [f64::INFINITY, 0.0, 0.0], true),
            Err(CalcError::new("not_finite"))
        );
        assert_eq!(
            distance([0.0, 0.0, 0.0], [3e7 + 1.0, 0.0, 0.0], false),
            Err(CalcError::new("not_finite"))
        );
    }
}
