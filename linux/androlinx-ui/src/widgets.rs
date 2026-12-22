//! Small building blocks shared by the popup and the phone panel.

use std::{
    cell::Cell,
    time::{Duration, Instant},
};

use gtk::prelude::*;

use crate::icons::icon;

thread_local! {
    static MOVED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Cards have come, gone or changed: something else is under the pointer now.
pub fn moved() {
    MOVED.set(Some(Instant::now()));
}

/// Whether a click can be meant for what is under the pointer. Nobody sees and
/// clicks that fast: right after a change it was meant for what was there
/// before, or for another program that the popup has just covered. "Answer"
/// gives way to "To phone", for example, and a list moves when a call comes in.
pub fn is_meant() -> bool {
    MOVED.get().is_none_or(|t| t.elapsed() >= Duration::from_millis(800))
}

fn if_meant(click: &impl Fn()) {
    if is_meant() {
        click();
    }
}

pub fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_line_wrap(true);
    l.set_max_width_chars(38);
    for c in class.split_whitespace() {
        l.style_context().add_class(c);
    }
    l
}

/// A label that stays on one line and ends in "…" when it does not fit.
pub fn line(text: &str, class: &str) -> gtk::Label {
    let l = label(text, class);
    l.set_line_wrap(false);
    l.set_max_width_chars(1);
    l.set_hexpand(true);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l
}

pub fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

pub fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

fn classes(b: &gtk::Button, class: &str) {
    // The keyboard stays with the text field.
    b.set_can_focus(false);
    for c in class.split_whitespace() {
        b.style_context().add_class(c);
    }
}

pub fn button(text: &str, class: &str, click: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    classes(&b, class);
    b.connect_clicked(move |_| if_meant(&click));
    b
}

/// A button that is only an icon; `name` says what it does (tooltip, screen reader).
pub fn icon_button(glyph: &'static str, name: &str, class: &str, click: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    b.add(&icon(glyph, 18));
    classes(&b, class);
    b.set_valign(gtk::Align::Center);
    b.set_tooltip_text(Some(name));
    if let Some(a) = b.accessible() {
        a.set_name(name);
    }
    b.connect_clicked(move |_| if_meant(&click));
    b
}

/// An entry with a hint that stays while the entry has the keyboard: GTK
/// hides an entry's own hint then, just when it would help.
pub fn hinted(entry: &gtk::Entry, text: &str, inset: i32) -> gtk::Overlay {
    entry.set_hexpand(true);
    // As wide as there is room, not as wide as an entry likes to be.
    entry.set_width_chars(4);
    let hint = line(text, "hint");
    hint.set_margin_start(inset);
    hint.set_no_show_all(true);
    hint.set_visible(entry.text().is_empty());
    let over = gtk::Overlay::new();
    over.set_hexpand(true);
    over.add(entry);
    over.add_overlay(&hint);
    over.set_overlay_pass_through(&hint, true);
    entry.connect_changed(move |e| hint.set_visible(e.text().is_empty()));
    if let Some(a) = entry.accessible() {
        a.set_name(text);
    }
    over
}

/// An icon with its name under it.
pub fn tile(glyph: &'static str, text: &str, class: &str, click: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    let inner = vbox(4);
    inner.set_valign(gtk::Align::Center);
    inner.add(&icon(glyph, 18));
    inner.add(&gtk::Label::new(Some(text)));
    b.add(&inner);
    classes(&b, class);
    b.connect_clicked(move |_| if_meant(&click));
    b
}

/// A coloured circle with the first letter of a name; the same name always
/// has the same colour. A number without a name gets a figure instead.
pub fn avatar(name: &str, large: bool) -> gtk::Widget {
    let holder = hbox(0);
    holder.set_halign(gtk::Align::Center);
    holder.set_valign(gtk::Align::Center);
    let ctx = holder.style_context();
    ctx.add_class("avatar");
    if large {
        ctx.add_class("large");
    }
    let content: gtk::Widget = match name.chars().find(|c| !c.is_whitespace()).filter(|c| c.is_alphabetic()) {
        Some(c) => {
            ctx.add_class(&format!("c{}", name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into())) % 5));
            gtk::Label::new(Some(&c.to_uppercase().to_string())).upcast()
        }
        None => {
            ctx.add_class("c5");
            icon("user", 18).upcast()
        }
    };
    content.set_hexpand(true);
    holder.add(&content);
    // The letter fills the circle, but the circle does not fill the row.
    holder.set_hexpand(false);
    holder.upcast()
}

/// "20:34" today, "Yesterday", the day of the week, or the date.
pub fn when(ms: i64) -> String {
    let (Ok(t), Ok(now)) = (glib::DateTime::from_unix_local(ms / 1000), glib::DateTime::now_local()) else { return String::new() };
    // Counted by the calendar: a day is not always 24 hours long.
    let day = |d: &glib::DateTime| calendar_day(d.year(), d.month(), d.day_of_month());
    let text = match day(&now) - day(&t) {
        i64::MIN..=0 => t.format("%H:%M"),
        1 => return "Yesterday".to_string(),
        2..=6 => t.format("%A"),
        _ if t.year() == now.year() => t.format("%e %b"),
        _ => t.format("%e %b %Y"),
    };
    text.map(|s| s.trim().to_string()).unwrap_or_default()
}

/// The same with the time of day: "20:34", "Yesterday 20:34", "3 Dec 20:34".
pub fn when_exactly(ms: i64) -> String {
    let day = when(ms);
    let time = glib::DateTime::from_unix_local(ms / 1000).and_then(|t| t.format("%H:%M")).unwrap_or_default();
    if day == time.as_str() {
        day
    } else {
        format!("{day} {time}")
    }
}

fn calendar_day(year: i32, month: i32, day: i32) -> i64 {
    glib::DateTime::from_utc(year, month, day, 12, 0, 0.0).map(|d| d.to_unix() / 86_400).unwrap_or(0)
}

/// `2:05` or `1:02:05`.
pub fn clock(secs: i64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// How long a finished call was, in words.
pub fn spoken(secs: i64) -> String {
    match secs {
        ..60 => format!("{secs} sec"),
        60..3600 => format!("{} min", (secs + 30) / 60),
        _ => format!("{} h {} min", secs / 3600, secs / 60 % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        assert_eq!(clock(125), "2:05");
        assert_eq!(clock(3725), "1:02:05");
        assert_eq!(spoken(6), "6 sec");
        assert_eq!(spoken(239), "4 min");
        assert_eq!(spoken(3720), "1 h 2 min");
    }

    #[test]
    fn days_around_a_clock_change() {
        // New Zealand put its clocks forward on 27 September 2026.
        assert_eq!(calendar_day(2026, 9, 27) - calendar_day(2026, 9, 26), 1);
        assert_eq!(calendar_day(2027, 1, 1) - calendar_day(2026, 12, 31), 1);
    }

    #[test]
    fn days() {
        let now = glib::real_time() / 1000;
        assert!(when(now).contains(':'));
        assert_eq!(when(now - 86_400_000), "Yesterday");
        assert_eq!(when_exactly(now), when(now));
        assert_eq!(when_exactly(now - 86_400_000).split(' ').count(), 2);
        assert!(when_exactly(now - 86_400_000).starts_with("Yesterday ") && when_exactly(now - 400 * 86_400_000).contains(':'));
        assert!(!when(now - 3 * 86_400_000).contains(':'));
    }
}
