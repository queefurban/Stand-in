# Building the fur's programs

Windows x64, Visual Studio with the C++ build tools and CMake. Everything here is GPL-3.0-or-later unless its folder says otherwise.

## drawing-module: modmee_core.dll

A changed [Modmee Character Editor](https://github.com/Modmee/modmee-character-editor) 0.43.8. Its licenses and credits are in `drawing-module/licenses`. Changed in December 2026: it reads the coat of a Stand-In avatar, moves its hairs with the avatar's skin, and puts it on by itself for Jason and Lucia. In an x64 developer prompt:

```
cmake -S drawing-module -B build -G Ninja -DCMAKE_BUILD_TYPE=Release -DVISE_SDK=<this folder>/vise-sdk -DVISE_TEST_SDK=<this folder>/vise-sdk -DCHARACTER_SDK=<this folder>/vise-sdk -DMODMEE_VERIFY_VISE=ON
cmake --build build --target modmee_core
```

`modmee.asi` is Modmee's own loader, from the same source. `vise-sdk` is from [VISE](https://github.com/letilav0/VISE), MIT.

## coat-writer.exe, coat-picture.exe, NativeGeometryRepack.exe

One file each, with Modmee's model code in `coat-writer/src`:

```
set O=/std:c++20 /O2 /MT /EHsc /utf-8 /bigobj /D_CRT_SECURE_NO_WARNINGS /DNOMINMAX /DWIN32_LEAN_AND_MEAN /DUNICODE /D_UNICODE /Icoat-writer\src /Icoat-writer\src\garment_studio /Icoat-writer
cl %O% coat-writer\writer.cpp /Fe:coat-writer.exe
cl %O% coat-picture\picture.cpp /Fe:coat-picture.exe
cl %O% coat-repack\repack.cpp /Fe:NativeGeometryRepack.exe
```

## openrage-aggregate-readback.exe

`coat-reader/openrage-aggregate-readback.rs`, edition 2024, with the crate `or-io` of [OpenRage](https://github.com/ragetools/openrage) (MIT) as its only direct dependency.
