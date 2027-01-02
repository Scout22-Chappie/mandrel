//! Persist binding and registration data as signed Q127.128 numerators.
//! Transient report numbers cannot round-trip these coordinates.
use super::*;
use bnum::types::I256;
#[derive(Clone, Copy)]
pub(super) struct Numerator(pub Q);
impl Serialize for Numerator {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let raw = num_bigint::BigInt::from_signed_bytes_le(&self.0.0.to_le_bytes());
        s.collect_str(&raw)
    }
}
impl<'de> Deserialize<'de> for Numerator {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        let text = String::deserialize(d)?;
        let raw = text.parse::<I256>().map_err(D::Error::custom)?;
        if raw == I256::MIN
            || text != num_bigint::BigInt::from_signed_bytes_le(&raw.to_le_bytes()).to_string()
        {
            return Err(D::Error::custom("invalid fixed numerator"));
        }
        Ok(Self(Q(raw)))
    }
}
fn triple(v: V3) -> [Numerator; 3] {
    v.to_array().map(Numerator)
}
fn restore(s: [Numerator; 3]) -> V3 {
    V3::from_array(s.map(|x| x.0))
}
pub(super) mod vector {
    use super::*;
    pub fn serialize<S: serde::Serializer>(v: &V3, s: S) -> std::result::Result<S::Ok, S::Error> {
        triple(*v).serialize(s)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<V3, D::Error> {
        Ok(restore(Deserialize::deserialize(d)?))
    }
}
pub(super) mod points {
    use super::*;
    pub fn serialize<S: serde::Serializer>(v: &[V3], s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_seq(v.iter().copied().map(triple))
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<Vec<V3>, D::Error> {
        Ok(Vec::<[Numerator; 3]>::deserialize(d)?
            .into_iter()
            .map(restore)
            .collect())
    }
}
pub(super) mod indexed_points {
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        v: &[(usize, V3)],
        s: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        s.collect_seq(v.iter().map(|&(i, p)| (i, triple(p))))
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<Vec<(usize, V3)>, D::Error> {
        Ok(Vec::<(usize, [Numerator; 3])>::deserialize(d)?
            .into_iter()
            .map(|(i, p)| (i, restore(p)))
            .collect())
    }
}
impl Serialize for Affine {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let [a, b, c] = self.basis.0;
        [a, b, c, self.origin].map(triple).serialize(s)
    }
}
impl<'de> Deserialize<'de> for Affine {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let [a, b, c, t] = <[[Numerator; 3]; 4]>::deserialize(d)?;
        Ok(Self {
            basis: Matrix3([restore(a), restore(b), restore(c)]),
            origin: restore(t),
        })
    }
}
impl V4 {
    pub fn slerp(self, mut b: Self, t: Q) -> Self {
        let mut dot = self.dot(b);
        if dot < ZERO {
            b = -b;
            dot = -dot;
        }
        if dot >= ONE {
            return self.lerp(b, t).normalize();
        }
        let angle = dot.acos();
        (self * ((ONE - t) * angle).sin() + b * (t * angle).sin()).normalize()
    }
}
impl Affine {
    pub fn from_columns(a: [Q; 16]) -> Result<Self> {
        if [a[3], a[7], a[11], a[15]] != [ZERO, ZERO, ZERO, ONE] {
            return Err(bad("non-affine transform"));
        }
        Ok(Self {
            basis: Matrix3(std::array::from_fn(|i| V3::from_slice(&a[4 * i..]))),
            origin: V3::from_slice(&a[12..]),
        })
    }
    pub fn to_cols_array(self) -> [Q; 16] {
        let [x, y, z] = self.basis.0;
        [
            x.extend(ZERO),
            y.extend(ZERO),
            z.extend(ZERO),
            self.origin.extend(ONE),
        ]
        .map(V4::to_array)
        .as_flattened()
        .try_into()
        .unwrap()
    }
    pub fn from_scale_rotation_translation(scale: V3, r: V4, origin: V3) -> Result<Self> {
        if r.length_squared() == ZERO {
            return Err(bad("zero quaternion"));
        }
        let unit = r.normalize();
        let v = unit.truncate();
        let basis = Matrix3(std::array::from_fn(|i| {
            let axis = V3::AXES[i];
            (axis + v.cross(v.cross(axis) + axis * unit.w) * TWO) * scale[i]
        }));
        Ok(Self { basis, origin })
    }
    pub fn is_finite(self) -> bool {
        self.origin.is_finite() && self.basis.0.iter().all(|p| p.is_finite())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Serialize, Deserialize)]
    struct Record {
        #[serde(with = "vector")]
        station: V3,
        #[serde(with = "points")]
        reference: Vec<V3>,
        matrix: Affine,
    }

    #[test]
    fn exact_roundtrip_and_invalid_numerators() {
        let reference = vec![
            V3::new(Q::ULP, -Q::ULP, ZERO),
            V3::new(-Q::MAX, Q::MAX, ONE),
        ];
        let mut state = Record {
            station: V3::new(ONE / num(3), MID, ONE - MID - ONE / num(3)),
            reference: reference.clone(),
            matrix: Affine::from_translation(V3::new(num(8192) + Q::ULP, -num(7), PI)),
        };
        let original = serde_json::to_vec(&state).unwrap();
        let matrix = state.matrix;
        let start = state.station;
        for step in 1..=512 {
            state.station.x += Q::ULP;
            state.station.y -= Q::ULP;
            state = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
            assert_eq!(state.reference, reference);
            assert_eq!(state.matrix, matrix);
            assert_eq!(
                state.station,
                start + (V3::X - V3::Y) * (num(step) * Q::ULP)
            );
        }
        for input in [
            "",
            "01",
            "+1",
            "-0",
            "1.5",
            "0e7",
            "-170141183460469231731687303715884105728000000000000000000000000000000000000000",
        ] {
            let mut v: Value = serde_json::from_slice(&original).unwrap();
            v["station"][0] = json!(input);
            assert!(serde_json::from_value::<Record>(v).is_err());
        }
    }

    #[test]
    fn quaternion_interpolation_and_affine_order() {
        let a = V4::new(ZERO, ZERO, ZERO, ONE);
        let b = V4::new(ZERO, ZERO, ONE, ZERO);
        for i in 0..=32 {
            let t = num(i) / num(32);
            let r = a.slerp(b, t);
            let m = Affine::from_scale_rotation_translation(V3::splat(TWO), r, V3::Z).unwrap();
            let (s, c) = (t * PI).sin_cos();
            assert!(
                m.transform_point3(V3::X)
                    .abs_diff_eq(V3::new(TWO * c, TWO * s, ONE), num(256) * Q::ULP)
            );
            assert_eq!(Affine::from_columns(m.to_cols_array()).unwrap(), m);
            assert_eq!(a.slerp(-a, t), a);
        }
        let mut columns = Affine::IDENTITY.to_cols_array();
        columns[7] = Q::ULP;
        assert!(Affine::from_columns(columns).is_err());
        assert!(
            Affine::from_scale_rotation_translation(V3::splat(ONE), V4::ZERO, V3::ZERO).is_err()
        );
    }
}
