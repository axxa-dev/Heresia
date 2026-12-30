//! The rule that picks the form of a word for a count.

/// The most forms a word has for different counts.
pub const MAX_FORMS: usize = 6;
/// The counts a rule is tried on before it is taken: it has to give a form that exists for each.
const TRIED: std::ops::RangeInclusive<u64> = 0..=1100;

/// How a language picks the form of a word for a count: the header `Plural-Forms` of its file, `nplurals=N; plural=…;`.
/// The expression has a grammar of its own, bounded in length and depth (`n`, whole numbers, arithmetic, comparisons, `!`,
/// `&&`, `||` and `?:`). Nothing in a file is ever run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluralRule {
    forms: usize,
    steps: Vec<Node>,
}

/// A step of the rule. What it works on are earlier steps, by their position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Node {
    Count,
    Number(u64),
    Not(usize),
    Two(Sign, usize, usize),
    Choose(usize, usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sign {
    Or,
    And,
    Equal,
    Differs,
    Less,
    Most,
    More,
    Least,
    Add,
    Take,
    Times,
    Divide,
    Rest,
}

impl Default for PluralRule {
    fn default() -> Self {
        Self::one_other()
    }
}

impl PluralRule {
    /// One form for one and another for the rest, as English has them.
    pub fn one_other() -> Self {
        Self { forms: 2, steps: vec![Node::Count, Node::Number(1), Node::Two(Sign::Differs, 0, 1)] }
    }

    /// Reads the value of a `Plural-Forms` header. Refused when a count that is tried would get a form that does not exist.
    pub fn parse(header: &str) -> Result<Self, &'static str> {
        let (mut forms, mut steps) = (None, None);
        for part in header.split(';').map(str::trim).filter(|part| !part.is_empty()) {
            let (name, value) = part.split_once('=').ok_or("a part of the plural rule has no value")?;
            match name.trim() {
                "nplurals" => forms = value.trim().parse().ok().filter(|count| (1..=MAX_FORMS).contains(count)),
                "plural" => steps = Some(Reader::read(value)?),
                _ => return Err("the plural rule has an unknown part"),
            }
        }
        let forms = forms.ok_or("the plural rule does not say how many forms there are, from 1 to 6")?;
        let rule = Self { forms, steps: steps.ok_or("the plural rule has no expression")? };
        let exists = |count| rule.value(count).is_some_and(|form| form < forms as u64);
        if TRIED.chain([1_000_000, u64::from(u32::MAX)]).all(exists) {
            Ok(rule)
        } else {
            Err("the plural rule gives a form that does not exist")
        }
    }

    /// How many forms a word has.
    pub fn forms(&self) -> usize {
        self.forms
    }

    /// The form for `count`. It always exists.
    pub fn form(&self, count: u64) -> usize {
        let last = self.forms - 1;
        self.value(count).map_or(last, |form| usize::try_from(form).unwrap_or(last).min(last))
    }

    /// `None` when it would divide by zero.
    fn value(&self, count: u64) -> Option<u64> {
        let mut values = [0_u64; Reader::NODES];
        for (at, step) in self.steps.iter().enumerate() {
            values[at] = match *step {
                Node::Count => count,
                Node::Number(number) => number,
                Node::Not(of) => u64::from(values[of] == 0),
                Node::Choose(when, yes, no) => values[if values[when] != 0 { yes } else { no }],
                Node::Two(sign, a, b) => {
                    let (a, b) = (values[a], values[b]);
                    match sign {
                        Sign::Or => u64::from(a != 0 || b != 0),
                        Sign::And => u64::from(a != 0 && b != 0),
                        Sign::Equal => u64::from(a == b),
                        Sign::Differs => u64::from(a != b),
                        Sign::Less => u64::from(a < b),
                        Sign::Most => u64::from(a <= b),
                        Sign::More => u64::from(a > b),
                        Sign::Least => u64::from(a >= b),
                        Sign::Add => a.wrapping_add(b),
                        Sign::Take => a.wrapping_sub(b),
                        Sign::Times => a.wrapping_mul(b),
                        Sign::Divide => a.checked_div(b)?,
                        Sign::Rest => a.checked_rem(b)?,
                    }
                }
            };
        }
        values.get(self.steps.len().checked_sub(1)?).copied()
    }
}

/// Reads the expression by the precedence of C: `?:`, `||`, `&&`, `== !=`, `< <= > >=`, `+ -`, `* / %`, `!`, then `n`, a
/// number or something in brackets.
struct Reader<'a> {
    text: &'a [u8],
    at: usize,
    steps: Vec<Node>,
    depth: usize,
}

type Step = Result<usize, &'static str>;

impl<'a> Reader<'a> {
    const NODES: usize = 128;
    const DEPTH: usize = 32;
    /// The signs between two values, by how tightly they hold them. Of two that begin alike the longer one is first.
    const SIGNS: [&'static [(&'static str, Sign)]; 6] = [
        &[("||", Sign::Or)],
        &[("&&", Sign::And)],
        &[("==", Sign::Equal), ("!=", Sign::Differs)],
        &[("<=", Sign::Most), (">=", Sign::Least), ("<", Sign::Less), (">", Sign::More)],
        &[("+", Sign::Add), ("-", Sign::Take)],
        &[("*", Sign::Times), ("/", Sign::Divide), ("%", Sign::Rest)],
    ];

    fn read(text: &'a str) -> Result<Vec<Node>, &'static str> {
        let mut reader = Self { text: text.as_bytes(), at: 0, steps: Vec::new(), depth: 0 };
        reader.choose()?;
        reader.blank();
        if reader.at == reader.text.len() { Ok(reader.steps) } else { Err("the plural rule has text after its end") }
    }

    fn push(&mut self, step: Node) -> Step {
        if self.steps.len() >= Self::NODES {
            return Err("the plural rule is too long");
        }
        self.steps.push(step);
        Ok(self.steps.len() - 1)
    }

    fn blank(&mut self) {
        while self.text.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn take(&mut self, sign: &str) -> bool {
        self.blank();
        let there = self.text[self.at..].starts_with(sign.as_bytes());
        self.at += if there { sign.len() } else { 0 };
        there
    }

    fn deeper(&mut self, read: impl FnOnce(&mut Self) -> Step) -> Step {
        self.depth += 1;
        if self.depth > Self::DEPTH {
            return Err("the plural rule is nested too deeply");
        }
        let step = read(self)?;
        self.depth -= 1;
        Ok(step)
    }

    fn choose(&mut self) -> Step {
        self.deeper(|reader| {
            let when = reader.two(0)?;
            if !reader.take("?") {
                return Ok(when);
            }
            let yes = reader.choose()?;
            if !reader.take(":") {
                return Err("the plural rule has `?` without `:`");
            }
            let no = reader.choose()?;
            reader.push(Node::Choose(when, yes, no))
        })
    }

    fn two(&mut self, level: usize) -> Step {
        let Some(signs) = Self::SIGNS.get(level) else { return self.one() };
        let mut left = self.two(level + 1)?;
        while let Some((_, sign)) = signs.iter().find(|(text, _)| self.take(text)) {
            let right = self.two(level + 1)?;
            left = self.push(Node::Two(*sign, left, right))?;
        }
        Ok(left)
    }

    fn one(&mut self) -> Step {
        if self.take("!") {
            let of = self.deeper(Self::one)?;
            return self.push(Node::Not(of));
        }
        if self.take("(") {
            let inner = self.choose()?;
            return if self.take(")") { Ok(inner) } else { Err("the plural rule has an unclosed bracket") };
        }
        if self.take("n") {
            return self.push(Node::Count);
        }
        let digits = self.text[self.at..].iter().take_while(|byte| byte.is_ascii_digit()).count();
        let number = std::str::from_utf8(&self.text[self.at..self.at + digits]).ok().and_then(|text| text.parse().ok());
        self.at += digits;
        self.push(Node::Number(number.ok_or("the plural rule has something that is not n, a number or a bracket")?))
    }
}
