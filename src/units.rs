//! Item counts as stacks and shulker boxes, both ways.

use crate::types::*;

/// The stack sizes the calculator accepts, as a count of items.
fn stack_of(size: u32) -> Result<u64, CalcError> {
    match size {
        1 | 16 | 64 => Ok(u64::from(size)),
        _ => Err(CalcError::new("stack_size")),
    }
}

/// `items` as a count of stacks of `size` items, with the rest left over.
pub fn item_to_stack(items: f64, input: &str, size: u32) -> Reply {
    let per = stack_of(size)?;
    let items = count(items)?;
    let (stacks, rest) = (items / per, items % per);
    Ok(vec![Line::new(
        "stacks",
        vec![
            Arg::Input(input.to_owned()),
            Arg::Value(num(per as f64)),
            Arg::Value(num(stacks as f64)),
            Arg::Value(num(rest as f64)),
        ],
    )])
}

/// `stacks` stacks of `size` items as a count of items.
pub fn stack_to_item(stacks: f64, input: &str, size: u32) -> Reply {
    let per = stack_of(size)?;
    let items = count(stacks * per as f64)?;
    Ok(vec![Line::new(
        "stack_items",
        vec![
            Arg::Input(input.to_owned()),
            Arg::Value(num(per as f64)),
            Arg::Value(num(items as f64)),
            Arg::Value(describe(items, size)),
        ],
    )])
}

/// `items` as shulker boxes of 27 stacks of `size` items, decimals included.
pub fn item_to_sb(items: f64, input: &str, size: u32) -> Reply {
    let per = stack_of(size)?;
    let items = count(items)?;
    let boxes = items as f64 / (27 * per) as f64;
    Ok(vec![Line::new(
        "sbs",
        vec![
            Arg::Input(input.to_owned()),
            Arg::Value(num(per as f64)),
            Arg::Value(num(boxes)),
            Arg::Value(describe(items, size)),
        ],
    )])
}

/// `boxes` shulker boxes of stacks of `size` items as a count of items.
pub fn sb_to_item(boxes: f64, input: &str, size: u32) -> Reply {
    let per = stack_of(size)?;
    let items = count(boxes * (27 * per) as f64)?;
    Ok(vec![Line::new(
        "sb_items",
        vec![
            Arg::Input(input.to_owned()),
            Arg::Value(num(per as f64)),
            Arg::Value(num(items as f64)),
        ],
    )])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(text: &str) -> Arg {
        Arg::Value(text.to_owned())
    }

    fn input(text: &str) -> Arg {
        Arg::Input(text.to_owned())
    }

    #[test]
    fn items_split_into_full_stacks_and_rest() {
        // 1000 = 15 * 64 + 40
        assert_eq!(
            item_to_stack(1000.0, "1000", 64),
            Ok(vec![Line::new(
                "stacks",
                vec![input("1000"), value("64"), value("15"), value("40")]
            )])
        );
        // 1000 = 62 * 16 + 8
        assert_eq!(
            item_to_stack(1000.0, "1000", 16),
            Ok(vec![Line::new(
                "stacks",
                vec![input("1000"), value("16"), value("62"), value("8")]
            )])
        );
    }

    #[test]
    fn stacks_of_one_item_are_items() {
        assert_eq!(
            item_to_stack(7.0, "7", 1),
            Ok(vec![Line::new(
                "stacks",
                vec![input("7"), value("1"), value("7"), value("0")]
            )])
        );
    }

    #[test]
    fn fractional_stacks_need_a_whole_item_count() {
        // 1.5 stacks of 64 = 96 items = 1 stack + 32
        assert_eq!(
            stack_to_item(1.5, "1.5", 64),
            Ok(vec![Line::new(
                "stack_items",
                vec![input("1.5"), value("64"), value("96"), value("1 st + 32")]
            )])
        );
        assert_eq!(
            stack_to_item(0.1, "0.1", 64),
            Err(CalcError::with("not_a_count", "6.4"))
        );
    }

    #[test]
    fn bad_stack_size_is_refused() {
        assert_eq!(
            item_to_stack(10.0, "10", 32),
            Err(CalcError::new("stack_size"))
        );
        assert_eq!(
            stack_to_item(1.0, "1", 0),
            Err(CalcError::new("stack_size"))
        );
        assert_eq!(item_to_sb(10.0, "10", 2), Err(CalcError::new("stack_size")));
        assert_eq!(sb_to_item(1.0, "1", 128), Err(CalcError::new("stack_size")));
    }

    #[test]
    fn negative_and_non_finite_counts_are_refused() {
        assert_eq!(
            item_to_stack(-1.0, "-1", 64),
            Err(CalcError::with("not_a_count", "-1"))
        );
        assert!(item_to_sb(f64::NAN, "nan", 64).is_err());
        assert!(sb_to_item(f64::INFINITY, "inf", 16).is_err());
    }

    #[test]
    fn one_full_box_is_one_box() {
        // 27 * 64 = 1728 items
        assert_eq!(
            item_to_sb(1728.0, "1728", 64),
            Ok(vec![Line::new(
                "sbs",
                vec![input("1728"), value("64"), value("1"), value("1 SB")]
            )])
        );
    }

    #[test]
    fn boxes_keep_decimals_in_the_value() {
        // 1000 / 1728 = 0.5787...; 15 stacks and 40 items
        assert_eq!(
            item_to_sb(1000.0, "1000", 64),
            Ok(vec![Line::new(
                "sbs",
                vec![
                    input("1000"),
                    value("64"),
                    value("0.5787"),
                    value("15 st + 40")
                ]
            )])
        );
        // 1000 / 432 = 2.3148...; 2 boxes, 8 stacks and 8 items of 16
        assert_eq!(
            item_to_sb(1000.0, "1000", 16),
            Ok(vec![Line::new(
                "sbs",
                vec![
                    input("1000"),
                    value("16"),
                    value("2.3148"),
                    value("2 SB + 8 st + 8")
                ]
            )])
        );
    }

    #[test]
    fn boxes_become_items() {
        // 2 * 27 * 16 = 864
        assert_eq!(
            sb_to_item(2.0, "2", 16),
            Ok(vec![Line::new(
                "sb_items",
                vec![input("2"), value("16"), value("864")]
            )])
        );
        // 1.5 * 27 * 64 = 2592
        assert_eq!(
            sb_to_item(1.5, "1.5", 64),
            Ok(vec![Line::new(
                "sb_items",
                vec![input("1.5"), value("64"), value("2,592")]
            )])
        );
        // 0.0001 * 1728 = 0.1728 items, not whole
        assert_eq!(
            sb_to_item(0.0001, "0.0001", 64),
            Err(CalcError::with("not_a_count", "0.1728"))
        );
    }
}
