# Changelog

## 0.26.2

How to get ffmpeg, where you need it.

- **A note when ffmpeg is missing.** Magic Mirror makes its MP4s with ffmpeg, which stays your own install (it is not part of Magic Mirror). When it isn't on the PC, the Output section and the farm panel now say so before you render, with the command that installs it on Windows, `winget install ffmpeg`, and a Copy button. The note goes away once ffmpeg is there.
- The message after a render without ffmpeg, and the farm's log line, give the same command instead of only "ffmpeg isn't installed". Restart Magic Mirror after installing, so it sees the new program.
- Nothing else changed: with ffmpeg installed, videos are made exactly as before. The renderer didn't change: farm PCs can stay on 0.26.0.

## 0.26.1

Dragging in the Model view keeps up with the mouse.

- **Brush strokes have no gaps.** The Voxel brush (Attach, Erase, Paint), the Pattern brush and the Select brush draw along the whole way the mouse went, not only where it was at each screen refresh, so a quick drag is one continuous line. A stroke also starts exactly where you pressed and runs to where you let go.
- **Erase takes one layer per stroke.** A drag stays on the surface it started on, as Attach already did, instead of boring deeper wherever the mouse lingers. Let go and drag again for the next layer.
- **Less delay.** While you edit, a frame is shown as soon as it is drawn instead of waiting behind another one. This goes for every drag in the Model view: Box, Face, Geometry, Transform, moving objects, orbiting.
- **Big models.** A step of a stroke writes only the voxels it changed instead of placing the whole model again. Box, Face, Geometry and Transform are drawn again only when the mouse has moved far enough to change them. Where another object's box overlaps the stroke, or an object has render flags, it still goes the slower way.
- Fixed: dragging the Select brush kept only the voxels under it at that moment; it now keeps adding.
- The renderer didn't change: farm PCs can stay on 0.26.0.

## 0.26.0 (Magic Prism 0.6.0)

Stylised looks and film finishing. All off by default; existing scenes render exactly as before.

- **Style** (a new section in the render settings):
  - **Grid lines** painted on voxel faces, round every voxel or every Nth (cube shape only).
  - **Outlines:** ink lines between objects, at depth jumps and, optionally, at creases, with width and colour.
  - **Toon shading:** lighting stepped into 2 to 8 bands. With Outlines it gives the cel look.
  - **Pixel art:** the picture in blocks, snapped to a palette with ordered dithering: the scene's own colours, PICO-8, Resurrect 64, Sweetie 16, mulfok32 or an imported palette.
- **Image** gains **Temperature** and **Tint** (white balance), **Distortion** and **Colour fringes** (lens), **Film grain**, and **Colour grade (LUT)**: load a 3D `.cube` file, which is kept inside the scene so the farm needs no extra file.
- Outlines, the lens effects, grain and the LUT update without restarting the render.
- Command line: `prism render --lut grade.cube`, `--set pixel.palette=pico-8`, and `--set` for the rest.
- Sizes given in pixels are of the full-size output; the preview scales them with Preview %.
- Known limits: outlines and toon go by the first thing the camera hits, so nothing behind glass gets lines; "between objects" means top-level objects; a LUT adds up to about 216 KB to the `.vox`.
- **The renderer changed, so every farm PC needs this build.**

## 0.25.0 (Magic Prism 0.5.0)

For compositing. All off by default; existing scenes render exactly as before.

- **Transparent background** (Output > Transparent): saved pictures are PNGs with alpha, see-through where the camera sees only sky or background, with clean edges (no fringe of the old background) and bloom that fades out past an edge. The Render view shows a checkerboard. **Shadow catcher**, below it, hides the ground but keeps the shadows on it. Videos can't be transparent: the MP4 sits over the background colour, or black.
- **Render passes** (Output > Passes): Depth, Normals, Albedo, Materials and Objects, saved beside each picture as `name.depth.png` and so on, with a `name.passes.json` legend that says which colour is which material and object and what range the depth covers (white is near; one range for a whole animation, so it doesn't flicker). Also `prism render --passes depth,normal,albedo,material,object`, and they come back from the farm.
- **Per-object render flags** (Selection > Render): **Hidden from camera** (its shadow, reflections and light stay) and **No shadow**. On a group they apply to everything inside. Saved with the scene.
- Claude's `set_object` tool can set both flags.
- Known limits: glass and clouds count as fully covered, so sky still shows inside them; the shadow catcher can only darken (a lamp's glow on the ground is lost); passes are always opaque.
- **The renderer changed, so every farm PC needs this build.**

## 0.24.0 (Magic Prism 0.4.0)

All four are off by default; existing scenes render exactly as before.

- **Motion blur** (new section under Camera): keyed camera moves and moving objects smear in saved images, animations and farm renders. **Shutter** is how much of a frame the shutter is open for; **Steps** is how many moments moving objects are drawn at. The Render view shows the camera's part when it is at rest on a frame. Objects move in whole voxels, so a fast object shows as Steps overlapping copies; rotations and flipbooks don't blur.
- **Bokeh shape** (Camera): out-of-focus lights can be a polygon of 3 to 12 sides, with **Bokeh turn** to rotate it. Needs Aperture above 0.
- **Panorama** (Projection): a 360° × 180° picture from where the camera stands, with a level horizon. Use a size twice as wide as tall (Custom, e.g. 2160 × 1080). Pitch, roll, field of view and aperture don't affect it. The Model view stays in perspective.
- **Clamp** (Sampling): limits how bright one sample's bounced light may be, which takes out bright specks in scenes with glass and lamps. 0 is off; try 4. Most useful with Energy at 0 or raised.
- Command line: `--set mb.enabled=true`, `mb.shutter`, `mb.steps`, `cam.blades`, `cam.bladeRotation`, `cam.projection=pano`, `rt.clamp`.
- **The renderer changed, so every farm PC needs this build.**

## 0.23.0 (Magic Prism 0.3.0)

- **Voxel shapes:** the Render view can draw each voxel as **Round**, **Sphere**, **Cylinder**, **Lego**, **Marching cubes** or **Clay** instead of a cube (Render settings > Shape). Unlike MagicaVoxel's smooth modes, they work with every material: diffuse, metal, glass, emit, blend, clouds and subsurface. Round has an amount slider, from cube to sphere.
- Cube stays the default and renders exactly as before. The Model view always shows cubes.
- The shape is saved with the scene, works on the render farm and in `prism render --set shape.mode=clay`.
- Known limits: two different see-through materials touching meet at flat voxel faces in Marching cubes and Clay; Marching cubes and Clay are the slowest (roughly 2.5× and 5 to 9× a cube render on the software renderer; a real card will differ); Pixelated has no effect on shaped voxels.
- **The renderer changed, so every farm PC needs this build.**

## 0.22.4 (Magic Prism 0.2.16)

- **Fix (Render view and farm, orthographic): the near part of the scene is no longer cut off.** The path tracer had the same fault as the Model view in 0.22.3: in an orthographic view with a short orbit distance, everything nearer than that distance (voxels and ground) was left out below a straight line across the picture. Rays now start before the scene whatever the distance, so stills, animations and farm frames come out whole.
- Not changed: an orthographic view **with fog on** still measures from the orbit distance, because that distance is what the fog is measured over.
- **The renderer changed, so every farm PC needs this build** (the farm refuses workers on an older one).

## 0.22.3

- **Fix (Model view, orthographic): the near part of the scene no longer disappears below a straight line.** In an orthographic view the camera's orbit distance decided where rays started, so with a short distance everything nearer than that (voxels, ground and grid) was left out and the background colour filled the bottom of the view. Rays now start before the scene whatever the distance. Clicking, selecting and drawing on that near part work again too.
- In an orthographic Model view the ground grid is now evenly lit, instead of fading by a distance that depended on the hidden orbit distance.
- Known, not fixed here: the Render view (the path tracer) has the same cut in orthographic views with a short orbit distance. Fixing it changes the farm's renderer.

## 0.22.2

- **Resizing a model adds the room from the centre.** Growing a model now puts the new space evenly on both sides of each axis (shrinking cuts evenly), instead of appending it at the far end. The voxels stay where they are in the world. This is the default for the Size fields in the top bar, the Selection panel's resize (its anchor now starts on Centre; Corner and Bottom are still there, and the top bar follows the same choice) and Claude's `resize_model` tool.
- Resizing from the top bar now keeps every object that shares the model in place, not only the one being edited.

## 0.22.1

- **Switching palettes now leaves only the new palette in the grid.** The new colours fill the first slots in their own order; every voxel moves to the slot with its nearest colour; everything else is cleared to dark grey. A colour in use with a material (glass, metal, emit…) keeps it, in a slot of its own right after the palette. Still one undo step. (In 0.22.0 the used slots were recoloured where they sat, so the new palette was hard to pick out.)
- **The brush follows its colour** to the new slot, or goes to slot 1 if no voxel used it.
- After a switch, placed assets, imports and pasted objects put their new colours in the cleared slots first, and saving leaves out MagicaVoxel's palette display order and row names, which described the old palette.
- **Fix:** palette changes were lost when saving a `.vox` that had no palette stored in it (old files).

## 0.22.0

- **Palette switcher:** a **Palettes** button at the top of the palette column switches the scene to PICO-8 (Lexaloffle Games), Resurrect 64 (Kerrie Lake), Sweetie 16 (GrafxKid) or mulfok32 (mulfok). Every colour in use changes to the nearest colour in the new palette and keeps its material; the first free slots get the palette's colours to paint with. Voxels don't change, and it is one undo step ("Palette: PICO-8").
- **Import palette file…** in the same list reads `.hex`, `.gpl`, `.txt` (paint.net), `.pal` (JASC) and `.png`, as downloaded from Lospec, up to 255 colours. An imported palette is applied at once and stays in the list (kept in `%APPDATA%\Magic Mirror\palettes`); the × on its row removes it.
- **Fix:** changing many palette colours at once (pasting, sorting, switching) is now a single history step, so it no longer pushes older steps off a full history.

## 0.21.2

- **New icon:** an ornate voxel wall mirror, blue glass in a gold rim with gold webbing round it, in place of the blue cube. It is a real voxel model (`rust/app/assets/icon.vox`) rendered by Magic Prism, and is used for the app window, the taskbar, the installer and the Claude connector.

## 0.21.1

- **Release builds work again.** The release check ran a render test on GitHub's Windows machines, which have no graphics card; that test is now skipped there. No change to the app itself.

## 0.21.0

- New: a making-of intro. Output > "Start with a making-of intro" plays the numbered saves beside
  the open file (name v1.vox, name v2.vox, ...) in order, in the Model view's flat look and all
  from the animation's first camera, then dissolves into the path-traced first frame, so the
  animation follows without a seam. 3 seconds by default (1 to 15). "Render the intro only"
  writes just the intro.
- Intro frames are written as `<name>_intro_0000.png` and up; the animation's frames keep their
  names. With ffmpeg present, `<name>.mp4` holds the intro and then the animation.
- The intro is made on this PC only: a farm render does not include it.

## 0.20.0

- New: camera keys can animate Aperture and Focus distance, for a focus pull or a changing depth
  of field. Key camera (K) records both; they blend between keys with the key's easing. The
  Render view, Save image, Render animation and the farm follow them (prism 0.2.15; farm PCs need
  this build).
- Keys made before this, or that do not set them, use the scene's Aperture and Focus distance as
  before, and old files save unchanged. A focus of 0 ("on the target") is turned into that key's
  distance before blending.
- Once keys hold the lens, the Camera panel's Aperture and Focus distance show and edit the keyed
  values: a change there is dropped on the next frame change unless you press K, like yaw.
- Clicking a voxel in the Render view to focus on it now sets the keyed focus when keys hold it.
- For Claude: `set_camera_keyframes` takes `aperture`, `focus_distance` and `focus_on` (a point to
  focus on) per key.

## 0.19.2

- Changed: selection changes are rows in History ("Select tower", "Select 3 objects",
  "Deselect", "Select 12 voxels", "Open group X", "Leave X"), drawn quieter than edits. More than
  three in a row fold into one row that opens. Ctrl+Z and Ctrl+Y now always move the highlight
  exactly one row, the same as Step back and Step forward.
- Changed: a selection Claude makes or leaves behind is Claude's row, inside its group.
- Changed: a Claude group's header reads "Claude · N steps"; the Claude app's name is in the
  hover text, and in the header only when two different Claude apps worked on the scene.
- Changed: Claude activity is one line at the top of the History panel, under the connection
  line, and tints for a moment when a call arrives.

## 0.19.1

- New: Claude desktop can use the app. Claude desktop cannot reach the app's local address
  itself, so there are two ways in:
  - a one-click install, `magic-mirror.mcpb` (built by `python3 connector/pack.py` from the new
    `connector/` folder): a small script with no dependencies that Claude desktop runs and that
    passes tool calls to the app;
  - or an entry in Claude desktop's config that runs `magic-mirror.exe --claude-bridge`. History >
    Connect Claude shows the entry with this PC's path filled in, with copy buttons.
- Either way Claude desktop gets the tool list even when Magic Mirror is closed, and a tool call
  made then answers "Magic Mirror isn't open" instead of failing.
- Changed: a tool call may run for up to 10 minutes (it was 3).

## 0.19.0

- Removed: the in-app assistant chat. Claude now works from outside the app (Claude desktop or
  Claude Code on this PC) through the app's tools, at the fixed address
  `http://127.0.0.1:8791/mcp`. A "Claude apps" switch in the History panel turns this on and off,
  and "Connect Claude" there shows the address and the Claude Code command to copy. A second
  copy of the app runs without the tools and says so.
- New: a History panel where the assistant was. One row per undoable step, named for what was
  done and marked as yours or Claude's; Claude's steps are grouped and can be folded or undone
  together. Click a row to go to that state; doing something new after going back drops the
  later steps. A "Claude activity" strip shows when Claude only looked at the scene.
- New tools for Claude: `open_file`, `new_scene`, `import_file` (bring another .vox into the open
  scene, merging its colours), `get_selection`, `select_objects`, `get_view` and
  `set_current_layer`. Opening or starting a scene with unsaved changes is refused unless Claude
  is told to save first or to discard them.
- New: the open file reloads when another program changes it on disk, keeping the camera, frame,
  current layer and selection. With unsaved changes a bar asks first. The switch is at the foot
  of the Recent files menu.
- Changed: undo keeps the last 500 steps (it had no limit).

## 0.18.3

- Fixed: a scene with an HDR sky opens with its HDR image again. Which image was picked was never
  saved, so after reopening the sky had no image. It is now saved in the scene's
  `<name>.vox.mm.json` and loaded on open. It's looked for relative to the scene first (so a scene
  and its skies folder can move together, to another PC or drive), then at its full path, then by
  name beside the scene. If it can't be found the status bar says which file is missing.
- Picking a different HDR image counts as an unsaved change.

## 0.18.2

- Changed: a farm job's output folder holds just its frames, the stats file and job.json. The
  controller no longer saves a copy of the scene (`scene.vox`) and sky (`sky.hdr`) there; workers
  still get them from the controller as before. Only the controller needs this build, and the farm
  build check is unchanged (prism 0.2.14).

## 0.18.1

- Fixed: dragging a floating selection with the Transform tool lost the voxels it passed over.
  The selection follows the drag, so after the first step of a drag the voxels under it were no
  longer known and came back empty when it moved on. They are now taken once when the drag
  starts. The arrow keys and Flip were not affected.

## 0.18.0

- Changed: Marquee Rect while editing goes all the way through the model, as in MagicaVoxel. It
  takes every voxel with any part inside the rectangle, however many are in front of it, so a
  rectangle across a model takes the whole slice under it. The rectangle on empty space in the
  world still picks only objects you can see.
- New: Ctrl+V while editing a model pastes the copied voxels into that model, back where they
  were copied from (moved in to fit if they would stick out). They are selected and the Transform
  tool switches to Move. The clipboard keys act on the edited model's voxels wherever the mouse
  is (over the Outliner too), except the palette, the camera bar, and the timeline when keys are
  selected or were copied last. The pattern brush is still in the Brush options.
- New: a pasted selection floats. So does a selection moved with the Transform tool or the arrow
  keys, or flipped. Voxels it covers are kept underneath and come back as it moves off them,
  until something else is selected (Esc, a new selection, undo).
- Changed: Flip with voxels selected flips just the selection, inside its own box. With nothing
  selected it flips the whole model as before. Mirror a half: select it, Ctrl+C, Ctrl+V, Flip,
  then move the copy into place.
- Fixed: the path tracer drew whole frames black when a camera ray was almost exactly along an
  axis (a level camera at certain frames of a handheld loop; in the 90s room scene, every 45th
  frame from 21). A tiny negative direction lost its sign, so the voxel walk went behind the
  camera, and the invalid pixel that came out spread through bloom and the denoiser. The same
  fault smeared voxels into stripes in orthographic views straight down at yaw -90 in the Render
  view and on the farm (the known issue in 0.16.2). A pixel that isn't a finite number now also
  reads as black in bloom, the denoiser and the display, so one can't black out a frame (prism
  0.2.14; farm PCs need this build).

## 0.17.0

- New: drag rows in the Outliner or by their name on the timeline to rearrange them. Objects
  reorder within a layer, move to another layer at a chosen place, and go into or out of groups
  keeping their place in the scene. Layer rows reorder layers. A line shows where the rows will
  land; Esc cancels; each drop is one undo step.
- New: Move up and Move down, as buttons in the Outliner header and the timeline, in the row
  menus, and on Ctrl+[ and Ctrl+]. They move the selected objects one place within their layer,
  or the current layer when no object is selected.
- The order is saved in the .vox: object order is the group's child order, and reordering layers
  renumbers them, with names, hidden state and locks following.
- Note: where two objects overlap, the lower row is the one drawn, so reordering can change the
  picture and renders in those spots.

## 0.16.2

- Fixed: in the Model view, an orthographic view straight down, straight up or side-on at yaw
  -90, 90 or 180 smeared voxels into bars and cut the picture off. A view direction that should
  have been exactly zero on one axis was a tiny negative number, and the voxel march stepped the
  wrong way along it.
- Fixed: in the Model view a pitch of exactly 90 or -90 now follows yaw, and panning straight
  down follows the mouse.
- Known, not fixed yet: the Render view and farm frames have the same fault in those
  orthographic views.

## 0.16.1

- Changed: the timeline ends one frame before its length. With 30 frames, playback, scrubbing,
  stepping, the frame field, typed render and farm ranges and the assistant all stop at 29. The
  counter reads "0 / 29" beside a "30 frames" length field. The length stored in the .vox is
  unchanged.
- A key at the length frame (30 here) still shows, can be edited and shapes the motion up to 29,
  but is not visited or rendered; make the length one longer to see it.
- Changed: New model, voxels pasted as a new model, library assets and the assistant's add_model
  go on the current layer when one is picked.

## 0.16.0

- Fixed: pasting into a new, empty layer. The layer row last clicked (timeline or Outliner) is
  now the current layer, marked on its row, and paste puts objects there. Ctrl+V over the
  timeline pastes objects when objects were copied last.
- New: in the Outliner, drag object or group rows onto another layer to move them there.
- New: right-click menu on timeline and Outliner rows: Rename, Cut, Copy, Paste, Duplicate,
  Delete, Hide/Show on objects; Rename, Paste onto this layer, Hide/Show, Lock/Unlock, Select
  its objects, Move the selected objects here, Remove on layers.
- Changed: a click on an Outliner layer row picks it as the current layer; the triangle or a
  double-click opens and closes it. Named empty layers are listed.
- Fixed: the Rect marquee missed voxels. It only took voxels whose centre was inside the
  rectangle. It now takes every voxel with any visible face inside it, and no longer takes
  voxels hidden behind others (the Box marquee still goes through). The world-view rectangle
  had the same fault and is fixed the same way.
- Changed: key 5 (and 6) snaps the view to the nearest straight-on view: a side, or top/bottom
  when looking more down than across. Reset camera is the camera rail button.
- Fixed: the default last frame for the farm, Render animation and the assistant's farm tool is
  one before the timeline end, so "0 / 30" renders frames 0-29 (it rendered 31 frames).
- New: when a farm job finishes the controller logs a summary: total time, time per frame, and
  per computer the frames rendered, render time, average and re-issued frames. It is also saved
  as `<name>_stats.txt` beside the frames and shown under the job in the farm panel.

## 0.15.5

- Fixed: a damaged or crafted .vox whose scene graph loops, or unfolds into more than 10 million
  objects through shared groups, is refused with a message instead of hanging the app. Shared
  shapes, which older MagicaVoxel files (version 150) use, still open: all 823 .vox files tried
  open as before. A test also opens every .vox in the repo.

## 0.15.4

- Changed: the Outliner is grouped by layer. Each layer is a row with its name, how many objects
  it holds, its eye and its lock, and its objects are listed under it. Layers with nothing on
  them are not listed.
- New: groups in the Outliner open and close to show their children, nested groups included.
  Selecting an object anywhere opens its layer and groups and scrolls its row into view.
- Fixed: a model with no voxels (or a group of them) keeps its thin box in the world view even
  with Frame off, so it can always be seen and clicked.

## 0.15.3

- Fixed (0.15.2 had this the wrong way round): the Model view shows everything again. A model
  moved below the ground is drawn in full and can be clicked and edited; the part below the
  ground is drawn darker while the render's Ground is on.
- Changed: renders stop at the ground. The render's ground sits at the same fixed height as the
  Model view's, and nothing below it is rendered: not visible, no shadow, no light. This applies
  to the Render view, Save image, Render animation, farm frames, `prism` and the assistant's
  previews. With Ground switched off in Ground and fog, everything renders.
- The ground height is saved in the .vox (an entry MagicaVoxel ignores) and sent with farm jobs,
  only when it differs from the scene's lowest voxel, so existing scenes render as before
  (prism 0.2.13; farm PCs need this build).

## 0.15.2

- Changed: a new scene, the scene at launch and an opened file all start in the world view with
  nothing being edited. New model still opens its model for editing.
- Changed: the Model view's ground stays where it was when the scene opened (z 0 for a new
  scene); moving or editing a model no longer moves it. With Ground on, anything below it is not
  drawn and cannot be clicked; a sunk model's box and axes still show. The Render view's ground
  is unchanged.
- Changed: a click or double-click always picks the model whose voxel is under the pointer. A
  model's box is only used when the click lands on no voxel.
- Fixed: double-clicking the middle of a selected model (on its axis lines) opens it for editing;
  only a drag on an axis moves the model.

## 0.15.1

- Changed: a selected model's red, green and blue axes cross at the middle of its box and run
  from face to face (they were along three edges). They are slightly see-through, turn solid
  while hovered or dragged, and are still the move handles. The box is one colour again.
- New: with Grid on, the world X axis (red) and Y axis (green) are drawn on the ground, a little
  bolder than the grid, crossing at 0, 0.
- Changed: the heavier every-16 grid lines count from world 0, 0, so the origin lines fall on them.

## 0.15.0

- Changed: in world mode a click or double-click picks a model anywhere inside its box grown by
  one voxel on each side, so empty and sparse models are easy to select and open. A solid voxel
  under the cursor still wins unless the ray passed right through a nearer model's box first.
- Changed: a new model lands on the ground in the middle of the view (beside any model already
  there) and opens for editing; its empty box is outlined so it shows on any background.
- Changed: a selected model's box follows its rotation, and its X, Y and Z edges run the full
  length of the box from one corner in red, green and blue. Those edges are the move handles
  (they replace the arrows at the centre).
- New: every visible model has a thin box outline in world mode.
- New: three Model view switches, remembered between runs: Frame (model outlines), Background
  (the other models while editing one) and Shadows (sun shadows, off by default).
- Changed: the Model view's switches (Grid, Ground, Edges, Orbit gizmo, Frame, Background,
  Shadows) are one row of icon buttons so the toolbar fits; each names itself on hover.
- Changed: the farm's build check also covers the renderer's Rust code, not only the shaders
  (prism 0.2.12). The Model view shader, the controller and the command line are left out.

## 0.14.9

- New: the render farm checks that every PC is on the same build. The controller and each worker
  compare their Magic Prism version and a fingerprint of the shaders when a worker starts and on
  every request for work (prism 0.2.11).
- A worker on a different build gets no frames. It says which build it has and which the
  controller has, checks again every 30 seconds, and starts rendering by itself once they match.
- The farm panel lists each worker with its version and marks the ones that are not on the farm's
  build; "This PC" shows one line when it is the one out of sync.
- Workers that send no version (older builds, and the web app's Node and browser workers) are
  turned away unless the controller is started with `prism coordinator --allow-unversioned`.

## 0.14.8

- Fixed: dragging a material slider (Phase, Density...) or showing a longer value no longer
  widens the palette column; only dragging a column's edge resizes it. The same holds for the
  Render settings, right and assistant columns (the Camera Target's numbers no longer widen the
  right column).
- Changed: the palette stays 8 columns wide like MagicaVoxel; it only switches to 16 x 16 when
  the column is made much wider than 8 columns can use, and switches back once it is clearly
  narrower again.
- Changed: material and RGB/HSV rows keep their label, slider and number in fixed places; long
  names such as "Cloud / media" are shortened to fit.

## 0.14.7

- Palette: the swatches keep one size whichever colour or material is selected (the room under
  the grid is always the longest material's). In a short window the colour editor scrolls under
  the grid instead.
- Output: the Size list shows all presets and Custom... without scrolling. Choosing Custom...
  keeps the Output panel open with the width field ready to type, and choosing a Preview size
  no longer closes the panel.

## 0.14.6

- The selected palette colour is much easier to see: it is drawn slightly raised in a thick
  black-and-white ring that shows on any colour, including white and yellow, and on the
  palette's edges.
- Other selected palette colours get a lighter black-and-white ring (it was blue), and the
  colour under the pointer a thin one.

## 0.14.5

- Editing a model starts with the Box brush in Attach mode. Whatever you pick is kept for the
  rest of the session.
- The editing cursor is MagicaVoxel's: a red square on the face under the pointer (or on the
  floor cell of an empty model) instead of a wire cube around the voxel. Bigger Voxel brushes
  and Pattern still show their footprint.
- Fixed: the Render view could stay on an old picture until a restart after the assistant
  rendered a preview.
- Fixed: opening some scenes marked them unsaved at once and asked to save on closing. The
  Colour panel rounded the selected colour's material values to two decimals just by showing
  them, and settings fields clamped file values outside their ranges. Values from a file are
  now shown as they are and change only when you edit them.
- The Log says what first made a scene unsaved.

## 0.14.4

- The app always starts in the Model view (the last view is no longer remembered; other
  preferences still are).
- Image > Exposure uses MagicaVoxel's numbers: 1 = as rendered, 2 = twice as bright, the same
  value MagicaVoxel shows for the file. It was in stops, so 2 there was MagicaVoxel's 4. The
  assistant uses the same numbers. `prism render --set post.exposure` is still in stops.
- Output > Size: any size from 16 pixels up to what the graphics card allows, with "Custom..."
  next to the presets. Odd sizes work for videos too (the MP4 gets a 1-pixel edge).
- Exports (Save image, Render animation, the farm) are always at the full output size; the
  Export size percentage and the farm's Size percentage are gone. Preview is unchanged.

## 0.14.3

- Fixed: the default view of a scene (a new scene, a file without a camera, Reset camera (5),
  Frame the scene and Frame the selection) fits the whole scene inside the render's own shape,
  with a small margin. A portrait 1080 x 1920 render no longer cuts the new 40-cube off at the
  sides. In the Model view it fits the narrower of the render shape and the window. Files that
  store a camera open exactly as before.
- Fixed: Esc in a text or number field only cancels that field's edit. The Selection panel's Name
  field keeps its old name and the object stays selected; Esc no longer also deselects, leaves
  the model or closes the Output panel while you are typing.
- Changed: numbers typed into Resize, New model size, brush size and the settings fields are set
  on Enter or a click elsewhere, not on every keystroke; Esc puts back the old value. Dragging
  still changes them live.
- Fixed: the voxel selection grid is near-black on light voxels and off-white on dark ones, so a
  selection shows on white voxels too.

## 0.14.2

- A new scene (Ctrl+N, or starting without a file) starts with a solid 40 x 40 x 40 model in the
  palette's first colour, ready to carve and paint, instead of an empty one.
- Export samples is an app preference: it stays as you set it when you open another file and is
  remembered between runs (preferences.json, "output").

## 0.14.1

Fixes from the first test of 0.14.0 at the window, plus two things asked for: every render setting
is saved, and the sampling settings are the app's own.

Saving
- Saving writes every render setting into the .vox, not only the atmosphere: sky type, sun,
  uniform sky, HDR intensity and rotation, fog, aperture, exposure, vignette, tone mapping, gamma,
  bloom, ground and background. A scene saved with the Atmosphere sky reopens with it. Changing
  any of them marks the scene unsaved.
- Settings MagicaVoxel has no place for (sun on/off, atmosphere brightness, focus distance,
  Reinhard, denoise strength, Stochastic, Shadow, Anti-aliasing, Pixelated) are kept in Magic
  Mirror's own entry in the file, which MagicaVoxel ignores.
- Only the entries that changed are rewritten; an untouched save stays byte for byte.
- A new scene's file has everything a MagicaVoxel save has (16 layers, 256 materials, all render
  settings, 10 camera slots), so MagicaVoxel no longer shows the previous scene's look for it.
  New scenes start with MagicaVoxel's default look (sky 0.7, sun size 2.1, bloom 0.5).

Sampling
- Changed: the bounce counts, energy, MIS-Reflect, MIS-Scatter and TR-Shadow are app preferences.
  They start at Diffuse 10, Specular 10, Scatter 10, Energy 3 with the three switches on, stay as
  you set them when you open another file, and are saved in preferences.json, not in the .vox.
  `prism render` and the renderer's own defaults are unchanged.

Fixed
- Sections of the left and right columns (Sampling, Library and the rest) open as you left them
  after a restart.
- Reset camera (5) goes back to the view a newly opened scene gets instead of all zeros.
- Region select's four kinds sit on one row.
- A click is taken where the button went down, even if the pointer has already moved on; a click
  on a rotate ring, camera handle or move arrow no longer selects what is behind it.
- Assistant replies are shown as formatted text (bold, lists, code, headings, links) instead of
  raw Markdown. Copy and Copy chat still give the text as written.
- Windows: sending a message to the assistant, checking for Claude Code and making a video no
  longer open a console window.
- Library: removing the last asset of a category also removes its empty folder.
- Assistant: `add_model` says clearly that position is the model's centre and where the ground
  is, and warns when the model ends up under the ground.

## 0.14.0

The native app catches up with the web app: everything the web app could do that the native one
could not is now in `rust/app`, except the phone page's cloud connector (left out for now). None
of this has been run at a window yet; the test checklist for this version covers it.

Starting, saving and remembering
- The app starts in an empty scene (`untitled.vox`, one 40 x 40 x 40 model open for editing). **New
  scene** (page button left of Open, Ctrl+N) starts another. Save on an untitled scene asks where.
- The app remembers its layout between runs in `%APPDATA%\Magic Mirror\preferences.json`: folded
  panels, Model or Render view, view switches, farm settings, window size and place, the last
  folders, and the last 10 files (clock button next to Open). View switches no longer reset when
  a file is opened.

Objects
- Selection panel: a Name field, Position X / Y / Z fields (type or drag), Turn buttons (R and
  Shift+R in the world view), Resize with Keep at Corner / Bottom / Centre, and a size row for New
  model.
- Outliner: an eye on each row hides and shows the object.
- Ctrl+G centres the new group's pivot on its contents.

Brushes and selecting
- **Repeat along** X / Y / Z (Ctrl+1 / 2 / 3) repeats a stroke along the whole model.
- **Surface** brush shape: the brush follows the surface under it.
- Region select has **Volume** and **Face** modes beside the existing ones.
- Shift swaps Attach and Erase for one stroke. Geometry shapes have Fill and From centre.
- **Align view** (key 6) in the camera rail; 5 still resets. K keys the camera.

Sky and scene info
- **Mie colour** under Haze. Atmosphere settings are now written to the .vox on save, so
  MagicaVoxel reads them back. Other render settings are still not saved.
- **Scene info** at the bottom of the right column: models, layers, materials, bounds, the file's
  render settings, with Copy (the same text as `prism inspect`).

Library
- **Add selection to library** saves the selected objects as one asset in your library folder
  (.vox, picture and index.json entry). Right-click an asset to remove it.
- Drag an asset onto the view to drop it where you point, with an outline of its footprint.
- The starter set is built into the app (Folder… → Starter set). It is never the default and
  nothing is copied into your folder.
- A folder with no index.json is an empty library; assets without a picture get one drawn from
  their .vox. Assets of several objects go in as one group.
- Fixed: objects pasted into a file with a different palette keep their colours.

Assistant
- **Undo this reply** under each reply that changed the scene undoes all of it as one step; Ctrl+Y
  brings it back.
- Previews Claude renders are shown in the chat (click to enlarge).
- Every tool call is a row showing what it did and whether it worked; calls from other Claude apps
  appear under "From another Claude app".
- New tools: `list_assets`, `place_asset`, `save_asset`. Settings, palette, layer and camera-key
  changes made by Claude can now be undone.
- Fixed: undoing a combined step that added a model and drew in it could crash.

## 0.13.4

Rust now stands on its own: nothing in the native app, the renderer, the scoring or the day-to-day
tools needs the TypeScript side. The web app still builds from the same shaders. No change to
rendering (all 52 references score the same on both renderers).

- Fixed: editing a rotated model in the native app picked the voxel one cell to the side (since
  0.13.0); the rotate gizmo's centre had the same offset.
- The WGSL shaders live in `rust/shaders/` as plain `.wgsl` files, the single copy for every
  renderer; the Rust build no longer reads the TypeScript sources.
- New: `prism inspect file.vox` (models, layers, materials, render settings, cameras, bounds) and
  `prism scenes <dir>` (the test and calibration scenes, byte-identical to the TypeScript
  generators' files).
- `prism render`: `--dump-settings file.json`; `--set` checks names and value kinds (an unknown
  setting is an error, in the Node renderer too); `cam.slot=N` and `cam.slot=auto` work; a file
  with no stored camera is framed whole.
- `tools/match-score.py` and `tools/media-probe.py` use the native renderer by default and build
  it when needed. New `--check baseline.json` with `test-scenes/reference/baseline-scores.json`
  fails when a scene gets worse.
- Fixed: farm workers and `prism render --frames` update animated lights on every frame.
- Tests: the Rust crates carry the checks the web app's test suite had, plus golden data for all
  53 test scenes agreed with the TypeScript renderer, and a guard that the app's setting defaults
  match the renderer's.

## 0.13.3

- The native app's atmosphere defaults now match the renderer's fitted values: Brightness 1 (the
  panel still started at 0.8, which made every atmosphere sky and its light 20% dimmer than
  MagicaVoxel in the app) and Rayleigh colour 45 / 104 / 255.
- The reference scoring can run the native renderer (`tools/match-score.py --renderer rust`); it
  scores the same as the TypeScript one on all 52 references.

## 0.13.2

Clouds with TR-Shadow on, fitted to MagicaVoxel renders of cloud_mandelbulb.vox with TR-Shadow
off, on, and with MIS-Scatter added.

- Clouds and scattering glass with TR-Shadow on match MagicaVoxel: without MIS-Scatter only the
  first scattering is lit by the sun in full (they were too bright and too blue). Switching
  MIS-Scatter on makes a cloud brighter and bluer, as it does in MagicaVoxel.
- Those renders are about twice as fast.
- Fixed solid blocks in thin clouds, and missing refraction in glass, on voxels at the outer edge
  of the scene's bounding box. A cloud or glass resting on the ground no longer leaks light
  under it.

## 0.13.1

Subsurface and the rest of the atmosphere fitted to MagicaVoxel. Across the 52 references the
average difference is now 1.15 levels out of 255 (2.49 in 0.13.0); the worst scene is 2.3.

- Subsurface (SSS) media match MagicaVoxel: blocks are opaque and sharp-edged at any density, lit
  directly by the sun, with light bleeding through to shadowed faces; density only shifts how much
  stays on the lit side. In a Blend with an SSS medium, Transparency sets how much of the surface
  is subsurface skin.
- Atmosphere: Rayleigh and Mie density behave as in MagicaVoxel (Rayleigh 1 gives its
  yellow-orange sky and warm light; higher Mie gives a darker, hazier sky). Fitted at 0.4 and 1;
  other values follow the same curve but have no reference yet.
- A sun below the horizon gives a black sky and no light, as in MagicaVoxel.
- With the ground on, nothing is lit from below the horizon (the underside of a model resting on
  the ground is black).
- Orthographic views: the ground is no longer darkened by the horizon fade. The far ground fades
  into a brighter horizon colour.
- Glass saved by MagicaVoxel with index 1.0 no longer bends or reflects light.
- Rough glass blurs the view through it by the right amount (it no longer turns to grey noise at
  high roughness).
- Blend: light inside can only leave through the see-through share of the surface (less glow in
  mostly opaque blends).
- Camera mappings for orthographic and rotated cameras are confirmed against MagicaVoxel.
- Slightly worse than 0.13.0: the low sun in front of the camera (1.1 to 1.7).

## 0.13.0

The render fitted to MagicaVoxel 0.99.7 against measured references: 52 scenes rendered in
MagicaVoxel and saved by it with their cameras, scored with `npm run match`. The average
difference across them went from 10.5 levels out of 255 to 2.5.

- Atmosphere sky matches MagicaVoxel: deep blue grading to a pale horizon, a warm glow around a
  low sun, deep blue shadows. The sky is lit by the sun alone (black with the sun off), and the
  sun dims and reddens through the same air. Scenes using the atmosphere render with a stronger
  sun and darker, bluer shadows than before.
- Uniform sky shows and lights at MagicaVoxel's level, and the sun is 1.26× stronger with it.
  The ground fades into the horizon over 20000 voxels (was 16000). Defaults: Rayleigh colour
  45 / 104 / 255, atmosphere brightness 1.
- Fog matches MagicaVoxel: endless uniform fog at 0.001 per voxel per unit of density, a glow
  around the sun, no hard sun shadows, far ground dissolving into the fog, and much less noise.
- Bloom matches MagicaVoxel: bright lamps glow in their own colour, Size adds a tight halo,
  Aspect stretches the glow up to 16× across, and glow no longer wraps in from the frame edge.
- Media densities are MagicaVoxel's: Absorb lets through colour ^ (density × voxels), Scatter is
  density collisions per voxel in glass, blend and cloud alike, Emissive gives 0.8 × density ×
  colour per voxel. A Cloud with no medium type is Absorb. These replace the 0.12.1 values,
  which were fitted by eye.
- Without TR-Shadow, glass, clouds and every other see-through voxel cast full sun shadows and
  are not sunlit inside; with it, sunlight passes through tinted.
- Glass with no roughness in the file is smooth (was 0.1, which blurred everything seen through
  glass saved by MagicaVoxel), and has less grain: reflection and the view through are both
  followed at the first glass surface.
- Rotated models land exactly where MagicaVoxel puts them (they were one voxel off on flipped
  axes).
- New: `npm run match` (`tools/match-score.py`) scores every reference and writes side-by-side
  sheets; `tools/media-probe.py` measures the media scenes cube by cube; the references and how
  to make more are in `test-scenes/reference/match/`.
- Not matched yet: subsurface (MagicaVoxel renders it as an opaque, sunlit solid at any density),
  non-default Rayleigh and Mie densities, the sky at high elevations, and a sun below the horizon
  (MagicaVoxel goes black).

## 0.12.1

Media fitted side by side with MagicaVoxel 0.99.7 on media_test.vox.

- Subsurface: light can scatter as often as it needs inside (up to 256 times) without using up
  the Scatter bounces, and each scatter tints only a little, so a subsurface cube comes out the
  pale, waxy colour MagicaVoxel shows instead of dark or deep orange.
- Scatter inside glass and blend is a third as dense as before and tints the same gentler way
  (milky rather than solid).
- Absorb in glass and blend absorbs a quarter as much (clear coloured glass rather than nearly
  black).

## 0.12.0

MagicaVoxel's media options for Glass, Blend and Cloud.

- Media in the palette's material settings: Absorb (tints light by the colour), Scatter (clouds,
  smoke), Emissive (the volume glows) and Subsurface (wax, skin, marble), plus Phase for the two
  that scatter. They're read from and saved to `_media_type` / `_media` as MagicaVoxel does, and
  older files that only have the `_media` number open with the right medium.
- The renderer handles all four, in all three materials: a cloud has no surface (rays go
  straight in), glass and blend keep their surface (refraction and reflection) with the medium
  inside. Emissive media glow. Glass with a scattering or subsurface medium scatters inside
  (it used to only absorb). A Cloud set to Absorb or Emissive no longer scatters.
- Blend now shows Specular, Emit shows LDR, and the Cloud's second slider is called Phase (it
  was mislabelled Glow).
- Densities for emissive, absorb and subsurface aren't matched to MagicaVoxel yet.

## 0.11.3

Clouds (_media scatter, MagicaVoxel's Cloud material) look much closer to MagicaVoxel.

- No more dark blotches inside clouds. Every step into or out of a cloud (including each small
  pocket inside it) used to count as a bounce, so rays through a lumpy cloud ran out of bounces
  and came out dark. Those steps no longer count, and shadow rays can cross up to 40 of them.
- A cloud resting on the ground no longer shows bright flat squares where it touches it: rays
  inside a cloud or glass now stop at the ground instead of passing through to the sky.

## 0.11.2

- Lights panel: an On switch for the selected light. With its On row keyed in the timeline,
  changing it keys it at this frame.
- A locked Lights layer can't be changed: the panel's add, delete and property controls are
  greyed out, + / − and the property key buttons don't key it, and its keyboard shortcuts are off.
- Cut, copy, paste and Delete over the timeline work on the selected keys even while a light
  is selected (they used to copy or paste the whole light, making a new one).

## 0.11.1

- Lock layers: a lock on each layer row in the timeline (and on the Lights row). A locked layer's
  objects still show and render, but clicks in the view go through them, a rectangle or Ctrl+A
  skips them, and their timeline rows can't select them. Locking lets go of any of its objects
  that were selected. A locked Lights layer's markers can't be clicked or dragged. Locks are
  saved in the sidecar file (MagicaVoxel has no layer lock).
- The Lights row is always in the timeline, even before the first light.
- A light's eye (timeline and Lights panel) is now its visibility, separate from its On value:
  a hidden light lights nothing; switching it on and off over time is the On row's keys.
- Clicking a light's property row selects just that row (it highlighted every row of the light),
  and pasting a property key onto a selected property row puts it there.

## 0.11.0

Lights in the timeline.

- A Lights row under Camera, with a row per light (its eye switches it on or off at this frame)
  and, opened, a row per property: On, Position, Rotation, Intensity, Colour, and Radius, Cone,
  Edge or Size for the kinds that have them.
- Each property row has a key button: the first key starts animating that property; after
  that, changing it at another frame (in the Lights panel, by dragging its marker or with the
  arrow keys) keys it there, as in After Effects. Remove a property's last key and it keeps the
  value it had.
- Property keys work like the others: drag to move, Shift/Ctrl to select more, right-click for
  the ease (linear by default), Delete, copy and paste (onto the selected light's same
  property). On keys are squares: the light switches there. Rotation turns the short way round.
- With a light selected (and no object), + keys every property of the light at this frame and −
  removes them.
- Keyed lights play in the Render view and in exported images and animations; the Model view
  markers follow them. The assistant's set_lights takes keys too.

## 0.10.4

- Camera roll turns the picture the same way as MagicaVoxel (side by side, the same Roll
  matched but tilted the other way): positive is counter-clockwise.
- The orbit gizmo moves the camera the way you drag (it moved the scene before, which felt
  reversed), and its toolbar switch is now called Orbit gizmo.
- Reset camera: 5, or the new button next to Frame the selection, puts yaw, pitch, roll and the
  target back to 0 (distance and lens stay).

## 0.10.3

- Camera gizmo: with nothing selected, the Model view shows X, Y and Z arrows and rings at the
  camera's orbit point. Drag an arrow to slide the view along that axis, or a ring to orbit
  round that axis (the roll stays as it is). The world moves with the pointer, as if you were
  grabbing it. The Camera switch in the Model view's toolbar hides it.

## 0.10.2

- Angle fields keep going round instead of stopping at the end of their range: the Turn angles
  (0-360), camera yaw and roll, light yaw and roll, sun yaw and HDR rotation. The rotate rings
  wrap the same way.
- Smooth stays on after dragging a turn (the drag previews without it, then smooths on release).
- Camera slots saved for MagicaVoxel in perspective now store the lens as MagicaVoxel does
  (`_frustum` = tan(fov / 2)). Before, they stored the orthographic zoom there, and MagicaVoxel
  opened those slots with a lens of nearly 180°: the "crazy" views in the roll tests.

## 0.10.1

Fixes and changes from testing 0.10.0.

- Rotate rings: Transform > Rotate while editing shows three rings (X red, Y green, Z blue)
  round the selection or the model. Drag one to turn by any angle (Shift: 15° steps); the model
  turns as you drag, and it's the same editable turn as the Turn fields. Dragging round a face
  still turns a quarter at a time.
- Dragging a Turn angle field turns the model as you drag (smoothing, if on, is applied when you
  let go). Ctrl+Z after a turn or a resize no longer drops you out of editing.
- Ctrl+D while editing selects nothing (in the world it still duplicates).
- Move arrows are thicker and easier to grab: a press near an arrow takes the arrow, not the
  object behind it, and a click on an arrow no longer selects that object.
- Lights: new lights start where the camera is, shining where it looks. The Model view shows each
  light's size: a sphere's ball, an area light's rectangle, a spot's cone. Light changes are
  undoable (a drag is one step), and a selected light takes Delete, Ctrl+D (duplicate), Ctrl+C /
  Ctrl+V, the arrow keys and Page Up / Down (Shift: 10), F (look at it) and Esc.
- Camera roll uses MagicaVoxel's sign: positive turns the picture clockwise, and the number
  matches MagicaVoxel's Roll field (its file stores the opposite sign, as for yaw).

## 0.10.0

Lights, any-angle turns and more camera control.

- Camera roll: a Roll field next to Yaw and Pitch (positive tilts the picture clockwise). It is
  keyed with the camera, saved in camera slots (the third `_angle` value) and right-drag follows
  the rolled picture.
- Render view: click a voxel to focus the lens on it (the focus distance becomes that voxel's
  depth; Aperture sets how much blur). Alt + click takes the voxel's colour, as in the Model view.
- Lights layer: point, sphere, spot, directional and area lights in a new Lights section. They
  have no body, so the camera never sees them; they light the render (and exported images and
  animations). Add one with the buttons (it lands up and to the side of the camera, aimed at the
  target), then set its position, yaw / pitch / roll, colour, intensity, cone and edge, radius or
  size. From camera puts it where the camera is, Aim at target points it at the target. The eye
  switches a light or the whole layer off. In the Model view each light has a marker: click it to
  select the light, drag it to move the light across the view. The assistant can set lights too
  (`set_lights`).
- Any-angle turns while editing a model: X, Y and Z angles (and Smooth) under the Model commands
  turn the selection, or the whole model with nothing selected (a whole model grows to fit, up
  to 256 a side). Until another edit, each new angle starts from the voxels as they were before
  turning, so you can keep adjusting without losing detail; 0 0 0 puts them back. Smooth rounds
  off the stair steps.
- While editing, the top bar shows the model's size, one field per axis. A new value takes
  effect when you let go of the field or press Enter; shrinking deletes the voxels that no longer
  fit.
- Lights and open turns are saved next to the scene in `<name>.vox.mm.json` (MagicaVoxel never
  reads it; the .vox gets the turned voxels as usual).

## 0.9.1

- Library assets land on the surface under the camera's target (just above the highest voxel
  under their footprint) instead of at the very bottom of the scene, where in a scene like the
  pond they ended up buried under the terrain.
- In a file with no object list (very old MagicaVoxel files), adding an asset says so instead
  of adding only its colours.

## 0.9.0

The asset library.

- A Library section in the right column browses an asset library folder (choose it with
  Folder…; it's remembered): category tabs, search, and a picture of each asset. Clicking an
  asset puts it into the scene at the camera's target, inside the open group, selected. Its
  colours are matched into the scene's palette: exact matches reused, others put in unused
  slots (the nearest colour when the palette is full). One undo step.
- `magic-mirror --assets inventory <scene.vox> <dir>` lists a scene's objects with a picture of
  each, and `--assets extract <scene.vox> <out.vox> <paths>... --name N` writes objects into an
  asset .vox of their own (animation, palette and materials kept, centred on the origin, standing
  on z = 0). Used to build the library from finished scenes.

## 0.8.5

- A Save as button next to Save in the top bar (Ctrl+Shift+S still works). Save's tooltip
  names the file it writes over; after Save as, the status says which file you're working on.

## 0.8.4

- Renaming a layer is a small field right over the layer's name on the timeline (Enter or a
  click elsewhere renames, Esc cancels), instead of a box in the middle of the window.

## 0.8.3

- Removing a layer deletes its objects with it (Ctrl+Z brings them back).
- Renaming a layer opens a small Rename layer box in the middle of the window (Enter renames,
  Esc cancels), instead of a field in the right-click menu that could lose focus.
- Shift + click in the timeline and the outliner selects everything from the last object
  clicked to this one.

## 0.8.2

Layers. MagicaVoxel always has 16 (0-15); the timeline lists the ones in use.

- The layers button in the timeline's header brings the next unused layer into use, named
  "Layer N" (until all 16 are used).
- Right-click a layer row: rename it, move the selected objects onto it, or remove it. A
  removed layer's objects move to the nearest layer in use above it (or below). Each is
  undoable (removing is one step).

## 0.8.1

- In edit mode, Left and Right shift the voxels the other way round.

## 0.8.0

- Ungrouping a group that has keys of its own merges its motion into its objects' keys: keys
  at the group's and each object's frames, plus a key every frame where an ease (or rounding)
  needs it, so nothing moves differently at any frame.
- Eased object moves play the same in MagicaVoxel: saving writes a key every frame along an
  eased move (marked `_baked`, which MagicaVoxel ignores). Magic Mirror drops those keys when it
  opens the file, so the timeline still shows your keys and eases.
- In edit mode the arrow keys shift the selection, or the whole model, one voxel (Shift: 10)
  along the axis nearest the screen direction; Page Up / Down along z. It wraps round the
  model's edges, like MagicaVoxel, and the selection moves with it.
- The palette is laid out like MagicaVoxel's: colour 1 at the bottom left, rows going up.

## 0.7.4

- Copying palette colours copies every selected colour (with materials). Pasting puts one
  copied colour onto every selected colour; several go onto as many selected colours in order,
  or else as a run from the first selected colour, keeping their spacing. The pasted colours
  are selected afterwards. Ctrl+C / Ctrl+V over the palette and the menu do the same.
- The grid on selected voxels is a light grey instead of white.

## 0.7.3

- Drag a box across the palette to select the colours in it (Shift or Ctrl: add to the
  selection).
- The palette menu lists Copy / Paste material first, then Copy / Paste colour and material.
- The copy / paste icons above the colour editor are gone (the palette menu and Ctrl+C / Ctrl+V
  do the same).
- The colour swatch opens Magic Mirror's own picker: a saturation / value square and hue bar,
  with the same RGB or HSV sliders as the panel (switching one switches both).
- Selected voxels keep their colour, outlined by a white grid (they were whitened). From far
  away, where the grid would merge, they get a light tint instead.

## 0.7.2

Palette and colour editing.

- Select several palette colours: Shift + click a run, Ctrl + click to add or take out.
- The palette's right-click menu has MagicaVoxel's actions: copy and paste colour codes, select
  all / inverse / none, sort palette (by hue, saturation or brightness; voxels are recoloured so
  nothing changes on screen), random voxel colours, select voxels by colour, flag the colours
  the selected voxels use, and mask unused colours. Plus copy and paste of colour + material, and
  of the material alone, onto every selected colour. Each is one undo step.
- The colour editor: a colour code field (type or paste #rrggbb or r, g, b), RGB or HSV sliders,
  and numbers shown as 0-255 or hex (click a number to switch).
- Mode buttons are in MagicaVoxel's order: Box, Face, Voxel, then Geometry and Pattern.
- Move in the Transform tool always loops: what goes past the model's edge comes back on the
  other side, on whichever axes it moves along. (Wrap, which did the same, is gone.)
- A scene with no animation no longer shows as changed as soon as it opens (the end-frame box
  turned its 0 into 1).

## 0.7.1

- The Model view's tool column is narrower, with its buttons three to a row (objects, modes,
  tools, options, mirror, clipboard, model commands, undo). The Render view's settings column
  keeps its own, wider width.
- A link on the timeline's Camera row turns following the camera keys on and off. Unlinked
  (amber), the view stays where you put it as the frame changes, so you can look around while
  editing; renders and exports still use the keys. Linking again puts the view back on the keys.
  The assistant sees which it is (get_scene).
- Changing the ease of camera and object keys together is one undo step (it was two, so one
  Ctrl+Z only put the object keys back). The same for deleting, pasting and moving keys.

## 0.7.0

Eases and groups.

- Every camera and object key has an ease for the move to the next key: Linear, Ease in and
  out, Ease in, Ease out or Hold. Right-click a key on the timeline to set it (for every
  selected key at once); keys with a non-default ease show a tiny curve after them, and the
  key's tooltip names it. Camera keys default to Ease in and out (as before), object keys to
  Linear. Undoable.
- Object eases are saved in the .vox (`_ease` on the key), which MagicaVoxel ignores: it still
  moves objects linearly. The camera eases live with the camera keys as before.
- The assistant can set eases too: `ease` on set_camera_keyframes and set_object_animation
  keys, a new set_key_ease tool for existing keys, and get_object lists them. For exact camera
  moves it can write precise values on as many keys as needed.
- Ctrl+G groups the selected objects into a new group (nothing moves); Ctrl+Shift+G ungroups,
  keeping the objects where they are. Also as buttons in the Objects panel, and as the
  assistant's group_objects and ungroup tools. A group with keys of its own can't be ungrouped
  yet.
- Shift and Ctrl + click in the outliner add to the selection, as in the view.
- The web app shares the ease curves (src/anim/ease.ts).

## 0.6.3

- The timeline's "Show unkeyed" box is gone: the timeline always lists every object. Layers and
  groups still collapse to keep long lists short.

## 0.6.2

- Double-click an object's name on the timeline to go into it: a model starts editing its
  voxels, a group opens (as double-clicking it in the view or the outliner does).
- Opening a layer or group near the bottom of the timeline scrolls what it holds into view,
  keeping the opened row on screen.
- Starting to edit a model scrolls its Voxels row into view.

## 0.6.1

- Undoing a voxel key no longer crashes. The scene kept reading the size of a model the undo had
  just removed.
- Every model counts as keyed at frame 0. Editing a model with no voxel keys at any other frame
  keys it at 0 and at that frame, so frame 0 keeps the old voxels. Editing at frame 0 just
  changes the model. The Voxels row shows that frame-0 key while you edit.
- The status bar says what an edit changes: "Changing the voxel key at frame N" when the frame
  already has a key, or "Keyed the voxels at frame N" when the edit added one.
- The timeline's "All objects" box is now "Show unkeyed", with a tooltip saying what unticking it
  does.

## 0.6.0

Model animation: key the voxels inside a model, as MagicaVoxel does (its model frames).

- While editing a model, + keys its voxels at the current frame and − removes that key. The first
  key also makes the voxels it had the key at frame 0. Each key holds its voxels until the next.
- Editing at a frame with no voxel key, once the model has voxel keys, adds one there first, so
  the frames before keep their voxels. A model without voxel keys still changes at every frame.
- Moving the playhead while editing switches to the voxels of that frame.
- The timeline shows voxel keys on a Voxels row under the object (squares, since they hold until
  the next key). Drag them to move them, select and Delete to remove them. The object's own row
  keeps its position keys. (Copy and paste of voxel keys isn't there yet.)
- Saved as MagicaVoxel model frames (`_f` on the shape's models), so MagicaVoxel plays them.
- All of it is undoable.

## 0.5.7

- The timeline lists every object by default (All objects starts on), so a new object stays in
  its layer's list after you leave it, keys or not. Untick All objects to list only animated ones.
- Scrolling to a selected object's row lands on it: the offset didn't count the spacing between
  rows, so in long lists it overshot.

## 0.5.6

- Selecting an object (in the view, the outliner, anywhere) opens its layer and the groups it's
  in on the timeline, shows its row even before it has keys, and scrolls the row into view. Its
  key appears there when you press +, and the status bar says "Keyed <name> at frame N".
  Selections made in the timeline itself don't scroll it.
- The log now has a line when objects are keyed or their keys removed with + and − (meant for
  0.5.3, but it hadn't gone in).

## 0.5.5

- + and − key the camera whenever no object is selected (the Camera row no longer needs
  selecting; it shows highlighted while it's what + keys). With objects selected they key those.
- Camera slots: click any slot to go there. An empty slot is MagicaVoxel's all-zero camera
  (target 0, 0, 0, pitch and yaw 0; the distance or zoom stays). 8 does the same for the current
  slot.
- The Store button is gone: Shift+click or right-click a slot (or 7 for the current one) stores
  the view.
- Slots show stored (bright) or empty (dim) in every state; the current slot has an outline
  instead of a fill, so an empty current slot, e.g. after undoing a store, still looks empty.

## 0.5.4

- Camera keys and camera slots are part of undo: adding, updating or removing a camera key
  (+ / −, dragging keys, the assistant's camera moves, importing a camera) and storing a camera
  slot (7, the slot buttons, importing MagicaVoxel's camera .txt) are each a step Ctrl+Z takes
  back. Before, Ctrl+Z after storing a slot said "nothing to undo".
- Undo and redo are always in the log now (not only with Verbose on).

## 0.5.3

- Bug reports: Log window → Report a bug… writes a Markdown report (title, what happened, what
  you expected, steps) with the app's state, the last 300 log lines and a picture of the view,
  into a bug folder (%APPDATA%\Magic Mirror\bugs on Windows), and adds it to that folder's
  index.md as a checklist line. Bug folder opens it.
- The assistant can do the same: report_bug files a report (your words for what happened, its
  reading of the log in Notes, marked as guesses), list_bugs shows the list. Its instructions now
  say to read the app's state and log before answering a problem, quote what they show, keep
  what it saw apart from what it guesses, and turn on the verbose log and ask for a repeat
  when the log doesn't cover it.
- The state it reads names each size for what it is: the image's final size, the Render view's
  preview size and the export size (it used to give the preview size as "output", which is how
  a log claimed a 1080 × 1920 export was 540 × 960). Also: camera slots (current and stored),
  whether the Camera row is selected, what's being edited, undo/redo, Model view size and
  switches, the last export.
- The log records more: camera keys added and removed (with the values), objects keyed, camera
  slots stored and loaded, and the export's real size. With Verbose on also selection changes
  and what each undo or redo undid.

## 0.5.2

- Save image in the Model view saves the Model view itself, as it's drawn, at its size on screen
  (without the UI drawn over it), named `<file>_model.png` by default. In the Render view it
  still renders the frame at the export size.

## 0.5.1

- Save image (the camera button) is on the Model view's toolbar too. In either view it saves the
  path-traced render through the camera at the export size. Export progress shows on the
  toolbar in both views.

## 0.5.0

- A view toolbar next to Model / Render:
  - Model: Grid, Ground and Edges switches (no longer in the tools column).
  - Render: Ruler and Thirds switches, an Output button (showing the image size) that opens
    the output settings (size, preview, samples, export size, frames), Save image (camera) and
    Render animation, with the export's progress and a cancel button while one runs.
- Image and Render farm moved from the right column to the Render settings column, under
  Sampling. The right column keeps the Outliner, Selection and Camera.

## 0.4.9

- Camera slots: unused MagicaVoxel slots were counted as stored (their perspective frustum isn't
  0), so every slot looked filled. Only slots with a camera distance count now (desktop and web).
- Import camera also takes MagicaVoxel's exported camera .txt: its stored slots go into this
  file's slots 0-9 (saved with the .vox) and the first one is loaded.

## 0.4.8

- Camera keys: the camera now always goes where its keys put it when the frame changes. Before,
  once the view was moved without keying it, the camera stayed put while scrubbing or playing
  (and the row said "Camera · moved"), so keys looked like they did nothing. A move that isn't
  keyed with + is now dropped on the next frame change, as in Blender.
- The "· moved" text is gone. While the view differs from the keys, the Camera row shows only
  the small back-to-keys arrow.
- Clicking a layer row whose objects are all selected deselects them (Shift/Ctrl + click takes
  just that layer's objects out).

## 0.4.7

- Render view: a Thirds grid option (Display, next to Ruler) lays a 3 × 3 grid of equal
  rectangles over the render to help with layout. It's only on screen, never in saved images.

## 0.4.6

- 7 stores the view in the current camera slot (the one last loaded or stored; 0 at first),
  and 8 loads that slot back.
- Render view: a Ruler option (Display, at the top of the Render settings) puts pixel rulers
  along the top and left of the render, in the final image's pixels, with the pointer marked
  on both and its pixel shown in the corner (as the web app had).

## 0.4.5

- Ctrl+A in the world selects every visible object in the open group (or at the top level);
  objects that are hidden, or on a hidden layer, are left out. Ctrl+Shift+A selects none.
  While editing a model, Ctrl+A still selects all its voxels.
- Selection is part of undo: Ctrl+Z / Ctrl+Shift+Z step back and forth through what was
  selected (objects, the open group, and voxels while editing a model), in order with edits.
  A drag (marquee) is one step. Opening or leaving a model, and a delete removing deleted
  objects from the selection, aren't steps of their own.
- Ctrl shortcuts no longer miss a quick Ctrl+key that lands in a single frame.

## 0.4.4

- Timeline rows no longer have their own + and −: keying is the bar's + and − (selected
  objects, or the camera when its row is selected). Rows with keys keep the previous-key and
  next-key arrows.
- Timeline bar: the transport on the left, then current / end frame and playback settings as
  their own group, and the key editing (+, −, cut, copy, paste) on the right.
- Camera bar: Store and slots 0-9 sit on the right (on a line of their own when narrow).

## 0.4.3

- While editing a model, other objects inside its box are dimmed like those outside it, so only
  the model's own voxels look editable (editing a floor under other objects showed them at full
  brightness).
- The timeline bar's + and − key the selected objects (all of them) at the current frame. They
  key the camera only when the Camera row is selected; selecting an object hands them back.
  With nothing selected they're off. The + and − on each row still key that row.
- Clicking a layer row selects all of its objects (Shift/Ctrl + click adds them). Open or
  close a layer with its arrow.
- The outliner highlights every selected object, not only the main one.

## 0.4.2

- Camera bar: everything starts from the left again, in groups with a gap between them
  (projection, framing, camera file and clipboard, slots; then turn, lens, target, depth of
  field). A group moves to the next line whole when it doesn't fit.
- Timeline keys are made with + and −, as in MagicaVoxel, instead of the diamond: + keys the
  current frame (or updates its key), − removes it. They're on the bar for the camera and on
  every camera and object row, between the previous-key and next-key arrows.
- The stopwatch is gone, with its click (switch animation off, keeping the keys) and
  triple-click (delete every key). Use + to start animating an object, − to remove keys.
- Timeline zoom: a slider next to All objects (or Ctrl + wheel over the keys, about the
  pointer); Shift + wheel pans. The view follows the playhead.
- Grid lines run down the timeline from the ruler's notches (numbered ones brighter, one per
  frame when zoomed in enough), so you can read which frame a key is on.

## 0.4.1

- Fewer bright specks on surfaces lit by many small glowing voxels (fireworks, sparks). The
  renderer used to pick which glowing voxel to aim at by brightness alone, so with thousands of
  them it seldom picked the few right next to a surface. It now keeps them in a tree and picks
  by how much each group could light the point, skipping groups behind the surface. In the
  fireworks scene (about 14,000 glowing voxels) noise on the teeth and the box below fell by
  about a third at the same sample count, at about 10% more render time.
- Surfaces near glowing voxels come out slightly brighter (a few percent): the per-sample
  firefly limit cuts less light now that those samples are less extreme.

## 0.4.0

Voxel editing rebuilt to work like MagicaVoxel's brush panel.

- Four modes, each with Attach / Erase / Paint:
  - Geometry (L): lines, rectangles and circles on the face you start on, or projected onto
    the model as you see it.
  - Voxel (V): a brush 1-64 across (- and +), square or round, flat (2D) or solid (3D).
  - Face (F): a flat face region, joined by colour or by shape alone, 4 or 8 ways. Drag to
    pull it out (Attach) or push it in (Erase).
  - Box (B): a flat box dragged out corner to corner on a face.
  - Pattern (T) is still there for pasted voxels.
- Six tools:
  - Transform: move (Shift along the face's normal, Ctrl loops round the edges), scale (Shift
    from both sides), wrap, and rotate in quarter turns. Each works on the selection, or the
    whole model when nothing is selected.
  - Marquee select (M): a rectangle (R), the voxel brush, or a box through the model.
  - Region select (N), Region remove, Region replace: every voxel of a palette colour, or the
    connected voxels of that colour.
  - Pick a voxel's colour. Alt + click picks the colour under the pointer with any tool, in the
    world view too.
- Selecting: Shift adds and Shift + Alt (or Ctrl) takes away, as in MagicaVoxel.
- Selected voxels are drawn white with a thin grid.
- F frames the selection only outside voxel editing; while editing, F switches to Face mode.

## 0.3.12

- While editing a model, double-clicking anywhere outside its box goes back to the world (or the
  open group), with any tool, Select included.

## 0.3.11

- Selected voxels show whitened in the Model view, like MagicaVoxel's, instead of an outline
  around every voxel (which got noisy fast with big selections).

## 0.3.10

- In the world view the second column shows only what applies there: the Objects buttons (new,
  edit, duplicate, hide, delete) and a new Display section. The voxel tools appear when you edit
  a model. The cut / copy / paste buttons and the help paragraph are gone from Objects
  (Ctrl+X / C / V and the outliner's right-click menu still do it).
- Display: switch the Model view's grid, ground and voxel edges on and off, like MagicaVoxel's
  display switches. They only change the Model view, not the render.

## 0.3.9

- Rectangle select. In the world view, drag on empty space to select every object whose middle
  falls inside the rectangle (in the open group). While editing a model, the Select tool's
  Rectangle option (R) selects every voxel inside it, front to back, and a Select drag that
  starts off the model does the same. Shift adds, Ctrl takes away.
- The colour and material editor sits under the palette, in the first column.
- The Layers panel is gone: layers are on the timeline.

## 0.3.8

- Cut, copy and paste work on whatever the mouse is over, with Ctrl+X / C / V, buttons and
  right-click menus:
  - Objects (view or outliner): whole objects with their groups, animation and models. Paste
    puts them back in the same place, inside the open group; paste again for more copies.
  - Voxels while editing a model (as before), now also with buttons in the Tools panel.
  - Palette: a colour and its material onto the selected colour. It also goes on the system
    clipboard as #rrggbb, and #rrggbb text pastes in too.
  - Timeline keys: buttons beside the camera key, and Cut now works too.
  - Camera bar: the camera and its keys, as text you can paste into another Magic Mirror.
  - Text fields keep their own cut, copy and paste.
- The palette has the first column to itself and fills it (8 × 32 in a tall column, like
  MagicaVoxel). The colour and material editor, and in the Render view the sun, sky, ground and
  sampling settings, are in the second column, which is now wider and resizable.

## 0.3.7

- Bloom refitted against nine MagicaVoxel renders of lamp-test.vox at different Mix, Size and
  Aspect (now in test-scenes/reference/bloom/), compared in scene light rather than on screen.
  What MagicaVoxel does: Size barely widens the glow (it mostly strengthens it), a higher Mix both
  strengthens it and spreads it further, Aspect squeezes it flat and stretches it across (100 is a
  line through the image), and there is a faint lift over the whole picture. Nine blur levels now
  model all of that; the earlier fit scaled the glow's width with Size, which made large Size
  values (like sparks_rocket_sparkles.vox's) streak across the whole frame.
- Glowing voxels with LDR glow only as much as they show, as in MagicaVoxel (0.3.6 let their full
  light into the bloom).

## 0.3.6

- Glowing voxels with MagicaVoxel's LDR setting (_ldr) now show in their own colour, as there,
  instead of burning out to white; they still light the scene and feed the bloom at full strength.
- A background colour shows as MagicaVoxel shows it, whatever the exposure (it was too light and
  washed out when the exposure wasn't 0). Checked against sparks_rocket_sparkles.vox: the
  background now matches to within one level.
- Changing the exposure or tone mapping restarts the render (both now affect those two things).

## 0.3.5

- Bloom is closer to MagicaVoxel's: a wide, soft glow built from seven blurs, each twice as wide
  as the last, instead of one blur. The shape was fitted to MagicaVoxel's renders of lamp-test.vox
  and vhs.vox with and without bloom, the strength to vhs.vox. Only light brighter than the
  threshold glows, measured by brightness rather than per colour channel, so saturated lamps
  (like the pink one in lamp-test.vox) glow less, as in MagicaVoxel.
- Fixed the web app's import of MagicaVoxel's bloom aspect (it failed on files with bloom).

## 0.3.4

- Glowing voxels follow MagicaVoxel's Power (_flux) curve, measured from its renders of the same
  lamp at Power 0-3: about ×10 per step (×6.4 from 0 to 1). Power 0 lamps were 3× too bright and
  Power 2-3 lamps 4-20× too dim. New test scenes lamp-test.vox and lamp-flux.vox with references.

## 0.3.3

- HDR skies were mirrored left to right compared with MagicaVoxel; now they line up exactly
  (checked against its render from the same camera).
- The sky behind the scene is shown at the HDR's own brightness again: 0.3.2's 1/π came from a
  comparison where the mirrored sky put a different part of it in view.

## 0.3.2

- HDR skies: full resolution up to 4096 wide and filtered (they showed as blocks).
- Colours picked in MagicaVoxel for the sun, sky, ground, fog and background are read as linear
  light (a pink sun on a lavender ground came out pale and green).
- Bloom stretch read from MagicaVoxel: its 0 is a round glow (the sun was smeared into a streak).
- Fix: glowing voxels were 4× too dim since 0.3.0.

## 0.3.1

- The camera-keys bar over the viewport is gone: the timeline's camera row says "Camera · moved"
  when the view is off its keys, with Back to keys and the diamond to key the view.
- Camera bar: slots 0-9 and Store on the right; the camera values spread across the bar; Export
  and Import camera (.json with the view and its keys).

## 0.3.0

- Timeline panel (After Effects style): camera row, a row per layer opening into objects and
  groups, keys as diamonds, scrubbing, editable current and end frame, 30 fps by default.
- Object animation: stopwatch per object (switching it off keeps the keys; triple-click deletes
  them), moving an animated object keys the current frame, key navigator, select / drag / delete
  keys, copy and paste keys.
- Model view: X/Y/Z move arrows; Shift/Ctrl + click multi-selection.
- Camera keys no longer lock the camera: a bar offers Add/Update key and Back to keys.
- Save image renders the live camera (what the Render view shows); Render animation and the farm
  follow the camera keys.
- Log window (status bar → Log) and the assistant's get_app_log tool; log file in the temp folder.
- Rendering: glowing voxels are sampled as lights, even sampling when Stochastic is off, MIS-Reflect
  reworked, smooth far ground (much less grain at low samples).
- Copying text works (clipboard feature); Ctrl+C / V handled as clipboard events.

## 0.2.0

- First Windows installer release of the native app.
