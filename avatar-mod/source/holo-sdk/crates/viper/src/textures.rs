//! Textures: the game's texture dictionaries, textures a mod makes from its own pixels, and
//! swapping one texture for another.
//!
//! The game keeps textures in **texture dictionaries** (TXDs), each filed under a name; a texture
//! in one is found by the hash of its name ([`hash`]).
//!
//! * [`Game::texture_dict`] finds a dictionary by name and lists its textures (when loaded).
//! * [`Game::create_texture`] makes a new dictionary from a mod's pixels (RGBA, 8 bits each): the
//!   game decodes and uploads them in the background; [`RuntimeTexture::is_ready`] tells when
//!   it is there. Anything that takes a dictionary and texture name can then use it.
//! * [`Game::replace_texture`] makes a dictionary's texture point at another dictionary's texture,
//!   until [`Replacement::restore`]. It affects what looks the texture up by name after the swap
//!   (interface images, sprites); models loaded earlier keep the texture they bound.
//!
//! * [`Game::show_image`] puts a texture on screen through the game's own UI (VIper's Scaleform movie
//!   loads it as `img://<dictionary key>/<texture hash>`), until [`Game::hide_image`].
//!
//! ```ignore
//! let pixels = vec![255u8; 64 * 64 * 4]; // white, opaque
//! let tex = g.create_texture("my_mod_txd", 64, 64, &pixels)?;
//! g.when(move |g| tex.is_ready(g), move |g| { viper::log!("ready: {:?}", tex.dict(g)); Ok(()) });
//! ```

use alloc::vec::Vec;

use viper_rt::engine;
use viper_rt::layout::game::{tex_request as tr, texture as tx};

use crate::{Error, Game, Result};

/// The hash a dictionary files a texture under, from the texture's name.
pub const fn hash(name: &str) -> u32 {
    viper_rt::hash::joaat(name)
}

/// The largest side a runtime texture may have.
pub const MAX_SIZE: u32 = 4096;

/// Whether [`dds_rgba`] adds a full mip chain (box-filtered halves down to 1x1), so thin lines
/// don't break up at a distance.
pub static DDS_MIPS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The next smaller picture of one with even sides: each pixel is the rounded mean of four, all four channels at once.
fn halve_even(from: &[u8], w: usize, nw: usize, nh: usize) -> Vec<u8> {
    let mut next = alloc::vec![0u8; nw * nh * 4];
    for (y, row) in next.chunks_exact_mut(nw * 4).enumerate() {
        let (a, b) = from[y * 2 * w * 4..(y * 2 + 2) * w * 4].split_at(w * 4);
        for ((o, a), b) in row.chunks_exact_mut(4).zip(a.chunks_exact(8)).zip(b.chunks_exact(8)) {
            let px = |s: &[u8], i: usize| u32::from_le_bytes([s[i], s[i + 1], s[i + 2], s[i + 3]]);
            let p = [px(a, 0), px(a, 4), px(b, 0), px(b, 4)];
            const M: u32 = 0x00FF_00FF;
            let lo = p.iter().fold(0x0002_0002u32, |s, v| s + (v & M));
            let hi = p.iter().fold(0x0002_0002u32, |s, v| s + ((v >> 8) & M));
            o.copy_from_slice(&(((lo >> 2) & M) | (((hi >> 2) & M) << 8)).to_le_bytes());
        }
    }
    next
}

/// An uncompressed 32-bit DDS file of `rgba` (`width * height * 4` bytes, rows top to bottom).
pub fn dds_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    if width == 0 || height == 0 || width > MAX_SIZE || height > MAX_SIZE {
        return Err(Error::InvalidArgument("width and height are 1 to 4096"));
    }
    let size = width as usize * height as usize * 4;
    if rgba.len() != size {
        return Err(Error::InvalidArgument("pixels must be width * height * 4 bytes (RGBA)"));
    }
    let mips = DDS_MIPS.load(core::sync::atomic::Ordering::Relaxed);
    let levels = if mips { 32 - width.max(height).leading_zeros() } else { 1 };
    let mut out = Vec::with_capacity(128 + size * 4 / 3 + 64 + DDS_SPARE);
    let put = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
    out.extend_from_slice(b"DDS ");
    put(&mut out, 124); // header size
    put(&mut out, if mips { 0x0002_100F } else { 0x0000_100F }); // caps | height | width | pitch | pixel format (| mip count)
    put(&mut out, height);
    put(&mut out, width);
    put(&mut out, width * 4); // pitch
    put(&mut out, 0); // depth
    put(&mut out, levels); // mip count
    for _ in 0..11 {
        put(&mut out, 0);
    }
    // Pixel format: RGB + alpha, 32 bits, R G B A masks (the game's R8G8B8A8).
    put(&mut out, 32);
    put(&mut out, 0x41);
    put(&mut out, 0);
    put(&mut out, 32);
    put(&mut out, 0x0000_00FF);
    put(&mut out, 0x0000_FF00);
    put(&mut out, 0x00FF_0000);
    put(&mut out, 0xFF00_0000);
    put(&mut out, if mips { 0x0040_1008 } else { 0x1000 }); // caps: texture (| complex | mipmap)
    for _ in 0..4 {
        put(&mut out, 0);
    }
    debug_assert_eq!(out.len(), 128);
    out.extend_from_slice(rgba);
    if mips {
        let (mut w, mut h) = (width as usize, height as usize);
        let mut prev: Vec<u8> = Vec::new();
        for _ in 1..levels {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let from: &[u8] = if prev.is_empty() { rgba } else { &prev };
            if w % 2 == 0 && h % 2 == 0 {
                let next = halve_even(from, w, nw, nh);
                out.extend_from_slice(&next);
                (prev, w, h) = (next, nw, nh);
                continue;
            }
            let mut next = alloc::vec![0u8; nw * nh * 4];
            for y in 0..nh {
                for x in 0..nw {
                    for c in 0..4 {
                        let mut sum = 0u32;
                        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            let sx = (x * 2 + dx).min(w - 1);
                            let sy = (y * 2 + dy).min(h - 1);
                            sum += from[(sy * w + sx) * 4 + c] as u32;
                        }
                        next[(y * nw + x) * 4 + c] = ((sum + 2) / 4) as u8;
                    }
                }
            }
            out.extend_from_slice(&next);
            prev = next;
            w = nw;
            h = nh;
        }
    }
    Ok(out)
}

/// A finished DDS file, mapped into memory for the rest of the session (12-24).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DdsFile {
    pub ptr: usize,
    /// Header and all copies; at least [`DDS_SPARE`] more bytes are readable behind it.
    pub len: u32,
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    pub bc5: bool,
}

/// Extra bytes a finished DDS file must have behind its last copy.
pub const DDS_SPARE: usize = 64 * 1024;

/// [`DDS_SPARE`] more bytes behind an uncompressed file, its last pixel over and over: the game reads the smaller copies further apart
/// than they are (12-25).
fn add_spare(file: &mut Vec<u8>) {
    let n = file.len();
    let last = [file[n - 4], file[n - 3], file[n - 2], file[n - 1]];
    file.extend_from_slice(&last.repeat(DDS_SPARE / 4));
}

/// Size of a finished DDS file (BC7 or BC5, sides a power of two up to 8192, all copies down to 1 x 1), `None` if it is anything else.
pub fn dds_check(b: &[u8]) -> Option<(u32, u32, u32, bool, u32)> {
    let u = |o: usize| b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    if b.get(..4)? != b"DDS " || u(4)? != 124 || u(76)? != 32 || u(80)? != 4 || u(8)? & 0x2_0000 == 0 {
        return None;
    }
    let bc5 = match b.get(84..88)? {
        b"BC7 " => false,
        b"BC5U" => true,
        _ => return None,
    };
    let (h, w, levels) = (u(12)?, u(16)?, u(28)?);
    if ![w, h].iter().all(|s| s.is_power_of_two() && (4..=8192).contains(s)) || levels != 32 - w.max(h).leading_zeros() {
        return None;
    }
    let len = 128 + (0..levels).map(|k| ((w >> k).max(1).div_ceil(4) * (h >> k).max(1).div_ceil(4) * 16) as usize).sum::<usize>();
    (b.len() >= len + DDS_SPARE).then_some((w, h, levels, bc5, len as u32))
}

static DDS_FILES: viper_rt::sys::Mutex<Vec<(alloc::string::String, DdsFile)>> = viper_rt::sys::Mutex::new(Vec::new());

/// The file mapped read-only (never unmapped), or `None`.
fn map_file(path: &str) -> Option<(usize, usize)> {
    use core::ffi::c_void;
    // SAFETY: documented Windows functions with their documented signatures; every handle is checked and closed.
    unsafe {
        let k = |n: &str| viper_rt::win32::resolve_proc("kernelbase.dll", n).or_else(|| viper_rt::win32::resolve_proc("kernel32.dll", n));
        let open: unsafe extern "system" fn(*const u16, u32, u32, *mut c_void, u32, u32, isize) -> isize = core::mem::transmute(k("CreateFileW")?);
        let size: unsafe extern "system" fn(isize, *mut i64) -> i32 = core::mem::transmute(k("GetFileSizeEx")?);
        let make: unsafe extern "system" fn(isize, *mut c_void, u32, u32, u32, *const u16) -> isize = core::mem::transmute(k("CreateFileMappingW")?);
        let view: unsafe extern "system" fn(isize, u32, u32, u32, usize) -> usize = core::mem::transmute(k("MapViewOfFile")?);
        let close: unsafe extern "system" fn(isize) -> i32 = core::mem::transmute(k("CloseHandle")?);
        let wide: Vec<u16> = path.encode_utf16().chain(core::iter::once(0)).collect();
        let f = open(wide.as_ptr(), 0x8000_0000, 1, core::ptr::null_mut(), 3, 0x0800_0080, 0);
        if f == -1 || f == 0 {
            return None;
        }
        let mut n = 0i64;
        let mut p = 0usize;
        if size(f, &mut n) != 0 && n > 0 && n < 0x4000_0000 {
            let m = make(f, core::ptr::null_mut(), 2, 0, 0, core::ptr::null());
            if m != 0 {
                p = view(m, 4, 0, 0, 0);
                close(m);
            }
        }
        close(f);
        (p != 0).then_some((p, n as usize))
    }
}

/// The finished DDS file at `path`: mapped the first time, remembered after that.
pub fn dds_file(path: &str) -> Option<DdsFile> {
    let mut all = DDS_FILES.lock();
    if let Some(f) = all.iter().find(|f| f.0 == path) {
        return Some(f.1);
    }
    let f = dds_open(path)?;
    all.push((path.into(), f));
    Some(f)
}

fn dds_open(path: &str) -> Option<DdsFile> {
    let (ptr, size) = map_file(path)?;
    // SAFETY: a read-only view of `size` bytes that is never unmapped; the file can't be written meanwhile (shared for reading only).
    let (width, height, levels, bc5, len) = dds_check(unsafe { core::slice::from_raw_parts(ptr as *const u8, size) })?;
    Some(DdsFile { ptr, len, width, height, levels, bc5 })
}

/// A texture in a dictionary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureInfo {
    /// The hash of its name ([`hash`]).
    pub hash: u32,
    pub width: u16,
    pub height: u16,
}

/// A texture dictionary the game knows, by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDict {
    key: u64,
    slot: u32,
}

impl TextureDict {
    /// Its slot in the game's texture dictionary store.
    pub fn slot(self) -> u32 {
        self.slot
    }

    /// The 64-bit key it is filed under (what `img://` image paths in the game's UI start with).
    pub fn key(self) -> u64 {
        self.key
    }

    /// Whether its textures are loaded now.
    pub fn is_loaded(self, _: &Game<'_>) -> bool {
        engine::txd_dict(self.slot) != 0
    }

    /// Its textures (empty while not loaded).
    pub fn textures(self, _: &Game<'_>) -> Vec<TextureInfo> {
        let d = engine::txd_dict(self.slot);
        if d == 0 {
            return Vec::new();
        }
        // SAFETY: a loaded dictionary; each texture pointer is checked before its size is read.
        unsafe {
            engine::txd_entries(d)
                .into_iter()
                .map(|(h, t)| {
                    let (w, ht) = if engine::plausible(t) {
                        (engine::rd::<u16>(t + tx::WIDTH), engine::rd::<u16>(t + tx::HEIGHT))
                    } else {
                        (0, 0)
                    };
                    TextureInfo { hash: h, width: w, height: ht }
                })
                .collect()
        }
    }

    /// Keeps it loaded (`true`) or lets the game unload it again.
    pub fn hold(self, _: &Game<'_>, hold: bool) {
        engine::txd_hold(self.slot, hold);
    }
}

/// A texture dictionary made from a mod's pixels ([`Game::create_texture`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeTexture {
    id: i32,
    key: u64,
}

impl RuntimeTexture {
    /// Whether the game has made the dictionary (usually within a few frames).
    pub fn is_ready(self, _: &Game<'_>) -> bool {
        matches!(engine::texture_request_state(self.id), Some((tr::STATE_READY, _)))
    }

    /// Whether the game gave up on it (the pixels could not be made into a texture).
    pub fn failed(self, _: &Game<'_>) -> bool {
        matches!(engine::texture_request_state(self.id), Some((s, _)) if s == 6 || s == 7 || s == tr::STATE_FREE)
    }

    /// The dictionary, once ready.
    pub fn dict(self, _: &Game<'_>) -> Option<TextureDict> {
        match engine::texture_request_state(self.id) {
            Some((tr::STATE_READY, slot)) => Some(TextureDict { key: self.key, slot: slot & viper_rt::layout::game::txd_store::SLOT_MASK }),
            _ => None,
        }
    }

    /// Frees the texture and its dictionary.
    pub fn release(self, g: &Game<'_>) {
        engine::texture_request_release(self.id);
        g.state().borrow_mut().textures.retain(|(id, _)| *id != self.id);
    }
}

/// Where an image goes on screen, in the UI's 1920 x 1080 pixels (top left 0, 0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The `img://` path the game's UI loads a dictionary's texture by.
pub fn image_path(dict: TextureDict, texture: u32) -> alloc::string::String {
    alloc::format!("img://{}/{}", dict.key as i64, texture as i32)
}

/// The image set for the movie: one per line, `path \t x \t y \t w \t h`.
pub(crate) fn image_spec(state: &crate::game::State) -> alloc::string::String {
    let mut s = alloc::string::String::new();
    for (_, path, r) in &state.images {
        if !s.is_empty() {
            s.push('\n');
        }
        s += &alloc::format!("{path}\t{}\t{}\t{}\t{}", r.x, r.y, r.width, r.height);
    }
    s
}

/// A texture swapped by [`Game::replace_texture`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Replacement {
    dict: TextureDict,
    index: usize,
    original: usize,
    with: TextureDict,
}

impl Replacement {
    /// Puts the original texture back and lets both dictionaries unload again.
    pub fn restore(self, _: &Game<'_>) -> Result<()> {
        let d = engine::txd_dict(self.dict.slot);
        if d != 0 {
            // SAFETY: the dictionary is the one swapped (held loaded meanwhile); `original` is the
            // texture it had there.
            unsafe { engine::txd_set(d, self.index, self.original) };
        }
        engine::txd_hold(self.dict.slot, false);
        engine::txd_hold(self.with.slot, false);
        Ok(())
    }
}

impl Game<'_> {
    /// Shows texture `texture` (name hash) of dictionary `dict` on screen at `at` under id `id`
    /// (showing another image with the same id replaces it), through the game's UI. It stays until
    /// [`Game::hide_image`]; the dictionary must stay loaded meanwhile (hold it, or keep the
    /// [`RuntimeTexture`]).
    pub fn show_image(&self, id: u32, dict: TextureDict, texture: u32, at: ImageRect) -> Result<()> {
        if ![at.x, at.y, at.width, at.height].iter().all(|v| v.is_finite()) || at.width <= 0.0 || at.height <= 0.0 {
            return Err(Error::InvalidArgument("the image needs a finite position and a positive size"));
        }
        let path = image_path(dict, texture);
        let mut st = self.state().borrow_mut();
        st.images.retain(|(i, _, _)| *i != id);
        st.images.push((id, path, at));
        Ok(())
    }

    /// Takes image `id` off the screen.
    pub fn hide_image(&self, id: u32) {
        self.state().borrow_mut().images.retain(|(i, _, _)| *i != id);
    }

    /// A texture dictionary by name (`None` if the game has none by that name).
    pub fn texture_dict(&self, name: &str) -> Option<TextureDict> {
        let key = engine::txd_key(name);
        engine::txd_slot(key).map(|slot| TextureDict { key, slot })
    }

    /// Makes a texture dictionary `name` holding one texture, also called `name`, from `rgba`
    /// (`width * height * 4` bytes, rows top to bottom). The game builds it in the background:
    /// poll [`RuntimeTexture::is_ready`]. [`RuntimeTexture::release`] frees it.
    pub fn create_texture(&self, name: &str, width: u32, height: u32, rgba: &[u8]) -> Result<RuntimeTexture> {
        if name.is_empty() || name.len() > 63 || !name.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::InvalidArgument("the name is 1 to 63 printable characters"));
        }
        if self.texture_dict(name).is_some_and(|d| d.is_loaded(self)) {
            return Err(Error::Refused("a texture dictionary by that name is loaded"));
        }
        let mut file = dds_rgba(width, height, rgba)?;
        let len = file.len() as u32;
        add_spare(&mut file); // 12-25: room behind it
        // SAFETY: the file is kept in this mod's state (its heap buffer doesn't move) until released.
        let id = unsafe { engine::texture_request(name, file.as_ptr(), len) }
            .ok_or(Error::Refused("the game did not take the texture"))?;
        self.state().borrow_mut().textures.push((id, file));
        Ok(RuntimeTexture { id, key: engine::txd_key(name) })
    }

    /// Like [`Game::create_texture`], from a finished DDS file on disk ([`dds_file`]).
    pub fn create_dds(&self, name: &str, path: &str) -> Result<RuntimeTexture> {
        if name.is_empty() || name.len() > 63 || !name.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::InvalidArgument("the name is 1 to 63 printable characters"));
        }
        if self.texture_dict(name).is_some_and(|d| d.is_loaded(self)) {
            return Err(Error::Refused("a texture dictionary by that name is loaded"));
        }
        let f = dds_file(path).ok_or(Error::NotFound)?;
        // SAFETY: the view stays mapped for the rest of the session.
        let id = unsafe { engine::texture_request(name, f.ptr as *const u8, f.len) }.ok_or(Error::Refused("the game did not take the texture"))?;
        Ok(RuntimeTexture { id, key: engine::txd_key(name) })
    }

    /// Makes texture `name` of dictionary `dict` show texture `with_name` of dictionary `with`
    /// instead, until [`Replacement::restore`]. Both dictionaries must be loaded; both are kept
    /// loaded meanwhile.
    pub fn replace_texture(&self, dict: &str, name: &str, with: &str, with_name: &str) -> Result<Replacement> {
        self.replace_texture_hash(dict, hash(name), with, hash(with_name))
    }

    /// [`Game::replace_texture`] with the textures given by name hash.
    pub fn replace_texture_hash(&self, dict: &str, texture: u32, with: &str, with_texture: u32) -> Result<Replacement> {
        let (a, b) = (self.texture_dict(dict).ok_or(Error::NotFound)?, self.texture_dict(with).ok_or(Error::NotFound)?);
        let (da, db) = (engine::txd_dict(a.slot), engine::txd_dict(b.slot));
        if da == 0 || db == 0 {
            return Err(Error::Refused("both texture dictionaries must be loaded"));
        }
        // SAFETY: loaded dictionaries (checked above).
        let (ea, eb) = unsafe { (engine::txd_entries(da), engine::txd_entries(db)) };
        let index = ea.iter().position(|e| e.0 == texture).ok_or(Error::NotFound)?;
        let src = eb.iter().find(|e| e.1 != 0 && e.0 == with_texture).ok_or(Error::NotFound)?.1;
        engine::txd_hold(a.slot, true);
        engine::txd_hold(b.slot, true);
        // SAFETY: `index` is inside the dictionary; `src` is a texture of a dictionary now held.
        let original = unsafe { engine::txd_set(da, index, src) };
        Ok(Replacement { dict: a, index, original, with: b })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dds_header() {
        let px = [1u8, 2, 3, 4, 5, 6, 7, 8];
        let f = dds_rgba(2, 1, &px).unwrap();
        assert_eq!(&f[..4], b"DDS ");
        assert_eq!(f.len(), 128 + 8);
        let u = |o: usize| u32::from_le_bytes([f[o], f[o + 1], f[o + 2], f[o + 3]]);
        assert_eq!((u(4), u(12), u(16), u(20)), (124, 1, 2, 8));
        assert_eq!((u(76), u(80), u(88)), (32, 0x41, 32));
        assert_eq!((u(92), u(96), u(100), u(104)), (0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000));
        assert_eq!(&f[128..], &px);
        assert!(dds_rgba(2, 2, &px).is_err());
        assert!(dds_rgba(0, 1, &[]).is_err());
    }

    /// Where the game reads the last byte of the last copy, by the layout in VODKA's texture.rs (32 bits a pixel): `block` is the side of a
    /// tile, the first copy that fits half a tile gets half a tile, each one after that half of it both ways, never under 8 x 8.
    fn game_reads_to(side: u32, block: u32) -> usize {
        let (mut at, mut tail) = (128usize, None::<(u32, u32)>);
        for k in 0..32 - side.leading_zeros() {
            let s = (side >> k).max(1);
            if k == 31 - side.leading_zeros() {
                return at + (s * s * 4) as usize;
            }
            let (w, h) = match tail {
                Some((w, h)) => ((w / 2).max(8), (h / 2).max(8)),
                None if s <= block / 2 => (block / 2, block),
                None => (s.next_multiple_of(block), s.next_multiple_of(block)),
            };
            if s <= block / 2 {
                tail = Some((w, h));
            }
            at += (w * h * 4) as usize;
        }
        at
    }

    #[test]
    fn spare_room() {
        // the two copies the game was reading when it crashed
        assert_eq!(game_reads_to(4, 32), 0x80 + 0x800 + 0x200 + 4);
        DDS_MIPS.store(true, core::sync::atomic::Ordering::Relaxed);
        for k in 2..=12 {
            let side = 1u32 << k;
            if side > 1024 {
                // too big to build here: header and copies are 128 + 4/3 of the pixels
                let real = 128 + (0..=k).map(|j| ((side >> j) as usize).pow(2) * 4).sum::<usize>();
                assert!(game_reads_to(side, 32).max(game_reads_to(side, 128)) <= real + DDS_SPARE, "{side}");
                continue;
            }
            let mut f = dds_rgba(side, side, &[1u8, 2, 3, 4].repeat((side * side) as usize)).unwrap();
            let (real, room) = (f.len(), f.capacity());
            add_spare(&mut f);
            assert_eq!(f.capacity(), room, "no second allocation");
            assert_eq!(f.len(), real + DDS_SPARE);
            assert!(game_reads_to(side, 32).max(game_reads_to(side, 128)) <= f.len(), "{side}");
            assert!(f[128..].chunks_exact(4).all(|p| p == [1, 2, 3, 4]), "one colour stays one colour, at every place the game may read");
        }
        DDS_MIPS.store(false, core::sync::atomic::Ordering::Relaxed);
    }

    #[test]
    fn dds_finished_files() {
        let head = |cc: &[u8; 4], w: u32, h: u32, n: u32| {
            let mut b = alloc::vec![0u8; 128];
            for (o, v) in [(4, 124), (8, 0x000A_1007u32), (12, h), (16, w), (28, n), (76, 32), (80, 4)] {
                b[o..o + 4].copy_from_slice(&v.to_le_bytes());
            }
            b[..4].copy_from_slice(b"DDS ");
            b[84..88].copy_from_slice(cc);
            b
        };
        let full = |mut b: Vec<u8>, n: usize| {
            b.resize(128 + n + DDS_SPARE, 7);
            b
        };
        // 16 x 16: 16 + 4 + 1 + 1 + 1 blocks
        assert_eq!(dds_check(&full(head(b"BC7 ", 16, 16, 5), 23 * 16)), Some((16, 16, 5, false, 128 + 23 * 16)));
        assert_eq!(dds_check(&full(head(b"BC5U", 16, 16, 5), 23 * 16)).map(|d| d.3), Some(true));
        assert_eq!(dds_check(&full(head(b"BC7 ", 16, 16, 5), 23 * 16 - 1)), None); // too short
        assert_eq!(dds_check(&full(head(b"BC7 ", 16, 16, 4), 23 * 16)), None); // copies missing
        assert_eq!(dds_check(&full(head(b"DXT1", 16, 16, 5), 23 * 16)), None);
        assert_eq!(dds_check(&full(head(b"BC7 ", 24, 16, 5), 40 * 16)), None);
        assert_eq!(dds_check(&full(head(b"BC7 ", 16384, 4, 15), 0)), None);
        assert_eq!(dds_check(b"DDS "), None);
        assert_eq!(dds_open("Z:/no/such/file.dds"), None);
        // The real files, if DDS_TEST_DIR names their folder.
        if let Some(d) = option_env!("DDS_TEST_DIR") {
            for (n, side, bc5) in [("Muspo_jason", 8192, false), ("Muspo_jason_n", 8192, true), ("Muspo_jason_s", 2048, false), ("Muspo_jason_e", 4096, false), ("Vivid_lucia", 8192, false), ("Vivid_lucia_n", 4096, true), ("Vivid_lucia_e", 4096, false)] {
                let p = alloc::format!("{d}/{n}.dds");
                let f = dds_open(&p).expect(n);
                assert_eq!((f.width, f.height, f.bc5), (side, side, bc5), "{n}");
                // every page can be read, the spare bytes too
                let b = unsafe { core::slice::from_raw_parts(f.ptr as *const u8, f.len as usize + DDS_SPARE) };
                assert!(b.iter().step_by(4096).map(|x| *x as u64).sum::<u64>() > 0);
            }
        }
    }

    #[test]
    fn texture_hash() {
        assert_eq!(hash("QR_CODE"), 0x7EDC_58CB);
    }
}
