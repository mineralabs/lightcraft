//! Passport / ID photos: a chin→crown line turned into a crop that prints the head at an exact
//! height, and copies of a photo tiled on a print sheet at an exact physical size.
//!
//! Passport standards size the *head*, not the frame: Australia asks for 32–36 mm from chin to
//! crown on a 35–40 × 45–50 mm photo. No aspect-ratio crop can express that, because the scale
//! depends on how large the head happens to be in the photo. So the measurement has to come from
//! the picture: the user draws chin→crown, says how long that line must print, and [`plan`] solves
//! for the crop rectangle (and, optionally, the straighten angle that stands the head upright).
//!
//! The sheet half ([`SheetSpec`]) is deliberately not the contact sheet: a contact sheet fits
//! images into cells, while here the printed millimetres are the whole point, so cells are sized
//! in millimetres and the image is resampled to fit them exactly. There is no printed scale bar —
//! the photos are their own reference: if a cut photo does not measure `widthMm`, the print was
//! scaled.

use lightcraft_geom::{Affine, CropGeometry, Point, Rect};
use lightcraft_raster::{Rgba8, resample};
use serde::{Deserialize, Serialize};

const MM_PER_INCH: f64 = 25.4;

/// Spare height placed *above* the crown; the rest goes below the chin. Passport photos put a
/// little more room under the chin than over the hair, which is what this leans towards.
const CROWN_TOP_FRACTION: f64 = 0.4;

/// A sheet is capped well below the point where an allocation could surprise anyone.
const MAX_SHEET_PX: usize = 120_000_000;

pub fn mm_to_px(mm: f64, dpi: f64) -> f64 {
    mm * dpi / MM_PER_INCH
}

pub fn px_to_mm(px: f64, dpi: f64) -> f64 {
    px * MM_PER_INCH / dpi.max(1e-6)
}

/// What the printed photo must measure.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Spec {
    /// Chin→crown height on the print, in millimetres (Australia: 32–36).
    pub head_mm: f64,
    pub width_mm: f64,
    pub height_mm: f64,
    pub dpi: f64,
    /// Crown below the top edge, in millimetres; `None` uses [`CROWN_TOP_FRACTION`].
    pub crown_top_mm: Option<f64>,
    /// Turn the photo so the chin→crown line stands upright.
    pub straighten: bool,
}

impl Default for Spec {
    fn default() -> Self {
        Self { head_mm: 34.0, width_mm: 35.0, height_mm: 45.0, dpi: 300.0, crown_top_mm: None, straighten: true }
    }
}

impl Spec {
    pub fn validate(&self) -> Result<(), String> {
        if ![self.head_mm, self.width_mm, self.height_mm, self.dpi].iter().all(|v| v.is_finite()) {
            return Err("headMm, widthMm, heightMm and dpi must be numbers".into());
        }
        if !(1.0..=500.0).contains(&self.head_mm) {
            return Err("headMm must be 1–500".into());
        }
        if !(5.0..=1000.0).contains(&self.width_mm) || !(5.0..=1000.0).contains(&self.height_mm) {
            return Err("widthMm and heightMm must be 5–1000".into());
        }
        if !(50.0..=1200.0).contains(&self.dpi) {
            return Err("dpi must be 50–1200".into());
        }
        if self.head_mm >= self.height_mm {
            return Err("headMm must be smaller than heightMm: the head has to fit inside the photo".into());
        }
        if let Some(t) = self.crown_top_mm
            && (!t.is_finite() || t < 0.0 || t + self.head_mm > self.height_mm)
        {
            return Err("crownTopMm must leave room for the whole head inside heightMm".into());
        }
        Ok(())
    }

    /// Output size in pixels, at least 1 × 1. `validate` has already bounded the inputs.
    pub fn out_px(&self) -> (usize, usize) {
        print_px(self.width_mm, self.height_mm, self.dpi).unwrap_or((1, 1))
    }

    fn crown_top(&self) -> f64 {
        self.crown_top_mm.unwrap_or((self.height_mm - self.head_mm) * CROWN_TOP_FRACTION)
    }
}

/// The crop that satisfies a [`Spec`], plus what it will really come out as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub geometry: CropGeometry,
    pub out_w: usize,
    pub out_h: usize,
    /// What the head will actually measure, once the crop has been kept inside the photo. Equal to
    /// `spec.head_mm` unless the crop had to be pulled in.
    pub head_mm: f64,
    /// The crop ran past an edge and was moved, so the head is no longer centred.
    pub shifted: bool,
}

/// Solve for the crop that prints `chin`→`crown` at `spec.head_mm`.
///
/// `chin` and `crown` are normalized (0..1) in the oriented, uncropped frame — the coordinates the
/// loupe overlays and `geometry.guides` already use. `w × h` are that frame's pixel dimensions.
pub fn plan(chin: Point, crown: Point, w: f64, h: f64, spec: &Spec) -> Result<Plan, String> {
    spec.validate()?;
    if !(w.is_finite() && h.is_finite()) || w < 1.0 || h < 1.0 {
        return Err("the photo has no usable size".into());
    }
    if ![chin.x, chin.y, crown.x, crown.y].iter().all(|v| v.is_finite()) {
        return Err("the chin and crown points must be numbers".into());
    }
    let (cp, kp) = (Point::new(chin.x * w, chin.y * h), Point::new(crown.x * w, crown.y * h));
    // The line measures the same whichever end it was drawn from, and in an upright photo the chin
    // is the lower end: a line dragged from the crown down is taken the other way round.
    let (cp, kp) = if cp.y < kp.y { (kp, cp) } else { (cp, kp) };
    let (dx, dy) = (cp.x - kp.x, cp.y - kp.y);
    let len = dx.hypot(dy);
    // Anything this short is a stray click rather than a measurement.
    if len < w.hypot(h) * 0.02 {
        return Err("the chin→crown line is too short to measure; drag from the chin to the top of the head".into());
    }
    // Clockwise-positive rotation (y down) that stands the line upright: it sends (dx, dy) to
    // (0, len), so the crop's own frame has the head vertical.
    let angle = if spec.straighten { dx.atan2(dy).to_degrees() } else { 0.0 };
    if !(-45.0..=45.0).contains(&angle) {
        return Err("the chin→crown line is more sideways than upright; drag from the chin to the top of the head".into());
    }
    let straighten = Affine::rotate_about(angle.to_radians(), Point::new(w / 2.0, h / 2.0));
    let (cs, ks) = (straighten.apply(cp), straighten.apply(kp));

    // Output pixels per source pixel.
    let scale = mm_to_px(spec.head_mm, spec.dpi) / len;
    let (out_w, out_h) = spec.out_px();
    if !scale.is_finite() || scale <= 0.0 {
        return Err("the chin→crown line gives no usable scale".into());
    }
    let (crop_w, crop_h) = (out_w as f64 / scale, out_h as f64 / scale);
    if crop_w > w + 0.5 || crop_h > h + 0.5 {
        return Err(format!(
            "the head fills too much of the frame to leave the margins a {:.0} × {:.0} mm photo needs \
             (it would need {:.0} × {:.0} px of a {:.0} × {:.0} px photo); re-shoot with more space around the head",
            spec.width_mm, spec.height_mm, crop_w, crop_h, w, h
        ));
    }
    // Centre on the head's own axis, and hang it below the crown by the requested margin.
    let mid_x = (cs.x + ks.x) / 2.0;
    let (want_left, want_top) = (mid_x - crop_w / 2.0, ks.y - mm_to_px(spec.crown_top(), spec.dpi) / scale);
    let left = want_left.clamp(0.0, (w - crop_w).max(0.0));
    let top = want_top.clamp(0.0, (h - crop_h).max(0.0));
    let shifted = (left - want_left).abs() > 0.5 || (top - want_top).abs() > 0.5;

    let rect = Rect::new(left / w, top / h, (left + crop_w) / w, (top + crop_h) / h);
    let geometry = CropGeometry { rect, angle }.constrained(w, h);
    // A steep angle can make `constrained` pull the box in; the output size is fixed, so a smaller
    // box means a bigger head. Report what it will really be rather than the number that was asked for.
    let got_h = (geometry.rect.y1 - geometry.rect.y0) * h;
    let head_mm = if got_h > 1e-9 { spec.head_mm * (crop_h / got_h) } else { spec.head_mm };
    Ok(Plan { geometry, out_w, out_h, head_mm, shifted })
}

// ---------------------------------------------------------------------------------------------
// Print sheets

/// Paper sizes in millimetres, portrait.
pub const PAPERS: &[(&str, f64, f64)] = &[
    ("4x6", 101.6, 152.4),
    ("5x7", 127.0, 177.8),
    ("6x8", 152.4, 203.2),
    ("a6", 105.0, 148.0),
    ("a5", 148.0, 210.0),
    ("a4", 210.0, 297.0),
    ("letter", 215.9, 279.4),
];

fn paper_names() -> String {
    PAPERS.iter().map(|(n, _, _)| *n).collect::<Vec<_>>().join(", ")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct SheetSpec {
    /// One of [`PAPERS`]; ignored when `sheetWidthMm` and `sheetHeightMm` are both given.
    pub paper: String,
    pub sheet_width_mm: Option<f64>,
    pub sheet_height_mm: Option<f64>,
    /// The printed size of one photo.
    pub width_mm: f64,
    pub height_mm: f64,
    pub dpi: f64,
    /// Unprinted border; the cut ticks live here, so leave at least a millimetre for them.
    pub margin_mm: f64,
    /// Space between photos. Zero butts them together, so one cut serves two.
    pub gap_mm: f64,
    /// Tick marks in the margins lining up with every cut, so nothing is drawn over a photo.
    pub cut_marks: bool,
    /// How many copies; `None` fills the sheet.
    pub copies: Option<usize>,
}

impl Default for SheetSpec {
    fn default() -> Self {
        Self {
            paper: "4x6".into(),
            sheet_width_mm: None,
            sheet_height_mm: None,
            width_mm: 35.0,
            height_mm: 45.0,
            dpi: 300.0,
            margin_mm: 1.0,
            gap_mm: 0.0,
            cut_marks: true,
            copies: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetLayout {
    pub page_w: usize,
    pub page_h: usize,
    pub cell_w: usize,
    pub cell_h: usize,
    pub gap: usize,
    pub cols: usize,
    pub rows: usize,
    pub origin_x: usize,
    pub origin_y: usize,
    /// Photos actually placed (`cols * rows`, or fewer when `copies` asks for fewer).
    pub count: usize,
    /// True when the sheet was turned to fit more photos on.
    pub landscape: bool,
}

impl SheetSpec {
    fn sheet_mm(&self) -> Result<(f64, f64), String> {
        match (self.sheet_width_mm, self.sheet_height_mm) {
            (Some(w), Some(h)) => {
                if !(w.is_finite() && h.is_finite()) || !(20.0..=2000.0).contains(&w) || !(20.0..=2000.0).contains(&h) {
                    return Err("sheetWidthMm and sheetHeightMm must be 20–2000".into());
                }
                Ok((w, h))
            }
            (None, None) => PAPERS
                .iter()
                .find(|(n, _, _)| n.eq_ignore_ascii_case(self.paper.trim()))
                .map(|&(_, w, h)| (w, h))
                .ok_or_else(|| format!("paper must be one of {} (or give both sheetWidthMm and sheetHeightMm)", paper_names())),
            _ => Err("give both sheetWidthMm and sheetHeightMm, or neither".into()),
        }
    }

    pub fn layout(&self) -> Result<SheetLayout, String> {
        if ![self.width_mm, self.height_mm, self.dpi, self.margin_mm, self.gap_mm].iter().all(|v| v.is_finite()) {
            return Err("the sheet sizes must be numbers".into());
        }
        if !(5.0..=1000.0).contains(&self.width_mm) || !(5.0..=1000.0).contains(&self.height_mm) {
            return Err("widthMm and heightMm must be 5–1000".into());
        }
        if !(50.0..=1200.0).contains(&self.dpi) {
            return Err("dpi must be 50–1200".into());
        }
        if !(0.0..=100.0).contains(&self.margin_mm) || !(0.0..=100.0).contains(&self.gap_mm) {
            return Err("marginMm and gapMm must be 0–100".into());
        }
        let (pw, ph) = self.sheet_mm()?;
        // Try the sheet both ways round and keep whichever holds more photos.
        let grid = |sw: f64, sh: f64| -> (usize, usize) {
            let fit = |usable: f64, cell: f64| {
                if cell <= 0.0 || usable < cell {
                    return 0;
                }
                (((usable + self.gap_mm) / (cell + self.gap_mm)).floor()).clamp(0.0, 1000.0) as usize
            };
            (fit(sw - 2.0 * self.margin_mm, self.width_mm), fit(sh - 2.0 * self.margin_mm, self.height_mm))
        };
        let (upright, turned) = (grid(pw, ph), grid(ph, pw));
        let landscape = turned.0 * turned.1 > upright.0 * upright.1;
        let (cols, rows) = if landscape { turned } else { upright };
        let (sheet_w, sheet_h) = if landscape { (ph, pw) } else { (pw, ph) };
        if cols == 0 || rows == 0 {
            return Err(format!(
                "a {:.0} × {:.0} mm photo does not fit on {:.0} × {:.0} mm with a {:.0} mm margin",
                self.width_mm, self.height_mm, pw, ph, self.margin_mm
            ));
        }
        let px = |mm: f64| mm_to_px(mm, self.dpi).round().clamp(1.0, 100_000.0) as usize;
        let (page_w, page_h) = (px(sheet_w), px(sheet_h));
        if page_w.saturating_mul(page_h) > MAX_SHEET_PX {
            return Err("that sheet size and dpi make too large an image; lower the dpi".into());
        }
        let (cell_w, cell_h) = (px(self.width_mm), px(self.height_mm));
        let gap = mm_to_px(self.gap_mm, self.dpi).round().clamp(0.0, 10_000.0) as usize;
        let grid_w = cols * cell_w + cols.saturating_sub(1) * gap;
        let grid_h = rows * cell_h + rows.saturating_sub(1) * gap;
        if grid_w > page_w || grid_h > page_h {
            return Err("the photos do not fit the sheet once rounded to pixels; lower the margin or the dpi".into());
        }
        let count = match self.copies {
            Some(n) => n.min(cols * rows),
            None => cols * rows,
        };
        if count == 0 {
            return Err("copies must be at least 1".into());
        }
        Ok(SheetLayout {
            page_w,
            page_h,
            cell_w,
            cell_h,
            gap,
            cols,
            rows,
            origin_x: (page_w - grid_w) / 2,
            origin_y: (page_h - grid_h) / 2,
            count,
            landscape,
        })
    }
}

/// Output size in pixels for a printed size, so one photo and a sheet cell agree exactly.
pub fn print_px(width_mm: f64, height_mm: f64, dpi: f64) -> Result<(usize, usize), String> {
    if ![width_mm, height_mm, dpi].iter().all(|v| v.is_finite()) {
        return Err("widthMm, heightMm and dpi must be numbers".into());
    }
    if !(5.0..=1000.0).contains(&width_mm) || !(5.0..=1000.0).contains(&height_mm) {
        return Err("widthMm and heightMm must be 5–1000".into());
    }
    if !(50.0..=1200.0).contains(&dpi) {
        return Err("dpi must be 50–1200".into());
    }
    let px = |mm: f64| mm_to_px(mm, dpi).round().clamp(1.0, 100_000.0) as usize;
    Ok((px(width_mm), px(height_mm)))
}

/// `photo` at exactly `w × h`. Resampling here absorbs a pixel of rounding, not a reshape: a photo
/// that was never cropped to the printed size is refused rather than squashed.
pub fn exact(photo: &Rgba8, w: usize, h: usize) -> Result<Rgba8, String> {
    if photo.width == 0 || photo.height == 0 || w == 0 || h == 0 {
        return Err("the photo is empty".into());
    }
    let (want, got) = (w as f64 / h as f64, photo.width as f64 / photo.height as f64);
    if (got - want).abs() > want * 0.02 {
        return Err(format!("the photo is {:.3}:1 but the printed size is {:.3}:1; crop it to the passport size first (passport.crop)", got, want));
    }
    Ok(if photo.width == w && photo.height == h { photo.clone() } else { resize_rgba8(photo, w, h) })
}

/// Tile `photo` onto a white sheet, each copy at the cell's exact pixel size.
pub fn compose(photo: &Rgba8, l: &SheetLayout, cut_marks: bool) -> Result<Rgba8, String> {
    let cell = &exact(photo, l.cell_w, l.cell_h)?;
    let mut page = Rgba8::filled(l.page_w, l.page_h, [255; 4]);
    for slot in 0..l.count {
        let (col, row) = (slot % l.cols, slot / l.cols);
        let x = l.origin_x + col * (l.cell_w + l.gap);
        let y = l.origin_y + row * (l.cell_h + l.gap);
        crate::contact_sheet::blit(&mut page, cell, x, y)?;
    }
    if cut_marks {
        draw_cut_marks(&mut page, l);
    }
    Ok(page)
}

/// The shared resampler only takes float pixels, so 8-bit images go through it and come back.
/// Lanczos rings a little past the ends of the range, hence the clamp.
fn resize_rgba8(img: &Rgba8, w: usize, h: usize) -> Rgba8 {
    let float = lightcraft_raster::Image::<[f32; 4]> {
        width: img.width,
        height: img.height,
        data: img.data.iter().map(|p| [f32::from(p[0]), f32::from(p[1]), f32::from(p[2]), f32::from(p[3])]).collect(),
    };
    let out = resample::resize(&float, w, h, resample::Filter::Lanczos3);
    let to_u8 = |v: f32| v.clamp(0.0, 255.0).round() as u8;
    Rgba8 { width: out.width, height: out.height, data: out.data.iter().map(|p| [to_u8(p[0]), to_u8(p[1]), to_u8(p[2]), to_u8(p[3])]).collect() }
}

/// Ticks in the margins only, lined up with every cut. Nothing is drawn over a photo, so a photo
/// stays usable even if it is cut slightly wide.
fn draw_cut_marks(page: &mut Rgba8, l: &SheetLayout) {
    const INK: [u8; 4] = [0, 0, 0, 255];
    const GAP: usize = 2; // white between a tick and the photo it points at
    let (pw, ph) = (page.width, page.height);
    let grid_w = l.cols * l.cell_w + l.cols.saturating_sub(1) * l.gap;
    let grid_h = l.rows * l.cell_h + l.rows.saturating_sub(1) * l.gap;
    // Ticks stay inside the margin they are drawn in, so they never touch a photo.
    let up = l.origin_y.saturating_sub(GAP).min(24);
    let down = ph.saturating_sub(l.origin_y + grid_h + GAP).min(24);
    let leftward = l.origin_x.saturating_sub(GAP).min(24);
    let rightward = pw.saturating_sub(l.origin_x + grid_w + GAP).min(24);
    let mut dot = |x: usize, y: usize| {
        if x < pw
            && y < ph
            && let Some(p) = page.data.get_mut(y * pw + x)
        {
            *p = INK;
        }
    };
    // Both edges of every cell, so a gap between photos gets a tick each side.
    for col in 0..l.cols {
        let left = l.origin_x + col * (l.cell_w + l.gap);
        for x in [left, left + l.cell_w] {
            for t in 0..up {
                dot(x, l.origin_y - GAP - t);
            }
            for t in 0..down {
                dot(x, l.origin_y + grid_h + GAP + t);
            }
        }
    }
    for row in 0..l.rows {
        let top = l.origin_y + row * (l.cell_h + l.gap);
        for y in [top, top + l.cell_h] {
            for t in 0..leftward {
                dot(l.origin_x - GAP - t, y);
            }
            for t in 0..rightward {
                dot(l.origin_x + grid_w + GAP + t, y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    #[test]
    fn upright_line_sizes_the_head_exactly() {
        let spec = Spec::default(); // 34 mm head, 35 × 45 mm, 300 dpi
        let (w, h) = (1000.0, 1500.0);
        // chin→crown spans 0.4 of the height = 600 px
        let p = plan(pt(0.5, 0.7), pt(0.5, 0.3), w, h, &spec).unwrap();
        assert_eq!((p.out_w, p.out_h), (413, 531));
        assert!((p.head_mm - 34.0).abs() < 1e-6, "head {}", p.head_mm);
        assert_eq!(p.geometry.angle, 0.0);
        assert!(!p.shifted);
        // the crop keeps the output's aspect ratio
        let r = p.geometry.rect;
        let (cw, ch) = ((r.x1 - r.x0) * w, (r.y1 - r.y0) * h);
        assert!((cw / ch - 413.0 / 531.0).abs() < 1e-3, "{cw} x {ch}");
        // and the head really is 34 mm of the 45 mm height
        let scale = 531.0 / ch;
        assert!((600.0 * scale - mm_to_px(34.0, 300.0)).abs() < 0.5);
    }

    #[test]
    fn crown_margin_lands_where_asked() {
        let spec = Spec { crown_top_mm: Some(5.0), ..Spec::default() };
        let (w, h) = (1000.0, 1500.0);
        let p = plan(pt(0.5, 0.7), pt(0.5, 0.3), w, h, &spec).unwrap();
        let r = p.geometry.rect;
        let ch = (r.y1 - r.y0) * h;
        let scale = p.out_h as f64 / ch;
        // crown is 0.3 * 1500 = 450 px down; the crop top must sit 5 mm above it
        let crown_from_top = (0.3 * h - r.y0 * h) * scale;
        assert!((crown_from_top - mm_to_px(5.0, 300.0)).abs() < 1.0, "{crown_from_top}");
    }

    #[test]
    fn a_tilted_line_is_straightened_upright() {
        let spec = Spec::default();
        let (w, h) = (2000.0, 2000.0);
        // head leaning: chin is right of and below the crown
        let p = plan(pt(0.55, 0.70), pt(0.45, 0.30), w, h, &spec).unwrap();
        let expect = (0.10f64 * w).atan2(0.40 * h).to_degrees();
        assert!((p.geometry.angle - expect).abs() < 1e-6, "{} vs {expect}", p.geometry.angle);
        // after straightening the two points share an x, so the crop centres on the head
        let m = Affine::rotate_about(p.geometry.angle.to_radians(), Point::new(w / 2.0, h / 2.0));
        let (c, k) = (m.apply(Point::new(0.55 * w, 0.70 * h)), m.apply(Point::new(0.45 * w, 0.30 * h)));
        assert!((c.x - k.x).abs() < 1e-6, "{} vs {}", c.x, k.x);
    }

    #[test]
    fn a_line_drawn_from_the_crown_down_plans_the_same_crop() {
        let spec = Spec::default();
        let up = plan(pt(0.55, 0.70), pt(0.45, 0.30), 2000.0, 2000.0, &spec).unwrap();
        let down = plan(pt(0.45, 0.30), pt(0.55, 0.70), 2000.0, 2000.0, &spec).unwrap();
        assert_eq!(up, down);
    }

    #[test]
    fn not_straightening_leaves_the_angle_alone() {
        let spec = Spec { straighten: false, ..Spec::default() };
        let p = plan(pt(0.55, 0.70), pt(0.45, 0.30), 2000.0, 2000.0, &spec).unwrap();
        assert_eq!(p.geometry.angle, 0.0);
    }

    #[test]
    fn a_crop_running_off_the_edge_is_moved_and_says_so() {
        let spec = Spec::default();
        // head hard against the left edge: the crop wants to start at a negative x
        let p = plan(pt(0.02, 0.7), pt(0.02, 0.3), 1000.0, 1500.0, &spec).unwrap();
        assert!(p.shifted);
        assert!(p.geometry.rect.x0 >= -1e-9);
    }

    #[test]
    fn rejects_lines_and_sizes_that_cannot_work() {
        let spec = Spec::default();
        // a stray click
        assert!(plan(pt(0.5, 0.5), pt(0.5, 0.505), 1000.0, 1500.0, &spec).is_err());
        // drawn sideways
        assert!(plan(pt(0.2, 0.5), pt(0.8, 0.5), 1000.0, 1500.0, &spec).is_err());
        // a head bigger than the photo it has to sit in
        assert!(Spec { head_mm: 50.0, height_mm: 45.0, ..spec }.validate().is_err());
        // not enough room around the head: the line spans almost the whole frame
        assert!(plan(pt(0.5, 0.99), pt(0.5, 0.01), 1000.0, 1500.0, &spec).is_err());
        assert!(plan(pt(f64::NAN, 0.5), pt(0.5, 0.3), 1000.0, 1500.0, &spec).is_err());
    }

    #[test]
    fn four_by_six_turns_itself_to_fit_more_on() {
        // 35 × 45 fits 8 on a turned 4×6 (4 across × 2 down) but only 6 upright
        let l = SheetSpec::default().layout().unwrap();
        assert!(l.landscape);
        assert_eq!((l.cols, l.rows, l.count), (4, 2, 8));
        assert_eq!((l.page_w, l.page_h), (1800, 1200));
        assert_eq!((l.cell_w, l.cell_h), (413, 531));
    }

    #[test]
    fn forty_by_fifty_fits_six() {
        let s = SheetSpec { width_mm: 40.0, height_mm: 50.0, ..SheetSpec::default() };
        let l = s.layout().unwrap();
        assert_eq!(l.count, 6);
        assert_eq!((l.cols, l.rows), (2, 3));
        assert!(!l.landscape);
    }

    #[test]
    fn copies_can_ask_for_fewer() {
        let s = SheetSpec { copies: Some(3), ..SheetSpec::default() };
        assert_eq!(s.layout().unwrap().count, 3);
        let s = SheetSpec { copies: Some(99), ..SheetSpec::default() };
        assert_eq!(s.layout().unwrap().count, 8, "capped at what fits");
    }

    #[test]
    fn sheets_that_cannot_work_are_refused() {
        assert!(SheetSpec { paper: "a3".into(), ..SheetSpec::default() }.layout().is_err());
        assert!(SheetSpec { width_mm: 200.0, height_mm: 300.0, ..SheetSpec::default() }.layout().is_err());
        assert!(SheetSpec { sheet_width_mm: Some(100.0), ..SheetSpec::default() }.layout().is_err());
        assert!(SheetSpec { dpi: 5000.0, ..SheetSpec::default() }.layout().is_err());
    }

    #[test]
    fn compose_fills_the_page_and_resizes_to_the_cell() {
        let l = SheetSpec::default().layout().unwrap();
        // deliberately the wrong size: compose must resample it to the cell
        let photo = Rgba8::filled(100, 129, [10, 20, 30, 255]); // 0.775:1, same shape as 35x45
        let page = compose(&photo, &l, true).unwrap();
        assert_eq!((page.width, page.height), (1800, 1200));
        let at = |x: usize, y: usize| page.data.get(y * page.width + x).copied().unwrap_or([0; 4]);
        assert_eq!(at(l.origin_x + 5, l.origin_y + 5), [10, 20, 30, 255], "photo drawn");
        assert_eq!(at(2, 2), [255, 255, 255, 255], "corner stays white");
    }

    #[test]
    fn a_photo_of_the_wrong_shape_is_refused_not_squashed() {
        let l = SheetSpec::default().layout().unwrap();
        let uncropped = Rgba8::filled(600, 400, [0, 0, 0, 255]); // 3:2 straight off a camera
        let e = compose(&uncropped, &l, false).unwrap_err();
        assert!(e.contains("crop it to the passport size first"), "{e}");
    }

    #[test]
    fn a_printed_size_is_the_same_pixels_alone_or_on_a_sheet() {
        // what the panel promises for Australia: 35 x 45 mm at 300 dpi
        assert_eq!(print_px(35.0, 45.0, 300.0).unwrap(), (413, 531));
        assert_eq!(print_px(40.0, 50.0, 300.0).unwrap(), (472, 591));
        // a single photo and a sheet cell must agree, or cut photos would differ from loose ones
        let l = SheetSpec::default().layout().unwrap();
        assert_eq!(print_px(35.0, 45.0, 300.0).unwrap(), (l.cell_w, l.cell_h));
        assert!(print_px(35.0, 45.0, 5000.0).is_err(), "dpi out of range");
        assert!(print_px(0.0, 45.0, 300.0).is_err(), "size out of range");
    }

    #[test]
    fn exact_resizes_rounding_but_refuses_a_reshape() {
        let near = Rgba8::filled(412, 530, [7, 8, 9, 255]); // a pixel of rounding
        let out = exact(&near, 413, 531).unwrap();
        assert_eq!((out.width, out.height), (413, 531));
        let wrong = Rgba8::filled(600, 400, [0, 0, 0, 255]); // straight off a camera
        assert!(exact(&wrong, 413, 531).is_err());
    }

    #[test]
    fn custom_sheet_sizes_work() {
        let s = SheetSpec { sheet_width_mm: Some(100.0), sheet_height_mm: Some(100.0), ..SheetSpec::default() };
        let l = s.layout().unwrap();
        assert_eq!((l.cols, l.rows), (2, 2));
    }
}
