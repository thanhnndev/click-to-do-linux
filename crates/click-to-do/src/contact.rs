//! E-mail addresses and phone numbers on the screen. A number counts only when its shape says phone: Vietnamese numbers by
//! their prefixes and lengths, others only with a `+`. Money, dates, account and order numbers must not become numbers to
//! call.

use crate::text::{self, Kind, Line, Link};
use regex_lite::Regex;
use std::sync::LazyLock;

static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)[a-z0-9][a-z0-9._%+-]*@(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,}")
        .unwrap()
});

/// Words before a long number that is not a phone number, without marks.
const OTHER_NUMBERS: [&str; 14] = [
    "stk",
    "tai khoan",
    "account",
    "iban",
    "so the",
    "card",
    "ma don",
    "don hang",
    "order",
    "ma so",
    "mst",
    "cccd",
    "cmnd",
    "invoice",
];
/// Words that say it is one, after all: "account manager, phone: 0912…".
const PHONE_WORDS: [&str; 9] = [
    "dt",
    "sdt",
    "dien thoai",
    "phone",
    "tel",
    "hotline",
    "zalo",
    "call",
    "mobile",
];
const MONEY: [&str; 6] = ["đ", "₫", "vnd", "vnđ", "$", "%"];

/// Addresses in `text`, as byte ranges.
pub fn emails(text: &str) -> Vec<(usize, usize)> {
    EMAIL
        .find_iter(text)
        .map(|m| (m.start(), m.end()))
        .collect()
}

/// The number as it is dialled: digits, with the `+` when it had one. `None` when it is not a phone number.
fn dialled(plus: bool, digits: &str) -> Option<String> {
    let (abroad, rest) = match digits.strip_prefix("00") {
        Some(r) if !plus => (true, r),
        _ => (plus, digits),
    };
    if !abroad {
        return national(digits).then(|| digits.into());
    }
    if let Some(r) = rest.strip_prefix("84") {
        // "+84 (0) 912…" is written, "+84912…" is dialled.
        let r = r.strip_prefix('0').unwrap_or(r);
        return national(&format!("0{r}")).then(|| format!("+84{r}"));
    }
    ((9..=15).contains(&rest.len()) && !rest.starts_with('0')).then(|| format!("+{rest}"))
}

fn national(d: &str) -> bool {
    let b = d.as_bytes();
    match b.len() {
        10 if b[0] == b'0' => matches!(b[1], b'3' | b'5' | b'7' | b'8' | b'9'),
        11 => d.starts_with("02"),
        _ => false,
    }
}

/// 1900 and 1800 numbers have 4 to 6 digits after that; "1900 1945" is a pair of years.
fn hotline(d: &str) -> bool {
    let years = d.len() == 8 && matches!(&d[4..6], "18" | "19" | "20");
    matches!(d.len(), 8 | 10) && (d.starts_with("1900") || d.starts_with("1800")) && !years
}

/// The longest phone number that starts at `from`: where it ends, and how it is dialled.
fn at(t: &str, from: usize) -> Option<(usize, String)> {
    let before = t[..from].chars().next_back();
    let two_before = t[..from].chars().rev().nth(1);
    match before {
        Some(c) if c.is_alphanumeric() || matches!(c, '+' | '_' | '#' | '@' | '=' | '-') => {
            return None;
        }
        Some('.' | ',') if two_before.is_some_and(|c| c.is_ascii_digit()) => return None,
        _ => {}
    }
    let rest = &t[from..];
    let plus = rest.starts_with('+');
    let (mut digits, mut gap, mut seps) = (String::new(), String::new(), Vec::new());
    let mut best = None;
    for (i, c) in rest.char_indices().skip(usize::from(plus)) {
        match c {
            '0'..='9' => {
                if !gap.is_empty() {
                    seps.push(std::mem::take(&mut gap));
                }
                digits.push(c);
                if digits.len() > 17 {
                    break;
                }
                let end = i + 1;
                let number = dialled(plus, &digits)
                    .or_else(|| (!plus && hotline(&digits)).then(|| digits.clone()));
                if let Some(n) = number
                    && ends(&rest[end..], &seps)
                    && !(n.starts_with('+')
                        && !n.starts_with("+84")
                        && looks_like_money(&rest[end..], &seps))
                {
                    best = Some((from + end, n));
                }
            }
            ' ' | '.' | '-' | '(' | ')' => {
                // "0.912345678" is a fraction.
                if c == '.' && digits == "0" {
                    break;
                }
                gap.push(c);
                // One sign, or a bracket with a space, between digits.
                let signs = gap.chars().filter(|c| matches!(c, '.' | '-')).count();
                let spaces = gap.matches(' ').count();
                if signs > 1 || spaces > 2 || (signs == 1 && spaces > 0) || gap.len() > 3 {
                    break;
                }
            }
            _ => break,
        }
    }
    best
}

/// Whether a number may end before `after`: not in the middle of a longer one.
fn ends(after: &str, seps: &[String]) -> bool {
    let mut c = after.chars();
    let (a, b) = (c.next(), c.next());
    let digit = b.is_some_and(|c| c.is_ascii_digit());
    match a {
        None => true,
        Some(a) if a.is_alphanumeric() || a == '_' || a == '@' => false,
        Some(',' | ':') => !digit,
        Some(a @ (' ' | '.' | '-')) => !(digit && seps.iter().any(|s| s.contains(a))),
        _ => true,
    }
}

fn looks_like_money(after: &str, seps: &[String]) -> bool {
    let after = after.trim_start().to_lowercase();
    MONEY.iter().any(|m| after.starts_with(m)) || seps.iter().all(|s| s == ".") && seps.len() > 1
}

/// Whether the words before a number say that it is an account, an order or the like. The nearest word decides.
fn other_number(before: &str) -> bool {
    let all: Vec<char> = text::plain(before).to_lowercase().chars().collect();
    let near: String = all[all.len().saturating_sub(28)..].iter().collect();
    let last = |words: &[&str]| words.iter().filter_map(|w| near.rfind(w)).max();
    match (last(&OTHER_NUMBERS), last(&PHONE_WORDS)) {
        (Some(o), Some(p)) => o > p,
        (o, _) => o.is_some(),
    }
}

/// Phone numbers in `text`: byte range, and the number to dial.
pub fn phones(text: &str) -> Vec<(usize, usize, String)> {
    let (mut out, mut i): (Vec<(usize, usize, String)>, usize) = (Vec::new(), 0);
    while let Some(c) = text[i..].chars().next() {
        if (c.is_ascii_digit() || c == '+' || c == '(')
            && let Some((end, n)) = number_from(text, i)
            && !other_number(&text[..i])
        {
            out.push((i, end, n));
            i = end;
            continue;
        }
        i += c.len_utf8();
    }
    out
}

/// Also "(024) 3825 1234" and "(+84) 912 345 678".
fn number_from(text: &str, i: usize) -> Option<(usize, String)> {
    let Some(inner) = text[i..].strip_prefix('(') else {
        return at(text, i);
    };
    at(&format!(" {inner}"), 1).map(|(end, n)| (i + end, n))
}

/// All of them on the screen. `links`: web addresses found before; a number inside one is not a phone number.
pub fn all(lines: &[Line], links: &[Link]) -> Vec<Link> {
    let mut out = Vec::new();
    for l in lines {
        let mut add = |kind, a, b, url: String| {
            let r = text::span(l, a, b);
            let mid = (r.x + r.w / 2, r.y + r.h / 2);
            if !links.iter().any(|k| k.contains(mid)) {
                out.push(Link {
                    kind,
                    url,
                    rects: vec![r],
                });
            }
        };
        for (a, b) in emails(&l.text) {
            add(Kind::Mail, a, b, l.text[a..b].into());
        }
        for (a, b, n) in phones(&l.text) {
            add(Kind::Phone, a, b, n);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::rect;

    fn found(t: &str) -> Vec<String> {
        phones(t).into_iter().map(|p| p.2).collect()
    }

    #[test]
    fn numbers_as_people_write_them() {
        for (t, want) in [
            ("0912345678", "0912345678"),
            ("ĐT: 0912 345 678", "0912345678"),
            ("Gọi 0912.345.678 nhé.", "0912345678"),
            ("zalo:0387-654-321", "0387654321"),
            ("+84 912 345 678", "+84912345678"),
            ("+84 (0) 912 345 678", "+84912345678"),
            ("(+84) 912 345 678", "+84912345678"),
            ("0084 912345678", "+84912345678"),
            ("024 3825 1234", "02438251234"),
            ("(028) 3829 5678", "02838295678"),
            ("(0236) 382 1234", "02363821234"),
            ("Hotline 1900 1009 miễn phí", "19001009"),
            ("1800 6060", "18006060"),
            ("1900 54 54 81", "1900545481"),
            ("+1 (555) 010-0123", "+15550100123"),
            ("+44 20 7946 0958", "+442079460958"),
            ("+61 412 345 678", "+61412345678"),
            ("Tel.0912345678", "0912345678"),
            ("Account manager, phone 0912 345 678", "0912345678"),
            ("Tài khoản hỗ trợ, SĐT: 0912 345 678", "0912345678"),
        ] {
            assert_eq!(found(t), [want], "{t}");
        }
        assert_eq!(
            found("0912345678 / 0987 654 321"),
            ["0912345678", "0987654321"]
        );
        assert_eq!(found("0912345678 0987654321"), ["0912345678", "0987654321"]);
    }

    #[test]
    fn numbers_that_are_something_else() {
        for t in [
            "1.250.000 đ",
            "+10.000.000 đ",
            "+250 000 000 VND",
            "22/12/2026 09:41",
            "2026-12-22",
            "22.12.2026",
            "0912 3456 7890 1234",
            "9704 2292 0912 3456 789",
            "STK: 0912345678",
            "Số tài khoản 0381234567",
            "Mã đơn hàng: 0987654321",
            "Order 0912345678",
            "MST 0312345678",
            "HD-0912345678",
            "id=0912345678",
            "192.168.100.200",
            "v0912345678",
            "0912345678901",
            "0.912345678",
            "1900 1945",
            "1900 - 1975",
            "0123456789",
            "1734567890",
            "+84 12",
            "3,0912345678",
        ] {
            assert_eq!(found(t), Vec::<String>::new(), "{t}");
        }
    }

    #[test]
    fn contacts_have_their_place_and_links_come_first() {
        let l = |t: &str, y| Line {
            text: t.into(),
            rect: rect(0, y, t.chars().count() as i32 * 10, 20),
        };
        let lines = [
            l("me@example.com, you@mail.example.org.", 0),
            l("Gọi 0912 345 678", 40),
            l("https://example.com/0912345678", 80),
        ];
        let links = text::links(&lines);
        let c = all(&lines, &links);
        let urls: Vec<&str> = c.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(
            urls,
            ["me@example.com", "you@mail.example.org", "0912345678"]
        );
        assert_eq!((c[2].kind, c[2].rects[0].y), (Kind::Phone, 40));
        assert!(c[2].rects[0].x >= 30);
        assert!(links.iter().all(|l| l.kind == Kind::Web));
    }
}
