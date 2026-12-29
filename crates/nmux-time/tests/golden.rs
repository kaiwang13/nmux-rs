//! Replays what Node's `Intl` and `src/base/time.js` made of thousands of times, zones and written times: `data/generate.js`
//! wrote them, with the Node modules themselves.
//!
//! Node carries its own copy of the time zone database and this reads the system's, and the two are seldom the same release.
//! Where a zone's offset at a time differs between them, which a newer release does when a country changes its clocks, the
//! case is about the database and not about this code: it is counted, and must stay rare, but not compared.

use nmux_time::{Zone, day_of, month_short, parse_when, stamp, wall, zone_in, zone_label};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(tag = "k")]
enum Case {
    #[serde(rename = "f")]
    Format { zone: String, ms: i64, offset: i64, stamp: String, words: String, mon: String, label: Option<String> },
    #[serde(rename = "p")]
    Parse { text: String, now: i64, zone: String, ms: Value, offsets: [Option<i64>; 3] },
    #[serde(rename = "z")]
    Zone { tz: Option<String>, localtime: String, asked: Option<String>, zone: String },
}

fn cases() -> Vec<Case> {
    include_str!("data/time.golden").lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn named(name: &str) -> Zone {
    Zone::named(name).unwrap_or_else(|| panic!("Intl takes {name}"))
}

/// The offset in seconds a clock in `zone` is at, at `ms`, from what it shows.
fn offset(ms: i64, zone: &Zone) -> i64 {
    let w = wall(ms, zone);
    let (y, m, d) = (i64::from(w.year), i64::from(w.month), i64::from(w.day));
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + i64::from(w.hour) * 3600 + i64::from(w.minute) * 60 + i64::from(w.second) - ms.div_euclid(1000)
}

#[test]
fn every_zone_shows_a_time_as_intl_does() {
    let mut failures = Vec::new();
    let mut elsewhere = Vec::new();
    let mut count = 0;
    for case in cases() {
        let Case::Format { zone, ms, offset: node_offset, stamp: s, words, mon, label } = case else { continue };
        count += 1;
        let z = named(&zone);
        if offset(ms, &z) != node_offset {
            elsewhere.push(format!("{zone} {ms}"));
            continue;
        }
        let day = day_of(ms, &z);
        let key = format!("{}-{}-{}", &s[..4], s[5..7].trim_start_matches('0'), s[8..10].trim_start_matches('0'));
        let got = (stamp(ms, &z), day.words.clone(), month_short(ms, &z).to_owned(), day.key);
        if got != (s.clone(), words.clone(), mon.clone(), key)
            || !words.starts_with(&format!("{} ", wall(ms, &z).weekday))
        {
            failures.push(format!("{zone} {ms}: {got:?}, Node said {:?}", (s, words, mon)));
        }
        if let Some(label) = label {
            let got = zone_label(ms, &z);
            if got != label {
                failures.push(format!("{zone} {ms}: labelled {got}, Node said {label}"));
            }
        }
    }
    assert!(count > 3000);
    assert!(failures.is_empty(), "{} of {count}:\n{}", failures.len(), failures.join("\n"));
    assert!(elsewhere.len() * 100 < count, "the databases differ too often to compare: {}", elsewhere.join(", "));
}

#[test]
fn times_written_as_a_person_writes_them_mean_what_they_mean_to_node() {
    let mut failures = Vec::new();
    let mut elsewhere = Vec::new();
    let mut count = 0;
    for case in cases() {
        let Case::Parse { text, now, zone, ms, offsets } = case else { continue };
        count += 1;
        #[allow(clippy::cast_possible_truncation)] // every one of these is a whole number of milliseconds
        let want = ms.as_f64().map(|v| v as i64);
        let z = named(&zone);
        if [Some(now), want, want.map(|ms| ms - 1)].map(|at| at.map(|ms| offset(ms, &z))) != offsets {
            elsewhere.push(format!("{text:?} at {now} in {zone}"));
            continue;
        }
        let got = parse_when(&text, now, &z);
        if got != want {
            failures.push(format!("{text:?} at {now} in {zone}: {got:?}, Node said {want:?}"));
        }
    }
    assert!(count > 1000);
    assert!(failures.is_empty(), "{} of {count}:\n{}", failures.len(), failures.join("\n"));
    // most of these are in a few zones, chosen for how their clocks change: one country that changes its mind is a good part of them
    assert!(
        elsewhere.len() * 20 < count,
        "{} of {count}: the databases differ too often to compare: {}",
        elsewhere.len(),
        elsewhere.join(", ")
    );
}

#[test]
fn the_zone_asked_for_or_the_processs_own_is_the_one_node_picks() {
    let mut failures = Vec::new();
    for case in cases() {
        let Case::Zone { tz, localtime, asked, zone } = case else { continue };
        let got = zone_in(asked.as_deref(), tz.as_deref(), || Some(localtime.clone()));
        if got.name() != zone {
            failures.push(format!("TZ={tz:?} asked {asked:?}: {}, Node said {zone}", got.name()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
