# Map tint research (#479 follow-up)

## Question
With the world map open (Tab), the game draws the map's 3D city through its own offscreen view.
That view has index -1, its owner is itself, and its camera matches the primary view.
The game shows that render recoloured into a dark-blue map style.
Our stereo eyes render the same city, from the same camera, as a plain grey-white city.
Which pass or shader recolours the map view's render, and with what inputs?

## Findings
- display_setup RVA 0x2d016d0, signature (view, settings, profile, flags, fifth).
  Map open: primary view flags 0xffff -> 0xfced (bits 0x0212 drop); a 4th view appears (index -1, flags 0x77ff).
- SubmitScene's volumes argument (local `[rbp-0x70]`, passed in rdx at `0x2d022ba`) is a per-view
  `VisibleVolumeContext` built fresh in SubmitScene by `0x2e04490` at `0x2d01ccd`, from a query
  descriptor at `[rbp+0x30]` that `0x2c9b8b0` filled at `0x2d01ca9` out of the view's own fields.
- The query region is the view's frustum plus a per-view volume-query override:
  byte `view+0x11d0` (box valid), `view+0x11a0..0x11cc` (4 vec3 box), int `view+0x11f4`
  (0..2 extra points) and `view+0x11d4..0x11f3` (2 vec4). `0x2c96ac0` reads them.
- The map writes that override on a pool view (the primary) from map-viewer code at `0x35d78c0`
  (`0x2c9ab70` at `0x35d7ab5`) and on the map's own offscreen view at `0x35d4730`
  (`0x2c9ab70` at `0x35d51f3`, plus `view+0x11f8`/`view+0x1208`). That is the "switch".
- Our eye views are created zeroed (`0x2c9c590` -> memset at `0x2c9c60f`), so they carry
  `view+0x11d0 = 0` and `view+0x11f4 = 0`: their query is frustum-only, which is why they keep the
  gameplay volumes while the primary's query picks up the map's colour volumes.

## Evidence
- probe.py disassembly of 0x2d016d0 (first 120 insns) done.
- probe.py disassembly of the display_setup body (0x2d016d0, 0x700 bytes) done; enqueue sites enumerated:
  cmd ids in edx before `call 0x2c77810`: 0x53 (bucket view+0x1670), 0x89 (view+0x1840), 0xaf (view+0x1850),
  0xb1 (view+0x18d0), 0xb0 (view+0x18d0), 0xae (view+0x1840), 0xad (view+0x17c0), 0xb2 (view+0x18d0),
  0x54 (view+0x1840 or 0x18d0), 0xac (view+0x18d0), 0xa1 (view+0x1420), 0xa2 (view+0x17c0),
  0xa3/0xa4 (view+0x1750), 0xb5 (view+0x1410), 0xc6 (view+0x1800).
  Flag/arg gates seen in that body: `test r14b, 2` (r14d = r9d = flags), `and r12d, 0x400` (r12d = r14d & 0x400),
  `test r15b, r15b` (r15d = byte [rsp+0x80], the 5th arg), `test byte ptr [rsi+0xcc8], 1`, and global-dword checks.
- 2026-12-15 static trace of the volumes argument (probe.py, `.venv-re/bin/python tools/xmatch/probe.py`):
  - `0x2d01ca2 lea rdx,[rbp+0x30]` / `0x2d01ca6 mov rcx,rbx` / `0x2d01ca9 call 0x2c9b8b0`
    (view = rbx, dest = the query descriptor).
  - `0x2d01cc9 lea rcx,[rbp+0x30]` / `0x2d01ccd call 0x2e04490` / `0x2d01cd2 mov [rbp-0x70],rax`.
  - `0x2d022a5 mov rax,[rbp-0x70]` / `test` / `je` / `0x2d022b4 mov rdx,rax` / `0x2d022ba call 0x2e02ee0`.
  - `0x2e04490` allocates a 0x20 object tagged `VisibleVolumeContext` (`0x2e0449c lea r8,'VisibleVolumeContext'`,
    `0x2e044a9 call 0x2af8650`), zeroes it, allocates 0x4800 tagged `VisibleVolumeList`
    (`0x2e044cc lea r8,'VisibleVolumeList'`, `0x2e044e0 call 0x2af8650`), stores the list at `[rbx]`,
    then runs the world query `CameraQueryVolumes Visible` (`0x2e0451a lea rdx,'CameraQueryVolumes Visible'`,
    `0x2e04542 call 0x2cff2f0`; result at `[rbx+0x10]`, `0x2e04547`).
  - `0x2c9b8b0`: `0x2c9b8c0 call 0x2c775b0` then `jmp 0x2c96ac0` (both with rcx=view, rdx=dest).
  - `0x2c775b0`: `0x2c775b4 test byte ptr [rcx+0x438], 2`; if clear `0x2c775c0 lea r8,[rcx+0x280]`,
    `0x2c775c7 lea rdx,[rcx+0x2e0]`, `jmp 0x30f4f70` (stored frustum); else computes from `view+0x3f0..0x434`.
  - `0x2c96ac0`: `0x2c96ad7 cmp byte ptr [rcx+0x11d0], 0` / `0x2c96ae4 je 0x2c96eb4`; the box path reads
    `view+0x11a0/0x11a4/0x11a8/0x11b8/0x11bc/0x11c0/0x11c4/0x11c8/0x11cc` (e.g. `0x2c96b1b vmovss xmm6,[rcx+0x11a8]`,
    `0x2c96b53 vmovss xmm10,[rcx+0x11a0]`); the common tail at `0x2c96eb4 mov eax,[rsi+0x11f4]` /
    `0x2c96ed1 lea rdx,[rsi+0x11dc]` walks up to 2 vec4 at `view+0x11d4`.
  - `0x2c9ab70` writes the override: `0x2c9ab8a lea rax,[rcx+0x11f4]`, `0x2c9ab91 mov [rax],r8d`
    (count clamped to 0..2 at `0x2c9ab7d..0x2c9ab86`), then `0x2c9aba0 vmovups xmm0,[rdx]` /
    `0x2c9aba4 vmovups [rcx+rdx+0x11d4],xmm0`.
  - `0x2e02ee0` reads from the volumes context: `0x2e02f46 mov rcx,[rdx+0x10]` then `call 0x2a71fc0`
    (releases the query-result handle), `0x2e02f4f mov edx,[rsi+0x18]` (count), `0x2e02f5a mov r14,[rsi]`
    (list), and rewrites `[rsi+0x18]` at `0x2e02fe3`. From the view: `0x2e02f65 cmp byte ptr [r15+0x13f8],bl`,
    `0x2e02f6e mov r12,[r15+0x1a00]` (per-view occlusion object), `0x2e02f7a cmp byte ptr [r12+0x184],bl`,
    `0x2e02f87 vmovsd xmm0,[r15+0x30]` / `0x2e02f92 mov eax,[r15+0x38]`. Per volume: `0x2e02fa3 mov eax,[rdx+0x80]`
    (`shr 8`, bit 0), and when clear `0x2e02fb5 lea r8,[rdx+0x50]` / `0x2e02fbc call 0x2bcff30`.
  - `0x2bcff30` is pure math (transforms a point by the volume's matrix, `0x2bd0090`); it does not read
    per-view buffers, so a foreign volume set does not crash there.

## Proposal
- Candidates for the map tint: ColorVolumes (0x79) and ColorScope (0xdf). Neither is queued by display_setup. "WorldMapColor" has no RIP references in code, so it is probably a data-driven parameter name (material or volume), not a code path.
- "WorldMapColor" (0x8840928) sits in the material/shader parameter name table (string pointers from
  0x8840110 onwards, e.g. `WaterColor`, `ColorVolumeMask`, `ColorVolumeBias`); a VA pointer to it exists
  at file offset 0x883ed48 (RVA 0x8840548). No code refs, so it is a data-driven name, as noted above.
- #488 smallest safe change (see "Proposal: give the eyes the map's colour volumes"): copy the primary
  view's volume-query override fields (`view+0x11a0..0x11f3`, `view+0x11d0`) into each eye view before
  its SubmitScene, so each eye builds its own `VisibleVolumeContext` and no context is shared.

## Open questions
- which pass or shader recolours the map view render
- does copying only `view+0x11a0..0x11f3` suffice, or does the eye's frustum (`view+0x438` bit 2,
  `view+0x3f0..0x434` or `view+0x2e0`/`view+0x280`) and `view+0x11f8..0x1218` also have to match the primary?
- `0x2c9a000` -> `0x2c9ac60` (called from SubmitScene at `0x2d01c52`) consumes `view+0x11d0`/`view+0x11a0..`;
  what it derives from them has not been traced (a guess: a per-view volume-query bounding volume).

## Render command table (audited 2026-12-15)
`0x2c83840` registers every render command: `0x2c78420(table, id=edx, handler=r8, name=r9)`. 250 entries. Decoded with probe.py:

```
0x0 PrepareDepth
0x1 PrepareHalfRes
0x2 GenerateUberBrdfBatches
0x3 PrepareLighting
0x4 ApplyLighting
0x5 SkinFuzzBlend
0x6 LightSources
0x7 CreateGobo
0x8 ModelGBufferDepthBatchPacked
0x9 ModelGBufferDepthBatch
0xa ModelGBufferBatchPacked
0xb ModelGBufferBatch
0xc TerrainGBufferBatch
0xd TerrainAlpha
0xe ModelForward
0xf ModelForwardNoVel
0x10 ModelVoxelize
0x11 ModelAlpha
0x12 ModelCompositeClearDepth
0x13 ModelVelocityDepth
0x14 ModelGeometryOutline
0x17 ModelSoftOutline
0xe2 ModelStencilWrite
0xe3 ModelColorBackup
0xe4 ModelColorRestore
0x29 ModelOverrideDepth
0x20 ModelCopyVelocityDepth
0x21 ModelViewPortalOccluder
0x22 ModelViewPortalMask
0x23 ModelRenderQueries
0x24 ModelSyncQueries
0x25 ModelFurShellGBufferDeferred
0x26 ModelFurVoxelize
0x28 ModelWater
0x2a ModelObjectShadows
0x2b ModelRemoveHeroZBias
0x2c ModelStrands
0x2d ModelStrandShadows
0x2e ModelStrandCopy
0x2f ModelStrandSkinning
0x30 ModelStrandSimulation
0x32 ModelStrandAsyncBegin
0x33 ModelStrandAsyncEnd
0x34 ModelSkinningRegistry
0x35 ModelSubsetRegistry
0x36 ModelTriSort
0x37 ModelWetnessMasks
0x38 MaterialRegistry
0x39 SceneObjectRegistry
0x3a ProceduralSceneObjectRegistry
0x3b SceneObjectRegistryFixup
0x3c HibernateObjectRegistry
0x3d ImpostorHQModelRegistry
0x3e UpdateLodTransition
0x1b ModelMaterialAuxiliary
0x6b VolumeShadowCaster
0x3f Impostor
0x40 ImpostorMaterialDepthATest
0x41 ImpostorMaterial
0x6c ImpostorShadowCaster
0x42 ImpostorHQModel
0x43 ImpostorHQModelAlpha
0x46 DecalTextureSpace
0x47 DecalProjected
0x48 DecalTrailUVs
0x49 DecalGBuffer
0x4a DecalForward
0x4b DecalDebug
0x4c DecalSetMeshSplatTarget
0x4d DecalInitMeshSplat
0x4e VisualEffectsOverdraw
0x4f VisualEffectsLighting
0x50 VisualEffectsUpdate
0x51 VisualEffects
0x52 VisualEffectsMotionBlur
0x53 ScreenSpaceReflection
0x6d ModelShadowCasterOpaque
0x6e ModelShadowCasterAlpha
0x6f ModelShadowCasterCustom
0x70 TerrainShadowCasters
0x54 RadianceCapture
0x55 RtShadow
0x56 GenerateSSAO
0x57 GenerateHBAOPlus
0x58 GenerateXeGTAO
0x59 CleanupXeGTAO
0x5a GenerateRTAO
0x5b CleanupRTAO
0x5c AmbientShadow
0x5d SetupAO
0x5e UpsampleAO
0x5f BlendedRayTracing
0x60 PostModelOpaque
0x61 PreAlphaSetup
0x63 AsyncClears
0x64 DebugLightShells
0x65 DebugLightShadowResolution
0x66 DebugLightGrid
0x67 DebugEnvProbes
0x68 DebugEnvProbeTexture
0x69 DebugAmbientShadowPrims
0x6a ReferenceGi
0x8b DisplayHeatMap
0x71 ShadowMapCoverageOcclInit
0x72 ShadowMapCoverageOcclCopy
0x73 ShadowCacheUpdate
0x74 FillLightLookup
0x75 DisplayLightLookup
0x76 InitEnvProbeLookup
0x77 FillEnvProbeLookup
0x78 CleanEnvProbeLookup
0x79 ColorVolumes
0x82 SetRenderTarget
0x83 SetGBufferUAVRenderTarget
0x84 RestoreRenderTarget
0x85 ViewContextInit
0x86 ClearDepthStencil
0x87 ClipWindowInit
0x81 SetShadowMapTarget
0x88 CombineGBufferReflectance
0x89 FullScreenDebug
0x8c CopyToDisplay
0x8e CopyMiscToGBufferSpecular
0x8d CopyMiscToGBufferDiffuse
0x8f ProcessQueries
0x90 ShareQueryVisbility
0xa1 FogInit
0xa2 Fog
0xa3 VolumetricFogInitialize
0xa4 VolumetricFogFinalize
0xa5 VolumetricFogBackfaces
0xa6 VolumetricFogFrontfaces
0xa7 VolumetricMaterials
0xa8 FogVolumes
0xa9 Wind
0xaa WindVolumes
0xab LightShafts
0x7a VolumeFlags
0x7b WeatherApplyWetSurfaces
0x7c WeatherGSplashUpdate
0x7d WeatherGSplashRender
0x7e WeatherParticles
0x7f WeatherRipples
0x80 ForceFields
0xac ToneMap
0xad LocalToneMap
0xae ComputeLuminanceEarly
0xaf PrepareSrgbOverlay
0xb0 Smaa
0xb1 TemporalAa
0xb2 Upscale
0xb3 DepthOfField
0xb4 AccurateAlphaFinalize
0xb5 MotionBlurApply
0xb6 RadialBlur
0xb7 TextureRender
0xb8 RTTextureTransfer
0xb9 RTTextureConvert
0xba RTCreateAlphaMaskFromDepth
0xbb CopyWithClamp
0xbc CopyForCapture
0xbd CopyCubeFaceToLatLong
0xbe CopyResource
0xbf CopySubresourceRegion
0xc0 CopySubresourceRegionDepth
0xc1 CopyVelocityDepth
0xc2 CacheVelocityDepth
0xc3 UpdateSubresource
0xc4 InitTextureResource
0xc5 OcclDepthBufferSample
0xc6 OcclCoverDropouts
0xc7 OcclVisualizeCoverage
0xc8 OcclDepthBufferReadback
0xc9 MaterialSplines
0xca WinGPUResources
0xcb WinGPUReadPixel
0xcc UpdateEnvProbes
0xcd EnvProbeMipGen
0xce LightGridGlobalUpdate
0xcf LightGridLookupUpdate
0xd0 LightGridBlend
0xd1 LightGridViewUpdate
0xd2 ProxyLightUpdate
0xd3 ProxyLightStatReadback
0xd4 Bink
0xd5 BinkFullscreenExclusive
0xd6 IdleDelay
0xd7 PrepareImpostorTextures
0xd8 DilateImpostorTextures
0xd9 OffscreenTexture
0xdb GatherStats
0xdc Profiles
0xdd ClearProbeMaxDepth
0xde ProbeMaxDepth
0xdf ColorScope
0xe0 AlphaDepthBackup
0xe1 DepthRestore
0xda TextureReadBack
0xe6 DebugDumpTexture
0xe7 StencilDepthEqual
0xe8 CompressBC6h
0xe9 AsyncComputeJob
0x98 GBufferBackfaceDepthInit
0xea ScreenDebugBlur
0xeb HFPlayerRendering
0xec MaterialToRenderTarget
0x99 AVMaterialQueryResolve
0x9a AVMaterialQueryReadBack
0x9b AVMaterialQueryColorVolume
0x9c AlphaCompositeHalf
0x9d AlphaCompositeQtr
0x9e AlphaPreWater
0x91 SkyInit
0x92 GBufferSkyInit
0x93 SkyModels
0x94 SkyCover
0x95 SkyBox
0x96 SkyBackground
0x97 SunDisc
0x9f SkyVolumetricClouds
0xa0 SkyVolumetricCloudsFinalize
0x11d DeformableBindResources
0x11e DeformableSetTarget
0x11f DeformableFinalize
0x120 Terrain
0x121 WaterReadbackSubmit
0x122 WaterMaterialRipples
0x123 WaterUpdatePole
0x124 WaterDynamics
0x125 WaterSimulation
0x126 RiverSimulation
0x127 WaterRendering
0x128 WaterPostProcess
0x129 WaterPostTonemap
0x12a WaterDebug
0xed LandscapeRendering
0xee LandscapeShadowRendering
0xef LandscapePaint
0xf0 LandscapeCopyPaintTexture
0xf1 LandscapePaintLayerPreview
0xf2 LandscapeIdMapComposite
0xf3 LandscapeHeightMapComposite
0xf4 LandscapeDimHighlight
0xf5 LandscapeMousePicking
0xf6 LandscapeDebugRendering
0x12b RayTracingSetResources
0x12c RayTracingReflections
0x12d RayTracingUpdate
0x12e RayTracingFinal
0x12f RayTracingCompactBVH
```

## Live test results (2026-12-15, view_diag + ColorVolumes hook, commit "log which views get ColorVolumes")
- SubmitScene (0x2d01b30) calls the ColorVolumes setup 0x2e02ee0(view_ctx=rcx, volumes=rdx, settings=r8, flags=r9d) at 0x2d022ba, for every view, when the local at [rbp-0x70] is non-null.
- ColorScope (0x2c38d30, called at 0x2d0297e) is gated by a global dword at [rip+0x7461d0e]; it never showed up as relevant.
- Gameplay: primary (idx 0), both eyes and the other offscreen views all pass the SAME volumes pointer.
- Map open (camera y≈2953, looking down): the primary switches to a DIFFERENT volumes pointer; both eyes and the map's own offscreen view (idx -1, owner = itself, flags 0x77ff) keep the gameplay set.
- Experiment: in the hook, pass the primary's (previous frame's) volumes pointer to the eye views while the map is open. Result: the game crashed as soon as the map opened, both times. So the map's volume set cannot just be handed to another view.

## Static trace, 2026-12-15 (#488)

Answers to the four questions. Every claim names the RVA and the instruction(s). Guesses are marked.

### Q1. Where does the volumes argument `[rbp-0x70]` come from?

`[rbp-0x70]` is a `VisibleVolumeContext` built **inside SubmitScene for that one view, every frame**:

1. `0x2d01ca2 lea rdx,[rbp+0x30]` / `0x2d01ca6 mov rcx,rbx` / `0x2d01ca9 call 0x2c9b8b0` fills the
   query descriptor at `[rbp+0x30]` from the view (rbx).
2. `0x2d01cc9 lea rcx,[rbp+0x30]` / `0x2d01ccd call 0x2e04490` / `0x2d01cd2 mov qword ptr [rbp-0x70],rax`.
3. `0x2d022a5 mov rax,[rbp-0x70]` / `0x2d022ac je 0x2d022bf` / `0x2d022b4 mov rdx,rax` /
   `0x2d022ba call 0x2e02ee0` (the ColorVolumes render-command setup).

`0x2e04490` (only caller is SubmitScene at `0x2d01ccd`) is the context builder:
- `0x2e0449c lea r8,[rip+...]` -> `'VisibleVolumeContext'`; `0x2e044a6 lea ecx,[rdx+0x20]`;
  `0x2e044a9 call 0x2af8650` (tagged allocator; `0x2af8650` forwards to `0x3139400` with the allocator
  global `0xbf5d828`). `0x2e044c4 vpxor`/`0x2e044c8 vmovups ymmword ptr [rax],ymm0` zeroes it.
- `0x2e044cc lea r8,[rip+...]` -> `'VisibleVolumeList'`; `0x2e044d3 mov edx,0x10`; `0x2e044d8 mov ecx,0x4800`;
  `0x2e044e0 call 0x2af8650`; `0x2e044e7 mov [rbx],rax` (list base).
- `0x2e0451a lea rdx,[rip+...]` -> `'CameraQueryVolumes Visible'`; `0x2e04526 lea rcx,[rip+...]` (global
  `0xc2d2480`); `0x2e04501 mov r9,rdi` (the descriptor); `0x2e04542 call 0x2cff2f0`;
  `0x2e04547 mov [rbx+0x10],rax` (query result handle). `0x2e0454b mov rax,rbx` returns the context.

The descriptor itself is the view's camera/query region. `0x2c9b8b0` is a two-step wrapper
(`0x2c9b8c0 call 0x2c775b0`, then `jmp 0x2c96ac0`, both rcx=view, rdx=dest):
- `0x2c775b0` picks the frustum source: `0x2c775b4 test byte ptr [rcx+0x438], 2`; if clear,
  `0x2c775c0 lea r8,[rcx+0x280]` / `0x2c775c7 lea rdx,[rcx+0x2e0]` / `jmp 0x30f4f70`; if set it rebuilds
  from `view+0x3f0..0x434`.
- `0x2c96ac0` adds the per-view volume-query override:
  `0x2c96ad7 cmp byte ptr [rcx+0x11d0], 0` / `0x2c96ae4 je 0x2c96eb4`. The box path reads
  `view+0x11a0..0x11cc` (`0x2c96b1b vmovss xmm6,[rcx+0x11a8]`, `0x2c96b2c vmovss xmm7,[rcx+0x11a4]`,
  `0x2c96b39 vmovss xmm8,[rcx+0x11cc]`, `0x2c96b46 vmovss xmm9,[rcx+0x11c8]`,
  `0x2c96b53 vmovss xmm10,[rcx+0x11a0]`, plus `+0x11b8/+0x11bc/+0x11c0`). Both paths meet at
  `0x2c96eb4 mov eax,[rsi+0x11f4]` / `0x2c96ed1 lea rdx,[rsi+0x11dc]`, which walks up to 2 extra vec4
  at `view+0x11d4` (first read `[rdx-0x18]` = `view+0x11d4`).

**What decides it differs for the primary while the map is open:** the primary's own
volume-query override fields are written by map-viewer code (Q3), so its `CameraQueryVolumes Visible`
query returns the map's colour volumes; our eye views never receive those fields, so their query stays
frustum-only. (Guess: the primary's map camera at y≈2953 also widens the frustum, which may add
volumes on its own; the override writes below are the direct, code-level cause.)

### Q2. What `0x2e02ee0` reads, and why a foreign volumes set crashes

Entry `0x2e02ee0`: `0x2e02f40 mov rsi,rdx` (volumes), `0x2e02f43 mov r15,rcx` (view).

From the **volumes** object (rdx/rsi):
- `0x2e02f46 mov rcx,[rdx+0x10]` / `0x2e02f4a call 0x2a71fc0`: releases the query-result handle stored at
  `[rdx+0x10]` (the value `0x2e04490` wrote). `0x2a71fc0` validates a 64-bit handle (index in low dword,
  generation in high dword) against a global table at `0xbf2df70` (stride 0x578).
- `0x2e02f4f mov edx,[rsi+0x18]` (count); `je 0x2e0424d` when zero.
- `0x2e02f5a mov r14,[rsi]` (list base); loop `0x2e02fa0 mov rdx,[r14]` walks it.
- `0x2e02fdc sub rdi,r13` / `sar rdi,3` / `0x2e02fe3 mov dword ptr [rsi+0x18],edi`: the context's own
  count is **rewritten in place** with the filtered count.

From the **view** (rcx/r15):
- `0x2e02f65 cmp byte ptr [r15+0x13f8],bl` (a gate).
- `0x2e02f6e mov r12,[r15+0x1a00]` (per-view occlusion object), `0x2e02f7a cmp byte ptr [r12+0x184],bl`.
- `0x2e02f87 vmovsd xmm0,[r15+0x30]` / `0x2e02f92 mov eax,[r15+0x38]` (a vec3).
- Per volume `rdx`: `0x2e02fa3 mov eax,[rdx+0x80]` / `shr eax,8` / `test al,1`; if bit 0 of byte 1 is
  clear and the occlusion object exists, `0x2e02fb5 lea r8,[rdx+0x50]` / `0x2e02fb9 mov rcx,r12` /
  `0x2e02fbc call 0x2bcff30`, keeping the volume only when `al != 0` (`0x2e02fc3 je 0x2e02fcf`).
  `0x2bcff30` is pure math (transforms a point by the volume's matrix and calls `0x2bd0090`); it reads no
  per-view buffers, so the foreign set does not crash inside it.

**Why sharing crashes** (the live experiment passed the primary's *previous-frame* pointer):
- the context and its list are tagged allocations (`'VisibleVolumeContext'`/`'VisibleVolumeList'`) whose
  lifetime belongs to the frame that built them; a previous-frame pointer is dangling;
- `0x2e02f46` releases `[rdx+0x10]` **once per view that runs the command**, so the same handle is
  released by the primary and again by each eye; and `0x2e02fe3` overwrites the shared `[rdx+0x18]`.
This is an ownership/lifetime problem, not a per-view dependency: a foreign set does not crash because
`0x2e02ee0` needs the *owning* view.

### Q3. The code that switches the primary to the map's set

The map viewer is the state machine at `0x35d4170` (keyed on byte `[this+0x48]`), tail-jumping to
`0x35d4730` at `0x35d46c9`. In state 1 it creates the map's own offscreen view:
`0x35d4613 call 0x2c9c590` (create offscreen view; `0x2c9c590` allocates 0x1dbb0 bytes tagged
`'AllocateOffscreenTexture'` and memsets it at `0x2c9c60f`), `0x35d4618 mov [rsi+0x58],rax`,
`0x35d465f call 0x2c654d0` (view setup).

Two sites write the per-view volume-query override:
- `0x35d4730` (the map's own view): `0x35d4746 mov rcx,[rcx+0x58]`; checks `view+0x1dae4` bit 1 and
  `view+0x1e28`; `0x35d5186 mov rax,[rdi+0x58]`; `0x35d519a vmovups [rax+0x11f8],xmm0`;
  `0x35d51b4 vmovups [rax+0x1208],xmm0`; `0x35d51ef mov rcx,[rdi+0x58]`;
  `0x35d51f3 call 0x2c9ab70` (view, count, array).
- `0x35d78c0` (a pool view): `0x35d79d9 call 0x3160270` (world query around the map camera), loop
  `0x35d79f0..0x35d7a4c`; `0x35d7a5f lea rcx,[rip+...]` (global `0xc2ca220`, the ViewContextManager),
  `0x35d7a66 call 0x2c9ced0` (returns the pool view at `mgr + index*0x1e20`, `0x2c9ced9..0x2c9cef3`),
  then `0x35d7ab5 call 0x2c9ab70(view, count, array)`. `0x35d78c0` is registered as a callback
  (`0x15d8910`/`0x15d8ce0` -> `jmp 0x35d78c0`).

`0x2c9ab70` is the setter: `0x2c9ab8a lea rax,[rcx+0x11f4]` / `0x2c9ab91 mov dword ptr [rax],r8d`
(count clamped to 0..2 by `0x2c9ab7d..0x2c9ab86`), then `0x2c9aba0 vmovups xmm0,[rdx]` /
`0x2c9aba4 vmovups xmmword ptr [rcx+rdx+0x11d4],xmm0` copies up to 2 vec4 to `view+0x11d4`.

So the primary view's `view+0x11f4`/`view+0x11d4` (and the map view's `view+0x11f8`/`view+0x1208`) are the
"switch". Our eyes are created zeroed, so `view+0x11d0 = 0` and `view+0x11f4 = 0` (`0x2c9c590` memset), and
nothing copies these fields into them.

### Q4. Smallest safe change for the mod

**Recommended: copy the primary's volume-query override fields into each eye view, before its
SubmitScene, so each eye builds its own context.** Do it in `place_eyes()` (`stereo_rig.cpp`), which the
`offscreen_render_setup` (`0x2d01600`) hook runs at `0x2afb395`, i.e. before the eyes' SubmitScene inside
`0x2d01600` and before the primary's SubmitScene at `0x2afb45e`.

- Primary view pointer: `read_ptr(g_addrs.view_context_manager_global)` (the manager global `0xc2ca220`;
  pool view 0 is `[mgr]`, stride `0x1e20`).
- Copy, primary -> each eye: `view+0x11a0` (48 bytes box), `view+0x11d0` (byte flag),
  `view+0x11d4` (32 bytes, 2 vec4) and `view+0x11f4` (int count). New constants, e.g.
  `kViewVolumeBoxOff = 0x11a0`, `kViewVolumeFlagOff = 0x11d0`, `kViewVolumePtsOff = 0x11d4`,
  `kViewVolumePtCountOff = 0x11f4`.
- Then each eye's own `0x2e04490` query includes the map's volumes and every eye owns its own
  `VisibleVolumeContext`, so nothing is double-released and no frame-temp pointer is shared.
- Timing: the primary's fields are written by the map callback during the frame; copying at
  `0x2afb395` may use the previous frame's values (<= 1 frame late), which is acceptable for a static map
  tint. If that shows, move the copy to a hook that runs just before the eyes' SubmitScene.

**What could still crash / be wrong:**
- If the eye's frustum fields (`view+0x438` bit 2, `view+0x3f0..0x434` or `view+0x2e0`/`view+0x280`) do
  not match the primary's, the query region still differs and the eyes may still miss (or over-fetch)
  volumes. A follow-up copy of those fields may be needed.
- `view+0x11f8..0x1218` are also written by the map (`0x35d519a`/`0x35d51b4`) on its own view; if the
  primary carries them too, they may need copying. Not traced.
- `0x2c9a000` -> `0x2c9ac60` (SubmitScene `0x2d01c52`) consumes `view+0x11d0`/`view+0x11a0..`; setting
  them on the eyes makes that path run for the eyes too. Not traced (guess: a derived query volume).
- The eye's own occlusion object `view+0x1a00` is used for volumes without the `[vol+0x80]` bit; that
  test is pure math, so it should be safe, but it is per-view state.
- No code change was made here (static analysis only); this needs a device run to confirm.

**Rejected alternatives.** Handing the primary's context pointer to the eyes is unsafe for the lifetime
reasons in Q2 (confirmed by the live crash). Calling `0x2e04490` a second time with the *primary's*
descriptor would also build a separate context, but the descriptor is a SubmitScene stack local and is
not retained; re-deriving it is more invasive than copying the four fields.

## Live check of the round-1 proposal (2026-12-15) — DISPROVED
- Read from live game memory with the map open: the primary view (idx 0) has `+0x11d0` = 0 and `+0x11f4` = 0,
  the same as both eye views. The map does NOT set the volume-query override on the primary.
- Copying `+0x11a0..0x11f7` from primary to eyes every frame: no crash, no change (map ground still white).
- Key facts from the ColorVolumes hook (0x2e02ee0, args view, volumes, settings, flags):
  - Gameplay: primary, both eyes and all other offscreen views pass the SAME volumes pointer every frame
    (e.g. 0x80805D60). So it is not a fresh per-view object; it looks shared or cached.
  - Map open: ONLY the primary passes a different pointer (0x807F0000). The eyes and the map's own offscreen view
    (idx -1, owner = itself, flags 0x77ff) keep the gameplay pointer.
  - Passing the primary's map-time pointer to the eyes crashed the game as soon as the map opened.
  - Primary display_setup flags with the map open: 0xffff -> 0xfced. The map camera matches the primary camera.

## Round 2, static trace (DeepSeek Flash 4.1, 2026-12-15; ran out of steps, copied from its final reply)

**Q1 — what `0x2e04490` returns.** It allocates a *fresh* 0x20 `VisibleVolumeContext` per call (`0x2e0449c` tag, `0x2e044a9` alloc) plus a 0x4800 `VisibleVolumeList` (`0x2e044e0`), from the global allocator `0xbf5d828` via `0x2af8650` → `0x3139400`. That allocator is initialised as `'Scratch Stack Persistent'` (`0x2af841d`/`0x2af8441`), i.e. a scratch stack, not a cache or world object. **The brief's premise is wrong**: the identical `volumes` pointer across views is scratch reuse — SubmitScene saves the scratch tops at `0x2d01c74`/`0x2d01c80` (`0x2d01c7c`/`0x2d01c88`) and restores them at `0x2d029fa`…`0x2d02a53`, so every view reuses the same block. Round-1's "built fresh per view" reading stands. The query is `0x2cff2f0` (type `r8b=2`, manager global `0xc2d2480`, slot `mgr+0x7b38+2*0x2d0`, handle via `0x2a71ba0`, released by `0x2a71fc0` at `0x2e02f46`).

**Q2 — inputs.** The descriptor is built only from the view: `0x2c9b8b0` → `0x2c775b0` (frustum source selected by `view+0x438` bit 1: stored `+0x280`/`+0x2e0` via `0x30f4f70`, else computed from `+0x3f0..+0x434`) and `0x2c96ac0` (override box `+0x11d0`/`+0x11a0..0x11cc`, extra points `+0x11f4`/`+0x11d4..0x11f3`). The view index (`+0xf94`) and the flags argument (`r14d`) are **not** read by either; `0x2c9a000` (called at `0x2d01c52` with the flags) writes only `+0x1bxx`/`+0x1cxx`/`+0x1dxx` fields. The override setter `0x2c9aab0` (box) is called **only** from `0x2c65b50`, which is called **only** from `0x2d01600` for the 8 offscreen slots (`mgr+0x30`) and only when the view has an `'OffscreenTexture/Mirror'` object (`+0x1db40`, set by `0x2c652d0`) or a `'Portal'` object (`+0x1dba0`, set by `0x2c654d0` — the map sets it on its own view at `0x35d465f`/`0x35d52b5`). The primary is pool view 0 (`[0xc2ca220]`), submitted from the frame loop `0x2afa730` → `0x2d01b45e`, never through `0x2c65b50`, so it never gets the box — matching the live read of `+0x11d0 = 0`. The points setter `0x2c9ab70` is called from `0x35d78c0` (`0x35d7ab5`) and `0x35d4730` (`0x35d51f3`).

**Q3 — why sharing crashes.** The context/list live on the scratch stack and are popped at the end of that view's SubmitScene; the frame also resets the scratch tops (`0x2af87f0`/`0x2af8820` called from `0x2afa730`). A pointer from another view/frame therefore points at reused memory: `0x2e02f46` releases the handle again (`0x2a71fc0` validates index/generation against `0xbf2df70`), `0x2e02fe3` rewrites the shared count, and `0x2e02f4f`/`0x2e02f5a` then walk an arbitrary count/list, dereferencing garbage in `0x2bcff30`.

**Q4 — smallest change.** Still to be written up. The evidence points to a *diagnostic* first (log `ctx+0x18` count and the first list pointers at `ctx+0` for the primary vs the eyes, plus `view+0x438`, the frustum block and `+0x11a0..0x11f7`), because no input that decides the volume set is currently known to differ; copying the primary's *inputs* (never the pointer) is the only safe code change, and copying the frustum is risky since it also feeds the eyes' projection.

