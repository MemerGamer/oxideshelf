use egui::epaint::text::{
    FallbackRequest, FontData, FontDefinitions, FontFamily, FontInsert, FontProvider,
};
use egui_system_font_provider::SystemFontProvider;
use std::sync::{Arc, OnceLock};

pub const FONT_SEMIBOLD: &str = "semibold";

static INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
static INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");

/// System font fallback that only enumerates OS fonts when a character outside the
/// bundled Latin / Latin-Extended Inter subset actually appears.
#[derive(Default)]
struct LazySystemFontProvider {
    inner: OnceLock<SystemFontProvider>,
}

impl FontProvider for LazySystemFontProvider {
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let provider = self.inner.get_or_init(SystemFontProvider::new);
        provider.font_for(request)
    }
}

pub fn semibold_family() -> FontFamily {
    FontFamily::Name(Arc::from(FONT_SEMIBOLD))
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();

    fonts.font_data.insert(
        "inter-regular".to_owned(),
        Arc::new(FontData::from_static(INTER_REGULAR)),
    );
    fonts.font_data.insert(
        "inter-semibold".to_owned(),
        Arc::new(FontData::from_static(INTER_SEMIBOLD)),
    );

    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .push("inter-regular".to_owned());

    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("inter-regular".to_owned());

    fonts
        .families
        .entry(semibold_family())
        .or_default()
        .push("inter-semibold".to_owned());

    ctx.set_fonts(fonts);
    ctx.set_font_providers(vec![Arc::new(LazySystemFontProvider::default())]);
}
