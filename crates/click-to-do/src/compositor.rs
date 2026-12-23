//! The one thing no Wayland protocol tells: which screen has the focus. One function per compositor.

use crate::json;
use std::process::{Command, Stdio};

/// Connector name of the focused screen (`eDP-1`). Umbriel is the one that can be asked so far.
pub fn focused_output() -> Option<String> {
    let known: [fn() -> Option<String>; 1] = [umbriel];
    known.iter().find_map(|ask| ask())
}

fn umbriel() -> Option<String> {
    let o = Command::new("umbriel")
        .args(["outputs", "--json"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    umbriel_focused(std::str::from_utf8(&o.stdout).ok()?)
}

fn umbriel_focused(reply: &str) -> Option<String> {
    let v = json::parse(reply).ok()?;
    let o = v
        .as_array()?
        .iter()
        .find(|o| o.get("focused").and_then(|f| f.as_bool()) == Some(true))?;
    Some(o.get("name")?.as_str()?.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn umbriel_names_the_focused_screen() {
        let r = r#"[{"name":"eDP-1","focused":false},{"name":"DP-2","focused":true}]"#;
        assert_eq!(super::umbriel_focused(r).as_deref(), Some("DP-2"));
        assert_eq!(super::umbriel_focused("[]"), None);
        assert_eq!(super::umbriel_focused("no session"), None);
    }
}
