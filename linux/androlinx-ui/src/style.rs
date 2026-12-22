//! Colours and shapes of the windows, in a dark and a light version. Which
//! one is used follows the desktop's setting, also while a window is open.

use gtk::{gio, glib::prelude::*, prelude::*};

const DARK: &str = "
@define-color al_bg #1a1d1c; @define-color al_up #262b29; @define-color al_up2 #323835; @define-color al_press #151817;
@define-color al_line #343a37; @define-color al_ink #f1f4f2; @define-color al_dim #a9b3ae;
@define-color al_okink #6fd39b; @define-color al_badink #ff9c8f; @define-color al_warn #e7b75a; @define-color al_mine #1d4a31;
";
const LIGHT: &str = "
@define-color al_bg #ffffff; @define-color al_up #eef1ef; @define-color al_up2 #e0e5e2; @define-color al_press #cfd6d2;
@define-color al_line #d3dad6; @define-color al_ink #171b19; @define-color al_dim #58625d;
@define-color al_okink #16693a; @define-color al_badink #ad2f22; @define-color al_warn #80590a; @define-color al_mine #d9f0e2;
";

/// Everything is under `.al`, so that the title bar an ordinary window gets
/// (GNOME, X11) keeps the look of the desktop.
const RULES: &str = r#"
window.al-clear { background: transparent; }
window.al-plain { background-color: @al_bg; }
.al { color: @al_ink; font-size: 14px; }
.al .card { background-color: @al_bg; border: 1px solid @al_line; border-radius: 16px; padding: 14px; }
.al .panel { background-color: @al_bg; border: 1px solid @al_line; border-radius: 16px; }
/* An ordinary window has a frame already. */
window.al-plain .al .card, window.al-plain .al .panel { border: none; border-radius: 0; }
.al .pill { background-color: @al_bg; border: 1px solid @al_line; border-radius: 25px; padding: 5px 6px 5px 6px; }
.al .inset { background-color: @al_up; border-radius: 12px; padding: 8px 6px 8px 12px; }
.al .banner { background-color: @al_up; color: @al_warn; border-radius: 12px; padding: 10px 12px; font-size: 13px; }

.al .who { font-size: 17px; font-weight: 600; }
.al .name { font-weight: 500; }
.al .strong { font-weight: 700; }
.al .sub { font-size: 13px; color: @al_dim; }
.al .ink { color: @al_ink; }
.al .warn { color: @al_warn; font-weight: 500; }
.al .badink { color: @al_badink; }
.al .toast { background-color: @al_ink; color: @al_bg; border-radius: 10px; padding: 7px 12px; font-size: 13px; font-weight: 500; }
.al .code { font-size: 30px; font-weight: 600; letter-spacing: 3px; }
.al .msg { font-size: 15px; }
.al .msgtime { font-size: 12px; color: @al_dim; }

.al .avatar { border-radius: 22px; color: #ffffff; font-weight: 600; min-width: 36px; min-height: 36px; }
.al .avatar.large { font-size: 16px; min-width: 44px; min-height: 44px; }
.al .c0 { background-color: #8d3f63; } .al .c1 { background-color: #1d6f6a; } .al .c2 { background-color: #5b4a9c; }
.al .c3 { background-color: #7a5620; } .al .c4 { background-color: #2f5f94; } .al .c5 { background-color: #5d6662; }

.al button { border: none; border-radius: 12px; padding: 0 14px; margin: 0; min-height: 40px; min-width: 0;
             background-image: none; background-color: @al_up; color: @al_ink; box-shadow: none; text-shadow: none;
             outline-style: none; font-weight: 500; transition: background-color 90ms ease-out; }
.al button label { padding: 0; }
.al button:hover { background-color: @al_up2; }
.al button.big { min-height: 44px; font-weight: 600; }
.al button.good { background-color: #1b7f45; color: #ffffff; font-weight: 600; }
.al button.good:hover { background-color: #21924f; }
.al button.bad { background-color: #c0392b; color: #ffffff; font-weight: 600; }
.al button.bad:hover { background-color: #d3473a; }
.al button.refuse { color: @al_badink; }
.al button.quiet, .al button.link, .al button.round { background-color: transparent; }
.al button.quiet { color: @al_dim; min-height: 32px; padding: 0 10px; border-radius: 10px; }
.al button.link { color: @al_okink; font-weight: 600; min-height: 36px; padding: 0 10px; border-radius: 10px; }
.al button.round { color: @al_dim; min-height: 36px; min-width: 36px; padding: 0; border-radius: 18px; }
.al button.round.call { color: @al_okink; }
.al button.quiet:hover, .al button.link:hover, .al button.round:hover { background-color: @al_up2; }
.al button.tile { min-height: 56px; padding: 0 2px; font-size: 12px; }
.al button.on { background-color: @al_ink; color: @al_bg; }
.al button.on:hover { background-color: alpha(@al_ink, 0.85); }
.al button.key { min-height: 48px; font-size: 18px; }
.al button.square { min-height: 44px; min-width: 44px; padding: 0; }
.al button.tab { min-height: 52px; padding: 0 2px; font-size: 12px; background-color: transparent; color: @al_dim; }
.al button.tab:hover { background-color: @al_up; }
.al button.tab.here { background-color: @al_up; color: @al_okink; font-weight: 600; }
.al button.pillbtn { min-height: 38px; border-radius: 19px; font-size: 13px; }
.al .badge { background-color: #1b7f45; color: #ffffff; border-radius: 8px; padding: 0 5px; font-size: 11px; font-weight: 700; }
.al .nav { border-top: 1px solid @al_line; padding: 6px; }

.al list { background-color: transparent; }
.al list row { background-color: transparent; border-radius: 12px; padding: 6px 4px 6px 10px; min-height: 40px; color: @al_ink; outline-style: none; }
.al list row:hover { background-color: @al_up; }
.al list row:selected { background-color: @al_up; }
.al scrolledwindow, .al viewport, .al stack { background-color: transparent; border: none; }
.al scrolledwindow undershoot, .al scrolledwindow overshoot { background: none; }

.al .field { background-color: @al_up; border-radius: 12px; padding: 0 12px; }
.al .field image, .al .hint { color: @al_dim; }
.al entry { min-height: 44px; border: none; border-radius: 12px; padding: 0 12px; background-image: none; background-color: @al_up;
            color: @al_ink; box-shadow: none; outline-style: none; caret-color: @al_ink; font-size: 15px; }
.al .field entry { padding: 0; background-color: transparent; }
.al .hint { font-size: 15px; }

.al .bubble-in, .al .bubble-out { border-radius: 14px; padding: 8px 12px; }
.al .bubble-in { background-color: @al_up; margin-right: 40px; }
.al .bubble-out { background-color: @al_mine; margin-left: 40px; }

.al scale { padding: 4px 0; margin: 0; }
.al scale trough { background-color: @al_up2; background-image: none; border: none; min-height: 4px; border-radius: 2px; }
.al scale highlight { background-color: @al_okink; background-image: none; border: none; border-radius: 2px; }
.al scale slider { background-color: @al_ink; background-image: none; min-width: 14px; min-height: 14px; margin: -6px; border-radius: 8px; border: none; box-shadow: none; }
.al progressbar trough { background-color: @al_up; background-image: none; border: none; min-height: 6px; border-radius: 3px; }
.al progressbar progress { background-color: @al_warn; background-image: none; border: none; min-height: 6px; border-radius: 3px; }

.al button:disabled, .al entry:disabled { opacity: 0.45; }

/* Pressed states come last: a pressed button is also hovered. */
.al button:active { background-color: @al_press; }
.al button.good:active { background-color: #125a30; }
.al button.bad:active { background-color: #8f2a20; }
.al button.on:active { background-color: alpha(@al_ink, 0.7); }
.al list row:active { background-color: @al_press; }
"#;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";

/// The number inside a variant, however many variants are wrapped around it.
fn number(v: &glib::Variant) -> Option<u32> {
    let mut v = v.clone();
    while v.is::<glib::Variant>() {
        v = v.as_variant()?;
    }
    v.get::<u32>()
}

/// The desktop's own GTK theme is a dark one.
fn gtk_is_dark() -> bool {
    gtk::Settings::default().is_some_and(|s| {
        s.is_gtk_application_prefer_dark_theme() || s.gtk_theme_name().is_some_and(|n| n.to_lowercase().contains("dark"))
    })
}

/// 1 means dark and 2 light; anything else is no wish.
fn is_dark(scheme: Option<u32>, gtk_dark: bool) -> bool {
    match scheme {
        Some(1) => true,
        Some(2) => false,
        Some(_) => gtk_dark,
        // No such setting on this desktop: dark, as these windows always were.
        None => true,
    }
}

/// Loads the style for all windows of this process.
pub fn install() {
    let provider = gtk::CssProvider::new();
    if let Some(screen) = gtk::gdk::Screen::default() {
        gtk::StyleContext::add_provider_for_screen(&screen, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    // A plain colour behind the cards instead of the desktop showing through
    // (for taking pictures of the window).
    let backdrop = std::env::var("ANDROLINX_UI_BACKDROP").map(|c| format!(".backdrop {{ background: {c}; padding: 14px; }}")).unwrap_or_default();
    let gtk_dark = gtk_is_dark();
    let apply = move |dark: bool| {
        let css = format!("{}{RULES}{backdrop}", if dark { DARK } else { LIGHT });
        if let Err(e) = provider.load_from_data(css.as_bytes()) {
            eprintln!("androlinx-ui: style: {e}");
        }
        // For the title bar of an ordinary window.
        if let Some(s) = gtk::Settings::default() {
            s.set_gtk_application_prefer_dark_theme(dark);
        }
    };
    match std::env::var("ANDROLINX_THEME").as_deref() {
        Ok("dark") => return apply(true),
        Ok("light") => return apply(false),
        _ => {}
    }
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return apply(is_dark(None, gtk_dark)) };
    let scheme = bus
        .call_sync(
            Some(PORTAL),
            PORTAL_PATH,
            PORTAL_SETTINGS,
            "Read",
            Some(&(APPEARANCE, "color-scheme").to_variant()),
            None,
            // A popup for a ringing call does not wait for a service to start.
            gio::DBusCallFlags::NO_AUTO_START,
            250,
            gio::Cancellable::NONE,
        )
        .ok()
        .and_then(|r| number(&r.child_value(0)));
    apply(is_dark(scheme, gtk_dark));
    // The subscription lasts as long as the process.
    #[allow(deprecated)]
    bus.signal_subscribe(Some(PORTAL), Some(PORTAL_SETTINGS), Some("SettingChanged"), Some(PORTAL_PATH), Some(APPEARANCE), gio::DBusSignalFlags::NONE, move |_, _, _, _, _, args| {
        if args.child_value(1).str() == Some("color-scheme") {
            apply(is_dark(number(&args.child_value(2)), gtk_dark));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_scheme() {
        assert!(is_dark(Some(1), false));
        assert!(!is_dark(Some(2), true));
        // GNOME says "no wish" for its normal, light look.
        assert!(!is_dark(Some(0), false));
        assert!(is_dark(Some(0), true));
        assert!(is_dark(None, false));
        // The portal wraps the number twice.
        assert_eq!(number(&1u32.to_variant().to_variant().to_variant()), Some(1));
    }
}
