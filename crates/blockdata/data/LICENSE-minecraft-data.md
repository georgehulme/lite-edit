# Block data attribution

The `*.postcard` tables in this directory are derived from
[PrismarineJS minecraft-data](https://github.com/PrismarineJS/minecraft-data) at commit
`00cce56d0312a2d2d667a1a276e0a445fadc382c` (`data/pc/<version>/blocks.json`, `items.json`,
`dataPaths.json` and `pc/common/protocolVersions.json`), reduced to block names, state
properties, light values, transparency and block-to-item names.

minecraft-data is published under the MIT licence (stated in its README; the repository
has no separate LICENSE file). The README also notes that some data was extracted from
wiki.vg and minecraft.gamepedia.com. No Mojang assets (textures, models, sounds, code) are
included.

Regenerate with `cargo run -p xtask -- gen-blockdata`.

- `1.13.2.postcard` (Minecraft 1.13.2)
- `1.16.5.postcard` (Minecraft 1.16.5)
- `1.18.2.postcard` (Minecraft 1.18.2)
- `1.20.4.postcard` (Minecraft 1.20.4)
- `1.21.11.postcard` (Minecraft 1.21.11)
- `26.1.postcard` (Minecraft 26.1)

## MIT License

Copyright (c) PrismarineJS contributors

Permission is hereby granted, free of charge, to any person obtaining a copy of this
software and associated documentation files (the "Software"), to deal in the Software
without restriction, including without limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons
to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or
substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE
FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
