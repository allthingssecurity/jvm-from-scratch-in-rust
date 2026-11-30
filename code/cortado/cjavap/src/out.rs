//! A line writer that lays text out the way javap's does
//! (com.sun.tools.javap.BasicWriter.LineWriter in the JDK): indentation in
//! steps of 2, comments at column 40, spaces held back until something
//! follows them, so no line ends in a space.
const INDENT_WIDTH: usize = 2;
const TAB_COLUMN: usize = 40;

#[derive(Default)]
pub struct Out {
    text: String,
    line: String,
    /// Length of `line` in UTF-16 units, as Java counts it for `tab`.
    line_len: usize,
    pending_spaces: usize,
    indent: usize,
    pending_newline: bool,
}

impl Out {
    pub fn print(&mut self, s: &str) {
        if self.pending_newline {
            self.println();
            self.pending_newline = false;
        }
        for c in s.chars() {
            match c {
                ' ' => self.pending_spaces += 1,
                '\n' => self.println(),
                _ => {
                    if self.line.is_empty() {
                        self.pending_spaces += self.indent * INDENT_WIDTH;
                    }
                    for _ in 0..self.pending_spaces {
                        self.line.push(' ');
                    }
                    self.line_len += self.pending_spaces + c.len_utf16();
                    self.pending_spaces = 0;
                    self.line.push(c);
                }
            }
        }
    }

    pub fn println(&mut self) {
        // Spaces nothing followed are dropped.
        self.pending_spaces = 0;
        self.text.push_str(&self.line);
        self.text.push('\n');
        self.line.clear();
        self.line_len = 0;
    }

    pub fn line(&mut self, s: &str) {
        self.print(s);
        self.println();
    }

    pub fn indent(&mut self, delta: isize) {
        self.indent = self.indent.saturating_add_signed(delta);
    }

    /// Moves to the comment column, or one space on if past it.
    pub fn tab(&mut self) {
        let col = self.indent * INDENT_WIDTH + TAB_COLUMN;
        self.pending_spaces += if col <= self.line_len {
            1
        } else {
            col - self.line_len
        };
    }

    pub fn set_pending_newline(&mut self, b: bool) {
        self.pending_newline = b;
    }

    pub fn take(&mut self) -> String {
        std::mem::take(&mut self.text)
    }
}
