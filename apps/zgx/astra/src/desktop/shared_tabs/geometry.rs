//! One root per tab. Hidden panels belong to the machine even when only
//! a subset of its tabs has been opened on this device.
use jcode_session_types::desktop_state::{
    DESKTOP_STATE_SCHEMA, LayoutDoc, LayoutSlot, MAX_ENTRIES_PER_SPACE, MAX_SPACE_ID_LEN, Split,
    SplitLayout, validate_entry,
};
use std::collections::{HashMap, HashSet};

fn panel(id: &str) -> bool {
    (1..=MAX_SPACE_ID_LEN).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

// Keep the exact f32 values of untouched branches. Repeated filtering of
// the same visible set must not produce a new remote edit.
fn branch(row: bool, mut children: Vec<Split>, mut shares: Vec<f32>) -> Option<Split> {
    if children.len() < 2 {
        return children.pop();
    }
    if shares.len() != children.len() || shares.iter().any(|v| !v.is_finite() || *v <= 0.0) {
        shares = vec![1.0 / children.len() as f32; children.len()];
    } else {
        let sum = shares.iter().map(|&v| f64::from(v)).sum::<f64>();
        if (sum - 1.0).abs() > 1e-6 || shares.iter().any(|v| *v > 1.0) {
            for w in &mut shares {
                *w = ((f64::from(*w) / sum) as f32).max(f32::MIN_POSITIVE);
            }
        }
    }
    Some(if row {
        Split::Row { children, shares }
    } else {
        Split::Col { children, shares }
    })
}

fn flatten(tree: &Split, weight: f32, row: &mut Vec<LayoutSlot>) {
    match tree {
        Split::Leaf { id } => row.push(LayoutSlot {
            panel: id.clone(),
            width: weight,
        }),
        Split::Row { children, shares } | Split::Col { children, shares } => {
            for (i, child) in children.iter().enumerate() {
                let share = shares
                    .get(i)
                    .copied()
                    .unwrap_or(1.0 / children.len() as f32);
                flatten(child, (weight * share).max(f32::MIN_POSITIVE), row);
            }
        }
    }
}

pub(super) fn layout(trees: &[Split]) -> LayoutDoc {
    let rows = trees
        .iter()
        .map(|tree| {
            let mut row = Vec::new();
            flatten(tree, 1.0, &mut row);
            row
        })
        .collect();
    LayoutDoc {
        v: DESKTOP_STATE_SCHEMA,
        rows,
    }
}

pub(super) fn decode(doc: &LayoutDoc, splits: Option<&SplitLayout>) -> Vec<Split> {
    if doc.v != DESKTOP_STATE_SCHEMA {
        return vec![];
    }
    if let Some(native) = splits
        && native.trees.len() == doc.rows.len()
        && let Ok(json) = serde_json::to_value(native)
        && validate_entry("splits", &json).is_ok()
        && layout(&native.trees)
            .rows
            .iter()
            .zip(&doc.rows)
            .all(|(a, b)| a.iter().map(|s| &s.panel).eq(b.iter().map(|s| &s.panel)))
    {
        return native.trees.clone();
    }
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for row in &doc.rows {
        let (children, shares): (Vec<_>, Vec<_>) = row
            .iter()
            .filter(|s| {
                seen.len() < MAX_ENTRIES_PER_SPACE
                    && panel(&s.panel)
                    && seen.insert(s.panel.clone())
            })
            .map(|s| {
                (
                    Split::Leaf {
                        id: s.panel.clone(),
                    },
                    s.width,
                )
            })
            .unzip();
        if row.len() > 6 {
            // Old Zeron recorded all tabs as a single flat list.
            result.extend(children);
        } else if let Some(tree) = branch(true, children, shares) {
            result.push(tree);
        }
    }
    result
}

fn filter(tree: &Split, choose: &mut impl FnMut(&str) -> Option<String>) -> Option<Split> {
    match tree {
        Split::Leaf { id } => Some(Split::Leaf { id: choose(id)? }),
        Split::Row { children, shares } | Split::Col { children, shares } => {
            let (kids, weights) = children
                .iter()
                .enumerate()
                .filter_map(|(i, child)| {
                    Some((
                        filter(child, choose)?,
                        shares.get(i).copied().unwrap_or_default(),
                    ))
                })
                .unzip();
            branch(matches!(tree, Split::Row { .. }), kids, weights)
        }
    }
}

pub(super) fn map(trees: &[Split], ids: &HashMap<String, String>) -> Vec<Split> {
    let mut seen = HashSet::new();
    let mut choose = |key: &str| {
        let id = ids.get(key)?;
        (panel(id) && seen.insert(id)).then(|| id.clone())
    };
    trees
        .iter()
        .filter_map(|t| filter(t, &mut choose))
        .collect()
}

fn without(trees: &[Split], closed: &HashSet<String>) -> Vec<Split> {
    let mut seen = HashSet::new();
    let mut keep =
        |id: &str| (!closed.contains(id) && seen.insert(id.to_owned())).then(|| id.to_owned());
    trees.iter().filter_map(|t| filter(t, &mut keep)).collect()
}

pub(super) fn merge(remote: &[Split], local: &[Split], closed: &HashSet<String>) -> Vec<Split> {
    let remote = without(remote, closed);
    let local = without(local, closed);
    let rows = layout(&local).rows;
    let owner: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .flat_map(|(i, row)| row.iter().map(move |s| (s.panel.as_str(), i)))
        .collect();
    let mut fixed = HashSet::new();
    let mut hidden = Vec::new();
    let mut slots = vec![None; local.len()];

    for (tree, row) in remote.iter().zip(layout(&remote).rows) {
        let visible = filter(tree, &mut |id| {
            owner.contains_key(id).then(|| id.to_owned())
        });
        let partial = visible.as_ref() != Some(tree);
        let mut keep = false;
        for slot in row {
            let Some(&i) = owner.get(slot.panel.as_str()) else {
                keep = true;
                continue;
            };
            // Selecting just A in (A | B) is not a request to detach A.
            // The same applies to an unchanged visible subtree.
            if partial
                && (matches!(local[i], Split::Leaf { .. }) || visible.as_ref() == Some(&local[i]))
            {
                fixed.insert(i);
                keep = true;
            } else {
                slots[i].get_or_insert(hidden.len() + usize::from(keep));
            }
        }
        if keep
            && let Some(rest) = filter(tree, &mut |id| {
                owner
                    .get(id)
                    .is_none_or(|i| fixed.contains(i))
                    .then(|| id.to_owned())
            })
        {
            hidden.push(rest);
        }
    }

    // Each visible root fills one slot, in local order. Joining two consumes
    // one slot, splitting one produces two there. New tabs precede their next
    // neighbour, or follow the final hidden root when appended.
    let mut positions: Vec<_> = slots.iter().flatten().copied().collect();
    positions.sort_unstable();
    let mut next = hidden.len();
    for (i, slot) in slots.iter_mut().enumerate().rev() {
        if fixed.contains(&i) {
            continue;
        }
        if slot.is_some() {
            next = positions.pop().unwrap();
        }
        *slot = Some(next);
    }
    let mut result = Vec::new();
    let mut rest = hidden.into_iter();
    let mut consumed = 0;
    for (tree, slot) in local.into_iter().zip(slots) {
        if let Some(at) = slot {
            result.extend(rest.by_ref().take(at - consumed));
            consumed = at;
            result.push(tree);
        }
    }
    result.extend(rest);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(id: &str) -> Split {
        Split::Leaf { id: id.into() }
    }
    fn row(a: Split, b: Split) -> Split {
        Split::Row {
            children: vec![a, b],
            shares: vec![0.25, 0.75],
        }
    }
    fn col(a: Split, b: Split) -> Split {
        Split::Col {
            children: vec![a, b],
            shares: vec![0.5, 0.5],
        }
    }

    #[test]
    fn nested_tabs_round_trip_without_coordinate_drift() {
        let trees = vec![row(leaf("a"), col(leaf("b"), leaf("c"))), leaf("d")];
        let doc = layout(&trees);
        assert_eq!(doc.rows.len(), 2);
        assert_eq!(
            doc.rows[0].iter().map(|s| s.width).collect::<Vec<_>>(),
            [0.25, 0.375, 0.375]
        );
        let splits = SplitLayout {
            v: 1,
            trees: trees.clone(),
        };
        assert_eq!(decode(&doc, Some(&splits)), trees);
        assert_eq!(layout(&decode(&doc, None)), doc);
        let stale = SplitLayout {
            v: 1,
            trees: vec![row(leaf("b"), col(leaf("a"), leaf("c"))), leaf("d")],
        };
        assert_eq!(decode(&doc, Some(&stale)), decode(&doc, None));
        let mut invalid = splits;
        if let Split::Row { shares, .. } = &mut invalid.trees[0] {
            shares.clear();
        }
        assert_eq!(decode(&doc, Some(&invalid)), decode(&doc, None));
    }

    #[test]
    fn filtered_branches_keep_relative_weights_and_ignore_aliases() {
        let roots = [
            Split::Row {
                children: vec![col(leaf("a"), leaf("b")), leaf("c"), leaf("d")],
                shares: vec![0.2, 0.5, 0.3],
            },
            leaf("alias"),
        ];
        let ids = HashMap::from([
            ("b".into(), "x".into()),
            ("d".into(), "y".into()),
            ("alias".into(), "x".into()),
        ]);
        let visible = map(&roots, &ids);
        assert_eq!(
            visible,
            vec![Split::Row {
                children: vec![leaf("x"), leaf("y")],
                shares: vec![0.4, 0.6]
            }]
        );
        let same = HashMap::from([("x".into(), "x".into()), ("y".into(), "y".into())]);
        assert_eq!(map(&visible, &same), visible);
    }

    #[test]
    fn selecting_only_part_of_a_group_preserves_its_other_panes() {
        let nested = col(leaf("a"), leaf("b"));
        let remote = [row(nested.clone(), leaf("hidden")), leaf("c")];
        assert_eq!(
            merge(&remote, &[leaf("a"), leaf("c")], &HashSet::new()),
            remote
        );
        assert_eq!(
            merge(&remote, &[nested, leaf("c")], &HashSet::new()),
            remote
        );
        let closed = HashSet::from(["a".into()]);
        assert_eq!(
            merge(&remote, &[leaf("a"), leaf("c")], &closed),
            [row(leaf("b"), leaf("hidden")), leaf("c")]
        );
    }

    #[test]
    fn joining_across_a_partial_group_keeps_hidden_branches_in_order() {
        let hidden = col(leaf("h1"), leaf("h2"));
        let remote = [
            leaf("start"),
            row(leaf("a"), hidden.clone()),
            leaf("middle"),
            leaf("b"),
            leaf("end"),
        ];
        let local = [col(leaf("a"), leaf("b"))];
        let merged = merge(&remote, &local, &HashSet::new());
        assert_eq!(
            merged,
            [
                leaf("start"),
                local[0].clone(),
                hidden,
                leaf("middle"),
                leaf("end")
            ]
        );
        assert_eq!(merge(&merged, &local, &HashSet::new()), merged);
    }

    #[test]
    fn reorder_split_and_join_keep_the_other_tabs_in_place() {
        let remote = [leaf("a"), leaf("x"), leaf("b"), leaf("y"), leaf("c")];
        let closed = HashSet::new();
        let joined = merge(&remote, &[row(leaf("a"), leaf("b")), leaf("c")], &closed);
        assert_eq!(
            joined,
            [row(leaf("a"), leaf("b")), leaf("x"), leaf("y"), leaf("c")]
        );
        let split = merge(&joined, &[leaf("a"), leaf("b"), leaf("c")], &closed);
        assert_eq!(
            split,
            [leaf("a"), leaf("b"), leaf("x"), leaf("y"), leaf("c")]
        );
        assert_eq!(
            merge(&remote, &[leaf("b"), leaf("a")], &closed),
            [leaf("b"), leaf("x"), leaf("a"), leaf("y"), leaf("c")]
        );
    }

    #[test]
    fn legacy_flat_lists_do_not_turn_into_arbitrary_splits() {
        let flat: Vec<_> = (0..96).map(|i| leaf(&format!("pane-{i}"))).collect();
        let doc = LayoutDoc {
            v: 1,
            rows: vec![layout(&flat).rows.into_iter().flatten().collect()],
        };
        assert_eq!(decode(&doc, None), flat);
    }
}
