//! The assistant's tools on the open scene: the same names, descriptions and behaviour as the web
//! app's (src/assistant/toolDefs.ts and tools.ts), so Claude works the same way in both. They
//! run on the UI thread; every scene change is one undoable step.

use crate::app::MirrorApp;
use crate::objects;
use crate::schema;
use magic_prism::scene::{animation_length, placements};
use magic_prism::vox::{decode_rotation, Node, Rot3};
use serde_json::{json, Value};

/// An object's path of transforms, and its placement when it's a model (not a group).
type Member = (Vec<i32>, Option<magic_prism::scene::Placed>);

pub const GUIDE: &str = "You are working inside Magic Mirror, a MagicaVoxel-compatible voxel editor and path-traced renderer. The user sees the scene update live in the app on their PC.

- Coordinates are integers and Z is up. A scene has models (voxel volumes, each up to 256 per axis) placed by objects (transforms). Several objects can share one model.
- Voxel edits use the model's own coordinates: 0..size-1 on each axis. Colours are palette indices 1-255; colour 0 erases.
- Start with get_scene, then list_objects (by group, or search by name) and get_object to find what you need; big scenes have thousands of objects. Use duplicate_object to repeat things (rows of houses, trees) instead of drawing them again. Use set_object to move, turn, hide or re-layer objects and resize_model to give a model more room. Use draw_shapes for anything bigger than a few voxels. Use set_voxels for detail.
- To build something new, add_model with a size that fits it, then draw into it. add_model's position is the CENTRE of the model's box, not its base: the box fills world z from position z - floor(size z / 2) upwards, so position z = 0 puts half of it under z 0. The ground is the plane at get_scene's ground_height (fixed where it was when the scene was opened, 0 in a new scene, and saved with the scene; moving things doesn't move it). Anything below it is still shown and editable in the Model view, but the render (render_preview, Save image, Render animation, the farm) leaves it out: a model half below the ground is cut off at it. To stand a model on the ground give position z = ground_height + floor(size z / 2): a 10-high model on ground 0 goes at z 5. add_model's result gives the box's world_bounds and bottom_z to check. The same holds for move_object and keyframe positions (an object's position is its model's centre); place_asset is different (its z is the base).
- Pick colours from the palette that get_scene describes, or set new ones in unused slots with set_palette (never recolour a slot the scene already uses unless asked).
- Animation: objects move between keyframes with set_object_animation. Every key (object or camera) has an ease for the move to the next key: linear, smooth (slow-fast-slow), in (starts slow), out (ends slow) or hold (jumps at the next key). Camera keys default to smooth, object keys to linear; set_key_ease changes existing keys (the user also sets it by right-clicking keys on the timeline). Saving writes eased object moves as a key every frame (marked _baked, dropped again when Magic Mirror opens the file), so MagicaVoxel plays them the same. For precise camera moves, write the exact values on as many keys as needed and give them ease linear. Camera keys can also animate depth of field: aperture and focus_distance per key (focus_on [x,y,z] focuses a key on a world point), e.g. a rack focus from a near object to a far one; the Render view shows it, the Model view has no depth of field. The camera animates with set_camera_keyframes (orbits, push-ins, crane moves); get_scene shows the keys, the timeline's length and its last frame (one before the length: a length of 30 plays and renders frames 0-29). The sun, sky and render settings are settings (list_settings, set_settings); set_frame shows a frame. Exposure (post.exposure) is in MagicaVoxel's numbers, as its Film exposure: 1 = as rendered, 2 = twice as bright. The output size (out.resolution) is one of the presets or any WIDTHxHEIGHT in pixels (e.g. 1500x1000); Save image, Render animation and the farm always render at that full size. To check a camera move, preview a few frames (set_frame, then render_preview). If get_scene says view_follows_camera_keys is false, the user has unlinked the view from the camera keys (the link on the timeline's Camera row): set_frame then leaves the view where it is, so previews show their free view, not the keyed camera; ask them to link it again before checking a camera move.
- After visible changes, call render_preview and look at the result before saying you're done. Keep previews small and samples low unless asked.
- Every scene change is one undoable step. Keep replies short: say what you changed.
- What the user is pointing at: get_selection (selected objects, the open group, the voxels selected in the model being edited, the current layer) and get_view (the camera, and centre.place_point: where something put 'here', in the middle of the view, would stand). Files on this PC: open_file and new_scene replace the open scene (never pass discard_unsaved without asking the user), and import_file brings another .vox's objects in. When you rewrite the open .vox on disk the app reloads it by itself unless the user has unsaved changes.

When the user reports a problem (something looks wrong, didn't work, or seems broken):
1. Call get_app_log first, before guessing. Report what the state and log actually show: quote the numbers and lines you rely on (sizes, frames, camera values, which slot, what was keyed). Never state a size, count or setting that you didn't read from a tool, and keep what you saw apart from what you think caused it ('The log shows…' / 'My guess is…').
2. If the log doesn't cover it, say what's missing, turn the verbose log on (get_app_log with verbose true) and ask the user to do it again, then read the log again.
3. Ask for what you can't see: what they clicked, in which view, what they expected.
4. Offer to file it with report_bug (title, what happened, expected, steps, and your notes marked as guesses). It saves the state, the log and a picture of the view with the report. list_bugs shows the reports filed so far.";

fn vec3(d: &str) -> Value {
    json!({ "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3, "description": d })
}
fn int(d: &str) -> Value {
    json!({ "type": "integer", "description": d })
}

pub fn defs() -> Value {
    json!([
        { "name": "get_app_log", "description": "For debugging: the app's state right now (version, GPU, file, view, frame, camera live and keyed, camera slots, selection, editing, Model and Render view sizes, output final and preview sizes, export state) and the last lines of its log (files opened and saved, exports with the camera they used, messages, errors; with verbose on also frame changes, camera moves, key edits and tool calls). Use it first when the user reports something wrong.", "inputSchema": { "type": "object", "properties": { "lines": { "type": "integer", "description": "How many log lines (default 150)" }, "verbose": { "type": "boolean", "description": "Turn verbose logging on or off from now on" } } } },
        { "name": "report_bug", "description": "File a bug report: writes a Markdown report with the title, what happened, what was expected and the steps, plus the app's state, the last log lines and a picture of the view, into the bug folder, and adds it to the bug list. Use the user's words for what happened and expected; put your own reading of the state and log in notes, marked as a guess where it is one. Returns the report's path.", "inputSchema": { "type": "object", "properties": { "title": { "type": "string", "description": "Short: what's wrong, e.g. 'Camera ignores keys after orbiting'" }, "what_happened": { "type": "string" }, "expected": { "type": "string" }, "steps": { "type": "array", "items": { "type": "string" }, "description": "Steps to make it happen again, one per item" }, "notes": { "type": "string", "description": "What the state and log show, and your guesses (marked)" }, "log_lines": { "type": "integer", "description": "Log lines to include (default 300)" }, "picture": { "type": "boolean", "description": "Include a picture of the view (default true)" } }, "required": ["title", "what_happened"] } },
        { "name": "list_bugs", "description": "The bug reports filed so far (the bug list: one line each with date, version, who filed it, title and whether it's ticked off as fixed) and the folder they're in.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "get_scene", "description": "Short summary of the open scene: counts, bounds, ground height, animation, layers, the top-level objects and groups, palette colours in use, unused palette slots, camera and current frame. Big scenes have thousands of objects: page through them with list_objects.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "list_objects", "description": "Objects and groups, one per line: id, name, model and size (or member count for groups), world bounds, layer, keyframe count, hidden. By default the top level; group lists one group's members; name searches the whole scene (case-insensitive substring). Paged: offset, limit (default 100, max 300).", "inputSchema": { "type": "object", "properties": { "group": int("Group object id"), "name": { "type": "string" }, "offset": { "type": "integer" }, "limit": { "type": "integer" } } } },
        { "name": "get_object", "description": "One object or group in detail: path of groups, position, rotation, keyframes, model and voxel count, or a group's first members.", "inputSchema": { "type": "object", "properties": { "object_id": int("Object or group id") }, "required": ["object_id"] } },
        { "name": "get_model", "description": "A model's size and voxels as [x, y, z, colour] in its own coordinates (capped at max_voxels).", "inputSchema": { "type": "object", "properties": { "model_id": int("Model id from get_scene"), "max_voxels": int("Default 5000, at most 50000") }, "required": ["model_id"] } },
        { "name": "set_voxels", "description": "Set individual voxels of a model: each entry is [x, y, z, colour] in model coordinates; colour 0 erases.", "inputSchema": { "type": "object", "properties": { "model_id": int("Model id"), "voxels": { "type": "array", "items": { "type": "array", "items": { "type": "integer" }, "minItems": 4, "maxItems": 4 } } }, "required": ["model_id", "voxels"] } },
        { "name": "draw_shapes", "description": "Draw shapes into a model (model coordinates, inclusive). Shapes: box {from, to}; sphere {center, radius}; cylinder {center (bottom centre), radius, height} standing on Z; line {from, to, radius?}. mode: 'set' overwrites (default), 'add' only fills empty cells, 'paint' only recolours filled cells, 'erase' removes. hollow: true keeps only the outer shell (box, sphere, cylinder).",
          "inputSchema": { "type": "object", "properties": { "model_id": int("Model id"), "shapes": { "type": "array", "items": { "type": "object", "properties": {
              "shape": { "type": "string", "enum": ["box", "sphere", "cylinder", "line"] }, "from": vec3("box/line start"), "to": vec3("box/line end"), "center": vec3("sphere centre, or cylinder bottom centre"),
              "radius": { "type": "number" }, "height": { "type": "integer" }, "color": int("Palette index 1-255 (ignored for erase)"), "mode": { "type": "string", "enum": ["set", "add", "paint", "erase"] }, "hollow": { "type": "boolean" } }, "required": ["shape"] } } }, "required": ["model_id", "shapes"] } },
        { "name": "add_model", "description": "Add an empty model and an object placing it. position is the world position of the CENTRE of the model's box (not its base): the box fills z from position z - floor(size z / 2) to that plus size z - 1, and likewise in x and y. To stand it on the ground use position z = ground_height (from get_scene) + floor(size z / 2), e.g. size z 10 on ground 0: z = 5. Returns model_id, object_id, the box's world_bounds [[min], [max]], its bottom_z and the ground_height. It goes on the current layer (the layer row the user last clicked on the timeline or in the Outliner) when there is one, and the result then gives that layer (with a note if it is hidden or locked); otherwise on layer 0.", "inputSchema": { "type": "object", "properties": { "name": { "type": "string" }, "size": vec3("Size in voxels (1-256 each)"), "position": vec3("World position of the centre of the model's box; for a model standing on the ground z = ground_height + floor(size z / 2)") }, "required": ["name", "size", "position"] } },
        { "name": "move_object", "description": "Place an object at a position (relative to its parent; usually world). Removes its animation keyframes. rotation_z: 0, 90, 180 or 270 degrees.", "inputSchema": { "type": "object", "properties": { "object_id": int("Object id from get_scene"), "position": vec3("Position"), "rotation_z": { "type": "number" } }, "required": ["object_id", "position"] } },
        { "name": "set_object", "description": "Change an object or a whole group: move_by [dx,dy,dz] (keeps its keyframes, shifting them all), rotate (quarter turns about Z, positive = counter-clockwise from above, in place), name, hidden, layer (0-15), hidden_from_camera (true: renders don't show it, but it still casts shadows, appears in reflections and gives light), no_shadow (true: it is shown but keeps no light from anything). The Model view shows objects with either as usual.", "inputSchema": { "type": "object", "properties": { "object_id": int("Object id"), "move_by": vec3("Voxels to move by"), "rotate": { "type": "integer" }, "name": { "type": "string" }, "hidden": { "type": "boolean" }, "layer": { "type": "integer" }, "hidden_from_camera": { "type": "boolean" }, "no_shadow": { "type": "boolean" } }, "required": ["object_id"] } },
        { "name": "list_assets", "description": "The asset library open in the app's Library panel: the user's own folder of reusable .vox pieces, or the starter set when they have chosen it (SimCity-style pieces on a 16-voxel tile grid: terrain and road tiles 16×16, buildings on 16/32 lots, props such as trees, cars, street lights). Optional category or search text. Place pieces from it only when the user asks for them.", "inputSchema": { "type": "object", "properties": { "category": { "type": "string" }, "search": { "type": "string" } } } },
        { "name": "place_asset", "description": "Put a library asset in the scene, centred at position [x, y] with its base on the ground, or at [x, y, z] with its base at height z (e.g. on a rooftop). rotate: quarter turns about Z. Its colours are added to free palette slots if they differ. It goes on the current layer (the layer row the user last clicked) when there is one. Returns the new object_id.", "inputSchema": { "type": "object", "properties": { "asset_id": { "type": "string" }, "position": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 3 }, "rotate": { "type": "integer" } }, "required": ["asset_id", "position"] } },
        { "name": "save_asset", "description": "Save an object or group from the scene into the user's library folder so it can be placed again, in this or other scenes. category defaults to My assets.", "inputSchema": { "type": "object", "properties": { "object_id": int("Object or group id"), "name": { "type": "string" }, "category": { "type": "string" } }, "required": ["object_id", "name"] } },
        { "name": "duplicate_object", "description": "Copy an object or group (with its own copy of the voxels). offset [dx,dy,dz] places the copy; default is just beside the original. Returns the new object_id.", "inputSchema": { "type": "object", "properties": { "object_id": int("Object or group id"), "offset": vec3("Where the copy goes, relative to the original") }, "required": ["object_id"] } },
        { "name": "delete_object", "description": "Remove an object or group from the scene.", "inputSchema": { "type": "object", "properties": { "object_id": int("Object or group id") }, "required": ["object_id"] } },
        { "name": "resize_model", "description": "Change a model's box size (1-256 per axis). By default the room is added (or cut) evenly on both sides of each axis, so the voxels stay centred in the box. Give offset to place them yourself: it shifts the existing voxels inside the new box, e.g. size +4 in Z with offset [0,0,0] adds the room on top and [0,0,4] underneath. Voxels outside the new box are cut. Objects using the model stay where they are.", "inputSchema": { "type": "object", "properties": { "model_id": int("Model id"), "size": vec3("New size"), "offset": vec3("Shift of existing voxels (default: half the size change, so they stay centred)") }, "required": ["model_id", "size"] } },
        { "name": "set_layer", "description": "Rename a layer (0-15) or show/hide it with everything on it.", "inputSchema": { "type": "object", "properties": { "layer_id": { "type": "integer" }, "name": { "type": "string" }, "hidden": { "type": "boolean" } }, "required": ["layer_id"] } },
        { "name": "set_object_animation", "description": "Give an object position keyframes, replacing its keys. rotation_z per key: 0/90/180/270. ease per key: how it moves to the next key (linear default; saved for MagicaVoxel as a key every frame).", "inputSchema": { "type": "object", "properties": { "object_id": int("Object id"), "keyframes": { "type": "array", "items": { "type": "object", "properties": { "frame": { "type": "integer" }, "position": vec3("Position"), "rotation_z": { "type": "number" }, "ease": { "type": "string", "enum": ["linear", "smooth", "in", "out", "hold"] } }, "required": ["frame", "position"] } } }, "required": ["object_id", "keyframes"] } },
        { "name": "set_palette", "description": "Set palette colours: [{index (1-255), hex \"#rrggbb\"}].", "inputSchema": { "type": "object", "properties": { "colors": { "type": "array", "items": { "type": "object", "properties": { "index": { "type": "integer" }, "hex": { "type": "string" } }, "required": ["index", "hex"] } } }, "required": ["colors"] } },
        { "name": "set_material", "description": "Set a palette index's material. type: diffuse, metal, glass, emit, blend, media. properties (0-1 unless noted): metal: metal, rough, sp (specular); glass: trans, rough, ri (refractive index 1-3), d (absorption); emit: emit, flux (0-4); blend: trans, rough, metal, ri, d; media: d (density), g.", "inputSchema": { "type": "object", "properties": { "index": int("Palette index 1-255"), "type": { "type": "string", "enum": ["diffuse", "metal", "glass", "emit", "blend", "media"] }, "properties": { "type": "object", "additionalProperties": { "type": "number" } } }, "required": ["index", "type"] } },
        { "name": "list_settings", "description": "Every render setting (camera, sun, sky, fog, ground, sampling, output, image, animation) with its key, current value and range. Optional group filter, e.g. \"cam\".", "inputSchema": { "type": "object", "properties": { "group": { "type": "string" } } } },
        { "name": "set_settings", "description": "Change settings by key, e.g. {\"cam.yaw\": 30, \"sun.pitch\": 15, \"sky.mode\": \"atmosphere\"}. Colours are [r, g, b] in 0-1. post.exposure is MagicaVoxel's exposure (1 = as rendered, 2 = twice as bright). out.resolution is a preset or any \"WIDTHxHEIGHT\", e.g. \"1500x1000\".", "inputSchema": { "type": "object", "properties": { "values": { "type": "object" } }, "required": ["values"] } },
        { "name": "set_lights", "description": "Replace the scene's lights (Magic Mirror's Lights layer; saved next to the .vox, not inside it). They have no body and only show in the Render view. Each light: name, kind (point, sphere, spot, directional, area), on, position [x,y,z] (world voxels), yaw / pitch / roll in degrees (pitch 90 = shining straight down; roll only matters for area lights), color [r,g,b] 0-1, intensity (point/sphere/spot: brightness on a surface 30 voxels away; area: the same for a 10 x 10 light; directional: like the sun's), radius (sphere radius, or a directional light's size in degrees), cone (spot's full angle) and softness (0-1, how much of the cone fades), size [w,h] (area). Leave out what you don't need. aim_at [x,y,z] on a light points it there. keys animates properties: {property: [{frame, value: [numbers], ease?}]} where property is on [0 or 1], position [x,y,z], rotation [yaw,pitch,roll], intensity [v], color [r,g,b], radius [v], cone [deg], softness [v] or size [w,h]; ease is linear (default), smooth, in, out or hold. A keyed property ignores its plain field. layer_on switches the whole layer. Returns the lights as stored.", "inputSchema": { "type": "object", "properties": { "lights": { "type": "array", "items": { "type": "object" } }, "layer_on": { "type": "boolean" } } } },
        { "name": "set_camera_keyframes", "description": "Animate the camera. Each key: frame plus any of target [x,y,z] (orbit centre), yaw, pitch, distance, fov, ortho_size, aperture and focus_distance (depth of field, for a rack focus or an aperture change), ease (how it moves from this key to the next: \"smooth\" default, \"linear\", \"in\", \"out\" or \"hold\"). Missing values carry over from the previous key (or the current camera); aperture and focus_distance carry over only from an earlier key in the same call, and a key without them uses the scene's Aperture / Focus distance settings (cam.aperture, cam.focus). focus_distance 0 = focus on the target; focus_on [x,y,z] instead sets it to that world point's depth from that key's camera. get_scene lists them as aperture and focus. Yaw is in degrees and not wrapped: yaw 0 at frame 0 to 360 at frame 119 with ease linear is one full orbit. Replaces all camera keys unless replace is false; an empty list removes them. end_frame sets the timeline's length in frames: frames 0 to end_frame - 1 play and render, so for a loop whose last key (at end_frame) repeats frame 0, give end_frame that key's frame.",
          "inputSchema": { "type": "object", "properties": { "keyframes": { "type": "array", "items": { "type": "object", "properties": { "frame": { "type": "integer" }, "target": vec3("Point the camera orbits and looks at"), "yaw": { "type": "number" }, "pitch": { "type": "number" }, "roll": { "type": "number", "description": "Tilt in degrees, positive counter-clockwise (as MagicaVoxel)" }, "distance": { "type": "number" }, "fov": { "type": "number" }, "ortho_size": { "type": "number" }, "aperture": { "type": "number", "description": "Depth of field, 0 = everything sharp (as cam.aperture)" }, "focus_distance": { "type": "number", "description": "Distance in voxels from the camera to the sharp plane; 0 = the target" }, "focus_on": vec3("World point to focus on at this key (sets focus_distance)"), "ease": { "type": "string", "enum": ["linear", "smooth", "in", "out", "hold"] } }, "required": ["frame"] } }, "replace": { "type": "boolean" }, "end_frame": { "type": "integer" } }, "required": ["keyframes"] } },
        { "name": "group_objects", "description": "Put objects that sit in the same group (or the top level) into a new group, without moving them. Returns the new group's id.", "inputSchema": { "type": "object", "properties": { "object_ids": { "type": "array", "items": { "type": "integer" } }, "name": { "type": "string" } }, "required": ["object_ids"] } },
        { "name": "ungroup", "description": "Take the objects out of a group (into the group's parent) and drop the group, keeping them where they are. A group's own keys are merged into its objects' keys.", "inputSchema": { "type": "object", "properties": { "group_id": int("Group id") }, "required": ["group_id"] } },
        { "name": "set_key_ease", "description": "Change how existing keys move to the next key: linear, smooth (slow-fast-slow), in (starts slow), out (ends slow) or hold (stays until the next key). target is \"camera\" or an object id; frames lists the keys to change (all keys when left out).", "inputSchema": { "type": "object", "properties": { "target": { "description": "\"camera\" or an object id" }, "frames": { "type": "array", "items": { "type": "integer" } }, "ease": { "type": "string", "enum": ["linear", "smooth", "in", "out", "hold"] } }, "required": ["target", "ease"] } },
        { "name": "set_frame", "description": "Show an animation frame: 0 to the timeline's last frame (the timeline's length - 1, as get_scene's animation.last_frame); a frame beyond it shows the last frame.", "inputSchema": { "type": "object", "properties": { "frame": { "type": "integer" } }, "required": ["frame"] } },
        { "name": "render_preview", "description": "Render the current view and return it as an image so you can check your work. samples default 32, max_size default 640 px.", "inputSchema": { "type": "object", "properties": { "samples": { "type": "integer", "maximum": 1024 }, "max_size": { "type": "integer", "maximum": 1600 } } } },
        { "name": "undo", "description": "Undo the last steps (default 1).", "inputSchema": { "type": "object", "properties": { "steps": { "type": "integer" } } } },
        { "name": "save_vox", "description": "Save the scene to its .vox file (like Ctrl+S in the app).", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "farm_status", "description": "Progress of Magic Prism render farm jobs (frames done, frames rendering, average time per frame, video ready) and which worker PCs are online.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "render_on_farm", "description": "Send frames to the Magic Prism render farm (the coordinator set in the app's Render farm section). Defaults: the whole animation (frames 0 to the timeline's last frame, one before its length: frames count from 0, so a length of 30 is frames 0-29; last_frame goes no further), 256 samples. Always at the full output size (out.resolution). The farm renders the file as last saved.", "inputSchema": { "type": "object", "properties": { "first_frame": { "type": "integer" }, "last_frame": { "type": "integer" }, "samples": { "type": "integer" } } } },
        { "name": "open_file", "description": "Open a .vox file in the app, as File > Open does: it replaces the open scene, and the undo history starts again from it. path is the file's full path on this PC. If the open scene has unsaved changes the call is refused and nothing changes, unless save_first is true (the open scene is saved over its own file first) or discard_unsaved is true (its changes are thrown away). Never pass discard_unsaved without asking the user first, and say which changes would be lost (the refusal lists them). Returns the same summary as get_scene. The app also reloads the open file by itself when you rewrite it on disk (unless the user has unsaved changes), so you don't need this after writing the file that is already open.", "inputSchema": { "type": "object", "properties": { "path": { "type": "string", "description": "Full path of a .vox file, e.g. C:\\Users\\me\\scenes\\pond.vox" }, "save_first": { "type": "boolean", "description": "Save the open scene's unsaved changes over its file first" }, "discard_unsaved": { "type": "boolean", "description": "Throw the open scene's unsaved changes away. Only after the user has said so." } }, "required": ["path"] } },
        { "name": "new_scene", "description": "Start a new scene, as the app's New button does: one solid 40x40x40 model of palette colour 1 to carve and build in, not saved anywhere yet (save_vox then asks the user where to save it). A fresh undo history. The same rule as open_file for unsaved changes in the open scene: refused unless save_first or discard_unsaved (ask the user before discarding). Returns the same summary as get_scene.", "inputSchema": { "type": "object", "properties": { "save_first": { "type": "boolean" }, "discard_unsaved": { "type": "boolean", "description": "Only after the user has said so" } } } },
        { "name": "import_file", "description": "Bring the objects of another .vox file into the open scene as new objects (the file itself isn't changed). One undo step, colours included. position: [x, y] centres it on x, y with its lowest voxels on the ground (get_scene's ground_height); [x, y, z] puts its lowest voxels at height z; both as place_asset. Leave position out to keep the places the objects have in their own file. as_group: put the file's objects into one new group (named after the file, or name); default true when the file has more than one object. name: the new object's or group's name. layer: 0-15; default the current layer (get_selection's current_layer); with none, the objects keep the layers they have in their file. Colours: a colour (with its material) that the scene's palette already has is reused; the others go into palette slots no voxel uses; when the palette has no free slots left, they use the nearest existing colour and the result warns. Keyframes and flipbook frames come along, moved with the objects. Returns the new object ids (one group, or the objects), their world bounds, the layer and what happened to each colour (from -> to).", "inputSchema": { "type": "object", "properties": { "path": { "type": "string", "description": "Full path of the .vox file to bring in" }, "position": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 3, "description": "[x, y] on the ground or [x, y, z] base height; leave out to keep the file's own positions" }, "as_group": { "type": "boolean" }, "name": { "type": "string" }, "layer": { "type": "integer" } }, "required": ["path"] } },
        { "name": "get_selection", "description": "What the user is pointing at in the app: the selected objects or groups (id, name, world bounds [[min], [max]], layer; the first is the one last clicked), the open groups (outermost first; the selection is inside the innermost), the model whose voxels are being edited (object, model id, size) with the selected voxels' count and bounds in model and world coordinates, the current layer (where add_model, place_asset, import_file and pasting put new things) and the current frame. Read-only.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "select_objects", "description": "Select objects or groups in the app, as clicking them does. object_ids must all sit in the same group (or all at the top level): that group is opened. An empty list selects nothing. Stops editing a model's voxels if one is open. Objects on locked layers can't be selected. frame_in_view: true turns the camera to frame them. Changes no objects or voxels; like a click, the new selection is a step in the undo history. Returns what get_selection returns.", "inputSchema": { "type": "object", "properties": { "object_ids": { "type": "array", "items": { "type": "integer" } }, "frame_in_view": { "type": "boolean" } }, "required": ["object_ids"] } },
        { "name": "get_view", "description": "Where the user is looking: which view is showing (model: the editing view; render: the path tracer), the live camera (target: the point it orbits and looks at; yaw, pitch and roll in degrees; distance in voxels; fov in degrees, or ortho_size when the projection is orthographic) and what the middle of the view points at: centre.voxel, the first voxel there (world cell), centre.object, the object or group a click there would select, and centre.place_point, the [x, y, z] where something put there would stand (on top of that voxel, or on the ground), in place_asset's and import_file's position convention. Use it for 'put it here' or 'what am I looking at'. Camera keys and slots are in get_scene and get_app_log. Read-only.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "set_current_layer", "description": "Make a layer (0-15) the current one, as clicking its row on the timeline or in the Outliner does: add_model, place_asset, import_file and pasting put new things on it. layer_id null (or left out) clears it: new things then go on layer 0 (assets and imports keep their own). It closes an open group, as the click does. Not an undo step.", "inputSchema": { "type": "object", "properties": { "layer_id": { "type": ["integer", "null"] } } } }
    ])
}

/// A tool result in MCP's shape.
pub fn text(v: impl Into<Value>) -> Value {
    let v = v.into();
    let t = match &v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    json!({ "content": [{ "type": "text", "text": t }] })
}

pub fn error(msg: impl std::fmt::Display) -> Value {
    json!({ "content": [{ "type": "text", "text": msg.to_string() }], "isError": true })
}

/// What add_model tells Claude about where a new model's box is: `position` is its centre (as
/// MagicaVoxel places models: cell 0 is at position - floor(size / 2)), so the result spells out
/// the box in the world, its bottom and the ground, and says so when it is under the ground.
pub fn added_box(size: [i32; 3], position: [i32; 3], ground: i32) -> Value {
    let lo = [0, 1, 2].map(|i| position[i] - size[i] / 2);
    let hi = [0, 1, 2].map(|i| lo[i] + size[i] - 1);
    let mut v = json!({ "world_bounds": [lo, hi], "bottom_z": lo[2], "ground_height": ground });
    if lo[2] < ground {
        v["note"] = json!(format!(
            "The model's bottom (z {}) is {} below the ground (z {ground}), and the render leaves out what is below the ground: position is the box's centre. To stand it on the ground, move it to z = {} (move_object, or set_object move_by [0, 0, {}]).",
            lo[2],
            ground - lo[2],
            ground + size[2] / 2,
            ground - lo[2]
        ));
    }
    v
}

fn v3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
}
fn i3(v: &Value) -> Option<[i32; 3]> {
    v3(v).map(|a| a.map(|x| x.round() as i32))
}

fn rot_z(deg: f64) -> Rot3 {
    let d = (((deg / 90.0).round() as i32 * 90) % 360 + 360) % 360;
    decode_rotation(match d {
        90 => 17,
        180 => 52,
        270 => 33,
        _ => 4,
    })
}

fn z_of(r: &Rot3) -> i32 {
    for (deg, b) in [(0, 4u8), (90, 17), (180, 52), (270, 33)] {
        if decode_rotation(b) == *r {
            return deg;
        }
    }
    -1
}

fn hex(c: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// Cells (model coordinates, unclipped) covered by a shape (src/edit/shapes.ts).
fn shape_cells(sh: &Value) -> Result<Vec<[i32; 3]>, String> {
    let kind = sh["shape"].as_str().unwrap_or("box");
    let r = sh["radius"].as_f64().unwrap_or(0.0).max(0.0);
    let rr = (r + 0.5).powi(2);
    let (lo, hi): ([i32; 3], [i32; 3]);
    let inside: Box<dyn Fn(i32, i32, i32) -> bool>;
    match kind {
        "box" => {
            let a = v3(&sh["from"]).unwrap_or([0.0; 3]);
            let b = v3(&sh["to"]).unwrap_or(a);
            lo = [0, 1, 2].map(|i| a[i].min(b[i]).round() as i32);
            hi = [0, 1, 2].map(|i| a[i].max(b[i]).round() as i32);
            inside = Box::new(move |x, y, z| x >= lo[0] && x <= hi[0] && y >= lo[1] && y <= hi[1] && z >= lo[2] && z <= hi[2]);
        }
        "sphere" => {
            let c = v3(&sh["center"]).unwrap_or([0.0; 3]);
            lo = c.map(|v| (v - r - 1.0).floor() as i32);
            hi = c.map(|v| (v + r + 1.0).ceil() as i32);
            inside = Box::new(move |x, y, z| (x as f64 - c[0]).powi(2) + (y as f64 - c[1]).powi(2) + (z as f64 - c[2]).powi(2) <= rr);
        }
        "cylinder" => {
            let c = v3(&sh["center"]).unwrap_or([0.0; 3]);
            let h = sh["height"].as_f64().unwrap_or(1.0).round().max(1.0) as i32;
            lo = [(c[0] - r - 1.0).floor() as i32, (c[1] - r - 1.0).floor() as i32, c[2].round() as i32];
            hi = [(c[0] + r + 1.0).ceil() as i32, (c[1] + r + 1.0).ceil() as i32, c[2].round() as i32 + h - 1];
            let (z0, z1) = (lo[2], hi[2]);
            inside = Box::new(move |x, y, z| z >= z0 && z <= z1 && (x as f64 - c[0]).powi(2) + (y as f64 - c[1]).powi(2) <= rr);
        }
        "line" => {
            let a = v3(&sh["from"]).unwrap_or([0.0; 3]);
            let b = v3(&sh["to"]).unwrap_or(a);
            let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let len2 = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).max(1e-9);
            lo = [0, 1, 2].map(|i| (a[i].min(b[i]) - r - 1.0).floor() as i32);
            hi = [0, 1, 2].map(|i| (a[i].max(b[i]) + r + 1.0).ceil() as i32);
            inside = Box::new(move |x, y, z| {
                let p = [x as f64 - a[0], y as f64 - a[1], z as f64 - a[2]];
                let t = ((p[0] * d[0] + p[1] * d[1] + p[2] * d[2]) / len2).clamp(0.0, 1.0);
                (p[0] - d[0] * t).powi(2) + (p[1] - d[1] * t).powi(2) + (p[2] - d[2] * t).powi(2) <= rr.max(0.75)
            });
        }
        other => return Err(format!("Unknown shape {other}")),
    }
    let vol = (0..3).map(|i| (hi[i] - lo[i] + 1).max(0) as i64).product::<i64>();
    if vol > 20_000_000 {
        return Err(format!("A {kind} that big ({vol} cells) is too large."));
    }
    let hollow = sh["hollow"].as_bool().unwrap_or(false);
    let mut out = vec![];
    for z in lo[2]..=hi[2] {
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                if !inside(x, y, z) {
                    continue;
                }
                if hollow && inside(x + 1, y, z) && inside(x - 1, y, z) && inside(x, y + 1, z) && inside(x, y - 1, z) && inside(x, y, z + 1) && inside(x, y, z - 1) {
                    continue;
                }
                out.push([x, y, z]);
            }
        }
    }
    Ok(out)
}

/// The chain of transforms from the top level down to object `id`.
pub(crate) fn path_of(file: &magic_prism::vox::VoxFile, id: i32) -> Result<Vec<i32>, String> {
    // Walk down from the root to find the chain of transforms to this one.
    fn find(file: &magic_prism::vox::VoxFile, node: i32, target: i32, path: &mut Vec<i32>, depth: u32) -> bool {
        if depth > 256 {
            return false;
        }
        match file.nodes.get(&node) {
            Some(Node::Transform { child, .. }) => {
                if node != 0 {
                    path.push(node);
                }
                if node == target || find(file, *child, target, path, depth + 1) {
                    return true;
                }
                if node != 0 {
                    path.pop();
                }
                false
            }
            Some(Node::Group { children, .. }) => children.iter().any(|&c| find(file, c, target, path, depth + 1)),
            _ => false,
        }
    }
    let mut path = vec![];
    if id != 0 && find(file, 0, id, &mut path, 0) {
        Ok(path)
    } else {
        Err(format!("No object {id} (see get_scene)"))
    }
}

impl MirrorApp {
    /// Run one tool call; the result is MCP's `{content, isError?}`.
    pub fn run_tool(&mut self, name: &str, a: &Value) -> Value {
        self.log.detail("tool", format!("{name} {}", { let t = a.to_string(); if t.len() > 200 { format!("{}…", &t[..t.char_indices().nth(200).map(|c| c.0).unwrap_or(t.len())]) } else { t } }));
        if name == "get_app_log" {
            return self.app_log_tool(a);
        }
        if name == "report_bug" {
            let r = crate::bugs::Report {
                title: a["title"].as_str().unwrap_or("").into(),
                happened: a["what_happened"].as_str().unwrap_or("").into(),
                expected: a["expected"].as_str().unwrap_or("").into(),
                steps: a["steps"].as_array().map(|v| v.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default(),
                notes: a["notes"].as_str().unwrap_or("").into(),
                by: "assistant".into(),
            };
            let n = a["log_lines"].as_u64().unwrap_or(300).clamp(20, 3000) as usize;
            let png = if a["picture"].as_bool().unwrap_or(true) { self.view_png() } else { None };
            return match self.file_bug(&r, n, png) {
                Ok(p) => text(format!("Filed: {}", p.display())),
                Err(e) => error(&e),
            };
        }
        if name == "list_bugs" {
            let idx = crate::bugs::index();
            return text(format!("Folder: {}\n\n{}", crate::bugs::dir().display(), if idx.is_empty() { "No reports yet." } else { &idx }));
        }
        if self.scene.is_none() && !matches!(name, "farm_status" | "list_settings" | "list_assets" | "open_file" | "new_scene") {
            return error("No scene is open. Ask the user to open a .vox in Magic Mirror.");
        }
        match self.tool(name, a) {
            Ok(mut v) => {
                // Keep every result well under what a client accepts in one go.
                const CAP: usize = 24_000;
                if let Some(items) = v["content"].as_array_mut() {
                    for c in items.iter_mut() {
                        if let Some(t) = c["text"].as_str() {
                            if t.len() > CAP {
                                let mut cut = CAP;
                                while !t.is_char_boundary(cut) {
                                    cut -= 1;
                                }
                                c["text"] = json!(format!("{}\n… cut at {CAP} of {} characters. Ask for less (filters, offset and limit, max_voxels).", &t[..cut], t.len()));
                            }
                        }
                    }
                }
                v
            }
            Err(e) => error(e),
        }
    }

    pub(crate) fn object_path(&self, id: i32) -> Result<Vec<i32>, String> {
        path_of(&self.scene.as_ref().unwrap().baker.file, id)
    }

    fn tool(&mut self, name: &str, a: &Value) -> Result<Value, String> {
        let time = self.time;
        // The tools that only need the scene, the editor and the settings (SceneTools below).
        let layer = self.tl.current_layer;
        if let Some(s) = self.scene.as_mut() {
            if let Some(r) = (SceneTools { baker: &mut s.baker, editor: &mut self.editor, settings: &mut self.settings, time, ground: s.ground, layer }).run(name, a) {
                let (v, fx) = r?;
                self.apply_effects(fx);
                return Ok(v);
            }
        }
        match name {
            "get_scene" => Ok(text(self.scene_summary())),
            "list_objects" => {
                let group = a["group"].as_i64().map(|g| g as i32);
                let name = a["name"].as_str().unwrap_or("").to_lowercase();
                let offset = a["offset"].as_u64().unwrap_or(0) as usize;
                let limit = a["limit"].as_u64().unwrap_or(100).clamp(1, 300) as usize;
                // With a name filter and no group, search the whole scene.
                let all: Vec<(Vec<i32>, Option<magic_prism::scene::Placed>)> = if !name.is_empty() && group.is_none() {
                    let file = &self.scene.as_ref().unwrap().baker.file;
                    let mut out: Vec<(Vec<i32>, Option<magic_prism::scene::Placed>)> = placements(file, self.time).into_iter().map(|(p, pl)| (p, Some(pl))).collect();
                    // Groups too.
                    for (id, n) in &file.nodes {
                        if let Node::Transform { child, .. } = n {
                            if *id != 0 && matches!(file.nodes.get(child), Some(Node::Group { .. })) {
                                if let Ok(p) = self.object_path(*id) {
                                    out.push((p, None));
                                }
                            }
                        }
                    }
                    out
                } else {
                    self.members(group)?
                };
                let file = &self.scene.as_ref().unwrap().baker.file;
                let matched: Vec<_> = all.into_iter().filter(|(p, _)| name.is_empty() || crate::edit::name_of(file, *p.last().unwrap()).to_lowercase().contains(&name)).collect();
                let total = matched.len();
                let page: Vec<String> = matched.iter().skip(offset).take(limit).map(|(p, pl)| self.object_record(p, pl.as_ref()).to_string()).collect();
                let more = if offset + page.len() < total { format!("; next page: offset {}", offset + page.len()) } else { String::new() };
                Ok(text(format!("{} of {total} objects (offset {offset}){more}\n{}", page.len(), page.join("\n"))))
            }
            "get_object" => {
                let id = a["object_id"].as_i64().ok_or("object_id needed")? as i32;
                let path = self.object_path(id)?;
                let file = &self.scene.as_ref().unwrap().baker.file;
                let pl = placements(file, self.time).into_iter().find(|(p, _)| *p == path).map(|x| x.1);
                let mut v = self.object_record(&path, pl.as_ref());
                v["path"] = json!(path);
                if let Some(Node::Transform { frames, .. }) = file.nodes.get(&id) {
                    v["position"] = json!(frames[0].translation);
                    v["rotation_z"] = json!(z_of(&frames[0].rotation));
                    // [frame, x, y, z] plus the ease when it isn't linear.
                    let keys: Vec<Value> = frames
                        .iter()
                        .filter(|f| f.frame.is_some())
                        .take(200)
                        .map(|f| match magic_prism::scene::frame_ease(f) {
                            "linear" => json!([f.frame, f.translation[0], f.translation[1], f.translation[2]]),
                            e => json!([f.frame, f.translation[0], f.translation[1], f.translation[2], e]),
                        })
                        .collect();
                    if !keys.is_empty() {
                        v["keyframes"] = json!(keys);
                    }
                }
                if let Some(pl) = &pl {
                    v["voxel_count"] = json!(file.models[pl.model].voxels.len());
                    v["world_position"] = json!(pl.translation);
                }
                if v.get("members").is_some() {
                    let m = self.members(Some(id))?;
                    v["first_members"] = json!(m.iter().take(50).map(|(p, _)| json!({ "id": p.last(), "name": crate::edit::name_of(file, *p.last().unwrap()) })).collect::<Vec<_>>());
                }
                Ok(text(v))
            }
            "get_model" => {
                let file = &self.scene.as_ref().unwrap().baker.file;
                let id = a["model_id"].as_u64().ok_or("model_id needed")? as usize;
                let m = file.models.get(id).ok_or(format!("No model {id}"))?;
                let max = a["max_voxels"].as_u64().unwrap_or(5000).min(50000) as usize;
                Ok(text(json!({ "model_id": id, "size": m.size, "voxel_count": m.voxels.len(), "voxels": m.voxels.iter().take(max).map(|v| [v[0], v[1], v[2], v[3]]).collect::<Vec<_>>(), "truncated": m.voxels.len() > max })))
            }
            "list_assets" => {
                self.library_load();
                if self.lib.dir.is_none() && !self.lib.starter {
                    return Err("No asset library is chosen. Ask the user to choose their library folder (or the starter set) in the Library panel.".into());
                }
                if !self.lib.error.is_empty() {
                    return Err(self.lib.error.clone());
                }
                let q = a["search"].as_str().unwrap_or("").to_lowercase();
                let cat = a["category"].as_str().unwrap_or("");
                let list: Vec<Value> = self
                    .lib
                    .entries
                    .iter()
                    .filter(|e| (cat.is_empty() || e.category == cat) && (q.is_empty() || format!("{} {}", e.name, e.id).to_lowercase().contains(&q)))
                    .map(|e| {
                        let mut v = json!({ "asset_id": e.id, "name": e.name, "category": e.category, "size": e.size });
                        if !e.description.is_empty() {
                            v["description"] = json!(e.description);
                        }
                        v
                    })
                    .collect();
                Ok(text(json!(list)))
            }
            "place_asset" => {
                self.library_load();
                let id = a["asset_id"].as_str().ok_or("asset_id needed")?;
                let e = self.lib.entries.iter().find(|e| e.id == id || e.name == id).cloned().ok_or(format!("No asset {id}. Use list_assets."))?;
                let p: Vec<f64> = a["position"].as_array().map(|v| v.iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default();
                if p.len() < 2 {
                    return Err("position needed: [x, y] or [x, y, z]".into());
                }
                let z = p.get(2).map(|z| z.round() as i32).unwrap_or(self.model_ground() as i32);
                let (root, _) = self.place_entry(&e, [p[0].round() as i32, p[1].round() as i32, z], true, a["rotate"].as_i64().unwrap_or(0) as i32)?;
                Ok(text(json!({ "object_id": root })))
            }
            "save_asset" => {
                let id = a["object_id"].as_i64().ok_or("object_id needed")? as i32;
                let path = self.object_path(id)?;
                let name = a["name"].as_str().ok_or("name needed")?;
                let e = self.save_asset(&[path], name, a["category"].as_str().unwrap_or("My assets"))?;
                Ok(text(json!({ "asset_id": e.id })))
            }
            "resize_model" => {
                let id = a["model_id"].as_u64().ok_or("model_id needed")? as usize;
                let size = i3(&a["size"]).ok_or("size needed")?;
                let s = self.scene.as_mut().unwrap();
                let before = s.baker.file.models.get(id).ok_or(format!("No model {id}"))?.clone();
                let offset = i3(&a["offset"]).unwrap_or_else(|| crate::selection::anchor_offset(crate::selection::Anchor::Centre, before.size, size.map(|v| v.clamp(1, 256))));
                let snap = self.editor.snapshot(&s.baker.file);
                objects::resize_model(&mut s.baker.file, id, size, offset);
                self.editor.commit_model(snap, id, before, &s.baker.file);
                self.regrid();
                if let Some(s) = &self.scene {
                    self.editor.reenter(&s.baker);
                }
                self.graph_changed(false);
                Ok(text(format!("Model {id} is now {:?}", self.scene.as_ref().unwrap().baker.file.models[id].size)))
            }
            "set_layer" => {
                let id = a["layer_id"].as_i64().ok_or("layer_id needed")? as i32;
                let s = self.scene.as_mut().unwrap();
                let file = &mut s.baker.file;
                let before = crate::edit::layer_state(file);
                if !file.layers.iter().any(|l| l.0 == id) {
                    file.layers.push((id, Default::default()));
                }
                if let Some(n) = a["name"].as_str() {
                    if let Some((_, d)) = file.layers.iter_mut().find(|l| l.0 == id) {
                        d.insert("_name".into(), n.into());
                    }
                }
                self.layers_dirty = true;
                if let Some(h) = a["hidden"].as_bool() {
                    self.set_layer_hidden(id, h);
                }
                let after = crate::edit::layer_state(&self.scene.as_ref().unwrap().baker.file);
                self.editor.push_layers(before, after);
                Ok(text("Done"))
            }
            "set_material" => {
                let i = a["index"].as_u64().filter(|i| (1..=255).contains(i)).ok_or("index 1-255 needed")? as usize;
                let ty = a["type"].as_str().unwrap_or("diffuse");
                let s = self.scene.as_mut().unwrap();
                let mut m = s.baker.file.materials.get(&(i as i32)).cloned().unwrap_or_default();
                m.insert("_type".into(), format!("_{ty}"));
                for &(k, _, _, _, d) in crate::panels::material_fields(&format!("_{ty}")) {
                    m.entry(k.to_string()).or_insert_with(|| d.to_string());
                }
                if let Some(props) = a["properties"].as_object() {
                    for (k, v) in props {
                        if let Some(n) = v.as_f64() {
                            m.insert(format!("_{}", k.trim_start_matches('_')), format!("{n}"));
                        }
                    }
                }
                let color = s.baker.file.palette[i];
                self.editor.set_palette(&mut s.baker.file, i, color, Some(m));
                self.editor.seal_palette();
                self.palette_changed();
                Ok(text(format!("Colour {i} is now {ty}")))
            }
            "list_settings" => {
                let filter = a["group"].as_str().unwrap_or("");
                let mut out = vec![];
                for g in schema::ALL {
                    for f in g.fields {
                        if !f.key.starts_with(filter) && !g.title.to_lowercase().contains(&filter.to_lowercase()) {
                            continue;
                        }
                        let range = match &f.kind {
                            schema::Kind::Num { min, max, .. } => json!([min, max]),
                            schema::Kind::Select(o) => json!(o.iter().map(|x| x.0).collect::<Vec<_>>()),
                            schema::Kind::Bool => json!("true/false"),
                            schema::Kind::Color => json!("[r, g, b] 0-1"),
                            schema::Kind::Vec3 { .. } => json!("[x, y, z]"),
                            schema::Kind::Set(o) => json!({ "any_of": o.iter().map(|x| x.0).collect::<Vec<_>>(), "as": "text, with commas between" }),
                            schema::Kind::Palette => json!({ "names": std::iter::once("scene").chain(magic_prism::palettes::PRESETS.iter().map(|p| p.name.as_str())).collect::<Vec<_>>(), "also": "an imported palette's name" }),
                            schema::Kind::Size(o) => json!({ "presets": o.iter().map(|x| x.0).collect::<Vec<_>>(), "custom": format!("any \"WIDTHxHEIGHT\", {} to {} pixels a side", crate::units::MIN_SIDE, crate::units::max_side()) }),
                        };
                        // In the user's terms (exposure as MagicaVoxel's multiplier).
                        let value = crate::units::shown(f.key, &self.settings.0.get(f.key).cloned().unwrap_or((f.default)()));
                        out.push(json!({ "key": f.key, "label": f.label, "group": g.title, "value": value, "range": range, "help": f.help }));
                    }
                }
                // (The table itself is far too long to read; its name says which it is.)
                if "post.lut".starts_with(filter) || "image".contains(&filter.to_lowercase()) {
                    let name = magic_prism::lut::Lut::name_in(&self.settings.string("post.lut", ""));
                    out.push(json!({ "key": "post.lut", "label": "Colour grade (LUT)", "group": "Image", "value": name.unwrap_or_default(), "range": "the path of a 3D .cube file to load, or \"\" for none", "help": "A colour table applied to the finished picture, kept in the scene" }));
                }
                Ok(text(Value::Array(out)))
            }
            "set_lights" => {
                if let Some(given) = a["lights"].as_array() {
                    let mut lights = vec![];
                    for g in given {
                        let mut l: magic_prism::lights::Light = serde_json::from_value(g.clone()).map_err(|e| format!("light {}: {e}", lights.len()))?;
                        if let Some(p) = g["aim_at"].as_array().filter(|p| p.len() == 3) {
                            l.aim_at([0, 1, 2].map(|i| p[i].as_f64().unwrap_or(0.0)));
                        }
                        lights.push(l);
                    }
                    self.light_sel = None;
                    self.set_lights(&lights);
                }
                if let Some(on) = a["layer_on"].as_bool() {
                    self.set_lights_layer(on);
                }
                self.image_dirty = true;
                let now = magic_prism::lights::from_settings(&self.settings);
                Ok(text(format!("Lights layer {}; {} light(s): {}", if magic_prism::lights::layer_on(&self.settings) { "on" } else { "off" }, now.len(), serde_json::to_string(&now).unwrap_or_default())))
            }
            "group_objects" => {
                let ids: Vec<i32> = a["object_ids"].as_array().ok_or("object_ids needed")?.iter().filter_map(|x| x.as_i64()).map(|x| x as i32).collect();
                let first = *ids.first().ok_or("object_ids is empty")?;
                let path = self.object_path(first)?;
                let parent = path[..path.len() - 1].to_vec();
                for &id in &ids[1..] {
                    let p = self.object_path(id)?;
                    if p[..p.len() - 1] != parent[..] {
                        return Err(format!("object {id} isn't in the same group as {first}"));
                    }
                }
                let name = a["name"].as_str().map(String::from);
                let mut made = None;
                self.with_graph(true, |f, _, _| {
                    let g = objects::group(f, &parent, &ids)?;
                    if let Some(n) = &name {
                        objects::set_name(f, g, n);
                    }
                    made = Some(g);
                    Some(g)
                });
                let g = made.ok_or("couldn't group those objects")?;
                Ok(text(json!({ "group_id": g, "objects": ids }).to_string()))
            }
            "ungroup" => {
                let id = a["group_id"].as_i64().ok_or("group_id needed")? as i32;
                let path = self.object_path(id)?;
                let file = &self.scene.as_ref().ok_or("no scene")?.baker.file;
                if !crate::edit::is_group(file, id) {
                    return Err(format!("{id} isn't a group"));
                }
                let mut result = Err(String::new());
                self.with_graph(true, |f, _, _| {
                    result = objects::ungroup(f, &path);
                    None
                });
                let kids = result?;
                Ok(text(json!({ "objects": kids }).to_string()))
            }
            "set_key_ease" => {
                let ease = a["ease"].as_str().ok_or("ease needed")?;
                if !magic_prism::scene::EASES.iter().any(|e| e.0 == ease) {
                    return Err(format!("unknown ease {ease}: use linear, smooth, in, out or hold"));
                }
                let frames: Option<Vec<i32>> = a["frames"].as_array().map(|f| f.iter().filter_map(|x| x.as_i64()).map(|x| x as i32).collect());
                let pick = |f: i32| frames.as_ref().is_none_or(|l| l.contains(&f));
                let n;
                if a["target"].as_str() == Some("camera") {
                    let mut keys = self.camera_keys();
                    let mut count = 0;
                    for k in keys.iter_mut() {
                        if k["frame"].as_f64().is_some_and(|f| pick(f as i32)) {
                            k["ease"] = json!(ease);
                            count += 1;
                        }
                    }
                    self.set_camera_keys(keys);
                    magic_prism::settings::apply_camera_keys(&mut self.settings, self.time as f64);
                    self.changed();
                    n = count;
                } else {
                    let id = a["target"].as_i64().or_else(|| a["target"].as_str().and_then(|t| t.parse().ok())).ok_or("target: \"camera\" or an object id")? as i32;
                    self.object_path(id)?;
                    let keys: Vec<i32> = objects::key_frames(&self.scene.as_ref().unwrap().baker.file, id).into_iter().filter(|&f| pick(f)).collect();
                    if keys.is_empty() {
                        return Err(format!("object {id} has no keys at those frames"));
                    }
                    n = keys.len();
                    self.with_graph(true, |f, _, _| {
                        for &k in &keys {
                            objects::set_key_ease(f, id, k, ease);
                        }
                        Some(id)
                    });
                }
                Ok(text(format!("Set {n} key{} to {ease}", if n == 1 { "" } else { "s" })))
            }
            "set_frame" => {
                let f = a["frame"].as_i64().ok_or("frame needed")? as i32;
                self.set_time(f);
                Ok(text(format!("Frame {}", self.time)))
            }
            "render_preview" => self.render_preview(a["samples"].as_u64().unwrap_or(32).clamp(1, 1024) as u32, a["max_size"].as_u64().unwrap_or(640).clamp(64, 1600) as u32),
            "undo" => {
                let n = a["steps"].as_u64().unwrap_or(1).clamp(1, 100);
                for _ in 0..n {
                    self.undo();
                }
                Ok(text(format!("Undid {n} step(s)")))
            }
            "save_vox" => {
                if self.save(false) {
                    Ok(text(format!("Saved {}", self.scene.as_ref().unwrap().path.display())))
                } else {
                    Err("Couldn't save".into())
                }
            }
            "farm_status" => Ok(text(self.farm.status_value())),
            "render_on_farm" => {
                self.sync_ground();
                let to = self.last_frame();
                let s = self.scene.as_ref().unwrap();
                let first = (a["first_frame"].as_i64().unwrap_or(0) as i32).clamp(0, to);
                let last = a["last_frame"].as_i64().map(|v| (v as i32).clamp(0, to)).unwrap_or(to);
                let hdr = self.hdr.as_ref().filter(|_| self.settings.string("sky.mode", "uniform") == "hdr").map(|h| h.1.clone());
                self.farm.send_job(&s.name, &s.bytes, &self.settings, first, last, a["samples"].as_u64().unwrap_or(256) as u32, hdr);
                Ok(text(format!("Sending frames {first}-{last} to {}; check farm_status", self.farm.url())))
            }
            "open_file" | "new_scene" | "import_file" | "get_selection" | "select_objects" | "get_view" | "set_current_layer" => self.connect_tool(name, a),
            _ => Err(format!("Unknown tool {name}")),
        }
    }

    /// One object as a compact record.
    fn object_record(&self, path: &[i32], p: Option<&magic_prism::scene::Placed>) -> Value {
        let s = self.scene.as_ref().unwrap();
        let file = &s.baker.file;
        let node = *path.last().unwrap();
        let b = s.bounds.get(&node);
        let mut v = json!({ "id": node, "name": crate::edit::name_of(file, node) });
        if path.len() >= 2 {
            v["group"] = json!(path[path.len() - 2]);
        }
        match p {
            Some(p) => {
                v["model"] = json!(p.model);
                v["size"] = json!(file.models[p.model].size);
            }
            None => {
                if let Some(Node::Transform { child, .. }) = file.nodes.get(&node) {
                    if let Some(Node::Group { children, .. }) = file.nodes.get(child) {
                        v["members"] = json!(children.len());
                    }
                }
            }
        }
        if let Some(b) = b {
            v["bounds"] = json!([b.0, b.1]);
        }
        if let Some(Node::Transform { frames, layer, .. }) = file.nodes.get(&node) {
            if *layer != 0 {
                v["layer"] = json!(layer);
            }
            let keys = frames.iter().filter(|f| f.frame.is_some()).count();
            if keys > 0 {
                v["keyframes"] = json!(keys);
            }
        }
        if objects::is_hidden(file, node) {
            v["hidden"] = json!(true);
        }
        for (name, flag) in RENDER_FLAGS {
            if objects::has_render_flag(file, node, flag) {
                v[name] = json!(true);
            }
        }
        v
    }

    /// Everything under a group (or the top level), with paths: (path, placement if a model).
    fn members(&self, group: Option<i32>) -> Result<Vec<Member>, String> {
        let s = self.scene.as_ref().unwrap();
        let file = &s.baker.file;
        let base = match group {
            Some(g) => self.object_path(g)?,
            None => vec![],
        };
        let group_node = match group {
            Some(g) => match file.nodes.get(&g) {
                Some(Node::Transform { child, .. }) if matches!(file.nodes.get(child), Some(Node::Group { .. })) => *child,
                _ => return Err(format!("{g} isn't a group")),
            },
            None => match file.nodes.get(&0) {
                Some(Node::Transform { child, .. }) => *child,
                _ => return Ok(vec![]),
            },
        };
        let placed: std::collections::HashMap<i32, magic_prism::scene::Placed> = placements(file, self.time).into_iter().filter_map(|(p, pl)| p.last().map(|&n| (n, pl))).collect();
        let kids = match file.nodes.get(&group_node) {
            Some(Node::Group { children, .. }) => children.clone(),
            _ => vec![],
        };
        Ok(kids
            .into_iter()
            .filter(|k| matches!(file.nodes.get(k), Some(Node::Transform { .. })))
            .map(|k| {
                let mut p = base.clone();
                p.push(k);
                (p, placed.get(&k).cloned())
            })
            .collect())
    }

    /// A short summary that fits in one tool result however big the scene is.
    /// get_app_log: state now, then the log's tail.
    fn app_log_tool(&mut self, a: &Value) -> Value {
        if let Some(v) = a["verbose"].as_bool() {
            self.log.verbose = v;
            self.log.add("app", format!("Verbose log {}", if v { "on" } else { "off" }));
        }
        let n = a["lines"].as_u64().unwrap_or(150).clamp(1, 3000) as usize;
        let state = self.debug_state();
        let lines = self.log.tail(n).join("\n");
        json!({ "content": [{ "type": "text", "text": format!("State:\n{}\n\nLog (last {n} lines):\n{lines}", serde_json::to_string_pretty(&state).unwrap_or_default()) }] })
    }

    /// File a bug report with the app's state and the last `lines` of the log.
    pub fn file_bug(&mut self, r: &crate::bugs::Report, lines: usize, png: Option<Vec<u8>>) -> Result<std::path::PathBuf, String> {
        let state = self.debug_state();
        let log: Vec<String> = self.log.tail(lines).into_iter().map(String::from).collect();
        let refs: Vec<&str> = log.iter().map(|s| s.as_str()).collect();
        let p = crate::bugs::write(r, &state, &refs, png)?;
        self.log.add("bug", format!("Filed bug report \"{}\" ({})", r.title.trim(), p.display()));
        Ok(p)
    }

    /// The app's state for debugging: what's open, the view, frame, camera (live, keyed, slots),
    /// selection, render and output sizes (each one named for what it is), export.
    pub fn debug_state(&self) -> Value {
        let st = &self.settings;
        let keys = self.camera_keys();
        let size_at = |k: f64| {
            let mut s = magic_prism::settings::Snapshot(st.0.clone());
            s.set("out.previewScale", json!(k));
            let (w, h) = magic_prism::settings::output_size(&s);
            json!([w, h])
        };
        let file = self.scene.as_ref().map(|s| &s.baker.file);
        let names = |ids: &[i32]| -> Vec<Value> {
            ids.iter().map(|&n| json!({ "id": n, "name": file.and_then(|f| f.nodes.get(&n)).and_then(|nd| nd.attrs().get("_name").cloned()).unwrap_or_default() })).collect()
        };
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "gpu": self.renderer.adapter_name,
            "file": self.scene.as_ref().map(|s| s.path.display().to_string()),
            "unsaved_changes": self.unsaved(),
            "view": if self.view == crate::app::View::Render { "render" } else { "model" },
            "frame": self.time, "end_frame": self.timeline_end(), "last_frame": self.last_frame(), "fps": st.num("anim.fps", 30.0), "playing": self.playing,
            "camera": {
                "projection": st.string("cam.projection", "pers"), "target": st.vec("cam.target", [0.0; 3]), "yaw": st.num("cam.yaw", 0.0), "pitch": st.num("cam.pitch", 0.0), "roll": st.num("cam.roll", 0.0),
                "distance": st.num("cam.distance", 0.0), "fov": st.num("cam.fov", 45.0), "ortho_size": st.num("cam.orthoSize", 100.0), "aperture": magic_prism::settings::live_aperture(st), "focus_distance": magic_prism::settings::live_focus(st),
                "key_frames": keys.iter().filter_map(|k| k["frame"].as_f64()).collect::<Vec<_>>(),
                "off_its_keys": self.camera_off_keys(),
                "camera_row_selected": self.tl.camera_selected,
                "current_slot": self.slot,
                "stored_slots": file.map(magic_prism::vox_settings::stored_camera_slots).unwrap_or_default(),
                "note": "With camera keys, changing frame puts the camera where the keys say (an unkeyed move is dropped). The Render view and Save image use the live camera; Render animation and the farm follow the keys.",
            },
            "selection": names(&self.editor.objects()),
            "editing": self.editor.editing.as_ref().map(|e| json!({ "object": e.node, "model": e.model, "selected_voxels": self.editor.selection.len() })),
            "open_groups": self.editor.focus,
            "selected_keys": self.tl.keys.len(),
            "undo_steps": [self.editor.can_undo(), self.editor.can_redo()],
            "model_view": { "size": [self.renderer.model_width, self.renderer.model_height], "grid": st.boolean("view.grid", true), "ground": st.boolean("view.ground", true), "edges": st.boolean("view.edges", true) },
            "render_view": { "samples_so_far": self.renderer.samples, "stop_at": st.num("rt.maxSamples", 1024.0), "drawn_size": [self.renderer.width, self.renderer.height], "denoise": st.boolean("dn.enabled", true), "ruler": st.boolean("view.ruler", false), "thirds": st.boolean("view.thirds", false) },
            "output": {
                "final_size": size_at(1.0),
                "preview_size": size_at(st.num("out.previewScale", 0.5)),
                "resolution_setting": st.string("out.resolution", ""), "preview_scale": st.num("out.previewScale", 0.5), "export_samples": st.num("anim.exportSamples", 256.0),
                "note": "final_size is the image's full size; the Render view shows preview_size; Save image, Render animation and the farm write final_size.",
            },
            "exporting": self.export.is_some(),
            "last_export": self.exported.as_ref().map(|p| p.display().to_string()),
            "message": self.message.as_ref().map(|m| m.0.clone()),
            "error": self.error,
            "verbose_log": self.log.verbose,
            "log_file": self.log.path.display().to_string(),
            "bug_folder": crate::bugs::dir().display().to_string(),
        })
    }

    fn scene_summary(&self) -> Value {
        let s = self.scene.as_ref().unwrap();
        let file = &s.baker.file;
        let g = &s.baker.grid;
        let placed = placements(file, self.time);
        let groups = file.nodes.iter().filter(|(id, n)| **id != 0 && matches!(n, Node::Transform { child, .. } if matches!(file.nodes.get(child), Some(Node::Group { .. })))).count();
        let hidden = file.nodes.values().filter(|n| matches!(n, Node::Transform { .. }) && n.attrs().get("_hidden").is_some_and(|v| v == "1")).count();
        let top = self.members(None).unwrap_or_default();
        let mut used = std::collections::BTreeMap::<u8, usize>::new();
        for m in &file.models {
            for v in &m.voxels {
                *used.entry(v[3]).or_default() += 1;
            }
        }
        // Unused palette slots as ranges, e.g. "120-140, 200".
        let mut ranges = vec![];
        let mut i = 1u16;
        while i <= 255 {
            if used.contains_key(&(i as u8)) {
                i += 1;
                continue;
            }
            let a = i;
            while i <= 255 && !used.contains_key(&(i as u8)) {
                i += 1;
            }
            ranges.push(if i - 1 == a { a.to_string() } else { format!("{a}-{}", i - 1) });
        }
        let mut in_use: Vec<(u8, usize)> = used.into_iter().collect();
        in_use.sort_by_key(|x| std::cmp::Reverse(x.1));
        let hi = [0, 1, 2].map(|i| g.origin[i] + g.dims[i] as i32 - 1);
        let st = &self.settings;
        let keys = self.camera_keys();
        json!({
            "file": s.name, "voxels": g.voxel_count,
            "counts": { "objects": placed.len(), "groups": groups, "models": file.models.len(), "hidden": hidden, "top_level": top.len() },
            "world_bounds": [g.origin, hi],
            "ground_height": s.ground,
            "animation": { "length": self.timeline_end(), "last_frame": self.last_frame(), "rendered_by_default": [0, self.last_frame()], "scene_keyframes_end": s.frames, "current_frame": self.time, "fps": st.num("anim.fps", 30.0), "view_follows_camera_keys": self.tl.camera_follow },
            "camera_keyframes": if keys.len() <= 12 { json!(keys) } else { json!(format!("{} keys from frame {} to {}", keys.len(), keys[0]["frame"], keys[keys.len() - 1]["frame"])) },
            "layers": file.layers.iter().filter(|(id, d)| d.contains_key("_name") || file.hidden_layers.contains(id)).map(|(id, d)| json!({ "id": id, "name": d.get("_name"), "hidden": file.hidden_layers.contains(id) })).collect::<Vec<_>>(),
            "top_level": top.iter().take(60).map(|(p, pl)| self.object_record(p, pl.as_ref())).collect::<Vec<_>>(),
            "top_level_listed": format!("{} of {} (list_objects pages through the rest and into groups)", top.len().min(60), top.len()),
            "palette_in_use": in_use.iter().take(48).map(|(i, n)| format!("{i}:{}:{n}{}", hex(file.palette[*i as usize]), file.materials.get(&(*i as i32)).and_then(|m| m.get("_type")).filter(|t| *t != "_diffuse").map(|t| format!(":{}", t.trim_start_matches('_'))).unwrap_or_default())).collect::<Vec<_>>(),
            "palette_note": format!("index:hex:voxels[:material]; {} colours in use", in_use.len()),
            "unused_palette_slots": ranges.join(", "),
            "camera": live_camera(st),
            "editor": { "selected": self.editor.selected, "editing_model": self.editor.editing.as_ref().map(|e| e.model), "colour": self.editor.color },
            "next": "list_objects (group, name filter, offset, limit) to find objects; get_object for one object's details.",
        })
    }

    /// Path-trace the current camera at a small size and return the image.
    fn render_preview(&mut self, samples: u32, max: u32) -> Result<Value, String> {
        let (w, h) = magic_prism::settings::output_size(&self.settings);
        let full = {
            let mut s = magic_prism::settings::Snapshot(self.settings.0.clone());
            s.set("out.previewScale", json!(1.0));
            magic_prism::settings::output_size(&s)
        };
        self.sync_ground();
        self.sync_looks();
        let f = self.traced_frame();
        self.sync_lights();
        let mut post = magic_prism::settings::post(&self.settings);
        post.look.frame = self.time;
        let (pw, ph, px) = preview_pixels(&mut self.renderer, &f, &post, samples, full, max, (w, h));
        let png = magic_prism::renderer::encode_png(pw, ph, &px)?;
        self.changed();
        use base64::Engine;
        Ok(json!({ "content": [
            { "type": "image", "data": base64::engine::general_purpose::STANDARD.encode(png), "mimeType": "image/png" },
            { "type": "text", "text": format!("{pw}×{ph}, {samples} samples, frame {}", self.time) }
        ] }))
    }
}

/// Pixel art's palette by name, for set_settings: what goes in `pixel.palette` and `pixel.colors`.
fn pixel_palette(name: &str) -> Result<(String, String), String> {
    use magic_prism::palettes::{choose, to_text};
    let mut s = magic_prism::settings::Snapshot(Default::default());
    match choose(&mut s, name) {
        Ok(()) => Ok((s.string("pixel.palette", "scene"), s.string("pixel.colors", ""))),
        Err(e) => {
            let imported = crate::palette_presets::list(&crate::palette_presets::folder());
            imported.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| (p.name.clone(), to_text(&p.colours))).ok_or(e)
        }
    }
}

/// render_preview's picture: `samples` of the frame at the full output size `full` brought
/// down to `max` pixels on its longer side, as (width, height, RGBA). The renderer is left at
/// the Render view's size `view` again, with a new output texture (the Render view points egui
/// at it: see `Shown::stale`).
pub fn preview_pixels(renderer: &mut magic_prism::renderer::Renderer, f: &magic_prism::settings::Frame, post: &magic_prism::settings::Post, samples: u32, full: (u32, u32), max: u32, view: (u32, u32)) -> (u32, u32, Vec<u8>) {
    let k = (max as f64 / full.0.max(full.1) as f64).min(1.0);
    let (pw, ph) = (((full.0 as f64 * k).round() as u32).max(1), ((full.1 as f64 * k).round() as u32).max(1));
    renderer.resize(pw, ph);
    renderer.samples = 0;
    let mut done = 0;
    while done < samples {
        let n = (samples - done).min(8);
        renderer.trace(f, n);
        renderer.wait();
        done += n;
    }
    // Lines, blocks and grain as big in this picture as in the full-size one.
    let mut post = post.clone();
    post.look.scale = pw as f64 / full.0.max(1) as f64;
    renderer.look(f, &post, u32::MAX);
    // (A transparent background as the checkerboard the Render view shows.)
    let px = renderer.read_shown(&post);
    // Back to the Render view's size (it starts over).
    renderer.resize(view.0, view.1);
    (pw, ph, px)
}

/// set_object's names for the objects' render flags.
const RENDER_FLAGS: [(&str, u8); 2] = [("hidden_from_camera", magic_prism::scene::NO_CAMERA), ("no_shadow", magic_prism::scene::NO_SHADOW)];

/// What a scene tool changed, for the app to show (`MirrorApp::apply_effects`).
#[derive(Default)]
pub struct Effects {
    /// Grid regions to upload.
    pub boxes: Vec<magic_prism::scene::GridBox>,
    /// Objects were added, removed, moved or keyed.
    pub graph: bool,
    pub palette: bool,
    /// The camera keys changed.
    pub keys: bool,
    /// Settings changed: the render starts over...
    pub changed: bool,
    /// ...and the image settings may have too.
    pub image: bool,
}

/// The parts of the app that the scene-changing tools work on. They run on these alone, so the
/// tests can run them without the window or a GPU; `MirrorApp::tool` then shows what changed.
pub struct SceneTools<'a> {
    pub baker: &'a mut magic_prism::scene::SceneBaker,
    pub editor: &'a mut crate::edit::Editor,
    pub settings: &'a mut magic_prism::settings::Snapshot,
    /// The frame shown.
    pub time: i32,
    /// The ground's height (Scene::ground), fixed while the scene is open.
    pub ground: i32,
    /// The current layer (timeline::State::current_layer): add_model puts new models on it.
    pub layer: Option<i32>,
}

/// Camera keyframes (the `cam.keys` setting), sorted by frame.
fn camera_keys(settings: &magic_prism::settings::Snapshot) -> Vec<Value> {
    let mut keys: Vec<Value> = serde_json::from_str(&settings.string("cam.keys", "[]")).unwrap_or_default();
    keys.retain(|k| k["frame"].as_f64().is_some());
    keys.sort_by(|a, b| a["frame"].as_f64().partial_cmp(&b["frame"].as_f64()).unwrap());
    keys
}

impl SceneTools<'_> {
    /// Run `name` if it is one of these tools (None otherwise): the result and what to refresh.
    pub fn run(&mut self, name: &str, a: &Value) -> Option<Result<(Value, Effects), String>> {
        let scene_tool = matches!(name, "set_voxels" | "draw_shapes" | "add_model" | "move_object" | "set_object" | "duplicate_object" | "delete_object" | "set_object_animation" | "set_palette" | "set_settings" | "set_camera_keyframes");
        scene_tool.then(|| {
            let mut fx = Effects::default();
            self.tool(name, a, &mut fx).map(|v| (v, fx))
        })
    }

    /// Change the scene graph as one undo step; `f` returns what to select (None keeps it).
    fn with_graph(&mut self, fx: &mut Effects, f: impl FnOnce(&mut magic_prism::vox::VoxFile) -> Option<i32>) {
        let snap = self.editor.snapshot(&self.baker.file);
        let select = f(&mut self.baker.file);
        self.editor.commit_graph(snap, &self.baker.file);
        if let Some(n) = select {
            self.editor.select_only(Some(n));
        }
        fx.graph = true;
    }

    fn tool(&mut self, name: &str, a: &Value, fx: &mut Effects) -> Result<Value, String> {
        let time = self.time;
        match name {
            "set_voxels" => {
                let id = a["model_id"].as_u64().ok_or("model_id needed")? as usize;
                let cells: Vec<([i32; 3], u8)> = a["voxels"]
                    .as_array()
                    .ok_or("voxels needed")?
                    .iter()
                    .filter_map(|v| {
                        let v = v.as_array()?;
                        Some(([v.first()?.as_i64()? as i32, v.get(1)?.as_i64()? as i32, v.get(2)?.as_i64()? as i32], v.get(3)?.as_i64()?.clamp(0, 255) as u8))
                    })
                    .collect();
                if id >= self.baker.file.models.len() {
                    return Err(format!("No model {id}"));
                }
                let (boxes, n) = self.editor.set_cells(self.baker, id, &cells);
                fx.boxes = boxes;
                Ok(text(format!("Changed {n} voxels")))
            }
            "draw_shapes" => {
                let id = a["model_id"].as_u64().ok_or("model_id needed")? as usize;
                let model = self.baker.file.models.get(id).ok_or(format!("No model {id}"))?;
                let mut cur: std::collections::HashMap<[i32; 3], u8> = model.voxels.iter().map(|v| ([v[0] as i32, v[1] as i32, v[2] as i32], v[3])).collect();
                let mut cells = vec![];
                for sh in a["shapes"].as_array().ok_or("shapes needed")? {
                    let mode = sh["mode"].as_str().unwrap_or("set");
                    let color = if mode == "erase" { 0 } else { sh["color"].as_i64().unwrap_or(self.editor.color as i64).clamp(1, 255) as u8 };
                    for p in shape_cells(sh)? {
                        let filled = cur.get(&p).copied().unwrap_or(0) != 0;
                        let ok = match mode {
                            "add" => !filled,
                            "paint" | "erase" => filled,
                            _ => true,
                        };
                        if ok {
                            cur.insert(p, color);
                            cells.push((p, color));
                        }
                    }
                }
                let (boxes, n) = self.editor.set_cells(self.baker, id, &cells);
                fx.boxes = boxes;
                Ok(text(format!("Changed {n} voxels")))
            }
            "add_model" => {
                let size = i3(&a["size"]).ok_or("size needed")?.map(|v| v.clamp(1, 256));
                let pos = i3(&a["position"]).ok_or("position needed")?;
                let name = a["name"].as_str().unwrap_or("model").to_string();
                // add_model stands the model on `at`; position is its centre.
                let at = [pos[0], pos[1], pos[2] - size[2] / 2];
                // The ground (fixed while the scene is open).
                let ground = self.ground;
                // At the top level, on the current layer when the user has picked one (layers.rs).
                let layer = self.layer;
                let mut made = None;
                self.with_graph(fx, |f| {
                    let n = crate::layers::add_model_on(f, &[], size, at, time, layer)?;
                    objects::set_name(f, n, &name);
                    made = Some(n);
                    Some(n)
                });
                let n = made.unwrap_or(-1);
                let m = self.baker.file.models.len() - 1;
                let mut out = json!({ "object_id": n, "model_id": m });
                let (onto, locked) = crate::layers::onto_words(&self.baker.file, &self.editor.locked_layers, layer);
                if let Some(l) = layer {
                    out["layer"] = json!(l);
                    let hidden = self.baker.file.hidden_layers.contains(&l);
                    if locked {
                        // (It can't be selected there.)
                        self.editor.select_only(None);
                    }
                    if hidden || locked {
                        out["note"] = json!(format!("Added{onto}{}", if locked { " (the layer is locked: unlock it to move it)" } else { "" }));
                    }
                }
                for (k, v) in added_box(size, pos, ground).as_object().unwrap() {
                    out[k] = v.clone();
                }
                Ok(text(out))
            }
            "move_object" | "set_object" | "duplicate_object" | "delete_object" | "set_object_animation" => {
                let id = a["object_id"].as_i64().ok_or("object_id needed")? as i32;
                let path = path_of(&self.baker.file, id)?;
                let mut result = json!({ "object_id": id });
                let mut new_id = None;
                self.with_graph(fx, |f| {
                    match name {
                        "move_object" => {
                            let pos = i3(&a["position"]).unwrap_or([0; 3]);
                            objects::set_position(f, id, pos, a["rotation_z"].as_f64().map(rot_z));
                        }
                        "set_object" => {
                            if let Some(d) = i3(&a["move_by"]) {
                                objects::translate_all(f, &path, d, time);
                            }
                            if let Some(q) = a["rotate"].as_i64() {
                                objects::rotate_z(f, id, q as i32);
                            }
                            if let Some(n) = a["name"].as_str() {
                                objects::set_name(f, id, n);
                            }
                            if let Some(h) = a["hidden"].as_bool() {
                                objects::set_hidden(f, id, h);
                            }
                            for (name, flag) in RENDER_FLAGS {
                                if let Some(on) = a[name].as_bool() {
                                    objects::set_render_flag(f, id, flag, on);
                                }
                            }
                            if let Some(l) = a["layer"].as_i64() {
                                objects::set_layer(f, id, l as i32);
                            }
                        }
                        "duplicate_object" => {
                            let copy = objects::duplicate(f, &path)?;
                            let b = magic_prism::scene::node_bounds(f, time);
                            let w = b.get(&id).map(|(lo, hi)| hi[0] - lo[0] + 2).unwrap_or(1);
                            let off = i3(&a["offset"]).unwrap_or([w, 0, 0]);
                            let mut cp = path.clone();
                            *cp.last_mut().unwrap() = copy;
                            objects::translate_all(f, &cp, off, time);
                            new_id = Some(copy);
                            return Some(copy);
                        }
                        "delete_object" => objects::delete(f, &path),
                        _ => {
                            let keys: Vec<(i32, [i32; 3], Option<Rot3>)> = a["keyframes"]
                                .as_array()
                                .map(|k| k.iter().filter_map(|k| Some((k["frame"].as_i64()? as i32, i3(&k["position"])?, k["rotation_z"].as_f64().map(rot_z)))).collect())
                                .unwrap_or_default();
                            objects::set_animation(f, id, &keys);
                            for k in a["keyframes"].as_array().into_iter().flatten() {
                                if let (Some(fr), Some(e)) = (k["frame"].as_i64(), k["ease"].as_str()) {
                                    objects::set_key_ease(f, id, fr as i32, e);
                                }
                            }
                        }
                    }
                    Some(id)
                });
                if name == "delete_object" {
                    self.editor.select_only(None);
                }
                if let Some(n) = new_id {
                    result = json!({ "object_id": n });
                }
                Ok(text(result))
            }
            "set_palette" => {
                // One undo step for all the colours; each keeps its material.
                let len = self.editor.undo_len();
                let mut n = 0;
                for c in a["colors"].as_array().ok_or("colors needed")? {
                    let i = c["index"].as_u64().unwrap_or(0) as usize;
                    let h = c["hex"].as_str().unwrap_or("").trim_start_matches('#');
                    if !(1..=255).contains(&i) || h.len() != 6 || !h.is_ascii() {
                        continue;
                    }
                    let p = |k: usize| u8::from_str_radix(&h[k..k + 2], 16).unwrap_or(0);
                    let material = self.baker.file.materials.get(&(i as i32)).cloned();
                    self.editor.seal_palette();
                    self.editor.set_palette(&mut self.baker.file, i, [p(0), p(2), p(4), 255], material);
                    n += 1;
                }
                self.editor.seal_palette();
                self.editor.join_since(len);
                fx.palette = true;
                Ok(text(format!("Set {n} colours")))
            }
            "set_settings" => {
                let given = a["values"].as_object().ok_or("values needed")?;
                // In the user's terms (exposure as MagicaVoxel's multiplier, sizes as text):
                // all checked before any is set.
                let mut values = serde_json::Map::new();
                let mut notes = vec![];
                for (k, v) in given {
                    if (k == "cam.aperture" || k == "cam.focus") && magic_prism::settings::lens_key(self.settings, k) != k {
                        notes.push(format!("The camera keys set {k} at this frame, so the view doesn't change: this is the scene's own value, used by keys without one. Use set_camera_keyframes to change the keyed value"));
                    }
                    if k == "pixel.palette" {
                        let (name, colours) = pixel_palette(v.as_str().unwrap_or(""))?;
                        values.insert(k.clone(), json!(name));
                        values.insert("pixel.colors".into(), json!(colours));
                        continue;
                    }
                    if k == "post.lut" {
                        let path = v.as_str().ok_or("post.lut takes the path of a .cube file, or \"\" for none")?;
                        let setting = if path.is_empty() { String::new() } else {
                            let (lut, note) = magic_prism::lut::read_cube(std::path::Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
                            notes.extend(note);
                            lut.to_setting()
                        };
                        values.insert(k.clone(), json!(setting));
                        continue;
                    }
                    let (v, note) = crate::units::from_user(k, v)?;
                    values.insert(k.clone(), v);
                    notes.extend(note);
                }
                let before: crate::edit::SettingValues = values.keys().map(|k| (k.clone(), self.settings.0.get(k).cloned())).collect();
                for (k, v) in &values {
                    self.settings.set(k, v.clone());
                }
                self.editor.push_settings(before, values.iter().map(|(k, v)| (k.clone(), Some(v.clone()))).collect());
                fx.changed = true;
                fx.image = true;
                Ok(text(format!("Set {} settings{}", values.len(), notes.iter().map(|n| format!(". {n}")).collect::<String>())))
            }
            "set_camera_keyframes" => {
                let replace = a["replace"].as_bool().unwrap_or(true);
                let mut keys = if replace { vec![] } else { camera_keys(self.settings) };
                let s = &self.settings;
                let mut prev = json!({ "target": s.vec("cam.target", [0.0; 3]), "yaw": s.num("cam.yaw", -135.0), "pitch": s.num("cam.pitch", 30.0), "roll": s.num("cam.roll", 0.0), "distance": s.num("cam.distance", 100.0), "fov": s.num("cam.fov", 45.0), "orthoSize": s.num("cam.orthoSize", 100.0) });
                let mut given: Vec<Value> = a["keyframes"].as_array().cloned().unwrap_or_default();
                given.sort_by_key(|k| k["frame"].as_i64().unwrap_or(0));
                for k in given {
                    let mut key = prev.clone();
                    key["frame"] = k["frame"].clone();
                    for (from, to) in [("target", "target"), ("yaw", "yaw"), ("pitch", "pitch"), ("roll", "roll"), ("distance", "distance"), ("fov", "fov"), ("ortho_size", "orthoSize"), ("ease", "ease"), ("aperture", "aperture"), ("focus", "focus"), ("focus_distance", "focus")] {
                        if !k[from].is_null() {
                            key[to] = k[from].clone();
                        }
                    }
                    // Depth of field (lens.rs): aperture >= 0, focus >= 0 (0 = the target).
                    if let Some(p) = k["focus_on"].as_array().filter(|p| p.len() == 3) {
                        let p = [0, 1, 2].map(|i| p[i].as_f64().unwrap_or(0.0));
                        key["focus"] = json!(crate::lens::focus_on(&key, p)?);
                    }
                    for f in ["aperture", "focus"] {
                        match key.get(f) {
                            Some(v) if !v.is_null() && !v.as_f64().is_some_and(|x| x >= 0.0 && x.is_finite()) => return Err(format!("{f} at frame {} must be a number, 0 or more", key["frame"])),
                            _ => {}
                        }
                    }
                    keys.retain(|x| x["frame"] != key["frame"]);
                    prev = key.clone();
                    prev.as_object_mut().unwrap().remove("ease");
                    keys.push(key);
                }
                keys.sort_by_key(|k| k["frame"].as_i64().unwrap_or(0));
                let n = keys.len();
                // The keys and the timeline's end are one undo step.
                let len = self.editor.undo_len();
                let before = self.settings.string("cam.keys", "[]");
                let after = Value::Array(keys).to_string();
                self.settings.set("cam.keys", json!(after.clone()));
                magic_prism::settings::forget_unkeyed_lens(self.settings);
                self.editor.push_camera_keys(before, after);
                if let Some(e) = a["end_frame"].as_i64() {
                    let before = self.settings.0.get("anim.end").cloned();
                    self.settings.set("anim.end", json!(e));
                    self.editor.push_settings(vec![("anim.end".into(), before)], vec![("anim.end".into(), Some(json!(e)))]);
                }
                self.editor.join_since(len);
                fx.keys = true;
                fx.changed = true;
                magic_prism::settings::apply_camera_keys(self.settings, self.time as f64);
                let len = self.timeline_end();
                Ok(text(format!("{n} camera keys; the timeline is {len} frames long (0 to {})", crate::frames::last_frame(len))))
            }
            _ => Err(format!("Unknown tool {name}")),
        }
    }

    /// The timeline's length in frames (as `MirrorApp::timeline_end`; frames.rs).
    fn timeline_end(&self) -> i32 {
        let set = self.settings.num("anim.end", 0.0) as i32;
        if set > 0 {
            return set;
        }
        let last_key = camera_keys(self.settings).iter().filter_map(|k| k["frame"].as_f64()).fold(0.0, f64::max) as i32;
        crate::frames::length(set, animation_length(&self.baker.file), last_key)
    }
}

impl MirrorApp {
    /// Show what a scene tool changed.
    fn apply_effects(&mut self, fx: Effects) {
        self.upload(&fx.boxes);
        if fx.graph {
            self.graph_changed(true);
            if let Some(s) = &mut self.scene {
                s.frames = animation_length(&s.baker.file);
            }
        }
        if fx.palette {
            self.palette_changed();
        }
        if fx.keys {
            self.keys_dirty = true;
        }
        if fx.image {
            self.image_dirty = true;
        }
        if fx.changed {
            self.changed();
        }
    }
}

// ---- Tools for a Claude app driving the open app: files, the selection and the view ----

/// The live camera as the tools give it (get_scene, get_view).
pub fn live_camera(st: &magic_prism::settings::Snapshot) -> Value {
    json!({ "projection": st.string("cam.projection", "pers"), "target": st.vec("cam.target", [0.0; 3]), "yaw": st.num("cam.yaw", -135.0), "pitch": st.num("cam.pitch", 30.0), "roll": st.num("cam.roll", 0.0), "distance": st.num("cam.distance", 100.0), "fov": st.num("cam.fov", 45.0), "ortho_size": st.num("cam.orthoSize", 100.0), "aperture": magic_prism::settings::live_aperture(st), "focus_distance": magic_prism::settings::live_focus(st), "lens_from_keys": st.0.contains_key(magic_prism::settings::KEYED_APERTURE) || st.0.contains_key(magic_prism::settings::KEYED_FOCUS) })
}

/// A .vox path given to open_file or import_file, checked: a whole path to a .vox file that is
/// there.
pub fn vox_path(a: &Value) -> Result<std::path::PathBuf, String> {
    let given = a["path"].as_str().map(str::trim).filter(|p| !p.is_empty()).ok_or("path needed: the .vox file's full path")?;
    let p = std::path::PathBuf::from(given);
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("vox")) {
        return Err(format!("{given} isn't a .vox file: only MagicaVoxel .vox files can be opened"));
    }
    if !p.is_absolute() {
        return Err(format!("{given} isn't a full path: give the whole path, e.g. C:\\Users\\me\\scenes\\pond.vox"));
    }
    if !p.exists() {
        return Err(format!("There's no file at {given}"));
    }
    if !p.is_file() {
        return Err(format!("{given} is a folder, not a file"));
    }
    Ok(p)
}

/// What open_file and new_scene do about the open scene's unsaved changes: go ahead (Ok(false)),
/// save first (Ok(true)), or refuse, saying what would be lost and how to go on.
pub fn unsaved_gate(unsaved: bool, reasons: &[String], name: &str, untitled: bool, a: &Value) -> Result<bool, String> {
    if !unsaved || a["discard_unsaved"].as_bool() == Some(true) {
        return Ok(false);
    }
    if a["save_first"].as_bool() == Some(true) {
        if untitled {
            return Err(format!("{name} is a new scene that has never been saved, so save_first has no file to save it to. Ask the user to save it (Ctrl+S) or whether to throw it away (discard_unsaved: true). Nothing was changed."));
        }
        return Ok(true);
    }
    Err(format!(
        "{name} has unsaved changes ({}). Nothing was changed. Ask the user whether to save them first (save_first: true) or to throw them away (discard_unsaved: true).",
        if reasons.is_empty() { "edits".to_string() } else { reasons.join(", ") }
    ))
}

/// The palette slots of a file's colours, side by side: what import_file says about colours.
fn colour_report(file: &magic_prism::vox::VoxFile, incoming: &[(u8, [u8; 4], Option<magic_prism::vox::Dict>)], m: &crate::libstore::ColourMatch) -> Value {
    let mut seen = std::collections::BTreeSet::new();
    let (mut same, mut reused, mut added, mut nearest) = (0, vec![], vec![], vec![]);
    for (i, rgba, _) in incoming {
        if *i == 0 || !seen.insert(*i) {
            continue;
        }
        let to = m.map[*i as usize];
        if m.new_entries.iter().any(|e| e.0 == to) {
            added.push(format!("{i}->{to} {}", hex(*rgba)));
        } else if file.palette[to as usize] != *rgba {
            nearest.push(format!("{i}->{to} (wanted {}, got {})", hex(*rgba), hex(file.palette[to as usize])));
        } else if to == *i {
            same += 1;
        } else {
            reused.push(format!("{i}->{to}"));
        }
    }
    let mut v = json!({
        "colours": seen.len(),
        "kept_same_slot": same,
        "reused_existing": reused,
        "added_to_free_slots": added,
    });
    if !nearest.is_empty() {
        v["nearest_existing"] = json!(nearest);
        v["warning"] = json!(format!("The palette had no free slots left, so {} colour{} use the nearest existing colour and may look different. To keep them, free some slots (colours no voxel uses are listed in get_scene's unused_palette_slots) and import again.", nearest.len(), if nearest.len() == 1 { "" } else { "s" }));
    }
    v
}

/// Whether a file has any animation: objects with several keys, or flipbook models.
fn animated(file: &magic_prism::vox::VoxFile) -> bool {
    file.nodes.values().any(|n| match n {
        Node::Transform { frames, .. } => frames.iter().filter(|f| f.frame.is_some()).count() > 1,
        Node::Shape { models, .. } => models.len() > 1,
        _ => false,
    })
}

/// What import_into did.
pub struct Imported {
    /// The new objects at the top level (one group, or the file's objects).
    pub roots: Vec<i32>,
    pub added: usize,
    pub nearest: usize,
    /// The colours, for the result (colour_report).
    pub colours: Value,
    pub animated: bool,
}

/// Put another file's objects into the scene's top level, as one undo step with the colours
/// they need (libstore's colour matching, as the library and paste use): grouped as `name` when
/// `as_group` (default: when there is more than one); at `at` (centred on x and y, lowest voxels
/// at z, as place_asset), or where they are in their file; on `layer` when given (else on the
/// layers they have in their file).
#[allow(clippy::too_many_arguments)]
pub fn import_into(editor: &mut crate::edit::Editor, file: &mut magic_prism::vox::VoxFile, asset: &magic_prism::vox::VoxFile, name: &str, at: Option<[i32; 3]>, as_group: Option<bool>, layer: Option<i32>) -> Result<Imported, String> {
    let tops = objects::children_at(asset, &[]);
    if tops.is_empty() {
        return Err("That file has no objects".into());
    }
    let (lo, hi) = crate::libstore::voxel_bounds(asset).ok_or("That file has no voxels")?;
    let frag = objects::extract(asset, &tops);
    let m = crate::libstore::match_colours(file, &frag.palette);
    let colours = colour_report(file, &frag.palette, &m);
    let group = tops.len() > 1 && as_group.unwrap_or(true);
    // Its middle (x, y) and base (z), as place_asset centres an asset.
    let centre = [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, lo[2]];
    let shift = match at {
        // A group gathers its objects round the origin and is itself put at `at`.
        Some(_) if group => centre.map(|c| -c),
        Some(at) => [0, 1, 2].map(|i| at[i] - centre[i]),
        None => [0; 3],
    };
    let len = editor.undo_len();
    let done = crate::libstore::insert_matched(editor, file, &[], &frag, shift).ok_or("This scene has no object list to add to: save it from MagicaVoxel 0.99+ first")?;
    let snap = editor.snapshot(file);
    let mut roots = done.roots.clone();
    if group {
        if let Some(g) = objects::group(file, &[], &roots) {
            objects::set_name(file, g, name);
            if let Some(at) = at {
                objects::offset_roots(file, &[g], at);
            }
            roots = vec![g];
        }
    } else if roots.len() == 1 && !name.is_empty() {
        objects::set_name(file, roots[0], name);
    }
    for &r in &roots {
        crate::layers::onto_current(file, &[], r, layer);
    }
    editor.commit_graph(snap, file);
    editor.join_since(len);
    Ok(Imported { roots, added: done.added, nearest: done.nearest, colours, animated: animated(asset) })
}

/// Select objects (all in one group, or all at the top level; none for an empty list), opening
/// their group and leaving any model being edited, as clicking them does.
pub fn select_in(editor: &mut crate::edit::Editor, file: &magic_prism::vox::VoxFile, ids: &[i32]) -> Result<(), String> {
    let mut ids = ids.to_vec();
    let mut seen = std::collections::HashSet::new();
    ids.retain(|n| seen.insert(*n));
    let mut parent: Option<Vec<i32>> = None;
    for &id in &ids {
        let p = path_of(file, id)?;
        let up = p[..p.len() - 1].to_vec();
        if parent.as_ref().is_some_and(|q| *q != up) {
            return Err(format!("Objects {} and {id} aren't in the same group: select objects from one group (or the top level) at a time", ids[0]));
        }
        if let Some(Node::Transform { layer, .. }) = file.nodes.get(&p[0]) {
            if editor.locked_layers.contains(layer) {
                return Err(format!("Object {id} is on a locked layer ({}): ask the user to unlock it first", crate::outliner::layer_name(file, *layer)));
            }
        }
        parent = Some(up);
    }
    // (Esc, twice at most: a voxel selection first, then the model.)
    while editor.editing.is_some() {
        editor.exit();
    }
    if let Some(p) = parent {
        editor.focus = p;
    }
    editor.selected = ids.first().copied();
    editor.also = ids.iter().skip(1).copied().collect();
    editor.version += 1;
    Ok(())
}

/// get_selection's answer.
pub fn selection_value(file: &magic_prism::vox::VoxFile, bounds: &crate::app::Bounds, editor: &crate::edit::Editor, layer: Option<i32>, time: i32) -> Value {
    let record = |n: i32| {
        let mut v = json!({ "id": n, "name": crate::edit::name_of(file, n) });
        if let Some(b) = bounds.get(&n) {
            v["bounds"] = json!([b.0, b.1]);
        }
        if crate::edit::is_group(file, n) {
            v["group"] = json!(true);
        }
        if let Ok(p) = path_of(file, n) {
            if let Some(l) = crate::layers::layer_of(file, p[0]) {
                v["layer"] = json!(l);
            }
        }
        v
    };
    let mut out = json!({
        "selected": editor.objects().into_iter().map(record).collect::<Vec<_>>(),
        "open_groups": editor.focus.iter().map(|&g| json!({ "id": g, "name": crate::edit::name_of(file, g) })).collect::<Vec<_>>(),
        "editing": null,
        "current_layer": null,
        "frame": time,
    });
    if let Some(e) = &editor.editing {
        let mut v = json!({ "object": e.node, "name": crate::edit::name_of(file, e.node), "model": e.model, "size": file.models.get(e.model).map(|m| m.size), "selected_voxels": editor.selection.len() });
        if let Some(lo) = editor.selection.iter().copied().reduce(|a, b| [0, 1, 2].map(|i| a[i].min(b[i]))) {
            let hi = editor.selection.iter().copied().reduce(|a, b| [0, 1, 2].map(|i| a[i].max(b[i]))).unwrap();
            v["selected_bounds_model"] = json!([lo, hi]);
            if let Ok(path) = path_of(file, e.node) {
                if let Some(p) = crate::world::model_placement(file, &path, time) {
                    let mut corners = editor.selection.iter().map(|c| magic_prism::scene::transform_voxel(file, &p, c[0], c[1], c[2]));
                    let first = corners.next().unwrap();
                    let (wlo, whi) = corners.fold((first, first), |(a, b), w| ([0, 1, 2].map(|i| a[i].min(w[i])), [0, 1, 2].map(|i| b[i].max(w[i]))));
                    v["selected_bounds_world"] = json!([wlo, whi]);
                }
            }
        }
        out["editing"] = v;
    }
    if let Some(l) = layer {
        out["current_layer"] = json!({ "id": l, "name": crate::outliner::layer_name(file, l), "hidden": file.hidden_layers.contains(&l), "locked": editor.locked_layers.contains(&l) });
    }
    out
}

/// What the middle of the view points at (get_view's `centre`): the first voxel on the camera's
/// line of sight, the object a click there would select, where something put there would stand
/// (libstore::drop_point, as a drop on the view), and where the line meets the ground.
pub fn view_centre(settings: &magic_prism::settings::Snapshot, baker: &magic_prism::scene::SceneBaker, editor: &crate::edit::Editor, ground: i32) -> Value {
    let (forward, _, _) = crate::camera::basis(settings.num("cam.yaw", -135.0), settings.num("cam.pitch", 30.0), settings.num("cam.roll", 0.0));
    let target = settings.vec("cam.target", [0.0; 3]);
    let dist = settings.num("cam.distance", 100.0);
    let eye = [0, 1, 2].map(|i| target[i] - forward[i] * dist);
    let g = &baker.grid;
    let lo = g.origin;
    let hi = [0, 1, 2].map(|i| lo[i] + g.dims[i] as i32 - 1);
    let voxel = crate::edit::march(eye, forward, lo, hi, |c| g.get((c[0] - lo[0]) as usize, (c[1] - lo[1]) as usize, (c[2] - lo[2]) as usize) != 0).map(|h| h.0);
    let object = editor.pick_object(baker, eye, forward);
    let place = crate::libstore::drop_point(g, eye, forward, ground);
    let on_ground = (forward[2] < -1e-6).then(|| {
        let t = (ground as f64 - eye[2]) / forward[2];
        [(eye[0] + forward[0] * t).floor() as i32, (eye[1] + forward[1] * t).floor() as i32, ground]
    });
    let mut v = json!({
        "looks_at": if voxel.is_some() { "voxel" } else if on_ground.is_some() { "ground" } else { "sky" },
        "voxel": voxel,
        "object": object.map(|n| json!({ "id": n, "name": crate::edit::name_of(&baker.file, n) })),
        "place_point": place,
        "ground_point": on_ground,
    });
    if object.is_some() && voxel.is_none() {
        v["note"] = json!("No voxel is exactly in the middle; object is the nearest one a click there would select");
    }
    v
}

impl MirrorApp {
    /// open_file, new_scene, import_file, get_selection, select_objects, get_view and
    /// set_current_layer.
    fn connect_tool(&mut self, name: &str, a: &Value) -> Result<Value, String> {
        match name {
            "open_file" | "new_scene" => {
                let path = if name == "open_file" { Some(vox_path(a)?) } else { None };
                // Read before anything is settled, so a file that can't be read changes nothing.
                let bytes = match &path {
                    Some(p) => std::fs::read(p).map_err(|e| format!("Couldn't read {}: {e}", p.display()))?,
                    None => magic_prism::vox_write::new_scene(),
                };
                if self.scene.is_some() {
                    let scene_name = self.scene.as_ref().map(|s| s.name.clone()).unwrap_or_default();
                    if unsaved_gate(self.unsaved(), &self.unsaved_reasons(), &scene_name, self.untitled, a)? && !self.save(false) {
                        return Err(format!("Couldn't save {scene_name}, so nothing was opened"));
                    }
                }
                let untitled = path.is_none();
                let p = path.unwrap_or_else(|| std::path::PathBuf::from(crate::app::UNTITLED));
                self.open_loaded(p.clone(), bytes, untitled).map_err(|e| format!("Couldn't open {}: {e}", p.display()))?;
                if untitled {
                    self.say("New scene: double-click the model to carve and paint it, then save (Ctrl+S) to give it a name");
                }
                Ok(text(self.scene_summary()))
            }
            "import_file" => {
                let path = vox_path(a)?;
                if self.editor.editing.is_some() {
                    return Err("The user is editing a model's voxels: ask them to leave it (Esc) first".into());
                }
                let bytes = std::fs::read(&path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
                let asset = crate::libstore::parse_asset(&bytes).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
                let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let given = a["name"].as_str().map(str::trim).filter(|n| !n.is_empty());
                let at = match a["position"].as_array() {
                    None => None,
                    Some(p) => {
                        let p: Vec<f64> = p.iter().filter_map(|x| x.as_f64()).collect();
                        if p.len() < 2 {
                            return Err("position: [x, y] or [x, y, z], or leave it out".into());
                        }
                        Some([p[0].round() as i32, p[1].round() as i32, p.get(2).map(|z| z.round() as i32).unwrap_or(self.model_ground() as i32)])
                    }
                };
                let layer = match a["layer"].as_i64() {
                    Some(l) if (0..=15).contains(&l) => Some(l as i32),
                    Some(l) => return Err(format!("layer {l}: layers are 0-15")),
                    None => self.tl.current_layer,
                };
                let s = self.scene.as_mut().unwrap();
                // (The group's name, or a single object's when one is given.)
                let name = given.map(String::from).unwrap_or(if objects::children_at(&asset, &[]).len() > 1 { stem.clone() } else { String::new() });
                let done = import_into(&mut self.editor, &mut s.baker.file, &asset, &name, at, a["as_group"].as_bool(), layer)?;
                s.frames = animation_length(&s.baker.file);
                if done.added > 0 {
                    self.palette_changed();
                }
                self.graph_changed(true);
                let (onto, locked) = crate::layers::onto_words(&self.scene.as_ref().unwrap().baker.file, &self.editor.locked_layers, layer);
                if self.editor.focus.is_empty() && !locked {
                    self.editor.select_only(done.roots.first().copied());
                    self.editor.also = done.roots.iter().skip(1).copied().collect();
                }
                let s = self.scene.as_ref().unwrap();
                let file = &s.baker.file;
                self.log.add("file", format!("Imported {} as {:?}{onto}: {} palette colours added, {} matched to the nearest", path.display(), done.roots, done.added, done.nearest));
                let mut out = json!({
                    "object_ids": done.roots,
                    "objects": done.roots.iter().map(|&n| {
                        let mut v = json!({ "id": n, "name": crate::edit::name_of(file, n) });
                        if let Some(b) = s.bounds.get(&n) { v["bounds"] = json!([b.0, b.1]); }
                        if crate::edit::is_group(file, n) { v["group"] = json!(true); }
                        v
                    }).collect::<Vec<_>>(),
                    "palette": done.colours,
                });
                if let Some(l) = layer {
                    out["layer"] = json!(l);
                }
                if locked {
                    out["note"] = json!(format!("Added{onto} (the layer is locked: the user must unlock it to move them)"));
                }
                if done.animated {
                    out["animation"] = json!("The file's keyframes and flipbook frames came along, moved with the objects.");
                }
                self.say(format!("Imported {stem}{onto}"));
                Ok(text(out))
            }
            "get_selection" => {
                let s = self.scene.as_ref().unwrap();
                Ok(text(selection_value(&s.baker.file, &s.bounds, &self.editor, self.tl.current_layer, self.time)))
            }
            "select_objects" => {
                let ids: Vec<i32> = a["object_ids"].as_array().ok_or("object_ids needed (an empty list selects nothing)")?.iter().filter_map(|x| x.as_i64()).map(|x| x as i32).collect();
                let s = self.scene.as_ref().unwrap();
                select_in(&mut self.editor, &s.baker.file, &ids)?;
                if a["frame_in_view"].as_bool() == Some(true) && !ids.is_empty() {
                    let boxes: Vec<_> = ids.iter().filter_map(|n| s.bounds.get(n)).collect();
                    if let Some(first) = boxes.first() {
                        let (lo, hi) = boxes.iter().fold(**first, |(a, b), (c, d)| ([0, 1, 2].map(|i| a[i].min(c[i])), [0, 1, 2].map(|i| b[i].max(d[i]))));
                        let aspect = self.frame_aspect();
                        crate::camera::frame_box(&mut self.settings, lo.map(|v| v as f64), hi.map(|v| v as f64), aspect);
                        self.slot = None;
                    }
                }
                self.tl.camera_selected = false;
                self.changed();
                let s = self.scene.as_ref().unwrap();
                Ok(text(selection_value(&s.baker.file, &s.bounds, &self.editor, self.tl.current_layer, self.time)))
            }
            "get_view" => {
                let s = self.scene.as_ref().unwrap();
                let mut camera = live_camera(&self.settings);
                camera["off_its_keys"] = json!(self.camera_off_keys());
                camera["slot"] = json!(self.slot);
                Ok(text(json!({
                    "view": if self.view == crate::app::View::Render { "render" } else { "model" },
                    "camera": camera,
                    "centre": view_centre(&self.settings, &s.baker, &self.editor, s.ground),
                    "frame": self.time,
                    "ground_height": s.ground,
                })))
            }
            "set_current_layer" => {
                match a["layer_id"].as_i64() {
                    Some(l) if (0..=15).contains(&l) => self.pick_layer(l as i32),
                    Some(l) => return Err(format!("layer {l}: layers are 0-15")),
                    None => self.tl.set_current_layer(None),
                }
                let file = &self.scene.as_ref().unwrap().baker.file;
                Ok(text(match self.tl.current_layer {
                    Some(l) => format!("The current layer is {l} ({}){}", crate::outliner::layer_name(file, l), if file.hidden_layers.contains(&l) { ", which is hidden" } else { "" }),
                    None => "No current layer".to_string(),
                }))
            }
            _ => Err(format!("Unknown tool {name}")),
        }
    }
}

/// The small .vox writer the tests build their scenes with.
#[cfg(test)]
#[path = "../../tests/support/mod.rs"]
pub(crate) mod support;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes() {
        let b = shape_cells(&json!({ "shape": "box", "from": [0, 0, 0], "to": [2, 1, 0] })).unwrap();
        assert_eq!(b.len(), 6);
        let s = shape_cells(&json!({ "shape": "sphere", "center": [5, 5, 5], "radius": 2 })).unwrap();
        assert!(s.contains(&[5, 5, 7]) && !s.contains(&[5, 5, 8]));
        let hollow = shape_cells(&json!({ "shape": "box", "from": [0, 0, 0], "to": [2, 2, 2], "hollow": true })).unwrap();
        assert_eq!(hollow.len(), 26);
        let c = shape_cells(&json!({ "shape": "cylinder", "center": [0, 0, 0], "radius": 1, "height": 3 })).unwrap();
        assert_eq!(c.iter().map(|p| p[2]).max(), Some(2));
        assert!(defs().as_array().unwrap().iter().all(|d| d["name"].is_string() && d["inputSchema"].is_object()));
    }

    // ---- The scene tools without the window (test/assistant.test.ts) ----

    use super::support;
    use crate::edit::{Editor, Undone};
    use magic_prism::scene::SceneBaker;
    use magic_prism::settings::Snapshot;

    /// The scene, editor and settings the tools work on, standing in for the app.
    struct Bench {
        baker: SceneBaker,
        editor: Editor,
        settings: Snapshot,
        time: i32,
        ground: i32,
        /// The current layer (what add_model puts new models on).
        layer: Option<i32>,
    }

    impl Bench {
        /// A scene with one small model ("seed", object 2, model 0, colour 3).
        fn new() -> Self {
            let bytes = support::write_vox(&support::SceneSpec { objects: vec![support::Obj { name: "seed", size: [2, 2, 2], voxels: vec![[0, 0, 0, 3]], ..Default::default() }], ..Default::default() });
            let baker = SceneBaker::new(magic_prism::vox::parse(&bytes).unwrap(), 0).unwrap();
            let ground = crate::world::opening_ground(&baker, false, &crate::schema::defaults());
            Bench { baker, editor: Editor::new(), settings: crate::schema::defaults(), time: 0, ground, layer: None }
        }

        /// What the app does after an object change (`MirrorApp::graph_changed`).
        fn placed(&mut self) {
            if self.baker.reposition().is_none() {
                self.baker = SceneBaker::new(self.baker.file.clone(), self.time).unwrap();
            }
            self.editor.sync_editing(&self.baker);
        }

        /// Run a scene tool as `MirrorApp::tool` does.
        fn run(&mut self, name: &str, a: Value) -> Result<(Value, Effects), String> {
            let r = (SceneTools { baker: &mut self.baker, editor: &mut self.editor, settings: &mut self.settings, time: self.time, ground: self.ground, layer: self.layer }).run(name, &a).unwrap_or_else(|| panic!("{name} isn't a scene tool"));
            if matches!(&r, Ok((_, fx)) if fx.graph) {
                self.placed();
            }
            r
        }

        fn ok(&mut self, name: &str, a: Value) -> Value {
            let (v, _) = self.run(name, a).unwrap_or_else(|e| panic!("{name}: {e}"));
            let t = v["content"][0]["text"].as_str().unwrap();
            serde_json::from_str(t).unwrap_or_else(|_| json!(t))
        }

        /// What the app does with an undone or redone step (`MirrorApp::undone`).
        fn show(&mut self, r: Undone) {
            match r {
                Undone::Multi(all) => all.into_iter().for_each(|r| self.show(r)),
                Undone::Graph => {
                    // A model changed in place, or a whole reply was undone: rebuild (`regrid`).
                    if std::mem::take(&mut self.editor.model_replaced) {
                        self.baker = SceneBaker::new(self.baker.file.clone(), self.time).unwrap();
                    }
                    self.placed();
                }
                Undone::CameraKeys(t) => {
                    self.settings.set("cam.keys", json!(t));
                    magic_prism::settings::forget_unkeyed_lens(&mut self.settings);
                }
                Undone::Settings(values) => {
                    for (k, v) in values {
                        match v {
                            Some(v) => self.settings.set(&k, v),
                            None => {
                                self.settings.0.remove(&k);
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        fn undo(&mut self) {
            let r = self.editor.undo(&mut self.baker);
            self.show(r);
        }

        fn redo(&mut self) {
            let r = self.editor.redo(&mut self.baker);
            self.show(r);
        }

        fn colours_in_use(&self) -> Vec<u8> {
            let mut c: Vec<u8> = self.baker.file.models.iter().flat_map(|m| m.voxels.iter().map(|v| v[3])).collect();
            c.sort();
            c.dedup();
            c
        }

        fn camera_keys(&self) -> usize {
            camera_keys(&self.settings).len()
        }

        /// The steps the web test's chat makes: a tower, drawn, animated, a setting and colours.
        fn build_tower(&mut self) -> (i64, i64) {
            let made = self.ok("add_model", json!({ "name": "tower", "size": [9, 9, 20], "position": [0, 0, 10] }));
            let (model_id, object_id) = (made["model_id"].as_i64().unwrap(), made["object_id"].as_i64().unwrap());
            let shapes = json!([
                { "shape": "cylinder", "center": [4, 4, 0], "radius": 4, "height": 18, "color": 10, "hollow": true },
                { "shape": "sphere", "center": [4, 4, 18], "radius": 3, "color": 20, "mode": "add" },
                { "shape": "box", "from": [0, 0, 0], "to": [8, 8, 0], "color": 30 },
            ]);
            self.ok("draw_shapes", json!({ "model_id": model_id, "shapes": shapes }));
            self.ok("set_object_animation", json!({ "object_id": object_id, "keyframes": [{ "frame": 0, "position": [0, 0, 10] }, { "frame": 20, "position": [30, 0, 10] }] }));
            self.ok("set_settings", json!({ "values": { "cam.yaw": 12, "nope.key": 1 } }));
            self.ok("set_palette", json!({ "colors": [{ "index": 200, "hex": "#ff8800" }, { "index": 201, "hex": "#000000" }] }));
            (model_id, object_id)
        }
    }

    /// add_model's position is the centre of the model's box; the result says where the box
    /// is, and that it is under the ground when it is (a 10 cube "on the ground" at z 0).
    #[test]
    fn add_model_says_where_the_box_is() {
        assert_eq!(added_box([10, 10, 10], [0, 0, 5], 0), json!({ "world_bounds": [[-5, -5, 0], [4, 4, 9]], "bottom_z": 0, "ground_height": 0 }));
        // Odd sizes: the centre cell is floor(size / 2) above the bottom.
        assert_eq!(added_box([9, 9, 21], [0, 0, 10], 0)["world_bounds"], json!([[-4, -4, 0], [4, 4, 20]]));
        assert_eq!(added_box([1, 1, 1], [3, 4, 5], 5)["world_bounds"], json!([[3, 4, 5], [3, 4, 5]]));
        // Above the ground (on a roof): no remark.
        assert!(added_box([4, 4, 4], [0, 0, 30], 0).get("note").is_none());
        // Centre at the ground: half of it is under, and the note gives the fix.
        let low = added_box([10, 10, 10], [0, 0, 0], 0);
        assert_eq!(low["bottom_z"], -5);
        let note = low["note"].as_str().unwrap();
        assert!(note.contains("5 below the ground (z 0)") && note.contains("z = 5") && note.contains("move_by [0, 0, 5]"), "{note}");
        assert!(added_box([10, 10, 10], [0, 0, 2], 3)["note"].as_str().unwrap().contains("z = 8"));

        // The tool itself: the box it reports is where the model's cells are in the world.
        let mut b = Bench::new();
        let ground = b.baker.grid.origin[2];
        let made = b.ok("add_model", json!({ "name": "cube", "size": [10, 10, 10], "position": [40, 40, ground + 5] }));
        assert_eq!(made["ground_height"], ground);
        assert_eq!(made["bottom_z"], ground);
        assert!(made.get("note").is_none());
        let object = made["object_id"].as_i64().unwrap() as i32;
        let bounds = magic_prism::scene::node_bounds(&b.baker.file, 0)[&object];
        assert_eq!(made["world_bounds"], json!([bounds.0, bounds.1]));
        // What went wrong in the 0.14.0 test: the centre given as the ground's height.
        let low = b.ok("add_model", json!({ "name": "low", "size": [10, 10, 10], "position": [60, 60, ground] }));
        assert_eq!(low["bottom_z"], ground - 5);
        assert_eq!(low["ground_height"], ground);
        assert!(low["note"].as_str().unwrap().contains("5 below the ground"));
        let object = low["object_id"].as_i64().unwrap() as i32;
        let bounds = magic_prism::scene::node_bounds(&b.baker.file, 0)[&object];
        assert_eq!(low["world_bounds"], json!([bounds.0, bounds.1]));
        // The model below the ground grew the scene's grid down, but the ground stays where the
        // scene opened with it (the Model view's), so the next model reports the same.
        assert_eq!(b.baker.grid.origin[2], ground - 5);
        let next = b.ok("add_model", json!({ "name": "next", "size": [4, 4, 4], "position": [80, 80, ground + 2] }));
        assert_eq!((next["ground_height"].as_i64(), next["bottom_z"].as_i64()), (Some(ground as i64), Some(ground as i64)));
        assert!(next.get("note").is_none());
    }

    /// The text Claude gets says what position means and where the ground is.
    #[test]
    fn the_guide_and_add_model_say_position_is_the_centre() {
        assert!(GUIDE.contains("position is the CENTRE of the model's box, not its base"));
        assert!(GUIDE.contains("position z = ground_height + floor(size z / 2)"));
        let defs = defs();
        let add = defs.as_array().unwrap().iter().find(|d| d["name"] == "add_model").unwrap();
        let d = add["description"].as_str().unwrap();
        assert!(d.contains("CENTRE") && d.contains("not its base") && d.contains("ground_height") && d.contains("world_bounds"));
        assert!(add["inputSchema"]["properties"]["position"]["description"].as_str().unwrap().contains("centre"));
    }

    /// test/assistant.test.ts "builds, animates and undoes as single steps": every tool call is
    /// one undo step, and undoing them all leaves the scene as it was.
    #[test]
    fn builds_animates_and_undoes_as_single_steps() {
        let mut b = Bench::new();
        let before_yaw = b.settings.0.get("cam.yaw").cloned();
        let before_colour = b.baker.file.palette[200];
        let nodes = b.baker.file.nodes.len();

        let made = b.ok("add_model", json!({ "name": "tower", "size": [9, 9, 20], "position": [0, 0, 10] }));
        let (model_id, object_id) = (made["model_id"].as_u64().unwrap() as usize, made["object_id"].as_i64().unwrap() as i32);
        assert_eq!(b.editor.undo_len(), 1);
        assert_eq!(model_id, 1);
        assert_eq!(b.baker.file.models[model_id].size, [9, 9, 20]);
        assert_eq!(crate::edit::name_of(&b.baker.file, object_id), "tower");
        assert_eq!(path_of(&b.baker.file, object_id), Ok(vec![object_id]));

        let (drawn, fx) = b.run("draw_shapes", json!({ "model_id": model_id, "shapes": [
            { "shape": "cylinder", "center": [4, 4, 0], "radius": 4, "height": 18, "color": 10, "hollow": true },
            { "shape": "sphere", "center": [4, 4, 18], "radius": 3, "color": 20, "mode": "add" },
            { "shape": "box", "from": [0, 0, 0], "to": [8, 8, 0], "color": 30 },
        ] })).unwrap();
        let said = drawn["content"][0]["text"].as_str().unwrap();
        let changed: usize = said.strip_prefix("Changed ").and_then(|t| t.strip_suffix(" voxels")).and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{said}"));
        assert_eq!(changed, b.baker.file.models[model_id].voxels.len());
        assert!(changed > 81 && !fx.boxes.is_empty() && !fx.graph);
        assert_eq!(b.editor.undo_len(), 2);
        assert_eq!(b.colours_in_use(), vec![3, 10, 20, 30]);
        // The voxels are in the world too (the grid the renderer draws).
        assert_eq!(b.baker.grid.voxel_count as usize, changed + 1);

        b.ok("set_object_animation", json!({ "object_id": object_id, "keyframes": [{ "frame": 0, "position": [0, 0, 10] }, { "frame": 20, "position": [30, 0, 10] }] }));
        assert_eq!(animation_length(&b.baker.file), 20);
        let (_, fx) = b.run("set_settings", json!({ "values": { "cam.yaw": 12, "nope.key": 1 } })).unwrap();
        assert!(fx.changed && fx.image);
        assert_eq!(b.settings.num("cam.yaw", 0.0), 12.0);
        let (_, fx) = b.run("set_palette", json!({ "colors": [{ "index": 200, "hex": "#ff8800" }, { "index": 201, "hex": "#000000" }, { "index": 0, "hex": "#ffffff" }, { "index": 5, "hex": "#fff" }] })).unwrap();
        assert!(fx.palette);
        assert_eq!(b.baker.file.palette[200], [255, 136, 0, 255]);
        assert_eq!(b.baker.file.palette[201], [0, 0, 0, 255]);
        assert_eq!(b.editor.undo_len(), 5, "five tool calls, five undo steps");

        for _ in 0..5 {
            b.undo();
        }
        assert!(!b.editor.can_undo());
        assert_eq!(b.baker.file.models.len(), 1);
        assert_eq!(b.baker.file.nodes.len(), nodes);
        assert_eq!(b.baker.file.palette[200], before_colour);
        assert_eq!(b.settings.0.get("cam.yaw").cloned(), before_yaw);
        assert!(!b.settings.0.contains_key("nope.key"));
        assert_eq!(animation_length(&b.baker.file), 0);
        assert_eq!(b.baker.grid.voxel_count, 1);
        // And redo builds it all again.
        for _ in 0..5 {
            b.redo();
        }
        assert_eq!(b.colours_in_use(), vec![3, 10, 20, 30]);
        assert_eq!(b.baker.grid.voxel_count as usize, changed + 1);
        assert_eq!(b.settings.num("cam.yaw", 0.0), 12.0);
        assert_eq!(b.baker.file.palette[200], [255, 136, 0, 255]);
    }

    /// add_model puts the new model on the current layer when the user has picked one (layer 0
    /// without), and undo takes it away.
    #[test]
    fn add_model_goes_on_the_current_layer() {
        let mut b = Bench::new();
        let layer_of = |b: &Bench, n: i64| crate::layers::layer_of(&b.baker.file, n as i32).unwrap();
        let made = b.ok("add_model", json!({ "name": "plain", "size": [4, 4, 4], "position": [0, 0, 2] }));
        assert_eq!(layer_of(&b, made["object_id"].as_i64().unwrap()), 0);
        assert!(made.get("layer").is_none());
        let picked = crate::objects::add_layer(&mut b.baker.file).unwrap();
        b.layer = Some(picked);
        let steps = b.editor.undo_len();
        let made = b.ok("add_model", json!({ "name": "on it", "size": [4, 4, 4], "position": [20, 0, 2] }));
        let n = made["object_id"].as_i64().unwrap();
        assert_eq!((layer_of(&b, n), made["layer"].as_i64()), (picked, Some(picked as i64)));
        assert!(made.get("note").is_none());
        assert_eq!(b.editor.undo_len(), steps + 1);
        b.undo();
        assert!(!crate::objects::children_at(&b.baker.file, &[]).contains(&(n as i32)));
        // On a locked layer: still put there, not selected, and the result says so.
        b.editor.locked_layers.insert(picked);
        let made = b.ok("add_model", json!({ "name": "locked", "size": [4, 4, 4], "position": [40, 0, 2] }));
        assert_eq!(layer_of(&b, made["object_id"].as_i64().unwrap()), picked);
        assert!(made["note"].as_str().unwrap().contains("the layer is locked"));
        assert_eq!(b.editor.selected, None);
    }

    /// test/assistant.test.ts "animates the camera": missing values carry over, the keys drive
    /// the camera, and the keys with the timeline's end are one undo step.
    #[test]
    fn animates_the_camera() {
        let mut b = Bench::new();
        b.ok("add_model", json!({ "name": "m", "size": [4, 4, 4], "position": [0, 0, 2] }));
        let (said, fx) = b.run("set_camera_keyframes", json!({ "keyframes": [
            { "frame": 0, "target": [0, 0, 2], "yaw": 0, "pitch": 20, "distance": 50, "ease": "linear" },
            { "frame": 120, "yaw": 360 },
        ], "end_frame": 119 })).unwrap();
        assert!(fx.keys && fx.changed);
        assert_eq!(said["content"][0]["text"], "2 camera keys; the timeline is 119 frames long (0 to 118)");
        assert_eq!(b.camera_keys(), 2);
        magic_prism::settings::apply_camera_keys(&mut b.settings, 30.0);
        assert!((b.settings.num("cam.yaw", 0.0) - 90.0).abs() < 1e-6);
        assert_eq!(b.settings.num("cam.pitch", 0.0), 20.0, "carried over from the first key");
        assert_eq!(b.editor.undo_len(), 2);
        b.undo();
        assert_eq!(b.camera_keys(), 0);
        assert_ne!(b.settings.num("anim.end", 0.0), 119.0);
        b.redo();
        assert_eq!(b.camera_keys(), 2);
        assert_eq!(b.settings.num("anim.end", 0.0), 119.0);
        // Adding to the keys instead of replacing them.
        b.ok("set_camera_keyframes", json!({ "keyframes": [{ "frame": 60, "yaw": 100 }], "replace": false }));
        assert_eq!(b.camera_keys(), 3);
        b.undo();
        b.undo();
        b.undo();
        assert_eq!(b.camera_keys(), 0);
        assert_eq!(b.baker.file.models.len(), 1);
    }

    /// Depth of field on camera keys: aperture and focus_distance per key, focus_on converted to
    /// the key camera's depth of that point, carried over only from keys in the same call, shown
    /// by the live camera, and taken out again when undone.
    #[test]
    fn camera_keys_animate_aperture_and_focus() {
        let mut b = Bench::new();
        b.settings.set("cam.aperture", json!(0.5));
        b.ok("set_camera_keyframes", json!({ "keyframes": [
            { "frame": 0, "target": [0, 0, 0], "yaw": 0, "pitch": 0, "distance": 100, "aperture": 2, "focus_on": [70, 5, 3], "ease": "linear" },
            { "frame": 10, "focus_distance": 130 },
            { "frame": 20, "focus": 0 },
        ] }));
        let keys = camera_keys(&b.settings);
        // Yaw 0, pitch 0: the camera is at x 100 looking down -X, so x 70 is 30 away.
        assert_eq!((keys[0]["aperture"].as_f64(), keys[0]["focus"].as_f64()), (Some(2.0), Some(30.0)));
        assert_eq!((keys[1]["aperture"].as_f64(), keys[1]["focus"].as_f64()), (Some(2.0), Some(130.0)), "carried over in the call");
        assert_eq!(keys[2]["focus"].as_f64(), Some(0.0));
        // The tool applied the keys at frame 0; get_view / get_scene's camera shows them.
        let cam = live_camera(&b.settings);
        assert_eq!((cam["aperture"].as_f64(), cam["focus_distance"].as_f64(), cam["lens_from_keys"].as_bool()), (Some(2.0), Some(30.0), Some(true)));
        magic_prism::settings::apply_camera_keys(&mut b.settings, 5.0);
        assert!((magic_prism::settings::frame(&b.settings, 0.0).camera.focus_distance - 80.0).abs() < 1e-9);
        // The scene's own aperture is untouched (it's what keys without one use).
        assert_eq!(b.settings.num("cam.aperture", 0.0), 0.5);
        // A key added later without them doesn't take the camera's: it falls back to the scene's.
        b.ok("set_camera_keyframes", json!({ "keyframes": [{ "frame": 40, "yaw": 90 }], "replace": false }));
        assert!(camera_keys(&b.settings)[3].get("aperture").is_none());
        // Bad values and a point behind the camera are refused.
        assert!(b.run("set_camera_keyframes", json!({ "keyframes": [{ "frame": 0, "aperture": -1 }] })).is_err());
        assert!(b.run("set_camera_keyframes", json!({ "keyframes": [{ "frame": 0, "yaw": 0, "pitch": 0, "distance": 50, "target": [0, 0, 0], "focus_on": [80, 0, 0] }] })).is_err());
        // Undone back to no keys: the camera is back on the scene's own lens.
        while b.camera_keys() > 0 {
            b.undo();
        }
        assert!(!b.settings.0.contains_key(magic_prism::settings::KEYED_APERTURE) && !b.settings.0.contains_key(magic_prism::settings::KEYED_FOCUS));
        assert_eq!(live_camera(&b.settings)["aperture"].as_f64(), Some(0.5));
        // set_settings on a keyed lens says why the view doesn't change.
        b.ok("set_camera_keyframes", json!({ "keyframes": [{ "frame": 0, "aperture": 1 }] }));
        let said = b.ok("set_settings", json!({ "values": { "cam.aperture": 3 } }));
        assert!(said.as_str().unwrap().contains("set_camera_keyframes"), "{said}");
    }

    /// Going back over a run of tool calls in one jump (the History panel's "Undo these
    /// steps"): everything they did goes, one jump forward brings it all back, and the user's
    /// own edit before them stays.
    #[test]
    fn a_run_of_tool_calls_goes_back_in_one_jump() {
        let mut b = Bench::new();
        b.ok("set_voxels", json!({ "model_id": 0, "voxels": [[1, 1, 1, 7]] })); // the user's own edit
        let from = b.editor.undo_len();
        let (model_id, object_id) = b.build_tower();
        b.ok("set_camera_keyframes", json!({ "keyframes": [{ "frame": 0, "yaw": 0 }, { "frame": 40, "yaw": 90 }] }));
        b.ok("duplicate_object", json!({ "object_id": object_id, "offset": [20, 0, 0] }));
        assert_eq!(b.editor.undo_len(), from + 7);
        let built = (b.baker.file.models.len(), b.baker.grid.voxel_count);
        assert_eq!(built.0, 3);

        let r = b.editor.jump(&mut b.baker, from);
        b.show(r);
        assert_eq!(b.editor.undo_len(), from);
        assert_eq!(b.baker.file.models.len(), 1);
        assert_eq!(b.colours_in_use(), vec![3, 7]);
        assert_eq!(b.baker.grid.voxel_count, 2);
        assert_eq!(b.camera_keys(), 0);
        assert_ne!(b.baker.file.palette[200], [255, 136, 0, 255]);

        let r = b.editor.jump(&mut b.baker, from + 7);
        b.show(r);
        assert_eq!((b.baker.file.models.len(), b.baker.grid.voxel_count), built);
        assert_eq!(b.baker.file.models[model_id as usize].size, [9, 9, 20]);
        assert_eq!(b.camera_keys(), 2);
        assert_eq!(b.baker.file.palette[200], [255, 136, 0, 255]);
        // Ctrl+Z still takes them back one at a time.
        b.undo();
        assert_eq!(b.baker.file.models.len(), 2);
    }

    /// The other scene tools: one step each, with errors that change nothing.
    #[test]
    fn object_tools_are_single_steps() {
        let mut b = Bench::new();
        assert!(b.run("set_voxels", json!({ "model_id": 9, "voxels": [[0, 0, 0, 1]] })).is_err());
        assert!(b.run("move_object", json!({ "object_id": 99, "position": [0, 0, 0] })).is_err());
        assert!(b.run("draw_shapes", json!({ "model_id": 0, "shapes": [{ "shape": "blob" }] })).is_err());
        assert_eq!(b.editor.undo_len(), 0);
        assert!((SceneTools { baker: &mut b.baker, editor: &mut b.editor, settings: &mut b.settings, time: 0, ground: b.ground, layer: None }).run("get_scene", &json!({})).is_none());

        b.ok("move_object", json!({ "object_id": 2, "position": [5, 6, 7], "rotation_z": 90 }));
        let Some(Node::Transform { frames, .. }) = b.baker.file.nodes.get(&2) else { panic!() };
        assert_eq!((frames[0].translation, z_of(&frames[0].rotation)), ([5, 6, 7], 90));
        b.ok("set_object", json!({ "object_id": 2, "move_by": [1, 0, 0], "name": "moved", "hidden": true }));
        assert_eq!(crate::edit::name_of(&b.baker.file, 2), "moved");
        assert!(objects::is_hidden(&b.baker.file, 2));
        b.ok("set_object", json!({ "object_id": 2, "hidden_from_camera": true, "no_shadow": true }));
        b.ok("set_object", json!({ "object_id": 2, "no_shadow": false }));
        assert!(objects::has_render_flag(&b.baker.file, 2, magic_prism::scene::NO_CAMERA) && !objects::has_render_flag(&b.baker.file, 2, magic_prism::scene::NO_SHADOW));
        let copy = b.ok("duplicate_object", json!({ "object_id": 2 }))["object_id"].as_i64().unwrap() as i32;
        assert_ne!(copy, 2);
        assert!(objects::has_render_flag(&b.baker.file, copy, magic_prism::scene::NO_CAMERA), "a copy is hidden from the camera too");
        assert_eq!(b.baker.file.models.len(), 2);
        assert_eq!(b.editor.selected, Some(copy));
        b.ok("delete_object", json!({ "object_id": copy }));
        assert!(path_of(&b.baker.file, copy).is_err());
        assert_eq!(b.editor.selected, None);
        assert_eq!(b.editor.undo_len(), 6);
        for _ in 0..6 {
            b.undo();
        }
        assert!(!objects::has_render_flag(&b.baker.file, 2, magic_prism::scene::NO_CAMERA) && b.baker.grid.flags.is_none());
        let Some(Node::Transform { frames, .. }) = b.baker.file.nodes.get(&2) else { panic!() };
        assert_eq!(frames[0].translation, [0, 0, 0]);
        assert_eq!(crate::edit::name_of(&b.baker.file, 2), "seed");
        assert_eq!(b.baker.file.models.len(), 1);
    }

    /// set_settings takes exposure in MagicaVoxel's numbers and any output size, and keeps the
    /// setting in stops; a value it can't use sets nothing.
    #[test]
    fn set_settings_takes_magicavoxels_exposure_and_any_size() {
        let mut b = Bench::new();
        b.ok("set_settings", json!({ "values": { "post.exposure": 2, "out.resolution": "1500 x 1000" } }));
        assert_eq!(b.settings.num("post.exposure", 9.0), 1.0, "MagicaVoxel's 2 is +1 EV");
        assert_eq!(b.settings.string("out.resolution", ""), "1500x1000");
        let said = b.ok("set_settings", json!({ "values": { "out.resolution": "4x4" } }));
        assert!(said.to_string().contains("too small"), "{said}");
        assert_eq!(b.settings.string("out.resolution", ""), "16x16");
        let yaw = b.settings.num("cam.yaw", 0.0);
        assert!(b.run("set_settings", json!({ "values": { "cam.yaw": yaw + 40.0, "post.exposure": 0 } })).is_err());
        assert!(b.run("set_settings", json!({ "values": { "out.resolution": "big" } })).is_err());
        assert_eq!(b.settings.num("cam.yaw", 0.0), yaw);
        assert_eq!(b.editor.undo_len(), 2);
    }

    /// set_settings takes pixel art's palette by name, its colours with it, and a colour grade by its
    /// file's path; what it can't find sets nothing.
    #[test]
    fn set_settings_finds_palettes_and_colour_grades() {
        let mut b = Bench::new();
        b.ok("set_settings", json!({ "values": { "pixel.enabled": true, "pixel.palette": "pico-8" } }));
        assert_eq!(b.settings.string("pixel.palette", ""), "PICO-8");
        assert_eq!(magic_prism::palettes::chosen(&b.settings).len(), 16);
        assert!(b.run("set_settings", json!({ "values": { "pixel.palette": "no such palette" } })).err().unwrap().contains("PICO-8"));
        b.ok("set_settings", json!({ "values": { "pixel.palette": "scene" } }));
        assert_eq!(b.settings.string("pixel.colors", "-"), "");
        let dir = tmp_dir("grade");
        let (good, bad) = (dir.join("warm.cube"), dir.join("bad.cube"));
        std::fs::write(&good, format!("LUT_3D_SIZE 2\r\n{}", "0.5 0.25 0\r\n".repeat(8))).unwrap();
        std::fs::write(&bad, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
        b.ok("set_settings", json!({ "values": { "post.lut": good.to_string_lossy() } }));
        assert_eq!(magic_prism::lut::Lut::name_in(&b.settings.string("post.lut", "")).as_deref(), Some("warm"));
        assert!(b.run("set_settings", json!({ "values": { "post.lut": bad.to_string_lossy() } })).err().unwrap().contains("8 rows"));
        b.ok("set_settings", json!({ "values": { "post.lut": "" } }));
        assert!(magic_prism::settings::post(&b.settings).look.lut.is_none());
        assert_eq!(b.editor.undo_len(), 4);
        let _ = std::fs::remove_dir_all(dir);
    }

    // ---- open_file, new_scene, import_file, the selection and the view ----

    fn tmp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("mm-connect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// open_file's path checks, and the rule for unsaved changes (open_file and new_scene).
    #[test]
    fn open_file_checks_the_path_and_refuses_to_lose_unsaved_changes() {
        let d = tmp_dir("open");
        let vox = d.join("pond.vox");
        std::fs::write(&vox, support::write_vox(&support::one("rock", [2, 2, 2], &[[0, 0, 0, 3]]))).unwrap();
        std::fs::write(d.join("notes.txt"), "hi").unwrap();
        assert_eq!(vox_path(&json!({ "path": vox.to_str().unwrap() })), Ok(vox.clone()));
        assert!(vox_path(&json!({ "path": d.join("POND2.VOX").to_str().unwrap() })).unwrap_err().contains("There's no file at"));
        assert!(vox_path(&json!({ "path": d.join("notes.txt").to_str().unwrap() })).unwrap_err().contains("isn't a .vox file"));
        assert!(vox_path(&json!({ "path": "pond.vox" })).unwrap_err().contains("full path"));
        assert!(vox_path(&json!({})).unwrap_err().contains("path needed"));
        // A clean scene opens; unsaved changes refuse unless the call says what to do with them.
        let reasons = vec!["models".to_string(), "palette".to_string()];
        assert_eq!(unsaved_gate(false, &[], "a.vox", false, &json!({})), Ok(false));
        let refused = unsaved_gate(true, &reasons, "a.vox", false, &json!({})).unwrap_err();
        assert!(refused.contains("a.vox has unsaved changes (models, palette)") && refused.contains("Nothing was changed") && refused.contains("save_first") && refused.contains("discard_unsaved"), "{refused}");
        assert_eq!(unsaved_gate(true, &reasons, "a.vox", false, &json!({ "discard_unsaved": true })), Ok(false));
        assert_eq!(unsaved_gate(true, &reasons, "a.vox", false, &json!({ "save_first": true })), Ok(true));
        assert_eq!(unsaved_gate(true, &reasons, "a.vox", false, &json!({ "discard_unsaved": false })).is_err(), true);
        // A new scene that was never saved has nowhere to save first.
        assert!(unsaved_gate(true, &reasons, "untitled.vox", true, &json!({ "save_first": true })).unwrap_err().contains("never been saved"));
        // The tools' descriptions tell an assistant to ask before discarding.
        let defs = defs();
        let def = |n: &str| defs.as_array().unwrap().iter().find(|d| d["name"] == n).unwrap_or_else(|| panic!("{n}")).clone();
        assert!(def("open_file")["description"].as_str().unwrap().contains("Never pass discard_unsaved without asking the user first"));
        assert!(def("new_scene")["description"].as_str().unwrap().contains("ask the user before discarding"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Every tool is listed once, with a schema, and the new ones are there.
    #[test]
    fn the_tool_list_has_the_tools_for_driving_the_app() {
        let defs = defs();
        let names: Vec<&str> = defs.as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect();
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "a tool is listed twice");
        for n in ["open_file", "new_scene", "import_file", "get_selection", "select_objects", "get_view", "set_current_layer"] {
            assert!(names.contains(&n), "{n}");
        }
        assert_eq!(names.len(), 42);
    }

    /// A file of objects at x positions, each a 2-cube of one colour (`palette` sets colours).
    fn file_of(objs: &[(&'static str, i32, u8)], palette: &[(usize, [u8; 4])]) -> magic_prism::vox::VoxFile {
        let objects = objs.iter().map(|&(name, x, c)| support::Obj { name, size: [2, 2, 2], voxels: vec![[0, 0, 0, c], [1, 1, 1, c]], translation: Some([x, 0, 1]), ..Default::default() }).collect();
        let bytes = support::write_vox(&support::SceneSpec { objects, palette: palette.to_vec(), ..Default::default() });
        crate::libstore::parse_asset(&bytes).unwrap()
    }

    fn save_all(bytes: &[u8], file: &magic_prism::vox::VoxFile) -> Vec<u8> {
        magic_prism::vox_write::save(bytes, file, &magic_prism::vox_write::Changes { graph: true, palette: true, materials: true, layers: true, ..Default::default() })
    }

    /// import_file: one object goes in by itself, several as a group named after the file, at
    /// place_asset's positions, on the current layer, as one undo step that gives back the same
    /// file.
    #[test]
    fn import_puts_a_files_objects_in_as_one_step() {
        let mut b = Bench::new();
        let seed = support::write_vox(&support::SceneSpec { objects: vec![support::Obj { name: "seed", size: [2, 2, 2], voxels: vec![[0, 0, 0, 3]], ..Default::default() }], ..Default::default() });
        let layer = crate::objects::add_layer(&mut b.baker.file).unwrap();
        let before = save_all(&seed, &b.baker.file);
        let steps = b.editor.undo_len();
        // One object, centred on [40, 40] with its base on the ground (z 0 here).
        let one = file_of(&[("lamp", 0, 3)], &[]);
        let done = import_into(&mut b.editor, &mut b.baker.file, &one, "", Some([40, 40, 0]), None, None).unwrap();
        b.placed();
        assert_eq!(done.roots.len(), 1);
        let n = done.roots[0];
        assert_eq!(crate::edit::name_of(&b.baker.file, n), "lamp");
        assert!(!crate::edit::is_group(&b.baker.file, n));
        let bounds = magic_prism::scene::node_bounds(&b.baker.file, 0)[&n];
        // (Its middle is (min + max) / 2 of its voxels, as place_asset has it.)
        assert_eq!((bounds.0, bounds.1), ([39, 39, 0], [40, 40, 1]));
        assert_eq!(b.editor.undo_len(), steps + 1);
        // Several objects: one group named after the file, centred at [x, y] with z its base.
        let many = file_of(&[("a", 0, 3), ("b", 10, 3), ("c", 20, 3)], &[]);
        let done = import_into(&mut b.editor, &mut b.baker.file, &many, "garden", Some([100, 0, 5]), None, Some(layer)).unwrap();
        b.placed();
        assert_eq!(done.roots.len(), 1);
        let g = done.roots[0];
        assert!(crate::edit::is_group(&b.baker.file, g));
        assert_eq!(crate::edit::name_of(&b.baker.file, g), "garden");
        assert_eq!(crate::objects::children_at(&b.baker.file, &[g]).len(), 3);
        assert_eq!(crate::layers::layer_of(&b.baker.file, g), Some(layer), "on the current layer");
        let gb = magic_prism::scene::node_bounds(&b.baker.file, 0)[&g];
        assert_eq!(gb.0[2], 5, "its base at z");
        assert_eq!((gb.0[0] + gb.1[0]) / 2, 100);
        assert_eq!(b.editor.undo_len(), steps + 2);
        // Not grouped, and where they are in their own file.
        let done = import_into(&mut b.editor, &mut b.baker.file, &many, "", None, Some(false), None).unwrap();
        b.placed();
        assert_eq!(done.roots.len(), 3);
        let all = magic_prism::scene::node_bounds(&b.baker.file, 0);
        let firsts: Vec<i32> = done.roots.iter().map(|r| all[r].0[0]).collect();
        let own = magic_prism::scene::node_bounds(&many, 0);
        let theirs: Vec<i32> = crate::objects::children_at(&many, &[]).iter().map(|r| own[r].0[0]).collect();
        assert_eq!(firsts, theirs);
        assert_eq!(b.editor.undo_len(), steps + 3);
        // Undone, the scene saves to the very bytes it did before.
        for _ in 0..3 {
            b.undo();
        }
        assert_eq!(b.editor.undo_len(), steps);
        assert!(save_all(&seed, &b.baker.file) == before, "undo gives back the same file");
    }

    /// import_file's colours: a colour the scene has is reused, a new one takes a slot no voxel
    /// uses, and a full palette falls back to the nearest colour with a warning.
    #[test]
    fn import_maps_the_files_palette_into_the_scenes() {
        let mut b = Bench::new();
        // The scene uses colour 3. The file uses 3 (looking like the scene's 3), 7 (looking
        // like the scene's 20) and 9 (a colour the scene doesn't have).
        b.baker.file.palette[20] = [200, 10, 10, 255];
        let scene3 = b.baker.file.palette[3];
        let scene20 = b.baker.file.palette[20];
        let odd = [1, 2, 3, 255];
        assert!(!b.baker.file.palette.contains(&odd));
        let f = file_of(&[("a", 0, 3), ("b", 4, 7), ("c", 8, 9)], &[(3, scene3), (7, scene20), (9, odd)]);
        let done = import_into(&mut b.editor, &mut b.baker.file, &f, "set", Some([0, 30, 0]), None, None).unwrap();
        b.placed();
        let p = &done.colours;
        assert_eq!(p["colours"], 3);
        assert_eq!(p["kept_same_slot"], 1);
        assert_eq!(p["reused_existing"], json!(["7->20"]));
        let added = p["added_to_free_slots"].as_array().unwrap();
        assert_eq!(added.len(), 1);
        let slot: usize = added[0].as_str().unwrap().split("->").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        assert_eq!(b.baker.file.palette[slot], odd);
        assert!(p.get("warning").is_none());
        assert_eq!((done.added, done.nearest), (1, 0));
        // The voxels use the slots the report gives.
        let used = b.colours_in_use();
        assert!(used.contains(&20) && used.contains(&(slot as u8)) && !used.contains(&9));
        // One undo step takes the colour away again.
        b.undo();
        assert_ne!(b.baker.file.palette[slot], odd);

        // A palette with every slot in use: the nearest colour, and a warning.
        let mut b = Bench::new();
        let cells: Vec<([i32; 3], u8)> = (1..=255u8).map(|c| ([(c % 2) as i32, ((c / 2) % 2) as i32, ((c / 4) % 2) as i32], c)).collect();
        let big = b.ok("add_model", json!({ "name": "all", "size": [16, 16, 1], "position": [0, 0, 0] }))["model_id"].as_u64().unwrap() as usize;
        let cells: Vec<([i32; 3], u8)> = cells.iter().map(|&(_, c)| ([(c % 16) as i32, (c / 16) as i32, 0], c)).collect();
        b.editor.set_cells(&mut b.baker, big, &cells);
        let near = [b.baker.file.palette[50][0].saturating_add(1), b.baker.file.palette[50][1], b.baker.file.palette[50][2], 255];
        let f = file_of(&[("x", 0, 9)], &[(9, near)]);
        let done = import_into(&mut b.editor, &mut b.baker.file, &f, "", Some([0, 30, 0]), None, None).unwrap();
        assert_eq!((done.added, done.nearest), (0, 1));
        assert!(done.colours["warning"].as_str().unwrap().contains("no free slots"));
        assert_eq!(done.colours["nearest_existing"].as_array().unwrap().len(), 1);
    }

    /// select_objects and get_selection: the same ids come back, their group is opened, and a
    /// mixed or locked choice is refused without changing anything.
    #[test]
    fn select_objects_and_get_selection_round_trip() {
        let mut b = Bench::new();
        let many = file_of(&[("a", 0, 3), ("b", 10, 3), ("c", 20, 3)], &[]);
        let g = import_into(&mut b.editor, &mut b.baker.file, &many, "trio", Some([60, 0, 0]), None, None).unwrap().roots[0];
        b.placed();
        let kids = crate::objects::children_at(&b.baker.file, &[g]);
        let bounds = magic_prism::scene::node_bounds(&b.baker.file, 0);
        select_in(&mut b.editor, &b.baker.file, &[kids[1], kids[0]]).unwrap();
        let v = selection_value(&b.baker.file, &bounds, &b.editor, None, 0);
        assert_eq!(v["selected"].as_array().unwrap().iter().map(|o| o["id"].as_i64().unwrap() as i32).collect::<Vec<_>>(), vec![kids[1], kids[0]]);
        assert_eq!(v["selected"][0]["name"], "b");
        assert_eq!(v["selected"][0]["bounds"], json!([bounds[&kids[1]].0, bounds[&kids[1]].1]));
        assert_eq!(v["open_groups"], json!([{ "id": g, "name": "trio" }]));
        assert_eq!((v["editing"].clone(), v["current_layer"].clone(), v["frame"].clone()), (Value::Null, Value::Null, json!(0)));
        // Mixed levels: refused, the selection as it was.
        assert!(select_in(&mut b.editor, &b.baker.file, &[kids[0], 2]).unwrap_err().contains("same group"));
        assert_eq!(b.editor.objects(), vec![kids[1], kids[0]]);
        assert!(select_in(&mut b.editor, &b.baker.file, &[999]).is_err());
        // The top level again, and nothing.
        select_in(&mut b.editor, &b.baker.file, &[g, 2]).unwrap();
        assert!(b.editor.focus.is_empty());
        assert_eq!(b.editor.objects(), vec![g, 2]);
        select_in(&mut b.editor, &b.baker.file, &[]).unwrap();
        assert!(b.editor.objects().is_empty());
        // A locked layer can't be selected.
        b.editor.locked_layers.insert(0);
        assert!(select_in(&mut b.editor, &b.baker.file, &[2]).unwrap_err().contains("locked layer"));
        b.editor.locked_layers.clear();
        // Editing a model: get_selection gives its selected voxels; selecting objects leaves it.
        b.editor.enter(&b.baker, 2);
        b.editor.selection.insert([0, 0, 0]);
        b.editor.selection.insert([1, 1, 0]);
        let v = selection_value(&b.baker.file, &bounds, &b.editor, Some(0), 0);
        assert_eq!(v["editing"]["object"], 2);
        assert_eq!(v["editing"]["selected_voxels"], 2);
        assert_eq!(v["editing"]["selected_bounds_model"], json!([[0, 0, 0], [1, 1, 0]]));
        assert!(v["editing"]["selected_bounds_world"].is_array());
        assert_eq!(v["current_layer"]["id"], 0);
        select_in(&mut b.editor, &b.baker.file, &[g]).unwrap();
        assert!(b.editor.editing.is_none());
        assert_eq!(b.editor.objects(), vec![g]);
    }

    /// get_view's centre: the voxel straight ahead, the object a click there selects, and where
    /// something put there would stand; looking past everything, the ground.
    #[test]
    fn get_view_says_what_the_middle_of_the_view_points_at() {
        let mut b = Bench::new();
        let made = b.ok("add_model", json!({ "name": "block", "size": [10, 10, 10], "position": [0, 0, 5] }));
        let (model, object) = (made["model_id"].as_u64().unwrap() as usize, made["object_id"].as_i64().unwrap());
        b.ok("draw_shapes", json!({ "model_id": model, "shapes": [{ "shape": "box", "from": [0, 0, 0], "to": [9, 9, 9], "color": 5 }] }));
        b.editor.select_only(None);
        // Looking straight down at the block's middle.
        for (k, v) in [("cam.target", json!([0.5, 0.5, 5.0])), ("cam.yaw", json!(0.0)), ("cam.pitch", json!(90.0)), ("cam.distance", json!(50.0))] {
            b.settings.set(k, v);
        }
        let c = view_centre(&b.settings, &b.baker, &b.editor, b.ground);
        assert_eq!(c["looks_at"], "voxel");
        assert_eq!(c["voxel"], json!([0, 0, 9]));
        assert_eq!(c["object"]["id"], object);
        assert_eq!(c["place_point"], json!([0, 0, 10]), "on top of it");
        // Off to the side, on the empty ground.
        b.settings.set("cam.target", json!([80.5, 80.5, 0.0]));
        let c = view_centre(&b.settings, &b.baker, &b.editor, b.ground);
        assert_eq!(c["looks_at"], "ground");
        assert_eq!(c["voxel"], Value::Null);
        assert_eq!(c["ground_point"], json!([80, 80, b.ground]));
        assert_eq!(c["place_point"], json!([80, 80, b.ground]));
        // Level, at the horizon: the sky.
        b.settings.set("cam.pitch", json!(0.0));
        b.settings.set("cam.target", json!([500.0, 500.0, 50.0]));
        assert_eq!(view_centre(&b.settings, &b.baker, &b.editor, b.ground)["looks_at"], "sky");
        // The camera as get_scene and get_view give it.
        let cam = live_camera(&b.settings);
        assert_eq!((cam["pitch"].as_f64(), cam["distance"].as_f64()), (Some(0.0), Some(50.0)));
    }
}
