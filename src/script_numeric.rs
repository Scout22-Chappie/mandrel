//! Fixed-point literals and numeric natives for the bounded Rhai engine.
use crate::fixed::{ONE, Q, ZERO, q};
use rhai::{Array, Dynamic, Engine, EvalAltResult, ImmutableString, Map};
use serde_json::Value;
type ScriptResult<T> = Result<T, Box<EvalAltResult>>;

pub fn number(v: &Dynamic) -> ScriptResult<Q> {
    if let Ok(i) = v.as_int() {
        return Ok(q(i));
    }
    v.clone()
        .try_cast::<Q>()
        .ok_or_else(|| "expected numeric scalar".into())
}

fn checked(v: Q) -> ScriptResult<Q> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err("numeric domain error or fixed-point overflow".into())
    }
}
pub fn value(v: Dynamic) -> Result<Value, String> {
    if v.is::<Q>() {
        return serde_json::to_value(v.cast::<Q>()).map_err(|e| e.to_string());
    }
    if v.is::<Array>() {
        return v
            .cast::<Array>()
            .into_iter()
            .map(value)
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array);
    }
    if v.is::<Map>() {
        return v
            .cast::<Map>()
            .into_iter()
            .map(|(k, v)| Ok((k.to_string(), value(v)?)))
            .collect::<Result<serde_json::Map<_, _>, _>>()
            .map(Value::Object);
    }
    serde_json::to_value(v).map_err(|e| e.to_string())
}

pub fn register(engine: &mut Engine) {
    engine
        .register_type_with_name::<Q>("fixed")
        .register_fn("fixed", |s: ImmutableString| -> ScriptResult<Q> {
            s.parse::<Q>().map_err(Into::into)
        })
        .register_fn("to_fixed", q::<i64>)
        .register_fn("to_string", |v: Q| v.compact())
        .register_fn("to_int", |v: Q| -> ScriptResult<i64> {
            let n = if v < ZERO { v.ceil() } else { v.floor() };
            i64::try_from(n.int()).map_err(|_| "integer overflow".into())
        })
        .register_fn("-", |v: Q| -v)
        .register_fn("abs", Q::abs)
        .register_fn("floor", Q::floor)
        .register_fn("ceil", Q::ceil)
        .register_fn("round", Q::round)
        .register_fn("fraction", |v: Q| v.fract())
        .register_fn("sqrt", |v: Q| checked(v.sqrt()))
        .register_fn("sin", Q::sin)
        .register_fn("cos", Q::cos)
        .register_fn("tan", |v: Q| checked(v.tan()))
        .register_fn("asin", |v: Q| checked(v.asin()))
        .register_fn("acos", |v: Q| checked(v.acos()))
        .register_fn("atan", |v: Q| v.atan2(ONE))
        .register_fn("atan2", Q::atan2)
        .register_fn("exp", |v: Q| checked(v.exp()))
        .register_fn("log2", |v: Q| checked(v.log2()))
        .register_fn("**", |a: Q, b: i64| -> ScriptResult<Q> {
            checked(a.powi(i32::try_from(b).map_err(|_| "exponent out of range")?))
        });
    macro_rules! binary {
        ($symbol:literal,$f:expr) => {
            engine
                .register_fn($symbol, |a: Q, b: Q| ($f)(a, b))
                .register_fn($symbol, |a: Q, b: i64| ($f)(a, q(b)))
                .register_fn($symbol, |a: i64, b: Q| ($f)(q(a), b));
        };
    }
    macro_rules! arithmetic{
        ($symbol:literal,$op:tt)=>{
            binary!($symbol,|a:Q,b:Q|checked(a $op b));
            engine.register_fn(concat!($symbol,"="),|a:&mut Q,b:Q|->ScriptResult<()>{*a=checked(*a $op b)?;Ok(())})
                .register_fn(concat!($symbol,"="),|a:&mut Q,b:i64|->ScriptResult<()>{*a=checked(*a $op q(b))?;Ok(())});
        }
    }
    arithmetic!("+",+);
    arithmetic!("-",-);
    arithmetic!("*",*);
    arithmetic!("/",/);
    arithmetic!("%",%);
    binary!("==", |a: Q, b: Q| a == b);
    binary!("!=", |a: Q, b: Q| a != b);
    binary!("<", |a: Q, b: Q| a < b);
    binary!(">", |a: Q, b: Q| a > b);
    binary!("<=", |a: Q, b: Q| a <= b);
    binary!(">=", |a: Q, b: Q| a >= b);
    binary!("min", Q::min);
    binary!("max", Q::max);
}

// Preserve comments, ordinary and raw strings, character literals, integer
// ranges, field access and template text. Only lower numeric tokens in code.
pub fn literals(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut start = 0;
    let mut i = 0;
    let mut template = false;
    let mut braces = Vec::<usize>::new();
    while i < bytes.len() {
        let c = bytes[i];
        let tail = &bytes[i..];
        if template {
            if tail.starts_with(b"${") {
                braces.push(1);
                template = false;
                i += 2;
            } else if c == b'`' {
                template = false;
                i += 1;
            } else {
                i += 1;
            }
            continue;
        }
        if tail.starts_with(b"//") {
            i += tail.iter().position(|&x| x == b'\n').unwrap_or(tail.len());
        } else if tail.starts_with(b"/*") {
            i += 2;
            let mut depth = 1;
            while i < bytes.len() && depth > 0 {
                if bytes[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if bytes[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if c == b'#' {
            let count = tail.iter().take_while(|&&x| x == b'#').count();
            i += count;
            if bytes.get(i) == Some(&b'"') {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'"' && bytes[i + 1..].starts_with(&tail[..count]) {
                        i += count + 1;
                        break;
                    }
                    i += 1;
                }
            }
        } else if matches!(c, b'"' | b'\'') {
            i += 1;
            while i < bytes.len() {
                let ch = bytes[i];
                i += 1;
                if ch == c {
                    break;
                }
                if ch == b'\\' {
                    i += 1;
                }
            }
        } else if c == b'`' {
            template = true;
            i += 1;
        } else if c.is_ascii_digit()
            && (i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'_'
                    || bytes[i - 1] >= 128))
        {
            let first = i;
            let digits = |mut j: usize| {
                while bytes
                    .get(j)
                    .is_some_and(|v| v.is_ascii_digit() || *v == b'_')
                {
                    j += 1;
                }
                j
            };
            i = digits(i);
            if bytes.get(i) == Some(&b'.')
                && !bytes
                    .get(i + 1)
                    .is_some_and(|v| *v == b'.' || v.is_ascii_alphabetic() || *v == b'_')
            {
                i = digits(i + 1);
            }
            if matches!(bytes.get(i), Some(b'e' | b'E')) {
                i += 1;
                if matches!(bytes.get(i), Some(b'+' | b'-')) {
                    i += 1;
                }
                i = digits(i);
            }
            let t = &source[first..i];
            if t.contains(['.', 'e', 'E']) {
                out.push_str(&source[start..first]);
                out.push_str("fixed(\"");
                out.push_str(&t.replace('_', ""));
                out.push_str("\")");
                start = i;
            }
        } else {
            if let Some(n) = braces.last_mut() {
                if c == b'{' {
                    *n += 1;
                }
                if c == b'}' {
                    *n -= 1;
                    if *n == 0 {
                        braces.pop();
                        template = true;
                    }
                }
            }
            i += 1;
        }
    }
    out.push_str(&source[start..]);
    out
}
