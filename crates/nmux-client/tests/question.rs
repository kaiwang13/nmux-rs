//! Replays what Node's readline wrote and answered for questions asked as the picker asks one, given the same bytes in the
//! same chunks: `data/question.js` wrote it.

use std::time::Instant;

use nmux_client::question::{ESCAPE_TIMEOUT, Question, Step};
use serde_json::Value;

/// A question, asked again here: what was written, the answer, and whether it was given up.
fn asked(case: &Value) -> (String, Option<String>, bool) {
    let columns = u16::try_from(case["columns"].as_u64().unwrap()).unwrap();
    let mut question = Question::new(case["prompt"].as_str().unwrap());
    let mut out = String::new();
    question.ask(columns, case["dumb"].as_bool().unwrap(), &mut out);
    let mut now = Instant::now();
    for chunk in case["input"].as_array().unwrap() {
        let Some(hex) = chunk.as_str() else {
            now += ESCAPE_TIMEOUT * 2;
            question.wait(now, &mut out);
            continue;
        };
        let bytes: Vec<u8> =
            (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        match question.read(&bytes, now, columns, &mut out) {
            Step::Answered(line) => return (out, Some(line), false),
            Step::GaveUp => return (out, None, true),
            Step::Asking | Step::Stop => {}
        }
    }
    (out, None, false)
}

/// The questions in a golden file where this differs from readline, said in a line each.
fn differences(golden: &str) -> Vec<String> {
    golden
        .lines()
        .filter_map(|line| {
            let case: Value = serde_json::from_str(line).unwrap();
            let expected = (
                case["out"].as_str().unwrap().to_owned(),
                case["answer"].as_str().map(str::to_owned),
                case["gaveUp"] == true,
            );
            let got = asked(&case);
            (got != expected).then(|| {
                format!("{} at {} columns: {got:?}, where readline gives {expected:?}", case["input"], case["columns"])
            })
        })
        .collect()
}

#[test]
fn a_question_is_edited_and_drawn_as_readline_does_it() {
    let wrong = differences(include_str!("data/question.golden"));
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
}

/// A larger set, written with `QUESTION_COUNT=20000 QUESTION_SEED=7 QUESTION_OUT=/tmp/q.golden node tests/data/question.js`
/// and replayed with `QUESTION_GOLDEN=/tmp/q.golden cargo test -p nmux-client --test question -- --ignored`.
#[test]
#[ignore = "reads a golden file named by QUESTION_GOLDEN"]
fn a_larger_set_of_questions_is_edited_and_drawn_as_readline_does_it() {
    let path = std::env::var("QUESTION_GOLDEN").expect("QUESTION_GOLDEN names a golden file");
    let wrong = differences(&std::fs::read_to_string(path).unwrap());
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn ctrl_z_asks_for_a_stop_after_what_came_with_it_and_the_line_is_drawn_again_after() {
    let mut question = Question::new("> ");
    let mut out = String::new();
    question.ask(80, false, &mut out);
    out.clear();
    assert_eq!(question.read(b"a\x1ab", Instant::now(), 80, &mut out), Step::Stop);
    assert_eq!(out, "ab");
    out.clear();
    question.redraw(80, &mut out);
    assert_eq!(out, "\x1b[1G\x1b[0J> ab\x1b[5G");
    assert_eq!(question.read(b"\r", Instant::now(), 80, &mut out), Step::Answered("ab".to_owned()));
}

#[test]
fn an_answer_ends_the_question_where_it_comes_and_what_follows_is_not_read() {
    let mut question = Question::new("> ");
    let mut out = String::new();
    question.ask(0, false, &mut out);
    out.clear();
    assert_eq!(question.read(b"2\r3\x1b[D", Instant::now(), 0, &mut out), Step::Answered("2".to_owned()));
    assert_eq!(out, "2\r\n");
}
