# Death Stranding 2: what SetViews needs from each view entry (#446)

Static analysis of `DS2.exe` v1.10.89.0 (RVAs). Tools: `tools/xmatch/probe.py` (capstone linear decode).
Claims marked **[guess]** are not proven by the instructions quoted.

## 1. The list is NOT a list of view objects: it is an array of 16-byte pairs

The caller in RenderSystem (function `0x25d3540`, chunk `0x25d3df8..0x25d4344`) builds the list just before
`call [r10+0x18]` (SetViews):

```
0x25d3feb  mov rdi, [rbx+0x8f0]          ; rbx = RenderSystem; rdi = small "view set" block (0x18 bytes, see below)
0x25d400e  movsxd r13, dword [rdi]       ; count = viewSet->count
0x25d401b  shl esi, 4                    ; list size = count * 16
0x25d4020  call 0x6a5440                 ; frame scratch alloc from [0x623fbc8]+0x1a180 (fallback 0x20ad680)
0x25d4060  movsxd rax, r9d
0x25d4063  lea rdx, [rdx+0x10]           ; element stride 0x10
0x25d4067  imul rcx, rax, 0xa60
0x25d4071  add rcx, [rdi+8]              ; viewSet->records + i*0xa60
0x25d4075  mov [rdx-8], rcx              ; element.+8 = per-view RECORD (stride 0xa60)
0x25d4079  mov [rdx-0x10], rbx           ; element.+0 = the RenderSystem (same for every element)
0x25d408b  lea rax, [rbx+0x28]           ; a5 = RenderSystem+0x28
0x25d408f  lea r9, [rbx+0xd8]            ; a4 = RenderSystem+0xd8
0x25d409b  mov r8d, r13d                 ; count
0x25d409e  mov rdx, r11                  ; list
0x25d40a1  mov rcx, [rcx+0x10]           ; renderer = [[RenderSystem+0xa8]+0x10]
0x25d40a8  call qword ptr [r10+0x18]     ; SceneRendererDeferred::SetViews (slot 3)
```

So `list[i] = { RenderSystem* owner; ViewRecord* view; }` with `view = viewSet->records + i*0xa60`.
`+0` is the **same** RenderSystem for every element by design; the per-eye object is the 0xA60 **view record**
at `+8`. The live probe's "entry 0 is the RenderSystem" read `list[0].+0`.

SetViews reads only `+8` of each element (see 2): `0x25a799d add r15, 8` / `0x25a79d3 mov r8, [r15]` /
`0x25a79f1 lea r15, [r15+0x10]`.

### Why passing the same RenderSystem twice crashed (explained)
A two-element list `{RS, RS}` (8-byte entries) with count 2 makes SetViews read element 0's view at `list+8`
(= the second `RS`, a RenderSystem treated as a 0xA60 view record) and element 1's view at `list+0x18` (past the end:
garbage pointer). `0x25ac190` then reads rects, camera data and flags from those as a view record. Nothing
"shared" collided: the list layout was wrong.

### Where the view records come from (caller, one level up)
`0x25d3540(RenderSystem* rbx, ViewList* r12)`:
- `0x25d3572 mov edx, 0x2980` / `0x25d357d call 0x6a5440`: frame scratch for **4 records of 0xA60** (`0x2980 = 4*0xA60`).
  So at most 4 views fit in this buffer without changing the size **[the 4 limit is not range-checked here: the loop at
  `0x25d3da1 cmp r13d, [r12]` runs to the source count]**.
- Loop `0x25d3670..0x25d3da5` over `i < [r12]`: `0x25d368c call 0x6978e0` copies source view `[r12+8] + i*0xA60` into
  record `i`, then adjusts it (rounded doubles `src+0x20/+0x28/+0x30` -> `rec+0x8c4..`, rects `src+0x200/+0x210`, mode
  `[RenderSystem+0x5d8]` -> `rec+0x9a0` at `0x25d3697 mov [rdi+0x788], eax` with `rdi = rec+0x218`).
- `0x25d3e09`: allocates the 0x18-byte view set: `0x25d3e47 [vs+0]=count`, `0x25d3e4a [vs+4]=count`, `0x25d3e43 [vs+8]=records`,
  `0x25d3e6f [vs+0x10]` = OR of `rec+0x898` over all records; stored at `0x25d3e35 mov [rbx+0x8f0], r9`.
- Then `0x25d3e88..0x25d3f0f` reads the **main view index** global `[0x6266858]` (`movsxd rax, [rip+..]` then `imul r11, rax, 0xa60`)
  and walks all records' `+4` flag word.

So the number of views is decided by the source `ViewList` passed to `0x25d3540` (`[r12]`), not by SetViews.
**Next step for a mod:** make the source list have 2 entries (two 0xA60 source views), or hook at `0x25d400e` and
grow the view set to 2 records. **[guess: the source ViewList is the game's viewport list built in
RepresentationManagerGame; not traced here, outside this section.]**

## 2. SetViews (`0x25a7840`) — what it does with the list

Signature: `SetViews(SceneRendererDeferred* this, ViewPair* list, int count, int2* outSize /*a4 = RS+0xd8*/, void* a5 /*RS+0x28*/)`.

| RVA | instruction | meaning | per entry? |
|---|---|---|---|
| `0x25a78a4` | `mov [rcx+0x10820], rax` (rax = a5 from stack `[rbp+0x1010]`) | stores a5 (`RenderSystem+0x28`) | no, once per call |
| `0x25a78ae` | `mov [rcx+0x10810], rdx` | stores the list | - |
| `0x25a78bb` | `mov [rcx+0x10818], r12d` | stores count | - |
| `0x25a78d4..e4` | `mov eax,[g+0x84a868]; and 0x1fffff; or 0xffc00000; mov [rcx+0x3cf8], eax` | frame number tag (g = `[0x623fbc8]`) | no |
| `0x25a78f1..0x25a7908` | `rcx=[g+0x1a240]; cmp r9,[rcx+0x138]; ... mov [rcx+0x138], r10` | stores a4 (`RenderSystem+0xd8`, an int2 w,h) into the global RenderingContext `+0x138`; sets `+0x140` dirty if changed | no, global |
| `0x25a7914/17` | `mov r9d,[r9]` / `mov r10d,[r10+4]` | output width/height from a4 (fallback `[[rcx+0x30]+0x868cb0]+0x30/+0x34`, or `+0x868cd0/d4`) | no |
| `0x25a795c..0x25a7990` | compare/store `{0,0,w,h}` at `[rcx+0x1150]`, `or [rcx+0x1180],1` | global output rect = full a4 size | no, global |
| `0x25a799d..0x25a79f9` | loop: `mov r8,[r15]` (r15 = list+8, step 0x10) -> `call 0x25ac190(this, i, list[i].view, this+0x4d90+i*0x6460, +0x6060+.., +0x7330+.., +0x8600+..)` | **per-view setup**; only `list[i].+8` (the 0xA60 view record) is read | **yes** |
| `0x25a79ff..0x25a7e1f` | if `[this+0x10828] != [0x6266858]`: swap per-view blocks of record `old` and record `main` (`+0x4c00` 0x190 bytes, `+0x9fd8` 0x88, `+0xa0c0` 0x88, `+0x9f60` qword) then `[this+0x10828] = main` | keeps the renderer's history (TAA etc.) with the **main view index** when it changes | renderer records, not entries |
| `0x25a7e30..0x25a7e5e` | `and [rec+0x4d6c],~1; or [rec+0x4d6c], (i == main)` | flags the main view's record | renderer records |
| `0x25a7ef0..0x25a8375` | per view: reads `this+0x4e00+i*0x6460` (copy of the view's rect), allocates 8 x `0xc000` scratch buffers per view from `[g+0x1a180]` (`0x25a8014 call 0x6a5440`) stored at `this+0x12018+i*0xe8`, job-graph lists `this+0x20ce8+i*0x88`, `this+0x27800+i*0xdf0`... | per-view scratch in the **renderer**, sized per view | renderer records |
| `0x25a8410..0x25a85c2` | per view: `0x25a84ba call 0x2664350(this+0x3d50+i*0x6460, ...)`, picks a mode `0x76440c0/0x77040c0/0x76840c0` for the main view and `0x72440c0` for others (`0x25a8465 cmp r10d, r15d`, r15 = main index) | per-view render context init; **non-main views get a different flag set** | renderer records |

**SetViews touches the RenderSystem (`list[i].+0`) never.** It touches a4/a5 once (not per view). All per-view state it
writes lives in the renderer at `this + i*0x6460` (records), `this+0x12018+i*0xe8`, `+0x20ce8+i*0x88`, `+0x27800+i*0xdf0`,
`+0x20df8+i*8`, `+0x11eb0+i*0xa0`, `+0x11ef0+i*0xa0`, `+0x12240+i*0x108` — already sized for several views.

Note: the global output rect (`RenderingContext+0x1150`) is set once to the full a4 size. Two views do not shrink it;
each view's own rect comes from its view record (`rec+0x200`).

## 3. Per-view setup `0x25ac190(renderer, i, ViewRecord* v, ctxA, ctxB, ctxC, ctxD)`

Reads from the **view record** `v` (r15):
- `0x25ac1d3 lea rsi,[r15+0x200]` - viewport rect int32 l,t,r,b; scaled by the ratio (renderer target size / output size)
  computed from render targets `[renderer+0x11238]`, `[renderer+0x11278]` (`[[x+0x10]+0x2c]` packed 14-bit w/h, `>> [x+0x40]`).
- `0x25ac1e1 lea rdi,[r15+0x210]` - second rect (same scaling).
- `0x25ac1da mov ebx,[r15+0x9a0]` - view mode (written by the caller from `RenderSystem+0x5d8`).
- `0x25ac3a2 mov rax,[r8+0x11ac8]` - renderer target size for the 3rd/4th contexts.
- `0x25ac3e0` etc. `call [rax+0xa0]` = renderer vtable slot 20 = `0x25a3830`: `return this + 0x10 + i*0xb0`
  (a renderer-owned per-view block, passed down). Not an entry call.
- Four calls `0x25a3c50(ctxX, ?, v, rect, ...)`: each does `0x25a3c77 call 0x6978e0(ctx, v)` = **copy the whole 0xA60
  view record into the renderer's per-view context**, then overrides `ctx+0x200/+0x210` with scaled rects and copies
  `v+0x18` (int2, size override; if 0 it uses the rect size: `0x25a3d3a..0x25a3d5f`), `v+0x200..+0x2e0`, `v+0x428/42c`,
  `v+0x568/56c`, `v+0x6a8/6ac`, `v+0x7e8/7ec`, `v+0x894`, `v+0x930` into `ctx+0x10c0..+0x11dc`; then `0x25f1c60`
  (frustum planes [guess]).
- Four tail calls `0x25acbc0(renderer, i, ctxX)`.

`0x6978e0` / `0x697ad0` / `0x697f10` copy the record field by field with plain moves (no `lock`, no ref counts, no
virtual calls): **the view record is plain value data** (camera/frustum block at `+0x20..+0x200`, plane list at `+0x60`
with count at `+0xc0`, rects at `+0x200/+0x210`, matrices after). A second record can be made by copying the first
with `0x6978e0` and changing the camera and rect.

## 4. Who else reads the list: only SetViews and slot 6; CreateRenderSceneJobGraph never does

Whole-exe search for the displacements `+0x10810` (list) and `+0x10820` (a5), each hit decoded as an instruction:

| field | site | function | access |
|---|---|---|---|
| `+0x10810` | `0x25a50ca` | `0x25a4f60` (SceneRendererDeferred ctor) | `mov [rdi+0x10810], rsi` (zero) |
| `+0x10810` | `0x25a78ae` | `0x25a7840` SetViews | store |
| `+0x10810` | `0x25a86b0` | `0x25a8680` **slot 6** | `mov r8,[rbx+0x10810]` / `0x25a86cf mov r8,[rsi+r8+8]` / `0x25a8709 lea rsi,[rsi+0x10]` -> reads `list[i].+8` again |
| `+0x10820` | `0x25a928c, 0x25a9350, 0x25a93ec, 0x25aa855` | `0x25a8e80` CreateRenderSceneJobGraph | a5 only (see below) |

So `CreateRenderSceneJobGraph` loops over the count (`+0x10818`) but walks the **renderer's own records**
(`this+0x4c00/+0x4d90/+0x7330/+0x8600/+0x9f68/+0x9fd8 + i*0x6460`, e.g. `0x25a8f12..0x25a8f32`, `0x25a908b..0x25a90b7`,
`0x25a91d8..`, `0x25a9220..0x25a926c`, `0x25aa6c3..`); it never dereferences a list entry. In the loop at
`0x25a9220` it calls renderer slot 20 (`0x25a3830`, `this+0x10+i*0xb0`) per view.

**Slot 6 (`0x25a8680`)**, called later in the frame from RenderSystem `0x25d4790` (`0x25d47cb call [rax+0x30]` on
`[[RS+0xa8]+0x10]`), does per view `0x25ac550(renderer, i, list[i].view, ctxA..D)`. `0x25ac550` reads from the view
record: `0x25ac5df call 0x2616e50(view, ..)`, `0x25ac5e4 [view+0x10]` (float), `0x25ac63d mov rax,[view+0x8f8]` (a
**pointer** in the record; `[rax+4]` read as float, exposure-like [guess]), `0x25ac674 [view+0xa50]`, `0x25ac6b0 [view+0xa54]`.
So the list and every view record must stay valid **until slot 6 has run** (the game's list is frame scratch from
`[g+0x1a180]`, alive for the frame).

### a5 (`RenderSystem+0x28`) is read once per graph, not per entry
- `0x25a9350 mov rdx,[rdi+0x10820]`; `0x25a9369 mov r10,[rdx]`; `0x25a9386 mov r11,[r10]`; `0x25a93a9 call [r11+0x80]`
  inside the loop `0x25a9350..0x25a93b8` (`i < count`): `(*(RS+0x28))->vfunc16(JobGraphCreator* r15, &job, this+0x3d50+i*0x6460,
  this+0x4c00+i*0x6460, this+0x9fd8+i*0x6460, RS+0x30)`. One object (the pointer at `RenderSystem+0x28`) is called once per view
  with the renderer's per-view records: it is **shared** across views by design. Its class is not named here
  (ctor `0x25cde27` zeroes `+0x28`; `+0x30` = -1 at `0x25cde2b`) **[guess: a game-side scene/world job provider]**.
- `0x25a928c`: `RS+0x30` passed to a TriggeredJob ctor (`0xcff10`); `0x25a93ec`: a5 stored in a `LightRendererPrepareJob`
  (vt `0x342f868`); `0x25aa855`: a5 passed to another JobHeaderCPU job. All once per graph.

## 5. The renderer holds at most TWO views (hard limit)

- `0x25a4f88 lea rcx,[rdi+0x3d50]` / `0x25a4f92 call 0x25a5970` in the SceneRendererDeferred ctor. `0x25a5970` constructs
  **exactly two** per-view records, unrolled: record 0 at `+0x3d50` (`0x25a5982 call 0x2663910`, `0x25a5993 call 0x2666420(+0xeb0)`,
  four `0x25a3680` at `+0x1040/+0x2310/+0x35e0/+0x48b0` = renderer `+0x4d90/+0x6060/+0x7330/+0x8600`, `0x25a4690` at `+0x5b80`),
  then `0x25a59e0 lea rbx,[rdi+0x6460]` and the same calls again (`0x25a5ad0..0x25a5b1d`). No third.
- Record span = `0x3d50..0xa1b0` (= `0x6460`); two records end at `+0x10610`, and the ctor writes non-view fields from
  `+0x10610` on (`0x25a4fb7 vmovups [rdi+0x10610], xmm3`...). Fixed-offset accesses in the second record match first-record
  offsets `+0x6460` (e.g. slot 2 `0x25a7428 [rdi+0x103c0]` = `+0x9f60+0x6460`, `0x25a736c [rdi+0x10438]` = `+0x9fd8+0x6460`).
- **count = 3 would write view 2 over `+0x10610..` including the list/count fields at `+0x10810..+0x10828`.**
  count = 2 fits exactly. (Also the caller's scratch holds 4 records, so the caller is not the limit.)
- `0x25a40d0` (another member, called at `0x25a52cb`) also loops `ebp = 2` times with stride `0x7480`
  (`0x25a40fb mov ebp,2`, `0x25a43c0 lea rbx,[rbx+0x7480]`): a second 2-element per-view array **[guess: per-view
  history/temporal buffers]**.

The engine was clearly built for two views (split screen or stereo [guess]); count 2 is a supported path.

## 6. Main view vs second view

- Main view index is the global `[0x6266858]` (read in SetViews `0x25a7a06`, caller `0x25d3e88`, slot 6 `0x25a8732`).
- SetViews swaps the renderer's history blocks so they follow the main index (`0x25a79ff..0x25a7e1f`), sets bit 0 of
  `rec+0x4d6c` only for `i == main` (`0x25a7e40..0x25a7e54`), and gives the main view mode mask `0x76440c0`
  (or `0x77040c0` / `0x76840c0` by `[this+0x5630+i*0x6460]`, read at `0x25a846a`), the other view `0x72440c0` (`0x25a8457..0x25a8487`,
  passed to `0x2664350`). The non-main mask lacks bit `0x400000` **[guess: a per-view feature (temporal/AA or
  similar) that only the main view gets]**. For stereo this may make the second eye look different; to check live.

## 7. Share or own: every field the renderer takes from a list element

| element field | read at | used for | second view |
|---|---|---|---|
| `elem.+0` (RenderSystem*) | never (no read in SetViews, slot 6, CRSJG) | nothing in the renderer | **may share** (the game itself puts the same RS in every element: `0x25d4079`) |
| `elem.+8` -> ViewRecord (0xA60) | `0x25a79d3`, `0x25a86cf` | the whole view: camera/frustum (`+0x20..+0x200`), rects `+0x200/+0x210`, size override `+0x18`, mode `+0x9a0`, `+0x428..+0x7ec`, `+0x894`, `+0x930`, `+0x10`, `+0x8f8` ptr, `+0xa50/+0xa54` | **must own** (its own camera and rect). Plain data, copy the first with `0x6978e0`. `+0x8f8` (pointer) may point to the same object [guess] |
| a4 = `RS+0xd8` (int2 output w,h) | `0x25a7914` | global output size/rect (`RenderingContext+0x138/+0x1150`) | once per call; shared |
| a5 = `RS+0x28` | CRSJG `0x25a9350` etc. | job provider called per view | once per call; shared |

Vtable slots called on a list element: **none**. The only virtual calls in this path are on the renderer
(slot 20 `[rax+0xa0]` at `0x25ac3e0`, `0x25ac42a`, `0x25ac474`, `0x25ac4bd`, `0x25acbf3`) and on `*(RS+0x28)` (slot 16).

## 8. The crash, revised

The renderer has no per-entry shared state that two identical entries could collide on; even the same view record in
both elements would be copied into two separate renderer records. The crash came from the list layout: SetViews
expects 16-byte elements and reads the view at `+8`. With an 8-byte `{RS, RS}` array, element 0's view is the
RenderSystem (wrong layout) and element 1's view is read from `list+0x18`, past the array (a wild pointer); with the
game's own list and only the count changed to 2, element 1 lies past the 16-byte scratch allocation
(`0x25d401b shl esi,4`). Either way `0x25ac190` reads a bad 0xA60 record. **[guess on which variant the probe used;
the report says "the same RenderSystem twice", which fits the 8-byte array.]**

Other risk with count 2 if only the SetViews arguments are patched: `RenderSystem+0x8f0` (the view set) still says
count 1 and has one record; RenderSystem code after `0x25d40ac` reads `[[rbx+0x8f0]+8]` (e.g. `0x25d4150..0x25d4162`)
and could index view 1 out of range [not checked: outside this section].

## 9. Minimum for the second view, and a lighter object

A second list element needs only:
1. `+0` = the same `RenderSystem*` (unused by the renderer, kept for safety);
2. `+8` = pointer to its **own 0xA60 ViewRecord**: a copy of the game's record 0 (`0x6978e0(dst, src)`), with the eye camera
   (frustum block at `+0x20..`) and the rect at `+0x200` (and `+0x210`) set to the eye's half (left `{0,0,w/2,h}`,
   right `{w/2,0,w,h}` inside the one a4-sized target), `+0x18` = 0 or the half size.
3. List memory: 2 x 16 bytes, alive until slot 6 (`0x25d47cb`) has run; count = 2 (never more: section 5).

No new RenderSystem is needed and no object with a vtable: the list element is a plain `{owner, view}` pair and the
view is plain data. The cleanest place is upstream: give `0x25d3540` a source ViewList with 2 entries (both 0xA60
source views), so the view set at `RS+0x8f0`, the SetViews list and the count stay consistent; the caller's scratch
already has room for 4 records (`0x25d3572`).
