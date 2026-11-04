//! Identity supplied by an embedding application, separate from the drawing format.

/// Host-owned display name, PNG icon and attribution. `None` in [`crate::Services`]
/// retains CADCraft's identity; contributor and model credits remain available in About.
#[derive(Clone, Copy, Debug)]
pub struct Branding {
    pub name: &'static str,
    pub icon_png: &'static [u8],
    pub attribution: &'static str,
}

#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos"), feature = "upstream-branding"))]
pub(crate) const UPSTREAM_ICON: Option<&[u8]> = Some(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.cadcraft.png"));
#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos"), not(feature = "upstream-branding")))]
pub(crate) const UPSTREAM_ICON: Option<&[u8]> = None;

/// Substitute the host name after translation, preserving the surrounding wording.
pub(crate) fn label(branding: Option<Branding>, translated: &str) -> String {
    branding.map_or_else(|| translated.to_owned(), |brand| translated.replace("CADCraft", brand.name))
}

impl Branding {
    fn texture(self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let key = egui::Id::unique(("cadcraft-host-brand", self.icon_png.as_ptr(), self.icon_png.len()));
        ctx.data(|data| data.get_temp::<Option<egui::TextureHandle>>(key)).unwrap_or_else(|| {
            let texture = image::load_from_memory_with_format(self.icon_png, image::ImageFormat::Png).ok().map(|image| {
                let image = image.to_rgba8();
                let pixels = egui::ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], image.as_raw());
                ctx.load_texture("host-brand", pixels, egui::TextureOptions::LINEAR)
            });
            ctx.data_mut(|data| data.insert_temp(key, texture.clone()));
            texture
        })
    }

    pub(crate) fn paint_icon(self, ui: &egui::Ui, rect: egui::Rect) {
        if let Some(texture) = self.texture(ui.ctx()) {
            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            ui.painter().image(texture.id(), rect, uv, egui::Color32::WHITE);
        }
    }
}
