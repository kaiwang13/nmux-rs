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
