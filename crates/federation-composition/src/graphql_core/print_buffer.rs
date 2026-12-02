//! The buffer both printers write into: graphql-js `print` ([`super::printer`]) and the
//! library's supergraph printer (`crate::graphql::printer`). Their node rules differ, but they
//! combine printed parts the same way: graphql-js's `join`, `wrap`, `block` and `indent`, which
//! build a string per node and copy it into its parent's. Here everything is appended to one
//! buffer instead, with the same output:
//! - `indent` is applied as the text is written: every `"\n"` written inside `level` blocks is
//!   followed by `level` times two spaces, which is what the nested `str.replace("\n", "\n  ")`
//!   calls produce;
//! - `join` drops empty parts and `wrap` drops its `start`/`end` around an empty string: the
//!   separator or `start` is written, then removed again if the part wrote nothing;
//! - a line measured for its length (`printArgs`, a long list or object value) is measured
//!   without the indentation the buffer added, and is laid out again over several lines by
//!   copying its items, never by printing them again: nested values each re-printed would double
//!   the work at every level.

use super::ast::{AsNodeRef, NodeRef};
use super::js::js_len;

/// The output, the number of blocks the text being written is inside, and the items of the lines
/// being measured.
#[derive(Debug, Default)]
pub(crate) struct PrintBuffer {
    pub(crate) out: String,
    pub(crate) level: usize,
    /// Where each item of the lines being measured starts and ends in `out`; a stack, as lines
    /// nest (a list value in an argument list).
    spans: Vec<(usize, usize)>,
    /// The items of the line being laid out again.
    scratch: String,
}

impl PrintBuffer {
    /// A buffer that appends to `out`.
    pub(crate) fn new(out: String) -> Self {
        PrintBuffer {
            out,
            ..PrintBuffer::default()
        }
    }

    /// Appends `s`, indenting every line break by the current level.
    pub(crate) fn push(&mut self, s: &str) {
        push(&mut self.out, self.level, s);
    }

    /// Appends the text `build` writes, indenting its line breaks by the current level.
    pub(crate) fn push_built(&mut self, build: impl FnOnce(&mut String)) {
        let mut text = std::mem::take(&mut self.scratch);
        text.clear();
        build(&mut text);
        push(&mut self.out, self.level, &text);
        self.scratch = text;
    }

    /// The length of the text written since `from`, in UTF-16 code units as JavaScript's
    /// `length`, without the indentation this buffer added after its line breaks.
    pub(crate) fn line_length(&self, from: usize) -> usize {
        let line = &self.out[from..];
        let length = if line.is_ascii() { line.len() } else { js_len(line) };
        length - line.bytes().filter(|b| *b == b'\n').count() * 2 * self.level
    }

    /// Whether an item recorded since `first` contains a line break.
    pub(crate) fn items_break_lines(&self, first: usize) -> bool {
        match (self.spans.get(first), self.spans.last()) {
            (Some(&(start, _)), Some(&(_, end))) => self.out[start..end].contains('\n'),
            _ => false,
        }
    }

    /// Forgets the items recorded since `first`.
    pub(crate) fn end_items(&mut self, first: usize) {
        self.spans.truncate(first);
    }

    /// Replaces the text written since `line_start` with `open`, the items recorded since `first`
    /// joined by line breaks, and `close`; with `indent`, the items are one level deeper
    /// (`open + indent(items.join("\n")) + close`). Forgets the items.
    pub(crate) fn relayout(&mut self, first: usize, line_start: usize, open: &str, close: &str, indent: bool) {
        let PrintBuffer {
            out,
            level,
            spans,
            scratch,
        } = self;
        let items = &spans[first..];
        let base = items.first().map_or(line_start, |&(start, _)| start);
        let end = items.last().map_or(line_start, |&(_, end)| end);
        scratch.clear();
        scratch.push_str(&out[base..end]);
        out.truncate(line_start);

        push(out, *level, open);
        let item_level = *level + usize::from(indent);
        if indent {
            out.push_str("  ");
        }
        for (index, &(start, end)) in items.iter().enumerate() {
            if index > 0 {
                line_break(out, item_level);
            }
            let item = &scratch[start - base..end - base];
            if indent {
                // The item's own line breaks already carry `level`; they gain one more.
                for (index, line) in item.split('\n').enumerate() {
                    if index > 0 {
                        out.push_str("\n  ");
                    }
                    out.push_str(line);
                }
            } else {
                out.push_str(item);
            }
        }
        push(out, *level, close);
        spans.truncate(first);
    }
}

fn push(out: &mut String, level: usize, s: &str) {
    if level == 0 || !s.contains('\n') {
        out.push_str(s);
        return;
    }
    for (index, line) in s.split('\n').enumerate() {
        if index > 0 {
            line_break(out, level);
        }
        out.push_str(line);
    }
}

fn line_break(out: &mut String, level: usize) {
    out.push('\n');
    for _ in 0..level {
        out.push_str("  ");
    }
}

/// A printer: how it prints a node, and graphql-js's ways of combining printed parts on top of
/// its [`PrintBuffer`].
pub(crate) trait Print: Sized {
    fn buffer(&mut self) -> &mut PrintBuffer;

    /// Prints one node.
    fn print(&mut self, node: NodeRef<'_>);

    fn push(&mut self, s: &str) {
        self.buffer().push(s);
    }

    fn len(&mut self) -> usize {
        self.buffer().out.len()
    }

    fn truncate(&mut self, at: usize) {
        self.buffer().out.truncate(at);
    }

    fn node<T: AsNodeRef + ?Sized>(&mut self, node: &T) {
        self.print(node.as_node_ref());
    }

    fn optional<T: AsNodeRef>(&mut self, node: &Option<T>) {
        if let Some(node) = node {
            self.node(node);
        }
    }

    /// One part of `join(parts, separator)`: written after `separator` unless it is the first
    /// non-empty part, and removed with its separator when it writes nothing.
    fn part(&mut self, any: &mut bool, separator: &str, write: impl FnOnce(&mut Self)) {
        let mark = self.len();
        if *any {
            self.push(separator);
        }
        let start = self.len();
        write(self);
        if self.len() == start {
            self.truncate(mark);
        } else {
            *any = true;
        }
    }

    /// `join(nodes.map(print), separator)`: the non-empty printed nodes.
    fn join<T: AsNodeRef>(&mut self, nodes: &[T], separator: &str) {
        let mut any = false;
        for node in nodes {
            self.part(&mut any, separator, |p| p.node(node));
        }
    }

    /// `nodes.map(print).join(separator)`: a plain array join, empty strings included.
    fn join_all<T: AsNodeRef>(&mut self, nodes: &[T], separator: &str) {
        for (index, node) in nodes.iter().enumerate() {
            if index > 0 {
                self.push(separator);
            }
            self.node(node);
        }
    }

    /// `wrap(start, maybeString, end = "")`: `""` when `maybeString` is empty.
    fn wrap(&mut self, start: &str, write: impl FnOnce(&mut Self), end: &str) {
        let mark = self.len();
        self.push(start);
        let content = self.len();
        write(self);
        if self.len() == content {
            self.truncate(mark);
        } else {
            self.push(end);
        }
    }

    /// `wrap("", print(description), "\n")`.
    fn description<T: AsNodeRef>(&mut self, description: &Option<T>) {
        if let Some(description) = description {
            self.wrap("", |p| p.node(description), "\n");
        }
    }

    /// `block(nodes.map(print))`: `wrap("{\n", indent(join(nodes, "\n")), "\n}")`, where
    /// `indent(str)` is `wrap("  ", str.replace("\n", "\n  "))`.
    fn block<T: AsNodeRef>(&mut self, nodes: &[T]) {
        let mark = self.len();
        self.push("{\n");
        self.buffer().out.push_str("  ");
        let content = self.len();
        self.buffer().level += 1;
        self.join(nodes, "\n");
        self.buffer().level -= 1;
        if self.len() == content {
            self.truncate(mark);
        } else {
            self.push("\n}");
        }
    }

    /// Writes `nodes` joined by `separator` (dropping empty ones unless `keep_empty`) and records
    /// each one's span for [`PrintBuffer::relayout`]; returns the first span's index and whether
    /// anything was written.
    fn items<T: AsNodeRef>(&mut self, nodes: &[T], separator: &str, keep_empty: bool) -> (usize, bool) {
        let first = self.buffer().spans.len();
        let mut any = false;
        for node in nodes {
            let mark = self.len();
            if any || (keep_empty && self.buffer().spans.len() > first) {
                self.push(separator);
            }
            let start = self.len();
            self.node(node);
            let end = self.len();
            if end == start && !keep_empty {
                self.truncate(mark);
            } else {
                any |= end > start;
                self.buffer().spans.push((start, end));
            }
        }
        (first, self.buffer().spans.len() > first)
    }
}
