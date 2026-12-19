//! Ruling-52 binary identity, pure-Rust FIPS 180-4 SHA-256 verifier, and verified hook-signature
//! table for `AlanWake2.exe` Epic `1.2.11` (`WR`, `#289`; `docs/hooks/epic-alan-wake-2.md`).
//!
//! # Strict Ruling-52 Invariants
//!
//! 1. **Pinned Build Verification**: `docs/hooks/epic-alan-wake-2.md` mandates:
//!    *"A hook must refuse any exe whose SHA-256 differs from the one above."*
//!    [`verify_exe_and_image`] checks `AlanWake2.exe`'s exact byte length (`61,416,960`) and
//!    SHA-256 digest (`09135f128c07cfa4598b22dd4754a98b2c1f4ff816bfcb1e336ecfb4462b4163`) before
//!    checking every hook prologue in the mapped PE image.
//! 2. **Verified Rows Only**: [`VERIFIED_HOOKS`] contains strictly the 12 `verified` hook rows
//!    (plus the `verified` `Present` call-site and active command-list acquire/release helper
//!    signatures) from `docs/hooks/epic-alan-wake-2.md`. Zero rows marked `lead` appear here.

use std::fmt;

/// Expected target executable basename (`docs/hooks/epic-alan-wake-2.md`, Build table).
pub const EXPECTED_EXE_NAME: &str = "AlanWake2.exe";

/// Exact file size in bytes of `AlanWake2.exe` Epic `1.2.11` (`0.564.904.9`).
pub const EXPECTED_EXE_SIZE: u64 = 61_416_960;

/// Exact lowercase hex SHA-256 digest of `AlanWake2.exe` Epic `1.2.11`.
pub const EXPECTED_EXE_SHA256: &str =
    "09135f128c07cfa4598b22dd4754a98b2c1f4ff816bfcb1e336ecfb4462b4163";

/// PE file version string recorded in `AlanWake2.exe` Epic `1.2.11`.
pub const EXPECTED_FILE_VERSION: &str = "0.564.904.9";

/// Epic Games Store manifest build version string.
pub const EXPECTED_EPIC_BUILD: &str = "1.2.11";

/// `.text` section RVA in `AlanWake2.exe` Epic `1.2.11`.
pub const TEXT_SECTION_RVA: usize = 0x1000;

/// `.text` section virtual size in `AlanWake2.exe` Epic `1.2.11`.
pub const TEXT_SECTION_SIZE: usize = 0x261133f;

/// Minimum bytes overwritten by a 64-bit absolute indirect jump (`FF 25 00 00 00 00 <u64 target>`).
pub const X64_ABS_JMP_LEN: usize = 14;

/// Verified `Present` (`IDXGISwapChain::Present`, vtable `+0x40`) call-site pattern start inside
/// `d3d::DeviceUtil::present` (`docs/hooks/epic-alan-wake-2.md` row 7; `FF 50 40` sits at `+3`,
/// i.e. RVA `0x204b707`).
pub const DEVICE_PRESENT_CALLSITE_RVA: usize = 0x204b704;

/// Verified byte signature at [`DEVICE_PRESENT_CALLSITE_RVA`].
pub const DEVICE_PRESENT_CALLSITE_PATTERN: &str =
    "49 8B C9 FF 50 40 44 8B F8 41 80 7C 24 68 00 74 48";

/// Verified RVA of Northlight's active render-thread `ID3D12GraphicsCommandList*` guard acquire
/// helper (`fn(*mut CmdListGuard) -> *mut CmdListGuard`, Ruling 52).
pub const ACQUIRE_ACTIVE_CMD_LIST_RVA: usize = 0x11c3d80;

/// Unique byte signature at [`ACQUIRE_ACTIVE_CMD_LIST_RVA`] (matches once in Epic `1.2.11`).
pub const ACQUIRE_ACTIVE_CMD_LIST_PATTERN: &str =
    "48 89 74 24 18 57 41 56 41 57 48 83 EC 20 65 48 8B 04 25 58 00 00 00 48 8B F9 41 BE 70 00 00 00 48 8B 30 41 80 3C 36 00 75 05 E8 F9 DC 65 00";

/// Verified RVA of Northlight's active render-thread command-list guard release helper
/// (`fn(*mut CmdListGuard)`, Ruling 52).
pub const RELEASE_ACTIVE_CMD_LIST_RVA: usize = 0x11c3e70;

/// Unique byte signature at [`RELEASE_ACTIVE_CMD_LIST_RVA`] (matches once in Epic `1.2.11`).
pub const RELEASE_ACTIVE_CMD_LIST_PATTERN: &str =
    "48 8B 09 48 85 C9 74 15 83 41 0C FF 75 0F B8 FF FF FF FF";

/// Strongly typed identifier for each of the 12 `verified` Northlight hook points in
/// `docs/hooks/epic-alan-wake-2.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HookId {
    /// `rend::RendererInterface::renderWorld` (view setup + `renderWorldInternal` dispatcher)
    RenderWorld,
    /// `rend::RendererInterface::renderHUD` (2D UI / Coherent Gameface / menu pass onto `m_pCreatedColorTarget`)
    RenderHud,
    /// `CoherentSystem::createView` (`W5`, `#301`: clamps 32:9 fullscreen Coherent UI view width to 16:9 per eye)
    CoherentCreateView,
    /// `CoherentSystem::resizeView` non-null body (`+9` past `test rdx, rdx; je`; `W5`, `#301`)
    CoherentResizeView,
    /// `rend::RendererInterface::renderWorldInternal(const View&, const View&, DirectionalLight*, const FrameCapture&)`
    RenderWorldInternal,
    /// `rend::View::setWorldToView`
    RendViewSetWorldToView,
    /// `m::View::setWorldToView`
    MViewSetWorldToView,
    /// `rend::View::setViewToWorld`
    RendViewSetViewToWorld,
    /// `m::View::setViewToWorld`
    MViewSetViewToWorld,
    /// `setViewToClip`
    SetViewToClip,
    /// `d3d::DeviceUtil::present` (engine side; below `sl.interposer.dll`)
    DevicePresentFn,
    /// Swap chain creation (`IDXGIFactory::CreateSwapChain` into `[[this]+8]`)
    SwapchainCreateFn,
}

/// Static specification of a single `verified` hook point from `docs/hooks/epic-alan-wake-2.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookSpec {
    /// Typed hook identifier.
    pub id: HookId,
    /// Human-readable Northlight symbol description for diagnostics.
    pub symbol: &'static str,
    /// Roadmap step(s) consuming this hook (`"W3"`, `"W4"`, `"W3, W4"`).
    pub step: &'static str,
    /// Relative virtual address from `AlanWake2.exe`'s dynamic module base (`GetModuleHandleW(NULL)`).
    pub rva: usize,
    /// Unique hexadecimal byte signature verified across the full `AlanWake2.exe` binary.
    pub pattern: &'static str,
    /// Exact instruction-aligned prologue length (`>= 14` bytes, zero RIP-relative operands) safe
    /// to relocate into an executable trampoline when installing an x64 indirect jump.
    pub prologue_len: usize,
}

/// Row 0 (`verified`): `rend::RendererInterface::renderWorld`.
/// Prologue instructions (`15` bytes, position-independent):
/// `48 8B C4` (`mov rax, rsp`, 3B) + `4C 89 48 20` (`mov [rax+0x20], r9`, 4B) +
/// `4C 89 40 18` (`mov [rax+0x18], r8`, 4B) + `55 53 56 57` (`push rbp/rbx/rsi/rdi`, 4B).
pub const RENDER_WORLD: HookSpec = HookSpec {
    id: HookId::RenderWorld,
    symbol: "rend::RendererInterface::renderWorld",
    step: "W4",
    rva: 0x2267230,
    pattern:
        "48 8B C4 4C 89 48 20 4C 89 40 18 55 53 56 57 41 54 41 55 41 56 41 57 48 8D A8 48 F5 FF FF",
    prologue_len: 15,
};

/// Row 0b (`verified`): `rend::RendererInterface::renderHUD` (`W5`, `#301`).
/// Prologue instructions (`16` bytes, position-independent):
/// `48 8B C4` (`mov rax, rsp`, 3B) + `48 89 58 08` (`mov [rax+0x8], rbx`, 4B) +
/// `55 56 57` (`push rbp/rsi/rdi`, 3B) + `41 54 41 55 41 56` (`push r12/r13/r14`, 6B).
pub const RENDER_HUD: HookSpec = HookSpec {
    id: HookId::RenderHud,
    symbol: "rend::RendererInterface::renderHUD",
    step: "W5",
    rva: 0x223aa00,
    pattern: "48 8B C4 48 89 58 08 55 56 57 41 54 41 55 41 56 41 57 48 8D A8 58 FA FF FF",
    prologue_len: 16,
};

/// Row 0c (`verified`): `CoherentSystem::createView` (`W5`, `#301`).
/// Prologue instructions (`16` bytes, position-independent):
/// `44 89 4C 24 20` (`mov [rsp+0x20], r9d`, 5B) + `44 89 44 24 18` (`mov [rsp+0x18], r8d`, 5B) +
/// `55 53 56 57 41 54` (`push rbp/rbx/rsi/rdi/r12`, 6B).
pub const COHERENT_CREATE_VIEW: HookSpec = HookSpec {
    id: HookId::CoherentCreateView,
    symbol: "CoherentSystem::createView",
    step: "W5",
    rva: 0x24c5170,
    pattern: "44 89 4C 24 20 44 89 44 24 18 55 53 56 57 41 54",
    prologue_len: 16,
};

/// Row 0d (`verified`): `CoherentSystem::resizeView` non-null entry (`0x24c4da0 + 9`, `W5`, `#301`).
/// Prologue instructions (`15` bytes, position-independent):
/// `48 89 6C 24 10` (`mov [rsp+0x10], rbp`, 5B) + `48 89 74 24 18` (`mov [rsp+0x18], rsi`, 5B) +
/// `48 89 7C 24 20` (`mov [rsp+0x20], rdi`, 5B).
pub const COHERENT_RESIZE_VIEW: HookSpec = HookSpec {
    id: HookId::CoherentResizeView,
    symbol: "CoherentSystem::resizeView",
    step: "W5",
    rva: 0x24c4da9,
    pattern: "48 89 6C 24 10 48 89 74 24 18 48 89 7C 24 20 41 56 48 83 EC 60 41 8B F1",
    prologue_len: 15,
};

/// Row 1 (`verified`): `rend::RendererInterface::renderWorldInternal`.
/// Prologue instructions (`15` bytes, position-independent):
/// `4C 89 4C 24 20` (`mov [rsp+0x20], r9`, 5B) +
/// `4C 89 44 24 18` (`mov [rsp+0x18], r8`, 5B) +
/// `48 89 54 24 10` (`mov [rsp+0x10], rdx`, 5B).
pub const RENDER_WORLD_INTERNAL: HookSpec = HookSpec {
    id: HookId::RenderWorldInternal,
    symbol: "rend::RendererInterface::renderWorldInternal",
    step: "W3, W4",
    rva: 0x225ab60,
    pattern: "4C 89 4C 24 20 4C 89 44 24 18 48 89 54 24 10 55 53 56 57 41 54 41 55 41 56 41 57 48 8D AC 24 D8 EE FF FF",
    prologue_len: 15,
};

/// Row 2 (`verified`): `rend::View::setWorldToView`.
/// Prologue instructions (`19` bytes, position-independent):
/// `48 8B C4` (3B) + `48 89 58 08` (4B) + `55` (1B) + `48 8D 68 A1` (4B) +
/// `48 81 EC C0 00 00 00` (7B).
pub const REND_VIEW_SET_WORLD_TO_VIEW: HookSpec = HookSpec {
    id: HookId::RendViewSetWorldToView,
    symbol: "rend::View::setWorldToView",
    step: "W3",
    rva: 0x12bb320,
    pattern: "48 8B C4 48 89 58 08 55 48 8D 68 A1 48 81 EC C0 00 00 00 C5 F8 29 70 E8 48 8B D9 C5 F8 29 78 D8 E8 1B FF FF FF",
    prologue_len: 19,
};

/// Row 3 (`verified`): `m::View::setWorldToView`.
/// Prologue instructions (`18` bytes, position-independent):
/// `48 83 EC 28` (4B) + `C5 F8 10 02` (4B) + `C5 F8 11 41 10` (5B) + `C5 FB 10 4A 10` (5B).
pub const M_VIEW_SET_WORLD_TO_VIEW: HookSpec = HookSpec {
    id: HookId::MViewSetWorldToView,
    symbol: "m::View::setWorldToView",
    step: "W3",
    rva: 0x12bb260,
    pattern: "48 83 EC 28 C5 F8 10 02 C5 F8 11 41 10 C5 FB 10 4A 10",
    prologue_len: 18,
};

/// Row 4 (`verified`): `rend::View::setViewToWorld`.
/// Prologue instructions (`19` bytes, position-independent):
/// `48 8B C4` (3B) + `48 89 58 08` (4B) + `55` (1B) + `48 8D 68 A1` (4B) +
/// `48 81 EC C0 00 00 00` (7B).
pub const REND_VIEW_SET_VIEW_TO_WORLD: HookSpec = HookSpec {
    id: HookId::RendViewSetViewToWorld,
    symbol: "rend::View::setViewToWorld",
    step: "W3",
    rva: 0x12bb580,
    pattern: "48 8B C4 48 89 58 08 55 48 8D 68 A1 48 81 EC C0 00 00 00 C5 F8 29 70 E8 48 8B D9 C5 F8 29 78 D8 E8 6B F3 0E FF",
    prologue_len: 19,
};

/// Row 5 (`verified`): `m::View::setViewToWorld`.
/// Prologue instructions (`18` bytes, position-independent):
/// `48 83 EC 28` (4B) + `C5 F8 10 02` (4B) + `C5 F8 11 41 70` (5B) + `C5 FB 10 4A 10` (5B).
pub const M_VIEW_SET_VIEW_TO_WORLD: HookSpec = HookSpec {
    id: HookId::MViewSetViewToWorld,
    symbol: "m::View::setViewToWorld",
    step: "W3",
    rva: 0x3aa910,
    pattern: "48 83 EC 28 C5 F8 10 02 C5 F8 11 41 70 C5 FB 10 4A 10",
    prologue_len: 18,
};

/// Row 6 (`verified`): `setViewToClip`.
/// Prologue instructions (`18` bytes, position-independent):
/// `40 53` (2B) + `48 83 EC 20` (4B) + `C5 FC 10 02` (4B) + `C5 FC 11 81 D0 00 00 00` (8B).
pub const SET_VIEW_TO_CLIP: HookSpec = HookSpec {
    id: HookId::SetViewToClip,
    symbol: "setViewToClip",
    step: "W3",
    rva: 0x12bb1d0,
    pattern: "40 53 48 83 EC 20 C5 FC 10 02 C5 FC 11 81 D0 00 00 00",
    prologue_len: 18,
};

/// Row 7 (`verified`): `d3d::DeviceUtil::present` (engine side; below Streamline).
/// Prologue instructions (`15` bytes, position-independent):
/// `4C 8B DC` (3B) + `49 89 5B 10` (4B) + `49 89 6B 18` (4B) + `56` (1B) + `57` (1B) +
/// `41 54` (2B).
pub const DEVICE_PRESENT_FN: HookSpec = HookSpec {
    id: HookId::DevicePresentFn,
    symbol: "d3d::DeviceUtil::present",
    step: "W4",
    rva: 0x204b4e0,
    pattern: "4C 8B DC 49 89 5B 10 49 89 6B 18 56 57 41 54 41 56 41 57 48 83 EC 50",
    prologue_len: 15,
};

/// Row 8 (`verified`): Swap chain creation (`CreateSwapChain` into `[[this]+8]`).
/// Prologue instructions (`15` bytes, position-independent):
/// `48 89 5C 24 20` (5B) + `48 89 4C 24 08` (5B) + `55` (1B) + `56` (1B) + `57` (1B) +
/// `41 54` (2B).
pub const SWAPCHAIN_CREATE_FN: HookSpec = HookSpec {
    id: HookId::SwapchainCreateFn,
    symbol: "swapchain_create",
    step: "W4",
    rva: 0x204bd30,
    pattern: "48 89 5C 24 20 48 89 4C 24 08 55 56 57 41 54 41 55 41 56 41 57 48 8D 6C 24 F0",
    prologue_len: 15,
};

/// Complete array of all 12 `verified` hook points in `docs/hooks/epic-alan-wake-2.md`.
pub const VERIFIED_HOOKS: [HookSpec; 12] = [
    RENDER_WORLD,
    RENDER_HUD,
    COHERENT_CREATE_VIEW,
    COHERENT_RESIZE_VIEW,
    RENDER_WORLD_INTERNAL,
    REND_VIEW_SET_WORLD_TO_VIEW,
    M_VIEW_SET_WORLD_TO_VIEW,
    REND_VIEW_SET_VIEW_TO_WORLD,
    M_VIEW_SET_VIEW_TO_WORLD,
    SET_VIEW_TO_CLIP,
    DEVICE_PRESENT_FN,
    SWAPCHAIN_CREATE_FN,
];

/// Looks up a [`HookSpec`] in [`VERIFIED_HOOKS`] by [`HookId`].
#[must_use]
pub fn hook_spec(id: HookId) -> &'static HookSpec {
    VERIFIED_HOOKS
        .iter()
        .find(|spec| spec.id == id)
        .expect("every HookId has an entry in VERIFIED_HOOKS")
}

/// Pure-Rust FIPS 180-4 SHA-256 streaming hasher (zero external crate dependencies so
/// `Cargo.lock` remains untouched).
#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buffer_len: usize,
    total_bytes: u64,
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    /// Creates a new SHA-256 context initialized with the FIPS 180-4 IV words.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: [0u8; 64],
            buffer_len: 0,
            total_bytes: 0,
        }
    }

    /// Feeds `data` into the SHA-256 compression state.
    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.buffer_len > 0 {
            let take = (64 - self.buffer_len).min(data.len());
            self.buffer[self.buffer_len..self.buffer_len + take].copy_from_slice(&data[..take]);
            self.buffer_len += take;
            data = &data[take..];
            if self.buffer_len == 64 {
                let block = self.buffer;
                Self::compress(&mut self.state, &block);
                self.buffer_len = 0;
            }
        }
        let (blocks, rem) = data.as_chunks::<64>();
        for block in blocks {
            Self::compress(&mut self.state, block);
        }
        if !rem.is_empty() {
            self.buffer[..rem.len()].copy_from_slice(rem);
            self.buffer_len = rem.len();
        }
    }

    /// Completes FIPS 180-4 bit-length padding and returns the 32-byte digest.
    #[must_use]
    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_bytes.wrapping_mul(8);
        self.buffer[self.buffer_len] = 0x80;
        self.buffer_len += 1;
        if self.buffer_len > 56 {
            self.buffer[self.buffer_len..64].fill(0);
            let block = self.buffer;
            Self::compress(&mut self.state, &block);
            self.buffer_len = 0;
        }
        self.buffer[self.buffer_len..56].fill(0);
        self.buffer[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buffer;
        Self::compress(&mut self.state, &block);

        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    /// Computes the lowercase 64-character hex SHA-256 digest of `data` in one call.
    #[must_use]
    pub fn digest_hex(data: &[u8]) -> String {
        let mut hasher = Self::new();
        hasher.update(data);
        encode_hex(&hasher.finalize())
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, slot) in w.iter_mut().take(16).enumerate() {
            *slot = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }
}

/// Formats raw bytes as lowercase hexadecimal text.
#[must_use]
pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Parsed byte pattern supporting literal hex tokens (`"4C"`) and single-byte wildcards (`"?"` or
/// `"??"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedPattern {
    bytes: Vec<Option<u8>>,
}

/// Outcome of scanning a byte buffer for a [`MaskedPattern`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanOutcome {
    /// Pattern matched at exactly one byte offset in the buffer.
    Unique(usize),
    /// Pattern did not match anywhere in the buffer.
    NotFound,
    /// Pattern matched at `count >= 2` offsets (`first` is the lowest offset).
    Ambiguous { first: usize, count: usize },
}

impl MaskedPattern {
    /// Parses a whitespace-delimited hex byte signature (`"48 8B C4 ??"`).
    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut bytes = Vec::new();
        for tok in spec.split_whitespace() {
            if tok == "?" || tok == "??" {
                bytes.push(None);
            } else if tok.len() == 2 {
                let b = u8::from_str_radix(tok, 16)
                    .map_err(|_| format!("invalid hex byte token `{tok}` in pattern `{spec}`"))?;
                bytes.push(Some(b));
            } else {
                return Err(format!(
                    "expected 2-digit hex byte or `??`, got `{tok}` in `{spec}`"
                ));
            }
        }
        if bytes.is_empty() {
            return Err("empty byte pattern".into());
        }
        Ok(Self { bytes })
    }

    /// Number of bytes spanned by this pattern.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Returns `true` when the pattern has zero bytes (never returned by [`Self::parse`]).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Checks whether `buf[offset..offset + self.len()]` matches every non-wildcard byte.
    #[must_use]
    pub fn matches_at(&self, buf: &[u8], offset: usize) -> bool {
        let Some(end) = offset.checked_add(self.bytes.len()) else {
            return false;
        };
        let Some(window) = buf.get(offset..end) else {
            return false;
        };
        window
            .iter()
            .zip(&self.bytes)
            .all(|(&actual, expected)| expected.is_none_or(|want| actual == want))
    }

    /// Scans `buf` from start to end and enforces Ruling-52 uniqueness (`count == 1`).
    #[must_use]
    pub fn scan_unique(&self, buf: &[u8]) -> ScanOutcome {
        if buf.len() < self.bytes.len() {
            return ScanOutcome::NotFound;
        }
        let last = buf.len() - self.bytes.len();
        let mut first = None;
        let mut count = 0usize;
        for offset in 0..=last {
            if self.matches_at(buf, offset) {
                if first.is_none() {
                    first = Some(offset);
                }
                count += 1;
            }
        }
        match (first, count) {
            (Some(pos), 1) => ScanOutcome::Unique(pos),
            (Some(pos), n) => ScanOutcome::Ambiguous {
                first: pos,
                count: n,
            },
            _ => ScanOutcome::NotFound,
        }
    }
}

/// Verified runtime RVA table returned only after `AlanWake2.exe` passes size, SHA-256, and all
/// 12 prologue plus helper signature checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifiedHooks {
    pub render_world: usize,
    pub render_hud: usize,
    pub coherent_create_view: usize,
    pub coherent_resize_view: usize,
    pub render_world_internal: usize,
    pub rend_view_set_world_to_view: usize,
    pub m_view_set_world_to_view: usize,
    pub rend_view_set_view_to_world: usize,
    pub m_view_set_view_to_world: usize,
    pub set_view_to_clip: usize,
    pub device_present_fn: usize,
    pub device_present_callsite: usize,
    pub swapchain_create_fn: usize,
    pub acquire_active_cmd_list: usize,
    pub release_active_cmd_list: usize,
}

/// Reason why Ruling-52 build or signature verification refused to install detours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// On-disk `AlanWake2.exe` byte size differs from [`EXPECTED_EXE_SIZE`].
    SizeMismatch { expected: u64, actual: u64 },
    /// On-disk `AlanWake2.exe` SHA-256 digest differs from [`EXPECTED_EXE_SHA256`].
    Sha256Mismatch {
        expected: &'static str,
        actual: String,
    },
    /// Invalid pattern literal (guarded by unit tests).
    InvalidPattern(String),
    /// Mapped PE image is smaller than a verified RVA + pattern span, or prologue bytes do not
    /// match (e.g. third-party overlay already modified `.text` or unexpected build).
    SignatureMismatch {
        symbol: &'static str,
        rva: usize,
        image_len: usize,
    },
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SizeMismatch { expected, actual } => write!(
                f,
                "AlanWake2.exe size mismatch: expected {expected} bytes (Epic {EXPECTED_EPIC_BUILD}), got {actual}"
            ),
            Self::Sha256Mismatch { expected, actual } => write!(
                f,
                "AlanWake2.exe SHA-256 mismatch: expected {expected} (Epic {EXPECTED_EPIC_BUILD}), got {actual}"
            ),
            Self::InvalidPattern(msg) => write!(f, "invalid hook pattern: {msg}"),
            Self::SignatureMismatch {
                symbol,
                rva,
                image_len,
            } => write!(
                f,
                "prologue signature mismatch for {symbol} at RVA 0x{rva:x} (mapped image len 0x{image_len:x})"
            ),
        }
    }
}

/// Verifies `AlanWake2.exe`'s on-disk byte length + SHA-256 digest against Epic `1.2.11` AND
/// confirms every one of the 12 `verified` hook RVAs plus [`DEVICE_PRESENT_CALLSITE_RVA`] and
/// active command-list helpers matches its exact byte pattern inside `mapped_image`.
pub fn verify_exe_and_image(
    exe_disk_bytes: &[u8],
    mapped_image: &[u8],
) -> Result<VerifiedHooks, VerifyError> {
    let actual_size = exe_disk_bytes.len() as u64;
    if actual_size != EXPECTED_EXE_SIZE {
        return Err(VerifyError::SizeMismatch {
            expected: EXPECTED_EXE_SIZE,
            actual: actual_size,
        });
    }
    let actual_sha = Sha256::digest_hex(exe_disk_bytes);
    if actual_sha != EXPECTED_EXE_SHA256 {
        return Err(VerifyError::Sha256Mismatch {
            expected: EXPECTED_EXE_SHA256,
            actual: actual_sha,
        });
    }
    verify_mapped_signatures(mapped_image)
}

/// Verifies all 12 [`VERIFIED_HOOKS`] prologues, [`DEVICE_PRESENT_CALLSITE_PATTERN`], and active
/// command-list helper signatures at their verified RVAs inside `mapped_image`.
pub fn verify_mapped_signatures(mapped_image: &[u8]) -> Result<VerifiedHooks, VerifyError> {
    for spec in &VERIFIED_HOOKS {
        let pat = MaskedPattern::parse(spec.pattern).map_err(VerifyError::InvalidPattern)?;
        if !pat.matches_at(mapped_image, spec.rva) {
            return Err(VerifyError::SignatureMismatch {
                symbol: spec.symbol,
                rva: spec.rva,
                image_len: mapped_image.len(),
            });
        }
    }
    for (symbol, rva, pattern_str) in [
        (
            "d3d::DeviceUtil::present callsite",
            DEVICE_PRESENT_CALLSITE_RVA,
            DEVICE_PRESENT_CALLSITE_PATTERN,
        ),
        (
            "acquire_active_cmd_list",
            ACQUIRE_ACTIVE_CMD_LIST_RVA,
            ACQUIRE_ACTIVE_CMD_LIST_PATTERN,
        ),
        (
            "release_active_cmd_list",
            RELEASE_ACTIVE_CMD_LIST_RVA,
            RELEASE_ACTIVE_CMD_LIST_PATTERN,
        ),
    ] {
        let pat = MaskedPattern::parse(pattern_str).map_err(VerifyError::InvalidPattern)?;
        if !pat.matches_at(mapped_image, rva) {
            return Err(VerifyError::SignatureMismatch {
                symbol,
                rva,
                image_len: mapped_image.len(),
            });
        }
    }
    Ok(VerifiedHooks {
        render_world: RENDER_WORLD.rva,
        render_hud: RENDER_HUD.rva,
        coherent_create_view: COHERENT_CREATE_VIEW.rva,
        coherent_resize_view: COHERENT_RESIZE_VIEW.rva,
        render_world_internal: RENDER_WORLD_INTERNAL.rva,
        rend_view_set_world_to_view: REND_VIEW_SET_WORLD_TO_VIEW.rva,
        m_view_set_world_to_view: M_VIEW_SET_WORLD_TO_VIEW.rva,
        rend_view_set_view_to_world: REND_VIEW_SET_VIEW_TO_WORLD.rva,
        m_view_set_view_to_world: M_VIEW_SET_VIEW_TO_WORLD.rva,
        set_view_to_clip: SET_VIEW_TO_CLIP.rva,
        device_present_fn: DEVICE_PRESENT_FN.rva,
        device_present_callsite: DEVICE_PRESENT_CALLSITE_RVA,
        swapchain_create_fn: SWAPCHAIN_CREATE_FN.rva,
        acquire_active_cmd_list: ACQUIRE_ACTIVE_CMD_LIST_RVA,
        release_active_cmd_list: RELEASE_ACTIVE_CMD_LIST_RVA,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assemble_literal(spec: &str) -> Vec<u8> {
        spec.split_whitespace()
            .map(|t| {
                if t == "?" || t == "??" {
                    0xAB
                } else {
                    u8::from_str_radix(t, 16).unwrap()
                }
            })
            .collect()
    }

    #[test]
    fn sha256_matches_nist_fips_180_4_test_vectors() {
        assert_eq!(
            Sha256::digest_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            Sha256::digest_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            Sha256::digest_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );

        // Streaming multi-chunk equivalence across 64-byte block boundaries.
        let payload: Vec<u8> = (0..1027).map(|i| (i * 31 % 251) as u8).collect();
        let one_shot = Sha256::digest_hex(&payload);
        let mut chunked = Sha256::new();
        for piece in payload.chunks(13) {
            chunked.update(piece);
        }
        assert_eq!(encode_hex(&chunked.finalize()), one_shot);
    }

    #[test]
    fn all_verified_hooks_parse_and_have_safe_x64_trampoline_prologues() {
        assert_eq!(VERIFIED_HOOKS.len(), 12);
        for spec in &VERIFIED_HOOKS {
            let pat = MaskedPattern::parse(spec.pattern).expect(spec.symbol);
            assert!(
                spec.prologue_len >= X64_ABS_JMP_LEN,
                "{}: prologue_len {} < 14",
                spec.symbol,
                spec.prologue_len
            );
            assert!(
                pat.len() >= spec.prologue_len,
                "{}: pattern len {} < prologue_len {}",
                spec.symbol,
                pat.len(),
                spec.prologue_len
            );
            assert!(
                spec.rva >= TEXT_SECTION_RVA && spec.rva < TEXT_SECTION_RVA + TEXT_SECTION_SIZE,
                "{}: RVA 0x{:x} outside .text",
                spec.symbol,
                spec.rva
            );
        }
        // Verify `rend::View::setWorldToView` and `rend::View::setViewToWorld` patterns distinguish
        // each other via their trailing `E8 rel32` call bytes.
        let w2v_bytes = assemble_literal(REND_VIEW_SET_WORLD_TO_VIEW.pattern);
        let v2w_bytes = assemble_literal(REND_VIEW_SET_VIEW_TO_WORLD.pattern);
        let pat_w2v = MaskedPattern::parse(REND_VIEW_SET_WORLD_TO_VIEW.pattern).unwrap();
        let pat_v2w = MaskedPattern::parse(REND_VIEW_SET_VIEW_TO_WORLD.pattern).unwrap();
        assert!(pat_w2v.matches_at(&w2v_bytes, 0));
        assert!(!pat_w2v.matches_at(&v2w_bytes, 0));
        assert!(pat_v2w.matches_at(&v2w_bytes, 0));
        assert!(!pat_v2w.matches_at(&w2v_bytes, 0));
    }

    #[test]
    fn scanner_detects_unique_missing_and_ambiguous_matches_and_verifier_gates_image() {
        let pat = MaskedPattern::parse("48 83 EC ?? C5 F8 10 02").unwrap();
        let mut buf = vec![0x90u8; 128];
        assert_eq!(pat.scan_unique(&buf), ScanOutcome::NotFound);

        let sample = [0x48, 0x83, 0xEC, 0x28, 0xC5, 0xF8, 0x10, 0x02];
        buf[24..32].copy_from_slice(&sample);
        assert_eq!(pat.scan_unique(&buf), ScanOutcome::Unique(24));

        buf[80..88].copy_from_slice(&sample);
        assert_eq!(
            pat.scan_unique(&buf),
            ScanOutcome::Ambiguous {
                first: 24,
                count: 2
            }
        );

        // Synthetic mapped image seeded with all 12 verified prologues + helper signatures.
        let image_len = COHERENT_CREATE_VIEW.rva + 256;
        let mut image = vec![0xCCu8; image_len];
        for spec in &VERIFIED_HOOKS {
            let bytes = assemble_literal(spec.pattern);
            image[spec.rva..spec.rva + bytes.len()].copy_from_slice(&bytes);
        }
        for (rva, pat) in [
            (DEVICE_PRESENT_CALLSITE_RVA, DEVICE_PRESENT_CALLSITE_PATTERN),
            (ACQUIRE_ACTIVE_CMD_LIST_RVA, ACQUIRE_ACTIVE_CMD_LIST_PATTERN),
            (RELEASE_ACTIVE_CMD_LIST_RVA, RELEASE_ACTIVE_CMD_LIST_PATTERN),
        ] {
            let bytes = assemble_literal(pat);
            image[rva..rva + bytes.len()].copy_from_slice(&bytes);
        }

        let verified = verify_mapped_signatures(&image).expect("all signatures match");
        assert_eq!(verified.render_hud, 0x223aa00);
        assert_eq!(verified.acquire_active_cmd_list, 0x11c3d80);
        assert_eq!(verified.release_active_cmd_list, 0x11c3e70);
        assert_eq!(verified.render_world_internal, 0x225ab60);
        assert_eq!(verified.device_present_fn, 0x204b4e0);

        // Perturbing a single prologue byte causes clean refusal.
        image[SET_VIEW_TO_CLIP.rva + 2] ^= 0xFF;
        assert_eq!(
            verify_mapped_signatures(&image),
            Err(VerifyError::SignatureMismatch {
                symbol: "setViewToClip",
                rva: SET_VIEW_TO_CLIP.rva,
                image_len,
            })
        );

        // Wrong exe size or wrong SHA-256 refuses before touching memory.
        assert!(matches!(
            verify_exe_and_image(b"short exe", &image),
            Err(VerifyError::SizeMismatch { .. })
        ));
    }
}
