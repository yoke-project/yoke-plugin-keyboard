//! The Plugin against a Hyprland of its own, and a recorder for the Core.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use keyboard::hypr::{HyprError, Hyprland};
use keyboard::plugin::*;
use serde_json::{json, Value};
use yoke_sdk::plugin::{Command, Event, Outcome, Question};

#[derive(Default)]
struct Core {
    said: Mutex<Vec<String>>,
}

impl Core {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.said.lock().unwrap())
    }
}

impl Acts for Core {
    async fn answer(&self, _q: &Question, payload: Vec<u8>) -> Result<(), yoke_sdk::base::Error> {
        self.said.lock().unwrap().push(format!("answer {}", String::from_utf8_lossy(&payload)));
        Ok(())
    }
    async fn fail(&self, _q: &Question, code: &str, message: &str) -> Result<(), yoke_sdk::base::Error> {
        self.said.lock().unwrap().push(format!("fail {code}: {message}"));
        Ok(())
    }
    async fn ack(&self, _c: &Command, outcome: Outcome, line: &str) -> Result<(), yoke_sdk::base::Error> {
        self.said.lock().unwrap().push(format!("ack {outcome:?} {line}"));
        Ok(())
    }
    async fn emit(&self, stream: &str, payload: Vec<u8>) -> Result<(), yoke_sdk::base::Error> {
        self.said.lock().unwrap().push(format!("emit {stream} {}", String::from_utf8_lossy(&payload)));
        Ok(())
    }
}

#[derive(Default)]
struct Hypr {
    asked: Mutex<Vec<String>>,
}

#[async_trait]
impl Hyprland for Hypr {
    async fn request(&self, command: &str) -> Result<String, HyprError> {
        if command == "j/devices" {
            return Ok(json!({ "mice": [], "keyboards": [
                { "name": "power-button", "layout": "us,it", "variant": "intl,", "options": "", "active_layout_index": 0, "active_keymap": "English (US, intl., with dead keys)", "main": false },
                { "name": "air75", "layout": "us,it", "variant": "intl,", "options": "grp:alt_shift_toggle", "active_layout_index": 1, "active_keymap": "Italian", "main": true },
            ]}).to_string());
        }
        self.asked.lock().unwrap().push(command.to_string());
        Ok("ok".into())
    }
}

fn command(r#type: &str, payload: Value) -> Event {
    Event::Command(Command { id: "c-1".into(), r#type: r#type.into(), payload: payload.to_string().into_bytes() })
}

fn question(r#type: &str) -> Event {
    Event::Question(Question {
        id: "q-1".into(),
        r#type: r#type.into(),
        payload: b"{}".to_vec(),
        asker: "channel:shell".into(),
        deadline: std::time::UNIX_EPOCH,
        chain: "0".repeat(32),
    })
}

fn setup() -> (Arc<Keyboard>, Arc<Hypr>, Core) {
    let rules = std::env::temp_dir().join(format!("evdev-{}.lst", std::process::id()));
    std::fs::write(&rules, "! layout\n  us  English (US)\n  it  Italian\n\n! variant\n  intl  us: English (US, intl.)\n").unwrap();
    let hypr = Arc::new(Hypr::default());
    let k = Keyboard::new(rules.to_str().unwrap());
    k.attach(Some(hypr.clone()));
    (k, hypr, Core::default())
}

#[tokio::test]
async fn the_status_names_the_layouts_and_the_active_one() {
    let (k, _, core) = setup();
    k.refresh(&core).await.unwrap();
    handle(&core, &question(STATUS), &k).await.unwrap();
    let said = core.take();
    let v: Value = serde_json::from_str(said[0].strip_prefix("answer ").unwrap()).unwrap();
    assert_eq!(v["layouts"], json!([{ "layout": "us", "variant": "intl" }, { "layout": "it", "variant": "" }]));
    assert_eq!(v["active"], 1);
    assert_eq!(v["active_name"], "Italian");
    assert_eq!(v["options"], "grp:alt_shift_toggle");
    assert_eq!(v["keyboards"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn the_layout_is_switched_on_every_keyboard() {
    let (k, hypr, core) = setup();
    handle(&core, &command(SWITCH, json!({ "to": "next" })), &k).await.unwrap();
    handle(&core, &command(SWITCH, json!({ "index": 0 })), &k).await.unwrap();
    assert_eq!(hypr.asked.lock().unwrap().as_slice(), ["switchxkblayout all next", "switchxkblayout all 0"]);
    handle(&core, &command(SWITCH, json!({ "to": "sideways" })), &k).await.unwrap();
    assert!(core.take().last().unwrap().starts_with("ack Failed invalid"));
}

#[tokio::test]
async fn layouts_are_given_through_the_configuration() {
    let (k, hypr, core) = setup();
    handle(&core, &command(LAYOUTS_SET, json!({ "layouts": [{ "layout": "us", "variant": "intl" }, { "layout": "it", "variant": "" }] })), &k).await.unwrap();
    assert_eq!(hypr.asked.lock().unwrap().as_slice(), [r#"eval hl.config({ input = { kb_layout = "us,it", kb_variant = "intl," } })"#]);
    handle(&core, &command(LAYOUTS_SET, json!({ "layouts": [{ "layout": "us\"); os.exit(", "variant": "" }] })), &k).await.unwrap();
    assert!(core.take().last().unwrap().starts_with("ack Failed invalid"));
}

#[tokio::test]
async fn xkb_s_layouts_are_answered() {
    let (k, _, core) = setup();
    handle(&core, &question(LAYOUTS), &k).await.unwrap();
    let said = core.take();
    let v: Value = serde_json::from_str(said[0].strip_prefix("answer ").unwrap()).unwrap();
    assert_eq!(v["layouts"][0]["variants"][0]["variant"], "intl");
}
