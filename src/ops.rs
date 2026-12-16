//! Editing operations shared by the window and the AI agent server: weld,
//! intersect, region to line, parallel lines, split at a point, arranged
//! copies and locking. Indices are 0-based positions in the sewing order.

use crate::arrange;
use crate::boolean;
use crate::doc::*;
use crate::geom::*;

pub fn bbox_of(items: &[Item], idx: &[usize]) -> BBox {
    let mut b = BBox::empty();
    for &i in idx {
        if let Some(it) = items.get(i) {
            b.union(&it.bbox());
        }
    }
    b
}

/// Give a batch of copies their own groups, so they don't join the originals'.
fn regroup(items: &[Item], copies: &mut [Item]) {
    let mut next = items.iter().chain(copies.iter()).filter_map(|i| i.group).max().unwrap_or(0) + 1;
    let mut map: Vec<(u32, u32)> = Vec::new();
    for it in copies.iter_mut() {
        if let Some(g) = it.group {
            let n = match map.iter().find(|m| m.0 == g) {
                Some(m) => m.1,
                None => {
                    map.push((g, next));
                    next += 1;
                    next - 1
                }
            };
            it.group = Some(n);
        }
    }
}

/// Add one copy of the objects `idx` per transform, at the end of the
/// sewing order (copies come out unlocked). Returns the new indices.
pub fn add_copies(items: &mut Vec<Item>, idx: &[usize], ts: &[Affine]) -> Vec<usize> {
    let mut out = Vec::new();
    for t in ts {
        let mut batch: Vec<Item> = idx.iter().filter_map(|&i| items.get(i).cloned()).collect();
        for it in &mut batch {
            it.transform(t);
            it.locked = false;
        }
        regroup(items, &mut batch);
        let start = items.len();
        items.extend(batch);
        out.extend(start..items.len());
    }
    out
}

fn closed_shapes(items: &[Item], idx: &[usize]) -> Vec<usize> {
    let mut v: Vec<usize> = idx.iter().copied().filter(|&i| matches!(items.get(i).map(|x| &x.body), Some(Body::Shape(s)) if s.is_closed())).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Replace the shapes `idx` by one with `paths`, in the place (and with the
/// sewing) of the first in the sewing order. Returns its index.
fn merge_into_first(items: &mut Vec<Item>, idx: &[usize], paths: Vec<SubPath>) -> usize {
    let first = idx[0];
    let mut guides = Vec::new();
    for &i in idx {
        if let Body::Shape(s) = &items[i].body {
            guides.extend(s.guides.iter().copied());
        }
    }
    let rings: Vec<Vec<P>> = paths.iter().map(|sp| sp.flatten()).collect();
    if let Body::Shape(s) = &mut items[first].body {
        s.paths = paths;
        // keep the orientation lines that still cross the result
        s.guides = guides.into_iter().filter(|g| (1..20).any(|k| point_in_polys(g[0].lerp(g[1], k as f64 / 20.0), &rings))).collect();
        if s.guides.is_empty() && s.sew.dir_mode == DirMode::Manual {
            s.sew.dir_mode = DirMode::Auto;
        }
    }
    items[first].touch();
    for &i in idx[1..].iter().rev() {
        items.remove(i);
    }
    first
}

/// Weld: the shapes become one, covering the area of any of them.
pub fn weld(items: &mut Vec<Item>, idx: &[usize]) -> Result<usize, String> {
    let shapes = closed_shapes(items, idx);
    if shapes.len() < 2 {
        return Err("escolha duas ou mais formas fechadas para unir".into());
    }
    let refs: Vec<&Shape> = shapes.iter().filter_map(|&i| if let Body::Shape(s) = &items[i].body { Some(s) } else { None }).collect();
    let paths = boolean::union(&refs).ok_or("as formas não têm área para unir")?;
    Ok(merge_into_first(items, &shapes, paths))
}

/// Intersect: only the area all the shapes cover is kept.
pub fn intersect(items: &mut Vec<Item>, idx: &[usize]) -> Result<usize, String> {
    let shapes = closed_shapes(items, idx);
    if shapes.len() < 2 {
        return Err("escolha duas ou mais formas fechadas".into());
    }
    let refs: Vec<&Shape> = shapes.iter().filter_map(|&i| if let Body::Shape(s) = &items[i].body { Some(s) } else { None }).collect();
    let paths = boolean::intersection(&refs).ok_or("as formas não têm área em comum")?;
    Ok(merge_into_first(items, &shapes, paths))
}

/// The region of each filled shape becomes its outline (a line in the
/// region's colour when it had none). Returns how many changed.
pub fn region_to_line(items: &mut [Item], idx: &[usize]) -> usize {
    let mut n = 0;
    for &i in idx {
        let Some(Body::Shape(s)) = items.get_mut(i).map(|x| &mut x.body) else { continue };
        if !s.is_closed() || s.sew.fill == FillKind::None {
            continue;
        }
        if s.sew.line == LineKind::None {
            s.sew.line = LineKind::Running;
            s.sew.line_color = s.sew.fill_color;
        }
        s.sew.fill = FillKind::None;
        items[i].touch();
        n += 1;
    }
    n
}

/// Parallel lines around each closed shape: `count` outlines `distance` mm
/// apart, outside (positive) or inside (negative). Each becomes a running
/// stitch line sewn right after its shape. Returns the new indices.
pub fn offset_lines(items: &mut Vec<Item>, idx: &[usize], distance: f64, count: usize) -> Result<Vec<usize>, String> {
    let shapes = closed_shapes(items, idx);
    if shapes.is_empty() {
        return Err("escolha uma forma fechada".into());
    }
    let mut plan: Vec<(usize, Vec<Item>)> = Vec::new();
    for &i in &shapes {
        let Body::Shape(s) = &items[i].body else { continue };
        let lines = boolean::offset_lines(s, distance, count);
        let color = if s.sew.line != LineKind::None { s.sew.line_color } else { s.sew.fill_color };
        let new: Vec<Item> = lines
            .into_iter()
            .enumerate()
            .map(|(k, paths)| {
                let sew = Sewing { fill: FillKind::None, line: LineKind::Running, line_color: color, run_pitch: s.sew.run_pitch, ..Sewing::default() };
                let mut it = Item::shape(format!("{} paralela {}", items[i].name, k + 1), Shape::new(paths, sew));
                it.group = items[i].group;
                it
            })
            .collect();
        if !new.is_empty() {
            plan.push((i, new));
        }
    }
    if plan.is_empty() {
        return Err("a distância para dentro é maior que a forma: nada sobrou".into());
    }
    let old = std::mem::take(items);
    let mut out = Vec::new();
    for (i, it) in old.into_iter().enumerate() {
        items.push(it);
        if let Some(k) = plan.iter().position(|p| p.0 == i) {
            for n in std::mem::take(&mut plan[k].1) {
                out.push(items.len());
                items.push(n);
            }
        }
    }
    Ok(out)
}

/// Split an outline at one of its points. A closed outline opens there
/// (its region turns into a line); an open line is cut in two, the second
/// half becoming a new object right after it when it was the object's only
/// line. Returns the new object's index, if one was made.
pub fn split_at_node(items: &mut Vec<Item>, it: usize, si: usize, ni: usize) -> Result<Option<usize>, String> {
    let Some(Body::Shape(s)) = items.get_mut(it).map(|x| &mut x.body) else { return Err("escolha um ponto de uma forma".into()) };
    let Some(sp) = s.paths.get_mut(si) else { return Err("esse ponto não existe mais".into()) };
    let n = sp.nodes.len();
    if ni >= n {
        return Err("esse ponto não existe mais".into());
    }
    if sp.closed {
        sp.nodes.rotate_left(ni);
        let first = sp.nodes[0];
        sp.nodes.push(first);
        sp.nodes[0].cin = sp.nodes[0].p;
        sp.nodes[n].cout = sp.nodes[n].p;
        sp.closed = false;
        if !s.is_closed() {
            if s.sew.line == LineKind::None {
                s.sew.line = LineKind::Running;
                s.sew.line_color = s.sew.fill_color;
            }
            s.sew.fill = FillKind::None;
            s.guides.clear();
        }
        items[it].touch();
        return Ok(None);
    }
    if ni == 0 || ni + 1 >= n {
        return Err("escolha um ponto do meio da linha (as pontas não dividem)".into());
    }
    let mut second = sp.nodes.split_off(ni);
    let mut mid = second[0];
    sp.nodes.push(mid);
    let last = sp.nodes.len() - 1;
    sp.nodes[last].cout = sp.nodes[last].p;
    mid.cin = mid.p;
    second[0] = mid;
    let tail = SubPath { nodes: second, closed: false };
    if s.paths.len() == 1 {
        let mut shape = Shape::new(vec![tail], s.sew.clone());
        shape.guides.clear();
        let mut new = Item::shape(format!("{} b", items[it].name), shape);
        new.group = items[it].group;
        items[it].touch();
        items.insert(it + 1, new);
        Ok(Some(it + 1))
    } else {
        s.paths.insert(si + 1, tail);
        items[it].touch();
        Ok(None)
    }
}

/// Lock or unlock objects. Returns how many changed.
pub fn set_locked(items: &mut [Item], idx: &[usize], on: bool) -> usize {
    let mut n = 0;
    for &i in idx {
        if let Some(it) = items.get_mut(i) {
            if it.locked != on {
                it.locked = on;
                n += 1;
            }
        }
    }
    n
}

/// A floral pattern from the shape(s) `idx`: `petals` in all, turned around
/// a centre `distance` mm below them; welded into one shape when asked (and
/// all are closed shapes). Returns the indices of what was made (the welded
/// shape replaces the original).
pub fn floral(items: &mut Vec<Item>, idx: &[usize], petals: usize, distance: f64, weld_all: bool) -> Result<Vec<usize>, String> {
    if petals < 2 {
        return Err("um padrão floral precisa de pelo menos 2 pétalas".into());
    }
    let b = bbox_of(items, idx);
    if !b.is_valid() {
        return Err("escolha a forma da pétala".into());
    }
    let ts = arrange::floral(&b, petals, distance);
    let new = add_copies(items, idx, &ts);
    let all: Vec<usize> = idx.iter().copied().chain(new.iter().copied()).collect();
    if weld_all && closed_shapes(items, &all).len() == all.len() {
        if let Ok(i) = weld(items, &all) {
            return Ok(vec![i]);
        }
    }
    Ok(new)
}

/// Take the objects `idx` out (keeping their relative sewing order, ignoring
/// duplicates and out-of-range) and insert them together so the first one is at
/// 0-based position `pos` (clamped). Returns their new indices ascending.
pub fn place_at(items: &mut Vec<Item>, idx: &[usize], pos: usize) -> Vec<usize> {
    let mut picked: Vec<usize> = idx.iter().copied().filter(|&i| i < items.len()).collect();
    picked.sort_unstable();
    picked.dedup();
    if picked.is_empty() {
        return Vec::new();
    }
    let mut moved = Vec::with_capacity(picked.len());
    let mut rest = Vec::with_capacity(items.len() - picked.len());
    let mut pk = 0;
    for (i, it) in std::mem::take(items).into_iter().enumerate() {
        if pk < picked.len() && picked[pk] == i {
            moved.push(it);
            pk += 1;
        } else {
            rest.push(it);
        }
    }
    let at = pos.min(rest.len());
    let n = moved.len();
    let tail = rest.split_off(at);
    *items = rest;
    items.extend(moved);
    items.extend(tail);
    (at..at + n).collect()
}

/// Move `idx` to gap `slot` (0 = before first row, len = after last) counted
/// before the move, like dragging rows in a list. Returns their new indices.
pub fn move_to(items: &mut Vec<Item>, idx: &[usize], slot: usize) -> Vec<usize> {
    let mut picked: Vec<usize> = idx.iter().copied().filter(|&i| i < items.len()).collect();
    picked.sort_unstable();
    picked.dedup();
    let before = picked.iter().filter(|&&i| i < slot).count();
    place_at(items, &picked, slot.saturating_sub(before))
}

/// Colours by first appearance (looking at every colour of each object),
/// keeping only those that are the first colour of at least one object.
pub fn color_order(items: &[Item]) -> Vec<u8> {
    let mut all: Vec<u8> = Vec::new();
    for it in items {
        for c in it.colors() {
            if !all.contains(&c) {
                all.push(c);
            }
        }
    }
    let firsts: Vec<u8> = items.iter().filter_map(|it| it.colors().first().copied()).collect();
    all.retain(|c| firsts.contains(c));
    all
}

/// Stable sort by each object's first colour following `order` (unlisted
/// colours come after in `color_order` order; colourless objects last).
/// Returns None if already in that order; otherwise Some(n) with n = objects
/// whose relative order flipped with an overlapping object of another colour.
pub fn group_by_color(items: &mut Vec<Item>, order: &[u8]) -> Option<usize> {
    let mut full: Vec<u8> = order.to_vec();
    for c in color_order(items) {
        if !full.contains(&c) {
            full.push(c);
        }
    }
    let firsts: Vec<Option<u8>> = items.iter().map(|it| it.colors().first().copied()).collect();
    let key = |i: usize| firsts[i].and_then(|c| full.iter().position(|&o| o == c)).unwrap_or(usize::MAX);
    let mut idx: Vec<usize> = (0..items.len()).collect();
    idx.sort_by_key(|&i| key(i));
    if idx.iter().enumerate().all(|(new_pos, &old_pos)| new_pos == old_pos) {
        return None;
    }
    let bboxes: Vec<BBox> = items.iter().map(|it| it.bbox()).collect();
    let mut flipped = vec![false; items.len()];
    for a in 0..idx.len() {
        let oi = idx[a];
        for b in (a + 1)..idx.len() {
            let oj = idx[b];
            if oi > oj && firsts[oi] != firsts[oj] && bboxes[oi].intersects(&bboxes[oj]) {
                flipped[oi] = true;
                flipped[oj] = true;
            }
        }
    }
    let overlaps = flipped.into_iter().filter(|&x| x).count();
    let mut slots: Vec<Option<Item>> = std::mem::take(items).into_iter().map(Some).collect();
    *items = idx.into_iter().map(|i| slots[i].take().unwrap()).collect();
    Some(overlaps)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(c: P, h: f64) -> Item {
        Item::shape("q", Shape::new(vec![rect_path(c - p(h, h), c + p(h, h))], Sewing::default()))
    }

    fn line(a: P, b: P, c: P) -> Item {
        let sew = Sewing { fill: FillKind::None, ..Sewing::default() };
        Item::shape("l", Shape::new(vec![SubPath { nodes: vec![Node::corner(a), Node::corner(b), Node::corner(c)], closed: false }], sew))
    }

    #[test]
    fn weld_intersect_and_lines() {
        let mut items = vec![square(p(0.0, 0.0), 10.0), square(p(10.0, 0.0), 10.0), square(p(60.0, 0.0), 2.0)];
        assert_eq!(weld(&mut items, &[1, 0]).unwrap(), 0);
        assert_eq!(items.len(), 2);
        assert!(weld(&mut items, &[0]).is_err());
        let mut items = vec![square(p(0.0, 0.0), 10.0), square(p(10.0, 0.0), 10.0)];
        intersect(&mut items, &[0, 1]).unwrap();
        assert!((items[0].bbox().w() - 10.0).abs() < 0.1);
        // parallel lines come right after their shape
        let mut items = vec![square(p(0.0, 0.0), 10.0), square(p(60.0, 0.0), 2.0)];
        let new = offset_lines(&mut items, &[0], 2.0, 2).unwrap();
        assert_eq!(new, vec![1, 2]);
        assert_eq!(items.len(), 4);
        let Body::Shape(s) = &items[1].body else { panic!() };
        assert_eq!(s.sew.fill, FillKind::None);
        assert!((items[2].bbox().w() - 28.0).abs() < 0.2, "{}", items[2].bbox().w());
        // region to line
        assert_eq!(region_to_line(&mut items, &[0, 1]), 1);
        let Body::Shape(s) = &items[0].body else { panic!() };
        assert_eq!((s.sew.fill, s.sew.line), (FillKind::None, LineKind::Running));
    }

    #[test]
    fn split_copies_and_lock() {
        let mut items = vec![line(p(0.0, 0.0), p(10.0, 0.0), p(20.0, 0.0))];
        assert!(split_at_node(&mut items, 0, 0, 0).is_err());
        assert_eq!(split_at_node(&mut items, 0, 0, 1).unwrap(), Some(1));
        assert!((items[0].bbox().w() - 10.0).abs() < 1e-6 && (items[1].bbox().min.x - 10.0).abs() < 1e-6);
        // a closed outline opens and becomes a line
        let mut sq = vec![square(p(0.0, 0.0), 5.0)];
        assert_eq!(split_at_node(&mut sq, 0, 0, 2).unwrap(), None);
        let Body::Shape(s) = &sq[0].body else { panic!() };
        assert!(!s.paths[0].closed && s.paths[0].nodes.len() == 5 && s.sew.fill == FillKind::None);
        // copies get their own groups and are unlocked
        let mut items = vec![square(p(0.0, 0.0), 5.0), square(p(20.0, 0.0), 5.0)];
        items[0].group = Some(1);
        items[1].group = Some(1);
        items[0].locked = true;
        let ts = arrange::grid(&bbox_of(&items, &[0, 1]), 1, 3, 2.0, 0.0);
        let new = add_copies(&mut items, &[0, 1], &ts);
        assert_eq!(new, vec![2, 3, 4, 5]);
        assert_eq!((items[2].group, items[4].group), (Some(2), Some(3)));
        assert!(!items[2].locked);
        assert_eq!(set_locked(&mut items, &[0, 1], true), 1);
        // a floral pattern of 6 petals welded into one shape
        let mut petal = vec![Item::shape("p", Shape::new(vec![ellipse_path(p(0.0, -10.0), 4.0, 10.0)], Sewing::default()))];
        let made = floral(&mut petal, &[0], 6, 0.0, true).unwrap();
        assert_eq!((made, petal.len()), (vec![0], 1));
        let w = petal[0].bbox().w();
        assert!(w > 34.0 && w < 40.5, "{w}");
    }

    fn colored(name: &str, c: P, fill: u8, line_col: Option<u8>) -> Item {
        let mut sew = Sewing { fill_color: fill, line: LineKind::None, ..Sewing::default() };
        if let Some(lc) = line_col {
            sew.line = LineKind::Running;
            sew.line_color = lc;
        }
        Item::shape(name, Shape::new(vec![rect_path(c - p(5.0, 5.0), c + p(5.0, 5.0))], sew))
    }

    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.name.as_str()).collect()
    }

    #[test]
    fn reorder_and_group_by_color() {
        let mk = || {
            vec![
                colored("A", p(0.0, 0.0), 5, None),
                colored("B", p(20.0, 0.0), 2, None),
                colored("C", p(40.0, 0.0), 37, None),
                colored("D", p(60.0, 0.0), 13, None),
            ]
        };
        // move_to down
        let mut items = mk();
        assert_eq!(move_to(&mut items, &[0], 3), vec![2]);
        assert_eq!(names(&items), vec!["B", "C", "A", "D"]);
        // move_to up
        let mut items = mk();
        assert_eq!(move_to(&mut items, &[3], 1), vec![1]);
        assert_eq!(names(&items), vec!["A", "D", "B", "C"]);
        // several non-adjacent objects keep their relative order
        let mut items = mk();
        assert_eq!(move_to(&mut items, &[3, 1, 1, 99], 0), vec![0, 1]);
        assert_eq!(names(&items), vec!["B", "D", "A", "C"]);
        let mut items = mk();
        assert_eq!(move_to(&mut items, &[0, 2], 4), vec![2, 3]);
        assert_eq!(names(&items), vec!["B", "D", "A", "C"]);
        // dropping in its own place (gap right before or right after) leaves order unchanged
        let mut items = mk();
        assert_eq!(move_to(&mut items, &[1], 1), vec![1]);
        assert_eq!(names(&items), vec!["A", "B", "C", "D"]);
        assert_eq!(move_to(&mut items, &[1], 2), vec![1]);
        assert_eq!(names(&items), vec!["A", "B", "C", "D"]);

        // color_order ranks using all colours, keeping only first colours
        let mix = vec![
            colored("RB", p(0.0, 0.0), 5, Some(2)),
            colored("G", p(20.0, 0.0), 37, None),
            colored("B", p(40.0, 0.0), 2, None),
        ];
        assert_eq!(color_order(&mix), vec![5, 2, 37]);

        // group_by_color: apart (0 flipped overlaps), keeps order inside each colour
        let mut apart = vec![
            colored("R1", p(0.0, 0.0), 5, None),
            colored("B1", p(30.0, 0.0), 2, None),
            colored("R2", p(60.0, 0.0), 5, None),
            colored("B2", p(90.0, 0.0), 2, None),
        ];
        let ord = color_order(&apart);
        assert_eq!(group_by_color(&mut apart, &ord), Some(0));
        assert_eq!(names(&apart), vec!["R1", "R2", "B1", "B2"]);
        // already grouped -> None and unchanged
        assert_eq!(group_by_color(&mut apart, &ord), None);
        assert_eq!(names(&apart), vec!["R1", "R2", "B1", "B2"]);
        // explicit order honoured (blue first, then red), relative order kept inside each colour
        assert_eq!(group_by_color(&mut apart, &[2, 5]), Some(0));
        assert_eq!(names(&apart), vec!["B1", "B2", "R1", "R2"]);

        // flipped overlaps counted accurately
        let mut over = vec![
            colored("R1", p(0.0, 0.0), 5, None),
            colored("B1", p(2.0, 0.0), 2, None),
            colored("R2", p(4.0, 0.0), 5, None),
            colored("G1", p(80.0, 0.0), 37, None),
        ];
        let ord = color_order(&over);
        // R2 moves ahead of B1, both overlap -> 2 objects involved (R1 and G1 did not flip)
        assert_eq!(group_by_color(&mut over, &ord), Some(2));
        assert_eq!(names(&over), vec!["R1", "R2", "B1", "G1"]);
    }
}
