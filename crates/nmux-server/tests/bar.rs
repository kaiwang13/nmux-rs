//! nmux's bar is the same bytes as Node's draws, for every case `data/bar.js` wrote: sessions, moments, zones, keys and
//! widths.

use nmux_server::output::{BarInfo, bar_line};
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
