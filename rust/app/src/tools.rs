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
- Animation: objects move between keyframes with set_object_animation. Every key (object or camera) has an ease for the move to the next key: linear, smooth (slow-fast-slow), in (starts slow), out (ends slow) or hold (jumps at the next key). Camera keys default to smooth, object keys to linear; set_key_ease changes existing keys (the user also sets it by right-clicking keys on the timeline). Saving writes eased object moves as a key every frame (marked _baked, dropped again when Magic Mirror opens the file), so MagicaVoxel plays them the same. For precise camera moves, write the exact values on as many keys as needed and give them ease linear. The camera animates with set_camera_keyframes (orbits, push-ins, crane moves); get_scene shows the keys, the timeline's length and its last frame (one before the length: a length of 30 plays and renders frames 0-29). The sun, sky and render settings are settings (list_settings, set_settings); set_frame shows a frame. Exposure (post.exposure) is in MagicaVoxel's numbers, as its Film exposure: 1 = as rendered, 2 = twice as bright. The output size (out.resolution) is one of the presets or any WIDTHxHEIGHT in pixels (e.g. 1500x1000); Save image, Render animation and the farm always render at that full size. To check a camera move, preview a few frames (set_frame, then render_preview). If get_scene says view_follows_camera_keys is false, the user has unlinked the view from the camera keys (the link on the timeline's Camera row): set_frame then leaves the view where it is, so previews show their free view, not the keyed camera; ask them to link it again before checking a camera move.
- After visible changes, call render_preview and look at the result before saying you're done. Keep previews small and samples low unless asked.
- Every scene change is one undoable step. Keep replies short: say what you changed.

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
        { "name": "set_object", "description": "Change an object or a whole group: move_by [dx,dy,dz] (keeps its keyframes, shifting them all), rotate (quarter turns about Z, positive = counter-clockwise from above, in place), name, hidden, layer (0-15).", "inputSchema": { "type": "object", "properties": { "object_id": int("Object id"), "move_by": vec3("Voxels to move by"), "rotate": { "type": "integer" }, "name": { "type": "string" }, "hidden": { "type": "boolean" }, "layer": { "type": "integer" } }, "required": ["object_id"] } },
        { "name": "list_assets", "description": "The asset library open in the app's Library panel: the user's own folder of reusable .vox pieces, or the starter set when they have chosen it (SimCity-style pieces on a 16-voxel tile grid: terrain and road tiles 16×16, buildings on 16/32 lots, props such as trees, cars, street lights). Optional category or search text. Place pieces from it only when the user asks for them.", "inputSchema": { "type": "object", "properties": { "category": { "type": "string" }, "search": { "type": "string" } } } },
        { "name": "place_asset", "description": "Put a library asset in the scene, centred at position [x, y] with its base on the ground, or at [x, y, z] with its base at height z (e.g. on a rooftop). rotate: quarter turns about Z. Its colours are added to free palette slots if they differ. It goes on the current layer (the layer row the user last clicked) when there is one. Returns the new object_id.", "inputSchema": { "type": "object", "properties": { "asset_id": { "type": "string" }, "position": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 3 }, "rotate": { "type": "integer" } }, "required": ["asset_id", "position"] } },
        { "name": "save_asset", "description": "Save an object or group from the scene into the user's library folder so it can be placed again, in this or other scenes. category defaults to My assets.", "inputSchema": { "type": "object", "properties": { "object_id": int("Object or group id"), "name": { "type": "string" }, "category": { "type": "string" } }, "required": ["object_id", "name"] } },
        { "name": "duplicate_object", "description": "Copy an object or group (with its own copy of the voxels). offset [dx,dy,dz] places the copy; default is just beside the original. Returns the new object_id.", "inputSchema": { "type": "object", "properties": { "object_id": int("Object or group id"), "offset": vec3("Where the copy goes, relative to the original") }, "required": ["object_id"] } },
        { "name": "delete_object", "description": "Remove an object or group from the scene.", "inputSchema": { "type": "object", "properties": { "object_id": int("Object or group id") }, "required": ["object_id"] } },
        { "name": "resize_model", "description": "Change a model's box size (1-256 per axis). offset shifts the existing voxels inside the new box, e.g. size +4 in Z with offset [0,0,4] adds room underneath. Voxels outside the new box are cut. Objects using the model stay where they are.", "inputSchema": { "type": "object", "properties": { "model_id": int("Model id"), "size": vec3("New size"), "offset": vec3("Shift of existing voxels (default 0,0,0)") }, "required": ["model_id", "size"] } },
        { "name": "set_layer", "description": "Rename a layer (0-15) or show/hide it with everything on it.", "inputSchema": { "type": "object", "properties": { "layer_id": { "type": "integer" }, "name": { "type": "string" }, "hidden": { "type": "boolean" } }, "required": ["layer_id"] } },
        { "name": "set_object_animation", "description": "Give an object position keyframes, replacing its keys. rotation_z per key: 0/90/180/270. ease per key: how it moves to the next key (linear default; saved for MagicaVoxel as a key every frame).", "inputSchema": { "type": "object", "properties": { "object_id": int("Object id"), "keyframes": { "type": "array", "items": { "type": "object", "properties": { "frame": { "type": "integer" }, "position": vec3("Position"), "rotation_z": { "type": "number" }, "ease": { "type": "string", "enum": ["linear", "smooth", "in", "out", "hold"] } }, "required": ["frame", "position"] } } }, "required": ["object_id", "keyframes"] } },
        { "name": "set_palette", "description": "Set palette colours: [{index (1-255), hex \"#rrggbb\"}].", "inputSchema": { "type": "object", "properties": { "colors": { "type": "array", "items": { "type": "object", "properties": { "index": { "type": "integer" }, "hex": { "type": "string" } }, "required": ["index", "hex"] } } }, "required": ["colors"] } },
        { "name": "set_material", "description": "Set a palette index's material. type: diffuse, metal, glass, emit, blend, media. properties (0-1 unless noted): metal: metal, rough, sp (specular); glass: trans, rough, ri (refractive index 1-3), d (absorption); emit: emit, flux (0-4); blend: trans, rough, metal, ri, d; media: d (density), g.", "inputSchema": { "type": "object", "properties": { "index": int("Palette index 1-255"), "type": { "type": "string", "enum": ["diffuse", "metal", "glass", "emit", "blend", "media"] }, "properties": { "type": "object", "additionalProperties": { "type": "number" } } }, "required": ["index", "type"] } },
        { "name": "list_settings", "description": "Every render setting (camera, sun, sky, fog, ground, sampling, output, image, animation) with its key, current value and range. Optional group filter, e.g. \"cam\".", "inputSchema": { "type": "object", "properties": { "group": { "type": "string" } } } },
        { "name": "set_settings", "description": "Change settings by key, e.g. {\"cam.yaw\": 30, \"sun.pitch\": 15, \"sky.mode\": \"atmosphere\"}. Colours are [r, g, b] in 0-1. post.exposure is MagicaVoxel's exposure (1 = as rendered, 2 = twice as bright). out.resolution is a preset or any \"WIDTHxHEIGHT\", e.g. \"1500x1000\".", "inputSchema": { "type": "object", "properties": { "values": { "type": "object" } }, "required": ["values"] } },
        { "name": "set_lights", "description": "Replace the scene's lights (Magic Mirror's Lights layer; saved next to the .vox, not inside it). They have no body and only show in the Render view. Each light: name, kind (point, sphere, spot, directional, area), on, position [x,y,z] (world voxels), yaw / pitch / roll in degrees (pitch 90 = shining straight down; roll only matters for area lights), color [r,g,b] 0-1, intensity (point/sphere/spot: brightness on a surface 30 voxels away; area: the same for a 10 x 10 light; directional: like the sun's), radius (sphere radius, or a directional light's size in degrees), cone (spot's full angle) and softness (0-1, how much of the cone fades), size [w,h] (area). Leave out what you don't need. aim_at [x,y,z] on a light points it there. keys animates properties: {property: [{frame, value: [numbers], ease?}]} where property is on [0 or 1], position [x,y,z], rotation [yaw,pitch,roll], intensity [v], color [r,g,b], radius [v], cone [deg], softness [v] or size [w,h]; ease is linear (default), smooth, in, out or hold. A keyed property ignores its plain field. layer_on switches the whole layer. Returns the lights as stored.", "inputSchema": { "type": "object", "properties": { "lights": { "type": "array", "items": { "type": "object" } }, "layer_on": { "type": "boolean" } } } },
        { "name": "set_camera_keyframes", "description": "Animate the camera. Each key: frame plus any of target [x,y,z] (orbit centre), yaw, pitch, distance, fov, ortho_size, ease (how it moves from this key to the next: \"smooth\" default, \"linear\", \"in\", \"out\" or \"hold\"). Missing values carry over from the previous key (or the current camera). Yaw is in degrees and not wrapped: yaw 0 at frame 0 to 360 at frame 119 with ease linear is one full orbit. Replaces all camera keys unless replace is false; an empty list removes them. end_frame sets the timeline's length in frames: frames 0 to end_frame - 1 play and render, so for a loop whose last key (at end_frame) repeats frame 0, give end_frame that key's frame.",
          "inputSchema": { "type": "object", "properties": { "keyframes": { "type": "array", "items": { "type": "object", "properties": { "frame": { "type": "integer" }, "target": vec3("Point the camera orbits and looks at"), "yaw": { "type": "number" }, "pitch": { "type": "number" }, "roll": { "type": "number", "description": "Tilt in degrees, positive counter-clockwise (as MagicaVoxel)" }, "distance": { "type": "number" }, "fov": { "type": "number" }, "ortho_size": { "type": "number" }, "ease": { "type": "string", "enum": ["linear", "smooth", "in", "out", "hold"] } }, "required": ["frame"] } }, "replace": { "type": "boolean" }, "end_frame": { "type": "integer" } }, "required": ["keyframes"] } },
        { "name": "group_objects", "description": "Put objects that sit in the same group (or the top level) into a new group, without moving them. Returns the new group's id.", "inputSchema": { "type": "object", "properties": { "object_ids": { "type": "array", "items": { "type": "integer" } }, "name": { "type": "string" } }, "required": ["object_ids"] } },
        { "name": "ungroup", "description": "Take the objects out of a group (into the group's parent) and drop the group, keeping them where they are. A group's own keys are merged into its objects' keys.", "inputSchema": { "type": "object", "properties": { "group_id": int("Group id") }, "required": ["group_id"] } },
        { "name": "set_key_ease", "description": "Change how existing keys move to the next key: linear, smooth (slow-fast-slow), in (starts slow), out (ends slow) or hold (stays until the next key). target is \"camera\" or an object id; frames lists the keys to change (all keys when left out).", "inputSchema": { "type": "object", "properties": { "target": { "description": "\"camera\" or an object id" }, "frames": { "type": "array", "items": { "type": "integer" } }, "ease": { "type": "string", "enum": ["linear", "smooth", "in", "out", "hold"] } }, "required": ["target", "ease"] } },
        { "name": "set_frame", "description": "Show an animation frame: 0 to the timeline's last frame (the timeline's length - 1, as get_scene's animation.last_frame); a frame beyond it shows the last frame.", "inputSchema": { "type": "object", "properties": { "frame": { "type": "integer" } }, "required": ["frame"] } },
        { "name": "render_preview", "description": "Render the current view and return it as an image so you can check your work. samples default 32, max_size default 640 px.", "inputSchema": { "type": "object", "properties": { "samples": { "type": "integer", "maximum": 1024 }, "max_size": { "type": "integer", "maximum": 1600 } } } },
        { "name": "undo", "description": "Undo the last steps (default 1).", "inputSchema": { "type": "object", "properties": { "steps": { "type": "integer" } } } },
        { "name": "save_vox", "description": "Save the scene to its .vox file (like Ctrl+S in the app).", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "farm_status", "description": "Progress of Magic Prism render farm jobs (frames done, frames rendering, average time per frame, video ready) and which worker PCs are online.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "render_on_farm", "description": "Send frames to the Magic Prism render farm (the coordinator set in the app's Render farm section). Defaults: the whole animation (frames 0 to the timeline's last frame, one before its length: frames count from 0, so a length of 30 is frames 0-29; last_frame goes no further), 256 samples. Always at the full output size (out.resolution). The farm renders the file as last saved.", "inputSchema": { "type": "object", "properties": { "first_frame": { "type": "integer" }, "last_frame": { "type": "integer" }, "samples": { "type": "integer" } } } }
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
        if self.scene.is_none() && !matches!(name, "farm_status" | "list_settings" | "list_assets") {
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
                let offset = i3(&a["offset"]).unwrap_or([0; 3]);
                let s = self.scene.as_mut().unwrap();
                let before = s.baker.file.models.get(id).ok_or(format!("No model {id}"))?.clone();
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
                            schema::Kind::Size(o) => json!({ "presets": o.iter().map(|x| x.0).collect::<Vec<_>>(), "custom": format!("any \"WIDTHxHEIGHT\", {} to {} pixels a side", crate::units::MIN_SIDE, crate::units::max_side()) }),
                        };
                        // In the user's terms (exposure as MagicaVoxel's multiplier).
                        let value = crate::units::shown(f.key, &self.settings.0.get(f.key).cloned().unwrap_or((f.default)()));
                        out.push(json!({ "key": f.key, "label": f.label, "group": g.title, "value": value, "range": range, "help": f.help }));
                    }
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
                "distance": st.num("cam.distance", 0.0), "fov": st.num("cam.fov", 45.0), "ortho_size": st.num("cam.orthoSize", 100.0), "aperture": st.num("cam.aperture", 0.0),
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
            "camera": { "projection": st.string("cam.projection", "pers"), "target": st.vec("cam.target", [0.0; 3]), "yaw": st.num("cam.yaw", -135.0), "pitch": st.num("cam.pitch", 30.0), "distance": st.num("cam.distance", 100.0), "fov": st.num("cam.fov", 45.0), "ortho_size": st.num("cam.orthoSize", 100.0) },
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
        let f = magic_prism::settings::frame(&self.settings, self.ground());
        self.sync_lights();
        let (pw, ph, px) = preview_pixels(&mut self.renderer, &f, &magic_prism::settings::post(&self.settings), samples, full, max, (w, h));
        let png = magic_prism::renderer::encode_png(pw, ph, &px)?;
        self.changed();
        // The assistant column shows it under the tool call.
        self.assistant.shot = Some((pw, ph, px));
        use base64::Engine;
        Ok(json!({ "content": [
            { "type": "image", "data": base64::engine::general_purpose::STANDARD.encode(png), "mimeType": "image/png" },
            { "type": "text", "text": format!("{pw}×{ph}, {samples} samples, frame {}", self.time) }
        ] }))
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
    let px = renderer.read_pixels(post);
    // Back to the Render view's size (it starts over).
    renderer.resize(view.0, view.1);
    (pw, ph, px)
}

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
                    for (from, to) in [("target", "target"), ("yaw", "yaw"), ("pitch", "pitch"), ("roll", "roll"), ("distance", "distance"), ("fov", "fov"), ("ortho_size", "orthoSize"), ("ease", "ease")] {
                        if !k[from].is_null() {
                            key[to] = k[from].clone();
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

/// The small .vox writer the tests build their scenes with.
#[cfg(test)]
#[path = "../../tests/support/mod.rs"]
mod support;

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
    use crate::edit::{Editor, ReplyState, Undone};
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
                Undone::CameraKeys(t) => self.settings.set("cam.keys", json!(t)),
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

    /// "Undo this reply" over real tool calls: a whole reply goes in one undo and comes back in
    /// one redo, and the user's own edit before it stays.
    #[test]
    fn a_whole_reply_of_tool_calls_undoes_as_one() {
        let mut b = Bench::new();
        b.ok("set_voxels", json!({ "model_id": 0, "voxels": [[1, 1, 1, 7]] })); // the user's own edit
        let from = b.editor.undo_len();
        let (model_id, object_id) = b.build_tower();
        b.ok("set_camera_keyframes", json!({ "keyframes": [{ "frame": 0, "yaw": 0 }, { "frame": 40, "yaw": 90 }] }));
        b.ok("duplicate_object", json!({ "object_id": object_id, "offset": [20, 0, 0] }));
        assert_eq!(b.editor.undo_len(), from + 7);
        assert!(b.editor.tag_reply(from, 1));
        assert_eq!(b.editor.undo_len(), from + 7, "still seven steps for Ctrl+Z");
        assert_eq!(b.editor.reply_marks().state(1), ReplyState::Ready);
        let built = (b.baker.file.models.len(), b.baker.grid.voxel_count);
        assert_eq!(built.0, 3);

        assert!(b.editor.group_reply(1));
        b.undo();
        assert_eq!(b.editor.undo_len(), from);
        assert_eq!(b.baker.file.models.len(), 1);
        assert_eq!(b.colours_in_use(), vec![3, 7]);
        assert_eq!(b.baker.grid.voxel_count, 2);
        assert_eq!(b.camera_keys(), 0);
        assert!(!b.settings.0.contains_key("nope.key"));
        assert_ne!(b.baker.file.palette[200], [255, 136, 0, 255]);
        assert_eq!(b.editor.reply_marks().state(1), ReplyState::Undone);

        b.redo();
        assert_eq!((b.baker.file.models.len(), b.baker.grid.voxel_count), built);
        assert_eq!(b.baker.file.models[model_id as usize].size, [9, 9, 20]);
        assert_eq!(b.camera_keys(), 2);
        assert_eq!(b.baker.file.palette[200], [255, 136, 0, 255]);
        assert_eq!(b.editor.reply_marks().state(1), ReplyState::Ready);
        // An edit of the user's own on top: the reply is no longer offered.
        b.ok("set_voxels", json!({ "model_id": 0, "voxels": [[1, 1, 0, 8]] }));
        assert_eq!(b.editor.reply_marks().state(1), ReplyState::Buried);
        assert!(!b.editor.group_reply(1));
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
        let copy = b.ok("duplicate_object", json!({ "object_id": 2 }))["object_id"].as_i64().unwrap() as i32;
        assert_ne!(copy, 2);
        assert_eq!(b.baker.file.models.len(), 2);
        assert_eq!(b.editor.selected, Some(copy));
        b.ok("delete_object", json!({ "object_id": copy }));
        assert!(path_of(&b.baker.file, copy).is_err());
        assert_eq!(b.editor.selected, None);
        assert_eq!(b.editor.undo_len(), 4);
        for _ in 0..4 {
            b.undo();
        }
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
}
