//! `test/unit/time.test.js`, and the times of `test/unit/history-read.test.js`.

use nmux_time::{DAY_MS, Zone, day_of, iso, parse_iso, parse_when, stamp, zone, zone_in, zone_label};

/// Milliseconds since 1970 of a time in UTC, month from 0, as `Date.UTC` takes it.
fn utc(y: i64, mo0: i64, d: i64, h: i64, mi: i64) -> i64 {
    let days = |y: i64, m: i64, d: i64| {
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
        era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
    };
    days(y, mo0 + 1, d) * DAY_MS + h * 3_600_000 + mi * 60_000
}

fn named(name: &str) -> Zone {
    Zone::named(name).unwrap()
}

#[test]
fn a_time_zone_written_as_the_c_library_takes_it_is_one_intl_takes_too_or_this_processs() {
    let pick = |asked: Option<&str>| zone_in(asked, None, || Some("Etc/UTC".to_owned()));
    assert_eq!(pick(Some(":America/New_York")).name(), "America/New_York");
    assert_eq!(pick(Some("/usr/share/zoneinfo/Europe/Paris")).name(), "Europe/Paris");
    let own = pick(None);
    for odd in [":/etc/localtime", "UTC0", "EST5EDT,M3.2.0,M11.1.0", "Not/AZone"] {
        assert_eq!(pick(Some(odd)).name(), own.name(), "{odd}");
        stamp(0, &pick(Some(odd)));
    }
    stamp(0, &zone(None));
}

#[test]
fn an_empty_tz_is_utc_and_not_a_zone_nothing_can_show_times_in() {
    let z = zone_in(None, Some(""), || Some("Asia/Tokyo".to_owned()));
    assert_eq!(z.name(), "UTC");
    assert_eq!(stamp(0, &z), "1970-01-01 00:00:00");
}

#[test]
fn a_day_whose_midnight_a_change_of_clocks_skips_begins_at_its_first_moment() {
    // Clocks went from 00:00 to 01:00 on 24 April 2026.
    let tz = named("Africa/Cairo");
    let at = |text: &str, now: i64| stamp(parse_when(text, now, &tz).unwrap(), &tz);
    assert_eq!(at("today", utc(2026, 3, 24, 12, 0)), "2026-04-24 01:00:00");
    assert_eq!(at("yesterday", utc(2026, 3, 25, 12, 0)), "2026-04-24 01:00:00");
    assert_eq!(at("2026-04-24", utc(2026, 3, 25, 12, 0)), "2026-04-24 01:00:00");
    assert_eq!(day_of(parse_when("today", utc(2026, 3, 24, 12, 0), &tz).unwrap(), &tz).words, "Friday 24 April 2026");
}

#[test]
fn a_date_or_time_that_does_not_exist_is_not_taken_for_one_that_does() {
    let now = utc(2026, 10, 2, 12, 0);
    let u = named("UTC");
    for bad in ["2026-02-30", "2026-13-01", "2026-11-01 24:00", "25:99", "12:60"] {
        assert_eq!(parse_when(bad, now, &u), None, "{bad}");
    }
    assert_eq!(stamp(parse_when("2028-02-29 23:59:59", now, &u).unwrap(), &u), "2028-02-29 23:59:59");
}

#[test]
fn times_are_read_as_a_person_writes_them_on_the_clock_of_a_time_zone() {
    let la = named("America/Los_Angeles");
    let u = named("UTC");
    // 12:30 in Los Angeles, PST.
    let now = utc(2026, 10, 2, 20, 30);
    let at = |text: &str| parse_when(text, now, &la).unwrap();
    assert_eq!(stamp(at("2026-11-01 14:00"), &la), "2026-11-01 14:00:00");
    assert_eq!(stamp(at("09:15"), &la), "2026-11-02 09:15:00");
    assert_eq!(stamp(at("today"), &la), "2026-11-02 00:00:00");
    assert_eq!(stamp(at("yesterday"), &la), "2026-11-01 00:00:00");
    assert_eq!(at("2h"), now - 7_200_000);
    assert_eq!(at("90m ago"), now - 5_400_000);
    assert_eq!(parse_when("soon", now, &la), None);
    assert_eq!(stamp(at("2026-11-01 01:30"), &u), "2026-11-01 08:30:00", "before the clocks went back");
    assert_eq!(day_of(now, &la).words, "Monday 2 November 2026");
}

#[test]
fn a_clock_is_labelled_as_intl_labels_it() {
    let winter = utc(2026, 0, 15, 12, 0);
    let summer = utc(2026, 6, 15, 12, 0);
    for (name, labels) in [
        ("America/Los_Angeles", ["PST", "PDT"]),
        ("Europe/Paris", ["GMT+1", "GMT+2"]),
        ("Europe/London", ["GMT", "GMT+1"]),
        ("Asia/Kathmandu", ["GMT+5:45", "GMT+5:45"]),
        ("UTC", ["UTC", "UTC"]),
        ("WET", ["GMT+0", "GMT+1"]),
        ("+05:30", ["GMT+5:30", "GMT+5:30"]),
    ] {
        let z = named(name);
        assert_eq!([zone_label(winter, &z), zone_label(summer, &z)], labels.map(str::to_owned), "{name}");
    }
}

#[test]
fn a_time_in_json_is_written_as_javascript_writes_it() {
    assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(iso(utc(2026, 10, 1, 22, 3) + 22_007), "2026-11-01T22:03:22.007Z");
    assert_eq!(iso(-1), "1969-12-31T23:59:59.999Z");
    assert_eq!(parse_iso("2026-11-01T22:03:22.007Z"), Some(utc(2026, 10, 1, 22, 3) + 22_007));
    assert_eq!(parse_iso("not a time"), None);
}
