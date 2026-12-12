//! The Spotify page (sidebar › Spotify), modeled on Spotifast (MIT, crmne/spotifast):
//! browse and search Spotify natively, in this app, with no browser engine. Reading
//! uses the transfer's Web API client (a free Spotify sign-in is enough); playing is
//! Spotify itself, through librespot and the listener's playback sign-in (Settings ›
//! Connections), so volume, EQ and seeking are the app's own. A playlist can also be
//! imported to YouTube Music, which searches every song title there.

use egui::{Color32, Rect, RichText, Sense, Ui, pos2, vec2};

use super::pages::settings_card;
use super::transfer::{badge, source_row, spotify_thumbs};
use super::widgets::{icon_at, loader, paint_cover, pill, text_at};
use super::{Action, App, Page};
use crate::model::Track as YtTrack;
use crate::theme::{self, icon};
use crate::transfer::spotify::{Entry, Source, Track as SpTrack};
use crate::transfer::{Account, Dest, Premium};

/// What the Spotify page has open: a playlist, an album, or an artist.
#[derive(Clone, PartialEq)]
pub enum Open {
    Playlist(Source),
    Album(String),
    Artist(String),
}

/// The Spotify page's own state: the thing being read, if any.
#[derive(Default)]
pub struct State {
    pub open: Option<Open>,
}

fn dim(ui: &mut Ui, text: impl AsRef<str>) {
    ui.label(RichText::new(text.as_ref()).font(theme::regular(13.0)).color(theme::text_dim()));
}

fn secs(s: u32) -> String {
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn page(app: &mut App, ui: &mut Ui) {
    let xfer = app.transfer.clone();
    xfer.ensure_account(&app.backend);
    let accent = app.accent_color();
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
        badge(ui, r);
        ui.add_space(6.0);
        ui.label(RichText::new(crate::tr!("nav-spotify")).font(theme::bold(30.0)).color(theme::text()));
    });
    ui.add_space(4.0);
    dim(ui, crate::tr!("spotify-intro"));
    ui.add_space(6.0);
    match &*app.transfer.premium.lock().unwrap() {
        Premium::Ready { premium: true, .. } => dim(ui, crate::tr!("spotify-direct-note")),
        Premium::Ready { .. } => dim(ui, crate::tr!("spotify-free-note")),
        _ => dim(ui, crate::tr!("spotify-playback-needed")),
    }
    ui.add_space(18.0);
    match app.spotify.open.clone() {
        Some(Open::Playlist(source)) => {
            playlist_page(app, ui, source, accent);
            return;
        }
        Some(Open::Album(id)) => {
            album_page(app, ui, &id);
            return;
        }
        Some(Open::Artist(id)) => {
            artist_page(app, ui, &id);
            return;
        }
        None => {}
    }
    let account = xfer.account.lock().unwrap().clone();
    let premium = app.transfer.premium.lock().unwrap().clone();
    search_card(app, ui, &account, accent);
    // The library, from whichever sign-in read it: the sp_dc browser sign-in, or the
    // playback sign-in's own token (asked for here, once) — either is a Spotify
    // sign-in, and both carry the personalized playlists.
    let from_spdc: Vec<Entry> = match &account {
        Account::SignedIn { library, .. } => library.clone(),
        _ => Vec::new(),
    };
    let playback_slot = xfer.playback_library.lock().unwrap().clone();
    let playback_signed_in = matches!(premium, Premium::Ready { .. } | Premium::Unknown);
    if from_spdc.is_empty() && playback_signed_in {
        xfer.load_playback_library(&app.backend);
    }
    let library: Vec<Entry> = if !from_spdc.is_empty() {
        from_spdc
    } else {
        playback_slot.as_ref().and_then(|r| r.as_ref().ok()).cloned().unwrap_or_default()
    };
    if !library.is_empty() {
        ui.add_space(18.0);
        settings_card(ui, |ui| {
            ui.add_space(14.0);
            // Spotify's personalized playlists sit in the library under names
            // Spotify chooses; they get their own shelf first.
            let (made, rest): (Vec<_>, Vec<_>) = library.iter().partition(|e| made_for_you_entry(e));
            if !made.is_empty() {
                ui.label(RichText::new(crate::tr!("spotify-made-for-you").to_uppercase()).font(theme::bold(11.5)).color(theme::text_faint()));
                ui.add_space(10.0);
                for e in &made {
                    if source_row(ui, e, false, false, accent) {
                        app.spotify.open = Some(Open::Playlist(e.source.clone()));
                        xfer.open_spotify_playlist(&app.backend, &e.source);
                    }
                    ui.add_space(6.0);
                }
                ui.add_space(8.0);
            }
            ui.label(RichText::new(crate::tr!("spotify-your-library").to_uppercase()).font(theme::bold(11.5)).color(theme::text_faint()));
            ui.add_space(10.0);
            for e in rest {
                if source_row(ui, e, false, false, accent) {
                    app.spotify.open = Some(Open::Playlist(e.source.clone()));
                    xfer.open_spotify_playlist(&app.backend, &e.source);
                }
                ui.add_space(6.0);
            }
            ui.add_space(8.0);
        });
    } else if matches!(account, Account::Unknown | Account::Loading) || (playback_signed_in && playback_slot.is_none()) {
        ui.add_space(18.0);
        settings_card(ui, |ui| {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                loader(ui);
                dim(ui, crate::tr!("transfer-loading-library"));
            });
            ui.add_space(14.0);
        });
    } else if let Some(Err(e)) = &playback_slot {
        ui.add_space(18.0);
        settings_card(ui, |ui| {
            ui.add_space(14.0);
            ui.label(RichText::new(e).font(theme::regular(13.0)).color(theme::RED));
            ui.add_space(14.0);
        });
    }
}

fn search_card(app: &mut App, ui: &mut Ui, account: &Account, accent: Color32) {
    let xfer = app.transfer.clone();
    settings_card(ui, |ui| {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut app.xfer.search_query)
                    .hint_text(crate::tr!("transfer-search-hint"))
                    .font(theme::regular(14.0))
                    .desired_width((ui.available_width() * 0.72).max(160.0)),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if pill(ui, crate::tr!("transfer-search-button"), None, false).clicked() || enter {
                let q = app.xfer.search_query.trim().to_owned();
                if !q.is_empty() {
                    app.xfer.search_for = q.clone();
                    xfer.search_spotify(&app.backend, &q);
                    xfer.search_spotify_tracks(&app.backend, &q);
                    xfer.search_spotify_albums(&app.backend, &q);
                    xfer.search_spotify_artists(&app.backend, &q);
                }
            }
        });
        ui.add_space(8.0);
        match account {
            Account::SignedIn { name, .. } => {
                dim(ui, crate::tr!("transfer-signed-in-as", name = name.as_str()));
            }
            Account::Failed(e) => {
                ui.label(RichText::new(e).font(theme::regular(13.0)).color(theme::RED));
            }
            _ => {
                ui.horizontal(|ui| {
                    dim(ui, crate::tr!("transfer-search-sign-in-hint"));
                    ui.add_space(10.0);
                    if pill(ui, crate::tr!("transfer-sign-in-spotify"), None, true).clicked() {
                        app.start_spotify_sign_in(ui.ctx());
                    }
                });
            }
        }
        // Playlist hits, picked like the Transfer page's.
        let playlists = xfer.search.lock().unwrap().clone().filter(|(q, _)| *q == app.xfer.search_for);
        match &playlists {
            Some((_, None)) => {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    loader(ui);
                    dim(ui, crate::tr!("transfer-searching"));
                });
            }
            Some((_, Some(Err(e)))) => {
                ui.add_space(8.0);
                ui.label(RichText::new(e).font(theme::regular(13.0)).color(theme::RED));
            }
            Some((_, Some(Ok(hits)))) if hits.is_empty() => {}
            Some((_, Some(Ok(hits)))) => {
                ui.add_space(10.0);
                ui.label(RichText::new(crate::tr!("nav-playlists").to_uppercase()).font(theme::bold(11.5)).color(theme::text_faint()));
                ui.add_space(8.0);
                for e in hits {
                    if source_row(ui, e, false, false, accent) {
                        app.spotify.open = Some(Open::Playlist(e.source.clone()));
                        xfer.open_spotify_playlist(&app.backend, &e.source);
                    }
                    ui.add_space(6.0);
                }
            }
            None => {}
        }
        // Song hits: click one to play it from Spotify itself.
        let songs = xfer.track_search.lock().unwrap().clone().filter(|(q, _)| *q == app.xfer.search_for);
        match &songs {
            Some((_, Some(Ok(hits)))) if !hits.is_empty() => {
                ui.add_space(10.0);
                ui.label(RichText::new(crate::tr!("nav-songs").to_uppercase()).font(theme::bold(11.5)).color(theme::text_faint()));
                ui.add_space(8.0);
                for t in hits {
                    if track_row(ui, t) {
                        play_direct(app, std::slice::from_ref(t), 0, false);
                    }
                    ui.add_space(4.0);
                }
            }
            Some((_, Some(Ok(_)))) => {
                ui.add_space(8.0);
                dim(ui, crate::tr!("transfer-no-results"));
            }
            _ => {}
        }
        // Album hits: click one to open it.
        let albums = xfer.album_search.lock().unwrap().clone().filter(|(q, _)| *q == app.xfer.search_for);
        if let Some((_, Some(Ok(hits)))) = &albums
            && !hits.is_empty()
        {
            ui.add_space(10.0);
            ui.label(RichText::new(crate::tr!("nav-albums").to_uppercase()).font(theme::bold(11.5)).color(theme::text_faint()));
            ui.add_space(8.0);
            for a in hits {
                let sub = match (a.artist.is_empty(), a.count) {
                    (false, Some(n)) => format!("{} · {} · {}", a.artist, a.date, crate::tr!("spotify-track-count", count = n)),
                    (false, None) => format!("{} · {}", a.artist, a.date),
                    _ => a.date.clone(),
                };
                if hit_row(ui, &a.art, &a.name, &sub, false) {
                    app.spotify.open = Some(Open::Album(a.id.clone()));
                    xfer.open_spotify_album(&app.backend, &a.id);
                }
                ui.add_space(4.0);
            }
        }
        // Artist hits: click one to open their page.
        let artists = xfer.artist_search.lock().unwrap().clone().filter(|(q, _)| *q == app.xfer.search_for);
        if let Some((_, Some(Ok(hits)))) = &artists
            && !hits.is_empty()
        {
            ui.add_space(10.0);
            ui.label(RichText::new(crate::tr!("nav-artists").to_uppercase()).font(theme::bold(11.5)).color(theme::text_faint()));
            ui.add_space(8.0);
            for a in hits {
                let sub = a.followers.map_or_else(String::new, |n| crate::tr!("spotify-followers", count = fmt_count(n)));
                if hit_row(ui, &a.art, &a.name, &sub, true) {
                    app.spotify.open = Some(Open::Artist(a.id.clone()));
                    xfer.open_spotify_artist(&app.backend, &a.id);
                }
                ui.add_space(4.0);
            }
        }
        ui.add_space(14.0);
    });
}

fn playlist_page(app: &mut App, ui: &mut Ui, source: Source, _accent: Color32) {
    let xfer = app.transfer.clone();
    xfer.open_spotify_playlist(&app.backend, &source);
    if pill(ui, crate::tr!("nav-back"), Some(icon::CHEVRON_LEFT), false).clicked() {
        app.spotify.open = None;
        return;
    }
    ui.add_space(14.0);
    let key = source.key().to_owned();
    let slot = xfer.spotify_playlist.lock().unwrap().clone().filter(|(k, _)| *k == key);
    match slot {
        Some((_, Some(Ok(pl)))) => {
            ui.horizontal_top(|ui| {
                if source == Source::Liked {
                    let (rect, _) = ui.allocate_exact_size(vec2(120.0, 120.0), Sense::hover());
                    ui.painter().rect_filled(rect, theme::corner(10.0), Color32::from_rgb(80, 56, 200));
                    super::widgets::heart(ui, rect.center(), 52.0, 1.0, Color32::WHITE, Color32::WHITE);
                } else {
                    let (rect, _) = ui.allocate_exact_size(vec2(120.0, 120.0), Sense::hover());
                    paint_cover(ui, rect, &spotify_thumbs(&pl.art), 10.0, 1.0);
                }
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(&pl.name).font(theme::bold(28.0)).color(theme::text()));
                    ui.add_space(6.0);
                    let mut meta = format!("{} · {}", pl.tracks.len(), crate::tr!("nav-songs"));
                    if pl.skipped > 0 {
                        meta.push_str(&format!(" · {}", crate::tr!("spotify-skipped", count = pl.skipped)));
                    }
                    dim(ui, &meta);
                });
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if pill(ui, crate::tr!("ui-play"), Some(icon::PLAY), true).clicked() {
                    play_direct(app, &pl.tracks, 0, false);
                }
                ui.add_space(8.0);
                if pill(ui, crate::tr!("ui-shuffle"), Some(icon::SHUFFLE), false).clicked() {
                    play_direct(app, &pl.tracks, 0, true);
                }
                ui.add_space(8.0);
                // The import: every title is searched on YouTube Music and the songs go
                // into one new playlist there, always called "Spotify Import" — never
                // Liked Music, whatever this playlist is called (the Transfer job, with
                // its review step, does the searching and creating).
                if app.logged_in && pill(ui, crate::tr!("spotify-copy-to-youtube"), Some(icon::UPLOAD), false).clicked() {
                    let dest = Dest::Playlist(crate::tr!("spotify-import-name").to_owned());
                    xfer.start(&app.backend, source.clone(), dest, false, false);
                    app.go(Page::Transfer);
                }
            });
            if !app.logged_in {
                ui.add_space(8.0);
                dim(ui, crate::tr!("spotify-needs-youtube"));
            }
            ui.add_space(12.0);
            for (i, t) in pl.tracks.iter().enumerate() {
                if track_row(ui, t) {
                    play_direct(app, &pl.tracks, i, false);
                }
                ui.add_space(4.0);
            }
        }
        Some((_, Some(Err(e)))) => {
            ui.label(RichText::new(e).font(theme::regular(13.0)).color(theme::RED));
        }
        _ => {
            ui.horizontal(|ui| {
                loader(ui);
                dim(ui, crate::tr!("spotify-loading-playlist"));
            });
        }
    }
}

/// Play Spotify songs from Spotify itself, from `at` (or shuffled): the queue carries
/// each song's Spotify URI as its id, and the backend plays those live through
/// librespot. Signed out for playback, this only says so; to make the same playlist on
/// YouTube Music instead, use the playlist's Import button.
fn play_direct(app: &mut App, tracks: &[SpTrack], at: usize, shuffle: bool) {
    if !matches!(&*app.transfer.premium.lock().unwrap(), Premium::Ready { .. }) {
        app.toast(crate::tr!("spotify-playback-needed"));
        return;
    }
    let queue: Vec<YtTrack> = tracks.iter().filter_map(|t| t.uri.as_ref().map(|uri| synth(t, uri))).collect();
    if queue.is_empty() {
        app.toast(crate::tr!("spotify-none-found"));
        return;
    }
    let idx = tracks[..at.min(tracks.len())].iter().filter(|t| t.uri.is_some()).count().min(queue.len() - 1);
    app.actions.push(if shuffle { Action::Shuffle(queue) } else { Action::Play(queue, idx) });
}

/// A Spotify song as a queue entry: its URI is the id the live engine plays.
fn synth(t: &SpTrack, uri: &str) -> YtTrack {
    YtTrack {
        id: uri.to_owned(),
        title: t.name.clone(),
        artists: t.artists.iter().map(|n| crate::model::Link { name: n.clone(), id: None }).collect(),
        duration: t.duration,
        thumbs: spotify_thumbs(&t.art),
        ..Default::default()
    }
}

/// One Spotify song row: cover, title, artists, length. Clicking plays it.
fn track_row(ui: &mut Ui, t: &SpTrack) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    ui.painter().rect_filled(rect, theme::corner(10.0), theme::glass(0.04 * h));
    let img = Rect::from_min_size(pos2(rect.left() + 8.0, rect.center().y - 20.0), vec2(40.0, 40.0));
    match &t.art {
        Some(_) => paint_cover(ui, img, &spotify_thumbs(&t.art), 6.0, 1.0),
        None => {
            ui.painter().rect_filled(img, theme::corner(6.0), theme::glass(0.08));
            icon_at(ui, img.center(), icon::MUSIC, 18.0, theme::text_dim());
        }
    }
    let x = img.right() + 12.0;
    let tw = rect.right() - x - 64.0;
    text_at(ui, pos2(x, rect.center().y - 11.0), &t.name, theme::semibold(14.5), theme::text(), tw);
    let mut artist = t.artist_line();
    if t.local {
        artist.push_str(&format!(" · {}", crate::tr!("spotify-local-file")));
    }
    text_at(ui, pos2(x, rect.center().y + 9.0), &artist, theme::regular(13.0), theme::text_dim(), tw);
    if let Some(d) = t.duration {
        text_at(ui, pos2(rect.right() - 56.0, rect.center().y), &secs(d), theme::regular(13.0), theme::text_dim(), 48.0);
    }
    resp.clicked()
}

/// One album as a row: cover, name, artist · year · songs. Clicking opens it.
fn hit_row(ui: &mut Ui, art: &Option<String>, name: &str, sub: &str, round: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    ui.painter().rect_filled(rect, theme::corner(10.0), theme::glass(0.04 * h));
    let img = Rect::from_min_size(pos2(rect.left() + 8.0, rect.center().y - 20.0), vec2(40.0, 40.0));
    let radius = if round { 20.0 } else { 6.0 };
    match art {
        Some(_) => paint_cover(ui, img, &spotify_thumbs(art), radius, 1.0),
        None => {
            ui.painter().rect_filled(img, theme::corner(radius), theme::glass(0.08));
            icon_at(ui, img.center(), icon::MUSIC, 18.0, theme::text_dim());
        }
    }
    let x = img.right() + 12.0;
    let tw = rect.right() - x - 16.0;
    text_at(ui, pos2(x, rect.center().y - 11.0), name, theme::semibold(14.5), theme::text(), tw);
    text_at(ui, pos2(x, rect.center().y + 9.0), sub, theme::regular(13.0), theme::text_dim(), tw);
    resp.clicked()
}

fn back_button(app: &mut App, ui: &mut Ui) -> bool {
    if pill(ui, crate::tr!("nav-back"), Some(icon::CHEVRON_LEFT), false).clicked() {
        app.spotify.open = None;
        return true;
    }
    false
}

/// An album page: cover, songs, play/shuffle from Spotify itself.
fn album_page(app: &mut App, ui: &mut Ui, id: &str) {
    let xfer = app.transfer.clone();
    xfer.open_spotify_album(&app.backend, id);
    if back_button(app, ui) {
        return;
    }
    ui.add_space(14.0);
    let slot = xfer.spotify_album.lock().unwrap().clone().filter(|(k, _)| k == id);
    match slot {
        Some((_, Some(Ok(al)))) => {
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(120.0, 120.0), Sense::hover());
                paint_cover(ui, rect, &spotify_thumbs(&al.art), 10.0, 1.0);
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(&al.name).font(theme::bold(28.0)).color(theme::text()));
                    ui.add_space(6.0);
                    dim(ui, format!("{} · {} · {}", al.artist, al.date, crate::tr!("spotify-track-count", count = al.tracks.len())));
                });
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if pill(ui, crate::tr!("ui-play"), Some(icon::PLAY), true).clicked() {
                    play_direct(app, &al.tracks, 0, false);
                }
                ui.add_space(8.0);
                if pill(ui, crate::tr!("ui-shuffle"), Some(icon::SHUFFLE), false).clicked() {
                    play_direct(app, &al.tracks, 0, true);
                }
            });
            ui.add_space(12.0);
            for (i, t) in al.tracks.iter().enumerate() {
                if track_row(ui, t) {
                    play_direct(app, &al.tracks, i, false);
                }
                ui.add_space(4.0);
            }
        }
        Some((_, Some(Err(e)))) => {
            ui.label(RichText::new(e).font(theme::regular(13.0)).color(theme::RED));
        }
        _ => {
            ui.horizontal(|ui| {
                loader(ui);
                dim(ui, crate::tr!("spotify-loading-playlist"));
            });
        }
    }
}

/// An artist page: picture, top songs, and albums.
fn artist_page(app: &mut App, ui: &mut Ui, id: &str) {
    let xfer = app.transfer.clone();
    xfer.open_spotify_artist(&app.backend, id);
    if back_button(app, ui) {
        return;
    }
    ui.add_space(14.0);
    let slot = xfer.spotify_artist.lock().unwrap().clone().filter(|(k, _)| k == id);
    match slot {
        Some((_, Some(Ok(ar)))) => {
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(120.0, 120.0), Sense::hover());
                paint_cover(ui, rect, &spotify_thumbs(&ar.art), 60.0, 1.0);
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(&ar.name).font(theme::bold(28.0)).color(theme::text()));
                    ui.add_space(6.0);
                    if let Some(n) = ar.followers {
                        dim(ui, crate::tr!("spotify-followers", count = fmt_count(n)));
                    }
                    if !ar.genres.is_empty() {
                        dim(ui, ar.genres.join(" · "));
                    }
                });
            });
            ui.add_space(14.0);
            if !ar.top_tracks.is_empty() {
                ui.label(RichText::new(crate::tr!("nav-top-songs").to_uppercase()).font(theme::bold(11.5)).color(theme::text_faint()));
                ui.add_space(8.0);
                for (i, t) in ar.top_tracks.iter().enumerate() {
                    if track_row(ui, t) {
                        play_direct(app, &ar.top_tracks, i, false);
                    }
                    ui.add_space(4.0);
                }
                ui.add_space(12.0);
            }
            if !ar.albums.is_empty() {
                ui.label(RichText::new(crate::tr!("nav-albums").to_uppercase()).font(theme::bold(11.5)).color(theme::text_faint()));
                ui.add_space(8.0);
                for a in &ar.albums {
                    let sub = match a.count {
                        Some(n) => format!("{} · {}", a.date, crate::tr!("spotify-track-count", count = n)),
                        None => a.date.clone(),
                    };
                    if hit_row(ui, &a.art, &a.name, &sub, false) {
                        app.spotify.open = Some(Open::Album(a.id.clone()));
                        xfer.open_spotify_album(&app.backend, &a.id);
                    }
                    ui.add_space(4.0);
                }
            }
        }
        Some((_, Some(Err(e)))) => {
            ui.label(RichText::new(e).font(theme::regular(13.0)).color(theme::RED));
        }
        _ => {
            ui.horizontal(|ui| {
                loader(ui);
                dim(ui, crate::tr!("spotify-loading-playlist"));
            });
        }
    }
}

/// Spotify's personalized playlists: Spotify-owned, and named for the listener
/// (Discover Weekly, Release Radar, Daily Mixes, Daylist) rather than by an editor.
fn made_for_you_entry(e: &Entry) -> bool {
    let n = e.name.trim().to_lowercase();
    let named = n.contains("discover weekly")
        || n.contains("release radar")
        || n.contains("daily mix")
        || n.contains("on repeat")
        || n.contains("repeat rewind")
        || n.contains("time capsule")
        || n.contains("daylist")
        || n.contains("blend")
        || n.starts_with("made for");
    named
        || (e.owner.eq_ignore_ascii_case("spotify")
            && (n.contains("weekly") || n.contains("radar") || n.contains("mix") || n.contains("repeat") || n.contains("daylist") || n.contains("discover") || n.contains("capsule")))
}

fn fmt_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_for_you_matches_spotify_personalized_names() {
        let entry = |name: &str, owner: &str| Entry { source: Source::Liked, name: name.into(), owner: owner.into(), count: None, art: None };
        assert!(made_for_you_entry(&entry("Discover Weekly", "Spotify")));
        assert!(made_for_you_entry(&entry("Daily Mix 01", "Spotify")));
        assert!(made_for_you_entry(&entry("Release Radar", "Spotify")));
        assert!(made_for_you_entry(&entry("Your Daylist", "Spotify")));
        assert!(!made_for_you_entry(&entry("Top Hits 2026", "Spotify")));
        assert!(!made_for_you_entry(&entry("Chill Mix", "someone")));
        assert!(!made_for_you_entry(&entry("My Playlist", "me")));
    }
}
