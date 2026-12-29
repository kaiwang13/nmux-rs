//! The client that takes this one's place, in the same terminal and the same process, when the session has gone on under another
//! release of the program that embeds nmux: this one's keys and words are of the release it was started from. A server says in
//! WELCOME which release it is of, and what to run to be told how that one attaches (`client`: `release` and `argv`). That
//! prints `{ "bin": "/path/to/nmux", "spec": { … } }`, `spec` being what `nmux __attach --json` takes. It is tried before this
//! one steps aside, since after that there is no way back.
//!
//! A command that was lent the terminal can name one in the same words, of another session ([`crate::command`]).

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// How a release says it attaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The server's release.
    pub release: String,
    /// What to run.
    pub argv: Vec<String>,
}

impl Offer {
    /// What a WELCOME has of it.
    pub fn from_welcome(extra: &serde_json::Map<String, Value>) -> Option<Self> {
        let client = extra.get("client")?;
        let argv: Vec<String> =
            client.get("argv")?.as_array()?.iter().map(|a| a.as_str().map(str::to_owned)).collect::<Option<_>>()?;
        let release = client.get("release")?.as_str().filter(|r| !r.is_empty())?.to_owned();
        (!argv.is_empty()).then_some(Self { release, argv })
    }
}

/// A client ready to take over.
#[derive(Clone, Debug, PartialEq)]
pub struct Successor {
    bin: String,
    spec: Value,
}

/// Asks a release how it attaches, and tries whether that starts. None where it does not.
pub fn find(argv: &[String]) -> Option<Successor> {
    let (asked, with) = argv.split_first()?;
    let said = Command::new(asked).args(with).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    read(&said.stdout)
}

/// The client this says how to start, as [`find`] reads it, once it has been tried whether that starts.
pub fn read(said: &[u8]) -> Option<Successor> {
    let Value::Object(mut said) = serde_json::from_slice(said).ok()? else { return None };
    let (Some(Value::String(bin)), Some(spec @ Value::Object(_))) = (said.remove("bin"), said.remove("spec")) else {
        return None;
    };
    let tried = Command::new(&bin)
        .args(["__attach", "--check", "--json", &spec.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    tried.is_ok_and(|s| s.success()).then_some(Successor { bin, spec })
}

impl Successor {
    /// The session it attaches to, as it calls it.
    pub fn name(&self) -> &str {
        self.spec.get("name").and_then(Value::as_str).unwrap_or_default()
    }

    /// This process is that client from here on, on a terminal that had the modes `saved` before this one: it does not return
    /// unless that fails. `flags` are how this one was attached. `same_screen` is that the terminal has the same session on it.
    pub fn take_over(&self, flags: &Value, saved: Option<[u64; 6]>, same_screen: bool) {
        let mut spec = self.spec.clone();
        spec["flags"] = flags.clone();
        spec["again"] = json!({ "modes": saved, "screen": same_screen });
        let _ = Command::new(&self.bin).args(["__attach", "--json", &spec.to_string()]).exec();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Vec<String> {
        ["sh", "-c", script].map(str::to_owned).into()
    }

    #[test]
    fn an_offer_is_a_release_and_what_to_run() {
        let of = |v: Value| Offer::from_welcome(v.as_object().unwrap());
        let offer = of(json!({ "ccsId": "a", "client": { "release": "r2", "argv": ["x", "y"] } })).unwrap();
        assert_eq!((offer.release.as_str(), offer.argv.len()), ("r2", 2));
        for v in [
            json!({}),
            json!({ "client": { "release": "", "argv": ["x"] } }),
            json!({ "client": { "release": "r", "argv": [] } }),
            json!({ "client": { "release": "r", "argv": ["x", 1] } }),
            json!({ "client": { "argv": ["x"] } }),
        ] {
            assert_eq!(of(v.clone()), None, "{v}");
        }
    }

    #[test]
    fn a_successor_is_one_that_says_how_it_attaches_and_starts() {
        assert!(find(&sh(r#"echo '{"bin":"true","spec":{"name":"a"}}'"#)).is_some());
        assert_eq!(find(&sh(r#"echo '{"bin":"false","spec":{"name":"a"}}'"#)), None, "it does not start");
        assert_eq!(find(&sh(r#"echo '{"bin":"/nowhere/nmux","spec":{}}'"#)), None);
        assert_eq!(find(&sh(r#"echo '{"spec":{}}'"#)), None);
        assert_eq!(find(&sh("echo sorry; exit 1")), None);
        assert_eq!(find(&["/nowhere/ccs".to_owned()]), None);
        assert_eq!(find(&[]), None);
    }
}
