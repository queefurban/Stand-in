# Stand-In

Turns a VRM avatar into Jason or Lucia for GTA VI on VODKA. Pick a file, pick a character, press Convert, press Install, then press F2 in the game. Everything runs on your own PC and nothing is uploaded. Once a day it looks on GitHub for a newer version; you can turn that off in Settings.

It works with humanoid avatars of any kind: people, anthro and furry characters, with or without tail, ears and wings. In short:

**Add a VRM → pick Jason or Lucia → Convert → Install → F2 in the game.**

## Avatar Studio

Open Settings to choose System, Light, or Dark. UI theme does not change the avatar's lighting. Choose an avatar to compare Original + edits with Last conversion: the former previews supported material and visibility edits, while the latter keeps the last converted file unchanged. Compare with 100% normals temporarily shows the authored strength without changing your saved slider. A status beside each option explains whether it changes the live view, estimates the portrait framing, needs conversion, affects files, or needs verification in game. Library edits never install themselves.

### Expressions

Open Expressions on a loaded source avatar to audition only the authored poses and mapped appendages available on that rig. Talk is a sample, not phoneme recognition; closing the panel restores rest. Intensity levels here are temporary. Settings > Gameplay expression intensity instead configures all avatars for supported, hash-verified native builds, with the game closed and a backup before saving. It is not exact gameplay preview.

### Generic expression mapping

Stand-In recognizes valid VRM expressions and known VRChat, ARKit and Unified Expression roles across compatible rigs. Available poses and mapped chain counts depend on the actual source, and unsupported expressions stay disabled or clearly labeled. A validated user-local mapping may supply exact authored geometry-backed gestures for a particular source identity; mappings and private avatar files are not included. Multi-joint tail samples move along the actual chain, not just the root. The public native expression build has no experimental partner-body collision trial.

### Local 2.2.0 candidate: motion, weather and rig tools

**Preview without changing the game.** Choose an avatar and open **Motion test** in Original. Choose Walk, Run, Crouch, Sit or the silent Talk sample, adjust playback speed, or pause and use Full avatar to watch a tail or ears. Rest ends the sample. Separate wrist-wing rigs may stay spread in Original: this view does not simulate converted cloth or replay the game’s own animations. In **Weather & motion**, move Wet appearance and Breeze to compare the same avatar in the same light. A slider drag is one undo step. Nothing here changes an installed model.

**Make a setting stick.** Open **Gameplay preset** for the correct avatar and character. Override just the settings you want: wind and movement, its strength, rain response, expression gains, or lower-frequency decorative motion for distant companions. Save stores your choices in this avatar’s library entry. Apply is a separate action that needs a compatible mod and a closed game, VIper and launcher. If the model was installed manually, verify the displayed filename. Revert removes only this preset’s own settings. The new environment features are off by default. A regular converted avatar needs a complete matching wet-surface set: explicitly Convert and Install if the panel says it is missing. Never replace a hand-tuned model this way without its own verified backup.

**Rig mapping** shows what the source actually provides, including the joints in each spring chain. For supported VRM 0/1 sources you can select a joint or weighted face shape, save a mapping for these exact source bytes, and preview. Moods are preview poses; mouth-role changes can affect conversion. Saving a mapping never installs files. Convert when needed. A bare mesh with no matching bones or mouth shapes does not gain them automatically.

**In game:** opted-in exposed surfaces progress through three authored-roughness levels during rainy weather and dry gradually after shelter. Color, normal strength, glow and transparency are kept. Exposure is based on supported weather blends, interiors and vehicle state; individual roofs, puddles, swimming, mud, frost, and snow accumulation are not detected. Appearance can differ from Studio lighting. Compatible free spring bones respond to a weather-based gust estimate and movement, not the exact world wind vector. Uncertain/overdeep chains, held attachments and core body/face drivers are protected. Optional reduced-rate distant secondary motion does not reduce player, cinematic, primary-animation or cloth-collision cadence. A visible gameplay and performance test on your hardware is still needed.

### Undo and redo

Ctrl+Z undoes recent editor changes and Ctrl+Y or Ctrl+Shift+Z redoes them. A slider drag is one edit. You can also use Undo edit and Redo edit. History is limited to this session and the selected avatar; source uploads, conversions, installations, global game settings and camera/playback controls are separate and are not undoable here.

New conversions preserve authored opposing/hard normal groups that should not be welded together. Earlier converted files remain unchanged; an affected library item explains that conversion is outdated. Keep a backup before converting again. This does not repair cloth folds, clipping or existing baked geometry by itself.

The rest of this page is for when you need it.

- [What you need](#what-you-need)
- [Get your avatar as a VRM](#get-your-avatar-as-a-vrm)
- [Install Stand-In](#install-stand-in)
- [Convert and install an avatar](#convert-and-install-an-avatar)
- [Fix how it looks](#fix-how-it-looks)
- [Go back](#go-back)
- [Update](#update)
- [When something goes wrong](#when-something-goes-wrong)
- [Good to know](#good-to-know)

## What you need

| | |
|---|---|
| Windows 10 or 11 | |
| GTA VI on VODKA, with [VIper](https://viper-mods.com) (now called VIper Mod Manager) | Start the game once with VIper so its folders exist |
| The avatar mod | The version made for Stand-In. It has an installer of its own: run that first. Settings in Stand-In shows whether yours is new enough |
| [Blender](https://www.blender.org/download/) 4.2 or newer | Free, from blender.org or Steam. Stand-In uses it in the background, you never have to open it |
| About 1 GB of free space per avatar | |

Nothing else has to be installed.

## Get your avatar as a VRM

Stand-In reads `.vrm` files, version 0.x and 1.0. **An FBX has to be exported as a VRM first.** A VRM says which bone is the hand, the knee or the head, and an FBX doesn't.

**From VRoid Studio:** use its VRM export.

**From Unity, for example a VRChat avatar:**

1. Make a copy of your project and work in the copy.
2. Add [UniVRM](https://github.com/vrm-c/UniVRM/releases) to it. Its release page says which Unity versions it supports.
3. Click the avatar's FBX, open the **Rig** tab, and check that **Animation Type** is **Humanoid**. VRChat avatars already have this.
4. Put the avatar in the scene the way you want it: turn off clothes and props you don't want.
5. Select the avatar in the scene and choose **VRM1 > Export VRM 1.0…** in the menu bar. Fill in a name and an author, then export.
6. Only if you changed body sliders (blend shapes such as chest, hips or belly): a normal export forgets them. Tick **Freeze Mesh** and **Freeze Mesh Use Current Blend Shape Weight** on the export window's **ExportSettings** tab before you export.

What carries over:

| | |
|---|---|
| **Swinging hair, ears and tails** | You don't have to set anything up. If the VRM has spring bones, they are used. If not, Stand-In makes swing up from the bone names (`Tail`, `Ear_L`, `Hair_02`…). VRChat's PhysBones aren't part of a VRM. |
| **Face** | Blinking, brows, smile and mouth shapes are found by their usual names (ARKit, VRCFaceTracking, VRChat, VRoid, MMD). Leave the blend shapes in when you export. |
| **Textures** | Colour, normal and glow pictures. Poiyomi and other special shaders are exported with their colour picture only, see **Glow** below. |

**Glow (emission).** The export only keeps glow from materials that use Unity's **Standard** shader or **VRM10/MToon10**. To keep it, make a copy of the avatar and of its materials, set the copies to **Standard**, put the colour picture back in if it is gone, tick **Emission**, put the emission picture in and set its colour to white. Then export the copy.
You can also skip that and set the glow in Stand-In, under **Glow**: press **Add emission map** and pick the files (often called `…_Emission.png`, several at once). Stand-In guesses the material from the name, you confirm with **Use**. Or click a marking on the avatar and everything in that colour glows.

Only convert avatars that are yours or whose license allows changes.

## Install Stand-In

1. Unzip it into a folder of your choice, not into the game folder.
2. Double-click **Stand-In.cmd**. If Windows warns about it, choose **More info**, then **Run anyway**.
3. If the top right says the game folder wasn't found, open **Settings** and enter your game folder: the one that has `game_scarlett_master.exe` and `mods` in it. If you picked the folder in the mod's installer, Stand-In uses the same one by itself.

Your avatars and settings are kept in `Stand-In library` in your user folder, apart from the program.

## Convert and install an avatar

1. Drop the `.vrm` into the window.
2. Choose **Jason** or **Lucia**.
3. Untick parts you don't need. Click the model to hide a single piece.
4. Press **Convert**. It takes about half a minute to three minutes. Afterwards you see the model the game gets. **Walk** shows how it bends. Stand-In also checks the result against the rules of the avatar mod, so you hear about a problem here and not in the game.
5. Close the game, then press **Install**.
6. **Save your game before the first try.** Start the game, play as that character, and press **F2**.

## Fix how it looks

The start values suit most avatars. If something is off:

1. Pick what you see in the list **Something looks wrong in the game?**. It takes you to the right setting.
2. Change that one thing, press **Convert** again, then **Install**, and look again.

**Quick settings** has the few things most people change: quality, tail height, ears, wings, glow. Everything else is behind **Advanced settings**: every swinging piece on its own, hands, face, shine, pictures. Each section there shows how many settings you changed and can put them back.

| What you see | Where in Advanced settings | What to change |
|---|---|---|
| **Tail** sticks up or drags | Tail | Raise or lower. More **Weight** makes it hang, 0 lets it float |
| Tail swings too much or too little | Tail | Softness |
| **Ears** point the wrong way | Ears | Tilt |
| Ears or tail shouldn't react to the mood | Ears, Tail | Turn off **Show the mood** or **Wags when happy** |
| **Wings** too wide, too big, or in the way | Wings | Open or fold, Turn back, Size |
| Wing skin between arm and back folds badly | Wings | Turn off **Skin between arm and back hangs like cloth** |
| Phone or gun sinks into the **hand** | Body and hands | More **Palm room** |
| Gap between hand and phone | Body and hands | Less **Palm room**, or more **Thumb** |
| **Arms** tear away from the body | Body and hands | More **Shoulders** |
| An elbow, knee or the waist bends worse than in the original | Body and hands | Turn off **Smooth elbows, knees and waist** |
| A piece swings that shouldn't, or the other way round | Hair and swinging parts | Find it in the list and change what it counts as |
| **Face** moves too much or too little | Face | Strength |
| Eyes, leather or metal look dull, fur too shiny | Pictures | The shine menu next to each material |
| **Eyes** are covered, empty or one flat colour | Show or hide | A clear layer lies over them, and the game draws it solid. Stand-In leaves such layers out by itself. If one is left, click the eye on the model and hide the layer |
| Markings should glow | Glow | Click a marking on the avatar, or press Add emission map and pick the file |
| Looks blocky | Detail, Show or hide | **Full**, and raise the detail of that part |
| Frame rate drops | Detail | **Balanced** or **Light**, and 4096 pixel textures |
| Picture at the **character switch** is badly framed | Picture at the character switch | Zoom, Turn, Up or down, then **Take it again**. No new conversion needed |

## Go back

- **To the avatar from before:** press **Undo** next to the character's name at the top. The game has to be closed.
- **For a moment:** press **F2** in the game.

Stand-In never overwrites avatars that are already in the game folder. Every install gets file names of its own, and the mod's settings file is backed up each time.

## Update

**With one click:** when a newer version is out, Stand-In says so at the top. Close the game and VIper and press **Update**. It downloads the release from GitHub, checks it, puts in the program and the avatar mod, and starts again. If the new version doesn't start, the old one comes back by itself. Nothing is installed until you press the button, and Settings can turn the check off.

This works in the unpacked release, not in a copy of the source.

**By hand:** close Stand-In, unzip the new version, and start that one. Your avatars and settings are still there, and the old folder can go. If your old Stand-In folder has a `library` folder in it, move that one into the new folder first.

After an update an avatar can say that it was made with an earlier version. It keeps working. Convert and install it again to get the new features.

**The avatar mod:** run the installer of the newer version. Or, when the mod that came with Stand-In is newer than the one you have, **Settings** shows an **Update** button. Close the game first. The old file is backed up, and **Go back to the earlier mod** puts it back.

## When something goes wrong

| | |
|---|---|
| **"This file has a model but no VRM character data"** | It's a plain glTF. Export it as a VRM. |
| **"The VRM doesn't say which bones are…"** | In Unity, set the FBX's rig to Humanoid, assign those bones, and export again. |
| **Install is grey** | The line below the buttons says why. Usually the game is still running or only just closed. |
| **"Your avatar mod is too old"** | Update the mod, see above. |
| **The avatar doesn't show up** | Pick **The avatar doesn't show up** in the list **Something looks wrong in the game?**. Stand-In reads the avatar mod's log and says what happened. The usual reasons: the game wasn't restarted after Install, you are playing the other character, or they wear an outfit the mod can't use. The default outfit always works. |
| **"The game would keep the original character with this one"** | It was made by an earlier version. Press **Convert** again, then **Install**. |
| **"The finished model failed its own check"** | The avatar would not have shown up in the game, so nothing was changed. Please report it with the text of the message. |
| **Hair or a skirt doesn't move** | The bones have names that say nothing. Set them to **Hair or cloth** in the list of swinging pieces. |
| **The converter gives up** | The full story is in `Stand-In library\<avatar>\build\<character>.new\log.txt`. Please attach that file when you report a problem. It contains the names of the avatar's parts, and can contain folder names from your PC. |

## Good to know

- Fingers, face, tail and wings only move with the mod version made for Stand-In.
- The original shows for a moment when you change clothes. That is normal.
- The game draws nothing see-through on an avatar: glasses, visors and gems come out solid.
- Tails and wings know the ground and the avatar's own body, but not furniture.
- Avatars with more than about 130,000 triangles get simplified to what the game can hold. With many loose pieces, such as hair cards or fur, it can start earlier.
- Tails of more than 2 metres bend a little less, because the game only lets a point move 4 metres.
- Objects that hang loose in the scene and aren't attached to a bone are left out.

Three.js, which draws the 3D view, is under the MIT license (`ui/vendor/three-LICENSE.txt`).
