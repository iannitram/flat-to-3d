// Imported into flat-to-3d (GPL-3.0-only).
// Source: https://github.com/howesjamie5-code/SM2VR @ f5f99d102224ce16fe8d6cd281f20b3aed3a965d
// Upstream path: src/stereo_probe.cpp (lines 156-205, 1834-2050, 2228-2380, 2827-3025)
// License: GPL-3.0
// Credit: howesjamie5-code, based on SpidyVR by Ilya Mezerowsky (IlyaMez)
// Note: Focused stereo view lifecycle, converged frustum placement, D3D12 resource unwrapping, and entry-byte signatures; OpenXR 6DoF motion-controller rig omitted.

// --- Excerpt 1: ViewSettings (0x38 bytes) & SM2 engine function typedefs (lines 156-205) ---
namespace {
using Maintain = void (*)(void*);
// Spider-Man 2's view create takes its settings as one block (MilesMorales.exe passed them one by one):
// the game's own callers (0x35cb4b4, the twin of MM's 0x255b634) fill it like this; it copies 0x38 bytes
// and raises the width and height to at least 16.
struct ViewSettings {
    const char* name;
    float nearZ, farZ, fov;
    uint32_t width, height, flags;
    void* owner;
    uint8_t first = 0, second = 1;
    uint16_t pad0 = 0;
    uint32_t kind = 2;
    int32_t index = -1;
    uint32_t pad1 = 0;
};
static_assert(sizeof(ViewSettings) == 0x38 && offsetof(ViewSettings, width) == 0x14 &&
              offsetof(ViewSettings, owner) == 0x20 && offsetof(ViewSettings, kind) == 0x2c);
using Create = void* (*)(void*, const ViewSettings*);
using Submit = void (*)(void*, const Descriptor*);
// Spider-Man 2's pose setter takes a third argument; the game's own pose-then-submit passes 0.
using SetPose = void (*)(Descriptor*, const float*, uint64_t);
using Lens = void (*)(Descriptor*, float, float, float, float, float, float, float, float, float, float, bool,
                      bool);
using Tone = uint64_t (*)(void*, void*, void*, void*, void*, uint64_t);
using RenderOffscreen = uint8_t (*)();
Maintain originalMaintain{}, originalCopyFinal{};
// MilesMorales.exe's view update takes a flag in rdx that Spider-Man.exe's did not: with it set
// the update resizes the view's render buffers (1d7f900). It must reach the game as the caller gave it.
using Update = void (*)(void*, uint8_t);
Update originalUpdate{};
Tone originalTone{};
Submit originalSubmit{};
RenderOffscreen originalRenderOffscreen{};
void* submitHook{};
void* renderOffscreenHook{};
// The stock camera's latest submit was replaced by the tracked head view.
std::atomic<bool> activeAligned{};
using RenderActor = void (*)(void*, void*, uint8_t);
// Spider-Man 2's display setup and scene submit read a fifth argument (a byte flag; a 0x50-byte
// result block the submit clears): the detours pass it on, or the game reads the detour's stack.
using SetupDisplay = void (*)(void*, void*, void*, uint32_t, uint64_t);
using Visibility = void (*)(void*);
RenderActor originalRenderActor{};
SetupDisplay originalSetupDisplay{};
void* renderActorHook{};
void* setupDisplayHook{};
std::atomic<uint64_t> playerRecord{}, localActor{};
// latchedHide: immersive, and the eyes must not draw the hero, because the
// body (native_body) is not turning its joints with its head shrunk.

// --- Excerpt 2: placeEyes() stereo camera & asymmetric frustum submission (lines 1834-2050) ---
void placeEyes() {
    Descriptor main{};
    const auto primary = pointer(base + 0xc2ca220);
    const bool render = read(primary, &main, sizeof(main)) && native_view::valid(main) && !retiring();
    // This frame's hero rope update, if one ran since the previous frame.
    uint64_t ropeSamples{};
    Vec3 ropeHero{};
    native_webs::heroSample(ropeSamples, ropeHero);
    const bool shared = placedHero.fresh(ropeSamples, ropeHero);
    const bool activePlaced = activeHeroPlaced;
    activeHeroPlaced = false;
    native_eyes::Command desired{};
    bool controlled{};
    if (render && frameHead.frame == frameIndex) {
        // The active view and the HUD went to this command's head (latchHead).
        desired = frameHead.command;
        controlled = frameHead.controlled;
    } else if (render) {
        AcquireSRWLockShared(&commandLock);
        desired = command;
        controlled = desired.enabled && GetTickCount64() < commandDeadline;
        ReleaseSRWLockShared(&commandLock);
    }
    latchedImmersive = render && enabled && controlled && desired.enabled == 1;
    // The game's view is on the head and both eyes render: it need not.
    restGameView(primary, latchedImmersive && (config.createViews & 32) && live.load() == 2 &&
                              !native_gpu::screenRequested() && !recordingFov.load(std::memory_order_relaxed));
    // The eyes' jobs of this frame mark into the resting view's list (see rested).
    if (const auto resting = rested.load(); resting && clearDrawn(resting))
        InterlockedIncrement64(&SpidyDrawnFrames);
    // The HUD's second movie goes on its panel while the eyes are shown.
    // On the game screen in stereo only in a frame whose panel went onto
    // that screen (placeScreenHud, earlier in the frame): without the panel
    // (a pause menu: the game places none) the movie stays in the game's own
    // frame, which the headset then shows.
    if (render && enabled && controlled && (config.createViews & 4) &&
        (desired.enabled != 3 || screenHudFrame == frameIndex))
        native_hud::eyesShown(desired.enabled == 3);
    // 0.0.208 (the user: Peter out of his suit invisible in "Roll Like We Used To", eyes and monitor): the body could not
    // be put on him, and this hid him everywhere. Only Spider-Man is hidden for lack of the body; anyone else stays.
    latchedHide = latchedImmersive && !native_body::drawn() && !heroOutOfSuit.load(std::memory_order_relaxed);
    // Through a symbiote move the game keeps drawing the hero (its tentacles need the live model); the
    // eyes still leave out its own instance (renderActor).
    const bool symbioteShown =
        SpidySymbioteShow == 1 && GetTickCount64() < heroPiecesUntil.load(std::memory_order_relaxed);
    if ((config.createViews & 4) && (latchedImmersive || hiddenHero.load()))
        updateHero(latchedImmersive, latchedHide && !symbioteShown);
    // The game's own venom on the hero (0.0.156): watched spawns, and a charged VR fist's, here on the main thread.
    game_body_effects::mainThread(playerRecord.load());
    if (!render)
        return;
    latchedSerial = controlled ? desired.serial : 0;
    localActor = playerRecord.load() ? pointer(playerRecord.load()) : 0;
    if (!activeAligned) // otherwise main carries the head lens; submit() kept the stock shape
        flatAspect = (main.values[0x404 / 4] - main.values[0x400 / 4]) /
                     (main.values[0x40c / 4] - main.values[0x408 / 4]);
    RenderOffset placed{};
    placed.generation = ++generation;
    placedFrame = frameIndex;
    AcquireSRWLockExclusive(&jobLock);
    InterlockedIncrement64(&SpidyStereoFrames.sequence);
    SpidyStereoFrames.latched = latchedSerial;
    InterlockedIncrement64(&SpidyStereoFrames.sequence);
    ReleaseSRWLockExclusive(&jobLock);
    // Tracking sampled the player before this frame's gameplay moved it. Move
    // both eyes with the player to the frame being rendered, so the camera,
    // world, and body come from one simulation state. Use the position the
    // game's web lines started from this frame; they then leave the wrists.
    bool anchored{}, rejected{};
    float lag = -1, activeLag = -1;
    if (latchedImmersive && desired.anchored) {
        const auto& hero = heroFrames[heroSlot.load(std::memory_order_acquire) % heroFrames.size()];
        const Vec3 transform{hero.transform[12], hero.transform[13], hero.transform[14]};
        const Vec3 rendered = shared ? ropeHero : transform;
        anchored = hero.instance && native_eyes::reanchorOffset(desired.anchor, rendered, placed.offset);
        rejected = !anchored;
        if (shared) {
            lag = length(transform - ropeHero);
            placed.ropes = native_webs::ropeStarts(ropeSamples, placed.ropeStarts);
        }
        if (activePlaced)
            activeLag = length(activeHeroPosition - rendered);
    }
    recordOffset(placed, anchored, rejected, lag, activeLag);
    if (latchedImmersive && frameHead.frame == frameIndex && frameHead.viewed) {
        // The HUD and the eyes should have moved with the player alike.
        const float mismatch = length(placed.offset - frameHead.offset);
        native_hud::publish([&](native_hud::Data& d) { d.offsetMismatch = std::max(d.offsetMismatch, mismatch); });
    }
    // The early submit sets up culling and lighting. Gameplay can still move
    // the hero after it: use the eyes' final render-frame placement for the
    // monitor too, before either view's render job is copied. Otherwise the
    // desktop can look into the back while the eyes are already at the head.
    // Do not replace the deliberately selected stock monitor or flat screen.
    shadowLensSame = controlled && desired.enabled >= 2;
    if (latchedImmersive) {
        Mat4 pose{};
        native_eyes::Bounds lens{};
        if (native_eyes::headView(desired, pose, lens)) {
            pose[12] += placed.offset.x;
            pose[13] += placed.offset.y;
            pose[14] += placed.offset.z;
            auto aligned = main;
            reinterpret_cast<Lens>(base + 0x2c75560)(
                &aligned, near_clip::metres(), main.farZ(), lens.left, lens.right, lens.top, lens.bottom,
                0, 0, main.values[0x428 / 4], main.values[0x42c / 4], false, false);
            reinterpret_cast<SetPose>(base + 0x2c76310)(&aligned, pose.data(), 0);
            if (native_view::valid(aligned)) {
                // Covers both eyes: what the first eye fits its shadow cascades to.
                shadowLens = aligned;
                shadowLensPass = offscreenPass;
                if (config.createViews & 8) {
                    originalSubmit(reinterpret_cast<void*>(primary), &aligned);
                    activeAligned = true;
                }
                // RECORDING FOV (SpidyVR 0.7.0, #46): the window's own lens, submitted last, just the angle
                // across of the window's shape, turned as RECORDING SMOOTHING says. The view still culls with
                // the head's lens covering both eyes (the early submit), so the headset sees all it did.
                const int degrees = recordingFov.load(std::memory_order_relaxed);
                if (!degrees || !(config.createViews & 8) || live.load() != 2 || native_gpu::screenRequested()) {
                    recordingSmoothing.reset();
                    recordingTick = 0;
                } else {
                    Mat4 view = pose;
                    if (const int level = recordingSmoothLevel.load(std::memory_order_relaxed); level > 0) {
                        static const double frequency = [] {
                            LARGE_INTEGER f{};
                            QueryPerformanceFrequency(&f);
                            return static_cast<double>(f.QuadPart);
                        }();
                        LARGE_INTEGER tick{};
                        QueryPerformanceCounter(&tick);
                        const auto now = static_cast<uint64_t>(tick.QuadPart);
                        const float seconds = recordingTick ? static_cast<float>((now - recordingTick) / frequency) : 0;
                        recordingTick = now;
                        view = recordingSmoothing.update(view, seconds, true, level * 5);
                    } else {
                        recordingSmoothing.reset();
                        recordingTick = 0;
                    }
                    float aspect = flatAspect.load();
                    if (!std::isfinite(aspect) || aspect < .2f || aspect > 6)
                        aspect = 16.f / 9;
                    const float halfWidth = std::tan(static_cast<float>(degrees) * .00872664626f);
                    const float halfHeight = halfWidth / aspect;
                    auto desktop = main;
                    reinterpret_cast<Lens>(base + 0x2c75560)(&desktop, near_clip::metres(), main.farZ(), -halfWidth,
                                                             halfWidth, -halfHeight, halfHeight, 0, 0,
                                                             main.values[0x428 / 4], main.values[0x42c / 4], false,
                                                             false);
                    reinterpret_cast<SetPose>(base + 0x2c76310)(&desktop, view.data(), 0);
                    if (native_view::valid(desktop))
                        originalSubmit(reinterpret_cast<void*>(primary), &desktop);
                }
            }
        }
    }
    for (auto& slot : eyes)
        // A load can replace the native view pool between frames. maintain()
        // forgets an eye that left it; until then, never write to one.
        if (auto eye = slot.load(); eye && owned(eye)) {
            auto descriptor = main;
            const unsigned index = eye == eyes[0].load() ? 0 : 1;
            if (controlled && (desired.enabled == 2 || desired.enabled == 3)) {
                // The game screen in stereo: the game's camera set apart
                // sideways, each lens shifted the other way (stereoEyes).
                const bool stereo = desired.enabled == 3;
                // The stock camera's jitter is in its own render size's pixels.
                if (stereo || (eyeTemporal.load() & 1)) {
                    const auto jitter = (eyeTemporal.load() & 1)
                                            ? eyeJitter(index)
                                            : std::array<float, 2>{main.values[0x428 / 4], main.values[0x42c / 4]};
                    auto pose = main.pose();
                    float shift{};
                    if (stereo) {
                        const auto apart = native_eyes::stereoEyes(
                            native_eyes::stereo(desired), {main.values[0x400 / 4], main.values[0x404 / 4],
                                                           main.values[0x408 / 4], main.values[0x40c / 4]});
                        const float side = index == 0 ? -apart.separation / 2 : apart.separation / 2;
                        for (int i = 0; i < 3; ++i)
                            pose[12 + i] += pose[i] * side;
                        shift = index == 0 ? apart.shift : -apart.shift;
                    }
                    reinterpret_cast<Lens>(base + 0x2c75560)(
                        &descriptor, main.nearZ(), main.farZ(), main.values[0x400 / 4] + shift,
                        main.values[0x404 / 4] + shift, main.values[0x408 / 4], main.values[0x40c / 4], 0, 0,
                        jitter[0], jitter[1], false, false);
                    reinterpret_cast<SetPose>(base + 0x2c76310)(&descriptor, pose.data(), 0);
                }
                reinterpret_cast<Submit>(base + 0x2c95200)(eye, &descriptor);
                matchDistances(eye, descriptor, index);
                continue;
            }
            // A scene around the viewer: the eye on this frame's own camera,
            // so a cut or a camera move is in the same frame as the scene.
            auto pose = !controlled ? native_view::relativePose(main.pose(), {{index == 0 ? -.032f : .032f, 0, 0}, {}})
                        : desired.enabled == 4 ? native_eyes::onCamera(sceneBasis(desired, main), desired.eyes[index].world)
                                               : desired.eyes[index].world;
            pose[12] += placed.offset.x;
            pose[13] += placed.offset.y;
            pose[14] += placed.offset.z;
            // A square diagnostic image needs a square 90-degree frustum.
            // The main camera has an ultrawide desktop projection. Rebuild all
            // derived matrices through the verified native lens constructor.
            const float aspect = static_cast<float>(config.width) / config.height;
            const auto& fov = desired.eyes[index].fov;
            const auto jitter = eyeJitter(index);
            const float nearZ = controlled && desired.enabled == 1 ? near_clip::metres() : main.nearZ();
            reinterpret_cast<Lens>(base + 0x2c75560)(
                &descriptor, nearZ, main.farZ(), controlled ? std::tan(fov[0]) : -aspect,
                controlled ? std::tan(fov[1]) : aspect, controlled ? -std::tan(fov[3]) : -1,
                controlled ? -std::tan(fov[2]) : 1, 0, 0, jitter[0], jitter[1], false, false);
            reinterpret_cast<SetPose>(base + 0x2c76310)(&descriptor, pose.data(), 0);
            reinterpret_cast<Submit>(base + 0x2c95200)(eye, &descriptor);
            matchDistances(eye, descriptor, index);
        }
}

// --- Excerpt 3: renderOffscreen() & maintain() offscreen view creation + D3D12Resource unwrap (lines 2228-2380) ---
// 1920240 sets up this frame's render jobs for the offscreen views.
uint8_t renderOffscreen() {
    ++offscreenPass;
    ++SpidyShadowData.passes;
    native_body::renderFrame();
    if (!lateEyes && (enabled || live.load() || hiddenHero.load()))
        placeEyes();
    return originalRenderOffscreen();
}
void maintain(void* manager) {
    const bool ours = reinterpret_cast<uintptr_t>(manager) == base + 0xc2ca220;
    Descriptor main{};
    auto primary = pointer(base + 0xc2ca220);
    const bool valid = ours && read(primary, &main, sizeof(main)) && native_view::valid(main);
    AcquireSRWLockExclusive(&creation);
    // A load can replace the native view pool. Check ownership before any write.
    if (ours)
        for (unsigned i = 0; i < 2; ++i)
            if (auto eye = eyes[i].load(); eye && !owned(eye)) {
                eyes[i] = nullptr;
                if (!retired[i])
                    --live;
                retired[i] = false;
                stopRequested = true;
                AcquireSRWLockExclusive(&telemetry);
                InterlockedIncrement64(&SpidyStereoData.sequence);
                SpidyStereoData.error = 2003;
                InterlockedIncrement64(&SpidyStereoData.sequence);
                ReleaseSRWLockExclusive(&telemetry);
            }
    if (ours && enabled && !stopRequested && (config.createViews & 1) &&
        (!attempted || retired[0] || retired[1]) && valid && GetTickCount64() < deadline &&
        (config.durationMs || GetTickCount64() < commandDeadline)) {
        attempted = true;
        static const char* names[] = {"Spidy left eye test", "Spidy right eye test"};
        for (unsigned i = 0; i < 2; ++i) {
            if (!eyes[i]) {
                creatingEye = true;
                const ViewSettings settings{names[i], main.nearZ(), main.farZ(), 90.f, config.width, config.height, 28,
                                            nullptr};
                eyes[i] = reinterpret_cast<Create>(base + 0x2c9c590)(manager, &settings);
                creatingEye = false;
                // Render jobs copy views from the next frame on (1920240).
                if (eyes[i] && (config.createViews & 16))
                    giveOcclusion(eyes[i].load());
                AcquireSRWLockExclusive(&telemetry);
                InterlockedIncrement64(&SpidyStereoData.sequence);
                if (eyes[i]) {
                    ++live;
                    ++SpidyStereoData.created;
                    if (config.createViews & 4)
                        // 0x80 selects the active postprocessing profile in
                        // 183e9a0. Secondary views otherwise receive defaults,
                        // including a different exposure mode. 0x400 sends the
                        // display conversion into our output target at +0xfa0.
                        InterlockedOr(reinterpret_cast<volatile LONG*>(
                                          reinterpret_cast<uintptr_t>(eyes[i].load()) + 0x1daec),
                                      0x480);
                    // Use the engine's own asynchronous GPU readback path.
                    // This is enabled once, before deferred view initialization.
                    if (config.createViews & 2)
                        reinterpret_cast<Maintain>(base + 0x2c651b0)(eyes[i].load());
                } else {
                    SpidyStereoData.error = 2001 + i;
                    stopRequested = true;
                }
                InterlockedIncrement64(&SpidyStereoData.sequence);
                ReleaseSRWLockExclusive(&telemetry);
            } else if (retired[i]) {
                InterlockedAnd(
                    reinterpret_cast<volatile LONG*>(reinterpret_cast<uintptr_t>(eyes[i].load()) + 0x1dae4),
                    ~1L);
                retired[i] = false;
                ++live;
            }
        }
    }
    ReleaseSRWLockExclusive(&creation);
    if (ours && retiring())
        for (unsigned i = 0; i < 2; ++i)
            if (auto eye = eyes[i].load(); eye && !retired[i]) {
                // Exclude from new render jobs but retain storage for already queued
                // work. The game's normal shutdown owns final resource destruction.
                // Immediate native deletion caused a worker to use a null resource.
                InterlockedOr(reinterpret_cast<volatile LONG*>(reinterpret_cast<uintptr_t>(eye) + 0x1dae4),
                              1);
                retired[i] = true;
                --live;
                AcquireSRWLockExclusive(&telemetry);
                InterlockedIncrement64(&SpidyStereoData.sequence);
                ++SpidyStereoData.retired;
                InterlockedIncrement64(&SpidyStereoData.sequence);
                ReleaseSRWLockExclusive(&telemetry);
            }
    // The engine initializes queued resources here. Eye poses are placed in
    // placeEyes(), before the next frame's render jobs copy the views.
    if (ours && lateEyes)
        placeEyes();
    originalMaintain(manager);
    if (!ours)
        return;
    ++frameIndex;
    if (SpidyCommandData.tracing)
        ++SpidyCommandData.frames;
    AcquireSRWLockExclusive(&telemetry);
    auto& d = SpidyStereoData;
    InterlockedIncrement64(&d.sequence);
    ++d.frames;
    d.primary = primary;
    d.thread = GetCurrentThreadId();
    mainThread = d.thread;
    for (unsigned i = 0; i < 2; ++i) {
        if (!eyes[i])
            continue;
        bool present = false;
        for (unsigned slot = 0; slot < 8; ++slot)
            present |= pointer(base + 0xc2ca250 + slot * 8) == reinterpret_cast<uintptr_t>(eyes[i].load());
        if (!present) {
            eyes[i] = nullptr;
            if (!retired[i])
                --live;
            retired[i] = false;
            d.error = 2003;
            continue;
        }
        auto& e = d.eyes[i];
        e.view = reinterpret_cast<uintptr_t>(eyes[i].load());
        e.texture = pointer(e.view + 0x1e28);
        e.textureObject = pointer(e.texture + 0x40);
        // Register before the render worker records this frame. GPU state is
        // learned from actual submitted transitions, never an assumed UAV state.
        // Spider-Man 2's D3D11Texture2D keeps its resource at [+38]+8 (MilesMorales.exe: [+38]+0); see its
        // slots 4 and 5 (0x2cc17f0, 0x2cc1d60).
        if (e.textureObject && pointer(e.textureObject) == base + 0x8324540)
            native_gpu::registerEye(
                i, reinterpret_cast<ID3D12Resource*>(pointer(pointer(e.textureObject + 0x38) + 8)));
        e.updates = updates[i].load();
        read(e.view + 0x1dae4, &e.flags, 4);
        e.occlusion = pointer(e.view + 0x1a00) != 0;
        read(e.view + 0x1da78, &e.width, 4);
        read(e.view + 0x1da7c, &e.height, 4);
        read(pointer(e.view + 0x1e38) + 0x1b978, &e.renderWidth, 4);
        read(pointer(e.view + 0x1e38) + 0x1b97c, &e.renderHeight, 4);
        read(e.view + 0x460, &e.viewportWidth, 4);
        read(e.view + 0x464, &e.viewportHeight, 4);
        read(e.view, e.pose, sizeof(e.pose));
        e.readback = pointer(e.view + 0x1dad0);
        read(e.view + 0x1dad8, &e.readbackBytes, 4);
        read(e.view + 0x1dadc, &e.readbackCompleted, 4);
    }
    InterlockedIncrement64(&d.sequence);
    ReleaseSRWLockExclusive(&telemetry);
}

// --- Excerpt 4: Entry-byte prologue checks & MinHook target RVAs (lines 2827-3025) ---
        const unsigned char maintainBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x6c, 0x24, 0x10};
        const unsigned char createBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x10, 0x48, 0x89};
        const unsigned char updateBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10};
        const unsigned char readbackBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10};
        const unsigned char copyFinalBytes[] = {0x40, 0x53, 0x48, 0x83, 0xec, 0x30, 0xf6, 0x81, 0xe4, 0xda, 0x01, 0x00, 0x20};
        const unsigned char toneBytes[] = {0x48, 0x8b, 0xc4, 0x48, 0x89, 0x50, 0x10};
        const unsigned char lensBytes[] = {0x48, 0x8b, 0xc4, 0x48, 0x89, 0x58, 0x08, 0x48};
        const unsigned char copyJobBytes[] = {0x48, 0x8b, 0xc4, 0x48, 0x89, 0x68, 0x18, 0x48};
        const unsigned char beginJobBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x57, 0x48, 0x83, 0xec, 0x30};
        const unsigned char endJobBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10};
        const unsigned char initBuffersBytes[] = {0x40, 0x53, 0x48, 0x83, 0xec, 0x30, 0x44, 0x8b, 0x4a, 0x04};
        // A buffer set's sizes; the test for which targets its kind gets, and
        // the kinds' masks it reads (3d11b18: an offscreen view's is 0x20);
        // TemporalAa up to its test of the render context's anti-aliasing.
        const unsigned char sizeBuffersBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x6c, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x20, 0x57, 0x41, 0x54};
        // Spider-Man 2: the target-kind test's mask read (2c6ef08: kind at +38, masks 5d65408, test of the
        // target's low 19 bits); its masks (kinds 0-2: 7ffff, 7ffff, 3fcc8); TemporalAa's test of the
        // context's anti-aliasing (2c2dccb: cmp [c2c6a10], 1) and its job read (2c2dcd8: [c2c6af0]).
        const unsigned char targetKindBytes[] = {0x8b, 0x41, 0x38, 0x48, 0x8d, 0x0d, 0xf6, 0x64, 0x0f, 0x03,
                                                 0x8b, 0x04, 0x81, 0x49, 0x85, 0xc0};
        const unsigned char kindMaskBytes[] = {0xff, 0xff, 0x07, 0, 0xff, 0xff, 0x07, 0, 0xc8, 0xfc, 0x03, 0};
        const unsigned char temporalBytes[] = {0x83, 0x3d, 0x3e, 0x8d, 0x69, 0x09, 0x01, 0x0f, 0x85,
                                               0x06, 0x0b, 0x00, 0x00, 0x4c, 0x8b, 0x35, 0x11, 0x8e, 0x69, 0x09};
        const unsigned char renderActorBytes[] = {0x48, 0x8b, 0xc4, 0x44, 0x88, 0x40, 0x18, 0x48,
                                                  0x89, 0x50, 0x10, 0x48, 0x89, 0x48, 0x08};
        // A view's model job setup; there, its reads of the view's +1cc8 x
        // +1cc4 and of its rendered size and half tangents into +2fc and +300;
        // the lens scale's read of +41c and store to +1cc4 (189e4b0) with its
        // two numerators and 16:9.
        const unsigned char setupModelsBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8b, 0x02, 0x48, 0x8b, 0xf9, 0x48, 0x89, 0x01, 0x48, 0x8b, 0x4a, 0x08, 0xc5};
        const unsigned char modelScaleBytes[] = {0xf3, 0x41, 0x0f, 0x10, 0x8a, 0xc8, 0x1c, 0x00, 0x00,
                                                 0xf3, 0x41, 0x0f, 0x59, 0x8a, 0xc4, 0x1c, 0x00, 0x00};
        const unsigned char modelRequestBytes[] = {0xf3, 0x41, 0x0f, 0x10, 0x8a, 0x4c, 0x04, 0x00, 0x00,
                                                   0xf3, 0x41, 0x0f, 0x5e, 0x8a, 0x24, 0x04, 0x00, 0x00,
                                                   0xf3, 0x41, 0x0f, 0x10, 0x82, 0x48, 0x04, 0x00, 0x00,
                                                   0xf3, 0x41, 0x0f, 0x5e, 0x82, 0x20, 0x04, 0x00, 0x00};
        const unsigned char modelRequestStoreBytes[] = {0xf3, 0x0f, 0x11, 0x8f, 0xfc, 0x02, 0x00, 0x00,
                                                        0xf3, 0x0f, 0x11, 0x97, 0x00, 0x03, 0x00, 0x00};
        const unsigned char lensAspectBytes[] = {0xf3, 0x0f, 0x10, 0x81, 0x1c, 0x04, 0x00, 0x00};
        const unsigned char lensScaleBytes[] = {0xf3, 0x0f, 0x11, 0xb3, 0xc4, 0x1c, 0x00, 0x00};
        const unsigned char numeratorBytes[] = {0x29, 0x42, 0xc2, 0x3e, 0x97, 0xac, 0x2c, 0x3f};
        const unsigned char widescreenBytes[] = {0x39, 0x8e, 0xe3, 0x3f};
        // "Is this the active view" (view == ViewContextManager +f8), and its
        // five calls in the impostor code (the impostor submit job, both
        // ImpostorHQModelRegJob launchers).
        const unsigned char isActiveViewBytes[] = {0x48, 0x3b, 0x0d, 0xc9, 0x1c, 0x63, 0x09, 0x0f, 0x94, 0xc0, 0xc3};
        const struct {
            uintptr_t rva;
            unsigned char bytes[5];
        } impostorCalls[] = {{0x1c03b85, {0xe8, 0x66, 0x55, 0x1a, 0x00}}, {0x1c06676, {0xe8, 0x75, 0x2a, 0x1a, 0x00}},
                             {0x1c06686, {0xe8, 0x65, 0x2a, 0x1a, 0x00}}, {0x1c0678a, {0xe8, 0x61, 0x29, 0x1a, 0x00}},
                             {0x1c0679a, {0xe8, 0x51, 0x29, 0x1a, 0x00}}};
        // The impostor visibility queries; their result's distance, set to 145 m
        // first and to the lens's last, and the result returned.
        const unsigned char impostorQueriesBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x6c, 0x24, 0x10,
                                                      0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x41, 0x56, 0x41, 0x57};
        const unsigned char reachFirstBytes[] = {0xc7, 0x80, 0x88, 0x00, 0x00, 0x00, 0x00, 0x00, 0x11, 0x43};
        const unsigned char reachLastBytes[] = {0xf3, 0x0f, 0x11, 0xbb, 0x88, 0x00, 0x00, 0x00, 0x48, 0x8b, 0xc3};
        const unsigned char setupDisplayBytes[] = {0x4d, 0x85, 0xc0, 0x0f, 0x84, 0x49, 0x04, 0x00, 0x00};
        const unsigned char enqueueBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x6c, 0x24, 0x10};
        // ActorDrawAction's DrawOff/DrawOn: toggle flag 0x20 at +5c and mark
        // the instance for the renderer. Called only from maintain().
        const unsigned char drawOffBytes[] = {0x8b, 0x41, 0x5c, 0xa8, 0x20, 0x75, 0x41,
                                              0x83, 0xc8, 0x20, 0x89, 0x41, 0x5c};
        const unsigned char drawOnBytes[] = {0x8b, 0x41, 0x5c, 0xa8, 0x20, 0x74, 0x41,
                                             0x83, 0xe0, 0xdf, 0x89, 0x41, 0x5c};
        // View submit, the stock camera's call to it in 1646e10, and the pose setter.
        const unsigned char submitBytes[] = {0x48, 0x3b, 0xd1, 0x0f, 0x84, 0x92, 0x00, 0x00};
        const unsigned char cameraSubmitBytes[] = {0xe8, 0x2f, 0x93, 0x30, 0x00};
        const unsigned char poseBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x57, 0x48, 0x83, 0xec};
        // Offscreen render setup, its only call (in the frame function 175a060,
        // after the history shift 18a13c0 and before view maintenance), and the
        // history shift's per-view copy 189ee00 that placeEyes() relies on.
        const unsigned char renderOffscreenBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x57, 0x48, 0x83, 0xec, 0x20, 0x33, 0xdb, 0x48, 0x8d, 0x3d, 0x0d, 0x8c, 0x5c};
        const unsigned char frameOffscreenBytes[] = {0xe8, 0x66, 0x62, 0x20, 0x00};
        const unsigned char submitSceneBytes[] = {0x48, 0x8b, 0xc4, 0x48, 0x89, 0x58, 0x10, 0x48, 0x89, 0x70, 0x18, 0x48, 0x89, 0x78, 0x20, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41};
        // Spider-Man 2's KeyLightContext builder 2a938b0, up to its tests of the context and r9.
        const unsigned char buildKeyLightBytes[] = {0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xec, 0x20,
                                                    0x48, 0x8b, 0xfa, 0x48, 0x8b, 0xf1};
        const unsigned char historyBytes[] = {0x40, 0x57, 0x48, 0x83, 0xec, 0x20, 0x8b, 0x05, 0x8c, 0x8b, 0x68, 0x09, 0x48, 0x8b, 0xf9, 0x39, 0x81, 0x90, 0x0f};
        // A view's occlusion builder, up to its test of +1ba0.
        const unsigned char occlusionBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24,
                                                0x18, 0x57, 0x48, 0x83, 0xec, 0x40, 0x48, 0x8b, 0xf9,
                                                0x48, 0x83, 0xb9, 0x00, 0x1a, 0x00, 0x00, 0x00};
        // The HUD follower's placement and the render instance's transform setter.
        const unsigned char hudPlaceBytes[] = {0x40, 0x53, 0x48, 0x81, 0xec, 0x20, 0x01, 0x00, 0x00, 0x48, 0x8b, 0xd9, 0x48, 0x83, 0xc1, 0x7c, 0xe8, 0xfb};
        const unsigned char setTransformBytes[] = {0x48, 0x8b, 0xc4, 0x48, 0x89, 0x58, 0x08, 0x48, 0x89, 0x70, 0x10};
        // A view's adapted luminance for shaders: its own buffer at +16f0.
        const unsigned char adaptedLumBytes[] = {0x48, 0x8d, 0x81, 0x68, 0x19, 0x00, 0x00, 0x4c, 0x8b, 0x00};
        if (!entry(0x2c9c780, maintainBytes, sizeof(maintainBytes)) ||
            !entry(0x2c97b10, adaptedLumBytes, sizeof(adaptedLumBytes)) ||
            !entry(0x2c95200, submitBytes, sizeof(submitBytes)) ||
            !entry(0x298becc, cameraSubmitBytes, sizeof(cameraSubmitBytes)) ||
            !entry(0x2c76310, poseBytes, sizeof(poseBytes)) ||
            !entry(0x2d01600, renderOffscreenBytes, sizeof(renderOffscreenBytes)) ||
            !entry(0x2d01b30, submitSceneBytes, sizeof(submitSceneBytes)) ||
            !entry(0x2afb395, frameOffscreenBytes, sizeof(frameOffscreenBytes)) ||
            !entry(0x2c9abf0, historyBytes, sizeof(historyBytes)) ||
            !entry(0x2c9c590, createBytes, sizeof(createBytes)) ||
            !entry(0x2c96f80, updateBytes, sizeof(updateBytes)) ||
            ((config.createViews & 2) && !entry(0x2c651b0, readbackBytes, sizeof(readbackBytes))) ||
            ((config.createViews & 16) && !entry(0x2c9b8e0, occlusionBytes, sizeof(occlusionBytes))) ||
            !entry(0x2c656d0, copyFinalBytes, sizeof(copyFinalBytes)) ||
            !entry(0x2c32a70, toneBytes, sizeof(toneBytes)) ||
            !entry(0x2c75560, lensBytes, sizeof(lensBytes)) ||
            !entry(0x2d03240, copyJobBytes, sizeof(copyJobBytes)) ||
            !entry(0x2c99e30, beginJobBytes, sizeof(beginJobBytes)) ||
            !entry(0x2c99ec0, endJobBytes, sizeof(endJobBytes)) ||
            !entry(0x2c6cb70, initBuffersBytes, sizeof(initBuffersBytes)) ||
            !entry(0x2c6ebf0, sizeBuffersBytes, sizeof(sizeBuffersBytes)) ||
            !entry(0x2b59660, renderActorBytes, sizeof(renderActorBytes)) ||
            !entry(0x2b555e0, setupModelsBytes, sizeof(setupModelsBytes)) ||
            !entry(0x2c991a0, isActiveViewBytes, sizeof(isActiveViewBytes)) ||
            !entry(0x2a6bc60, impostorQueriesBytes, sizeof(impostorQueriesBytes)) ||
            !entry(0x2d016d0, setupDisplayBytes, sizeof(setupDisplayBytes)) ||
            !entry(0x2c77810, enqueueBytes, sizeof(enqueueBytes)) ||
            !entry(0x2cfa6a0, drawOffBytes, sizeof(drawOffBytes)) ||
            !entry(0x2cfba50, drawOnBytes, sizeof(drawOnBytes)) ||
            
            !entry(0x2cfc580, setTransformBytes, sizeof(setTransformBytes))) {
            result = 1002;
            break;
        }
        // The eyes' distances need the job's and the lens scale's layout as
        // read here; another game build keeps the eye lenses' own.
        distances = !(config.createViews & 64) && (config.createViews & 4) &&
                    entry(0x1ca1dbd, modelScaleBytes, sizeof(modelScaleBytes)) &&
                    entry(0x1ca1edf, modelRequestBytes, 18) && entry(0x1ca1ef1, modelRequestBytes + 18, 18) &&
                    entry(0x1ca1f1d, modelRequestStoreBytes, sizeof(modelRequestStoreBytes)) &&
                    entry(0x1da9b17, lensAspectBytes, sizeof(lensAspectBytes)) &&
                    entry(0x1da9ba8, lensScaleBytes, sizeof(lensScaleBytes)) &&
                    entry(0x4413c08, numeratorBytes, sizeof(numeratorBytes)) &&
                    entry(0x3dcf678, widescreenBytes, sizeof(widescreenBytes));
        temporalReady = entry(0x2c6ef08, targetKindBytes, sizeof(targetKindBytes)) &&
                        entry(0x5d65408, kindMaskBytes, sizeof(kindMaskBytes)) &&
                        entry(0x2c2dccb, temporalBytes, sizeof(temporalBytes));
        eyeTemporal = temporalReady ? eyeTemporalWanted.load() : 0;
        impostors = !(config.createViews & 128) && (config.createViews & 32);
        for (const auto& call : impostorCalls)
            impostors = impostors && entry(call.rva, call.bytes, sizeof(call.bytes));
        impostors = impostors && entry(0x2a6bcad, reachFirstBytes, sizeof(reachFirstBytes)) &&
                    entry(0x1c060f3, reachLastBytes, sizeof(reachLastBytes));
        // Frame pacing's signal from the commands (paceFrame).
        if (!paceEvent)
            paceEvent = CreateEventW(nullptr, FALSE, FALSE, nullptr);
        if (LARGE_INTEGER frequency{}; QueryPerformanceFrequency(&frequency) && frequency.QuadPart > 0)
            qpcFrequency = frequency.QuadPart;
        SpidyPaceData.on = pacing.load() ? 1u : 0u;
        if (!hooked) {
            auto s = MH_Initialize();
            if (s != MH_OK && s != MH_ERROR_ALREADY_INITIALIZED) {
                result = 1100 + s;
                break;
            }
            // The game's body effects on the hero (Miles's venom, 0.0.156): off by itself if the code differs.
            bodyEffectsResult = game_body_effects::install(base);
            maintainHook = reinterpret_cast<void*>(base + 0x2c9c780);
            updateHook = reinterpret_cast<void*>(base + 0x2c96f80);
            copyFinalHook = reinterpret_cast<void*>(base + 0x2c656d0);
            toneHook = reinterpret_cast<void*>(base + 0x2c32a70);
            copyJobHook = reinterpret_cast<void*>(base + 0x2d03240);
            beginJobHook = reinterpret_cast<void*>(base + 0x2c99e30);
            endJobHook = reinterpret_cast<void*>(base + 0x2c99ec0);
            initBuffersHook = reinterpret_cast<void*>(base + 0x2c6cb70);
            sizeBuffersHook = reinterpret_cast<void*>(base + 0x2c6ebf0);
            renderActorHook = reinterpret_cast<void*>(base + 0x2b59660);
            setupModelsHook = reinterpret_cast<void*>(base + 0x2b555e0);
            isActiveViewHook = reinterpret_cast<void*>(base + 0x2c991a0);
            impostorQueriesHook = reinterpret_cast<void*>(base + 0x2a6bc60);
            setupDisplayHook = reinterpret_cast<void*>(base + 0x2d016d0);
            submitHook = reinterpret_cast<void*>(base + 0x2c95200);
            renderOffscreenHook = reinterpret_cast<void*>(base + 0x2d01600);
            hudPlaceHook = hudPlaceOk ? reinterpret_cast<void*>(base + 0x9e53d0) : nullptr;
            submitSceneHook = reinterpret_cast<void*>(base + 0x2d01b30);
            {
                const unsigned char effectsBytes[] = {0x48, 0x89, 0x5c, 0x24, 0x08, 0x55, 0x56, 0x57, 0x41, 0x54,
                                                      0x41, 0x55, 0x41, 0x56, 0x41, 0x57};
                effectsHook = entry(0x2dd8d20, effectsBytes, sizeof(effectsBytes))
                                  ? reinterpret_cast<void*>(base + 0x2dd8d20) : nullptr;
            }
            // 0.0.36: a whole copy of the first eye's KeyLightContext crashed the game a few seconds into play
            // (2adb88a, an instance draw loop): the context holds the view's own caster lists. Off until
            // the shareable parts are known (kShareKeyLight).
            const bool keyLightFound = entry(0x2a938b0, buildKeyLightBytes, sizeof(buildKeyLightBytes));
            sharedShadowsReady = kShareKeyLight && keyLightFound;
            buildKeyLightHook =
                (kShareKeyLight || kObserveKeyLight) && keyLightFound ? reinterpret_cast<void*>(base + 0x2a938b0) : nullptr;
            eyeShadows = sharedShadowsReady ? eyeShadowsWanted.load() : 0;
            s = MH_CreateHook(maintainHook, reinterpret_cast<void*>(maintain),
                              reinterpret_cast<void**>(&originalMaintain));
            if (s == MH_OK)
                s = MH_CreateHook(updateHook, reinterpret_cast<void*>(update),
                                  reinterpret_cast<void**>(&originalUpdate));
            if (s == MH_OK)
                s = MH_CreateHook(copyFinalHook, reinterpret_cast<void*>(copyFinal),
                                  reinterpret_cast<void**>(&originalCopyFinal));
            if (s == MH_OK)
                s = MH_CreateHook(toneHook, reinterpret_cast<void*>(tone),
                                  reinterpret_cast<void**>(&originalTone));
