# Shader pack patching

How `shaderpack` turns OptiFine/Iris packs, which are mostly written for the OpenGL
*compatibility* profile, into GLSL that compiles on core profiles: `#version 410 core` (macOS stops
at OpenGL 4.1 core) and `#version 460 core` (Linux and Windows).

## Spike (December 2026)

Test packs went into `target/shaderpack-cache/` (git-ignored, never committed):

| Pack | Version | Licence | Why |
| --- | --- | --- | --- |
| Miniature Shader | 2.19 | MIT (Modrinth `miniature-shader`) | small, `#version 120`, dimension folders, `dimension.properties`, const options, profiles |
| MakeUp Ultra Fast | 9.6b | LGPL-3.0 (Modrinth `makeup-ultra-fast-shaders`) | 350 files, composite/deferred/prepare passes, custom uniforms, custom textures, `texture2DLod`/`shadow2D`, DH programs |

Every program in both packs is `#version 120` plus `GL_ARB_shader_texture_lod`. Built-ins used
(MakeUp + Miniature, by occurrences): `texture2DLod` 85, `texture2D` 67, `gl_FragData` 48,
`gl_MultiTexCoord*` 28, `gl_FogFragCoord` 23, `gl_Vertex` 22, `gl_Color` 22, `gl_TextureMatrix` 21,
`shadow2D` 17, `gl_Normal` 15, `gl_ModelViewProjectionMatrix` 13, `ftransform` 9, `gl_NormalMatrix`
7, `gl_ModelViewMatrix` 7, `gl_Fog` 3, `gl_ProjectionMatrix` 1.

### Approach decision

Options evaluated:

- **(a) Text-level rewriting** after our own preprocessing.
- **(b) AST rewriting** with a GLSL parser:
  - `glsl-lang` 0.8 (lalrpop parser, optional `glsl-lang-pp` preprocessor, transpiler back to
    text). After inlining includes, it parsed **all** 28 Miniature and 104 MakeUp programs.
    ~68 transitive crates.
  - `glsl` 7 (nom): no preprocessor. It accepts directives only between top-level declarations and
    parsed just 4 of the 50 MakeUp root programs. No release since 2023.

**Decision: (a), but token-based rather than regex-based.** Our preprocessor fully expands the
source first, as Iris does, so the patcher sees plain GLSL. It then rewrites a token stream, so
comments, strings and identifiers inside other identifiers are never touched. Reasons:

1. **Error line mapping.** The preprocessor emits `#line <line> <file-id>`, and token rewriting
   keeps every source line on its own output line, so driver logs map back to pack files
   (`SourceMap::map_log`). `glsl-lang`'s transpiler re-prints the AST and drops both the
   comments and the line structure.
2. **Comments carry directives.** `/* DRAWBUFFERS:... */`, `/* RENDERTARGETS: ... */` and
   commented `const` format directives must come from the *preprocessed* source, which a
   parser-based pipeline discards.
3. **The rules are local.** Every rewrite below is a function of the identifier and at most the
   few tokens after it, or of a global declaration statement. None needs type information.
4. **We need our own preprocessor anyway.** `.properties` files use `#if` with option macros, and
   option discovery works on raw lines. Includes come from zip archives, so path rules must
   match Iris (absolute from `shaders/`, relative from the including file).

The patcher is not a validator. Code the token rules cannot fix (e.g. a user function shadowing a
built-in) is left for the driver to report, mapped to the pack file and line.

### Results

`cargo run -p renderer --example shaderpack_compile -- <pack> [--target 410|460|both]` compiles
and links every resolved program for the overworld (`world0`) with default options:

| Pack | `410 core` | `460 core` | Driver |
| --- | --- | --- | --- |
| Miniature 2.19 | 27/27 | 27/27 | llvmpipe (Mesa 26.2) and D3D12 (RTX 4080 SUPER, WSL) |
| MakeUp 9.6b | 41/41 | 41/41 | D3D12 (RTX 4080 SUPER, WSL) |

MakeUp's three Distant Horizons programs (`dh_terrain`, `dh_water`, `dh_generic`) failed because
they read DH vertex attributes (`dhMaterialId`) that only Iris's DH integration declares. DH
programs are now excluded from the program list. The `410` runs compile `#version 410 core`
sources on a 4.6 driver; the GLSL front end enforces 4.10 rules, but driver limits (varying
components, draw buffers) are those of the 4.6 device.

## Pipeline

1. **Options.** Every source file is scanned for options. Values are applied by rewriting the
   option lines in the raw text (`ResolvedOptions::apply_to_source`).
2. **Preprocess** (`preprocess::preprocess_glsl`) with the standard macros
   (`Environment::defines`: `MC_VERSION`, `MC_GL_VERSION`, `MC_GLSL_VERSION`, `IS_IRIS`,
   `IRIS_VERSION`, `MC_RENDER_QUALITY`, `MC_SHADOW_QUALITY`, `MC_HAND_DEPTH`, `MC_OS_*`,
   `MC_GL_VENDOR_*`, `MC_GL_RENDERER_*`, `MC_RENDER_STAGE_*`, `GL_<ext>`/`MC_GL_<ext>`). Output is
   fully macro-expanded, keeps comments, and moves `#version`/`#extension` into fields.
3. **Directives** (`directives`) come from the preprocessed text, comments included.
4. **Patch** (`patch::patch_program`) per program, so varyings that cross stages are declared
   consistently.

## Rewrite rules

Header: `#version <target> core`, then the surviving `#extension` lines, then the injected
declarations, then the body (which starts with `#line 1 0`).

| Rule | Stage | Rewrite |
| --- | --- | --- |
| Version | all | `#version 120`/`330 compatibility`/... → `#version 410 core` / `460 core`; a source newer than the target is reported `Unsupported` and still compiled. |
| Extensions | all | Dropped when core at the target version (`GL_ARB_shader_texture_lod`, `GL_EXT_gpu_shader4`, `GL_ARB_gpu_shader5`, `GL_ARB_explicit_attrib_location`, ...). Newer ones are kept; `require` on 410 is reported. |
| `attribute` | vertex | → `in` |
| `varying` | vertex / fragment | → `out` / `in` (qualifiers like `flat`, `centroid` are kept) |
| `gl_Vertex` | vertex | → `vec4(iris_Position, 1.0)` |
| `gl_Normal` | vertex | → `iris_Normal` |
| `gl_Color` | vertex / fragment | → `iris_Color` attribute / `iris_FrontColor` varying |
| `gl_MultiTexCoord0` | vertex | → `vec4(iris_UV0, 0.0, 1.0)` |
| `gl_MultiTexCoord1`, `2` | vertex | → `vec4(iris_UV1, 0.0, 1.0)` (lightmap) |
| `gl_MultiTexCoord3..7`, `gl_SecondaryColor`, `gl_FogCoord` | vertex | → constants |
| Pack attributes | vertex | `in vec4 mc_Entity;` → `layout(location = 5) in vec4 mc_Entity;` (also `mc_midTexCoord`, `at_tangent`, `at_midBlock`) unless a `layout` is already there |
| `gl_FrontColor`, `gl_TexCoord[]`, `gl_FogFragCoord` | vertex → fragment | → `iris_FrontColor`, `iris_TexCoord[N]`, `iris_FogFragCoord`, declared `out`/`in` in both stages when any stage uses them |
| `gl_BackColor`, `gl_*SecondaryColor`, `gl_ClipVertex` | vertex | → a write-only global `iris_Discarded` |
| `gl_ModelViewMatrix`, `gl_ProjectionMatrix`, `gl_NormalMatrix`, `gl_TextureMatrix` | all | → uniforms `iris_ModelViewMatrix`, `iris_ProjectionMatrix`, `iris_NormalMatrix` (mat3), `iris_TextureMatrix[8]` |
| `gl_ModelViewProjectionMatrix` | all | → `(iris_ProjectionMatrix * iris_ModelViewMatrix)` |
| `*Inverse`, `*Transpose`, `*InverseTranspose` | all | → `inverse(...)` / `transpose(...)` of the above |
| `ftransform()` | vertex | → `(iris_ProjectionMatrix * (iris_ModelViewMatrix * vec4(iris_Position, 1.0)))` |
| `gl_Fog` | all | → uniform struct `iris_Fog { color, density, start, end, scale }` |
| `texture1D/2D/3D/Cube/2DRect` (+ `Lod`, `Proj`, `ProjLod`, `Grad`, `ProjGrad`, `ARB`/`EXT` suffixes) | all | → `texture`, `textureLod`, `textureProj`, ... (only when followed by `(`) |
| `shadow1D/2D/2DRect` (+ variants) | all | → `vec4(texture(...))`: `shadow2D` returned `vec4`, `texture(sampler2DShadow, ...)` returns `float` |
| `uniform sampler2D texture;` | all | Non-call uses of `texture` → `gtexture`, so the built-in `texture()` stays callable |
| `gl_FragData[N]`, `gl_FragColor` | fragment | → `iris_FragDataN` declared `layout(location = N) out vec4`; with a non-constant index, `iris_FragData[count]` at location 0. Output `N` is draw buffer `N`, which `DRAWBUFFERS`/`RENDERTARGETS` maps to `colortex<draw_buffers[N]>`. Not done when the pack declares its own outputs. |
| `alphaTest.<program>` | fragment | `main` → `iris_pack_main`, plus a new `main` that calls it and `discard`s on failure (core has no fixed-function alpha test) |
| New keywords | all | `sample`, `patch`, `subroutine`, `precise`, `coherent`, `volatile`, `restrict`, `readonly`, `writeonly`, `buffer`, `shared` used as names in older sources → `iris_renamed_<name>` |

Attribute locations are public constants (`patch::ATTRIBUTES`, `ATTR_*`): 0 position (`vec3`), 1
colour, 2 uv0, 3 uv1 (lightmap, vanilla 0..240 units with `LIGHTMAP_TEXTURE_MATRIX` in
`iris_TextureMatrix[1]`), 4 normal, 5 `mc_Entity`, 6 `mc_midTexCoord`, 7 `at_tangent`,
8 `at_midBlock`. Other pack attributes keep driver-assigned locations
(`glGetAttribLocation`).

### Reported, not rewritten

`Severity::Unsupported` diagnostics:

- Compute shaders (`*.csh`) on 4.1. They are listed in `PipelineDescription::compute` and the
  example skips them.
- Shader storage buffers (`buffer`, `std430`), image load/store (`imageLoad`, `imageStore`, ...),
  and `layout(binding = ...)` on 4.1.
- Compatibility built-ins with no replacement (`gl_LightSource`, `gl_FrontMaterial`, `gl_Point`,
  `gl_ClipPlane`, ...).
- Compatibility varyings in programs with geometry or tessellation shaders.
- `iris.features.required` entries (no optional Iris features are implemented yet).
