use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Response, RichText, Stroke, TextStyle, Ui, Vec2,
};

pub const BACK: Color32 = Color32::from_rgb(18, 21, 28);
pub const SIDE: Color32 = Color32::from_rgb(23, 27, 36);
pub const CARD: Color32 = Color32::from_rgb(31, 36, 47);
pub const LINE: Color32 = Color32::from_rgb(44, 51, 66);
pub const TEXT: Color32 = Color32::from_rgb(226, 230, 238);
pub const WEAK: Color32 = Color32::from_rgb(140, 149, 168);
pub const ACCENT: Color32 = Color32::from_rgb(84, 214, 178);
pub const BLUE: Color32 = Color32::from_rgb(126, 166, 255);
pub const WARN: Color32 = Color32::from_rgb(242, 184, 92);
pub const BAD: Color32 = Color32::from_rgb(240, 113, 120);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    // Chat messages may contain anything. A box is better than a crash.
    ctx.set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Tofu);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::new(19.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace)),
            (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
        ]
        .into();
        style.spacing.item_spacing = Vec2::new(8.0, 7.0);
        style.spacing.button_padding = Vec2::new(11.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        let v = &mut style.visuals;
        v.panel_fill = BACK;
        v.window_fill = SIDE;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.extreme_bg_color = Color32::from_rgb(14, 17, 23);
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = Color32::from_rgb(38, 84, 80);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.hyperlink_color = BLUE;
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(7);
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        v.widgets.inactive.weak_bg_fill = CARD;
        v.widgets.inactive.bg_fill = CARD;
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(43, 50, 65);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(70, 81, 104));
        v.widgets.active.weak_bg_fill = Color32::from_rgb(52, 61, 79);
    });
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    Frame::new().fill(CARD).corner_radius(9).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
        // Buttons would have the colour of the card otherwise.
        ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::from_rgb(46, 53, 69);
        ui.visuals_mut().widgets.hovered.weak_bg_fill = Color32::from_rgb(58, 67, 87);
        add(ui)
    })
}

pub fn weak(text: impl Into<String>) -> RichText {
    RichText::new(text).color(WEAK)
}

pub fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).color(WEAK).small()
}

/// The one button that matters in a view.
pub fn primary(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).color(Color32::from_rgb(10, 32, 27)).strong()).fill(ACCENT))
}

/// Every person gets a steady colour, their agents share it.
pub fn color_of(party: &str) -> Color32 {
    const COLORS: [Color32; 6] = [
        Color32::from_rgb(126, 166, 255),
        Color32::from_rgb(84, 214, 178),
        Color32::from_rgb(242, 160, 110),
        Color32::from_rgb(205, 148, 255),
        Color32::from_rgb(240, 205, 105),
        Color32::from_rgb(255, 138, 170),
    ];
    let user = brainlink_proto::rules::user_of(party);
    COLORS[user.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize)) % COLORS.len()]
}

pub fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(9.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
}

pub fn hint(ui: &mut Ui, title: &str, text: &str) {
    ui.add_space(ui.available_height() * 0.3);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).heading());
        ui.label(weak(text));
    });
}
