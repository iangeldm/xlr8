//! Where the cursor is in a page: text, a tag, an attribute or code (SPEC 40).
//!
//! One small scanner reads HTML, Astro, JSX and MDX up to the cursor. It never
//! needs to be right about broken code, only quiet: when it cannot tell, it
//! says [`MarkupContext::Code`], where nothing is offered nor closed.

use std::path::Path;

use super::code_buffer::{CodeBuffer, CursorPos, EditOptions};

/// Lines read before the cursor, and after it to find a closing tag: what is
/// scanned in less than 0.1 ms.
const WINDOW_LINES: usize = 320;

/// Elements without content nor closing tag.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Words of JS after which a `<` opens a tag and a `/` a regular expression.
const BEFORE_VALUE: [&str; 14] = [
    "return", "case", "default", "typeof", "in", "of", "else", "do", "yield", "await", "delete",
    "void", "new", "throw",
];

/// What each byte can be part of, looked up once per byte of the window.
const WORD: u8 = 1;
const NAME: u8 = 2;
const ATTR_END: u8 = 4;
const SPACE: u8 = 8;
const CLASS: [u8; 256] = {
    let mut class = [0; 256];
    let mut i = 0;
    while i < 256 {
        let b = i as u8;
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$') || b >= 0x80 {
            class[i] |= WORD;
        }
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'-' | b'_' | b'$') {
            class[i] |= NAME;
        }
        if b.is_ascii_whitespace() {
            class[i] |= SPACE | ATTR_END;
        }
        if matches!(
            b,
            b'=' | b'>' | b'/' | b'{' | b'}' | b'"' | b'\'' | b'<' | b'`' | b','
        ) {
            class[i] |= ATTR_END;
        }
        i += 1;
    }
    class
};

fn is(b: u8, class: u8) -> bool {
    CLASS[usize::from(b)] & class != 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Html,
    Astro,
    Jsx,
}

impl Dialect {
    pub fn for_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "html" | "htm" => Some(Self::Html),
            "astro" => Some(Self::Astro),
            "tsx" | "jsx" | "mdx" => Some(Self::Jsx),
            _ => None,
        }
    }

    pub fn is_void(name: &str) -> bool {
        (2..=6).contains(&name.len()) && VOID.iter().any(|v| v.eq_ignore_ascii_case(name))
    }
}

/// Types `ch` in the file at `path`, with the closing tag it brings when
/// `close_tags`, as one undo step.
pub fn type_char(
    buf: &mut CodeBuffer,
    ch: char,
    path: &Path,
    opts: EditOptions,
    close_tags: bool,
) -> Option<usize> {
    close_tags
        .then(|| type_with_close(buf, ch, path))
        .flatten()
        .or_else(|| buf.type_char(ch, opts))
}

/// `None` when `ch` is a character like any other.
fn type_with_close(buf: &mut CodeBuffer, ch: char, path: &Path) -> Option<usize> {
    if !matches!(ch, '>' | '/') || buf.selection().is_some() {
        return None;
    }
    let window = Window::around(&buf.lines, buf.cursor, path)?;
    if ch == '>' {
        let close = window.close_for_gt()?;
        return Some(buf.insert_around(">", &close));
    }
    let name = window.close_for_slash()?;
    Some(buf.insert_around(&format!("/{name}"), ""))
}

/// `Enter`: a line of its own between an opening tag and its closing one.
pub fn insert_newline(buf: &mut CodeBuffer, path: &Path, opts: EditOptions) -> usize {
    let between = buf.selection().is_none()
        && Window::around(&buf.lines, buf.cursor, path).is_some_and(|w| w.between_tags());
    if between {
        buf.insert_newline_between_tags(opts)
    } else {
        buf.insert_newline(opts)
    }
}

/// What the cursor is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkupContext<'a> {
    /// Not markup: code, frontmatter, script, style, string or comment.
    Code,
    Text,
    TagName {
        closing: bool,
    },
    AttrName {
        tag: &'a str,
    },
    AttrValue {
        tag: &'a str,
        attr: &'a str,
    },
}

/// The text around the cursor, ready to scan.
pub struct Window {
    text: String,
    cursor: usize,
    dialect: Dialect,
    mdx: bool,
    /// Whether it starts where the file does.
    from_start: bool,
}

/// What a scan up to the cursor found.
pub struct Place<'a> {
    pub context: MarkupContext<'a>,
    scan: Scan<'a>,
}

impl Window {
    /// `None` for a file without markup.
    pub fn around(lines: &[String], pos: CursorPos, path: &Path) -> Option<Self> {
        Self::read(lines, pos, path, WINDOW_LINES)
    }

    /// Only up to the line of the cursor: enough for [`Self::place`].
    pub fn before(lines: &[String], pos: CursorPos, path: &Path) -> Option<Self> {
        Self::read(lines, pos, path, 0)
    }

    fn read(lines: &[String], pos: CursorPos, path: &Path, after: usize) -> Option<Self> {
        let dialect = Dialect::for_path(path)?;
        let line = pos.line.min(lines.len().checked_sub(1)?);
        let first = line.saturating_sub(WINDOW_LINES);
        let last = (line + after).min(lines.len() - 1);
        let mut text = String::new();
        let mut cursor = 0;
        for (i, content) in lines[first..=last].iter().enumerate() {
            if first + i == line {
                cursor = text.len() + pos.byte_col.min(content.len());
            }
            text.push_str(content);
            text.push('\n');
        }
        text.is_char_boundary(cursor).then_some(Self {
            text,
            cursor,
            dialect,
            mdx: path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mdx")),
            from_start: first == 0,
        })
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub fn place(&self) -> Place<'_> {
        let mut scan = Scan::new(self);
        let context = match scan.run() {
            Some(context) => context,
            None => match scan.frames.last() {
                Some(Frame::Markup { .. }) => MarkupContext::Text,
                Some(Frame::Tag { name, .. }) => MarkupContext::AttrName { tag: name },
                _ => MarkupContext::Code,
            },
        };
        Place { context, scan }
    }

    fn after_cursor(&self) -> &str {
        &self.text[self.cursor..]
    }

    fn before_cursor(&self) -> &str {
        &self.text[..self.cursor]
    }

    /// What to add after a `>` typed at the cursor: the closing tag, unless
    /// the element has none or already has it.
    pub fn close_for_gt(&self) -> Option<String> {
        let place = self.place();
        let name = place.opened_tag()?;
        if self.before_cursor().ends_with('/') || (name.is_empty() && self.dialect == Dialect::Html)
        {
            return None;
        }
        if Dialect::is_void(name) || place.has_close_after(name) {
            return None;
        }
        Some(format!("</{name}>"))
    }

    /// What to add after the `/` of a `</` typed at the cursor: the name of the
    /// nearest open tag.
    pub fn close_for_slash(&self) -> Option<String> {
        if !self.before_cursor().ends_with('<') {
            return None;
        }
        let place = self.place();
        if place.context != (MarkupContext::TagName { closing: false }) {
            return None;
        }
        let name = place.scan.open.last()?;
        let has_end = self.after_cursor().starts_with('>');
        Some(format!("{name}{}", if has_end { "" } else { ">" }))
    }

    /// Whether the cursor is between an opening tag and its closing one.
    pub fn between_tags(&self) -> bool {
        let Some(after) = self.after_cursor().strip_prefix("</") else {
            return false;
        };
        if !self.before_cursor().ends_with('>') {
            return false;
        }
        let place = self.place();
        place.context == MarkupContext::Text
            && place.scan.opened_at == Some(self.cursor)
            && place
                .scan
                .open
                .last()
                .is_some_and(|name| after[..name_len(after)] == **name)
    }
}

impl<'a> Place<'a> {
    /// The tag a `>` typed at the cursor would open; empty for a fragment.
    fn opened_tag(&self) -> Option<&'a str> {
        match self.context {
            MarkupContext::TagName { closing: false } => Some(self.scan.partial_name),
            MarkupContext::AttrName { tag } => Some(tag),
            // `<a href=x>`: only quotes keep a `>` inside.
            MarkupContext::AttrValue { tag, .. } if !self.scan.in_quotes => Some(tag),
            _ => None,
        }
    }

    /// Whether the text after the cursor closes `name` once more than the open
    /// tags around it need.
    fn has_close_after(&self, name: &'a str) -> bool {
        let mut scan = self.scan.clone();
        let around = scan.open.iter().filter(|n| **n == name).count();
        if !matches!(scan.frames.last(), Some(Frame::Tag { .. })) {
            let in_js = matches!(scan.frames.last(), Some(Frame::Js { .. }));
            scan.frames.push(Frame::Tag { name, in_js });
        }
        scan.i = scan.end;
        scan.end = scan.text.len();
        scan.open_tag(name);
        scan.closed.clear();
        scan.outer = scan.open.len();
        scan.run();
        scan.closed.iter().filter(|n| **n == name).count() > around
    }
}

#[derive(Debug, Clone, Copy)]
enum Frame<'a> {
    /// Code between braces, or the whole file.
    Js {
        depth: u32,
        frontmatter: bool,
    },
    /// Content of elements; the ones from `base` on belong to it.
    Markup {
        base: usize,
    },
    /// Inside `<name …`.
    Tag {
        name: &'a str,
        in_js: bool,
    },
    Template,
    /// The content of `<script>` or `<style>`.
    Raw {
        name: &'a str,
    },
}

#[derive(Clone)]
struct Scan<'a> {
    text: &'a str,
    i: usize,
    end: usize,
    dialect: Dialect,
    mdx: bool,
    frames: Vec<Frame<'a>>,
    /// Elements open at `i`, outermost first.
    open: Vec<&'a str>,
    /// End of the last opening tag.
    opened_at: Option<usize>,
    /// Closing tags of the elements before `outer`, or of none.
    closed: Vec<&'a str>,
    outer: usize,
    /// Whether the last thing read of JS was a value: a `<` compares it.
    after_value: bool,
    /// The tag name cut by the end.
    partial_name: &'a str,
    /// Whether the end cut an attribute value in quotes.
    in_quotes: bool,
}

type Stop<'a> = Option<MarkupContext<'a>>;

impl<'a> Scan<'a> {
    fn new(window: &'a Window) -> Self {
        let text = window.text.as_str();
        let markup = Frame::Markup { base: 0 };
        let js = |frontmatter| Frame::Js {
            depth: 0,
            frontmatter,
        };
        let before = window.before_cursor();
        let (first, i) = match window.dialect {
            Dialect::Jsx if !window.mdx => (js(false), 0),
            Dialect::Astro if window.from_start && text.starts_with("---") => (js(true), 3),
            _ if window.from_start || window.mdx => (markup, 0),
            // Far from the start: from the end of the frontmatter, or the
            // first line above that looks like markup.
            _ => match before
                .find("\n---\n")
                .map(|at| at + 5)
                .or_else(|| first_markup_line(&before[..before.rfind('\n').unwrap_or(0)]))
            {
                Some(at) => (markup, at),
                None => (js(false), window.cursor),
            },
        };
        Self {
            text,
            i,
            end: window.cursor,
            dialect: window.dialect,
            mdx: window.mdx,
            frames: vec![first],
            open: Vec::new(),
            opened_at: None,
            closed: Vec::new(),
            outer: 0,
            after_value: false,
            partial_name: "",
            in_quotes: false,
        }
    }

    /// Reads up to the end. Returns where it stopped if that is inside
    /// something the frames do not tell.
    fn run(&mut self) -> Stop<'a> {
        while self.i < self.end {
            let stop = match *self.frames.last()? {
                Frame::Js { frontmatter, .. } => self.js(frontmatter),
                Frame::Markup { .. } => self.markup(),
                Frame::Tag { name, in_js } => self.tag(name, in_js),
                Frame::Template => self.template(),
                Frame::Raw { name } => self.raw(name),
            };
            if stop.is_some() {
                self.i = self.end;
                return stop;
            }
        }
        None
    }

    fn rest(&self) -> &'a str {
        &self.text[self.i.min(self.end)..self.end]
    }

    /// Moves past the next `what`; at the end without it, `false`.
    fn skip_past(&mut self, what: &str) -> bool {
        let rest = self.rest();
        // One character is much quicker to find than a string.
        let at = match what.as_bytes() {
            [one] => rest.bytes().position(|b| b == *one),
            _ => rest.find(what),
        };
        match at {
            Some(at) => {
                self.i += at + what.len();
                true
            }
            None => {
                self.i = self.end;
                false
            }
        }
    }

    fn at_line_start(&self) -> bool {
        self.i == 0 || self.text.as_bytes()[self.i - 1] == b'\n'
    }

    // -- Content -----------------------------------------------------------

    fn markup(&mut self) -> Stop<'a> {
        let rest = self.rest();
        if self.mdx && self.frames.len() == 1 && self.at_line_start() {
            if rest.starts_with("import ") || rest.starts_with("export ") {
                return (!self.skip_past("\n")).then_some(MarkupContext::Code);
            }
            if rest.starts_with("```") {
                self.i += 3;
                return (!self.skip_past("\n```")).then_some(MarkupContext::Code);
            }
        }
        match rest.as_bytes()[0] {
            b'<' => return self.angle(false),
            b'{' if self.dialect != Dialect::Html => {
                self.i += 1;
                self.push_js();
            }
            // Not text in JSX: the element was left open.
            b'}' if self.frames.len() > 1 => {
                if let Some(Frame::Markup { base }) = self.frames.pop() {
                    self.open.truncate(base);
                }
                self.after_value = true;
            }
            b'`' if self.mdx => {
                self.i += 1;
                let line = self.rest().split('\n').next().unwrap_or("");
                match line.find('`') {
                    Some(at) => self.i += at + 1,
                    None if line.len() == self.rest().len() => return Some(MarkupContext::Code),
                    None => {}
                }
            }
            _ => {
                let mdx = self.mdx;
                let special =
                    |b: u8| matches!(b, b'<' | b'{' | b'}') || (mdx && matches!(b, b'`' | b'\n'));
                let skip = rest.bytes().skip(1).position(special);
                self.i += skip.map_or(rest.len(), |at| at + 1);
            }
        }
        None
    }

    /// A `<` that is not an operator.
    fn angle(&mut self, in_js: bool) -> Stop<'a> {
        let rest = self.rest();
        if rest.starts_with("<!--") {
            return (!self.skip_past("-->")).then_some(MarkupContext::Code);
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            return (!self.skip_past(">")).then_some(MarkupContext::Code);
        }
        let closing = rest.starts_with("</");
        let after = &rest[1 + usize::from(closing)..];
        let name = &after[..name_len(after)];
        if name.len() == after.len() {
            self.partial_name = name;
            return Some(MarkupContext::TagName { closing });
        }
        if closing {
            if !self.skip_past(">") {
                return Some(MarkupContext::Code);
            }
            self.close(name);
            return None;
        }
        let next = after.as_bytes()[name.len()];
        let fragment = name.is_empty() && next == b'>' && self.dialect != Dialect::Html;
        let generic = in_js && {
            let more = after[name.len()..].trim_start();
            more.starts_with(',') || more.starts_with("extends ") || more == "extends"
        };
        if (name.is_empty() && !fragment) || generic {
            self.i += 1;
            self.after_value = false;
            return None;
        }
        self.i += 1 + name.len();
        self.frames.push(Frame::Tag { name, in_js });
        None
    }

    /// The top frame is the tag of `name` and its `>` comes next.
    fn open_tag(&mut self, name: &'a str) {
        let Some(Frame::Tag { in_js, .. }) = self.frames.pop() else {
            return;
        };
        self.after_value = true;
        if self.dialect != Dialect::Jsx && Dialect::is_void(name) {
            return;
        }
        if in_js {
            let base = self.open.len();
            self.frames.push(Frame::Markup { base });
        }
        self.open.push(name);
        if self.dialect != Dialect::Jsx
            && matches!(name.len(), 5 | 6)
            && ["script", "style"]
                .iter()
                .any(|raw| raw.eq_ignore_ascii_case(name))
        {
            self.frames.push(Frame::Raw { name });
        }
    }

    fn close(&mut self, name: &'a str) {
        let same = |open: &&str| {
            *open == name || (self.dialect == Dialect::Html && open.eq_ignore_ascii_case(name))
        };
        match self.open.iter().rposition(same) {
            Some(at) => {
                if at < self.outer {
                    self.closed.push(name);
                    self.outer = at;
                }
                self.open.truncate(at);
            }
            None => self.closed.push(name),
        }
        if let Some(Frame::Markup { base }) = self.frames.last()
            && self.open.len() <= *base
            && self.frames.len() > 1
        {
            self.frames.pop();
        }
        self.after_value = true;
    }

    // -- Tags --------------------------------------------------------------

    fn tag(&mut self, name: &'a str, in_js: bool) -> Stop<'a> {
        let rest = self.rest();
        match rest.as_bytes()[0] {
            b if b.is_ascii_whitespace() => self.i += spaces(rest),
            b'>' => {
                self.i += 1;
                self.open_tag(name);
                self.opened_at = Some(self.i);
            }
            b'/' if rest.starts_with("/>") => {
                self.i += 2;
                self.frames.pop();
                self.after_value = true;
            }
            b'{' => {
                self.i += 1;
                self.push_js();
            }
            // Never closed: another one starts.
            b'<' => {
                self.frames.pop();
            }
            // `<T, U>(…)` is a generic.
            b',' if in_js => {
                self.frames.pop();
                self.after_value = false;
            }
            b'/' | b'"' | b'\'' | b'=' | b'}' | b',' | b'`' => self.i += 1,
            _ => return self.attribute(name),
        }
        None
    }

    fn attribute(&mut self, tag: &'a str) -> Stop<'a> {
        let rest = self.rest();
        let Some(len) = rest.bytes().position(|b| is(b, ATTR_END)) else {
            return Some(MarkupContext::AttrName { tag });
        };
        let attr = &rest[..len];
        let after = &rest[len..];
        let after = &after[spaces(after)..];
        let Some(value) = after.strip_prefix('=') else {
            self.i += len;
            return None;
        };
        let value = &value[spaces(value)..];
        self.i = self.end - value.len();
        let Some(first) = value.bytes().next() else {
            return Some(MarkupContext::AttrValue { tag, attr });
        };
        match first {
            b'"' | b'\'' => {
                self.i += 1;
                let quote = if first == b'"' { "\"" } else { "'" };
                if !self.skip_past(quote) {
                    self.in_quotes = true;
                    return Some(MarkupContext::AttrValue { tag, attr });
                }
            }
            b'{' => {
                self.i += 1;
                self.push_js();
            }
            b'`' => {
                self.i += 1;
                self.frames.push(Frame::Template);
            }
            b'>' => {}
            _ => match value.find(|c: char| c.is_whitespace() || c == '>') {
                Some(len) => self.i += len,
                None => return Some(MarkupContext::AttrValue { tag, attr }),
            },
        }
        None
    }

    fn raw(&mut self, name: &str) -> Stop<'a> {
        let rest = self.rest();
        let close = rest.match_indices("</").map(|(at, _)| at).find(|at| {
            rest.get(at + 2..at + 2 + name.len())
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        });
        match close {
            Some(at) => {
                self.i += at;
                self.frames.pop();
                self.angle(false)
            }
            None if rest.ends_with("</") || rest.ends_with('<') => {
                self.partial_name = "";
                Some(MarkupContext::TagName {
                    closing: rest.ends_with('/'),
                })
            }
            None => Some(MarkupContext::Code),
        }
    }

    // -- Code --------------------------------------------------------------

    fn push_js(&mut self) {
        self.frames.push(Frame::Js {
            depth: 0,
            frontmatter: false,
        });
        self.after_value = false;
    }

    /// Moves past what only tells whether a value was read: words, spaces and
    /// operators.
    fn plain_js(&mut self) {
        let bytes = &self.text.as_bytes()[..self.end];
        while let Some(&b) = bytes.get(self.i) {
            match b {
                b'\'' | b'"' | b'`' | b'/' | b'{' | b'}' | b'<' | b'-' => return,
                b')' | b']' => self.after_value = true,
                _ if is(b, SPACE) => {}
                _ if is(b, WORD) => {
                    let from = self.i;
                    while bytes.get(self.i + 1).is_some_and(|b| is(*b, WORD)) {
                        self.i += 1;
                    }
                    let word = &self.text[from..=self.i];
                    // Few words are as short and start with one of those letters.
                    self.after_value = !(matches!(word.len(), 2..=7)
                        && matches!(
                            b,
                            b'a' | b'c'..=b'e' | b'i' | b'n' | b'o' | b'r' | b't' | b'v' | b'y'
                        )
                        && BEFORE_VALUE.contains(&word));
                }
                _ => self.after_value = false,
            }
            self.i += 1;
        }
    }

    fn js(&mut self, frontmatter: bool) -> Stop<'a> {
        self.plain_js();
        let rest = self.rest();
        if rest.is_empty() {
            return None;
        }
        if frontmatter && self.at_line_start() && rest.starts_with("---") {
            self.i += 3;
            self.frames.clear();
            self.frames.push(Frame::Markup { base: 0 });
            return None;
        }
        let first = rest.as_bytes()[0];
        match first {
            b'\'' | b'"' => {
                self.i += 1 + string_len(&rest[1..], first);
                self.after_value = true;
            }
            b'`' => {
                self.i += 1;
                self.frames.push(Frame::Template);
            }
            b'/' if rest.starts_with("//") => {
                self.skip_past("\n");
            }
            b'/' if rest.starts_with("/*") => {
                self.skip_past("*/");
            }
            b'/' if !self.after_value => {
                self.i += 1 + regex_len(&rest[1..]);
                self.after_value = true;
            }
            b'{' => {
                self.i += 1;
                self.after_value = false;
                if let Some(Frame::Js { depth, .. }) = self.frames.last_mut() {
                    *depth += 1;
                }
            }
            b'}' => {
                self.i += 1;
                self.after_value = true;
                let nested = self.frames.len() > 1;
                if let Some(Frame::Js { depth, .. }) = self.frames.last_mut() {
                    if *depth > 0 {
                        *depth -= 1;
                    } else if nested {
                        self.frames.pop();
                    }
                }
            }
            b'<' if !self.after_value && !frontmatter => return self.angle(true),
            _ => {
                self.i += 1;
                self.after_value = false;
            }
        }
        None
    }

    fn template(&mut self) -> Stop<'a> {
        let rest = self.rest();
        match rest.find(['`', '\\', '$']) {
            None => self.i = self.end,
            Some(at) => {
                self.i += at + 1;
                match rest.as_bytes()[at] {
                    b'`' => {
                        self.frames.pop();
                        self.after_value = true;
                    }
                    b'\\' => {
                        self.i += rest[at + 1..].chars().next().map_or(0, char::len_utf8);
                    }
                    _ if rest[at + 1..].starts_with('{') => {
                        self.i += 1;
                        self.push_js();
                    }
                    _ => {}
                }
            }
        }
        None
    }
}

/// Bytes of the tag name `text` starts with.
fn name_len(text: &str) -> usize {
    if !text.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '$')) {
        return 0;
    }
    match text.bytes().position(|b| !is(b, NAME)) {
        Some(at) if text.as_bytes()[at] < 0x80 => at,
        None => text.len(),
        // Letters of other alphabets.
        Some(at) => text[at..]
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | ':' | '-' | '_' | '$')))
            .map_or(text.len(), |more| at + more),
    }
}

/// Bytes of white space `text` starts with.
fn spaces(text: &str) -> usize {
    let len = text.bytes().position(|b| !is(b, SPACE));
    len.unwrap_or(text.len())
}

/// Bytes of a string up to its `quote`, or to the end of the line.
fn string_len(text: &str, quote: u8) -> usize {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'\n' => return i,
            b if b == quote => return i + 1,
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

/// Bytes of a regular expression up to its closing `/`, or to the end of the
/// line.
fn regex_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut in_class = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'\n' => return i,
            b'[' => in_class = true,
            b']' => in_class = false,
            b'/' if !in_class => return i + 1,
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

/// Start of the first line of `text` that is a tag.
fn first_markup_line(text: &str) -> Option<usize> {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let mut chars = line.trim_start().chars();
        if chars.next() == Some('<')
            && chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!'))
        {
            return Some(at);
        }
        at += line.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window over `text`, with the cursor at its `|`.
    fn window(file: &str, text: &str) -> Window {
        let at = text.find('|').expect("a cursor");
        let before = &text[..at];
        let line = before.matches('\n').count();
        let byte_col = before.rsplit('\n').next().map_or(0, str::len);
        let lines: Vec<String> = text
            .replacen('|', "", 1)
            .split('\n')
            .map(str::to_owned)
            .collect();
        Window::around(&lines, CursorPos::new(line, byte_col), Path::new(file)).expect("markup")
    }

    fn check(file: &str, cases: &[(&str, MarkupContext)]) {
        for (text, expected) in cases {
            assert_eq!(
                window(file, text).place().context,
                *expected,
                "{file}: {text}"
            );
        }
    }

    use MarkupContext::{AttrName, AttrValue, Code, TagName, Text};
    const NAME: MarkupContext = TagName { closing: false };

    #[test]
    fn html_is_markup_but_its_scripts_styles_and_comments() {
        check(
            "a.html",
            &[
                ("|", Text),
                ("<!doctype html>\n<p>a |b</p>", Text),
                ("<|", NAME),
                ("<di|", NAME),
                ("<div></di|", TagName { closing: true }),
                ("<input |", AttrName { tag: "input" }),
                ("<input\n  ty|", AttrName { tag: "input" }),
                (
                    "<input type=\"te|\">",
                    AttrValue {
                        tag: "input",
                        attr: "type",
                    },
                ),
                (
                    "<a href=x|",
                    AttrValue {
                        tag: "a",
                        attr: "href",
                    },
                ),
                ("<a title=\"a > b\" |", AttrName { tag: "a" }),
                ("<script>if (a <b|", Code),
                ("<style>a { co|", Code),
                ("<style>a {}</style> |", Text),
                ("<!-- <p |", Code),
                ("<!-- a --> |", Text),
                ("a { b |", Text),
                ("1 < 2 |", Text),
            ],
        );
    }

    #[test]
    fn astro_has_a_frontmatter_and_expressions() {
        check(
            "a.astro",
            &[
                ("---\nconst a = <|", Code),
                (
                    "---\nconst a = 1;\n---\n<Layout |",
                    AttrName { tag: "Layout" },
                ),
                ("---\n---\n<p>{na|", Code),
                ("---\n---\n<p>{a.map((x) => <li>|", Text),
                ("---\n---\n<ul>{a.map((x) => <li>{x}</li>)}|", Text),
                ("---\n---\n<ul>{a.map((x) => <li>{x}</li>|", Code),
                ("<div class:list={[|", Code),
                ("<div class:list={[a]} |", AttrName { tag: "div" }),
                ("<script>const a = |", Code),
                ("<style>\n  .a { co|", Code),
            ],
        );
    }

    #[test]
    fn jsx_starts_where_a_value_goes() {
        check(
            "a.tsx",
            &[
                ("const a = b <c|", Code),
                ("return <|", NAME),
                ("return (\n  <di|", NAME),
                ("return <p>don't |", Text),
                ("return <p>{'<b>'}|", Text),
                ("const x = <p>a</p>;\nco|", Code),
                ("useState<str|", Code),
                ("const f = <T,>(x: T) => |", Code),
                ("const f = <T extends U>(x: T) => |", Code),
                ("a && <b |", AttrName { tag: "b" }),
                ("a ? <b/> : <i |", AttrName { tag: "i" }),
                ("<a onClick={() => |", Code),
                ("<a onClick={() => x} |", AttrName { tag: "a" }),
                ("<>|", Text),
                ("<A.B |", AttrName { tag: "A.B" }),
                ("const s = '<p>|", Code),
                ("const s = `<p>${a}<|", Code),
                ("// <p |", Code),
                ("/* <p\n |", Code),
                ("/[<]p/.test(a); <|", NAME),
                ("function A() { return <p>a</p> }\n|", Code),
            ],
        );
    }

    #[test]
    fn mdx_is_text_with_tags() {
        check(
            "a.mdx",
            &[
                ("import A from './a'\n\n# Hi |", Text),
                ("import A |", Code),
                ("# Hi\n<Card |", AttrName { tag: "Card" }),
                ("```\n<p |", Code),
                ("```\n<p\n```\n|", Text),
                ("a `<p |` b", Code),
                ("a `<p` |", Text),
            ],
        );
        assert!(Dialect::for_path(Path::new("a.ts")).is_none());
        assert!(Dialect::for_path(Path::new("a.js")).is_none());
        assert_eq!(Dialect::for_path(Path::new("a.HTM")), Some(Dialect::Html));
    }

    #[test]
    fn far_from_the_start_it_needs_a_tag_to_know() {
        let code = "let a = b;\n".repeat(WINDOW_LINES + 10);
        assert_eq!(
            window("a.html", &format!("<script>\n{code}<p|"))
                .place()
                .context,
            Code
        );
        let list = "<li>a</li>\n".repeat(WINDOW_LINES + 10);
        assert_eq!(
            window("a.html", &format!("<ul>\n{list}|")).place().context,
            Text
        );
        assert_eq!(
            window("a.astro", &format!("---\n{code}---\n<p |"))
                .place()
                .context,
            AttrName { tag: "p" }
        );
    }

    #[test]
    fn the_scan_is_quick_enough_for_every_key() {
        let line = "      <li className=\"item\" onClick={() => go(item.id)}>{item.name}</li>\n";
        let text = format!("return <ul>\n{}|", line.repeat(WINDOW_LINES - 1));
        let w = window("a.tsx", &text);
        // Enough of them for the processor to reach its speed.
        let each = (0..if cfg!(debug_assertions) { 20 } else { 500 })
            .map(|_| {
                let started = std::time::Instant::now();
                assert_eq!(w.place().context, Text);
                started.elapsed()
            })
            .min()
            .unwrap();
        let budget = if cfg!(debug_assertions) { 20_000 } else { 100 };
        assert!(each.as_micros() < budget, "{each:?}");
    }

    #[test]
    fn an_opening_tag_gets_its_closing_one() {
        let close = |file: &str, text: &str| window(file, text).close_for_gt();
        let some = |s: &str| Some(s.to_owned());
        for file in ["a.html", "a.astro"] {
            assert_eq!(close(file, "<h1|"), some("</h1>"));
            assert_eq!(close(file, "<a href=\"x\"|"), some("</a>"));
            assert_eq!(close(file, "<a href=x|"), some("</a>"));
            assert_eq!(close(file, "<script|"), some("</script>"));
            for void in ["img", "br", "input", "meta", "link", "hr"] {
                assert_eq!(close(file, &format!("<{void}|")), None);
            }
            assert_eq!(close(file, "<Comp /|"), None);
            assert_eq!(close(file, "</p|"), None);
            assert_eq!(close(file, "<p title=\"a |\""), None);
            assert_eq!(close(file, "<!-- <p|"), None);
            assert_eq!(close(file, "<script>a = b <c|"), None);
        }
        assert_eq!(close("a.html", "<|"), None);
        for file in ["a.tsx", "a.jsx", "a.mdx", "a.astro"] {
            assert_eq!(close(file, "<|"), some("</>"));
        }
        assert_eq!(close("a.tsx", "return <Card.Title|"), some("</Card.Title>"));
        assert_eq!(close("a.tsx", "return <p onClick={() =|"), None);
        for code in [
            "let a: Array<T|",
            "useState<string|",
            "a < b|",
            "a |",
            "const f = <T,|",
            "const f = <T extends U|",
            "const f = () =|",
        ] {
            assert_eq!(close("a.tsx", code), None, "{code}");
        }
    }

    #[test]
    fn a_tag_that_has_its_closing_one_gets_no_other() {
        let close = |text: &str| window("a.astro", text).close_for_gt();
        assert_eq!(close("<div|</div>"), None);
        assert_eq!(close("<div|\n  <p>a</p>\n</div>"), None);
        // That one is of the outer `div`.
        assert_eq!(close("<div><div|</div>").as_deref(), Some("</div>"));
        assert_eq!(close("<div><div|</div></div>"), None);
        assert_eq!(close("<div|<div>a</div>").as_deref(), Some("</div>"));
        let close = |text: &str| window("a.tsx", text).close_for_gt();
        assert_eq!(close("return <div|</div>;"), None);
        assert_eq!(
            close("return <ul>{a.map(() => <li|)}</ul>;\nconst b = <li>a</li>;").as_deref(),
            Some("</li>")
        );
    }

    #[test]
    fn a_closing_tag_takes_the_name_of_the_nearest_open_one() {
        let slash = |file: &str, text: &str| window(file, text).close_for_slash();
        assert_eq!(slash("a.html", "<div><p>a<br><|").as_deref(), Some("p>"));
        assert_eq!(slash("a.html", "<div><p>a</p><|").as_deref(), Some("div>"));
        assert_eq!(slash("a.html", "<div><|>").as_deref(), Some("div"));
        assert_eq!(slash("a.tsx", "return <><|").as_deref(), Some(">"));
        assert_eq!(slash("a.astro", "<style>a{}<|").as_deref(), Some("style>"));
        assert_eq!(slash("a.html", "a<|"), None);
        assert_eq!(slash("a.tsx", "a <|"), None);
    }

    #[test]
    fn a_closing_tag_is_undone_with_what_was_typed() {
        let path = Path::new("a.tsx");
        let opts = EditOptions::default();
        let mut buf = CodeBuffer::from_str_with_meta("return <h1", None);
        buf.cursor = CursorPos::new(0, 10);
        assert!(type_with_close(&mut buf, '>', path).is_some());
        assert_eq!(buf.lines, ["return <h1></h1>"]);
        assert_eq!(buf.cursor, CursorPos::new(0, 11));
        insert_newline(&mut buf, path, opts);
        assert_eq!(buf.lines, ["return <h1>", "    ", "</h1>"]);
        assert_eq!(buf.cursor, CursorPos::new(1, 4));
        buf.undo();
        buf.undo();
        assert_eq!(buf.lines, ["return <h1"]);
        buf.redo();
        assert_eq!(buf.cursor, CursorPos::new(0, 11));

        let mut buf = CodeBuffer::from_str_with_meta("<ul><li>a<", None);
        buf.cursor = CursorPos::new(0, 10);
        assert!(type_with_close(&mut buf, '/', Path::new("a.html")).is_some());
        assert_eq!(buf.lines, ["<ul><li>a</li>"]);
        assert_eq!(buf.cursor, CursorPos::new(0, 14));
        buf.undo();
        assert_eq!(buf.lines, ["<ul><li>a<"]);
        // With the option off, only what was typed.
        assert!(type_char(&mut buf, '/', Path::new("a.html"), opts, false).is_some());
        assert_eq!(buf.lines, ["<ul><li>a</"]);
        let mut buf = CodeBuffer::from_str_with_meta("<h1", None);
        buf.cursor = CursorPos::new(0, 3);
        type_char(&mut buf, '>', Path::new("a.html"), opts, false);
        assert_eq!(buf.lines, ["<h1>"]);
        // Code types as always.
        assert_eq!(type_with_close(&mut buf, '>', Path::new("a.ts")), None);
    }

    #[test]
    fn enter_knows_it_is_between_two_tags() {
        let between = |text: &str| window("a.tsx", text).between_tags();
        assert!(between("return <div>|</div>"));
        assert!(between("return <div a={() => x}>|</div>"));
        assert!(between("return <>|</>"));
        assert!(!between("return <div>a|</div>"));
        assert!(!between("return <div><b/>|</div>"));
        assert!(!between("return <div></b>|</div>"));
        assert!(!between("a >|</div>"));
    }
}
