//! The headings selected in the Navigation pane, by their index in the page: a click goes to a
//! heading, Ctrl+click adds one or takes it away, Shift+click takes the range, as in Explorer.

use std::collections::BTreeSet;

#[derive(Debug, Default)]
pub struct HeadingSelection {
    selected: BTreeSet<usize>,
    /// The last heading clicked, where a range starts.
    anchor: Option<usize>,
}

impl HeadingSelection {
    pub fn contains(&self, index: usize) -> bool {
        self.selected.contains(&index)
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.selected.iter().copied()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// A click on the heading at `index`. `current` is the heading the cursor is under, and
    /// `visible` the headings shown, in order. Whether to go to the heading.
    pub fn click(
        &mut self,
        index: usize,
        ctrl: bool,
        shift: bool,
        current: Option<usize>,
        visible: &[usize],
    ) -> bool {
        if shift {
            let anchor = self
                .anchor
                .or(current)
                .filter(|anchor| visible.contains(anchor))
                .unwrap_or(index);
            if !ctrl {
                self.selected.clear();
            }
            let range = anchor.min(index)..=anchor.max(index);
            self.selected.extend(
                visible
                    .iter()
                    .copied()
                    .filter(|shown| range.contains(shown)),
            );
            self.anchor = Some(anchor);
            return false;
        }
        if ctrl {
            // The heading clicked just before, still shown as the current one, counts as the
            // first of the selection.
            if self.selected.is_empty()
                && let Some(anchor) = self.anchor
                && anchor != index
                && Some(anchor) == current
            {
                self.selected.insert(anchor);
            }
            if !self.selected.remove(&index) {
                self.selected.insert(index);
            }
            self.anchor = (!self.selected.is_empty()).then_some(index);
            return false;
        }
        self.selected.clear();
        self.anchor = Some(index);
        true
    }

    /// The menu was asked for on the heading at `index`: it is for the selection if the heading
    /// is part of it, or else for that heading alone.
    pub fn menu(&mut self, index: usize) {
        if !self.contains(index) {
            self.selected = BTreeSet::from([index]);
            self.anchor = Some(index);
        }
    }

    /// Headings hidden under a collapsed one are no longer selected: a change to them would
    /// not be seen.
    pub fn keep_visible(&mut self, visible: &[usize]) {
        self.selected.retain(|index| visible.contains(index));
        self.anchor = self.anchor.filter(|anchor| visible.contains(anchor));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [usize; 5] = [0, 1, 2, 3, 4];

    fn selected(selection: &HeadingSelection) -> Vec<usize> {
        selection.iter().collect()
    }

    #[test]
    fn a_click_goes_to_the_heading_and_ends_the_selection() {
        let mut selection = HeadingSelection::default();
        assert!(!selection.click(1, true, false, Some(0), &ALL));
        assert_eq!(selected(&selection), [1]);
        assert!(selection.click(2, false, false, Some(0), &ALL));
        assert!(selection.is_empty());
    }

    #[test]
    fn ctrl_click_adds_to_the_heading_just_clicked() {
        let mut selection = HeadingSelection::default();
        selection.click(1, false, false, Some(0), &ALL);
        selection.click(3, true, false, Some(1), &ALL);
        assert_eq!(selected(&selection), [1, 3]);
        selection.click(1, true, false, Some(1), &ALL);
        assert_eq!(selected(&selection), [3]);
        // The cursor has moved on since the click.
        let mut selection = HeadingSelection::default();
        selection.click(1, false, false, Some(0), &ALL);
        selection.click(3, true, false, Some(4), &ALL);
        assert_eq!(selected(&selection), [3]);
    }

    #[test]
    fn shift_click_takes_the_headings_shown_in_between() {
        let mut selection = HeadingSelection::default();
        selection.click(3, false, false, Some(0), &ALL);
        assert!(!selection.click(0, false, true, Some(3), &[0, 2, 3, 4]));
        assert_eq!(selected(&selection), [0, 2, 3]);
        // From the same heading again.
        selection.click(4, false, true, Some(3), &[0, 2, 3, 4]);
        assert_eq!(selected(&selection), [3, 4]);
    }

    #[test]
    fn the_menu_keeps_a_selection_it_is_opened_on() {
        let mut selection = HeadingSelection::default();
        selection.click(1, true, false, None, &ALL);
        selection.click(2, true, false, None, &ALL);
        selection.menu(2);
        assert_eq!(selected(&selection), [1, 2]);
        selection.menu(4);
        assert_eq!(selected(&selection), [4]);
    }

    #[test]
    fn hidden_headings_are_not_selected() {
        let mut selection = HeadingSelection::default();
        selection.click(1, true, false, None, &ALL);
        selection.click(2, true, false, None, &ALL);
        selection.keep_visible(&[0, 1, 4]);
        assert_eq!(selected(&selection), [1]);
    }
}
