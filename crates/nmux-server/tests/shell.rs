//! `test/unit/shell-tracker.test.js`: the shell tracker on a screen that is only rows and a cursor.

use std::collections::HashMap;

use nmux_io::Time;
use nmux_server::output::{At, Pin, Screen};
use nmux_server::session::shell::{NotReady, ShellEvent, ShellTracker};
use nmux_vt::marks::{Mark, MarkKind};
use serde_json::{Value, json};

thread_local! {
    /// What the tracker asked `text_at_cursor` about: the method takes `&self`, so the fake keeps it here.
    static ASKED: std::cell::RefCell<Vec<Option<String>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Rows and a cursor, and nothing else an emulator does.
#[derive(Default)]
struct Fake {
    cursor: (u64, usize),
    pins: HashMap<usize, Option<u64>>,
    next: usize,
    right: String,
    typed_after: bool,
    on_alt: bool,
}

impl Screen for Fake {
    fn pin(&mut self, row: u64) -> Pin {
        self.next += 1;
        self.pins.insert(self.next, Some(row));
        Pin::numbered(self.next)
    }
    fn unpin(&mut self, pin: Pin) {
        self.pins.retain(|k, _| Pin::numbered(*k) != pin);
    }
    fn pin_row(&self, pin: Pin) -> Option<u64> {
        self.pins.iter().find(|(k, _)| Pin::numbered(**k) == pin).and_then(|(_, r)| *r)
    }
    fn set_pin(&mut self, pin: Pin, row: Option<u64>) {
        if let Some((_, r)) = self.pins.iter_mut().find(|(k, _)| Pin::numbered(**k) == pin) {
            *r = row;
        }
    }
    fn cursor_row(&self) -> u64 {
        self.cursor.0
    }
    fn line_before_cursor(&self) -> String {
        "x".repeat(self.cursor.1)
    }
    fn right_of_cursor(&self) -> String {
        self.right.clone()
    }
    fn text_at_cursor(&self, drawn: Option<&str>) -> bool {
        ASKED.with(|a| a.borrow_mut().push(drawn.map(str::to_owned)));
        self.typed_after
    }
    fn on_alternate(&self) -> bool {
        self.on_alt
    }
    fn trimmed(&self) -> u64 {
        50
    }
    fn screen_top(&self, _screen_rows: usize) -> u64 {
        0
    }
    fn line_up_to(&self, at: At) -> u64 {
        at.col as u64
    }
    fn line_end(&self, row: u64) -> u64 {
        row + 1
    }
    fn text(&self, from: u64, to: u64, _ansi: bool, last_chars: Option<u64>) -> (Vec<String>, bool) {
        let last = last_chars.map_or(String::new(), |c| format!(" to {c}"));
        (vec![format!("rows {from}-{to}{last}")], true)
    }
}

struct T {
    shell: ShellTracker,
    screen: Fake,
    events: Vec<Value>,
    cancelled: u32,
    wall: i64,
    now: Time,
}

fn tracker() -> T {
    T {
        shell: ShellTracker::new(),
        screen: Fake::default(),
        events: Vec::new(),
        cancelled: 0,
        wall: 1000,
        now: Time::from_ms(1),
    }
}

fn mk(kind: MarkKind) -> Mark {
    Mark { kind, exit: None, command: None, cwd: None, typed: false, vi: false }
}

fn command(kind: MarkKind, cmd: &str) -> Mark {
    Mark { command: Some(cmd.to_owned()), ..mk(kind) }
}

fn exit(code: u64) -> Mark {
    Mark { exit: Some(code), ..mk(MarkKind::D) }
}

impl T {
    fn collect(&mut self) {
        for e in std::mem::take(&mut self.shell.events) {
            self.events.push(match e {
                ShellEvent::Prompt => json!("prompt"),
                ShellEvent::Command(v) => v,
            });
        }
        if std::mem::take(&mut self.shell.cancel_line) {
            self.cancelled += 1;
        }
    }

    fn mark_at(&mut self, mark: &Mark, row: u64, col: usize, live: bool) {
        self.screen.cursor = (row, col);
        self.shell.now = (self.wall, self.now);
        self.shell.mark(&mut self.screen, mark, At { row, col }, live);
        self.collect();
    }

    fn mark(&mut self, mark: &Mark, row: u64, col: usize) {
        self.mark_at(mark, row, col, true);
    }

    fn tick(&mut self, ms: u64) {
        self.now = self.now.after(ms);
        self.shell.on_time(self.now);
        self.collect();
    }

    fn phases(&self) -> Vec<String> {
        self.events
            .iter()
            .map(|e| e.get("phase").and_then(Value::as_str).or_else(|| e.as_str()).unwrap_or("").to_owned())
            .collect()
    }

    fn ends(&self) -> Vec<&Value> {
        self.events.iter().filter(|e| e["phase"] == "end").collect()
    }

    fn not_ready(&self) -> Option<NotReady> {
        self.shell.not_ready(&self.screen)
    }

    fn expect(&mut self, id: u64, text: &str) {
        self.shell.expect(&self.screen, id, text);
    }

    fn output_of_last(&self) -> (String, bool) {
        let rec = self.shell.last_finished().expect("a finished command").clone();
        self.shell.output(&self.screen, &rec, false, None)
    }

    fn state(&self) -> String {
        self.shell.status()["state"].as_str().unwrap_or("").to_owned()
    }
}

#[test]
fn a_command_goes_from_its_start_to_its_end() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::A), 0, 0);
    t.mark(&mk(MarkKind::B), 1, 2);
    assert_eq!(t.state(), "prompt");
    t.mark(&command(MarkKind::C, "make"), 2, 0);
    assert_eq!(t.state(), "running");
    t.wall += 500;
    t.mark(&Mark { cwd: Some("/x".into()), ..exit(2) }, 9, 0);
    assert_eq!(t.state(), "unknown");
    let status = t.shell.status();
    assert_eq!(status["cwd"], "/x");
    let last = &status["last"];
    assert_eq!(
        (last["command"].clone(), last["exit"].clone(), last["durationMs"].clone()),
        (json!("make"), json!(2), json!(500))
    );
    assert_eq!(t.phases(), ["prompt", "start", "end"]);
}

#[test]
fn output_stops_at_the_column_the_command_stopped_at() {
    let mut t = tracker();
    t.mark(&command(MarkKind::C, "printf x"), 2, 0);
    t.mark(&exit(0), 3, 7);
    assert_eq!(t.output_of_last().0, "rows 2-4 to 7\n");
    t.mark(&command(MarkKind::C, "echo"), 4, 0);
    t.mark(&exit(0), 5, 0);
    assert_eq!(t.output_of_last().0, "rows 4-5\n");
}

#[test]
fn an_empty_line_ran_nothing() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 0, 0);
    t.mark(&exit(0), 0, 0);
    t.mark(&mk(MarkKind::B), 0, 0);
    assert_eq!(t.shell.records.len(), 0);
    assert_eq!(t.phases(), ["prompt", "prompt"]);
}

#[test]
fn several_commands_in_one_line_entered_are_one_record() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 0, 0);
    t.expect(7, "a\nb");
    t.mark(&command(MarkKind::C, "a"), 1, 0);
    t.mark(&command(MarkKind::C, "b"), 2, 0);
    t.mark(&exit(1), 3, 0);
    assert_eq!(t.shell.records.len(), 1);
    let r = &t.shell.records[0];
    assert_eq!((r.run, r.command.as_deref(), r.exit), (Some(7), Some("a\nb"), Some(1)));
}

#[test]
fn a_line_that_never_ran_still_ends_the_run_that_typed_it() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 0, 0);
    t.events.clear();
    t.expect(3, "echo )");
    t.mark(&exit(2), 4, 0);
    t.mark(&mk(MarkKind::B), 4, 2);
    let got: Vec<(Value, Value, Value)> = t
        .events
        .iter()
        .filter(|e| e.is_object())
        .map(|e| (e["phase"].clone(), e["run"].clone(), e["exit"].clone()))
        .collect();
    assert_eq!(got, [(json!("start"), json!(3), Value::Null), (json!("end"), json!(3), json!(2))]);
}

#[test]
fn a_prompt_drawn_again_is_not_a_refusal_unless_nothing_follows() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(1, "echo fine");
    t.mark(&mk(MarkKind::B), 1, 2);
    t.tick(100);
    t.mark(&command(MarkKind::C, "echo fine"), 2, 0);
    t.tick(1000);
    assert_eq!(t.cancelled, 0);
    t.mark(&exit(0), 3, 0);
    t.mark(&mk(MarkKind::B), 3, 2);
    t.events.clear();
    t.expect(2, "x=1 y)");
    t.mark(&mk(MarkKind::B), 3, 2);
    t.tick(1000);
    assert_eq!(t.cancelled, 1);
    assert_eq!(t.events, [json!({ "phase": "refused", "run": 2, "error": "SYNTAX" })]);
    assert_eq!(t.not_ready(), None, "nothing is waited for any more");
}

#[test]
fn a_person_who_got_in_first_does_not_have_their_command_reported_as_the_run() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(1, "echo mine");
    t.mark(&command(MarkKind::C, "(exit 42)"), 2, 0);
    t.mark(&exit(42), 3, 0);
    t.mark(&mk(MarkKind::B), 3, 2);
    t.mark(&command(MarkKind::C, "echo mine"), 4, 0);
    t.mark(&exit(0), 5, 0);
    t.mark(&mk(MarkKind::B), 5, 2);
    t.tick(1000);
    let ends: Vec<_> = t.ends().iter().map(|e| (e["command"].clone(), e["exit"].clone(), e["run"].clone())).collect();
    assert_eq!(ends, [(json!("(exit 42)"), json!(42), Value::Null), (json!("echo mine"), json!(0), json!(1))]);
}

#[test]
fn a_shell_can_run_what_it_was_given_under_another_name_and_that_is_said() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(1, "echo !!");
    t.mark(&command(MarkKind::C, "echo expanded"), 2, 0);
    t.mark(&exit(3), 3, 0);
    t.mark(&mk(MarkKind::B), 3, 2);
    t.tick(1000);
    let end = t.ends().last().copied().cloned().unwrap();
    assert_eq!(
        (end["run"].clone(), end["exit"].clone(), end["command"].clone(), end["unsure"].clone()),
        (json!(1), json!(3), json!("echo expanded"), json!(true))
    );
    assert_eq!(t.cancelled, 0, "nothing of ours is at that prompt to clear");
}

#[test]
fn a_run_given_up_on_before_it_started_does_not_stay_in_the_way() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(4, "echo \"open");
    t.shell.abandon(4);
    t.collect();
    assert_eq!(t.cancelled, 1);
    t.screen.cursor = (1, 2);
    assert_eq!(t.not_ready(), None);
    t.shell.abandon(4);
    t.collect();
    assert_eq!(t.cancelled, 1, "once");
}

#[test]
fn a_run_that_has_started_is_not_cleared_by_whoever_asked_for_it_leaving() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(4, "sleep 100");
    t.mark(&command(MarkKind::C, "sleep 100"), 2, 0);
    t.shell.abandon(4);
    t.collect();
    assert_eq!(t.cancelled, 0);
}

#[test]
fn wiping_the_screen_starts_a_commands_output_again() {
    let mut t = tracker();
    t.mark(&command(MarkKind::C, "clear; echo hi"), 30, 0);
    t.shell.spooled(&t.screen, 0, 40, 0);
    t.shell.erased(&mut t.screen, 10);
    t.mark(&exit(0), 12, 0);
    assert_eq!(t.output_of_last().0, "rows 10-12\n");
    assert_eq!(t.shell.records[0].spool_start, None);
}

#[test]
fn a_line_already_in_the_editor_when_the_prompt_was_drawn_counts_as_typed() {
    let mut t = tracker();
    t.mark(&Mark { typed: true, ..mk(MarkKind::B) }, 1, 2);
    assert_eq!(t.not_ready(), Some(NotReady::Typed));
    t.mark(&exit(0), 2, 0);
    t.mark(&mk(MarkKind::B), 3, 2);
    assert_eq!(t.not_ready(), None);
}

#[test]
fn a_shell_whose_hooks_have_gone_says_so_and_is_no_longer_busy() {
    let mut t = tracker();
    t.mark(&command(MarkKind::C, "source ~/.bashrc"), 2, 0);
    t.mark(&mk(MarkKind::N), 3, 0);
    assert!(t.shell.current().is_none());
    assert_eq!(t.not_ready(), Some(NotReady::NoIntegration));
    t.mark(&exit(0), 4, 0);
    assert!(!t.shell.absent, "they are back");
}

#[test]
fn when_the_shell_cannot_tell_what_it_ran_the_run_is_taken_on_trust() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(1, " sleep 1");
    t.mark(&mk(MarkKind::C), 2, 0);
    let r = &t.shell.records[0];
    assert_eq!((r.run, r.command.as_deref()), (Some(1), Some(" sleep 1")));
}

#[test]
fn a_line_with_nothing_to_run_ends_the_run_with_nothing_wrong() {
    let mut t = tracker();
    t.mark(&command(MarkKind::C, "false"), 1, 0);
    t.mark(&exit(1), 2, 0);
    t.mark(&mk(MarkKind::B), 2, 2);
    t.expect(2, "# a comment");
    t.mark(&exit(1), 3, 0);
    t.mark(&mk(MarkKind::B), 3, 2);
    assert_eq!(t.ends().last().unwrap()["exit"], 0);
}

#[test]
fn a_run_is_not_over_until_the_prompt_is_back() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(1, "echo one\nfalse");
    t.mark(&command(MarkKind::C, "echo one"), 2, 0);
    t.mark(&exit(0), 3, 0);
    assert_eq!(t.ends(), Vec::<&Value>::new());
    t.mark(&command(MarkKind::C, "false"), 3, 0);
    assert_eq!(t.state(), "running");
    t.mark(&exit(1), 4, 0);
    t.mark(&mk(MarkKind::B), 4, 2);
    let ends: Vec<_> = t.ends().iter().map(|e| (e["run"].clone(), e["exit"].clone(), e["seq"].clone())).collect();
    assert_eq!(ends.len(), 1);
    assert_eq!((ends[0].0.clone(), ends[0].1.clone()), (json!(1), json!(1)));
    let rec = t.shell.find(ends[0].2.as_u64().unwrap()).unwrap().clone();
    assert_eq!(t.shell.output(&t.screen, &rec, false, None).0, "rows 2-4\n");
    assert_eq!(t.shell.records.len(), 1);
}

#[test]
fn a_run_whose_prompt_never_comes_back_still_ends() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(1, "echo one");
    t.mark(&command(MarkKind::C, "echo one"), 2, 0);
    t.mark(&exit(0), 3, 0);
    t.tick(5000);
    assert_eq!(t.ends().len(), 1);
}

#[test]
fn when_the_start_of_a_command_has_left_the_ring_how_it_ended_is_still_known() {
    let mut t = tracker();
    t.shell.joined_midway();
    t.mark_at(&exit(7), 60, 0, false);
    let rec = t.shell.last_finished().unwrap().clone();
    assert_eq!((rec.command.clone(), rec.exit, t.screen.pin_row(rec.start)), (None, Some(7), Some(50)));
    assert!(!t.shell.output(&t.screen, &rec, false, None).1);
}

#[test]
fn reading_back_from_a_prompt_an_empty_line_is_still_nothing() {
    let mut t = tracker();
    t.shell.joined_midway();
    t.mark_at(&mk(MarkKind::B), 1, 2, false);
    t.mark_at(&exit(0), 2, 0, false);
    assert_eq!(t.shell.records.len(), 0);
}

#[test]
fn a_restart_answers_anyone_waiting_for_the_old_shell() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(5, "sleep 100");
    t.mark(&command(MarkKind::C, "sleep 100"), 2, 0);
    t.shell.reset(&mut t.screen);
    t.collect();
    assert_eq!(t.events.last(), Some(&json!({ "phase": "refused", "run": 5, "error": "RESTARTED" })));
}

#[test]
fn a_shell_that_says_it_cannot_do_this_is_told_apart_from_one_that_is_busy() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::N), 0, 0);
    assert_eq!(t.not_ready(), Some(NotReady::NoIntegration));
    t.shell.reset(&mut t.screen);
    assert_eq!(t.not_ready(), Some(NotReady::NotAtPrompt), "that was the old shell");
}

#[test]
fn a_prompt_drawn_again_somewhere_else_is_still_a_prompt() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.screen.cursor = (9, 2);
    assert_eq!(t.not_ready(), None);
}

#[test]
fn a_line_redrawn_with_its_prompt_is_not_taken_for_part_of_it() {
    let mut t = tracker();
    ASKED.with(|a| a.borrow_mut().clear());
    "[right]".clone_into(&mut t.screen.right);
    t.mark(&mk(MarkKind::B), 1, 2);
    t.not_ready();
    "half typed".clone_into(&mut t.screen.right);
    t.mark(&mk(MarkKind::B), 1, 2);
    t.not_ready();
    let asked = ASKED.with(|a| a.borrow().clone());
    assert_eq!(
        asked,
        [Some("[right]".to_owned()), Some(String::new())],
        "only the first drawing of a prompt can say what is its own"
    );
}

#[test]
fn a_line_the_shell_gave_back_to_be_looked_at_did_not_run() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(1, "echo !!");
    t.mark(&exit(0), 1, 0);
    t.mark(&Mark { typed: true, ..mk(MarkKind::B) }, 2, 2);
    t.tick(1000);
    let rest: Vec<&Value> = t.events.iter().filter(|e| e.is_object() && e["phase"] != "start").collect();
    assert_eq!(rest, [&json!({ "phase": "refused", "run": 1, "error": "SYNTAX" })]);
    assert_eq!(t.cancelled, 1);
}

#[test]
fn a_run_in_a_shell_that_has_lost_its_hooks_ends_with_its_outcome_unknown() {
    let mut t = tracker();
    t.mark(&mk(MarkKind::B), 1, 2);
    t.expect(1, "touch ran-it");
    t.mark(&mk(MarkKind::N), 2, 0);
    t.mark(&mk(MarkKind::B), 3, 2);
    t.tick(1000);
    let end = t.ends().last().copied().cloned().unwrap();
    assert_eq!((end["run"].clone(), end["exit"].clone()), (json!(1), Value::Null));
    assert_eq!(t.cancelled, 0);
}

#[test]
fn a_prompt_is_only_free_with_nothing_typed_at_it_and_nothing_on_its_way() {
    let mut t = tracker();
    assert_eq!(t.not_ready(), Some(NotReady::NotAtPrompt));
    t.mark(&mk(MarkKind::B), 1, 2);
    assert_eq!(t.not_ready(), None);
    t.screen.cursor = (1, 5);
    assert_eq!(t.not_ready(), Some(NotReady::Typed));
    t.screen.cursor = (1, 2);
    t.screen.typed_after = true;
    assert_eq!(t.not_ready(), Some(NotReady::Typed), "typed, then Ctrl+A");
    t.screen.typed_after = false;
    t.screen.on_alt = true;
    assert_eq!(t.not_ready(), Some(NotReady::NotAtPrompt));
    t.screen.on_alt = false;
    t.expect(1, "x");
    assert_eq!(t.not_ready(), Some(NotReady::Busy));
}

#[test]
fn marks_read_back_from_the_ring_have_no_clock_and_tell_nobody() {
    let mut t = tracker();
    t.mark_at(&mk(MarkKind::B), 1, 2, false);
    t.mark_at(&command(MarkKind::C, "old"), 2, 0, false);
    t.mark_at(&exit(0), 3, 0, false);
    let last = t.shell.status()["last"].clone();
    assert_eq!(
        (last["startedAt"].clone(), last["finishedAt"].clone(), last["durationMs"].clone()),
        (Value::Null, Value::Null, Value::Null)
    );
    assert_eq!(t.events, Vec::<Value>::new());
}

#[test]
fn old_records_let_go_of_their_rows() {
    let mut t = tracker();
    for i in 0..500 {
        t.mark(&command(MarkKind::C, &format!("c{i}")), i, 0);
        t.mark(&exit(0), i, 0);
    }
    assert!(t.shell.records.len() <= 128);
    assert_eq!(t.screen.pins.len(), t.shell.records.len() * 2);
    t.shell.reset(&mut t.screen);
    assert!(t.screen.pins.is_empty());
}

#[test]
fn where_a_command_landed_in_the_history_is_noted_as_it_goes_there() {
    let mut t = tracker();
    t.mark(&command(MarkKind::C, "a"), 10, 0);
    t.mark(&exit(0), 20, 0);
    t.shell.spooled(&t.screen, 0, 15, 100);
    assert_eq!((t.shell.records[0].spool_start, t.shell.records[0].spool_end), (Some(110), None));
    t.shell.spooled(&t.screen, 15, 30, 115);
    assert_eq!((t.shell.records[0].spool_start, t.shell.records[0].spool_end), (Some(110), Some(120)));
}
