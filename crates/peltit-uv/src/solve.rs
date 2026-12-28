// SPDX-License-Identifier: Apache-2.0

//! A direct solver for the sparse systems of flattening. An iterative one
//! crawls here: with a free border almost every smooth map has almost no
//! energy.
//!
//! Numbers are real, or complex in a `DVec2`, where `a.rotate(b)` is the
//! product.

use std::ops::{AddAssign, Div, DivAssign, SubAssign};

use glam::{DVec2, Vec3};
use rayon::prelude::*;

const NONE: u32 = u32::MAX;

/// What a system is made of.
pub trait Number:
    Copy + Default + Send + Sync + AddAssign + SubAssign + Div<f64, Output = Self> + DivAssign<f64>
{
    fn conj(self) -> Self;
    fn times(self, by: Self) -> Self;
    fn real(self) -> f64;
    fn square(self) -> f64;
}

impl Number for f64 {
    fn conj(self) -> Self {
        self
    }

    fn times(self, by: Self) -> Self {
        self * by
    }

    fn real(self) -> f64 {
        self
    }

    fn square(self) -> f64 {
        self * self
    }
}

impl Number for DVec2 {
    fn conj(self) -> Self {
        Self::new(self.x, -self.y)
    }

    fn times(self, by: Self) -> Self {
        self.rotate(by)
    }

    fn real(self) -> f64 {
        self.x
    }

    fn square(self) -> f64 {
        self.length_squared()
    }
}

/// A Hermitian matrix being summed up; only entries with row <= column are
/// given.
pub struct Matrix<T> {
    size: usize,
    entries: Vec<(u32, u32, T)>,
}

impl<T: Number> Matrix<T> {
    pub fn new(size: usize) -> Self {
        Self {
            size,
            entries: Vec::with_capacity(size * 8),
        }
    }

    /// Adds `value` at (`row`, `column`); its mirror is understood.
    pub fn add(&mut self, row: usize, column: usize, value: T) {
        let (r, c, v) = if row <= column {
            (row, column, value)
        } else {
            (column, row, value.conj())
        };
        self.entries.push((c as u32, r as u32, v));
    }

    /// Solves for `right`. `places` say where each unknown lies in space:
    /// the order of elimination comes from there. None when the matrix is
    /// not positive.
    pub fn solve(mut self, right: &[T], places: &[Vec3]) -> Option<Vec<T>> {
        let n = self.size;
        if n == 0 {
            return Some(Vec::new());
        }
        let place = {
            let order = dissect(&self, places);
            let mut place = vec![0u32; n];
            for (new, &old) in order.iter().enumerate() {
                place[old as usize] = new as u32;
            }
            place
        };
        for (c, r, v) in &mut self.entries {
            let (mut a, mut b) = (place[*r as usize], place[*c as usize]);
            if a > b {
                (a, b) = (b, a);
                *v = (*v).conj();
            }
            (*r, *c) = (a, b);
        }
        self.entries.par_sort_unstable_by_key(|e| (e.0, e.1));
        self.entries.dedup_by(|next, kept| {
            let same = (next.0, next.1) == (kept.0, kept.1);
            if same {
                kept.2 += next.2;
            }
            same
        });
        let mut starts = vec![0usize; n + 1];
        for e in &self.entries {
            starts[e.0 as usize + 1] += 1;
        }
        for i in 0..n {
            starts[i + 1] += starts[i];
        }
        let factors = Factors::new(n, &starts, &self.entries)?;
        let mut x = vec![T::default(); n];
        for (old, &new) in place.iter().enumerate() {
            x[new as usize] = right[old];
        }
        factors.apply(&mut x);
        Some(place.iter().map(|&new| x[new as usize]).collect())
    }
}

/// L D L* of a matrix, by columns.
struct Factors<T> {
    starts: Vec<usize>,
    rows: Vec<u32>,
    values: Vec<T>,
    diagonal: Vec<f64>,
}

impl<T: Number> Factors<T> {
    /// The up-looking method of T. Davis: row after row, along the
    /// elimination tree.
    fn new(n: usize, columns: &[usize], entries: &[(u32, u32, T)]) -> Option<Self> {
        let mut parent = vec![NONE; n];
        let mut flag = vec![NONE; n];
        let mut count = vec![0usize; n];
        for k in 0..n {
            flag[k] = k as u32;
            for e in &entries[columns[k]..columns[k + 1]] {
                let mut i = e.1 as usize;
                while flag[i] != k as u32 {
                    if parent[i] == NONE {
                        parent[i] = k as u32;
                    }
                    count[i] += 1;
                    flag[i] = k as u32;
                    i = parent[i] as usize;
                }
            }
        }
        let mut starts = vec![0usize; n + 1];
        for i in 0..n {
            starts[i + 1] = starts[i] + count[i];
        }
        let total = starts[n];
        let (mut rows, mut values) = (vec![0u32; total], vec![T::default(); total]);
        let mut diagonal = vec![0.0f64; n];
        let mut filled = vec![0usize; n];
        let mut y = vec![T::default(); n];
        let mut pattern = vec![0u32; n];
        flag.fill(NONE);
        for k in 0..n {
            let mut top = n;
            flag[k] = k as u32;
            for e in &entries[columns[k]..columns[k + 1]] {
                let mut i = e.1 as usize;
                y[i] += e.2;
                let mut length = 0;
                while flag[i] != k as u32 {
                    pattern[length] = i as u32;
                    length += 1;
                    flag[i] = k as u32;
                    i = parent[i] as usize;
                }
                while length > 0 {
                    top -= 1;
                    length -= 1;
                    pattern[top] = pattern[length];
                }
            }
            let whole = y[k].real();
            let mut d = whole;
            y[k] = T::default();
            for &i in &pattern[top..n] {
                let i = i as usize;
                let yi = std::mem::take(&mut y[i]);
                let (from, to) = (starts[i], starts[i] + filled[i]);
                for (r, v) in rows[from..to].iter().zip(&values[from..to]) {
                    y[*r as usize] -= v.times(yi);
                }
                let l = yi.conj() / diagonal[i];
                d -= yi.square() / diagonal[i];
                rows[to] = k as u32;
                values[to] = l;
                filled[i] += 1;
            }
            // Written so that a NaN fails too.
            if !(d > whole.abs() * 1e-14 && d.is_finite()) {
                return None;
            }
            diagonal[k] = d;
        }
        Some(Self {
            starts,
            rows,
            values,
            diagonal,
        })
    }

    fn apply(&self, x: &mut [T]) {
        let n = x.len();
        let column = |j: usize| {
            let range = self.starts[j]..self.starts[j + 1];
            self.rows[range.clone()].iter().zip(&self.values[range])
        };
        for j in 0..n {
            let xj = x[j];
            for (r, v) in column(j) {
                x[*r as usize] -= v.times(xj);
            }
        }
        for (x, d) in x.iter_mut().zip(&self.diagonal) {
            *x /= *d;
        }
        for j in (0..n).rev() {
            let mut sum = x[j];
            for (r, v) in column(j) {
                sum -= (*v).conj().times(x[*r as usize]);
            }
            x[j] = sum;
        }
    }
}

/// Nested dissection by place: halves first, what parts them last. It keeps
/// the factors of a surface thin.
fn dissect<T>(matrix: &Matrix<T>, places: &[Vec3]) -> Vec<u32> {
    let n = matrix.size;
    let mut starts = vec![0usize; n + 1];
    let pairs = || {
        let entries = matrix.entries.iter().filter(|e| e.0 != e.1);
        entries.flat_map(|e| [(e.0, e.1), (e.1, e.0)])
    };
    for (a, _) in pairs() {
        starts[a as usize + 1] += 1;
    }
    for i in 0..n {
        starts[i + 1] += starts[i];
    }
    let mut near = vec![0u32; starts[n]];
    let mut at = starts.clone();
    for (a, b) in pairs() {
        near[at[a as usize]] = b;
        at[a as usize] += 1;
    }
    let mut order = Vec::with_capacity(n);
    let mut side = vec![0u32; n];
    let mut stamp = 0;
    // Lists still to order; `true`: to be written as they are.
    let mut stack = vec![((0..n as u32).collect::<Vec<_>>(), false)];
    while let Some((mut list, ready)) = stack.pop() {
        if ready || list.len() <= 24 {
            order.extend(list);
            continue;
        }
        let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
        for &i in &list {
            low = low.min(places[i as usize]);
            high = high.max(places[i as usize]);
        }
        let axis = (high - low).max_position();
        let middle = list.len() / 2;
        list.select_nth_unstable_by(middle, |&a, &b| {
            let of = |i: u32| places[i as usize][axis];
            of(a).total_cmp(&of(b)).then(a.cmp(&b))
        });
        stamp += 1;
        let right = list.split_off(middle);
        for &i in &right {
            side[i as usize] = stamp;
        }
        let (wall, left): (Vec<u32>, Vec<u32>) = list.into_iter().partition(|&i| {
            let range = starts[i as usize]..starts[i as usize + 1];
            near[range].iter().any(|&j| side[j as usize] == stamp)
        });
        if left.is_empty() {
            order.extend(right);
            order.extend(wall);
            continue;
        }
        stack.push((wall, true));
        stack.push((right, false));
        stack.push((left, false));
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hermitian_system_is_solved() {
        // A grid of springs with complex weights and a firm ground.
        const SIDE: usize = 30;
        let n = SIDE * SIDE;
        let place = |i: usize| Vec3::new((i % SIDE) as f32, (i / SIDE) as f32, 0.0);
        let places: Vec<Vec3> = (0..n).map(place).collect();
        let mut links = Vec::new();
        for i in 0..n {
            if i % SIDE + 1 < SIDE {
                links.push((i, i + 1, DVec2::new(-1.0, 0.3)));
            }
            if i + SIDE < n {
                links.push((i, i + SIDE, DVec2::new(-0.8, -0.2)));
            }
        }
        let mut matrix = Matrix::new(n);
        let want: Vec<DVec2> = (0..n)
            .map(|i| DVec2::new((i as f64).sin(), (i as f64 * 0.7).cos()))
            .collect();
        let mut right = vec![DVec2::ZERO; n];
        for i in 0..n {
            matrix.add(i, i, DVec2::new(4.5, 0.0));
            right[i] += want[i] * 4.5;
        }
        for &(a, b, v) in &links {
            matrix.add(a, b, v);
            right[a] += v.rotate(want[b]);
            right[b] += v.conj().rotate(want[a]);
        }
        let got = matrix.solve(&right, &places).unwrap_or_default();
        assert_eq!(got.len(), n);
        assert!(
            got.iter()
                .zip(&want)
                .all(|(a, b)| (*a - *b).length() < 1e-9)
        );
    }

    #[test]
    fn a_matrix_that_is_not_positive_is_refused() {
        let mut matrix = Matrix::new(2);
        matrix.add(0, 0, DVec2::X);
        matrix.add(1, 1, DVec2::X);
        matrix.add(0, 1, DVec2::X * 2.0);
        let answer = matrix.solve(&[DVec2::X; 2], &[Vec3::ZERO, Vec3::X]);
        assert!(answer.is_none());
    }
}
