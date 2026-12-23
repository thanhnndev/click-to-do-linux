//! Recognised lines and what can be done with their text: reading order, joining, URLs that wrap over lines, e-mail
//! addresses. No network requests and no list of top-level domains.

use crate::geom::{Rect, rect, union};
use regex_lite::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

/// One line of text on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub rect: Rect,
}

/// Sort lines the way they are read: rows from the top, each from the left. Two lines share a row when their middles
/// are closer than half the smaller height.
pub fn reading_order(lines: &mut Vec<Line>) {
    lines.sort_by_key(|l| (l.rect.y * 2 + l.rect.h, l.rect.x));
    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    let mut row: Vec<Line> = Vec::new();
    for l in lines.drain(..) {
        if let Some(first) = row.first() {
            let mid = |r: &Rect| r.y * 2 + r.h;
            if (mid(&l.rect) - mid(&first.rect)).abs() >= l.rect.h.min(first.rect.h) {
                row.sort_by_key(|l| l.rect.x);
                out.append(&mut row);
            }
        }
        row.push(l);
    }
    row.sort_by_key(|l| l.rect.x);
    out.append(&mut row);
    *lines = out;
}

/// Text of the lines that touch `r`, one per row of the result.
pub fn text_in(lines: &[Line], r: &Rect) -> String {
    let hit: Vec<&str> = lines
        .iter()
        .filter(|l| l.rect.touches(r))
        .map(|l| l.text.as_str())
        .collect();
    hit.join("\n")
}

/// Remove visual line wrapping, keep single spaces between words.
pub fn merge_lines(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

const URL_CHARS: &str = r#"[^\s<>"']"#;
static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)https?://{URL_CHARS}+|www\.{URL_CHARS}+|(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+[a-z]{{2,63}}(?::[0-9]+)?(?:[/?#]{URL_CHARS}*)?"
    ))
    .unwrap()
});
static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}").unwrap());

/// URL-shaped parts of `text`, as byte ranges. One must not start inside a word or an e-mail address.
fn url_matches(text: &str) -> Vec<(usize, usize)> {
    let (mut found, mut at) = (Vec::new(), 0);
    while let Some(m) = URL.find_at(text, at) {
        match text[..m.start()].chars().next_back() {
            Some(c) if word(c) || c == '@' || c == '.' => {
                at = m.start() + text[m.start()..].chars().next().map_or(1, char::len_utf8);
            }
            _ => {
                found.push((m.start(), m.end()));
                at = m.end();
            }
        }
        if at >= text.len() {
            break;
        }
    }
    found
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The URLs in a piece of text, each once.
pub fn urls(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (a, b) in url_matches(text) {
        let u = clean(&text[a..b]).to_string();
        if !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

pub fn emails(text: &str) -> Vec<String> {
    EMAIL.find_iter(text).map(|m| m.as_str().into()).collect()
}

/// Drop punctuation that belongs to the sentence, and closing brackets that were not opened in the URL.
fn clean(url: &str) -> &str {
    let mut url = url.trim_end_matches(['.', ',', ';', ':', '!', '?']);
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        while url.ends_with(close) && url.matches(close).count() > url.matches(open).count() {
            url = &url[..url.len() - 1];
        }
    }
    url
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Web,
    Mail,
    Phone,
}

/// Something to open or call, complete, and the piece of the screen under each part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub kind: Kind,
    /// Web address, mail address, or the digits to dial.
    pub url: String,
    pub rects: Vec<Rect>,
}

impl Link {
    pub fn rect(&self) -> Rect {
        union(self.rects.iter().copied())
    }
    pub fn contains(&self, p: (i32, i32)) -> bool {
        self.rects.iter().any(|r| r.grow(2).contains(p))
    }
}

const PREFIXES: [&str; 3] = ["https://", "http://", "www."];

fn web(value: &str) -> bool {
    let v = value.to_lowercase();
    v.starts_with("https://") || v.starts_with("http://")
}

struct Parts<'a> {
    host: &'a str,
    port: Option<&'a str>,
    path: &'a str,
    query: &'a str,
}

fn parts(value: &str) -> Option<Parts<'_>> {
    let rest = if web(value) {
        &value[value.find("//")? + 2..]
    } else {
        value
    };
    let (rest, _) = rest.split_once('#').unwrap_or((rest, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (server, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let server = server.rsplit_once('@').map_or(server, |s| s.1);
    let (host, port) = match server.strip_prefix('[') {
        Some(v6) => {
            let (h, p) = v6.split_once(']')?;
            (h, p.strip_prefix(':').or(p.is_empty().then_some("")))
        }
        None => match server.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (server, None),
        },
    };
    Some(Parts {
        host,
        port,
        path,
        query,
    })
}

/// Whether a joined URL is complete. Nothing is guessed and nothing is looked up.
fn valid(value: &str) -> bool {
    if value.is_empty() || value.contains(char::is_whitespace) {
        return false;
    }
    let Some(p) = parts(value) else { return false };
    if p.port
        .is_some_and(|p| !p.is_empty() && p.parse::<u16>().is_err())
        || p.host.is_empty()
    {
        return false;
    }
    if p.host.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    if p.host.eq_ignore_ascii_case("localhost") {
        return web(value);
    }
    let labels: Vec<&str> = p.host.split('.').collect();
    let last = labels[labels.len() - 1];
    labels.len() >= 2
        && last.chars().count() >= 2
        && !last.chars().all(|c| c.is_ascii_digit())
        && labels.iter().all(|l| {
            l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && !l.is_empty()
                && l.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
}

/// Runs of characters that can be in a URL, as byte ranges starting at or after `from`.
fn token(text: &str, from: usize) -> Option<(usize, usize)> {
    let stop = |c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'');
    let start = from + text[from..].find(|c| !stop(c))?;
    let end = text[start..].find(stop).map_or(text.len(), |e| start + e);
    Some((start, end))
}

/// Where a URL may begin on a line: whole URLs, and the unfinished starts of one ("https:/", "example.").
fn seeds(text: &str) -> Vec<(usize, usize)> {
    let (mut out, mut at) = (Vec::new(), 0);
    while let Some((mut start, end)) = token(text, at) {
        at = end;
        while text[start..end].starts_with(['(', '[', '{']) {
            start += 1;
        }
        let value = &text[start..end];
        let whole = url_matches(value);
        if !whole.is_empty() {
            out.extend(whole.iter().map(|(a, b)| (start + a, start + b)));
            continue;
        }
        let lower = value.to_lowercase();
        let host_part = value.strip_suffix('.').is_some_and(|h| {
            !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
        if !value.is_empty() && (PREFIXES.iter().any(|p| p.starts_with(&lower)) || host_part) {
            out.push((start, end));
        }
    }
    out
}

/// Whether `token` can go on where `raw` stops. A URL can wrap anywhere, even inside "https://"; the start of another
/// URL or running text ends it, a dot alone does not.
fn continues(raw: &str, token: &str, prose_after: bool, space_before: bool) -> bool {
    if !token
        .chars()
        .all(|c| word(c) || "~%+/#?&=.:,@!$;()*{}[]-".contains(c))
    {
        return false;
    }
    let (r, t) = (raw.to_lowercase(), token.to_lowercase());
    if PREFIXES.iter().any(|p| p.starts_with(&r)) {
        let both = format!("{r}{t}");
        return PREFIXES
            .iter()
            .any(|p| p.starts_with(&both) || both.starts_with(p));
    }
    // "example." may be half a host, but any sentence ends like that: only a path right behind it tells.
    let label = raw
        .strip_suffix('.')
        .is_some_and(|h| !h.contains(['.', '/', ':', '@']));
    if label && (prose_after || !token.contains('/')) {
        return false;
    }
    if PREFIXES.iter().any(|p| t.starts_with(p)) {
        // The value of a query can be a URL itself; anywhere else it is a new link.
        return raw.ends_with('=') && parts(raw).is_some_and(|p| !p.query.is_empty());
    }
    if prose_after && !token.contains(['/', '.', '?', '&', '#', '=', '%']) {
        return false;
    }
    // A whole mail address after a whole URL is its own thing. One inside a URL follows "/", "=" or the like.
    if emails(token).iter().any(|e| e == token)
        && valid(clean(raw))
        && !raw.ends_with(['/', '=', '?', '&', ':'])
    {
        return false;
    }
    if space_before
        && !raw.ends_with([':', '/', '.', '?', '&', '#', '=', '%', '-'])
        && !token.starts_with([':', '/', '.', '?', '&', '#', '=', '%'])
    {
        return false;
    }
    // A capitalised word after a bare host or the end of a sentence is a heading, not a path. One that begins a
    // sentence itself ("Questions? Write to") is no path either, unless the URL cannot end where it was cut.
    let first = token.trim_end_matches(['.', ',', ';', ':', '!', '?']);
    let mut c = first.chars();
    let title = c.next().is_some_and(char::is_uppercase)
        && first.chars().count() > 1
        && c.all(char::is_lowercase);
    let ended = raw.ends_with(['.', ',', ';', '!']);
    let sentence = first.len() < token.len() && !raw.ends_with(['_', '-', '=', '&', '%']);
    let bare = parts(raw).is_none_or(|p| p.path.is_empty());
    !(title && valid(clean(raw)) && (ended || sentence || bare))
}

struct Next {
    line: usize,
    start: usize,
    end: usize,
    space_before: bool,
}

/// Whether `width` more would have fitted on line `at`, so that what is below it on line `under` did not wrap there: a
/// line of the same column right above or below reaches further.
fn fits(lines: &[Line], at: usize, under: usize, width: i32) -> bool {
    let r = lines[at].rect;
    let need = r.right() + width + r.h;
    lines.iter().enumerate().any(|(i, l)| {
        let (o, down) = (l.rect, l.rect.y - r.y);
        i != at
            && o.right() >= need
            && (o.x - r.x).abs().min((o.x - lines[under].rect.x).abs()) <= r.h
            && (i == under || (-2 * r.h..0).contains(&down))
    })
}

/// The piece that follows byte `end` of line `at`: on the same line, right beside it, or on the row below, starting at
/// one of `origins`.
fn next(
    lines: &[Line],
    at: usize,
    end: usize,
    origins: [i32; 2],
    seen: &HashSet<usize>,
) -> Option<Next> {
    if let Some((s, e)) = token(&lines[at].text, end) {
        return Some(Next {
            line: at,
            start: s,
            end: e,
            space_before: s > end,
        });
    }
    let r = lines[at].rect;
    let (mut beside, mut below) = (None::<(i32, usize)>, None::<(i32, usize)>);
    for (i, o) in lines.iter().enumerate().filter(|(i, _)| !seen.contains(i)) {
        let n = o.rect;
        let high = r.h.max(n.h) as f32;
        let ratio = n.h as f32 / r.h.max(1) as f32;
        if !(0.65..=1.5).contains(&ratio) {
            continue;
        }
        let middles = ((n.y * 2 + n.h) - (r.y * 2 + r.h)).abs() as f32 / 2.0;
        let (gap, down) = ((n.x - r.right()) as f32, (n.y - r.y) as f32);
        if middles <= 0.35 * high {
            if (-2.0..=0.8 * high).contains(&gap) && beside.is_none_or(|b| (n.x, i) < b) {
                beside = Some((n.x, i));
            }
        } else if (0.65 * r.h as f32..=2.0 * high).contains(&down)
            && origins.iter().any(|x| (n.x - x).abs() as f32 <= high * 1.5)
            && below.is_none_or(|b| (n.y, i) < b)
        {
            below = Some((n.y, i));
        }
    }
    let (_, i) = beside.or(below)?;
    let (s, e) = token(&lines[i].text, 0)?;
    if beside.is_none() && fits(lines, at, i, span(&lines[i], s, e).w) {
        return None;
    }
    Some(Next {
        line: i,
        start: s,
        end: e,
        space_before: false,
    })
}

/// Screen area of a byte range of a line. Only lines have boxes, so the width per character is estimated.
pub fn span(l: &Line, start: usize, end: usize) -> Rect {
    let n = |to: usize| l.text[..to].chars().count() as f32;
    let unit = l.rect.w as f32 / n(l.text.len()).max(1.0);
    let left = (l.rect.x as f32 + n(start) * unit).round() as i32;
    let right = (l.rect.x as f32 + n(end) * unit).round() as i32;
    rect(left, l.rect.y, (right - left).max(1), l.rect.h)
}

/// Every complete URL on the screen, also those that wrap over several lines.
pub fn links(lines: &[Line]) -> Vec<Link> {
    let mut lines = lines.to_vec();
    lines.sort_by_key(|l| (l.rect.y, l.rect.x));
    let mut used: Vec<(usize, usize, usize)> = Vec::new();
    let mut out = Vec::new();
    for index in 0..lines.len() {
        for (start, stop) in seeds(&lines[index].text) {
            let taken = |used: &[(usize, usize, usize)], i, a| {
                used.iter().any(|&(j, s, e)| j == i && s <= a && a < e)
            };
            if taken(&used, index, start) {
                continue;
            }
            let mut raw = lines[index].text[start..stop].to_string();
            let mut spans = vec![(index, start, stop)];
            let (mut at, mut end) = (index, stop);
            let mut seen = HashSet::from([index]);
            let origins = [lines[index].rect.x, span(&lines[index], start, stop).x];
            // The last complete URL: later pieces may turn out not to fit.
            let mut best = None;
            loop {
                if valid(clean(&raw)) {
                    best = Some((clean(&raw).to_string(), spans.clone()));
                }
                let Some(n) = next(&lines, at, end, origins, &seen) else {
                    break;
                };
                let text = &lines[n.line].text;
                let piece = &text[n.start..n.end];
                let prose = !text[n.end..].trim().is_empty();
                if taken(&used, n.line, n.start) || !continues(&raw, piece, prose, n.space_before) {
                    break;
                }
                raw.push_str(piece);
                spans.push((n.line, n.start, n.end));
                seen.insert(n.line);
                (at, end) = (n.line, n.end);
            }
            if let Some((url, spans)) = best {
                let mut rows: Vec<(usize, usize, usize)> = Vec::new();
                for &(i, a, b) in &spans {
                    match rows.last_mut() {
                        Some(r) if r.0 == i => r.2 = b,
                        _ => rows.push((i, a, b)),
                    }
                }
                out.push(Link {
                    kind: Kind::Web,
                    url,
                    rects: rows
                        .iter()
                        .map(|&(i, a, b)| span(&lines[i], a, b))
                        .collect(),
                });
                used.extend(spans);
            }
        }
    }
    out
}

/// For every character of `a` the character of `b` it lines up with, with the fewest edits; and that number of edits.
pub fn align(a: &str, b: &str) -> (Vec<Option<char>>, usize) {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let w = b.len() + 1;
    let mut d = vec![0usize; (a.len() + 1) * w];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            d[i * w + j] = if i == 0 || j == 0 {
                i + j
            } else {
                (d[(i - 1) * w + j - 1] + usize::from(a[i - 1] != b[j - 1]))
                    .min(d[(i - 1) * w + j] + 1)
                    .min(d[i * w + j - 1] + 1)
            };
        }
    }
    let (mut i, mut j, mut out) = (a.len(), b.len(), vec![None; a.len()]);
    while i > 0 {
        let here = d[i * w + j];
        if j > 0 && here == d[(i - 1) * w + j - 1] + usize::from(a[i - 1] != b[j - 1]) {
            out[i - 1] = Some(b[j - 1]);
            (i, j) = (i - 1, j - 1);
        } else if j > 0 && here == d[i * w + j - 1] + 1 {
            j -= 1;
        } else {
            i -= 1;
        }
    }
    (out, d[a.len() * w + b.len()])
}

/// A letter that English does not have: đ, or a vowel with a tone or quality mark.
pub fn marked(c: char) -> bool {
    c.is_alphabetic() && !c.is_ascii()
}

/// Without tone and quality marks: "Đường Lê" → "Duong Le". Letters outside Vietnamese stay as they are.
pub fn plain(text: &str) -> String {
    const SETS: [(&str, char); 7] = [
        ("àáảãạăằắẳẵặâầấẩẫậ", 'a'),
        ("èéẻẽẹêềếểễệ", 'e'),
        ("ìíỉĩị", 'i'),
        ("òóỏõọôồốổỗộơờớởỡợ", 'o'),
        ("ùúủũụưừứửữự", 'u'),
        ("ỳýỷỹỵ", 'y'),
        ("đ", 'd'),
    ];
    text.chars()
        .map(|c| {
            if c.is_ascii() {
                return c;
            }
            let low = c.to_lowercase().next().unwrap_or(c);
            match SETS.iter().find(|(set, _)| set.contains(low)) {
                Some((_, p)) if low != c => p.to_ascii_uppercase(),
                Some((_, p)) => *p,
                None => c,
            }
        })
        .collect()
}

/// One line from its Vietnamese and its English reading (text and certainty). The Vietnamese one has the marks but
/// mixes up l, L, t, I and 1; the English one does not.
pub fn combine((vie, sure_v): (String, i32), (eng, sure_e): (String, i32)) -> (String, i32) {
    if !vie.contains(marked) {
        return if sure_e + 5 >= sure_v {
            (eng, sure_e)
        } else {
            (vie, sure_v)
        };
    }
    let (at, _) = align(&vie, &eng);
    let text = vie
        .chars()
        .zip(at)
        .map(|(v, e)| match e {
            Some(e) if "LtI1|".contains(v) && "lLt".contains(e) => e,
            _ => v,
        })
        .collect();
    (text, sure_v)
}

/// `text` in the query part of a web address.
pub fn quote(text: &str) -> String {
    let mut s = String::new();
    for b in text.trim().bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                s.push(b as char)
            }
            b' ' => s.push('+'),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, x: i32, y: i32, w: i32, h: i32) -> Line {
        Line {
            text: text.into(),
            rect: rect(x, y, w, h),
        }
    }
    fn line(text: &str, y: i32) -> Line {
        at(text, 30, y, 350, 20)
    }
    fn found(lines: &[Line]) -> Vec<String> {
        links(lines).into_iter().map(|l| l.url).collect()
    }

    #[test]
    fn patterns_punctuation_and_email() {
        assert_eq!(
            urls(
                "https://example.technology/a?q=1&b=2, www.example.com and example.org/path. https://example.technology/a?q=1&b=2"
            ),
            [
                "https://example.technology/a?q=1&b=2",
                "www.example.com",
                "example.org/path"
            ]
        );
        assert_eq!(
            urls("(https://example.com/wiki/Foo_(bar))."),
            ["https://example.com/wiki/Foo_(bar)"]
        );
        assert!(urls("hello@sub.example.com").is_empty());
        assert_eq!(
            emails("write to hello@sub.example.com."),
            ["hello@sub.example.com"]
        );
    }

    #[test]
    fn a_url_over_three_lines() {
        let l = links(&[
            line("https://example.com/a-very-long", 100),
            line("path/with-query?token=ab", 125),
            line("c123&download=1", 150),
            line("Separate paragraph", 200),
        ]);
        assert_eq!(l.len(), 1);
        assert_eq!(
            l[0].url,
            "https://example.com/a-very-longpath/with-query?token=abc123&download=1"
        );
        assert_eq!(l[0].rects.len(), 3);
        assert!([110, 135, 160].iter().all(|&y| l[0].contains((40, y))));
        assert!(!l[0].contains((40, 210)));
    }

    #[test]
    fn a_column_beside_it_neither_breaks_nor_extends_it() {
        let lines = [
            line("https://example.com/long", 100),
            at("Sidebar", 700, 110, 350, 20),
            line("path", 125),
            line("Footer", 250),
        ];
        assert_eq!(found(&lines)[0], "https://example.com/longpath");
    }

    #[test]
    fn wrapped_host_and_file_name() {
        for (a, b, want) in [
            ("https://exam", "ple.com/path", "https://example.com/path"),
            (
                "www.example.com/files/",
                "report.pdf",
                "www.example.com/files/report.pdf",
            ),
            ("example.com/path/", "next", "example.com/path/next"),
            (
                "https://example.com/rep",
                "ort.unlistedextension",
                "https://example.com/report.unlistedextension",
            ),
        ] {
            assert_eq!(found(&[line(a, 100), line(b, 125)]), [want]);
        }
    }

    #[test]
    fn a_host_that_wraps_after_its_dot() {
        let l = links(&[
            at("https://humanforward.", 21, 580, 537, 56),
            at("academy/AIBuilderResidency", 18, 640, 690, 61),
            at(
                "AI Builder Residency là chương trình đào tạo",
                21,
                769,
                967,
                55,
            ),
        ]);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].url, "https://humanforward.academy/AIBuilderResidency");
        assert_eq!(l[0].rects.len(), 2);
        assert!(l[0].contains((40, 660)));
    }

    #[test]
    fn a_full_stop_does_not_join_the_next_sentence() {
        let l = links(&[
            line("https://example.com.", 100),
            line("This is another sentence", 125),
        ]);
        assert_eq!(
            (l[0].url.as_str(), l[0].rects.len()),
            ("https://example.com", 1)
        );
    }

    #[test]
    fn the_end_of_a_sentence_is_no_host() {
        for (a, b) in [
            ("so bring warm socks.", "Questions? Write to me."),
            ("so bring warm socks.", "Settings"),
            ("so bring warm socks.", "settings"),
            ("See you there.", "Bye."),
            ("Đã lưu xong.", "OK"),
            ("All done.", "No. It was not"),
            ("Version 2.", "Done"),
            ("Take the first.", "and/or the second"),
        ] {
            assert_eq!(found(&[line(a, 100), line(b, 125)]), [""; 0], "{a} {b}");
        }
        assert_eq!(
            found(&[line("at example.", 100), line("com/path", 125)]),
            ["example.com/path"]
        );
    }

    #[test]
    fn a_sentence_below_a_url_is_not_part_of_it() {
        for url in [
            "https://example.org/lake/packing",
            "https://example.org/lake/",
            "https://example.org",
            "github.com/me/project",
        ] {
            for b in ["Questions? Write to me.", "Done. Then we left", "Bye."] {
                assert_eq!(found(&[line(url, 100), line(b, 125)]), [url], "{b}");
            }
        }
        // The rest of a URL with a sentence behind it still is.
        for (a, b, want) in [
            (
                "https://example.org/pack",
                "ing. Then we left",
                "https://example.org/packing",
            ),
            (
                "https://exam",
                "ple.com. Then we left",
                "https://example.com",
            ),
            (
                "https://example.org/Foo_",
                "Bar. Then we left",
                "https://example.org/Foo_Bar",
            ),
        ] {
            assert_eq!(found(&[line(a, 100), line(b, 125)]), [want]);
        }
    }

    #[test]
    fn a_word_that_would_have_fitted_beside_a_url_is_not_part_of_it() {
        let url = "https://example.org/lake/packing";
        let text = at(
            "We leave on Friday at 17:30 from the north gate.",
            30,
            75,
            480,
            20,
        );
        let l = [
            text.clone(),
            at(url, 30, 100, 320, 20),
            at("Settings", 30, 125, 80, 20),
        ];
        assert_eq!(found(&l), [url]);
        // The same words on a line as wide as the column: the link was cut there.
        let l = [text, at(url, 30, 100, 475, 20), at("list", 30, 125, 40, 20)];
        assert_eq!(found(&l), ["https://example.org/lake/packinglist"]);
        // Its own first row counts too.
        let l = [
            at("https://example.org/lake/", 30, 100, 400, 20),
            at("packing", 30, 125, 70, 20),
            at("Settings", 30, 150, 80, 20),
        ];
        assert_eq!(found(&l), [url]);
    }

    #[test]
    fn two_urls_on_one_line() {
        let l = links(&[at(
            "See https://one.test/a and https://two.test/b",
            30,
            100,
            430,
            20,
        )]);
        assert_eq!(
            (l[0].url.as_str(), l[1].url.as_str()),
            ("https://one.test/a", "https://two.test/b")
        );
        assert!(!l[0].contains((35, 110)));
        assert!(l[0].rect().right() < l[1].rect().x);
    }

    #[test]
    fn a_mail_address_below_a_url_is_not_part_of_it() {
        let l = [
            at("https://example.org/docs?lang=vi#install", 40, 100, 500, 20),
            at("support@example.com", 40, 130, 220, 24),
        ];
        let l = links(&l);
        assert_eq!(l[0].url, "https://example.org/docs?lang=vi#install");
        assert_eq!(l[0].rects.len(), 1);
    }

    #[test]
    fn separate_urls_and_prose_stay_apart() {
        for (a, b) in [
            ("https://one.test/path", "https://two.test/path"),
            ("https://one.test/path.", "Next"),
            ("https://one.test/path", "Normal prose here"),
            ("https://one.test", "Heading"),
        ] {
            assert_eq!(
                found(&[line(a, 100), line(b, 125)])[0],
                a.trim_end_matches('.'),
                "{b}"
            );
        }
        assert_eq!(
            found(&[line("https://one.test/path", 100), line("two.test", 200)]),
            ["https://one.test/path", "two.test"]
        );
    }

    #[test]
    fn every_line_break_in_every_part_of_a_url() {
        for url in [
            "https://humanforward.academy/AIBuilderResidency",
            "https://example.technology:8443/a-report.v2.pdf?download=1&token=ab%2Fcd#section-2",
            "www.example.com/path",
            "http://127.0.0.1:8080/a",
            "http://[::1]:8080/a",
            "https://example.com",
            "https://example.com/tiếng-việt",
            "https://example.com/?redirect=https://target.org/a",
            "HTTPS://EXAMPLE.COM/A",
            "https://www.example.com/a",
            "https://user:pass@example.com/path",
            "http://localhost:8080/a",
        ] {
            let cuts: Vec<usize> = url.char_indices().map(|c| c.0).skip(1).collect();
            for (n, &a) in cuts.iter().enumerate() {
                assert_eq!(
                    found(&[line(&url[..a], 100), line(&url[a..], 125)]),
                    [url],
                    "{a}"
                );
                for &b in &cuts[n + 1..] {
                    let l = [
                        line(&url[..a], 100),
                        line(&url[a..b], 125),
                        line(&url[b..], 150),
                    ];
                    assert_eq!(found(&l), [url], "{a} {b}");
                }
            }
        }
    }

    #[test]
    fn two_boxes_on_one_row() {
        let url = "https://humanforward.academy/AIBuilderResidency";
        for cut in 1..url.len() {
            let l = [
                at(&url[..cut], 30, 100, 200, 20),
                at(&url[cut..], 234, 100, 300, 20),
            ];
            assert_eq!(found(&l), [url], "{cut}");
        }
    }

    #[test]
    fn spaces_the_reader_put_around_punctuation() {
        for t in [
            "https: //humanforward. academy/AIBuilderResidency",
            "https://humanforward. academy/AIBuilderResidency",
        ] {
            assert_eq!(
                found(&[line(t, 100)]),
                ["https://humanforward.academy/AIBuilderResidency"]
            );
        }
    }

    #[test]
    fn a_link_in_a_sentence_with_a_hanging_indent() {
        let l = [
            at("Visit: https://humanforward.", 30, 100, 540, 20),
            at("academy/AIBuilderResidency", 170, 125, 350, 20),
        ];
        assert_eq!(
            found(&l),
            ["https://humanforward.academy/AIBuilderResidency"]
        );
    }

    #[test]
    fn incomplete_urls_are_not_links() {
        for t in ["https:", "https://", "https://humanforward.", "www."] {
            assert!(found(&[line(t, 100)]).is_empty(), "{t}");
        }
        assert_eq!(
            found(&[line("https://example.com", 100), line(":badport", 125)]),
            ["https://example.com"]
        );
    }

    #[test]
    fn joining_vietnamese_lines() {
        assert_eq!(
            merge_lines("Xin chào\n  thế giới\r\nHôm nay"),
            "Xin chào thế giới Hôm nay"
        );
    }

    #[test]
    fn marks_from_one_reading_letters_from_the_other() {
        let two = |v: &str, e: &str| combine((v.into(), 90), (e.into(), 88)).0;
        assert_eq!(
            two("Vui Lòng kiểm tra tại", "Vui long kiém tra lai"),
            "Vui lòng kiểm tra lại"
        );
        assert_eq!(
            two("fox jumps over the tazy dog", "fox jumps over the lazy dog"),
            "fox jumps over the lazy dog"
        );
        assert_eq!(
            combine(("Thanh toan".into(), 90), ("Thanh foan".into(), 40)).0,
            "Thanh toan"
        );
    }

    #[test]
    fn marks_can_be_dropped() {
        assert_eq!(plain("Đường Lê Lợi, Ỷ LẠI ß"), "Duong Le Loi, Y LAI ß");
    }

    #[test]
    fn rows_are_read_from_the_left_even_when_they_wobble() {
        let mut l = vec![
            at("b", 200, 98, 50, 20),
            at("a", 10, 101, 50, 20),
            at("c", 10, 130, 50, 20),
        ];
        reading_order(&mut l);
        assert_eq!(l.iter().map(|l| l.text.as_str()).collect::<String>(), "abc");
        assert_eq!(text_in(&l, &rect(0, 90, 400, 20)), "a\nb");
    }

    #[test]
    fn search_text_is_escaped() {
        assert_eq!(
            quote(" tiếng Việt & c++ "),
            "ti%E1%BA%BFng+Vi%E1%BB%87t+%26+c%2B%2B"
        );
    }
}
