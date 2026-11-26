//! The expression evaluator: a tokenizer and a recursive descent parser that evaluates while it parses.
//! The precedence levels, number and name rules and limits are those of SPEC.md (expr.rs).

use crate::types::*;
use std::collections::BTreeMap;

/// Longest input, in characters.
const MAX_INPUT: usize = 1000;
/// Deepest nesting of parentheses, unary signs, `^` chains, roots and calls, across custom calls too.
const MAX_DEPTH: u32 = 64;
/// Deepest chain of custom function calls.
const MAX_CALLS: u32 = 16;
/// Work allowed for one evaluation: operands, operators, calls and tokens of custom bodies.
const MAX_STEPS: u64 = 100_000;
/// Largest whole number with a finite factorial.
const MAX_FACTORIAL: f64 = 170.0;
/// Largest whole height of a tetration.
const MAX_HEIGHT: f64 = 1000.0;

/// Names that a directly following `(` makes a call (before custom functions, which come second).
const BUILTIN_FUNCTIONS: &[&str] = &[
    "sqrt", "cbrt", "abs", "floor", "ceil", "round", "ln", "log", "log2", "sin", "cos", "tan",
    "asin", "acos", "atan", "min", "max", "mod", "gcd", "lcm",
];

/// Evaluates `input`. `functions` are the player's custom functions; `vars` gives the names.
pub fn eval(
    input: &str,
    vars: &Vars,
    functions: &BTreeMap<String, Function>,
) -> Result<f64, CalcError> {
    if input.chars().count() > MAX_INPUT {
        return Err(CalcError::new("too_long"));
    }
    let toks = tokenize(input, functions)?;
    let mut ctx = Ctx {
        vars,
        functions,
        depth: 0,
        calls: 0,
        steps: 0,
    };
    let mut parser = Parser {
        src: input,
        toks,
        pos: 0,
        scope: &[],
        ctx: &mut ctx,
    };
    parser.parse_top()
}

/// Shared by the whole evaluation, including custom function bodies.
struct Ctx<'a> {
    vars: &'a Vars,
    functions: &'a BTreeMap<String, Function>,
    depth: u32,
    calls: u32,
    steps: u64,
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Num(f64),
    Name(String),
    /// `√`, `∛` or `∜`.
    Root(char),
    Plus,
    Minus,
    Star,
    Slash,
    Hash,
    Caret,
    Tetra,
    Bang,
    Percent,
    /// `call` is true when the parenthesis directly follows a function name.
    LParen {
        call: bool,
    },
    RParen,
    Comma,
    End,
}

#[derive(Clone, Debug)]
struct Tok {
    kind: Kind,
    /// Byte offsets of the token in the source.
    start: usize,
    end: usize,
}

fn finite(value: f64) -> Result<f64, CalcError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(CalcError::new("not_finite"))
    }
}

/// The error for a problem at byte `at`: up to 12 characters of the text from there.
fn syntax_at(src: &str, at: usize) -> CalcError {
    let mut text: String = src.get(at..).unwrap_or("").chars().take(12).collect();
    if text.is_empty() {
        let chars: Vec<char> = src.chars().collect();
        text = chars[chars.len().saturating_sub(12)..].iter().collect();
    }
    CalcError::with("syntax", text)
}

fn is_function(name: &str, functions: &BTreeMap<String, Function>) -> bool {
    BUILTIN_FUNCTIONS.contains(&name) || functions.contains_key(name)
}

fn tokenize(src: &str, functions: &BTreeMap<String, Function>) -> Result<Vec<Tok>, CalcError> {
    let chars: Vec<(usize, char)> = src.char_indices().collect();
    let at = |j: usize| chars.get(j).map(|p| p.1);
    let byte = |j: usize| chars.get(j).map_or(src.len(), |p| p.0);
    let mut toks: Vec<Tok> = Vec::new();
    // One entry per open parenthesis: true when it is a function call's.
    let mut brackets: Vec<bool> = Vec::new();
    let mut i = 0;
    while let Some(&(start, c)) = chars.get(i) {
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let (kind, next) = if c.is_ascii_digit()
            || (c == '.' && at(i + 1).is_some_and(|d| d.is_ascii_digit()))
        {
            let in_call = brackets.last() == Some(&true);
            lex_number(src, &chars, i, in_call)?
        } else if c.is_ascii_alphabetic() || c == '_' {
            let mut j = i;
            while at(j).is_some_and(|d| d.is_ascii_alphanumeric() || d == '_') {
                j += 1;
            }
            (Kind::Name(src[start..byte(j)].to_owned()), j)
        } else {
            let (kind, width) = match c {
                '(' => {
                    let call = matches!(
                        toks.last(),
                        Some(Tok { kind: Kind::Name(name), end, .. }) if *end == start && is_function(name, functions)
                    );
                    brackets.push(call);
                    (Kind::LParen { call }, 1)
                }
                ')' => {
                    brackets.pop();
                    (Kind::RParen, 1)
                }
                ',' => (Kind::Comma, 1),
                '+' => (Kind::Plus, 1),
                '-' | '−' | '–' => (Kind::Minus, 1),
                '*' | '×' | '∙' | '·' => (Kind::Star, 1),
                '/' | '÷' | ':' => (Kind::Slash, 1),
                '#' => (Kind::Hash, 1),
                '^' if at(i + 1) == Some('^') => (Kind::Tetra, 2),
                '^' => (Kind::Caret, 1),
                '!' => (Kind::Bang, 1),
                '%' => (Kind::Percent, 1),
                '√' | '∛' | '∜' => (Kind::Root(c), 1),
                _ => return Err(syntax_at(src, start)),
            };
            (kind, i + width)
        };
        toks.push(Tok {
            kind,
            start,
            end: byte(next),
        });
        i = next;
    }
    toks.push(Tok {
        kind: Kind::End,
        start: src.len(),
        end: src.len(),
    });
    Ok(toks)
}

/// Reads the number at char index `i`: digits with `_`, thousands groups (not inside a call), a fraction,
/// a scientific exponent, and a `k` / `m` suffix. Returns the token and the index after it.
fn lex_number(
    src: &str,
    chars: &[(usize, char)],
    i: usize,
    in_call: bool,
) -> Result<(Kind, usize), CalcError> {
    let at = |j: usize| chars.get(j).map(|p| p.1);
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let mut text = String::new();
    let mut j = i;
    if at(j) != Some('.') {
        loop {
            match at(j) {
                Some(c) if c.is_ascii_digit() => {
                    text.push(c);
                    j += 1;
                }
                Some('_') if digit(at(j + 1)) => j += 1,
                _ => break,
            }
        }
        if !in_call {
            while at(j) == Some(',')
                && digit(at(j + 1))
                && digit(at(j + 2))
                && digit(at(j + 3))
                && !digit(at(j + 4))
            {
                for k in 1..4 {
                    text.extend(at(j + k));
                }
                j += 4;
            }
        }
    }
    if at(j) == Some('.') && digit(at(j + 1)) {
        if text.is_empty() {
            text.push('0');
        }
        text.push('.');
        j += 1;
        while let Some(c) = at(j).filter(char::is_ascii_digit) {
            text.push(c);
            j += 1;
        }
    }
    if matches!(at(j), Some('e' | 'E')) {
        let sign = at(j + 1).filter(|c| matches!(*c, '+' | '-'));
        let digits_at = if sign.is_some() { j + 2 } else { j + 1 };
        if digit(at(digits_at)) {
            text.push('e');
            text.extend(sign);
            j = digits_at;
            while let Some(c) = at(j).filter(char::is_ascii_digit) {
                text.push(c);
                j += 1;
            }
        }
    }
    let mut value: f64 = text.parse().map_err(|_| syntax_at(src, chars[i].0))?;
    if let Some(mult) = match at(j) {
        Some('k') => Some(1e3),
        Some('m') => Some(1e6),
        _ => None,
    } && !at(j + 1).is_some_and(|c| c.is_alphanumeric() || c == '_')
    {
        value *= mult;
        j += 1;
    }
    Ok((Kind::Num(value), j))
}

struct Parser<'c, 'a> {
    src: &'c str,
    toks: Vec<Tok>,
    pos: usize,
    /// The parameters of the custom function being run; empty at the top.
    scope: &'c [(String, f64)],
    ctx: &'c mut Ctx<'a>,
}

impl Parser<'_, '_> {
    fn kind(&self) -> &Kind {
        &self.toks[self.pos].kind
    }

    fn bump(&mut self) {
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
    }

    fn fail(&self) -> CalcError {
        syntax_at(self.src, self.toks[self.pos].start)
    }

    fn enter(&mut self) -> Result<(), CalcError> {
        if self.ctx.depth >= MAX_DEPTH {
            return Err(CalcError::new("too_deep"));
        }
        self.ctx.depth += 1;
        Ok(())
    }

    fn leave(&mut self) {
        self.ctx.depth -= 1;
    }

    fn work(&mut self, amount: u64) -> Result<(), CalcError> {
        self.ctx.steps += amount;
        if self.ctx.steps > MAX_STEPS {
            return Err(CalcError::new("too_deep"));
        }
        Ok(())
    }

    fn parse_top(&mut self) -> Result<f64, CalcError> {
        let value = self.parse_add()?;
        if *self.kind() != Kind::End {
            return Err(self.fail());
        }
        // A bare name (a non-finite player value) passes no operator that would check it.
        finite(value)
    }

    /// Level 1: binary `+` and `-`.
    fn parse_add(&mut self) -> Result<f64, CalcError> {
        let mut left = self.parse_mul()?;
        loop {
            let add = match self.kind() {
                Kind::Plus => true,
                Kind::Minus => false,
                _ => return Ok(left),
            };
            self.bump();
            let right = self.parse_mul()?;
            left = finite(if add { left + right } else { left - right })?;
            self.work(1)?;
        }
    }

    /// Level 2: `*`, `/`, `#`, and implicit multiplication.
    fn parse_mul(&mut self) -> Result<f64, CalcError> {
        let mut left = self.parse_unary()?;
        loop {
            match self.kind() {
                Kind::Star => {
                    self.bump();
                    let right = self.parse_unary()?;
                    left = finite(left * right)?;
                }
                Kind::Slash | Kind::Hash => {
                    let divide = *self.kind() == Kind::Slash;
                    self.bump();
                    let right = self.parse_unary()?;
                    if right == 0.0 {
                        return Err(CalcError::new("division_by_zero"));
                    }
                    left = finite(if divide { left / right } else { left % right })?;
                }
                _ if self.implicit_follows() => {
                    let right = self.parse_unary()?;
                    left = finite(left * right)?;
                }
                _ => return Ok(left),
            }
            self.work(1)?;
        }
    }

    /// Whether the token at the cursor continues an implicit product with the token before it.
    fn implicit_follows(&self) -> bool {
        if self.pos == 0 {
            return false;
        }
        matches!(
            (&self.toks[self.pos - 1].kind, self.kind()),
            (
                Kind::Num(_) | Kind::RParen,
                Kind::Name(_) | Kind::Root(_) | Kind::LParen { .. }
            ) | (Kind::Name(_), Kind::LParen { call: false })
        )
    }

    /// Level 3: prefix `-` and `+`.
    fn parse_unary(&mut self) -> Result<f64, CalcError> {
        let negative = match self.kind() {
            Kind::Minus => true,
            Kind::Plus => false,
            _ => return self.parse_power(),
        };
        self.enter()?;
        self.bump();
        let value = self.parse_unary()?;
        self.leave();
        Ok(if negative { -value } else { value })
    }

    /// Level 4: `^` and `^^`, right associative. The exponent may start with a sign.
    fn parse_power(&mut self) -> Result<f64, CalcError> {
        let base = self.parse_postfix()?;
        let tetra = match self.kind() {
            Kind::Caret => false,
            Kind::Tetra => true,
            _ => return Ok(base),
        };
        self.bump();
        self.enter()?;
        let exponent = self.parse_unary()?;
        self.leave();
        // A tetration costs up to `height` powers, so it is charged as that many steps.
        self.work(if tetra {
            exponent.clamp(1.0, 1000.0) as u64
        } else {
            1
        })?;
        if tetra {
            tetration(base, exponent)
        } else {
            finite(base.powf(exponent))
        }
    }

    /// Level 5: postfix `!` and `%`.
    fn parse_postfix(&mut self) -> Result<f64, CalcError> {
        let mut value = self.parse_primary()?;
        loop {
            match self.kind() {
                Kind::Bang => {
                    self.bump();
                    value = factorial(value)?;
                }
                Kind::Percent => {
                    self.bump();
                    value = finite(value / 100.0)?;
                }
                _ => return Ok(value),
            }
        }
    }

    /// Level 6: numbers, names, calls, parentheses and roots.
    fn parse_primary(&mut self) -> Result<f64, CalcError> {
        self.work(1)?;
        let kind = self.kind().clone();
        match kind {
            Kind::Num(value) => {
                self.bump();
                finite(value)
            }
            Kind::Name(name) => {
                self.bump();
                if *self.kind() == (Kind::LParen { call: true }) {
                    return self.call(&name);
                }
                self.name_value(&name)
            }
            Kind::Root(symbol) => {
                self.bump();
                self.enter()?;
                let operand = self.parse_postfix()?;
                self.leave();
                let value = match symbol {
                    '√' => operand.sqrt(),
                    '∛' => operand.cbrt(),
                    _ => operand.sqrt().sqrt(),
                };
                finite(value)
            }
            Kind::LParen { .. } => {
                self.bump();
                self.enter()?;
                let value = self.parse_add()?;
                self.expect_rparen()?;
                self.leave();
                Ok(value)
            }
            _ => Err(self.fail()),
        }
    }

    fn expect_rparen(&mut self) -> Result<(), CalcError> {
        if *self.kind() != Kind::RParen {
            return Err(self.fail());
        }
        self.bump();
        Ok(())
    }

    /// A call whose parenthesis is at the cursor; `name` is the function.
    fn call(&mut self, name: &str) -> Result<f64, CalcError> {
        self.bump();
        self.enter()?;
        let mut args = Vec::new();
        if *self.kind() != Kind::RParen {
            loop {
                args.push(self.parse_add()?);
                if *self.kind() != Kind::Comma {
                    break;
                }
                self.bump();
            }
        }
        self.expect_rparen()?;
        self.leave();
        self.work(1)?;
        if BUILTIN_FUNCTIONS.contains(&name) {
            builtin_call(name, &args)
        } else {
            self.custom_call(name, &args)
        }
    }

    /// Runs a custom function. Its body sees its own parameters, the user's variables and the built-ins.
    fn custom_call(&mut self, name: &str, args: &[f64]) -> Result<f64, CalcError> {
        let functions = self.ctx.functions;
        let Some(function) = functions.get(name) else {
            return Err(CalcError::with("unknown_name", name));
        };
        if function.params.len() != args.len() {
            return Err(CalcError::with("arity", name));
        }
        if self.ctx.calls >= MAX_CALLS {
            return Err(CalcError::new("too_deep"));
        }
        let scope: Vec<(String, f64)> = function
            .params
            .iter()
            .cloned()
            .zip(args.iter().copied())
            .collect();
        let toks = tokenize(&function.body, functions)?;
        self.work(toks.len() as u64)?;
        self.ctx.calls += 1;
        let value = {
            let mut body = Parser {
                src: function.body.as_str(),
                toks,
                pos: 0,
                scope: &scope,
                ctx: &mut *self.ctx,
            };
            body.parse_top()
        };
        self.ctx.calls -= 1;
        value
    }

    /// A name used as a value: parameter, then user variable, then built-in.
    fn name_value(&self, name: &str) -> Result<f64, CalcError> {
        if let Some(value) = self
            .scope
            .iter()
            .find(|entry| entry.0 == name)
            .map(|entry| entry.1)
        {
            return Ok(value);
        }
        if let Some(value) = self.ctx.vars.user.get(name) {
            return Ok(*value);
        }
        builtin_value(name, self.ctx.vars)
    }
}

fn builtin_value(name: &str, vars: &Vars) -> Result<f64, CalcError> {
    let stack = f64::from(vars.stack_size);
    let value = match name {
        "stack" => stack,
        "sb" => 27.0 * stack,
        "dub" => 54.0 * stack,
        "stack64" => 64.0,
        "stack16" => 16.0,
        "stack1" => 1.0,
        "sb64" => 1728.0,
        "sb16" => 432.0,
        "sb1" => 27.0,
        "dub64" => 3456.0,
        "dub16" => 864.0,
        "dub1" => 54.0,
        "min" => 60.0,
        "h" | "hour" => 3600.0,
        "pi" => std::f64::consts::PI,
        "e" => std::f64::consts::E,
        "ans" => vars.ans.unwrap_or(0.0),
        "beac1" => 9.0,
        "beac2" => 34.0,
        "beac3" => 83.0,
        "beac4" => 164.0,
        "x" | "y" | "z" | "health" => {
            let Some(player) = vars.player else {
                return Err(CalcError::with("no_player", name));
            };
            let index = match name {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                _ => 3,
            };
            player[index]
        }
        _ => return Err(CalcError::with("unknown_name", name)),
    };
    Ok(value)
}

fn builtin_call(name: &str, args: &[f64]) -> Result<f64, CalcError> {
    let value = match (name, args) {
        ("min", [first, rest @ ..]) => rest.iter().fold(*first, |m, v| m.min(*v)),
        ("max", [first, rest @ ..]) => rest.iter().fold(*first, |m, v| m.max(*v)),
        ("log", [x]) => x.log10(),
        ("log", [base, x]) => log_base(*base, *x),
        ("mod", [a, b]) => {
            if *b == 0.0 {
                return Err(CalcError::new("division_by_zero"));
            }
            a % b
        }
        ("gcd", [a, b]) => gcd(whole(*a)?, whole(*b)?) as f64,
        ("lcm", [a, b]) => lcm(whole(*a)?, whole(*b)?),
        ("sqrt", [x]) => x.sqrt(),
        ("cbrt", [x]) => x.cbrt(),
        ("abs", [x]) => x.abs(),
        ("floor", [x]) => x.floor(),
        ("ceil", [x]) => x.ceil(),
        ("round", [x]) => x.round(),
        ("ln", [x]) => x.ln(),
        ("log2", [x]) => x.log2(),
        ("sin", [x]) => x.sin(),
        ("cos", [x]) => x.cos(),
        ("tan", [x]) => x.tan(),
        ("asin", [x]) => x.asin(),
        ("acos", [x]) => x.acos(),
        ("atan", [x]) => x.atan(),
        _ => return Err(CalcError::with("arity", name)),
    };
    finite(value)
}

/// `log(b, x)`: exact for the common bases 10 and 2.
fn log_base(base: f64, x: f64) -> f64 {
    if base == 10.0 {
        x.log10()
    } else if base == 2.0 {
        x.log2()
    } else {
        x.ln() / base.ln()
    }
}

/// A whole number for `gcd` and `lcm`, as its absolute value.
fn whole(value: f64) -> Result<u64, CalcError> {
    let rounded = value.round();
    if !value.is_finite() || (value - rounded).abs() > 1e-6 || rounded.abs() > 1e15 {
        return Err(CalcError::with("not_a_count", num(value)));
    }
    Ok(rounded.abs() as u64)
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn lcm(a: u64, b: u64) -> f64 {
    if a == 0 || b == 0 {
        return 0.0;
    }
    ((a / gcd(a, b)) as u128 * b as u128) as f64
}

fn factorial(value: f64) -> Result<f64, CalcError> {
    if value.fract() != 0.0 || !(0.0..=MAX_FACTORIAL).contains(&value) {
        return Err(CalcError::new("factorial"));
    }
    Ok((1..=value as u32).fold(1.0, |acc, k| acc * f64::from(k)))
}

/// `base^^height`: a tower of `height` bases, height a whole number from 0 to 1000.
fn tetration(base: f64, height: f64) -> Result<f64, CalcError> {
    if height.fract() != 0.0 || !(0.0..=MAX_HEIGHT).contains(&height) {
        return Err(CalcError::new("tetration"));
    }
    let mut value = 1.0;
    for _ in 0..height as u32 {
        let next = finite(base.powf(value))?;
        if next == value {
            break;
        }
        value = next;
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::eval;
    use crate::types::*;
    use std::collections::BTreeMap;

    type Funcs = BTreeMap<String, Function>;

    fn run_with(input: &str, vars: &Vars, functions: &Funcs) -> Result<f64, CalcError> {
        eval(input, vars, functions)
    }

    fn run(input: &str) -> Result<f64, CalcError> {
        run_with(input, &Vars::default(), &Funcs::new())
    }

    fn value(input: &str) -> f64 {
        match run(input) {
            Ok(v) => v,
            Err(e) => panic!("{input:?} failed with {e:?}"),
        }
    }

    fn error(input: &str) -> CalcError {
        match run(input) {
            Ok(v) => panic!("{input:?} should fail, gave {v}"),
            Err(e) => e,
        }
    }

    fn key(input: &str) -> &'static str {
        error(input).key
    }

    fn assert_near(input: &str, expected: f64) {
        let got = value(input);
        assert!(
            (got - expected).abs() <= 1e-9 * expected.abs().max(1.0),
            "{input:?}: got {got}, want {expected}"
        );
    }

    fn func(params: &[&str], body: &str) -> Function {
        Function {
            params: params.iter().map(|p| p.to_string()).collect(),
            body: body.to_owned(),
        }
    }

    fn with_player() -> Vars {
        Vars {
            player: Some([10.0, 64.0, -5.0, 20.0]),
            ..Vars::default()
        }
    }

    #[test]
    fn binary_precedence_and_associativity() {
        assert_near("2+3*4", 14.0);
        assert_near("(2+3)*4", 20.0);
        assert_near("10-2-3", 5.0);
        assert_near("100/10/5", 2.0);
        assert_near("2*3^2", 18.0);
        assert_near("1+2*3-4/2", 5.0);
        assert_near("2--3", 5.0);
        assert_near("2*-3", -6.0);
        assert_near("2 - 3(4)", -10.0);
    }

    #[test]
    fn unary_and_power_precedence() {
        assert_near("-2^2", -4.0);
        assert_near("−2^2", -4.0);
        assert_near("2^3^2", 512.0);
        assert_near("2^-1", 0.5);
        assert_near("-2^-2", -0.25);
        assert_near("(-2)^3", -8.0);
        assert_near("2^--1", 2.0);
        assert_near("2^3!", 64.0);
    }

    #[test]
    fn modulo_follows_the_dividend() {
        assert_near("-7#3", -1.0);
        assert_near("7#-3", 1.0);
        assert_near("5.5#2", 1.5);
        assert_near("mod(7,3)", 1.0);
        assert_eq!(key("5#0"), "division_by_zero");
        assert_eq!(key("mod(5,0)"), "division_by_zero");
    }

    #[test]
    fn division_and_multiplication_symbols() {
        assert_near("2×3", 6.0);
        assert_near("2∙3", 6.0);
        assert_near("2·3", 6.0);
        assert_near("6÷3", 2.0);
        assert_near("6:3", 2.0);
        assert_near("5−2", 3.0);
        assert_near("5–2", 3.0);
        assert_near("2 × (3 ÷ 1)", 6.0);
        assert_eq!(key("1/0"), "division_by_zero");
        assert_eq!(key("0/0"), "division_by_zero");
    }

    #[test]
    fn percent_and_factorial() {
        assert_near("50%", 0.5);
        assert_near("50%%", 0.005);
        assert_near("200%*3", 6.0);
        assert_near("5!", 120.0);
        assert_near("5 !", 120.0);
        assert_near("0!", 1.0);
        assert_near("3!!", 720.0);
        assert_near("22!", 1124000727777607680000.0);
        assert_near("170!", 7.257415615307994e306);
        assert_eq!(key("171!"), "factorial");
        assert_eq!(key("2.5!"), "factorial");
        assert_eq!(key("(-1)!"), "factorial");
    }

    #[test]
    fn tetration_heights() {
        assert_near("2^^3", 16.0);
        assert_near("2^^4", 65536.0);
        assert_near("2^^0", 1.0);
        assert_near("2^^1", 2.0);
        assert_near("0^^2", 1.0);
        assert_near("0^^3", 0.0);
        assert_near("(-2)^^2", 0.25);
        assert_near("1^^1000", 1.0);
        assert_eq!(key("2^^5"), "not_finite");
        assert_eq!(key("2^^1001"), "tetration");
        assert_eq!(key("2^^1.5"), "tetration");
        assert_eq!(key("2^^-1"), "tetration");
    }

    #[test]
    fn roots_bind_to_the_next_operand() {
        assert_near("√9", 3.0);
        assert_near("√9+1", 4.0);
        assert_near("∛27", 3.0);
        assert_near("∜16", 2.0);
        assert_near("√9^2", 9.0);
        assert_near("2√9", 6.0);
        assert_near("√9!", 362880f64.sqrt());
        assert_near("-√4", -2.0);
        assert_eq!(key("√(-4)"), "not_finite");
        assert_eq!(key("√-4"), "syntax");
    }

    #[test]
    fn implicit_multiplication() {
        assert_near("3(4+1)", 15.0);
        assert_near("(1+1)(2+2)", 8.0);
        assert_near("2 (3)", 6.0);
        assert_near("2stack", 128.0);
        assert_near("2 pi", 2.0 * std::f64::consts::PI);
        assert_near("pi(2)", 2.0 * std::f64::consts::PI);
        assert_near("2 e", 2.0 * std::f64::consts::E);
        assert_near("2max(1,2)", 4.0);
        assert_eq!(key("2 3"), "syntax");
        assert_eq!(key("(1)2"), "syntax");
        assert_eq!(key("pi pi"), "syntax");
        assert_eq!(key("2dbl"), "unknown_name");
    }

    #[test]
    fn number_forms() {
        assert_near("12", 12.0);
        assert_near("1.5", 1.5);
        assert_near(".5", 0.5);
        assert_near("1_000_000", 1e6);
        assert_near("2e3", 2000.0);
        assert_near("2E-3", 0.002);
        assert_near("2e+3", 2000.0);
        assert_near("2e", 2.0 * std::f64::consts::E);
        assert_near("1e3k", 1e6);
        assert_eq!(key("1e400"), "not_finite");
        assert_eq!(key("1.5.5"), "syntax");
        assert_eq!(key("2."), "syntax");
    }

    #[test]
    fn thousands_commas_outside_calls() {
        assert_near("1,000,000", 1e6);
        assert_near("1,000.5", 1000.5);
        assert_near("0,500", 500.0);
        assert_near("1,000,000,000", 1e9);
        assert_near("(1,000)", 1000.0);
        assert_near("max((1,000),2)", 1000.0);
        assert_eq!(key("1,00"), "syntax");
        assert_eq!(key("1,0000"), "syntax");
        assert_eq!(key("2,3"), "syntax");
    }

    #[test]
    fn commas_inside_calls_separate_arguments() {
        assert_near("max(1,000)", 1.0);
        assert_near("max(1,000,000)", 1.0);
        assert_near("min(1,000)", 0.0);
        assert_near("max(1,2,3)", 3.0);
        assert_near("log(10,1000)", 3.0);
        assert_eq!(key("sqrt(1,2)"), "arity");
    }

    #[test]
    fn k_and_m_suffixes() {
        assert_near("5k", 5000.0);
        assert_near("2m", 2_000_000.0);
        assert_near("2min", 120.0);
        assert_near("2h", 7200.0);
        assert_near("2hour", 7200.0);
        assert_near("1,000k", 1e6);
        assert_near("1.5k", 1500.0);
        assert_eq!(key("2mm"), "unknown_name");
        assert_eq!(key("2km"), "unknown_name");
        assert_eq!(key("3k2"), "unknown_name");
    }

    #[test]
    fn built_in_variables_follow_stack_size() {
        let at = |size: u32, input: &str| {
            run_with(
                input,
                &Vars {
                    stack_size: size,
                    ..Vars::default()
                },
                &Funcs::new(),
            )
        };
        assert_eq!(at(64, "stack"), Ok(64.0));
        assert_eq!(at(64, "sb"), Ok(1728.0));
        assert_eq!(at(64, "dub"), Ok(3456.0));
        assert_eq!(at(16, "stack"), Ok(16.0));
        assert_eq!(at(16, "sb"), Ok(432.0));
        assert_eq!(at(16, "dub"), Ok(864.0));
        assert_eq!(at(1, "sb"), Ok(27.0));
        assert_eq!(at(1, "dub"), Ok(54.0));
        assert_eq!(at(16, "sb64"), Ok(1728.0));
        assert_eq!(at(64, "dub1"), Ok(54.0));
        assert_eq!(at(64, "stack1"), Ok(1.0));
        assert_eq!(at(1, "stack16"), Ok(16.0));
    }

    #[test]
    fn fixed_built_in_constants() {
        assert_near("min", 60.0);
        assert_near("h", 3600.0);
        assert_near("hour", 3600.0);
        assert_near("pi", std::f64::consts::PI);
        assert_near("e", std::f64::consts::E);
        assert_near("beac1", 9.0);
        assert_near("beac2", 34.0);
        assert_near("beac3", 83.0);
        assert_near("beac4", 164.0);
        assert_near("ans", 0.0);
        let vars = Vars {
            ans: Some(7.0),
            ..Vars::default()
        };
        assert_eq!(run_with("ans*2", &vars, &Funcs::new()), Ok(14.0));
    }

    #[test]
    fn player_position_and_health() {
        let vars = with_player();
        assert_eq!(run_with("x+y+z", &vars, &Funcs::new()), Ok(69.0));
        assert_eq!(run_with("health", &vars, &Funcs::new()), Ok(20.0));
        assert_eq!(run_with("2x", &vars, &Funcs::new()), Ok(20.0));
        assert_eq!(run_with("x(2)", &vars, &Funcs::new()), Ok(20.0));
        assert_eq!(key("x"), "no_player");
        assert_eq!(error("health").args, vec!["health".to_owned()]);
    }

    #[test]
    fn user_variables_and_parameters() {
        let mut vars = Vars::default();
        vars.user.insert("k".to_owned(), 3.0);
        vars.user.insert("min".to_owned(), 5.0);
        assert_eq!(run_with("k*2", &vars, &Funcs::new()), Ok(6.0));
        assert_eq!(run_with("2 k", &vars, &Funcs::new()), Ok(6.0));
        assert_eq!(run_with("2k", &vars, &Funcs::new()), Ok(2000.0));
        assert_eq!(run_with("min*2", &vars, &Funcs::new()), Ok(10.0));

        let mut functions = Funcs::new();
        functions.insert("p".to_owned(), func(&["k"], "k*2"));
        assert_eq!(run_with("p(1)", &vars, &functions), Ok(2.0));
    }

    #[test]
    fn built_in_functions() {
        assert_near("sqrt(16)", 4.0);
        assert_near("cbrt(-8)", -2.0);
        assert_near("abs(-3)", 3.0);
        assert_near("floor(2.7)", 2.0);
        assert_near("ceil(2.1)", 3.0);
        assert_near("round(2.5)", 3.0);
        assert_near("round(-2.5)", -3.0);
        assert_near("ln(e)", 1.0);
        assert_near("log(1000)", 3.0);
        assert_near("log(10,1000)", 3.0);
        assert_near("log2(8)", 3.0);
        assert_near("log(2,8)", 3.0);
        assert_near("sin(0)", 0.0);
        assert_near("cos(0)", 1.0);
        assert_near("tan(0)", 0.0);
        assert_near("asin(1)", std::f64::consts::FRAC_PI_2);
        assert_near("acos(1)", 0.0);
        assert_near("atan(1)", std::f64::consts::FRAC_PI_4);
        assert_near("min(3,1,2)", 1.0);
        assert_near("max(3,1,2)", 3.0);
        assert_near("max(-5)", -5.0);
        assert_near("gcd(12,18)", 6.0);
        assert_near("gcd(-12,18)", 6.0);
        assert_near("gcd(0,5)", 5.0);
        assert_near("lcm(4,6)", 12.0);
        assert_near("lcm(0,5)", 0.0);
        assert_eq!(key("gcd(1.5,2)"), "not_a_count");
    }

    #[test]
    fn wrong_argument_counts() {
        for input in [
            "sqrt()",
            "sqrt(1,2)",
            "mod(1)",
            "min()",
            "log(1,2,3)",
            "gcd(1)",
            "atan(1,2)",
        ] {
            assert_eq!(key(input), "arity", "{input}");
        }
    }

    #[test]
    fn domain_and_overflow_errors() {
        assert_eq!(key("10^400"), "not_finite");
        assert_eq!(key("2^1024"), "not_finite");
        assert_eq!(key("sqrt(-1)"), "not_finite");
        assert_eq!(key("ln(0)"), "not_finite");
        assert_eq!(key("(-8)^(1/3)"), "not_finite");
        assert_eq!(key("1e308*10"), "not_finite");
        assert_eq!(key("170!*170"), "not_finite");
    }

    #[test]
    fn unknown_names_are_reported_by_name() {
        assert_eq!(error("foo").args, vec!["foo".to_owned()]);
        assert_eq!(error("foo(2)").args, vec!["foo".to_owned()]);
        assert_eq!(key("Pi"), "unknown_name");
        assert_eq!(key("PI"), "unknown_name");
    }

    #[test]
    fn syntax_errors_quote_the_text_near_them() {
        assert_eq!(error("1 + ?").args, vec!["?".to_owned()]);
        assert_eq!(error("2 3").args, vec!["3".to_owned()]);
        assert_eq!(error("1 + π").args, vec!["π".to_owned()]);
        assert_eq!(error("1+").args, vec!["1+".to_owned()]);
        assert_eq!(key(""), "syntax");
        assert_eq!(key("   "), "syntax");
        assert_eq!(key("*2"), "syntax");
        assert_eq!(key("(1"), "syntax");
        assert_eq!(key("1)"), "syntax");
        assert_eq!(key("1 +"), "syntax");
        assert_eq!(key("(1,2)"), "syntax");
    }

    #[test]
    fn long_syntax_errors_cut_to_twelve_characters() {
        let input = format!("1 + {}", "é".repeat(17));
        assert_eq!(error(&input).args, vec!["é".repeat(12)]);
        let input = format!("1 + {}", "€".repeat(20));
        assert_eq!(error(&input).args, vec!["€".repeat(12)]);
    }

    #[test]
    fn unicode_input_never_panics() {
        assert_eq!(key("2 × ü"), "syntax");
        assert_eq!(key("x²"), "syntax");
        assert_eq!(key("é(2)"), "syntax");
        assert_eq!(key(&"é".repeat(1001)), "too_long");
        assert_eq!(key(&"é".repeat(1000)), "syntax");
    }

    #[test]
    fn input_length_limit() {
        assert_near(
            &"1+"
                .repeat(499)
                .chars()
                .chain("1".chars())
                .collect::<String>(),
            500.0,
        );
        assert_eq!(key(&format!("{}1", "1+".repeat(500))), "too_long");
    }

    #[test]
    fn nesting_limit() {
        assert_near(&format!("{}1{}", "(".repeat(64), ")".repeat(64)), 1.0);
        assert_eq!(
            key(&format!("{}1{}", "(".repeat(65), ")".repeat(65))),
            "too_deep"
        );
        assert_near(&format!("{}1", "-".repeat(64)), 1.0);
        assert_eq!(key(&format!("{}1", "-".repeat(65))), "too_deep");
        assert_eq!(key(&format!("{}1", "-".repeat(999))), "too_deep");
        assert_eq!(key(&"(".repeat(500)), "too_deep");
        assert_near(&format!("{}1", "1^".repeat(64)), 1.0);
        assert_eq!(key(&format!("{}1", "1^".repeat(65))), "too_deep");
        assert_eq!(key(&format!("{}4", "√".repeat(65))), "too_deep");
        assert_eq!(key(&format!("{}1", "max(".repeat(65))), "too_deep");
        assert_near(&format!("{}1{}", "sqrt(".repeat(64), ")".repeat(64)), 1.0);
    }

    #[test]
    fn deep_input_fits_a_small_thread_stack() {
        let inputs = [
            format!("{}1{}", "(".repeat(64), ")".repeat(64)),
            format!("{}1", "-".repeat(999)),
            format!("{}4", "√".repeat(999)),
            format!("{}1", "1^".repeat(999)),
            format!("{}1", "max(".repeat(999)),
            "(".repeat(500),
        ];
        let handle = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || {
                inputs
                    .iter()
                    .map(|input| run(input).is_ok())
                    .collect::<Vec<bool>>()
            })
            .expect("thread");
        let results = handle.join().expect("no panic, no overflow");
        assert_eq!(results, vec![true, false, false, false, false, false]);
    }

    #[test]
    fn custom_functions_take_their_parameters() {
        let mut functions = Funcs::new();
        functions.insert("dbl".to_owned(), func(&["a"], "a*2"));
        functions.insert("g".to_owned(), func(&["b"], "a+b"));
        functions.insert("h".to_owned(), func(&["a"], "g(a)"));
        functions.insert("nul".to_owned(), func(&[], "x*2"));
        functions.insert("sqrt".to_owned(), func(&["a"], "100"));
        let vars = with_player();
        let eval_f = |input: &str| run_with(input, &vars, &functions);

        assert_eq!(eval_f("dbl(3)"), Ok(6.0));
        assert_eq!(eval_f("dbl(dbl(2))"), Ok(8.0));
        assert_eq!(eval_f("2dbl(3)"), Ok(12.0));
        assert_eq!(eval_f("nul()"), Ok(20.0));
        assert_eq!(eval_f("sqrt(4)"), Ok(2.0));
        assert_eq!(eval_f("dbl(1,2)").map_err(|e| e.key), Err("arity"));
        assert_eq!(eval_f("dbl(1,000)").map_err(|e| e.key), Err("arity"));
        assert_eq!(eval_f("dbl").map_err(|e| e.key), Err("unknown_name"));
        assert_eq!(eval_f("h(5)").map_err(|e| e.key), Err("unknown_name"));
        assert_eq!(eval_f("g(2)").map_err(|e| e.key), Err("unknown_name"));
    }

    #[test]
    fn custom_bodies_see_user_variables() {
        let mut vars = Vars::default();
        vars.user.insert("k".to_owned(), 10.0);
        let mut functions = Funcs::new();
        functions.insert("g".to_owned(), func(&["b"], "b+k"));
        assert_eq!(run_with("g(1)", &vars, &functions), Ok(11.0));
    }

    #[test]
    fn custom_call_depth_is_limited() {
        let chain = |n: usize| {
            let mut functions = Funcs::new();
            for k in 1..n {
                functions.insert(format!("f{k}"), func(&["a"], &format!("f{}(a)", k + 1)));
            }
            functions.insert(format!("f{n}"), func(&["a"], "a"));
            functions
        };
        assert_eq!(run_with("f1(7)", &Vars::default(), &chain(16)), Ok(7.0));
        assert_eq!(
            run_with("f1(7)", &Vars::default(), &chain(17)).map_err(|e| e.key),
            Err("too_deep")
        );

        let mut recursive = Funcs::new();
        recursive.insert("r".to_owned(), func(&["a"], "r(a)"));
        assert_eq!(
            run_with("r(1)", &Vars::default(), &recursive).map_err(|e| e.key),
            Err("too_deep")
        );
    }

    #[test]
    fn exponential_custom_calls_stop_on_the_work_limit() {
        let mut layers = Funcs::new();
        for k in 1..16 {
            layers.insert(
                format!("l{k}"),
                func(&["a"], &format!("l{0}(a)+l{0}(a)", k + 1)),
            );
        }
        layers.insert("l16".to_owned(), func(&["a"], "a"));
        assert_eq!(run_with("l16(1)", &Vars::default(), &layers), Ok(1.0));
        assert_eq!(
            run_with("l1(1)", &Vars::default(), &layers).map_err(|e| e.key),
            Err("too_deep")
        );

        let mut small = Funcs::new();
        small.insert("l1".to_owned(), func(&["a"], "l2(a)+l2(a)"));
        small.insert("l2".to_owned(), func(&["a"], "l3(a)+l3(a)"));
        small.insert("l3".to_owned(), func(&["a"], "a"));
        assert_eq!(run_with("l1(3)", &Vars::default(), &small), Ok(12.0));
    }

    #[test]
    fn hostile_inputs_never_panic() {
        let pieces = [
            "(", ")", "[", "]", ",", ".", "e", "E", "+", "-", "−", "*", "/", "#", "^", "^^", "!",
            "%", "√", "∛", "∜", "k", "m", "_", "1", "0", "é", "€", "x", "sqrt", "max", " ", "\t",
            "'", "\"", "\u{0}", "😀", "∞",
        ];
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..3000 {
            let mut input = String::new();
            for _ in 0..(seed % 12) {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                input.push_str(pieces[(seed % pieces.len() as u64) as usize]);
            }
            let _ = run(&input);
        }
    }

    #[test]
    fn default_stack_size_is_64() {
        assert_eq!(Vars::default().stack_size, 64);
        assert_near("stack", 64.0);
    }
}
