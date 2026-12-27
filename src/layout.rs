//! Edits to a Herdr layout file: a tree of nodes with `id` and `children`.

use serde_json::{Value, json};

pub const MOD: &str = "koostik-stats";

fn children(node: &Value) -> &[Value] {
    node["children"].as_array().map_or(&[], Vec::as_slice)
}

fn is_ours(node: &Value) -> bool {
    node["content"]["mod"] == MOD
}

pub fn contains(node: &Value) -> bool {
    is_ours(node) || children(node).iter().any(contains)
}

fn find_mut<'a>(node: &'a mut Value, id: &str) -> Option<&'a mut Value> {
    if node["id"] == id {
        return Some(node);
    }
    node.get_mut("children")?.as_array_mut()?.iter_mut().find_map(|c| find_mut(c, id))
}

/// Adds the block to the `sidebar` column, above its footer. False without such a column.
pub fn insert(root: &mut Value) -> bool {
    let Some(sidebar) = find_mut(root, "sidebar").filter(|n| n["type"] == "column") else {
        return false;
    };
    let Some(list) = sidebar.get_mut("children").and_then(Value::as_array_mut) else {
        return false;
    };
    let at = list.iter().position(|c| c["id"] == "sidebar-footer").unwrap_or(list.len());
    // The mod sets the exact height once it knows how many disks there are.
    list.insert(at, json!({ "id": MOD, "type": "block", "size": { "px": 96 }, "content": { "mod": MOD } }));
    true
}

/// Takes every copy of the block out. False if there was none.
pub fn remove(node: &mut Value) -> bool {
    let Some(list) = node.get_mut("children").and_then(Value::as_array_mut) else {
        return false;
    };
    let before = list.len();
    list.retain(|c| !is_ours(c));
    let mut removed = list.len() != before;
    for child in list {
        removed |= remove(child);
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Value {
        json!({ "type": "row", "children": [
            { "id": "sidebar", "type": "column", "children": [{ "id": "spaces" }, { "id": "sidebar-footer" }] },
            { "id": "work", "type": "column", "children": [] },
        ]})
    }

    #[test]
    fn goes_above_the_footer_and_comes_out_cleanly() {
        let mut root = layout();
        assert!(!contains(&root));
        assert!(insert(&mut root));
        assert!(contains(&root));
        assert_eq!(root["children"][0]["children"][1]["id"], MOD);
        assert_eq!(root["children"][0]["children"][2]["id"], "sidebar-footer");
        assert!(remove(&mut root));
        assert_eq!(root, layout());
        assert!(!remove(&mut root));
    }

    #[test]
    fn refuses_a_layout_without_a_sidebar() {
        let mut root = json!({ "type": "row", "children": [{ "id": "work", "type": "column", "children": [] }] });
        assert!(!insert(&mut root));
    }
}
