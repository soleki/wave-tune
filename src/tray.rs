//! System tray icon, shown while "Close to tray" is on.
//!
//! On Windows and macOS the icon is created on the UI thread (it owns the platform
//! message window), so the app creates and drops it from `logic`. Clicks arrive on
//! that thread's loop; they are queued here and the UI is woken to handle them.
//!
//! On Linux the icon is a StatusNotifierItem (ksni) on D-Bus. A thread of its own makes
//! it, changes it and takes it away, so a slow bus can't hold up the UI. The desktop may
//! have no tray, or get one later: `visible` says whether the icon has one to be in.
//!
//! The menu shows the song and has play/pause, next and previous, which do what the
//! media keys do, and Recognize song.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// A left click on the icon: shows or hides the window, or plays/pauses if the setting says
    /// so. A double-click is two of these (on Windows, its own event between them is ignored).
    Click,
    /// The menu's "Show"/"Hide" item: whichever it says.
    Toggle,
    PlayPause,
    Next,
    Prev,
    Recognize,
    Quit,
}

static PENDING: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());
static INTERACTING: AtomicBool = AtomicBool::new(false);

/// How soon a second click makes a double-click: the system's on Windows, macOS's default there.
pub fn double_click_time() -> std::time::Duration {
    #[cfg(windows)]
    // SAFETY: no arguments; it only reads a setting.
    return std::time::Duration::from_millis(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }.into());
    #[cfg(not(windows))]
    std::time::Duration::from_millis(500)
}

/// How wide the icon is made, in px: what the taskbar shows (16 at 100%, 24 at 150%), so Windows
/// doesn't shrink a larger one and blur it.
#[cfg(windows)]
fn icon_size() -> u32 {
    use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SM_CXSMICON};
    // SAFETY: plain lookups; the taskbar's window is only asked for its DPI, which is 0 if it's gone.
    let px = unsafe {
        // No taskbar yet (signing in): the system's DPI.
        let dpi = FindWindowW(windows::core::w!("Shell_TrayWnd"), None).map_or(0, |h| GetDpiForWindow(h));
        GetSystemMetricsForDpi(SM_CXSMICON, if dpi == 0 { GetDpiForSystem() } else { dpi })
    };
    px.max(16) as u32
}

#[cfg(not(windows))]
fn icon_size() -> u32 {
    32
}

/// The tray can't work on this system (Linux: the desktop has none, or there's no D-Bus):
/// the setting turns itself off and says why under it.
#[derive(Debug)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct Unsupported(pub String);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unsupported {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Now {
    /// "Title — Artist", or None when nothing's playing.
    song: Option<String>,
    playing: bool,
}

pub struct Tray {
    #[cfg(not(target_os = "linux"))]
    icon: Icon,
    /// Changes for the icon's thread to make. Dropped, the thread takes the icon away.
    #[cfg(target_os = "linux")]
    changes: std::sync::mpsc::Sender<Change>,
    /// Whether the desktop has a tray now.
    #[cfg(target_os = "linux")]
    online: std::sync::Arc<AtomicBool>,
    /// What the "Show"/"Hide" item says now: true for "Hide".
    shown: bool,
    /// The song the menu and tooltip show now, and whether it says "Pause".
    now: Now,
}

impl Tray {
    /// `wake` is called (from the UI thread's message loop / tray thread) after each click.
    /// `wait` (Linux): with no tray yet, keep the icon ready for when there is one, as at
    /// sign-in, where the app can start before the desktop's tray does. Without it that's
    /// `Unsupported`.
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    pub fn new(icon: &crate::appicon::Variant, wait: bool, wake: impl Fn() + Send + Sync + Clone + 'static) -> anyhow::Result<Self> {
        let size = icon_size();
        let png = icon.rgba(size).ok_or_else(|| anyhow::anyhow!("icon doesn't decode"))?;
        log::debug!("tray icon: {} at {size} px", icon.id);
        #[cfg(not(target_os = "linux"))]
        return Ok(Self { icon: build(png, wake)?, shown: false, now: Now::default() });
        #[cfg(target_os = "linux")]
        {
            use std::sync::mpsc::{RecvTimeoutError, channel};
            // ksni only says when the tray goes and comes back, so it's there until it says not.
            let online = std::sync::Arc::new(AtomicBool::new(true));
            let tray = LinuxTray::new(png, online.clone(), wake);
            let (changes, to_make) = channel::<Change>();
            let (tx, made) = channel();
            std::thread::Builder::new().name("tray".into()).spawn(move || {
                use ksni::blocking::TrayMethods;
                // A Flatpak may not own the icon's usual D-Bus name: the sandbox refuses it,
                // and the tray takes the connection's own name as well.
                let handle = match tray.disable_dbus_name(crate::update::flatpak()).assume_sni_available(wait).spawn() {
                    Ok(handle) => handle,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                };
                let _ = tx.send(Ok(()));
                // Ends when the `Tray` is dropped: at once if `new` had already given up.
                for change in to_make {
                    handle.update(change);
                }
                handle.shutdown().wait();
            })?;
            match made.recv_timeout(std::time::Duration::from_secs(5)) {
                Ok(Ok(())) => Ok(Self { changes, online, shown: false, now: Now::default() }),
                Ok(Err(e)) => Err(failed(e, wait)),
                Err(RecvTimeoutError::Timeout) => Err(anyhow::anyhow!("D-Bus didn't take the icon within 5 s")),
                Err(RecvTimeoutError::Disconnected) => Err(anyhow::anyhow!("making the icon panicked")),
            }
        }
    }

    /// Say "Hide Wave Tune" while the window is on screen, else "Show Wave Tune".
    /// Whether there's an icon to bring the window back with. On Linux there isn't while
    /// the desktop has no tray (not started yet, turned off or restarting).
    pub fn visible(&self) -> bool {
        #[cfg(not(target_os = "linux"))]
        return true;
        #[cfg(target_os = "linux")]
        self.online.load(Ordering::Relaxed)
    }

    /// Say "Hide Wave Tune" while the window is on screen, else "Show Wave Tune".
    pub fn set_shown(&mut self, shown: bool) {
        if shown == self.shown {
            return;
        }
        self.shown = shown;
        #[cfg(not(target_os = "linux"))]
        self.icon.set_shown(shown);
        #[cfg(target_os = "linux")]
        let _ = self.changes.send(Box::new(move |t| t.shown = shown));
    }

    /// The song (title and artists) in the menu and the tooltip, and "Pause" while it plays.
    pub fn set_now(&mut self, song: Option<(&str, &str)>, playing: bool) {
        let song = song.map(|(title, artist)| if artist.is_empty() { title.to_owned() } else { format!("{title} — {artist}") });
        let now = Now { song, playing };
        if now == self.now {
            return;
        }
        self.now = now.clone();
        #[cfg(not(target_os = "linux"))]
        self.icon.set_now(&now);
        #[cfg(target_os = "linux")]
        let _ = self.changes.send(Box::new(move |t| t.now = now));
    }
}

#[cfg(target_os = "linux")]
type Change = Box<dyn FnOnce(&mut LinuxTray) + Send>;

/// Why there's no icon. Someone turning the setting on is told it can't work here; with
/// `wait` it was on already, and one launch without D-Bus shouldn't turn it off.
#[cfg(target_os = "linux")]
fn failed(e: ksni::Error, wait: bool) -> anyhow::Error {
    if wait {
        return e.into();
    }
    log::warn!("tray: {e}");
    Unsupported(crate::tr!("settings-tray-no-host").to_owned()).into()
}

/// The song for a tooltip that may read it as markup. Only one with a "<" is escaped:
/// KDE shows the rest as plain text, where "&amp;" would stay "&amp;".
#[cfg(target_os = "linux")]
fn tooltip_song(song: &str) -> String {
    if !song.contains('<') {
        return song.to_owned();
    }
    song.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// "Wave Tune", with the song under it, on Windows and macOS. Windows cuts a tooltip off at
/// 127 characters (UTF-16 ones), so a long one ends in "…" there instead.
#[cfg(any(not(target_os = "linux"), test))]
fn tooltip(song: Option<&str>) -> String {
    let Some(song) = song else { return "Wave Tune".to_owned() };
    cut(&format!("Wave Tune\n{song}"), 127, |g| g.encode_utf16().count())
}

/// The song line at the top of the menu. The menu is as wide as its widest item, so a
/// long title would stretch it across the screen; past 60 letters it ends in "…".
fn menu_song(song: &str) -> String {
    cut(song, 60, |_| 1)
}

/// `s`, or as much of it as fits in `max` with a "…" after, where `len` measures each
/// letter. It's cut between letters as a reader sees them (an accent or an emoji made
/// of several characters stays whole).
fn cut(s: &str, max: usize, len: impl Fn(&str) -> usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    if s.graphemes(true).map(&len).sum::<usize>() <= max {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut used = len("…");
    for g in s.graphemes(true) {
        used += len(g);
        if used > max {
            break;
        }
        out.push_str(g);
    }
    // No space before the "…".
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

#[cfg(target_os = "linux")]
impl Drop for Tray {
    fn drop(&mut self) {
        gtk_thread::hide();
    }
}

/// Where a Flatpak keeps the icon's picture. The tray, outside the sandbox, reads it from
/// a file, and by default that's in `$XDG_RUNTIME_DIR/tray-icon`, which the host can't
/// see unless the Flatpak is given it. The app's own `$XDG_RUNTIME_DIR/app/<its id>` is
/// shared with the host at the same path, so the icon shows with no extra permission and
/// doesn't share a folder with other apps' icons.
#[cfg(target_os = "linux")]
fn flatpak_icon_dir(runtime: Option<std::ffi::OsString>, id: Option<std::ffi::OsString>) -> Option<std::path::PathBuf> {
    let (runtime, id) = (runtime.filter(|r| !r.is_empty())?, id.filter(|i| !i.is_empty())?);
    Some(std::path::Path::new(&runtime).join("app").join(id).join("tray-icon"))
}

#[cfg(target_os = "linux")]
mod gtk_thread {
    use std::cell::RefCell;
    use std::panic::AssertUnwindSafe;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    use super::{Icon, Unsupported};

    thread_local! {
        static ICON: RefCell<Option<Icon>> = const { RefCell::new(None) };
    }

    /// Start GTK's thread once; an error if GTK can't start (no display).
    fn start() -> anyhow::Result<()> {
        static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
        STARTED
            .get_or_init(|| {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::Builder::new()
                    .name("gtk".into())
                    .spawn(move || match gtk::init() {
                        Ok(()) => {
                            let _ = tx.send(Ok(()));
                            gtk::main();
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                        }
                    })
                    .map_err(|e| e.to_string())?;
                rx.recv().map_err(|e| e.to_string())?
            })
            .clone()
            .map_err(|e| Unsupported(crate::tr!("settings-tray-no-gtk", error = e)).into())
    }

    /// The names libappindicator-sys 0.9.0 loads the AppIndicator library by, in its
    /// order (its `LIB`, with the `backcompat` names it has by default).
    const APPINDICATOR: [&std::ffi::CStr; 4] =
        [c"libayatana-appindicator3.so.1", c"libappindicator3.so.1", c"libayatana-appindicator3.so", c"libappindicator3.so"];

    /// Load the AppIndicator library before tray-icon does: libappindicator-sys panics if
    /// it can't, and that panic, on GTK's thread, would end the app. Loaded the same way
    /// (same names, order and flags, from the same executable), so its own load then finds
    /// this one, which stays loaded. A failure isn't remembered: installing the library
    /// and turning the setting on again tries again.
    fn load_appindicator() -> Result<(), String> {
        static LOADED: AtomicBool = AtomicBool::new(false);
        if LOADED.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut errors = Vec::new();
        for name in APPINDICATOR {
            // SAFETY: `name` is a C string. This is the library tray-icon loads anyway
            // (running its initializers); the handle is never closed.
            if !unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) }.is_null() {
                LOADED.store(true, Ordering::Relaxed);
                return Ok(());
            }
            // SAFETY: dlerror's message is a C string, valid until the next dl* call on this thread.
            let e = unsafe { libc::dlerror() };
            errors.push(if e.is_null() { name.to_string_lossy().into_owned() } else { unsafe { std::ffi::CStr::from_ptr(e) }.to_string_lossy().into_owned() });
        }
        Err(errors.join("; "))
    }

    /// Run `f` on GTK's thread. A panic can't unwind out of GLib's callback (it would end
    /// the app), so it stops here; the panic hook has logged it.
    fn invoke(f: impl FnOnce() + Send + 'static) {
        gtk::glib::MainContext::default().invoke(move || {
            let _ = std::panic::catch_unwind(AssertUnwindSafe(f));
        });
    }

    pub fn show(png: image::RgbaImage) -> anyhow::Result<()> {
        if let Err(e) = load_appindicator() {
            log::warn!("tray: no AppIndicator library: {e}");
            return Err(Unsupported(crate::tr!("settings-tray-no-appindicator").to_owned()).into());
        }
        start()?;
        let (tx, rx) = std::sync::mpsc::channel();
        invoke(move || {
            let res = super::build(png).map(|icon| ICON.with(|i| *i.borrow_mut() = Some(icon)));
            let _ = tx.send(res.map_err(|e| e.to_string()));
        });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(res) => res.map_err(|e| anyhow::anyhow!(e)),
            Err(RecvTimeoutError::Timeout) => Err(anyhow::anyhow!("GTK didn't make the icon within 5 s")),
            Err(RecvTimeoutError::Disconnected) => Err(anyhow::anyhow!("making the icon panicked")),
        }
    }

    pub fn set_shown(shown: bool) {
        invoke(move || {
            ICON.with(|i| {
                if let Some(i) = &*i.borrow() {
                    i.set_shown(shown);
                }
            })
        });
    }

    pub fn set_now(now: super::Now) {
        invoke(move || {
            ICON.with(|i| {
                if let Some(i) = &*i.borrow() {
                    i.set_now(&now);
                }
            })
        });
    }

    pub fn hide() {
        invoke(|| ICON.with(|i| drop(i.borrow_mut().take())));
    }
}

fn push(cmd: Cmd, wake: &impl Fn()) {
    INTERACTING.store(true, Ordering::Relaxed);
    PENDING.lock().unwrap().push(cmd);
    wake();
}

#[cfg(not(target_os = "linux"))]
fn interact(wake: &impl Fn()) {
    INTERACTING.store(true, Ordering::Relaxed);
    wake();
}

/// Clicks since the last call.
pub fn take() -> Vec<Cmd> {
    std::mem::take(&mut *PENDING.lock().unwrap())
}

/// The UI may be losing focus because a tray icon or menu is being used.
pub fn interacting() -> bool {
    INTERACTING.load(Ordering::Relaxed)
}

/// The frame that saw the tray interaction has now handled focus and tray commands.
pub fn finish_interaction() {
    INTERACTING.store(false, Ordering::Relaxed);
}

#[cfg(not(target_os = "linux"))]
mod desktop {
    use std::sync::Once;

    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    use super::{Cmd, Now, interact, menu_song, push, tooltip};

    /// The icon and the menu items that change.
    pub struct Icon {
        icon: TrayIcon,
        song: MenuItem,
        play: MenuItem,
        next: MenuItem,
        prev: MenuItem,
        toggle: MenuItem,
    }

    impl Icon {
        pub fn set_shown(&self, shown: bool) {
            self.toggle.set_text(if shown { crate::tr!("window-tray-hide") } else { crate::tr!("window-tray-show") });
        }

        pub fn set_now(&self, now: &Now) {
            self.song.set_text(now.song.as_deref().map_or_else(|| crate::tr!("player-nothing-playing").to_owned(), menu_song));
            self.play.set_text(if now.playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") });
            // Nothing to play, skip or go back to.
            for item in [&self.play, &self.next, &self.prev] {
                item.set_enabled(now.song.is_some());
            }
            let _ = self.icon.set_tooltip(Some(tooltip(now.song.as_deref())));
        }
    }

    pub fn build(png: image::RgbaImage, wake: impl Fn() + Send + Sync + Clone + 'static) -> anyhow::Result<Icon> {
        // The handlers are process-wide and can only be set once.
        static HANDLERS: Once = Once::new();
        HANDLERS.call_once(|| {
            let w = wake.clone();
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                match e {
                    TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => {
                        push(Cmd::Click, &w);
                    }
                    TrayIconEvent::Click { .. } | TrayIconEvent::DoubleClick { .. } => interact(&w),
                    _ => {}
                }
            }));
            MenuEvent::set_event_handler(Some(move |e: MenuEvent| match e.id.as_ref() {
                "play" => push(Cmd::PlayPause, &wake),
                "next" => push(Cmd::Next, &wake),
                "prev" => push(Cmd::Prev, &wake),
                "recognize" => push(Cmd::Recognize, &wake),
                "toggle" => push(Cmd::Toggle, &wake),
                "quit" => push(Cmd::Quit, &wake),
                _ => {}
            }));
        });

        let song = MenuItem::with_id("song", crate::tr!("player-nothing-playing"), false, None);
        let play = MenuItem::with_id("play", crate::tr!("ui-play"), false, None);
        let next = MenuItem::with_id("next", crate::tr!("ui-next"), false, None);
        let prev = MenuItem::with_id("prev", crate::tr!("ui-previous"), false, None);
        let toggle = MenuItem::with_id("toggle", crate::tr!("window-tray-show"), true, None);
        let menu = Menu::with_items(&[
            &song,
            &play,
            &next,
            &prev,
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id("recognize", crate::tr!("recognize-song"), true, None),
            &toggle,
            &MenuItem::with_id("quit", crate::tr!("window-quit"), true, None),
        ])?;
        let (w, h) = png.dimensions();
        let icon = TrayIconBuilder::new()
            .with_icon(tray_icon::Icon::from_rgba(png.into_raw(), w, h)?)
            .with_tooltip("Wave Tune")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        Ok(Icon { icon, song, play, next, prev, toggle })
    }
}

#[cfg(not(target_os = "linux"))]
use desktop::{Icon, build};

#[cfg(target_os = "linux")]
struct LinuxTray {
    icon: ksni::Icon,
    shown: bool,
    now: Now,
    online: std::sync::Arc<AtomicBool>,
    wake: Box<dyn Fn() + Send + Sync>,
}

#[cfg(target_os = "linux")]
impl LinuxTray {
    fn new(png: image::RgbaImage, online: std::sync::Arc<AtomicBool>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (width, height) = png.dimensions();
        // ksni expects ARGB32 in network byte order.
        let mut argb = Vec::with_capacity((width * height * 4) as usize);
        for p in png.pixels() {
            let [r, g, b, a] = p.0;
            argb.extend_from_slice(&[a, r, g, b]);
        }
        Self {
            icon: ksni::Icon { width: width as i32, height: height as i32, data: argb },
            shown: false,
            now: Now::default(),
            online,
            wake: Box::new(wake),
        }
    }

    fn push(&self, cmd: Cmd) {
        push(cmd, &self.wake);
    }
}

#[cfg(target_os = "linux")]
impl ksni::Tray for LinuxTray {
    fn id(&self) -> String {
        "ytm-rs".to_owned()
    }

    fn title(&self) -> String {
        "Wave Tune".to_owned()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Wave Tune".to_owned(),
            description: self.now.song.as_deref().map(tooltip_song).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn watcher_online(&self) {
        log::info!("tray: the desktop has one now");
        self.online.store(true, Ordering::Relaxed);
        (self.wake)();
    }

    /// True: keep the icon ready for when the tray is (back) there.
    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        log::info!("tray: the desktop has none now ({reason:?})");
        self.online.store(false, Ordering::Relaxed);
        (self.wake)();
        true
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.push(Cmd::Click);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        let has_song = self.now.song.is_some();
        let song_label = self.now.song.as_deref().map_or_else(|| crate::tr!("player-nothing-playing").to_owned(), menu_song);
        let play_label = if self.now.playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") }.to_owned();
        let toggle_label = if self.shown { crate::tr!("window-tray-hide") } else { crate::tr!("window-tray-show") }.to_owned();

        vec![
            StandardItem {
                label: song_label,
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: play_label,
                enabled: has_song,
                activate: Box::new(|t: &mut Self| t.push(Cmd::PlayPause)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: crate::tr!("ui-next").to_owned(),
                enabled: has_song,
                activate: Box::new(|t: &mut Self| t.push(Cmd::Next)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: crate::tr!("ui-previous").to_owned(),
                enabled: has_song,
                activate: Box::new(|t: &mut Self| t.push(Cmd::Prev)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: crate::tr!("recognize-song").to_owned(),
                activate: Box::new(|t: &mut Self| t.push(Cmd::Recognize)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: toggle_label,
                activate: Box::new(|t: &mut Self| t.push(Cmd::Toggle)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: crate::tr!("window-quit").to_owned(),
                activate: Box::new(|t: &mut Self| t.push(Cmd::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_fits_windows() {
        assert_eq!(tooltip(None), "Wave Tune");
        assert_eq!(tooltip(Some("Song — Artist")), "Wave Tune\nSong — Artist");
        // Just fits: left as it is.
        let fits = "a".repeat(127 - 10);
        assert_eq!(tooltip(Some(&fits)), format!("Wave Tune\n{fits}"));
        assert_eq!(tooltip(Some(&"a".repeat(200))), format!("Wave Tune\n{}…", "a".repeat(116)));
        // Cut between characters, never inside one (an emoji is two UTF-16 ones).
        let emoji = tooltip(Some(&"😀".repeat(100)));
        assert_eq!(emoji, format!("Wave Tune\n{}…", "😀".repeat(58)));
        assert!(emoji.encode_utf16().count() <= 127);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_tray_turns_the_setting_off_only_when_it_was_just_turned_on() {
        assert!(failed(ksni::Error::WontShow, false).downcast_ref::<Unsupported>().is_some());
        assert!(failed(ksni::Error::WontShow, true).downcast_ref::<Unsupported>().is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_icon_follows_the_desktops_tray() {
        use ksni::Tray as _;
        let online = std::sync::Arc::new(AtomicBool::new(true));
        let tray = LinuxTray::new(image::RgbaImage::new(1, 1), online.clone(), || {});
        // Stays ready for the tray to come back.
        assert!(tray.watcher_offline(ksni::OfflineReason::No));
        assert!(!online.load(Ordering::Relaxed));
        tray.watcher_online();
        assert!(online.load(Ordering::Relaxed));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_tooltip_has_the_name_once_and_the_song_as_written() {
        use ksni::Tray as _;
        let mut tray = LinuxTray::new(image::RgbaImage::new(1, 1), Default::default(), || {});
        assert_eq!((tray.tool_tip().title.as_str(), tray.tool_tip().description.as_str()), ("Wave Tune", ""));
        tray.now.song = Some("This & That — Artist".to_owned());
        assert_eq!(tray.tool_tip().description, "This & That — Artist");
        tray.now.song = Some("<b>This</b> & That — Artist".to_owned());
        assert_eq!(tray.tool_tip().description, "&lt;b&gt;This&lt;/b&gt; &amp; That — Artist");
    }

    #[test]
    fn menu_song_stays_narrow() {
        assert_eq!(menu_song("Song — Artist"), "Song — Artist");
        let fits = "a".repeat(60);
        assert_eq!(menu_song(&fits), fits);
        assert_eq!(menu_song(&"a".repeat(200)), format!("{}…", "a".repeat(59)));
        // An emoji made of several characters, and a letter with its accent apart, stay whole.
        let family = "👨‍👩‍👧";
        assert_eq!(menu_song(&family.repeat(100)), format!("{}…", family.repeat(59)));
        let e = "e\u{301}";
        assert_eq!(menu_song(&e.repeat(100)), format!("{}…", e.repeat(59)));
        // No space left hanging before the "…".
        assert_eq!(menu_song(&format!("{} b{}", "a".repeat(58), "c".repeat(50))), format!("{}…", "a".repeat(58)));
    }
}
