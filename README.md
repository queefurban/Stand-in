# Stand-In

Play GTA VI with your own avatar as Jason or Lucia. Stand-In turns a VRM file into a character the game can use: with fingers, face, swinging ears and tails, and wings that hang. Everything runs on your own PC and nothing is uploaded. Once a day it looks on GitHub for a newer version; you can turn that off in Settings.

**New in 2.5.0: fur.** A coat of up to 296,000 real hairs for any furry avatar, in its own colours and glow. It moves with the body, Jason and Lucia can both have one, and you see it on the 3D model while you change it. Convert and Install existing avatars once more to add it.

It's made for humanoid avatars of any kind, furry ones above all, the way people have them for VRChat.

![Avatar Studio with a synthetic test model](docs/standin.png)

**[Download the newest version](../../releases/latest)** (the file called `Stand-In-….zip`), unpack it, and open **Setup guide.html**. It has every step with pictures.

## What you need

- GTA VI, Xbox version 1.0.2.1, already running with VODKA or vodka-rdna. Another launcher may work if VIper can load into it, but none has been tested
- [VIper](https://viper-mods.com), which loads the mod
- [Blender](https://www.blender.org/download/) 4.2 or newer. It works in the background, you never have to open it
- Your avatar as a `.vrm` file. How to get one from Unity: [stand-in/README.md](stand-in/README.md#get-your-avatar-as-a-vrm)
- Windows 10 or 11

## How it goes

1. Start **1 Install the avatar mod** and press Install. Files that are there already are backed up first.
2. Start **2 Open Stand-In** and drop your `.vrm` in.
3. Pick **Jason** or **Lucia**. For fur, open **Fur** under Looks and move the slider. Then press **Convert**, then **Install**.
4. Start the game, save, and press **F2**.

Both steps have an **Undo**.

**Game not found, or another launcher?** Press **Choose game folder** in the installer and pick the folder that has `game_scarlett_master.exe` in it. In VIper, turn on your launcher under **Your runtimes**. The setup guide has the details under "Pick the game folder yourself".

## Good to know

- This is an early version that has only run on a few PCs. **Copy your saves first.** A mod like this can crash the game.
- A full coat of fur costs frame rate. If the game gets too slow, use fewer hairs.
- Story mode only. Don't go online with mods.
- The avatar needs the character's default outfit.
- Nothing see-through is drawn on an avatar: glasses come out solid.
- Only use avatars that are yours, or whose license allows changes.
- No game files are in here. The two files in `stand-in/engine/skeletons` hold joint positions measured in the running game.

## Something doesn't work

The guide has a list of what you might see and what to do. If that doesn't help, start **3 Report a problem** right afterwards and [open an issue](../../issues/new/choose). Look through the zip before you attach it: everybody can see it.

## What is in this repository

| Folder | What |
|---|---|
| `stand-in` | The app: a small local server in Python, the window, and the converter that runs in Blender |
| `avatar-mod` | The installer, the settings, and in `source` the source of the mod itself. `BUILD.md` says how to build it |
| `fur` | The source of the programs that make and draw the fur. `BUILD.md` says how to build them. The finished ones are in `stand-in/engine/coat` |
| `release-files` | The files that lie on top in the download |
| `docs` | The setup guide and its pictures |

Tests: `stand-in/tests`. The first line of each file says how to start it.

Made with AI. My part of this, the app and the changes to the mod, was vibe coded with Claude: I decided what it should do and tested it in the game, and the AI wrote the code. It has automated tests, but no experienced programmer has reviewed it. The mod builds on Model Replacement and VIper, which were written by other people.

Stand-In is free. If you like it and want to support my work, you can [buy me a coffee on Ko-fi](https://ko-fi.com/queefurban).

## Licenses

Stand-In is under GPL-3.0-or-later, see `LICENSE`.

The avatar mod is a modified [Model Replacement](https://github.com/viper-mods/mod-model-replacement) (LGPL-2.1-or-later) with parts of [VIper](https://github.com/viper-community/viper) (GPL-3.0-or-later), and is passed on under GPL-3.0-or-later. It also builds on Holo Player Skin. The fur is drawn by a changed [Modmee Character Editor](https://github.com/Modmee/modmee-character-editor) (GPL-3.0-or-later) that [VISE](https://github.com/letilav0/VISE) (MIT) loads, and made with [OpenRage](https://github.com/ragetools/openrage) and [vicerpf](https://github.com/0x000NULL/vicerpf) (both MIT); see `stand-in/licenses`. The 3D view uses [three.js](https://threejs.org) (MIT), the mod's menu the DejaVu fonts.

Not made by, or connected to, Rockstar Games, Take-Two, VODKA, or the VIper, VISE and Modmee teams. Please don't report problems with this mod to them.
