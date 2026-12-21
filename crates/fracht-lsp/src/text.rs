//! Byte offsets into a document and the line and character positions of the
//! protocol, which count in UTF-16 code units unless the client agrees to UTF-8.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16,
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf16 => "utf-16",
        }
    }

    fn units(self, c: char) -> usize {
        match self {
            Self::Utf8 => c.len_utf8(),
            Self::Utf16 => c.len_utf16(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

pub struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a str) -> Self {
        let breaks = text.match_indices('\n').map(|(at, _)| at + 1);
        Self { text, starts: std::iter::once(0).chain(breaks).collect() }
    }

    pub fn position(&self, offset: usize, encoding: Encoding) -> Position {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = self.starts.partition_point(|start| *start <= offset).saturating_sub(1);
        let start = self.starts.get(line).copied().unwrap_or(0);
        let character: usize = self.text[start..offset].chars().map(|c| encoding.units(c)).sum();
        Position { line: saturate(line), character: saturate(character) }
    }

    pub fn range(&self, span: &Range<usize>, encoding: Encoding) -> (Position, Position) {
        (self.position(span.start, encoding), self.position(span.end, encoding))
    }

    /// A position past the end of its line is the end of the line, one past
    /// the last line the end of the text, as the protocol asks.
    pub fn offset(&self, position: Position, encoding: Encoding) -> usize {
        let Some(&start) = self.starts.get(position.line as usize) else {
            return self.text.len();
        };
        let line = &self.text[start..];
        let line = match line.find('\n') {
            Some(end) => line[..end].strip_suffix('\r').unwrap_or(&line[..end]),
            None => line,
        };
        let wanted = position.character as usize;
        let mut units = 0;
        for (at, c) in line.char_indices() {
            if units >= wanted {
                return start + at;
            }
            units += encoding.units(c);
        }
        start + line.len()
    }
}

fn saturate(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// The first line, where a problem goes that has no place of its own.
pub fn first_line(text: &str) -> Range<usize> {
    0..text.find('\n').unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_utf16_units_or_bytes() {
        let text = "a = \"ä😀x\"\nb\n";
        let lines = Lines::new(text);
        let x = text.find('x').unwrap();
        assert_eq!(lines.position(x, Encoding::Utf16), Position { line: 0, character: 8 });
        assert_eq!(lines.position(x, Encoding::Utf8), Position { line: 0, character: 11 });
        assert_eq!(lines.offset(Position { line: 0, character: 8 }, Encoding::Utf16), x);
        assert_eq!(lines.offset(Position { line: 0, character: 11 }, Encoding::Utf8), x);
        let b = text.find('b').unwrap();
        assert_eq!(lines.position(b, Encoding::Utf16), Position { line: 1, character: 0 });
        assert_eq!(lines.offset(Position { line: 1, character: 99 }, Encoding::Utf16), b + 1);
        assert_eq!(lines.offset(Position { line: 7, character: 0 }, Encoding::Utf16), text.len());
        assert_eq!(lines.position(text.len(), Encoding::Utf16), Position { line: 2, character: 0 });
        assert_eq!(lines.position(x - 1, Encoding::Utf8), lines.position(x - 4, Encoding::Utf8));
    }

    #[test]
    fn a_position_past_the_end_of_a_line_is_before_its_carriage_return() {
        let lines = Lines::new("ab\r\ncd\r\n");
        assert_eq!(lines.offset(Position { line: 0, character: 9 }, Encoding::Utf16), 2);
        assert_eq!(lines.offset(Position { line: 1, character: 2 }, Encoding::Utf16), 6);
        assert_eq!(lines.offset(Position { line: 2, character: 0 }, Encoding::Utf16), 8);
    }

    #[test]
    fn first_line_ends_before_its_break() {
        assert_eq!(first_line("[package]\nname"), 0..9);
        assert_eq!(first_line("x"), 0..1);
    }
}
