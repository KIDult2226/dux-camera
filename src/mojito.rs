//! Plaintext stock Mojito HDR/HDRD parameter tables and the shooting decision
//! fed by ArcSoft HDRD + BST scene detection.
//!
//! The JSON files are the stock camera assets (`assets/mojito/HDR` and
//! `assets/mojito/HDRD`, ZUXOS 2.0.15.026 plaintext parameters; the structure
//! is identical to the pulled 2.5.10.076 device configuration). They are
//! embedded so the isolated Linux helper needs no extra asset path.

use serde_json::{json, Value};

const HDR_REAR: &str = include_str!("../assets/mojito/HDR/algo_paras_hdr_arcsoft_rear_1.json");
const HDR_FRONT: &str =
    include_str!("../assets/mojito/HDR/algo_paras_hdr_arcsoft_front_1.json");
const HDRD_REAR: &str =
    include_str!("../assets/mojito/HDRD/algo_paras_hdrd_arcsoft_rear_1.json");
const HDRD_FRONT: &str =
    include_str!("../assets/mojito/HDRD/algo_paras_hdrd_arcsoft_front_1.json");

fn parse_camera(raw: &str, front: bool) -> Option<Value> {
    let value: Value = serde_json::from_str(raw).ok()?;
    let mut camera = value
        .get("devices")?
        .as_array()?
        .first()?
        .get("cameras")?
        .as_array()?
        .first()?
        .clone();
    if let Some(obj) = camera.as_object_mut() {
        obj.insert("front".into(), json!(front));
    }
    Some(camera)
}

fn iso_value(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok()
}

/// HDR tuning row for the closest ISO at or below `iso` (fallback first row).
pub fn hdr_params(front: bool, iso: f32) -> Value {
    let raw = if front { HDR_FRONT } else { HDR_REAR };
    let Some(camera) = parse_camera(raw, front) else {
        return Value::Null;
    };
    let Some(rows) = camera.get("ISOSet").and_then(Value::as_array) else {
        return camera;
    };
    let mut best: Option<(f32, &Value)> = None;
    for row in rows {
        let row_iso = row
            .get("ISO")
            .and_then(Value::as_str)
            .and_then(iso_value)
            .unwrap_or(0.0);
        match best {
            None => best = Some((row_iso, row)),
            Some((current, _)) if row_iso <= iso && row_iso >= current => {
                best = Some((row_iso, row))
            }
            _ => {}
        }
    }
    let chosen = best.map(|(_, row)| row).unwrap_or(&rows[0]);
    json!({
        "front": front,
        "iso": chosen.get("ISO").and_then(Value::as_str).unwrap_or("400"),
        "property": chosen.get("property").cloned().unwrap_or(Value::Null),
        "source": if front { "mojito/HDR/front" } else { "mojito/HDR/rear" },
    })
}

/// HDRD gate parameters (hdrCheckIso, hdrConval) for the selected camera.
pub fn hdrd_params(front: bool) -> Value {
    let raw = if front { HDRD_FRONT } else { HDRD_REAR };
    let Some(camera) = parse_camera(raw, front) else {
        return Value::Null;
    };
    let rows = camera
        .get("ISOSet")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let hdr_conval = rows
        .first()
        .and_then(|row| row.get("property"))
        .and_then(|p| p.get("hdrConval"))
        .and_then(Value::as_str)
        .unwrap_or("0.3");
    json!({
        "front": front,
        "hdr_check_iso": camera.get("hdrCheckIso").and_then(Value::as_str).unwrap_or("2000"),
        "hdr_conval": hdr_conval,
        "source": if front { "mojito/HDRD/front" } else { "mojito/HDRD/rear" },
    })
}

/// Recommended still mode from ArcSoft HDRD (`hdr_class`/`hdr_score`), BST
/// scene (`scene_id` 8 = night) and exposure ISO estimate.
/// Returns the mode name, the braun `shoot_mode` byte and the Mojito tuning.
pub fn decision(
    hdr_class: i64,
    hdr_score: f64,
    scene_id: i64,
    iso: f32,
    front: bool,
) -> Value {
    let (mode, shoot_mode) = if scene_id == 8 || iso >= 10_000.0 {
        ("night", 2u8)
    } else if hdr_class > 0 || hdr_score >= 0.45 {
        ("hdr", 1u8)
    } else {
        ("auto", 0u8)
    };
    json!({
        "mode": mode,
        "shoot_mode": shoot_mode,
        "hdr": mode == "hdr",
        "night": mode == "night",
        "hdr_class": hdr_class,
        "hdr_score": hdr_score,
        "scene_id": scene_id,
        "iso": iso,
        "hdr_tuning": hdr_params(front, iso),
        "hdrd": hdrd_params(front),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_uses_hdrd_scene_and_iso() {
        let hdr = decision(1, 0.7, 0, 400.0, false);
        assert_eq!(hdr["mode"], "hdr");
        assert_eq!(hdr["shoot_mode"], 1);
        assert!(hdr["hdr_tuning"]["property"]["contrast"].is_string());
        assert_eq!(hdr["hdrd"]["hdr_check_iso"], "2000");

        let night = decision(0, 0.0, 8, 800.0, true);
        assert_eq!(night["mode"], "night");
        assert_eq!(night["shoot_mode"], 2);

        let auto = decision(0, 0.0, 0, 400.0, false);
        assert_eq!(auto["mode"], "auto");
        assert_eq!(auto["shoot_mode"], 0);
    }

    #[test]
    fn hdr_table_picks_iso_threshold() {
        let low = hdr_params(false, 400.0);
        assert_eq!(low["iso"], "400");
        let high = hdr_params(false, 9000.0);
        assert_eq!(high["iso"], "3200");
        let top = hdr_params(false, 20000.0);
        assert_eq!(top["iso"], "10000");
    }
}
