//! `click-to-do`: started by a shortcut, shows the overlay, ends. Nothing runs between uses.

use click_to_do::{act, clipboard, config, detect, npu, overlay, qr, tesseract};
use std::process::ExitCode;

const USAGE: &str = "usage:
  click-to-do capture    freeze the focused screen: click text and links, drag a region, Esc closes
  click-to-do color      pick a colour from the frozen screen
  click-to-do settings   open the options file in your editor
  click-to-do setup      build the text detector for the NPU (once, 20 s; needs MLIR-AIE and Peano)
  click-to-do check      print what works here (key = value)";

/// The options file with every option in it, opened in the user's editor.
fn settings() -> Result<(), String> {
    let p = config::path();
    if !p.exists() {
        config::Options::default()
            .write(&p)
            .map_err(|e| format!("{}: {e}", p.display()))?;
    }
    println!("{}", p.display());
    let s = std::process::Command::new("xdg-open")
        .arg(&p)
        .status()
        .map_err(|e| format!("xdg-open: {e}"))?;
    match s.success() {
        true => Ok(()),
        false => Err(format!("nothing opened {}", p.display())),
    }
}

fn setup() -> Result<(), String> {
    let model = detect::model_path().ok_or("the text detection model is not installed")?;
    let dir = &detect::npu_dirs()[0];
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    npu::setup(&model, dir)?;
    println!("the text detector is ready in {}", dir.display());
    Ok(())
}

/// One line per part, `ok` or what is wrong with it.
fn check() -> bool {
    let window = match overlay::missing() {
        Ok(m) if m.is_empty() => Ok(String::new()),
        Ok(m) => Err(format!("this compositor does not offer {}", m.join(", "))),
        Err(e) => Err(e),
    };
    let detector = match detect::model_path() {
        Some(p) => detect::Cnn::open(&p).map(|_| String::new()),
        None => Err("the text detection model is not installed".into()),
    };
    let npu = npu::Npu::open(&detect::npu_dirs()).map(|_| String::new());
    let text = tesseract::languages().and_then(|(_, l)| match l.as_slice() {
        ["vie", "eng"] => Ok(String::new()),
        l => Err(format!("only {} is installed", l.join(", "))),
    });
    let codes = match qr::available() {
        true => Ok(String::new()),
        false => Err("zbar is not installed".into()),
    };
    let ok = window.is_ok();
    for (k, r) in [
        ("window", window),
        ("npu", npu),
        ("detector", detector),
        ("text", text),
        ("codes", codes),
    ] {
        println!("{k} = {}", r.err().unwrap_or_else(|| "ok".into()));
    }
    ok
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match args.as_slice() {
        ["capture"] => overlay::run(false),
        ["color" | "colour"] => overlay::run(true),
        ["settings"] => settings(),
        ["setup"] => setup(),
        ["check"] => {
            return if check() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        [clipboard::HOLD, kind] => clipboard::hold(kind),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("click-to-do: {e}");
            // Started by a shortcut, nobody sees stderr.
            act::say("Click to Do did not work", &e);
            ExitCode::FAILURE
        }
    }
}
