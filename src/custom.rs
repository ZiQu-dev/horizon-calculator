//! Saved custom functions and variables, and their file format.
//!
//! One entry per line: `fn name(a,b)=body` and `var name=1.5`. `#` starts a comment.
//! Bodies are stored without the `[param]` brackets: `[numBlocks]*9` is stored as `(numBlocks)*9`.

use crate::types::*;
use std::collections::BTreeMap;

/// Most entries (functions and variables together).
const MAX_ENTRIES: usize = 200;
/// Longest stored body, in chars.
const MAX_BODY: usize = 500;
/// Longest name, in chars.
const MAX_NAME: usize = 32;

/// Built-in names a saved entry may not take.
const RESERVED: &[&str] = &[
    "stack", "sb", "dub", "stack64", "stack16", "stack1", "sb64", "sb16", "sb1", "dub64", "dub16",
    "dub1", "min", "h", "hour", "pi", "e", "x", "y", "z", "health", "ans", "beac1", "beac2",
    "beac3", "beac4", "sqrt", "cbrt", "abs", "floor", "ceil", "round", "ln", "log", "log2", "sin",
    "cos", "tan", "asin", "acos", "atan", "max", "mod", "gcd", "lcm",
];

/// The player's saved functions and variables.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    pub functions: BTreeMap<String, Function>,
    pub vars: BTreeMap<String, f64>,
}

impl Store {
    /// Reads a saved file. Bad lines, comments and entries over the limits are skipped.
    pub fn parse(text: &str) -> Store {
        let mut store = Store::default();
        for raw in text.split('\n') {
            let line = raw.trim();
            if let Some(rest) = keyword(line, "fn") {
                if let Some((name, function)) = parse_function(rest) {
                    let _ = store.place_function(&name, function);
                }
            } else if let Some(rest) = keyword(line, "var")
                && let Some((name, value)) = parse_var(rest)
            {
                let _ = store.place_var(&name, value);
            }
        }
        store
    }

    /// Writes the file: functions first, then variables, each line ending in `\n`.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for (name, function) in &self.functions {
            out.push_str("fn ");
            out.push_str(name);
            out.push('(');
            out.push_str(&function.params.join(","));
            out.push_str(")=");
            out.push_str(&function.body);
            out.push('\n');
        }
        for (name, value) in &self.vars {
            out.push_str(&format!("var {name}={value}\n"));
        }
        out
    }

    /// Saves a function. `body` uses `[param]` for parameters; the stored body has brackets removed.
    pub fn add_function(&mut self, name: &str, body: &str) -> Result<(), CalcError> {
        check_name(name)?;
        let (stored, params) = bracket_params(body)?;
        self.place_function(
            name,
            Function {
                params,
                body: stored,
            },
        )
    }

    /// Saves a variable. Non-finite values are refused.
    pub fn set_var(&mut self, name: &str, value: f64) -> Result<(), CalcError> {
        check_name(name)?;
        if !value.is_finite() {
            return Err(CalcError::new("not_finite"));
        }
        self.place_var(name, value)
    }

    /// Removes a function and/or variable named `name`, or `name(...)`. Returns whether one was removed.
    pub fn remove(&mut self, name: &str) -> bool {
        let name = name.trim();
        let base = match name.find('(') {
            Some(open) => {
                if !name.ends_with(')') {
                    return false;
                }
                name[..open].trim()
            }
            None => name,
        };
        if !valid_name(base) {
            return false;
        }
        let function = self.functions.remove(base).is_some();
        let var = self.vars.remove(base).is_some();
        function || var
    }

    fn place_function(&mut self, name: &str, function: Function) -> Result<(), CalcError> {
        self.make_room(name)?;
        self.functions.insert(name.to_owned(), function);
        Ok(())
    }

    fn place_var(&mut self, name: &str, value: f64) -> Result<(), CalcError> {
        self.make_room(name)?;
        self.vars.insert(name.to_owned(), value);
        Ok(())
    }

    /// Clears `name` from both maps so it is only ever one kind. Fails only for a new name over the limit.
    fn make_room(&mut self, name: &str) -> Result<(), CalcError> {
        let exists = self.functions.contains_key(name) || self.vars.contains_key(name);
        if !exists && self.functions.len() + self.vars.len() >= MAX_ENTRIES {
            return Err(CalcError::new("too_many"));
        }
        self.functions.remove(name);
        self.vars.remove(name);
        Ok(())
    }
}

fn bad_body() -> CalcError {
    CalcError::new("bad_body")
}

fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some((&first, rest)) = bytes.split_first() else {
        return false;
    };
    bytes.len() <= MAX_NAME
        && (first.is_ascii_alphabetic() || first == b'_')
        && rest.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

/// The name rule, plus: built-in words are refused.
fn check_name(name: &str) -> Result<(), CalcError> {
    if !valid_name(name) || RESERVED.contains(&name) {
        return Err(CalcError::with("bad_name", name));
    }
    Ok(())
}

/// A stored body must be non-empty, short, on one line and free of brackets.
fn check_stored(body: &str) -> Result<(), CalcError> {
    if body.is_empty() || body.chars().count() > MAX_BODY || body.contains(['[', ']', '\n', '\r']) {
        return Err(bad_body());
    }
    Ok(())
}

/// Turns the player's body (`[a]` for parameters) into the stored body and its parameters.
fn bracket_params(raw: &str) -> Result<(String, Vec<String>), CalcError> {
    if raw.contains(['\n', '\r']) || raw.chars().count() > MAX_BODY {
        return Err(bad_body());
    }
    let body = raw.trim();
    if body.is_empty() {
        return Err(bad_body());
    }
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::new();
    let mut params: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            ']' => return Err(bad_body()),
            '[' => {
                let mut end = i + 1;
                while end < chars.len() && chars[end] != ']' && chars[end] != '[' {
                    end += 1;
                }
                if end >= chars.len() || chars[end] == '[' || end == i + 1 {
                    return Err(bad_body());
                }
                let name: String = chars[i + 1..end].iter().collect();
                check_name(&name)?;
                // `name(` would read as a call, so keep it a product.
                if ends_in_name(&out) {
                    out.push('*');
                }
                out.push('(');
                out.push_str(&name);
                out.push(')');
                if !params.contains(&name) {
                    params.push(name);
                }
                i = end + 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    check_stored(&out)?;
    Ok((out, params))
}

/// True when the text ends in a word with a letter or `_` (a name, not just digits).
fn ends_in_name(out: &str) -> bool {
    let run = out
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .next()
        .unwrap_or("");
    run.bytes().any(|b| !b.is_ascii_digit())
}

/// The rest of a line after a keyword that must be followed by a space.
fn keyword<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(word)?;
    rest.starts_with(char::is_whitespace)
        .then(|| rest.trim_start())
}

/// `name(a,b)=body`, the text after `fn `.
fn parse_function(rest: &str) -> Option<(String, Function)> {
    let open = rest.find('(')?;
    let name = rest[..open].trim();
    let after = &rest[open + 1..];
    let close = after.find(')')?;
    let params_text = &after[..close];
    let body = after[close + 1..].trim_start().strip_prefix('=')?.trim();
    check_name(name).ok()?;
    let mut params: Vec<String> = Vec::new();
    if !params_text.trim().is_empty() {
        for param in params_text.split(',') {
            let param = param.trim();
            check_name(param).ok()?;
            if params.iter().any(|p| p == param) {
                return None;
            }
            params.push(param.to_owned());
        }
    }
    check_stored(body).ok()?;
    Some((
        name.to_owned(),
        Function {
            params,
            body: body.to_owned(),
        },
    ))
}

/// `name=1.5`, the text after `var `.
fn parse_var(rest: &str) -> Option<(String, f64)> {
    let (name, value) = rest.split_once('=')?;
    let name = name.trim();
    check_name(name).ok()?;
    let value: f64 = value.trim().parse().ok()?;
    value.is_finite().then(|| (name.to_owned(), value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn func(params: &[&str], body: &str) -> Function {
        Function {
            params: params.iter().map(|p| p.to_string()).collect(),
            body: body.to_owned(),
        }
    }

    fn bad_name(name: &str) -> CalcError {
        CalcError::with("bad_name", name)
    }

    #[test]
    fn bracket_parameter_is_stored_with_parentheses() {
        let mut store = Store::default();
        store.add_function("blocks", "[numBlocks]*9").unwrap();
        assert_eq!(
            store.functions["blocks"],
            func(&["numBlocks"], "(numBlocks)*9")
        );
    }

    #[test]
    fn parameters_keep_first_appearance_order_and_repeats_merge() {
        let mut store = Store::default();
        store.add_function("f", "[b]*[a]+[b]").unwrap();
        assert_eq!(store.functions["f"], func(&["b", "a"], "(b)*(a)+(b)"));
    }

    #[test]
    fn glue_keeps_meaning() {
        let mut store = Store::default();
        store.add_function("names", "abc[a]").unwrap();
        store.add_function("digits", "2[a]").unwrap();
        store.add_function("pair", "[a][b]").unwrap();
        assert_eq!(store.functions["names"].body, "abc*(a)");
        assert_eq!(store.functions["digits"].body, "2(a)");
        assert_eq!(store.functions["pair"].body, "(a)(b)");
    }

    #[test]
    fn broken_brackets_are_bad_bodies() {
        let mut store = Store::default();
        for body in ["[]", "[a", "a]", "[a[b]]", "[a]]", "   ", ""] {
            assert_eq!(
                store.add_function("f", body),
                Err(bad_body()),
                "body {body:?}"
            );
        }
        assert!(store.functions.is_empty());
    }

    #[test]
    fn bad_parameter_names_are_refused() {
        let mut store = Store::default();
        assert_eq!(store.add_function("f", "[1x]"), Err(bad_name("1x")));
        assert_eq!(store.add_function("f", "[sqrt]"), Err(bad_name("sqrt")));
        assert_eq!(store.add_function("f", "[a b]"), Err(bad_name("a b")));
    }

    #[test]
    fn body_limits_and_line_breaks() {
        let mut store = Store::default();
        assert_eq!(store.add_function("f", "a\nb"), Err(bad_body()));
        assert_eq!(store.add_function("f", "a\rb"), Err(bad_body()));
        assert_eq!(store.add_function("f", &"a".repeat(501)), Err(bad_body()));
        store.add_function("ok", &"a".repeat(500)).unwrap();
        assert_eq!(store.functions["ok"].body.len(), 500);
        // The stored form grows by a `*`, so it no longer fits.
        let grown = format!("{}[a]", "a".repeat(497));
        assert_eq!(store.add_function("g", &grown), Err(bad_body()));
    }

    #[test]
    fn names_follow_the_rule() {
        let mut store = Store::default();
        let long = "a".repeat(33);
        for name in ["", "1a", "a-b", "é", "a b", long.as_str()] {
            assert_eq!(
                store.set_var(name, 1.0),
                Err(bad_name(name)),
                "name {name:?}"
            );
        }
        for name in ["stack", "lcm", "x", "pi", "min"] {
            assert_eq!(store.add_function(name, "1"), Err(bad_name(name)));
            assert_eq!(store.set_var(name, 1.0), Err(bad_name(name)));
        }
        store.set_var("_x", 1.0).unwrap();
        store.set_var(&"a".repeat(32), 1.0).unwrap();
        assert_eq!(store.vars.len(), 2);
    }

    #[test]
    fn non_finite_values_are_refused() {
        let mut store = Store::default();
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(store.set_var("v", value), Err(CalcError::new("not_finite")));
        }
        assert!(store.vars.is_empty());
    }

    #[test]
    fn failed_add_leaves_the_old_entry() {
        let mut store = Store::default();
        store.add_function("f", "[a]").unwrap();
        assert!(store.add_function("f", "").is_err());
        assert_eq!(store.functions["f"], func(&["a"], "(a)"));
    }

    #[test]
    fn a_name_is_a_function_or_a_variable_not_both() {
        let mut store = Store::default();
        store.add_function("f", "1").unwrap();
        store.set_var("f", 2.0).unwrap();
        assert!(store.functions.is_empty());
        assert_eq!(store.vars["f"], 2.0);
        store.add_function("f", "3").unwrap();
        assert!(store.vars.is_empty());
        assert_eq!(store.functions["f"].body, "3");
    }

    #[test]
    fn limit_of_200_entries_with_replacement_allowed() {
        let mut store = Store::default();
        for i in 0..200 {
            store.set_var(&format!("v{i}"), i as f64).unwrap();
        }
        assert_eq!(store.set_var("extra", 1.0), Err(CalcError::new("too_many")));
        assert_eq!(
            store.add_function("extra", "1"),
            Err(CalcError::new("too_many"))
        );
        store.set_var("v5", 2.0).unwrap();
        store.add_function("v7", "[a]").unwrap();
        assert_eq!(store.functions.len() + store.vars.len(), 200);
        assert_eq!(store.vars["v5"], 2.0);
        assert!(store.functions.contains_key("v7"));
    }

    #[test]
    fn serialize_writes_the_documented_lines() {
        let mut store = Store::default();
        store.add_function("area", "[w]*[d]").unwrap();
        store.set_var("limit", 1.5).unwrap();
        assert_eq!(store.serialize(), "fn area(w,d)=(w)*(d)\nvar limit=1.5\n");
        assert_eq!(Store::default().serialize(), "");
    }

    #[test]
    fn round_trip_keeps_values_exactly() {
        let mut store = Store::default();
        let values = [
            1e20,
            1e-7,
            0.1 + 0.2,
            f64::MAX,
            f64::MIN_POSITIVE,
            -2.5e-300,
            -0.0,
            123456.789,
        ];
        for (i, value) in values.iter().enumerate() {
            store.set_var(&format!("v{i}"), *value).unwrap();
        }
        let back = Store::parse(&store.serialize());
        assert_eq!(back, store);
        for (i, value) in values.iter().enumerate() {
            assert_eq!(back.vars[&format!("v{i}")].to_bits(), value.to_bits());
        }
    }

    #[test]
    fn round_trip_keeps_odd_bodies() {
        let mut store = Store::default();
        store.add_function("g", "([a]=2)*(b)").unwrap();
        store.add_function("hh", "x(1)").unwrap();
        let text = store.serialize();
        assert_eq!(text, "fn g(a)=((a)=2)*(b)\nfn hh()=x(1)\n");
        assert_eq!(Store::parse(&text), store);
    }

    #[test]
    fn parse_skips_hostile_lines_and_keeps_good_ones() {
        let text = "# comment\n\
            fn stack(x)=x\n\
            fn ok(a)=a*2\n\
            fnord(a)=1\n\
            fn bad(a,a)=a\n\
            fn empty(a)=\n\
            fn br(a)=[a]\n\
            fn nan_name(1a)=1\n\
            var pi=3\n\
            var nanv=NaN\n\
            var inf=inf\n\
            var ok2=1_000\n\
            var  spaced = 2.5   \n\
            var v=1e400\n\
            garbage line\n\
              var tabbed\t=4\n\
            fn ok(a)=a*3\n";
        let store = Store::parse(text);
        let mut functions = BTreeMap::new();
        functions.insert("ok".to_owned(), func(&["a"], "a*3"));
        let mut vars = BTreeMap::new();
        vars.insert("spaced".to_owned(), 2.5);
        vars.insert("tabbed".to_owned(), 4.0);
        assert_eq!(store, Store { functions, vars });
    }

    #[test]
    fn parse_accepts_crlf_and_later_lines_replace_earlier_kind() {
        let store = Store::parse("var a=1\r\nfn f(n)=n+1\r\n");
        assert_eq!(store.vars["a"], 1.0);
        assert_eq!(store.functions["f"], func(&["n"], "n+1"));
        let replaced = Store::parse("fn a(x)=x\nvar a=2");
        assert!(replaced.functions.is_empty());
        assert_eq!(replaced.vars["a"], 2.0);
    }

    #[test]
    fn parse_keeps_the_first_200_entries() {
        let text: String = (0..250).map(|i| format!("var v{i}=1\n")).collect();
        let store = Store::parse(&text);
        assert_eq!(store.vars.len(), 200);
        assert!(store.vars.contains_key("v199"));
        assert!(!store.vars.contains_key("v200"));
    }

    #[test]
    fn parse_survives_huge_and_odd_input() {
        assert_eq!(
            Store::parse(&format!("var a={}", "9".repeat(10_000))),
            Store::default()
        );
        assert_eq!(
            Store::parse(&format!("fn f(a)={}", "a".repeat(100_000))),
            Store::default()
        );
        assert_eq!(Store::parse("\0\u{1F600}fn ü(a)=1\u{0}"), Store::default());
        assert_eq!(
            Store::parse("fn f(,)=1\nfn g(a,)=1\nvar =1\nvar a=\n"),
            Store::default()
        );
    }

    #[test]
    fn remove_accepts_name_and_call_form() {
        let mut store = Store::parse("fn f(a,b)=a+b\nvar xx=1\n");
        assert!(!store.remove("f("));
        assert!(!store.remove("bad name"));
        assert!(!store.remove("ü"));
        assert!(!store.remove("pi"));
        assert!(!store.remove(""));
        assert!(store.remove("f(a,b)"));
        assert!(!store.remove("f"));
        assert!(store.remove("  xx  "));
        assert_eq!(store, Store::default());
    }

    #[test]
    fn random_hostile_files_never_panic_and_round_trip() {
        // Deterministic LCG; fragments mix valid and broken pieces.
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = move |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let fragments = [
            "fn ",
            "var ",
            "f",
            "g",
            "x",
            "1",
            "2.5",
            "-",
            "=",
            "(",
            ")",
            "[",
            "]",
            ",",
            "#",
            " ",
            "\t",
            "\r",
            "a_1",
            "stack",
            "e",
            "NaN",
            "9e999",
            "é",
            "*",
            "\0",
            "pi",
            "abcdefghij",
        ];
        for _ in 0..3000 {
            let mut text = String::new();
            for _ in 0..next(12) {
                for _ in 0..next(10) {
                    text.push_str(fragments[next(fragments.len())]);
                }
                text.push('\n');
            }
            let store = Store::parse(&text);
            assert!(store.functions.len() + store.vars.len() <= 200);
            for (name, f) in &store.functions {
                assert!(valid_name(name) && !RESERVED.contains(&name.as_str()));
                assert!(check_stored(&f.body).is_ok());
            }
            assert_eq!(Store::parse(&store.serialize()), store, "input {text:?}");
        }
    }
}
