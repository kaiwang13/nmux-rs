//! nmux's bar is the same bytes as Node's draws, for every case `data/bar.js` wrote: sessions, moments, zones, keys and
//! widths.

use nmux_server::output::{BarInfo, ButtonInfo, Motion, Pointer, bar_line, button_line};
use nmux_wire::BarButton;
use serde_json::Value;

#[test]
fn the_bar_is_what_node_draws() {
    let mut wrong = Vec::new();
    for line in include_str!("data/bar.golden").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let info = &case["info"];
        let zone = nmux_time::zone(info["timeZone"].as_str());
        let pairs = |v: &Value| -> Vec<(String, String)> {
            v.as_object()
                .map_or_else(Vec::new, |o| o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned())).collect())
        };
        let bindings = pairs(&info["keys"]["bindings"]);
        let direct = pairs(&info["keys"]["direct"]);
        let tips = [("detach", "detach"), ("help", "help")].map(|(a, w)| (a.to_owned(), w.to_owned()));
        let bar = BarInfo {
            brand: info["brand"].as_str().unwrap_or("nmux"),
            name: info["name"].as_str().unwrap(),
            running: info["running"].as_str(),
            clients: usize::try_from(info["clients"].as_u64().unwrap()).unwrap(),
            now: info["now"].as_i64().unwrap(),
            zone: &zone,
            leader: info["keys"]["leader"].as_str(),
            bindings: &bindings,
            direct: &direct,
            tips: &tips,
            truecolor: info["truecolor"].as_bool().unwrap(),
        };
        let cols = usize::try_from(case["cols"].as_u64().unwrap()).unwrap();
        let got = bar_line(&bar, cols);
        if got != case["line"].as_str().unwrap() {
            wrong.push(format!("{} at {cols}: {got:?}\n  where Node draws {:?}", info["name"], case["line"]));
        }
    }
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn the_bar_names_the_tips_it_is_given_and_leaves_them_out_from_the_last_but_how_to_leave() {
    let pairs = |p: &[(&str, &str)]| -> Vec<(String, String)> {
        p.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
    };
    let direct = pairs(&[("C-\\", "detach"), ("M-g", "tr.draft"), ("M-r", "tr.read")]);
    let tips = pairs(&[("tr.draft", "translate"), ("detach", "detach"), ("tr.read", "read"), ("tr.none", "unbound")]);
    let zone = nmux_time::zone(Some("UTC"));
    let info = BarInfo {
        brand: "ccs",
        name: "api",
        running: None,
        clients: 1,
        now: 1_762_300_000_000,
        zone: &zone,
        leader: None,
        bindings: &[],
        direct: &direct,
        tips: &tips,
        truecolor: false,
    };
    let text = |cols: usize| {
        let line = bar_line(&info, cols);
        let mut plain = String::new();
        let mut esc = false;
        for c in line.chars() {
            match (esc, c) {
                (false, '\x1b') => esc = true,
                (true, 'm' | 'K') => esc = false,
                (false, c) => plain.push(c),
                _ => {}
            }
        }
        plain
    };
    let wide = text(120);
    assert!(wide.contains("Alt+G translate  ^\\ detach  Alt+R read"), "{wide:?}");
    assert!(!wide.contains("unbound"), "a tip with no key is left out");
    let some = (40..120).map(text).find(|t| t.contains("Alt+G translate  ^\\ detach") && !t.contains("Alt+R")).unwrap();
    assert!(some.contains("Alt+G"), "{some:?}");
    let least = (30..120).map(text).find(|t| t.contains("^\\ detach") && !t.contains("Alt+G")).unwrap();
    assert!(!least.contains("Alt+R"), "{least:?}");
}

#[test]
fn the_bar_says_how_to_send_the_other_terminals_away_only_while_there_are_some() {
    let pairs = |p: &[(&str, &str)]| -> Vec<(String, String)> {
        p.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
    };
    let direct = pairs(&[("C-z", "detach"), ("M-k", "kick-others")]);
    let tips = pairs(&[("detach", "detach"), ("kick-others", "kick others")]);
    let zone = nmux_time::zone(Some("UTC"));
    let with = |clients: usize| {
        let info = BarInfo {
            brand: "ccs",
            name: "api",
            running: None,
            clients,
            now: 1_762_300_000_000,
            zone: &zone,
            leader: None,
            bindings: &[],
            direct: &direct,
            tips: &tips,
            truecolor: false,
        };
        bar_line(&info, 120)
    };
    assert!(with(1).contains("^Z") && !with(1).contains("kick others"), "{:?}", with(1));
    assert!(with(2).contains("Alt+K") && with(2).contains("kick others"), "{:?}", with(2));
}

type Pairs = Vec<(String, String)>;

/// A bar of buttons with ccs's keys, and `with` what else it has: its text, with the round ends of a Nerd Font as brackets, the
/// bytes that draw it, and where the buttons are.
fn drawn(
    name: &str,
    truecolor: bool,
    clients: usize,
    with: &ButtonInfo<'_>,
    cols: usize,
) -> (String, String, Vec<BarButton>) {
    let pairs = |p: &[(&str, &str)]| -> Pairs { p.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect() };
    let direct = pairs(&[
        ("C-z", "detach"),
        ("M-m", "buttons"),
        ("M-k", "kick-others"),
        ("M-g", "tr.draft"),
        ("M-r", "tr.read"),
    ]);
    let tips = pairs(&[
        ("buttons", "Click"),
        ("detach", "Detach"),
        ("kick-others", "Kick others"),
        ("tr.draft", "English"),
        ("tr.read", "读"),
        ("tr.none", "unbound"),
    ]);
    let icons = pairs(&[("detach", "⇤"), ("kick-others", "✕"), ("tr.draft", "⇄"), ("tr.read", "too long")]);
    let zone = nmux_time::zone(Some("UTC"));
    let info = BarInfo {
        brand: "ccs",
        name,
        running: None,
        clients,
        now: 1_762_300_000_000,
        zone: &zone,
        leader: None,
        bindings: &[],
        direct: &direct,
        tips: &tips,
        truecolor,
    };
    let (line, at) = button_line(&info, &ButtonInfo { icons: &icons, ..*with }, cols);
    let mut term = nmux_term::Terminal::new(cols.max(1), 2, 10);
    term.write(line.as_bytes());
    let text = term.normal().line_text(0, true, 0, None).unwrap_or_default();
    assert_eq!(term.normal().line_text(1, true, 0, None).unwrap_or_default(), "", "it is one row at {cols}");
    (text.trim_end().replace('\u{e0b6}', "(").replace('\u{e0b4}', ")"), line, at)
}

fn buttons_of(
    name: &str,
    truecolor: bool,
    clients: usize,
    pointer: Option<&Pointer>,
    cols: usize,
) -> (String, String, Vec<BarButton>) {
    drawn(name, truecolor, clients, &ButtonInfo { pointer, nerd_icons: Some(&[]), ..ButtonInfo::default() }, cols)
}

fn buttons(clients: usize, pointer: Option<&Pointer>, cols: usize) -> (String, String, Vec<BarButton>) {
    buttons_of("api", true, clients, pointer, cols)
}

fn at(action: &str, held: bool) -> Pointer {
    Pointer { at: Some(action.to_owned()), held }
}

#[test]
fn a_bar_of_buttons_has_the_name_and_the_time_at_the_left_and_leaves_out_what_there_is_no_room_for() {
    let texts = |clients: usize, cols: usize| buttons(clients, None, cols).0;
    let of = |cols: usize, left: &str, right: &str| {
        let gap = cols - 1 - columns(left) - columns(right);
        assert_eq!(texts(2, cols), format!("{left}{}{right}", " ".repeat(gap)).trim_end(), "{cols}");
    };
    // what is the client's own is one control, and what is an add-on's another
    let keyed = "(⇤ Detach ^Z▕ ✕ Kick others Alt+K) (⇄ English Alt+G▕ 读 Alt+R)";
    let plain = "(Alt+M) (⇤ Detach▕ ✕ Kick others) (⇄ English▕ 读)";
    of(130, "(ccs) api · Tue 4 Nov 23:46", &format!("Click (Alt+M) {keyed}"));
    of(96, "(ccs) api · 23:46", &format!("Click (Alt+M) {keyed}"));
    of(95, "(ccs) api · Tue 4 Nov 23:46", &format!("Click {plain}"));
    of(75, "(ccs) api · 23:46", &format!("Click {plain}"));
    of(69, "(ccs) api · 23:46", plain);
    of(63, "(ccs) api · 23:46", "(Alt+M) (Detach▕ Kick others) (English▕ 读)");
    of(55, "(ccs) api", "(Alt+M) (Detach▕ Kick others) (English▕ 读)");
    of(51, "(ccs) api", "(Alt+M) (Detach▕ Kick others) (English)");
    of(38, "(ccs) api · 23:46", "(Alt+M) (⇤ Detach)");
    of(28, "(ccs) api", "(Alt+M) (Detach)");
    of(20, "(ccs) api", "(Alt+M) ");
    of(18, "(ccs) api · 23:46", "");
    of(10, "(ccs) api", "");
    assert_eq!(texts(2, 9), "(ccs) a…");
    assert!(!texts(1, 130).contains("Kick"), "nobody else is there");
    for cols in 0..9 {
        assert_eq!(texts(2, cols), "", "{cols}");
    }
}

fn columns(s: &str) -> usize {
    s.chars().map(|c| nmux_term::wcwidth(u32::from(c)) as usize).sum()
}

#[test]
fn a_long_name_is_cut_before_any_icon_goes_and_keeps_what_room_there_is() {
    let text = |cols: usize| buttons_of("quarterly-report-2026", true, 2, None, cols).0;
    for (cols, name, detach) in [
        (87, "quarterly-report-2026", "(⇤ Detach▕"),
        (86, "quarterly-report-20…", "(⇤ Detach▕"),
        (76, "quarterly…", "(⇤ Detach▕"),
        (75, "quarterly-repo…", "(Detach▕"),
    ] {
        let start = format!("(ccs) {name} · 23:46  (Alt+M) {detach}");
        assert!(text(cols).starts_with(&start), "{cols}: {:?}", text(cols));
    }
}

/// The characters of a row by column, from 1, a wide one twice.
fn cells(text: &str, cols: usize) -> Vec<char> {
    let mut cells: Vec<char> = vec![' '];
    for c in text.chars() {
        cells.extend(std::iter::repeat_n(c, nmux_term::wcwidth(u32::from(c)) as usize));
    }
    cells.resize(cells.len().max(cols + 1), ' '); // what was trimmed
    cells
}

#[test]
fn no_button_moves_when_the_mouse_comes_to_them_and_each_is_where_it_says() {
    for cols in 1..150 {
        let (_, _, rest) = buttons(2, None, cols);
        for pointer in [Pointer::default(), at("detach", false), at("kick-others", true), at("gone", true)] {
            let (text, _, mut live) = buttons(2, Some(&pointer), cols);
            let cells = cells(&text, cols);
            for b in &live {
                let word = match b.action.as_str() {
                    "buttons" => "Esc",
                    "detach" => "Detach",
                    "kick-others" => "Kick others",
                    "tr.draft" => "English",
                    _ => "读读",
                };
                let shown: String = cells[b.from as usize..=b.to as usize].iter().collect();
                let end = |c: Option<char>| c.is_some_and(|c| "()▕ ".contains(c));
                assert!(end(shown.chars().next()) && end(shown.chars().last()), "{cols}: {b:?} is {shown:?}");
                assert!(
                    shown.contains(word) && shown.matches(['(', ')', '▕']).count() <= 2,
                    "{cols}: {b:?} is {shown:?}"
                );
                assert!((b.to as usize) < cols, "the last column is left empty");
            }
            if text.contains("Esc") {
                assert_eq!(live.remove(0).action, "buttons", "how to stop is there to be clicked too");
            }
            assert_eq!(live, rest, "{cols}");
        }
    }
}

/// The colour behind each column of a bar, from the first.
fn behind(line: &str, cols: usize) -> Vec<u32> {
    let mut term = nmux_term::Terminal::new(cols, 2, 10);
    term.write(line.as_bytes());
    let mut row = nmux_term::LineBuf::new();
    assert!(term.normal().read_line(0, &mut row));
    (0..cols).map(|x| row.cell(x).attr.bg).collect()
}

#[test]
fn the_button_under_the_mouse_and_the_one_held_down_say_so_and_its_key_is_where_the_time_was() {
    let text = |cols: usize, p: &Pointer| buttons(2, Some(p), cols).0;
    assert!(buttons(2, None, 80).0.contains(" Click (Alt+M) (⇤ Detach▕"));
    assert!(text(80, &Pointer::default()).contains("  (Esc ✕) (⇤ Detach▕"), "{:?}", text(80, &Pointer::default()));
    assert!(!text(80, &Pointer::default()).contains("Click"));
    assert!(text(75, &at("detach", false)).contains("api · ^Z    "));
    assert!(text(75, &at("kick-others", false)).contains("api · Alt+K "));
    assert!(text(75, &at("buttons", false)).contains("api · 23:46 "));
    assert!(text(130, &at("kick-others", false)).contains("23:46 "), "each key is on its button");
    // it is a pill of its own on the control, with no line at either side
    assert!(text(75, &at("detach", false)).contains("(⇤ Detach) ✕ Kick others) (⇄ English▕ 读)"));
    assert!(text(75, &at("kick-others", false)).contains("(⇤ Detach (✕ Kick others) (⇄ English▕ 读)"));
    for truecolor in [true, false] {
        let line = |p: Option<&Pointer>| buttons_of("api", truecolor, 2, p, 130).1;
        let mut seen = vec![line(None), line(Some(&Pointer::default()))];
        for action in ["buttons", "detach", "kick-others", "tr.read"] {
            seen.extend([line(Some(&at(action, false))), line(Some(&at(action, true)))]);
        }
        for (i, a) in seen.iter().enumerate() {
            assert!(!seen[i + 1..].contains(a), "{a:?}");
        }
    }
}

#[test]
fn what_a_button_does_is_said_at_the_left_where_there_is_room_to_say_it_of_every_one() {
    let notes: Pairs = [("detach", "Leave it running"), ("kick-others", "Detach the others"), ("tr.draft", "Draft")]
        .map(|(a, n)| (a.to_owned(), n.to_owned()))
        .into();
    let text = |cols: usize, action: Option<&str>| {
        let pointer = Pointer { at: action.map(str::to_owned), held: false };
        let with =
            ButtonInfo { notes: &notes, pointer: Some(&pointer), nerd_icons: Some(&[]), ..ButtonInfo::default() };
        drawn("api", true, 2, &with, cols).0
    };
    assert!(text(130, Some("detach")).starts_with("(ccs) ^Z  Leave it running   "), "{:?}", text(130, Some("detach")));
    assert!(text(130, Some("kick-others")).starts_with("(ccs) Alt+K  Detach the others   "));
    for other in [None, Some("buttons"), Some("tr.read")] {
        assert!(text(130, other).starts_with("(ccs) api · Tue 4 Nov 23:46   "), "{other:?} has none");
    }
    // `Alt+K  Detach the others` fits up to two columns before the button that stops it, or only the keys are said
    let first = (71..130).find(|&cols| text(cols, Some("tr.draft")).contains("Alt+G  Draft")).unwrap();
    for cols in [first, first - 1] {
        let (long, short) = (text(cols, Some("kick-others")), text(cols, Some("detach")));
        assert_eq!(long.starts_with("(ccs) Alt+K  Detach the others  (Esc"), cols == first, "{long:?}");
        assert_eq!(short.contains("Leave"), cols == first, "{short:?}");
        assert!(cols == first || short.contains("api · ^Z "), "{short:?}");
    }
}

#[test]
fn a_nerd_font_has_round_ends_and_its_own_icons_and_nothing_moves_for_them() {
    let own: Pairs = vec![("detach".to_owned(), "\u{f0343}".to_owned()), ("gone".to_owned(), "x".to_owned())];
    for pointer in [None, Some(at("detach", false)), Some(at("kick-others", false)), Some(at("tr.read", true))] {
        for cols in [40, 75, 130] {
            let of = |nerd_icons: Option<&'static [(String, String)]>| {
                let with = ButtonInfo { nerd_icons, pointer: pointer.as_ref(), ..ButtonInfo::default() };
                drawn("api", true, 2, &with, cols)
            };
            let ((square, _, places), (round, _, same)) = (of(None), of(Some(&[])));
            assert_eq!(
                square,
                round.replace(['(', ')'], " ").trim_end(),
                "what is not round is only the colour behind it"
            );
            let with = ButtonInfo { nerd_icons: Some(&own), pointer: pointer.as_ref(), ..ButtonInfo::default() };
            let (icons, _, too) = drawn("api", true, 2, &with, cols);
            assert_eq!(icons, round.replace('⇤', "\u{f0343}"), "an action it has none for has the other");
            assert_eq!((&places, &places), (&same, &too));
        }
    }
}

#[test]
fn what_has_been_done_is_said_at_the_left_unless_the_mouse_is_over_a_button_or_there_is_no_room() {
    let text = |cols: usize, pointer: Option<&Pointer>| {
        let with = ButtonInfo { done: Some("Detached 1"), pointer, nerd_icons: Some(&[]), ..ButtonInfo::default() };
        drawn("api", true, 1, &with, cols).0
    };
    assert!(text(130, None).starts_with("(ccs) ✓ Detached 1   "), "{:?}", text(130, None));
    assert!(text(130, Some(&Pointer::default())).starts_with("(ccs) ✓ Detached 1   "));
    assert!(text(130, Some(&at("detach", false))).starts_with("(ccs) api · "));
    for cols in 20..130 {
        let line = text(cols, None);
        assert!(line.contains("✓ Detached 1  ") || line.starts_with("(ccs) api"), "{cols}: {line:?}");
        assert!(!line.contains("Click") || line.contains(" Click ("), "{cols}: {line:?}");
    }
}

#[test]
fn what_there_is_to_do_is_said_at_the_length_there_is_room_for() {
    let todo = ["New version: detach and attach again".to_owned(), "Attach again".to_owned()];
    let text = |cols: usize, done: Option<&str>| {
        drawn("api", true, 1, &ButtonInfo { todo: &todo, done, nerd_icons: Some(&[]), ..ButtonInfo::default() }, cols).0
    };
    assert!(text(130, None).starts_with("(ccs) ↻ New version: detach and attach again  "), "{:?}", text(130, None));
    assert!(text(130, Some("Detached 1")).starts_with("(ccs) ✓ Detached 1  "), "what has just been done goes first");
    let kinds: Vec<_> = (30..130).map(|cols| text(cols, None)).collect();
    assert!(kinds.iter().any(|t| t.starts_with("(ccs) ↻ Attach again  ")));
    assert!(kinds.iter().any(|t| t.starts_with("(ccs) api")), "there is no room for either in some");
}

#[test]
fn a_button_s_colour_follows_the_mouse_to_it_and_leaves_the_one_it_came_from() {
    let of = |to: Option<&str>, motion: Option<Motion>, truecolor: bool| {
        let pointer = Pointer { at: to.map(str::to_owned), held: false };
        let with = ButtonInfo {
            pointer: Some(&pointer),
            motion: motion.as_ref(),
            nerd_icons: Some(&[]),
            ..ButtonInfo::default()
        };
        drawn("api", truecolor, 2, &with, 130)
    };
    let from = |from: Option<&str>| Motion::Moving { from: from.map(str::to_owned), step: 0 };
    let (_, rest, places) = of(None, None, true);
    let col = |action: &str| places.iter().find(|b| b.action == action).unwrap().from as usize;
    let green = |line: &str, action: &str| behind(line, 130)[col(action)] >> 8 & 0xff;
    let (draft, detach) = (green(&rest, "tr.draft"), green(&rest, "detach"));
    let mut motion = Some(from(Some("detach")));
    let (mut come, mut left) = (draft, 256);
    let mut pictures = 0;
    while let Some(now) = motion {
        let (_, line, at) = of(Some("tr.draft"), Some(now.clone()), true);
        assert_eq!(at, places);
        assert!(green(&line, "tr.draft") > come && green(&line, "detach") < left, "picture {pictures}");
        (come, left) = (green(&line, "tr.draft"), green(&line, "detach"));
        motion = now.next();
        pictures += 1;
    }
    let (_, stays, _) = of(Some("tr.draft"), None, true);
    assert!(pictures == 2 && come < green(&stays, "tr.draft") && left > detach);
    assert_eq!(green(&stays, "detach"), detach);
    // to and from nowhere, and with 256 colours at once
    assert!(green(&of(None, Some(from(Some("detach"))), true).1, "detach") > detach);
    assert_ne!(of(Some("detach"), Some(from(None)), true).1, of(Some("detach"), None, true).1);
    assert_eq!(of(Some("detach"), Some(from(None)), false).1, of(Some("detach"), None, false).1);
}

#[test]
fn the_tag_glows_into_the_bar_and_a_light_goes_over_the_buttons_when_they_get_the_mouse() {
    let of = |truecolor: bool, waking: Option<u8>| {
        let nowhere = Pointer::default();
        drawn(
            "api",
            truecolor,
            2,
            &ButtonInfo {
                pointer: Some(&nowhere),
                motion: waking.map(Motion::Waking).as_ref(),
                ..ButtonInfo::default()
            },
            130,
        )
    };
    let (text, rest, places) = of(true, None);
    let bar = behind(&rest, 130);
    let green = |x: usize| bar[x] >> 8 & 0xff;
    let chip = places[0].from as usize - 1;
    assert!((5..chip - 1).all(|x| green(x) >= green(x + 1)), "it only fades");
    assert!(green(5) > green(20) && green(20) > green(43) && bar[43] == bar[129], "and then it is the bar's own");

    // each picture has the light further on than the one before, and what it says and where the buttons are is the same
    let inside: Vec<usize> = places[1..].iter().flat_map(|b| b.from as usize..b.to as usize - 1).collect();
    let green = |c: u32| c >> 8 & 0xff;
    let mut before = 0;
    let mut motion = Some(Motion::Waking(0));
    while let Some(now @ Motion::Waking(n)) = motion {
        motion = now.next();
        let (says, line, at) = of(true, Some(n));
        assert_eq!((&says, &at), (&text, &places));
        let now = behind(&line, 130);
        let front = inside.iter().copied().max_by_key(|&x| green(now[x])).unwrap();
        assert!(front > before && green(now[front]) > green(bar[front]) + 30, "{n}: {front} after {before}");
        assert!(
            inside.iter().all(|&x| x <= front + 5 || green(now[x]) < green(bar[x])),
            "those well after it are yet to light up"
        );
        before = front;
    }
    assert!(before > places[4].from as usize, "over all of them");
    assert_eq!(of(false, Some(1)).1, of(false, None).1, "256 colours have none for it");
}

#[test]
fn what_is_written_on_the_bar_stands_out_from_what_it_is_on() {
    let light = |c: &[u32]| (c[0] * 299 + c[1] * 587 + c[2] * 114) / 1000;
    let over = ["buttons", "detach", "kick-others", "tr.draft", "tr.read"];
    let mut pointers = vec![None, Some(Pointer::default())];
    pointers.extend(over.iter().flat_map(|a| [Some(at(a, false)), Some(at(a, true))]));
    for pointer in pointers {
        let (_, line, _) = buttons(2, pointer.as_ref(), 130);
        let mut words = 0;
        for run in line.split("\x1b[0").skip(1) {
            let (sgr, text) = run.split_once('m').unwrap();
            if !text.contains(|c: char| c.is_alphanumeric()) {
                continue;
            }
            let c: Vec<u32> = sgr.split(';').filter_map(|n| n.parse().ok()).skip_while(|n| *n != 38).collect();
            let between = light(&c[2..5]).abs_diff(light(&c[7..10]));
            assert!(between >= 70, "{pointer:?}: {text:?} is {between} from what it is on");
            words += 1;
        }
        assert!(words >= 12, "{line:?}");
    }
}

#[test]
fn a_terminal_with_256_colours_gets_the_nearest_of_them() {
    let (text, line, _) = buttons_of("api", false, 2, Some(&at("detach", false)), 130);
    assert_eq!(text, buttons(2, Some(&at("detach", false)), 130).0);
    assert!(!line.contains(";2;"), "{line:?}");
    assert!(line.contains(";48;5;80m⇤ Detach"), "{line:?}");
}
