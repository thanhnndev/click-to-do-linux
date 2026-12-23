//! Doing what was chosen, after the overlay has gone.

use crate::clipboard;
use crate::config::{ENGINES, Options};
use crate::picture::Picture;
use crate::text::quote;
use crate::ui::{Action, openable};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Smallest square of a redacted picture, logical pixels.
const SQUARE: f64 = 12.0;

/// The address an action opens, if it opens one.
pub fn address(a: &Action, o: &Options) -> Option<String> {
    match a {
        Action::Search(t) => Some(format!("{}{}", ENGINES[o.engine].2, quote(t))),
        Action::Open(u) if openable(u) => {
            let u = u.trim();
            Some(if u.to_lowercase().starts_with("www.") {
                format!("https://{u}")
            } else {
                u.into()
            })
        }
        Action::Call(n)
            if n.strip_prefix('+')
                .unwrap_or(n)
                .bytes()
                .all(|b| b.is_ascii_digit()) =>
        {
            Some(format!("tel:{n}"))
        }
        _ => None,
    }
}

/// Whether a program for `tel:` addresses is installed.
pub fn can_call() -> bool {
    Command::new("xdg-mime")
        .args(["query", "default", "x-scheme-handler/tel"])
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| !o.stdout.trim_ascii().is_empty())
}

/// `token`: lets the program that opens take the focus.
pub fn run(
    a: &Action,
    p: &Picture,
    scale: f64,
    o: &Options,
    token: Option<&str>,
) -> Result<(), String> {
    match a {
        Action::Copy(t) => clipboard::copy(clipboard::TEXT, t.as_bytes()),
        Action::CopyImage(r) => clipboard::copy(clipboard::PNG, &p.crop(r).png()?),
        Action::Redact(r) => {
            let least = (SQUARE * scale).round() as usize;
            clipboard::copy(clipboard::PNG, &p.crop(r).pixelate(least).png()?)
        }
        Action::SaveImage(r) => {
            let f = save(&p.crop(r).png()?, o)?;
            say("Saved", &f.display().to_string());
            Ok(())
        }
        Action::Open(_) | Action::Call(_) | Action::Search(_) => {
            let url = address(a, o).ok_or("not an address that can be opened")?;
            let mut c = Command::new("xdg-open");
            if let Some(t) = token {
                c.env("XDG_ACTIVATION_TOKEN", t)
                    .env("DESKTOP_STARTUP_ID", t);
            }
            c.arg(url)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()
                .map(drop)
                .map_err(|e| format!("xdg-open: {e}"))
        }
    }
}

/// A desktop notification; never with text from the screen in it.
pub fn say(title: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args(["-a", "Click to Do", "--", title, body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
}

fn now() -> String {
    // SAFETY: `tm` is plain data that localtime_r fills; the format fits the buffer.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let mut b = [0u8; 64];
        let n = libc::strftime(
            b.as_mut_ptr().cast(),
            b.len(),
            c"%Y-%m-%d %H-%M-%S".as_ptr(),
            &tm,
        );
        String::from_utf8_lossy(&b[..n]).into_owned()
    }
}

fn save(png: &[u8], o: &Options) -> Result<PathBuf, String> {
    let dir = o.save_dir();
    let fail = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(&dir).map_err(fail)?;
    let name = format!("Screen {}", now());
    for n in 1.. {
        let f = dir.join(match n {
            1 => format!("{name}.png"),
            n => format!("{name} ({n}).png"),
        });
        // Never over a file that is there.
        match std::fs::File::create_new(&f) {
            Ok(mut to) => return to.write_all(png).map(|()| f).map_err(fail),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(fail(e)),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let o = Options::default();
        let open = |u: &str| address(&Action::Open(u.into()), &o);
        assert_eq!(
            open("www.example.com"),
            Some("https://www.example.com".into())
        );
        assert_eq!(
            open("mailto:a@b.example"),
            Some("mailto:a@b.example".into())
        );
        assert_eq!(open("file:///etc/passwd"), None);
        assert_eq!(open("--help"), None);
        let call = |n: &str| address(&Action::Call(n.into()), &o);
        assert_eq!(call("+84912345678"), Some("tel:+84912345678".into()));
        assert_eq!(call("*21*0912345678#"), None);
        assert_eq!(
            address(&Action::Search("cà phê & trà".into()), &o),
            Some("https://www.google.com/search?q=c%C3%A0+ph%C3%AA+%26+tr%C3%A0".into())
        );
    }

    #[test]
    fn saving_never_overwrites() {
        let d = std::env::temp_dir().join(format!("click-to-do-{}", std::process::id()));
        let o = Options {
            save_to: d.to_string_lossy().into(),
            ..Options::default()
        };
        let (a, b) = (save(b"one", &o).unwrap(), save(b"two", &o).unwrap());
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        std::fs::remove_dir_all(d).unwrap();
    }
}
