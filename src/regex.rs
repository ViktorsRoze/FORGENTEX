//! Regular expressions, for `text.matches(pattern)` and its family.
//!
//! A pattern is compiled to a small program and every way through it is
//! followed at once, one character at a time, so the time taken grows with
//! the text and the pattern and never explodes, whatever the pattern is.
//! That is why there are no back-references or look-around: they are what
//! makes other engines backtrack.
//!
//! Supported: literals, `.`, classes `[a-z_]` and `[^0-9]`, `\d \w \s` and
//! `\D \W \S`, anchors `^ $ \b \B`, groups `( )` and `(?: )`, `|`, the
//! repeats `* + ? {n} {n,} {n,m}` and their lazy forms, escapes `\n \t \r`
//! and of any punctuation, and `(?i)` at the start to ignore case. `^` and `$`
//! are the text's ends, or a line's with `(?m)`.

/// The most steps a compiled pattern may have; `(a{1000}){1000}` is refused.
const MAX_STEPS: usize = 20_000;
const MAX_REPEAT: usize = 1000;
const MAX_NESTING: usize = 100;

#[derive(Clone, Debug)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(Class),
    Start,
    End,
    WordEdge(bool),
    Group(Option<usize>, Box<Node>),
    Concat(Vec<Node>),
    Either(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: Option<usize>,
        lazy: bool,
    },
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Class {
    pub(crate) negated: bool,
    pub(crate) ranges: Vec<(char, char)>,
    /// `\d`, `\w`, `\s` and their opposites, inside the brackets or alone.
    pub(crate) kinds: Vec<(char, bool)>,
}

impl Class {
    fn holds(&self, ch: char, fold: bool) -> bool {
        let one = |ch: char| {
            self.ranges
                .iter()
                .any(|(low, high)| (*low..=*high).contains(&ch))
                || self
                    .kinds
                    .iter()
                    .any(|(kind, wanted)| is_kind(*kind, ch) == *wanted)
        };
        let found = one(ch) || (fold && (one(lower(ch)) || one(upper(ch))));
        found != self.negated
    }
}

fn is_kind(kind: char, ch: char) -> bool {
    match kind {
        'd' => ch.is_ascii_digit(),
        'w' => is_word(ch),
        _ => ch.is_whitespace(),
    }
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn lower(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

fn upper(ch: char) -> char {
    ch.to_uppercase().next().unwrap_or(ch)
}

#[derive(Clone, Debug)]
pub(crate) enum Step {
    Char(char),
    Any,
    Class(Class),
    Start,
    End,
    WordEdge(bool),
    /// Go on at the first, or failing that at the second.
    Split(usize, usize),
    Jump(usize),
    Save(usize),
    Done,
}

/// A compiled pattern.
#[derive(Clone, Debug)]
pub struct Regex {
    steps: Vec<Step>,
    groups: usize,
    fold: bool,
    lines: bool,
}

/// One match: where the whole and each group start and end, in bytes.
pub type Spans = Vec<Option<(usize, usize)>>;

impl Regex {
    /// Compile a pattern, or say what is wrong with it and where.
    pub fn new(pattern: &str) -> Result<Self, String> {
        let mut parser = Parser {
            chars: pattern.chars().collect(),
            at: 0,
            groups: 0,
            depth: 0,
            fold: false,
            lines: false,
        };
        parser.flags()?;
        let node = parser.either()?;
        if parser.at < parser.chars.len() {
            return Err(parser.wrong("a ')' with no '(' before it"));
        }
        let mut regex = Self {
            steps: Vec::new(),
            groups: parser.groups + 1,
            fold: parser.fold,
            lines: parser.lines,
        };
        regex.push(Step::Save(0))?;
        regex.compile(&node)?;
        regex.push(Step::Save(1))?;
        regex.push(Step::Done)?;
        Ok(regex)
    }

    /// The program a pattern became, for one built into another program.
    pub(crate) fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// How many groups there are, the whole match included.
    pub(crate) fn groups(&self) -> usize {
        self.groups
    }

    /// Whether case is ignored, and whether `^` and `$` are a line's ends.
    pub(crate) fn flags(&self) -> (bool, bool) {
        (self.fold, self.lines)
    }

    fn push(&mut self, step: Step) -> Result<usize, String> {
        if self.steps.len() >= MAX_STEPS {
            return Err("the pattern is too large; its repeats multiply".to_string());
        }
        self.steps.push(step);
        Ok(self.steps.len() - 1)
    }

    fn compile(&mut self, node: &Node) -> Result<(), String> {
        match node {
            Node::Empty => {}
            Node::Char(ch) => {
                let ch = if self.fold { lower(*ch) } else { *ch };
                self.push(Step::Char(ch))?;
            }
            Node::Any => {
                self.push(Step::Any)?;
            }
            Node::Class(class) => {
                self.push(Step::Class(class.clone()))?;
            }
            Node::Start => {
                self.push(Step::Start)?;
            }
            Node::End => {
                self.push(Step::End)?;
            }
            Node::WordEdge(wanted) => {
                self.push(Step::WordEdge(*wanted))?;
            }
            Node::Group(None, inner) => self.compile(inner)?,
            Node::Group(Some(index), inner) => {
                self.push(Step::Save(index * 2))?;
                self.compile(inner)?;
                self.push(Step::Save(index * 2 + 1))?;
            }
            Node::Concat(nodes) => {
                for node in nodes {
                    self.compile(node)?;
                }
            }
            Node::Either(choices) => {
                let mut ends = Vec::new();
                for (index, choice) in choices.iter().enumerate() {
                    if index + 1 == choices.len() {
                        self.compile(choice)?;
                        break;
                    }
                    let split = self.push(Step::Split(0, 0))?;
                    self.compile(choice)?;
                    ends.push(self.push(Step::Jump(0))?);
                    self.steps[split] = Step::Split(split + 1, self.steps.len());
                }
                let end = self.steps.len();
                for jump in ends {
                    self.steps[jump] = Step::Jump(end);
                }
            }
            Node::Repeat {
                node,
                min,
                max,
                lazy,
            } => {
                for _ in 0..*min {
                    self.compile(node)?;
                }
                let split_to = |first: usize, second: usize| {
                    if *lazy {
                        Step::Split(second, first)
                    } else {
                        Step::Split(first, second)
                    }
                };
                match max {
                    None => {
                        let split = self.push(Step::Split(0, 0))?;
                        self.compile(node)?;
                        self.push(Step::Jump(split))?;
                        self.steps[split] = split_to(split + 1, self.steps.len());
                    }
                    Some(max) => {
                        let mut splits = Vec::new();
                        for _ in *min..*max {
                            splits.push(self.push(Step::Split(0, 0))?);
                            self.compile(node)?;
                        }
                        let end = self.steps.len();
                        for split in splits {
                            self.steps[split] = split_to(split + 1, end);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The first match at or after byte `from`, leftmost, then by the
    /// pattern's own preferences.
    pub fn find_at(&self, text: &str, from: usize) -> Option<Spans> {
        let mut current = Threads::new(self.steps.len());
        let mut next = Threads::new(self.steps.len());
        let mut best: Option<Vec<Option<usize>>> = None;
        let mut before = text[..from].chars().next_back();
        let mut rest = text[from..].char_indices().peekable();
        loop {
            let (at, here) = match rest.next() {
                Some((offset, ch)) => (from + offset, Some(ch)),
                None => (text.len(), None),
            };
            let place = Place { at, before, here };
            if best.is_none() {
                self.follow(&mut current, 0, place, vec![None; self.groups * 2]);
            }
            if current.waiting.is_empty() && best.is_some() {
                break;
            }
            next.clear();
            let after = Place {
                at: at + here.map_or(0, char::len_utf8),
                before: here,
                here: rest.peek().map(|(_, ch)| *ch),
            };
            for (step, saved) in std::mem::take(&mut current.waiting) {
                let goes_on = match (&self.steps[step], here) {
                    (Step::Done, _) => {
                        best = Some(saved);
                        // What follows in the list was a later choice.
                        break;
                    }
                    (Step::Char(wanted), Some(ch)) => {
                        *wanted == if self.fold { lower(ch) } else { ch }
                    }
                    (Step::Any, Some(ch)) => ch != '\n',
                    (Step::Class(class), Some(ch)) => class.holds(ch, self.fold),
                    _ => false,
                };
                if goes_on {
                    self.follow(&mut next, step + 1, after, saved);
                }
            }
            if here.is_none() {
                break;
            }
            before = here;
            std::mem::swap(&mut current, &mut next);
        }
        best.map(|saved| {
            saved
                .chunks(2)
                .map(|pair| Some((pair[0]?, pair[1]?)))
                .collect()
        })
    }

    /// Add a step to the list, through every step that reads no character.
    fn follow(&self, threads: &mut Threads, step: usize, place: Place, saved: Vec<Option<usize>>) {
        let mut stack = vec![(step, saved)];
        while let Some((step, mut saved)) = stack.pop() {
            if std::mem::replace(&mut threads.seen[step], true) {
                continue;
            }
            match &self.steps[step] {
                Step::Jump(to) => stack.push((*to, saved)),
                Step::Split(first, second) => {
                    stack.push((*second, saved.clone()));
                    stack.push((*first, saved));
                }
                Step::Save(slot) => {
                    saved[*slot] = Some(place.at);
                    stack.push((step + 1, saved));
                }
                Step::Start => {
                    if place.before.is_none() || (self.lines && place.before == Some('\n')) {
                        stack.push((step + 1, saved));
                    }
                }
                Step::End => {
                    if place.here.is_none() || (self.lines && place.here == Some('\n')) {
                        stack.push((step + 1, saved));
                    }
                }
                Step::WordEdge(wanted) => {
                    let edge = place.before.is_some_and(is_word) != place.here.is_some_and(is_word);
                    if edge == *wanted {
                        stack.push((step + 1, saved));
                    }
                }
                _ => threads.waiting.push((step, saved)),
            }
        }
    }

    /// Every match, none overlapping another.
    pub fn find_all(&self, text: &str) -> Vec<Spans> {
        let mut found = Vec::new();
        let mut from = 0;
        while from <= text.len() {
            let Some(spans) = self.find_at(text, from) else {
                break;
            };
            let (start, end) = spans[0].expect("the whole match has its place");
            // An empty match moves on by a character, or it would be found
            // again for ever.
            from = if end > start {
                end
            } else {
                end + text[end..].chars().next().map_or(1, char::len_utf8)
            };
            found.push(spans);
        }
        found
    }

    /// `text` with every match replaced. In `with`, `$1` is a group, `$0` the
    /// whole match, and `$$` a dollar sign.
    pub fn replace(&self, text: &str, with: &str) -> String {
        let mut out = String::new();
        let mut from = 0;
        for spans in self.find_all(text) {
            let (start, end) = spans[0].expect("the whole match has its place");
            out.push_str(&text[from..start]);
            let mut chars = with.chars().peekable();
            while let Some(ch) = chars.next() {
                match (ch, chars.peek().copied()) {
                    ('$', Some('$')) => {
                        chars.next();
                        out.push('$');
                    }
                    ('$', Some(digit)) if digit.is_ascii_digit() => {
                        chars.next();
                        let group = digit as usize - '0' as usize;
                        if let Some(Some((start, end))) = spans.get(group) {
                            out.push_str(&text[*start..*end]);
                        }
                    }
                    _ => out.push(ch),
                }
            }
            from = end;
        }
        out.push_str(&text[from..]);
        out
    }
}

#[derive(Clone, Copy)]
struct Place {
    at: usize,
    before: Option<char>,
    here: Option<char>,
}

/// The steps waiting for the next character, the preferred first, each once.
struct Threads {
    waiting: Vec<(usize, Vec<Option<usize>>)>,
    seen: Vec<bool>,
}

impl Threads {
    fn new(steps: usize) -> Self {
        Self {
            waiting: Vec::new(),
            seen: vec![false; steps],
        }
    }

    fn clear(&mut self) {
        self.waiting.clear();
        self.seen.fill(false);
    }
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    groups: usize,
    depth: usize,
    fold: bool,
    lines: bool,
}

impl Parser {
    fn wrong(&self, what: &str) -> String {
        format!("{what}, at character {}", self.at + 1)
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn take(&mut self, wanted: char) -> bool {
        let found = self.peek() == Some(wanted);
        self.at += usize::from(found);
        found
    }

    /// `(?i)`, `(?m)`, or `(?im)` at the start.
    fn flags(&mut self) -> Result<(), String> {
        if !self.chars.starts_with(&['(', '?']) || self.chars.get(2) == Some(&':') {
            return Ok(());
        }
        self.at = 2;
        while let Some(flag) = self.peek() {
            self.at += 1;
            match flag {
                'i' => self.fold = true,
                'm' => self.lines = true,
                ')' => return Ok(()),
                _ => {
                    self.at -= 1;
                    return Err(self.wrong("only the flags i and m are known, as in (?i)"));
                }
            }
        }
        Err(self.wrong("the flags have no closing ')'"))
    }

    fn either(&mut self) -> Result<Node, String> {
        let mut choices = vec![self.concat()?];
        while self.take('|') {
            choices.push(self.concat()?);
        }
        Ok(if choices.len() == 1 {
            choices.remove(0)
        } else {
            Node::Either(choices)
        })
    }

    fn concat(&mut self) -> Result<Node, String> {
        let mut nodes = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '|' || ch == ')' {
                break;
            }
            let atom = self.atom()?;
            nodes.push(self.repeated(atom)?);
        }
        Ok(match nodes.len() {
            0 => Node::Empty,
            1 => nodes.remove(0),
            _ => Node::Concat(nodes),
        })
    }

    fn atom(&mut self) -> Result<Node, String> {
        let ch = self.peek().expect("concat saw a character");
        self.at += 1;
        Ok(match ch {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '[' => Node::Class(self.class()?),
            '(' => {
                self.depth += 1;
                if self.depth > MAX_NESTING {
                    return Err(self.wrong("groups are nested too deeply"));
                }
                let index = if self.take('?') {
                    if !self.take(':') {
                        return Err(self.wrong(
                            "only (?: ) groups are known; look-around and named groups are not",
                        ));
                    }
                    None
                } else {
                    self.groups += 1;
                    Some(self.groups)
                };
                let inner = self.either()?;
                if !self.take(')') {
                    return Err(self.wrong("a '(' is not closed"));
                }
                self.depth -= 1;
                Node::Group(index, Box::new(inner))
            }
            '*' | '+' | '?' => {
                self.at -= 1;
                return Err(self.wrong(&format!("nothing for '{ch}' to repeat")));
            }
            '\\' => self.escape()?,
            _ => Node::Char(ch),
        })
    }

    fn escape(&mut self) -> Result<Node, String> {
        let Some(ch) = self.peek() else {
            return Err(self.wrong("a '\\' at the end escapes nothing"));
        };
        self.at += 1;
        Ok(match ch {
            'b' => Node::WordEdge(true),
            'B' => Node::WordEdge(false),
            'd' | 'w' | 's' | 'D' | 'W' | 'S' => Node::Class(Class {
                kinds: vec![(ch.to_ascii_lowercase(), ch.is_ascii_lowercase())],
                ..Class::default()
            }),
            _ => Node::Char(self.plain_escape(ch)?),
        })
    }

    fn plain_escape(&mut self, ch: char) -> Result<char, String> {
        match ch {
            'n' => Ok('\n'),
            't' => Ok('\t'),
            'r' => Ok('\r'),
            _ if ch.is_alphanumeric() => {
                self.at -= 1;
                Err(self.wrong(&format!("'\\{ch}' is not known")))
            }
            _ => Ok(ch),
        }
    }

    fn class(&mut self) -> Result<Class, String> {
        let mut class = Class {
            negated: self.take('^'),
            ..Class::default()
        };
        let mut first = true;
        loop {
            let Some(ch) = self.peek() else {
                return Err(self.wrong("a '[' is not closed"));
            };
            self.at += 1;
            // A `]` right after the `[` is itself, as everywhere.
            if ch == ']' && !first {
                return Ok(class);
            }
            first = false;
            let low = if ch == '\\' {
                let Some(escaped) = self.peek() else {
                    return Err(self.wrong("a '[' is not closed"));
                };
                self.at += 1;
                if "dwsDWS".contains(escaped) {
                    class
                        .kinds
                        .push((escaped.to_ascii_lowercase(), escaped.is_ascii_lowercase()));
                    continue;
                }
                self.plain_escape(escaped)?
            } else {
                ch
            };
            let is_range = self.peek() == Some('-')
                && self.chars.get(self.at + 1).is_some_and(|next| *next != ']');
            if !is_range {
                class.ranges.push((low, low));
                continue;
            }
            self.at += 1;
            let mut high = self.peek().expect("a character after '-'");
            self.at += 1;
            if high == '\\' {
                let Some(escaped) = self.peek() else {
                    return Err(self.wrong("a '[' is not closed"));
                };
                self.at += 1;
                high = self.plain_escape(escaped)?;
            }
            if high < low {
                return Err(self.wrong(&format!("the range {low}-{high} runs backwards")));
            }
            class.ranges.push((low, high));
        }
    }

    fn repeated(&mut self, node: Node) -> Result<Node, String> {
        let (min, max) = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => match self.counts()? {
                Some(counts) => counts,
                None => return Ok(node),
            },
            _ => return Ok(node),
        };
        self.at += 1;
        let lazy = self.take('?');
        if matches!(self.peek(), Some('*' | '+')) {
            return Err(self.wrong("a repeat of a repeat; group it, as in (?:a+)*"));
        }
        // Repeating nothing any number of times is doing it once.
        if max.is_none()
            && matches!(
                node,
                Node::Empty | Node::Start | Node::End | Node::WordEdge(_)
            )
        {
            return Ok(node);
        }
        Ok(Node::Repeat {
            node: Box::new(node),
            min,
            max,
            lazy,
        })
    }

    /// `{n}`, `{n,}`, or `{n,m}`, leaving the place at the `}`. A `{` that is
    /// none of them is itself, and taken as the next character.
    fn counts(&mut self) -> Result<Option<(usize, Option<usize>)>, String> {
        let start = self.at;
        let end = self.chars[start..].iter().position(|ch| *ch == '}');
        let inside = end.map(|end| {
            self.chars[start + 1..start + end]
                .iter()
                .collect::<String>()
        });
        let parsed = inside.as_deref().and_then(|inside| {
            let number = |text: &str| text.parse::<usize>().ok();
            match inside.split_once(',') {
                None => number(inside).map(|n| (n, Some(n))),
                Some((min, "")) => number(min).map(|n| (n, None)),
                Some((min, max)) => Some((number(min)?, Some(number(max)?))),
            }
        });
        let Some((min, max)) = parsed else {
            return Ok(None);
        };
        if min > MAX_REPEAT || max.is_some_and(|max| max > MAX_REPEAT) {
            return Err(self.wrong(&format!("a repeat goes up to {MAX_REPEAT}")));
        }
        if max.is_some_and(|max| max < min) {
            return Err(self.wrong("a repeat's most is less than its least"));
        }
        self.at = start + end.expect("it parsed");
        Ok(Some((min, max)))
    }
}
