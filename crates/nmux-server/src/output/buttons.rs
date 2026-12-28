//! A bar of buttons: what a terminal has at its foot in place of [`super::bar_line`]'s bar where the configuration asks for it
//! (`overlay.buttons`). Node has none. At the left it says who is speaking, the session's name and the time, as the other bar
//! does and in its colours, which fade into the bar from the tag on. At the right are the buttons, one for each thing a key
//! does, joined into one control for each part they belong to, their icons' colours one ramp across them all; and before them
//! the key that has them take the mouse. While they have it, a button to stop that is in that key's place, and the one the
//! mouse is over has its own colour, and says at the left what it does and with which key.
//!
//! Nothing is drawn with a character that the colour behind it could do: a terminal that takes its characters from the font may
//! leave a hair's breadth between such a one and the next. So the ends of all these are square, but for a terminal said to have a
//! Nerd Font, whose half circles make them round, that of the button under the mouse too, and which has icons of its own.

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

/// What a bar of buttons has beside what any bar says.
#[derive(Clone, Copy, Debug, Default)]
pub struct ButtonInfo<'a> {
    /// A character for each action that has one.
    pub icons: &'a [(String, String)],
    /// What each action does, in a few words, for when the mouse is over its button.
    pub notes: &'a [(String, String)],
    /// The terminal's font is a Nerd Font, which has round ends, and these, rather than the others, for actions that have one here.
    pub nerd_icons: Option<&'a [(String, String)]>,
    /// The buttons have the mouse, and it is there.
    pub pointer: Option<&'a Pointer>,
    /// The bar is on its way to that from what it was.
    pub motion: Option<&'a Motion>,
    /// What has just been done for this terminal, said at the left where there is room for it.
    pub done: Option<&'a str>,
    /// What its user is to do, said there all the time: the first of these there is room for.
    pub todo: &'a [String],
}

/// A change of the bar that takes a few pictures. After the last the bar is as it stays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Motion {
    /// The buttons have just been given the mouse, and a light goes over them: which picture of that this is.
    Waking(u8),
    /// The mouse has gone from one button, or none, to another, or none, and their colours follow it.
    Moving { from: Option<String>, step: u8 },
}

const WAKING: u8 = 5;
/// How much of its colour the button that the mouse has come to has in each picture, in percent. The one it has left has the rest.
const MOVING: [usize; 2] = [45, 80];

impl Motion {
    /// The picture after this one, if there is one.
    pub fn next(self) -> Option<Self> {
        match self {
            Self::Waking(n) => (n + 1 < WAKING).then_some(Self::Waking(n + 1)),
            Self::Moving { from, step } => {
                (usize::from(step) + 1 < MOVING.len()).then_some(Self::Moving { from, step: step + 1 })
            }
        }
    }
}

/// How much of its own colour a button has for the mouse, in percent.
fn lit(action: &str, pointer: Option<&Pointer>, motion: Option<&Motion>) -> usize {
    let Some(pointer) = pointer else { return 0 };
    let under = pointer.at.as_deref() == Some(action);
    match motion {
        Some(Motion::Moving { from, step }) => {
            let come = MOVING.get(usize::from(*step)).copied().unwrap_or(100);
            if under {
                come
            } else if from.as_deref() == Some(action) {
                100 - come
            } else {
                0
            }
        }
        _ if under => 100,
        _ => 0,
    }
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
/// The buttons at rest, and once they have the mouse; and the line between two of them.
const REST: Rgb = Rgb(51, 63, 82);
const LIVE: Rgb = Rgb(65, 78, 97);
const LINE: Rgb = Rgb(35, 46, 65);
/// Behind the key that gives them the mouse, and the button that takes it back.
const CHIP: Rgb = Rgb(38, 66, 79);
const STOP: Rgb = Rgb(26, 105, 107);
/// Where a light passes over them.
const WAVE: Rgb = Rgb(70, 161, 154);
/// For what there is to do.
const AMBER: Rgb = Rgb(252, 211, 77);
/// For what sends someone away: its icon, and the button under the mouse.
const ROSE: Rgb = Rgb(253, 164, 175);
const RED: Rgb = Rgb(225, 29, 72);
/// The other buttons' colours are along this.
const RAMP: [Rgb; 4] = [MINT, Rgb(125, 211, 252), Rgb(165, 180, 252), Rgb(196, 181, 253)];

/// How much of the tag's teal there is in the bar right after it, in percent, and how many columns on there is none.
const GLOW: usize = 26;
const GLOW_COLS: usize = 36;

impl Rgb {
    /// This, `percent` of the way to another.
    fn to(self, other: Self, percent: usize) -> Self {
        let percent = i32::try_from(percent.min(100)).unwrap_or(100);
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

/// The colour of the `i`th of `n` buttons.
fn ramp(i: usize, n: usize) -> Rgb {
    let along = i * 100 * (RAMP.len() - 1) / n.saturating_sub(1).max(1);
    let from = (along / 100).min(RAMP.len() - 2);
    RAMP[from].to(RAMP[from + 1], along - from * 100)
}

/// What is behind the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fill {
    /// The bar itself, with what there is of the tag's glow.
    Bar,
    /// A button the mouse is not over: as it is at rest, or as it is with the mouse on the buttons, once the light is past.
    Button {
        live: bool,
    },
    Flat(Rgb),
}

/// A run of text's colours.
#[derive(Clone, Copy, Debug)]
struct Style {
    text: Rgb,
    fill: Fill,
    bold: bool,
}

/// On the bar itself.
fn on_bar(text: Rgb) -> Style {
    Style { text, fill: Fill::Bar, bold: false }
}

fn bold(style: Style) -> Style {
    Style { bold: true, ..style }
}

/// How a button looks: its icon, its word, and its key.
#[derive(Clone, Copy, Debug)]
struct Look {
    fill: Fill,
    icon: Rgb,
    word: Rgb,
    key: Rgb,
    /// The mouse is over it, or has just left it: it is apart from those it is joined to.
    apart: bool,
    bold: bool,
}

impl Look {
    /// At rest, when the mouse is on the buttons, or when it is over this one, and maybe held down there.
    fn of(tip: &Tip<'_>, pointer: Option<&Pointer>, motion: Option<&Motion>) -> Self {
        let lit = lit(tip.action, pointer, motion);
        match pointer {
            Some(p) if lit > 0 => {
                let under = tip.under(p);
                let own = if tip.away() { RED } else { tip.colour };
                let text = if under && lit > 60 && !tip.away() { INK } else { WHITE };
                let fill = LIVE.to(pressed(own, under && p.held), lit);
                Self {
                    fill: Fill::Flat(fill),
                    icon: text,
                    word: text,
                    key: text.to(fill, 25),
                    apart: true,
                    bold: under,
                }
            }
            Some(_) => Self {
                fill: Fill::Button { live: true },
                icon: tip.colour,
                word: WHITE,
                key: LIVE.to(LIGHT, 65),
                apart: false,
                bold: false,
            },
            None => Self {
                fill: Fill::Button { live: false },
                icon: tip.colour,
                word: LIGHT,
                key: REST.to(LIGHT, 55),
                apart: false,
                bold: false,
            },
        }
    }
}

/// A button's colour, darker while it is held down.
fn pressed(fill: Rgb, held: bool) -> Rgb {
    if held { fill.to(BAR, 28) } else { fill }
}

/// What a key does, as its button says it.
#[derive(Clone, Debug)]
struct Tip<'a> {
    key: String,
    word: &'a str,
    action: &'a str,
    icon: Option<&'a str>,
    note: Option<&'a str>,
    colour: Rgb,
}

impl Tip<'_> {
    /// It sends someone away.
    fn away(&self) -> bool {
        self.action == "kick-others"
    }

    fn under(&self, pointer: &Pointer) -> bool {
        pointer.at.as_deref() == Some(self.action)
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
    /// The words before the key that gives the buttons the mouse.
    words: bool,
    /// The keys on the buttons.
    keys: bool,
    icons: bool,
    time: bool,
}

/// The shapes from the fullest on: a terminal has the first there is room for. The keys are not on the buttons without room
/// for the words as well, since a bar with no room left on it is hard to read.
const SHAPES: [Shape; 7] = {
    const fn shape(date: bool, words: bool, keys: bool) -> Shape {
        Shape { date, words, keys, icons: true, time: true }
    }
    [
        shape(true, true, true),
        shape(false, true, true),
        shape(true, true, false),
        shape(false, true, false),
        shape(false, false, false),
        Shape { icons: false, ..shape(false, false, false) },
        Shape { icons: false, time: false, ..shape(false, false, false) },
    ]
};

/// A button's two ends. Where two buttons are joined, the line between them is in the first one's.
const ENDS: usize = 2;
/// What is between the left and the right at the least, and between what is not joined.
const APART: usize = 2;
const PART: usize = 1;
/// A name is cut to no less than this while there is anything else to leave out.
const NAME: usize = 10;
/// What the button that gives the mouse back says. It is no wider than the usual key in whose place it is, and that one has its
/// width at the least, so that nothing moves when the mouse comes to the buttons.
const ESC: &str = "Esc ✕";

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

/// The columns of the key that gives the buttons the mouse, or of the button in its place, with its ends.
fn chip_width(hint: &Tip<'_>) -> usize {
    ENDS + wide(&hint.key).max(wide(ESC))
}

/// The columns that and the words before it take, up to the buttons.
fn hint_width(hint: Option<&Tip<'_>>, shape: Shape) -> usize {
    hint.map_or(0, |h| chip_width(h) + PART + if shape.words { wide(h.word) + 1 } else { 0 })
}

/// The bar for a terminal `cols` wide, as [`super::bar_line`] is, and where each button is, the one that gives the mouse back
/// too while they have it: that one's action is `buttons`, as that of the key in its place is. Narrower terminals lose the date,
/// the keys on the buttons, the words before that key, some of a long name, the icons and the time, and then buttons from the
/// last, how to leave going after the rest.
pub fn button_line(info: &BarInfo<'_>, with: &ButtonInfo<'_>, cols: usize) -> (String, Vec<BarButton>) {
    let pointer = with.pointer;
    let mut line = Line {
        out: String::new(),
        at: 0,
        truecolor: info.truecolor,
        round: with.nerd_icons.is_some(),
        ..Line::default()
    };
    let room = cols.saturating_sub(1); // the last is left for the fill, so that no wrap is pending
    if room < 8 {
        return (line.done(), Vec::new());
    }
    let (mut hint, mut tips) = tips_with(info, with);

    let w = wall(info.now, info.zone);
    let time = format!("{:02}:{:02}", w.hour, w.minute);
    let weekday: String = w.weekday.chars().take(3).collect();
    let date = format!("{weekday} {} {} ", w.day, month_short(info.now, info.zone));
    let clock = |shape: Shape| match (shape.time, shape.date) {
        (true, true) => format!("{date}{time}"),
        (true, false) => time.clone(),
        _ => String::new(),
    };
    let brand = info.brand;
    // what all but the name takes
    let taken = |tips: &[Tip<'_>], hint: Option<&Tip<'_>>, shape: Shape| {
        let clock = if shape.time { 3 + wide(&clock(shape)) } else { 0 };
        let right = buttons_width(tips, shape) + hint_width(hint, shape);
        ENDS + wide(brand) + 1 + clock + if right > 0 { APART + right } else { 0 }
    };
    let name = wide(info.name);
    let shape = loop {
        let fits = |shape: &&Shape, name: usize| taken(&tips, hint.as_ref(), **shape) + name <= room;
        // the name in full, and else some of it before there is no icon
        let full = SHAPES.iter().take_while(|s| s.icons).find(|s| fits(s, name));
        if let Some(shape) = full.or_else(|| SHAPES[4..].iter().find(|s| fits(s, name.min(NAME)))) {
            break *shape;
        }
        if tips.is_empty() && hint.take().is_none() {
            break SHAPES[6];
        }
        if !tips.is_empty() {
            tips.remove(tips.iter().rposition(|t| t.action != "detach").unwrap_or(0));
        }
    };

    line.lit = ENDS + wide(brand);
    line.end(true, Fill::Flat(TEAL), Fill::Bar);
    line.put(Style { text: INK, fill: Fill::Flat(TEAL), bold: true }, brand);
    line.end(false, Fill::Flat(TEAL), Fill::Bar);
    let starts = room.saturating_sub(buttons_width(&tips, shape));
    let chip = hint.as_ref().map_or(starts, |h| starts.saturating_sub(PART + chip_width(h)));
    let motion = with.motion.filter(|_| info.truecolor);
    if let Some(Motion::Waking(n)) = motion {
        line.wave = Some(Wave { from: starts, to: room, n: usize::from(*n) });
    }

    let over = pointer.and_then(|p| tips.iter().find(|t| t.under(p)));
    if let Some((tip, note)) = over.and_then(|t| Some((t, t.note?))).filter(|_| noted(&tips) + line.at + APART <= chip)
    {
        line.put(bold(on_bar(tip.colour)), &format!(" {}", tip.key));
        line.put(on_bar(LIGHT), &format!("  {note}"));
    } else if let Some(done) = with.done.filter(|d| over.is_none() && line.at + 3 + wide(d) + APART <= chip) {
        line.put(bold(on_bar(MINT)), " ✓ ");
        line.put(on_bar(LIGHT), done);
    } else if let Some(todo) = with.todo.iter().find(|t| over.is_none() && line.at + 3 + wide(t) + APART <= chip) {
        line.put(bold(on_bar(AMBER)), " ↻ ");
        line.put(on_bar(WHITE), todo);
    } else {
        let name = cut(info.name, room.saturating_sub(taken(&tips, hint.as_ref(), shape)));
        line.put(bold(on_bar(WHITE)), &format!(" {name}"));
        if shape.time {
            line.put(on_bar(DOT), " · ");
            let clock = clock(shape);
            // the key of the button the mouse is over, unless each has its own on it
            match over.filter(|t| !shape.keys && wide(&t.key) <= wide(&clock)) {
                Some(tip) => line.put(bold(on_bar(tip.colour)), &tip.key),
                None => line.put(on_bar(LIGHT), &clock),
            }
        }
    }

    let mut buttons: Vec<BarButton> = Vec::new();
    if let Some(hint) = &hint {
        line.hint(hint, shape.words && line.at + APART + wide(hint.word) < chip, (pointer, motion), chip, &mut buttons);
    }
    line.space_to(starts);
    line.buttons(&tips, shape, (pointer, motion), &mut buttons);
    (line.done(), buttons)
}

/// The key that gives the buttons the mouse, if there is one, and what the others do, with what their buttons have.
fn tips_with<'a>(info: &BarInfo<'a>, with: &ButtonInfo<'a>) -> (Option<Tip<'a>>, Vec<Tip<'a>>) {
    let of = |table: &'a [(String, String)], action: &str| {
        table.iter().find(|(a, _)| a == action).map(|(_, text)| text.as_str())
    };
    let (hint, mut tips): (Vec<Tip<'_>>, Vec<Tip<'_>>) = tips_of(info)
        .into_iter()
        .map(|(key, word, action)| {
            let icon = with.nerd_icons.and_then(|own| of(own, action)).or_else(|| of(with.icons, action));
            let icon = icon.filter(|i| wide(i) == 1);
            let note = of(with.notes, action).filter(|n| !n.is_empty());
            Tip { key, word, action, icon, note, colour: ROSE }
        })
        .partition(|t| t.action == "buttons");
    let n = tips.iter().filter(|t| !t.away()).count();
    for (i, tip) in tips.iter_mut().filter(|t| !t.away()).enumerate() {
        tip.colour = ramp(i, n);
    }
    (hint.into_iter().next(), tips)
}

/// The columns at the left for what any of the buttons does: with no room for one of them, none is said, so that the left is
/// not now this and now that as the mouse goes along them.
fn noted(tips: &[Tip<'_>]) -> usize {
    tips.iter().map(|t| 1 + wide(&t.key) + t.note.map_or(0, |n| 2 + wide(n))).max().unwrap_or(0)
}

/// A light going over the buttons, from a column to another: its `n`th picture.
#[derive(Clone, Copy, Debug)]
struct Wave {
    from: usize,
    to: usize,
    n: usize,
}

impl Wave {
    /// What a button has behind it in this column: as it was before the light has got there, and as it stays once it is past.
    fn at(self, col: usize) -> Rgb {
        let width = self.to.saturating_sub(self.from).max(1);
        // a little further than the last column, in the last picture
        let front = self.from + width * 11 * (self.n + 1) / (10 * usize::from(WAKING));
        if col >= front {
            WAVE.to(REST, (col - front + 1) * 20) // it dawns over a few columns
        } else {
            WAVE.to(LIVE, (front - col) * 300 / width)
        }
    }
}

/// Where the mouse is, and what is still changing for it.
type Mouse<'a> = (Option<&'a Pointer>, Option<&'a Motion>);

/// The bar as it is written, and the columns so far.
#[derive(Debug, Default)]
struct Line {
    out: String,
    at: usize,
    truecolor: bool,
    round: bool,
    /// The column the tag's glow fades from: where the tag ends.
    lit: usize,
    wave: Option<Wave>,
    /// The colours of what was written last, and whether it was bold.
    pen: Option<(Rgb, Rgb, bool)>,
}

impl Line {
    /// The colour of a fill in the column to be written next.
    fn colour(&self, fill: Fill) -> Rgb {
        match fill {
            Fill::Flat(colour) => colour,
            Fill::Button { live: false } => REST,
            Fill::Button { live: true } => self.wave.map_or(LIVE, |w| w.at(self.at)),
            Fill::Bar => {
                let left = GLOW_COLS.saturating_sub(self.at.saturating_sub(self.lit));
                let glow = if self.truecolor { GLOW * left * left / (GLOW_COLS * GLOW_COLS) } else { 0 };
                BAR.to(TEAL, glow)
            }
        }
    }

    fn pen(&mut self, text: Rgb, fill: Rgb, bold: bool) {
        if self.pen.replace((text, fill, bold)) == Some((text, fill, bold)) {
            return;
        }
        self.out.push_str(if bold { "\x1b[0;1" } else { "\x1b[0" });
        for (plane, c) in [(38, text), (48, fill)] {
            let _ = if self.truecolor {
                write!(self.out, ";{plane};2;{};{};{}", c.0, c.1, c.2)
            } else {
                write!(self.out, ";{plane};5;{}", c.nearest())
            };
        }
        self.out.push('m');
    }

    fn put(&mut self, style: Style, text: &str) {
        for c in text.chars() {
            self.pen(style.text, self.colour(style.fill), style.bold);
            self.out.push(c);
            self.at += wcwidth(u32::from(c)) as usize;
        }
    }

    /// An icon and the space after it. A Nerd Font's are wider than a column and reach into that space, and a terminal cuts one
    /// off where the colour behind it changes: so a light that goes over them has the same colour in both.
    fn put_icon(&mut self, style: Style, icon: &str) {
        self.put(Style { fill: Fill::Flat(self.colour(style.fill)), ..style }, &format!("{icon} "));
    }

    /// The bar and nothing on it, up to a column.
    fn space_to(&mut self, at: usize) {
        self.put(on_bar(SOFT), &" ".repeat(at.saturating_sub(self.at)));
    }

    /// Where something begins (`first`), or ends, `on` something else.
    fn end(&mut self, first: bool, fill: Fill, on: Fill) {
        let (fill, on) = (self.colour(fill), self.colour(on));
        if self.round {
            self.pen(fill, on, false);
            self.out.push(if first { '\u{e0b6}' } else { '\u{e0b4}' });
        } else {
            self.pen(fill, fill, false);
            self.out.push(' ');
        }
        self.at += 1;
    }

    /// The buttons, those of each part joined into one.
    fn buttons(&mut self, tips: &[Tip<'_>], shape: Shape, mouse: Mouse<'_>, buttons: &mut Vec<BarButton>) {
        let (pointer, motion) = mouse;
        for (i, tip) in tips.iter().enumerate() {
            let before = i.checked_sub(1).map(|i| &tips[i]).filter(|t| t.part() == tip.part());
            let after = tips.get(i + 1).filter(|t| t.part() == tip.part());
            if i > 0 && before.is_none() {
                self.space_to(self.at + PART);
            }
            let from = self.at + 1;
            let look = Look::of(tip, pointer, motion);
            let on = |text: Rgb, bold: bool| Style { text, fill: look.fill, bold };
            let joined = Fill::Button { live: pointer.is_some() };
            if before.is_none() || look.apart {
                self.end(true, look.fill, if before.is_some() { joined } else { Fill::Bar });
            } else {
                self.put(on(look.word, false), " ");
            }
            if let Some(icon) = tip.icon.filter(|_| shape.icons) {
                self.put_icon(on(look.icon, true), icon);
            }
            self.put(on(look.word, look.bold), tip.word);
            if shape.keys {
                self.put(on(look.key, false), &format!(" {}", tip.key));
            }
            // no line beside the button the mouse is over, whose colour ends there anyway
            let next = after.is_some_and(|t| lit(t.action, pointer, motion) > 0);
            if after.is_none() || look.apart {
                self.end(false, look.fill, if after.is_some() { joined } else { Fill::Bar });
            } else {
                self.put(on(LINE, false), if next { " " } else { "▕" });
            }
            buttons.push(BarButton { action: tip.action.to_owned(), from: column(from), to: column(self.at) });
        }
    }

    /// The key that gives the buttons the mouse, from the column it starts at on, with the words before it where there is room
    /// for them; or while they have it the button that takes it back.
    fn hint(
        &mut self,
        hint: &Tip<'_>,
        words: bool,
        (pointer, motion): Mouse<'_>,
        chip: usize,
        buttons: &mut Vec<BarButton>,
    ) {
        let (says, fill, text) = match pointer {
            None => (hint.key.as_str(), CHIP, MINT),
            Some(p) => {
                let (under, lit) = (hint.under(p), lit(hint.action, pointer, motion));
                (
                    ESC,
                    STOP.to(pressed(MINT, under && p.held), lit),
                    if under && lit > 60 { INK } else { MINT.to(WHITE, lit) },
                )
            }
        };
        if words && pointer.is_none() {
            self.space_to(chip.saturating_sub(wide(hint.word) + 1));
            self.put(on_bar(SOFT), hint.word);
        }
        self.space_to(chip);
        let from = self.at + 1;
        self.end(true, Fill::Flat(fill), Fill::Bar);
        let space = chip_width(hint) - ENDS - wide(says);
        let says = format!("{}{says}{}", " ".repeat(space / 2), " ".repeat(space - space / 2));
        self.put(Style { text, fill: Fill::Flat(fill), bold: true }, &says);
        self.end(false, Fill::Flat(fill), Fill::Bar);
        if pointer.is_some() {
            buttons.push(BarButton { action: hint.action.to_owned(), from: column(from), to: column(self.at) });
        }
    }

    /// The rest of the row in the bar's colour.
    fn done(mut self) -> String {
        self.pen(SOFT, BAR, false);
        self.out.push_str("\x1b[K\x1b[0m");
        self.out
    }
}

fn column(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}
