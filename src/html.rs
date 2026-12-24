//! Turns the formatted texts of other tools into Markdown.

/// What a tag means, as far as Markdown can say it. Everything else is left out, and its text stays.
pub fn to_markdown(html: &str) -> String {
    let mut out = String::new();
    // Lists that are open. A number counts the entries of a numbered one.
    let mut lists: Vec<Option<usize>> = Vec::new();
    let mut link: Option<(String, usize)> = None;
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        text(&mut out, &rest[..at]);
        rest = &rest[at..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.split_once("-->").map_or("", |p| p.1);
            continue;
        }
        // A sign that is not a tag, such as in `a < b`.
        let is_tag = rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!'));
        let Some(end) = end_of_tag(rest).filter(|_| is_tag) else {
            out.push('<');
            rest = &rest[1..];
            continue;
        };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        let closing = tag.starts_with('/');
        let name: String = tag.trim_start_matches('/').chars().take_while(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
        match (name.as_str(), closing) {
            ("script" | "style" | "head" | "title", false) if !tag.ends_with('/') => {
                let close = format!("</{name}");
                let lower = rest.to_ascii_lowercase();
                rest = lower.find(&close).map_or("", |at| &rest[at..]);
            }
            ("br", _) => new_line(&mut out, 1),
            ("ul", false) => lists.push(None),
            ("ol", false) => lists.push(Some(0)),
            ("ul" | "ol", true) => {
                lists.pop();
                new_line(&mut out, if lists.is_empty() { 2 } else { 1 });
            }
            ("li", false) => {
                new_line(&mut out, 1);
                let depth = lists.len().saturating_sub(1);
                out.push_str(&"  ".repeat(depth));
                match lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        out.push_str(&format!("{n}. "));
                    }
                    _ => out.push_str("- "),
                }
            }
            // A paragraph inside an entry goes on in the same line.
            ("p" | "div" | "section" | "blockquote", _) if !lists.is_empty() => {}
            ("p" | "section" | "blockquote" | "table" | "pre", _) => new_line(&mut out, 2),
            ("div" | "tr" | "li", _) => new_line(&mut out, 1),
            ("td" | "th", true) => out.push(' '),
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", closing) => {
                new_line(&mut out, 2);
                if !closing {
                    out.push_str("### ");
                }
            }
            ("hr", _) => new_line(&mut out, 2),
            ("a", false) => link = attribute(tag, "href").filter(|h| h.starts_with("https://") || h.starts_with("http://")).map(|h| (h, out.len())),
            ("a", true) => {
                if let Some((address, from)) = link.take() {
                    let shown = out[from..].trim().to_owned();
                    if shown.is_empty() || shown == address {
                        out.truncate(from);
                        out.push_str(&address);
                    } else if !shown.contains(['[', ']', '\n']) && !address.contains([')', ' ']) {
                        out.truncate(from);
                        out.push_str(&format!("[{shown}]({address})"));
                    }
                }
            }
            _ => {}
        }
    }
    text(&mut out, rest);
    finish(&out)
}

/// A text that may be formatted or not. Without any tag, every line stays a line.
pub fn any(text: &str) -> String {
    let tag = |at: usize| text[at + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') && end_of_tag(&text[at..]).is_some();
    if text.match_indices('<').any(|(at, _)| tag(at)) { to_markdown(text) } else { finish(&plain(text)) }
}

/// The other way round, for paragraphs and lists. Everything else stays as it was written.
pub fn from_markdown(text: &str) -> String {
    let safe = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut out = String::new();
    let mut lines: Vec<String> = Vec::new();
    let mut entries: Vec<String> = Vec::new();
    // An empty line at the end closes whatever is open.
    for line in text.lines().chain([""]).map(str::trim) {
        let entry = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "));
        if entry.is_none() && !entries.is_empty() {
            out += &format!("<ul>{}</ul>", std::mem::take(&mut entries).concat());
        }
        if (entry.is_some() || line.is_empty()) && !lines.is_empty() {
            out += &format!("<p>{}</p>", std::mem::take(&mut lines).join("<br>"));
        }
        match entry {
            Some(entry) => entries.push(format!("<li>{}</li>", safe(entry))),
            None if line.is_empty() => {}
            None => lines.push(safe(line)),
        }
    }
    out
}

/// The entries of a list, or the lines of a text without one.
pub fn points(html: &str) -> Vec<String> {
    let all = to_markdown(html);
    let entry = |l: &str| l.trim_start().strip_prefix("- ").map(str::to_owned).or_else(|| l.trim_start().split_once(". ").filter(|(n, _)| n.parse::<u32>().is_ok()).map(|(_, t)| t.to_owned()));
    let entries: Vec<String> = all.lines().filter_map(entry).collect();
    let lines = || all.lines().map(|l| l.trim_start_matches("### ").to_owned()).collect();
    let all: Vec<String> = if entries.is_empty() { lines() } else { entries };
    all.into_iter().map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()).collect()
}

/// Where the tag ends. A sign inside quotes does not end it.
fn end_of_tag(from: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in from.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    // A quote that never closes.
    from.find('>')
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let at = tag.to_ascii_lowercase().find(&format!(" {name}="))? + name.len() + 2;
    let value = &tag[at..];
    let quote = value.chars().next()?;
    let value = if matches!(quote, '"' | '\'') { value[1..].split(quote).next()? } else { value.split_whitespace().next()? };
    Some(plain(value).trim().to_owned())
}

fn new_line(out: &mut String, count: usize) {
    let kept = out.trim_end_matches([' ', '\u{a0}']).len();
    out.truncate(kept);
    let there = out.len() - out.trim_end_matches('\n').len();
    if !out.is_empty() {
        out.push_str(&"\n".repeat(count.saturating_sub(there)));
    }
}

/// Line breaks in the source mean no more than a space.
fn text(out: &mut String, piece: &str) {
    for c in plain(piece).chars() {
        let space = c.is_whitespace();
        if !space {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with([' ', '\n']) {
            out.push(' ');
        }
    }
}

/// Replaces names such as `&amp;` by what they stand for.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let found = end.and_then(|end| {
            let name = &rest[1..end];
            let number = name.strip_prefix('#').and_then(|n| n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |hex| u32::from_str_radix(hex, 16).ok()));
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" | "rsquo" | "lsquo" => '\'',
                "nbsp" => ' ',
                "ndash" => '–',
                "mdash" => '—',
                "hellip" => '…',
                "bull" => '•',
                "ldquo" => '“',
                "rdquo" => '”',
                _ => char::from_u32(number?)?,
            };
            Some((c, end))
        });
        let (c, end) = found.unwrap_or(('&', 0));
        out.push(c);
        rest = &rest[end + 1..];
    }
    out + rest
}

/// No more than one empty line in a row, and nothing that means something else at the start of a page of ours.
fn finish(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim_end) {
        if line.is_empty() && out.last().is_none_or(|l| l.is_empty()) {
            continue;
        }
        let large = line.strip_prefix("# ").or_else(|| line.strip_prefix("## "));
        out.push(large.map_or(line.to_owned(), |l| format!("### {l}")));
    }
    out.join("\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatted_texts_become_markdown() {
        for (html, wanted) in [
            ("", ""),
            ("Only text, and 3 &lt; 4 &amp; 5", "Only text, and 3 < 4 & 5"),
            ("a < b and c > d", "a < b and c > d"),
            ("<div>One</div><div>Two<br>Three</div>", "One\nTwo\nThree"),
            ("<p>One</p>\n<p>Two&nbsp;&#8211; <b>bold</b></p>", "One\n\nTwo – bold"),
            ("<ul><li>a</li><li><p>b</p><ul><li>c</li></ul></li></ul><p>End</p>", "- a\n- b\n  - c\n\nEnd"),
            ("<ol><li>a</li><li>b</li></ol>", "1. a\n2. b"),
            ("<h2 class='x'>Why</h2>Because", "### Why\n\nBecause"),
            ("See <a title=\">\" href=\"https://example.org/a?b=1&amp;c=2\">the page</a>.", "See [the page](https://example.org/a?b=1&c=2)."),
            ("<a href=\"https://example.org\">https://example.org</a>", "https://example.org"),
            ("<a href=\"javascript:alert(1)\">press</a>", "press"),
            ("x<script>bad() </script>y<style>p{}</style><!-- <b>no</b> -->z", "xyz"),
            ("<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table>", "a b\nc"),
            ("<b", "<b"),
            ("&unknown; &#x41; &", "&unknown; A &"),
        ] {
            assert_eq!(to_markdown(html), wanted, "{html}");
        }
    }

    #[test]
    fn plain_texts_keep_their_lines() {
        assert_eq!(any("One\n\n\nTwo &amp; 3 < 4\n## Log"), "One\n\nTwo & 3 < 4\n### Log");
        assert_eq!(any("One\n<b>Two</b>"), "One Two");
    }

    #[test]
    fn what_is_sent_reads_the_same_when_it_comes_back() {
        assert_eq!(from_markdown("a\nb <i>\n- c\n- d & e\n\nf"), "<p>a<br>b &lt;i&gt;</p><ul><li>c</li><li>d &amp; e</li></ul><p>f</p>");
        for text in ["One\nTwo\n\nThree", "One\n\n- a\n- b < c\n\nEnd", ""] {
            assert_eq!(to_markdown(&from_markdown(text)), text);
        }
    }

    #[test]
    fn points_come_from_a_list_or_from_lines() {
        assert_eq!(points("<p>All of:</p><ul><li>It runs</li><li> It is fast </li></ul>"), ["It runs", "It is fast"]);
        assert_eq!(points("<div>It runs</div><div><br></div><div>It is fast</div>"), ["It runs", "It is fast"]);
        assert!(points("<div></div>").is_empty());
    }
}
