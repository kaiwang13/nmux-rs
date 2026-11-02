//! The holder spec test of `test/unit/holder-shutdown.test.js`, and the environment node-pty gives the child. The shutdown
//! test is the platform's: `nmux-platform/tests/platform_linux.rs`.

use nmux_holder::{HolderSpec, HolderTimers};

fn good() -> serde_json::Value {
    serde_json::json!({ "schema": "nmux.holderspec/1", "id": "abcd1", "argv": ["/bin/true"], "env": {}, "cwd": "/", "cols": 80,
        "rows": 24, "ringBytes": 1024, "sessiondCmd": [], "gen": 1, "runtimeDir": "/tmp/x" })
}

fn parse(v: &serde_json::Value) -> Result<HolderSpec, String> {
    HolderSpec::parse(v.to_string().as_bytes()).map_err(|e| e.0)
}

fn with(key: &str, value: serde_json::Value) -> serde_json::Value {
    let mut v = good();
    v[key] = value;
    v
}

#[test]
fn holder_spec_validation() {
    let spec = parse(&good()).unwrap();
    assert_eq!((spec.id.as_str(), spec.cols, spec.rows, spec.ring_bytes, spec.generation), ("abcd1", 80, 24, 1024, 1));
    assert_eq!(spec.timers, HolderTimers::default());
    assert!(parse(&with("schema", "x".into())).unwrap_err().contains("schema"));
    assert!(parse(&with("argv", serde_json::json!([]))).unwrap_err().contains("argv"));
    assert!(parse(&with("rows", (-1).into())).unwrap_err().contains("rows"));
    assert_eq!(parse(&with("cols", 1.5.into())).unwrap_err(), "holder spec: cols");
    assert_eq!(parse(&with("cols", 80.0.into())).unwrap().cols, 80, "a whole number is one however it is written");
    assert_eq!(parse(&with("id", "".into())).unwrap_err(), "holder spec: id");
    assert_eq!(parse(&with("env", serde_json::Value::Null)).unwrap_err(), "holder spec: env");
    assert_eq!(parse(&with("sessiondCmd", "x".into())).unwrap_err(), "holder spec: sessiondCmd");
    assert_eq!(parse(&serde_json::json!([])).unwrap_err(), "holder spec: schema must be \"nmux.holderspec/1\"");
}

#[test]
fn timers_are_the_defaults_with_what_the_spec_says_instead() {
    let spec = parse(&with(
        "timers",
        serde_json::json!({ "noConnMs": 600_000, "flowHighBytes": 65536, "backoffMs": [1, 2],
        "unknown": 5, "pingMs": "soon" }),
    ))
    .unwrap();
    let t = spec.timers;
    assert_eq!((t.no_conn_ms, t.flow_high_bytes, t.backoff_ms.as_slice()), (600_000, 65536, &[1, 2][..]));
    assert_eq!(t.ping_ms, 5000, "what is not a number is passed over");
}

#[test]
fn the_child_gets_pwd_and_term_as_node_pty_sets_them_in_javascripts_key_order() {
    let spec = parse(&with(
        "env",
        serde_json::json!({ "PATH": "/bin", "TERM": "dumb", "2": "b", "10": "a", "N": 1, "B": true }),
    ))
    .unwrap();
    assert_eq!(spec.child_env(), ["2=b", "10=a", "PATH=/bin", "TERM=xterm-256color", "N=1", "B=true", "PWD=/"]);
    let spec = parse(&with("term", "screen".into())).unwrap();
    assert_eq!(spec.child_env(), ["PWD=/", "TERM=screen"]);
    let mut v = good();
    v["termColors"] = serde_json::json!({ "fg": "rgb:1/2/3", "bg": null });
    let spec = parse(&v).unwrap();
    assert_eq!(spec.term_colors.unwrap().fg.as_deref(), Some("rgb:1/2/3"));
}
