# Third-party notices

LUCID's first-party code is BUSL-1.1 (see `LICENSE`). The files listed below contain code PORTED
(translated to TypeScript and modified) from permissively licensed projects. Each ported file keeps the
upstream copyright line and license text in its header; the notices are repeated here as the licenses
require. npm dependencies keep their own licenses inside `node_modules/` and are not listed here, except the
libraries bundled into the shipped renderer, listed under "Bundled libraries" below.

## Ported source

| LUCID file | Upstream | License | Copyright |
|---|---|---|---|
| `harness/creator/design/freehand.ts` | perfect-freehand, https://github.com/steveruizok/perfect-freehand (`packages/perfect-freehand/src/`) | MIT | Copyright (c) 2021 Stephen Ruiz Ltd |
| `harness/creator/design/fit.ts` | fit-curve, https://github.com/soswow/fit-curve (`src/fit-curve.js`) | MIT | Copyright (c) 2014 Volker Poplawski |
| `harness/creator/design/fit.ts` (algorithm) | Philip J. Schneider, "An Algorithm for Automatically Fitting Digitized Curves", Graphics Gems, Academic Press, 1990 | Graphics Gems EULA | Graphics Gems authors |
| `harness/creator/design/trace.ts` | imagetracerjs 1.2.6, https://github.com/jankovicsandras/imagetracerjs (`imagetracer_v1.2.6.js`) | Unlicense (public domain) | András Jankovics (dedicated to the public domain) |
| `harness/creator/img2threejs/*.ts` | img2threejs, https://github.com/img2threejs/img2threejs (`forge/_shared/workflow_state.py`, `forge/state.py`, `forge/next.py`, `forge/stage1_intake/probe_image.py`, `forge/stage2_spec/new_pre_spec_assessment.py`, `forge/stage2_spec/new_sculpt_spec.py`, `forge/stage2_spec/validate_sculpt_spec.py`, `forge/stage3_build/orchestrate_passes.py`, `forge/stage3_build/generate_threejs_factory.py`), re-expressed in TypeScript (ADR-0562); the license text is the Apache License 2.0 reproduced under "Whistle and Needle (Apache-2.0)" below | Apache-2.0 | Copyright 2026 hoainho |
| `desktop/renderer/kgw_noise.ts` | webgl-noise, https://github.com/ashima/webgl-noise (`src/psrdnoise2D.glsl` srdnoise, `src/noise3D.glsl` snoise), re-expressed with renamed helpers | MIT | Copyright (C) 2011 Ashima Arts; Copyright (C) 2011-2016 Stefan Gustavson |
| `desktop/renderer/kgw_water.ts` | realistic-forest, https://github.com/Token-Gremlin/realistic-forest (`src/world/Water.js`: ripple-normal octaves, ring ripples, shore foam and meniscus, moon lobe, Fresnel cap) | MIT | Copyright (c) 2026 Token Gremlin |
| `desktop/renderer/kgw_water.ts` | Ultra-Water, https://github.com/Humpalumps/Ultra-Water (`src/water/OceanSurface.js`: geometric specular anti-aliasing, normal-tilt reflection offset) | MIT | Copyright (c) 2026 Humpalumps |
| `desktop/renderer/kgw_flora.ts` | dryad, https://github.com/owenyuwono/dryad (`src/barkMaterial.js` furrows, cracks and lenticels; `src/leafTexture.js` leaf-cluster atlas and luminance normal map; `src/leafMesh.js` back-lit translucency) | MIT | Copyright (c) 2026 owenyuwono |
| `desktop/renderer/kgw_flora.ts` | realistic-forest, https://github.com/Token-Gremlin/realistic-forest (`src/veg/treeMaterials.js` barkHeight) | MIT | Copyright (c) 2026 Token Gremlin |
| `desktop/renderer/kgw_flora.ts` | jungle-trail, https://github.com/StarKnightt/jungle-trail (`src/world/vegetation.js` windOffset) | MIT | Copyright (c) 2026 Prasenjit (StarKnightt) |
| `desktop/renderer/kgw_cabin.ts` | glsl-studies, https://github.com/gokayfem/glsl-studies (`construction/lib/04_tongue_and_groove_boards.glsl` wood(), `construction/lib/06_lapped_corrugated_sheet.glsl` wave() and crystal()) | MIT | Copyright (c) 2026 Gökay Aydoğan |
| `desktop/renderer/kgw_cabin.ts` | threejs-sims-house-builder, https://github.com/ch-bas/threejs-sims-house-builder (`components/room-organizer/three/night-glow.ts` lit-window gradient) | MIT | Copyright (c) 2026 Bassem Chagra |
| `desktop/renderer/kgw_cabin.ts`, `desktop/renderer/kgw_scene.ts` | gremlin-church, https://github.com/Token-Gremlin/gremlin-church (`src/fx/Flames.js` flame and halo shaders; `src/engine/Pipeline.js` lift/gain grade values) | MIT | Copyright (c) 2026 Token Gremlin |

### perfect-freehand (MIT)

```
MIT License

Copyright (c) 2021 Stephen Ruiz Ltd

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

### fit-curve (MIT)

```
The MIT License (MIT)

Copyright (c) 2014 Volker Poplawski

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

### Graphics Gems (EULA, https://github.com/erich666/GraphicsGems/blob/master/LICENSE.md)

```
EULA: The Graphics Gems code is copyright-protected. In other words, you cannot claim the text of the
code as your own and resell it. Using the code is permitted in any program, product, or library,
non-commercial or commercial. Giving credit is not required, though is a nice gesture. The code comes
as-is, and if there are any flaws or problems with any Gems code, nobody involved with Gems - authors,
editors, publishers, or webmasters - are to be held responsible. Basically, don't be a jerk, and
remember that anything free comes with no guarantee.
```

### imagetracerjs (Unlicense)

```
The Unlicense / PUBLIC DOMAIN

This is free and unencumbered software released into the public domain.

Anyone is free to copy, modify, publish, use, compile, sell, or
distribute this software, either in source code form or as a compiled
binary, for any purpose, commercial or non-commercial, and by any
means.

In jurisdictions that recognize copyright laws, the author or authors
of this software dedicate any and all copyright interest in the
software to the public domain. We make this dedication for the benefit
of the public at large and to the detriment of our heirs and
successors. We intend this dedication to be an overt act of
relinquishment in perpetuity of all present and future rights to this
software under copyright law.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS BE LIABLE FOR ANY CLAIM, DAMAGES OR
OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
OTHER DEALINGS IN THE SOFTWARE.

For more information, please refer to http://unlicense.org/
```

### Knowledge World shader sources (MIT): webgl-noise, realistic-forest, Ultra-Water, dryad, jungle-trail, glsl-studies, threejs-sims-house-builder, gremlin-church

Each of these projects is distributed under the MIT License with the copyright line shown; the permission notice
below is the one every one of them carries.

```
Copyright (C) 2011 by Ashima Arts (Simplex noise)
Copyright (C) 2011-2016 by Stefan Gustavson (Classic noise and others)
Copyright (c) 2026 Token Gremlin (realistic-forest, gremlin-church)
Copyright (c) 2026 Humpalumps (Ultra-Water)
Copyright (c) 2026 owenyuwono (dryad)
Copyright (c) 2026 Prasenjit (StarKnightt) (jungle-trail)
Copyright (c) 2026 Gökay Aydoğan (glsl-studies)
Copyright (c) 2026 Bassem Chagra (threejs-sims-house-builder)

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

## Bundled libraries

These npm packages are compiled unmodified into the shipped renderer bundle (`desktop/renderer/app.bundle.js`,
built by `bun build`), so their notices travel with it.

| LUCID file | Upstream | License | Copyright |
|---|---|---|---|
| `desktop/renderer/viz_scene.ts` (imports `three` and `three/examples/jsm/*`: OrbitControls, RoomEnvironment, RoundedBoxGeometry, EffectComposer, RenderPass, UnrealBloomPass, OutputPass) | three.js 0.187.0, https://github.com/mrdoob/three.js (npm `three`) | MIT | Copyright (c) 2010-2026 three.js authors |
| `desktop/renderer/terminal_panel.ts` (imports `@xterm/xterm` and `@xterm/addon-fit`); `desktop/renderer/styles.css` carries the layout rules of `@xterm/xterm/css/xterm.css` with theme colors (P-TERM.1, ADR-0800) | xterm.js 5.5.0 and addon-fit 0.10.0, https://github.com/xtermjs/xterm.js (npm `@xterm/xterm`, `@xterm/addon-fit`) | MIT | Copyright (c) 2017-2019, The xterm.js authors; Copyright (c) 2014-2016, SourceLair Private Company; Copyright (c) 2012-2013, Christopher Jeffrey |

### three.js (MIT)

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

### xterm.js and @xterm/addon-fit (MIT)

```
The MIT License (MIT)

Copyright (c) 2017-2019, The xterm.js authors (https://github.com/xtermjs/xterm.js)
Copyright (c) 2014-2016, SourceLair Private Company (https://www.sourcelair.com)
Copyright (c) 2012-2013, Christopher Jeffrey (https://github.com/chjj/)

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

## Native sidecar crates

Compiled into a shipped native sidecar (`bin/lucid-pty`, built from `native/lucid-pty` by
`desktop/build/build-pty.ts`). The crate's `Cargo.lock` pins every version, including the crates these pull in.

| LUCID file | Upstream | License | Copyright |
|---|---|---|---|
| `native/lucid-pty` (P-TERM.1, ADR-0800: ConPTY on Windows, openpty elsewhere) | portable-pty 0.9, https://github.com/wezterm/wezterm/tree/main/pty (crate `portable-pty`) | MIT | Copyright (c) 2018-Present Wez Furlong |

### portable-pty (MIT)

```
MIT License

Copyright (c) 2018-Present Wez Furlong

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

## Bundled models and runtimes

These files are NOT ported: they are downloaded unmodified at package time (`desktop/build/fetch-whistle.ts`)
into `desktop/whistle/` and shipped under `<resources>/whistle/`. Each is pinned by URL, byte size and
sha256 in `desktop/whistle_assets.ts`; the engine verifies the pins before the first load, and changing a
pin is the only update path (ADR-0432).

| Bundled file | Upstream | License | Copyright |
|---|---|---|---|
| `whistle.cact` (speech model, 16,919,407 bytes) | Whistle, https://huggingface.co/Cactus-Compute/whistle (`whistle.cact`) | Apache-2.0 | Cactus Compute |
| `needle.js`, `needle.wasm` (WASM engine, 62,823 + 903,655 bytes) | Needle 3, https://huggingface.co/Cactus-Compute/needle3 (`wasm/needle.js`, `wasm/needle.wasm`) | Apache-2.0 | Cactus Compute |

`.cact` is Cactus Compute's model container format; LUCID reads it only through the Needle engine. The
model runs inside the engine process (WebAssembly, no child process, no network).

### Whistle and Needle (Apache-2.0)

```
Apache License
                           Version 2.0, January 2004
                        http://www.apache.org/licenses/

   TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION

   1. Definitions.

      "License" shall mean the terms and conditions for use, reproduction,
      and distribution as defined by Sections 1 through 9 of this document.

      "Licensor" shall mean the copyright owner or entity authorized by
      the copyright owner that is granting the License.

      "Legal Entity" shall mean the union of the acting entity and all
      other entities that control, are controlled by, or are under common
      control with that entity. For the purposes of this definition,
      "control" means (i) the power, direct or indirect, to cause the
      direction or management of such entity, whether by contract or
      otherwise, or (ii) ownership of fifty percent (50%) or more of the
      outstanding shares, or (iii) beneficial ownership of such entity.

      "You" (or "Your") shall mean an individual or Legal Entity
      exercising permissions granted by this License.

      "Source" form shall mean the preferred form for making modifications,
      including but not limited to software source code, documentation
      source, and configuration files.

      "Object" form shall mean any form resulting from mechanical
      transformation or translation of a Source form, including but
      not limited to compiled object code, generated documentation,
      and conversions to other media types.

      "Work" shall mean the work of authorship, whether in Source or
      Object form, made available under the License, as indicated by a
      copyright notice that is included in or attached to the work
      (an example is provided in the Appendix below).

      "Derivative Works" shall mean any work, whether in Source or Object
      form, that is based on (or derived from) the Work and for which the
      editorial revisions, annotations, elaborations, or other modifications
      represent, as a whole, an original work of authorship. For the purposes
      of this License, Derivative Works shall not include works that remain
      separable from, or merely link (or bind by name) to the interfaces of,
      the Work and Derivative Works thereof.

      "Contribution" shall mean any work of authorship, including
      the original version of the Work and any modifications or additions
      to that Work or Derivative Works thereof, that is intentionally
      submitted to Licensor for inclusion in the Work by the copyright owner
      or by an individual or Legal Entity authorized to submit on behalf of
      the copyright owner. For the purposes of this definition, "submitted"
      means any form of electronic, verbal, or written communication sent
      to the Licensor or its representatives, including but not limited to
      communication on electronic mailing lists, source code control systems,
      and issue tracking systems that are managed by, or on behalf of, the
      Licensor for the purpose of discussing and improving the Work, but
      excluding communication that is conspicuously marked or otherwise
      designated in writing by the copyright owner as "Not a Contribution."

      "Contributor" shall mean Licensor and any individual or Legal Entity
      on behalf of whom a Contribution has been received by Licensor and
      subsequently incorporated within the Work.

   2. Grant of Copyright License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      copyright license to reproduce, prepare Derivative Works of,
      publicly display, publicly perform, sublicense, and distribute the
      Work and such Derivative Works in Source or Object form.

   3. Grant of Patent License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      (except as stated in this section) patent license to make, have made,
      use, offer to sell, sell, import, and otherwise transfer the Work,
      where such license applies only to those patent claims licensable
      by such Contributor that are necessarily infringed by their
      Contribution(s) alone or by combination of their Contribution(s)
      with the Work to which such Contribution(s) was submitted. If You
      institute patent litigation against any entity (including a
      cross-claim or counterclaim in a lawsuit) alleging that the Work
      or a Contribution incorporated within the Work constitutes direct
      or contributory patent infringement, then any patent licenses
      granted to You under this License for that Work shall terminate
      as of the date such litigation is filed.

   4. Redistribution. You may reproduce and distribute copies of the
      Work or Derivative Works thereof in any medium, with or without
      modifications, and in Source or Object form, provided that You
      meet the following conditions:

      (a) You must give any other recipients of the Work or
          Derivative Works a copy of this License; and

      (b) You must cause any modified files to carry prominent notices
          stating that You changed the files; and

      (c) You must retain, in the Source form of any Derivative Works
          that You distribute, all copyright, patent, trademark, and
          attribution notices from the Source form of the Work,
          excluding those notices that do not pertain to any part of
          the Derivative Works; and

      (d) If the Work includes a "NOTICE" text file as part of its
          distribution, then any Derivative Works that You distribute must
          include a readable copy of the attribution notices contained
          within such NOTICE file, excluding those notices that do not
          pertain to any part of the Derivative Works, in at least one
          of the following places: within a NOTICE text file distributed
          as part of the Derivative Works; within the Source form or
          documentation, if provided along with the Derivative Works; or,
          within a display generated by the Derivative Works, if and
          wherever such third-party notices normally appear. The contents
          of the NOTICE file are for informational purposes only and
          do not modify the License. You may add Your own attribution
          notices within Derivative Works that You distribute, alongside
          or as an addendum to the NOTICE text from the Work, provided
          that such additional attribution notices cannot be construed
          as modifying the License.

      You may add Your own copyright statement to Your modifications and
      may provide additional or different license terms and conditions
      for use, reproduction, or distribution of Your modifications, or
      for any such Derivative Works as a whole, provided Your use,
      reproduction, and distribution of the Work otherwise complies with
      the conditions stated in this License.

   5. Submission of Contributions. Unless You explicitly state otherwise,
      any Contribution intentionally submitted for inclusion in the Work
      by You to the Licensor shall be under the terms and conditions of
      this License, without any additional terms or conditions.
      Notwithstanding the above, nothing herein shall supersede or modify
      the terms of any separate license agreement you may have executed
      with Licensor regarding such Contributions.

   6. Trademarks. This License does not grant permission to use the trade
      names, trademarks, service marks, or product names of the Licensor,
      except as required for reasonable and customary use in describing the
      origin of the Work and reproducing the content of the NOTICE file.

   7. Disclaimer of Warranty. Unless required by applicable law or
      agreed to in writing, Licensor provides the Work (and each
      Contributor provides its Contributions) on an "AS IS" BASIS,
      WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or
      implied, including, without limitation, any warranties or conditions
      of TITLE, NON-INFRINGEMENT, MERCHANTABILITY, or FITNESS FOR A
      PARTICULAR PURPOSE. You are solely responsible for determining the
      appropriateness of using or redistributing the Work and assume any
      risks associated with Your exercise of permissions under this License.

   8. Limitation of Liability. In no event and under no legal theory,
      whether in tort (including negligence), contract, or otherwise,
      unless required by applicable law (such as deliberate and grossly
      negligent acts) or agreed to in writing, shall any Contributor be
      liable to You for damages, including any direct, indirect, special,
      incidental, or consequential damages of any character arising as a
      result of this License or out of the use or inability to use the
      Work (including but not limited to damages for loss of goodwill,
      work stoppage, computer failure or malfunction, or any and all
      other commercial damages or losses), even if such Contributor
      has been advised of the possibility of such damages.

   9. Accepting Warranty or Additional Liability. While redistributing
      the Work or Derivative Works thereof, You may choose to offer,
      and charge a fee for, acceptance of support, warranty, indemnity,
      or other liability obligations and/or rights consistent with this
      License. However, in accepting such obligations, You may act only
      on Your own behalf and on Your sole responsibility, not on behalf
      of any other Contributor, and only if You agree to indemnify,
      defend, and hold each Contributor harmless for any liability
      incurred by, or claims asserted against, such Contributor by reason
      of your accepting any such warranty or additional liability.

   END OF TERMS AND CONDITIONS

   APPENDIX: How to apply the Apache License to your work.

      To apply the Apache License to your work, attach the following
      boilerplate notice, with the fields enclosed by brackets "[]"
      replaced with your own identifying information. (Don't include
      the brackets!)  The text should be enclosed in the appropriate
      comment syntax for the file format. We also recommend that a
      file or class name and description of purpose be included on the
      same "printed page" as the copyright notice for easier
      identification within third-party archives.

   Copyright [yyyy] [name of copyright owner]

   Licensed under the Apache License, Version 2.0 (the "License");
   you may not use this file except in compliance with the License.
   You may obtain a copy of the License at

       http://www.apache.org/licenses/LICENSE-2.0

   Unless required by applicable law or agreed to in writing, software
   distributed under the License is distributed on an "AS IS" BASIS,
   WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
   See the License for the specific language governing permissions and
   limitations under the License.
```

## Implemented natively from public specifications (no code copied)

These `harness/creator/design/` modules were written from the specifications below; they are listed for
provenance only.

- `blend.ts`: W3C Compositing and Blending Level 1 (https://www.w3.org/TR/compositing-1/).
- `anim.ts`: W3C CSS Easing Functions Level 1 (https://www.w3.org/TR/css-easing-1/).
- `path.ts`: W3C SVG 2 path grammar and arc implementation notes (https://www.w3.org/TR/SVG2/).
- `gif.ts`: GIF89a (https://www.w3.org/Graphics/GIF/spec-gif89a.txt); the palette quantizer is native.
  gifenc's `pnnquant2.js` was NOT ported: it is "Modified from" mcychan/PnnQuant.js, which is MPL-2.0.
- `apng.ts`, `png_stream.ts`: PNG (W3C, 3rd edition) and the APNG specification.
- `psd.ts`: Adobe Photoshop File Formats Specification (format documentation only; no Adobe code, SDK, or
  library is used).
