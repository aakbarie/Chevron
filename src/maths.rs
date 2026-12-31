//! Writes the formulas in a page the way a book does, as far as letters and signs can. What needs more than one line stays as it was typed.

use crate::markdown::Span;

/// Commands that are one sign.
const SIGNS: &[(&str, &str)] = &[
    ("alpha", "α"), ("beta", "β"), ("gamma", "γ"), ("delta", "δ"), ("epsilon", "ε"), ("varepsilon", "ε"), ("zeta", "ζ"), ("eta", "η"), ("theta", "θ"),
    ("iota", "ι"), ("kappa", "κ"), ("lambda", "λ"), ("mu", "μ"), ("nu", "ν"), ("xi", "ξ"), ("pi", "π"), ("rho", "ρ"), ("sigma", "σ"), ("tau", "τ"),
    ("upsilon", "υ"), ("phi", "φ"), ("varphi", "φ"), ("chi", "χ"), ("psi", "ψ"), ("omega", "ω"), ("Gamma", "Γ"), ("Delta", "Δ"), ("Theta", "Θ"),
    ("Lambda", "Λ"), ("Xi", "Ξ"), ("Pi", "Π"), ("Sigma", "Σ"), ("Phi", "Φ"), ("Psi", "Ψ"), ("Omega", "Ω"),
    ("sum", "∑"), ("prod", "∏"), ("int", "∫"), ("partial", "∂"), ("infty", "∞"), ("ldots", "…"), ("dots", "…"), ("cdots", "…"), ("prime", "′"), ("degree", "°"),
    ("%", "%"), ("$", "$"), ("_", "_"), ("&", "&"), ("#", "#"), ("{", "{"), ("}", "}"), ("|", "‖"),
];

/// Signs between two things, which have room around them.
const BETWEEN: &[(&str, &str)] = &[
    ("cdot", "·"), ("times", "×"), ("pm", "±"), ("div", "÷"), ("leq", "≤"), ("le", "≤"), ("geq", "≥"), ("ge", "≥"), ("neq", "≠"), ("ne", "≠"),
    ("approx", "≈"), ("sim", "∼"), ("to", "→"), ("rightarrow", "→"), ("mid", "|"),
];

/// Names that are set upright.
const NAMES: &[&str] = &["log", "ln", "exp", "sin", "cos", "tan", "min", "max", "arg", "Pr", "det", "lim"];

/// A formula as words that can stand in a line. `None` for one that cannot be shown truthfully like this.
pub fn spans(tex: &str) -> Option<Vec<Span>> {
    let mut reader = Reader { rest: tex.trim(), out: Vec::new(), raised: 0 };
    reader.all(None)?;
    let mut out = reader.out;
    if let Some(last) = out.last_mut() {
        last.text.truncate(last.text.trim_end().len());
    }
    out.retain(|s| !s.text.is_empty());
    (!out.is_empty()).then_some(out)
}

struct Reader<'a> {
    rest: &'a str,
    out: Vec<Span>,
    raised: i8,
}

impl<'a> Reader<'a> {
    fn say(&mut self, text: &str, slanted: bool, strong: bool) {
        let look = Span { slanted, strong, raised: self.raised, ..Default::default() };
        match self.out.last_mut() {
            Some(last) if (Span { text: String::new(), ..last.clone() }) == look => last.text.push_str(text),
            _ => self.out.push(Span { text: text.to_owned(), ..look }),
        }
    }

    /// Whether nothing stands before this place yet, so that a minus belongs to what follows.
    fn starts(&self) -> bool {
        self.out.last().is_none_or(|s| s.raised == 0 && s.text.ends_with([' ', '(', '[', ',', '\n']))
    }

    fn between(&mut self, sign: &str) {
        // There is no room in an index.
        if self.raised != 0 || self.starts() && matches!(sign, "−" | "+" | "±") {
            return self.say(sign, false, false);
        }
        if let Some(last) = self.out.last_mut().filter(|s| s.raised == 0 && s.text.ends_with(' ')) {
            last.text.pop();
        }
        self.say(&format!(" {sign} "), false, false);
    }

    /// Everything up to the closing sign, or to the end.
    fn all(&mut self, end: Option<char>) -> Option<()> {
        loop {
            self.rest = self.rest.trim_start();
            let Some(c) = self.rest.chars().next() else { return end.is_none().then_some(()) };
            if Some(c) == end {
                self.rest = &self.rest[1..];
                return Some(());
            }
            self.one()?;
        }
    }

    /// One letter, number, group or command.
    fn one(&mut self) -> Option<()> {
        let c = self.rest.chars().next()?;
        self.rest = &self.rest[c.len_utf8()..];
        match c {
            '\\' => self.command()?,
            '{' => self.all(Some('}'))?,
            '}' => return None,
            '^' | '_' => {
                // An index of an index would need a third size.
                if self.raised != 0 {
                    return None;
                }
                self.raised = if c == '^' { 1 } else { -1 };
                self.rest = self.rest.trim_start();
                let done = self.one();
                self.raised = 0;
                done?;
            }
            '&' => {}
            '-' => self.between("−"),
            '=' | '+' | '<' | '>' => self.between(&c.to_string()),
            '~' => self.say("\u{a0}", false, false),
            '\'' => self.say("′", false, false),
            ',' if self.raised == 0 => self.say(", ", false, false),
            c if c.is_alphabetic() => self.say(&c.to_string(), true, false),
            c => self.say(&c.to_string(), false, false),
        }
        Some(())
    }

    /// What stands in the braces that follow, or the one thing that does.
    fn argument(&mut self) -> Option<Vec<Span>> {
        self.rest = self.rest.trim_start();
        let before = std::mem::take(&mut self.out);
        let done = self.one();
        let inside = std::mem::replace(&mut self.out, before);
        done.map(|()| inside)
    }

    /// The letters in the braces that follow, as they are.
    fn words(&mut self) -> Option<&'a str> {
        let (words, rest) = self.rest.trim_start().strip_prefix('{')?.split_once('}')?;
        self.rest = rest;
        (!words.contains(['{', '\\', '$'])).then_some(words)
    }

    /// Something that is more than one thing gets brackets, or it would mean something else.
    fn put(&mut self, inside: Vec<Span>) {
        let words: String = inside.iter().map(|s| s.text.as_str()).collect();
        // A number, a word, or one letter with its index.
        let single = words.chars().all(|c| c.is_ascii_digit() || c == '.') || inside.iter().filter(|s| s.raised == self.raised).map(|s| s.text.chars().count()).sum::<usize>() <= 1;
        let brackets = !single && !(words.starts_with('(') && words.ends_with(')') && words.matches('(').count() == 1);
        if brackets {
            self.say("(", false, false);
        }
        for span in inside {
            let raised = std::mem::replace(&mut self.raised, span.raised);
            self.say(&span.text, span.slanted, span.strong);
            self.raised = raised;
        }
        if brackets {
            self.say(")", false, false);
        }
    }

    fn command(&mut self) -> Option<()> {
        let length = self.rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(self.rest.len());
        let length = if length == 0 { self.rest.chars().next()?.len_utf8() } else { length };
        let (name, rest) = self.rest.split_at(length);
        self.rest = rest;
        let find = |list: &'static [(&str, &str)]| list.iter().find(|(n, _)| *n == name).map(|(_, sign)| *sign);
        if let Some(sign) = find(SIGNS) {
            // Greek letters stand upright: slanted ones run into what is written below them.
            self.say(sign, false, false);
        } else if let Some(sign) = find(BETWEEN) {
            self.between(sign);
        } else if NAMES.contains(&name) {
            if !self.starts() {
                self.say(" ", false, false);
            }
            self.say(name, false, false);
            // "log x", but "log(x)".
            let next = self.rest.trim_start();
            if next.starts_with(|c: char| c.is_alphanumeric() || c == '\\') && !next.starts_with("\\left") {
                self.say(" ", false, false);
            }
        } else {
            match name {
                "frac" | "dfrac" | "tfrac" => {
                    let (above, below) = (self.argument()?, self.argument()?);
                    self.put(above);
                    self.say("/", false, false);
                    self.put(below);
                }
                "sqrt" if !self.rest.trim_start().starts_with('[') => {
                    let inside = self.argument()?;
                    self.say("√", false, false);
                    self.put(inside);
                }
                "text" | "textrm" | "mathrm" | "operatorname" => {
                    let words = self.words()?;
                    self.say(words, false, false);
                }
                "mathbf" | "boldsymbol" | "textbf" => {
                    for span in self.argument()? {
                        let raised = std::mem::replace(&mut self.raised, span.raised);
                        self.say(&span.text, span.slanted, true);
                        self.raised = raised;
                    }
                }
                // The brackets themselves follow.
                "left" | "right" | "big" | "Big" | "bigl" | "bigr" | "displaystyle" => {
                    if let Some(rest) = self.rest.strip_prefix('.') {
                        self.rest = rest;
                    }
                }
                "," | ";" | ":" | " " | "quad" | "qquad" => self.say(" ", false, false),
                "!" => {}
                "\\" => self.say("\n", false, false),
                "begin" | "end" => {
                    let words = self.words()?;
                    if !matches!(words, "aligned" | "align" | "align*" | "equation" | "equation*" | "split" | "gather" | "gather*") {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Raised parts in ^(), lowered ones in _().
    fn told(tex: &str) -> Option<String> {
        let mut out = String::new();
        let mut before = 0;
        for span in spans(tex)? {
            if span.raised != before {
                out += if before != 0 { ")" } else { "" };
                out += ["_(", "", "^("][(span.raised + 1) as usize];
                before = span.raised;
            }
            out += &span.text;
        }
        Some(if before != 0 { out + ")" } else { out })
    }

    #[test]
    fn formulas_become_words() {
        for (tex, words) in [
            ("E = mc^2", "E = mc^(2)"),
            ("a+b-c", "a + b − c"),
            ("-1 \\leq x_i < \\infty", "−1 ≤ x_(i) < ∞"),
            ("\\bar", ""),
            ("\\frac{a+b}{2}", "(a + b)/2"),
            ("\\frac{x_i}{\\sigma}", "x_(i)/σ"),
            ("\\frac{ab}{c}", "(ab)/c"),
            ("\\sqrt{n}", "√n"),
            ("\\sqrt{n-1}", "√(n − 1)"),
            ("\\sum_{i=1}^{n} x_i", "∑_(i=1)^(n)x_(i)"),
            ("\\log\\left(\\frac{p}{1-p}\\right) = \\beta_0 + \\beta_1 x", "log(p/(1 − p)) = β_(0) + β_(1)x"),
            ("\\log x", "log x"),
            ("Y \\sim \\text{Poisson}(\\lambda)", "Y ∼ Poisson(λ)"),
            ("p < 0.05", "p < 0.05"),
            ("95\\%", "95%"),
            ("f(x, y)", "f(x, y)"),
            ("\\begin{aligned} a &= b \\\\ c &= d \\end{aligned}", "a = b\nc = d"),
        ] {
            assert_eq!(told(tex).unwrap_or_default(), words, "{tex}");
        }
    }

    #[test]
    fn what_cannot_be_shown_truthfully_stays_as_it_is() {
        for tex in ["", "x^{y^2}", "\\begin{pmatrix} a & b \\end{pmatrix}", "\\unknown{x}", "{a", "a}", "\\frac{a}", "x^", "\\", "\\sqrt[3]{x}", "\\text{a"] {
            assert_eq!(spans(tex), None, "{tex}");
        }
    }
}
