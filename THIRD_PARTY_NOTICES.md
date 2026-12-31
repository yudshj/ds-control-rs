# Third-party notices

## Input icons (Kenney Input Prompts)

The 75 SVG key icons under `assets/icons/` (production copies in `ui/public/input-icons/`) are from
[Input Prompts](https://kenney.nl/assets/input-prompts) by Kenney (www.kenney.nl), version 1.5, released under
[CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). On 2026-12-23 all 75 files were compared with a
[mirror of the pack](https://github.com/Maaack/Kenney-Input-Prompts) and are byte for byte the same. Credit is not
required; we give it gladly. The icons are not covered by this repository's MIT license. Sony, PlayStation and DualSense
marks remain their owners' property; no affiliation or endorsement is implied.

## Transplanted interface

Source: ParthJadhav/codex-controller, commit `8935a0ded29de7fc7f0399447b0a7de7aa8a2eb8` (2026-08-16). Copyright © 2026 Parth Jadhav; MIT, full text in `ui/LICENSE` (also shipped in the application resources).

Retained production sources: `DualSenseScene`, `controllerSurfaces`, `controllerMaterials`, `dualsenseParts`, `controllerVisualState`, `sceneView`, `animationSettle`, `sceneTeardown`, `stickMotion`, `macosKeyCodes`, `lib/utils`, and the eight `components/ui` primitives. Imports now reference the local contracts. The scene retains mesh loading/decomposition, raycasting, materials, animation and disposal. Styles retain the upstream scene, editor, mapping and primitive rules with a scrollable single-page layout added.

`ControllerWorkspace`, `MappingInspector`, `MappingsView`, `KeyRecorder`, status/settings/diagnostic presentation adapt the upstream scene/editor/list/recorder patterns to the native configuration. `contracts`, `bridge`, `useDSControl`, the main page and attribution are replaced/adapted for the documented Swift bridge. There is no Electron IPC/runtime, browser Gamepad polling, Codex command synchronization, profiles/seven layers, import/export/migration, gesture engine or audio verification. `sonner` is unnecessary because results are inline and is omitted; no zod or Swift dependency is added.

Nine retained core test files keep their upstream assertions (contract import paths adapted). Native-boundary hook and UI tests are new.

## Controller model

“Playstation 5 Dualsense”, AHarmlessPotato, CC BY 4.0.
Source: https://sketchfab.com/3d-models/playstation-5-dualsense-878c1f882808477ab81c2fe86d5a3936
License: https://creativecommons.org/licenses/by/4.0/

Bundled GLB SHA-256: `534f153ab1ff1e0c9c8213a75bc9167ec6b5336fea9e3536ca8e6f6e81605efc` (unchanged upstream bytes). Runtime processing splits semantic parts, calibrates materials, adds face symbols/light geometry/outline; original geometry and embedded textures remain. Full provenance: `ui/public/models/DualSenseController-LICENSE.md`. The main page shows attribution and copyable addresses without navigating externally. Sony/PlayStation/DualSense trademarks remain their owners’; no affiliation or endorsement.

## Project website (`docs/`): 3D controller and Three.js

**Controller model.** `docs/media/dualsense.glb` is a modified version of
“[Playstation 5 Dualsense](https://sketchfab.com/3d-models/playstation-5-dualsense-878c1f882808477ab81c2fe86d5a3936)” by
[AHarmlessPotato](https://sketchfab.com/AHarmlessPotato), licensed under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Changes made for this project:

- third-party brand logos and wordmarks were removed;
- the mesh was split into 24 independently movable rig nodes;
- animations for the web page and original procedural matte textures were added.

修改说明：已移除第三方品牌图形商标与文字标识、拆分 24 个独立可动骨骼节点，并制作网页端动画与原创程序化磨砂贴图。

The same credit is in the website footer and in the file's own glTF metadata. This is a different file from the unchanged
GLB described above. Sony, PlayStation and DualSense marks remain their owners' property; the author of the model and
Sony do not endorse this project.

**Three.js.** `docs/vendor/three/` holds a self-hosted copy of [Three.js](https://threejs.org) r188 (WebGPU build, `GLTFLoader`,
`RoomEnvironment` and their helpers), MIT; the text is also in `docs/vendor/three/LICENSE`.

```
The MIT License

Copyright © 2010-2026 three.js authors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## JavaScript dependencies

Exact resolved versions and integrity are in `ui/package-lock.json`. Direct runtime dependencies: React/React DOM 19.2.8 (MIT), Three.js 0.185.1 (MIT), Radix dropdown/slot/switch/tooltip (MIT), class-variance-authority (Apache-2.0), clsx (MIT), tailwind-merge (MIT), lucide-react 1.26.0 (ISC; icon artwork also carries Lucide/Feather attribution included in its license). @github/markdown-toolbar-element 2.2.3 (MIT, note editor toolbar), marked 18.1.3 (MIT, note preview), motion 14.14.0 (MIT, animation). Dependency license texts are copied from the installed locked packages into the application’s `Resources/licenses` during packaging.

Build/test only: Node 26.13.1, Vite 7.3.8, React Vite plugin 5.2.0, TypeScript, Vitest 4.1.12, jsdom, Testing Library and type declarations. These tools and `node_modules` are not application runtime dependencies. Package metadata and bundled upstream license files are the authority for transitive notices; packaging retains those files for installed dependencies, including build-only packages, rather than stripping notices based on bundler guesses.

The GLB is not stored in Git. The build downloads it from the pinned upstream commit (or reads an external cache) and requires the model SHA-256 above before emitting `models/DualSenseController.glb`. Both the complete model and its CC BY attribution are bundled for offline use; `--no-ui` does not download it.

## Opus

Source: https://opus-codec.org, version 1.6.1, commit `22244de5a79bd1d6d623c32e72bf1954b56235be`; the float sources are in `Vendor/opus` (what was left out: `Vendor/opus/VERSION.txt`). It encodes the controller's speaker sound and decodes its microphone over Bluetooth, and is linked into the program on both systems. BSD 3-Clause, Copyright 2001-2023 Xiph.Org, Skype Limited, Octasic and others; full text in `Vendor/opus/COPYING`, in both packages as `Opus-COPYING.txt`.

## Swift runtime and ICU (Windows)

The Windows package carries the runtime libraries of Swift 6.4.3 as files of their own (`swift*.dll`, `Foundation*.dll`, `dispatch.dll`, `BlocksRuntime.dll`, `_FoundationICU.dll`), unchanged from the toolchain. Source: https://github.com/swiftlang; Apache License 2.0 with the Runtime Library Exception, full text in `Vendor/licenses/Swift-LICENSE.txt`. `_FoundationICU.dll` contains ICU 76.1 (https://github.com/unicode-org/icu) and its data; Unicode License V3 and the licenses it lists, full text in `Vendor/licenses/ICU-LICENSE.txt`. Both texts are in the package under the same names. `VCRUNTIME140*.dll` and `MSVCP140.dll` are Microsoft's Visual C++ runtime, unchanged. macOS brings all of these itself.

## Application icon

Drawn for this project (TASTE-903 direction C): the SVG sources in `assets/icon/` are original work under the project licence, rasterised by `scripts/generate-app-icon.swift` with the system’s own SVG renderer (NSImage). Reproduce on the same macOS for byte-identical output. No icon generation dependency is shipped. When the menu bar image is missing (a build run outside the package), the app falls back to Apple’s SF Symbol `gamecontroller`, a system asset under Apple’s terms.

## Reminder voice clips (Kokoro-82M)

`assets/reminders/<language>/*.wav`, shipped in the App's `reminders` folder, are speech generated offline from the
sentences in `assets/reminders/lines.json` by `scripts/generate-reminder-voices.py`. The model is
[Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M) v1.0 by hexgrad, Apache License 2.0 per its model card, with its
built-in voices `zf_xiaoxiao` (Chinese) and `af_heart` (American English); no voice was cloned. The tools were
[kokoro-onnx](https://github.com/thewh1teagle/kokoro-onnx) (MIT) and, for the Chinese text,
[misaki](https://github.com/hexgrad/misaki) (Apache-2.0). No model weights or text-to-speech code ship with the App.

## DualSense Haptic Designer (voice-coil haptics)

Parts of `Sources/VoiceCoil/` (the synthesizer in `Synth/`, and the report layouts) are ported from
[Jellybit/DualSense-Haptic-Designer](https://github.com/Jellybit/DualSense-Haptic-Designer)
at commit `e4653e82cd7320263b88eaaaf3a9a8036524c6a1`. Each ported file names its upstream path in its header.
Only code is used; the upstream 3D model is not.

```
MIT License

Copyright (c) 2026 Jellybit

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```


## Vimium (the DSV browser extension)

DSV is DS Control's own browser extension, a modified Vimium. It was called "DS Control 手柄网页（基于 Vimium）" before. Its icons (`browser-extension/icons/`) are drawn for this project; Vimium's are not used.

Source: philc/vimium, tag `v2.4.2`, commit `eb737abdd65b070c05ef06d39f1d78751aa7f738` (2026-03-07). Copyright (c) 2010 Phil Crosby, Ilya Sukhar; MIT, full text in `browser-extension/MIT-LICENSE.txt` (kept unchanged, with `CREDITS`, `README.md` and `CHANGELOG.md`). The packaged App ships the extension, with that license, under `Resources/browser-extension/`.

Imported as-is into `browser-extension/` except: upstream tests, test harnesses, Deno config/lock, `make.js`, `build_scripts/`, `.github/` and `.gitignore` were not copied (commit f91e601 records the byte-identical import).

Modified files, each change marked "DS Control (TSK-VIMIUM)": `manifest.json` (name, version `2.4.2.2`, a public `key` that fixes the extension id, the `nativeMessaging` permission, without `bookmarks`, `history`, `sessions`, `search`, `favicon` and `notifications`, main-world listener hook and content scripts), `lib/settings.js` (default key mappings `unmapAll`), `background_scripts/main.js` (imports the bridge; no bookmarks, history, closed tabs or update notice), `background_scripts/completion/completers.js`, `background_scripts/commands.js`, `content_scripts/vomnibar.js` and `content_scripts/mode_normal.js` (the parts that needed those permissions are left out), `background_scripts/tab_operations.js` (searches with the search engine of the settings), `content_scripts/vimium_frontend.js` (`checkIfEnabledForUrl` stays off in a frame outside any tab and unloads when the extension context is gone, instead of throwing), and the name and links users read in `pages/`, `background_scripts/all_commands.js`. New files, not part of Vimium: `lib/ds_gamepad_core.js`, `content_scripts/ds_gamepad.js`, `content_scripts/ds_page_hook.js`, `background_scripts/ds_bridge.js`, `tests/*.test.js`, `PROTOCOL.md`, `DS-CONTROL.md`. "Vimium" is the upstream project's name; this modified build is not affiliated with or endorsed by it.


## WebView2 SDK (Windows, XP-207)

Source: NuGet `Microsoft.Web.WebView2` 1.0.4314.35, fetched and checked against a pinned SHA-256 by `scripts/win/webview2.ps1`; nothing of it is in this repository. `WebView2LoaderStatic.lib` is linked into the Windows program.

```
Copyright (C) Microsoft Corporation. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * The name of Microsoft Corporation, or the names of its contributors 
may not be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```


## Fonts in the pictures (SIL Open Font License 1.1)

The film, the website and the README pictures use subsets of these fonts:

- Noto Sans SC: Copyright 2014-2021 Adobe (http://www.adobe.com/), with Reserved Font Name 'Source'.
- Barlow, Barlow Condensed: Copyright 2017 The Barlow Project Authors (https://github.com/jpt/barlow)
- JetBrains Mono: Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono)

```
This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
http://scripts.sil.org/OFL


-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
```

## usbip-win2 (Windows, XP-310)

Source: https://github.com/vadimgrn/usbip-win2, release `v.0.9.8.1`, its own installer `USBip-0.9.8.1-x64.exe`, unchanged, fetched and checked against a pinned SHA-256 by `scripts/win/usbip.ps1`; nothing of it is in this repository. The Windows package carries it in `drivers\`, and it is installed only when the user agrees to it, while installing DS Control or later in the app. It includes the Microsoft Visual C++ Redistributable.

```
BSD 2-Clause License

Copyright (c) 2021-2026, Vadym Hrynchyshyn <vadimgrn@gmail.com>

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

```

## Website (`site/`) and promo film

- Fonts, subset to the characters used, from Google Fonts under the SIL Open Font License 1.1: Noto Sans SC, Barlow,
  Barlow Condensed and JetBrains Mono. License: https://openfontlicense.org
- People: [Humaaans](https://www.humaaans.com) by Pablo Stanley, parts rearranged and recoloured.
- Background icons: [Lucide](https://lucide.dev) (ISC; some derive from Feather, MIT).
- Three.js (MIT); the built site carries its license text in `three/LICENSE.txt`.
- The controller is the model named above, CC BY 4.0, with its textures removed.
- The built site shows all of this with the full license texts on `licenses.html`, linked from its footer.
- The music and sound effects are synthesised by this project's own scripts; no samples are used.
