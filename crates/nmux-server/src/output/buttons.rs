//! A bar of buttons: what a terminal has at its foot in place of [`super::bar_line`]'s bar where the configuration asks for it
//! (`overlay.buttons`). Node has none. At the left it says who is speaking, the session's name and the time, as the other bar
//! does and in its colours; at the right is a button for each thing a key does, after a hint on the key that has them take the
//! mouse. While they have it, a button to stop that is in the hint's place, and the key of the one the mouse is over in the
//! time's.
//!
//! A button's ends are half blocks, as the tag's are: every font has them, which cannot be said of rounded ones.

use std::fmt::Write as _;

use nmux_term::wcwidth;
use nmux_time::{month_short, wall};
use nmux_wire::BarButton;

use super::bar::{BarInfo, tips_of};

/// Where the mouse is among the buttons of a bar that has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pointer {
    /// The action of the button it is over.
    pub at: Option<String>,
    /// That one is held down.
    pub held: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rgb(u8, u8, u8);

const BAR: Rgb = Rgb(30, 41, 59);
const TEAL: Rgb = Rgb(20, 184, 166);
const INK: Rgb = Rgb(15, 23, 42);
const WHITE: Rgb = Rgb(248, 250, 252);
const LIGHT: Rgb = Rgb(203, 213, 225);
const SOFT: Rgb = Rgb(148, 163, 184);
const DOT: Rgb = Rgb(100, 116, 139);
const MINT: Rgb = Rgb(94, 234, 212);
/// A button at rest, and once the mouse is on the buttons.
const REST: Rgb = Rgb(51, 65, 85);
const LIVE: Rgb = Rgb(71, 85, 105);
/// The button that gives the mouse back.
const STOP: Rgb = Rgb(26, 95, 100);
/// For what sends someone away: its icon, and the button under the mouse.
const ROSE: Rgb = Rgb(253, 164, 175);
const RED: Rgb = Rgb(225, 29, 72);
/// The other icons', one after another.
const ICONS: [Rgb; 5] = [Rgb(252, 211, 77), MINT, Rgb(196, 181, 253), Rgb(125, 211, 252), Rgb(134, 239, 172)];

impl Rgb {
    /// This, `percent` of the way to another.
    fn to(self, other: Self, percent: i32) -> Self {
        let mix = |a: u8, b: u8| {
            let (a, b) = (i32::from(a), i32::from(b));
            u8::try_from(a + (b - a) * percent / 100).unwrap_or(0)
        };
        Self(mix(self.0, other.0), mix(self.1, other.1), mix(self.2, other.2))
    }

    /// The nearest of the 256 colours past the first 16, which are the theme's to say.
    fn nearest(self) -> u8 {
        let value = |i: u8| if i == 0 { 0 } else { 55 + 40 * i };
        let level = |v: u8| (0..6u8).min_by_key(|&i| value(i).abs_diff(v)).unwrap_or(0);
        let far = |c: Self| {
            let d = |a: u8, b: u8| u32::from(a.abs_diff(b)).pow(2);
            d(self.0, c.0) + d(self.1, c.1) + d(self.2, c.2)
        };
        let (r, g, b) = (level(self.0), level(self.1), level(self.2));
        let cube = (16 + 36 * r + 6 * g + b, far(Self(value(r), value(g), value(b))));
        let grey = (0..24u8).map(|i| (232 + i, far(Self(8 + 10 * i, 8 + 10 * i, 8 + 10 * i)))).min_by_key(|g| g.1);
        grey.filter(|g| g.1 < cube.1).unwrap_or(cube).0
    }
}

/// A run of text's colours.
#[derive(Clone, Copy, Debug)]
struct Style {
    text: Rgb,
    fill: Rgb,
    bold: bool,
}

/// On the bar itself.
fn on_bar(text: Rgb) -> Style {
    Style { text, fill: BAR, bold: false }
}

fn bold(style: Style) -> Style {
    Style { bold: true, ..style }
}

/// How a button looks: its icon, its word, and its key.
#[derive(Clone, Copy, Debug)]
struct Look {
    icon: Style,
    word: Style,
    key: Style,
}

impl Look {
    /// At rest, when the mouse is on the buttons, or when it is over this one, and maybe held down there.
    fn of(tip: &Tip<'_>, pointer: Option<&Pointer>) -> Self {
        let look = |fill: Rgb, icon: Rgb, word: Rgb, key: Rgb, meant: bool| Self {
            icon: Style { text: icon, fill, bold: true },
            word: Style { text: word, fill, bold: meant },
            key: Style { text: key, fill, bold: false },
        };
        match pointer {
            Some(p) if p.at.as_deref() == Some(tip.action) => {
                let (fill, text) = if tip.away() { (RED, WHITE) } else { (TEAL, INK) };
                let fill = if p.held { fill.to(BAR, 30) } else { fill };
                look(fill, text, text, text.to(fill, 25), true)
            }
            Some(_) => look(LIVE, tip.colour, WHITE, LIGHT, false),
            None => look(REST, tip.colour, LIGHT, SOFT, false),
        }
    }
}

/// What a key does, as its button says it.
#[derive(Clone, Debug)]
struct Tip<'a> {
    key: String,
    word: &'a str,
    action: &'a str,
    icon: Option<&'a str>,
    colour: Rgb,
}

impl Tip<'_> {
    /// It sends someone away.
    fn away(&self) -> bool {
        self.action == "kick-others"
    }

    /// Whose action it is: an embedding program's have its part's name before a dot, and the client's own have none.
    fn part(&self) -> &str {
        self.action.split_once('.').map_or("", |(part, _)| part)
    }

    fn width(&self, shape: Shape) -> usize {
        let icon = self.icon.filter(|_| shape.icons).map_or(0, |i| wide(i) + 1);
        let key = if shape.keys { wide(&self.key) + 1 } else { 0 };
        ENDS + icon + wide(self.word) + key
    }
}

/// What there is room for beside the buttons' words, the brand and the start of the name.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::struct_excessive_bools)] // one for each piece the bar can do without
struct Shape {
    date: bool,
    /// The hint's words.
    words: bool,
    /// The keys on the buttons.
    keys: bool,
    icons: bool,
    time: bool,
}

/// The shapes from the fullest on: a terminal has the first there is room for.
const SHAPES: [Shape; 8] = {
    const fn shape(date: bool, words: bool, keys: bool) -> Shape {
        Shape { date, words, keys, icons: true, time: true }
    }
    [
        shape(true, true, true),
        shape(false, true, true),
        shape(false, false, true),
        shape(true, true, false),
        shape(false, true, false),
        shape(false, false, false),
        Shape { icons: false, ..shape(false, false, false) },
        Shape { icons: false, time: false, ..shape(false, false, false) },
    ]
};

/// A button's two ends.
const ENDS: usize = 2;
/// What is between the left and the right at the least, and between buttons that have nothing to do with each other. Those that
/// do have their ends between them.
const APART: usize = 2;
const PART: usize = 1;
/// A name is cut to no less than this while there is anything else to leave out.
const NAME: usize = 10;
/// What follows the hint, to the buttons; and what the button in its place says, the longest there is room for: then no button
/// moves when the mouse comes to them.
const TO_THEM: &str = " ▸ ";
const STOPS: [&str; 3] = ["Esc to exit", "Esc ✕", "Esc"];

fn wide(s: &str) -> usize {
    s.chars().map(|c| wcwidth(u32::from(c)) as usize).sum()
}

/// `name` in no more than `cols`, with an ellipsis for what is left out.
fn cut(name: &str, cols: usize) -> String {
    if wide(name) <= cols {
        return name.to_owned();
    }
    let mut out = String::new();
    for c in name.chars() {
        if wide(&out) + wcwidth(u32::from(c)) as usize >= cols {
            break;
        }
        out.push(c);
    }
    if cols > 0 {
        out.push('…');
    }
    out
}

fn buttons_width(tips: &[Tip<'_>], shape: Shape) -> usize {
    let parts = tips.windows(2).filter(|pair| pair[0].part() != pair[1].part()).count();
    tips.iter().map(|t| t.width(shape)).sum::<usize>() + parts * PART
}

/// The columns the hint takes, or the button in its place.
fn hint_width(hint: Option<&Tip<'_>>, shape: Shape) -> usize {
    hint.map_or(0, |h| {
        let words = if shape.words { 1 + wide(h.word) } else { 0 };
        (wide(&h.key) + words + wide(TO_THEM)).max(ENDS + wide(STOPS[2]) + 1)
    })
}

/// The bar for a terminal `cols` wide, as [`super::bar_line`] is, and where each button is, the one that gives the mouse back
/// too while they have it: that one's action is `buttons`, as the hint's is. `icons` are a character for each action that has
/// one. Narrower terminals lose the date, the hint's words, the keys on the buttons, some of a long name, the icons and the
/// time, and then buttons from the last, how to leave going after the rest. `pointer`: the buttons have the mouse, and it is
/// there.
pub fn button_line(
    info: &BarInfo<'_>,
    icons: &[(String, String)],
    pointer: Option<&Pointer>,
    cols: usize,
) -> (String, Vec<BarButton>) {
    let mut line = Line { out: String::new(), at: 0, truecolor: info.truecolor };
    let room = cols.saturating_sub(1); // the last is left for the fill, so that no wrap is pending
    if room < 8 {
        return (line.done(), Vec::new());
    }
    let mut colours = ICONS.iter().cycle();
    let (hint, mut tips): (Vec<Tip<'_>>, Vec<Tip<'_>>) = tips_of(info)
        .into_iter()
        .map(|(key, word, action)| {
            let icon = icons.iter().find(|(a, i)| a == action && wide(i) == 1).map(|(_, i)| i.as_str());
            Tip { key, word, action, icon, colour: ROSE }
        })
        .partition(|t| t.action == "buttons");
    for tip in tips.iter_mut().filter(|t| !t.away()) {
        tip.colour = colours.next().copied().unwrap_or(MINT);
    }
    let mut hint = hint.into_iter().next();

    let w = wall(info.now, info.zone);
    let time = format!("{:02}:{:02}", w.hour, w.minute);
    let weekday: String = w.weekday.chars().take(3).collect();
    let date = format!("{weekday} {} {} ", w.day, month_short(info.now, info.zone));
    let clock = |shape: Shape| match (shape.time, shape.date) {
        (true, true) => format!("{date}{time}"),
        (true, false) => time.clone(),
        _ => String::new(),
    };
    let brand = format!(" {} ", info.brand);
    // what all but the name takes
    let taken = |tips: &[Tip<'_>], hint: Option<&Tip<'_>>, shape: Shape| {
        let clock = if shape.time { 3 + wide(&clock(shape)) } else { 0 };
        let right = buttons_width(tips, shape) + hint_width(hint, shape);
        ENDS + wide(&brand) + 1 + clock + if right > 0 { APART + right } else { 0 }
    };
    let name = wide(info.name);
    let shape = loop {
        let fits = |shape: &&Shape, name: usize| taken(&tips, hint.as_ref(), **shape) + name <= room;
        // the name in full, and else some of it before there is no icon
        let full = SHAPES.iter().take_while(|s| s.icons).find(|s| fits(s, name));
        if let Some(shape) = full.or_else(|| SHAPES[5..].iter().find(|s| fits(s, name.min(NAME)))) {
            break *shape;
        }
        if tips.is_empty() && hint.take().is_none() {
            break SHAPES[7];
        }
        if !tips.is_empty() {
            tips.remove(tips.iter().rposition(|t| t.action != "detach").unwrap_or(0));
        }
    };

    line.put(on_bar(TEAL), "▐");
    line.put(Style { text: INK, fill: TEAL, bold: true }, &brand);
    line.put(on_bar(TEAL), "▌");
    line.put(
        bold(on_bar(WHITE)),
        &format!(" {}", cut(info.name, room.saturating_sub(taken(&tips, hint.as_ref(), shape)))),
    );
    if shape.time {
        line.put(on_bar(DOT), " · ");
        let clock = clock(shape);
        // the key of the button the mouse is over, unless each has its own on it
        let over = pointer.and_then(|p| p.at.as_deref()).filter(|_| !shape.keys);
        let key = tips.iter().find(|t| Some(t.action) == over).map(|t| &t.key).filter(|k| wide(k) <= wide(&clock));
        match key {
            Some(key) => line.put(bold(on_bar(MINT)), key),
            None => line.put(on_bar(LIGHT), &clock),
        }
    }

    let mut buttons: Vec<BarButton> = Vec::new();
    let starts = room.saturating_sub(buttons_width(&tips, shape));
    if let Some(hint) = &hint {
        line.hint(hint, shape, pointer, starts, &mut buttons);
    }
    line.space_to(starts);
    let mut before: Option<&Tip<'_>> = None;
    for tip in &tips {
        if before.is_some_and(|b| b.part() != tip.part()) {
            line.space_to(line.at + PART);
        }
        before = Some(tip);
        let look = Look::of(tip, pointer);
        line.button(tip.action, look.word.fill, &mut buttons, |line| {
            if let Some(icon) = tip.icon.filter(|_| shape.icons) {
                line.put(look.icon, &format!("{icon} "));
            }
            line.put(look.word, tip.word);
            if shape.keys {
                line.put(look.key, &format!(" {}", tip.key));
            }
        });
    }
    (line.done(), buttons)
}

/// The bar as it is written, and the columns so far.
#[derive(Debug)]
struct Line {
    out: String,
    at: usize,
    truecolor: bool,
}

impl Line {
    fn style(&mut self, style: Style) {
        self.out.push_str(if style.bold { "\x1b[0;1" } else { "\x1b[0" });
        for (plane, c) in [(38, style.text), (48, style.fill)] {
            let _ = if self.truecolor {
                write!(self.out, ";{plane};2;{};{};{}", c.0, c.1, c.2)
            } else {
                write!(self.out, ";{plane};5;{}", c.nearest())
            };
        }
        self.out.push('m');
    }

    fn put(&mut self, style: Style, text: &str) {
        if !text.is_empty() {
            self.style(style);
            self.out.push_str(text);
            self.at += wide(text);
        }
    }

    /// The bar and nothing on it, up to a column.
    fn space_to(&mut self, at: usize) {
        self.put(on_bar(SOFT), &" ".repeat(at.saturating_sub(self.at)));
    }

    /// A button: its ends, `inside` between them, and where it is.
    fn button(&mut self, action: &str, fill: Rgb, buttons: &mut Vec<BarButton>, inside: impl FnOnce(&mut Self)) {
        let column = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let from = column(self.at + 1);
        self.put(on_bar(fill), "▐");
        inside(self);
        self.put(on_bar(fill), "▌");
        buttons.push(BarButton { action: action.to_owned(), from, to: column(self.at) });
    }

    /// The hint, up to where the buttons start, or while they have the mouse the button that gives it back.
    fn hint(
        &mut self,
        hint: &Tip<'_>,
        shape: Shape,
        pointer: Option<&Pointer>,
        starts: usize,
        buttons: &mut Vec<BarButton>,
    ) {
        if let Some(p) = pointer {
            let width = hint_width(Some(hint), shape);
            let says = STOPS.iter().find(|s| ENDS + wide(s) < width).copied().unwrap_or_default();
            let (fill, text) = match p.at.as_deref() == Some(hint.action) {
                true if p.held => (TEAL.to(BAR, 30), INK),
                true => (TEAL, INK),
                false => (STOP, MINT),
            };
            self.space_to(starts.saturating_sub(ENDS + wide(says) + 1));
            self.button(hint.action, fill, buttons, |line| line.put(Style { text, fill, bold: true }, says));
        } else {
            let words = if shape.words { format!(" {}", hint.word) } else { String::new() };
            self.space_to(starts.saturating_sub(wide(&hint.key) + wide(&words) + wide(TO_THEM)));
            self.put(bold(on_bar(MINT)), &hint.key);
            self.put(on_bar(SOFT), &words);
            self.put(on_bar(DOT), TO_THEM);
        }
    }

    /// The rest of the row in the bar's colour.
    fn done(mut self) -> String {
        self.style(on_bar(SOFT));
        self.out.push_str("\x1b[K\x1b[0m");
        self.out
    }
}
