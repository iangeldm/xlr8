//! The mosaic in `session.json` (SPEC 35): turning the layout of each group
//! into its snapshot and back. A snapshot that cannot be trusted leaves its
//! group tiled automatically; the session restores anyway.

use std::collections::HashMap;

use super::model::{GroupLayoutSnapshot, LayoutKindSnapshot, SplitSnapshot};
use crate::event::TabId;
use crate::ui::mosaic::{AutoWeights, GroupLayout, ManualLayout};
use crate::ui::split::{MAX_RATIO, MIN_RATIO, SplitNode};

/// Deepest tree that is read.
pub const MAX_DEPTH: usize = 64;

/// `weights` are worth writing: some column or row is not like the others.
fn is_default(weights: &AutoWeights) -> bool {
    let equal = |list: &[f32]| list.windows(2).all(|w| (w[0] - w[1]).abs() < 1e-3);
    equal(&weights.cols) && weights.rows.iter().all(|rows| equal(rows))
}

/// The snapshot of the layout of the group `name`. `key` gives the saved key
/// of a window; a window without one (a file or diff window, which is not
/// saved) is left out of the tree. `None`: nothing to write.
pub fn snapshot(
    name: &str,
    layout: &GroupLayout,
    key: &dyn Fn(TabId) -> Option<String>,
) -> Option<GroupLayoutSnapshot> {
    let kind = match layout {
        GroupLayout::Auto(weights) if is_default(weights) => return None,
        GroupLayout::Auto(weights) => LayoutKindSnapshot::Auto {
            cols: weights.cols.clone(),
            rows: weights.rows.clone(),
        },
        GroupLayout::Manual(manual) => {
            let mut tree = manual.tree.clone();
            for id in manual.tree.panes() {
                if key(id).is_none() {
                    tree = tree.without(id)?;
                }
            }
            LayoutKindSnapshot::Manual {
                root: split_snapshot(&tree, key)?,
            }
        }
    };
    Some(GroupLayoutSnapshot {
        group: name.to_owned(),
        layout: kind,
    })
}

fn split_snapshot(
    node: &SplitNode,
    key: &dyn Fn(TabId) -> Option<String>,
) -> Option<SplitSnapshot> {
    Some(match node {
        SplitNode::Pane(id) => SplitSnapshot::Pane { pane: key(*id)? },
        SplitNode::Split {
            axis,
            ratio,
            first,
            second,
        } => SplitSnapshot::Split {
            axis: *axis,
            ratio: *ratio,
            first: Box::new(split_snapshot(first, key)?),
            second: Box::new(split_snapshot(second, key)?),
        },
    })
}

/// The layout a snapshot says, with each saved key turned into the window
/// that has it. A window that was not restored is left out and its space goes
/// to the other half of its split. `None`: the group tiles automatically.
pub fn restore(
    layout: &LayoutKindSnapshot,
    windows: &HashMap<String, TabId>,
) -> Option<GroupLayout> {
    match layout {
        LayoutKindSnapshot::Auto { cols, rows } => {
            let finite = |w: &f32| w.is_finite() && *w > 0.0;
            let valid = cols.iter().all(finite) && rows.iter().flatten().all(finite);
            valid.then(|| {
                GroupLayout::Auto(AutoWeights {
                    cols: cols.clone(),
                    rows: rows.clone(),
                })
            })
        }
        LayoutKindSnapshot::Manual { root } => {
            let mut seen = Vec::new();
            let tree = restore_node(root, windows, &mut seen, 1)?;
            Some(GroupLayout::Manual(ManualLayout {
                tree: tree?,
                focus: None,
                pending: None,
            }))
        }
    }
}

/// `Some(None)`: the window is not there. `None`: the snapshot is not valid.
fn restore_node(
    node: &SplitSnapshot,
    windows: &HashMap<String, TabId>,
    seen: &mut Vec<String>,
    depth: usize,
) -> Option<Option<SplitNode>> {
    if depth > MAX_DEPTH {
        return None;
    }
    match node {
        SplitSnapshot::Pane { pane } => {
            if seen.contains(pane) {
                return None;
            }
            seen.push(pane.clone());
            Some(windows.get(pane).map(|&id| SplitNode::Pane(id)))
        }
        SplitSnapshot::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            if !ratio.is_finite() {
                return None;
            }
            let first = restore_node(first, windows, seen, depth + 1)?;
            let second = restore_node(second, windows, seen, depth + 1)?;
            Some(match (first, second) {
                (Some(first), Some(second)) => Some(SplitNode::Split {
                    axis: *axis,
                    ratio: ratio.clamp(MIN_RATIO, MAX_RATIO),
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (one, other) => one.or(other),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::restore::model::{LayoutSnapshot, SessionFile};
    use crate::ui::split::SplitAxis;

    fn windows(n: u64) -> HashMap<String, TabId> {
        (1..=n).map(|i| (format!("key{i}"), TabId(i))).collect()
    }

    fn pane(n: u64) -> SplitSnapshot {
        SplitSnapshot::Pane {
            pane: format!("key{n}"),
        }
    }

    fn split(first: SplitSnapshot, second: SplitSnapshot) -> SplitSnapshot {
        SplitSnapshot::Split {
            axis: SplitAxis::Horizontal,
            ratio: 0.3,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    fn manual(root: SplitSnapshot) -> LayoutKindSnapshot {
        LayoutKindSnapshot::Manual { root }
    }

    #[test]
    fn a_tree_makes_the_round_trip_through_json() {
        let tree = SplitNode::Split {
            axis: SplitAxis::Vertical,
            ratio: 0.7,
            first: Box::new(SplitNode::Pane(TabId(1))),
            second: Box::new(SplitNode::Pane(TabId(2))),
        };
        let layout = GroupLayout::Manual(ManualLayout {
            tree: tree.clone(),
            focus: Some(TabId(1)),
            pending: None,
        });
        let key = |id: TabId| Some(format!("key{}", id.0));
        let snap = snapshot("Group A", &layout, &key).expect("snapshot");
        let text = serde_json::to_string(&snap).expect("json");
        assert!(text.contains(r#""mode":"manual""#) && text.contains(r#""axis":"vertical""#));
        let back: GroupLayoutSnapshot = serde_json::from_str(&text).expect("read");
        let GroupLayout::Manual(restored) = restore(&back.layout, &windows(2)).expect("layout")
        else {
            panic!("manual");
        };
        assert_eq!(restored.tree, tree);
    }

    #[test]
    fn automatic_groups_with_equal_sizes_are_not_written() {
        let key = |_| Some(String::new());
        let equal = GroupLayout::Auto(AutoWeights {
            cols: vec![1.0, 1.0],
            rows: vec![vec![1.0], vec![1.0, 1.0]],
        });
        assert!(snapshot("A", &equal, &key).is_none());
        let moved = GroupLayout::Auto(AutoWeights {
            cols: vec![1.0, 1.4],
            rows: vec![vec![1.0], vec![1.0, 1.0]],
        });
        assert!(snapshot("A", &moved, &key).is_some());
    }

    #[test]
    fn a_window_that_was_not_restored_gives_its_space_to_its_neighbor() {
        let tree = split(pane(1), split(pane(2), pane(9)));
        let GroupLayout::Manual(restored) = restore(&manual(tree), &windows(2)).expect("layout")
        else {
            panic!("manual");
        };
        assert_eq!(restored.tree.panes(), [TabId(1), TabId(2)]);
        let alone = restore(&manual(pane(9)), &windows(2));
        assert!(alone.is_none(), "nothing left: automatic");
    }

    #[test]
    fn a_damaged_tree_leaves_the_group_automatic() {
        // Too deep, a repeated key.
        let mut deep = pane(1);
        for _ in 0..MAX_DEPTH {
            deep = split(deep, pane(2));
        }
        assert!(restore(&manual(deep), &windows(2)).is_none());
        assert!(restore(&manual(split(pane(1), pane(1))), &windows(2)).is_none());
        let bad = LayoutKindSnapshot::Auto {
            cols: vec![f32::INFINITY],
            rows: vec![vec![1.0]],
        };
        assert!(restore(&bad, &windows(1)).is_none());
    }

    #[test]
    fn a_file_without_the_field_and_a_damaged_entry_read_fine() {
        let old = r#"{"version":1,"saved_at":{"secs_since_epoch":1,"nanos_since_epoch":0},
            "layout":{"sidebar_open":true}}"#;
        let file: SessionFile = serde_json::from_str(old).expect("v1.10.0 file");
        assert_eq!(file.layout, LayoutSnapshot::default());
        let damaged = r#"{"version":1,"saved_at":{"secs_since_epoch":1,"nanos_since_epoch":0},
            "layout":{"mosaic":[
              {"group":"A","layout":{"mode":"manual","root":{"axis":"horizontal","ratio":"wide","first":{"pane":"k"},"second":{"pane":"j"}}}},
              {"group":"B","layout":{"mode":"auto","cols":[1.0,2.0],"rows":[[1.0],[1.0]]}},
              7]}}"#;
        let file: SessionFile = serde_json::from_str(damaged).expect("session still reads");
        assert_eq!(file.layout.mosaic.len(), 1);
        assert_eq!(file.layout.mosaic[0].group, "B");
    }
}
