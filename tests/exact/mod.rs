//! Encode an integer number of decimal units without an intermediate
//! approximate numerical value. Test fixtures are independent of Mandrel.
pub fn decimal(units: i128, places: usize) -> serde_json::Value {
    let sign = if units < 0 { "-" } else { "" };
    let n = units.unsigned_abs();
    let scale = 10u128.pow(places.try_into().unwrap());
    let (a, b) = (n / scale, n % scale);
    let token = if b == 0 {
        format!("{sign}{a}")
    } else {
        format!("{sign}{a}.{b:0places$}")
            .trim_end_matches('0')
            .to_owned()
    };
    serde_json::Value::Number(token.parse().unwrap())
}
