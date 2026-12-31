//! How a tab is divided into parts: each is one shell, and any of them can be split again to the right or downwards.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
}

/// The line between two parts.
pub const LINE: f32 = 1.0;
/// Nothing gets smaller than this by splitting or dragging.
pub const NARROWEST: f32 = 150.0;
pub const LOWEST: f32 = 80.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Part(u64),
    Split { down: bool, share: f32, a: Box<Node>, b: Box<Node> },
}

/// A line that can be dragged: where it is, which way it goes, and the room it divides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Divider { pub line: Rect, pub down: bool, pub room: Rect }

fn halves(r: Rect, down: bool, share: f32) -> (Rect, Rect, Rect) {
    if down {
        let h = ((r.h - LINE) * share).round();
        (Rect { h, ..r }, Rect { y: r.y + h, h: LINE, ..r }, Rect { y: r.y + h + LINE, h: (r.h - h - LINE).max(1.0), ..r })
    } else {
        let w = ((r.w - LINE) * share).round();
        (Rect { w, ..r }, Rect { x: r.x + w, w: LINE, ..r }, Rect { x: r.x + w + LINE, w: (r.w - w - LINE).max(1.0), ..r })
    }
}

impl Node {
    pub fn parts(&self, room: Rect) -> Vec<(u64, Rect)> {
        match self {
            Node::Part(id) => vec![(*id, room)],
            Node::Split { down, share, a, b } => {
                let (ra, _, rb) = halves(room, *down, *share);
                let mut all = a.parts(ra);
                all.extend(b.parts(rb));
                all
            }
        }
    }

    pub fn dividers(&self, room: Rect) -> Vec<Divider> {
        let Node::Split { down, share, a, b } = self else { return Vec::new() };
        let (ra, line, rb) = halves(room, *down, *share);
        let mut all = vec![Divider { line, down: *down, room }];
        all.extend(a.dividers(ra));
        all.extend(b.dividers(rb));
        all
    }

    /// Moves the `n`th divider, counted as `dividers` gives them.
    pub fn set_share(&mut self, n: usize, to: f32) {
        fn walk(node: &mut Node, n: &mut usize, to: f32) -> bool {
            let Node::Split { share, a, b, .. } = node else { return false };
            if *n == 0 { *share = to; return true; }
            *n -= 1;
            walk(a, n, to) || walk(b, n, to)
        }
        let mut n = n;
        walk(self, &mut n, to);
    }

    pub fn split(&mut self, id: u64, new: u64, down: bool) {
        match self {
            Node::Part(p) if *p == id => *self = Node::Split { down, share: 0.5, a: Box::new(Node::Part(id)), b: Box::new(Node::Part(new)) },
            Node::Part(_) => {}
            Node::Split { a, b, .. } => { a.split(id, new, down); b.split(id, new, down); }
        }
    }

    /// Without one part: what was beside it takes its room. `None` when it was the last one.
    pub fn without(self, id: u64) -> Option<Node> {
        match self {
            Node::Part(p) => (p != id).then_some(Node::Part(p)),
            Node::Split { down, share, a, b } => match ((*a).without(id), (*b).without(id)) {
                (Some(a), Some(b)) => Some(Node::Split { down, share, a: Box::new(a), b: Box::new(b) }),
                (a, b) => a.or(b),
            },
        }
    }
}

/// The part next to `from` that way (-1, 0 is left; 0, 1 is down).
pub fn beside(parts: &[(u64, Rect)], from: u64, dx: i32, dy: i32) -> Option<u64> {
    let r = parts.iter().find(|(id, _)| *id == from)?.1;
    let (x, y) = match (dx, dy) {
        (-1, _) => (r.x - LINE - 2.0, r.y + 20.0),
        (1, _) => (r.x + r.w + LINE + 2.0, r.y + 20.0),
        (_, -1) => (r.x + 20.0, r.y - LINE - 2.0),
        _ => (r.x + 20.0, r.y + r.h + LINE + 2.0),
    };
    parts.iter().find(|(_, r)| r.contains(x, y)).map(|(id, _)| *id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Rect = Rect { x: 0.0, y: 0.0, w: 1001.0, h: 601.0 };

    #[test]
    fn splitting_moving_and_closing() {
        let mut t = Node::Part(1);
        t.split(1, 2, false);
        t.split(2, 3, true);
        let parts = t.parts(ROOM);
        assert_eq!(parts, vec![
            (1, Rect { x: 0.0, y: 0.0, w: 500.0, h: 601.0 }),
            (2, Rect { x: 501.0, y: 0.0, w: 500.0, h: 300.0 }),
            (3, Rect { x: 501.0, y: 301.0, w: 500.0, h: 300.0 }),
        ]);
        assert_eq!(beside(&parts, 1, 1, 0), Some(2));
        assert_eq!(beside(&parts, 2, 0, 1), Some(3));
        assert_eq!(beside(&parts, 3, -1, 0), Some(1));
        assert_eq!(beside(&parts, 1, -1, 0), None);
        t.set_share(1, 0.25);
        assert_eq!(t.parts(ROOM)[1].1.h, 150.0);
        assert_eq!(t.dividers(ROOM).len(), 2);
        // closing one gives its room to the one it was split from
        let t = t.without(2).unwrap();
        assert_eq!(t.parts(ROOM)[1], (3, Rect { x: 501.0, y: 0.0, w: 500.0, h: 601.0 }));
        assert_eq!(t.without(1).unwrap().without(3), None);
    }
}
