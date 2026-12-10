//! The timeline's frames, in one place so the app can't disagree with itself about where the
//! animation ends. The timeline's length N (the "anim.end" setting as saved in the .vox, or else
//! the last key in the scene) is a count of frames from 0: frames 0 to N - 1 play, scrub, step
//! and render; a still scene has just frame 0. A key at frame N itself (MagicaVoxel loops repeat
//! frame 0 there; some files key the final pose at the end) is kept, shown and edited on the
//! timeline and still shapes the motion up to N - 1, but the playhead never stands on it.

/// The timeline's length in frames: the end set in the timeline (`set_end`, the file's "anim.end")
/// when there is one, or else the last key (`keys_end`: the scene's object and voxel keys,
/// `last_camera_key`: the camera's). 0 for a still scene.
pub fn length(set_end: i32, keys_end: i32, last_camera_key: i32) -> i32 {
    if set_end > 0 {
        set_end
    } else {
        keys_end.max(last_camera_key).max(0)
    }
}

/// The last frame of a timeline `length` frames long: the last one played, scrubbed to and
/// rendered by default (frames count from 0, so 30 frames end at 29; a still has frame 0).
pub fn last_frame(length: i32) -> i32 {
    (length - 1).max(0)
}

/// Frame `t` brought onto a timeline `length` frames long (0 to its last frame).
pub fn clamp(t: i32, length: i32) -> i32 {
    t.clamp(0, last_frame(length))
}

/// The frame playback shows after `t` on a timeline whose last frame is `last`, and whether it
/// keeps playing: on to the next frame; after the last, back to 0 when looping, or else stop
/// there.
pub fn next_played(t: i32, last: i32, looping: bool) -> (i32, bool) {
    if last <= 0 {
        (0, false)
    } else if t >= last {
        if looping {
            (0, true)
        } else {
            (last, false)
        }
    } else {
        (t.max(0) + 1, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_prism::vox::Node;

    #[test]
    fn the_last_frame_is_one_before_the_length() {
        assert_eq!([last_frame(30), last_frame(1), last_frame(0), last_frame(-3)], [29, 0, 0, 0]);
        // The length: the end set in the timeline, else the last key (objects or camera).
        assert_eq!(length(30, 45, 50), 30);
        assert_eq!(length(0, 24, 12), 24);
        assert_eq!(length(0, 0, 40), 40);
        assert_eq!(length(0, 0, 0), 0);
    }

    #[test]
    fn playback_wraps_after_the_last_frame() {
        assert_eq!(next_played(28, 29, true), (29, true));
        assert_eq!(next_played(29, 29, true), (0, true));
        // Not looping: it stops on the last frame.
        assert_eq!(next_played(29, 29, false), (29, false));
        // (A frame past the end, as from an older file, comes back too.)
        assert_eq!(next_played(30, 29, true), (0, true));
        assert_eq!(next_played(30, 29, false), (29, false));
        // A still doesn't play.
        assert_eq!(next_played(0, 0, true), (0, false));
        // Thirty frames played from 0 with looping visit 0..29 and come back to 0.
        let mut t = 0;
        let mut seen = vec![t];
        for _ in 0..30 {
            t = next_played(t, last_frame(30), true).0;
            seen.push(t);
        }
        assert_eq!(seen, (0..30).chain([0]).collect::<Vec<_>>());
    }

    /// The frame field, the ruler, stepping (, and .), the last-frame button and the assistant's
    /// set_frame all go through MirrorApp::set_time, which clamps with `clamp`.
    #[test]
    fn scrubbing_and_stepping_stop_at_the_last_frame() {
        assert_eq!(clamp(30, 30), 29, "the length itself isn't a frame to stand on");
        assert_eq!(clamp(29 + 1, 30), 29, "next frame from the last");
        assert_eq!(clamp(500, 30), 29);
        assert_eq!(clamp(-1, 30), 0, "previous frame from 0");
        assert_eq!(clamp(12, 30), 12);
        assert_eq!(clamp(5, 0), 0, "a still has only frame 0");
        assert_eq!(clamp(5, 1), 0);
    }

    /// Opening a file whose timeline is 30 long: the app opens on frame 0 (app.rs
    /// finish_loading; it keeps no current frame in the file), a frame asked for at 30 lands on
    /// 29, and the length as saved (Magic Mirror's own "_end" in an rOBJ MagicaVoxel ignores) is
    /// written back unchanged: opening and saving doesn't make it 29.
    #[test]
    fn opening_and_saving_keeps_the_saved_length() {
        use magic_prism::vox_settings::{keys_to_vox, settings_from_vox};
        let mut file = magic_prism::vox::parse(&magic_prism::vox_write::new_scene()).unwrap();
        keys_to_vox(&mut file, "[]", 30.0);
        let saved = magic_prism::vox_write::save(&magic_prism::vox_write::new_scene(), &file, &magic_prism::vox_write::Changes { render_objects: true, ..Default::default() });
        let opened = magic_prism::vox::parse(&saved).unwrap();
        let end = settings_from_vox(&opened)["anim.end"].as_f64().unwrap();
        assert_eq!(end, 30.0);
        let len = length(end as i32, magic_prism::scene::animation_length(&opened), 0);
        assert_eq!((clamp(0, len), clamp(30, len)), (0, 29));
        // Saved again (as app.rs save does with the setting as it is): still 30.
        let mut again = opened.clone();
        keys_to_vox(&mut again, "[]", end);
        let resaved = magic_prism::vox_write::save(&saved, &again, &magic_prism::vox_write::Changes { render_objects: true, ..Default::default() });
        assert_eq!(resaved, saved, "the same bytes");
        let back = magic_prism::vox::parse(&resaved).unwrap();
        assert_eq!(settings_from_vox(&back)["anim.end"].as_f64(), Some(30.0));
    }

    /// A key at frame N (the length): the timeline lists it, and it shapes frame N - 1.
    #[test]
    fn a_key_at_the_length_is_kept_and_shapes_the_last_frame() {
        let mut file = magic_prism::vox::parse(&magic_prism::vox_write::new_scene()).unwrap();
        let n = crate::objects::add_model(&mut file, &[], [4, 4, 4], [0, 0, 0], 0).unwrap();
        let (_, start) = crate::objects::pose(&file, n, 0).unwrap();
        crate::objects::add_key(&mut file, n, 0);
        crate::objects::translate(&mut file, &[n], [30, 0, 0], 30);
        assert_eq!(crate::objects::key_frames(&file, n), vec![0, 30]);
        // With no end set the length is the last key, 30, so the last frame is 29...
        let len = length(0, magic_prism::scene::animation_length(&file), 0);
        assert_eq!((len, last_frame(len)), (30, 29));
        // ...and frame 29 is 29/30 of the way to the key at 30.
        assert_eq!(crate::objects::pose(&file, n, last_frame(len)).unwrap().1, [start[0] + 29, start[1], start[2]]);
        // The key at 30 is still a key of the object (the timeline's rows list these).
        match file.nodes.get(&n) {
            Some(Node::Transform { frames, .. }) => assert_eq!(frames.iter().filter_map(|f| f.frame).collect::<Vec<_>>(), vec![0, 30]),
            _ => panic!("not a transform"),
        }
    }
}
