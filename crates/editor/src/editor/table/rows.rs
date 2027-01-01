//! A long table draws only the rows near the page: a file of one table, 4,883 rows long, laid
//! out every cell on every frame (360 ms each). The first frame draws them all and keeps how tall each
//! is; from then on the rows away from the page are gaps as tall as they are, so the page's height, the
//! scrollbar and every row's place stay exactly what they were. A row is drawn again, wherever it is,
//! when what it holds changes.

use crate::model::{Block, BlockKind, Table};
use rustc_hash::FxHashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Shorter tables are drawn whole.
pub(crate) const LONG: usize = 100;

/// What the page shows of the list row a table is in, from that row's top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Near {
    Span(f32, f32),
    /** Its last px (it is above the page). */
    End(f32),
}

/// What one long table keeps between frames.
#[derive(Default)]
pub(crate) struct Rows {
    seen: Option<(u64, u64)>,
    /// Each row by what it holds: rows moved, or put in above, keep their heights.
    keys: Vec<u64>,
    /// The first row of those merged cells hold together with each row.
    group: Vec<usize>,
    heights: FxHashMap<u64, f32>,
    /// The table's top below its list row's, as last drawn.
    pub(crate) lead: f32,
}

impl Rows {
    /// Takes the table as it is now: `seed` is everything but its cells a height depends on, `generation`
    /// the document's. `held` are the rows being typed in or selected in, which may be taller for it.
    pub(crate) fn sync(&mut self, t: &Table, seed: u64, generation: u64, held: &[usize]) -> Vec<u64> {
        if self.seen.is_none_or(|s| s.0 != seed) {
            self.heights.clear();
        }
        if self.seen != Some((seed, generation)) {
            self.seen = Some((seed, generation));
            self.group = groups(t);
            self.keys = t
                .rows
                .iter()
                .enumerate()
                .map(|(r, row)| {
                    let mut h = DefaultHasher::new();
                    (r == 0, r < t.header_rows).hash(&mut h);
                    for c in row {
                        (c.colspan, c.rowspan).hash(&mut h);
                        c.blocks.iter().for_each(|b| hash_all(b, &mut h));
                    }
                    h.finish()
                })
                .collect();
            // (edits leave the heights of rows as they were behind)
            if self.heights.len() > self.keys.len() * 4 {
                let now: rustc_hash::FxHashSet<u64> = self.keys.iter().copied().collect();
                self.heights.retain(|k, _| now.contains(k));
            }
        }
        let mut keys = self.keys.clone();
        for &r in held {
            if let Some(k) = keys.get_mut(r) {
                *k = k.rotate_left(7) ^ 0x9E37_79B9_7F4A_7C15;
            }
        }
        // Rows held together are as tall as each other lets them.
        let mut r = 0;
        while r < keys.len() {
            let end = (r..keys.len()).find(|&i| self.group[i] != self.group[r]).unwrap_or(keys.len());
            if end - r > 1 {
                let mut h = DefaultHasher::new();
                keys[r..end].hash(&mut h);
                let all = h.finish();
                for (i, k) in keys[r..end].iter_mut().enumerate() {
                    *k = all.wrapping_add(i as u64);
                }
            }
            r = end;
        }
        keys
    }

    pub(crate) fn seed(&self) -> Option<u64> {
        self.seen.map(|s| s.0)
    }

    pub(crate) fn known(&self, keys: &[u64]) -> Vec<Option<f32>> {
        keys.iter().map(|k| self.heights.get(k).copied()).collect()
    }

    pub(crate) fn keep(&mut self, key: u64, height: f32) {
        self.heights.insert(key, height);
    }

    pub(crate) fn plan(&self, t: &Table, known: &[Option<f32>], near: Near, keep: &[usize]) -> Plan {
        Plan::new(t, &self.group, known, near, self.lead, keep)
    }
}

/// What a frame draws: the rows, and the gaps in place of the rest.
#[derive(Debug, PartialEq)]
pub(crate) struct Plan {
    pub(crate) drawn: Vec<bool>,
    /// The grid line each row (and the end) starts at, counted from the first row's.
    pub(crate) line: Vec<usize>,
    /// The gaps: the line each is on, and how tall it is.
    pub(crate) gaps: Vec<(usize, f32)>,
    /// A drawn row's least height, where a merged cell runs on out of what is drawn (0: none).
    pub(crate) least: Vec<f32>,
}

impl Plan {
    fn new(t: &Table, group: &[usize], known: &[Option<f32>], near: Near, lead: f32, keep: &[usize]) -> Plan {
        let n = known.len();
        let mut drawn = vec![false; n];
        let (lo, hi) = match near {
            Near::Span(a, b) => (a - lead, b - lead),
            Near::End(h) => {
                let all: f32 = known.iter().flatten().sum();
                (all - h, all)
            }
        };
        let mut y = 0.;
        for (r, h) in known.iter().enumerate() {
            let h = h.unwrap_or(0.);
            drawn[r] = y + h >= lo && y <= hi;
            y += h;
        }
        // The first row is the one pinned.
        for &r in keep.iter().chain(&[0]) {
            if let Some(d) = drawn.get_mut(r) {
                *d = true
            }
        }
        let mut r = 0;
        let mut least = vec![0.; n];
        while r < n {
            let end = (r..n).find(|&i| group[i] != group[r]).unwrap_or(n);
            if known[r..end].iter().any(Option::is_none) {
                drawn[r..end].fill(true)
            } else if end - r > 1 && drawn[r..end].contains(&false) {
                for i in r..end {
                    least[i] = known[i].unwrap_or(0.)
                }
            }
            r = end;
        }
        // A merged cell drawn for some of its rows starts and ends on a line of its own.
        let mut cut = vec![false; n + 1];
        for (r, _, c) in t.cells() {
            let end = (r + c.rowspan.max(1) as usize).min(n);
            if end - r > 1 && drawn[r..end].contains(&true) {
                cut[r] = true;
                cut[end] = true;
            }
        }
        let (mut line, mut gaps) = (vec![0; n + 1], vec![]);
        let mut at = 0;
        for r in 0..n {
            if r > 0 && (drawn[r] || drawn[r - 1] || cut[r]) {
                at += 1;
            }
            line[r] = at;
            if !drawn[r] {
                let h = known[r].unwrap_or(0.);
                match gaps.last_mut() {
                    Some((l, sum)) if *l == at => *sum += h,
                    _ => gaps.push((at, h)),
                }
            }
        }
        line[n] = at + 1;
        Plan { drawn, line, gaps, least }
    }

    /// Whether any of rows `r..end` is drawn (a merged cell is with any of its rows).
    pub(crate) fn any(&self, r: usize, end: usize) -> bool {
        self.drawn[r..end.min(self.drawn.len())].contains(&true)
    }
}

/// The first row of the run of rows each is in that merged cells hold together.
fn groups(t: &Table) -> Vec<usize> {
    let n = t.rows.len();
    let mut reach: Vec<usize> = (0..n).collect();
    for (r, _, c) in t.cells() {
        reach[r] = reach[r].max((r + c.rowspan.max(1) as usize - 1).min(n.saturating_sub(1)));
    }
    let (mut first, mut last) = (0, 0);
    (0..n)
        .map(|r| {
            if r > last {
                first = r;
                last = r;
            }
            last = last.max(reach[r]);
            first
        })
        .collect()
}

/// All of `b` its height may come from.
fn hash_all(b: &Block, h: &mut DefaultHasher) {
    crate::editor::rows::hash_block(b, &Default::default(), h);
    b.text.text.hash(h);
    for r in &b.text.runs {
        r.len.hash(h);
        r.marks.hash(h);
    }
    if let BlockKind::Table(t) = &b.kind {
        t.cells().for_each(|(_, _, c)| c.blocks.iter().for_each(|b| hash_all(b, h)));
    }
    b.children.iter().for_each(|c| hash_all(c, h));
}

#[cfg(test)]
mod tests {
    use super::{Near, Plan, Rows, *};
    use crate::model::{CellRange, RichText};

    /// What the grid comes to: each line as tall as its gap or its row, and every row's top.
    fn tops(plan: &Plan, tall: impl Fn(usize) -> f32) -> (Vec<f32>, f32) {
        let n = plan.drawn.len();
        let mut lines = vec![0.; plan.line[n]];
        for &(l, h) in &plan.gaps {
            assert_eq!(lines[l], 0., "two things on line {l}");
            lines[l] = h;
        }
        for r in 0..n {
            if plan.drawn[r] {
                assert_eq!(lines[plan.line[r]], 0.);
                lines[plan.line[r]] = tall(r);
            }
        }
        let mut y = 0.;
        let at: Vec<f32> = lines
            .iter()
            .map(|h| {
                let a = y;
                y += h;
                a
            })
            .collect();
        ((0..n).map(|r| at[plan.line[r]]).collect(), y)
    }

    fn tall(r: usize) -> f32 {
        40. + (r % 7) as f32 * 22.
    }

    /// As the page measures them: a row's text decides its height.
    fn measure(rows: &mut Rows, keys: &[u64], plan: &Plan, tall: impl Fn(usize) -> f32) {
        for (r, k) in keys.iter().enumerate() {
            if plan.drawn[r] {
                rows.keep(*k, tall(r));
            }
        }
    }

    fn big(rows: usize) -> Table {
        let mut md = String::from("| id | name | what | note |\n|---|---|---|---|\n");
        for i in 0..rows {
            md.push_str(&format!("| {i} | gate_{i} | {} | `x{i}` |\n", "words that go on ".repeat(i % 7 + 1)));
        }
        let doc = crate::markdown::parse_file(&md, "t", None);
        doc.blocks
            .into_iter()
            .find_map(|b| match b.kind {
                BlockKind::Table(t) => Some(t),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn a_long_table_draws_only_the_rows_near_the_page() {
        let mut t = big(4883);
        t.merge(CellRange { top: 5, left: 0, bottom: 60, right: 0 });
        t.merge(CellRange { top: 2000, left: 1, bottom: 2003, right: 2 });
        t.merge(CellRange { top: 2002, left: 3, bottom: 2090, right: 3 });
        let n = t.rows.len();
        assert_eq!(n, 4884);
        let mut rows = Rows::default();
        let keys = rows.sync(&t, 1, 1, &[]);
        // Nothing is known yet: all of it is drawn, as a short table is.
        let first = rows.plan(&t, &rows.known(&keys), Near::Span(-900., 1800.), &[]);
        assert!(first.drawn.iter().all(|d| *d) && first.gaps.is_empty());
        assert_eq!(first.line, (0..=n).collect::<Vec<_>>());
        measure(&mut rows, &keys, &first, tall);
        let whole: Vec<f32> = (0..n)
            .scan(0., |y, r| {
                let a = *y;
                *y += tall(r);
                Some(a)
            })
            .collect();
        let height: f32 = (0..n).map(tall).sum();

        let known = rows.known(&keys);
        let t0 = std::time::Instant::now();
        let mut frames = 0;
        let mut at = 0.;
        while at < height {
            let plan = rows.plan(&t, &known, Near::Span(at - 900., at + 1800.), &[4000]);
            let drawn = plan.drawn.iter().filter(|d| **d).count();
            assert!(drawn < 90, "{drawn} rows drawn at {at}");
            assert!(plan.drawn[0] && plan.drawn[4000], "the pinned row and the kept one");
            for (r, top) in whole.iter().enumerate() {
                assert!(
                    plan.drawn[r] || top + tall(r) < at - 900. || *top > at + 1800.,
                    "row {r} is on the page at {at}"
                );
            }
            // what isn't drawn leaves everything where it was
            let (_, h) = tops(&plan, tall);
            assert!((h - height).abs() < 1., "{h} for {height}");
            let (tops, _) = tops(&plan, tall);
            for r in (0..n).filter(|&r| plan.drawn[r]) {
                assert!((tops[r] - whole[r]).abs() < 1., "row {r}: {} for {}", tops[r], whole[r]);
            }
            // a merged cell drawn runs from its first row's top to its last one's end
            for (r, _, c) in t.cells().filter(|c| c.2.rowspan > 1) {
                let end = r + c.rowspan as usize;
                if plan.any(r, end) {
                    assert!(
                        (tops[r] - whole[r]).abs() < 1. && (tops[end] - whole[end]).abs() < 1.,
                        "cell at row {r}, page at {at}"
                    );
                }
            }
            at += 3000.;
            frames += 1;
        }
        // (a frame is 8 ms; the checks above are most of this)
        assert!(t0.elapsed().as_millis() < 40 * frames, "{:?} for {frames} frames", t0.elapsed());
        // above the page: its end is what may show
        let end = rows.plan(&t, &known, Near::End(1800.), &[]);
        assert!(end.drawn[n - 1] && !end.drawn[n / 2]);
    }

    #[test]
    fn an_edit_draws_its_row_again_and_no_other() {
        let mut t = big(600);
        t.merge(CellRange { top: 300, left: 0, bottom: 310, right: 0 });
        let mut rows = Rows::default();
        let keys = rows.sync(&t, 1, 1, &[]);
        let plan = rows.plan(&t, &rows.known(&keys), Near::Span(0., 900.), &[]);
        measure(&mut rows, &keys, &plan, tall);
        let unknown = |rows: &mut Rows, t: &Table, seed, generation, held: &[usize]| {
            let keys = rows.sync(t, seed, generation, held);
            rows.known(&keys).iter().enumerate().filter(|(_, h)| h.is_none()).map(|(r, _)| r).collect::<Vec<_>>()
        };
        assert!(unknown(&mut rows, &t, 1, 1, &[]).is_empty());
        t.rows[200][2].blocks[0].text = RichText::plain("other words");
        assert_eq!(unknown(&mut rows, &t, 1, 2, &[]), [200]);
        // rows merged together are measured together
        t.rows[305][2].blocks[0].text = RichText::plain("other words");
        assert_eq!(unknown(&mut rows, &t, 1, 3, &[]), [vec![200], (300..=310).collect()].concat());
        // a row taken out moves the rest, as tall as they were
        t.rows.remove(100);
        assert_eq!(unknown(&mut rows, &t, 1, 4, &[]), [vec![199], (299..=309).collect()].concat());
        // the row being typed in may be taller for what the caret brings out
        assert!(unknown(&mut rows, &t, 1, 4, &[50]).contains(&50));
        // another width: all of them
        assert_eq!(unknown(&mut rows, &t, 2, 4, &[]).len(), t.rows.len());
    }
}
