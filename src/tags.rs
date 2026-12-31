//! Takes apart the HTML that people put into Markdown, so that its words and pictures can be shown. Nothing in it ever runs.

#[derive(Clone, PartialEq, Debug)]
pub enum Piece {
    Text(String),
    Open(String, Vec<(String, String)>),
    Close(String),
}

/// What an element says about itself.
pub fn value<'a>(all: &'a [(String, String)], name: &str) -> Option<&'a str> {
    all.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// Words and tags in their order. Comments, scripts and styles are left out as a whole.
pub fn pieces(html: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut rest = html;
    while !rest.is_empty() {
        let Some(at) = rest.find('<') else {
            text(rest, &mut out);
            break;
        };
        text(&rest[..at], &mut out);
        rest = &rest[at..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        let Some((piece, after)) = tag(rest) else {
            // A sign on its own, as in "a < b".
            text("<", &mut out);
            rest = &rest[1..];
            continue;
        };
        rest = after;
        if let Some(Piece::Open(name, _)) = &piece
            && matches!(name.as_str(), "script" | "style" | "template" | "svg" | "iframe" | "object")
        {
            let end = format!("</{name}");
            let lower = rest.to_ascii_lowercase();
            rest = lower.find(&end).map_or("", |i| rest[i..].split_once('>').map_or("", |(_, after)| after));
            continue;
        }
        out.extend(piece);
    }
    out
}

fn text(words: &str, out: &mut Vec<Piece>) {
    if words.is_empty() {
        return;
    }
    let words = plain(words);
    match out.last_mut() {
        Some(Piece::Text(last)) => last.push_str(&words),
        _ => out.push(Piece::Text(words)),
    }
}

/// The tag at the start, and what comes after it. A declaration is one that says nothing.
fn tag(html: &str) -> Option<(Option<Piece>, &str)> {
    let inside = &html[1..];
    if inside.starts_with(['!', '?']) {
        return inside.split_once('>').map(|(_, after)| (None, after));
    }
    let (closes, inside) = inside.strip_prefix('/').map_or((false, inside), |i| (true, i));
    let length = inside.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').unwrap_or(inside.len());
    let name = inside[..length].to_ascii_lowercase();
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut rest = &inside[length..];
    let mut all = Vec::new();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if let Some(after) = rest.strip_prefix('>') {
            return Some((Some(if closes { Piece::Close(name) } else { Piece::Open(name, all) }), after));
        }
        let length = rest.find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '/')).unwrap_or(rest.len());
        if length == 0 {
            return None;
        }
        let key = rest[..length].to_ascii_lowercase();
        rest = rest[length..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            (value, rest) = match after.chars().next()? {
                quote @ ('"' | '\'') => after[1..].split_once(quote)?,
                _ => after.split_at(after.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(after.len())),
            };
        }
        all.push((key, plain(value)));
    }
}

/// `&amp;` means `&`.
fn plain(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let sign = rest.find(';').filter(|end| *end <= 10).and_then(|end| Some((letter(&rest[1..end])?, end)));
        match sign {
            Some((sign, end)) => {
                out.push(sign);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

fn letter(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let number = number.strip_prefix(['x', 'X']).map_or_else(|| number.parse().ok(), |hex| u32::from_str_radix(hex, 16).ok());
        return number.and_then(char::from_u32).filter(|c| !c.is_control());
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "middot" => '·',
        "bull" => '•',
        "times" => '×',
        "larr" => '←',
        "rarr" => '→',
        "deg" => '°',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(name: &str, all: &[(&str, &str)]) -> Piece {
        Piece::Open(name.into(), all.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect())
    }

    #[test]
    fn words_and_tags_are_found() {
        assert_eq!(
            pieces("<P align=center>A &amp; b<br/><img src=\"a b.png\" alt='it''s' width=20></p>"),
            [open("p", &[("align", "center")]), Piece::Text("A & b".into()), open("br", &[]), open("img", &[("src", "a b.png"), ("alt", "it"), ("'s'", ""), ("width", "20")]), Piece::Close("p".into())]
        );
        assert_eq!(pieces("a < b &unknown; &#65;&#x42; <"), [Piece::Text("a < b &unknown; AB <".into())]);
        assert_eq!(value(&[("src".into(), "x".into())], "src"), Some("x"));
    }

    #[test]
    fn what_could_run_is_left_out() {
        assert_eq!(pieces("<!-- <b>no</b> -->a<script>alert('<b>')</script >b<style>p{}</style>c<!DOCTYPE html>"), [Piece::Text("abc".into())]);
        assert!(pieces("<script>never closed").is_empty() && pieces("<!-- never closed").is_empty());
    }

    #[test]
    fn broken_tags_are_words() {
        for text in ["<", "<>", "< b>", "<a href=\"", "<a =>", "</", "<1>", "é<ü>"] {
            let words: String = pieces(text).iter().map(|p| if let Piece::Text(t) = p { t.as_str() } else { panic!("{text}: {p:?}") }).collect();
            assert_eq!(words, text);
        }
    }
}
