use crate::data;
use eframe::egui::{Pos2, Rect, Vec2};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Lay out a reporting forest without folding peers into misleading extra levels.
pub fn layout(agents: &[Value], available_width: f32) -> (BTreeMap<String, Rect>, Vec2) {
    let ids: BTreeSet<_> = agents
        .iter()
        .map(|a| data::text(a, "id").to_owned())
        .collect();
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for a in agents {
        children
            .entry(data::text(a, "reports_to").to_owned())
            .or_default()
            .push(data::text(a, "id").to_owned());
    }
    let mut positions = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut cursor = 0.0;
    fn place(
        id: &str,
        depth: usize,
        children: &BTreeMap<String, Vec<String>>,
        visited: &mut BTreeSet<String>,
        positions: &mut BTreeMap<String, Rect>,
        cursor: &mut f32,
    ) {
        if depth > 64 || !visited.insert(id.to_owned()) {
            return;
        }
        let start = *cursor;
        if let Some(branch) = children.get(id) {
            for child in branch {
                place(child, depth + 1, children, visited, positions, cursor);
            }
        }
        if *cursor == start {
            *cursor += 164.0;
        }
        let center = (start + *cursor) / 2.0;
        positions.insert(
            id.to_owned(),
            Rect::from_min_size(
                Pos2::new(center - 76.0, 126.0 + depth as f32 * 194.0),
                Vec2::new(152.0, 152.0),
            ),
        );
    }
    for a in agents {
        if !ids.contains(data::text(a, "reports_to")) {
            place(
                data::text(a, "id"),
                0,
                &children,
                &mut visited,
                &mut positions,
                &mut cursor,
            );
        }
    }
    for a in agents {
        place(
            data::text(a, "id"),
            0,
            &children,
            &mut visited,
            &mut positions,
            &mut cursor,
        );
    }
    let width = (cursor + 24.0).max(available_width);
    let offset = (width - cursor) / 2.0;
    for rect in positions.values_mut() {
        *rect = rect.translate(Vec2::new(offset, 0.0));
    }
    let height = positions.values().map(|r| r.bottom()).fold(0.0, f32::max) + 24.0;
    (positions, Vec2::new(width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn reporting_subtrees_do_not_overlap_or_wrap_peers() {
        let agents = vec![
            json!({"id":"a","reports_to":"human:operator"}),
            json!({"id":"b","reports_to":"human:operator"}),
            json!({"id":"a1","reports_to":"a"}),
            json!({"id":"a2","reports_to":"a"}),
            json!({"id":"b1","reports_to":"b"}),
        ];
        let (p, _) = layout(&agents, 1000.0);
        assert!(p["a2"].right() < p["b1"].left());
        assert_eq!(p["a1"].top(), p["b1"].top());
        assert!(p["a"].center().x < p["b"].center().x);
    }
    #[test]
    fn malformed_cycle_is_bounded_and_visible() {
        let agents = vec![
            json!({"id":"a","reports_to":"b"}),
            json!({"id":"b","reports_to":"a"}),
        ];
        let (p, _) = layout(&agents, 800.0);
        assert_eq!(p.len(), 2);
    }
}
