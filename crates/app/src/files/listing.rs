//! What a pane shows of a listing: order, hidden entries, and the size and date texts.

use std::cmp::Ordering;

use carapace_core::files::{EntryKind, FileEntry};
use chrono::{Local, TimeZone as _};
use gpui_kit::assets::IconName;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Modified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    pub fn flip(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }
}

/// Case-insensitive, with digit runs compared as numbers ("file2" before "file10").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut a = a.chars().peekable();
    let mut b = b.chars().peekable();
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let left = digits(&mut a);
                let right = digits(&mut b);
                let order = left.len().cmp(&right.len()).then_with(|| left.cmp(&right));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// The digit run at the front, without leading zeros.
fn digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut run = String::new();
    while let Some(c) = chars.next_if(char::is_ascii_digit) {
        if !(run.is_empty() && c == '0') {
            run.push(c);
        }
    }
    run
}

/// `None` sorts before any value, as an unknown size or date.
fn cmp_option<T: Ord>(a: Option<T>, b: Option<T>) -> Ordering {
    a.cmp(&b)
}

/// Directories first whatever the direction; ties fall back to the name, ascending.
pub fn compare(a: &FileEntry, b: &FileEntry, key: SortKey, direction: SortDirection) -> Ordering {
    let dirs = (b.kind == EntryKind::Dir).cmp(&(a.kind == EntryKind::Dir));
    if dirs != Ordering::Equal {
        return dirs;
    }
    let primary = match key {
        SortKey::Name => natural_cmp(&a.name, &b.name),
        SortKey::Size => cmp_option(a.size, b.size),
        SortKey::Modified => cmp_option(a.modified, b.modified),
    };
    let primary = match direction {
        SortDirection::Ascending => primary,
        SortDirection::Descending => primary.reverse(),
    };
    if primary != Ordering::Equal || key == SortKey::Name {
        primary
    } else {
        natural_cmp(&a.name, &b.name)
    }
}

/// The entries to show, in display order. Stable: equal entries keep their listing order.
pub fn rows(
    entries: &[FileEntry],
    show_hidden: bool,
    key: SortKey,
    direction: SortDirection,
) -> Vec<FileEntry> {
    let mut rows: Vec<FileEntry> = entries
        .iter()
        .filter(|e| show_hidden || !e.hidden)
        .cloned()
        .collect();
    rows.sort_by(|a, b| compare(a, b, key, direction));
    rows
}

const UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];

/// Binary multiples, one decimal below 10 of a unit: `0 B`, `1.5 KiB`, `12 MiB`.
pub fn format_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit > 0 && value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// Local date and time, minutes precision.
pub fn format_modified(seconds: i64) -> String {
    Local
        .timestamp_opt(seconds, 0)
        .single()
        .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

pub fn kind_icon(kind: EntryKind) -> IconName {
    match kind {
        EntryKind::Dir => IconName::Folder,
        EntryKind::File => IconName::File,
        EntryKind::Symlink => IconName::Link,
        EntryKind::Other => IconName::FileQuestionMark,
    }
}

/// Symlink targets are not resolved: opening one tries to list it.
pub fn is_openable(entry: &FileEntry) -> bool {
    matches!(entry.kind, EntryKind::Dir | EntryKind::Symlink)
}

#[cfg(test)]
pub(crate) fn entry(
    name: &str,
    kind: EntryKind,
    size: Option<u64>,
    modified: Option<i64>,
) -> FileEntry {
    FileEntry {
        name: name.into(),
        path: format!("/d/{name}"),
        kind,
        size,
        modified,
        permissions: None,
        hidden: name.starts_with('.'),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(rows: &[FileEntry]) -> Vec<&str> {
        rows.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn natural_order_ignores_case_and_reads_numbers() {
        let mut names = vec!["file10", "File2", "file1", "a", "B", "file02"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["a", "B", "file1", "File2", "file02", "file10"]);
    }

    #[test]
    fn directories_come_first_in_both_directions() {
        let entries = vec![
            entry("b.txt", EntryKind::File, Some(1), None),
            entry("z", EntryKind::Dir, None, None),
            entry("a.txt", EntryKind::File, Some(5), None),
            entry("c", EntryKind::Dir, None, None),
        ];
        let asc = rows(&entries, true, SortKey::Name, SortDirection::Ascending);
        assert_eq!(names(&asc), ["c", "z", "a.txt", "b.txt"]);
        let desc = rows(&entries, true, SortKey::Name, SortDirection::Descending);
        assert_eq!(names(&desc), ["z", "c", "b.txt", "a.txt"]);
    }

    #[test]
    fn size_and_date_ties_fall_back_to_the_name() {
        let entries = vec![
            entry("b", EntryKind::File, Some(1), Some(10)),
            entry("a", EntryKind::File, Some(1), Some(10)),
            entry("c", EntryKind::File, None, None),
            entry("d", EntryKind::File, Some(9), Some(5)),
        ];
        let by_size = rows(&entries, true, SortKey::Size, SortDirection::Ascending);
        assert_eq!(names(&by_size), ["c", "a", "b", "d"]);
        let by_size = rows(&entries, true, SortKey::Size, SortDirection::Descending);
        assert_eq!(names(&by_size), ["d", "a", "b", "c"]);
        let by_date = rows(&entries, true, SortKey::Modified, SortDirection::Descending);
        assert_eq!(names(&by_date), ["a", "b", "d", "c"]);
    }

    #[test]
    fn hidden_entries_are_filtered_unless_shown() {
        let entries = vec![
            entry(".git", EntryKind::Dir, None, None),
            entry("src", EntryKind::Dir, None, None),
        ];
        let hidden = rows(&entries, false, SortKey::Name, SortDirection::Ascending);
        assert_eq!(names(&hidden), ["src"]);
        let shown = rows(&entries, true, SortKey::Name, SortDirection::Ascending);
        assert_eq!(names(&shown), [".git", "src"]);
    }

    #[test]
    fn sizes_use_binary_units() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1536), "1.5 KiB");
        assert_eq!(format_size(10 * 1024), "10 KiB");
        assert_eq!(format_size(5 * 1024 * 1024 * 1024), "5.0 GiB");
    }

    #[test]
    fn dates_have_minute_precision() {
        let text = format_modified(1_700_000_000);
        assert_eq!(text.len(), "2023-11-14 22:13".len());
        assert!(text.starts_with("2023-11-1"));
    }
}
