//! The contract between the pure calculator modules and the game glue in `lib.rs`.
//! Pure modules use only `std` and this file: no mod API, no external crates.

/// One argument of a translated line, in the order of its `%s` placeholders.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    /// Something the player typed or a fixed input: drawn aqua.
    Input(String),
    /// A computed value: drawn green, a click copies it.
    Value(String),
    /// An item or block id such as `minecraft:iron_ingot`: drawn as its translated name.
    Item(String),
}

/// One chat line: a translation key (without the `calculator.msg.` prefix) and its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub key: &'static str,
    pub args: Vec<Arg>,
}

impl Line {
    pub fn new(key: &'static str, args: Vec<Arg>) -> Self {
        Self { key, args }
    }
}

/// A failure shown to the player in red: a translation key (without the `calculator.error.`
/// prefix) and plain text arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct CalcError {
    pub key: &'static str,
    pub args: Vec<String>,
}

impl CalcError {
    pub fn new(key: &'static str) -> Self {
        Self {
            key,
            args: Vec::new(),
        }
    }
    pub fn with(key: &'static str, arg: impl Into<String>) -> Self {
        Self {
            key,
            args: vec![arg.into()],
        }
    }
}

/// What a command answers.
pub type Reply = Result<Vec<Line>, CalcError>;

/// A number for chat: thousands separated by `,`, at most 4 decimals, trailing zeros cut.
/// `1234567.5` -> `1,234,567.5`, `-0.0` -> `0`, `1e20` and larger or tiny non-zero -> exponent form.
pub fn num(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.abs() >= 1e18 || value.abs() < 1e-4 {
        return format!("{value:e}");
    }
    let text = format!("{:.4}", value.abs());
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    let frac = frac.trim_end_matches('0');
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac);
    }
    if value < 0.0 && out != "0" {
        out.insert(0, '-');
    }
    out
}

/// A count argument must be a whole number from 0 to 1e12 (so later multiplications fit).
/// Values within 1e-6 of a whole number are rounded to it.
pub fn count(value: f64) -> Result<u64, CalcError> {
    let rounded = value.round();
    if !value.is_finite() || (value - rounded).abs() > 1e-6 || !(0.0..=1e12).contains(&rounded) {
        return Err(CalcError::with("not_a_count", num(value)));
    }
    Ok(rounded as u64)
}

/// A custom function: `params` in call order, `body` an expression using them as names.
#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub params: Vec<String>,
    pub body: String,
}

/// What names in an expression stand for.
#[derive(Clone, Debug)]
pub struct Vars {
    /// The stack size `stack`, `sb` and `dub` follow: 1, 16 or 64.
    pub stack_size: u32,
    /// The player's block x, y, z and health; `None` outside a world.
    pub player: Option<[f64; 4]>,
    /// The previous result.
    pub ans: Option<f64>,
    /// The player's own variables.
    pub user: std::collections::BTreeMap<String, f64>,
}

impl Default for Vars {
    fn default() -> Self {
        Self {
            stack_size: 64,
            player: None,
            ans: None,
            user: Default::default(),
        }
    }
}

/// An item count as shulker boxes, stacks and items: `3,500` of 64-stackables is
/// `2 SB + 44 st`, plus ` + 44` style rest. Zero parts are left out; `0` is `0`.
pub fn describe(items: u64, stack_size: u32) -> String {
    let stack = u64::from(stack_size.max(1));
    let boxed = stack * 27;
    let (sb, rest) = (items / boxed, items % boxed);
    let (stacks, rest) = (rest / stack, rest % stack);
    let mut parts = Vec::new();
    if sb > 0 {
        parts.push(format!("{} SB", num(sb as f64)));
    }
    if stacks > 0 && stack > 1 {
        parts.push(format!("{stacks} st"));
    }
    let rest = if stack == 1 { stacks } else { rest };
    if rest > 0 || parts.is_empty() {
        parts.push(rest.to_string());
    }
    parts.join(" + ")
}
