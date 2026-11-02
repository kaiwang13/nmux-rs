//! `test/unit/machine.test.js`.

use nmux_server::session::machine::{Effect, Event, Exit, LastExit, Lifecycle, State, reduce};

const AT: &str = "2026-11-01T00:00:00.000Z";

fn in_state(lifecycle: &str) -> State {
    State { lifecycle: Lifecycle::named(lifecycle), ..State::new(false) }
}

fn exit() -> Exit {
    Exit { code: Some(0), at: AT.into(), ..Exit::default() }
}

fn cause(s: &State) -> &str {
    &s.last_exit.as_ref().unwrap().cause
}

#[test]
fn lifecycle_moves() {
    let phase = |to: &str, from: Option<&[&str]>| Event::Phase {
        to: to.into(),
        from: from.map(|f| f.iter().map(|s| (*s).to_owned()).collect()),
    };
    let cases: Vec<(&str, &str, Event, &str)> = vec![
        ("replay catches up", "RECOVERING", Event::Replayed, "STARTING"),
        ("replay means nothing once running", "RUNNING", Event::Replayed, "RUNNING"),
        ("a phase with no condition", "STARTING", phase("RUNNING", None), "RUNNING"),
        ("a phase from an allowed state", "RUNNING", phase("SUSPENDED", Some(&["RUNNING"])), "SUSPENDED"),
        ("a phase from any other state does nothing", "EXITED", phase("SUSPENDED", Some(&["RUNNING"])), "EXITED"),
        ("a respawn starts over", "EXITED", Event::Respawning, "STARTING"),
        ("a failed respawn stays down", "EXITED", Event::RespawnFailed, "EXITED"),
        ("stopping", "RUNNING", Event::Stopping, "STOPPING"),
        ("stuck", "STOPPING", Event::StopStuck, "STOP_STUCK"),
        ("stopped", "STOPPING", Event::Stopped, "STOPPED"),
    ];
    for (what, from, event, to) in cases {
        let (state, effects) = reduce(in_state(from), event);
        assert_eq!(state.lifecycle.as_str(), to, "{what}");
        assert_eq!(effects, [], "{what}");
    }
}

#[test]
fn only_blocked_carries_a_code_and_leaving_it_clears_the_code() {
    let (blocked, _) = reduce(in_state("STARTING"), Event::Blocked("X".into()));
    assert_eq!((blocked.lifecycle.as_str(), blocked.blocked_code.as_deref()), ("BLOCKED", Some("X")));
    let (next, _) = reduce(blocked, Event::Phase { to: "RUNNING".into(), from: None });
    assert_eq!(next.blocked_code, None);
}

#[test]
fn a_holder_that_outlives_its_child_blocks_the_session_and_counts_as_an_exit() {
    let (s, _) = reduce(in_state("RUNNING"), Event::Orphaned);
    assert_eq!((s.lifecycle.as_str(), s.blocked_code.as_deref(), s.exited), ("BLOCKED", Some("ORPHAN_ALIVE"), true));
}

#[test]
fn adopting_a_holder_clears_the_exit() {
    assert!(!reduce(State { exited: true, ..State::new(false) }, Event::Adopted).0.exited);
}

#[test]
fn an_exit_after_a_stop_was_asked_for_ends_the_session() {
    let s = State { lifecycle: Lifecycle::named("STOPPING"), stop_requested: true, ..State::new(false) };
    let (state, effects) = reduce(s, Event::Exit(exit()));
    assert_eq!(cause(&state), "stopped");
    assert_eq!(effects, [Effect::Release, Effect::Stopped]);
}

#[test]
fn a_corroborated_host_shutdown_ends_the_session() {
    let (state, effects) = reduce(in_state("RUNNING"), Event::Exit(Exit { shutting_down: true, ..exit() }));
    assert_eq!(cause(&state), "host-shutdown");
    assert_eq!(effects, [Effect::Release, Effect::Stopped]);
}

#[test]
fn a_stop_outranks_a_claim() {
    let s = State { stop_requested: true, ..State::new(false) };
    let (state, _) = reduce(s, Event::Exit(Exit { claimed_by: Some("c1".into()), ..exit() }));
    assert_eq!(cause(&state), "stopped");
    assert_eq!(state.attributed, 0);
}

#[test]
fn a_claimed_exit_detaches_that_client_and_restarts_for_everyone_else() {
    let (state, effects) = reduce(in_state("RUNNING"), Event::Exit(Exit { claimed_by: Some("c1".into()), ..exit() }));
    assert_eq!((state.lifecycle.as_str(), state.attributed, cause(&state)), ("EXITED", 1, "client-exit"));
    assert_eq!(effects, [Effect::ClientExit("c1".into()), Effect::Release, Effect::RespawnLater]);
}

#[test]
fn an_exit_ends_the_session_as_logging_out_ends_a_connection() {
    let (state, effects) = reduce(in_state("RUNNING"), Event::Exit(Exit { code: Some(3), ..exit() }));
    assert_eq!(state.last_exit, Some(LastExit { code: Some(3), signal: None, at: AT.into(), cause: "exited".into() }));
    assert_eq!(effects, [Effect::Release, Effect::Stopped]);
    let (term, _) =
        reduce(in_state("RUNNING"), Event::Exit(Exit { code: None, signal: Some("SIGTERM".into()), ..exit() }));
    assert_eq!(cause(&term), "terminated");
}

#[test]
fn a_restart_that_was_asked_for_starts_a_new_child_and_clients_stay() {
    let (asked, _) = reduce(in_state("RUNNING"), Event::RestartRequested);
    let (state, effects) = reduce(asked, Event::Exit(Exit { code: Some(129), ..exit() }));
    assert_eq!((state.lifecycle.as_str(), state.restart_requested, cause(&state)), ("EXITED", false, "restart"));
    assert_eq!(effects, [Effect::Release, Effect::RespawnLater]);
}

#[test]
fn a_stop_outranks_a_restart() {
    let s = State { stop_requested: true, restart_requested: true, ..State::new(false) };
    assert_eq!(cause(&reduce(s, Event::Exit(exit())).0), "stopped");
}

#[test]
fn a_session_that_outlives_its_child_stops_at_exited_and_says_how() {
    let stays = Exit { stays: true, ..exit() };
    let (plain, effects) = reduce(in_state("RUNNING"), Event::Exit(Exit { code: Some(3), ..stays.clone() }));
    assert_eq!((plain.lifecycle.as_str(), cause(&plain)), ("EXITED", "unexpected"));
    assert_eq!(effects, [Effect::Release, Effect::ExitNotice("3".into())]);
    let (term, effects) =
        reduce(in_state("RUNNING"), Event::Exit(Exit { code: None, signal: Some("SIGTERM".into()), ..stays.clone() }));
    assert_eq!(cause(&term), "terminated");
    assert_eq!(effects[1], Effect::ExitNotice("SIGTERM".into()));
    let (_, effects) = reduce(in_state("RUNNING"), Event::Exit(Exit { code: None, ..stays }));
    assert_eq!(effects[1], Effect::ExitNotice("unknown".into()));
}
