//! Radix-2 complex FFT in one and two dimensions, enough for deconvolution.

use rayon::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct C {
    pub re: f32,
    pub im: f32,
}

impl C {
    pub fn new(re: f32, im: f32) -> Self {
        Self { re, im }
    }
    pub fn mul(self, o: C) -> C {
        C::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
    pub fn conj(self) -> C {
        C::new(self.re, -self.im)
    }
    pub fn norm2(self) -> f32 {
        self.re * self.re + self.im * self.im
    }
    pub fn scale(self, s: f32) -> C {
        C::new(self.re * s, self.im * s)
    }
}

/// Precomputed twiddles for one length.
pub(crate) struct Plan {
    n: usize,
    twiddles: Vec<C>,
}

impl Plan {
    pub fn new(n: usize) -> Self {
        assert!(n.is_power_of_two());
        let twiddles = (0..n / 2)
            .map(|k| {
                let a = -2.0 * std::f64::consts::PI * k as f64 / n as f64;
                C::new(a.cos() as f32, a.sin() as f32)
            })
            .collect();
        Self { n, twiddles }
    }

    /// In-place transform; `inverse` conjugates the twiddles and scales by 1/n.
    pub fn run(&self, a: &mut [C], inverse: bool) {
        let n = self.n;
        debug_assert_eq!(a.len(), n);
        let bits = n.trailing_zeros();
        if n > 1 {
            for i in 0..n {
                let j = i.reverse_bits() >> (usize::BITS - bits);
                if j > i {
                    a.swap(i, j);
                }
            }
        }
        let mut len = 2;
        while len <= n {
            let step = n / len;
            for start in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let mut w = self.twiddles[k * step];
                    if inverse {
                        w = w.conj();
                    }
                    let u = a[start + k];
                    let v = a[start + k + len / 2].mul(w);
                    a[start + k] = C::new(u.re + v.re, u.im + v.im);
                    a[start + k + len / 2] = C::new(u.re - v.re, u.im - v.im);
                }
            }
            len *= 2;
        }
        if inverse {
            let s = 1.0 / n as f32;
            a.iter_mut().for_each(|v| *v = v.scale(s));
        }
    }
}

/// A `w` × `h` complex grid with power-of-two sides.
pub(crate) struct Grid {
    pub w: usize,
    pub h: usize,
    pub data: Vec<C>,
}

impl Grid {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            data: vec![C::default(); w * h],
        }
    }

    fn transpose(&self) -> Grid {
        let mut t = Grid::new(self.h, self.w);
        for y in 0..self.h {
            for x in 0..self.w {
                t.data[x * self.h + y] = self.data[y * self.w + x];
            }
        }
        t
    }

    pub fn fft(&mut self, inverse: bool) {
        let rows = Plan::new(self.w);
        self.data
            .par_chunks_mut(self.w)
            .for_each(|r| rows.run(r, inverse));
        let mut t = self.transpose();
        let cols = Plan::new(self.h);
        t.data
            .par_chunks_mut(self.h)
            .for_each(|r| cols.run(r, inverse));
        *self = t.transpose();
    }
}
