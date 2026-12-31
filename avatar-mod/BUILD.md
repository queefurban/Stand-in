# Building this avatar mod

This is the source of the file `viper_model_replacement.dll` in version 2.4.0.

It is a modified [Model Replacement](https://github.com/viper-mods/mod-model-replacement) 0.3.22 (from commit ffcca3582d549251e54060eb5b763c63709986f3) with the needed parts of [VIper](https://github.com/viper-community/viper) (from commit b871b44ae27c0c0a2e2ed24bb65849f8659314b4), and builds on Holo Player Skin. Changed in December 2026: own meshes for both characters at once, full detail, swinging parts with weight, cloth, fingers, face, ears and tail with mood, glow, compressed pictures, portraits, and many fixes. The main files are `holo-sdk/crates/viper/src/native_mesh.rs` and `model/src/lib.rs`.

Windows x64, stable Rust with the MSVC target, Visual Studio 2022 C++ build tools and the Windows SDK:

Open a fresh PowerShell in the folder containing `model` and `holo-sdk` (avoid carrying temporary build flags into unrelated projects). With the locked crates already available, use:

```powershell
$src = (Resolve-Path -LiteralPath ".").Path
$env:CARGO_TARGET_DIR = Join-Path $src "target"
$env:CARGO_ENCODED_RUSTFLAGS = [string]::Join([char]31, @(
  "-C", "link-arg=/NOENTRY", "-C", "link-arg=/NODEFAULTLIB", "-C", "link-arg=/DYNAMICBASE",
  "--remap-path-prefix=$src=standin", "--remap-path-prefix=$HOME=home",
  "--remap-path-prefix=$($HOME.Replace('\', '/'))=home"
))
Set-Location -LiteralPath (Join-Path $src "model")
cargo build --release --locked --offline
```

For a fresh Cargo cache, omit `--offline` to fetch the dependencies in the supplied lockfile first. Compatible Rust versions can produce a different binary digest. A custom native build is not automatically trusted by the app's hash-verified gameplay controls. See the matching release notes for the official artifact digest.

This build includes generic authored normal-group continuity and optional authored face/mood controls, not experimental private wing contact or held-attachment code. The verified optimized build was made with rustc 1.100.1 and cargo 1.100.1, release mode, locked dependencies. Keep the required target linker flags (/NOENTRY, /NODEFAULTLIB, /DYNAMICBASE); remap compiler home and source prefixes to avoid embedding local personal paths.

The result is `target\x86_64-pc-windows-msvc\release\viper_model_replacement.dll`. Cargo downloads the two small libraries named in `Cargo.lock`.

Model Replacement is under LGPL-2.1-or-later, VIper under GPL-3.0-or-later. The finished file contains both, so it is passed on under GPL-3.0-or-later. The licenses are in `model/LICENSE` and `holo-sdk/LICENSE`, the one of the DejaVu fonts in `holo-sdk/crates/viper/menu`.

This standalone source includes bounded, opt-in per-avatar motion and local rain/roughness response. Default behavior remains unchanged. Compile with the same Windows x64 target, required no-entrypoint linker flags, locked dependencies and path remapping.
