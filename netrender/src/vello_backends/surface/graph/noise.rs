// Copyright 2026 Mark Alan Boykin
// SPDX-License-Identifier: MPL-2.0

//! Seeded gradient lattice and stitched octaves for feTurbulence.
//! https://www.w3.org/TR/filter-effects-1/#feTurbulenceElement

use super::{Bounds, Noise};

struct Lattice {
    perm: [usize; 256],
    gradients: [[[f64; 2]; 256]; 4],
}

impl Lattice {
    fn new(seed: i32) -> Self {
        const M: i64 = 2_147_483_647;
        let mut state = i64::from(seed);
        state = if state <= 0 {
            1 - state % (M - 1)
        } else {
            state.min(M - 1)
        };
        let mut random = || {
            state = (16807 * state) % M;
            state as usize
        };
        let gradients = std::array::from_fn(|_| {
            std::array::from_fn(|_| loop {
                let [x, y] = std::array::from_fn(|_| (random() % 512) as f64 - 256.);
                let norm = x.hypot(y);
                if norm > 0. && norm <= 256. {
                    break [x / norm, y / norm];
                }
            })
        });
        let mut perm = std::array::from_fn(|i| i);
        for i in (1..256).rev() {
            perm.swap(i, random() % 256);
        }
        Self { perm, gradients }
    }
}

impl Noise {
    pub(super) fn params(self, bounds: Bounds) -> Vec<f32> {
        let (w, h) = (
            bounds[2].saturating_sub(bounds[0]),
            bounds[3].saturating_sub(bounds[1]),
        );
        let lattice = Lattice::new(self.seed);
        let mut frequency = self.frequency.map(f64::from);
        let mut period = [0.; 2];
        if self.stitch {
            for (i, extent) in [w, h].map(f64::from).into_iter().enumerate() {
                let cycles = frequency[i] * extent;
                if cycles > 0. {
                    period[i] = if cycles / cycles.floor() < cycles.ceil() / cycles {
                        cycles.floor()
                    } else {
                        cycles.ceil()
                    };
                    frequency[i] = period[i] / extent;
                }
            }
        }

        let mut args = vec![
            frequency[0] as f32,
            frequency[1] as f32,
            self.octaves.min(24) as f32,
            u8::from(self.fractal) as f32,
            period[0] as f32,
            period[1] as f32,
        ];
        args.extend(lattice.perm.map(|x| x as f32));
        args.extend(
            lattice
                .gradients
                .into_iter()
                .flatten()
                .flatten()
                .map(|x| x as f32),
        );
        args
    }
}
