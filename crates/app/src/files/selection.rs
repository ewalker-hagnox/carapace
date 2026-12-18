//! The selected entries of a pane, by path. `primary` is the last clicked or moved-to entry
//! (keyboard moves start there); `anchor` is where a Shift range starts.

#[derive(Debug, Default, Clone)]
pub struct Selection {
    paths: Vec<String>,
    primary: Option<String>,
    anchor: Option<String>,
}

impl Selection {
    #[cfg(test)]
    pub fn paths(&self) -> &[String] {
        &self.paths
    }

    pub fn primary(&self) -> Option<&str> {
        self.primary.as_deref()
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn has(&self, path: &str) -> bool {
        self.paths.iter().any(|p| p == path)
    }

    pub fn select(&mut self, path: &str) {
        self.paths = vec![path.to_owned()];
        self.primary = Some(path.to_owned());
        self.anchor = Some(path.to_owned());
    }

    /// Moves the primary to an already selected path; the selection stays.
    pub fn focus(&mut self, path: &str) {
        if self.has(path) {
            self.primary = Some(path.to_owned());
        }
    }

    pub fn toggle(&mut self, path: &str) {
        if self.has(path) {
            self.paths.retain(|p| p != path);
        } else {
            self.paths.push(path.to_owned());
        }
        self.primary = Some(path.to_owned());
        self.anchor = Some(path.to_owned());
    }

    /// Selects from the anchor to `path` in display order; the anchor stays.
    pub fn range(&mut self, ordered: &[&str], path: &str) {
        let to = ordered.iter().position(|p| *p == path);
        let from = self
            .anchor
            .as_deref()
            .and_then(|a| ordered.iter().position(|p| *p == a));
        let (Some(to), Some(from)) = (to, from) else {
            self.select(path);
            return;
        };
        let (start, end) = if from <= to { (from, to) } else { (to, from) };
        self.paths = ordered[start..=end]
            .iter()
            .map(|p| (*p).to_owned())
            .collect();
        self.primary = Some(path.to_owned());
    }

    pub fn select_all(&mut self, ordered: &[&str]) {
        self.paths = ordered.iter().map(|p| (*p).to_owned()).collect();
        if !self
            .primary
            .as_deref()
            .is_some_and(|p| ordered.contains(&p))
        {
            self.primary = ordered.first().map(|p| (*p).to_owned());
        }
        self.anchor = self.primary.clone();
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Drops paths that are no longer listed.
    pub fn retain(&mut self, listed: &[&str]) {
        self.paths.retain(|p| listed.contains(&p.as_str()));
        if self
            .primary
            .as_deref()
            .is_some_and(|p| !listed.contains(&p))
        {
            self.primary = self.paths.last().cloned();
        }
        if self.anchor.as_deref().is_some_and(|a| !listed.contains(&a)) {
            self.anchor = self.primary.clone();
        }
    }

    /// The selected paths in display order.
    pub fn in_order<'a>(&self, ordered: &[&'a str]) -> Vec<&'a str> {
        ordered.iter().copied().filter(|p| self.has(p)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: [&str; 5] = ["/a", "/b", "/c", "/d", "/e"];

    #[test]
    fn click_selects_one() {
        let mut s = Selection::default();
        s.select("/b");
        s.select("/c");
        assert_eq!(s.paths(), ["/c"]);
        assert_eq!(s.primary(), Some("/c"));
    }

    #[test]
    fn ctrl_click_toggles() {
        let mut s = Selection::default();
        s.select("/a");
        s.toggle("/c");
        assert_eq!(s.paths(), ["/a", "/c"]);
        s.toggle("/a");
        assert_eq!(s.paths(), ["/c"]);
        assert_eq!(s.primary(), Some("/a"));
    }

    #[test]
    fn shift_click_extends_from_the_anchor_both_ways() {
        let mut s = Selection::default();
        s.select("/b");
        s.range(&ROWS, "/d");
        assert_eq!(s.paths(), ["/b", "/c", "/d"]);
        s.range(&ROWS, "/a");
        assert_eq!(s.paths(), ["/a", "/b"]);
        assert_eq!(s.primary(), Some("/a"));
    }

    #[test]
    fn range_without_anchor_selects_the_target() {
        let mut s = Selection::default();
        s.range(&ROWS, "/c");
        assert_eq!(s.paths(), ["/c"]);
    }

    #[test]
    fn select_all_keeps_a_listed_primary() {
        let mut s = Selection::default();
        s.select("/c");
        s.select_all(&ROWS);
        assert_eq!(s.len(), 5);
        assert_eq!(s.primary(), Some("/c"));
        let mut s = Selection::default();
        s.select_all(&ROWS);
        assert_eq!(s.primary(), Some("/a"));
    }

    #[test]
    fn retain_drops_paths_no_longer_listed() {
        let mut s = Selection::default();
        s.select_all(&ROWS);
        s.focus("/e");
        s.retain(&["/a", "/b"]);
        assert_eq!(s.paths(), ["/a", "/b"]);
        assert_eq!(s.primary(), Some("/b"));
    }

    #[test]
    fn in_order_follows_the_display() {
        let mut s = Selection::default();
        s.select("/d");
        s.toggle("/a");
        assert_eq!(s.in_order(&ROWS), ["/a", "/d"]);
    }
}
