//! Arithmetic at the JSON boundary. A reference is @part_id:anchor so both
//! IDs can contain periods (e.g. @mount.00.bolt:tie.01.seat).
use crate::fixed::Q;
use crate::{
    assembly::Anchor,
    error::{Error, Result},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub type Values = BTreeMap<String, Q>;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Parameter {
    Number(Q),
    Bounded { default: Q, min: Q, max: Q },
    Formula(String),
}

pub struct Pose {
    pub values: Values,
    pub variant: String,
}

fn invalid(s: impl Into<String>) -> Error {
    Error::new("invalid_expression", s)
}

pub fn identifier(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(|v| v.is_ascii_alphanumeric() || v == b'_')
}

impl Pose {
    pub fn resolve(params: BTreeMap<String, Parameter>, overrides: &Values) -> Result<Self> {
        for (key, &v) in overrides {
            if !params.contains_key(key) {
                return Err(Error::new("unknown_parameter", key));
            }
            if !v.is_finite() {
                return Err(Error::new("invalid_parameter", key));
            }
        }
        let mut values = Values::new();
        let mut changed = Vec::new();
        let mut derived = BTreeMap::new();
        for (key, param) in params {
            if !identifier(&key) {
                return Err(Error::new("invalid_parameter", key));
            }
            let (base, range) = match param {
                Parameter::Number(x) => (x, None),
                Parameter::Bounded { default, min, max } if (min..=max).contains(&default) => {
                    (default, Some(min..=max))
                }
                Parameter::Formula(s) if s.starts_with('=') && !overrides.contains_key(&key) => {
                    let expr = parse(&s[1..])
                        .map_err(|e| invalid(format!("params.{key}: {}", e.message)))?;
                    derived.insert(key, expr);
                    continue;
                }
                _ => {
                    return Err(Error::new(
                        "invalid_parameter",
                        format!(
                            "{key}: expected a number, an in-range default, or a read-only formula"
                        ),
                    ));
                }
            };
            let x = overrides.get(&key).copied().unwrap_or(base);
            if let Some(r) = range
                && !r.contains(&x)
            {
                return Err(
                    Error::new("parameter_range", format!("{key} = {x}, expected {r:?}"))
                        .details(json!({"key":key,"value":x,"min":r.start(),"max":r.end()})),
                );
            }
            if x != base {
                changed.push(format!("{key}-{}", x.compact()));
            }
            values.insert(key, x);
        }
        while !derived.is_empty() {
            let mut pending = BTreeMap::new();
            for (name, expr) in &derived {
                let mut deps = BTreeSet::new();
                expr.parameters(&mut deps);
                for key in &deps {
                    if !values.contains_key(*key) && !derived.contains_key(*key) {
                        return Err(Error::new(
                            "unknown_parameter",
                            format!("params.{name}: {key}"),
                        ));
                    }
                }
                if deps.iter().all(|key| values.contains_key(*key)) {
                    pending.insert(
                        name.clone(),
                        expr.eval(&values, &|s| {
                            Err(invalid(format!("anchor {s} requires a part field")))
                        })
                        .map_err(|e| invalid(format!("params.{name}: {}", e.message)))?,
                    );
                }
            }
            if pending.is_empty() {
                return Err(Error::new(
                    "parameter_cycle",
                    format!("dependent params: {:?}", derived.keys()),
                ));
            }
            for (k, v) in pending {
                derived.remove(&k);
                values.insert(k, v);
            }
        }
        Ok(Self {
            values,
            variant: changed.join("."),
        })
    }
}

enum Expr {
    Scalar(Q),
    Key(String),
    Call(String, Box<Expr>, Option<Box<Expr>>),
    Measure(String, String, Option<String>),
}

impl Expr {
    fn parameters<'a>(&'a self, deps: &mut BTreeSet<&'a str>) {
        match self {
            Expr::Key(k) => {
                deps.insert(k);
            }
            Expr::Call(_, a, b) => {
                a.parameters(deps);
                if let Some(b) = b {
                    b.parameters(deps);
                }
            }
            _ => {}
        }
    }

    fn owners(&self, ids: &mut BTreeSet<String>) -> Result<()> {
        match self {
            Self::Measure(_, a, b) => {
                for name in std::iter::once(a).chain(b) {
                    ids.insert(reference(name)?.0.to_owned());
                }
            }
            Self::Call(_, a, b) => {
                a.owners(ids)?;
                if let Some(b) = b {
                    b.owners(ids)?;
                }
            }
            Self::Key(_) | Self::Scalar(_) => {}
        }
        Ok(())
    }

    fn eval(&self, values: &Values, lookup: &impl Fn(&str) -> Result<Anchor>) -> Result<Q> {
        let x = match self {
            Self::Scalar(x) => *x,
            Self::Key(k) => *values
                .get(k)
                .ok_or_else(|| Error::new("unknown_parameter", k))?,
            Self::Measure(op, first, last) => {
                let a = lookup(first)?;
                let p = a.origin;
                let delta = last
                    .as_ref()
                    .map(|name| lookup(name).map(|b| b.origin - p))
                    .transpose()?;
                match (op.as_str(), delta) {
                    ("x", None) => p.x,
                    ("y", None) => p.y,
                    ("z", None) => p.z,
                    ("dx", Some(v)) => v.x,
                    ("dy", Some(v)) => v.y,
                    ("dz", Some(v)) => v.z,
                    ("distance", Some(v)) => v.length(),
                    ("span", Some(v)) => v.dot(a.normal),
                    _ => return Err(invalid(format!("unknown anchor measure or arity: {op}"))),
                }
            }
            Self::Call(op, first, second) => {
                let a = first.eval(values, lookup)?;
                let b = second
                    .as_ref()
                    .map(|e| e.eval(values, lookup))
                    .transpose()?;
                match (op.as_str(), b) {
                    ("+", Some(b)) => a + b,
                    ("-", Some(b)) => a - b,
                    ("*", Some(b)) => a * b,
                    ("/", Some(b)) => a / b,
                    ("-", None) => -a,
                    ("sqrt", None) => a.sqrt(),
                    ("abs", None) => a.abs(),
                    ("sind", None) => a.to_radians().sin(),
                    ("cosd", None) => a.to_radians().cos(),
                    ("asind", None) => a.asin().to_degrees(),
                    ("acosd", None) => a.acos().to_degrees(),
                    ("atan2d", Some(b)) => a.atan2(b).to_degrees(),
                    ("hypot", Some(b)) => a.hypot(b),
                    ("min", Some(b)) => a.min(b),
                    ("max", Some(b)) => a.max(b),
                    _ => return Err(invalid(format!("unknown scalar function or arity: {op}"))),
                }
            }
        };
        if !x.is_finite() {
            return Err(invalid("non-finite expression result"));
        }
        Ok(x)
    }
}

struct Parser<'a>(&'a str);

impl Parser<'_> {
    fn take(&mut self, c: char) -> bool {
        self.0 = self.0.trim_start();
        if let Some(tail) = self.0.strip_prefix(c) {
            self.0 = tail;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: char) -> Result<()> {
        if !self.take(c) {
            return Err(invalid(format!("expected '{c}' before '{}'", self.0)));
        }
        Ok(())
    }

    fn word(&mut self, anchor: bool) -> Result<String> {
        self.0 = self.0.trim_start();
        let n = self
            .0
            .bytes()
            .take_while(|&b| {
                b.is_ascii_alphanumeric() || b == b'_' || (anchor && b":.+-".contains(&b))
            })
            .count();
        if n == 0 {
            return Err(invalid(format!("expected name before '{}'", self.0)));
        }
        let (key, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(key.to_owned())
    }

    fn operand(&mut self) -> Result<Expr> {
        if self.take('-') {
            return Ok(Expr::Call("-".into(), Box::new(self.operand()?), None));
        }
        if self.take('(') {
            let e = self.sum()?;
            self.expect(')')?;
            return Ok(e);
        }
        if self.0.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            let mut n = 0;
            let bytes = self.0.as_bytes();
            while n < bytes.len() && (bytes[n].is_ascii_digit() || bytes[n] == b'.') {
                n += 1;
            }
            if n < bytes.len() && b"eE".contains(&bytes[n]) {
                n += 1;
                if n < bytes.len() && b"+-".contains(&bytes[n]) {
                    n += 1;
                }
                while n < bytes.len() && bytes[n].is_ascii_digit() {
                    n += 1;
                }
            }
            let (s, rest) = self.0.split_at(n);
            self.0 = rest;
            return Ok(Expr::Scalar(
                s.parse().map_err(|_| invalid(format!("number '{s}'")))?,
            ));
        }
        let name = self.word(false)?;
        if !self.take('(') {
            return Ok(Expr::Key(name));
        }
        let e = if self.take('@') {
            let a = self.word(true)?;
            let b = if self.take(',') {
                self.expect('@')?;
                Some(self.word(true)?)
            } else {
                None
            };
            Expr::Measure(name, a, b)
        } else {
            let a = self.sum()?;
            let b = if self.take(',') {
                Some(Box::new(self.sum()?))
            } else {
                None
            };
            Expr::Call(name, Box::new(a), b)
        };
        self.expect(')')?;
        Ok(e)
    }

    fn product(&mut self) -> Result<Expr> {
        let mut a = self.operand()?;
        loop {
            let op = if self.take('*') {
                "*"
            } else if self.take('/') {
                "/"
            } else {
                break;
            };
            a = Expr::Call(op.into(), Box::new(a), Some(Box::new(self.operand()?)));
        }
        Ok(a)
    }

    fn sum(&mut self) -> Result<Expr> {
        let mut a = self.product()?;
        loop {
            let op = if self.take('+') {
                "+"
            } else if self.take('-') {
                "-"
            } else {
                break;
            };
            a = Expr::Call(op.into(), Box::new(a), Some(Box::new(self.product()?)));
        }
        Ok(a)
    }
}

fn parse(s: &str) -> Result<Expr> {
    if s.len() > 1024 {
        return Err(invalid("expression longer than 1024 bytes"));
    }
    let mut parser = Parser(s);
    let e = parser.sum()?;
    if !parser.0.is_empty() {
        return Err(invalid(format!("unexpected '{}'", parser.0)));
    }
    Ok(e)
}

pub fn reference(s: &str) -> Result<(&str, &str)> {
    s.split_once(':')
        .filter(|(p, a)| {
            !p.is_empty() && !a.is_empty() && !a.contains(':') && !s.contains(char::is_whitespace)
        })
        .ok_or_else(|| invalid(format!("expected @part:anchor, got @{s}")))
}

// Bind expressions exactly once, after the referenced world frames exist.
pub struct Bindings {
    fields: Vec<(String, Expr)>,
    pub dependencies: BTreeSet<String>,
}

impl Bindings {
    pub fn compile(value: &Value) -> Result<Self> {
        let mut result = Self {
            fields: Vec::new(),
            dependencies: BTreeSet::new(),
        };
        result.walk(value, "")?;
        Ok(result)
    }

    fn walk(&mut self, value: &Value, path: &str) -> Result<()> {
        match value {
            Value::Object(m) => {
                for (k, v) in m {
                    self.walk(
                        v,
                        &format!("{path}/{}", k.replace('~', "~0").replace('/', "~1")),
                    )?;
                }
            }
            Value::Array(v) => {
                for (i, x) in v.iter().enumerate() {
                    self.walk(x, &format!("{path}/{i}"))?;
                }
            }
            Value::String(s) => {
                if let Some(source) = s.strip_prefix('=') {
                    let expr = parse(source)
                        .map_err(|e| invalid(format!("{path}: {s}: {}", e.message)))?;
                    expr.owners(&mut self.dependencies)?;
                    self.fields.push((path.into(), expr));
                } else if let Some(name) = s.strip_prefix('@') {
                    self.dependencies.insert(reference(name)?.0.to_owned());
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn apply(
        self,
        value: &mut Value,
        values: &Values,
        lookup: &impl Fn(&str) -> Result<Anchor>,
    ) -> Result<()> {
        for (path, expr) in self.fields {
            let x = expr.eval(values, lookup).map_err(|mut e| {
                e.message = format!("{path}: {}: {}", value.pointer(&path).unwrap(), e.message);
                e
            })?;
            *value.pointer_mut(&path).unwrap() = json!(x);
        }
        Ok(())
    }
}
