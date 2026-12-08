//! The plant's branching skeleton.

use glam::Vec3;

/// One node of the skeleton: the end of an internode that starts at its parent.
#[derive(Clone, Debug, PartialEq)]
pub struct SkeletonNode {
    /// Position, metres (the plant stands at the origin, +Y up).
    pub position: Vec3,
    /// The node this internode grows from; `None` for the root. A parent always has a smaller
    /// index than its children.
    pub parent: Option<usize>,
    /// Radius of the internode ending here, metres (pipe model for woody plants).
    pub radius: f32,
    /// Branching order: 0 for the trunk (and the stems of a shrub), 1 for its branches, and so on.
    pub order: u32,
    /// Years since this internode grew (0 for the last growth year).
    pub age: f32,
    /// True when this node continues its parent's axis, false when it starts a lateral branch.
    pub continues_axis: bool,
}

/// The branching structure of a plant. Node 0 is the root at the ground.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skeleton {
    pub nodes: Vec<SkeletonNode>,
}

impl Skeleton {
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Children of every node, in index order.
    pub fn children(&self) -> Vec<Vec<usize>> {
        let mut out = vec![Vec::new(); self.nodes.len()];
        for (i, n) in self.nodes.iter().enumerate() {
            if let Some(p) = n.parent
                && p < i
                && let Some(c) = out.get_mut(p)
            {
                c.push(i);
            }
        }
        out
    }

    /// Nodes without children.
    pub fn tips(&self) -> Vec<usize> {
        self.children().iter().enumerate().filter(|(_, c)| c.is_empty()).map(|(i, _)| i).collect()
    }

    /// Highest node, metres (0 when empty).
    pub fn height(&self) -> f32 {
        self.nodes.iter().map(|n| n.position.y).fold(0.0, f32::max)
    }

    /// The node where the axis containing `i` branches off its parent axis (the parent of the
    /// axis's first node), or `None` for the trunk.
    pub fn axis_origin(&self, i: usize) -> Option<usize> {
        let mut cur = i;
        for _ in 0..self.nodes.len() {
            let node = self.nodes.get(cur)?;
            let parent = node.parent?;
            if !node.continues_axis {
                return Some(parent);
            }
            cur = parent;
        }
        None
    }
}
