//! A known neutral patch is the only colourimetric reference. The alpha and
//! exposure confidence is separate from the original image and identity.
use super::*;
use crate::fixed::*;
use alignment::Reference;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Neutral {
    region_px: [usize; 4],
    reflectance: Q,
}
fn mean(img: &Reference, region: [usize; 4]) -> Result<(V3, Q)> {
    let [x, y, w, h] = region;
    if w == 0
        || h == 0
        || x.checked_add(w).is_none_or(|v| v > img.size[0])
        || y.checked_add(h).is_none_or(|v| v > img.size[1])
    {
        return Err(bad("region_px must be x,y,width,height inside original"));
    }
    let mut sum = V3::ZERO;
    let mut mass = ZERO;
    for row in y..y + h {
        for &p in &img.pixels[row * img.size[0] + x..row * img.size[0] + x + w] {
            let linear = V3::from_array([p[0], p[1], p[2]].map(crate::sample::linear));
            let a = crate::sample::unit(p[3]);
            sum += linear * a;
            mass += a;
        }
    }
    if mass == ZERO {
        return Err(bad("no visible color in region_px"));
    }
    Ok((sum / mass, mass / q(w * h)))
}
pub(super) fn material(
    img: &Reference,
    camera: &Camera,
    region: [usize; 4],
    neutral: Option<Neutral>,
    roughness: Option<Q>,
    metallic: Option<Q>,
) -> Result<Value> {
    let (fill, coverage) = mean(img, region)?;
    let mut correction = json!({"source":"unknown","gain":[1,1,1]});
    let gain = if let Some(reference) = neutral {
        let (rgb, covered) = mean(img, reference.region_px)?;
        if !(reference.reflectance > ZERO && reference.reflectance <= ONE)
            || rgb.min_element() <= ZERO
            || rgb.max_element() >= ONE
        {
            return Err(bad(
                "neutral patch needs unclipped positive channels and reflectance in (0,1]",
            ));
        }
        let gain = V3::splat(reference.reflectance) / rgb;
        correction = json!({"source":"declared_neutral","region_px":reference.region_px,"coverage":covered,"reflectance":reference.reflectance,
            "gain":gain,"exposure_ev":gain.y.log2(),"white_balance":gain/gain.y});
        gain
    } else {
        V3::splat(ONE)
    };
    let srgb = (fill * gain).to_array().map(crate::sample::srgb_byte);
    let mut graph = json!({"nodes":{"fill":{"op":"color","srgb":srgb},"photo":{"op":"image","path":img.image,"delight":true,"photometric_weight":true},
        "observed":{"op":"photo_blend","base":"fill","views":[{"image":"photo","camera":camera,"weight":1,"gain":gain}]}},"outputs":{"base_color":"observed"}});
    for (k, v) in [("roughness", roughness), ("metallic", metallic)] {
        if let Some(value) = v {
            if !(ZERO..=ONE).contains(&value) {
                return Err(bad(format!("{k} outside 0..1")));
            }
            graph["nodes"][k] = json!({"op":"scalar","value":value});
            graph["outputs"][k] = json!(k);
        }
    }
    Ok(
        json!({"graph":graph,"image_fingerprint":img.fingerprint,"region_px":region,"visible_fraction":coverage,
        "observed":"projected image color","estimated":"low-frequency illumination and linear mean fill",
        "calibration":correction,"fill_out_of_gamut":(fill*gain).max_element()>ONE,
        "priors":{"roughness":roughness,"metallic":metallic},"normal":"unknown","back":"unknown","unseen_color":"procedural fill","quality_status":"not_checked"}),
    )
}
pub(super) fn confidence(img: &Reference) -> Result<Vec<u8>> {
    let (w, h, mut pixels, identity) = crate::sample::read(&img.image, false, None)?;
    if identity.to_string() != img.fingerprint {
        return Err(Error::new(
            "changed_dependency",
            "reference changed since open",
        ));
    }
    crate::sample::confidence(&mut pixels, w, h);
    let mut data = vec![];
    let mut e = png::Encoder::new(&mut data, w as u32, h as u32);
    e.set_color(png::ColorType::Grayscale);
    e.set_depth(png::BitDepth::Sixteen);
    let mut writer = e.write_header().map_err(bad)?;
    let bytes = pixels
        .iter()
        .flat_map(|c| ((c[3] * q(65535)).round().int() as u16).to_be_bytes())
        .collect::<Vec<_>>();
    writer.write_image_data(&bytes).map_err(bad)?;
    writer.finish().map_err(bad)?;
    Ok(data)
}
