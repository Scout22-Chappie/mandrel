//! Dense scene storage. MGB carries the complete scene, including all
//! vertex streams, animation, skinning and embedded image resources.
use crate::{
    error::{Error, Result},
    fixed::{INVALID, Q},
};
use bnum::types::I256;
use num_bigint::BigInt;
use serde_json::{Value, json};
use std::path::Path;

pub const FIXED: u64 = 0x4d51;
const FIELD: &str = "$q128";
#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Encoding {
    Mgb,
}
fn invalid(msg: impl ToString) -> Error {
    Error::new("invalid_container", msg.to_string())
}

#[derive(Copy, Clone)]
enum Mode {
    Encode,
    IntegerFile,
    ProjectInput,
}
pub fn project_bytes(mut doc: Value) -> Result<Vec<u8>> {
    fractions(&mut doc, Mode::Encode)?;
    serde_json::to_vec_pretty(&doc).map_err(invalid)
}
pub fn project_input(mut doc: Value) -> Result<Value> {
    fractions(&mut doc, Mode::ProjectInput)?;
    Ok(doc)
}
fn fractions(value: &mut Value, mode: Mode) -> Result<()> {
    match value {
        Value::Number(n)
            if !n.is_i64() && !n.is_u64() && n.to_string().contains(['.', 'e', 'E']) =>
        {
            match mode {
                Mode::ProjectInput => return Ok(()),
                Mode::IntegerFile => return Err(invalid("expected an integer token in MGB")),
                Mode::Encode => {}
            }
            let v = n.to_string().parse::<Q>().map_err(invalid)?;
            let raw = BigInt::from_signed_bytes_le(&v.0.to_le_bytes());
            *value = json!({(FIELD):raw.to_string()});
        }
        Value::Object(fields) if fields.contains_key(FIELD) => {
            if matches!(mode, Mode::Encode) || fields.len() != 1 {
                return Err(invalid("reserved fixed field"));
            }
            let text = fields[FIELD]
                .as_str()
                .ok_or_else(|| invalid("expected signed fixed numerator"))?;
            let raw = text.parse::<I256>().map_err(invalid)?;
            if raw == INVALID.0
                || BigInt::from_signed_bytes_le(&raw.to_le_bytes()).to_string() != text
            {
                return Err(invalid("invalid fixed numerator"));
            }
            *value = json!(Q(raw));
        }
        Value::Object(obj) => {
            for x in obj.values_mut() {
                fractions(x, mode)?
            }
        }
        Value::Array(a) => {
            for x in a {
                fractions(x, mode)?
            }
        }
        _ => {}
    }
    Ok(())
}
impl Encoding {
    pub fn for_path(path: &Path) -> Result<Self> {
        if path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("mgb"))
        {
            Ok(Self::Mgb)
        } else {
            Err(invalid("expected .mgb"))
        }
    }
    pub fn extension(self) -> &'static str {
        "mgb"
    }
    pub fn name(self) -> &'static str {
        "mandrel-binary-1"
    }
    pub fn magic(self) -> &'static [u8; 4] {
        b"MGB\0"
    }
    pub fn version(self) -> u32 {
        1
    }
    pub fn width(self) -> usize {
        32
    }
    pub fn kind(self) -> u64 {
        FIXED
    }
    pub fn store(self, bin: &mut Vec<u8>, v: Q) {
        bin.extend_from_slice(&v.0.to_le_bytes())
    }
    pub fn decode_header(self, bytes: &[u8]) -> Result<Value> {
        let mut doc = crate::studio::strict_json(bytes)?;
        if doc["asset"]["format"] != self.format(&doc)? {
            return Err(invalid("missing MGB format declaration"));
        }
        fractions(&mut doc, Mode::IntegerFile)?;
        Ok(doc)
    }
    fn format(self, doc: &Value) -> Result<&'static str> {
        if let Some(c) = doc["asset"].get("textureContract") {
            if c["version"] != 1 || c["required"] != "linear_maps" {
                return Err(invalid("unsupported required texture contract"));
            }
            Ok("mandrel-binary-1-linear-1")
        } else {
            Ok(self.name())
        }
    }
    pub fn wire(self, mut doc: Value) -> Result<Value> {
        doc["asset"]["format"] = json!(self.format(&doc)?);
        fractions(&mut doc, Mode::Encode)?;
        Ok(doc)
    }
    pub fn header(self, doc: Value) -> Result<Vec<u8>> {
        serde_json::to_vec(&self.wire(doc)?).map_err(invalid)
    }
    pub fn validate_streams(self, doc: &Value) -> Result<()> {
        if let Some(accessors) = doc.get("accessors") {
            let entries = accessors
                .as_array()
                .ok_or_else(|| invalid("expected accessor array"))?;
            for (id, entry) in entries.iter().enumerate() {
                let kind = entry["componentType"].as_u64().ok_or_else(|| {
                    invalid(format!("accessor {id}: missing integer component type"))
                })?;
                if !matches!(kind, 5120 | 5121 | 5122 | 5123 | 5125) && kind != self.kind() {
                    return Err(invalid(format!(
                        "accessor {id}: component cannot be stored in this scene format"
                    )));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed::{ONE, ZERO};
    #[test]
    fn native_header_preserves_all_bits_and_rejects_reserved_forms() {
        let codec = Encoding::Mgb;
        let unit = Q(ONE.0 >> 128u32);
        for a in [unit, ONE + unit, Q::MAX, -Q::MAX, ZERO, -unit, -ONE - unit] {
            let doc = json!({"asset":{"format":codec.name()},"value":a});
            let bytes = codec.header(doc.clone()).unwrap();
            let parsed: Value = serde_json::from_slice(&bytes).unwrap();
            assert!(parsed["value"].is_i64() || parsed["value"]["$q128"].is_string());
            let result = codec.decode_header(&bytes).unwrap();
            assert_eq!(
                serde_json::from_value::<Q>(result["value"].clone()).unwrap(),
                a
            );
            assert_eq!(codec.header(result).unwrap(), bytes);
        }
        for value in [
            "1.5",
            "1e-2",
            r#"{"$q128":"-0"}"#,
            r#"{"$q128":"0001"}"#,
            r#"{"$q128":"1","y":2}"#,
            r#"{"$q128":3}"#,
        ] {
            let header = format!(r#"{{"asset":{{"format":"mandrel-binary-1"}},"value":{value}}}"#);
            assert!(codec.decode_header(header.as_bytes()).is_err(), "{value}");
        }
        for entry in [
            json!({}),
            json!({"componentType":5126}),
            json!({"componentType":null}),
            json!({"componentType":"5121"}),
        ] {
            assert!(
                codec
                    .validate_streams(&json!({"accessors":[{"componentType":FIXED},entry]}))
                    .is_err()
            );
        }
    }
}
