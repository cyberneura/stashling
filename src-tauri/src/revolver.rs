//! Clipboard revolver: each hotkey press puts the next (or previous) line on
//! the pasteboard, wrapping around. The first press yields the first line
//! (or the last line when going backwards).

#[derive(Debug, Default)]
pub struct Revolver {
    lines: Vec<String>,
    index: Option<usize>,
}

impl Revolver {
    pub fn start(&mut self, lines: Vec<String>) {
        self.lines = lines;
        self.index = None;
    }

    pub fn stop(&mut self) {
        self.lines.clear();
        self.index = None;
    }

    /// `(current index, line count)` while running.
    pub fn position(&self) -> Option<(Option<usize>, usize)> {
        if self.lines.is_empty() {
            None
        } else {
            Some((self.index, self.lines.len()))
        }
    }

    /// Jumps to `index` (as when a line is clicked in the Tools window).
    pub fn select(&mut self, index: usize) -> Option<String> {
        let line = self.lines.get(index)?.clone();
        self.index = Some(index);
        Some(line)
    }

    pub fn next(&mut self) -> Option<String> {
        let n = self.lines.len();
        if n == 0 {
            return None;
        }
        let i = match self.index {
            None => 0,
            Some(i) => (i + 1) % n,
        };
        self.index = Some(i);
        Some(self.lines[i].clone())
    }

    pub fn prev(&mut self) -> Option<String> {
        let n = self.lines.len();
        if n == 0 {
            return None;
        }
        let i = match self.index {
            None | Some(0) => n - 1,
            Some(i) => i - 1,
        };
        self.index = Some(i);
        Some(self.lines[i].clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revolver(lines: &[&str]) -> Revolver {
        let mut r = Revolver::default();
        r.start(lines.iter().map(|s| s.to_string()).collect());
        r
    }

    #[test]
    fn next_starts_at_first_line_and_wraps() {
        // Arrange
        let mut r = revolver(&["a", "b"]);
        // Act
        let got: Vec<_> = (0..3).map(|_| r.next().unwrap()).collect();
        // Assert
        assert_eq!(got, vec!["a", "b", "a"]);
        assert_eq!(r.position(), Some((Some(0), 2)));
    }

    #[test]
    fn prev_starts_at_last_line_and_wraps() {
        // Arrange
        let mut r = revolver(&["a", "b", "c"]);
        // Act
        let got: Vec<_> = (0..4).map(|_| r.prev().unwrap()).collect();
        // Assert
        assert_eq!(got, vec!["c", "b", "a", "c"]);
    }

    #[test]
    fn select_jumps_and_next_continues_from_there() {
        // Arrange
        let mut r = revolver(&["a", "b", "c"]);
        // Act
        let picked = r.select(1);
        let after = r.next();
        let out_of_range = r.select(9);
        // Assert
        assert_eq!(picked.as_deref(), Some("b"));
        assert_eq!(after.as_deref(), Some("c"));
        assert_eq!(out_of_range, None);
        assert_eq!(r.position(), Some((Some(2), 3)));
    }

    #[test]
    fn stopped_revolver_yields_nothing() {
        // Arrange
        let mut r = revolver(&["a"]);
        r.stop();
        // Act / Assert
        assert_eq!(r.next(), None);
        assert_eq!(r.position(), None);
    }
}
