//! Sidebar tabs whose features are still being built (SoundCloud, YouTube videos):
//! a titled placeholder with the platform's colour, so the tabs exist in the app's
//! shape before their browsing and playback land.

use egui::{Color32, RichText, Sense, Ui, Vec2};

use super::App;
use super::pages::page_title;
use super::widgets::icon_at;
use crate::theme::{self, icon};

fn placeholder(ui: &mut Ui, title: &str, glyph: char, color: Color32, text: &str) {
    page_title(ui, title);
    ui.add_space(30.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(112.0, 112.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 56.0, color);
        icon_at(ui, rect.center(), glyph, 52.0, Color32::WHITE);
        ui.add_space(18.0);
        ui.label(RichText::new(text).font(theme::regular(15.0)).color(theme::text_dim()));
    });
}

/// Sidebar › SoundCloud (below Spotify): browsing and playback come later.
pub fn soundcloud_page(_app: &mut App, ui: &mut Ui) {
    placeholder(ui, crate::tr!("nav-soundcloud"), icon::HEADPHONES, Color32::from_rgb(255, 85, 0), crate::tr!("soundcloud-soon"));
}

/// Sidebar › Videos: the YouTube video browser, built natively (see the fork notes).
pub fn videos_page(_app: &mut App, ui: &mut Ui) {
    placeholder(ui, crate::tr!("nav-videos"), icon::PLAY, theme::RED, crate::tr!("videos-soon"));
}
