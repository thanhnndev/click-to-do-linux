//! Options: plain `key = value` lines in `$XDG_CONFIG_HOME/click-to-do/click-to-do.conf`. A missing file means the
//! defaults; unknown keys and bad values are ignored, so the overlay always opens. The Python version's `config.json` in
//! the same directory is not touched.

use std::path::{Path, PathBuf};

/// Web search engines: id, name, address in front of the quoted text.
pub const ENGINES: [(&str, &str, &str); 4] = [
    ("google", "Google", "https://www.google.com/search?q="),
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q="),
    ("bing", "Bing", "https://www.bing.com/search?q="),
    ("brave", "Brave", "https://search.brave.com/search?q="),
];

/// How much the frozen screen can be darkened, percent.
pub const DIM_MAX: u8 = 70;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Index into [`ENGINES`].
    pub engine: usize,
    /// Where "Save" puts pictures; `~/` is the home directory.
    pub save_to: String,
    /// How much darker the frozen screen is around the text, percent.
    pub dim: u8,
    /// Find text on the NPU; else, or where that does not work, on the CPU.
    pub npu: bool,
    /// Things fade and slide in; else they are there at once.
    pub animations: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            engine: 0,
            save_to: "~/Pictures/Screenshots".into(),
            dim: 35,
            npu: true,
            animations: true,
        }
    }
}

impl Options {
    pub fn parse(text: &str) -> Options {
        let mut o = Options::default();
        for (k, v) in text
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter_map(|l| l.split_once('='))
        {
            let v = v.trim();
            match k.trim() {
                "search" => {
                    if let Some(i) = ENGINES.iter().position(|e| e.0 == v) {
                        o.engine = i;
                    }
                }
                "save_to" if v.starts_with('/') || v.starts_with("~/") => o.save_to = v.into(),
                "animations" if v == "on" || v == "off" => o.animations = v == "on",
                "detector" if v == "npu" || v == "cpu" => o.npu = v == "npu",
                "dim" => {
                    if let Ok(d) = v.parse::<u8>() {
                        o.dim = d.min(DIM_MAX);
                    }
                }
                _ => {}
            }
        }
        o
    }

    pub fn text(&self) -> String {
        let engines: Vec<&str> = ENGINES.iter().map(|e| e.0).collect();
        format!(
            "# Click to Do. Changes count from the next capture.\n\n\
             # Web search: {}\nsearch = {}\n\n\
             # Folder for saved pictures\nsave_to = {}\n\n\
             # How much the frozen screen is darkened around the text, percent (0-{DIM_MAX})\ndim = {}\n\n\
             # Movement: on, off\nanimations = {}\n\n\
             # Find text on: npu (the CPU helps out where it cannot), cpu\ndetector = {}\n",
            engines.join(", "),
            ENGINES[self.engine].0,
            self.save_to,
            self.dim,
            if self.animations { "on" } else { "off" },
            if self.npu { "npu" } else { "cpu" }
        )
    }

    pub fn read(path: &Path) -> Options {
        std::fs::read_to_string(path).map_or_else(|_| Options::default(), |t| Options::parse(&t))
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, self.text())?;
        std::fs::rename(tmp, path)
    }

    /// [`Options::save_to`] as a real path.
    pub fn save_dir(&self) -> PathBuf {
        match self.save_to.strip_prefix("~/") {
            Some(rest) => home().join(rest),
            None => PathBuf::from(&self.save_to),
        }
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

/// The options file.
pub fn path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home().join(".config"), PathBuf::from)
        .join("click-to-do/click-to-do.conf")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_read_back_and_bad_values_do_not_matter() {
        let o = Options {
            engine: 2,
            save_to: "/data/a = b".into(),
            dim: 10,
            npu: false,
            animations: false,
        };
        assert_eq!(Options::parse(&o.text()), o);
        assert_eq!(
            Options::parse(
                "search = nope\nsave_to = here\ndim = -3\ndetector = gpu\nanimations = maybe\nx\nnew = 1"
            ),
            Options::default()
        );
        assert_eq!(Options::parse("dim=200").dim, DIM_MAX);
    }
}
