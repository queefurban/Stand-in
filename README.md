# Stand-In

**Play GTA VI as your own avatar, with real fur.**

Stand-In turns a VRM avatar into Jason or Lucia. It's made for humanoid avatars of any kind, furry ones above all, the way people have them for VRChat.

### [Download the newest version](../../releases/latest)

Get the file called `Stand-In-….zip`, unpack it, and open **Setup guide.html**. It has every step with pictures.

![A fruit bat avatar with fur on a balcony above the city, in the game](docs/hero.jpg)

| Up close | Wet | In a storm |
|:---:|:---:|:---:|
| <img src="docs/close.jpg" width="260" alt="Close-up of the fur on the face and ears"> | <img src="docs/wet.jpg" width="260" alt="The same avatar with wet, dark fur at a pool"> | <img src="docs/storm.webp" width="260" alt="Moving picture: fur and wings in a storm"> |

All of these are from the game. The avatar was made with Stand-In and is not part of the download.

## What it does

**Fur**
- Up to **296,000 real hairs** in your avatar's own colours and glow. Jason and Lucia can both have a full coat at the same time.
- It follows the whole body, moves in the wind, and gets dark, flat and shiny when it's wet.
- Stand-In finds the furry parts by itself. You can correct the list, and set length, thickness, darker roots and a neck ruff.

**Everything else**
- The avatar keeps its full detail and moves like the character: fingers, face, mouth, blinking and breathing.
- Ears and tail swing and show a mood. Wings hang and fold.
- Glowing markings from your avatar glow in the game too.
- Head hidden in first person, and your avatar's face in the character switch.

**You see it before you play**

![The Stand-In window: the avatar with fur in the 3D view, the fur settings beside it](docs/app.jpg)

The 3D view shows the fur and most other settings while you change them. Everything runs on your own PC and nothing is uploaded. Once a day Stand-In looks on GitHub for a newer version and offers an **Update** button; you can turn that off in Settings.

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

Converting with fur takes two to four minutes. The mod and every avatar have an **Undo**.

| Key in the game | What it does |
|---|---|
| **F2** | Avatars on and off |
| **F3** | Fur off and on, for the character you play |
| **Shift+F3** | Car pose: tail to the side, wings folded in |
| **F5** | The mod's menu |

**Game not found, or another launcher?** Press **Choose game folder** in the installer and pick the folder that has `game_scarlett_master.exe` in it. In VIper, turn on your launcher under **Your runtimes**. The setup guide has the details under "Pick the game folder yourself".

## Good to know

- This is an early version that has only run on a few PCs. **Copy your saves first.** A mod like this can crash the game.
- A full coat of fur costs frame rate. If the game gets too slow, use fewer hairs.
- Fur takes a few seconds longer than the avatar. After starting the game, the character you don't play has none until you have switched once.
- Story mode only. Don't go online with mods.
- The avatar needs the character's default outfit.
- Nothing see-through is drawn on an avatar: glasses come out solid.
- Only use avatars that are yours, or whose license allows changes.
- No game files are in here. The two files in `stand-in/engine/skeletons` hold joint positions measured in the running game.

## Something doesn't work

The guide has a list of what you might see and what to do. If that doesn't help, start **3 Report a problem** right afterwards and [open an issue](../../issues/new/choose). Update first: your problem may be fixed already. Look through the zip before you attach it: everybody can see it.

## What is in this repository

| Folder | What |
|---|---|
| `stand-in` | The app: a small local server in Python, the window, and the converter that runs in Blender |
| `avatar-mod` | The installer, the settings, and in `source` the source of the mod itself. `BUILD.md` says how to build it |
| `fur` | The source of the programs that make and draw the fur. `BUILD.md` says how to build them. The finished ones are in `stand-in/engine/coat` |
| `release-files` | The files that lie on top in the download |
| `docs` | The setup guide, and the pictures on this page |

Tests: `stand-in/tests`. The first line of each file says how to start it.

Made with AI. My part of this, the app and the changes to the mod, was vibe coded with Claude: I decided what it should do and tested it in the game, and the AI wrote the code. It has automated tests, but no experienced programmer has reviewed it. The mod builds on Model Replacement and VIper, which were written by other people.

Stand-In is free. If you like it and want to support my work, you can [buy me a coffee on Ko-fi](https://ko-fi.com/queefurban).

## Licenses

Stand-In is under GPL-3.0-or-later, see `LICENSE`.

The avatar mod is a modified [Model Replacement](https://github.com/viper-mods/mod-model-replacement) (LGPL-2.1-or-later) with parts of [VIper](https://github.com/viper-community/viper) (GPL-3.0-or-later), and is passed on under GPL-3.0-or-later. It also builds on Holo Player Skin. The fur is drawn by a changed [Modmee Character Editor](https://github.com/Modmee/modmee-character-editor) (GPL-3.0-or-later) that [VISE](https://github.com/letilav0/VISE) (MIT) loads, and made with [OpenRage](https://github.com/ragetools/openrage) and [vicerpf](https://github.com/0x000NULL/vicerpf) (both MIT); see `stand-in/licenses`. The 3D view uses [three.js](https://threejs.org) (MIT), the mod's menu the DejaVu fonts.

Not made by, or connected to, Rockstar Games, Take-Two, VODKA, or the VIper, VISE and Modmee teams. Please don't report problems with this mod to them.
