//! The Passport Photo panel: sizes for the print, a live readout of the crop the drawn
//! chin→crown line gives, and the exports that keep the printed size.

use super::{LightcraftApp, PhotoId, Tokens, divider, header, json, padded, text_button};

/// Passport / ID photos. The user drags chin→crown on the photo and says what that line must
/// measure on the print; the engine solves for the crop ([`lightcraft_engine::passport`]).
pub(super) fn passport(app: &mut LightcraftApp, ui: &mut egui::Ui, _id: PhotoId) {
    let t = Tokens::get(ui.ctx());
    header(ui, "Passport Photo");
    padded(ui, |ui| {
        ui.label(egui::RichText::new(crate::i18n::tr("Drag on the photo from the chin to the top of the head.")).color(t.text_dim));
        ui.add_space(8.0);
        let mut m = app.ui.passport.clone();
        let mm = |ui: &mut egui::Ui, label: &str, v: &mut f64, lo: f64, hi: f64| {
            ui.horizontal(|ui| {
                ui.label(crate::i18n::tr(label));
                ui.add(egui::DragValue::new(v).range(lo..=hi).speed(0.1).suffix(" mm"));
            });
        };
        mm(ui, "Head (chin to crown)", &mut m.head_mm, 1.0, 500.0);
        mm(ui, "Photo width", &mut m.width_mm, 5.0, 1000.0);
        mm(ui, "Photo height", &mut m.height_mm, 5.0, 1000.0);
        ui.checkbox(&mut m.straighten, crate::i18n::tr("Stand the head upright"));
        if m != app.ui.passport {
            app.ui.passport = m;
        }
    });
    let Some((chin, crown)) = app.ui.passport_line else {
        return;
    };
    let m = app.ui.passport.clone();
    let params = json!({
        "chin": [chin.x, chin.y],
        "crown": [crown.x, crown.y],
        "headMm": m.head_mm,
        "widthMm": m.width_mm,
        "heightMm": m.height_mm,
        "straighten": m.straighten,
    });
    divider(ui);
    // A dry run: it says what the crop would do, so the numbers on screen are the real ones.
    let planned = app.session.execute("passport.plan", &params);
    padded(ui, |ui| {
        match &planned {
            Ok(v) => {
                let f = |k: &str| v.get(k).and_then(serde_json::Value::as_f64).unwrap_or(0.0);
                let u = |k: &str| v.get(k).and_then(serde_json::Value::as_u64).unwrap_or(0);
                ui.label(format!("{} × {} px · 300 dpi", u("width"), u("height")));
                ui.label(format!("{} {:.1} mm", crate::i18n::tr("Head prints at"), f("headMm")));
                if v.get("shifted").and_then(serde_json::Value::as_bool).unwrap_or(false) {
                    ui.label(
                        egui::RichText::new(crate::i18n::tr("The crop ran off the edge and was moved, so the head is off centre.")).color(t.caution),
                    );
                }
            }
            Err(e) => {
                ui.label(egui::RichText::new(e.to_string()).color(t.caution));
            }
        }
        ui.add_space(8.0);
        if planned.is_ok() {
            if text_button(ui, "passportCrop", crate::i18n::tr("Apply Crop"), false).clicked() {
                let _ = app.run("passport.crop", params.clone());
            }
            ui.add_space(4.0);
            // the ordinary Export dialog would write full resolution at the default ppi, undoing
            // the sizing: this is the one that keeps it
            if text_button(ui, "passportPhoto", crate::i18n::tr("Export Photo…"), false).clicked() {
                let m = app.ui.passport.clone();
                let _ = app.run("app.passportPhoto", json!({"widthMm": m.width_mm, "heightMm": m.height_mm}));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(crate::i18n::tr("Sheet"));
                egui::ComboBox::from_id_salt("passportPaper").selected_text(app.ui.passport.paper.clone()).show_ui(ui, |ui| {
                    for (name, _, _) in lightcraft_engine::passport::PAPERS {
                        ui.selectable_value(&mut app.ui.passport.paper, (*name).into(), *name);
                    }
                });
            });
            ui.checkbox(&mut app.ui.passport.cut_marks, crate::i18n::tr("Cut marks"));
            if text_button(ui, "passportSheet", crate::i18n::tr("Export Print Sheet…"), false).clicked() {
                let m = app.ui.passport.clone();
                let _ = app.run(
                    "app.passportSheet",
                    json!({
                        "paper": m.paper,
                        "widthMm": m.width_mm,
                        "heightMm": m.height_mm,
                        "cutMarks": m.cut_marks,
                    }),
                );
            }
        }
    });
}
