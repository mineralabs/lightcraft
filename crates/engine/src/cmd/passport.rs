//! Passport / ID photo commands: size a crop from a chin→crown line the user drew, and tile
//! copies of the result on a print sheet at an exact physical size. The geometry lives in
//! [`crate::passport`]; this is the dispatch layer.

use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_active, point};
use crate::export::{ExportFormat, ExportOptions};
use crate::passport::{self, SheetSpec, Spec};
use crate::{Result, Session};
use lightcraft_catalog::PhotoId;
use lightcraft_pipeline::{OutputDepth, OutputSpace};

const PLAN: &str = "passport.plan";
const CROP: &str = "passport.crop";
const SHEET: &str = "passport.sheet";

fn active(s: &Session, c: &str) -> Result<PhotoId> {
    s.active().ok_or_else(|| bad(c, "no active photo"))
}

/// The oriented, uncropped pixel size the chin and crown points are normalized against.
fn frame(s: &Session, id: PhotoId) -> (f64, f64) {
    let p = s.catalog.photo(id);
    let (w, h) = p.map(|p| (p.width.max(1) as f64, p.height.max(1) as f64)).unwrap_or((3.0, 2.0));
    let swaps = p.map(|p| p.develop.orientation.swaps_axes()).unwrap_or(false);
    if swaps { (h, w) } else { (w, h) }
}

/// Everything but the two points is a [`Spec`] field; `deny_unknown_fields` then catches typos.
fn spec_of(p: &Value, c: &str) -> Result<Spec> {
    let mut o = p.as_object().cloned().unwrap_or_default();
    for k in ["chin", "crown", "id", "ids"] {
        o.remove(k);
    }
    let spec: Spec = serde_json::from_value(Value::Object(o)).map_err(|e| bad(c, e.to_string()))?;
    spec.validate().map_err(|e| bad(c, e))?;
    Ok(spec)
}

fn make_plan(s: &Session, p: &Value, c: &str) -> Result<(PhotoId, passport::Plan)> {
    let id = active(s, c)?;
    let chin = point(p, "chin").ok_or_else(|| bad(c, "`chin` needs [x, y] normalized 0..1"))?;
    let crown = point(p, "crown").ok_or_else(|| bad(c, "`crown` needs [x, y] normalized 0..1"))?;
    let spec = spec_of(p, c)?;
    let (w, h) = frame(s, id);
    let plan = passport::plan(chin, crown, w, h, &spec).map_err(|e| bad(c, e))?;
    Ok((id, plan))
}

fn plan_json(plan: &passport::Plan) -> Value {
    let r = plan.geometry.rect;
    json!({
        "rect": [r.x0, r.y0, r.x1, r.y1],
        "angle": plan.geometry.angle,
        "width": plan.out_w,
        "height": plan.out_h,
        "headMm": plan.head_mm,
        "shifted": plan.shifted,
    })
}

fn sheet_of(p: &Value, c: &str) -> Result<SheetSpec> {
    let mut o = p.as_object().cloned().unwrap_or_default();
    for k in ["path", "id", "ids", "quality"] {
        o.remove(k);
    }
    let sheet: SheetSpec = serde_json::from_value(Value::Object(o)).map_err(|e| bad(c, e.to_string()))?;
    Ok(sheet)
}

/// JPEG unless the name asks for something else; the sheet is a flat image either way.
fn format_for(path: &str) -> ExportFormat {
    let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "png" => ExportFormat::Png,
        "tif" | "tiff" => ExportFormat::Tiff,
        "webp" => ExportFormat::Webp,
        _ => ExportFormat::Jpeg,
    }
}

/// `passport.photo`: the active photo on its own, at exactly the printed size. The ordinary
/// Export dialog would write it at full resolution and the default ppi, which quietly undoes the
/// sizing — this is the export that matches what the Passport panel promised.
fn photo(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "passport.photo";
    let id = active(s, ID)?;
    let path = p.get("path").and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).ok_or_else(|| bad(ID, "missing path"))?.to_string();
    s.check_write_target(&path).map_err(|e| bad(ID, e))?;
    let f = |k: &str, d: f64| p.get(k).and_then(Value::as_f64).unwrap_or(d);
    let (width_mm, height_mm, dpi) = (f("widthMm", 35.0), f("heightMm", 45.0), f("dpi", 300.0));
    let (w, h) = passport::print_px(width_mm, height_mm, dpi).map_err(|e| bad(ID, e))?;
    let quality = p.get("quality").and_then(Value::as_u64).unwrap_or(95).clamp(1, 100) as u8;

    let job = s.export_job(id, w, h, OutputSpace::Srgb, OutputDepth::U8).map_err(|e| bad(ID, e))?;
    let image = job.run().rendered.map_err(|e| bad(ID, e))?.image;
    let out = passport::exact(&image, w, h).map_err(|e| bad(ID, e))?;
    let options = ExportOptions { format: format_for(&path), quality, ppi: dpi.round().clamp(1.0, f64::from(u16::MAX)) as u16, ..Default::default() };
    let bytes = crate::export::encode_image(&out, &options).map_err(|e| bad(ID, e))?;
    s.check_write_target(&path).map_err(|e| bad(ID, e))?;
    crate::export::write_file(&path, &bytes).map_err(|e| bad(ID, e))?;
    Ok(json!({"path": path, "width": w, "height": h, "dpi": dpi, "widthMm": width_mm, "heightMm": height_mm, "bytes": bytes.len()}))
}

fn sheet(s: &mut Session, p: &Value) -> Result<Value> {
    let id = active(s, SHEET)?;
    let path = p.get("path").and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).ok_or_else(|| bad(SHEET, "missing path"))?.to_string();
    s.check_write_target(&path).map_err(|e| bad(SHEET, e))?;
    let spec = sheet_of(p, SHEET)?;
    let l = spec.layout().map_err(|e| bad(SHEET, e))?;
    let quality = p.get("quality").and_then(Value::as_u64).unwrap_or(95).clamp(1, 100) as u8;

    let job = s.export_job(id, l.cell_w, l.cell_h, OutputSpace::Srgb, OutputDepth::U8).map_err(|e| bad(SHEET, e))?;
    let image = job.run().rendered.map_err(|e| bad(SHEET, e))?.image;
    let page = passport::compose(&image, &l, spec.cut_marks).map_err(|e| bad(SHEET, e))?;
    let options = ExportOptions {
        format: format_for(&path),
        quality,
        // The whole point of the sheet is that it prints at a known size, so the file says so.
        ppi: spec.dpi.round().clamp(1.0, f64::from(u16::MAX)) as u16,
        ..Default::default()
    };
    let bytes = crate::export::encode_image(&page, &options).map_err(|e| bad(SHEET, e))?;
    s.check_write_target(&path).map_err(|e| bad(SHEET, e))?;
    crate::export::write_file(&path, &bytes).map_err(|e| bad(SHEET, e))?;
    Ok(json!({
        "path": path,
        "cols": l.cols,
        "rows": l.rows,
        "count": l.count,
        "width": l.page_w,
        "height": l.page_h,
        "landscape": l.landscape,
        "bytes": bytes.len(),
    }))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            query "passport.plan",
            "Plan Passport Crop",
            [],
            None,
            "{chin: [x,y], crown: [x,y] (normalized 0..1 in the oriented, uncropped frame), headMm?, widthMm?, \
             heightMm?, dpi?, crownTopMm?, straighten?} → {rect, angle, width, height, headMm, shifted} — works \
             out the crop without applying it, for a live readout; `headMm` in the reply is what the head will \
             really measure and `shifted` says the crop had to move to stay inside the photo",
            has_active,
            |s, p| {
                let (_, plan) = make_plan(s, p, PLAN)?;
                Ok(plan_json(&plan))
            }
        ),
        cmd!(
            "passport.crop",
            "Passport Crop",
            [],
            None,
            "{chin: [x,y], crown: [x,y] (normalized 0..1 in the oriented, uncropped frame), headMm?: chin→crown \
             on the print (default 34), widthMm?: 35, heightMm?: 45, dpi?: 300, crownTopMm?: crown below the top \
             edge (default: 40% of the spare height), straighten?: stand the head upright (default true)} → \
             {rect, angle, width, height, headMm, shifted} — crops the active photo so the chin→crown line \
             prints at headMm on a widthMm × heightMm photo",
            has_active,
            |s, p| {
                let (id, plan) = make_plan(s, p, CROP)?;
                let mut d = (*s.develop_of(id).unwrap_or_default()).clone();
                d.crop.geometry = plan.geometry;
                // The millimetres are the constraint now; a leftover ratio lock would fight them.
                d.crop.aspect = None;
                s.set_develop(id, d, "Passport Crop")?;
                Ok(plan_json(&plan))
            }
        ),
        cmd!(
            query "passport.photo",
            "Export Passport Photo",
            [],
            None,
            "{path, widthMm?: 35, heightMm?: 45, dpi?: 300, quality?: 95} → {path, width, height, dpi, widthMm, \
             heightMm, bytes} — writes the active photo, as cropped, at exactly that printed size (35 × 45 mm at \
             300 dpi is 413 × 531 px) with the dpi written into the file. Crop first (passport.crop): a photo whose \
             shape does not match widthMm × heightMm is refused rather than squashed. Replaces an existing output, \
             never an original",
            has_active,
            photo
        ),
        cmd!(
            query "passport.sheet",
            "Export Passport Print Sheet",
            [],
            None,
            "{path, paper?: 4x6|5x7|6x8|a6|a5|a4|letter (default 4x6), sheetWidthMm?+sheetHeightMm?: a custom \
             sheet, widthMm?: 35, heightMm?: 45, dpi?: 300, marginMm?: 1, gapMm?: 0, cutMarks?: true, copies?: \
             fill the sheet, quality?: 95} → {path, cols, rows, count, width, height, landscape, bytes} — tiles \
             the active photo, as cropped, at its exact printed size, turning the sheet if that fits more on; cut \
             ticks go in the margins only, never over a photo. Crop first (passport.crop): a photo whose shape \
             does not match widthMm × heightMm is refused rather than squashed. Replaces an existing output, \
             never an original",
            has_active,
            sheet
        ),
    ]
}
