# Drawer on the Mac: start file

**For the user:** upload this file in a **local** Claude Code chat on the Mac and send: *"Read this file and get Drawer running on this Mac."*

**For Claude:** everything below is for you. It was written on 24 December 2026 by the Claude chat on the user's Windows PC that built Drawer. The Windows app is finished up to stage 7 and works. Your job is the Mac version of the same code.

---

## 1. What Drawer is

A plain, very fast drawing app in Rust (winit, wgpu, egui) for Windows and Mac, from one code. Layers, four brushes and own brushes, selections, fill, move, basic photo tools, `.drawer` files, PNG export.

**Speed is the reason it exists.** The goal is 180 pictures a second, 160 at the least. On a Mac screen of 60 Hz no more than 60 can be seen, so there the lag from hand to screen matters, and tests without a window show how much room is left.

**Since 24 December 2026 it runs on a Mac too** (M1, macOS 26), and sections 3 to 6 are done. They stay here because they say why things are as they are. How the Mac does it now is under "What is different on a Mac" further down. Never tried so far: a real pen on the Mac, real fingers on a trackpad, and a photo or raw file that came out of a camera.

## 2. How to work with this user

- Short replies in plain English. Lead with the answer. No enthusiasm. Push back when they are wrong.
- Say honestly what works, what doesn't and what you didn't test. Look at the running app before you say that something works.
- Small, useful things before difficult ones that are rarely used.
- They often want to hear what comes next before you start it. Do what this file says, then stop and tell them.
- `sudo` does not work from Claude Code. Print the command for them to run in their own terminal.
- Heavy work has frozen their computers before. The Mac should be an M1 MacBook Air with 8 GB of memory (check it): use at most half the cores (`jobs = 4` is already in `.cargo/config.toml`), look at the free memory before a build, and use `-j 2` if it is tight.
- Ask before you install anything, and list what it is and how big.

## 3. First steps

1. **Check that this is the Mac** (`uname -sm` should say `Darwin arm64`). If you are in a cloud session, stop and say so.
2. **See what is there:** `sw_vers`, memory, free disk space, `xcode-select -p`, `git --version`, `gh auth status`, `rustup --version`, `cargo --version`.
3. **Ask once for everything that is missing**, then install after a yes:
   - Apple's Command Line Tools: `xcode-select --install`. A window opens that the user has to accept. All of Xcode is not needed.
   - Rust, only from `https://rustup.rs`, with `--profile minimal`. The code asks for version 1.100.1 by itself (`rust-toolchain.toml`).
   - GitHub's `gh`, if it is not there. Only needed later, for uploading.
4. **Get the code.** It is public, so getting it needs no sign-in: `https://github.com/GandalfGiggles/Drawer`. Only uploading does: for that the user signs in themselves as `GandalfGiggles`, with `gh auth login`. Never ask for a password or a token in the chat.
   ```
   git clone https://github.com/GandalfGiggles/Drawer.git ~/Drawer/code
   cd ~/Drawer/code
   git switch -c mac
   ```
   If `~/Drawer` already exists, look inside before you touch it. If the home folder's Desktop or Documents are in iCloud, keep out of them: a build writes thousands of files.
5. **Build and test**, before you change anything:
   ```
   export CARGO_TARGET_DIR=~/Drawer/build
   cargo test --release --workspace --locked
   cargo clippy --release --workspace --all-targets --locked -- -D warnings
   cargo build --release --locked -p app
   ```
   On the PC 173 tests pass, 7 are ignored on purpose, and Clippy finds nothing. A few tests exist only on Windows, so the Mac has slightly fewer. The first build takes some minutes. The app tests draw on the graphics chip without a window.
6. **Look at it without a window:** `~/Drawer/build/release/Drawer --demo ~/Drawer/demo.png`, then open the picture. After that open the real window and draw with the mouse.

## 4. What the Mac needs, in this order

| | What | What I know |
|---|---|---|
| 1 | It builds, all tests pass, one can draw, save and reopen | The code for one system only is in `crates/app/src/platform.rs`, and the folder for settings in `home.rs`. Two libraries only for Windows are already kept apart |
| 2 | A real `Drawer.app` | Nothing makes one yet. Write `scripts/build-mac.sh`: `Info.plist`, `.icns` from the "Dih" icon, `codesign -s -` for this Mac. The biggest picture inside of `crates/app/icon.ico` is 256 px; `scripts/icon.ps1` says exactly how it is drawn, so draw 512 and 1024 px in the same way. **No installer**, the user likes it portable |
| 3 | Pen pressure | See section 5 |
| 4 | Trackpad | Two fingers now zoom, because `window.rs` treats them like a wheel (`MouseScrollDelta::PixelDelta`). On a Mac they should move the drawing, pinching should zoom and turning two fingers should turn it. winit has `WindowEvent::PinchGesture` and `RotationGesture`; Drawer does not use them yet. A mouse wheel must go on zooming |
| 5 | Opening files | On Windows a file to open comes on the command line. A Mac sends it to the app instead (`application:openURLs:`). The documentation of winit's `platform::macos` shows how to receive it. The file type goes into `Info.plist` |
| 6 | Licences | `crates/app/licences.txt` is made for the libraries of Windows. The Mac has others (objc2, block2, core-foundation, dispatch and more). It needs a list of its own, chosen by `cfg`. `scripts/licences.ps1` shows the rules; it needs PowerShell and MinGW, so write the Mac one as a shell or Python script |
| 7 | Checks | `Cmd` shortcuts, Retina, a second screen, full screen, all dialogs, dropping a picture into the window, a `.drawer` file from the PC, autosave after a crash |
| 8 | Speed | See section 6 |

The Mac menu bar can stay as simple as winit makes it. But `Cmd+Q` in it ends the app at once, without telling the window (`terminate:` in `menu.rs` of winit), so Drawer would not ask about unsaved work. Fix that together with point 1: nobody may lose a drawing by it.

**Where things are kept:** on Windows in `Drawer data` beside the program, because the user wants everything portable. On the Mac the code uses `~/Library/Application Support/Drawer`. A folder beside `Drawer.app` would be possible too, but macOS can run a downloaded app from a hidden, read-only place until it is moved, and then that fails. Leave it as it is, tell the user, and let them choose.

## 5. Pen pressure on the Mac

- The user has a Wacom CTL-472, a Veikk Voila L and an XP-Pen Deco 01 V2. The CTL-472 is the one that works on the PC.
- **OpenTabletDriver only. They dislike the makers' own drivers: never suggest them.** Its pages say that pressure on the Mac is built in since version 0.6.5, so no VMulti and no plugin should be needed. There is a version for Apple chips. It needs permissions in System Settings > Privacy & Security, which only the user can give.
- winit does not pass pressure on. Take it from the events of the Mac itself: `NSEvent::addLocalMonitorForEventsMatchingMask_handler` (in `objc2-app-kit`, the same version that winit uses, 0.2) for mouse down, dragged, up, moved, tablet point and proximity. Use `pressure` and `tilt` only if the event comes from a tablet (`subtype`), because a trackpad reports pressure too.
- Give the result to `Tablet` in `platform.rs` as `PenNews`, as the Windows part does. Everything behind that (brushes, pressure setting, tests) is done. Then the pen must not count as a mouse as well: on Windows its messages are kept from winit.
- `PenNews::At` wants pixels of the whole desktop with y going down. A Mac counts in points with y going up.
- macOS joins mouse events together. Look at `NSEvent.setMouseCoalescingEnabled(false)`, so that fast curves keep all their points.
- On the PC the pressure did not arrive for a long time because of settings in OpenTabletDriver, not because of Drawer. So first write down what arrives, then change code.

## 6. Speed

Without a window, 5 seconds for each:
```
~/Drawer/build/release/Drawer --no-window 2560x1600 --speed-test ~/Drawer/speed.txt --seconds 5 --brush 50 --fps 180
```
Try `--brush` 50, 200 and 1000, `--unlimited`, `--layers 20`, `--move` and `--adjust` (these two with `--layers 3`). In a real window: the same without `--no-window`; it draws by itself and does not move the mouse.

Also run the brush trial once: `cargo run --release --locked -p marks`. The brushes are drawn on the processor because of numbers measured on the PC, and **this Mac is the first computer with built-in graphics that Drawer can be tried on**. The user's rule: *"Drawer has to run well on BOTH kinds of PC"*, and the weaker one decides. Report the numbers, but don't build a second way of drawing without asking.

To compare, the PC (Ryzen 7 5800H, RTX 3060, 3840×2160): 180 fps with 50 and 200 px, about 180 with 1000 px on one layer, 145 with 1000 px over 20 full layers.

## 7. Rules

- **The Windows version must stay as it is.** Mac-only code goes behind `cfg(target_os = "macos")`, best in `platform.rs`. Pictures and files must be the same on both.
- `crates/project/tests/format-1.drawer` and `format-2.drawer` have to open for ever. If the file format has to change, ask first.
- Only libraries that allow paid apps: MIT, Apache, BSD, zlib, public domain and the like. Never GPL.
- **No smoothing and no stabiliser of any kind.** The user wants the imperfections of their hand.
- Mac work goes on the branch `mac`, with a commit at each point that works. Ask the user before the first push. Don't push to `main`. The repository is public: put nothing private into it. The Windows chat brings `mac` into `main` after it has tested it there.
- `PROGRESS.md` and the first plan are only on the PC. Keep your own notes in `~/Drawer/PROGRESS-MAC.md`: what works, what is next, measured speeds, decisions, known problems. If something has to change on Windows too, write it there.
- Not built here, and only when the user asks: stage 8, the tip pictures from `.abr` brushes.

**Taken out by the user, don't build and don't offer again:** installers, `.sut` brushes, PSD import and export, warp, text, perspective guides, wet paint of any kind (dilution, watercolor, pastel, mixing), healing and smart selections. Simple digital brushes are what they want.

## 8. When you are done

Tell the user in a few lines what works, what doesn't, what you could not test, and the speeds. Show one picture of the running app. Then ask whether you may push the branch `mac`.

---

# From the notes of the PC

Paths with `\` are inside of `crates\` in the repository unless they say otherwise. Scripts ending in `.ps1` are for Windows only.

## How it is built

| Part (`code\crates`) | Job |
|---|---|
| `canvas` | The drawing: layers of 128×128 tiles, undo, the view |
| `input` | Points of the hand, pressure made up from speed |
| `brush` | Marks along the exact line of the hand, and the four kinds of brush and the eraser on the tiles |
| `project` | `.drawer` files |
| `render` | The graphics chip, the frame rate, the meter |
| `app` | The window, the panels and the threads (`shared.rs` explains them) |

- Five threads: window (only passes on what the hand does), painter (with up to 4 helpers), panels, display, files. A slow panel or disk never delays a line.
- A `.drawer` file is an SQLite database: layers, tiles, a small preview, view and brush. The first save writes a new file and renames it; later ones change only the tiles that changed, in one step that either happens fully or not at all.
- If somebody else has changed the file since it was opened, such as on the other computer, nothing is lost: the drawing gets the file, and the other version stays beside it as `cat (other version).drawer`. A message says so. The file knows it by two made-up numbers: one for the file, and one that every save makes anew.
- Autosave: every 15 seconds, if something is unsaved and new, into `Drawer data\recovery` beside `Drawer.exe` (Mac: `~/Library/Application Support/Drawer/recovery`), never into the user's file. The recovery file goes away as soon as the drawing is saved or closed on purpose. After a crash the next Drawer asks: Restore, Not now (asks again next time), Delete it. The copy of the crash is deleted only once the restored drawing is on the screen and in an autosave of its own; until then something else could be drawn, asked or closed. Each running Drawer holds a lock file, so two at once don't take each other's work.
- **The file format is 2** since stage 5 (opacity, blend mode, visibility and lock of layers). Files of format 1 open and become format 2 at the next save; an older Drawer refuses format 2 politely.
- Layers: the layers below and above the active one are flattened once per tile (`canvas\src\flat.rs`) and used again while drawing, so many layers cost little. Blend modes are only Normal, Multiply and Screen, because this works exactly only for them.
- Something that is moved is shown by the graphics chip (`render\src\sheet.wgsl`); the drawing does not change until it lands, then the processor calculates it (`canvas\src\lift.rs`). Whole moves, flips and quarter turns are exact. While it is lifted and when it lands, the screen waits for all tiles, so nothing flickers.
- Everything but strokes is in `app\src\edit.rs`. Selections can be undone but are not in the file.
- Photos: `project\src\picture.rs` reads PNG, JPEG, WebP and BMP (libraries `image` and `moxcms`), turns them as the camera says, and changes the strong colors of phones to the usual ones. On a Mac the system reads what these libraries can't, such as HEIC, TIFF and the raw files of cameras (`project\src\mac_picture.rs`). A photo becomes a drawing without a file, so saving asks for a name and never touches the photo. Export writes PNG with the paper, PNG without it, and JPEG (`project\src\export.rs`).
- Crop and resize are in `canvas\src\size.rs`. An undo step with another size keeps all tiles of the drawing there was, and the next save writes a new file, because every tile has another place.
- Copies are made in `canvas\src\copied.rs`. On a Mac other programs get them as a PNG, and Drawer takes pictures and files from others (`app\src\clipboard.rs`). On Windows it works only inside of Drawer so far. What is pasted is a new layer that can be moved at once.
- Colors: the calculation is in `canvas\src\adjust.rs`, and once more in `sheet.wgsl` for the picture while the sliders move. **Change both together**; a test compares them (`new_colors_look_the_same_before_and_after`).
- Another tool keeps new colors and a moved piece, but only `Enter` or Done crops.
- egui: never ask one thing inside of `ui.data_mut`, it waits for itself. And a slider says `changed` for mere rounding.
- Kind and opacity of the brush are extra rows in the file. Each brush, and each as an eraser, remembers its size and opacity until Drawer closes; the file keeps only the brush in use.
- Look at all brushes: `DRAWER_SAMPLES=picture.png cargo test --release -p app -- --ignored brush_samples`.
- The pen: `app\src\platform.rs` takes the pointer messages of Windows before winit does, because winit makes fingers of pens and gives old places the newest pressure. Every place since the last message is used, without the guesses of Windows. A Mac does it another way, see below.
- Own brushes: `brush\src\own.rs` draws them, `app\src\maker.rs` is the panel, `app\src\shelf.rs` the files. Each brush is a text file in `brushes` beside the `recovery` folder and can be copied to another computer. Changes are kept by themselves, at most 15 seconds later and when Drawer closes. A drawing only remembers the number of the brush (`brush_own`), not the brush. Without it, ink is chosen.
- Marks of an own brush add up to the tone of the tip but never further, so grain and soft edges stay. Own tips are 256 x 256 pixels, so they get soft when a brush is much bigger than that.
- `settings.txt` beside the `recovery` folder keeps the frame rate, "thinner when quick", the pen setting, whether the color panel is open, and the last 14 colors that something was painted with.
- The color panel is `app\src\colors.rs`.
- `code\crates\project\tests\format-1.drawer` and `format-2.drawer` are files of these formats. **They have to open for ever.** If the format changes, add a new sample and keep the old one.
- `app\src\home.rs` finds the folder for all of this. If there is no `Drawer data` yet, it makes one with a copy of what is in `%LOCALAPPDATA%\Drawer`, where everything was until stage 6; the old folder stays. Where nothing can be written beside the program, the old place is used.
- The icon: `scripts\icon.ps1` draws it from circles and lines (no font), `app\build.rs` puts it into the program with the library `winresource`, which works with both toolchains. For the Mac `scripts/icon-mac.py` draws the same "Dih" at every size, as a rounded sheet with a margin, into `app\icon.icns`. Run it again if `icon.ps1` changes.
- The licences: `scripts\licences.ps1` collects them into `app\licences.txt`, which is inside of the program. **Run it after every change of libraries**; `build.ps1 -Check` fails otherwise. The Mac program has its own list, `app\licences-mac.txt`, from `scripts/licences-mac.py`; `build-mac.sh --check` fails if that one is old.
- On the Mac `scripts/build-mac.sh` makes `Drawer.app` in `Drawer/app` (`--check`, `--run`, `--into FOLDER`). No installer. It has no Apple certificate, only the ad-hoc signature that is needed to run it.
- The keys are all in `app\src\keys.rs`, what differs on Windows in `app\src\platform.rs`.

## What is different on a Mac

- `app/src/mac.rs` talks to AppKit, and `platform.rs` is the only door to it. The rest of the code asks for `target_os` only where a sentence or a small number differs.
- The pen: OpenTabletDriver sends a mouse there, whose events also say how hard the pen presses, how it leans and which end it is. `watch_pens` keeps that for each event right before winit gets it, so the places come from winit as for a mouse. A side button of the pen does not end a line.
- The trackpad: two fingers move the drawing, pinching zooms and turning two fingers turns it, all around the pointer. A wheel still zooms: `Scrolling::is_wheel` tells them apart.
- `Cmd+Q`, "Quit" in the Dock and logging out ask about unsaved work. If the system insists, the work is rescued for the next start.
- A drawing that gets another name or folder in Finder while it is open stays the same drawing: the next save goes to where it is now (`project/src/moved.rs`).
- Finder opens files with `Drawer.app`, also while it runs already. They come through the delegate of winit, which gets two more methods (`listen`).
- macOS asks once for each folder like Documents or Desktop whether Drawer may use it, and again after each new build, because its signature is only ad hoc. After "Don't Allow" saving fails there, with a message.
- winit has to wait for the main thread for nearly everything about a window. So no other thread asks the window anything, or closing could hang.
- The window waits unseen for its first picture. It comes back where it was, and never bigger than the screen.
- Nobody sees a window that is hidden or covered, and the Mac gives no pictures for it. Drawer rests then.
- The threads that draw say that they are urgent (`hurry`), so a busy Mac does not make lines late.
- Letters that the fonts inside Drawer lack, such as those of Hindi and Chinese, come from the fonts of the Mac (`mac_letters.rs`).
- Photos of an iPhone, TIFF, GIF and the raw files of cameras are read by the Mac (`project/src/mac_picture.rs`).

## Controls

`Alt` is the Option key.

| | |
|---|---|
| Draw | left button |
| A straight line | hold `Shift` and click: from the end of the last line to where the button comes up. `Esc` cancels while it is held |
| Brushes: ink, soft, textured, pencil | `1` `2` `3` `4` |
| Eraser, and back | `E`. It erases with the brush you had |
| Back to the brush | `B` |
| The own brush used last | `5`, all of them with "My brushes" |
| The panel for the color | click on the color in the bar at the top |
| Back to the color before | `X`. Two colors can take turns |
| Take a color from the drawing | `I` and click, or hold `Alt` and click or drag |
| Fill, wand (one color) | `G`, `W` |
| Select a box, or around something | `M`, `L`. `Shift` adds, `Alt` takes away |
| Select all / nothing / the opposite | `Cmd+A` / `Cmd+D` / `Cmd+Shift+I` |
| Select what is painted on the layer, or move or soften the edge | "Selection" in the bar at the top |
| Clear what is selected | `Delete` |
| Copy / as it is seen / cut / paste | `Cmd+C` / `Cmd+Shift+C` / `Cmd+X` / `Cmd+V`. What is selected of the layer, or all of it. `Cmd+Shift+C` takes all layers together with the paper |
| Move, scale, turn | `V` or `Cmd+T`. `Enter` is done, `Esc` cancels, `Shift` changes the shape or turns in steps of 15°. Arrow keys move it by a pixel, with `Shift` by ten |
| Brightness and colors | `Cmd+U`. Of the layer, or of what is selected on it |
| Crop | `C`, drag a box or a handle, then `Enter`. It begins at the selection |
| Resize the drawing | `Cmd+Alt+I` |
| Turn or flip the whole drawing | "Picture" in the bar at the top |
| Add a picture as a layer | `Cmd+Shift+O`, or drop the file into the window. In a new, empty drawing it opens as its own |
| New layer / copy of the layer | `Cmd+Shift+N` / `Cmd+J` |
| Export again / export as | `Cmd+E` / `Cmd+Shift+E` |
| Zoom at the pointer | wheel, `Cmd` `+` and `-` |
| Turn | `Shift` + wheel, or hold `R` and drag |
| Move | hold `Space` and drag, or drag with the middle button |
| On the trackpad of a Mac | two fingers move, pinching zooms, turning turns, a double tap with two fingers shows the whole drawing or 100% |
| Whole drawing / 100% | `Cmd+0` / `Cmd+1` |
| See it as in a mirror | `H`, or "Mirror". Only the view is mirrored, never the drawing |
| Only the drawing, without bars and panels | `Tab`, and once more to have them back |
| Brush size | `[` and `]` |
| Undo / redo | `Cmd+Z` / `Cmd+Shift+Z` or `Cmd+Y` |
| Save / as / numbered copy | `Cmd+S` / `Cmd+Shift+S` / `Cmd+Alt+S` |
| Open / new | `Cmd+O` / `Cmd+N` |

## Known problems

- Ink of 1000 px over 20 full layers: about 145 fps on a busy PC.
- Soft and textured brushes of 1000 px reach about 160 to 175 fps at 4K, ink of 2000 px about 150. The goal is 180.
- The first save of a big painted drawing takes longer than the goal of 1 second.
- Resizing is refused if all layers together would need more than 2 GB.
- Drawer has no TIFF, no HEIC (many iPhone photos) and no camera RAW. On a Mac it opens them.
- A crash can lose the last 15 seconds.
- Damaged pixels inside a file are not noticed, because there is no checksum. Damaged structure is refused with a message.
- On a trackpad of a Windows computer two fingers zoom instead of moving the drawing.
- A finger on a touch screen does not draw.
- The program is not signed, so Windows can warn about an unknown publisher on another PC, and another Mac will not open `Drawer.app` with a double click if it was downloaded.
- Names with several words in Arabic or Hebrew show the words in the wrong order, and emojis are boxes. On Windows all letters but those of Europe are boxes.
- A layer or color change over a full 4000 × 4000 layer begins with one late picture (about 0.07 seconds on an M1).
