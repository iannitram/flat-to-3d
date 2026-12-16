# Death Stranding 2: `RenderSystem` Creation, Ownership, Vtable, and Render Targets (#446)

Static offline analysis of `.re/DS2.exe` (Decima, PE32+ x64, image base `0x140000000`, v1.10.89.0). All addresses are **RVAs**.
Confidence tags: **[confirmed]** = direct disassembly/data evidence; **[likely]** = strong structural inference; **[guess]** = hypothesis.

---

## 1. RTTI, Class Hierarchy, and Vtable (`0x3440098`) **[confirmed]**

- **TypeDescriptor**: RVA `0x61b3ee8` -> decorated name `.?AVRenderSystem@@` (at `td + 0x10`).
- **CompleteObjectLocator**: RVA `0x36e4d78` (`vtable - 8` at `0x3440090` holds `0x1436e4d78`):
  - `signature = 1`, `offset = 0x0`, `cdOffset = 0x0`, `pTypeDescriptor = 0x61b3ee8`, `pClassDescriptor = 0x36e4790`, `pSelf = 0x36e4d78`.
- **ClassHierarchyDescriptor**: RVA `0x36e4790`:
  - `attributes = 0x0`, `numBaseClasses = 1`, `pBaseClassArray = 0x36e4780`.
  - Only base class entry is `RenderSystem` itself (BaseClassDescriptor at `0x36e4590`, `mdisp = 0`, `pdisp = -1`, `vdisp = 0`, `numContainedBases = 0`).
- **No base classes, no derived classes, no secondary vtables**:
  - `vt.vtables_for(p, '.?AVRenderSystem@@')` returns only `[('0x3440098', '0x0')]`.
  - Scanning `.rdata` for all references to TypeDescriptor RVA `0x61b3ee8` finds only two hits: `0x36e4590` (its own BaseClassDescriptor, referenced only in its own BaseClassArray `0x36e4780`) and `0x36e4d84` (its own CompleteObjectLocator `0x36e4d78`). Therefore **no class inherits from `RenderSystem`, and `RenderSystem` inherits from no polymorphic base class**.

### Vtable `0x3440098` layout

`RenderSystem` has **only 1 virtual slot** (its virtual destructor). The immediately following qword at `0x34400a0` is the COL (`0x1436e4ae0`) for the next class (`SSRSettingsResource` at `0x34400a8`).

| Slot | Offset | RVA | Function range | Description |
|---:|---:|---|---|---|
| 0 | `+0x00` | `0x25cef10` | `0x25cef10..0x25cef44` | **`RenderSystem::`scalar deleting destructor'`** — calls `RenderSystem::~RenderSystem` (`0x25ceff0`), then if `(edx & 1)` calls `operator delete(this, 0xab0)` (`0x2ac8240`). |

Evidence (`0x25cef10`):
```asm
0x25cef1a  mov  ebx, edx
0x25cef1c  mov  rdi, rcx
0x25cef1f  call 0x25ceff0      ; RenderSystem::~RenderSystem
0x25cef24  test bl, 1
0x25cef27  je   0x25cef36
0x25cef29  mov  edx, 0xab0     ; sizeof(RenderSystem) = 0xAB0
0x25cef2e  mov  rcx, rdi
0x25cef31  call 0x2ac8240      ; sized operator delete
```

### All code references to vtable `0x3440098`

`probe.xrefs([0x3440098])` returns exactly **two** sites in `.text`:
1. `0x25cde16` in `0x25cddf0` (`0x25cddf0..0x25cef07`): `lea rcx, [rip + 0xe7227b]` — **`RenderSystem::RenderSystem` (constructor)**.
2. `0x25cf006` in `0x25ceff0` (`0x25ceff0..0x25cf877`): `lea rax, [rip + 0xe7108b]` — **`RenderSystem::~RenderSystem` (destructor)** (restores vtable before tearing down members).

---

## 2. Allocation Site, Size, and Ownership **[confirmed]**

- **Object size**: **`0xAB0` bytes (2,736 bytes)** — confirmed both at allocation (`0x6754d8: mov ecx, 0xab0`) and at deletion (`0x25cef29: mov edx, 0xab0`).
- **Single constructor call site in the binary**: `probe.callers(0x25cddf0)` returns exactly **one** call site: **`0x675515`** inside function **`0x6740c0`**.
- **Global singleton pointer**: **`0x6f366c0`** (`g_RenderSystem`), written right after construction at `0x675526`:

```asm
0x6754d8  mov  ecx, 0xab0
0x6754fb  call 0xa19d0                          ; allocate 0xAB0 bytes
0x675500  test rax, rax
0x675503  je   0x67551c
0x675505  mov  rdx, qword ptr [rip + 0x5bca6bc] ; ->0x623fbc8 (engine/render device singleton)
0x67550c  xor  r9d, r9d
0x67550f  xor  r8d, r8d
0x675512  mov  rcx, rax
0x675515  call 0x25cddf0                        ; RenderSystem::RenderSystem(this, g_623fbc8, 0, 0)
0x67551a  jmp  0x67551f
0x67551c  mov  rax, r13                         ; r13 = 0
0x67551f  mov  rcx, qword ptr [rip + 0x5bca6a2] ; ->0x623fbc8
0x675526  mov  qword ptr [rip + 0x68c1193], rax ; ->0x6f366c0 = g_RenderSystem
```

- `0x6f366c0` has **618 xrefs** across `.text` (subsystem-wide global singleton): **only 1 write** (`0x675526`), and 617 reads or null-checks (`0x23ffe73`, `0x23ffed9`, `0x268e88f`).
- Immediately after storing `0x6f366c0`, `0x6740c0` reads the display/window dimensions from `[g_623fbc8 + 0x868cb0]` (`+0x30`, `+0x34`) or fallback `[g_623fbc8 + 0x868cd0]` / `+0x868cd4`, populates a config struct on the stack (`[rsp+0x50..0x66]`), and calls **`0x25d0310(RenderSystem*, &config)`** (at `0x67558e`) to initialize render targets/resolution.

---

## 3. Crucial Clarification on `SceneRendererDeferred::SetViews` List Entry (`0x25D40AC`) **[confirmed]**

Static inspection of the caller of `SceneRendererDeferred::SetViews` (`0x25d3540`, call at `0x25d40a8`, return `0x25d40ac`) reveals why the live probe saw `RenderSystem` in `list[0]` and why passing `{RenderSystem*, RenderSystem*}` with `count=2` crashed immediately:

The `list` parameter (`rdx`) passed to `SetViews` is **NOT** an array of 8-byte `RenderSystem*` pointers — it is an array of **16-byte (`0x10`-byte) pairs**:
```c
struct SetViewsEntry {
    RenderSystem* render_system; // +0x00 (same RenderSystem* for every entry!)
    ViewRecord*   view_record;   // +0x08 (0xA60-byte per-view struct from [RenderSystem+0x8f0]->data + i*0xA60)
};
```

Evidence (`0x25d3feb..0x25d40a8`, `rbx = RenderSystem*`):
```asm
0x25d3feb  mov    rdi, qword ptr [rbx + 0x8f0]  ; DynArray of 0xA60-byte view records ([rdi]=count, [rdi+8]=data)
0x25d400e  movsxd r13, dword ptr [rdi]          ; r13 = view count
0x25d401b  shl    esi, 4                        ; alloc count * 0x10 bytes from scratch ([g_623fbc8+0x1a180])
...
0x25d4060  movsxd rax, r9d                      ; i = 0..r13-1
0x25d4063  lea    rdx, [rdx + 0x10]             ; advance pair pointer by 16 bytes
0x25d4067  imul   rcx, rax, 0xa60               ; view_record = data + i * 0xA60
0x25d406e  inc    r9d
0x25d4071  add    rcx, qword ptr [rdi + 8]
0x25d4075  mov    qword ptr [rdx - 8], rcx      ; entry[i].view_record   = &views[i]
0x25d4079  mov    qword ptr [rdx - 0x10], rbx   ; entry[i].render_system = rbx (same RenderSystem*)
0x25d407d  sub    r10, 1
0x25d4081  jne    0x25d4060
0x25d408b  lea    rax, [rbx + 0x28]             ; a5 = RenderSystem + 0x28
0x25d408f  lea    r9,  [rbx + 0xd8]             ; a4 = RenderSystem + 0xd8
0x25d4096  mov    qword ptr [rsp + 0x20], rax
0x25d409b  mov    r8d, r13d                     ; count
0x25d409e  mov    rdx, r11                      ; SetViewsEntry[count]
0x25d40a1  mov    rcx, qword ptr [rcx + 0x10]   ; SceneRendererDeferred*
0x25d40a8  call   qword ptr [r10 + 0x18]        ; SetViews(renderer, pairs, count, rs+0xd8, rs+0x28)
```

## 4. `RenderSystem::RenderSystem` Constructor (`0x25cddf0..0x25cef07`) **[confirmed]**

Signature at the sole call site (`0x675515` in `0x6740c0`, called from `0xa168f` in `0xa1610`):
```c
RenderSystem* RenderSystem::RenderSystem(RenderSystem* this, void* g_623fbc8, void* a3 /*=0*/, int a4 /*=0*/);
```
(Notice `0x25cddf0` saves `r9d` to `[rsp+0x20]` and `r8` to `[rsp+0x18]`, while loading `g_623fbc8` directly from global `0x623fbc8` at `0x25cde09` and storing it at `[this + 0xa0]` at `0x25cde41`.)

### Member initialization and sub-allocations (`0x25cde09..0x25cec68`)
- `0x25cde16` / `0x25cde7a`: stores primary vtable `0x3440098` at `[this + 0x00]`.
- `0x25cde23..0x25ce777`: zero-initializes the entire `0xAB0`-byte layout (including all embedded `0x58`-byte render-target structs at `+0xD8, +0x130, +0x188, +0x1E0, +0x2B8, +0x310, +0x418, +0x470`, plus default float/int constants at `+0x4D0..+0x54F`, `+0x5D4..+0x600`, `+0x980..+0xAA4`; calls `0x1193a0` on `[this + 0xa38]`).
- `0x25ce77b..0x25ce802`: allocates a `0x20`-byte wrapper (stored at `[this + 0xa8]`), which in turn allocates **`SceneRendererDeferred`** (`0x38730` bytes at `0x25ce793..0x25ce7aa`), constructs it via `0x25a4f60(renderer, this)` (vtable `.?AVSceneRendererDeferred@@` at `0x25a4f77`), stores it at `[wrapper + 0x10]`, and calls `0x24ed470()`.
- `0x25ce809..0x25ce94e`: instantiates **12 `IRenderSystemPart`** (base Decima RTTI `0x6044ef0`) subsystems via helper `0x25cef50(this, decima_rtti*, index)`, storing them in the hash map `[this + 0xa58]` and pointer array `[this + 0xa68/+0xa70]`:
  0. `AAResolver` (`0x5fb3830`, size `0x600`) — also cached at `[this + 0xb0]` (`0x25ce94e`)
  1. `RadialBlurRenderer` (`0x5f9a830`, size `0x48`)
  2. `LensFlareRenderer` (`0x44f5010`, size `0xb0`)
  3. `PostProcessCompositorNode` (`0x5f990f0`, size `0x9e0`) — also cached at `[this + 0xb8]` (`0x25ce93f`)
  4. `ParticleGPUEmissionSystem` (`0x5d7df70`, size `0x3a00`)
  5. `KJPOutlineEffectRenderer` (`0x44f4850`, size `0xe8`)
  6. `ComputeSkinningInfo` (`0x6056170`, size `0x14b0`)
  7. `ScreenSpaceVisibilityManager` (`0x6036800`, size `0xa0`)
  8. `EnvironmentProbeRenderer` (`0x5e8b010`, size `0x2e8`)
  9. `WaveParticleRendererSystemPart` (`0x604a6c0`, size `0x130`)
  10. `CapsuleOcclusionRenderer` (`0x5fb3fd0`, size `0x4120`)
  11. `OcclusionBuffer` (`0x604f130`, size `0x1d0`)
- `0x25ce955..0x25cec2e`: allocates and constructs additional owned subsystems:
  - `[this + 0x940]`: `0x870` bytes, initialized via `0x2555f00(obj, SceneRendererDeferred->vtbl[+0x50]())`
  - `[this + 0x948]`: `0x440` bytes (64 × 16-byte entries + metadata)
  - `[this + 0x950]`: `0x1810` bytes (64 × `0x60`-byte entries + count at `+0x1800`)
  - `[this + 0x958]`: `0x20` bytes
  - `[this + 0x938]`: `0x20` bytes, ctor `0x2434f70`
  - `[this + 0x960]`: `0x20` bytes, initialized with `InitializeSRWLock` (`0x2c173b8`)
  - `[this + 0x968]`: `0x100` bytes, **`KnotWaterSurfaceMaskRender`** (vtable `0x34276f0` at `0x25ceb17`)
  - `[this + 0x970]`: `0x1b0` bytes, `InitializeSRWLock` (`0x2c173b8`) + `0x24be770`
- `0x25cec35..0x25cec68`: loops over all 12 `IRenderSystemPart*` in `[this + 0xa70]` and calls virtual slot `+0x10` (`part->vtbl[+0x10](part, this)`).

### Global side-effects / singleton registrations in the constructor (collision hazards!) **[confirmed]**
Running `RenderSystem::RenderSystem` a second time would directly corrupt process-global state at **four** places:
1. **`0x25ceba2`**: `mov qword ptr [rip + 0x3c97c77], rax` -> **overwrites global `0x6266820`** (`g_KnotWaterSurfaceMaskRender`) with the new `KnotWaterSurfaceMaskRender*`.
2. **`0x25cec6a..0x25cedb7`**: appends the 8-byte entry `{0x48020, 0xc0020}` to the global device DynArray at **`[g_623fbc8 + 0xbaa3f0/+0xbaa3f4/+0xbaa3f8]`** (using global allocator `0xa1b8970` on first grow).
3. **`0x25cedb0..0x25cee36`**: **destructively resets a 4,096-entry global handle/object pool**:
   - Loops `esi = 0..0xFFF`: sets bit `0x400000000` in `[0x6f39160 + esi*0x18 + 0x10]`, **atomically decrements refcount and destroys any live object at `[0x6f39160 + esi*0x18]`**, nulls the pointer, clears `[0x6247800 + esi] = 0`, and **pushes `esi` onto the global `uint16` free-list DynArray at `0x6f390f0`** (`0x25cedf2..0x25cee21`) without resetting its count first.
   - Sets global initialized flag **`0x6f390c0 = 1`** (`0x25cee36`).
   - Calling the constructor while a live `RenderSystem` exists would free live GPU/render objects out from under it and double-populate the 4,096-entry free list.
4. **`0x25cee48..0x25ceef2`**: calls virtual `+0xc8` on global **`0x623fbd0`** (args `r8d=0x2081, r9d=0xa, ...`) and stores the returned refcounted object at `[this + 0x9a0]`.

---

## 5. Second Vtable Store (`0x25cf006`): `RenderSystem::~RenderSystem` (`0x25ceff0..0x25cf877`) **[confirmed]**

- Only called from vtable slot 0 (`0x25cef10` scalar deleting destructor, at `0x25cef1f`).
- `0x25cf006`: `lea rax, [rip + 0xe7108b]` (`0x3440098`), restoring the `RenderSystem` vtable at `[this + 0x00]`.
- `0x25cf059`: calls **`0x25cf880`** (render-target/resource teardown).
- Touches/clears additional globals: `g_623fbc8` (`0x25cf05e`), `0x6f38ce0` (`0x25cf0ef`), clears global pointer **`0x62471f8 = 0`** (`0x25cf57b`), and tears down a global worker/sync object at **`0x626e050..0x626e074`** (`0x25cf5f0..0x25cf63c`).
- Frees all sub-allocated subsystems (`[this+0xa8]`, `IRenderSystemPart` array, `+0x938..+0x970`, etc.) via `0x6fa610`, `0x109d80`, `0x2ac8240`, and virtual destructors.
- Global `0x6f366c0` (`g_RenderSystem`) has **only one write** in the entire `.text` (`0x675526` in `0x6740c0`); all other 617 xrefs are reads or null-checks (`0x23ffe73`, `0x23ffed9`, `0x268e88f`).

## 6. Render Target Creation and Size Block (`0x25d0310`, `0x25d7d90`, `0x20bcdb0`) **[confirmed]**

`RenderSystem`'s render targets and resolution block are **not** created in the constructor (`0x25cddf0` only zeroes the structs). They are created and resized by **`0x25d0310`** (`0x25d0310..0x25d2cb0`, single chunk):
```c
void RenderSystem::CreateOrResizeTargets(RenderSystem* this, const RenderConfig* cfg);
```
**Callers** (`probe.callers(0x25d0310)`):
1. `0x67558e` in `0x6740c0` — startup, immediately after constructing `RenderSystem` and writing `g_RenderSystem` (`0x6f366c0`).
2. `0x693e3a` in `0x693c10` — resolution / display mode change.

### 6a. Teardown before recreate (`0x25cf880`)
At `0x25d039e`, `0x25d0310` calls **`0x25cf880`** (`0x25cf880..0x25d01f3`, 6 chunks; also called by `~RenderSystem` at `0x25cf059`). `0x25cf880` destroys the existing render-target pool (`[this + 0xc8]` / `[this + 0xd0]`, zeroing `[this + 0xc8]`, `[this + 0xd0]`, `[this + 0xd8]` at `0x25cfa4c..0x25cfadc`) and releases dependent render-pass buffers and shader/resource handles.

### 6b. Size block (`+0x5B4..+0x5D0`)
In `0x25d0310`:
- `0x25d0370..0x25d0382`: stores input display width/height (`cfg->w` at `[rsi+0]`, `cfg->h` at `[rsi+4]`) into **`[this + 0x5cc]`** and **`[this + 0x5d0]`**.
- `0x25d03a9..0x25d0471`: computes dynamic-resolution scale (`[this + 0x5d4]`, default `1.0f`) and upscaler/output target dimensions into **`[this + 0x5c4]`** and **`[this + 0x5c8]`** (querying globals `0xa1bb550` and `0xa1bb630` when `[this + 0x90]` is 5, 7, or 8).
- `0x25d04a4..0x25d04db`: calls **`0x25d0200(&out_wh, cfg->w, cfg->h, cfg->mode (+8), scale)`**, which applies mode scaling and aligns to 8 pixels (`add eax, 7; and eax, -8` at `0x25d02cb`), then stores the resulting internal render `(w, h)` into both **`[this + 0x5b4/+0x5b8]`** and **`[this + 0x5bc/+0x5c0]`**.
- `0x25d0a4a`: calls **`0x25d5640(this)`** (`0x25d5640..0x25d5e1e`, 7 chunks), which finalizes active/clamped resolution values in `+0x5bc/+0x5c0` and `+0x5c4/+0x5c8` from `+0x5b4/+0x5b8` and `+0x5cc/+0x5d0`.

### 6c. 316-texture render-target pool (`0x25d7d90` -> `0x25d7f00`)
At `0x25d078a`, `0x25d0310` calls **`0x25d7d90(this, cfg)`**:
1. Allocates a stack array of **`0x13c` (316) `0x40`-byte texture descriptors** (`0x4f00` bytes at `[rsp+0xa0]`).
2. Calls **`0x25d7f00`** (`0x25d7f00..0x25df3b8`) to populate all 316 descriptors (`TI_*` render targets: color, depth, G-buffer, shadow atlases, half/quarter-res post, GTAO, SSAO, motion blur, etc.), computing internal render `(r15d, r14d)` via `0x25d0200` alongside display `(edi, esi)`.
3. Calls **`[g_623fbd0]->vtbl[+0x60](g_623fbd0, &desc_slice{descs, 0x13c}, 0x3432350, &this->m_TargetPool (+0xc8))`** (`0x25d7e9e..0x25d7ed0`), where `0x3432350` is a static transient-aliasing table (`uint16` texture index lists terminated by `0xffff`). This allocates the GPU textures and populates the pointer table at **`[this + 0xd0]`**.
4. Calls `0x2574500(&g_60349b0, this)` (`0x25d7edd`).

### 6d. Binding the embedded `0x58`-byte RenderTargetSet structs (`0x20bcdb0`)
At `0x25d0836..0x25d0a42`, `0x25d0310` populates **9 embedded `0x58`-byte RenderTargetSet structs** inside `RenderSystem` by calling **`0x20bcdb0(dst, depth_tex, color0, color1, color2..color7)`**.

Layout of each `0x58`-byte struct (confirmed directly from `0x20bcdb0..0x20bce75` and ctor `0x25cde6b..0x25ce04b`):
- `+0x00`: `uint32 width` = `max(1, (tex->desc->dims & 0x3fff) >> mipLevel)` (`0x20bce1e` / `0x20bce51`)
- `+0x04`: `uint32 height` = `max(1, ((tex->desc->dims >> 15) & 0x3fff) >> mipLevel)` (`0x20bce71`)
- `+0x08..+0x40`: `color_rtv[0..7]` (8 pointers)
- `+0x48`: `depth_dsv` (1 pointer)
- `+0x50`: `uint16 flags` (zeroed in ctor, e.g. `+0x128` for `+0xd8`)

*(Note: this confirms why the live probe observed `(1920, 976)` directly at `+0xD8, +0x130, +0x188, +0x2B8, +0x310, +0x418, +0x470` — those offsets are the `(width, height)` fields at `+0x00/+0x04` of each `0x58`-byte struct, immediately preceded by the previous struct's pointers.)*

| `RenderSystem` offset | Call site | Source pool slot(s) (`[this+0xd0]`) | Descriptor dimensions in `0x25d7f00` | Role / note |
|---|---|---|---|---|
| **`+0x0D8`** | `0x25d0864` | `color0 = [pool+0x38]` (`r13+0x1c0`) | internal `(r15d, r14d)` (`0x25d8843`) | **Passed as `a4` to `SetViews`** (`0x25d408f`) |
| **`+0x130`** | `0x25d089e` | `color0 = [pool+0x10]` (`r13+0x80`), optional `color1 = [pool+0x6c0]` (`r13+0x3600`) if dims match | internal `(r15d, r14d)` (`0x25d874f`) | Matches 1920x976 at 100% scale |
| **`+0x188`** | `0x25d0a42` | `color0 = [pool+0x10]`, `depth = [pool+0x30]` (`r13+0x180`) | color `(r15d, r14d)`, depth `(edi, esi)` (`0x25d87bf`) | Matches 1920x976 |
| `+0x1E0` | *(not in `0x25d0310`)* | zeroed in ctor (`0x25cdf84`) | — | 10th `0x58`-byte slot |
| **`+0x2B8`** | `0x25d08de` | `color0 = [pool+0x00]` (`r13+0x00`) | display `(edi, esi)` (`0x25d8239`) | Matches 1920x976 |
| **`+0x310`** | `0x25d0918` | `color0 = [pool+0x08]` (`r13+0x40`) | display `(edi, esi)` (`0x25d8296`) | Matches 1920x976 |
| `+0x368` | `0x25d0952` | `color0 = [pool+0x48]` (`r13+0x240`) | reduced/scaled resolution (`0x25d85cf`) | Not 1920x976 -> absent from live probe hit list |
| `+0x3C0` | `0x25d098c` | `color0 = [pool+0x50]` (`r13+0x280`) | reduced/scaled resolution (`0x25d867a`) | Not 1920x976 -> absent from live probe hit list |
| **`+0x418`** | `0x25d09c9` | `color0 = [pool+0x738]` (`r13+0x39c0`) | internal `(r15d, r14d)` (`0x25ddc47`) | Matches 1920x976 |
| **`+0x470`** | `0x25d0a06` | `color0 = [pool+0x740]` (`r13+0x3a00`) | internal `(r15d, r14d)` (`0x25ddcde`) | Matches 1920x976 |

After `0x25d5640`, `0x25d0310` calls `SceneRendererDeferred->vtbl[+0x08]()` (`0x25d0a60`) and loops over all 12 `IRenderSystemPart*` calling `part->vtbl[+0x28](part, this, flag)` (`0x25d0a95`). It also writes multiple process-global state pointers (`0xa1a1ea0`, `0xa1a1ed8`, `0xa1a1498`, `0xa1a14a0`, `0x6266848`, `0x62471f8`, `0x6f360e0..0x6f36130`, `0xa1de1d0`, `0xa1e35d4`) and reads `g_RenderSystem` (`0x6f366c0`) directly at `0x25d2bd0`.

### 6e. Field `[RenderSystem + 0x28]` (`a5` to `SetViews`)
`a5 = &RenderSystem + 0x28` (`0x25d408b`) is stored by `SetViews` at `[SceneRendererDeferred + 0x10820]` (`0x25a78a4`) and consumed by `CreateRenderSceneJobGraph` (`0x25a928c`, `0x25a9350`, `0x25a93ec`, `0x25aa855`), which reads `qword ptr [a5]` and `a5 + 8` (passing `a5 + 8` to `0xcff10` / `KJPBVHUpdateJob`). It is shared across all views in a frame (a single pointer, not per-view).

---

## 7. Verification of `SetViews` Consumption of the List (`0x25a7840`, `0x25a8680`) **[confirmed]**

Scanning the entire `.text` section for the 32-bit immediate `0x10810` (`SceneRendererDeferred::m_ViewList`) yields **only three** instructions:
1. `0x25a50ca` in `SceneRendererDeferred::SceneRendererDeferred` (`0x25a4f60`): zeroes `+0x10810`, `+0x10818`, `+0x10820`.
2. `0x25a78ae` in `SceneRendererDeferred::SetViews` (`0x25a7840`): stores `rdx` at `+0x10810`, `r8d` at `+0x10818`, `a5` at `+0x10820`, then loops `i = 0..count-1`:
   ```asm
   0x25a799d  add  r15, 8               ; point to entry[0].view_record (+0x08)
   0x25a79d3  mov  r8, qword ptr [r15]  ; load entry[i].view_record (0xA60-byte ViewRecord*)
   0x25a79ea  call 0x25ac190            ; per-view setup
   0x25a79f1  lea  r15, [r15 + 0x10]    ; stride 0x10 (16 bytes per entry)
   ```
3. `0x25a86b0` in `SceneRendererDeferred` slot 6 (`0x25a8680`): loops `i = 0..count-1` with stride `0x10`:
   ```asm
   0x25a86b0  mov r8, qword ptr [rbx + 0x10810]
   0x25a86cf  mov r8, qword ptr [rsi + r8 + 8]  ; entry[i].view_record (+0x08)
   0x25a8702  call 0x25ac550
   0x25a8709  lea rsi, [rsi + 0x10]
   ```

Neither `SetViews` nor slot 6 even dereferences `entry[i].render_system` (`+0x00`), and the engine itself (`0x25d4079`) fills `entry[i].render_system` with the **same** singleton `RenderSystem*` for every view `i`.

Furthermore, in `0x25d3540`, the scratch buffer allocated at `0x25d3572` (`mov edx, 0x2980`) is sized for **`0x2980 / 0xa60 = 4` view records** (`0xA60` bytes each), populated by copying each input view record from `[r12 + 8] + i * 0xa60` via `0x6978e0` (`0x25d3670..0x25d368c`).

---

## 8. Answers to Key Questions

### Q1. Is there ever more than one `RenderSystem` (or a sibling class sharing its vtable layout)?
**No.** **[confirmed]**
- `RenderSystem` is a strict **process-wide singleton**:
  - `RenderSystem::RenderSystem` (`0x25cddf0`) has exactly **one** call site (`0x675515` in `0x6740c0`, startup).
  - The single instance is stored in global `0x6f366c0` (written once at `0x675526`, read at 617 other sites across the binary).
- It has **no base class**, **no derived classes**, and **no sibling class sharing its vtable layout** (its vtable `0x3440098` has only 1 slot: the scalar deleting destructor `0x25cef10`). The only similarly named RTTI class in the binary is `MenuRenderSystem` (vtable `0x3403810`), which inherits from `MenuSystem` and is unrelated.

### Q2. Could a mod create a second `RenderSystem` safely? (What the constructor needs, what it registers globally, what would collide)
**No — constructing a second `RenderSystem` is unsafe and would corrupt global engine state immediately.** **[confirmed]**
- **What the constructor (`0x25cddf0`) needs**: an `0xAB0`-byte allocation (`0xa19d0`), global `0x623fbc8` (read directly from the global even though also passed in `rdx`), global `0x623fbd0`, global allocator `0xa1b8970`, and `r8=0, r9=0`; followed by `0x25d0310(rs, &RenderConfig)` to allocate its 316-texture pool.
- **What collides if called a second time**:
  1. **`0x25cedb0..0x25cee36` (fatal collision)**: loops `0..4095` over the global object table `0x6f39160` (stride `0x18`), **releasing and destroying live refcounted objects** belonging to the first `RenderSystem`, zeroing `0x6247800[0..4095]`, and appending another 4,096 duplicate free-list indices onto `0x6f390f0`.
  2. **`0x25ceba2`**: overwrites global `0x6266820` (`KnotWaterSurfaceMaskRender*`).
  3. **`0x25cec6a..0x25cedb7`**: appends duplicate `{0x48020, 0xc0020}` entry to `[g_623fbc8 + 0xbaa3f0..+0xbaa3f8]`.
  4. **`0x25d0310` (target creation)**: overwrites globals `0xa1a1ea0`, `0xa1a1ed8`, `0xa1a1498`, `0xa1a14a0`, `0x6266848`, `0x62471f8`, `0x6f360e0..0x6f36130`, `0xa1de1d0`, and reads `g_RenderSystem` (`0x6f366c0`) directly at `0x25d2bd0`.
  5. **Sub-object bloat**: allocates a second `SceneRendererDeferred` (`0x38730` bytes), 12 `IRenderSystemPart` subsystems, and a full 316-texture render-target pool.

### Q3. Is there a lighter "view" type that inherits from the same base and could stand in as a list entry?
**There is no polymorphic base/subclass — and you do NOT need a second `RenderSystem` at all.** **[confirmed]**
- The live probe's assumption that each `SetViews` list entry is an 8-byte `RenderSystem*` was a misreading of a **16-byte (`0x10`-byte) pair**:
  ```c
  struct SetViewsEntry {
      RenderSystem* rs;          // +0x00: the SAME singleton RenderSystem* for every view i
      ViewRecord*   view_record; // +0x08: pointer to a 0xA60-byte plain per-view struct
  };
  ```
- Passing `{RenderSystem*, RenderSystem*}` (16 bytes) with `count = 2` crashed immediately because `SetViews` (`0x25a799d..0x25a79f9`) read `entry[0].view_record` at `list + 8` (getting `RenderSystem*` instead of a `0xA60`-byte `ViewRecord*`) and `entry[1].view_record` at `list + 0x18` (out-of-bounds memory).
- The actual per-view object that must be distinct per view is the **plain, non-polymorphic `0xA60`-byte view record** (no vtable, copied via `0x6978e0` in `0x25d368c` into the `0x2980`-byte scratch buffer holding up to 4 views at `[RenderSystem + 0x8f0]->data`).
- Therefore, to pass `count = 2` to `SceneRendererDeferred::SetViews`, a mod should **reuse the single existing `RenderSystem*` in both `entry[0].rs` and `entry[1].rs`**, and supply **two `0xA60`-byte view records** in `entry[0].view_record` and `entry[1].view_record` (or feed a 2-entry `0xA60`-stride array into `0x25d3540`'s `rdx` parameter `[r12] = 2`, letting `0x25d3540` build the 2-entry `SetViewsEntry` list itself). **[confirmed structure / likely mod entry point]**
