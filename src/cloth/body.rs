//! Rigid pose changes are evaluated in collider space, so BVHs stay fixed.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Transition {
    pub start: usize,
    pub end: usize,
    poses: Vec<Pose>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pose {
    part: String,
    from_mm: V,
    from_deg: V,
}

#[derive(Clone, Copy)]
struct Frame {
    q: Rotation,
    t: V,
}
impl Frame {
    fn world(self, p: V) -> V {
        self.t + self.q * p
    }
    fn local(self, p: V) -> V {
        self.q.inverse(p - self.t)
    }
}
struct Track {
    start: Frame,
    end: Frame,
    lo: usize,
    hi: usize,
}
impl Track {
    fn at(&self, k: usize) -> Frame {
        let t = if k <= self.lo {
            ZERO
        } else if k >= self.hi {
            ONE
        } else {
            num(k - self.lo) / num(self.hi - self.lo)
        };
        let a = t * t * (num(3) - TWO * t);
        Frame {
            q: self.start.q.slerp(self.end.q, a),
            t: self.start.t.lerp(self.end.t, a),
        }
    }
}
pub(super) struct Body {
    solid: Solid,
    track: Option<Track>,
}
impl Body {
    pub fn create(g: &Garment, part: &Part) -> Result<Self> {
        let pose = g
            .transition
            .as_ref()
            .and_then(|t| t.poses.iter().find(|p| p.part == part.id).map(|p| (p, t)));
        if let Some((p, t)) = pose {
            let world = part.world;
            if !p.from_mm.is_finite()
                || !p.from_deg.is_finite()
                || world.basis.determinant() <= ZERO
                || world
                    .basis
                    .0
                    .iter()
                    .any(|c| (c.length() - ONE).abs() > (num(1) / num(100000u128)))
            {
                return Err(bad("a moving collider requires a rigid transform"));
            }
            let [x, y, z] = p.from_deg.to_array().map(Q::to_radians);
            let track = Track {
                start: Frame {
                    q: Rotation::xyz(x, y, z),
                    t: p.from_mm * num(1) / num(1000),
                },
                end: Frame {
                    q: Rotation(world.basis.0.map(V::normalize)),
                    t: world.origin,
                },
                lo: t.start,
                hi: t.end,
            };
            Ok(Self {
                solid: Solid::placed(
                    part,
                    crate::fixed::Affine::from_translation(crate::fixed::V3::ZERO),
                ),
                track: Some(track),
            })
        } else {
            Ok(Self {
                solid: Solid::collider(part),
                track: None,
            })
        }
    }
    pub fn seat(&self, p: V, r: Q) -> V {
        if let Some(t) = &self.track {
            let f = t.at(0);
            f.world(self.solid.seat(f.local(p), r))
        } else {
            self.solid.seat(p, r)
        }
    }
    pub fn step(&self, k: usize) -> Step<'_> {
        Step {
            solid: &self.solid,
            frames: self.track.as_ref().map(|t| {
                let a = t.at(k);
                let b = t.at(k + 1);
                (a, b, a.q.angle_between(b.q).abs())
            }),
        }
    }
}
pub(super) struct Step<'a> {
    solid: &'a Solid,
    frames: Option<(Frame, Frame, Q)>,
}
impl Step<'_> {
    #[inline]
    pub fn sweep_particle(&self, from: V, to: &mut V, r: Q) -> bool {
        if let Some((a, b, _)) = self.frames {
            let mut dest = b.local(*to);
            if self.solid.sweep_particle(a.local(from), &mut dest, r) {
                *to = b.world(dest);
                return true;
            }
            false
        } else {
            let mut dest = *to;
            let hit = self.solid.sweep_particle(from, &mut dest, r);
            if hit {
                *to = dest;
            }
            hit
        }
    }
    pub fn transport(&self, p: V) -> V {
        if let Some((a, b, _)) = self.frames {
            b.world(a.local(p)) - p
        } else {
            V::ZERO
        }
    }
    // For slerp + linear translation and a linear particle path, the error
    // of the local chord is bounded by max |x''|/8. Reserve it from the
    // particle clearance and fail if the shell could touch the collider.
    pub fn chord_error(&self, from: V, to: V) -> Q {
        if let Some((a, b, ang)) = self.frames {
            let u = from - a.t;
            let v = to - b.t;
            ang * (ang * u.length().max(v.length()) + TWO * u.distance(v)) / num(8)
        } else {
            ZERO
        }
    }
}
impl Transition {
    pub fn validate(&self, g: &Garment) -> Result<()> {
        let mut names = BTreeSet::new();
        if self.start < 5
            || self.start >= self.end
            || self.end > g.steps - 5
            || self.poses.is_empty()
            || self
                .poses
                .iter()
                .any(|p| !g.colliders.contains(&p.part) || !names.insert(&p.part))
        {
            return Err(bad("invalid dressing interval or moving collider list"));
        }
        Ok(())
    }
}

impl Step<'_> {
    pub fn verify(
        &self,
        faces: &[Cell],
        prev: &[V],
        now: &[V],
        r: Q,
        step: usize,
        part: &str,
    ) -> Result<()> {
        let local = |v: &[V], f: Option<Frame>| {
            v.iter()
                .map(|&p| f.map_or(p, |f| f.local(p)))
                .collect::<Vec<_>>()
        };
        let a = local(prev, self.frames.map(|(f, _, _)| f));
        let b = local(now, self.frames.map(|(_, f, _)| f));
        for (i, face) in faces.iter().enumerate() {
            if let Some((tri, l, h)) =
                self.solid
                    .swept_face(face.ids.map(|j| a[j]), face.ids.map(|j| b[j]), r)
            {
                return Err(Error::new(
                    "garment_penetration",
                    format!(
                        "step {step}: swept fabric face {i} vs {part}/{tri}, interval [{l},{h}]"
                    ),
                )
                .details(
                    json!({"collider":part,"step":step,"interval":[l,h],"face":i,"body_face":tri}),
                ));
            }
        }
        Ok(())
    }
}
