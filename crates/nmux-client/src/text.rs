//! Everything the attach client prints, in one place: `DEFAULT_TEXT` in `src/client/text.js`.

use nmux_wire::ClientInfo;

use crate::keytable::KeySpec;

/// The command's name, as the client says it.
pub const BRAND: &str = "nmux";
/// What a shell in a session has, naming it.
pub const NEST_ENV: &str = "NMUX_ID";
/// Said when attaching from inside another multiplexer.
pub const INSIDE_MULTIPLEXER: &str =
    "nmux: warning: running inside tmux/screen — its own scrollback handling may hide history\n";

/// Why a client stopped, for the line it leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaving {
    /// The person detached.
    Detached,
    /// The server let it go and the session runs on.
    ClientExit,
    /// Someone sent it away.
    Kicked,
    /// The session ended.
    Ended,
    /// It could not reconnect.
    Lost,
    /// It stopped trying.
    GaveUp,
}

/// The refusal of a client attaching from inside a session.
pub fn refuse_nested(id: &str) -> String {
    format!(
        "nmux: refusing to attach from inside a session (NMUX_ID={id}) — that would nest one session inside another; detach first"
    )
}

/// The line a client leaves in the terminal when it goes. `hhmm` is the time, as `14:03`.
pub fn detach_line(kind: Leaving, name: &str, others: usize, hhmm: &str, reason: Option<&str>) -> String {
    let t = hhmm;
    let line = match kind {
        Leaving::Detached => {
            let others = match others {
                0 => String::new(),
                1 => " (1 other client)".to_owned(),
                n => format!(" ({n} other clients)"),
            };
            format!("── nmux · detached from {name} {t} · still running{others} · nmux a {name} ──")
        }
        Leaving::Kicked => {
            let by = reason.map(|r| format!(" by {r}")).unwrap_or_default();
            format!("── nmux · detached from {name} {t}{by} · still running · nmux a {name} ──")
        }
        Leaving::ClientExit => format!("── nmux · detached from {name} {t} · the session keeps running ──"),
        Leaving::Ended => {
            format!("── nmux · {name} ended {t}{} ──", reason.map(|r| format!(" ({r})")).unwrap_or_default())
        }
        Leaving::GaveUp => format!(
            "── nmux · disconnected from {name} {t}{} ──",
            reason.map(|r| format!(" · {r}")).unwrap_or_default()
        ),
        Leaving::Lost => format!("── nmux · lost connection to {name} {t} ──"),
    };
    format!("\x1b[2m{line}\x1b[0m\r\n")
}

/// What a terminal too small to join is told.
pub fn floor_message(code: &str, cols: u32, rows: u32, need_cols: u32, need_rows: u32) -> String {
    let what = if code == "TOO_SHORT" { format!("{need_rows}-row") } else { format!("{need_cols}-column") };
    format!(
        "nmux: this terminal is {cols}x{rows} — below the {what} floor for shared sessions\r\n     resize it (I will attach automatically)\r\n     (Ctrl+C gives up)\r\n"
    )
}

/// `C-\` as a person writes it.
fn spoken(key: &str) -> String {
    key.strip_prefix("C-").map_or_else(|| key.to_owned(), |k| format!("Ctrl+{k}"))
}

fn action_text(action: &str) -> &str {
    match action {
        "detach" => "detach",
        "clients" => "who is attached",
        "history" => "history, in a pager",
        "bar" => "the bar at the bottom, on or off",
        "help" => "this help",
        other => other,
    }
}

/// `padEnd` in characters, as JavaScript counts them for these.
fn pad_end(s: &str, width: usize) -> String {
    let len = s.encode_utf16().count();
    format!("{s}{}", " ".repeat(width.saturating_sub(len)))
}

/// The help screen.
pub fn help(name: &str, keys: &KeySpec) -> Vec<String> {
    let leader = spoken(keys.leader.as_deref().unwrap_or(""));
    let mut lines = vec![format!("nmux · {name}"), String::new()];
    for (k, a) in &keys.bindings {
        lines.push(format!("  {leader} {}{}", pad_end(&spoken(k), 8), action_text(a)));
    }
    lines.push(format!("  {leader} {}send a literal {leader}", pad_end(&leader, 8)));
    lines.extend([String::new(), "Any key to go back.".to_owned()]);
    lines
}

/// Who is attached.
pub fn who_is_attached(name: &str, clients: &[ClientInfo]) -> Vec<String> {
    let mut lines = vec![format!("nmux · {name}"), String::new()];
    for c in clients {
        let view = if c.view { "  view only" } else { "" };
        lines.push(format!("  {}{}  {}x{}{view}", pad_end(&c.id, 5), c.label, c.cols, c.rows));
    }
    lines.extend([String::new(), "Any key to go back.".to_owned()]);
    lines
}
