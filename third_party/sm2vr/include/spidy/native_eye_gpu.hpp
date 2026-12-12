// Imported into flat-to-3d (GPL-3.0-only).
// Source: https://github.com/howesjamie5-code/SM2VR @ f5f99d102224ce16fe8d6cd281f20b3aed3a965d
// Upstream path: include/spidy/native_eye_gpu.hpp
// License: GPL-3.0
// Credit: howesjamie5-code, based on SpidyVR by Ilya Mezerowsky (IlyaMez)

#pragma once
#include <cstdint>
#include <d3d12.h>
#include <wrl/client.h>
#include "xr_timing.hpp"
#include "eye_history.hpp"

namespace spidy::native_gpu {
struct Config {
    uint32_t magic = 0x53475043, version = 3, bytes = sizeof(Config), pid{};
    uint64_t base{}, queue{};
    uint32_t durationMs = 10000, copyToXr{}; // 0 capture, 1 direct, 2 staged
    // eyeAA (was reserved, 0): 1 smooths each staged eye pair with FXAA 3.11
    // quality on its way to the headset (eyeAntiAliasing); 0 copies it as is.
    uint32_t captureImages = 1, eyeAA{};
};
struct Data {
    uint32_t magic = 0x53475044, version = 2, bytes = sizeof(Data), status{};
    int64_t sequence{};
    uint32_t error{}, reserved{};
    uint64_t executes{}, markers{}, matchedMarkers{}, pairs{}, serial{}, generation{}, fence{}, completed{};
    uint64_t begins[2]{}, ends[2]{}, resources[2]{}, pixels[2]{};
    uint32_t states[2]{}, known[2]{}, width{}, height{};
    uint64_t captured{}, reused{}, capturedSerial{};
};
static_assert(sizeof(Config) == 48 && sizeof(Data) == 208);
// Called around the engine's timestamp operation. The D3D12 EndQuery detour
// attaches the stamp to its actual command list, without adding game commands.
void enterMarker(unsigned eye, uint64_t serial, uint64_t generation, bool ended);
void leaveMarker();
void registerEye(unsigned eye, ID3D12Resource* resource);
// Targets have been acquired and waited by OpenXR. They enter and leave in
// RENDER_TARGET state. Arm before publishing the corresponding eye command.
bool arm(uint64_t serial, ID3D12Resource* left, ID3D12Resource* right);
// Wait for copy submission on the OpenXR-bound queue. GPU dependencies remain
// ordered on that queue; allocator reuse and final readback check completion.
bool waitCopy(uint64_t serial, uint32_t timeoutMs);
// Nonblocking copy of the newest complete native pair. Output identifies the
// exact poses required for projection-layer submission, including on reuse.
bool copyLatest(ID3D12Resource* left, ID3D12Resource* right, uint64_t& serial, uint64_t& generation);
uint32_t error();
// Eye anti-aliasing (staged mode only): no game addresses, only the eye images
// the bridge already copies. Each new eye pair is drawn through an FXAA 3.11
// quality pass (luma from RGB, display-encoded values) into the staged images
// the headset copies come from, so its cost is paid once a pair, not once a
// headset frame, and the overlay drawn later on the swapchain images stays
// sharp. A pass that cannot be built (no d3dcompiler_47, an eye image that is
// not readable by shaders) leaves the plain copy and records why (aaFault).
// setEyeAA: 0 off, 1 FXAA; false for another value.
bool setEyeAA(uint32_t mode);
// Eye history (eye_history.hpp): each new pair blended with the pair before
// it, turned to the new pair's view, this percent the old one (0 off, at most
// eye_history::maximumPercent; false above it). After AA, at the headset's size.
bool setEyeHistory(uint32_t percent);
// Update 15: the eye AA mode, history percent and monitor rate in force.
uint32_t eyeAA();
uint32_t eyeHistory();
uint32_t monitorRateNow();
// The views the eyes of the pair with this serial were rendered from (the
// eyes command's serial), for the history pass to turn the old pair to the new.
void noteEyeViews(uint64_t serial, const std::array<eye_history::EyeView, 2>& views);
// SpidyEyeHistoryData, for the launcher's report.
struct HistoryData {
    uint32_t magic = 0x53454844; // SEHD
    uint32_t version = 1;
    uint32_t bytes = 64;
    uint32_t percent{};
    uint32_t fault{};            // the pass could not be built: 1 root, 2 shader, 3 state, 4 views, 5 pictures
    uint32_t reserved{};
    uint64_t blended{};          // pairs blended with the one before
    uint64_t restarted{};        // pairs shown as they came (a cut, a fast turn, the first)
    uint64_t unviewed{};         // pairs without a noted view
    double gpuMs{};              // GPU time of the timed passes, summed
    uint64_t timed{};
};
static_assert(sizeof(HistoryData) == 64);
// Eye supersampling: the eyes are rendered at `percent` of the headset's eye
// size per side (minimumSupersample-maximumSupersample; 100 none) and, staged,
// each pair is filtered down to the headset's size (a Mitchell-Netravali
// filter in linear light) instead of FXAA. setSupersample only before start;
// false for another value. setEyeOutput gives the headset's eye size (its
// swapchain images); 0 x 0, or the eyes' own size, copies them as before.
inline constexpr uint32_t minimumSupersample = 100, maximumSupersample = 200;
bool setSupersample(uint32_t percent);
uint32_t supersample();
void setEyeOutput(uint32_t width, uint32_t height);
// The AA pass's GPU time for both eyes (timestamps on the game's queue), the
// mode now (0 off, 1 FXAA, 2 the supersampled eyes' downsample), why it stopped (0 none; 1 root signature, 2 shader compile,
// 3 pipeline, 4 descriptor heaps, 5 eye image not readable by shaders,
// 6 resources), and how many pairs it smoothed.
void eyeAATiming(TimingMetric& gpu, uint32_t& mode, uint32_t& aaFault, uint64_t& smoothed);
// Update 16: sharpening of the headset's images (CAS, eye_sharpen.hpp), in
// place of copyLatest's copy. setEyeSharpen: 0 off (no pass), 1-200 its
// strength (101-200 Update 21's strong mode); false above 200, or for 1-200
// once the pass has failed. Not in
// the screen-copy mode (it stays 0). The window is then shown from the
// unsharpened image, without Spidy's drawings (no copy is added for it).
bool setEyeSharpen(uint32_t percent);
uint32_t eyeSharpen();
// Trail loosen for the eye history, 0-100. False above 100.
bool setEyeTrail(uint32_t percent);
uint32_t eyeTrail();
// True when this GPU can do variable-rate shading tier 2. Checked once the
// eye device exists. False before that, and when the GPU cannot.
bool vrsTier2();
// Update 24: live.txt eye_debug (eye_debug.hpp): 0 off, 1 both headset images
// made from the left eye's picture. False for any other value.
bool setEyeDebug(uint32_t mode);
uint32_t eyeDebug();
// 0, or why the pass stopped for the session: 1 root signature, 2 shader
// compile, 3 pipeline, 4 descriptor heaps, 5 staged eyes not readable,
// 6 headset images not drawable. The copy is used instead.
uint32_t eyeSharpenFault();
void eyeSharpenTiming(TimingMetric& gpu, uint32_t& percent, uint32_t& fault, uint64_t& sharpened);
// Update 16: the newest GPU time, in ms, of the eye passes now on (AA or the
// supersample filter, history, sharpening) summed; 0 when none is on; NaN
// when one is on but not measured in the last second. Lock-free.
float eyePassesGpuMs();
// The anti-alias pass alone, milliseconds. 0 when it is off. NaN when it is
// on but was not measured in the last second.
float eyeAaGpuMs();
// When the headset's copies (copyLatest) finished on the GPU, measured on the
// CPU the first time the fence is seen passed (every execute the hooks see,
// and every copy): `gpu` from the copy's submission, `pair` from the game's
// submission of the eye pair it copied (stagePair). Both on the game's queue,
// which the OpenXR session is bound to, so a copy finishes only after the game
// work queued before it. Diagnostic, for the session report.
void copyTiming(TimingMetric& gpu, TimingMetric& pair);
// Capture mode only: copies the newest captured pair into the pixel buffers
// that Data publishes, without stopping. Returns 0, or why nothing was copied.
DWORD freeze();
// The game's own presented frame, as its window shows it. Pause menus, hint
// cards, subtitles and world markers are drawn only into this image, never
// into the eye views. While wanted, each Present of a swapchain on the game's
// device first copies its back buffer into `texture`, on the game's queue.
struct Screen {
    Microsoft::WRL::ComPtr<ID3D12Resource> texture; // PIXEL_SHADER_RESOURCE between copies
    DXGI_FORMAT view{};                           // read it as this
    DXGI_FORMAT family{};                         // the copy's own (typeless) format
    bool linear{};                                // light values (float), not display-encoded
    uint32_t width{}, height{};
    uint64_t frame{};
};
void wantScreen(bool wanted);
// Spider-Man 2's HUD (its Coherent HUD target, which the game puts on a visor before its own camera):
// the XR worker names the texture (setHud, nullptr: none), and while wanted each Present of the
// game's swapchain copies it, on the game's queue, from the state the game's executed lists left it
// in, into a texture of Spidy's (PIXEL_SHADER_RESOURCE between copies). No copy while that state is
// not known (its lists ran on another queue, or before setHud).
void setHud(ID3D12Resource* texture);
void wantHud(bool wanted);
// How the named texture is copied: false (the default) POIView's atlas, its marker cells pasted at
// their places (native_hud::poiQuads); true the whole texture as it is (a full-screen UI view).
void setHudWhole(bool whole);
// POIView's cells on a canvas the size of its texture (the game's screen) instead of the visor's frustum.
void setHudScreenCells(bool cells);
bool latestHud(Screen& out, uint64_t maxAgeMs);
// SM2VR 0.0.135: the visor HUD's whole canvas (HUDViewVisor*), copied the same way as setHud's texture
// each Present while wanted, for its own sharp panel in the headset. visorSkips: Presents that made no copy.
void setVisor(ID3D12Resource* texture);
void wantVisor(bool wanted);
bool latestVisor(Screen& out, uint64_t maxAgeMs);
uint64_t visorCopies();
uint64_t visorSkips();
// HUD copies made, and Presents that skipped one (state unknown, busy, wrong shape).
uint64_t hudCopies();
uint64_t hudSkips();
// hudSkips split by reason (native_eye_gpu.cpp skipHud) and the last HUD source's DXGI format and size.
void hudSkipReasons(uint64_t (&out)[8]);
void hudSourceDesc(uint32_t& format, uint32_t& width, uint32_t& height);
// Whether the screen's copies are wanted now (wantScreen).
bool screenRequested();
// Presents of any swapchain in the process since start() (diagnostic).
uint32_t presents();
// While wanted and no screen copy is, each Present of the game's swapchain
// first draws the newest left eye over its back buffer, cut to the window's
// shape: the game's window in immersive VR while the game renders no view of
// its own. mirrored() counts those presents (diagnostic).
void mirror(bool wanted);
// At most this many presents a second reach the window while it mirrors the
// left eye (monitor_rate.hpp), and how many were held back.
void monitorRate(uint32_t rate);
// 0.0.171: the game's own presents held for the monitor rate so far, and why none may be: 0 none
// (holding works), 1 the swapchain has a frame latency waitable object, 2 the game does not ask
// DXGI for the current back buffer each frame, 3 that ask could not be hooked.
uint32_t monitorHold(uint32_t& gameViewPresentsHeld);
uint32_t heldPresents();
uint32_t mirrored();
// The left image the headset is about to show: the one copyLatest filled this
// frame, the overlay's drawings on it, in RENDER_TARGET state. The window's
// mirror shows a copy of it while one is fresh (monitor_rate.hpp), so Spidy's
// own marks are on the monitor too. A copy is made only once the window has
// shown the last one: one eye-sized copy on the game's queue for each picture
// the window gets, none while it mirrors nothing. mirroredShown() counts the
// presents that drew such a copy (diagnostic).
void keepShownEye(ID3D12Resource* left);
uint32_t mirroredShown();
// The newest copied frame, if one was copied within maxAgeMs.
bool latestScreen(Screen& out, uint64_t maxAgeMs);
// How the copy is read: the encoded format of the back buffer's family, or
// UNKNOWN for a format the screen does not show.
DXGI_FORMAT screenView(DXGI_FORMAT backBuffer, bool& linear);
// SpidyScreenData, for probes: status 1 once Present is hooked; the copies
// made, and the rows of the newest one SpidyGpuScreen(2) read back. Also the
// presents seen while wanted, why the last one was not copied (ScreenSkip),
// and the format of the last back buffer seen.
enum ScreenSkip : uint32_t {
    screenCopied = 0,
    screenOtherDevice = 1,
    screenNoBuffer = 2,
    screenFormat = 3,
    screenShape = 4,
    screenStopped = 5,
    screenTexture = 6,
    screenBusy = 7,
};
struct ScreenData {
    uint32_t magic = 0x53475353, version = 2, bytes = sizeof(ScreenData), status{};
    int64_t sequence{};
    uint64_t frames{}, pixels{};
    uint32_t width{}, height{}, format{}, rowBytes{};
    uint64_t presents{};
    uint32_t skip{}, backBufferFormat{};
};
static_assert(sizeof(ScreenData) == 72);
DWORD start(void* input);
DWORD stop();
} // namespace spidy::native_gpu
