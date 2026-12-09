//! The layouts and variants XKB knows, from its rules' list, for a person to choose among.

use serde_json::{json, Value};

pub const RULES: &str = "/usr/share/X11/xkb/rules/evdev.lst";

/// The `! layout` and `! variant` sections of an XKB rules list, as `[{layout, name, variants: [{variant,
/// name}]}]`, in the list's order.
pub fn layouts(text: &str) -> Vec<Value> {
    let mut section = "";
    let mut out: Vec<Value> = vec![];
    for line in text.lines() {
        if let Some(s) = line.strip_prefix("! ") {
            section = match s.trim() {
                "layout" => "layout",
                "variant" => "variant",
                _ => "",
            };
            continue;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((code, rest)) = line.split_once(char::is_whitespace) else { continue };
        let rest = rest.trim();
        match section {
            "layout" => out.push(json!({ "layout": code, "name": rest, "variants": [] })),
            "variant" => {
                let Some((layout, name)) = rest.split_once(": ") else { continue };
                if let Some(l) = out.iter_mut().find(|l| l["layout"] == layout) {
                    if let Some(v) = l["variants"].as_array_mut() {
                        v.push(json!({ "variant": code, "name": name }));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_rules_list() {
        let text = "! model\n  pc105 Generic\n\n! layout\n  us              English (US)\n  it              Italian\n\n! variant\n  intl            us: English (US, intl., with dead keys)\n  mac             it: Italian (Macintosh)\n";
        let l = layouts(text);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0]["layout"], "us");
        assert_eq!(l[0]["variants"][0]["variant"], "intl");
        assert_eq!(l[1]["variants"][0]["name"], "Italian (Macintosh)");
    }
}
