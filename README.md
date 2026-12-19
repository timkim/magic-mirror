# Magic Mirror

**Magic Mirror** is a desktop app for viewing, editing, animating and rendering MagicaVoxel `.vox` scenes, built to match MagicaVoxel's look. **Magic Prism** is the path tracer and render farm underneath it.

You can work in it by hand, or keep Claude open beside it and ask Claude to build and change the scene for you.

## Use Magic Mirror with Claude

Claude desktop (or Claude Code) works on the scene you have open in Magic Mirror, with your own Claude plan, skills and memory. Nothing is sent anywhere else: the connection stays on your PC.

### Set it up (once)

1. **Get Magic Mirror 0.19 or newer.** Use the installer under [Install](#install) if it is new enough, or [build it](#build-from-source).
2. **Download [`magic-mirror.mcpb`](https://github.com/timkim/ai-magicavoxel-creative-toolkit/raw/main/magic-mirror/magic-mirror.mcpb)**, the connector for Claude desktop.
3. **Install the connector.** Double-click the file, or drag it onto the Claude desktop window, and confirm the install. If neither works, open Claude desktop's Settings, type "Extensions" in the settings search (the page is hard to find by clicking), then choose Advanced settings > Install Extension and pick the file.
4. **Open Magic Mirror.** It needs to be running whenever Claude works on a scene.

To check it worked, start a new chat in Claude desktop and ask "What's in my Magic Mirror scene?". Claude should describe the open scene.

Using **Claude Code** instead? Run this once, with Magic Mirror open:

```
claude mcp add --transport http magic-mirror http://127.0.0.1:8791/mcp
```

### Work with it

Keep both windows open and ask in plain words. Claude sees the scene, your selection and where the camera is pointing, so "here" and "this" work.

- "Add a lighthouse on the hill, about 40 voxels tall."
- "Make the windows of the selected building glow warm yellow."
- "Put a row of street lights where I'm looking."
- "Set up a slow orbit at golden hour, 60 frames."
- "Render a preview and tell me what looks off."
- "Open `pond.vox` and bring in the trees from `forest.vox`."

Claude can build and edit models, move, group and duplicate objects, set colours and materials, change lights and render settings, key the camera, place library assets, render previews, open, import and save files, and send a job to the render farm.

### See and undo what Claude did

Open the **History** panel (the clock button, top right).

- Every change is a row, marked as yours or Claude's. Claude's steps are grouped together.
- Click any row to go back to that state. Ctrl+Z and Ctrl+Y step one row at a time.
- Right-click a group of Claude's steps and choose **Undo these steps** to take back a whole request.
- **Claude activity**, at the top of the panel, shows what Claude last looked at.
- The **Claude apps** switch in the panel's header turns the connection off.

Claude never saves over your file unless you ask it to save, and it won't open another file over unsaved changes without asking you.

### If Claude can't reach the app

- **"Magic Mirror isn't answering":** the app is closed, or the **Claude apps** switch is off.
- **Two copies of Magic Mirror are open:** only the first one is connected. The other says so in its History panel.
- **Claude doesn't list the Magic Mirror tools:** quit Claude desktop completely and start it again, then check the connector is still installed under Extensions in its settings.
- **Setting it up by hand:** the History panel's **Connect Claude** box has the address, the Claude Code command and a config entry for Claude desktop, with copy buttons.

## Install

**Windows:** download `MagicMirror-Setup-<version>.exe` from the [latest release](https://github.com/timkim/magic-mirror/releases/latest) and run it. It installs for you only (no admin rights), adds Magic Mirror to the Start menu and opens `.vox` files by double-click. The app tells you when a newer release is out.

### Build from source

You need [Rust](https://rustup.rs). In PowerShell:

```powershell
git clone https://github.com/timkim/magic-mirror
cd magic-mirror\rust
cargo build --release -p magic-mirror
.\target\release\magic-mirror.exe
```

## Using the app

- **Open a scene:** drop a `.vox` on the window, or press Ctrl+O. The app starts in an empty scene.
- **Model and Render views:** keys 1 and 2. Model is the fast editing view; Render is the path-traced picture.
- **World and model:** click selects an object, double-click goes in to edit its voxels, Esc or Tab comes back out.
- **Edit voxels:** Attach, Erase, Paint and Select (A, E, P, S) with the Voxel, Face and Box brushes (V, G, B).
- **Animate:** the timeline at the bottom plays the scene; the diamond keys the camera at the current frame.
- **Export:** in the Output section, **Save image** renders a PNG and **Render animation** renders numbered frames, plus an MP4 if ffmpeg is installed.
- **Save:** Ctrl+S. Files stay readable by MagicaVoxel, render settings included.

Everything the app does is listed in the [full reference](docs/native-app.md). Changes by version are in the [changelog](CHANGELOG.md).

## Render farm

Any PC on your network can help render an animation. In the app, **Start the farm** on one PC, turn on **Work for the farm** (or run `prism`) on the others, then **Send to farm**. Every PC needs the same build. See [the render farm guide](docs/render-farm.md).

## More

- [Full reference for the native app](docs/native-app.md)
- [Render farm and the `prism` command](docs/render-farm.md)
- [The browser version](docs/web-app.md)
- [The phone and claude.ai connector (Cloudflare Worker)](cloud/README.md)

For people working on the code:

- [How it's built](docs/architecture.md)
- [Matching MagicaVoxel's look](docs/matching-magicavoxel.md)
- [Roadmap](docs/roadmap.md)
- [Building the Claude connector](connector/pack.py): `python3 connector/pack.py` writes `connector/dist/magic-mirror.mcpb`

## Licence

MIT
