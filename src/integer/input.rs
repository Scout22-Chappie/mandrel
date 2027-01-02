//! Integer-only JSON. Even an invalid request must not enter a decimal parser.
use super::*;

struct Parser<'a, const INTEGRAL: bool> {
    bytes: &'a [u8],
    i: usize,
}
impl<const INTEGRAL: bool> Parser<'_, INTEGRAL> {
    fn invalid(&self, msg: &str) -> Error {
        bad(format!("byte {}: {msg}", self.i))
    }
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.i).copied()
    }
    fn whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.i += 1;
        }
    }
    fn take(&mut self, token: u8) -> bool {
        if self.peek() == Some(token) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn hex(&mut self) -> Result<u32> {
        let mut v = 0;
        for _ in 0..4 {
            let n = self
                .peek()
                .and_then(|b| char::from(b).to_digit(16))
                .ok_or_else(|| self.invalid("expected four hexadecimal digits"))?;
            v = v * 16 + n;
            self.i += 1;
        }
        Ok(v)
    }
    fn string(&mut self) -> Result<String> {
        if !self.take(b'"') {
            return Err(self.invalid("expected a quoted string"));
        }
        let mut buf = vec![];
        loop {
            let c = self
                .peek()
                .ok_or_else(|| self.invalid("truncated string"))?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(buf).map_err(|_| self.invalid("invalid UTF-8")),
                0..=31 => return Err(self.invalid("unescaped control character")),
                b'\\' => {
                    let b = self
                        .peek()
                        .ok_or_else(|| self.invalid("truncated escape"))?;
                    self.i += 1;
                    match b {
                        b'"' | b'\\' | b'/' => buf.push(b),
                        b'n' => buf.push(b'\n'),
                        b't' => buf.push(b'\t'),
                        b'r' => buf.push(b'\r'),
                        b'b' => buf.push(8),
                        b'f' => buf.push(12),
                        b'u' => {
                            let mut u = self.hex()?;
                            if (0xd800..=0xdbff).contains(&u) {
                                if !(self.take(b'\\') && self.take(b'u')) {
                                    return Err(self.invalid("missing low surrogate"));
                                }
                                let low = self.hex()?;
                                if !(0xdc00..=0xdfff).contains(&low) {
                                    return Err(self.invalid("invalid surrogate pair"));
                                }
                                u = 0x10000 + ((u - 0xd800) << 10) + (low - 0xdc00);
                            }
                            let ch = char::from_u32(u)
                                .ok_or_else(|| self.invalid("invalid codepoint"))?;
                            buf.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                        }
                        _ => return Err(self.invalid("invalid escape")),
                    }
                }
                _ => buf.push(c),
            }
        }
    }
    fn value(&mut self, depth: u8) -> Result<Value> {
        if depth == 128 {
            return Err(limit("JSON nesting exceeds 128 levels"));
        }
        self.whitespace();
        match self.peek() {
            Some(b'"') => self.string().map(Value::String),
            Some(b'{') => {
                self.i += 1;
                self.whitespace();
                let mut out = serde_json::Map::new();
                if !self.take(b'}') {
                    loop {
                        self.whitespace();
                        let key = self.string()?;
                        if key == "$serde_json::private::Number" {
                            return Err(self.invalid("reserved number tag"));
                        }
                        self.whitespace();
                        if !self.take(b':') {
                            return Err(self.invalid("expected colon"));
                        }
                        if out.contains_key(&key) {
                            return Err(self.invalid("duplicate key"));
                        }
                        out.insert(key, self.value(depth + 1)?);
                        self.whitespace();
                        if self.take(b'}') {
                            break;
                        }
                        if !self.take(b',') {
                            return Err(self.invalid("expected comma or closing brace"));
                        }
                    }
                }
                Ok(Value::Object(out))
            }
            Some(b'[') => {
                self.i += 1;
                self.whitespace();
                let mut out = vec![];
                if !self.take(b']') {
                    loop {
                        out.push(self.value(depth + 1)?);
                        self.whitespace();
                        if self.take(b']') {
                            break;
                        }
                        if !self.take(b',') {
                            return Err(self.invalid("expected comma or closing bracket"));
                        }
                    }
                }
                Ok(Value::Array(out))
            }
            Some(b'-' | b'0'..=b'9') => {
                let start = self.i;
                self.take(b'-');
                if !self.take(b'0') {
                    while matches!(self.peek(), Some(b'0'..=b'9')) {
                        self.i += 1;
                    }
                }
                if !INTEGRAL {
                    while matches!(
                        self.peek(),
                        Some(b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
                    ) {
                        self.i += 1;
                    }
                    let token =
                        std::str::from_utf8(&self.bytes[start..self.i]).expect("number token");
                    return token
                        .parse::<serde_json::Number>()
                        .map(Value::Number)
                        .map_err(|_| self.invalid("invalid decimal"));
                }
                let token = &self.bytes[start..self.i];
                let err = || {
                    Error::new(
                        "integer_required",
                        format!("signed 64-bit integer at byte {start}"),
                    )
                };
                if token == b"-0" || matches!(self.peek(), Some(b'.' | b'e' | b'E')) {
                    return Err(err());
                }
                let n = std::str::from_utf8(token)
                    .expect("number token")
                    .parse::<i64>()
                    .map_err(|_| err())?;
                Ok(Value::from(n))
            }
            _ => {
                for (word, v) in [
                    ("true", Value::Bool(true)),
                    ("false", Value::Bool(false)),
                    ("null", Value::Null),
                ] {
                    if self.bytes[self.i..].starts_with(word.as_bytes()) {
                        self.i += word.len();
                        return Ok(v);
                    }
                }
                Err(self.invalid("expected JSON value"))
            }
        }
    }
}
pub(crate) fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let value = document::<true>(bytes)?;
    decode(value).map_err(|e| bad(e.to_string()))
}
pub(crate) fn document<const INTEGRAL: bool>(bytes: &[u8]) -> Result<Value> {
    let mut parser = Parser::<INTEGRAL> { bytes, i: 0 };
    let value = parser.value(0)?;
    parser.whitespace();
    if parser.i != bytes.len() {
        return Err(parser.invalid("trailing input"));
    }
    Ok(value)
}

/// Buffer only the integer wire grammar when dispatching tagged objects.
/// serde_json::Value's general visitor also accepts decimal numbers and
/// reparses raw JSON strings, neither of which belongs in this protocol.
pub(super) struct Wire(pub Value);
impl<'de> Deserialize<'de> for Wire {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct IntegerValue;
        impl<'de> serde::de::Visitor<'de> for IntegerValue {
            type Value = Wire;
            fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                out.write_str("integer JSON")
            }
            fn visit_unit<E>(self) -> std::result::Result<Wire, E> {
                Ok(Wire(Value::Null))
            }
            fn visit_i64<E>(self, n: i64) -> std::result::Result<Wire, E> {
                Ok(Wire(n.into()))
            }
            fn visit_u64<E>(self, n: u64) -> std::result::Result<Wire, E> {
                Ok(Wire(n.into()))
            }
            fn visit_bool<E>(self, b: bool) -> std::result::Result<Wire, E> {
                Ok(Wire(b.into()))
            }
            fn visit_str<E>(self, s: &str) -> std::result::Result<Wire, E> {
                Ok(Wire(s.into()))
            }
            fn visit_string<E>(self, s: String) -> std::result::Result<Wire, E> {
                Ok(Wire(s.into()))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut a: A,
            ) -> std::result::Result<Wire, A::Error> {
                let mut values = Vec::new();
                while let Some(Wire(v)) = a.next_element()? {
                    values.push(v);
                }
                Ok(Wire(Value::Array(values)))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut a: A,
            ) -> std::result::Result<Wire, A::Error> {
                let mut values = serde_json::Map::new();
                while let Some((k, Wire(v))) = a.next_entry()? {
                    values.insert(k, v);
                }
                Ok(Wire(Value::Object(values)))
            }
        }
        d.deserialize_any(IntegerValue)
    }
}

// Drive typed deserialization directly with the bounded integer grammar.
// In particular, never ask the generic JSON visitor to infer a scalar type.
use serde::de::{
    IntoDeserializer, Visitor,
    value::{Error as DecodeError, MapAccessDeserializer, MapDeserializer, SeqDeserializer},
};
type Decoded<T> = std::result::Result<T, DecodeError>;
pub(super) fn decode<T: serde::de::DeserializeOwned>(v: Value) -> Decoded<T> {
    T::deserialize(Wire(v))
}
impl<'de> IntoDeserializer<'de, DecodeError> for Wire {
    type Deserializer = Self;
    fn into_deserializer(self) -> Self {
        self
    }
}
impl<'de> serde::Deserializer<'de> for Wire {
    type Error = DecodeError;
    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Decoded<V::Value> {
        use serde::de::Error;
        match self.0 {
            Value::Null => v.visit_unit(),
            Value::Bool(b) => v.visit_bool(b),
            Value::String(s) => v.visit_string(s),
            Value::Number(n) => v.visit_i64(
                n.as_i64()
                    .ok_or_else(|| DecodeError::custom("expected signed integer"))?,
            ),
            Value::Array(a) => SeqDeserializer::new(a.into_iter().map(Wire)).deserialize_any(v),
            Value::Object(m) => {
                MapDeserializer::new(m.into_iter().map(|(k, x)| (k, Wire(x)))).deserialize_any(v)
            }
        }
    }
    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Decoded<V::Value> {
        if self.0.is_null() {
            v.visit_none()
        } else {
            v.visit_some(self)
        }
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        v: V,
    ) -> Decoded<V::Value> {
        use serde::de::Error;
        match self.0 {
            Value::String(name) => v.visit_enum(name.into_deserializer()),
            Value::Object(m) if m.len() == 1 => v.visit_enum(MapAccessDeserializer::new(
                MapDeserializer::new(m.into_iter().map(|(k, x)| (k, Wire(x)))),
            )),
            _ => Err(DecodeError::custom("expected one enum variant")),
        }
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        v: V,
    ) -> Decoded<V::Value> {
        v.visit_newtype_struct(self)
    }
    serde::forward_to_deserialize_any! {bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 char str string bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier ignored_any}
    fn deserialize_f32<V: Visitor<'de>>(self, _: V) -> Decoded<V::Value> {
        Err(serde::de::Error::custom("integer required"))
    }
    fn deserialize_f64<V: Visitor<'de>>(self, _: V) -> Decoded<V::Value> {
        Err(serde::de::Error::custom("integer required"))
    }
}
