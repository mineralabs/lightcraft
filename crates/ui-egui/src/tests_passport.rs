//! Headless tests of the Passport tool: drawing the chin→crown line and turning it into a crop.

use std::time::Duration;

use serde_json::json;

use crate::headless::Headless;
use crate::state::{RightPanel, ViewMode};
use crate::{LightcraftApp, Services};

const T: Duration = Duration::from_secs(20);
const SETTLE: Duration = Duration::from_secs(120);

/// Drag chin→crown. Each step is its own request so it lands in its own frame, the way a real
/// pointer arrives: all of them in one frame would press and release before the overlay ever runs.
fn drag(h: &mut Headless, from: (f64, f64), via: &[(f64, f64)], to: (f64, f64)) {
    h.request("ui.pointer", json!({"events": [{"kind": "down", "x": from.0, "y": from.1}]}), T);
    h.settle(SETTLE);
    for q in via {
        h.request("ui.pointer", json!({"events": [{"kind": "move", "x": q.0, "y": q.1}]}), T);
        h.settle(SETTLE);
    }
    h.request("ui.pointer", json!({"events": [{"kind": "move", "x": to.0, "y": to.1}]}), T);
    h.settle(SETTLE);
    h.request("ui.pointer", json!({"events": [{"kind": "up", "x": to.0, "y": to.1}]}), T);
    h.settle(SETTLE);
}

/// A photo open in the Passport tool.
fn tool() -> (Headless, lightcraft_catalog::PhotoId) {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 900.0], 1.0);
    let id = h.app.session.visible_cloned()[1];
    h.request("engine.execute", json!({"command": "library.select", "params": {"ids": [id.0], "active": id.0}}), T);
    h.app.ui.view = ViewMode::Detail;
    let r = h.request("engine.execute", json!({"command": "panel.passport"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    assert_eq!(h.app.ui.right, RightPanel::Passport);
    (h, id)
}

/// Dragging chin→crown records the line. The chin must come from where the button went *down*:
/// `drag_started` only fires once the pointer has moved, so reading the position then would put
/// the chin wherever the drag happened to be noticed, and the head would print far too large.
#[test]
fn the_line_starts_where_the_drag_started_not_where_it_was_noticed() {
    let (mut h, _) = tool();
    drag(&mut h, (0.5, 0.70), &[(0.5, 0.55)], (0.5, 0.30));
    let (chin, crown) = h.app.ui.passport_line.expect("the drag records a line");
    assert!((chin.y - 0.70).abs() < 0.02, "chin at the press origin, got {}", chin.y);
    assert!((crown.y - 0.30).abs() < 0.02, "crown where the drag ended, got {}", crown.y);
}

/// The whole point: the drawn line prints at the size asked for, on a photo of the size asked for.
#[test]
fn applying_the_crop_sizes_the_head_and_the_photo() {
    let (mut h, id) = tool();
    let params = json!({
        "chin": [0.5, 0.70], "crown": [0.5, 0.30],
        "headMm": 34.0, "widthMm": 35.0, "heightMm": 45.0,
    });
    let r = h.request("engine.execute", json!({"command": "passport.crop", "params": params}), T);
    assert_eq!(r["ok"], true, "{r}");
    let result = &r["result"];
    assert_eq!(result["width"], 413, "35 mm at 300 dpi");
    assert_eq!(result["height"], 531, "45 mm at 300 dpi");
    assert!((result["headMm"].as_f64().unwrap_or_default() - 34.0).abs() < 0.01, "{result}");
    h.settle(SETTLE);
    // the crop really landed on the photo, in the printed photo's proportions
    let photo = h.app.session.catalog.photo(id).cloned().expect("photo");
    let rect = photo.develop.crop.geometry.rect;
    let (w, h_px) = (photo.width.max(1) as f64, photo.height.max(1) as f64);
    let aspect = ((rect.x1 - rect.x0) * w) / ((rect.y1 - rect.y0) * h_px);
    assert!((aspect - 35.0 / 45.0).abs() < 0.01, "crop is {aspect:.4}, want {:.4}", 35.0 / 45.0);
}

/// The Passport tool measures against the whole photo, so the loupe must keep showing it
/// uncropped even after a crop is applied — otherwise the next line is drawn in the wrong frame.
#[test]
fn the_loupe_stays_uncropped_while_the_tool_is_open() {
    let (mut h, id) = tool();
    let params = json!({"chin": [0.5, 0.70], "crown": [0.5, 0.30]});
    h.request("engine.execute", json!({"command": "passport.crop", "params": params}), T);
    h.settle(SETTLE);
    let cropped = h.app.session.catalog.photo(id).map(|p| p.develop.crop.geometry.rect).unwrap_or_default();
    assert!(cropped.x0 > 0.0 || cropped.y0 > 0.0, "a crop was applied");
    // the drawn line is still where it was put, in the uncropped frame
    let before = h.app.ui.passport_line;
    drag(&mut h, (0.5, 0.70), &[(0.5, 0.50)], (0.5, 0.30));
    let (chin, _) = h.app.ui.passport_line.expect("line");
    assert_ne!(Some((chin, chin)), before);
    assert!((chin.y - 0.70).abs() < 0.02, "still the uncropped frame, got {}", chin.y);
}

/// A line too short to be a measurement is refused rather than producing a wild crop.
#[test]
fn a_stray_click_does_not_become_a_measurement() {
    let (mut h, _) = tool();
    drag(&mut h, (0.5, 0.5), &[], (0.5, 0.505));
    assert!(h.app.ui.passport_line.is_none(), "too short to keep");
    let params = json!({"chin": [0.5, 0.5], "crown": [0.5, 0.505]});
    let r = h.request("engine.execute", json!({"command": "passport.crop", "params": params}), T);
    assert_eq!(r["ok"], false, "the engine refuses it too: {r}");
}
