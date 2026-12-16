# Death Stranding 2: what sizes the view pools (#446)

Static analysis of `.re/DS2.exe` v1.10.89.0, using the host Python/Capstone tools.
All addresses are RVAs. No game run, build, commit, push, or PR. This section treats
the supplied live null-pointer crash at `0x25c5718` as measured fact; the earlier
notes' explanation of an incorrectly laid-out list does not explain that later test
with two valid 16-byte pairs and two records. **HIT** means a direct instruction
chain; **POSSIBLE** means an unverified inference/proposal; **RULED OUT** states the
specific explanation excluded by the cited instructions.

**Main result:** **HIT** — these are fixed-capacity, main-view-only placement
culling buffers (`0x25c4e20/4e31`, `0x25c51e9`, `0x25c57d2`), not pools
scaled by the SetViews count. **POSSIBLE** — the valid two-pair crash is explained
by cloning +0x89c=0 into view 1: the producer tests that copied index
(`0x2540de3..0x2541ca4`), while setup/finish test graph ordinal 1. Supply two
source records upstream and assign indices 0/1; do not patch pool capacity as
the first experiment. Details and a falsifiable live check follow.

## 1. Pool-global reference inventory (first finding)

`probe.xrefs([0xa1a18f8, 0xa1a1930])`, with instruction-boundary verification,
returns the following direct `.text` references. Chained unwind information identifies
three functions even though each is split into chunks. The 16-byte stores touching
`0xa1a18f8` require following the adjacent metadata as well as the pointer.

| Global | RVA | Instruction | Function |
|---|---|---|---|
| `0xa1a18f8` | `0x25c52ac` | `vmovups [rip+0x7bdc644],xmm0` | `0x25c51e0` |
| same | `0x25c570e` | `mov rax,[rip+0x7bdc1e3]` | `0x25c53e0` |
| same | `0x25c597f` | `mov rax,[rip+0x7bdbf72]` | `0x25c57c0` |
| same | `0x25c5a6b` | `vmovups [rip+0x7bdbe85],xmm0` | `0x25c57c0` |
| `0xa1a1930` | `0x25c5292` | `mov r9,[rip+0x7bdc697]` | `0x25c51e0` |
| same | `0x25c53bb` | `mov [rip+0x7bdc56e],r9` | `0x25c51e0` |
| same | `0x25c56c4` | `mov rax,[rip+0x7bdc265]` | `0x25c53e0` |
| same | `0x25c57fb` | `mov rdx,[rip+0x7bdc12e]` | `0x25c57c0` |
| same | `0x25c581f` | `mov [rip+0x7bdc10a],rax` | `0x25c57c0` |
| same | `0x25c5947` | `add r8,[rip+0x7bdbfe2]` | `0x25c57c0` |

**HIT:** direct writer candidates are `0x25c51e0` and `0x25c57c0`; the crash
function `0x25c53e0` reads the globals and writes through them, rather than
assigning the global pointers. This inventory alone does not exclude writes through
aliases or stores beginning before either target; adjacent-block tracing follows.

## 2. Fixed capacities and a main-view lifetime gate (second finding)

**HIT:** these two globals are shared main-view work buffers, not arrays allocated
as `viewCount * stride`. All three entry points compare a view index against the
main-view global `0x6266858`:

- Setup `0x25c51e0`: `0x25c51e9 cmp edx,[0x6266858]` /
  `0x25c51ef jne 0x25c53cc` (return).
- Producer `0x25c53e0`: `0x25c53fb cmp [rsp+0xd0],eax`, where
  `0x25c53ef mov eax,[0x6266858]`; mismatch returns at `0x25c5768`.
  The stack operand is argument 5 (entry `rsp+0x28`), not a count.
- Finish `0x25c57c0`: `0x25c57d2 cmp r8d,[0x6266858]` /
  `0x25c57df jne 0x25c5b36` (return).

### Every direct pointer writer, and sizes

**HIT — `0xa1a18f8`:** setup resets atomic counters `0xa1a18c0/c4/c8/cc`
with `xchg` at `0x25c51f9/1ff/209/20f`. If an old mapping at `0xa1a18d8`
exists, `0x25c5215..0x25c5269` unmaps/releases it through resource virtual
`+0x50` (range uses `0xa1a18e0` and `+0xe4`), then zeros `0xa1a18d8`.
`0x25c5269 mov rcx,[0xa1a18d0]`; `0x25c5270 lea r8,[0xa1a18d8]`;
`0x25c5277 mov edx,6`; `0x25c527c call 0x332bb0` obtains a resource mapping.
`0x25c528b mov rax,[0xa1a18d8]` is put in a temporary slice with count
`0x8000` (`0x25c529e`), then the whole 16-byte slice is stored at
`0xa1a18f8` by `0x25c52ac vmovups [rip+0x7bdc644],xmm0`.
The underlying resource creation size still needs tracing; the producer's slice
capacity is **0x8000 80-byte entries**, independent of the number of views.

**HIT — explicit null reset:** finish sets `r15=0` at `0x25c5905`, zeros
`[rbp-0x48/-0x40]` at `0x25c5a55/59`, loads that zero vector at `0x25c5a5d`,
and `0x25c5a6b vmovups [0xa1a18f8],xmm0` clears pointer and slice metadata.
It then unmaps the backing resource via `[rcx+0x50]` at `0x25c5a8b` and
zeros `0xa1a18d8` at `0x25c5a99`. Thus null is an intended state outside
setup-to-finish, including after this pass finishes.

**HIT — `0xa1a1930`:** setup reads existing data at `0x25c5292`. If either
logical size `0xa1a1928` or capacity `0xa1a192c` is already >= `0x2000`,
it skips growth (`0x25c5281/52ba`, branches to `0x25c53b1`). Otherwise it
allocates `0x20000` bytes aligned to `0x10` through allocator virtual `+0xa0`
(`0x25c5309..5317`), or resizes existing data to `0x20000` through virtual
`+0x98` (`0x25c5374..5380`). Allocation failure calls `0xf1820` at
`0x25c538e`. Success stores capacity `0x2000` at `0x25c5398`; finally
`0x25c53b1` stores logical size `0x2000`, `0x25c53bb` stores the pointer,
and `0x25c53c2` clears duplicate count `0xa1a1938`. This is a persistent
**8192 x 16-byte CPU array**, not frame scratch.

Finish `0x25c57fb..0x25c581f` passes `&0xa1a1928`, current pointer,
and produced object count `[0xa1a18c8]` to `0xcbe640`, then stores the
returned pointer at `0x25c581f`. Its exact resize semantics follow below.
No explicit null/free of `0xa1a1930` occurs at the end of this finish function.

**RULED OUT:** a view-count-zero allocation of either buffer in setup: the
capacities are literals `0x8000` and `0x2000`, and setup has no count-dependent
allocation. **POSSIBLE:** producer runs after finish or before setup, or mapping
returns null. **POSSIBLE:** an incorrect per-job view index admits a second view
through the main-view gate. The measured crash alone cannot distinguish these;
job/index and graph tracing is required before proposing a fix.

## 3. Resource allocation, slot arithmetic, and a copied-index hazard (third finding)

**HIT:** resource initializer `0x25c4e00` creates the backing buffer with device
virtual `+0xd0`: `0x25c4e20 mov r9d,0x50` (stride 80),
`0x25c4e31 mov [rsp+0x20],0x8000` (entries), call at `0x25c4e3c`, result
stored in `0xa1a18d0` at `0x25c4e91`. Total = `0x280000` bytes.
No view count enters these arguments. It also creates related resources with
literal counts `0x8000`, `0x40000`, `0x10000`, `0x2000` at
`0x25c4eab/4f1b/4f8b/4ffb`. Teardown `0x25c5050` unmaps
`0xa1a18d8` (`0x25c50ab`) and nulls it (`0x25c50ae`), releases the
refcounted `0xa1a18d0` resource (`0x25c51aa..51c4`) and nulls the handle
(`0x25c51cb`). It does not itself clear `0xa1a18f8` or free `0xa1a1930`.

**HIT:** `0xcbe640` is a resize-to-count helper, including shrinking logical size.
`0xcbe658 cmp edi,[rcx]` skips growth when new size <= current size;
`0xcbe660 cmp edi,[rcx+4]` skips allocation when capacity suffices.
Only growth beyond capacity allocates/reallocates `newCount << 4` bytes
(`0xcbe66e..671`, `0xcbe6e6..6e9`), then updates capacity
(`0xcbe6fe`) and size (`0xcbe706`). A zero count takes the free branch
at `0xcbe71d..`, so the finish writer `0x25c581f` can also publish null.
Its input count is **object count `[0xa1a18c8]`**, not view count
(`0x25c57f4 mov esi,[0xa1a18c8]`; `0x25c5802 mov r8d,esi`).

### Exactly what r9 and esi index

**HIT:** `0x25c53e0` batches one object's items into groups of 32:

- `0x25c5450 mov r14d,[rdi+0xc0]` = object's item count (semantic name
  inferred from batching, not RTTI). Bounds checks against globals
  `0xa1a1d20/24` at `0x25c5457/64` can skip the object.
- `0x25c54da lea r11d,[r14+0x1f]`; `0x25c54e6 shr r11d,5`:
  `groups = ceil(itemCount/32)`.
- `0x25c54ea mov esi,r11d`; `0x25c54ed lock xadd [0xa1a18c4],esi`:
  `esi` becomes this object's **first group slot** in the shared pool.
  `0x25c54f5 lea eax,[rsi+r11]`; `0x25c54f9 cmp eax,0x8000` rejects
  an end >= capacity (strictly below capacity is required).
- `0x25c5514 mov ebx,1`; `0x25c5519 lock xadd [0xa1a18c8],ebx`:
  `ebx` becomes this object's slot in the 16-byte array.
- `0x25c5521 xor r9d,r9d`; `0x25c5704 inc r9d`;
  `0x25c5737 cmp r9d,r11d` / `jb 0x25c5540`: `r9` is the
  **group within that object**, never an eye/view index.
- `0x25c56fa mov eax,r9d`; `0x25c5702 mov ecx,esi`;
  `0x25c5707 add rax,rcx`; `lea rcx,[rax+rax*4]`;
  `add rcx,rcx` -> the stores at `0x25c5718/5723/5729` write
  `pool80 + 80*(old_r9 + esi)` (32 + 32 + 16 bytes).
- Once per object (`0x25c56ba test r9d,r9d`),
  `0x25c56cb movsxd rcx,ebx`; `0x25c56ce add rcx,rcx`;
  `0x25c56e9 vmovups [rax+rcx*8],xmm0` writes
  `pool16 + 16*ebx = {objectSlot, dataOffset, firstGroup, groupCount}`
  assembled at `0x25c56d1..56de`.

**RULED OUT:** `r9` or `esi` picks view 1 in a per-eye pool. They reserve
object/group slots by atomic counters reset only for the main view.

### The producer's view identity is inside the record, unlike setup/finish

**HIT:** worker callback `0x2540db0` loads `r11=[job+0x60]` at
`0x2540dc7`, `r8=[r11+0x28]` (view record) at `0x2540dd6`, then
`0x2540de3 mov eax,[r8+0x89c]` / `0x2540e02 mov [rsp+0x58],eax`
passes **ViewRecord.+0x89c as argument 12** to `0x2541870`
(`call 0x2540e54`). Inside that function
`0x2541a2b mov r13d,[rsp+0x638]` retrieves it;
`0x2541ca4 mov [rsp+0x20],r13d` passes it as argument 5 to the crashing
producer (`0x2541cac call 0x25c53e0`, return `0x2541cb1`).
Stack accounting: two pushes plus `sub rsp,0x5c8` move rsp by `0x5d8`;
`rsp+0x638` = entry rsp+0x60 = caller rsp+0x58. Record.+0, separately
passed at caller rsp+0x50 (`0x2540e0d/0e13`), is **not** this index.

In contrast setup callback `0x2540ef0` uses
`0x2540fdd mov rdx,[job+0x58]`; `0x2540fe1 mov edx,[rdx+0x30]`;
`0x2540fe4 call 0x25c51e0`. Finish callback `0x2540d10` uses
`0x2540d16 mov rdx,[job+0x60]`; `0x2540d1d mov r8d,[rdx+0x30]`;
`0x2540d25 call 0x25c57c0`. These are the job context's ordinal field.

**POSSIBLE (strong crash explanation, not a measured scheduling result):** a
copy of record 0 still identifies itself as view 0 at +0x89c. View-1 setup/finish
can be skipped by their ordinal-1 gates, while its producer incorrectly passes
the main-view gate with copied identity 0. If view-0 finish has already nulled
`0xa1a18f8`, this produces precisely the supplied null store. The copy-helper
and natural index assignment are verified below; correct the identity before
adding capacity.

## 4. Pass identity, graph ordinal, and indirect destruction (fourth finding)

**HIT:** this is the deferred draw-list **compute-sort-key** stage with a
**KJP placement-instance culling** side path, not a generic per-eye scratch writer.
The graph builder `0x2541040` constructs RTTI-named
`DeferredPrepareComputeSortKeyJob_JobTrigger` (`0x25411a8`, vtable `0x3423bf0`),
`DeferredComputeSortKeyJob_JobTrigger` (`0x25412f8`, `0x3423d78`),
`DeferredSortJob_JobTrigger` (`0x254151d`, `0x3423dc8`), and
`DeferredDrawJob_JobTrigger` (`0x254164f`, `0x3423cd8`). The worker
`0x2541870` walks 0x30-byte draw records: loads data/count from `[r8]`/`[r8+8]`
(`0x2541926/192b`), computes end as `count*3 << 4` (`0x2541940/1948`),
calculates distance-based sort keys (`0x2541a94..1b3b`, `0x2541e20..1e68`),
and calls the culling producer only for selected objects. The object's RTTI is
queried at `0x2541bf4..1bfc`; the following type test compares against
`0x5e16ad0` (`0x2541c22`, related comparisons through `0x2541c9a`).
That Decima descriptor's `+0x40` qword points to string **PlacementMesh** at
`0x5e18728`. The culling assets ctor has explicit
`KJPInstanceCullingSystemAssets` vtable stores at `0x25c4c0b/4c15`.
The finish function dispatches compute work through `0x25c5b40`: group count
`[0xa1a18cc]` is loaded at `0x25c5dae`, the 80-byte backing resource
`[0xa1a18d0]` is bound at `0x25c5dea..`, and group count is passed to
`0x20fc410` at `0x25c5f9a..5f9f`. Exact shader names were not recovered;
"placement-instance culling" is the supported subsystem identification, not a
claim that all draw work is culling.

**HIT:** graph ordinal really is the loop index. In `0x25a8e80`:
`0x25a9edf cmp [renderer+0x10818],r12d` gates the view loop;
`0x25a9f01 movsxd rax,ebx`; `0x25a9f0b imul rcx,rax,0x6460`;
`0x25a9f62 mov [rbp+0x20],ebx` sets the local context's **+0x30**
(local starts `rbp-0x10`, passed as r8 at `0x25a9f57`).
`0x25a9f04 lea r9,[renderer+0x98d0]` / `0x25a9f33 add r9,rcx`
gives `0x2541040` a distinct destination for each view. It copies the context
including ordinal (`0x25410e7..0x2541105`), and the prepare/compute/finish
jobs point to that destination (`0x25411f3`, `0x254133a`, `0x254155f`).
`0x25a9f74 call 0x2541040`; `0x25a9f79 inc ebx`;
`0x25a9f7b cmp ebx,[renderer+0x10818]` closes the loop.

**HIT:** context.+0x28 is the per-view renderer copy:
`0x25a9f5b lea rax,[renderer+0x4d90]`; `0x25a9f65 add rax,rcx`;
`0x25a9f70 mov [rbp+0x18],rax` (local +0x28).
`0x25a3c77 call 0x6978e0` makes that copy during SetViews setup;
it then changes sizes/rects (`0x25a3c7f`, `0x25a3c8f`, `0x25a3c9b`),
without replacing the copied identity at +0x89c in this setup sequence.
Thus renderer ordinal and record identity are separate values, and changing
SetViews' count cannot repair a cloned record's identity.

**HIT — indirect free missed by pointer-only xrefs:** scan of RIP references
through the entire adjacent block `0xa1a18c0..0xa1a193f` finds
`0x2c13420 lea rcx,[0xa1a18c0]`; `0x2c13427 jmp 0x25c4ce0`.
That destructor does `0x25c4cf2 add rcx,0x68` -> `0xa1a1928`,
`0x25c4cf6 call 0xa69d0`. The helper loads `[rcx+8]` at `0xa69d0`
(the `0xa1a1930` pointer), and tail-calls allocator free `+0x90` at
`0xa6a31` or `0xa6a3e`. It **frees without zeroing the global pointer**.
The block destructor also zeros `[base+0x18]` = mapping `0xa1a18d8`
(`0x25c4dbe`) and releases owned resource handles at base
`+0x10/+0x48/+0x50/+0x58/+0x60` (`0x25c4cfb..4de5`).
This is additional lifetime evidence; it is not a frame resize or a view-count
allocator. Direct references plus this discovered block alias cover the pointer
assignment/free paths found by the static scan; arbitrary computed pointers or
external writes cannot be excluded by this technique.

**POSSIBLE, now narrowly specified:** with main index 0, job ordinal 1 and copied
record identity 0, setup and finish skip while producer executes. The pool can be
null because view 0 has not mapped it yet **or** because view 0 already finished.
The binary proves the inconsistent gates; static analysis does not establish
which interleaving occurred in the supplied live crash.

## 5. Natural source-list construction and the real identity field (fifth finding)

**HIT:** the source list originates in `RepresentationManagerGame`'s update
`0x6b4e00`, called at `0x6afd64`. Its local `rsi=owner+0x60`
(`0x6b54b0`) points to inline 0xA60 records; `owner+0x29e0`
(`rsi+0x2980`) is their count, with space for four records before that field.
There are two source-building paths; the live count 1 does not identify which
branch ran:

1. **Fallback, no active objects:** `0x6b54a9 cmp [owner+0xa2a0],0`
   falls through; `0x6b54c1 cmp ecx,1` initializes missing records via
   `0x254b550` at `0x6b54e6`; `0x6b54fd mov [rsi+0x2980],1`
   forces one record. A temporary record is initialized at `0x6b5603`,
   its camera/rect set via `0x263e840` at `0x6b56d4`, then copied into
   inline record 0 by `0x6b5703 call 0x6978e0`.
2. **Active game views:** `0x6b570a..571a` calls
   `0x6a6b80(owner,&owner->activeList(+0xa2a0),records,updateArgs)`.
   `0x6a6bc2` loads active-object count; `0x6a6c04/6c13/6c34` sums
   each object's `+0x7b0` count; `0x6a6c40` combines the sums.
   `0x6a6ff0 mov [records+0x2980],r14d` publishes total views;
   `0x6a6c50 lea eax,[r14-1]` / `0x6a6c54 mov [0x6266858],eax`
   selects the last view as main on this natural path.
   It calls `0x6ac970` per active object at `0x6a7433`.

Both paths wrap the inline data in a frame-scratch 0x18-byte view set:
`0x6b573b call 0x6a5440` (fallback `0x6b5770 call 0x20ad680`), then
`0x6b5778 mov edx,[rsi+0x2980]`; `0x6b5781 mov [r10+8],rsi`;
`0x6b5785/5788 mov [r10/+4],edx`. They OR each record's +0x898 flags
at `0x6b57a0..57ad`, store aggregate at `0x6b57af`, and publish the
wrapper at `0x6b57b9 mov [owner+0x29f0],r10`.
`0x6add66 mov rdx,[owner+0x29f0]`; `0x6add6d mov rcx,[0x6f366c0]`;
`0x6add74 call 0x25d3150` sends that source set to RenderSystem.

### +0x89c must match the actual view's index

**HIT:** active-view builder uses the mapped destination index, not an implicit
record address or call order:

```
0x6aca83 mov rax,[rsi+0x7b8]          ; per-object view descriptor array
0x6aca8a shl rcx,5                   ; descriptor stride 0x20
0x6aca98 movsxd r12,[rcx+rax+0x10]    ; destination view index
0x6aca9d imul r15,r12,0xa60
0x6acaa4 add r15,r8                  ; destination record
...
0x6acdf1 mov [rsp+0x20],r15          ; arg5 = record
0x6acdf9 call 0x6ac3a0
...
0x6ac575 mov rax,[r15+0x7b8]         ; here r15 is the active game-view object
0x6ac57c movsxd r12,ebx              ; local subview index
0x6ac582 shl rdx,5                  ; rdx = r12 from 0x6ac57f
0x6ac586 mov ecx,[rdx+rax+0x10]      ; same destination index
0x6ac59e mov [r14+0x89c],ecx         ; here r14 is destination record
```

**HIT:** `0x6978e0` -> `0x697ad0` (`0x6978f0`) copies this field too:
`0x697e29 lea rax,[src+0x7f0]`; `0x697e34 lea rcx,[dst+0x7f0]`;
`0x697e80 lea rcx,[rcx+0x80]`; `0x697ea5 vmovups xmm0,[rax+0xa0]`;
`0x697ead vmovups [rcx+0x20],xmm0` copies **+0x890..+0x89f**,
including +0x89c. SetViews' four `0x25a3c50` setup calls
(`0x25ac41a/45f/4b0/4f9`) preserve the copied identity.

**RULED OUT:** assigning only the list position or a different camera makes a
copied record a distinct view for the culling producer. The producer explicitly
reads +0x89c, while its setup/finish use the graph's independent loop index.
The natural builder supplies agreement; a clone must supply it explicitly.

## 6. What 0x25d3540 allocates and what its count controls (sixth finding)

**HIT:** `0x25d3150` keeps source set in rsi (`0x25d3165`), uses its count
for earlier setup (`0x25d31dd`, loop compare `0x25d332d`), calls
`0x25d4ed0` at `0x25d3388`, then calls `0x25d3540(rs,source)` at
`0x25d3393`. Consequently hooking only the final SetViews call misses earlier
source-count consumers. `0x25d4ed0` itself consumes record 0 for AA/global setup
(`0x25d4f08 mov rdi,[rdx+8]` and camera reads at `0x25d4f41..`);
no claim that it allocates one AA instance per view follows from this trace.

`0x25d3540` stages the source list, rather than deciding a literal count of 1:

| Storage | Allocation / controlling instructions | Two-view consequence |
|---|---|---|
| Staged records | `0x25d3572 mov edx,0x2980`; `0x25d3577 mov r8d,0x10`; `0x25d357d call 0x6a5440` on `[rs+0xa0]+0x1a180`, fallback `0x25d35ad call 0x20ad680` | fixed scratch room for four 0xA60 records; two fit, renderer limit remains two |
| Record-copy loop | `0x25d3677 add r14,[r12+8]`; `0x25d367c imul rcx,rax,0xa60`; `0x25d368c call 0x6978e0`; `0x25d3d75 inc r13d`; `0x25d3da1 cmp r13d,[r12]` / `jl 0x25d3670` | source count drives processing of both separate source records |
| RS view set | `0x25d3df8 mov edx,0x18`; scratch call `0x25d3e09`; `0x25d3e35 mov [rs+0x8f0],r9`; `0x25d3e3f mov edx,[r12]`; `0x25d3e43 mov [r9+8],rsi`; `0x25d3e47/4a mov [r9/+4],edx` | count and size both become 2; data points to staged records |
| Aggregate flags | `0x25d3e60 or ecx,[rax]`, stride +0xA60 `0x25d3e62`, store `[viewSet+0x10]` `0x25d3e6f` | derived from both +0x898 flags |
| SetViews pairs | `0x25d400e movsxd r13,[rdi]`; `0x25d401b shl esi,4`; scratch allocation `0x25d4020` (fallback `0x25d404a`) | allocates 32 bytes for two entries |
| Pair builder / count | `0x25d4067 imul rcx,rax,0xa60`; `0x25d4071 add rcx,[rdi+8]`; `0x25d4075 mov [rdx-8],rcx`; `0x25d4079 mov [rdx-0x10],rbx`; `0x25d409b mov r8d,r13d`; `0x25d40a8 call [r10+0x18]` | `{sameRS,staged0}`, `{sameRS,staged1}`, count 2, made by the game |

**HIT:** this transformation also scales/rounds source rects +0x200/+0x210
(`0x25d373f/3748` loads; `0x25d38a5..38b7` stores both with
rdi=stagedRecord+0x218), writes mode +0x9a0 (`0x25d3697`), and computes
camera-relative fields/matrices (`0x25d369d..36e9`, `0x25d3cf4..3d95`).
These are additional reasons to provide two complete **source** records before
staging, rather than patch the final pairs or enlarge only `[rs+0x8f0]->count`.
The function does not replace +0x89c with its copy-loop index.

**RULED OUT:** these source-count paths resize `0xa1a18f8`/`0xa1a1930`
for two views. Their complete allocation paths above never read RS+0x8f0.
They remain one shared main-view culling facility with fixed object/group
capacities. Making two consistent source records fixes the *gate identity*,
while the existing count-dependent frame scratch and renderer jobs see both.
There is no discovered "allocate these globals for two views" count to patch.

## 7. Mapping helper and consolidated candidate verdicts (seventh finding)

**HIT:** mapping `0x332bb0(resource,6,outMapping)` calls resource virtual +0x48
at `0x332bfc..2c0b`, with byte size derived from the resource's element count
`[resource+0x28]` and stride/format (`0x332bca..2bf5`). It writes the returned
pointer into `[outMapping]` at `0x332c44`, byte length at +0xc
(`0x332c2e`), and element count at +0x10 (`0x332c47`). For the setup call,
that output is `0xa1a18d8`; setup then publishes it at `0xa1a18f8` as above.
No view set participates in this helper. No null-result check occurs between
`0x25c527c` and the publishing store `0x25c52ac`; therefore a failed/null map
also remains possible, independently of the cloned-index hypothesis.
An absolute-VA qword scan of the PE found no stored pointers to
`0xa1a18f8`, `0xa1a1930`, `0xa1a18c0`, or `0xa1a1928`; the discovered
alias is the RIP-relative block-base destructor described above.

| Candidate explanation / change | Verdict | Evidence and limit |
|---|---|---|
| Increase SetViews count alone | **RULED OUT** as a coherent two-view setup | `0x25d3e3f..4a` source count already published to RS+0x8f0; `0x25d400e..4020` pairs sized from that set, before `0x25d40a8` |
| Pool80 gets `viewCount * size` from RS+0x8f0 | **RULED OUT** | `0x25c4e20/4e31` literal stride/count; `0x25c527c` maps the shared resource; no view count in either path |
| Pool16 gets a per-eye slice | **RULED OUT** | `0x25c530c` allocation 0x20000; slot = atomic object count from `0x25c5519`, not eye number; finish resizes by `[0xa1a18c8]` at `0x25c57f4..5809` |
| Both pools are ordinary per-frame bump scratch | **RULED OUT** | Pool80 is resource mapping `0x25c527c` / unmap `0x25c5a8b`; Pool16 is TLS/default allocator `+0xa0/+0x98`, `0x25c5317/5380`; contrast scratch `0x25d357d` |
| Only main view initializes and publishes pool80 | **HIT** | `0x25c51e9/51ef` equality gate; publication `0x25c52ac`. Main is `[0x6266858]`, not necessarily literal view 0 |
| Null after the finishing pass | **HIT** as an explicit state | `0x25c5a55..5a6b` zero slice, followed by unmap. **POSSIBLE** as timing of the measured crash |
| Null before setup or after a failed map | **POSSIBLE** | mapping/publishing chain `0x25c527c..52ac` lacks a null guard; an actual schedule/map result needs a live check |
| Copy keeps +0x89c=0 while graph runs ordinal 1 | **HIT** as a static hazard; **POSSIBLE** as actual crash cause | copy `0x697ea5/7ead`; graph ordinal `0x25a9f62`; producer argument `0x2540de3/0e02`; mismatch gates `0x25c51e9`, `0x25c53fb`, `0x25c57d2` |
| Patch +0x89c to the second view's index | **POSSIBLE**, strongest minimal fix to test | reproduces the natural assignment `0x6ac586/6ac59e`; restores matching producer/setup/finish eligibility without inventing another culling pool |
| Remove the main-only gates to enable this culling feature for both eyes | **RULED OUT** as a sufficient patch | one shared pointer/counter block and finish null reset `0x25c5a6b`; would require separate resources/lifetimes or serialized work, beyond a count change |
| Supply two source records before RS staging | **POSSIBLE**, proposed integration | source count drives `0x25d31dd`, `0x25d3da1`, `0x25d3e47`, `0x25d400e`; does not prove correctness of every other two-view pass |

## Verification and scope

- Host static analysis only: `PYTHONDONTWRITEBYTECODE=1 .venv-re/bin/python`
  heredocs importing `tools/xmatch/probe.py`; used `open_exe`, `xrefs`,
  `callers`, `region`, `fstart`, `ins`, `dis`, and `PE.bytes/find_all`.
  Linear ranges crossed split function chunks; targeted instruction rechecks
  confirmed the +0x89c copy and argument chain. An exploratory call to an
  unavailable `PE.u64` helper exited 1; the descriptor read was rerun using
  `struct.unpack` and exited 0 (`PlacementMesh` at `0x5e18728`).
- `PYTHONDONTWRITEBYTECODE=1 .venv-re/bin/python tools/docs/check.py
  docs/death-stranding-2/ds2-view-pools.md`: exit 0, including private-detail check.
- `bash tools/check.sh --list`: exit 0, inventory only; the full build/test gate
  was not run under this task's static-analysis-only scope. No host/container
  build or device check was performed.
- `git diff --check`: exit 0; final worktree status contains only this new file.
  No git configuration command, commit, push, PR, or game run.

## 8. Concrete proposed hook and confirming live check (not executed)

**POSSIBLE — implement at `0x25d3150` entry**, the RenderSystem source-set
consumer called at `0x6add74`, immediately upstream of `0x25d3540`:

1. For the measured one-view gameplay path only, replace `rdx` with a complete
   frame-lived 0x18-byte source view set `{count=2, size=2, records, flagsOR}`.
   Allocate space for **two** 0xA60 records aligned to 16. Call
   `0x6978e0(dst0,source0)` and `0x6978e0(dst1,source0)`; retain these and
   any camera backing data for the frame. Do not modify the owner's original
   list to make it claim a record that was never built. This early hook makes
   the `0x25d3150` count consumers and subsequent staging agree; a hook at
   `0x25d3540` entry with the same replacement is a narrower first experiment,
   but misses the earlier setup and is therefore the second choice.
2. **Essential identity fix:** set `dst0+0x89c = 0`,
   `dst1+0x89c = 1`, matching the graph ordinals. Preserve the one-view main
   selection as 0 (first verify `[0x6266858]==0` on the target path).
   Preserve +0 (the frame/update value, naturally assigned from updateArgs+0x28
   by `0x6ac3e8/3ec`) on both copies. Do not use +0 as the eye index.
   Recompute aggregate flags as `dst0.+0x898 | dst1.+0x898`, matching
   `0x25d3e60` and `0x6b57a0`.
3. Give each record its own camera. Starting from the same unshifted camera,
   use opposite eye offsets along camera right and the corresponding off-axis
   frustum; apply them once per **view index**, not frame parity. The camera
   starts at record+0x20 (natural camera setup `0x263e341..34d` calls
   `0x697f10` there; source staging reads its position at `0x25d36a1/36b0/36bf`).
   Rebuild the derived camera matrices using the game's camera helpers; do not
   just offset position while keeping copied inverse/projection matrices.
   `0x2731730` is the existing researched frustum-to-CameraState helper;
   its calling/layout contract is documented in the three input notes. The
   exact mod-side camera edit sequence remains implementation work, not a
   verified result of this pool trace.
4. For full output W x H, set both rect fields +0x200 and +0x210 to
   `{0,0,W/2,H}` for view 0, `{W/2,0,W,H}` for view 1. Set +0x18's
   width/height override consistently to `{W/2,H}` (or zero to request rect-derived
   size, supported by `0x25a3d2e..3d5f`). For a 3840x1080 output this means
   two 1920x1080 rects. Let `0x25d3540` perform mode/resolution conversion
   (`0x25d373f..38b7`) and build the pair list itself.
5. Call the original `0x25d3150` once with the replacement set. Expect
   `RS+0x8f0` count=2 and two distinct staged records; expect SetViews count=2
   and the existing two-slot renderer loop to build both views in the **same
   frame**. Do not allocate another RenderSystem. **Do not increase the two
   culling capacities for this experiment:** the fixed main-only facility
   should retain its original eligibility and lifetime when +0x89c is correct.

This is a concrete upstream list/identity proposal, not a claim that the existing
culling resources will render both cameras' visibility independently. If stereo
requires this main-only optimization on both eyes, that needs a separately
scoped culling redesign or an investigated feature-disable path. No disabling
patch is justified by this section alone.

### Confirming device session

Log without running it in this task. Per frame, correlate these events using the
same frame tag and the record/job pointers (worker order matters):

- At `0x25d3150` / `0x25d3540` entry: source count, both +0x89c values,
  cameras, rects and +0x18 sizes. After staging / at `0x25d40a8`: RS view-set
  count 2; exactly two 16-byte pairs with distinct record pointers, identities
  0/1 and the same RS. At graph builder `0x25a9f74`: job ordinals 0/1 and
  matching pointed-to record identities.
- At setup `0x25c51e0`: incoming edx and main index; after `0x25c52ac`:
  pool80 pointer, mapping pointer, capacity 0x8000; pool16 pointer, size/capacity
  at `0xa1a1928/2c`. Require a nonnull map before any eligible producer.
- At worker wrapper `0x2540db0` / producer entry `0x25c53e0`: job ordinal,
  record+0x89c, argument 5 and main index. **Decisive comparison:** a
  second-view job with ordinal 1 must pass identity 1 and return at
  `0x25c5402` when main=0. Capturing ordinal 1 / identity 0 in the original
  failing configuration would confirm the mismatch hypothesis.
- At the actual main producer: record first slot (esi after `0x25c54ed`),
  group count r11, object slot ebx and pool pointers; require all stores to
  occur after setup and before main finish's `0x25c5a6b`. Record the null-reset
  event and verify no eligible producer runs afterward. This distinguishes
  not-yet-mapped, failed map, and already-finished cases without guessing.
- Acceptance: both graph ordinals execute and both eye images occur every frame,
  with opposite camera offsets and half-width rects; no `0x25c5718` fault.
  Check placement geometry in both eyes because bypassing this main-only
  optimization for view 1 may reveal a separate rendering limitation. Passing
  this session confirms the proposed lifetime/index repair and two-view setup,
  not all other per-pass stereo correctness.
