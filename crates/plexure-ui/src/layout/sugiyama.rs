//! A layered (Sugiyama) layout, left to right. Pure: it gets boxes with sizes and the
//! layer each is in, links between ports of boxes, and the boxes which are not to move,
//! and gives places and the points each link runs through.
//!
//! 1. A link spanning more than one layer gets a dummy point in every layer between.
//!    One going back (to the same or an earlier layer) gets one in every layer from its
//!    end to its start, so that it runs around the boxes of those layers.
//! 2. The order within the layers is made by sweeps down and up, each layer ordered by
//!    the mean place of the ports its links come from or go to, then swapping
//!    neighbours while that saves crossings. The order with the fewest crossings seen
//!    is kept; ties are decided by the order the boxes were given in.
//! 3. The coordinate along the layer follows from sweeps which put every box (and
//!    point) as near to where its links want it as the order and the room around it
//!    allow, so that ports line up where they can and long links are straight.
//!    Boxes which were given a place stay there; the others go round them.

use egui::{Pos2, Rect, Vec2};
use std::cmp::Ordering;

/// What the layout is measured in.
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    /// The width of a column of boxes.
    pub column_width: f32,
    /// The room between two columns.
    pub column_gap: f32,
    /// The room between two boxes of a column.
    pub row_gap: f32,
    /// The room around a point a link runs through.
    pub route_gap: f32,
}

/// A box.
#[derive(Clone, Debug)]
pub struct Vertex {
    pub size: Vec2,
    pub layer: usize,
    /// Where it is in its column: 0 at the left, 1 at the right.
    pub align: f32,
    /// Where it stays, if it was placed before.
    pub fixed: Option<Pos2>,
}

/// A link from a port of one box to a port of another. A port is given as how far it
/// is below the top of its box. Links go from the left to the right, but need not.
#[derive(Clone, Copy, Debug)]
pub struct Link {
    pub from: usize,
    pub to: usize,
    pub from_port: f32,
    pub to_port: f32,
}

/// Where everything is.
#[derive(Clone, Debug, Default)]
pub struct Solution {
    /// The top left corner of every box.
    pub places: Vec<Pos2>,
    /// The points every link runs through between its ends, in the order from where it
    /// starts to where it ends.
    pub routes: Vec<Vec<Pos2>>,
    /// How many pairs of links cross, as ordered (a link going back is counted as one
    /// going on).
    pub crossings: usize,
}

/// How many times the sweeps are made at most.
const SWEEPS: usize = 24;
/// How many times the coordinates are improved.
const ROUNDS: usize = 12;
/// What a link between two points counts for in straightening it.
const WEIGHT_POINTS: f32 = 8.0;
const WEIGHT_ONE_POINT: f32 = 2.0;
const WEIGHT_BOXES: f32 = 1.0;

/// The x of the left edge of a column.
pub fn column_x(layer: usize, metrics: Metrics) -> f32 {
    layer as f32 * (metrics.column_width + metrics.column_gap)
}

/// A box or a point a link runs through.
#[derive(Clone, Copy)]
struct Item {
    layer: usize,
    height: f32,
    /// The index of its box, if it is one.
    vertex: Option<usize>,
}

/// The part of a link between two layers next to each other.
#[derive(Clone, Copy)]
struct Segment {
    up: usize,
    down: usize,
    up_port: f32,
    down_port: f32,
    weight: f32,
}

/// Two items of one layer which a link joins: only for the coordinates.
#[derive(Clone, Copy)]
struct Tie {
    a: usize,
    a_port: f32,
    b: usize,
    b_port: f32,
}

struct Model {
    metrics: Metrics,
    items: Vec<Item>,
    segments: Vec<Segment>,
    ties: Vec<Tie>,
    /// By item: the segments it is the lower end of, and the upper end of.
    above: Vec<Vec<usize>>,
    below: Vec<Vec<usize>>,
    tied: Vec<Vec<usize>>,
    /// By layer: the segments leaving it downwards.
    between: Vec<Vec<usize>>,
    /// By layer: the items in order.
    order: Vec<Vec<usize>>,
    /// By link: its points, in the order from where it starts, and whether it goes
    /// back.
    chains: Vec<Vec<usize>>,
}

fn compare(a: (usize, f32), b: (usize, f32)) -> Ordering {
    a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
}

impl Model {
    fn new(vertices: &[Vertex], links: &[Link], metrics: Metrics) -> Self {
        let layers = vertices.iter().map(|v| v.layer + 1).max().unwrap_or(0);
        let mut model = Self {
            metrics,
            items: vertices
                .iter()
                .enumerate()
                .map(|(i, v)| Item {
                    layer: v.layer,
                    height: v.size.y,
                    vertex: Some(i),
                })
                .collect(),
            segments: Vec::new(),
            ties: Vec::new(),
            above: Vec::new(),
            below: Vec::new(),
            tied: Vec::new(),
            between: vec![Vec::new(); layers],
            order: vec![Vec::new(); layers],
            chains: Vec::new(),
        };
        for link in links {
            model.add_link(*link);
        }
        let count = model.items.len();
        model.above = vec![Vec::new(); count];
        model.below = vec![Vec::new(); count];
        model.tied = vec![Vec::new(); count];
        for (i, s) in model.segments.iter().enumerate() {
            model.below[s.up].push(i);
            model.above[s.down].push(i);
            model.between[model.items[s.up].layer].push(i);
        }
        for (i, t) in model.ties.iter().enumerate() {
            model.tied[t.a].push(i);
            model.tied[t.b].push(i);
        }
        for (i, item) in model.items.iter().enumerate() {
            model.order[item.layer].push(i);
        }
        model
    }

    fn point(&mut self, layer: usize) -> usize {
        self.items.push(Item {
            layer,
            height: 0.0,
            vertex: None,
        });
        self.items.len() - 1
    }

    fn add_link(&mut self, link: Link) {
        let (from, to) = (link.from, link.to);
        let (a, b) = (self.items[from].layer, self.items[to].layer);
        if b > a {
            let points: Vec<usize> = (a + 1..b).map(|l| self.point(l)).collect();
            let mut path = vec![from];
            path.extend(&points);
            path.push(to);
            for pair in path.windows(2) {
                self.join(pair[0], pair[1], link);
            }
            self.chains.push(points);
        } else {
            // Going back: around the boxes of the layers it passes, in the order
            // of the layers, and routed the other way.
            let points: Vec<usize> = (b..=a).map(|l| self.point(l)).collect();
            for pair in points.windows(2) {
                self.join(pair[0], pair[1], link);
            }
            let (first, last) = (points[0], points[points.len() - 1]);
            self.ties.push(Tie {
                a: to,
                a_port: link.to_port,
                b: first,
                b_port: 0.0,
            });
            self.ties.push(Tie {
                a: from,
                a_port: link.from_port,
                b: last,
                b_port: 0.0,
            });
            self.chains.push(points.into_iter().rev().collect());
        }
    }

    /// A segment of `link` from `up` to `down`, in the next layer.
    fn join(&mut self, up: usize, down: usize, link: Link) {
        let is_vertex = |item: usize| self.items[item].vertex.is_some();
        let (up_real, down_real) = (is_vertex(up), is_vertex(down));
        let weight = match (up_real, down_real) {
            (false, false) => WEIGHT_POINTS,
            (true, true) => WEIGHT_BOXES,
            _ => WEIGHT_ONE_POINT,
        };
        // A link going back has its ends on the points, not on its boxes.
        let up_port = if up_real && up == link.from {
            link.from_port
        } else {
            0.0
        };
        let down_port = if down_real && down == link.to {
            link.to_port
        } else {
            0.0
        };
        self.segments.push(Segment {
            up,
            down,
            up_port,
            down_port,
            weight,
        });
    }

    fn gap(&self, a: usize, b: usize) -> f32 {
        if self.items[a].vertex.is_some() && self.items[b].vertex.is_some() {
            self.metrics.row_gap
        } else {
            self.metrics.route_gap
        }
    }

    /// The tops of the items if every layer was stacked from the top.
    fn stack(&self, layer: usize, tops: &mut [f32]) {
        let mut at = 0.0;
        let mut before = None;
        for &item in &self.order[layer] {
            if let Some(b) = before {
                at += self.gap(b, item);
            }
            tops[item] = at;
            at += self.items[item].height;
            before = Some(item);
        }
    }

    fn positions(&self) -> Vec<usize> {
        let mut pos = vec![0; self.items.len()];
        for layer in &self.order {
            for (i, &item) in layer.iter().enumerate() {
                pos[item] = i;
            }
        }
        pos
    }

    fn up_key(&self, s: &Segment, pos: &[usize]) -> (usize, f32) {
        (pos[s.up], s.up_port)
    }

    fn down_key(&self, s: &Segment, pos: &[usize]) -> (usize, f32) {
        (pos[s.down], s.down_port)
    }

    fn crossing(&self, a: &Segment, b: &Segment, pos: &[usize]) -> bool {
        let up = compare(self.up_key(a, pos), self.up_key(b, pos));
        let down = compare(self.down_key(a, pos), self.down_key(b, pos));
        matches!(
            (up, down),
            (Ordering::Less, Ordering::Greater) | (Ordering::Greater, Ordering::Less)
        )
    }

    fn crossings(&self) -> usize {
        let pos = self.positions();
        let mut total = 0;
        for segments in &self.between {
            for (i, &a) in segments.iter().enumerate() {
                for &b in &segments[i + 1..] {
                    total += usize::from(self.crossing(&self.segments[a], &self.segments[b], &pos));
                }
            }
        }
        total
    }

    /// Orders `layer` by `keys` (a desired top). Those without one stay where they are.
    fn reorder(&mut self, layer: usize, keys: &[Option<f32>]) {
        let order = &mut self.order[layer];
        let mut keyed: Vec<(f32, usize, usize)> = order
            .iter()
            .enumerate()
            .filter_map(|(i, &item)| Some((keys[item]?, i, item)))
            .collect();
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut keyed = keyed.into_iter();
        let old = order.clone();
        for (i, slot) in order.iter_mut().enumerate() {
            if keys[old[i]].is_some() {
                *slot = keyed.next().map_or(old[i], |k| k.2);
            }
        }
    }

    /// Where the neighbours at the other ends of the segments want `item` to be.
    fn wanted(&self, item: usize, tops: &[f32], above: bool, below: bool) -> Option<f32> {
        let mut sum = 0.0;
        let mut weights = 0.0;
        if above {
            for &s in &self.above[item] {
                let s = &self.segments[s];
                sum += s.weight * (tops[s.up] + s.up_port - s.down_port);
                weights += s.weight;
            }
        }
        if below {
            for &s in &self.below[item] {
                let s = &self.segments[s];
                sum += s.weight * (tops[s.down] + s.down_port - s.up_port);
                weights += s.weight;
            }
        }
        (weights > 0.0).then_some(sum / weights)
    }

    fn sweep(&mut self, down: bool) {
        let layers = self.order.len();
        let mut tops = vec![0.0; self.items.len()];
        for layer in 0..layers {
            self.stack(layer, &mut tops);
        }
        let layers: Vec<usize> = if down {
            (1..layers).collect()
        } else {
            (0..layers.saturating_sub(1)).rev().collect()
        };
        for layer in layers {
            let keys: Vec<Option<f32>> = (0..self.items.len())
                .map(|item| {
                    if self.items[item].layer != layer {
                        return None;
                    }
                    self.wanted(item, &tops, down, !down)
                })
                .collect();
            self.reorder(layer, &keys);
            self.stack(layer, &mut tops);
        }
    }

    /// Swaps neighbours in the same layer while it saves crossings.
    fn transpose(&mut self) {
        let mut improved = true;
        let mut rounds = 0;
        while improved && rounds < 8 {
            improved = false;
            rounds += 1;
            for layer in 0..self.order.len() {
                for i in 0..self.order[layer].len().saturating_sub(1) {
                    let pos = self.positions();
                    let (a, b) = (self.order[layer][i], self.order[layer][i + 1]);
                    let (before, after) = self.pair(a, b, &pos);
                    if after < before {
                        self.order[layer].swap(i, i + 1);
                        improved = true;
                    }
                }
            }
        }
    }

    /// How many crossings the links of `a` and `b` have with `a` before `b`, and with
    /// `b` before `a`.
    fn pair(&self, a: usize, b: usize, pos: &[usize]) -> (usize, usize) {
        let (mut before, mut after) = (0, 0);
        let mut count = |keys_a: Vec<(usize, f32)>, keys_b: Vec<(usize, f32)>| {
            for &x in &keys_a {
                for &y in &keys_b {
                    match compare(x, y) {
                        Ordering::Greater => before += 1,
                        Ordering::Less => after += 1,
                        Ordering::Equal => {}
                    }
                }
            }
        };
        let ups = |item: usize| -> Vec<(usize, f32)> {
            self.above[item]
                .iter()
                .map(|&s| self.up_key(&self.segments[s], pos))
                .collect()
        };
        let downs = |item: usize| -> Vec<(usize, f32)> {
            self.below[item]
                .iter()
                .map(|&s| self.down_key(&self.segments[s], pos))
                .collect()
        };
        count(ups(a), ups(b));
        count(downs(a), downs(b));
        (before, after)
    }

    /// Finds the order of every layer.
    fn arrange(&mut self) {
        let mut best = self.order.clone();
        let mut fewest = self.crossings();
        for round in 0..SWEEPS {
            if fewest == 0 {
                break;
            }
            self.sweep(round % 2 == 0);
            self.transpose();
            let now = self.crossings();
            if now < fewest {
                fewest = now;
                best = self.order.clone();
            }
        }
        self.order = best;
    }

    /// The obstacles of a layer: the boxes which stay and are in its column.
    fn obstacles(&self, layer: usize, fixed: &[Option<Rect>]) -> Vec<Rect> {
        let left = column_x(layer, self.metrics);
        let right = left + self.metrics.column_width;
        let mut found: Vec<Rect> = fixed
            .iter()
            .flatten()
            .filter(|r| r.max.x > left && r.min.x < right)
            .copied()
            .collect();
        found.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
        found
    }

    /// Puts the items of a layer which are free where their links want them, as near
    /// as the room allows.
    fn place_layer(&self, layer: usize, tops: &mut [f32], fixed: &[Option<Rect>]) {
        let free: Vec<usize> = self.order[layer]
            .iter()
            .copied()
            .filter(|&item| fixed[item].is_none())
            .collect();
        if free.is_empty() {
            return;
        }
        // Offsets so that the order and room are a monotone constraint.
        let mut offsets = Vec::with_capacity(free.len());
        let mut at = 0.0;
        for (i, &item) in free.iter().enumerate() {
            if i > 0 {
                at += self.gap(free[i - 1], item);
            }
            offsets.push(at);
            at += self.items[item].height;
        }
        // The desired tops, as a weighted mean over the links, with the ties.
        let mut wants = Vec::with_capacity(free.len());
        for (&item, &offset) in free.iter().zip(&offsets) {
            let mut sum = 0.0;
            let mut weights = 0.0;
            for &s in &self.above[item] {
                let s = &self.segments[s];
                sum += s.weight * (tops[s.up] + s.up_port - s.down_port);
                weights += s.weight;
            }
            for &s in &self.below[item] {
                let s = &self.segments[s];
                sum += s.weight * (tops[s.down] + s.down_port - s.up_port);
                weights += s.weight;
            }
            for &t in &self.tied[item] {
                let t = &self.ties[t];
                let (mine, other, theirs) = if t.a == item {
                    (t.a_port, t.b, t.b_port)
                } else {
                    (t.b_port, t.a, t.a_port)
                };
                sum += WEIGHT_ONE_POINT * (tops[other] + theirs - mine);
                weights += WEIGHT_ONE_POINT;
            }
            if weights > 0.0 {
                wants.push((sum / weights - offset, weights));
            } else {
                wants.push((tops[item] - offset, 0.01));
            }
        }
        // Isotonic regression: as near to the wants as a non-decreasing order allows.
        let mut blocks: Vec<(f32, f32, usize)> = Vec::new();
        for &(want, weight) in &wants {
            blocks.push((want * weight, weight, 1));
            while blocks.len() > 1 {
                let n = blocks.len();
                let (a, b) = (blocks[n - 2], blocks[n - 1]);
                if a.0 / a.1 <= b.0 / b.1 {
                    break;
                }
                blocks.truncate(n - 2);
                blocks.push((a.0 + b.0, a.1 + b.1, a.2 + b.2));
            }
        }
        let mut placed = Vec::with_capacity(free.len());
        for (sum, weight, count) in blocks {
            placed.extend(std::iter::repeat_n(sum / weight, count));
        }
        // Then past what stays where it is.
        let obstacles = self.obstacles(layer, fixed);
        let mut limit = f32::NEG_INFINITY;
        for (k, &item) in free.iter().enumerate() {
            let height = self.items[item].height;
            // Room around it, as around a box of the same column.
            let room = if self.items[item].vertex.is_some() {
                self.metrics.row_gap
            } else {
                self.metrics.route_gap
            };
            let mut top = (placed[k] + offsets[k]).max(limit);
            while let Some(r) = obstacles
                .iter()
                .find(|r| top < r.max.y + room && top + height + room > r.min.y)
            {
                top = r.max.y + room;
            }
            tops[item] = top;
            limit = top + height + free.get(k + 1).map_or(0.0, |&next| self.gap(item, next));
        }
    }

    /// Where the items are along the layers: their tops.
    fn coordinates(&self, fixed: &[Option<Rect>]) -> Vec<f32> {
        let mut tops = vec![0.0; self.items.len()];
        for layer in 0..self.order.len() {
            self.stack(layer, &mut tops);
        }
        for (item, rect) in fixed.iter().enumerate() {
            if let Some(rect) = rect {
                tops[item] = rect.min.y;
            }
        }
        let layers = self.order.len();
        for round in 0..ROUNDS {
            let order: Vec<usize> = if round % 2 == 0 {
                (0..layers).collect()
            } else {
                (0..layers).rev().collect()
            };
            for layer in order {
                self.place_layer(layer, &mut tops, fixed);
            }
        }
        if fixed.iter().all(Option::is_none) {
            let lowest = tops.iter().copied().fold(f32::INFINITY, f32::min);
            if lowest.is_finite() {
                tops.iter_mut().for_each(|t| *t -= lowest);
            }
        }
        tops
    }
}

/// Lays the boxes and links out.
pub fn layout(vertices: &[Vertex], links: &[Link], metrics: Metrics) -> Solution {
    let mut model = Model::new(vertices, links, metrics);
    model.arrange();
    let crossings = model.crossings();
    let fixed: Vec<Option<Rect>> = model
        .items
        .iter()
        .map(|item| {
            let v = &vertices[item.vertex?];
            v.fixed.map(|at| Rect::from_min_size(at, v.size))
        })
        .collect();
    let tops = model.coordinates(&fixed);
    let x = |layer: usize| column_x(layer, metrics);
    let places = vertices
        .iter()
        .enumerate()
        .map(|(i, v)| {
            v.fixed.unwrap_or_else(|| {
                let spare = (metrics.column_width - v.size.x).max(0.0);
                Pos2::new(x(v.layer) + spare * v.align, tops[i])
            })
        })
        .collect();
    let routes = model
        .chains
        .iter()
        .map(|chain| {
            chain
                .iter()
                .map(|&p| {
                    let layer = model.items[p].layer;
                    Pos2::new(x(layer) + metrics.column_width / 2.0, tops[p])
                })
                .collect()
        })
        .collect();
    Solution {
        places,
        routes,
        crossings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const METRICS: Metrics = Metrics {
        column_width: 100.0,
        column_gap: 50.0,
        row_gap: 20.0,
        route_gap: 10.0,
    };

    fn vertex(layer: usize) -> Vertex {
        Vertex {
            size: Vec2::new(100.0, 40.0),
            layer,
            align: 0.0,
            fixed: None,
        }
    }

    fn link(from: usize, to: usize) -> Link {
        Link {
            from,
            to,
            from_port: 20.0,
            to_port: 20.0,
        }
    }

    fn rects(vertices: &[Vertex], solved: &Solution) -> Vec<Rect> {
        vertices
            .iter()
            .zip(&solved.places)
            .map(|(v, &at)| Rect::from_min_size(at, v.size))
            .collect()
    }

    fn nothing_overlaps(rects: &[Rect], solved: &Solution) {
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert!(!a.intersects(*b), "{a:?} overlaps {b:?}");
            }
        }
        for point in solved.routes.iter().flatten() {
            assert!(rects.iter().all(|r| !r.contains(*point)), "{point:?}");
        }
    }

    /// A pseudo random number below `n`.
    fn random(seed: &mut u64, n: usize) -> usize {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((*seed >> 33) as usize) % n
    }

    #[test]
    fn a_tree_has_no_crossings() {
        // 0 -> 1, 2; 1 -> 3, 4; 2 -> 5, 6; given in an order which crosses.
        let vertices: Vec<Vertex> = [0, 1, 1, 2, 2, 2, 2].map(vertex).to_vec();
        let links = [(0, 2), (0, 1), (1, 4), (1, 3), (2, 6), (2, 5)].map(|(a, b)| link(a, b));
        let solved = layout(&vertices, &links, METRICS);
        assert_eq!(solved.crossings, 0);
        nothing_overlaps(&rects(&vertices, &solved), &solved);
    }

    #[test]
    fn crossing_links_are_untangled_by_ordering_the_layers() {
        let vertices: Vec<Vertex> = [0, 0, 0, 1, 1, 1].map(vertex).to_vec();
        let links = [(0, 5), (1, 4), (2, 3)].map(|(a, b)| link(a, b));
        let solved = layout(&vertices, &links, METRICS);
        assert_eq!(solved.crossings, 0);
    }

    #[test]
    fn links_leaving_ports_of_one_box_in_the_order_of_the_boxes_they_go_to() {
        // One box feeds three; the ports of the one taking from it are in the order
        // of its rows, so the boxes feeding them come in that order.
        let vertices: Vec<Vertex> = [0, 0, 0, 1].map(vertex).to_vec();
        let ports = |from, port| Link {
            from,
            to: 3,
            from_port: 20.0,
            to_port: port,
        };
        let links = [ports(0, 30.0), ports(1, 10.0), ports(2, 20.0)];
        let solved = layout(&vertices, &links, METRICS);
        assert_eq!(solved.crossings, 0);
        let y = |i: usize| solved.places[i].y;
        assert!(y(1) < y(2) && y(2) < y(0));
    }

    #[test]
    fn a_link_over_layers_has_a_point_in_each_which_is_clear_of_the_boxes() {
        let vertices: Vec<Vertex> = [0, 1, 2, 3, 3].map(vertex).to_vec();
        let links = [link(0, 1), link(1, 2), link(2, 3), link(0, 4)];
        let solved = layout(&vertices, &links, METRICS);
        assert_eq!(solved.routes[3].len(), 2);
        assert!(solved.routes[0].is_empty());
        nothing_overlaps(&rects(&vertices, &solved), &solved);
        // The point of layer 1 is in the middle of its column.
        assert_eq!(solved.routes[3][0].x, column_x(1, METRICS) + 50.0);
    }

    #[test]
    fn a_link_going_back_runs_around_the_boxes() {
        let vertices: Vec<Vertex> = [0, 1].map(vertex).to_vec();
        let links = [link(0, 1), link(1, 0)];
        let solved = layout(&vertices, &links, METRICS);
        assert_eq!(solved.routes[1].len(), 2);
        nothing_overlaps(&rects(&vertices, &solved), &solved);
        // Starting where the link starts: the later layer first.
        assert!(solved.routes[1][0].x > solved.routes[1][1].x);
        // And one in the same layer.
        let vertices: Vec<Vertex> = [0, 0].map(vertex).to_vec();
        let solved = layout(&vertices, &[link(0, 1)], METRICS);
        assert_eq!(solved.routes[0].len(), 1);
        nothing_overlaps(&rects(&vertices, &solved), &solved);
    }

    #[test]
    fn boxes_which_stay_stay_and_the_others_go_round_them() {
        let mut vertices: Vec<Vertex> = [0, 0, 1].map(vertex).to_vec();
        vertices[0].fixed = Some(Pos2::new(0.0, 0.0));
        vertices[2].fixed = Some(Pos2::new(150.0, 500.0));
        let links = [link(0, 2), link(1, 2)];
        let solved = layout(&vertices, &links, METRICS);
        assert_eq!(solved.places[0], Pos2::new(0.0, 0.0));
        assert_eq!(solved.places[2], Pos2::new(150.0, 500.0));
        nothing_overlaps(&rects(&vertices, &solved), &solved);
        // A box which would be where one stays is put below it.
        vertices[1].fixed = None;
        let wide = layout(&vertices, &[], METRICS);
        let rects = rects(&vertices, &wide);
        assert!(!rects[0].intersects(rects[1]));
    }

    #[test]
    fn a_larger_graph_is_laid_out_without_overlaps_and_the_same_way_twice() {
        let mut seed = 7;
        let layers = 8;
        let vertices: Vec<Vertex> = (0..120).map(|i| vertex(i * layers / 120)).collect();
        let mut links = Vec::new();
        for _ in 0..220 {
            let (a, b) = (random(&mut seed, 120), random(&mut seed, 120));
            if vertices[a].layer < vertices[b].layer {
                links.push(link(a, b));
            }
        }
        let started = std::time::Instant::now();
        let solved = layout(&vertices, &links, METRICS);
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
        nothing_overlaps(&rects(&vertices, &solved), &solved);
        let again = layout(&vertices, &links, METRICS);
        assert_eq!(solved.places, again.places);
        assert_eq!(solved.routes, again.routes);
        // Better than the order the boxes came in.
        let mut model = Model::new(&vertices, &links, METRICS);
        let given = model.crossings();
        model.arrange();
        assert!(model.crossings() < given);
    }
}
