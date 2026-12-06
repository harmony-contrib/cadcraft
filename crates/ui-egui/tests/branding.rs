//! An embedding host supplies its identity without changing the engine or hiding credits.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{Branding, CadApp, Services};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn brand() -> Branding {
    static ICON: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let icon = ICON.get_or_init(|| {
        // An original solid tile, generated in memory: no upstream artwork in this test.
        let image = image::RgbaImage::from_pixel(16, 16, image::Rgba([35, 145, 190, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    });
    Branding { name: "Dimrune", icon_png: icon, attribution: "Dimrune, based on CADCraft (MIT OR Apache-2.0)." }
}

#[test]
fn host_identity_reaches_home_title_and_about_without_hiding_credits() {
    let mut app = CadApp::new(Session::empty(), Services::default());
    assert_eq!(app.display_name(), "CADCraft");
    assert_eq!(app.window_title(), "CADCraft");
    app.services.branding = Some(brand());
    assert_eq!(app.display_name(), "Dimrune");
    assert_eq!(app.window_title(), "Dimrune");

    let shots = std::env::var_os("CADCRAFT_BRANDING_SHOTS").map(std::path::PathBuf::from);
    let builder = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(egui::vec2(1200.0, 800.0));
    let builder = if shots.is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    assert!(h.output().shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Dimrune")));
    assert!(h.output().viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, egui::ViewportCommand::Title(t) if t == "Dimrune"))));
    if let Some(path) = &shots {
        std::fs::create_dir_all(path).unwrap();
        h.render().unwrap().save(path.join("home.png")).unwrap();
    }
    h.state_mut().run("ui.dialog.about", serde_json::Value::Null).unwrap();
    h.run_steps(5);
    assert!(h.query_by_label("About Dimrune").is_some());
    assert!(h.query_by_label(brand().attribution).is_some());
    h.get_by_label("Contributors").click();
    h.run_steps(3);
    assert!(h.query_by_label("Models").is_some());
    h.get_by_label("About").click();
    h.run_steps(3);
    if let Some(path) = &shots {
        h.render().unwrap().save(path.join("about.png")).unwrap();
    }
    h.state_mut().run("new", serde_json::json!({})).unwrap();
    assert!(h.state().window_title().ends_with(" — Dimrune"));
}
