//! Sidebar tabs still being built out (SoundCloud: browsing and playback come later;
//! Videos: the native YouTube video browser, built from studying OpenTubeX's feature
//! set — see the fork notes — on this app's own search and video engine).

use egui::{Color32, RichText, Sense, Ui, Vec2};

use super::{Action, App};
use super::pages::page_title;
use super::widgets::{card, icon_at, loader, pill, shelf_header};
use crate::model::{Card, ShelfKind, Target};
use crate::theme::{self, icon};

/// The Videos tab's own state: its search box, the results pages shown so far, and
/// the search currently in flight.
#[derive(Default)]
pub struct State {
    pub query: String,
    pub for_query: String,
    pub shown: Vec<crate::model::Track>,
    pub page_token: Option<String>,
    pub pending: Option<String>,
    pub error: Option<String>,
}

fn dim(ui: &mut Ui, text: impl AsRef<str>) {
    ui.label(RichText::new(text.as_ref()).font(theme::regular(13.0)).color(theme::text_dim()));
}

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

/// Ask for one page of general YouTube videos (the first when `cont` is `None`).
fn video_search(app: &mut App, q: &str, cont: Option<&str>) {
    let key = crate::transfer::Transfer::video_key(q, cont);
    if cont.is_none() {
        app.videos.shown.clear();
        app.videos.page_token = None;
    }
    app.videos.for_query = q.to_owned();
    app.videos.pending = Some(key);
    app.videos.error = None;
    app.transfer.search_videos(&app.backend, q, cont);
}

/// Sidebar › Videos: general YouTube search (youtube.com's own catalog, not YouTube
/// Music's) and the video shelves already on the listener's Home feed, playing with
/// picture through the existing video engine. Local subscriptions come next.
pub fn videos_page(app: &mut App, ui: &mut Ui) {
    page_title(ui, crate::tr!("nav-videos"));
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(&mut app.videos.query)
                .hint_text(crate::tr!("videos-search-hint"))
                .font(theme::regular(14.0))
                .desired_width(420.0),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if pill(ui, crate::tr!("transfer-search-button"), Some(icon::SEARCH), false).clicked() || enter {
            let q = app.videos.query.trim().to_owned();
            if !q.is_empty() {
                video_search(app, &q, None);
            }
        }
    });
    ui.add_space(8.0);
    dim(ui, crate::tr!("videos-soon"));
    // A finished search page joins the ones shown; its token pages the next.
    let pending = app.videos.pending.clone();
    let slot = app.transfer.video_search.lock().unwrap().clone();
    if let (Some(pending), Some((key, res))) = (pending, slot)
        && pending == key
    {
        app.videos.pending = None;
        match res {
            Some(Ok((tracks, cont))) => {
                let mut seen: std::collections::HashSet<String> = app.videos.shown.iter().map(|t| t.id.clone()).collect();
                app.videos.shown.extend(tracks.into_iter().filter(|t| seen.insert(t.id.clone())));
                app.videos.page_token = cont;
            }
            Some(Err(e)) => app.videos.error = Some(e),
            None => app.videos.pending = Some(pending),
        }
    }
    if app.videos.pending.is_some() {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            loader(ui);
            dim(ui, crate::tr!("transfer-searching"));
        });
    }
    if let Some(e) = &app.videos.error {
        ui.add_space(8.0);
        ui.label(RichText::new(e).font(theme::regular(13.0)).color(theme::RED));
    }
    if !app.videos.shown.is_empty() {
        ui.add_space(14.0);
        for i in 0..app.videos.shown.len() {
            let t = app.videos.shown[i].clone();
            let current = app.playing_song().is(&t.id);
            let opts = super::widgets::RowOpts {
                number: None,
                show_album: false,
                plays_col: false,
                current,
                playing: current && app.playing(),
                accent: app.accent_color(),
                time: ui.input(|i| i.time),
                liked: app.liked.contains(&t.id),
                added: None,
                pick: false,
                selected: None,
                remove: None,
                queue_remove: None,
                album_artists: false,
                replays: false,
            };
            if super::widgets::track_row(ui, &t, &opts, &mut app.actions).clicked() {
                app.actions.push(Action::Open(Target::Song(t)));
            }
            ui.add_space(4.0);
        }
        if app.videos.page_token.is_some() && app.videos.pending.is_none() {
            ui.add_space(10.0);
            let (q, token) = (app.videos.for_query.clone(), app.videos.page_token.clone());
            if pill(ui, crate::tr!("videos-load-more"), None, false).clicked() {
                video_search(app, &q, token.as_deref());
            }
        }
        return;
    }
    ui.add_space(18.0);
    match &app.home {
        None => {
            ui.horizontal(|ui| {
                loader(ui);
                dim(ui, crate::tr!("videos-loading"));
            });
        }
        Some(home) => {
            let mut shown = 0;
            for shelf in &home.shelves {
                if shown >= 2 {
                    break;
                }
                let mut vids: Vec<Card> = match &shelf.kind {
                    ShelfKind::Cards(cards) => cards.iter().filter(|c| matches!(&c.target, Target::Song(t) if t.video)).cloned().collect(),
                    ShelfKind::Songs { tracks, .. } => tracks
                        .iter()
                        .filter(|t| t.video)
                        .map(|t| {
                            let mut t = t.clone();
                            t.as_video = true;
                            let album = t.album.as_ref().map(|a| a.name.clone());
                            Card {
                                title: t.title.clone(),
                                subtitle: t.artist_line(),
                                thumbs: t.thumbs.clone(),
                                target: Target::Song(t),
                                round: false,
                                links: Vec::new(),
                                album,
                            }
                        })
                        .collect(),
                };
                // Picked here, they play as videos (see `as_video` on Track).
                for c in &mut vids {
                    if let Target::Song(t) = &mut c.target {
                        t.as_video = true;
                    }
                }
                if vids.is_empty() {
                    continue;
                }
                shown += 1;
                shelf_header(ui, &shelf.title, None, None, None);
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for c in &vids {
                        card(ui, c, 180.0, false, None, &mut app.actions);
                        ui.add_space(12.0);
                    }
                });
                ui.add_space(18.0);
            }
            if shown == 0 {
                dim(ui, crate::tr!("nav-empty"));
            }
        }
    }
}
