//! How a tab is divided.

use velora_core::gfx::{RectF, rect};

/// A pane, or two parts with a line between them.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Pane(u32),
    Split { down: bool, at: f32, parts: Box<[Node; 2]> },
}

/// The line between two parts, which can be dragged.
#[derive(Clone, Debug)]
pub struct Seam {
    /// Which way to go at each division to find it.
    pub path: Vec<bool>,
    pub down: bool,
    pub line: RectF,
    /// What it divides.
    pub whole: RectF,
}

impl Node {
    /// Puts another pane beside one of them.
    pub fn split(&mut self, pane: u32, new: u32, down: bool) {
        match self {
            Node::Pane(id) if *id == pane => {
                *self = Node::Split { down, at: 0.5, parts: Box::new([Node::Pane(pane), Node::Pane(new)]) };
            }
            Node::Pane(_) => {}
            Node::Split { parts, .. } => parts.iter_mut().for_each(|p| p.split(pane, new, down)),
        }
    }

    /// Takes a pane out, and its neighbour gets the room. `None` when nothing is left.
    pub fn without(self, pane: u32) -> Option<Node> {
        match self {
            Node::Pane(id) => (id != pane).then_some(self),
            Node::Split { down, at, parts } => {
                let [first, second] = *parts;
                match (first.without(pane), second.without(pane)) {
                    (Some(a), Some(b)) => Some(Node::Split { down, at, parts: Box::new([a, b]) }),
                    (one, other) => one.or(other),
                }
            }
        }
    }

    /// Where each pane goes, in reading order, and the lines between them. `gap` is the width of those.
    pub fn place(&self, area: RectF, gap: f32, path: &mut Vec<bool>, panes: &mut Vec<(u32, RectF)>, seams: &mut Vec<Seam>) {
        match self {
            Node::Pane(id) => panes.push((*id, area)),
            Node::Split { down, at, parts } => {
                let (w, h) = (area.right - area.left, area.bottom - area.top);
                let (first, line, second) = if *down {
                    let y = (area.top + (h - gap) * at).round();
                    (RectF { bottom: y, ..area }, rect(area.left, y, w, gap), RectF { top: y + gap, ..area })
                } else {
                    let x = (area.left + (w - gap) * at).round();
                    (RectF { right: x, ..area }, rect(x, area.top, gap, h), RectF { left: x + gap, ..area })
                };
                seams.push(Seam { path: path.clone(), down: *down, line, whole: area });
                for (i, (part, area)) in parts.iter().zip([first, second]).enumerate() {
                    path.push(i == 1);
                    part.place(area, gap, path, panes, seams);
                    path.pop();
                }
            }
        }
    }

    pub fn move_seam(&mut self, path: &[bool], to: f32) {
        if let Node::Split { at, parts, .. } = self {
            match path {
                [] => *at = to.clamp(0.1, 0.9),
                [second, rest @ ..] => parts[*second as usize].move_seam(rest, to),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(node: &Node) -> (Vec<(u32, RectF)>, Vec<Seam>) {
        let (mut panes, mut seams) = (Vec::new(), Vec::new());
        node.place(rect(0.0, 0.0, 101.0, 100.0), 1.0, &mut Vec::new(), &mut panes, &mut seams);
        (panes, seams)
    }

    #[test]
    fn panes_share_the_room_and_give_it_back() {
        let mut tree = Node::Pane(1);
        tree.split(1, 2, false);
        tree.split(2, 3, true);
        let (panes, seams) = placed(&tree);
        assert_eq!(panes.iter().map(|p| p.0).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!((panes[0].1.right, panes[1].1.left, seams.len()), (50.0, 51.0, 2));
        assert_eq!(seams[1].path, [true]);
        tree.move_seam(&[true], 0.25);
        tree.move_seam(&[], 0.0);
        let (panes, _) = placed(&tree);
        assert_eq!((panes[0].1.right, panes[2].1.top), (10.0, 26.0));
        let tree = tree.without(2).unwrap();
        assert_eq!(placed(&tree).0.len(), 2);
        assert_eq!(tree.without(1).unwrap().without(3), None);
    }
}
