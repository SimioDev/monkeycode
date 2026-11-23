
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(u64);

impl PaneId {
    pub fn new(id: u64) -> PaneId {
        PaneId(id)
    }

    pub fn raw(&self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SplitNode {
    Leaf(PaneId),
    Split {
        orientation: Orientation,
        children: Vec<(SplitNode, f32)>,
    },
}

impl SplitNode {
    pub fn split(&mut self, target: PaneId, orientation: Orientation, new_pane: PaneId) -> bool {
        match self {
            SplitNode::Leaf(id) if *id == target => {
                let original = SplitNode::Leaf(*id);
                *self = SplitNode::Split {
                    orientation,
                    children: vec![(original, 0.5), (SplitNode::Leaf(new_pane), 0.5)],
                };
                true
            }
            SplitNode::Leaf(_) => false,
            SplitNode::Split { children, .. } => children
                .iter_mut()
                .any(|(child, _)| child.split(target, orientation, new_pane)),
        }
    }

    pub fn close(self, target: PaneId) -> Option<SplitNode> {
        match self {
            SplitNode::Leaf(id) => {
                if id == target {
                    None
                } else {
                    Some(SplitNode::Leaf(id))
                }
            }
            SplitNode::Split { orientation, children } => {
                let new_children: Vec<(SplitNode, f32)> = children
                    .into_iter()
                    .filter_map(|(child, ratio)| child.close(target).map(|c| (c, ratio)))
                    .collect();
                match new_children.len() {
                    0 => None,
                    1 => Some(new_children.into_iter().next().expect("checked len == 1").0),
                    _ => Some(SplitNode::Split { orientation, children: new_children }),
                }
            }
        }
    }

    pub fn panes(&self) -> Vec<PaneId> {
        match self {
            SplitNode::Leaf(id) => vec![*id],
            SplitNode::Split { children, .. } => {
                children.iter().flat_map(|(child, _)| child.panes()).collect()
            }
        }
    }

    pub fn contains(&self, id: PaneId) -> bool {
        match self {
            SplitNode::Leaf(leaf) => *leaf == id,
            SplitNode::Split { children, .. } => children.iter().any(|(child, _)| child.contains(id)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PixelRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl PixelRect {
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

pub fn inset_rect(rect: PixelRect, padding: f32) -> PixelRect {
    let padding = padding.max(0.0);
    let pad_x = padding.min(rect.width / 2.0);
    let pad_y = padding.min(rect.height / 2.0);
    PixelRect {
        x: rect.x + pad_x,
        y: rect.y + pad_y,
        width: rect.width - 2.0 * pad_x,
        height: rect.height - 2.0 * pad_y,
    }
}

pub fn compute_rects(
    root: &SplitNode,
    rect: PixelRect,
    zoomed: Option<PaneId>,
) -> HashMap<PaneId, PixelRect> {
    if let Some(zoomed_id) = zoomed
        && root.contains(zoomed_id)
    {
        let mut out = HashMap::with_capacity(1);
        out.insert(zoomed_id, rect);
        return out;
    }
    let mut out = HashMap::new();
    collect_rects(root, rect, &mut out);
    out
}

fn collect_rects(node: &SplitNode, rect: PixelRect, out: &mut HashMap<PaneId, PixelRect>) {
    match node {
        SplitNode::Leaf(id) => {
            out.insert(*id, rect);
        }
        SplitNode::Split { orientation, children } => {
            let total_ratio: f32 = children.iter().map(|(_, ratio)| ratio).sum();
            let mut offset = 0.0f32;
            for (child, ratio) in children {
                let fraction = if total_ratio > 0.0 {
                    ratio / total_ratio
                } else {
                    1.0 / children.len() as f32
                };
                let child_rect = match orientation {
                    Orientation::Horizontal => {
                        let height = rect.height * fraction;
                        let child_rect = PixelRect {
                            x: rect.x,
                            y: rect.y + offset,
                            width: rect.width,
                            height,
                        };
                        offset += height;
                        child_rect
                    }
                    Orientation::Vertical => {
                        let width = rect.width * fraction;
                        let child_rect = PixelRect {
                            x: rect.x + offset,
                            y: rect.y,
                            width,
                            height: rect.height,
                        };
                        offset += width;
                        child_rect
                    }
                };
                collect_rects(child, child_rect, out);
            }
        }
    }
}

pub fn navigate(
    rects: &HashMap<PaneId, PixelRect>,
    current: PaneId,
    direction: Direction,
) -> Option<PaneId> {
    let current_rect = rects.get(&current)?;
    let current_center = current_rect.center();
    let mut best: Option<(PaneId, f32)> = None;
    for (&id, rect) in rects {
        if id == current {
            continue;
        }
        if !is_in_direction(current_center, rect.center(), direction) {
            continue;
        }
        let candidate_center = rect.center();
        let dist = distance(current_center, candidate_center);
        if best.is_none_or(|(_, best_dist)| dist < best_dist) {
            best = Some((id, dist));
        }
    }
    best.map(|(id, _)| id)
}

fn is_in_direction(from: (f32, f32), to: (f32, f32), direction: Direction) -> bool {
    match direction {
        Direction::Left => to.0 < from.0,
        Direction::Right => to.0 > from.0,
        Direction::Up => to.1 < from.1,
        Direction::Down => to.1 > from.1,
    }
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

pub fn hit_test_pane(rects: &HashMap<PaneId, PixelRect>, x: f32, y: f32) -> Option<PaneId> {
    rects
        .iter()
        .find(|(_, rect)| {
            x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
        })
        .map(|(id, _)| *id)
}

pub fn toggle_zoom(current: Option<PaneId>, pane_id: PaneId) -> Option<PaneId> {
    if current == Some(pane_id) {
        None
    } else {
        Some(pane_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_WINDOW: PixelRect = PixelRect { x: 0.0, y: 0.0, width: 100.0, height: 100.0 };

    #[test]
    fn inset_rect_shrinks_symmetrically_on_every_side() {
        let rect = PixelRect { x: 10.0, y: 20.0, width: 100.0, height: 50.0 };
        let inset = inset_rect(rect, 4.0);
        assert_eq!(inset, PixelRect { x: 14.0, y: 24.0, width: 92.0, height: 42.0 });
    }

    #[test]
    fn inset_rect_clamps_padding_so_dimensions_never_go_negative() {
        let rect = PixelRect { x: 0.0, y: 0.0, width: 6.0, height: 2.0 };
        let inset = inset_rect(rect, 4.0);
        assert!(inset.width >= 0.0);
        assert!(inset.height >= 0.0);
        assert_eq!(inset, PixelRect { x: 3.0, y: 1.0, width: 0.0, height: 0.0 });
    }

    #[test]
    fn single_leaf_fills_the_whole_rect() {
        let root = SplitNode::Leaf(PaneId::new(0));
        let rects = compute_rects(&root, FULL_WINDOW, None);
        assert_eq!(rects.len(), 1);
        assert_eq!(rects[&PaneId::new(0)], FULL_WINDOW);
    }

    #[test]
    fn horizontal_split_cuts_by_y_into_top_and_bottom() {
        let root = SplitNode::Split {
            orientation: Orientation::Horizontal,
            children: vec![
                (SplitNode::Leaf(PaneId::new(0)), 0.5),
                (SplitNode::Leaf(PaneId::new(1)), 0.5),
            ],
        };
        let rects = compute_rects(&root, FULL_WINDOW, None);
        assert_eq!(
            rects[&PaneId::new(0)],
            PixelRect { x: 0.0, y: 0.0, width: 100.0, height: 50.0 }
        );
        assert_eq!(
            rects[&PaneId::new(1)],
            PixelRect { x: 0.0, y: 50.0, width: 100.0, height: 50.0 }
        );
    }

    #[test]
    fn vertical_split_cuts_by_x_into_left_and_right() {
        let root = SplitNode::Split {
            orientation: Orientation::Vertical,
            children: vec![
                (SplitNode::Leaf(PaneId::new(0)), 0.5),
                (SplitNode::Leaf(PaneId::new(1)), 0.5),
            ],
        };
        let rects = compute_rects(&root, FULL_WINDOW, None);
        assert_eq!(
            rects[&PaneId::new(0)],
            PixelRect { x: 0.0, y: 0.0, width: 50.0, height: 100.0 }
        );
        assert_eq!(
            rects[&PaneId::new(1)],
            PixelRect { x: 50.0, y: 0.0, width: 50.0, height: 100.0 }
        );
    }

    #[test]
    fn nested_split_computes_three_leaf_rects() {
        // Vertical split (left/right), right side further split horizontally (top/bottom).
        let root = SplitNode::Split {
            orientation: Orientation::Vertical,
            children: vec![
                (SplitNode::Leaf(PaneId::new(0)), 0.5),
                (
                    SplitNode::Split {
                        orientation: Orientation::Horizontal,
                        children: vec![
                            (SplitNode::Leaf(PaneId::new(1)), 0.5),
                            (SplitNode::Leaf(PaneId::new(2)), 0.5),
                        ],
                    },
                    0.5,
                ),
            ],
        };
        let rects = compute_rects(&root, FULL_WINDOW, None);
        assert_eq!(rects.len(), 3);
        assert_eq!(
            rects[&PaneId::new(0)],
            PixelRect { x: 0.0, y: 0.0, width: 50.0, height: 100.0 }
        );
        assert_eq!(
            rects[&PaneId::new(1)],
            PixelRect { x: 50.0, y: 0.0, width: 50.0, height: 50.0 }
        );
        assert_eq!(
            rects[&PaneId::new(2)],
            PixelRect { x: 50.0, y: 50.0, width: 50.0, height: 50.0 }
        );
    }

    #[test]
    fn non_default_ratios_scale_proportionally() {
        let root = SplitNode::Split {
            orientation: Orientation::Vertical,
            children: vec![
                (SplitNode::Leaf(PaneId::new(0)), 0.25),
                (SplitNode::Leaf(PaneId::new(1)), 0.75),
            ],
        };
        let rects = compute_rects(&root, FULL_WINDOW, None);
        assert_eq!(
            rects[&PaneId::new(0)],
            PixelRect { x: 0.0, y: 0.0, width: 25.0, height: 100.0 }
        );
        assert_eq!(
            rects[&PaneId::new(1)],
            PixelRect { x: 25.0, y: 0.0, width: 75.0, height: 100.0 }
        );
    }

    #[test]
    fn split_on_the_only_leaf_creates_two_children_with_the_new_pane_present() {
        let mut root = SplitNode::Leaf(PaneId::new(0));
        let did_split = root.split(PaneId::new(0), Orientation::Vertical, PaneId::new(1));
        assert!(did_split);
        assert_eq!(
            root,
            SplitNode::Split {
                orientation: Orientation::Vertical,
                children: vec![
                    (SplitNode::Leaf(PaneId::new(0)), 0.5),
                    (SplitNode::Leaf(PaneId::new(1)), 0.5),
                ],
            }
        );
    }

    #[test]
    fn split_on_a_leaf_nested_inside_an_existing_split_finds_it() {
        let mut root = SplitNode::Split {
            orientation: Orientation::Vertical,
            children: vec![
                (SplitNode::Leaf(PaneId::new(0)), 0.5),
                (SplitNode::Leaf(PaneId::new(1)), 0.5),
            ],
        };
        let did_split = root.split(PaneId::new(1), Orientation::Horizontal, PaneId::new(2));
        assert!(did_split);
        assert_eq!(root.panes(), vec![PaneId::new(0), PaneId::new(1), PaneId::new(2)]);
    }

    #[test]
    fn split_on_a_missing_pane_id_does_nothing() {
        let mut root = SplitNode::Leaf(PaneId::new(0));
        let did_split = root.split(PaneId::new(99), Orientation::Vertical, PaneId::new(1));
        assert!(!did_split);
        assert_eq!(root, SplitNode::Leaf(PaneId::new(0)));
    }

    #[test]
    fn close_collapses_the_parent_down_to_the_remaining_sibling() {
        let root = SplitNode::Split {
            orientation: Orientation::Vertical,
            children: vec![
                (SplitNode::Leaf(PaneId::new(0)), 0.5),
                (SplitNode::Leaf(PaneId::new(1)), 0.5),
            ],
        };
        let result = root.close(PaneId::new(1));
        assert_eq!(result, Some(SplitNode::Leaf(PaneId::new(0))));
    }

    #[test]
    fn close_collapses_a_nested_split_without_leaving_a_single_child_split() {
        let root = SplitNode::Split {
            orientation: Orientation::Vertical,
            children: vec![
                (
                    SplitNode::Split {
                        orientation: Orientation::Horizontal,
                        children: vec![
                            (SplitNode::Leaf(PaneId::new(0)), 0.5),
                            (SplitNode::Leaf(PaneId::new(1)), 0.5),
                        ],
                    },
                    0.5,
                ),
                (SplitNode::Leaf(PaneId::new(2)), 0.5),
            ],
        };
        let result = root.close(PaneId::new(1));
        assert_eq!(
            result,
            Some(SplitNode::Split {
                orientation: Orientation::Vertical,
                children: vec![
                    (SplitNode::Leaf(PaneId::new(0)), 0.5),
                    (SplitNode::Leaf(PaneId::new(2)), 0.5),
                ],
            })
        );
    }

    #[test]
    fn closing_the_only_pane_of_a_tree_returns_none() {
        let root = SplitNode::Leaf(PaneId::new(0));
        assert_eq!(root.close(PaneId::new(0)), None);
    }

    #[test]
    fn closing_an_unknown_pane_id_leaves_the_tree_untouched() {
        let root = SplitNode::Leaf(PaneId::new(0));
        assert_eq!(root.close(PaneId::new(99)), Some(SplitNode::Leaf(PaneId::new(0))));
    }

    fn grid_2x2() -> (SplitNode, HashMap<PaneId, PixelRect>) {
        // top_left | top_right
        // ---------+----------
        // bot_left | bot_right
        let root = SplitNode::Split {
            orientation: Orientation::Horizontal,
            children: vec![
                (
                    SplitNode::Split {
                        orientation: Orientation::Vertical,
                        children: vec![
                            (SplitNode::Leaf(PaneId::new(0)), 0.5), // top_left
                            (SplitNode::Leaf(PaneId::new(1)), 0.5), // top_right
                        ],
                    },
                    0.5,
                ),
                (
                    SplitNode::Split {
                        orientation: Orientation::Vertical,
                        children: vec![
                            (SplitNode::Leaf(PaneId::new(2)), 0.5), // bottom_left
                            (SplitNode::Leaf(PaneId::new(3)), 0.5), // bottom_right
                        ],
                    },
                    0.5,
                ),
            ],
        };
        let rects = compute_rects(&root, FULL_WINDOW, None);
        (root, rects)
    }

    #[test]
    fn navigate_moves_focus_to_the_closest_neighbor_in_each_direction() {
        let (_root, rects) = grid_2x2();
        let top_left = PaneId::new(0);
        let top_right = PaneId::new(1);
        let bottom_left = PaneId::new(2);
        let bottom_right = PaneId::new(3);

        assert_eq!(navigate(&rects, top_left, Direction::Right), Some(top_right));
        assert_eq!(navigate(&rects, top_left, Direction::Down), Some(bottom_left));
        assert_eq!(navigate(&rects, bottom_right, Direction::Left), Some(bottom_left));
        assert_eq!(navigate(&rects, bottom_right, Direction::Up), Some(top_right));
    }

    #[test]
    fn navigate_returns_none_when_there_is_no_neighbor_that_way() {
        let (_root, rects) = grid_2x2();
        assert_eq!(navigate(&rects, PaneId::new(0), Direction::Left), None);
        assert_eq!(navigate(&rects, PaneId::new(0), Direction::Up), None);
        assert_eq!(navigate(&rects, PaneId::new(3), Direction::Right), None);
        assert_eq!(navigate(&rects, PaneId::new(3), Direction::Down), None);
    }

    #[test]
    fn navigate_on_an_unknown_current_pane_returns_none() {
        let (_root, rects) = grid_2x2();
        assert_eq!(navigate(&rects, PaneId::new(99), Direction::Right), None);
    }

    #[test]
    fn zoom_makes_compute_rects_return_only_the_zoomed_pane_at_full_size() {
        let (root, _) = grid_2x2();
        let rects = compute_rects(&root, FULL_WINDOW, Some(PaneId::new(2)));
        assert_eq!(rects.len(), 1);
        assert_eq!(rects[&PaneId::new(2)], FULL_WINDOW);
    }

    #[test]
    fn zoom_off_restores_the_normal_per_pane_rects() {
        let (root, normal_rects) = grid_2x2();
        let rects = compute_rects(&root, FULL_WINDOW, None);
        assert_eq!(rects, normal_rects);
    }

    #[test]
    fn zoom_on_a_pane_not_in_the_tree_falls_back_to_normal_layout() {
        let (root, normal_rects) = grid_2x2();
        let rects = compute_rects(&root, FULL_WINDOW, Some(PaneId::new(99)));
        assert_eq!(rects, normal_rects);
    }

    #[test]
    fn hit_test_pane_finds_the_pane_under_a_point_in_each_quadrant() {
        let (_root, rects) = grid_2x2();
        assert_eq!(hit_test_pane(&rects, 10.0, 10.0), Some(PaneId::new(0)));
        assert_eq!(hit_test_pane(&rects, 90.0, 10.0), Some(PaneId::new(1)));
        assert_eq!(hit_test_pane(&rects, 10.0, 90.0), Some(PaneId::new(2)));
        assert_eq!(hit_test_pane(&rects, 90.0, 90.0), Some(PaneId::new(3)));
    }

    #[test]
    fn hit_test_pane_on_the_shared_border_resolves_to_the_half_open_owner() {
        let (_root, rects) = grid_2x2();
        assert_eq!(hit_test_pane(&rects, 50.0, 10.0), Some(PaneId::new(1)));
        assert_eq!(hit_test_pane(&rects, 10.0, 50.0), Some(PaneId::new(2)));
    }

    #[test]
    fn hit_test_pane_outside_every_rect_returns_none() {
        let (_root, rects) = grid_2x2();
        assert_eq!(hit_test_pane(&rects, -5.0, 10.0), None);
        assert_eq!(hit_test_pane(&rects, 10.0, 200.0), None);
    }

    #[test]
    fn toggle_zoom_sets_when_nothing_is_zoomed() {
        assert_eq!(toggle_zoom(None, PaneId::new(0)), Some(PaneId::new(0)));
    }

    #[test]
    fn toggle_zoom_clears_when_the_same_pane_is_already_zoomed() {
        assert_eq!(toggle_zoom(Some(PaneId::new(0)), PaneId::new(0)), None);
    }

    #[test]
    fn toggle_zoom_switches_to_a_different_pane() {
        assert_eq!(toggle_zoom(Some(PaneId::new(0)), PaneId::new(1)), Some(PaneId::new(1)));
    }
}
