//! The keyboard Plugin: the keyboard's layouts as Hyprland holds them, as questions, a stream and commands.
//!
//! - **`keyboard.status` is a question and a stream of the same record**, with a sequence: the layouts
//!   the keyboards are given, which is active, and every keyboard with its own. A client that subscribes
//!   and then asks holds the present, and drops what the stream brings at or below the sequence it was
//!   answered with.
//! - **`keyboard.layouts`** answers every layout and variant XKB knows, for a person to choose among.
//! - **`keyboard.layout.switch`** goes to the next layout, the previous one, or one by its place, on
//!   every keyboard.
//! - **`keyboard.layouts.set`** gives the keyboards other layouts, until Hyprland's configuration is read
//!   again: what is kept for good is the configuration's.
//! - **Nothing is read on a clock**: the layouts are read again at Hyprland's `activelayout` and
//!   `configreloaded`, and after every command.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use yoke_sdk::plugin::{Capability, Command, Declaration, Event, Object, Outcome, Question, Stream, Unit};

use crate::hypr::{lua_string, HyprError, Hyprland};

pub const PLUGIN: &str = "com.yoke.keyboard";
pub const SCHEMA: u32 = 1;

pub const STATUS: &str = "keyboard.status";
pub const LAYOUTS: &str = "keyboard.layouts";
pub const QUERIES: [&str; 2] = [STATUS, LAYOUTS];
pub const SWITCH: &str = "keyboard.layout.switch";
pub const LAYOUTS_SET: &str = "keyboard.layouts.set";
pub const COMMANDS: [&str; 2] = [SWITCH, LAYOUTS_SET];
pub const STREAMS: [&str; 1] = [STATUS];

pub fn declaration() -> Declaration {
    let answer = |q: &&str| Capability { name: format!("query.{q}.answer"), governs: Object::Query(q.to_string()) };
    let accept = |c: &&str| Capability { name: format!("command.{c}.accept"), governs: Object::Command(c.to_string()) };
    let publish = |s: &&str| Capability { name: format!("stream.{s}.publish"), governs: Object::Stream(s.to_string()) };
    Declaration {
        id: PLUGIN.into(),
        queries: QUERIES.iter().map(|q| q.to_string()).collect(),
        commands: COMMANDS.iter().map(|c| c.to_string()).collect(),
        streams: vec![Stream { id: STATUS.into(), tolerates_loss: false, tolerates_reorder: false, max_frame: 0 }],
        capabilities: QUERIES.iter().map(answer).chain(COMMANDS.iter().map(accept)).chain(STREAMS.iter().map(publish)).collect(),
        ..Default::default()
    }
}

#[derive(Debug)]
pub enum Error {
    Invalid(String),
    Unavailable(String),
    Backend(String),
}

pub fn code(e: &Error) -> &'static str {
    match e {
        Error::Invalid(_) => "invalid",
        Error::Unavailable(_) => "unavailable",
        Error::Backend(_) => "backend",
    }
}

pub fn message(e: &Error) -> String {
    match e {
        Error::Invalid(m) | Error::Unavailable(m) | Error::Backend(m) => m.clone(),
    }
}

impl From<HyprError> for Error {
    fn from(e: HyprError) -> Self {
        match e {
            HyprError::NotFound(m) => Error::Unavailable(m),
            HyprError::Io(m) => Error::Backend(m),
        }
    }
}

fn input<T: DeserializeOwned>(what: &str, payload: &[u8]) -> Result<T, Error> {
    let payload = if payload.iter().all(u8::is_ascii_whitespace) { b"{}".as_slice() } else { payload };
    serde_json::from_slice(payload).map_err(|e| {
        let kind = match e.classify() {
            serde_json::error::Category::Data => "a field is missing, unknown or of the wrong type",
            _ => "it is not JSON",
        };
        Error::Invalid(format!("the payload is not what {what} takes: {kind}, at line {} column {}", e.line(), e.column()))
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NoInput {}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SwitchInput {
    /// `next` or `prev`; or `index`.
    pub to: Option<String>,
    pub index: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Layout {
    pub layout: String,
    pub variant: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutsInput {
    pub layouts: Vec<Layout>,
    /// XKB options, as `grp:alt_shift_toggle,caps:escape`; left as they are when absent.
    pub options: Option<String>,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn xkb_code(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '(' | ')'))
}

/// What the Plugin does on the Session, behind a trait so that a test can stand in for the Core.
pub trait Acts {
    fn answer(&self, q: &Question, payload: Vec<u8>) -> impl std::future::Future<Output = Result<(), yoke_sdk::base::Error>>;
    fn fail(&self, q: &Question, code: &str, message: &str) -> impl std::future::Future<Output = Result<(), yoke_sdk::base::Error>>;
    fn ack(&self, c: &Command, outcome: Outcome, line: &str) -> impl std::future::Future<Output = Result<(), yoke_sdk::base::Error>>;
    fn emit(&self, stream: &str, payload: Vec<u8>) -> impl std::future::Future<Output = Result<(), yoke_sdk::base::Error>>;
}

impl Acts for Unit {
    async fn answer(&self, q: &Question, payload: Vec<u8>) -> Result<(), yoke_sdk::base::Error> {
        Unit::answer(self, q, payload).await
    }
    async fn fail(&self, q: &Question, code: &str, message: &str) -> Result<(), yoke_sdk::base::Error> {
        Unit::fail(self, &q.id, code, message).await
    }
    async fn ack(&self, c: &Command, outcome: Outcome, line: &str) -> Result<(), yoke_sdk::base::Error> {
        Unit::ack(self, c, outcome, line).await
    }
    async fn emit(&self, stream: &str, payload: Vec<u8>) -> Result<(), yoke_sdk::base::Error> {
        Unit::emit(self, stream, payload).await
    }
}

/// The keyboards as Hyprland's `j/devices` gives them, as the status states them.
pub fn body(devices: &Value) -> Value {
    let keyboards: Vec<Value> = devices["keyboards"].as_array().cloned().unwrap_or_default();
    let main = keyboards.iter().find(|k| k["main"].as_bool().unwrap_or(false)).or_else(|| keyboards.first());
    let split = |v: &Value| -> Vec<String> { v.as_str().unwrap_or("").split(',').map(|s| s.trim().to_string()).collect() };
    let (layouts, active, active_name) = match main {
        Some(k) => {
            let names = split(&k["layout"]);
            let variants = split(&k["variant"]);
            let layouts: Vec<Value> = names
                .iter()
                .enumerate()
                .filter(|(_, l)| !l.is_empty())
                .map(|(i, l)| json!({ "layout": l, "variant": variants.get(i).cloned().unwrap_or_default() }))
                .collect();
            (layouts, k["active_layout_index"].as_u64().unwrap_or(0), k["active_keymap"].clone())
        }
        None => (vec![], 0, Value::Null),
    };
    json!({
        "available": true,
        "layouts": layouts,
        "active": active,
        "active_name": active_name,
        "options": main.map(|k| k["options"].clone()).unwrap_or(Value::Null),
        "keyboards": keyboards.iter().map(|k| json!({
            "name": k["name"], "main": k["main"], "layout": k["layout"], "variant": k["variant"],
            "active": k["active_layout_index"], "active_name": k["active_keymap"],
        })).collect::<Vec<_>>(),
    })
}

struct State {
    sequence: u64,
    at: u64,
    body: Value,
}

pub struct Keyboard {
    hypr: Mutex<Option<Arc<dyn Hyprland>>>,
    rules: String,
    state: Mutex<State>,
    flows: AtomicBool,
}

impl Keyboard {
    pub fn new(rules: &str) -> Arc<Keyboard> {
        Arc::new(Keyboard {
            hypr: Mutex::new(None),
            rules: rules.to_string(),
            state: Mutex::new(State { sequence: 0, at: now_ms(), body: Value::Null }),
            flows: AtomicBool::new(false),
        })
    }

    pub fn attach(&self, hypr: Option<Arc<dyn Hyprland>>) {
        *self.hypr.lock().unwrap() = hypr;
    }

    fn hypr(&self) -> Result<Arc<dyn Hyprland>, Error> {
        self.hypr.lock().unwrap().clone().ok_or_else(|| Error::Unavailable("Hyprland is not running".into()))
    }

    fn record(s: &State) -> Value {
        let mut v = json!({ "schema": SCHEMA, "sequence": s.sequence, "at": s.at });
        if let (Some(v), Some(body)) = (v.as_object_mut(), s.body.as_object()) {
            v.extend(body.clone());
        }
        v
    }

    pub async fn refresh(&self, u: &impl Acts) -> Result<(), yoke_sdk::base::Error> {
        let next = match self.hypr() {
            Ok(h) => match h.request("j/devices").await {
                Ok(text) => match serde_json::from_str::<Value>(&text) {
                    Ok(devices) => body(&devices),
                    Err(e) => json!({ "available": false, "reason": format!("Hyprland's devices are not what was expected: {e}") }),
                },
                Err(e) => json!({ "available": false, "reason": e.to_string() }),
            },
            Err(e) => json!({ "available": false, "reason": message(&e) }),
        };
        let record = {
            let mut s = self.state.lock().unwrap();
            if s.body == next {
                return Ok(());
            }
            s.body = next;
            s.sequence += 1;
            s.at = now_ms();
            Self::record(&s)
        };
        if self.flows.load(Ordering::Relaxed) {
            u.emit(STATUS, record.to_string().into_bytes()).await
        } else {
            Ok(())
        }
    }

    pub async fn activated(&self, u: &impl Acts, stream: &str) -> Result<(), yoke_sdk::base::Error> {
        if stream != STATUS {
            return Ok(());
        }
        self.flows.store(true, Ordering::Relaxed);
        let record = Self::record(&self.state.lock().unwrap());
        u.emit(STATUS, record.to_string().into_bytes()).await
    }

    pub fn stopped(&self, stream: &str) {
        if stream == STATUS {
            self.flows.store(false, Ordering::Relaxed);
        }
    }

    async fn ok(&self, request: &str) -> Result<(), Error> {
        let answer = self.hypr()?.request(request).await?;
        match answer.trim() {
            "" | "ok" => Ok(()),
            other => Err(Error::Backend(format!("Hyprland: {other}"))),
        }
    }

    pub async fn act(&self, u: &impl Acts, command: &str, payload: &[u8]) -> Result<String, Error> {
        let line = match command {
            SWITCH => {
                let i: SwitchInput = input(command, payload)?;
                let to = match (i.to.as_deref(), i.index) {
                    (Some("next"), None) | (None, None) => "next".to_string(),
                    (Some("prev"), None) => "prev".to_string(),
                    (None, Some(n)) => n.to_string(),
                    _ => return Err(Error::Invalid("switch takes to: next or prev, or an index".into())),
                };
                self.ok(&format!("switchxkblayout all {to}")).await?;
                format!("the keyboards go to the layout {to}")
            }
            LAYOUTS_SET => {
                let i: LayoutsInput = input(command, payload)?;
                if i.layouts.is_empty() {
                    return Err(Error::Invalid("a keyboard needs one layout at least".into()));
                }
                if i.layouts.iter().any(|l| l.layout.is_empty() || !xkb_code(&l.layout) || !xkb_code(&l.variant)) {
                    return Err(Error::Invalid("a layout and a variant are XKB's names: letters, digits, - and _".into()));
                }
                let layouts = i.layouts.iter().map(|l| l.layout.as_str()).collect::<Vec<_>>().join(",");
                let variants = i.layouts.iter().map(|l| l.variant.as_str()).collect::<Vec<_>>().join(",");
                let options = match &i.options {
                    Some(o) if o.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | ',')) => format!(", kb_options = {}", lua_string(o)),
                    Some(_) => return Err(Error::Invalid("XKB options are names as grp:alt_shift_toggle, comma-separated".into())),
                    None => String::new(),
                };
                self.ok(&format!(
                    "eval hl.config({{ input = {{ kb_layout = {}, kb_variant = {}{options} }} }})",
                    lua_string(&layouts),
                    lua_string(&variants)
                ))
                .await?;
                format!("the keyboards are given {layouts}")
            }
            other => return Err(Error::Invalid(format!("{other} is not a command of {PLUGIN}"))),
        };
        let _ = self.refresh(u).await;
        Ok(line)
    }

    pub async fn answer(&self, u: &impl Acts, query: &str, payload: &[u8]) -> Result<Vec<u8>, Error> {
        let _: NoInput = input(query, payload)?;
        match query {
            STATUS => {
                if self.state.lock().unwrap().body.is_null() {
                    let _ = self.refresh(u).await;
                }
                Ok(Self::record(&self.state.lock().unwrap()).to_string().into_bytes())
            }
            LAYOUTS => {
                let text = std::fs::read_to_string(&self.rules)
                    .map_err(|e| Error::Unavailable(format!("XKB's rules cannot be read at {}: {e}", self.rules)))?;
                Ok(json!({ "schema": SCHEMA, "layouts": crate::xkb::layouts(&text) }).to_string().into_bytes())
            }
            other => Err(Error::Invalid(format!("{other} is not a question of {PLUGIN}"))),
        }
    }
}

pub async fn handle(u: &impl Acts, event: &Event, k: &Keyboard) -> Result<(), yoke_sdk::base::Error> {
    match event {
        Event::Question(q) if QUERIES.contains(&q.r#type.as_str()) => match k.answer(u, &q.r#type, &q.payload).await {
            Ok(answer) => u.answer(q, answer).await,
            Err(e) => u.fail(q, code(&e), &message(&e)).await,
        },
        Event::Command(c) if COMMANDS.contains(&c.r#type.as_str()) => match k.act(u, &c.r#type, &c.payload).await {
            Ok(line) => u.ack(c, Outcome::Done, &line).await,
            Err(e) => u.ack(c, Outcome::Failed, &format!("{}: {}", code(&e), message(&e))).await,
        },
        _ => Ok(()),
    }
}
