//! nmux's bar is the same bytes as Node's draws, for every case `data/bar.js` wrote: sessions, moments, zones, keys and
//! widths.

use nmux_server::output::{BarInfo, Pointer, bar_line, button_line};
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

/// A bar of buttons with ccs's keys: its text, the bytes that draw it, and where the buttons are.
fn buttons_of(
    name: &str,
    truecolor: bool,
    clients: usize,
    pointer: Option<&Pointer>,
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
        ("buttons", "to click"),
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
    let (line, at) = button_line(&info, &icons, pointer, cols);
    let mut term = nmux_term::Terminal::new(cols.max(1), 2, 10);
    term.write(line.as_bytes());
    let text = term.normal().line_text(0, true, 0, None).unwrap_or_default();
    assert_eq!(term.normal().line_text(1, true, 0, None).unwrap_or_default(), "", "it is one row at {cols}");
    (text.trim_end().to_owned(), line, at)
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
    // what is the client's own is apart from what is an add-on's
    let keyed = "▐⇤ Detach ^Z▌▐✕ Kick others Alt+K▌ ▐⇄ English Alt+G▌▐读 Alt+R▌";
    of(130, "▐ ccs ▌ api · Tue 4 Nov 23:46", &format!("Alt+M to click ▸ {keyed}"));
    of(105, "▐ ccs ▌ api · 23:46", &format!("Alt+M to click ▸ {keyed}"));
    of(95, "▐ ccs ▌ api · 23:46", &format!("Alt+M ▸ {keyed}"));
    of(85, "▐ ccs ▌ api · 23:46", "Alt+M to click ▸ ▐⇤ Detach▌▐✕ Kick others▌ ▐⇄ English▌▐读▌");
    of(75, "▐ ccs ▌ api · 23:46", "Alt+M ▸ ▐⇤ Detach▌▐✕ Kick others▌ ▐⇄ English▌▐读▌");
    of(65, "▐ ccs ▌ api · 23:46", "Alt+M ▸ ▐Detach▌▐Kick others▌ ▐English▌▐读▌");
    of(60, "▐ ccs ▌ api", "Alt+M ▸ ▐Detach▌▐Kick others▌ ▐English▌▐读▌");
    of(55, "▐ ccs ▌ api", "Alt+M ▸ ▐Detach▌▐Kick others▌ ▐English▌");
    of(42, "▐ ccs ▌ api · 23:46", "Alt+M ▸ ▐⇤ Detach▌");
    of(35, "▐ ccs ▌ api", "Alt+M ▸ ▐Detach▌");
    of(24, "▐ ccs ▌ api", "Alt+M ▸ ");
    of(21, "▐ ccs ▌ api · 23:46", "");
    of(15, "▐ ccs ▌ api", "");
    assert_eq!(texts(2, 11), "▐ ccs ▌ a…");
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
        (89, "quarterly-report-2026", "▐⇤ Detach▌"),
        (88, "quarterly-report-20…", "▐⇤ Detach▌"),
        (78, "quarterly…", "▐⇤ Detach▌"),
        (77, "quarterly-repo…", "▐Detach▌"),
    ] {
        let start = format!("▐ ccs ▌ {name} · 23:46  Alt+M ▸ {detach}");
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
                assert!(shown.starts_with('▐') && shown.ends_with('▌'), "{cols}: {b:?} is {shown:?}");
                assert!(shown.contains(word) && shown.matches('▌').count() == 1, "{cols}: {b:?} is {shown:?}");
                assert!((b.to as usize) < cols, "the last column is left empty");
            }
            if text.contains("Esc") {
                assert_eq!(live.remove(0).action, "buttons", "how to stop is there to be clicked too");
            }
            assert_eq!(live, rest, "{cols}");
        }
    }
}

#[test]
fn the_button_under_the_mouse_and_the_one_held_down_say_so_and_its_key_is_where_the_time_was() {
    let text = |cols: usize, p: &Pointer| buttons(2, Some(p), cols).0;
    assert!(text(85, &Pointer::default()).contains("  ▐Esc to exit▌ ▐⇤ Detach▌"));
    assert!(text(75, &Pointer::default()).contains("▐Esc ✕▌ ▐⇤ Detach▌"));
    assert!(text(75, &at("detach", false)).contains("api · ^Z    "));
    assert!(text(75, &at("kick-others", false)).contains("api · Alt+K "));
    assert!(text(75, &at("buttons", false)).contains("api · 23:46 "));
    assert!(text(130, &at("kick-others", false)).contains("23:46 "), "each key is on its button");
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
fn what_is_written_on_the_bar_stands_out_from_what_it_is_on() {
    let light = |c: &[u32]| (c[0] * 299 + c[1] * 587 + c[2] * 114) / 1000;
    for pointer in [None, Some(Pointer::default()), Some(at("detach", false)), Some(at("kick-others", true))] {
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
    assert!(line.contains(";48;5;37mDetach"), "{line:?}");
}
