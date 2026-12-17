//! Lots along street frontages: perimeter blocks.
//!
//! Every block (a face of the planar street network) is lined with narrow,
//! deep lots that face the street and start right behind its sidewalk. So
//! buildings can stand wall to wall along a street, with yards or
//! courtyards behind them, as in a European city block.
//!
//! The layout walks each street side as a half-edge with its block on the
//! left. Along it, lots of about [`LotParams::frontage_m`] are cut between
//! the block's corners. At a corner the street arriving there keeps the
//! corner lot and the street leaving it starts after that lot's depth.
//! Depth is capped at half the distance to the street behind, so lots from
//! opposite sides of a narrow block meet in the middle rather than
//! overlapping. A final check drops any lot that would still overlap a
//! street or another lot (odd angles, dead ends), so the result is always
//! clean.
//!
//! A curve (a chain of short streets bending gently either way, or
//! running straight on) is laid out along its whole length. Frontage still
//! bare after that, beside sharp corners or where a full-size lot did not
//! fit, gets the biggest smaller lot that does. Last, lots in a block
//! deeper than two lots reach further back, up to
//! [`LotParams::max_depth_m`], round a yard in the middle, so no big
//! block is left as a field no lot owns.

use lc_network::NodeId;

/// A straight street segment between two nodes. `setback_m` is the distance
/// from its centre line to where lots may start: half the carriageway plus
/// the sidewalk. `frontage` is false for streets nothing faces, such as
/// expressways. `lot_frontage_m` overrides [`LotParams::frontage_m`] for
/// lots facing this street, such as the narrow shopfronts of an alley.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreetSide {
    pub a: NodeId,
    pub b: NodeId,
    pub setback_m: f32,
    pub frontage: bool,
    pub lot_frontage_m: Option<f32>,
}

/// One lot: a rectangle whose front edge runs from `front[0]` to `front[1]`
/// along the street, reaching `depth_m` back from the street on the left
/// of that direction (x east, y north).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lot {
    /// The nearer end of the street it faces: its front door node.
    pub node: NodeId,
    /// The street it faces, by its two end nodes.
    pub street: [NodeId; 2],
    pub front: [[f32; 2]; 2],
    pub depth_m: f32,
}

impl Lot {
    pub fn frontage_m(&self) -> f32 {
        let [p, q] = self.front;
        (q[0] - p[0]).hypot(q[1] - p[1])
    }

    pub fn area_m2(&self) -> f32 {
        self.frontage_m() * self.depth_m
    }

    /// Corners in order: front start, front end, back end, back start.
    pub fn corners(&self) -> [[f32; 2]; 4] {
        let [p, q] = self.front;
        let len = self.frontage_m().max(1e-6);
        let (nx, ny) = (-(q[1] - p[1]) / len, (q[0] - p[0]) / len);
        let (bx, by) = (nx * self.depth_m, ny * self.depth_m);
        [p, q, [q[0] + bx, q[1] + by], [p[0] + bx, p[1] + by]]
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LotParams {
    /// Preferred width along the street.
    pub frontage_m: f32,
    /// Narrowest lot worth keeping.
    pub min_frontage_m: f32,
    /// Preferred depth back from the street.
    pub depth_m: f32,
    /// Shallowest lot worth keeping.
    pub min_depth_m: f32,
    /// Deepest a lot may reach into a big block.
    pub max_depth_m: f32,
    /// Yard kept open in the middle of a block whose lots reach deeper
    /// than `depth_m`, back to back.
    pub courtyard_m: f32,
}

impl Default for LotParams {
    fn default() -> Self {
        LotParams {
            frontage_m: 14.0,
            min_frontage_m: 6.0,
            depth_m: 28.0,
            min_depth_m: 8.0,
            max_depth_m: 48.0,
            courtyard_m: 30.0,
        }
    }
}

type P = [f32; 2];

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: P, s: f32) -> P {
    [a[0] * s, a[1] * s]
}
fn dot(a: P, b: P) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P, b: P) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}
fn len(a: P) -> f32 {
    a[0].hypot(a[1])
}
fn unit(a: P) -> P {
    mul(a, 1.0 / len(a).max(1e-9))
}
/// Left normal of a direction.
fn left(d: P) -> P {
    [-d[1], d[0]]
}

/// Interior angle at a corner, radians in (0, 2π): turning from direction
/// `back` (pointing back along the arriving street) clockwise to `out`
/// (along the leaving street). 90° for a square block corner, 180° along a
/// straight street.
fn interior_angle(back: P, out: P) -> f32 {
    let a = cross(out, back).atan2(dot(back, out));
    if a <= 0.0 {
        a + std::f32::consts::TAU
    } else {
        a
    }
}

/// How far along a street lots must start so they clear lots of depth `d`
/// that the previous street keeps at the shared corner (interior angle
/// `alpha`).
fn trim_after_corner(alpha: f32, d: f32) -> f32 {
    let deg = alpha.to_degrees();
    if deg >= 179.0 {
        return 0.0;
    }
    let (s, c) = alpha.sin_cos();
    if deg <= 90.0 {
        d * (1.0 + c.max(0.0)) / s.max(0.05)
    } else {
        // Past a right angle the two strips only overlap near the corner.
        (d / s.max(0.05)).min(d * s / (-c).max(1e-3))
    }
}

/// How far back from an acute corner a lot of depth `d` must stop so its
/// back corner does not cross the other street.
fn trim_before_acute(alpha: f32, d: f32) -> f32 {
    if alpha.to_degrees() >= 90.0 {
        0.0
    } else {
        d / alpha.tan().max(0.05)
    }
}

/// Where two offset lines `p + t·u` and `q + s·v` meet, if not parallel.
fn meet(p: P, u: P, q: P, v: P) -> Option<P> {
    let den = cross(u, v);
    if den.abs() < 0.05 {
        return None;
    }
    let t = cross(sub(q, p), v) / den;
    Some(add(p, mul(u, t)))
}

/// Lays out lots along every street side with frontage. `positions` are
/// node positions in metres. Deterministic: the order follows `streets`.
pub fn frontage_lots(
    positions: &[[f32; 2]],
    streets: &[StreetSide],
    params: LotParams,
) -> Vec<Lot> {
    frontage_lots_where(positions, streets, params, &|_| true, &mut [], &|_| false)
}

/// [`frontage_lots`] along only the streets `lay` picks (by index in
/// `streets`), fitted round `fixed`: lots that stay where they are,
/// which the new lots keep clear of. A street edit lays out afresh only
/// the streets near it, so the rest of the city keeps its lots and the
/// work grows with the edit, not with the city. A curve is laid out
/// whole if `lay` picks any street of it. Returns only the new lots.
///
/// How deep a lot reaches depends on how far away the next street
/// behind it is, which an edit far beyond the re-laid streets can
/// change (a new street closing a block). Fixed lots that `may_deepen`
/// picks (by index in `fixed`, e.g. empty ones) reach as deep as a fresh
/// lot would, as when the whole city is laid out; they never get
/// shallower.
pub fn frontage_lots_where(
    positions: &[[f32; 2]],
    streets: &[StreetSide],
    params: LotParams,
    lay: &dyn Fn(usize) -> bool,
    fixed: &mut [Lot],
    may_deepen: &dyn Fn(usize) -> bool,
) -> Vec<Lot> {
    let n = positions.len();
    // Half-edges: 2i is a -> b, 2i + 1 is b -> a.
    let he_count = streets.len() * 2;
    let from = |h: usize| {
        let s = &streets[h / 2];
        if h.is_multiple_of(2) {
            s.a
        } else {
            s.b
        }
    };
    let to = |h: usize| from(h ^ 1);
    let pos = |v: NodeId| positions[v as usize];
    let dir = |h: usize| unit(sub(pos(to(h)), pos(from(h))));
    let usable = |i: usize| {
        let s = &streets[i];
        s.a != s.b && len(sub(pos(s.b), pos(s.a))) > 0.5
    };

    // Outgoing half-edges around each node, sorted counter-clockwise.
    let mut around: Vec<Vec<usize>> = vec![Vec::new(); n];
    for h in 0..he_count {
        if usable(h / 2) {
            around[from(h) as usize].push(h);
        }
    }
    for list in &mut around {
        list.sort_by(|&x, &y| {
            let (dx, dy) = (dir(x), dir(y));
            dx[1]
                .atan2(dx[0])
                .total_cmp(&dy[1].atan2(dy[0]))
                .then(x.cmp(&y))
        });
    }
    // With the block on the left of h (u -> v), the next side of that block
    // leaves v as the first half-edge clockwise from v -> u.
    let next = |h: usize| -> usize {
        let list = &around[to(h) as usize];
        let i = list.iter().position(|&x| x == h ^ 1).unwrap();
        list[(i + list.len() - 1) % list.len()]
    };
    let mut prev = vec![usize::MAX; he_count];
    let links: Vec<(usize, usize)> = (0..he_count)
        .filter(|&h| usable(h / 2))
        .map(|h| (h, next(h)))
        .collect();
    for (h, n) in links {
        prev[n] = h;
    }

    let offset_line = |h: usize| -> (P, P) {
        let s = &streets[h / 2];
        let d = dir(h);
        (add(pos(from(h)), mul(left(d), s.setback_m)), d)
    };

    let grid = Grid::new(positions, streets);
    let mut placed = Placed::default();
    let side_of: std::collections::BTreeMap<[NodeId; 2], usize> = (0..streets.len())
        .filter(|&i| usable(i))
        .map(|i| {
            let s = &streets[i];
            ([s.a.min(s.b), s.a.max(s.b)], i)
        })
        .collect();
    for lot in fixed.iter() {
        let [a, b] = lot.street;
        let own = side_of
            .get(&[a.min(b), a.max(b)])
            .copied()
            .unwrap_or(usize::MAX);
        placed.fix(*lot, own);
    }

    // A curve: `h` arrives at a node where only one other street goes on,
    // turning gently either way (or running straight on). A curve is a
    // chain of short streets, too short one by one to hold a lot once the
    // corners are trimmed, so lots run along the whole chain instead, on
    // the inside of the bend and on the outside alike.
    let goes_on = |h: usize| -> bool {
        let v = to(h) as usize;
        let hn = next(h);
        if around[v].len() != 2 || hn == h ^ 1 {
            return false;
        }
        let (a, b) = (&streets[h / 2], &streets[hn / 2]);
        let alike = a.frontage
            && b.frontage
            && (a.setback_m - b.setback_m).abs() < 0.01
            && a.lot_frontage_m == b.lot_frontage_m;
        let deg = interior_angle(mul(dir(h), -1.0), dir(hn)).to_degrees();
        alike && (MIN_BEND_DEG..=360.0 - MIN_BEND_DEG).contains(&deg)
    };

    // Usable frontage of one side: where lots may start and end along its
    // offset line, and how deep they may reach.
    let side = |h: usize| -> Option<(f32, f32, f32)> {
        let i = h / 2;
        let hp = prev[h];
        let d = dir(h);
        let (o, _) = offset_line(h);
        let length = len(sub(pos(to(h)), pos(from(h))));
        let hn = next(h);
        // Corner angles at the start and end of this side.
        let alpha_start = interior_angle(dir(hp ^ 1), d);
        let alpha_end = interior_angle(mul(d, -1.0), dir(hn));
        // Where the usable frontage line starts and ends, in metres along it.
        let corner = |other: usize, alpha: f32, at_end: bool| -> f32 {
            let deg = alpha.to_degrees();
            if !(10.0..=350.0).contains(&deg) || (179.0..=181.0).contains(&deg) {
                // Dead end or straight on: stop level with the node.
                return if at_end { length } else { 0.0 };
            }
            let (q, v) = offset_line(other);
            match meet(o, d, q, v) {
                Some(m) => dot(sub(m, o), d),
                None => {
                    if at_end {
                        length
                    } else {
                        0.0
                    }
                }
            }
        };
        let mut s0 = corner(hp, alpha_start, false);
        let mut s1 = corner(hn, alpha_end, true);
        // Depth for this side: at most half the way across the block,
        // measured from the middle of the side.
        let mid = add(o, mul(d, 0.5 * (s0 + s1)));
        let depth = params
            .depth_m
            .min(0.5 * grid.ray(mid, left(d), i, 2.0 * params.depth_m + 30.0));
        if depth < params.min_depth_m {
            return None;
        }
        let prev_has_lots = streets[hp / 2].frontage && hp != h ^ 1;
        s0 += if prev_has_lots {
            trim_after_corner(alpha_start, depth)
        } else {
            trim_before_acute(alpha_start, depth)
        };
        s1 -= trim_before_acute(alpha_end, depth);
        // Reflex corners: the offset lines meet behind the node; never run
        // past the street's own ends.
        s0 = s0.max(-streets[i].setback_m);
        s1 = s1.min(length + streets[i].setback_m);
        Some((s0, s1, depth))
    };
    // A street with its own lot width keeps lots at least 3/4 of it.
    let widths = |i: usize| match streets[i].lot_frontage_m {
        Some(f) => (f, params.min_frontage_m.min(0.75 * f)),
        None => (params.frontage_m, params.min_frontage_m),
    };

    // The offset line along a curve's chain of sides: where its lots'
    // fronts run. Point j starts side `chain[j]`; the last point ends the
    // last side (back at the first point for a closed ring).
    let curve_line = |chain: &[usize], closed: bool| -> Option<Vec<P>> {
        // Where the offset lines of two sides in a row meet; where they
        // run straight on, the second's start.
        let corner = |a: usize, b: usize| -> Option<P> {
            let (p, u) = offset_line(a);
            let (q, v) = offset_line(b);
            Some(meet(p, u, q, v).unwrap_or(q))
        };
        let mut pts = Vec::with_capacity(chain.len() + 1);
        if closed {
            pts.push(corner(*chain.last()?, chain[0])?);
        } else {
            let (s0, _, _) = side(chain[0])?;
            let (o, d) = offset_line(chain[0]);
            pts.push(add(o, mul(d, s0)));
        }
        for w in chain.windows(2) {
            pts.push(corner(w[0], w[1])?);
        }
        if closed {
            pts.push(pts[0]);
        } else {
            let last = *chain.last()?;
            let (_, s1, _) = side(last)?;
            let (o, d) = offset_line(last);
            pts.push(add(o, mul(d, s1)));
        }
        Some(pts)
    };

    let mut on_curve = vec![false; he_count];
    for (h, &hp) in prev.iter().enumerate() {
        let i = h / 2;
        if !usable(i) || !streets[i].frontage {
            continue;
        }
        if hp != usize::MAX && goes_on(hp) {
            // Laid out with the curve it belongs to.
            on_curve[h] = true;
            continue;
        }
        if goes_on(h) {
            // The start of a curve: follow it to its end.
            let mut chain = vec![h];
            let mut k = next(h);
            while goes_on(*chain.last().unwrap()) && k != h {
                chain.push(k);
                k = next(k);
            }
            if !chain.iter().any(|&c| lay(c / 2)) {
                continue;
            }
            if let Some(line) = curve_line(&chain, false) {
                lay_along(
                    &line,
                    &chain,
                    &streets[h / 2],
                    &mut placed,
                    &grid,
                    &params,
                    &CurveNodes {
                        from: &from,
                        to: &to,
                        pos: &pos,
                    },
                );
            }
            continue;
        }
        if !lay(i) {
            continue;
        }
        let Some((s0, s1, depth)) = side(h) else {
            continue;
        };
        let run = s1 - s0;
        let (frontage, min_frontage) = widths(i);
        if run < min_frontage {
            continue;
        }
        let count = ((run / frontage).round() as usize).max(1);
        let w = run / count as f32;
        if w < min_frontage {
            continue;
        }
        let d = dir(h);
        let (o, _) = offset_line(h);
        let length = len(sub(pos(to(h)), pos(from(h))));
        for k in 0..count {
            let t0 = s0 + w * k as f32;
            let p = add(o, mul(d, t0));
            let q = add(o, mul(d, t0 + w));
            // Depth: at most half the way to the next street behind.
            let mid = mul(add(p, q), 0.5);
            let reach = grid.ray(mid, left(d), i, 2.0 * depth + 30.0);
            let lot_depth = depth.min(reach * 0.5);
            if lot_depth < params.min_depth_m {
                continue;
            }
            let node = if t0 + w * 0.5 < length * 0.5 {
                from(h)
            } else {
                to(h)
            };
            let lot = Lot {
                node,
                street: [streets[i].a, streets[i].b],
                front: [p, q],
                depth_m: lot_depth,
            };
            placed.try_add(lot, i, &grid);
        }
    }
    // Closed rings that are curve all the way round (a roundabout's island,
    // a round plaza) have no start: lay each from its lowest side.
    for h in 0..he_count {
        if !on_curve[h] {
            continue;
        }
        let mut chain = vec![h];
        let mut k = next(h);
        while k != h && on_curve[k] && chain.len() <= he_count {
            chain.push(k);
            k = next(k);
        }
        if k != h || chain.iter().any(|&c| c < h) || !chain.iter().any(|&c| lay(c / 2)) {
            continue;
        }
        if let Some(line) = curve_line(&chain, true) {
            lay_along(
                &line,
                &chain,
                &streets[h / 2],
                &mut placed,
                &grid,
                &params,
                &CurveNodes {
                    from: &from,
                    to: &to,
                    pos: &pos,
                },
            );
        }
    }
    // Dead ends: the street's sides stop level with its end, so the land
    // round the end is laid out as a fan of lots facing the turning head,
    // one looking straight down the street and one on each side of it
    // set at an angle, as round a real cul-de-sac.
    for (v, list) in around.iter().enumerate() {
        let [out] = list[..] else {
            continue;
        };
        let h = out ^ 1;
        let i = h / 2;
        if !streets[i].frontage || !lay(i) {
            continue;
        }
        fan_round_end(
            pos(v as NodeId),
            dir(h),
            v as NodeId,
            i,
            widths(i).0,
            &mut placed,
            &grid,
            &params,
        );
    }
    // Whatever frontage is still bare (beside a sharp corner, on short
    // pieces of a curve, where a full-size lot would have reached into a
    // street or a neighbour) gets the biggest lot that fits there.
    for h in 0..he_count {
        let i = h / 2;
        if !usable(i) || !streets[i].frontage || !lay(i) {
            continue;
        }
        let (o, d) = offset_line(h);
        let n = left(d);
        let length = len(sub(pos(to(h)), pos(from(h))));
        let (frontage, min_frontage) = widths(i);
        let mut t = 0.0f32;
        while t + min_frontage <= length {
            // Already a lot just behind the sidewalk here: move on.
            let probe = add(add(o, mul(d, t + 0.5)), mul(n, 0.5));
            let dot_rect = [
                add(probe, [-0.2, -0.2]),
                add(probe, [0.2, -0.2]),
                add(probe, [0.2, 0.2]),
                add(probe, [-0.2, 0.2]),
            ];
            if !placed.clear(&dot_rect) {
                t += 1.0;
                continue;
            }
            let fitted = fit_lot(
                t,
                (frontage, min_frontage),
                length,
                (o, d),
                [from(h), to(h)],
                i,
                &mut placed,
                &grid,
                &params,
            );
            t += fitted.unwrap_or(1.0);
        }
    }
    // Lots in a big block reach deeper, so its middle is not left over
    // as a field nobody owns: back to back they still leave a yard. Lots
    // with open country behind them keep their depth.
    for k in 0..placed.lots.len() {
        let own = placed.own[k];
        if k < placed.fixed && (own == usize::MAX || !may_deepen(k)) {
            continue;
        }
        let lot = placed.lots[k];
        let [p, q] = lot.front;
        let d = unit(sub(q, p));
        let mid = mul(add(p, q), 0.5);
        let far = OPEN_COUNTRY_M;
        let reach = grid.ray(mid, left(d), own, far);
        if reach >= far {
            // Open country behind: not a block.
            continue;
        }
        let mut depth = params
            .max_depth_m
            .min(0.5 * (reach - params.courtyard_m))
            .floor();
        while depth > lot.depth_m {
            let deeper = Lot {
                depth_m: depth,
                ..lot
            };
            if placed.replace(k, deeper, &grid) {
                break;
            }
            depth -= FIT_STEP_M;
        }
    }
    fixed.copy_from_slice(&placed.lots[..placed.fixed]);
    placed.lots.split_off(placed.fixed)
}

/// The biggest lot whose front starts `t` along the offset line `(o, d)`
/// of street `own` (running `length` from node `ends[0]` to `ends[1]`)
/// that fits: as wide as `widths.0` and as deep as the block allows,
/// narrower and shallower down to the least worth keeping. Adds it and
/// returns its width.
#[allow(clippy::too_many_arguments)]
fn fit_lot(
    t: f32,
    (frontage, min_frontage): (f32, f32),
    length: f32,
    (o, d): (P, P),
    ends: [NodeId; 2],
    own: usize,
    placed: &mut Placed,
    grid: &Grid,
    params: &LotParams,
) -> Option<f32> {
    let s = &grid.streets[own];
    let room = (length - t).min(frontage);
    let mut w = room;
    while w >= min_frontage - 1e-3 {
        let p = add(o, mul(d, t));
        let q = add(o, mul(d, t + w));
        let mid = mul(add(p, q), 0.5);
        let reach = grid.ray(mid, left(d), own, 2.0 * params.depth_m + 30.0);
        let mut depth = params.depth_m.min(reach * 0.5);
        while depth >= params.min_depth_m {
            let lot = Lot {
                node: if t + 0.5 * w < 0.5 * length {
                    ends[0]
                } else {
                    ends[1]
                },
                street: [s.a, s.b],
                front: [p, q],
                depth_m: depth,
            };
            if placed.try_add(lot, own, grid) {
                return Some(w);
            }
            depth -= FIT_STEP_M;
        }
        w -= FIT_STEP_M;
    }
    None
}

/// How far behind a lot the next street may be for the lot to stand in a
/// block rather than with open country behind it, metres.
pub const OPEN_COUNTRY_M: f32 = 400.0;

/// How much narrower or shallower each try to fit a lot into a gap is,
/// metres.
const FIT_STEP_M: f32 = 2.0;

/// How far behind the turning head a fan lot at a dead end may sit, more
/// than the street's own setback, metres: room for a front garden.
const MAX_FAN_YARD_M: f32 = 12.0;

/// Lots round the end `end` of street `own`, which arrives there heading
/// `d`: one straight ahead, then one each side at whichever angle lets it
/// stand nearest the turning head. Each stands as close in as it can
/// without touching the street or any lot already laid out.
#[allow(clippy::too_many_arguments)]
fn fan_round_end(
    end: P,
    d: P,
    node: NodeId,
    own: usize,
    frontage: f32,
    placed: &mut Placed,
    grid: &Grid,
    params: &LotParams,
) {
    let setback = grid.streets[own].setback_m;
    let turn = |deg: f32| {
        let (s, c) = deg.to_radians().sin_cos();
        [d[0] * c - d[1] * s, d[0] * s + d[1] * c]
    };
    let s = &grid.streets[own];
    // A lot facing the end from direction `u`, its front `r` from the end;
    // its depth runs out along `u`, the left of the front's direction.
    let fan_lot = |u: P, r: f32| -> Option<Lot> {
        let along = [u[1], -u[0]];
        let mid = add(end, mul(u, r));
        let half = mul(along, 0.5 * frontage);
        let reach = grid.ray(mid, u, own, 2.0 * params.depth_m + 30.0);
        let depth = params.depth_m.min(reach * 0.5);
        (depth >= params.min_depth_m).then_some(Lot {
            node,
            street: [s.a, s.b],
            front: [sub(mid, half), add(mid, half)],
            depth_m: depth,
        })
    };
    // The nearest lot facing the end from direction `deg` that fits.
    let nearest = |deg: f32, placed: &Placed| -> Option<Lot> {
        let u = turn(deg);
        (0..=(2.0 * MAX_FAN_YARD_M) as usize)
            .map(|k| setback + 0.5 * k as f32)
            .filter_map(|r| fan_lot(u, r))
            .find(|lot| {
                let rect = lot.corners();
                !grid.hits_street(&rect, own) && placed.clear(&rect)
            })
    };
    if let Some(lot) = nearest(0.0, placed) {
        placed.try_add(lot, own, grid);
    }
    for sign in [1.0f32, -1.0] {
        let best = (0..8)
            .filter_map(|k| nearest(sign * (45.0 + 5.0 * k as f32), placed))
            .min_by(|a, b| {
                let r = |l: &Lot| len(sub(mul(add(l.front[0], l.front[1]), 0.5), end));
                r(a).total_cmp(&r(b))
            });
        if let Some(lot) = best {
            placed.try_add(lot, own, grid);
        }
    }
}

/// How to find a side's end nodes and where they are.
struct CurveNodes<'a, F: Fn(usize) -> NodeId, G: Fn(usize) -> NodeId, H: Fn(NodeId) -> P> {
    from: &'a F,
    to: &'a G,
    pos: &'a H,
}

/// Lots along the offset line `line` of a curve made of the sides in
/// `chain`, one after another. Each lot's front is a chord of the line,
/// so on the inside of a bend its back corners lean towards its
/// neighbours': where one would overlap the lot before, it moves on a
/// metre at a time until it clears, leaving a wedge of yard between them
/// as on a real curved street.
fn lay_along<F: Fn(usize) -> NodeId, G: Fn(usize) -> NodeId, H: Fn(NodeId) -> P>(
    line: &[P],
    chain: &[usize],
    first: &StreetSide,
    placed: &mut Placed,
    grid: &Grid,
    params: &LotParams,
    nodes: &CurveNodes<F, G, H>,
) {
    // Arc length at each point of the line.
    let mut at = vec![0.0f32];
    for w in line.windows(2) {
        at.push(at.last().unwrap() + len(sub(w[1], w[0])));
    }
    let total = *at.last().unwrap();
    let point = |t: f32| -> (P, usize) {
        let j = at.partition_point(|&a| a <= t).clamp(1, line.len() - 1) - 1;
        let span = (at[j + 1] - at[j]).max(1e-6);
        let f = ((t - at[j]) / span).clamp(0.0, 1.0);
        (
            add(line[j], mul(sub(line[j + 1], line[j]), f)),
            j.min(chain.len() - 1),
        )
    };
    let (frontage, min_frontage) = match first.lot_frontage_m {
        Some(f) => (f, params.min_frontage_m.min(0.75 * f)),
        None => (params.frontage_m, params.min_frontage_m),
    };
    let mut t = 0.0;
    while t + min_frontage <= total {
        let mut w = frontage.min(total - t);
        if total - t - w < min_frontage {
            // Too little left for another lot: this one takes it.
            w = total - t;
        }
        let (p, _) = point(t);
        let (q, _) = point(t + w);
        let (_, j) = point(t + 0.5 * w);
        let h = chain[j];
        let i = h / 2;
        let chord = sub(q, p);
        if len(chord) < min_frontage {
            t += 1.0;
            continue;
        }
        let d = unit(chord);
        // On the outside of a bend the chord cuts towards the street:
        // move the front back until the curve no longer bulges past it.
        let bulge = line
            .iter()
            .zip(&at)
            .filter(|&(_, &a)| a > t && a < t + w)
            .map(|(&v, _)| dot(sub(v, p), left(d)))
            .fold(0.0f32, f32::max);
        let (p, q) = (add(p, mul(left(d), bulge)), add(q, mul(left(d), bulge)));
        let mid = mul(add(p, q), 0.5);
        let reach = grid.ray(mid, left(d), i, 2.0 * params.depth_m + 30.0);
        let depth = params.depth_m.min(reach * 0.5);
        if depth < params.min_depth_m {
            t += 1.0;
            continue;
        }
        let (a, b) = ((nodes.from)(h), (nodes.to)(h));
        let node = if len(sub(mid, (nodes.pos)(a))) <= len(sub(mid, (nodes.pos)(b))) {
            a
        } else {
            b
        };
        let s = &grid.streets[i];
        let lot = Lot {
            node,
            street: [s.a, s.b],
            front: [p, q],
            depth_m: depth,
        };
        t += if placed.try_add(lot, i, grid) { w } else { 1.0 };
    }
}

/// Least angle on the block's side at a node where a street bends towards
/// its block (or most, 360° less this, where it bends away) for the bend
/// to count as part of one curve, degrees: about what a curve drawn with
/// the road tools turns at a node, with room.
const MIN_BEND_DEG: f32 = 150.0;

/// Lots laid out so far, with a coarse index to find overlaps quickly.
#[derive(Default)]
struct Placed {
    lots: Vec<Lot>,
    /// The street each lot faces, by index (`usize::MAX` if none is known).
    own: Vec<usize>,
    cells: std::collections::BTreeMap<(i32, i32), Vec<usize>>,
    /// How many lots at the front of `lots` stay as they are: new lots
    /// keep clear of them, and they are not returned.
    fixed: usize,
}

impl Placed {
    /// Adds a lot that stays where it is, unchecked. Only before any
    /// new lot is placed.
    fn fix(&mut self, lot: Lot, own: usize) {
        debug_assert_eq!(self.fixed, self.lots.len());
        for c in cells_of(&lot.corners()) {
            self.cells.entry(c).or_default().push(self.lots.len());
        }
        self.lots.push(lot);
        self.own.push(own);
        self.fixed += 1;
    }

    fn clear(&self, rect: &[P; 4]) -> bool {
        self.clear_but(rect, usize::MAX)
    }

    /// Whether `rect` overlaps no lot but lot `skip`.
    fn clear_but(&self, rect: &[P; 4], skip: usize) -> bool {
        !cells_of(rect).iter().any(|c| {
            self.cells.get(c).is_some_and(|ids| {
                ids.iter()
                    .any(|&j| j != skip && rects_overlap(rect, &self.lots[j].corners()))
            })
        })
    }

    /// Puts `lot` in place of lot `k` (facing the same street) if it
    /// reaches into no street and no other lot.
    fn replace(&mut self, k: usize, lot: Lot, grid: &Grid) -> bool {
        let rect = lot.corners();
        if grid.hits_street(&rect, self.own[k]) || !self.clear_but(&rect, k) {
            return false;
        }
        for c in cells_of(&rect) {
            let ids = self.cells.entry(c).or_default();
            if !ids.contains(&k) {
                ids.push(k);
            }
        }
        self.lots[k] = lot;
        true
    }

    /// Adds `lot` (facing street `own`) unless it reaches into a street or
    /// another lot.
    fn try_add(&mut self, lot: Lot, own: usize, grid: &Grid) -> bool {
        let rect = lot.corners();
        if grid.hits_street(&rect, own) || !self.clear(&rect) {
            return false;
        }
        for c in cells_of(&rect) {
            self.cells.entry(c).or_default().push(self.lots.len());
        }
        self.lots.push(lot);
        self.own.push(own);
        true
    }
}

/// Which existing lots can stay as they are after the streets changed.
/// `old` holds each built lot and how deep its building reaches back from
/// the street. A lot stays if its front still lies along a street that
/// buildings may face, at that street's setback, and nothing of the
/// building reaches into any street: a new alley through a block takes
/// only the land it needs. The lot keeps its depth if that is still clear
/// of every street, else it shrinks to the building. Each kept lot faces
/// the street it now lies along (a street split by a new junction gives
/// it a new pair of end nodes).
pub fn standing_lots(
    positions: &[[f32; 2]],
    streets: &[StreetSide],
    old: &[(Lot, f32)],
) -> Vec<Option<Lot>> {
    let grid = Grid::new(positions, streets);
    old.iter()
        .map(|&(lot, built)| {
            let mid = mul(add(lot.front[0], lot.front[1]), 0.5);
            // The frontage street: the one whose setback line the front
            // runs along, with the lot on its far side.
            // Streets near the front: setbacks are at most a few metres
            // more than the widest street's half width.
            let near = |p: P, r: f32| [sub(p, [r, r]), add(p, [r, r])];
            let mut candidates: Vec<usize> =
                cells_of(&[near(lot.front[0], 15.0), near(lot.front[1], 15.0)].concat())
                    .iter()
                    .flat_map(|c| grid.cells.get(c).into_iter().flatten().copied())
                    .collect();
            candidates.sort_unstable();
            candidates.dedup();
            let own = candidates
                .into_iter()
                .filter(|&i| streets[i].frontage)
                .map(|i| {
                    let (a, b) = grid.segment(i);
                    let d = unit(sub(b, a));
                    // Distance from the street's line (fronts of corner lots
                    // run on past its ends), with the front's middle along it.
                    let off = |p: P| (cross(d, sub(p, a)).abs() - streets[i].setback_m).abs();
                    let t = dot(sub(mid, a), d);
                    let along = (-0.01..=len(sub(b, a)) + 0.01).contains(&t);
                    let err = off(mid).max(off(lot.front[0])).max(off(lot.front[1]));
                    (if along { err } else { f32::MAX }, i)
                })
                .filter(|&(err, _)| err < 0.3)
                .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)))
                .map(|(_, i)| i);
            let (own, node) = match own {
                Some(own) => {
                    // The front door opens onto the nearer end of that street.
                    let (a, b) = grid.segment(own);
                    let s = &streets[own];
                    (
                        own,
                        if len(sub(mid, a)) <= len(sub(mid, b)) {
                            s.a
                        } else {
                            s.b
                        },
                    )
                }
                // A fan lot round a dead end still facing it.
                None => fan_street(positions, streets, &candidates_near(&grid, &lot), &lot)?,
            };
            let street = [streets[own].a, streets[own].b];
            [lot.depth_m, built.min(lot.depth_m)]
                .into_iter()
                .find_map(|depth| {
                    let l = Lot {
                        node,
                        street,
                        depth_m: depth,
                        ..lot
                    };
                    (!grid.hits_street(&l.corners(), own)).then_some(l)
                })
        })
        .collect()
}

/// Streets near a lot's front, in order.
fn candidates_near(grid: &Grid, lot: &Lot) -> Vec<usize> {
    let near = |p: P, r: f32| [sub(p, [r, r]), add(p, [r, r])];
    let mut c: Vec<usize> =
        cells_of(&[near(lot.front[0], 30.0), near(lot.front[1], 30.0)].concat())
            .iter()
            .flat_map(|c| grid.cells.get(c).into_iter().flatten().copied())
            .collect();
    c.sort_unstable();
    c.dedup();
    c
}

/// The dead-end street a lot of a fan faces (see [`fan_round_end`]), and
/// that end: the street ends at a node no other street reaches, and the
/// lot's front is square to the way to that node, at least the street's
/// setback from it, beyond the end and not too far off.
fn fan_street(
    positions: &[P],
    streets: &[StreetSide],
    candidates: &[usize],
    lot: &Lot,
) -> Option<(usize, NodeId)> {
    let mid = mul(add(lot.front[0], lot.front[1]), 0.5);
    let along = unit(sub(lot.front[1], lot.front[0]));
    let degree = |v: NodeId| {
        streets
            .iter()
            .filter(|s| s.a != s.b && (s.a == v || s.b == v))
            .count()
    };
    candidates.iter().find_map(|&i| {
        let s = &streets[i];
        if !s.frontage {
            return None;
        }
        [(s.b, s.a), (s.a, s.b)]
            .into_iter()
            .find_map(|(end, other)| {
                let (e, o) = (positions[end as usize], positions[other as usize]);
                let to = sub(mid, e);
                let r = len(to);
                let square = dot(unit(to), along).abs() < 0.02;
                let ahead = dot(to, unit(sub(e, o))) > 0.0;
                let near = (s.setback_m - 0.3..=s.setback_m + MAX_FAN_YARD_M + 0.3).contains(&r);
                (square && ahead && near && degree(end) == 1).then_some((i, end))
            })
    })
}

/// The lots in `fresh` that overlap none of `kept`, in order.
pub fn clear_of(fresh: Vec<Lot>, kept: &[Lot]) -> Vec<Lot> {
    let mut cells: std::collections::BTreeMap<(i32, i32), Vec<usize>> = Default::default();
    for (i, k) in kept.iter().enumerate() {
        for c in cells_of(&k.corners()) {
            cells.entry(c).or_default().push(i);
        }
    }
    fresh
        .into_iter()
        .filter(|l| {
            let r = l.corners();
            !cells_of(&r).iter().any(|c| {
                cells
                    .get(c)
                    .is_some_and(|ks| ks.iter().any(|&k| rects_overlap(&r, &kept[k].corners())))
            })
        })
        .collect()
}

/// Share of the land just behind the sidewalks that lies on some lot:
/// points every metre along each side of every street with frontage, 2,
/// 8 and 14 m behind its setback, that are clear of every street.
pub fn frontage_cover(positions: &[P], streets: &[StreetSide], lots: &[Lot]) -> f32 {
    let grid = Grid::new(positions, streets);
    let mut placed = Placed::default();
    for (k, l) in lots.iter().enumerate() {
        for c in cells_of(&l.corners()) {
            placed.cells.entry(c).or_default().push(k);
        }
    }
    placed.lots = lots.to_vec();
    let (mut land, mut covered) = (0usize, 0usize);
    for s in streets.iter().filter(|s| s.frontage) {
        let (a, b) = (positions[s.a as usize], positions[s.b as usize]);
        let d = unit(sub(b, a));
        for side in [1.0f32, -1.0] {
            let n = mul(left(d), side);
            for k in 0..len(sub(b, a)) as usize {
                for back in [2.0, 8.0, 14.0] {
                    let p = add(add(a, mul(d, k as f32 + 0.5)), mul(n, s.setback_m + back));
                    let dot = [
                        add(p, [-0.1, -0.1]),
                        add(p, [0.1, -0.1]),
                        add(p, [0.1, 0.1]),
                        add(p, [-0.1, 0.1]),
                    ];
                    if grid.hits_street(&dot, usize::MAX) {
                        continue;
                    }
                    land += 1;
                    covered += !placed.clear(&dot) as usize;
                }
            }
        }
    }
    covered as f32 / land.max(1) as f32
}

const CELL_M: f32 = 50.0;

fn cells_of(poly: &[P]) -> Vec<(i32, i32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in poly {
        x0 = x0.min(p[0]);
        y0 = y0.min(p[1]);
        x1 = x1.max(p[0]);
        y1 = y1.max(p[1]);
    }
    let c = |v: f32| (v / CELL_M).floor() as i32;
    let mut out = Vec::new();
    for cx in c(x0)..=c(x1) {
        for cy in c(y0)..=c(y1) {
            out.push((cx, cy));
        }
    }
    out
}

/// Streets bucketed by grid cell for quick nearby lookups.
struct Grid<'a> {
    positions: &'a [[f32; 2]],
    streets: &'a [StreetSide],
    cells: std::collections::BTreeMap<(i32, i32), Vec<usize>>,
}

impl<'a> Grid<'a> {
    fn new(positions: &'a [[f32; 2]], streets: &'a [StreetSide]) -> Grid<'a> {
        let mut cells: std::collections::BTreeMap<(i32, i32), Vec<usize>> = Default::default();
        for (i, s) in streets.iter().enumerate() {
            let (a, b) = (positions[s.a as usize], positions[s.b as usize]);
            let r = s.setback_m;
            let bbox = [
                [a[0].min(b[0]) - r, a[1].min(b[1]) - r],
                [a[0].max(b[0]) + r, a[1].max(b[1]) + r],
            ];
            for c in cells_of(&bbox) {
                cells.entry(c).or_default().push(i);
            }
        }
        Grid {
            positions,
            streets,
            cells,
        }
    }

    fn segment(&self, i: usize) -> (P, P) {
        let s = &self.streets[i];
        (self.positions[s.a as usize], self.positions[s.b as usize])
    }

    /// Distance along a ray from `o` in unit direction `d` to the setback
    /// line of the first street it meets (other than `skip`), or `max`.
    fn ray(&self, o: P, d: P, skip: usize, max: f32) -> f32 {
        let end = add(o, mul(d, max));
        let mut best = max;
        let mut seen = std::collections::BTreeSet::new();
        for c in cells_of(&[o, end]) {
            // Only cells near the ray's line matter.
            let centre = [(c.0 as f32 + 0.5) * CELL_M, (c.1 as f32 + 0.5) * CELL_M];
            if seg_point_dist(o, end, centre) > CELL_M {
                continue;
            }
            for &i in self.cells.get(&c).into_iter().flatten() {
                if i == skip || !seen.insert(i) {
                    continue;
                }
                let (a, b) = self.segment(i);
                let e = sub(b, a);
                let den = cross(d, e);
                if den.abs() < 1e-6 {
                    continue;
                }
                let t = cross(sub(a, o), e) / den;
                let u = cross(sub(a, o), d) / den;
                if t > 0.0 && (-0.01..=1.01).contains(&u) {
                    // Back off to the setback line, measured along the ray.
                    let sin = (den / len(e)).abs().max(0.2);
                    best = best.min((t - self.streets[i].setback_m / sin).max(0.0));
                }
            }
        }
        best
    }

    /// Does a lot rectangle reach into the corridor of any street (its own
    /// frontage street only counts if it crosses the front line)?
    fn hits_street(&self, rect: &[P; 4], own: usize) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        for c in cells_of(rect) {
            for &i in self.cells.get(&c).into_iter().flatten() {
                if !seen.insert(i) {
                    continue;
                }
                let (a, b) = self.segment(i);
                let r = self.streets[i].setback_m - if i == own { 0.05 } else { 0.25 };
                if seg_poly_dist(a, b, rect) < r {
                    return true;
                }
            }
        }
        false
    }
}

fn seg_point_dist(a: P, b: P, p: P) -> f32 {
    let ab = sub(b, a);
    let t = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-9)).clamp(0.0, 1.0);
    len(sub(p, add(a, mul(ab, t))))
}

fn segs_cross(a: P, b: P, c: P, d: P) -> bool {
    let (d1, d2) = (cross(sub(b, a), sub(c, a)), cross(sub(b, a), sub(d, a)));
    let (d3, d4) = (cross(sub(d, c), sub(a, c)), cross(sub(d, c), sub(b, c)));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

fn seg_seg_dist(a: P, b: P, c: P, d: P) -> f32 {
    if segs_cross(a, b, c, d) {
        return 0.0;
    }
    seg_point_dist(a, b, c)
        .min(seg_point_dist(a, b, d))
        .min(seg_point_dist(c, d, a))
        .min(seg_point_dist(c, d, b))
}

fn inside(poly: &[P; 4], p: P) -> bool {
    // Convex, counter-clockwise.
    (0..4).all(|i| cross(sub(poly[(i + 1) % 4], poly[i]), sub(p, poly[i])) >= 0.0)
}

/// Distance from a segment to a convex quadrilateral (0 if they touch).
fn seg_poly_dist(a: P, b: P, poly: &[P; 4]) -> f32 {
    if inside(poly, a) || inside(poly, b) {
        return 0.0;
    }
    (0..4)
        .map(|i| seg_seg_dist(a, b, poly[i], poly[(i + 1) % 4]))
        .fold(f32::MAX, f32::min)
}

/// Do two rectangles overlap by more than a sliver (touching is fine:
/// neighbours share party walls)?
pub fn rects_overlap(a: &[P; 4], b: &[P; 4]) -> bool {
    const TOL: f32 = 0.05;
    for poly in [a, b] {
        for i in 0..2 {
            let axis = unit(sub(poly[i + 1], poly[i]));
            let proj = |r: &[P; 4]| {
                r.iter()
                    .map(|&p| dot(p, axis))
                    .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
            };
            let (a0, a1) = proj(a);
            let (b0, b1) = proj(b);
            if a1 <= b0 + TOL || b1 <= a0 + TOL {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use lc_network::rng::Rng;
    use lc_network::streetmap::{StreetKind, StreetMap};

    fn grid(cols: u32, rows: u32, spacing: f32, setback: f32) -> (Vec<P>, Vec<StreetSide>) {
        let id = |c: u32, r: u32| r * cols + c;
        let mut pos = Vec::new();
        for r in 0..rows {
            for c in 0..cols {
                pos.push([c as f32 * spacing, r as f32 * spacing]);
            }
        }
        let mut streets = Vec::new();
        for r in 0..rows {
            for c in 0..cols {
                if c + 1 < cols {
                    streets.push(StreetSide {
                        a: id(c, r),
                        b: id(c + 1, r),
                        setback_m: setback,
                        frontage: true,
                        lot_frontage_m: None,
                    });
                }
                if r + 1 < rows {
                    streets.push(StreetSide {
                        a: id(c, r),
                        b: id(c, r + 1),
                        setback_m: setback,
                        frontage: true,
                        lot_frontage_m: None,
                    });
                }
            }
        }
        (pos, streets)
    }

    /// The oracle: no lot overlaps another or reaches into a street.
    fn check_clean(pos: &[P], streets: &[StreetSide], lots: &[Lot]) {
        for (i, l) in lots.iter().enumerate() {
            let r = l.corners();
            let own = streets
                .iter()
                .find(|s| [s.a, s.b] == l.street)
                .and_then(|s| s.lot_frontage_m)
                .map_or(6.0, |f| f32::min(6.0, 0.75 * f));
            assert!(
                l.depth_m >= 8.0 && l.frontage_m() >= own - 1e-3,
                "lot {i} too small: {l:?}"
            );
            for (j, m) in lots.iter().enumerate().skip(i + 1) {
                assert!(
                    !rects_overlap(&r, &m.corners()),
                    "lots {i} and {j} overlap: {l:?} {m:?}"
                );
            }
            for s in streets {
                let (a, b) = (pos[s.a as usize], pos[s.b as usize]);
                let d = seg_poly_dist(a, b, &r);
                assert!(
                    d >= s.setback_m - 0.3,
                    "lot {i} is {d} m from a street with setback {}",
                    s.setback_m
                );
            }
        }
    }

    #[test]
    fn square_blocks_are_lined_with_lots() {
        // 3 x 3 blocks of 100 m between centre lines, 6.5 m setbacks.
        let (pos, streets) = grid(4, 4, 100.0, 6.5);
        let lots = frontage_lots(&pos, &streets, LotParams::default());
        check_clean(&pos, &streets, &lots);
        // An inner block is 87 m square. Each side keeps the corner it runs
        // into and starts one lot depth (28 m) past the corner it leaves.
        let centre = [150.0, 150.0];
        let inner: Vec<&Lot> = lots
            .iter()
            .filter(|l| {
                let c = l.corners();
                let m = [(c[0][0] + c[2][0]) / 2.0, (c[0][1] + c[2][1]) / 2.0];
                (m[0] - centre[0]).abs() < 50.0 && (m[1] - centre[1]).abs() < 50.0
            })
            .collect();
        let frontage: f32 = inner.iter().map(|l| l.frontage_m()).sum();
        // Every street-facing metre of the block is a lot front except the
        // corners, which are counted once.
        assert!(
            (frontage - (4.0 * 87.0 - 4.0 * 28.0)).abs() < 1.0,
            "frontage {frontage}"
        );
        // Lots reach back 28 m, leaving a courtyard in the middle.
        assert!(inner.iter().all(|l| (l.depth_m - 28.0).abs() < 1e-3));
        // The outside of the town is built along too.
        assert!(lots.len() > 9 * inner.len());
    }

    #[test]
    fn narrow_blocks_meet_in_the_middle() {
        let (pos, streets) = grid(3, 2, 40.0, 4.0);
        let lots = frontage_lots(&pos, &streets, LotParams::default());
        check_clean(&pos, &streets, &lots);
        // The block is 32 m deep between setbacks: lots on both sides are 16 m.
        let shallow = lots
            .iter()
            .filter(|l| (l.depth_m - 16.0).abs() < 0.5)
            .count();
        assert!(shallow >= 4, "{lots:?}");
    }

    #[test]
    fn expressways_get_no_frontage() {
        let (pos, mut streets) = grid(3, 3, 100.0, 6.5);
        let all = frontage_lots(&pos, &streets, LotParams::default()).len();
        for s in &mut streets {
            s.frontage = false;
        }
        assert_eq!(frontage_lots(&pos, &streets, LotParams::default()).len(), 0);
        assert!(all > 0);
    }

    #[test]
    fn lots_are_clean_on_random_drawn_maps() {
        for seed in 0..25 {
            let mut rng = Rng::new(seed);
            let mut map = StreetMap::default();
            let r = |rng: &mut Rng| (rng.below(600) as f32, rng.below(600) as f32);
            for _ in 0..12 {
                let (x0, y0) = r(&mut rng);
                let (x1, y1) = r(&mut rng);
                let kind = [
                    StreetKind::Local,
                    StreetKind::Avenue,
                    StreetKind::CarFree,
                    StreetKind::Alley,
                ][rng.below(4) as usize];
                map.draw([x0, y0], [x1, y1], kind);
            }
            let pos: Vec<P> = map.nodes.clone();
            let streets: Vec<StreetSide> = map
                .streets
                .iter()
                .map(|s| StreetSide {
                    a: s.a,
                    b: s.b,
                    setback_m: s.kind.setback_m(),
                    frontage: true,
                    lot_frontage_m: s.kind.lot_frontage_m(),
                })
                .collect();
            let lots = frontage_lots(&pos, &streets, LotParams::default());
            check_clean(&pos, &streets, &lots);
            assert!(!lots.is_empty(), "seed {seed}");
        }
    }

    #[test]
    fn an_alley_is_lined_with_narrow_lots() {
        // Two 200 m blocks side by side, split by a north-south alley.
        let mut map = StreetMap::default();
        for y in [0.0, 100.0] {
            map.draw([0.0, y], [400.0, y], StreetKind::Local);
        }
        for x in [0.0, 400.0] {
            map.draw([x, 0.0], [x, 100.0], StreetKind::Local);
        }
        map.draw([200.0, 0.0], [200.0, 100.0], StreetKind::Alley);
        let streets: Vec<StreetSide> = map
            .streets
            .iter()
            .map(|s| StreetSide {
                a: s.a,
                b: s.b,
                setback_m: s.kind.setback_m(),
                frontage: true,
                lot_frontage_m: s.kind.lot_frontage_m(),
            })
            .collect();
        let lots = frontage_lots(&map.nodes, &streets, LotParams::default());
        check_clean(&map.nodes, &streets, &lots);
        let on_alley = |l: &&Lot| {
            map.streets
                .iter()
                .any(|s| [s.a, s.b] == l.street && s.kind == StreetKind::Alley)
        };
        let alley: Vec<&Lot> = lots.iter().filter(on_alley).collect();
        let mean = |v: &[&Lot]| v.iter().map(|l| l.frontage_m()).sum::<f32>() / v.len() as f32;
        let others: Vec<&Lot> = lots.iter().filter(|l| !on_alley(l)).collect();
        // Both sides of the alley, between the corner lots of the streets.
        assert!(alley.len() >= 10, "{} alley lots", alley.len());
        assert!(mean(&alley) < 8.0 && mean(&others) > 12.0);
        // Shopfronts start 2 m from the alley's centre line.
        for l in &alley {
            let x = l.front[0][0];
            assert!((x - 200.0).abs() > 1.9 && (x - 200.0).abs() < 2.1, "{l:?}");
        }
    }

    #[test]
    fn round_islands_are_lined_with_lots() {
        // Rings drawn with the road tools: a node every 10 degrees.
        for r in [60.0f32, 100.0, 150.0] {
            let n = 36;
            let pos: Vec<P> = (0..n)
                .map(|k| {
                    let a = k as f32 / n as f32 * std::f32::consts::TAU;
                    [r * a.cos(), r * a.sin()]
                })
                .collect();
            let streets: Vec<StreetSide> = (0..n)
                .map(|k| StreetSide {
                    a: k as u32,
                    b: ((k + 1) % n) as u32,
                    setback_m: 6.5,
                    frontage: true,
                    lot_frontage_m: None,
                })
                .collect();
            let lots = frontage_lots(&pos, &streets, LotParams::default());
            check_clean(&pos, &streets, &lots);
            let inside: Vec<&Lot> = lots
                .iter()
                .filter(|l| len(mul(add(l.front[0], l.front[1]), 0.5)) < r)
                .collect();
            // Before, every 10-metre piece of a 60 m ring was too short for
            // a lot once its corners were trimmed: the island stayed empty.
            let area: f32 = inside.iter().map(|l| l.area_m2()).sum();
            let island = std::f32::consts::PI * (r - 6.5).powi(2);
            assert!(
                area > 0.25 * island,
                "r {r}: lots cover {area:.0} of {island:.0} m²"
            );
            assert!(lots.len() > inside.len(), "r {r}: the outside is lined too");
        }
    }

    #[test]
    fn dead_ends_are_ringed_with_lots() {
        // A lone street, a dead end at each end, of every kind with doors.
        for (setback, lot_w) in [(6.5, None), (10.5, None), (2.0, Some(7.0))] {
            let pos = vec![[0.0, 0.0], [200.0, 0.0]];
            let streets = vec![StreetSide {
                a: 0,
                b: 1,
                setback_m: setback,
                frontage: true,
                lot_frontage_m: lot_w,
            }];
            let lots = frontage_lots(&pos, &streets, LotParams::default());
            check_clean(&pos, &streets, &lots);
            for (end, x) in [(0u32, 0.0f32), (1, 200.0)] {
                let past = |l: &&Lot| {
                    let m = mul(add(l.front[0], l.front[1]), 0.5);
                    (m[0] - 100.0).abs() > (x - 100.0).abs() && (m[0] - x).abs() < 30.0
                };
                let fan: Vec<&Lot> = lots.iter().filter(past).collect();
                // Before, nothing stood beyond the end of the street.
                assert_eq!(fan.len(), 3, "setback {setback}: {fan:?}");
                assert!(fan.iter().all(|l| l.node == end));
                // The middle one looks straight down the street.
                assert!(fan.iter().any(|l| {
                    let m = mul(add(l.front[0], l.front[1]), 0.5);
                    m[1].abs() < 0.01 && ((m[0] - x).abs() - setback).abs() < 0.01
                }));
                // Each fan lot is found facing the street again.
                let built: Vec<(Lot, f32)> = fan.iter().map(|&&l| (l, 12.0)).collect();
                let kept = standing_lots(&pos, &streets, &built);
                assert!(kept.iter().zip(&fan).all(|(k, l)| k.as_ref() == Some(*l)));
            }
        }
    }

    #[test]
    fn no_fan_at_a_street_without_doors() {
        let pos = vec![[0.0, 0.0], [200.0, 0.0]];
        let streets = vec![StreetSide {
            a: 0,
            b: 1,
            setback_m: 3.0,
            frontage: false,
            lot_frontage_m: None,
        }];
        assert!(frontage_lots(&pos, &streets, LotParams::default()).is_empty());
    }

    #[test]
    fn rings_and_spokes_are_lined_all_round() {
        // A town like Harbour Point: rings drawn as curves, crossed by
        // spokes from a square in the middle.
        let mut map = StreetMap::default();
        for r in [90.0f32, 170.0, 260.0] {
            let n = (r / 8.0) as usize;
            let ring: Vec<P> = (0..n)
                .map(|k| {
                    let a = k as f32 / n as f32 * std::f32::consts::TAU;
                    [r * a.cos(), r * a.sin()]
                })
                .collect();
            let kind = if r > 200.0 {
                StreetKind::Avenue
            } else {
                StreetKind::Local
            };
            map.draw_path(&ring, true, kind);
        }
        for k in 0..10 {
            let a = (k as f32 + 0.3) / 10.0 * std::f32::consts::TAU;
            let (c, s) = (a.cos(), a.sin());
            map.draw(
                [30.0 * c, 30.0 * s],
                [330.0 * c, 330.0 * s],
                StreetKind::Local,
            );
        }
        let streets: Vec<StreetSide> = map
            .streets
            .iter()
            .map(|s| StreetSide {
                a: s.a,
                b: s.b,
                setback_m: s.kind.setback_m(),
                frontage: true,
                lot_frontage_m: s.kind.lot_frontage_m(),
            })
            .collect();
        let lots = frontage_lots(&map.nodes, &streets, LotParams::default());
        check_clean(&map.nodes, &streets, &lots);
        // Before, the outside of every ring and the sharp corners where
        // spokes cross were left bare: 70% had lots, now 85%.
        let cover = frontage_cover(&map.nodes, &streets, &lots);
        assert!(
            cover > 0.8,
            "{:.0}% of the frontage has lots",
            100.0 * cover
        );
    }

    #[test]
    fn big_blocks_get_deeper_lots_round_a_yard() {
        // 200 m blocks: lots reach as deep as they may and still leave a
        // yard in the middle; small blocks keep their 28 m lots.
        for (spacing, want) in [(100.0f32, 28.0f32), (200.0, 48.0)] {
            let (pos, streets) = grid(3, 3, spacing, 6.5);
            let lots = frontage_lots(&pos, &streets, LotParams::default());
            check_clean(&pos, &streets, &lots);
            let c = spacing;
            let mid_side = lots
                .iter()
                .filter(|l| {
                    let m = mul(add(l.front[0], l.front[1]), 0.5);
                    (m[0] - 1.5 * c).abs() < 10.0 && m[1] > c && m[1] < 2.0 * c
                })
                .collect::<Vec<_>>();
            assert!(!mid_side.is_empty());
            for l in mid_side {
                assert!((l.depth_m - want).abs() < 1.0, "{spacing}: {l:?}");
            }
        }
    }

    #[test]
    fn deterministic() {
        let (pos, streets) = grid(5, 4, 100.0, 6.5);
        let a = frontage_lots(&pos, &streets, LotParams::default());
        let b = frontage_lots(&pos, &streets, LotParams::default());
        assert_eq!(a, b);
    }
}
