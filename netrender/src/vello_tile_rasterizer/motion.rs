/// Busy frames in a row before tiles are set aside.
const BUSY_FRAMES: u32 = 4;
/// Frames drawn whole before looking at tiles again.
const WHOLE_FRAMES: u32 = 30;
/// Smaller scenes gain nothing from being drawn whole.
const FEWEST_TILES: usize = 6;

/// Notices when most of a scene changes on every frame. Finding what changed then costs more
/// than it saves, and anything that crosses tiles is drawn once for each, so the scene is drawn
/// whole for a while instead.
#[derive(Debug, Default)]
pub(super) struct Motion {
    viewport: [u32; 2],
    busy: u32,
    whole: u32,
}

impl Motion {
    pub(super) fn draws_whole(&mut self, viewport: [u32; 2]) -> bool {
        if self.viewport != viewport {
            *self = Self {
                viewport,
                ..Self::default()
            };
        }
        let whole = self.whole > 0;
        self.whole = self.whole.saturating_sub(1);
        whole
    }

    /// Takes one tiled frame's count of changed tiles.
    pub(super) fn record(&mut self, changed: usize, tiles: usize) {
        self.busy = if tiles >= FEWEST_TILES && changed * 4 >= tiles * 3 {
            self.busy + 1
        } else {
            0
        };
        if self.busy >= BUSY_FRAMES {
            // The next tiled frame has nothing to compare with, so the one after it decides.
            self.busy = BUSY_FRAMES - 2;
            self.whole = WHOLE_FRAMES;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: [u32; 2] = [2048, 1024];

    #[test]
    fn a_moving_scene_is_drawn_whole_and_a_still_one_goes_back_to_tiles() {
        let mut motion = Motion::default();
        for _ in 0..BUSY_FRAMES {
            assert!(!motion.draws_whole(VIEW));
            motion.record(8, 8);
        }
        for _ in 0..WHOLE_FRAMES {
            assert!(motion.draws_whole(VIEW));
        }
        assert!(!motion.draws_whole(VIEW));
        motion.record(8, 8);
        assert!(!motion.draws_whole(VIEW));
        motion.record(0, 8);
        for _ in 0..BUSY_FRAMES - 1 {
            assert!(!motion.draws_whole(VIEW));
            motion.record(8, 8);
        }
        assert!(!motion.draws_whole(VIEW));
    }

    #[test]
    fn a_new_size_or_a_small_scene_uses_tiles() {
        let mut motion = Motion::default();
        for _ in 0..BUSY_FRAMES {
            motion.draws_whole(VIEW);
            motion.record(8, 8);
        }
        assert!(!motion.draws_whole([1024, 1024]));
        for _ in 0..BUSY_FRAMES * 2 {
            motion.record(FEWEST_TILES - 1, FEWEST_TILES - 1);
            assert!(!motion.draws_whole([1024, 1024]));
        }
    }
}
