MagicaVoxel 0.99.7 renders of `test-scenes/lamp-test.vox` (1080×1920, shrunk to 540×960) with
bloom at the Mix, Size and Aspect in each name (MagicaVoxel's panel values, 0-100), Threshold 1.
The same scene without bloom is `../lamp-test.magicavoxel.png`. Used to fit `bloom_weights` and
`bloom_steps` in `rust/src/renderer.rs`; compare in scene light (undo ACES first), where blurs add.
