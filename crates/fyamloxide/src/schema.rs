// SPDX-FileCopyrightText: 2026 Progmasoft <support@progmasoft.com>
// SPDX-FileCopyrightText: 2026 Canonique <contact@canonique.co>
// SPDX-License-Identifier: MIT

//! The types of plain scalars, by the schemas of YAML 1.2 and 1.1.

/// Which values a plain scalar without a tag can be. A quoted or block scalar
/// is a string under every schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Schema {
    /// The core schema of YAML 1.2: `null`, `~` and nothing are null; `true`
    /// and `false` in three spellings are bools; decimal, `0o` and `0x`
    /// integers; decimal floats, `.inf` and `.nan`.
    #[default]
    Core,
    /// The JSON schema of YAML 1.2: `null`, `true`, `false` and numbers as
    /// JSON writes them. Unlike the specification, which refuses every other
    /// plain scalar, anything else is a string.
    Json,
    /// The failsafe schema of YAML 1.2: every scalar is a string.
    Failsafe,
    /// The types of YAML 1.1: also `yes`, `no`, `on` and `off` as bools,
    /// binary, octal (`017`) and base 60 numbers, and `_` between digits. The
    /// text is read by the rules of YAML 1.1 too.
    Yaml11,
}

/// The value of a scalar under a schema.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scalar<'a> {
    /// Null.
    Null,
    /// A bool.
    Bool(bool),
    /// An integer. One that does not fit is a [`Scalar::Str`] of its digits.
    Int(i128),
    /// A float.
    Float(f64),
    /// A string.
    Str(&'a str),
}

/// The value of a plain scalar.
pub(crate) fn resolve_plain(schema: Schema, text: &str) -> Scalar<'_> {
    let value = match schema {
        Schema::Core => core(text),
        Schema::Json => json(text),
        Schema::Failsafe => None,
        Schema::Yaml11 => yaml11(text),
    };
    value.unwrap_or(Scalar::Str(text))
}

fn special_float(text: &str) -> Option<f64> {
    match text {
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => Some(f64::INFINITY),
        "-.inf" | "-.Inf" | "-.INF" => Some(f64::NEG_INFINITY),
        ".nan" | ".NaN" | ".NAN" => Some(f64::NAN),
        _ => None,
    }
}

fn all(text: &str, valid: fn(u8) -> bool) -> bool {
    !text.is_empty() && text.bytes().all(valid)
}

fn digit(byte: u8) -> bool {
    byte.is_ascii_digit()
}

fn unsigned(text: &str) -> &str {
    text.strip_prefix(['-', '+']).unwrap_or(text)
}

/// Whether `text` is `(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?`.
fn decimal_float(text: &str) -> bool {
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(index) => (&text[..index], Some(&text[index + 1..])),
        None => (text, None),
    };
    let mantissa = match mantissa.split_once('.') {
        Some(("", fraction)) => all(fraction, digit),
        Some((whole, fraction)) => all(whole, digit) && fraction.bytes().all(digit),
        None => all(mantissa, digit),
    };
    mantissa && exponent.is_none_or(|part| all(unsigned(part), digit))
}

/// An integer of `radix` with its sign, or `None` when it does not fit.
fn integer(negative: bool, digits: &str, radix: u32) -> Option<i128> {
    let mut value: i128 = 0;
    for byte in digits.bytes().filter(|&byte| byte != b'_') {
        let digit = i128::from(char::from(byte).to_digit(radix)?);
        value = value.checked_mul(i128::from(radix))?;
        // Counting down reaches i128::MIN.
        value = value.checked_sub(digit)?;
    }
    if negative {
        Some(value)
    } else {
        value.checked_neg()
    }
}

fn core(text: &str) -> Option<Scalar<'_>> {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Some(Scalar::Null),
        "true" | "True" | "TRUE" => return Some(Scalar::Bool(true)),
        "false" | "False" | "FALSE" => return Some(Scalar::Bool(false)),
        _ => {}
    }
    if let Some(value) = special_float(text) {
        return Some(Scalar::Float(value));
    }
    if let Some(digits) = text.strip_prefix("0o") {
        return all(digits, |byte| matches!(byte, b'0'..=b'7'))
            .then(|| integer(false, digits, 8).map(Scalar::Int))?;
    }
    if let Some(digits) = text.strip_prefix("0x") {
        return all(digits, |byte| byte.is_ascii_hexdigit())
            .then(|| integer(false, digits, 16).map(Scalar::Int))?;
    }
    let body = unsigned(text);
    if all(body, digit) {
        return integer(text.starts_with('-'), body, 10).map(Scalar::Int);
    }
    if decimal_float(body) {
        return text.parse().ok().map(Scalar::Float);
    }
    None
}

fn json(text: &str) -> Option<Scalar<'_>> {
    match text {
        "" | "null" => return Some(Scalar::Null),
        "true" => return Some(Scalar::Bool(true)),
        "false" => return Some(Scalar::Bool(false)),
        _ => {}
    }
    let body = text.strip_prefix('-').unwrap_or(text);
    let whole = body
        .find(['.', 'e', 'E'])
        .map_or(body, |index| &body[..index]);
    // JSON writes no leading zero and needs a digit before the point.
    if !all(whole, digit) || (whole.len() > 1 && whole.starts_with('0')) {
        return None;
    }
    if whole.len() == body.len() {
        return integer(text.starts_with('-'), body, 10).map(Scalar::Int);
    }
    decimal_float(body).then(|| text.parse().ok().map(Scalar::Float))?
}

/// The value of `[0-9][0-9_]*(:[0-5]?[0-9])+`, without its sign.
fn sexagesimal(text: &str) -> Option<i128> {
    let mut parts = text.split(':');
    let first = parts.next()?;
    if !first.starts_with(|c: char| c.is_ascii_digit()) || !all(first, |b| digit(b) || b == b'_') {
        return None;
    }
    let mut value = integer(false, first, 10)?;
    let mut more = false;
    for part in parts {
        let valid = match part.as_bytes() {
            [one] => digit(*one),
            [tens, one] => matches!(tens, b'0'..=b'5') && digit(*one),
            _ => false,
        };
        if !valid {
            return None;
        }
        value = value
            .checked_mul(60)?
            .checked_add(integer(false, part, 10)?)?;
        more = true;
    }
    more.then_some(value)
}

fn yaml11(text: &str) -> Option<Scalar<'_>> {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Some(Scalar::Null),
        "y" | "Y" | "yes" | "Yes" | "YES" | "true" | "True" | "TRUE" | "on" | "On" | "ON" => {
            return Some(Scalar::Bool(true));
        }
        "n" | "N" | "no" | "No" | "NO" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF" => {
            return Some(Scalar::Bool(false));
        }
        _ => {}
    }
    if let Some(value) = special_float(text) {
        return Some(Scalar::Float(value));
    }
    let negative = text.starts_with('-');
    let body = unsigned(text);
    let digits_of = |prefix: &str, valid: fn(u8) -> bool| {
        body.strip_prefix(prefix)
            .filter(|rest| all(rest, valid) && rest.bytes().any(|byte| byte != b'_'))
    };
    if let Some(digits) = digits_of("0b", |b| matches!(b, b'0' | b'1' | b'_')) {
        return integer(negative, digits, 2).map(Scalar::Int);
    }
    if let Some(digits) = digits_of("0x", |b| b.is_ascii_hexdigit() || b == b'_') {
        return integer(negative, digits, 16).map(Scalar::Int);
    }
    if let Some(digits) = digits_of("0", |b| matches!(b, b'0'..=b'7' | b'_')) {
        return integer(negative, digits, 8).map(Scalar::Int);
    }
    if body == "0" {
        return Some(Scalar::Int(0));
    }
    let starts_nonzero = body.starts_with(|c: char| matches!(c, '1'..='9'));
    if starts_nonzero && all(body, |b| digit(b) || b == b'_') {
        return integer(negative, body, 10).map(Scalar::Int);
    }
    if starts_nonzero && !body.contains('.') {
        let value = sexagesimal(body)?;
        return Some(Scalar::Int(if negative { -value } else { value }));
    }
    yaml11_float(negative, body).map(Scalar::Float)
}

fn yaml11_float(negative: bool, body: &str) -> Option<f64> {
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(index) => (&body[..index], Some(&body[index + 1..])),
        None => (body, None),
    };
    let (whole, fraction) = mantissa.split_once('.')?;
    let digits_or_gaps = |part: &str| part.bytes().all(|b| digit(b) || b == b'_');
    if !digits_or_gaps(fraction) {
        return None;
    }
    let value = if whole.contains(':') {
        // Base 60: 1:30.5 is 90.5.
        if exponent.is_some() {
            return None;
        }
        let whole = sexagesimal(whole)?;
        let fraction: String = fraction.chars().filter(|&c| c != '_').collect();
        format!("{whole}.{fraction}").parse::<f64>().ok()?
    } else {
        let has_digit = mantissa.bytes().any(digit);
        let whole_ok = whole.is_empty()
            || (whole.starts_with(|c: char| c.is_ascii_digit()) && digits_or_gaps(whole));
        // The exponent of YAML 1.1 always has a sign.
        let exponent_ok =
            exponent.is_none_or(|part| part.starts_with(['-', '+']) && all(&part[1..], digit));
        if !has_digit || !whole_ok || !exponent_ok {
            return None;
        }
        body.chars()
            .filter(|&c| c != '_')
            .collect::<String>()
            .parse::<f64>()
            .ok()?
    };
    Some(if negative { -value } else { value })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Scalar::{Bool, Float, Int, Null, Str};

    fn check(schema: Schema, cases: &[(&str, Option<Scalar<'_>>)]) {
        for &(text, expected) in cases {
            let expected = expected.unwrap_or(Str(text));
            assert_eq!(resolve_plain(schema, text), expected, "{schema:?} {text:?}");
        }
    }

    #[test]
    fn core_schema() {
        check(
            Schema::Core,
            &[
                ("", Some(Null)),
                ("~", Some(Null)),
                ("NULL", Some(Null)),
                ("True", Some(Bool(true))),
                ("FALSE", Some(Bool(false))),
                ("yes", None),
                ("tRue", None),
                ("0", Some(Int(0))),
                ("-12", Some(Int(-12))),
                ("+12", Some(Int(12))),
                ("017", Some(Int(17))),
                ("0o17", Some(Int(15))),
                ("0x1F", Some(Int(31))),
                ("0o8", None),
                ("0x", None),
                ("-0x1", None),
                ("1_000", None),
                (
                    "170141183460469231731687303715884105727",
                    Some(Int(i128::MAX)),
                ),
                (
                    "-170141183460469231731687303715884105728",
                    Some(Int(i128::MIN)),
                ),
                ("170141183460469231731687303715884105728", None),
                ("1.5", Some(Float(1.5))),
                (".5", Some(Float(0.5))),
                ("5.", Some(Float(5.0))),
                ("1e3", Some(Float(1000.0))),
                ("-1.5E-1", Some(Float(-0.15))),
                (".inf", Some(Float(f64::INFINITY))),
                ("-.Inf", Some(Float(f64::NEG_INFINITY))),
                ("inf", None),
                ("nan", None),
                (".", None),
                ("1e", None),
                ("e1", None),
                ("1.2.3", None),
                ("-", None),
                ("+.5", Some(Float(0.5))),
            ],
        );
        assert!(matches!(resolve_plain(Schema::Core, ".NaN"), Float(f) if f.is_nan()));
    }

    #[test]
    fn json_schema() {
        check(
            Schema::Json,
            &[
                ("", Some(Null)),
                ("null", Some(Null)),
                ("Null", None),
                ("true", Some(Bool(true))),
                ("false", Some(Bool(false))),
                ("True", None),
                ("0", Some(Int(0))),
                ("-7", Some(Int(-7))),
                ("+7", None),
                ("07", None),
                (".5", None),
                ("1.", Some(Float(1.0))),
                ("1.5e2", Some(Float(150.0))),
                ("2E-1", Some(Float(0.2))),
                ("0x1", None),
                (".inf", None),
                ("1x", None),
                ("1.x", None),
            ],
        );
    }

    #[test]
    fn failsafe_schema() {
        check(
            Schema::Failsafe,
            &[("", None), ("null", None), ("true", None), ("1", None)],
        );
    }

    #[test]
    fn yaml_1_1_types() {
        check(
            Schema::Yaml11,
            &[
                ("~", Some(Null)),
                ("yes", Some(Bool(true))),
                ("ON", Some(Bool(true))),
                ("n", Some(Bool(false))),
                ("Off", Some(Bool(false))),
                ("0", Some(Int(0))),
                ("-0", Some(Int(0))),
                ("12_345", Some(Int(12345))),
                ("017", Some(Int(15))),
                ("0b101", Some(Int(5))),
                ("-0x1_F", Some(Int(-31))),
                ("0x_", None),
                ("08", None),
                ("1:30", Some(Int(90))),
                ("-1:00:05", Some(Int(-3605))),
                ("1:60", None),
                ("1:", None),
                ("0:30", None),
                ("1.5", Some(Float(1.5))),
                (".5", Some(Float(0.5))),
                ("1_0.5", Some(Float(10.5))),
                ("1.0e+2", Some(Float(100.0))),
                ("-1.0e-1", Some(Float(-0.1))),
                ("1.0e2", None),
                ("1e+2", None),
                ("1:30.5", Some(Float(90.5))),
                ("-1:30.5", Some(Float(-90.5))),
                ("1:30.5e+1", None),
                (".", None),
                ("._", None),
                (".inf", Some(Float(f64::INFINITY))),
                ("1.x", None),
                ("_1.5", None),
                ("a.5", None),
            ],
        );
    }
}
