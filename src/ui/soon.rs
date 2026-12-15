//! Sidebar tabs still being built out (SoundCloud: browsing and playback come later;
//! Videos: the native YouTube video browser, built from studying OpenTubeX's feature
//! set — see the fork notes — on this app's own search and video engine).

use egui::{Color32, RichText, Sense, Ui};

use super::{Action, App};
use super::pages::page_title;
use super::widgets::{card, galley, icon_at, loader, paint_cover, pill, shelf_header, text_at};
use crate::model::{Card, ShelfKind, Target, Track};
use crate::theme::{self, icon};

/// Both tabs' own state: the Videos search box and its result pages, and the
/// SoundCloud tab's search and tracks.
#[derive(Default)]
pub struct State {
    pub query: String,
    /// The chip whose term the shown results belong to (empty for All/custom).
    pub chip: String,
    pub for_query: String,
    pub shown: Vec<crate::model::Track>,
    pub page_token: Option<String>,
    pub pending: Option<String>,
    pub error: Option<String>,
    pub sc_query: String,
    pub sc_for: String,
    pub sc_shown: Vec<crate::model::Track>,
    pub sc_next: Option<usize>,
    pub sc_pending: Option<String>,
    pub sc_error: Option<String>,
    pub sc_started: bool,
}

fn dim(ui: &mut Ui, text: impl AsRef<str>) {
    ui.label(RichText::new(text.as_ref()).font(theme::regular(13.0)).color(theme::text_dim()));
}

fn sc_submit(app: &mut App, q: Option<&str>, offset: usize) {
    let key = crate::transfer::Transfer::sc_key(q, offset);
    if offset == 0 {
        app.videos.sc_shown.clear();
        app.videos.sc_next = None;
    }
    app.videos.sc_for = q.unwrap_or_default().to_owned();
    app.videos.sc_pending = Some(key);
    app.videos.sc_error = None;
    app.videos.sc_started = true;
    app.transfer.search_soundcloud(&app.backend, q, offset);
}

/// Sidebar › SoundCloud (below Spotify): trending public tracks first, then search
/// (a pasted soundcloud.com link resolves too). Clicking a track plays it here,
/// through the app's own engine. No sign-in needed for public tracks.
pub fn soundcloud_page(app: &mut App, ui: &mut Ui) {
    page_title(ui, crate::tr!("nav-soundcloud"));
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(&mut app.videos.sc_query)
                .hint_text(crate::tr!("soundcloud-search-hint"))
                .font(theme::regular(14.0))
                .desired_width(420.0),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if pill(ui, crate::tr!("transfer-search-button"), Some(icon::SEARCH), false).clicked() || enter {
            let q = app.videos.sc_query.trim().to_owned();
            if !q.is_empty() {
                let q = Some(q);
                sc_submit(app, q.as_deref(), 0);
            }
        }
    });
    ui.add_space(8.0);
    dim(ui, crate::tr!("soundcloud-soon"));
    if !app.videos.sc_started && app.videos.sc_pending.is_none() {
        sc_submit(app, None, 0);
    }
    let pending = app.videos.sc_pending.clone();
    let slot = app.transfer.sc_search.lock().unwrap().clone();
    if let (Some(pending), Some((key, res))) = (pending, slot)
        && pending == key
    {
        app.videos.sc_pending = None;
        match res {
            Some(Ok((tracks, next))) => {
                let mut seen: std::collections::HashSet<String> = app.videos.sc_shown.iter().map(|t| t.id.clone()).collect();
                app.videos.sc_shown.extend(tracks.into_iter().filter(|t| seen.insert(t.id.clone())));
                app.videos.sc_next = next;
            }
            Some(Err(e)) => app.videos.sc_error = Some(e),
            None => app.videos.sc_pending = Some(pending),
        }
    }
    if app.videos.sc_pending.is_some() {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            loader(ui);
            dim(ui, crate::tr!("transfer-searching"));
        });
    }
    if let Some(e) = &app.videos.sc_error {
        ui.add_space(8.0);
        ui.label(RichText::new(e).font(theme::regular(13.0)).color(theme::RED));
    }
    if !app.videos.sc_shown.is_empty() {
        ui.add_space(14.0);
        for i in 0..app.videos.sc_shown.len() {
            let t = app.videos.sc_shown[i].clone();
            let (played, save) = sc_row(ui, &t);
            if save {
                app.actions.push(Action::AddToPlaylist(vec![t]));
            } else if played {
                let tracks = app.videos.sc_shown.clone();
                app.actions.push(Action::Play(tracks, i));
            }
            ui.add_space(4.0);
        }
        if app.videos.sc_next.is_some() && app.videos.sc_pending.is_none() {
            ui.add_space(10.0);
            let (q, offset) = (app.videos.sc_for.clone(), app.videos.sc_next.unwrap_or(0));
            if pill(ui, crate::tr!("videos-load-more"), None, false).clicked() {
                sc_submit(app, Some(&q), offset);
            }
        }
        return;
    }
    if app.videos.sc_pending.is_none() && app.videos.sc_error.is_none() {
        ui.add_space(14.0);
        dim(ui, crate::tr!("nav-empty"));
    }
}

/// One SoundCloud track row: artwork, title, artist · plays · length, and a +
/// that saves the track to a playlist (the row itself plays it). Returns
/// (played, save asked).
fn sc_row(ui: &mut Ui, t: &Track) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 64.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return (false, false);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    ui.painter().rect_filled(rect, theme::corner(10.0), theme::glass(0.04 * h));
    let img = egui::Rect::from_min_size(egui::pos2(rect.left() + 8.0, rect.center().y - 24.0), egui::vec2(48.0, 48.0));
    paint_cover(ui, img, &t.thumbs, 8.0, 1.0);
    let x = img.right() + 12.0;
    let tw = rect.right() - x - 140.0;
    text_at(ui, egui::pos2(x, rect.center().y - 11.0), &t.title, theme::semibold(14.5), theme::text(), tw);
    let mut sub = t.artist_line();
    if let Some(v) = t.plays {
        if !sub.is_empty() {
            sub.push_str(" · ");
        }
        sub.push_str(&crate::tr!("videos-views", count = fmt_views(v)));
    }
    if !sub.is_empty() {
        text_at(ui, egui::pos2(x, rect.center().y + 9.0), &sub, theme::regular(13.0), theme::text_dim(), tw);
    }
    if let Some(d) = t.duration {
        text_at(ui, egui::pos2(rect.right() - 56.0, rect.center().y), &secs(d), theme::regular(13.0), theme::text_dim(), 48.0);
    }
    // Save to a playlist: a quiet + left of the length, its own click target
    // over the row's (the caller checks it before the row's play).
    let btn = egui::Rect::from_center_size(egui::pos2(rect.right() - 108.0, rect.center().y), egui::vec2(32.0, 32.0));
    ui.painter().circle_filled(btn.center(), 16.0, theme::glass(0.10));
    let btn_resp = ui.put(btn, egui::Button::new(RichText::new(icon::LIST_PLUS).font(theme::icon_font(14.0)).color(theme::text())).frame(false));
    let save = btn_resp.on_hover_text(crate::tr!("ui-add-playlist")).clicked();
    (resp.clicked() && !save, save)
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
                app.videos.chip = q.clone();
                video_search(app, &q, None);
            }
        }
    });
    ui.add_space(8.0);
    dim(ui, crate::tr!("videos-soon"));
    // The home page's topic chips, as youtube.com has them: each is just a search.
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        for (term, label) in [
            ("", crate::tr!("videos-chip-all").to_owned()),
            ("music", crate::tr!("videos-chip-music").to_owned()),
            ("gaming", crate::tr!("videos-chip-gaming").to_owned()),
            ("live", crate::tr!("videos-chip-live").to_owned()),
            ("news", crate::tr!("videos-chip-news").to_owned()),
            ("sport", crate::tr!("videos-chip-sport").to_owned()),
            ("comedy", crate::tr!("videos-chip-comedy").to_owned()),
            ("recently uploaded", crate::tr!("videos-chip-recent").to_owned()),
        ] {
            if pill(ui, &label, None, app.videos.chip == term).clicked() {
                app.videos.chip = term.to_owned();
                if term.is_empty() {
                    app.videos.shown.clear();
                    app.videos.for_query.clear();
                    app.videos.page_token = None;
                    app.videos.error = None;
                    app.videos.pending = None;
                } else {
                    video_search(app, term, None);
                }
            }
        }
    });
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
        let w = ui.available_width();
        let cols = ((w / 280.0).floor() as usize).clamp(2, 5);
        let card_w = (w - (cols - 1) as f32 * 16.0) / cols as f32;
        // Explicit rows: a wrapped layout mis-measures these fixed-width cards.
        for chunk in app.videos.shown.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                for t in chunk {
                    let t = t.clone();
                    let (played, save) = video_card(ui, &t, card_w);
                    if save {
                        app.actions.push(Action::AddToPlaylist(vec![t]));
                    } else if played {
                        app.actions.push(Action::Open(Target::Song(t)));
                    }
                }
            });
            ui.add_space(18.0);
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

/// One video as youtube.com's home shows it: 16:9 thumb with its length, title,
/// channel, and views · age, and a + on the thumb that saves it to a playlist.
/// Clicking thumb or title plays it. Returns (played, save asked).
fn video_card(ui: &mut Ui, t: &Track, w: f32) -> (bool, bool) {
    let mut clicked = false;
    let mut save = false;
    ui.vertical(|ui| {
        ui.set_width(w);
        let thumb_h = w * 9.0 / 16.0;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, thumb_h), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        // A video thumb at its own aspect, centre-cropped to 16:9 — the album-cover
        // painter would crop it square and stretch that into this wide rect.
        ui.painter().rect_filled(rect, 12.0, theme::glass_panel(0.07));
        match t.thumbs.iter().max_by_key(|x| x.width) {
            Some(th) => {
                let a = th.width as f32 / th.height.max(1) as f32;
                let target = 16.0 / 9.0;
                let uv = if a < target {
                    let f = a / target;
                    egui::Rect::from_min_max(egui::pos2(0.0, (1.0 - f) / 2.0), egui::pos2(1.0, (1.0 + f) / 2.0))
                } else if a > target {
                    let f = target / a;
                    egui::Rect::from_min_max(egui::pos2((1.0 - f) / 2.0, 0.0), egui::pos2((1.0 + f) / 2.0, 1.0))
                } else {
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))
                };
                super::widgets::paint_remote(ui, &th.url, rect, 12.0, uv, Color32::WHITE);
            }
            None => {
                icon_at(ui, rect.center(), icon::MUSIC, rect.width() * 0.3, theme::text_faint());
            }
        }
        if let Some(d) = t.duration {
            let g = galley(ui, &secs(d), theme::semibold(11.0), Color32::WHITE, 80.0);
            let badge = egui::Rect::from_min_size(egui::pos2(rect.right() - g.size().x - 12.0, rect.bottom() - g.size().y - 8.0), g.size() + egui::vec2(8.0, 4.0));
            ui.painter().rect_filled(badge, 4.0, Color32::from_black_alpha(200));
            ui.painter().galley(egui::pos2(badge.left() + 4.0, badge.top() + 2.0), g, Color32::WHITE);
        }
        if resp.clicked() {
            clicked = true;
        }
        // Save to a playlist: a + over the thumb's top-right (the length keeps
        // the bottom-right corner), checked before the thumb's play.
        let btn = egui::Rect::from_min_size(egui::pos2(rect.right() - 40.0, rect.top() + 8.0), egui::vec2(32.0, 32.0));
        ui.painter().circle_filled(btn.center(), 16.0, Color32::from_black_alpha(160));
        let btn_resp = ui.put(btn, egui::Button::new(RichText::new(icon::LIST_PLUS).font(theme::icon_font(14.0)).color(Color32::WHITE)).frame(false));
        save = btn_resp.on_hover_text(crate::tr!("ui-add-playlist")).clicked();
        ui.add_space(8.0);
        ui.horizontal_top(|ui| {
            let (ava, _) = ui.allocate_exact_size(egui::vec2(36.0, 36.0), Sense::hover());
            ui.painter().circle_filled(ava.center(), 18.0, theme::glass(0.18));
            let initial = t.artists.first().and_then(|a| a.name.chars().next()).map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
            let g = galley(ui, &initial, theme::semibold(13.0), theme::text_dim(), 36.0);
            ui.painter().galley(egui::pos2(ava.center().x - g.size().x / 2.0, ava.center().y - g.size().y / 2.0), g, theme::text_dim());
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.set_width(w - 46.0);
                let title = if t.title.chars().count() > 72 {
                    format!("{}…", t.title.chars().take(71).collect::<String>())
                } else {
                    t.title.clone()
                };
                let resp = ui.add(egui::Label::new(RichText::new(title).font(theme::semibold(15.0)).color(theme::text())).sense(Sense::click()));
                if resp.clicked() {
                    clicked = true;
                }
                let mut sub = t.artist_line();
                if let Some(v) = t.plays {
                    if !sub.is_empty() {
                        sub.push_str(" · ");
                    }
                    sub.push_str(&crate::tr!("videos-views", count = fmt_views(v)));
                }
                if let Some(p) = &t.published {
                    if !sub.is_empty() {
                        sub.push_str(" · ");
                    }
                    sub.push_str(p);
                }
                if !sub.is_empty() {
                    ui.label(RichText::new(sub).font(theme::regular(13.0)).color(theme::text_dim()));
                }
            });
        });
    });
    (clicked && !save, save)
}

fn fmt_views(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn secs(s: u32) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}
