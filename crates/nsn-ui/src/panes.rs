//! Split-pane layouts: how many panes, where each one sits, which one is next
//! to which, and what a layout becomes when a pane closes.
//!
//! Pure data and geometry, so every rule is tested without a window. Panes of a
//! tab are kept in slot order; the layout says where each slot is.

/// How a tab's area is divided (`docs/00` §2).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PaneLayout {
    /// One pane fills the area.
    Single,
    /// Two panes side by side.
    Horizontal,
    /// Two panes, one above the other.
    Vertical,
    /// Two panes in the top row and one across the bottom.
    TwoPlusOne,
    /// One pane across the top and two in the bottom row.
    OnePlusTwo,
}

/// A direction of keyboard focus movement between panes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// Towards the left edge.
    Left,
    /// Towards the right edge.
    Right,
    /// Towards the top edge.
    Up,
    /// Towards the bottom edge.
    Down,
}

/// A side of a pane: where a dragged tab is dropped to join the split.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edge {
    /// The left half.
    Left,
    /// The right half.
    Right,
    /// The top half.
    Top,
    /// The bottom half.
    Bottom,
}

impl Edge {
    /// Every edge.
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];
}

/// A slot's rectangle in the unit square: the origin and size, each a
/// fraction of the tab's area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

const fn slot(x: f32, y: f32, width: f32, height: f32) -> PaneRect {
    PaneRect {
        x,
        y,
        width,
        height,
    }
}

/// Edges closer than this are the same edge.
const EDGE: f32 = 0.001;

impl PaneLayout {
    /// Every layout, in the order the menus list the splits after `Single`.
    pub const ALL: [Self; 5] = [
        Self::Single,
        Self::Horizontal,
        Self::Vertical,
        Self::TwoPlusOne,
        Self::OnePlusTwo,
    ];

    /// How many panes the layout holds.
    #[must_use]
    pub const fn slots(self) -> usize {
        match self {
            Self::Single => 1,
            Self::Horizontal | Self::Vertical => 2,
            Self::TwoPlusOne | Self::OnePlusTwo => 3,
        }
    }

    /// The stable name used when the layout is saved.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
            Self::TwoPlusOne => "two_plus_one",
            Self::OnePlusTwo => "one_plus_two",
        }
    }

    /// The layout a saved name stands for.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|layout| layout.name() == name)
    }

    /// The rectangle of `slot` in the unit square, if the layout has it.
    #[must_use]
    pub fn rect(self, slot: usize) -> Option<PaneRect> {
        self.rects().get(slot).copied()
    }

    /// The layout a tab gets when a new pane is dropped on `edge` of the pane
    /// in `slot`, and the position the new pane takes in the panes' order.
    ///
    /// Only layouts that exist can result, so a split of two side by side takes
    /// a third above or below, and one of two stacked takes it in a row beside
    /// either. A full layout takes no more panes.
    #[must_use]
    pub const fn insert(self, slot: usize, edge: Edge) -> Option<(Self, usize)> {
        match (self, slot, edge) {
            (Self::Single, 0, Edge::Left) => Some((Self::Horizontal, 0)),
            (Self::Single, 0, Edge::Right) => Some((Self::Horizontal, 1)),
            (Self::Single, 0, Edge::Top) => Some((Self::Vertical, 0)),
            (Self::Single, 0, Edge::Bottom) => Some((Self::Vertical, 1)),
            (Self::Horizontal, 0 | 1, Edge::Top) => Some((Self::OnePlusTwo, 0)),
            (Self::Horizontal, 0 | 1, Edge::Bottom) => Some((Self::TwoPlusOne, 2)),
            (Self::Vertical, 0, Edge::Left) => Some((Self::TwoPlusOne, 0)),
            (Self::Vertical, 0, Edge::Right) => Some((Self::TwoPlusOne, 1)),
            (Self::Vertical, 1, Edge::Left) => Some((Self::OnePlusTwo, 1)),
            (Self::Vertical, 1, Edge::Right) => Some((Self::OnePlusTwo, 2)),
            _ => None,
        }
    }

    /// The layout and position a pane added without a chosen edge takes: after
    /// the last pane, in the row or column that has room.
    #[must_use]
    pub const fn append(self) -> Option<(Self, usize)> {
        match self {
            Self::Single => Some((Self::Horizontal, 1)),
            Self::Horizontal => Some((Self::TwoPlusOne, 2)),
            Self::Vertical => Some((Self::OnePlusTwo, 2)),
            Self::TwoPlusOne | Self::OnePlusTwo => None,
        }
    }

    fn rects(self) -> &'static [PaneRect] {
        const SINGLE: [PaneRect; 1] = [slot(0., 0., 1., 1.)];
        const HORIZONTAL: [PaneRect; 2] = [slot(0., 0., 0.5, 1.), slot(0.5, 0., 0.5, 1.)];
        const VERTICAL: [PaneRect; 2] = [slot(0., 0., 1., 0.5), slot(0., 0.5, 1., 0.5)];
        const TWO_PLUS_ONE: [PaneRect; 3] = [
            slot(0., 0., 0.5, 0.5),
            slot(0.5, 0., 0.5, 0.5),
            slot(0., 0.5, 1., 0.5),
        ];
        const ONE_PLUS_TWO: [PaneRect; 3] = [
            slot(0., 0., 1., 0.5),
            slot(0., 0.5, 0.5, 0.5),
            slot(0.5, 0.5, 0.5, 0.5),
        ];
        match self {
            Self::Single => &SINGLE,
            Self::Horizontal => &HORIZONTAL,
            Self::Vertical => &VERTICAL,
            Self::TwoPlusOne => &TWO_PLUS_ONE,
            Self::OnePlusTwo => &ONE_PLUS_TWO,
        }
    }

    /// Whether a tab with `panes` panes can be rearranged into `target`.
    ///
    /// The target must differ, must be a split, and must have room for every
    /// pane: a split never closes a pane.
    #[must_use]
    pub fn can_become(self, panes: usize, target: Self) -> bool {
        target != self && target != Self::Single && target.slots() >= panes
    }

    /// The layout that remains when the pane in `slot` closes.
    ///
    /// The panes that remain keep their order. Closing the bottom pane of a
    /// three-pane layout leaves the two top panes side by side; closing one of
    /// the two in the row leaves the other above or below the single pane.
    #[must_use]
    pub const fn after_close(self, slot: usize) -> Self {
        match (self, slot) {
            (Self::Single | Self::Horizontal | Self::Vertical, _) => Self::Single,
            (Self::TwoPlusOne, 2) | (Self::OnePlusTwo, 0) => Self::Horizontal,
            (Self::TwoPlusOne | Self::OnePlusTwo, _) => Self::Vertical,
        }
    }

    /// The slot next to `from` in `direction`, if there is one.
    ///
    /// A neighbour must lie wholly beyond the edge and share part of the
    /// perpendicular extent. The nearest wins; the larger overlap breaks a tie,
    /// then the earlier slot. Focus does not wrap.
    #[must_use]
    pub fn neighbor(self, from: usize, direction: Direction) -> Option<usize> {
        let rects = self.rects();
        let current = *rects.get(from)?;
        rects
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != from)
            .filter_map(|(index, other)| {
                let (gap, overlap) = match direction {
                    Direction::Right => (
                        other.x - (current.x + current.width),
                        overlap(current.y, current.height, other.y, other.height),
                    ),
                    Direction::Left => (
                        current.x - (other.x + other.width),
                        overlap(current.y, current.height, other.y, other.height),
                    ),
                    Direction::Down => (
                        other.y - (current.y + current.height),
                        overlap(current.x, current.width, other.x, other.width),
                    ),
                    Direction::Up => (
                        current.y - (other.y + other.height),
                        overlap(current.x, current.width, other.x, other.width),
                    ),
                };
                (gap > -EDGE && overlap > EDGE).then_some((index, gap, overlap))
            })
            .min_by(|a, b| {
                a.1.total_cmp(&b.1)
                    .then(b.2.total_cmp(&a.2))
                    .then(a.0.cmp(&b.0))
            })
            .map(|(index, _, _)| index)
    }

    /// The rows of the layout as slot indices, for drawing: each inner list is
    /// one row of panes, left to right, and the rows run top to bottom.
    #[must_use]
    pub const fn rows(self) -> &'static [&'static [usize]] {
        match self {
            Self::Single => &[&[0]],
            Self::Horizontal => &[&[0, 1]],
            Self::Vertical => &[&[0], &[1]],
            Self::TwoPlusOne => &[&[0, 1], &[2]],
            Self::OnePlusTwo => &[&[0], &[1, 2]],
        }
    }
}

fn overlap(start: f32, length: f32, other_start: f32, other_length: f32) -> f32 {
    (start + length).min(other_start + other_length) - start.max(other_start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_counts_names_and_rows_agree_for_every_layout() {
        for layout in PaneLayout::ALL {
            assert_eq!(layout.rects().len(), layout.slots());
            assert_eq!(
                layout.rows().iter().map(|row| row.len()).sum::<usize>(),
                layout.slots()
            );
            assert_eq!(PaneLayout::parse(layout.name()), Some(layout));
        }
        assert_eq!(PaneLayout::parse("diagonal"), None);
    }

    #[test]
    fn slot_rectangles_tile_the_area_without_overlap() {
        for layout in PaneLayout::ALL {
            let rects = layout.rects();
            let area: f32 = rects.iter().map(|rect| rect.width * rect.height).sum();
            assert!((area - 1.0).abs() < EDGE, "{layout:?} covers {area}");
            for (index, first) in rects.iter().enumerate() {
                for second in &rects[index + 1..] {
                    let across = overlap(first.x, first.width, second.x, second.width);
                    let down = overlap(first.y, first.height, second.y, second.height);
                    assert!(across <= EDGE || down <= EDGE, "{layout:?} overlaps");
                }
            }
        }
    }

    #[test]
    fn side_by_side_and_stacked_panes_reach_each_other() {
        let side = PaneLayout::Horizontal;
        assert_eq!(side.neighbor(0, Direction::Right), Some(1));
        assert_eq!(side.neighbor(1, Direction::Left), Some(0));
        assert_eq!(side.neighbor(0, Direction::Left), None);
        assert_eq!(side.neighbor(0, Direction::Up), None);
        assert_eq!(side.neighbor(0, Direction::Down), None);
        let stacked = PaneLayout::Vertical;
        assert_eq!(stacked.neighbor(0, Direction::Down), Some(1));
        assert_eq!(stacked.neighbor(1, Direction::Up), Some(0));
        assert_eq!(stacked.neighbor(1, Direction::Down), None);
        assert_eq!(stacked.neighbor(0, Direction::Right), None);
        assert_eq!(PaneLayout::Single.neighbor(0, Direction::Right), None);
    }

    #[test]
    fn two_plus_one_moves_between_the_row_and_the_wide_pane() {
        let layout = PaneLayout::TwoPlusOne;
        assert_eq!(layout.neighbor(0, Direction::Right), Some(1));
        assert_eq!(layout.neighbor(1, Direction::Left), Some(0));
        assert_eq!(layout.neighbor(0, Direction::Down), Some(2));
        assert_eq!(layout.neighbor(1, Direction::Down), Some(2));
        // The wide pane returns to the earlier of two equally overlapped panes.
        assert_eq!(layout.neighbor(2, Direction::Up), Some(0));
        assert_eq!(layout.neighbor(2, Direction::Left), None);
        assert_eq!(layout.neighbor(1, Direction::Right), None);
    }

    #[test]
    fn one_plus_two_moves_between_the_wide_pane_and_the_row() {
        let layout = PaneLayout::OnePlusTwo;
        assert_eq!(layout.neighbor(0, Direction::Down), Some(1));
        assert_eq!(layout.neighbor(1, Direction::Up), Some(0));
        assert_eq!(layout.neighbor(2, Direction::Up), Some(0));
        assert_eq!(layout.neighbor(1, Direction::Right), Some(2));
        assert_eq!(layout.neighbor(2, Direction::Left), Some(1));
        assert_eq!(layout.neighbor(0, Direction::Up), None);
    }

    #[test]
    fn a_slot_that_does_not_exist_has_no_neighbour() {
        assert_eq!(PaneLayout::Horizontal.neighbor(5, Direction::Left), None);
    }

    #[test]
    fn a_split_never_closes_a_pane_and_never_repeats_itself() {
        use PaneLayout::{Horizontal, OnePlusTwo, Single, TwoPlusOne, Vertical};
        assert!(Single.can_become(1, Horizontal));
        assert!(Single.can_become(1, OnePlusTwo));
        assert!(Horizontal.can_become(2, Vertical));
        assert!(Horizontal.can_become(2, TwoPlusOne));
        assert!(TwoPlusOne.can_become(3, OnePlusTwo));
        assert!(!TwoPlusOne.can_become(3, Horizontal), "would close a pane");
        assert!(!Horizontal.can_become(2, Horizontal), "already that layout");
        assert!(
            !Horizontal.can_become(2, Single),
            "unsplitting is closing panes"
        );
    }

    #[test]
    fn closing_a_pane_leaves_the_layout_the_remaining_panes_form() {
        use PaneLayout::{Horizontal, OnePlusTwo, Single, TwoPlusOne, Vertical};
        assert_eq!(Single.after_close(0), Single);
        assert_eq!(Horizontal.after_close(1), Single);
        assert_eq!(Vertical.after_close(0), Single);
        assert_eq!(TwoPlusOne.after_close(2), Horizontal);
        assert_eq!(TwoPlusOne.after_close(0), Vertical);
        assert_eq!(TwoPlusOne.after_close(1), Vertical);
        assert_eq!(OnePlusTwo.after_close(0), Horizontal);
        assert_eq!(OnePlusTwo.after_close(1), Vertical);
        assert_eq!(OnePlusTwo.after_close(2), Vertical);
    }

    #[test]
    fn a_dropped_pane_takes_only_layouts_that_exist() {
        use PaneLayout::{Horizontal, OnePlusTwo, Single, TwoPlusOne, Vertical};
        assert_eq!(Single.insert(0, Edge::Right), Some((Horizontal, 1)));
        assert_eq!(Single.insert(0, Edge::Left), Some((Horizontal, 0)));
        assert_eq!(Single.insert(0, Edge::Bottom), Some((Vertical, 1)));
        assert_eq!(Single.insert(0, Edge::Top), Some((Vertical, 0)));
        assert_eq!(Horizontal.insert(1, Edge::Bottom), Some((TwoPlusOne, 2)));
        assert_eq!(Horizontal.insert(0, Edge::Top), Some((OnePlusTwo, 0)));
        assert_eq!(Horizontal.insert(0, Edge::Left), None, "no three columns");
        assert_eq!(Vertical.insert(0, Edge::Right), Some((TwoPlusOne, 1)));
        assert_eq!(Vertical.insert(1, Edge::Left), Some((OnePlusTwo, 1)));
        assert_eq!(Vertical.insert(1, Edge::Bottom), None, "no three rows");
        for full in [TwoPlusOne, OnePlusTwo] {
            for slot in 0..3 {
                for edge in Edge::ALL {
                    assert_eq!(full.insert(slot, edge), None);
                }
            }
            assert_eq!(full.append(), None);
        }
        assert_eq!(Single.append(), Some((Horizontal, 1)));
        assert_eq!(Horizontal.append(), Some((TwoPlusOne, 2)));
        assert_eq!(Vertical.append(), Some((OnePlusTwo, 2)));
    }

    #[test]
    fn every_insertion_makes_a_layout_with_one_more_pane_and_a_slot_for_it() {
        for layout in PaneLayout::ALL {
            for slot in 0..layout.slots() {
                for edge in Edge::ALL {
                    if let Some((made, index)) = layout.insert(slot, edge) {
                        assert_eq!(made.slots(), layout.slots() + 1);
                        assert!(made.rect(index).is_some());
                    }
                }
            }
            if let Some((made, index)) = layout.append() {
                assert_eq!(made.slots(), layout.slots() + 1);
                assert!(index < made.slots());
            }
        }
        assert_eq!(PaneLayout::Single.rect(1), None);
    }
}
