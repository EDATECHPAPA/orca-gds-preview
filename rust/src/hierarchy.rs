use std::collections::{HashMap, HashSet};

use crate::gds::{ElementKind, Layout, MAX_DEPTH};
use crate::spatial::CompiledLayout;

/// Direct parent -> child cell reference aggregated across SREF/AREF placements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildRef {
    pub name: String,
    /// Total number of direct instances placed by the parent (1 per SREF, cols * rows per AREF).
    pub count: usize,
}

/// Hierarchy adjacency summary for a single cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellHierarchyEntry {
    pub name: String,
    /// Number of local drawable geometry elements (excluding SREF/AREF).
    pub element_count: usize,
    pub children: Vec<ChildRef>,
}

/// Expanded tree node for sidebar/drawer display (cycle-safe).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HierarchyNode {
    pub name: String,
    pub instances: usize,
    pub depth: usize,
    pub path: String,
    pub element_count: usize,
    pub cyclic: bool,
    pub missing: bool,
    pub children: Vec<HierarchyNode>,
}

/// Filtered tree node retaining matching nodes and their ancestor paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilteredHierarchyNode {
    pub name: String,
    pub instances: usize,
    pub depth: usize,
    pub path: String,
    pub element_count: usize,
    pub cyclic: bool,
    pub missing: bool,
    pub matched: bool,
    pub has_matching_descendant: bool,
    pub children: Vec<FilteredHierarchyNode>,
}

/// Complete parent -> child cell hierarchy graph extracted from SREF/AREF references.
#[derive(Debug, Clone)]
pub struct CellHierarchy {
    pub top: String,
    pub entries: Vec<CellHierarchyEntry>,
    pub index: HashMap<String, usize>,
    pub roots: Vec<String>,
}

fn aggregate_children(elements: &[crate::gds::Element]) -> (usize, Vec<ChildRef>) {
    let mut element_count = 0usize;
    let mut children: Vec<ChildRef> = Vec::new();
    let mut child_idx: HashMap<String, usize> = HashMap::new();

    for e in elements {
        match e.kind {
            ElementKind::Sref => {
                if let Some(&idx) = child_idx.get(&e.name) {
                    children[idx].count = children[idx].count.saturating_add(1);
                } else {
                    let idx = children.len();
                    child_idx.insert(e.name.clone(), idx);
                    children.push(ChildRef {
                        name: e.name.clone(),
                        count: 1,
                    });
                }
            }
            ElementKind::Aref => {
                let cols = e.cols.max(1) as usize;
                let rows = e.rows.max(1) as usize;
                let n = cols.saturating_mul(rows);
                if let Some(&idx) = child_idx.get(&e.name) {
                    children[idx].count = children[idx].count.saturating_add(n);
                } else {
                    let idx = children.len();
                    child_idx.insert(e.name.clone(), idx);
                    children.push(ChildRef {
                        name: e.name.clone(),
                        count: n,
                    });
                }
            }
            _ => {
                element_count += 1;
            }
        }
    }

    (element_count, children)
}

fn compute_roots(top: &str, entries: &[CellHierarchyEntry]) -> Vec<String> {
    let mut referenced: HashSet<&str> = HashSet::new();
    for entry in entries {
        for child in &entry.children {
            referenced.insert(child.name.as_str());
        }
    }

    let mut roots: Vec<String> = Vec::new();
    if !top.is_empty() && !referenced.contains(top) && entries.iter().any(|e| e.name == top) {
        roots.push(top.to_string());
    }
    for entry in entries {
        if !referenced.contains(entry.name.as_str()) && !roots.iter().any(|r| r == &entry.name) {
            roots.push(entry.name.clone());
        }
    }
    if roots.is_empty() {
        if !top.is_empty() && entries.iter().any(|e| e.name == top) {
            roots.push(top.to_string());
        } else if let Some(first) = entries.first() {
            roots.push(first.name.clone());
        }
    }
    roots
}

impl CellHierarchy {
    /// Builds the parent -> child hierarchy directly from a parsed `Layout`.
    pub fn from_layout(layout: &Layout) -> Self {
        let mut entries = Vec::with_capacity(layout.cells.len());
        let mut index = HashMap::with_capacity(layout.cells.len());
        for (i, cell) in layout.cells.iter().enumerate() {
            let (element_count, children) = aggregate_children(&cell.elements);
            index.insert(cell.name.clone(), i);
            entries.push(CellHierarchyEntry {
                name: cell.name.clone(),
                element_count,
                children,
            });
        }
        let roots = compute_roots(&layout.top, &entries);
        Self {
            top: layout.top.clone(),
            entries,
            index,
            roots,
        }
    }

    /// Builds the parent -> child hierarchy from a `CompiledLayout` (works after Web Worker scene codec decode).
    pub fn from_compiled(compiled: &CompiledLayout) -> Self {
        let mut entries = Vec::with_capacity(compiled.layout.cells.len());
        let mut index = HashMap::with_capacity(compiled.layout.cells.len());
        for (i, cell) in compiled.layout.cells.iter().enumerate() {
            let (_, children) = aggregate_children(&cell.elements);
            let element_count = compiled
                .cells
                .get(i)
                .map(|c| c.pick_elements.len())
                .unwrap_or(0);
            index.insert(cell.name.clone(), i);
            entries.push(CellHierarchyEntry {
                name: cell.name.clone(),
                element_count,
                children,
            });
        }
        let roots = compute_roots(&compiled.layout.top, &entries);
        Self {
            top: compiled.layout.top.clone(),
            entries,
            index,
            roots,
        }
    }

    /// Returns the maximum non-cyclic hierarchy depth reachable from `root_name` (0 = leaf/flat cell).
    pub fn max_depth(&self, root_name: &str) -> usize {
        fn dfs(
            graph: &CellHierarchy,
            name: &str,
            depth: usize,
            ancestors: &mut Vec<usize>,
        ) -> usize {
            if depth >= MAX_DEPTH {
                return depth;
            }
            let Some(&idx) = graph.index.get(name) else {
                return depth;
            };
            if ancestors.contains(&idx) {
                return depth.saturating_sub(1);
            }
            let entry = &graph.entries[idx];
            if entry.children.is_empty() {
                return depth;
            }
            ancestors.push(idx);
            let mut deepest = depth;
            for child in &entry.children {
                if let Some(&cidx) = graph.index.get(&child.name) {
                    if !ancestors.contains(&cidx) {
                        let d = dfs(graph, &child.name, depth + 1, ancestors);
                        deepest = deepest.max(d);
                    }
                }
            }
            ancestors.pop();
            deepest
        }

        let mut ancestors = Vec::new();
        dfs(self, root_name, 0, &mut ancestors)
    }

    /// Builds a collapsible hierarchy tree forest from all roots (or a single `root_name` if provided).
    pub fn build_tree(&self, root_name: Option<&str>) -> Vec<HierarchyNode> {
        fn expand(
            graph: &CellHierarchy,
            name: &str,
            instances: usize,
            depth: usize,
            parent_path: &str,
            ancestors: &mut HashSet<String>,
            visited_global: &mut HashSet<String>,
        ) -> HierarchyNode {
            let path = if parent_path.is_empty() {
                name.to_string()
            } else {
                format!("{}/{}", parent_path, name)
            };

            let Some(&idx) = graph.index.get(name) else {
                return HierarchyNode {
                    name: name.to_string(),
                    instances,
                    depth,
                    path,
                    element_count: 0,
                    cyclic: false,
                    missing: true,
                    children: Vec::new(),
                };
            };

            let entry = &graph.entries[idx];
            if ancestors.contains(name) {
                return HierarchyNode {
                    name: entry.name.clone(),
                    instances,
                    depth,
                    path,
                    element_count: entry.element_count,
                    cyclic: true,
                    missing: false,
                    children: Vec::new(),
                };
            }

            visited_global.insert(entry.name.clone());
            let mut children = Vec::new();
            if depth < MAX_DEPTH {
                ancestors.insert(entry.name.clone());
                for child in &entry.children {
                    children.push(expand(
                        graph,
                        &child.name,
                        child.count,
                        depth + 1,
                        &path,
                        ancestors,
                        visited_global,
                    ));
                }
                ancestors.remove(&entry.name);
            }

            HierarchyNode {
                name: entry.name.clone(),
                instances,
                depth,
                path,
                element_count: entry.element_count,
                cyclic: false,
                missing: false,
                children,
            }
        }

        let mut ancestors = HashSet::new();
        let mut visited_global = HashSet::new();
        let mut forest = Vec::new();

        if let Some(root) = root_name {
            forest.push(expand(
                self,
                root,
                1,
                0,
                "",
                &mut ancestors,
                &mut visited_global,
            ));
            return forest;
        }

        for root in &self.roots {
            forest.push(expand(
                self,
                root,
                1,
                0,
                "",
                &mut ancestors,
                &mut visited_global,
            ));
        }

        // Ensure disconnected cyclic components are still visible in the tree.
        for entry in &self.entries {
            if !visited_global.contains(&entry.name) {
                forest.push(expand(
                    self,
                    &entry.name,
                    1,
                    0,
                    "",
                    &mut ancestors,
                    &mut visited_global,
                ));
            }
        }

        forest
    }

    /// Case-insensitive substring search over the hierarchy tree, preserving ancestor paths.
    /// Returns `(filtered_roots, match_count)`.
    pub fn search_tree(
        &self,
        query: &str,
        root_name: Option<&str>,
    ) -> (Vec<FilteredHierarchyNode>, usize) {
        let tree = self.build_tree(root_name);
        filter_hierarchy_tree(&tree, query)
    }
}

/// Filters an existing hierarchy tree by case-insensitive substring query, preserving ancestor paths.
pub fn filter_hierarchy_tree(
    nodes: &[HierarchyNode],
    query: &str,
) -> (Vec<FilteredHierarchyNode>, usize) {
    let q = query.trim().to_lowercase();
    let mut match_count = 0usize;

    fn visit(
        node: &HierarchyNode,
        q: &str,
        match_count: &mut usize,
    ) -> Option<FilteredHierarchyNode> {
        let mut filtered_children = Vec::new();
        for child in &node.children {
            if let Some(fc) = visit(child, q, match_count) {
                filtered_children.push(fc);
            }
        }

        if q.is_empty() {
            return Some(FilteredHierarchyNode {
                name: node.name.clone(),
                instances: node.instances,
                depth: node.depth,
                path: node.path.clone(),
                element_count: node.element_count,
                cyclic: node.cyclic,
                missing: node.missing,
                matched: false,
                has_matching_descendant: false,
                children: filtered_children,
            });
        }

        let matched = node.name.to_lowercase().contains(q);
        let has_matching_descendant = !filtered_children.is_empty();
        if matched {
            *match_count += 1;
        }
        if matched || has_matching_descendant {
            Some(FilteredHierarchyNode {
                name: node.name.clone(),
                instances: node.instances,
                depth: node.depth,
                path: node.path.clone(),
                element_count: node.element_count,
                cyclic: node.cyclic,
                missing: node.missing,
                matched,
                has_matching_descendant,
                children: filtered_children,
            })
        } else {
            None
        }
    }

    let mut out = Vec::new();
    for node in nodes {
        if let Some(fn_node) = visit(node, &q, &mut match_count) {
            out.push(fn_node);
        }
    }
    (out, match_count)
}
