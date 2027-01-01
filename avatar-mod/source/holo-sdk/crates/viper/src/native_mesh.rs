//! Native RAGE9 ped drawable, geometry, meshlet, shader texture, and skeleton inspection &
//! replacement primitives.
//!
//! Operates directly on GTA VI's native `CPedDrawHandler` -> `CPedRenderData` -> `rmcDrawable`
//! -> `grmModel` -> `grmGeometry` (`grcVertexBuffer`, `grcIndexBuffer`, `MeshletData`) and
//! `grmShaderGroup` structures so external `.glb` models are rendered by RAGE9 itself (with full
//! native skeleton animations, ragdoll, shadows, GI, reflections, and depth occlusion).

use alloc::string::String;
use alloc::vec::Vec;

use viper_rt::engine;
use viper_rt::layout::game::{self as g, native_mesh as nm};
use viper_rt::link::game_addr;

use crate::glb::{self, GlbAsset, NativeMeshPack};
use crate::textures::{RuntimeTexture, TextureDict};
use crate::{Game, Ped};

const MAX_PED_COMPONENTS: usize = 64;
const MAX_GROUP_SHADERS: usize = 128;
const STREAMING_REF_FLAG: u32 = 0x20;
const VAR_TYPE_TEXTURE: u8 = 0;

/// Checks whether `p` is a plausible 4-byte-aligned x86_64 user-mode pointer.
#[inline]
pub fn plausible(p: usize) -> bool {
    p >= 0x1_0000 && p < 0x0000_7FFF_FFFF_0000 && (p & 3) == 0
}

#[inline]
unsafe fn rd<T: Copy>(addr: usize) -> T {
    core::ptr::read_unaligned(addr as *const T)
}

#[inline]
unsafe fn wr<T: Copy>(addr: usize, val: T) {
    core::ptr::write_unaligned(addr as *mut T, val);
}

/// 32-bit Jenkins one-at-a-time (JOAAT) hash of `s`, ASCII-lowercased first.
pub const fn joaat_lower(s: &str) -> u32 {
    let bytes = s.as_bytes();
    let mut h: u32 = 0;
    let mut i = 0;
    while i < bytes.len() {
        h = h.wrapping_add(bytes[i].to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

// --- Skeleton & DrawHandler Resolution -----------------------------------------------------------

/// Resolves a live ped's `crSkeleton*` via `CPed::GetSkeleton`.
pub fn ped_skeleton(ped: &Ped<'_>) -> usize {
    let Ok(ptr) = ped.entity().live() else {
        return 0;
    };
    if !plausible(ptr) {
        return 0;
    }
    unsafe {
        let f: unsafe extern "C" fn(usize) -> usize =
            core::mem::transmute(game_addr(g::CPED_GET_SKELETON.rva));
        f(ptr)
    }
}

/// Converts a 32-bit lowercase JOAAT GTA VI bone ID into a live skeleton bone index.
pub fn skeleton_bone_index(skel: usize, bone_id: u32) -> Option<i32> {
    if !plausible(skel) {
        return None;
    }
    let mut out = -1i32;
    let ok = unsafe {
        let f: unsafe extern "C" fn(usize, u32, *mut i32) -> u8 =
            core::mem::transmute(game_addr(g::SKEL_CONVERT_BONE_ID_TO_IDX.rva));
        f(skel, bone_id, &mut out)
    };
    (ok != 0 && out >= 0).then_some(out)
}

/// Resolves a live ped's `CPedDrawHandler*` (`*(ped + ENTITY_DRAWABLE)`).
pub fn ped_draw_handler(ped: &Ped<'_>) -> usize {
    let Ok(ped_ptr) = ped.entity().live() else {
        return 0;
    };
    if !plausible(ped_ptr) {
        return 0;
    }
    let dh = rd_chk::<usize>(ped_ptr + g::ENTITY_DRAWABLE).unwrap_or(0);
    if plausible(dh) && nm_is_readable(dh, 0x200) { dh } else { 0 }
}

/// Returns the distinct, plausible `CPedRenderData*` pointers attached to `dh`
/// (`DH_RENDER_DATA_RENDER` first, then `DH_RENDER_DATA_MAIN` if distinct).
pub fn render_data_ptrs(dh: usize) -> Vec<usize> {
    let mut out = Vec::new();
    if !plausible(dh) {
        return out;
    }
    let rd_render = rd_chk::<usize>(dh + nm::DH_RENDER_DATA_RENDER).unwrap_or(0);
    let rd_main = rd_chk::<usize>(dh + nm::DH_RENDER_DATA_MAIN).unwrap_or(0);
    let ok = |r: usize| plausible(r) && nm_is_readable(r, 0x400);
    if ok(rd_render) {
        out.push(rd_render);
    }
    if ok(rd_main) && rd_main != rd_render {
        out.push(rd_main);
    }
    out
}

/// Resolves a native `grcTexture*` pointer from a loaded [`TextureDict`] by name hash
/// (or the first valid texture when `tex_hash` is `None`).
pub fn resolve_texture_ptr(dict: TextureDict, tex_hash: Option<u32>) -> Option<usize> {
    let d = engine::txd_dict(dict.slot());
    if !plausible(d) {
        return None;
    }
    let entries = unsafe { engine::txd_entries(d) };
    match tex_hash {
        Some(h) => entries.into_iter().find(|&(eh, t)| eh == h && plausible(t)).map(|(_, t)| t),
        None => entries.into_iter().find(|&(_, t)| plausible(t)).map(|(_, t)| t),
    }
}

/// Resolves the native `grcTexture*` pointer of a ready [`RuntimeTexture`].
pub fn resolve_runtime_texture_ptr(g: &Game<'_>, tex: RuntimeTexture) -> Option<usize> {
    let dict = tex.dict(g)?;
    resolve_texture_ptr(dict, None)
}

// --- Native Ped Outfit Component Hider / Restorer ------------------------------------------------

/// Computes the updated 64-bit component hidden mask (`[u32; 2]`) for `comp_count` components
/// (clamped to 64), setting bit `i` for every component except `keep_index`.
pub fn compute_hidden_mask(base: [u32; 2], comp_count: usize, keep_index: Option<usize>) -> [u32; 2] {
    let mut mask = base;
    let n = comp_count.min(MAX_PED_COMPONENTS);
    for i in 0..n {
        if keep_index != Some(i) {
            mask[i >> 5] |= 1u32 << (i & 31);
        }
    }
    mask
}

/// Saved visibility state for one `CPedRenderData` instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderDataBackup {
    // Both lists can be replaced while retaining the same render-data address.
    pub source_entries: usize,
    /// Address of the `CPedRenderData` structure.
    pub render_data: usize,
    /// Saved `RD_HIDDEN_MASK` (`[u32; 2]` at `+0x38C`).
    pub hidden_mask: [u32; 2],
    /// Saved `RD_LOW_LOD_COUNT` (`i32` at `+0x170`).
    pub low_lod_count: i32,
    /// Saved `(entry_addr, original_flags)` for each `CompDrawEntry` (`+0x4B`).
    pub entry_flags: Vec<(usize, u8)>,
}

/// Guard holding saved ped outfit component visibility state across both
/// `DH_RENDER_DATA_RENDER` and `DH_RENDER_DATA_MAIN`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PedComponentGuard {
    pub draw_handler: usize,
    pub keep_index: Option<usize>,
    pub backups: Vec<RenderDataBackup>,
}

impl PedComponentGuard {
    /// Restores all saved hidden masks, low-LOD counts, and component entry flags,
    /// checking pointer plausibility before writing.
    pub fn restore(&self) {
        for b in &self.backups {
            if !plausible(b.render_data) {
                continue;
            }
            unsafe {
                wr::<[u32; 2]>(b.render_data + nm::RD_HIDDEN_MASK, b.hidden_mask);
                wr::<i32>(b.render_data + nm::RD_LOW_LOD_COUNT, b.low_lod_count);
                for &(entry_addr, orig_flags) in &b.entry_flags {
                    if plausible(entry_addr) {
                        wr::<u8>(entry_addr + nm::COMP_FLAGS, orig_flags);
                    }
                }
            }
        }
    }
}

/// Hides all outfit components on `ped` (or all except `keep_index`) across both
/// `DH_RENDER_DATA_RENDER` and `DH_RENDER_DATA_MAIN`, returning a [`PedComponentGuard`]
/// that cleanly restores the original visibility state.
pub fn hide_ped_components(ped: &Ped<'_>, keep_index: Option<usize>) -> Option<PedComponentGuard> {
    let dh = ped_draw_handler(ped);
    let rds = render_data_ptrs(dh);
    if rds.is_empty() {
        return None;
    }

    let mut backups = Vec::with_capacity(rds.len());
    for rd_ptr in rds {
        unsafe {
            let hidden_mask = rd::<[u32; 2]>(rd_ptr + nm::RD_HIDDEN_MASK);
            let low_lod_count = rd::<i32>(rd_ptr + nm::RD_LOW_LOD_COUNT);
            let comp_count = (rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) as usize).min(MAX_PED_COMPONENTS);
            let entries_ptr = rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES);

            let mut entry_flags = Vec::new();
            if comp_count > 0 && plausible(entries_ptr) {
                entry_flags.reserve(comp_count);
                for i in 0..comp_count {
                    let entry_addr = entries_ptr + i * nm::COMP_ENTRY_STRIDE;
                    let orig = rd::<u8>(entry_addr + nm::COMP_FLAGS);
                    entry_flags.push((entry_addr, orig));
                    if keep_index != Some(i) {
                        wr::<u8>(entry_addr + nm::COMP_FLAGS, orig & !1u8);
                    }
                }
            }

            let new_mask = compute_hidden_mask(hidden_mask, comp_count, keep_index);
            wr::<[u32; 2]>(rd_ptr + nm::RD_HIDDEN_MASK, new_mask);
            wr::<i32>(rd_ptr + nm::RD_LOW_LOD_COUNT, 0);

            backups.push(RenderDataBackup {
                source_entries:rd::<usize>(rd_ptr+0x30),
                render_data: rd_ptr,
                hidden_mask,
                low_lod_count,
                entry_flags,
            });
        }
    }

    Some(PedComponentGuard { draw_handler: dh, keep_index, backups })
}

impl PedComponentGuard {
    /// Writes the hidden state again where the game changed it (it re-selects LODs and
    /// visibility when the ped is far away or re-dressed). Returns how many values it rewrote.
    pub fn reassert(&self, keep: &[usize]) -> usize {
        let mut n = 0;
        for b in &self.backups {
            if !nm_is_readable(b.render_data + nm::RD_HIDDEN_MASK, 8) {
                continue;
            }
            unsafe {
                let mut mask = rd::<[u32; 2]>(b.render_data + nm::RD_HIDDEN_MASK);
                let before = mask;
                for (i, &(entry_addr, _)) in b.entry_flags.iter().enumerate() {
                    if keep.contains(&i) || !plausible(entry_addr) {
                        continue;
                    }
                    let f = rd::<u8>(entry_addr + nm::COMP_FLAGS);
                    if f & 1 != 0 {
                        wr::<u8>(entry_addr + nm::COMP_FLAGS, f & !1u8);
                        n += 1;
                    }
                    mask[i >> 5] |= 1u32 << (i & 31);
                }
                if mask != before {
                    wr::<[u32; 2]>(b.render_data + nm::RD_HIDDEN_MASK, mask);
                    n += 1;
                }
                if rd::<i32>(b.render_data + nm::RD_LOW_LOD_COUNT) != 0 {
                    wr::<i32>(b.render_data + nm::RD_LOW_LOD_COUNT, 0);
                    n += 1;
                }
            }
        }
        n
    }
}

/// [`hide_ped_components`] keeping every component in `keep` visible.
pub fn hide_ped_components_keep(ped: &Ped<'_>, keep: &[usize]) -> Option<PedComponentGuard> {
    let dh = ped_draw_handler(ped);
    let rds = render_data_ptrs(dh);
    if rds.is_empty() {
        return None;
    }
    let mut backups = Vec::with_capacity(rds.len());
    for rd_ptr in rds {
        unsafe {
            let hidden_mask = rd::<[u32; 2]>(rd_ptr + nm::RD_HIDDEN_MASK);
            let low_lod_count = rd::<i32>(rd_ptr + nm::RD_LOW_LOD_COUNT);
            let comp_count = (rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) as usize).min(MAX_PED_COMPONENTS);
            let entries_ptr = rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES);
            let mut entry_flags = Vec::new();
            let mut mask = hidden_mask;
            if comp_count > 0
                && plausible(entries_ptr)
                && nm_is_readable(entries_ptr, comp_count * nm::COMP_ENTRY_STRIDE)
            {
                for i in 0..comp_count {
                    let entry_addr = entries_ptr + i * nm::COMP_ENTRY_STRIDE;
                    let orig = rd::<u8>(entry_addr + nm::COMP_FLAGS);
                    entry_flags.push((entry_addr, orig));
                    if !keep.contains(&i) {
                        wr::<u8>(entry_addr + nm::COMP_FLAGS, orig & !1u8);
                        mask[i >> 5] |= 1u32 << (i & 31);
                    }
                }
            }
            wr::<[u32; 2]>(rd_ptr + nm::RD_HIDDEN_MASK, mask);
            wr::<i32>(rd_ptr + nm::RD_LOW_LOD_COUNT, 0);
            backups.push(RenderDataBackup { source_entries:rd::<usize>(rd_ptr+0x30),render_data: rd_ptr, hidden_mask, low_lod_count, entry_flags });
        }
    }
    Some(PedComponentGuard { draw_handler: dh, keep_index: keep.first().copied(), backups })
}

/// Restores ped outfit component visibility previously hidden by [`hide_ped_components`].
pub fn restore_ped_components(guard: &PedComponentGuard) {
    guard.restore();
}

// --- Native RAGE9 Shader Texture Binder / Restorer -----------------------------------------------

/// Calls `grcEffect::LookupVar(eff, hash, var_type)` -> 1-based local index (`None` if not found).
pub fn effect_lookup_var(eff: usize, hash: u32, var_type: u8) -> Option<u8> {
    if !plausible(eff) {
        return None;
    }
    let idx = unsafe {
        let f: unsafe extern "C" fn(usize, u32, u8) -> u8 =
            core::mem::transmute(game_addr(g::GRC_EFFECT_LOOKUP_VAR.rva));
        f(eff, hash, var_type)
    };
    (idx != 0).then_some(idx)
}

/// Resolves the `grcInstanceData` slot index for sampler variable `var_hash` on `shader`.
pub fn shader_var_slot(shader: usize, var_hash: u32, var_type: u8) -> Option<u16> {
    if !plausible(shader) {
        return None;
    }
    let tpl = unsafe { rd::<usize>(shader + nm::SHADER_TEMPLATE) };
    if !plausible(tpl) {
        return None;
    }
    let eff = unsafe { rd::<usize>(tpl) };
    let idx = effect_lookup_var(eff, var_hash, var_type)?;
    let li = (idx - 1) as usize;
    let lcnt = unsafe { rd::<u8>(eff + nm::EFFECT_LOCAL_COUNT) } as usize;
    let locals = unsafe { rd::<usize>(eff + nm::EFFECT_LOCALS) };
    if li < lcnt && plausible(locals) {
        Some(unsafe { rd::<u16>(locals + li * 16 + 8) })
    } else {
        None
    }
}

/// Calls `grcInstanceData::GetTextureView(data, slot)` -> `grcTextureView*`.
pub fn instance_get_texture_view(data: usize, slot: u16) -> usize {
    if !plausible(data) {
        return 0;
    }
    unsafe {
        let f: unsafe extern "C" fn(usize, u16) -> usize =
            core::mem::transmute(game_addr(g::GRC_INSTANCE_GET_TEXTURE_VIEW.rva));
        f(data, slot)
    }
}

/// Calls `grmShader::SetTextureBySlot(shader, slot, var_type, view, streaming_ref)`.
pub fn shader_set_texture_by_slot(
    shader: usize,
    slot: u16,
    var_type: u8,
    view: usize,
    streaming_ref: usize,
) {
    if !plausible(shader) {
        return;
    }
    unsafe {
        let f: unsafe extern "C" fn(usize, u16, u8, usize, usize) =
            core::mem::transmute(game_addr(g::GRM_SHADER_SET_TEXTURE_BY_SLOT.rva));
        f(shader, slot, var_type, view, streaming_ref);
    }
}

/// Calls `grmShaderGroup::SetTextureByHash(sg, var_hash, tex)` to bind a `grcTexture*`
/// onto every shader in `sg` that declares sampler variable `var_hash`.
pub fn set_shader_texture_by_hash(sg: usize, var_hash: u32, tex: usize) -> bool {
    if !plausible(sg) || !plausible(tex) {
        return false;
    }
    unsafe {
        let f: unsafe extern "C" fn(usize, u32, usize) =
            core::mem::transmute(game_addr(g::GRM_SHADER_GROUP_SET_TEXTURE_BY_HASH.rva));
        f(sg, var_hash, tex);
    }
    true
}

/// Increments a RAGE9 streaming texture reference count (`flag = 0x20`).
pub fn streaming_tex_ref_addref(ref_ptr: usize) {
    if !plausible(ref_ptr) {
        return;
    }
    unsafe {
        let f: unsafe extern "C" fn(usize, u32) =
            core::mem::transmute(game_addr(g::STREAMING_TEX_REF_ADDREF.rva));
        f(ref_ptr, STREAMING_REF_FLAG);
    }
}

/// Releases a RAGE9 streaming texture reference count (`flag = 0x20`).
pub fn streaming_tex_ref_release(ref_ptr: usize) {
    if !plausible(ref_ptr) {
        return;
    }
    unsafe {
        let f: unsafe extern "C" fn(usize, u32) =
            core::mem::transmute(game_addr(g::STREAMING_TEX_REF_RELEASE.rva));
        f(ref_ptr, STREAMING_REF_FLAG);
    }
}

/// Set of optional native `grcTexture*` pointers to bind onto a shader group or drawable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureBindings {
    /// Diffuse / albedo `grcTexture*` (`HASH_DIFFUSE_TEX`).
    pub diffuse: Option<usize>,
    /// Normal / bump `grcTexture*` (`HASH_BUMP_TEX`).
    pub bump: Option<usize>,
    /// Specular / roughness `grcTexture*` (`HASH_SPEC_TEX`).
    pub spec: Option<usize>,
}

impl TextureBindings {
    fn iter_pairs(&self) -> [(u32, Option<usize>); 3] {
        [
            (nm::HASH_DIFFUSE_TEX, self.diffuse),
            (nm::HASH_BUMP_TEX, self.bump),
            (nm::HASH_SPEC_TEX, self.spec),
        ]
    }
}

/// Saved native texture view state for a single shader sampler slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedShaderSlot {
    pub shader: usize,
    pub slot: u16,
    pub var_type: u8,
    pub var_hash: u32,
    pub prev_view: usize,
    /// Optional streaming ref held across the swap (released on restore when non-zero).
    pub streaming_ref: usize,
}

/// Backup of native shader texture views across one or more `grmShaderGroup*`s.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShaderTextureBackup {
    pub slots: Vec<SavedShaderSlot>,
}

impl ShaderTextureBackup {
    /// Restores all backed-up shader slots to their exact original native `grcTextureView*`
    /// without leaking streaming refs.
    pub fn restore(&self) {
        for s in &self.slots {
            if !plausible(s.shader) || !nm_is_readable(s.shader, 0x40) {
                continue;
            }
            // Only where the shader is still alive and the slot still holds what we bound (a
            // streamed-out model's shader memory may be freed or reused).
            let data = unsafe { rd::<usize>(s.shader + nm::SHADER_DATA) };
            if !plausible(data) || !nm_is_readable(data, 0x20) {
                continue;
            }
            let table = unsafe { rd::<usize>(data + 0x10) };
            if !plausible(table) || !nm_is_readable(table + s.slot as usize * 8, 8) {
                continue;
            }
            if !OUR_VIEWS.contains(instance_get_texture_view(data, s.slot)) {
                continue;
            }
            shader_set_texture_by_slot(s.shader, s.slot, s.var_type, s.prev_view, s.streaming_ref);
            if plausible(s.streaming_ref) {
                streaming_tex_ref_release(s.streaming_ref);
            }
        }
    }
}

/// Binds `bindings` onto all shaders in `sg` (`grmShaderGroup*`), appending previous
/// native texture view pointers to `backup`. Returns the number of shader slots backed up.
pub fn bind_shader_group_textures(
    sg: usize,
    bindings: TextureBindings,
    backup: &mut ShaderTextureBackup,
) -> usize {
    if !plausible(sg) {
        return 0;
    }
    let sh_arr = unsafe { rd::<usize>(sg + nm::SG_SHADERS) };
    let sh_cnt = (unsafe { rd::<u16>(sg + nm::SG_COUNT) } as usize).min(MAX_GROUP_SHADERS);

    let mut active = [(0u32, 0usize); 3];
    let mut active_len = 0usize;
    for (hash, maybe_tex) in bindings.iter_pairs() {
        if let Some(tex) = maybe_tex {
            if plausible(tex) {
                active[active_len] = (hash, tex);
                active_len += 1;
            }
        }
    }
    if active_len == 0 {
        return 0;
    }

    let mut backed_up = 0usize;
    if plausible(sh_arr) && sh_cnt > 0 {
        for si in 0..sh_cnt {
            let shader = unsafe { rd::<usize>(sh_arr + si * 8) };
            if !plausible(shader) {
                continue;
            }
            let data = unsafe { rd::<usize>(shader + nm::SHADER_DATA) };
            if !plausible(data) {
                continue;
            }
            for &(var_hash, _) in &active[..active_len] {
                let Some(slot) = shader_var_slot(shader, var_hash, VAR_TYPE_TEXTURE) else {
                    continue;
                };
                if backup.slots.iter().any(|s| s.shader == shader && s.slot == slot) {
                    continue;
                }
                let prev_view = instance_get_texture_view(data, slot);
                // Already one of ours (another swap shares this shader): that swap's backup holds
                // the original; backing up ours would put it back on restore after it's freed.
                if OUR_VIEWS.contains(prev_view) {
                    continue;
                }
                backup.slots.push(SavedShaderSlot {
                    shader,
                    slot,
                    var_type: VAR_TYPE_TEXTURE,
                    var_hash,
                    prev_view,
                    streaming_ref: 0,
                });
                backed_up += 1;
            }
        }
    }

    for &(var_hash, tex) in &active[..active_len] {
        set_shader_texture_by_hash(sg, var_hash, tex);
    }
    // Remember the views we just put in, so later backups of shared shaders skip them.
    if plausible(sh_arr) {
        for si in 0..sh_cnt {
            let shader = unsafe { rd::<usize>(sh_arr + si * 8) };
            if !plausible(shader) {
                continue;
            }
            let data = unsafe { rd::<usize>(shader + nm::SHADER_DATA) };
            if !plausible(data) {
                continue;
            }
            for &(var_hash, _) in &active[..active_len] {
                if let Some(slot) = shader_var_slot(shader, var_hash, VAR_TYPE_TEXTURE) {
                    OUR_VIEWS.add(instance_get_texture_view(data, slot));
                }
            }
        }
    }

    backed_up
}

/// Binds diffuse/bump/spec `grcTexture*` pointers onto an `rmcDrawable*`'s `grmShaderGroup*`,
/// saving the previous native texture views in the returned [`ShaderTextureBackup`].
pub fn bind_drawable_textures(drw: usize, bindings: TextureBindings) -> ShaderTextureBackup {
    let mut backup = ShaderTextureBackup::default();
    if !plausible(drw) {
        return backup;
    }
    let sg = unsafe { rd::<usize>(drw + nm::DRAWABLE_SHADER_GROUP) };
    bind_shader_group_textures(sg, bindings, &mut backup);
    backup
}

/// Binds diffuse/bump/spec `grcTexture*` pointers across all active shader groups on `ped`
/// (direct drawable and all `CPedRenderData` component entries), saving previous views.
pub fn bind_ped_textures(ped: &Ped<'_>, bindings: TextureBindings) -> ShaderTextureBackup {
    let mut backup = ShaderTextureBackup::default();
    let dh = ped_draw_handler(ped);
    if !plausible(dh) {
        return backup;
    }

    let mut seen_sg: Vec<usize> = Vec::new();
    let mut bind_once = |sg: usize| {
        if plausible(sg) && !seen_sg.contains(&sg) {
            seen_sg.push(sg);
            bind_shader_group_textures(sg, bindings, &mut backup);
        }
    };

    let direct_drw = unsafe { rd::<usize>(dh + nm::DH_DRAWABLE) };
    if plausible(direct_drw) {
        bind_once(unsafe { rd::<usize>(direct_drw + nm::DRAWABLE_SHADER_GROUP) });
    }

    for rd_ptr in render_data_ptrs(dh) {
        let comp_count =
            (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
        let entries_ptr = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
        if comp_count == 0 || !plausible(entries_ptr) {
            continue;
        }
        for i in 0..comp_count {
            let entry = entries_ptr + i * nm::COMP_ENTRY_STRIDE;
            for sg_off in [nm::COMP_SG_HD, nm::COMP_SG_MID, nm::COMP_SG_LOW] {
                bind_once(unsafe { rd::<usize>(entry + sg_off) });
            }
            for drw_off in [nm::COMP_DRW_HD, nm::COMP_DRW_MID, nm::COMP_DRW_LOW] {
                let drw = unsafe { rd::<usize>(entry + drw_off) };
                if plausible(drw) {
                    bind_once(unsafe { rd::<usize>(drw + nm::DRAWABLE_SHADER_GROUP) });
                }
            }
        }
    }

    backup
}

/// Restores shader textures previously replaced by [`bind_drawable_textures`] or
/// [`bind_ped_textures`].
pub fn restore_drawable_textures(backup: &ShaderTextureBackup) {
    backup.restore();
}

// --- Native Geometry & Meshlet Inspector + Swap Scaffold -----------------------------------------

/// Snapshot of a native RAGE9 `grmGeometry` and its vertex, index, vertex-declaration,
/// and meshlet buffers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GeometryDesc {
    /// Address of the `grmGeometry` instance.
    pub geom: usize,
    /// `grcVertexBuffer*` (`*(geom + GEOM_VB)`).
    pub vb: usize,
    pub vert_count: u32,
    pub vert_stride: u16,
    pub vb_gpu_addr: usize,
    /// `grcIndexBuffer*` (`*(geom + GEOM_IB)`).
    pub ib: usize,
    pub index_count: u32,
    pub index_stride: u16,
    pub ib_gpu_addr: usize,
    /// `grcVertexDeclaration*` (`*(geom + GEOM_VDECL)`).
    pub vdecl: usize,
    pub attr_mask: u64,
    /// Pre-skinning buffer pointer (`*(geom + GEOM_PRESKIN)`).
    pub preskin: usize,
    /// `MeshletData*` (`*(geom + GEOM_MESHLET)`).
    pub meshlet_data: usize,
    /// `sgaBuffer*` (`*(meshlet_data + MD_BUFFER)`).
    pub meshlet_buf: usize,
    /// Raw 64-bit meshlet header (`*(meshlet_data + MD_HEADER)`).
    pub meshlet_header: u64,
    /// Meshlet count (`(meshlet_header & 0x7FFF) as u32`).
    pub meshlet_count: u32,
    /// GPU virtual address of the meshlet buffer (`*(meshlet_buf + SGA_BUF_GPU_ADDR)`).
    pub meshlet_gpu_addr: usize,
}

impl GeometryDesc {
    /// Whether this geometry has a valid meshlet buffer with at least one meshlet.
    pub const fn has_meshlets(&self) -> bool {
        self.meshlet_data != 0 && self.meshlet_count > 0 && self.meshlet_gpu_addr != 0
    }

    /// Whether this geometry has a valid vertex buffer.
    pub const fn has_vertex_buffer(&self) -> bool {
        self.vb != 0 && self.vert_count > 0 && self.vert_stride > 0 && self.vb_gpu_addr != 0
    }

    /// Whether this geometry has a valid index buffer.
    pub const fn has_index_buffer(&self) -> bool {
        self.ib != 0 && self.index_count > 0 && self.ib_gpu_addr != 0
    }

    /// Whether this geometry has a pre-skinning buffer attached (skinned mesh).
    pub const fn is_skinned(&self) -> bool {
        self.preskin != 0
    }

    /// Whether vertex attribute `bit` is present in `attr_mask`.
    pub const fn has_attr(&self, bit: u32) -> bool {
        bit < 64 && (self.attr_mask & (1u64 << bit)) != 0
    }

    /// Number of active vertex attributes in `attr_mask`.
    pub const fn attr_count(&self) -> u32 {
        self.attr_mask.count_ones()
    }

    /// Extracts the 15-bit meshlet count from a raw `MD_HEADER` word.
    pub const fn meshlet_count_from_header(header: u64) -> u32 {
        (header & 0x7FFF) as u32
    }

    /// Returns `header` with its low 15-bit meshlet count replaced by `count`, preserving
    /// all upper header flags.
    pub const fn meshlet_header_with_count(header: u64, count: u32) -> u64 {
        (header & !0x7FFF_u64) | ((count as u64) & 0x7FFF)
    }
}

/// Summary of a `grmModel`'s flags, mask, and geometry count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelDesc {
    pub model: usize,
    pub geom_count: u16,
    pub matrix_count: u16,
    pub mask: u8,
    pub flags: u8,
}

/// Summary of an `rmcDrawable`'s bucket masks and LOD0 models.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrawableDesc {
    pub drawable: usize,
    pub shader_group: usize,
    pub shader_count: u16,
    pub bucket_masks: [u32; 4],
    pub models: Vec<ModelDesc>,
}

/// Inspects a native `grmGeometry*`, returning its vertex, index, vertex-declaration,
/// and meshlet buffer descriptors.
pub fn inspect_geometry(geom: usize) -> Option<GeometryDesc> {
    if !plausible(geom) {
        return None;
    }
    unsafe {
        let vb = rd::<usize>(geom + nm::GEOM_VB);
        let ib = rd::<usize>(geom + nm::GEOM_IB);
        let vdecl = rd::<usize>(geom + nm::GEOM_VDECL);
        let preskin = rd::<usize>(geom + nm::GEOM_PRESKIN);
        let meshlet_data = rd::<usize>(geom + nm::GEOM_MESHLET);

        let (vert_count, vert_stride, vb_gpu_addr) = if plausible(vb) {
            (
                rd::<u32>(vb + nm::VB_VERT_COUNT),
                rd::<u16>(vb + nm::VB_STRIDE) & 0xFFF,
                rd::<usize>(vb + nm::VB_GPU_ADDR),
            )
        } else {
            (0, 0, 0)
        };

        let (index_count, index_stride, ib_gpu_addr) = if plausible(ib) {
            (
                rd::<u32>(ib + nm::IB_INDEX_COUNT),
                rd::<u16>(ib + nm::IB_STRIDE) & 0xFFF,
                rd::<usize>(ib + nm::IB_GPU_ADDR),
            )
        } else {
            (0, 0, 0)
        };

        let attr_mask = if plausible(vdecl) { rd::<u64>(vdecl + nm::VDECL_ATTR_MASK) } else { 0 };

        let (meshlet_buf, meshlet_header, meshlet_count, meshlet_gpu_addr) =
            if plausible(meshlet_data) {
                let b = rd::<usize>(meshlet_data + nm::MD_BUFFER);
                let h = rd::<u64>(meshlet_data + nm::MD_HEADER);
                let g = if plausible(b) { rd::<usize>(b + nm::SGA_BUF_GPU_ADDR) } else { 0 };
                (b, h, GeometryDesc::meshlet_count_from_header(h), g)
            } else {
                (0, 0, 0, 0)
            };

        Some(GeometryDesc {
            geom,
            vb,
            vert_count,
            vert_stride,
            vb_gpu_addr,
            ib,
            index_count,
            index_stride,
            ib_gpu_addr,
            vdecl,
            attr_mask,
            preskin,
            meshlet_data,
            meshlet_buf,
            meshlet_header,
            meshlet_count,
            meshlet_gpu_addr,
        })
    }
}

/// Inspects a native `grmModel*`'s `MODEL_FLAGS`, `MODEL_MASK`, and counts.
pub fn inspect_model(model: usize) -> Option<ModelDesc> {
    if !plausible(model) {
        return None;
    }
    unsafe {
        Some(ModelDesc {
            model,
            geom_count: rd::<u16>(model + nm::MODEL_GEOM_COUNT),
            matrix_count: rd::<u16>(model + nm::MODEL_MATRIX_COUNT),
            mask: rd::<u8>(model + nm::MODEL_MASK),
            flags: rd::<u8>(model + nm::MODEL_FLAGS),
        })
    }
}

/// Inspects an `rmcDrawable*`'s `DRAWABLE_BUCKET_MASKS`, shader group, and LOD0 models.
pub fn inspect_drawable(drw: usize) -> Option<DrawableDesc> {
    if !plausible(drw) {
        return None;
    }
    unsafe {
        let shader_group = rd::<usize>(drw + nm::DRAWABLE_SHADER_GROUP);
        let shader_count =
            if plausible(shader_group) { rd::<u16>(shader_group + nm::SG_COUNT) } else { 0 };
        let bucket_masks = rd::<[u32; 4]>(drw + nm::DRAWABLE_BUCKET_MASKS);
        let mut models = Vec::new();
        let lod0 = rd::<usize>(drw + nm::DRAWABLE_LODS);
        if plausible(lod0) {
            let model_arr = rd::<usize>(lod0 + nm::LOD_MODELS);
            let mcnt = (rd::<u16>(lod0 + nm::LOD_COUNT) as usize).min(64);
            if plausible(model_arr) && mcnt > 0 {
                models.reserve(mcnt);
                for mi in 0..mcnt {
                    let m = rd::<usize>(model_arr + mi * 8);
                    if let Some(desc) = inspect_model(m) {
                        models.push(desc);
                    }
                }
            }
        }
        Some(DrawableDesc { drawable: drw, shader_group, shader_count, bucket_masks, models })
    }
}

/// Fields to patch onto a native `grmGeometry`. Any `None` field is left untouched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GeometrySwapPatch {
    pub vb_gpu_addr: Option<usize>,
    pub vert_count: Option<u32>,
    pub ib_gpu_addr: Option<usize>,
    pub index_count: Option<u32>,
    pub meshlet_gpu_addr: Option<usize>,
    /// New meshlet count (written into the low 15 bits of `MD_HEADER`, preserving upper bits).
    pub meshlet_count: Option<u32>,
    /// Full replacement for `MD_HEADER` (takes precedence over `meshlet_count`).
    pub meshlet_header: Option<u64>,
}

/// Saved original `grcVertexBuffer`, `grcIndexBuffer`, and `MeshletData` GPU addresses and
/// counts for a patched `grmGeometry`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeometrySwapBackup {
    pub geom: usize,
    pub vb: usize,
    pub orig_vert_count: u32,
    pub orig_vb_gpu_addr: usize,
    pub ib: usize,
    pub orig_index_count: u32,
    pub orig_ib_gpu_addr: usize,
    pub meshlet_data: usize,
    pub meshlet_buf: usize,
    pub orig_meshlet_header: u64,
    pub orig_meshlet_gpu_addr: usize,
}

impl GeometrySwapBackup {
    /// Restores the original vertex, index, and meshlet buffer addresses and counts,
    /// checking pointer plausibility before writing.
    pub fn restore(&self) {
        unsafe {
            if plausible(self.vb) {
                wr::<usize>(self.vb + nm::VB_GPU_ADDR, self.orig_vb_gpu_addr);
                wr::<u32>(self.vb + nm::VB_VERT_COUNT, self.orig_vert_count);
            }
            if plausible(self.ib) {
                wr::<usize>(self.ib + nm::IB_GPU_ADDR, self.orig_ib_gpu_addr);
                wr::<u32>(self.ib + nm::IB_INDEX_COUNT, self.orig_index_count);
            }
            if plausible(self.meshlet_data) {
                wr::<u64>(self.meshlet_data + nm::MD_HEADER, self.orig_meshlet_header);
                if plausible(self.meshlet_buf) {
                    wr::<usize>(self.meshlet_buf + nm::SGA_BUF_GPU_ADDR, self.orig_meshlet_gpu_addr);
                }
            }
        }
    }
}

/// Saves the original buffer descriptors of `geom` and patches in any provided vertex, index,
/// and meshlet GPU addresses and counts from `patch`.
pub fn swap_geometry_buffers(
    geom: usize,
    patch: &GeometrySwapPatch,
) -> Option<GeometrySwapBackup> {
    let desc = inspect_geometry(geom)?;
    let backup = GeometrySwapBackup {
        geom: desc.geom,
        vb: desc.vb,
        orig_vert_count: desc.vert_count,
        orig_vb_gpu_addr: desc.vb_gpu_addr,
        ib: desc.ib,
        orig_index_count: desc.index_count,
        orig_ib_gpu_addr: desc.ib_gpu_addr,
        meshlet_data: desc.meshlet_data,
        meshlet_buf: desc.meshlet_buf,
        orig_meshlet_header: desc.meshlet_header,
        orig_meshlet_gpu_addr: desc.meshlet_gpu_addr,
    };

    unsafe {
        if plausible(desc.vb) {
            if let Some(addr) = patch.vb_gpu_addr {
                if plausible(addr) {
                    wr::<usize>(desc.vb + nm::VB_GPU_ADDR, addr);
                }
            }
            if let Some(cnt) = patch.vert_count {
                wr::<u32>(desc.vb + nm::VB_VERT_COUNT, cnt);
            }
        }
        if plausible(desc.ib) {
            if let Some(addr) = patch.ib_gpu_addr {
                if plausible(addr) {
                    wr::<usize>(desc.ib + nm::IB_GPU_ADDR, addr);
                }
            }
            if let Some(cnt) = patch.index_count {
                wr::<u32>(desc.ib + nm::IB_INDEX_COUNT, cnt);
            }
        }
        if plausible(desc.meshlet_data) {
            if let Some(hdr) = patch.meshlet_header {
                wr::<u64>(desc.meshlet_data + nm::MD_HEADER, hdr);
            } else if let Some(cnt) = patch.meshlet_count {
                let new_hdr = GeometryDesc::meshlet_header_with_count(desc.meshlet_header, cnt);
                wr::<u64>(desc.meshlet_data + nm::MD_HEADER, new_hdr);
            }
            if let Some(addr) = patch.meshlet_gpu_addr {
                if plausible(desc.meshlet_buf) && plausible(addr) {
                    wr::<usize>(desc.meshlet_buf + nm::SGA_BUF_GPU_ADDR, addr);
                }
            }
        }
    }

    Some(backup)
}

/// Restores geometry buffers previously patched by [`swap_geometry_buffers`].
pub fn restore_geometry_buffers(backup: &GeometrySwapBackup) {
    backup.restore();
}

// --- Native RAGE9 .glb SoA Vertex Buffer, Meshlet Buffer & GPU sgaBuffer Swapper -----------------

/// Converts an `f32` into an IEEE-754 binary16 (`f16`) bit pattern (pure `no_std`).
pub fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;

    if exp == 0xFF {
        // Inf or NaN
        return sign | 0x7C00 | if mant != 0 { 0x0200 } else { 0 };
    }
    let new_exp = exp - 127 + 15;
    if new_exp >= 31 {
        // Clamp overflow to max finite f16 (65504.0) instead of Inf so shaders stay clean.
        return sign | 0x7BFF;
    }
    if new_exp <= 0 {
        if new_exp < -10 {
            return sign;
        }
        let m = (mant | 0x0080_0000) >> (1 - new_exp);
        return sign | ((m + 0x1000) >> 13) as u16;
    }
    let rounded = mant + 0x1000;
    if rounded >= 0x0080_0000 {
        let ne = new_exp + 1;
        if ne >= 31 {
            return sign | 0x7BFF;
        }
        return sign | ((ne as u16) << 10);
    }
    sign | ((new_exp as u16) << 10) | ((rounded >> 13) as u16)
}

#[inline]
fn clamp01(v: f32) -> f32 {
    if v < 0.0 {
        0.0
    } else if v > 1.0 {
        1.0
    } else {
        v
    }
}

/// Packs a unit normal `n` into `R10G10B10A2_UNORM` (`(n * 0.5 + 0.5) * 1023`).
pub fn pack_norm_10_10_10_2(n: [f32; 3]) -> u32 {
    let x = (clamp01(n[0] * 0.5 + 0.5) * 1023.0 + 0.5) as u32 & 0x3FF;
    let y = (clamp01(n[1] * 0.5 + 0.5) * 1023.0 + 0.5) as u32 & 0x3FF;
    let z = (clamp01(n[2] * 0.5 + 0.5) * 1023.0 + 0.5) as u32 & 0x3FF;
    x | (y << 10) | (z << 20) | (3u32 << 30)
}

/// Quantizes 4 non-negative skin weights into `[u8; 4]` summing to exactly `255`.
fn quantize_weights_u8(w: [f32; 4]) -> [u8; 4] {
    let sum = w[0] + w[1] + w[2] + w[3];
    if sum <= 1e-6 {
        return [255, 0, 0, 0];
    }
    let inv = 255.0 / sum;
    let mut out = [0u8; 4];
    let mut scaled = [0.0f32; 4];
    let mut total = 0u16;
    for i in 0..4 {
        let v = (w[i] * inv).clamp(0.0, 255.0);
        scaled[i] = v;
        out[i] = v as u8;
        total += out[i] as u16;
    }
    while total < 255 {
        let mut best_i = 0usize;
        let mut best_frac = -1.0f32;
        for i in 0..4 {
            if out[i] < 255 {
                let frac = scaled[i] - out[i] as f32;
                if frac > best_frac {
                    best_frac = frac;
                    best_i = i;
                }
            }
        }
        out[best_i] += 1;
        scaled[best_i] = out[best_i] as f32;
        total += 1;
    }
    while total > 255 {
        let mut best_i = 0usize;
        for i in 1..4 {
            if out[i] > out[best_i] {
                best_i = i;
            }
        }
        out[best_i] -= 1;
        total -= 1;
    }
    out
}

/// Template metadata extracted from a live `grcVertexDeclaration` + `grcVertexBuffer` so SoA
/// buffer building can be tested purely in unit tests without live game pointers.
#[derive(Clone, Debug)]
pub struct SoaTemplate {
    pub attr_mask: u64,
    pub formats: [u8; 52],
    pub old_offsets: [u32; 52],
    pub strides: [u8; 52],
    pub header_u32: [u32; 32],
    /// Vertex count of the live buffer the template was read from (room per channel stream).
    pub orig_vert_count: u32,
}

// full-detail begin
/// 12-26: see `fulldetail_mesh.py`. Toml `native_full_detail`.
pub static NATIVE_FULL_DETAIL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// The most one piece (points or block list) may take: it has to lie in one 4 MB block.
const FULL_ROOM: usize = ONE_BLOCK - ONE_BLOCK_PAD;
/// `built` with the table it was built with, for a part with more points than the original has. `None` if a slot of the game's table does not
/// name one of our streams (it would read somewhere else), or a stream leaves the buffer.
fn own_layout(built: &BuiltSoaVb, strides: &[u8; 52]) -> Option<BuiltSoaVb> {
    let n = built.vert_count as usize;
    let ends = |ch: usize| built.channel_offsets[ch] as usize + strides[ch] as usize * n;
    if n == 0 || built.bytes.len() < 128 || built.bytes.len() % 4 != 0 {
        return None;
    }
    if (0..52).any(|ch| built.channel_offsets[ch] != 0 && (built.channel_offsets[ch] < 128 || ends(ch) > built.bytes.len())) {
        return None;
    }
    for slot in 0..23usize {
        let w = u32::from_le_bytes(built.bytes[slot * 4..slot * 4 + 4].try_into().ok()?);
        if w != 0 && !(0..52).any(|ch| built.channel_offsets[ch] != 0 && built.channel_offsets[ch] == (w >> 8) * 2) {
            return None;
        }
    }
    Some(built.clone())
}
/// The game's function that makes a view of words from an address: (view, buffer, first byte, count of elements).
fn view_function() -> Option<usize> {
    let f = game_addr(0x04EC_5A70);
    let first: [u8; 16] = [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xC8, 0x00, 0x00, 0x00, 0x48, 0xB8, 0x27, 0x00];
    (rd_chk::<[u8; 16]>(f) == Some(first)).then_some(f)
}
/// The number VODKA gives to "`len` bytes of words", from a view the game makes at `gpu`. `template` = the original's buffer object.
/// Word 2 of the record: the number, the kind and the address's upper byte.
unsafe fn view_number(template: usize, gpu: usize, len: usize) -> Option<u32> {
    // By address only: no resource of its own (+0x12), elements of 4 bytes, no offset inside a bigger buffer.
    let (stride, kind, resource) = (rd::<u16>(template + nm::SGA_BUF_STRIDE) & 0xFFF, rd::<u16>(template + nm::SGA_BUF_TYPE_FMT), rd::<u16>(template + 0x12));
    if stride != 4 || kind & 0x2040 != 0 || resource != 0 || len % 4 != 0 || len == 0 {
        crate::log!("full detail: no view for this kind of buffer ({stride}, {kind:x}, {resource:x}, {len})");
        return None;
    }
    let make: unsafe extern "system" fn(usize, usize, u32, u32) = core::mem::transmute(view_function()?);
    let buffer = player_copy(template, 0x40)?;
    let view = player_copy(rd::<usize>(template + nm::SGA_BUF_VIEW), 0x20)?;
    wr::<u32>(buffer + nm::SGA_BUF_ELEM_COUNT, (len / 4) as u32);
    wr::<usize>(buffer + nm::SGA_BUF_CPU_PTR, gpu);
    wr::<usize>(buffer + nm::SGA_BUF_D3D_RES, 0);
    wr::<usize>(buffer + nm::SGA_BUF_VIEW, view);
    wr::<usize>(buffer + nm::SGA_BUF_GPU_ADDR, gpu);
    wr::<usize>(view + 8, buffer);
    wr::<usize>(view + 0x18, 0);
    make(view, buffer, 0, (len / 4) as u32);
    let record = rd_chk::<[u32; 8]>(rd::<usize>(view + 0x18))?;
    let at = record[1] as usize | ((record[2] & 255) as usize) << 32;
    if record[0].to_le_bytes() != *b"vVIE" || at != gpu || record[2] >> 30 != 2 {
        crate::log!("full detail: the game's view of {len} bytes at {gpu:#x} is not one by address: {record:x?}");
        return None;
    }
    Some(record[2])
}
// full-detail end

impl SoaTemplate {
    /// Re-lays `built` (from [`build_native_vb`]) into the template's own layout, starting from the
    /// live buffer bytes `orig`: every channel goes back to its original offset and the GPU channel
    /// table (header words 0..23) stays exactly as the game wrote it; only the position
    /// quantization words 24..31 change. `None` when `built` has more vertices than the original
    /// streams have room for.
    pub fn relayout(&self, built: &BuiltSoaVb, orig: &[u8]) -> Option<BuiltSoaVb> {
        let n = built.vert_count as usize;
        if n > self.orig_vert_count as usize {
            return None;
        }
        let mut out = orig.to_vec();
        let mut channel_offsets = [0u32; 52];
        for ch in 0..52usize {
            if (self.attr_mask & (1u64 << ch)) == 0 || self.strides[ch] == 0 || built.channel_offsets[ch] == 0 {
                continue;
            }
            let len = self.strides[ch] as usize * n;
            let (src, dst) = (built.channel_offsets[ch] as usize, self.old_offsets[ch] as usize);
            if src + len > built.bytes.len() || dst < 128 || dst + len > out.len() {
                return None;
            }
            out[dst..dst + len].copy_from_slice(&built.bytes[src..src + len]);
            channel_offsets[ch] = self.old_offsets[ch];
        }
        // Quantization origin/scale (24..26, 28..30), selector (27); 23 and 31 as the game had them.
        out[24 * 4..31 * 4].copy_from_slice(&built.bytes[24 * 4..31 * 4]);
        Some(BuiltSoaVb { bytes: out, vert_count: built.vert_count, channel_offsets, frames: [0usize, 1, 2].map(|i| if built.frames[i] != 0 { channel_offsets[[4usize, 9, 10][i]] } else { 0 }) })
    }
    /// Reads a live template from `vdecl` (`grcVertexDeclaration*`) and `vb` (`grcVertexBuffer*`).
    ///
    /// # Safety
    /// Caller must ensure `vdecl` and `vb` are valid live RAGE9 objects.
    pub unsafe fn from_live(vdecl: usize, vb: usize) -> Option<Self> {
        if !plausible(vdecl) || !plausible(vb) {
            return None;
        }
        let vcl = rd::<usize>(vb + nm::VB_CHANNEL_LAYOUT);
        let vb_cpu = rd::<usize>(vb + nm::VB_GPU_ADDR);
        if !plausible(vcl) || !plausible(vb_cpu) {
            return None;
        }
        let attr_mask = rd::<u64>(vdecl + nm::VDECL_ATTR_MASK);
        let mut formats = [0u8; 52];
        let mut old_offsets = [0u32; 52];
        let mut strides = [0u8; 52];
        for ch in 0..52 {
            formats[ch] = rd::<u8>(vdecl + nm::VDECL_FORMATS + ch);
            old_offsets[ch] = rd::<u32>(vcl + nm::VCL_OFFSETS + ch * 4);
            strides[ch] = rd::<u8>(vcl + nm::VCL_STRIDES + ch);
        }
        let mut header_u32 = [0u32; 32];
        for i in 0..32 {
            header_u32[i] = rd::<u32>(vb_cpu + i * 4);
        }
        let orig_vert_count = rd::<u32>(vcl + nm::VCL_VERT_COUNT) >> 10;
        Some(Self { attr_mask, formats, old_offsets, strides, header_u32, orig_vert_count })
    }
}

/// Built RAGE9 SoA vertex buffer ready to upload to a native GPU `sgaBuffer`.
#[derive(Clone, Debug)]
pub struct BuiltSoaVb {
    /// Raw buffer bytes (128-byte GPU channel offset table followed by SoA channel streams,
    /// padded to a multiple of 4 bytes).
    pub bytes: Vec<u8>,
    /// Actual vertex count.
    pub vert_count: u32,
    /// Updated `VertexChannelLayout` byte offsets for channels `0..52`.
    pub channel_offsets: [u32; 52],
    /// 12-26: where the channels with packed normal frames (4, 9, 10) start, 0 = not packed that way.
    pub frames: [u32; 3],
}

/// Builds a RAGE9 SoA vertex buffer from `asset` matching `tpl`, remapping `.glb` joint indices
/// via `joint_palette` (direct `crSkeleton` bone indices).
pub fn build_rage_soa_vb_from_template(
    asset: &GlbAsset,
    joint_palette: &[u32],
    fallback_bone: u32,
    tpl: &SoaTemplate,
    scale: f32,
    z_offset: f32,
) -> Option<BuiltSoaVb> {
    let n = asset.positions.len();
    if n == 0 || n > u16::MAX as usize {
        return None;
    }

    let base_color = asset
        .materials
        .first()
        .map(|m| m.base_color_factor)
        .unwrap_or([1.0, 1.0, 1.0, 1.0]);

    // Estimate total size: 128-byte header + sum(stride) * n + alignment padding.
    let stride_sum: usize = (0..52)
        .filter(|&ch| (tpl.attr_mask & (1u64 << ch)) != 0)
        .map(|ch| tpl.strides[ch] as usize)
        .sum();
    let mut bytes = Vec::with_capacity(128 + stride_sum * n + 52 * 16);
    // Reserve 128-byte (0x80) GPU channel offset header.
    bytes.resize(128, 0u8);

    let mut channel_offsets = [0u32; 52];

    for ch in 0..52usize {
        if (tpl.attr_mask & (1u64 << ch)) == 0 {
            continue;
        }
        let stride = tpl.strides[ch] as usize;
        if stride == 0 {
            continue;
        }
        // Align each channel stream to 16 bytes (guarantees even byte offset for (off >> 1) << 8).
        let aligned = (bytes.len() + 15) & !15;
        bytes.resize(aligned, 0u8);
        channel_offsets[ch] = aligned as u32;

        match ch {
            // ch0: POSITION
            0 => {
                for i in 0..n {
                    let p = asset.positions[i];
                    let x = p[0] * scale;
                    let y = p[1] * scale;
                    let z = p[2] * scale + z_offset;
                    match stride {
                        8 => {
                            bytes.extend_from_slice(&f32_to_f16(x).to_le_bytes());
                            bytes.extend_from_slice(&f32_to_f16(y).to_le_bytes());
                            bytes.extend_from_slice(&f32_to_f16(z).to_le_bytes());
                            bytes.extend_from_slice(&f32_to_f16(1.0).to_le_bytes());
                        }
                        12 => {
                            bytes.extend_from_slice(&x.to_le_bytes());
                            bytes.extend_from_slice(&y.to_le_bytes());
                            bytes.extend_from_slice(&z.to_le_bytes());
                        }
                        16 => {
                            bytes.extend_from_slice(&x.to_le_bytes());
                            bytes.extend_from_slice(&y.to_le_bytes());
                            bytes.extend_from_slice(&z.to_le_bytes());
                            bytes.extend_from_slice(&1.0f32.to_le_bytes());
                        }
                        _ => bytes.resize(bytes.len() + stride, 0u8),
                    }
                }
            }
            // ch4: NORMAL
            4 => {
                for i in 0..n {
                    let nrm = asset.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
                    match stride {
                        4 => {
                            bytes.extend_from_slice(&pack_norm_10_10_10_2(nrm).to_le_bytes());
                        }
                        8 => {
                            bytes.extend_from_slice(&f32_to_f16(nrm[0]).to_le_bytes());
                            bytes.extend_from_slice(&f32_to_f16(nrm[1]).to_le_bytes());
                            bytes.extend_from_slice(&f32_to_f16(nrm[2]).to_le_bytes());
                            bytes.extend_from_slice(&f32_to_f16(0.0).to_le_bytes());
                        }
                        12 => {
                            bytes.extend_from_slice(&nrm[0].to_le_bytes());
                            bytes.extend_from_slice(&nrm[1].to_le_bytes());
                            bytes.extend_from_slice(&nrm[2].to_le_bytes());
                        }
                        _ => bytes.resize(bytes.len() + stride, 0u8),
                    }
                }
            }
            // ch16: BLENDWEIGHTS0
            16 => {
                for i in 0..n {
                    let w = asset.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
                    let q = quantize_weights_u8(w);
                    if stride == 4 {
                        bytes.extend_from_slice(&q);
                    } else if stride == 16 {
                        for k in 0..4 {
                            bytes.extend_from_slice(&w[k].to_le_bytes());
                        }
                    } else {
                        bytes.resize(bytes.len() + stride, 0u8);
                    }
                }
            }
            // ch20: BLENDINDICES0 (direct crSkeleton bone indices!)
            20 => {
                for i in 0..n {
                    let j = asset.joints.get(i).copied().unwrap_or([0; 4]);
                    let bi = [
                        joint_palette.get(j[0] as usize).copied().unwrap_or(fallback_bone),
                        joint_palette.get(j[1] as usize).copied().unwrap_or(fallback_bone),
                        joint_palette.get(j[2] as usize).copied().unwrap_or(fallback_bone),
                        joint_palette.get(j[3] as usize).copied().unwrap_or(fallback_bone),
                    ];
                    match stride {
                        16 => {
                            for b in bi {
                                bytes.extend_from_slice(&b.to_le_bytes());
                            }
                        }
                        8 => {
                            for b in bi {
                                bytes.extend_from_slice(&(b.min(u16::MAX as u32) as u16).to_le_bytes());
                            }
                        }
                        4 => {
                            for b in bi {
                                bytes.push(b.min(255) as u8);
                            }
                        }
                        _ => bytes.resize(bytes.len() + stride, 0u8),
                    }
                }
            }
            // ch24: COLOR0 (vertex color modulated by material baseColorFactor)
            24 => {
                for i in 0..n {
                    let c = asset.colors.get(i).copied().unwrap_or([255, 255, 255, 255]);
                    let rgba = [
                        (clamp01((c[0] as f32 / 255.0) * base_color[0]) * 255.0 + 0.5) as u8,
                        (clamp01((c[1] as f32 / 255.0) * base_color[1]) * 255.0 + 0.5) as u8,
                        (clamp01((c[2] as f32 / 255.0) * base_color[2]) * 255.0 + 0.5) as u8,
                        (clamp01((c[3] as f32 / 255.0) * base_color[3]) * 255.0 + 0.5) as u8,
                    ];
                    if stride == 4 {
                        bytes.extend_from_slice(&rgba);
                    } else {
                        bytes.resize(bytes.len() + stride, 0u8);
                    }
                }
            }
            // ch25/26: COLOR1 / COLOR2 (neutral white)
            25 | 26 => {
                if stride == 4 {
                    for _ in 0..n {
                        bytes.extend_from_slice(&[255u8, 255, 255, 255]);
                    }
                } else {
                    bytes.resize(bytes.len() + stride * n, 0u8);
                }
            }
            // ch28/29: TEXCOORD0 / TEXCOORD1
            28 | 29 => {
                for i in 0..n {
                    let uv = asset.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
                    match stride {
                        4 => {
                            bytes.extend_from_slice(&f32_to_f16(uv[0]).to_le_bytes());
                            bytes.extend_from_slice(&f32_to_f16(uv[1]).to_le_bytes());
                        }
                        8 => {
                            bytes.extend_from_slice(&uv[0].to_le_bytes());
                            bytes.extend_from_slice(&uv[1].to_le_bytes());
                        }
                        _ => bytes.resize(bytes.len() + stride, 0u8),
                    }
                }
            }
            // ch33: TANGENT (or float4 extra)
            33 => {
                for i in 0..n {
                    let t = asset.tangents.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 1.0]);
                    match stride {
                        16 => {
                            for k in 0..4 {
                                bytes.extend_from_slice(&t[k].to_le_bytes());
                            }
                        }
                        8 => {
                            for k in 0..4 {
                                bytes.extend_from_slice(&f32_to_f16(t[k]).to_le_bytes());
                            }
                        }
                        4 => {
                            bytes.extend_from_slice(&pack_norm_10_10_10_2([t[0], t[1], t[2]]).to_le_bytes());
                        }
                        _ => bytes.resize(bytes.len() + stride, 0u8),
                    }
                }
            }
            // ch17 (BLENDWEIGHTS1), ch21 (BLENDINDICES1), and any other channels -> zeroed
            _ => {
                bytes.resize(bytes.len() + stride * n, 0u8);
            }
        }
    }

    // Pad total size to multiple of 4 bytes (sgaBuffer stride = 4).
    let final_len = (bytes.len() + 3) & !3;
    bytes.resize(final_len, 0u8);

    // Patch the 128-byte GPU channel offset header (vb_u32[0..32]) by matching each template slot's
    // old byte offset ((word >> 8) * 2) to its channel and rewriting with ((new_off >> 1) << 8) | low_byte.
    for slot in 0..32usize {
        let word = tpl.header_u32[slot];
        if word == 0 {
            continue;
        }
        let old_off = (word >> 8) * 2;
        let low_byte = word & 0xFF;
        let mut patched = word;
        for ch in 0..52usize {
            if (tpl.attr_mask & (1u64 << ch)) != 0 && tpl.old_offsets[ch] == old_off {
                let new_off = channel_offsets[ch];
                patched = ((new_off >> 1) << 8) | low_byte;
                break;
            }
        }
        bytes[slot * 4..slot * 4 + 4].copy_from_slice(&patched.to_le_bytes());
    }

    Some(BuiltSoaVb { frames: [4usize, 9, 10].map(|c| if tpl.formats[c] == 41 && tpl.strides[c] == 4 { channel_offsets[c] } else { 0 }), bytes, vert_count: n as u32, channel_offsets })
}

// --- Native encoder (shader-verified layout) ------------------------------------------------------

/// Signed axis permutation + uniform scale + translation mapping `.glb` (raw glTF) coordinates
/// onto the skeleton's bind object space, fitted from matched joints.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlbToBind {
    /// `bind[r] = scale * sign[r] * glb[axis[r]] + t[r]`.
    pub axis: [usize; 3],
    pub sign: [f32; 3],
    pub scale: f32,
    pub t: [f32; 3],
    /// Mean joint error after the fit (metres).
    pub err: f32,
}

impl GlbToBind {
    pub fn apply(&self, g: [f32; 3]) -> [f32; 3] {
        [
            self.scale * self.sign[0] * g[self.axis[0]] + self.t[0],
            self.scale * self.sign[1] * g[self.axis[1]] + self.t[1],
            self.scale * self.sign[2] * g[self.axis[2]] + self.t[2],
        ]
    }

    pub fn apply_dir(&self, g: [f32; 3]) -> [f32; 3] {
        [self.sign[0] * g[self.axis[0]], self.sign[1] * g[self.axis[1]], self.sign[2] * g[self.axis[2]]]
    }

    /// Whether the mapping mirrors (determinant -1), which reverses triangle winding.
    pub fn mirrors(&self) -> bool {
        let parity = match self.axis {
            [0, 1, 2] | [1, 2, 0] | [2, 0, 1] => 1.0,
            _ => -1.0,
        };
        parity * self.sign[0] * self.sign[1] * self.sign[2] < 0.0
    }

    /// Fits the best of the 48 signed axis permutations with least-squares uniform scale and
    /// translation to `pairs` of (glb position, bind position).
    pub fn fit(pairs: &[([f32; 3], [f32; 3])]) -> Option<Self> {
        if pairs.len() < 3 {
            return None;
        }
        let n = pairs.len() as f64;
        let mut b_bar = [0.0f64; 3];
        for (_, b) in pairs {
            for r in 0..3 {
                if !b[r].is_finite() {
                    return None;
                }
                b_bar[r] += b[r] as f64;
            }
        }
        for v in &mut b_bar {
            *v /= n;
        }
        let perms = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
        let mut best: Option<Self> = None;
        for axis in perms {
            for sbits in 0..8u32 {
                let sign = [
                    if sbits & 1 != 0 { -1.0f32 } else { 1.0f32 },
                    if sbits & 2 != 0 { -1.0f32 } else { 1.0f32 },
                    if sbits & 4 != 0 { -1.0f32 } else { 1.0f32 },
                ];
                let mut p_bar = [0.0f64; 3];
                let mut ok = true;
                for (g, _) in pairs {
                    for r in 0..3 {
                        let v = sign[r] as f64 * g[axis[r]] as f64;
                        if !v.is_finite() {
                            ok = false;
                            break;
                        }
                        p_bar[r] += v;
                    }
                    if !ok {
                        break;
                    }
                }
                if !ok {
                    continue;
                }
                for v in &mut p_bar {
                    *v /= n;
                }
                let mut num = 0.0f64;
                let mut den = 0.0f64;
                for (g, b) in pairs {
                    for r in 0..3 {
                        let dp = sign[r] as f64 * g[axis[r]] as f64 - p_bar[r];
                        let db = b[r] as f64 - b_bar[r];
                        num += db * dp;
                        den += dp * dp;
                    }
                }
                if den < 1e-12 || num <= 0.0 {
                    continue;
                }
                let scale = (num / den) as f32;
                if !scale.is_finite() || scale <= 1e-6 || scale >= 1e5 {
                    continue;
                }
                let t = [
                    (b_bar[0] - scale as f64 * p_bar[0]) as f32,
                    (b_bar[1] - scale as f64 * p_bar[1]) as f32,
                    (b_bar[2] - scale as f64 * p_bar[2]) as f32,
                ];
                let cand = Self { axis, sign, scale, t, err: 0.0 };
                let mut err = 0.0f32;
                for (g, b) in pairs {
                    let m = cand.apply(*g);
                    err += dist3(m, *b);
                }
                let err = err / pairs.len() as f32;
                if err.is_finite() && best.is_none_or(|b| err < b.err) {
                    best = Some(Self { err, ..cand });
                }
            }
        }
        best
    }
}

#[inline]
fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (x, y, z) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    glb::sqrt_f32(x * x + y * y + z * z)
}

/// The game bone each `.glb` joint follows on `skel` ([`glb::JointMap`]: recognised joints drive
/// their bone, extra bones ride their nearest recognised ancestor the skeleton has), and whether
/// the joint was recognised by its own name (only those place the mesh on the bind pose).
/// Logs which joints were recognised and which extra bones follow which bone.
/// Joints that follow another game bone than the one their name maps to (toml
/// `native_bone_override = "L_UpperArm=0x43715704,..."`).
pub static NATIVE_BONE_OVERRIDE: viper_rt::sys::Mutex<Vec<(String, u32)>> = viper_rt::sys::Mutex::new(Vec::new());
/// Groups placed on a chosen outfit part (toml `native_pin = "Spine3=5,L_Thigh=1"`): the group of
/// that joint goes to that part whenever it has room, whatever the palette costs say.
pub static NATIVE_PIN: viper_rt::sys::Mutex<Vec<(String, u32)>> = viper_rt::sys::Mutex::new(Vec::new());
/// Pins by bone instead of part number (`Spine3=@Spine`): the part whose palette has that bone of
/// the character's exactly (lowest cost; ties go to the part with the most room). Outfit part
/// numbers change between outfits, the bones each part carries don't.
pub static NATIVE_PIN_AT: viper_rt::sys::Mutex<Vec<(String, String)>> = viper_rt::sys::Mutex::new(Vec::new());
/// `native_face_comp = "@Head"` / `native_arm_comp = "@L_Forearm"`: the same by bone.
pub static NATIVE_FACE_AT: viper_rt::sys::Mutex<String> = viper_rt::sys::Mutex::new(String::new());
pub static NATIVE_ARM_AT: viper_rt::sys::Mutex<String> = viper_rt::sys::Mutex::new(String::new());

/// The game bone a joint's spare palette slot carries when `native_bone_override` names it.
fn palette_bone_override(name: &str) -> Option<u32> {
    NATIVE_BONE_OVERRIDE.lock().iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, b)| *b)
}

pub fn native_joint_ids(asset: &GlbAsset, skel: usize) -> (Vec<Option<u32>>, Vec<bool>) {
    let jm = glb::JointMap::from_asset(asset);
    let ids = jm.follow_where(|b| skeleton_bone_index(skel, b).is_some());
    let own: Vec<bool> = (0..ids.len()).map(|j| jm.own[j].is_some() && jm.own[j] == ids[j]).collect();
    crate::log!("native_mesh: rig {}", jm.report(&asset.joint_names));
    (ids, own)
}

/// World position of each `.glb` joint (translation of its inverse bind matrix's inverse).
pub fn glb_joint_positions(asset: &GlbAsset) -> Vec<[f32; 3]> {
    asset
        .inverse_bind_matrices
        .iter()
        .map(|m| {
            let w = crate::bone_rig::affine_inverse(m);
            [w[12], w[13], w[14]]
        })
        .collect()
}

/// Bind object space -> vertex space of the game's ped mesh buffers (X and Z exchanged).
#[inline]
pub fn bind_to_vertex_space(b: [f32; 3]) -> [f32; 3] {
    [b[2], b[1], b[0]]
}

/// For each skeleton bone in `targets`, picks the closest usable entry of `palette` (bone IDs):
/// the bone itself, else its nearest descendant (roll/helper bones), else its nearest ancestor.
/// Returns palette indices and the summed cost (0 = all exact).
pub fn map_to_palette(
    skel: usize,
    palette: &[u32],
    targets: &[Option<usize>],
    parents: &[Option<usize>],
    binds: &[Option<[f32; 3]>],
) -> (Vec<u16>, f32) {
    let pal_bones: Vec<Option<usize>> =
        palette.iter().map(|&id| skeleton_bone_index(skel, id).map(|i| i as usize)).collect();
    let depth_below = |bone: usize, anc: usize| -> Option<usize> {
        let mut cur = bone;
        for d in 0..64 {
            if cur == anc {
                return Some(d);
            }
            cur = parents.get(cur).copied().flatten()?;
        }
        None
    };
    let dist = |a: usize, b: usize| -> f32 {
        match (binds.get(a).copied().flatten(), binds.get(b).copied().flatten()) {
            (Some(p), Some(q)) => dist3(p, q),
            _ => 1.0,
        }
    };
    let mut out = Vec::with_capacity(targets.len());
    let mut total = 0.0f32;
    for t in targets {
        let Some(t) = *t else {
            out.push(0);
            total += 50.0;
            continue;
        };
        let mut best: Option<(f32, usize)> = None;
        for (pi, pb) in pal_bones.iter().enumerate() {
            let Some(pb) = *pb else { continue };
            let cost = if pb == t {
                0.0
            } else if let Some(d) = depth_below(pb, t) {
                d as f32 + dist(pb, t) * 4.0
            } else if let Some(d) = depth_below(t, pb) {
                10.0 + d as f32 + dist(pb, t) * 4.0
            } else {
                100.0 + dist(pb, t) * 10.0
            };
            if best.is_none_or(|b| cost < b.0) {
                best = Some((cost, pi));
            }
        }
        match best {
            Some((c, pi)) => {
                out.push(pi as u16);
                total += c;
            }
            None => {
                out.push(0);
                total += 1000.0;
            }
        }
    }
    (out, total)
}

/// `atan2(y, x)` to about 1e-4 rad (no_std).
fn atan2_approx(y: f32, x: f32) -> f32 {
    use core::f32::consts::{FRAC_PI_2, PI};
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    let (ax, ay) = (x.abs(), y.abs());
    let (mn, mx) = if ax < ay { (ax, ay) } else { (ay, ax) };
    let a = mn / mx;
    let s = a * a;
    // Minimax polynomial for atan on [0, 1].
    let mut r = ((-0.046_496_475 * s + 0.159_314_22) * s - 0.327_622_76) * s * a + a;
    if ay > ax {
        r = FRAC_PI_2 - r;
    }
    if x < 0.0 {
        r = PI - r;
    }
    if y < 0.0 {
        -r
    } else {
        r
    }
}

/// Reorders triangles by the Morton code of their centroids so consecutive triangles are
/// neighbours, which packs meshlets far tighter.
pub fn sort_triangles_spatially(positions: &[[f32; 3]], indices: &mut [u32]) {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for p in positions {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    let spread = |x: u32| -> u64 {
        let mut v = x as u64 & 0x1F_FFFF;
        v = (v | v << 32) & 0x1F_0000_0000_FFFF;
        v = (v | v << 16) & 0x1F_0000_FF00_00FF;
        v = (v | v << 8) & 0x100F_00F0_0F00_F00F;
        v = (v | v << 4) & 0x10C3_0C30_C30C_30C3;
        (v | v << 2) & 0x1249_2492_4924_9249
    };
    let mut tris: Vec<(u64, [u32; 3])> = indices
        .chunks_exact(3)
        .map(|t| {
            let mut key = 0u64;
            for a in 0..3 {
                let c = (positions.get(t[0] as usize).map_or(0.0, |p| p[a])
                    + positions.get(t[1] as usize).map_or(0.0, |p| p[a])
                    + positions.get(t[2] as usize).map_or(0.0, |p| p[a]))
                    / 3.0;
                let n = ((c - lo[a]) / (hi[a] - lo[a]).max(1e-6) * 2_097_151.0) as u32;
                key |= spread(n) << a;
            }
            (key, [t[0], t[1], t[2]])
        })
        .collect();
    tris.sort_by_key(|t| t.0);
    for (i, (_, t)) in tris.iter().enumerate() {
        indices[i * 3..i * 3 + 3].copy_from_slice(t);
    }
}

/// Builds a palette (<= 256 RGBA colours) from per-vertex colours quantized to 5 bits per
/// channel, keeping the most frequent ones; returns the palette and each vertex's slot.
pub fn build_color_palette(colors: &[[u8; 4]]) -> (Vec<[u8; 4]>, Vec<usize>) {
    let q = |c: [u8; 4]| ((c[0] as u32 >> 3) << 10) | ((c[1] as u32 >> 3) << 5) | (c[2] as u32 >> 3);
    let mut counts: alloc::collections::BTreeMap<u32, (u32, [u32; 4])> = alloc::collections::BTreeMap::new();
    for &c in colors {
        let e = counts.entry(q(c)).or_insert((0, [0; 4]));
        e.0 += 1;
        for k in 0..4 {
            e.1[k] += c[k] as u32;
        }
    }
    let mut ranked: Vec<(u32, u32, [u8; 4])> = counts
        .iter()
        .map(|(&key, &(n, sum))| (key, n, [0, 1, 2, 3].map(|k| (sum[k] / n.max(1)) as u8)))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1));
    ranked.truncate(256);
    let pal: Vec<[u8; 4]> = ranked.iter().map(|r| [r.2[0], r.2[1], r.2[2], 255]).collect();
    let slots = colors
        .iter()
        .map(|&c| {
            let key = q(c);
            if let Some(i) = ranked.iter().position(|r| r.0 == key) {
                return i;
            }
            let mut best = (u32::MAX, 0usize);
            for (i, p) in pal.iter().enumerate() {
                let d: u32 = (0..3).map(|k| (p[k] as i32 - c[k] as i32).unsigned_abs().pow(2)).sum();
                if d < best.0 {
                    best = (d, i);
                }
            }
            best.1
        })
        .collect();
    (pal, slots)
}

/// Packs a bind-frame unit normal `n` and tangent `t` into the ped shaders' 32-bit frame
/// (header slot type 1, decl format 41): bit 31 = 1, bit 30 = bitangent sign (set when
/// `sign < 0`), bits 20..29 = tangent angle around the rebuilt normal basis, bits 10..19 / 0..9 =
/// octahedral normal (v, u), each `q * 2 / 1023 - 1`.
pub fn pack_normal_frame(n: [f32; 3], t: Option<[f32; 3]>, sign: f32) -> u32 {
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    let (mut u, mut v) = if l1 > 1e-12 { (n[0] / l1, n[1] / l1) } else { (0.0, 0.0) };
    if l1 > 1e-12 && n[2] < 0.0 {
        let (ou, ov) = (u, v);
        u = (1.0 - ov.abs()) * if ou >= 0.0 { 1.0 } else { -1.0 };
        v = (1.0 - ou.abs()) * if ov >= 0.0 { 1.0 } else { -1.0 };
    }
    let q = |x: f32| -> u32 { (((x + 1.0) * 0.5 * 1023.0) + 0.5).clamp(0.0, 1023.0) as u32 };
    let (qu, qv) = (q(u), q(v));
    // Rebuild the normal from the quantized values (the GPU's basis).
    let fq = |q: u32| q as f32 / 1023.0 * 2.0 - 1.0;
    let (uu, vv) = (fq(qu), fq(qv));
    let zz = 1.0 - uu.abs() - vv.abs();
    let tt = (-zz).clamp(0.0, 1.0);
    let xx = uu + if uu >= 0.0 { -tt } else { tt };
    let yy = vv + if vv >= 0.0 { -tt } else { tt };
    let ln = glb::sqrt_f32(xx * xx + yy * yy + zz * zz).max(1e-12);
    let nq = [xx / ln, yy / ln, zz / ln];
    let sgn = if nq[2] >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (sgn + nq[2]);
    let b = nq[0] * nq[1] * a;
    let b1 = [1.0 + sgn * nq[0] * nq[0] * a, sgn * b, -sgn * nq[0]];
    let b2 = [b, sgn + nq[1] * nq[1] * a, -nq[1]];
    let qa = match t {
        Some(t) => {
            let d1 = -(t[0] * b1[0] + t[1] * b1[1] + t[2] * b1[2]);
            let d2 = t[0] * b2[0] + t[1] * b2[1] + t[2] * b2[2];
            let th = atan2_approx(d2, d1);
            ((((th + core::f32::consts::PI) / (2.0 * core::f32::consts::PI)) * 1023.0 + 0.5) as u32) % 1024
        }
        None => 512, // T = -b1
    };
    (1 << 31) | (if sign < 0.0 { 1 << 30 } else { 0 }) | (qa << 20) | (qv << 10) | qu
}

#[inline]
fn put_u32(bytes: &mut Vec<u8>, v: u32) {
    bytes.extend_from_slice(&v.to_le_bytes());
}

/// Builds a vertex buffer for the host channel set in `tpl` from vertex-space positions `vs`,
/// using the shader-verified position quantization (header words 24..31).
///
/// `palette_idx[i]` / `weights[i]` hold up to 4 (palette index, weight) pairs per vertex.
pub fn build_native_vb(
    tpl: &SoaTemplate,
    vs: &[[f32; 3]],
    normals_vs: &[[f32; 3]],
    uvs: &[[f32; 2]],
    colors: &[[u8; 4]],
    palette_idx: &[[u16; 4]],
    weights: &[[f32; 4]],
) -> Option<BuiltSoaVb> {
    flex_vb(tpl,vs,normals_vs,uvs,colors,palette_idx,weights,false,&[])
}
fn flex_vb(
    tpl: &SoaTemplate,
    vs: &[[f32; 3]],
    normals_vs: &[[f32; 3]],
    uvs: &[[f32; 2]],
    colors: &[[u8; 4]],
    palette_idx: &[[u16; 4]],
    weights: &[[f32; 4]],
    flex:bool,
    triangles:&[u32],
) -> Option<BuiltSoaVb> {
    let n = vs.len();
    if n == 0 || n > u16::MAX as usize {
        return None;
    }
    // Compute the tangent basis from UV derivatives after conversion into host space.
    let mut basis=alloc::vec![([0f32;3],[0f32;3]);n];
    if flex {
        for face in triangles.chunks_exact(3) {
            let (a,b,c)=(face[0] as usize,face[1] as usize,face[2] as usize);
            let (u,v)=(uvs[b][0]-uvs[a][0],uvs[b][1]-uvs[a][1]);
            let (x,y)=(uvs[c][0]-uvs[a][0],uvs[c][1]-uvs[a][1]);
            let det=u*y-v*x;
            if det.abs()<1e-12 { continue; }
            for k in 0..3 {
                let e=vs[b][k]-vs[a][k];
                let f=vs[c][k]-vs[a][k];
                for i in [a,b,c] {
                    basis[i].0[k]+=(e*y-f*v)/det;
                    basis[i].1[k]+=(f*u-e*x)/det;
                }
            }
        }
    }
    let frame=|i:usize, nn:[f32;3]|{
        let (mut t,b)=basis[i];
        let dot=|a:[f32;3],b:[f32;3]|a[0]*b[0]+a[1]*b[1]+a[2]*b[2];
        let proj=dot(t,nn)/dot(nn,nn).max(1e-10);
        for k in 0..3 {t[k]-=nn[k]*proj;}
        let len=glb::sqrt_f32(dot(t,t));
        if len<1e-7 || !len.is_finite(){return pack_normal_frame(nn,None,1.0);}
        for k in 0..3 {t[k]/=len;}
        let cross=[nn[1]*t[2]-nn[2]*t[1],nn[2]*t[0]-nn[0]*t[2],nn[0]*t[1]-nn[1]*t[0]];
        pack_normal_frame(nn,Some(t),dot(cross,b))
    };
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for p in vs {
        for a in 0..3 {
            let v = if p[a].is_finite() { p[a] } else { 0.0 };
            lo[a] = lo[a].min(v);
            hi[a] = hi[a].max(v);
        }
    }
    if !lo[0].is_finite() || !hi[0].is_finite() {
        return None;
    }
    if flex {
        let room=if NATIVE_WEIGHT.load(core::sync::atomic::Ordering::Relaxed)&&NATIVE_WEIGHT_FILE.lock().is_some(){[1.0,1.65,1.2]}else{[0.15,0.21,0.27]};for i in 0..3 {let margin=room[i];lo[i]-=margin;hi[i]+=margin;}
    }
    let max_q = [16_777_215.0f32, 16_777_215.0, 65_535.0];
    let mut scale = [0.0f32; 3];
    for a in 0..3 {
        scale[a] = ((hi[a] - lo[a]) / max_q[a]).max(1e-12);
    }

    let stride_sum: usize = (0..52)
        .filter(|&ch| (tpl.attr_mask & (1u64 << ch)) != 0)
        .map(|ch| tpl.strides[ch] as usize)
        .sum();
    let mut bytes = Vec::with_capacity(128 + stride_sum * n + 52 * 16);
    bytes.resize(128, 0u8);
    let mut channel_offsets = [0u32; 52];

    let uv_mode = NATIVE_UV_MODE.load(core::sync::atomic::Ordering::Relaxed);
    let parked: Vec<[f32; 2]> = uvs.iter().map(|u| park_uv(*u)).collect();
    let own_uvs = uvs;
    // Muspo only: what the game's own items carry where they have no data (glow7_mesh.py).
    let plain = CAVITY_NEXT.load(core::sync::atomic::Ordering::Relaxed);
    let no_data: Vec<[f32; 2]> = if plain { alloc::vec![[1.0, 0.0]; own_uvs.len()] } else { Vec::new() };
    if plain {
        crate::log!("native_mesh: extra UV sets and vertex colour set to the game's no-data values (1,0) and 0,0,16");
    }
    for ch in 0..52usize {
        if (tpl.attr_mask & (1u64 << ch)) == 0 {
            continue;
        }
        let stride = tpl.strides[ch] as usize;
        if stride == 0 {
            continue;
        }
        let aligned = (bytes.len() + 15) & !15;
        bytes.resize(aligned, 0u8);
        channel_offsets[ch] = aligned as u32;
        let fmt = tpl.formats[ch];
        let start = bytes.len();
        let uvs: &[[f32; 2]] = if plain && (29..=31).contains(&ch) {
            &no_data
        } else if uv_parked(uv_mode, ch) {
            &parked
        } else {
            &own_uvs[..]
        };
        match (ch, fmt, stride) {
            (0, _, 8) => {
                for p in vs {
                    let q = |a: usize| -> u32 {
                        let pa = if p[a].is_finite() { p[a] } else { lo[a] };
                        let v = ((pa - lo[a]) / scale[a] + 0.5).clamp(0.0, max_q[a]) as u32;
                        v.min(max_q[a] as u32)
                    };
                    let (a, b, c) = (q(0), q(1), q(2));
                    put_u32(&mut bytes, (a << 8) | (b & 0xFF));
                    put_u32(&mut bytes, ((b >> 8) & 0xFFFF) | (c << 16));
                }
            }
            (4, 24, 4) => {
                for i in 0..n {
                    let nn = normals_vs.get(i).copied().unwrap_or([1.0, 0.0, 0.0]);
                    put_u32(&mut bytes, pack_norm_10_10_10_2(nn));
                }
            }
            (4, 41, 4) => {
                for i in 0..n {
                    let nn = normals_vs.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
                    put_u32(&mut bytes, frame(i,nn));
                }
            }
            // ch9/ch10: 10_10_10_2 or packed-frame tangent/normal channels (never leave zero-filled,
            // as borrowed DiffuseTex shaders may sample them for lighting/tangent space).
            (9 | 10, 24, 4) => {
                for i in 0..n {
                    let nn = normals_vs.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
                    let up = if nn[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
                    let tx = up[1] * nn[2] - up[2] * nn[1];
                    let ty = up[2] * nn[0] - up[0] * nn[2];
                    let tz = up[0] * nn[1] - up[1] * nn[0];
                    let tl = glb::sqrt_f32(tx * tx + ty * ty + tz * tz).max(1e-6);
                    put_u32(&mut bytes, pack_norm_10_10_10_2([tx / tl, ty / tl, tz / tl]));
                }
            }
            (9 | 10, 41, 4) => {
                for i in 0..n {
                    let nn = normals_vs.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
                    put_u32(&mut bytes, frame(i,nn));
                }
            }
            // ch28 is the outfit shaders' UV set; 29-31 are further UV sets other (e.g. borrowed)
            // shaders may read: all get the same coordinates.
            (28..=31, 38, 4) => {
                let uv_scale = f32::from_bits(tpl.header_u32[31]).max(1e-6);
                for i in 0..n {
                    let uv = uvs.get(i).copied().unwrap_or([0.0, 0.0]);
                    for c in uv {
                        let v = (c / uv_scale).clamp(-1.0, 1.0);
                        bytes.extend_from_slice(&((v * 32767.0) as i16).to_le_bytes());
                    }
                }
            }
            (31, 16, 8) if NATIVE_CH31_MODE.load(core::sync::atomic::Ordering::Relaxed) != 0 => {
                let m = NATIVE_CH31_MODE.load(core::sync::atomic::Ordering::Relaxed);
                let v: [f32; 2] = match m {
                    1 => [0.0, 0.0],
                    2 => [1.0, 1.0],
                    3 => [0.5, 0.5],
                    _ => [0.0, 1.0],
                };
                for _ in 0..n {
                    bytes.extend_from_slice(&v[0].to_le_bytes());
                    bytes.extend_from_slice(&v[1].to_le_bytes());
                }
            }
            (28..=31, 16, 8) => {
                for i in 0..n {
                    let uv = uvs.get(i).copied().unwrap_or([0.0, 0.0]);
                    bytes.extend_from_slice(&uv[0].to_le_bytes());
                    bytes.extend_from_slice(&uv[1].to_le_bytes());
                }
            }
            (28..=31, _, 8) => {
                // Packed dual-UV (4 x i16, scaled by uv_scale like ch28 fmt=38).
                let uv_scale = f32::from_bits(tpl.header_u32[31]).max(1e-6);
                for i in 0..n {
                    let uv = uvs.get(i).copied().unwrap_or([0.0, 0.0]);
                    for _ in 0..2 {
                        for c in uv {
                            let v = (c / uv_scale).clamp(-1.0, 1.0);
                            bytes.extend_from_slice(&((v * 32767.0) as i16).to_le_bytes());
                        }
                    }
                }
            }
            (16, 28, 4) => {
                for i in 0..n {
                    let w = weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
                    bytes.extend_from_slice(&quantize_weights_u8(w));
                }
            }
            (20, 3, 16) | (21, 3, 16) => {
                for i in 0..n {
                    let pi = palette_idx.get(i).copied().unwrap_or([0; 4]);
                    let w = weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
                    let dom = pi[0];
                    for k in 0..4 {
                        let idx = if ch == 20 && w[k] > 0.0 { pi[k] } else { dom };
                        put_u32(&mut bytes, idx as u32);
                    }
                }
            }
            (20, _, 4) | (21, _, 4) => {
                for i in 0..n {
                    let pi = palette_idx.get(i).copied().unwrap_or([0; 4]);
                    let w = weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
                    let dom = pi[0];
                    for k in 0..4 {
                        let idx = if ch == 20 && w[k] > 0.0 { pi[k] } else { dom };
                        bytes.push(idx.min(255) as u8);
                    }
                }
            }
            (24, 28, 4) => {
                let skin = if plain { [0, 0, 16, 255] } else { skin_vertex_colour(NATIVE_VCOL_MODE.load(core::sync::atomic::Ordering::Relaxed)) };
                for i in 0..n {
                    // White means the model has no colour of its own here.
                    let c = colors.get(i).copied().unwrap_or([255, 255, 255, 255]);
                    bytes.extend_from_slice(if c == [255, 255, 255, 255] { &skin } else { &c });
                }
            }
            // ch25 (header slot 12): white, alpha 0. ch26 (slot 13): body-region bytes; region 0
            // means "never culled by the outfit's covered-skin mask".
            (25, 28, 4) => {
                // MID outfit parts (diagnostic): the colour may come from this channel there.
                let mid = NATIVE_COMP_SLOT.load(core::sync::atomic::Ordering::Relaxed) == nm::COMP_DRW_MID
                    && NATIVE_MID_CH25.load(core::sync::atomic::Ordering::Relaxed);
                for i in 0..n {
                    if mid {
                        let c = colors.get(i).copied().unwrap_or([255, 255, 255, 255]);
                        bytes.extend_from_slice(&[c[0], c[1], c[2], 255]);
                    } else {
                        bytes.extend_from_slice(if uv_mode == 5 { &[0, 0, 0, 0] } else { &[255, 255, 255, 0] });
                    }
                }
            }
            (26, 28, 4) => bytes.resize(start + 4 * n, 0u8),
            _ => bytes.resize(start + stride * n, 0u8),
        }
        debug_assert_eq!(bytes.len(), start + stride * n);
    }
    let final_len = (bytes.len() + 3) & !3;
    bytes.resize(final_len, 0u8);

    // Header: channel table words rewritten to the new offsets; quantization words 24..31.
    for slot in 0..23usize {
        let word = tpl.header_u32[slot];
        let mut patched = word;
        if word != 0 {
            let old_off = (word >> 8) * 2;
            let low_byte = word & 0xFF;
            for ch in 0..52usize {
                if (tpl.attr_mask & (1u64 << ch)) != 0 && tpl.old_offsets[ch] == old_off {
                    patched = ((channel_offsets[ch] >> 1) << 8) | low_byte;
                    break;
                }
            }
        }
        bytes[slot * 4..slot * 4 + 4].copy_from_slice(&patched.to_le_bytes());
    }
    let hdr_f = [lo[0], lo[1], lo[2]];
    bytes[23 * 4..24 * 4].copy_from_slice(&tpl.header_u32[23].to_le_bytes());
    for a in 0..3 {
        bytes[(24 + a) * 4..(25 + a) * 4].copy_from_slice(&hdr_f[a].to_le_bytes());
        bytes[(28 + a) * 4..(29 + a) * 4].copy_from_slice(&scale[a].to_le_bytes());
    }
    bytes[27 * 4..28 * 4].copy_from_slice(&0u32.to_le_bytes());
    bytes[31 * 4..32 * 4].copy_from_slice(&tpl.header_u32[31].to_le_bytes());

    Some(BuiltSoaVb { frames: [4usize, 9, 10].map(|c| if tpl.formats[c] == 41 && tpl.strides[c] == 4 { channel_offsets[c] } else { 0 }), bytes, vert_count: n as u32, channel_offsets })
}

/// Builds a RAGE9 SoA vertex buffer from `asset` using a live `crSkeleton`, `grcVertexDeclaration`,
/// and `grcVertexBuffer` template.
pub fn build_rage_soa_vb(
    asset: &GlbAsset,
    skel: usize,
    template_vdecl: usize,
    template_vb: usize,
    scale: f32,
    z_offset: f32,
) -> Option<BuiltSoaVb> {
    let tpl = unsafe { SoaTemplate::from_live(template_vdecl, template_vb)? };
    let fallback_bone = skeleton_bone_index(skel, nm::BONE_PELVIS)
        .or_else(|| skeleton_bone_index(skel, nm::BONE_ROOT))
        .unwrap_or(0) as u32;
    let joint_palette: Vec<u32> = glb::JointMap::from_asset(asset)
        .follow_where(|b| skeleton_bone_index(skel, b).is_some())
        .iter()
        .map(|id| id.and_then(|b| skeleton_bone_index(skel, b)).map_or(fallback_bone, |i| i as u32))
        .collect();
    build_rage_soa_vb_from_template(asset, &joint_palette, fallback_bone, &tpl, scale, z_offset)
}

/// Builds the raw GPU meshlet buffer (`Vec<u32>`) and 64-bit `MeshletData::MD_HEADER` word
/// matching RAGE9's live meshlet layout:
/// - `u32[0] = 0x8000_0000 | meshlet_count`
/// - `u32[1] = total_prims`
/// - `u32[2] = total_verts`
/// - `meshlet_count * 4 u32`: per-meshlet 16-byte descriptors
/// - `total_prims u32`: packed local triangle indices `v0 | (v1 << 7) | (v2 << 14)`
/// - `ceil(total_verts / 2) u32`: packed `u16` global vertex indices (2 per dword)
pub fn build_rage_meshlet_buf(pack: &NativeMeshPack) -> Option<(Vec<u32>, u64)> {
    let mcnt = pack.meshlets.len();
    // rtblocks: the number has 11 bits.
    if mcnt == 0 || mcnt > 0x7FF || pack.vertices.len() > u16::MAX as usize {
        return None;
    }

    let mut total_prims: u32 = 0;
    let mut total_verts: u32 = 0;
    for m in &pack.meshlets {
        let vc = m.vertex_indices.len();
        let pc = m.local_triangles.len();
        if vc == 0 || vc > 128 || pc == 0 || pc > 128 {
            return None;
        }
        total_prims = total_prims.checked_add(pc as u32)?;
        total_verts = total_verts.checked_add(vc as u32)?;
    }
    // Meshlet descriptor `w1 = (prim_off << 16) | (vert_off & 0xFFFF)` stores 16-bit offsets.
    if total_prims > u16::MAX as u32 || total_verts > u16::MAX as u32 {
        return None;
    }

    let vert_dwords = (total_verts as usize + 1) / 2;
    let mut out = Vec::with_capacity(3 + mcnt * 4 + total_prims as usize + vert_dwords);

    out.push(0x8000_0000u32 | (mcnt as u32));
    out.push(total_prims);
    out.push(total_verts);

    let mut prim_off: u32 = 0;
    let mut vert_off: u32 = 0;
    for m in &pack.meshlets {
        let vc = m.vertex_indices.len() as u32;
        let pc = m.local_triangles.len() as u32;
        // Generous bounding radius (>= 2.0m) + neutral center + disabled cone culling so RAGE9
        // never frustum-culls or cone-culls our skinned meshlets.
        let radius = m.bounding_sphere[3].max(2.0);
        let r_f16 = f32_to_f16(radius) as u32;
        let w0 = ((vc - 1) & 0x7F) | (((pc - 1) & 0x7F) << 7) | (r_f16 << 16);
        let w1 = (prim_off << 16) | (vert_off & 0xFFFF);
        let w2 = 0x007F_F7FFu32;
        let w3 = 0x7DF0_0809u32;
        out.push(w0);
        out.push(w1);
        out.push(w2);
        out.push(w3);
        prim_off += pc;
        vert_off += vc;
    }

    for (block, m) in pack.meshlets.iter().enumerate() {
        for tri in &m.local_triangles {
            let packed = (tri[0] as u32 & 0x7F)
                | ((tri[1] as u32 & 0x7F) << 7)
                | ((tri[2] as u32 & 0x7F) << 14)
                | ((block as u32) << 21);
            out.push(packed);
        }
    }

    let mut pending_lo: Option<u16> = None;
    for m in &pack.meshlets {
        for &vi in &m.vertex_indices {
            let v16 = vi as u16;
            if let Some(lo) = pending_lo.take() {
                out.push((lo as u32) | ((v16 as u32) << 16));
            } else {
                pending_lo = Some(v16);
            }
        }
    }
    if let Some(lo) = pending_lo {
        out.push(lo as u32);
    }

    let md_header: u64 = ((mcnt as u64) & 0x7FFF)
        | (((total_prims as u64) & 0x7F_FFFF) << 16)
        | (((total_verts as u64) & 0x7F_FFFF) << 40);

    Some((out, md_header))
}

/// Decodes a packed triangle list as the ray tracing builder does (block number from bits 21 to 31). Returns how many triangles
/// have the same corners as in `meshlets`, and how many different vertices they use.
fn rt_list_check(w: &[u32], meshlets: &[glb::MeshletCluster]) -> (usize, usize) {
    let (blocks, tris) = ((w[0] & 0x1_FFFF) as usize, w[1] as usize);
    let first = 3 + 4 * blocks;
    let refs = first + tris;
    let corner = |k: usize| -> Option<u32> { Some((w.get(refs + k / 2)? >> (16 * (k & 1))) & 0xFFFF) };
    let mut used: alloc::collections::BTreeSet<u32> = alloc::collections::BTreeSet::new();
    let (mut good, mut p) = (0usize, 0usize);
    for m in meshlets {
        for tri in &m.local_triangles {
            let Some(&t) = w.get(first + p) else { return (good, used.len()) };
            p += 1;
            let id = (t >> 21) as usize;
            if id >= blocks { continue; }
            let base = (((w[3 + 4 * id] >> 14) & 1) << 16 | (w[4 + 4 * id] & 0xFFFF)) as usize;
            let mut same = true;
            for k in 0..3 {
                let v = corner(base + ((t >> (7 * k)) & 0x7F) as usize);
                same &= v.is_some() && v == m.vertex_indices.get(tri[k] as usize).copied();
                used.extend(v);
            }
            good += same as usize;
        }
    }
    (good, used.len())
}

#[repr(C)]
struct SgaBufferInitData {
    src_data: *const u8,
    src_size: usize,
    existing_ptr: usize,
    pad: [u64; 2],
}

/// Allocates a native RAGE9 GPU `sgaBuffer` with a valid `ID3D12Resource` and bindless SRV
/// descriptor by calling `sgaBuffer::Create` (`0x6EBAA0`) with flags & format cloned from
/// `template_buf`.
///
/// # Safety
/// `template_buf` must be a valid live `sgaBuffer*` (or `grcVertexBuffer*`).
pub unsafe fn create_sga_buffer_from_template(
    template_buf: usize,
    data: &[u8],
    elem_stride: u32,
) -> Option<usize> {
    if !plausible(template_buf) || data.is_empty() || elem_stride == 0 {
        return None;
    }
    let elem_count = (data.len() / elem_stride as usize) as u32;
    if elem_count == 0 {
        return None;
    }
    let flags = rd::<u16>(template_buf + nm::SGA_BUF_FLAGS) as u32;
    let w10 = rd::<u16>(template_buf + nm::SGA_BUF_TYPE_FMT);
    let mem_type = (w10 & 3) as u32;
    let a6 = ((w10 >> 3) & 3) as u8;
    let fmt = ((w10 >> 7) & 0x3F) as u8;

    let init = SgaBufferInitData {
        src_data: data.as_ptr(),
        src_size: data.len(),
        existing_ptr: 0,
        pad: [0; 2],
    };

    type CreateFn = unsafe extern "C" fn(
        u32,
        u32,
        u32,
        *const SgaBufferInitData,
        u32,
        u8,
        u8,
        u8,
        *const u8,
    ) -> usize;
    let create: CreateFn = core::mem::transmute(game_addr(g::SGA_BUFFER_CREATE.rva));
    let buf = create(
        elem_count,
        elem_stride,
        mem_type,
        &init,
        flags,
        a6,
        fmt,
        0,
        core::ptr::null(),
    );
    if !plausible(buf) {
        return None;
    }
    let gpu_va = rd::<usize>(buf + nm::SGA_BUF_GPU_ADDR);
    let view = rd::<usize>(buf + nm::SGA_BUF_VIEW);
    if !plausible(gpu_va) || !plausible(view) {
        return None;
    }
    Some(buf)
}

/// 12-31: shadows take a coarser detail level than the picture in some frames. Each level has a bone list of its
/// own and our mesh only fits the near one, so those shadows had arms and wings elsewhere and flashed. Here every
/// level of our parts starts at the near list, and every level computes all the bones the near one does.
#[derive(Clone, Debug)]
struct OneList {
    rd: usize,
    starts: usize,
    counts: [u32; 4],
    /// part, its near start, the other three as they were
    parts: Vec<(usize, u16, [u16; 3])>,
}
pub static NATIVE_ONE_LIST: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

impl OneList {
    fn start(&self, part: usize, d: usize) -> usize {
        self.starts + 8 * part + 2 * d
    }

    /// The same character data as when this was made?
    fn same(&self, rds: &[usize]) -> bool {
        rds.contains(&self.rd) && rd_chk::<usize>(self.rd + 0xa0) == Some(self.starts)
    }

    fn take(rd_ptr: usize, hosts: &[usize]) -> Option<Self> {
        let parts_n = rd_chk::<u32>(rd_ptr + nm::RD_COMP_COUNT)? as usize;
        let starts = rd_chk::<usize>(rd_ptr + 0xa0).filter(|p| plausible(*p))?;
        if parts_n == 0 || parts_n > MAX_PED_COMPONENTS || !nm_is_writable(starts, 8 * parts_n) || !nm_is_writable(rd_ptr + 0xb8, 16) {
            return None;
        }
        // SAFETY: checked just above.
        let counts = unsafe { rd::<[u32; 4]>(rd_ptr + 0xb8) };
        if counts[0] == 0 || counts[0] > 4096 || counts.iter().any(|&c| c > counts[0]) {
            return None;
        }
        let parts = hosts
            .iter()
            .filter(|&&p| p < parts_n)
            .map(|&p| {
                // SAFETY: inside the table checked above.
                let w = unsafe { rd::<[u16; 4]>(starts + 8 * p) };
                (p, w[0], [w[1], w[2], w[3]])
            })
            .filter(|x| x.1 != u16::MAX)
            .collect();
        Some(Self { rd: rd_ptr, starts, counts, parts })
    }

    fn apply(&self) -> usize {
        let mut n = 0;
        if !nm_is_writable(self.rd + 0xb8, 16) {
            return 0;
        }
        // The bones first, then the lists that need them.
        for d in 1..4 {
            // SAFETY: checked just above.
            unsafe {
                if rd::<u32>(self.rd + 0xb8 + 4 * d) != self.counts[0] {
                    wr::<u32>(self.rd + 0xb8 + 4 * d, self.counts[0]);
                    n += 1;
                }
            }
        }
        for &(p, near, _) in &self.parts {
            if !nm_is_writable(self.start(p, 0), 8) {
                continue;
            }
            for d in 1..4 {
                // SAFETY: checked just above.
                unsafe {
                    if rd::<u16>(self.start(p, d)) != near {
                        wr::<u16>(self.start(p, d), near);
                        n += 1;
                    }
                }
            }
        }
        n
    }

    fn undo(&self, rds: &[usize]) {
        if !self.same(rds) || !nm_is_writable(self.rd + 0xb8, 16) {
            return;
        }
        for &(p, _, old) in &self.parts {
            if nm_is_writable(self.start(p, 0), 8) {
                for d in 1..4 {
                    // SAFETY: checked just above.
                    unsafe { wr::<u16>(self.start(p, d), old[d - 1]) };
                }
            }
        }
        for d in 1..4 {
            // SAFETY: checked above.
            unsafe { wr::<u32>(self.rd + 0xb8 + 4 * d, self.counts[d]) };
        }
    }
}

#[derive(Clone, Debug)]
struct SavedCompLods {
    // The compact source list owns each material separately. Redirect only HD
    // geometry there. The transient frame list can alias HD for other LODs.
    source_list: bool,
    private: Option<(usize,usize)>,
    /// far-copy: our drawable for the medium and low detail slots (0 = the near one).
    far: usize,
    material_link: Option<(usize,usize)>,
    // (original HD material, donor entry, donor drawable, donor material, host drawable)
    torso: Option<(usize,usize,usize,usize,usize)>,
    entry_addr: usize,
    orig_drw_mid: usize,
    orig_sg_mid: usize,
    orig_drw_low: usize,
    orig_sg_low: usize,
}

/// No explicit upload API on regular VODKA. No copy is claimed.
pub fn gpu_refresh(_gpu:usize,_len:usize)->Option<u64>{None}

/// One host component's in-place patch (multi-part installs), with everything needed to undo it.
struct HostPatch {
    flex:Option<Flex>,
    springs:Option<SpringSim>,
    fold:Option<HeadFold>,
    drawable: usize,
    private_entry: Option<(usize,usize)>,
    /// far-copy: the drawable for the medium and low detail slots (0 = none, the near one is used).
    far_drw: usize,
    vb_cpu: usize,
    vb_backup: Vec<u8>,
    md_cpu: usize,
    md_gpu: usize,
    md_backup: Vec<u8>,
    vcl: usize,
    vcl_offsets: [u32; 52],
    vcl_count: u32,
    meshlet_data: usize,
    md_header: u64,
    model: usize,
    orig_geom_count: u16,
    /// The host drawable's LOD 0 and its model count before we kept only model 0 (the other
    /// models are the original's extra pieces, e.g. beard and brow cards on the head).
    lod0: usize,
    orig_lod_count: u16,
    /// What the install wrote; restore only touches buffers still holding it (a streamed-out
    /// drawable's memory may already belong to something else).
    installed_header: u64,
    installed_vb_head: [u8; 64],
}


// one-block begin
/// VODKA copies memory it does not know as a buffer in blocks of this size, on multiples of it.
const ONE_BLOCK: usize = 4 << 20;
/// Kept free between the mesh and the end of its block.
const ONE_BLOCK_PAD: usize = 0x1000;
const ONE_BLOCK_TRIES: u32 = 5;
/// The first place in [p, p+room) where `len` bytes lie inside one block, with the pad before the block's end.
fn one_block_start(p: usize, room: usize, len: usize) -> Option<usize> {
    if len == 0 || len + ONE_BLOCK_PAD > ONE_BLOCK || room < len { return None; }
    let fits = |at: usize| at / ONE_BLOCK == (at + len + ONE_BLOCK_PAD - 1) / ONE_BLOCK && at + len <= p + room;
    if fits(p) { return Some(p); }
    let line = (p / ONE_BLOCK + 1) * ONE_BLOCK;
    fits(line).then_some(line)
}
// one-block end

// own-block begin
/// 12-25: see `ownblock_mesh.py`. Toml `native_own_block`.
pub static NATIVE_OWN_BLOCK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// What is asked for at a time: there is always one whole block inside.
const OWN_ROOM: usize = 2 * ONE_BLOCK;
/// Pieces start on multiples of this in their block: 256 as the allocator gives them, and 3, since VODKA also leaves out a view that does not
/// start on a whole element (12, 24, 48 bytes) of its window ("buffer view: not on an element of its host copy, left null").
const OWN_STEP: usize = 768;
/// After this many refusals it is not asked for again in this session.
const OWN_REFUSALS: u32 = 2;
/// A block that holds nothing but pieces of our meshes. Pieces are never given back (drawing can outlive a swap), so it only fills up.
struct OwnBlock { kind: (u64, u64), at: usize, used: usize }
struct OwnBlocks { blocks: Vec<OwnBlock>, refused: u32, reserved: usize, requested: usize, placements: usize, fallbacks: usize }
static OWN_BLOCKS: viper_rt::sys::Mutex<OwnBlocks> = viper_rt::sys::Mutex::new(OwnBlocks { blocks: Vec::new(), refused: 0, reserved: 0, requested: 0, placements: 0, fallbacks: 0 });
impl OwnBlocks {
    /// Room for `len` bytes in a block we have, on a multiple of `OWN_STEP`, with the pad kept free at the block's end.
    fn fit(&mut self, kind: (u64, u64), len: usize) -> Option<usize> {
        let b = self.blocks.iter_mut().find(|b| b.kind == kind && b.used + len + ONE_BLOCK_PAD <= ONE_BLOCK)?;
        let at = b.at + b.used;
        b.used = (b.used + len).next_multiple_of(OWN_STEP);
        Some(at)
    }
    /// The whole blocks in [p, p+room) are ours now.
    fn add(&mut self, kind: (u64, u64), p: usize, room: usize) {
        let mut at = p.next_multiple_of(ONE_BLOCK);
        while at + ONE_BLOCK <= p + room {
            self.blocks.push(OwnBlock { kind, at, used: 0 });
            at += ONE_BLOCK;
        }
    }
}
/// A place for `len` bytes in a 4 MB block that no buffer of the game's can be in. `None`: ask for a place of its own, as before.
unsafe fn own_block_place(allocate: &dyn Fn((u64, u64), usize) -> usize, kind: (u64, u64), len: usize) -> Option<usize> {
    if !NATIVE_OWN_BLOCK.load(core::sync::atomic::Ordering::Relaxed) || len == 0 || len + ONE_BLOCK_PAD > ONE_BLOCK { return None; }
    let mut own = OWN_BLOCKS.lock();
    let at = match own.fit(kind, len) {
        Some(at) => at,
        None if own.refused >= OWN_REFUSALS => {
            own.fallbacks = own.fallbacks.saturating_add(1);
            if own.fallbacks % 64 == 1 { crate::log!("mesh retention: fallback requests={}, own reserved bytes={}, requested bytes={}", own.fallbacks, own.reserved, own.requested); }
            return None;
        },
        None => {
            let p = allocate(kind, OWN_ROOM);
            if !plausible(p) || p >> 40 != 0 || !nm_is_writable(p.next_multiple_of(ONE_BLOCK), ONE_BLOCK) {
                own.refused += 1;
                own.fallbacks = own.fallbacks.saturating_add(1);
                crate::log!("mesh memory: no {} MB for a block of our own ({p:#x}); a place among the game's buffers instead (native_own_block)", OWN_ROOM >> 20);
                return None;
            }
            own.add(kind, p, OWN_ROOM);
            own.reserved = own.reserved.saturating_add(OWN_ROOM);
            crate::log!("mesh memory: {} MB at {p:#x}, blocks of our own now: {}", OWN_ROOM >> 20, own.blocks.len());
            own.fit(kind, len)?
        }
    };
    own.placements = own.placements.saturating_add(1);
    own.requested = own.requested.saturating_add(len);
    if own.placements % 64 == 1 {
        crate::log!("mesh retention: own reserved bytes={}, requested bytes={}, placements={}, fallback requests={}, retained object-copy bytes={}", own.reserved, own.requested, own.placements, own.fallbacks, RETAINED_COPY_BYTES.load(core::sync::atomic::Ordering::Relaxed));
    }
    crate::log!("mesh memory {at:#x}, {len} bytes: inside one 4 MB block, our own, {} KB into it", (at & (ONE_BLOCK - 1)) >> 10);
    Some(at)
}
// own-block end

// Session-owned copies. Render commands can outlive a component swap, so retain
// the backing objects for the process lifetime, like the runtime texture objects.
static RETAINED_COPY_BYTES: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
unsafe fn player_copy(src:usize,len:usize)->Option<usize>{
    if !plausible(src)||!nm_is_readable(src,len){return None;}
    let dst=alloc::vec![0u128;(len+15)/16].leak().as_mut_ptr() as usize;
    core::ptr::copy_nonoverlapping(src as *const u8,dst as *mut u8,len);
    RETAINED_COPY_BYTES.fetch_add(((len+15)/16)*16, core::sync::atomic::Ordering::Relaxed);
    Some(dst)
}
unsafe fn player_mesh(drw:usize,model:usize,gd:&GeometryDesc,vcl:usize,built:&BuiltSoaVb,md:&[u8],hdr:u64)->Option<(usize,usize,usize)>{
    let link=|p:usize,off:usize,len:usize|->Option<usize>{
        let child=player_copy(rd_chk::<usize>(p+off)?,len)?;
        wr::<usize>(p+off,child);Some(child)
    };
    let dst=player_copy(drw,0x100)?;
    let lod=link(dst,nm::DRAWABLE_LODS,0x20)?;
    let models=link(lod,nm::LOD_MODELS,8)?;
    if rd::<usize>(models)!=model{return None;}
    let m=link(models,0,0x60)?;
    let geoms=link(m,nm::MODEL_GEOMS,8)?;
    let geom=link(geoms,0,0x80)?;
    let vb=link(geom,nm::GEOM_VB,0x60)?;
    if rd::<usize>(vb+nm::VB_CHANNEL_LAYOUT)!=vcl{return None;}
    let layout=link(vb,nm::VB_CHANNEL_LAYOUT,0x140)?;
    let mesh=link(geom,nm::GEOM_MESHLET,0x30)?;
    let n=rd::<u16>(m+nm::MODEL_MATRIX_COUNT) as usize;
    if n==0||n>512{return None;}
    link(m,MODEL_BONE_PALETTE,n*4)?;
    wr::<u16>(lod+nm::LOD_COUNT,1);
    wr::<u16>(m+nm::MODEL_GEOM_COUNT,1);
    for ch in 0..52 {
        if built.channel_offsets[ch]!=0 {wr::<u32>(layout+nm::VCL_OFFSETS+4*ch,built.channel_offsets[ch]);}
    }
    wr::<u32>(layout+nm::VCL_VERT_COUNT,(built.vert_count<<10)|(rd::<u32>(vcl+nm::VCL_VERT_COUNT)&1023));
    crate::log!("Private mesh allocating {} and {} bytes",built.bytes.len(),md.len());
    // Keep both private resources at their full original lengths and use the
    // matching placed view shapes. Only touch records owned by these new buffers.
    let make=|template:usize,data:&[u8]|->Option<usize>{
        let first=rd::<u32>(template+nm::SGA_BUF_ELEM_COUNT) as usize*4;
        let len=if NATIVE_FULL_DETAIL.load(core::sync::atomic::Ordering::Relaxed) {first.max(data.len().next_multiple_of(4))} else {first};
        if len<data.len() || len>4*1024*1024 {return None;}
        let mut bytes=alloc::vec![0u8;len];
        bytes[..data.len()].copy_from_slice(data);
        let backing=create_sga_buffer_from_template(template,&bytes,4)?;
        // The ray tracing builder reads packed index headers on the CPU.
        // A dynamic SGA buffer is GPU-owned on this runtime. Keep a private,
        // immutable title allocation for the index data so both sides see it.
        let obj=if rd::<usize>(template+nm::SGA_BUF_D3D_RES)==0 || template==gd.vb {
            // xmem_alloc_gpu_memory from this build's larp-game layout.
            // The write-combined allocation and its private view live for this session.
            type Allocate=unsafe extern "system" fn(u64,u64,u64,u64)->usize;
            let allocate:Allocate=core::mem::transmute(game_addr(0x0247_4690));
            let flags=rd::<u16>(template+nm::SGA_BUF_TYPE_FMT) as u64;
            let mut data_ptr=own_block_place(&|kind,size|allocate(kind.0,kind.1,size as u64,256),((flags>>3)&3,flags&3),len).unwrap_or(0);
            for attempt in 1..=ONE_BLOCK_TRIES {
                if data_ptr!=0 {break;}
                // The last try asks for twice the room: there is always a place inside it.
                let room=if attempt==ONE_BLOCK_TRIES {2*(len+ONE_BLOCK_PAD)+256} else {len};
                let p=allocate((flags>>3)&3,flags&3,room as u64,256);
                if !plausible(p) || p>>40!=0 {return None;}
                if let Some(at)=one_block_start(p,room,len) {
                    crate::log!("mesh memory {at:#x}, {len} bytes: inside one 4 MB block, {} KB before its end (try {attempt})",(ONE_BLOCK-(at&(ONE_BLOCK-1))-len)>>10);
                    data_ptr=at;break;
                }
                crate::log!("mesh memory {p:#x}, {len} bytes: lies across a 4 MB line, not used (try {attempt})");
            }
            if data_ptr==0 {crate::log!("mesh memory: no place inside one 4 MB block; swap refused");return None;}
            if !nm_is_writable(data_ptr,len){return None;}
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), data_ptr as *mut u8,len);
            let copy=player_copy(template,0x40)?;
            let view=player_copy(rd::<usize>(template+nm::SGA_BUF_VIEW),0x20)?;
            let owned=rd::<usize>(backing+nm::SGA_BUF_VIEW);
            let record=rd_chk::<usize>(owned+0x18)?;
            wr::<usize>(view+8,copy);
            wr::<usize>(view+0x18,record);
            wr::<usize>(copy+nm::SGA_BUF_VIEW,view);
            wr::<usize>(copy+nm::SGA_BUF_D3D_RES,0);wr::<usize>(copy+nm::SGA_BUF_CPU_PTR,data_ptr);
            wr::<usize>(copy+nm::SGA_BUF_GPU_ADDR,data_ptr);
            if len!=first {
                wr::<u32>(copy+nm::SGA_BUF_ELEM_COUNT,(len/4) as u32);
                crate::log!("full detail: buffer of {len} bytes, the original's has {first}");
            }
            crate::log!("Holo private title buffer {len} bytes, private CPU/GPU address {data_ptr:#x}");
            copy
        } else {backing};
        let rec=|buffer:usize|->Option<usize>{
            let view=rd_chk::<usize>(buffer+nm::SGA_BUF_VIEW)?;
            if rd_chk::<usize>(view+8)!=Some(buffer){return None;}
            let addr=rd_chk::<usize>(view+0x18)?;
            if rd_chk::<[u8;4]>(addr)!=Some(*b"vVIE"){return None;}
            Some(addr)
        };
        let from=rec(template)?;
        let to=rec(obj)?;
        let gpu=rd::<usize>(obj+nm::SGA_BUF_GPU_ADDR);
        let mut desc=rd_chk::<[u32;8]>(from)?;
        let mask=(1usize<<40)-1;
        let before=(desc[1] as usize)|(((desc[2]&255) as usize)<<32);
        if before!=rd::<usize>(template+nm::SGA_BUF_GPU_ADDR) || desc[2]>>30!=2 || gpu>mask || to==from || !nm_is_writable(to,32) {return None;}
        desc[1]=gpu as u32;
        desc[2]=(desc[2]&!255)|((gpu>>32) as u32);
        crate::log!("mesh log: record {to:x} was {:x?}, original's {desc:x?}; no prepared slot of the original's (ownslot)",rd_chk::<[u32;8]>(to));
        for w in &mut desc[3..8] {*w=0;}
        let (len,first)=(rd::<u32>(obj+nm::SGA_BUF_ELEM_COUNT) as usize*4,rd::<u32>(template+nm::SGA_BUF_ELEM_COUNT) as usize*4);
        if len!=first {
            // The original's number says "first bytes". Ours has to say "len bytes", or the card reads zeros behind the original's end.
            let Some(ours)=view_number(template,gpu,len) else {crate::log!("full detail: no view of {len} bytes; swap refused");return None;};
            // Once a session: the same way with the original's length has to give the original's number.
            static ASKED:core::sync::atomic::AtomicU32=core::sync::atomic::AtomicU32::new(0);
            if ASKED.fetch_add(1,core::sync::atomic::Ordering::Relaxed)<2 {
                let same=view_number(template,gpu,first).unwrap_or(0);
                crate::log!("full detail: view check: {first} bytes give {same:x}, the original's is {:x} ({})",desc[2],if same==desc[2] {"the same"} else {"NOT the same"});
            }
            crate::log!("full detail: view of {len} bytes is {ours:x}, the original's of {first} bytes was {:x}",desc[2]);
            desc[2]=ours;
        }
        wr::<[u32;8]>(to,desc);
        let _=gpu_refresh(to,32);
        Some(obj)
    };
    let v=make(gd.vb,&built.bytes)?;
    let b=make(gd.meshlet_buf,md)?;
    for obj in [v,b]{
        let gpu=rd::<usize>(obj+nm::SGA_BUF_GPU_ADDR);
        let view=rd::<usize>(obj+nm::SGA_BUF_VIEW);
        let record=rd_chk::<usize>(view+0x18).unwrap_or(0);
        let desc=rd_chk::<[u32;8]>(record).unwrap_or_default();
        crate::log!("Holo local GPU {obj:x} gpu={gpu:x} record={record:x} {desc:x?}");
    }
    for off in [nm::VB_GPU_ADDR,nm::VB_D3D_RES,nm::VB_VIEW,nm::VB_GPU_VA]{
        wr::<usize>(vb+off,rd::<usize>(v+off));
    }
    // The points' buffer object of the geometry: the same length as the buffer behind it.
    wr::<u32>(vb+nm::VB_VERT_COUNT,rd::<u32>(v+nm::SGA_BUF_ELEM_COUNT));
    for (buf,bytes) in [(v,built.bytes.as_slice()),(b,md)] {
        let cpu=rd::<usize>(buf+nm::SGA_BUF_CPU_PTR);
        let gpu=rd::<usize>(buf+nm::SGA_BUF_GPU_ADDR);
        if !nm_is_readable(cpu,bytes.len()) || core::slice::from_raw_parts(cpu as *const u8,bytes.len())!=bytes {return None;}
        let _=gpu_refresh(gpu,bytes.len());
    }
    wr::<usize>(mesh+nm::MD_BUFFER,b);
    wr::<u64>(mesh+nm::MD_HEADER,hdr);
    crate::log!("Private mesh ready {drw:#x} -> {dst:#x} vb={v:#x} md={b:#x}");
    Some((dst,m,v))
}

impl HostPatch {
    fn live(&self) -> bool {
        if let Some((_,drw))=self.private_entry {
            return rd_chk::<usize>(self.drawable+nm::DRAWABLE_LODS)==Some(self.lod0)
                && rd_chk::<usize>(drw+nm::DRAWABLE_LODS).is_some_and(plausible);
        }
        let ok = |a: usize, n: usize| nm_is_readable(a, n);
        ok(self.meshlet_data + nm::MD_HEADER, 8)
            && unsafe { rd::<u64>(self.meshlet_data + nm::MD_HEADER) } == self.installed_header
            && ok(self.vb_cpu, 64)
            && unsafe { core::slice::from_raw_parts(self.vb_cpu as *const u8, 64) } == &self.installed_vb_head[..]
    }

    fn restore(&self) {
        if self.private_entry.is_some(){return;}
        if !self.live() {
            crate::dlog!("native_mesh: host at {:#x} no longer holds our mesh; not restoring", self.vb_cpu);
            return;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(self.vb_backup.as_ptr(), self.vb_cpu as *mut u8, self.vb_backup.len());
            core::ptr::copy_nonoverlapping(self.md_backup.as_ptr(), self.md_cpu as *mut u8, self.md_backup.len());
            for ch in 0..52 {
                wr::<u32>(self.vcl + nm::VCL_OFFSETS + ch * 4, self.vcl_offsets[ch]);
            }
            wr::<u32>(self.vcl + nm::VCL_VERT_COUNT, self.vcl_count);
            wr::<u64>(self.meshlet_data + nm::MD_HEADER, self.md_header);
            if plausible(self.model) && self.orig_geom_count > 1 {
                wr::<u16>(self.model + nm::MODEL_GEOM_COUNT, self.orig_geom_count);
            }
            if plausible(self.lod0) && self.orig_lod_count > 1 {
                wr::<u16>(self.lod0 + nm::LOD_COUNT, self.orig_lod_count);
            }
        }
        self.refresh();
    }

    /// Pushes this host's rewritten buffers to the GPU's copies ([`gpu_refresh`]).
    fn refresh(&self) -> (Option<u64>, Option<u64>) {
        let vb = gpu_refresh(self.vb_cpu, self.vb_backup.len());
        let md = gpu_refresh(self.md_gpu, self.md_backup.len());
        // The meshlet buffer's GPU address is a piece of streamed memory: its bytes go up again
        // when its system (CPU) copy is announced.
        let _ = gpu_refresh(self.md_cpu, self.md_backup.len());
        (vb, md)
    }
}

#[derive(Clone, Debug)]
struct SavedVbFull {
    vb: usize,
    vcl: usize,
    orig_elem_count: u32,
    orig_cpu_ptr: usize,
    orig_d3d_res: usize,
    orig_view: usize,
    orig_gpu_va: usize,
    orig_vcl_offsets: [u32; 52],
    orig_vcl_vert_count: u32,
}

/// Active native RAGE9 `.glb` mesh swap on a live ped. Restores every patched buffer,
/// component visibility flag, LOD pointer, model geometry count, and shader texture cleanly
/// on [`NativePedMeshSwap::restore`].
pub struct NativePedMeshSwap {
    avatar_weather: AvatarWeather,
    adaptive_secondary:bool, adaptive_last:u64,
    pub si_gp_stamp: Option<(u64,u32)>,
    si_gp_expression: [Option<f32>;5],
    env_air: envwind_next::Air,
    wind_clock: crate::fur_coat::WindClock,
    env_exposure: envwind_next::SensorCache,
    exposure_log_at: [Option<u64>; 5],
    palette_sweep_wait: u8,
    remaps:Vec<(Vec<u16>,Vec<u16>)>,
    coat_places: Vec<crate::fur_coat::Place>, // where the body parts hang, for the fur coat
    /// Extra drawables hidden by bucket mask (render-data paths): (drawable, original masks).
    hidden_drawables: Vec<(usize, [u32; 4])>,
    /// Components whose geometries were silenced (meshlet header count 0): (MeshletData, header).
    killed: Vec<(usize, u64)>,
    /// Multi-part installs: one in-place patch per host component.
    parts: Vec<HostPatch>,
    /// Cached palette maps rewritten for our palette: (address, original u16 entries).
    palmap_backup: Vec<(usize, Vec<u16>)>,
    /// Exact-bone palettes written in place: (palette array, original bone ids).
    exact_restore: Vec<(usize, Vec<u32>)>,
    /// What those exact palettes and their cached maps must hold, re-asserted by `keep_hidden`
    /// (the game rebuilds them when it resets the outfit): (u16 maps, u32 id arrays).
    exact_keep: (Vec<(usize, Vec<u16>)>, Vec<(usize, Vec<u32>)>),
    /// (direct drawable, original bucket masks) when `NATIVE_HIDE_DIRECT` hid it.
    direct_backup: Option<(usize, [u32; 4])>,
    /// Our bone-ID palette installed on the host model (kept alive while patched).
    own_palette: Option<Vec<u32>>,
    /// Original host palette as skeleton bone indices (for finding per-ped cached palette maps).
    pub orig_pal_u16: Vec<u16>,
    /// Installed `own_palette` as skeleton bone indices (written into each ped's cached palette map).
    pub own_pal_u16: Vec<u16>,
    /// In-place mode: (vb cpu, original vb bytes, meshlet cpu, original meshlet bytes).
    in_place_backup: Option<(usize, Vec<u8>, usize, Vec<u8>)>,
    orig_palette_ptr: usize,
    orig_matrix_count: u16,
    pub ped_ptr: usize,
    /// Components that host the mesh (multi-part installs); every other component is hidden.
    pub hosts: Vec<usize>,
    pub host_comp_idx: usize,
    pub host_drw: usize,
    pub host_sgs: Vec<usize>,
    comp_guard: PedComponentGuard,
    saved_lods: Vec<SavedCompLods>,
    /// 12-31: our parts use the near bone list at every detail level (`one_list`); what was there before.
    lists: Option<OneList>,
    model: usize,
    orig_model_geom_count: u16,
    saved_vb: SavedVbFull,
    meshlet_data: usize,
    orig_md_buf: usize,
    orig_md_header: u64,
    #[allow(dead_code)]
    new_vb_sga_buf: usize,
    #[allow(dead_code)]
    new_md_sga_buf: usize,
    pending_tex: Option<RuntimeTexture>,
    /// Flat normal map and neutral specular map replacing the host's (skin/cloth detail).
    pending_aux: [Option<RuntimeTexture>; 2],
    fur_normal: Option<RuntimeTexture>,
    /// The live skin test showing on this avatar (0 = normal).
    live_test: u32,
    /// Gets the per-part cavity map (Muspo's atlas only).
    cavity: bool,
    /// Real glow: `<model>_e.tex` and what has been built from it.
    glow_path: String,
    glow: Option<alloc::boxed::Box<Glow>>,
    tex_bound: bool,
    // Only sample local outfit color slots. Do not modify shared texture descriptors.
    color_checks: Vec<(usize,usize,usize,u32,u16,usize)>,
    color_wait: u8,
    color_poll: u8,
    color_index: usize,
    tex_backup: ShaderTextureBackup,
    /// Skin colour views (texture, view record, original 32 bytes) that show our texture.
    view_swaps: Vec<(usize, usize, [u8; VIEW_LEN])>,
    /// Jason's own detail textures pointed at the game's flat defaults: (texture, view, old, new).
    neutral_swaps: Vec<(usize, usize, [u8; VIEW_LEN], [u8; VIEW_LEN])>,
    /// Our texture's view record bytes.
    our_view: Option<[u8; VIEW_LEN]>,
    /// Times [`keep_hidden`](Self::keep_hidden) found the original shown again.
    reasserts: u32,
    /// The ped entity (its outfit rows name the textures each piece is really drawn with).
    entity: usize,
}

/// The rows of what `entity` (a ped) wears: entity+0x28 -> D; D+0x300 and D+0x5C0 each point at
/// a list whose rows (0x80 bytes, from +0x68) begin with eight bytes of ones; +0x18 is the
/// piece's colour picture (appearance_menu research notes).
pub fn outfit_rows(entity: usize) -> Vec<usize> {
    let ok = |a: usize, n: usize| plausible(a) && nm_is_readable(a, n);
    let mut out = Vec::new();
    if !ok(entity, 0x30) {
        return out;
    }
    let d = unsafe { rd::<usize>(entity + 0x28) };
    if !ok(d, 0x5C8) {
        return out;
    }
    for list in [0x300usize, 0x5C0] {
        let first = unsafe { rd::<usize>(d + list) };
        if !plausible(first) {
            continue;
        }
        for k in 0..64 {
            let row = first + 0x68 + 0x80 * k;
            if !ok(row, 0x80) || unsafe { rd::<u64>(row) } != u64::MAX || unsafe { rd::<u64>(row + 0x18) } == 0 {
                break;
            }
            out.push(row);
        }
    }
    out
}

/// The texture a streamed handle (bit 63 set) names: its bytes 6-7 are the texture's number in
/// the game's list of streamed textures (16-byte entries).
pub fn streamed_texture(handle: u64) -> Option<usize> {
    const STREAMED_LIST: u32 = 0x09C3_E108;
    let ok = |a: usize, n: usize| plausible(a) && nm_is_readable(a, n);
    if handle >> 63 == 0 {
        return None;
    }
    let at = (handle & !(1u64 << 63)) as usize;
    let list_at = game_addr(STREAMED_LIST);
    if !ok(at, 8) || !ok(list_at, 8) {
        return None;
    }
    let number = unsafe { rd::<u16>(at + 6) } as usize;
    let list = unsafe { rd::<usize>(list_at) };
    if number == 0 || !plausible(list) {
        return None;
    }
    let entry = list + number * 16;
    if !ok(entry, 8) {
        return None;
    }
    let tex = unsafe { rd::<usize>(entry) };
    ok(tex, 0x80).then_some(tex)
}

/// A texture view record as the GPU reads it ("vVIE", 32 bytes).
pub const VIEW_LEN: usize = 32;
/// Skin and outfit shaders take their colour from this texture variable; `DiffuseTex` there only
/// holds a placeholder (appearance_menu research notes).
pub const HASH_MATERIAL_COLOR: u32 = 0xCDB6_A6B5;

/// The view record behind `p`: `p` itself if it is one, else `p` as a texture object
/// (link at +0x50: link+8 = texture, link+0x18 = view) or as a link. Returns (texture, view).
pub fn view_record(p: usize) -> Option<(usize, usize)> {
    let ok = |a: usize, n: usize| plausible(a) && nm_is_readable(a, n);
    let is_view = |a: usize| ok(a, VIEW_LEN) && unsafe { rd::<[u8; 4]>(a) } == *b"vVIE";
    if !ok(p, 0x80) {
        return None;
    }
    if is_view(p) {
        return Some((0, p));
    }
    // A texture object.
    let link = p + 0x50;
    if ok(link, 0x20) && unsafe { rd::<usize>(link + 8) } == p {
        let v = unsafe { rd::<usize>(link + 0x18) };
        if is_view(v) {
            return Some((p, v));
        }
    }
    // A link.
    let t = unsafe { rd::<usize>(p + 8) };
    let v = unsafe { rd::<usize>(p + 0x18) };
    if ok(t, 0x80) && t + 0x50 == p && is_view(v) {
        return Some((t, v));
    }
    None
}

/// Offset of the `u32` bone-ID palette pointer in `grmModel` (sorted ascending, length
/// `MODEL_MATRIX_COUNT`); skinned vertex indices index into this palette.
pub const MODEL_BONE_PALETTE: usize = 0x28;

/// Returns the palette (bone IDs) of `model`.
pub fn model_palette(model: usize) -> Vec<u32> {
    let (Some(pal), Some(cnt)) = (rd_chk::<usize>(model + MODEL_BONE_PALETTE), rd_chk::<u16>(model + nm::MODEL_MATRIX_COUNT)) else {
        return Vec::new();
    };
    let cnt = cnt as usize;
    if !plausible(pal) || cnt == 0 || cnt > 1024 || !nm_is_readable(pal, cnt * 4) {
        return Vec::new();
    }
    (0..cnt).map(|k| unsafe { rd::<u32>(pal + k * 4) }).collect()
}

/// Returns the bone-palette length of `drw`'s first LOD0 model (0 if unreadable).
pub fn drawable_palette_len(drw: usize) -> usize {
    // Checked reads: called on drawables that may have streamed out (freed) since the scan.
    let Some(lod0) = rd_chk::<usize>(drw + nm::DRAWABLE_LODS) else { return 0 };
    let Some(models) = rd_chk::<usize>(lod0 + nm::LOD_MODELS) else { return 0 };
    let Some(model) = rd_chk::<usize>(models) else { return 0 };
    let (Some(pal), Some(cnt)) = (rd_chk::<usize>(model + MODEL_BONE_PALETTE), rd_chk::<u16>(model + nm::MODEL_MATRIX_COUNT)) else {
        return 0;
    };
    let cnt = cnt as usize;
    if !plausible(pal) || cnt > 1024 {
        return 0;
    }
    cnt
}

/// Index of `bone_id` in `model`'s bone palette.
pub fn model_palette_index(model: usize, bone_id: u32) -> Option<usize> {
    model_palette(model).iter().position(|&b| b == bone_id)
}

/// Constant per-vertex visibility region written into our meshlet header (toml `native_region`;
/// `u32::MAX` = per-vertex from the first bone index, like the game's own meshes).
pub static NATIVE_REGION: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);

/// Test: keep the host's original meshlet buffer and header (toml `native_skip_md`).
pub static NATIVE_SKIP_MD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Hide the draw handler's own drawable (`dh + DH_DRAWABLE`) during swaps (toml `native_hide_direct`).
pub static NATIVE_HIDE_DIRECT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Forces the host component index (toml `native_host`).
pub static NATIVE_HOST: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);

/// Test: forces every vertex's palette index (toml `native_force_index`).
pub static NATIVE_FORCE_INDEX: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);

/// Render-data drawable paths hidden during swaps (toml `native_hide_drawables =
/// "0x150,0x158,0xa0+0xa8"`); unused slots are `(usize::MAX, _)`.
/// Why the last native swap install did not happen (empty after a success).
static LAST_INSTALL_NOTE: viper_rt::sys::Mutex<String> = viper_rt::sys::Mutex::new(String::new());

/// Why the last [`NativePedMeshSwap::install_multi`] / [`NativePedMeshSwap::install`] returned
/// `None`, or what it had to change to fit (empty when it went in unchanged).
pub fn last_install_note() -> String {
    LAST_INSTALL_NOTE.lock().clone()
}

fn set_install_note(note: String) {
    crate::log!("native_mesh: {note}");
    *LAST_INSTALL_NOTE.lock() = note;
}

/// Room in a host geometry's existing buffers: (vertex buffer bytes, meshlet buffer bytes,
/// meshlet buffer CPU pointer).
fn host_buffer_room(vcl: usize, gd: &GeometryDesc) -> (usize, usize, usize) {
    let n0 = (unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10) as usize;
    let mut vb_len = 128usize;
    for ch in 0..52usize {
        if (gd.attr_mask & (1u64 << ch)) != 0 {
            let off = unsafe { rd::<u32>(vcl + nm::VCL_OFFSETS + ch * 4) } as usize;
            let st = unsafe { rd::<u8>(vcl + nm::VCL_STRIDES + ch) } as usize;
            vb_len = vb_len.max(off + st * n0);
        }
    }
    let md_cpu = unsafe { rd::<usize>(gd.meshlet_buf + nm::SGA_BUF_CPU_PTR) };
    let md_len = unsafe { rd::<u32>(gd.meshlet_buf + nm::SGA_BUF_ELEM_COUNT) } as usize * 4;
    (vb_len, md_len, md_cpu)
}

/// Vertex buffer bytes one vertex takes in `tpl`'s layout.
fn vb_bytes_per_vertex(tpl: &SoaTemplate) -> f32 {
    let built = |n: usize| {
        let vs: Vec<[f32; 3]> = (0..n).map(|i| [i as f32 * 0.001, 0.0, 0.0]).collect();
        build_native_vb(
            tpl,
            &vs,
            &alloc::vec![[0.0, 0.0, 1.0]; n],
            &alloc::vec![[0.0, 0.0]; n],
            &alloc::vec![[255; 4]; n],
            &alloc::vec![[0; 4]; n],
            &alloc::vec![[1.0, 0.0, 0.0, 0.0]; n],
        )
        .map(|b| b.bytes.len())
    };
    match (built(256), built(512)) {
        (Some(a), Some(b)) if b > a => (b - a) as f32 / 256.0,
        _ => 100.0,
    }
}

/// Palette cost from which a host's bones are unrelated to a joint (no ancestor or descendant of
/// its bone): vertices put there would follow some other bone.
const UNRELATED_COST: f32 = 50.0;

/// Splits triangle groups (`groups`: triangles per group, `group_cost[g][h]`: worst palette cost
/// of group `g` on host `h`) over hosts with triangle `budget`s. The groups with the fewest
/// related hosts (cost below [`UNRELATED_COST`]) go first, bigger ones first among equals. A
/// group goes whole to its cheapest related host with room, else is split over its related hosts
/// (cheapest first), and only what they can't hold spills to unrelated ones. Returns the host of
/// each triangle, or `None` if they don't fit at all.
fn assign_groups(groups: &[Vec<usize>], group_cost: &[Vec<f32>], budget: &[usize], tri_count: usize) -> Option<Vec<usize>> {
    let hosts = budget.len();
    let mut left: Vec<usize> = budget.to_vec();
    let mut tri_host = alloc::vec![usize::MAX; tri_count];
    let related = |g: usize, h: usize| budget[h] > 0 && group_cost[g][h] < UNRELATED_COST;
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by_key(|&g| ((0..hosts).filter(|&h| related(g, h)).count(), usize::MAX - groups[g].len()));
    for g in order {
        let tris = &groups[g];
        let mut by_cost: Vec<usize> = (0..hosts).filter(|&h| budget[h] > 0).collect();
        by_cost.sort_by(|&a, &b| {
            group_cost[g][a]
                .partial_cmp(&group_cost[g][b])
                .unwrap_or(core::cmp::Ordering::Equal)
                .then(left[b].cmp(&left[a]))
        });
        let good: Vec<usize> = by_cost.iter().copied().filter(|&h| related(g, h)).collect();
        let plan: Vec<usize> = match good.iter().copied().find(|&h| left[h] >= tris.len()) {
            Some(h) => alloc::vec![h],
            None => good.iter().copied().chain(by_cost.iter().copied().filter(|h| !good.contains(h))).collect(),
        };
        let mut i = 0;
        for h in plan {
            while i < tris.len() && left[h] > 0 {
                tri_host[tris[i]] = h;
                left[h] -= 1;
                i += 1;
            }
        }
        if i < tris.len() {
            return None;
        }
    }
    Some(tri_host)
}

pub static NATIVE_HIDE_PATHS: PathSlot = PathSlot::new();
/// Which outfit detail level [`NativePedMeshSwap::install_multi`] patches: the offset of the
/// drawable in a component entry (`COMP_DRW_HD`, `COMP_DRW_MID` or `COMP_DRW_LOW`).
/// Write vertex colours into channel 25 of MID installs (diagnostic).
pub static NATIVE_MID_CH25: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub static NATIVE_COMP_SLOT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(nm::COMP_DRW_HD);

/// A tiny lock-free holder for up to 8 render-data paths.
pub struct PathSlot(core::sync::atomic::AtomicUsize, core::cell::UnsafeCell<[(usize, usize); 8]>);
unsafe impl Sync for PathSlot {}
impl PathSlot {
    pub const fn new() -> Self {
        Self(core::sync::atomic::AtomicUsize::new(0), core::cell::UnsafeCell::new([(usize::MAX, usize::MAX); 8]))
    }
    /// Replaces the paths (called from the mod's frame thread only).
    pub fn set(&self, paths: &[(usize, usize)]) {
        let mut v = [(usize::MAX, usize::MAX); 8];
        for (i, p) in paths.iter().take(8).enumerate() {
            v[i] = *p;
        }
        unsafe { *self.1.get() = v };
        self.0.store(paths.len().min(8), core::sync::atomic::Ordering::Release);
    }
    pub fn lock_or_default(&self) -> &[(usize, usize); 8] {
        unsafe { &*self.1.get() }
    }
}

/// Bit mask of components whose geometries are silenced during swaps (toml `native_kill_comps`).
pub static NATIVE_KILL_MASK: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Outfit part that carries both arms whole (toml `native_arm_comp`); default: the part where forearms and hands are exact.
pub static NATIVE_ARM_COMP: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);
/// Parts (bit per outfit index) whose unused palette slots carry the exact bones its joints lack (toml `native_spare_slots`).
pub static NATIVE_SPARE_SLOTS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Pre-move vertices on fitted face-part slots by old rest * new rest^-1 (toml `native_slot_fix`).
pub static NATIVE_SLOT_FIX: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// The inverse pre-move (new * old^-1; toml `native_slot_fix_inv`).
pub static NATIVE_SLOT_FIX_INV: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Every part picks spare slots by the old bone's rest pose, like the face part (toml `native_fit_all`).
/// toml `native_spare_rest`: unfitted spare slots also get their rest-pose fix.
pub static NATIVE_SPARE_REST: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// toml `native_keep_palette`: re-assert the exact-bone palettes every keep-hidden pass.
pub static NATIVE_KEEP_PALETTE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// 12-19 round 14 (toml native_lod_slots): the private drawable and HD material also in the source
/// list's MID and LOW slots, so the game's per-frame copy draws Muspo at every distance.
pub static NATIVE_LOD_SLOTS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static LOD_ALIAS_WRITES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Round 16: the shader templates of a material (shader group), checked.
fn lod_sg_templates(sg: usize) -> Option<Vec<usize>> {
    if !plausible(sg) {
        return None;
    }
    let n = rd_chk::<u16>(sg + nm::SG_COUNT)? as usize;
    if n == 0 || n > MAX_GROUP_SHADERS {
        return None;
    }
    let arr = rd_chk::<usize>(sg + nm::SG_SHADERS).filter(|p| plausible(*p))?;
    let mut out = Vec::new();
    for i in 0..n {
        let sh = rd_chk::<usize>(arr + i * 8).filter(|p| plausible(*p))?;
        out.push(glow_true_template(sh, rd_chk::<usize>(sh + nm::SHADER_TEMPLATE).filter(|p| plausible(*p))?));
    }
    Some(out)
}

/// Round 16: the MID/LOW materials of a source entry that Muspo's mesh can be drawn with: still
/// the original ones, with the same shader templates as the entry's HD material.
fn lod_slot_sgs(s: &SavedCompLods) -> Vec<usize> {
    let mut out = Vec::new();
    if !s.source_list || s.private.is_none() {
        return out;
    }
    let e = s.entry_addr;
    let Some(hd) = rd_chk::<usize>(e + nm::COMP_SG_HD).and_then(lod_sg_templates) else { return out };
    for (g, og) in [(nm::COMP_SG_MID, s.orig_sg_mid), (nm::COMP_SG_LOW, s.orig_sg_low)] {
        if rd_chk::<usize>(e + g) == Some(og) && !out.contains(&og) && lod_sg_templates(og).as_ref() == Some(&hd) {
            out.push(og);
        }
    }
    out
}

/// Round 16: puts the private drawable into a source entry's MID and LOW slots (drawable only; the
/// slot keeps its own material), where the slot still holds the original drawable and a material
/// lod_slot_sgs accepts. Returns the number of writes.
fn lod_alias_source(s: &SavedCompLods) -> usize {
    let Some((_, dst)) = s.private else { return 0 };
    let e = s.entry_addr;
    if !nm_is_writable(e, 0x50) || rd_chk::<usize>(e + nm::COMP_DRW_HD) != Some(dst) {
        return 0;
    }
    let ok = lod_slot_sgs(s);
    let mut n = 0;
    let mut skipped = 0;
    for (d, g, od, og) in [
        (nm::COMP_DRW_MID, nm::COMP_SG_MID, s.orig_drw_mid, s.orig_sg_mid),
        (nm::COMP_DRW_LOW, nm::COMP_SG_LOW, s.orig_drw_low, s.orig_sg_low),
    ] {
        if rd_chk::<usize>(e + d) != Some(od) || od == dst {
            continue;
        }
        if !ok.contains(&og) || rd_chk::<usize>(e + g) != Some(og) {
            skipped += 1;
            continue;
        }
        // SAFETY: writable, checked above; only the original drawable is replaced.
        unsafe { wr::<usize>(e + d, if s.far != 0 { s.far } else { dst }) };
        n += 1;
    }
    static SKIP_LOGS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    if skipped > 0 && SKIP_LOGS.fetch_add(1, core::sync::atomic::Ordering::Relaxed) < 4 {
        crate::log!(
            "native_mesh: outfit source entry {e:#x}: {skipped} MID/LOW slot(s) left as they are: their material isn't like the HD one (HD {:x?}, MID {:x?}, LOW {:x?}) (native_lod_slots)",
            rd_chk::<usize>(e + nm::COMP_SG_HD).and_then(lod_sg_templates),
            lod_sg_templates(s.orig_sg_mid),
            lod_sg_templates(s.orig_sg_low)
        );
    }
    if n > 0 {
        let c = LOD_ALIAS_WRITES.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1;
        if c <= 4 || c % 300 == 0 {
            crate::log!("native_mesh: outfit source entry {e:#x}: Muspo's mesh in {n} more detail slot(s) (drawable {dst:#x}; each slot keeps its own material: {ok:x?}) (native_lod_slots, #{c})");
        }
    }
    n
}

/// Round 16: puts the original MID/LOW drawables back where the entry still holds ours.
fn lod_unalias_source(s: &SavedCompLods) {
    let Some((_, dst)) = s.private else { return };
    let e = s.entry_addr;
    if !nm_is_writable(e, 0x50) || rd_chk::<usize>(e + nm::COMP_DRW_HD) != Some(dst) {
        return;
    }
    let mut n = 0;
    for (d, od) in [(nm::COMP_DRW_MID, s.orig_drw_mid), (nm::COMP_DRW_LOW, s.orig_drw_low)] {
        let ours = if s.far != 0 { s.far } else { dst };
        if od != dst && od != ours && rd_chk::<usize>(e + d) == Some(ours) {
            // SAFETY: writable, checked above; the slot still holds our drawable.
            unsafe { wr::<usize>(e + d, od) };
            n += 1;
        }
    }
    if n > 0 {
        crate::log!("native_mesh: outfit source entry {e:#x}: original MID/LOW drawables put back ({n}) (native_lod_slots)");
    }
}
static PALETTE_REASSERTS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub static NATIVE_FIT_ALL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Spare slots taken from the start of the palette instead of the end (toml `native_spare_low`).
pub static NATIVE_SPARE_LOW: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Face part slots chosen by nearest old rest pose (toml `native_face_fit`).
pub static NATIVE_FACE_FIT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Exact neck/shoulder bones (spare slots) on the face part only (toml `native_spare_face`).
pub static NATIVE_SPARE_FACE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Which colour samplers get our view (bit 0 material colour, 1 0x12F4EBEB, 2 0x0814A7FC;
/// toml `native_color_mask`).
pub static NATIVE_COLOR_MASK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(7);
/// Shared detail samplers bound to the flat map per shader (bit 0 0x0CD27763, bit 1 0x7C0055B9;
/// toml `native_flat`).
pub static NATIVE_FLAT_MASK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Re-pose the mesh into the game's rest pose before skinning (toml `native_repose`).
pub static NATIVE_REPOSE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
fn libm_acos(x: f32) -> f32 {
    // acos via atan2(sqrt(1-x^2), x)
    let s = glb::sqrt_f32((1.0 - x * x).max(0.0));
    let mut a = (s / x.abs().max(1e-6)).min(1e6);
    // atan for a >= 0
    let inv = a > 1.0;
    if inv {
        a = 1.0 / a;
    }
    let t = a * (0.999866 + a * a * (-0.3302995 + a * a * (0.180141 + a * a * (-0.085133 + a * a * 0.0208351))));
    let t = if inv { core::f32::consts::FRAC_PI_2 - t } else { t };
    if x < 0.0 { core::f32::consts::PI - t } else { t }
}
/// Spare slots for every joint, arms and hands too (toml `native_spare_all`).
pub static NATIVE_SPARE_ALL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Parts (bit per outfit index) used only when nothing else has room (toml `native_avoid`).
pub static NATIVE_AVOID_MASK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// What channel 31 (float2, only on the head part) gets: 0 our UVs, 1 zeros, 2 ones, 3 halves, 4 (0,1). toml `native_ch31`.
pub static NATIVE_CH31_MODE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Outfit part that carries the face (and, with `native_head_all_body`, the whole head); toml `native_face_comp`.
pub static NATIVE_FACE_COMP: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);
/// The whole head (hair too) on the body part, not just the face (toml `native_head_all_body`).
pub static NATIVE_HEAD_ALL_BODY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Move vertices on a re-pointed slot by the old bone's rest offset (toml `native_slot_shift`).
pub static NATIVE_SLOT_SHIFT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Face part: follow the head part's own head bone when its palette has it (toml `native_face_same_bone`).
pub static NATIVE_FACE_SAME_BONE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// 12-19 round 15 (toml native_face_head_bone): after the face takes the hair's bone, move it to a
/// slot pointed at the real head bone when one rests on it (the hair bone may not animate far away).
pub static NATIVE_FACE_HEAD_BONE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Multi-part: helper-bone palette slots point at the real bones (toml `native_helper_slots`).
pub static NATIVE_HELPER_SLOTS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// Multi-part: forearm weights shared with the hand when no part has the forearm bone (toml `native_forearm_blend`).
pub static NATIVE_FOREARM_BLEND: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// Multi-part: every host palette gets the exact bones our joints need (toml `native_exact_bones`).
pub static NATIVE_EXACT_BONES: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Multi-part: each vertex follows its joints' offset to the game's bones (toml `native_retarget`).
pub static NATIVE_RETARGET: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Multi-part: only arm, hand and finger joints follow their offset to the game's bones; other
/// joints count as zero offset, so shoulders blend smoothly (toml `native_retarget_arms`).
pub static NATIVE_RETARGET_ARMS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

static SKELETON_DUMPED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Writes the character's rest skeleton (bind object space, metres) and the `.glb` fit to
/// `<game>\mods\lucia_skeleton.json`, once per session. Only reads game memory.
#[allow(clippy::too_many_arguments)]
fn dump_game_skeleton(
    skel: usize,
    binds: &[Option<[f32; 3]>],
    parents: &[Option<usize>],
    map: &GlbToBind,
    asset: &GlbAsset,
    gjoints: &[[f32; 3]],
    targets: &[Option<usize>],
    recognised: &[bool],
) {
    if SKELETON_DUMPED.swap(true, core::sync::atomic::Ordering::Relaxed) {
        return;
    }
    use alloc::string::String;
    use core::fmt::Write as _;
    let num = |x: f32| if x.is_finite() { alloc::format!("{x:.5}") } else { String::from("null") };
    let v3 = |v: [f32; 3]| alloc::format!("[{},{},{}]", num(v[0]), num(v[1]), num(v[2]));
    let v4 = |v: [f32; 4]| alloc::format!("[{},{},{},{}]", num(v[0]), num(v[1]), num(v[2]), num(v[3]));
    // Bind position -> .glb space (inverse of the fit; exact for its axis permutation).
    let to_glb = |b: [f32; 3]| {
        let mut g = [0.0f32; 3];
        for r in 0..3 {
            g[map.axis[r]] = (b[r] - map.t[r]) / (map.scale * map.sign[r]);
        }
        g
    };
    let rots = crate::bone_rig::bind_object_rotations(skel);
    let mut names: Vec<(String, u32)> = Vec::new();
    {
        use crate::glb::bones::*;
        for id in [
            SKEL_ROOT, SKEL_PELVIS, SKEL_SPINE0, SKEL_SPINE1, SKEL_SPINE2, SKEL_SPINE3, SKEL_SPINE4, SKEL_SPINE5,
            SKEL_NECK0, SKEL_NECK1, SKEL_NECK2, SKEL_NECK3, SKEL_HEAD,
            SKEL_L_CLAVICLE, SKEL_L_UPPER_ARM, SKEL_L_FOREARM, SKEL_L_HAND,
            SKEL_R_CLAVICLE, SKEL_R_UPPER_ARM, SKEL_R_FOREARM, SKEL_R_HAND,
            SKEL_L_THIGH, SKEL_L_CALF, SKEL_L_FOOT, SKEL_L_TOE0,
            SKEL_R_THIGH, SKEL_R_CALF, SKEL_R_FOOT, SKEL_R_TOE0,
        ] {
            if let Some(n) = crate::glb::body_bone_name(id) {
                names.push((String::from(n), id));
            }
        }
        for side in ["L", "R"] {
            for f in ["00", "01", "02", "03", "10", "11", "12", "13", "20", "21", "22", "23", "30", "31", "32", "33", "40", "41", "42", "43"] {
                let n = alloc::format!("SKEL_{side}_Finger{f}");
                let id = joaat_lower(&n);
                names.push((n, id));
            }
            for n in [
                alloc::format!("PH_{side}_Hand"), alloc::format!("IK_{side}_Hand"), alloc::format!("RB_{side}_ArmRoll"),
                alloc::format!("RB_{side}_ForeArmRoll"), alloc::format!("RB_{side}_ThighRoll"), alloc::format!("MH_{side}_Elbow"),
                alloc::format!("MH_{side}_Knee"), alloc::format!("PH_{side}_Foot"), alloc::format!("IK_{side}_Foot"),
            ] {
                let id = joaat_lower(&n);
                names.push((n, id));
            }
        }
        for n in ["IK_Head", "IK_Root", "RB_Neck_1", "FACIAL_facialRoot"] {
            names.push((String::from(n), joaat_lower(n)));
        }
    }
    let mut by_index: Vec<Option<(String, u32)>> = alloc::vec![None; binds.len()];
    let mut missing: Vec<String> = Vec::new();
    for (n, id) in names {
        match skeleton_bone_index(skel, id).map(|i| i as usize) {
            Some(i) if i < by_index.len() => by_index[i] = Some((n, id)),
            _ => missing.push(alloc::format!("\"{n}\"")),
        }
    }
    let mut s = String::from("{\n\"version\":1,\n");
    let _ = write!(
        s,
        "\"note\":\"bind = scale*sign[r]*glb[axis[r]] + t[r]; positions in metres; glb = game joint in Muspo.glb space\",\n\"map\":{{\"axis\":[{},{},{}],\"sign\":{},\"scale\":{},\"t\":{},\"err\":{}}},\n",
        map.axis[0], map.axis[1], map.axis[2], v3(map.sign), num(map.scale), v3(map.t), num(map.err)
    );
    s.push_str("\"game_bones\":[\n");
    let mut first = true;
    for i in 0..binds.len() {
        let Some(b) = binds[i] else { continue };
        let (name, id) = match &by_index[i] {
            Some((n, id)) => (alloc::format!("\"{n}\""), alloc::format!("{id}")),
            None => (String::from("null"), String::from("null")),
        };
        let parent = parents.get(i).copied().flatten().map(|p| alloc::format!("{p}")).unwrap_or_else(|| String::from("null"));
        let rot = rots.get(i).copied().flatten().map(v4).unwrap_or_else(|| String::from("null"));
        let _ = write!(
            s,
            "{}{{\"index\":{i},\"name\":{name},\"id\":{id},\"parent\":{parent},\"bind\":{},\"rot\":{rot},\"glb\":{}}}",
            if first { "" } else { ",\n" },
            v3(b),
            v3(to_glb(b))
        );
        first = false;
    }
    let _ = write!(s, "\n],\n\"missing\":[{}],\n\"glb_joints\":[\n", missing.join(","));
    for j in 0..asset.joint_names.len() {
        let g = gjoints.get(j).copied().unwrap_or([f32::NAN; 3]);
        let t = targets.get(j).copied().flatten();
        let off = t
            .and_then(|t| binds.get(t).copied().flatten())
            .map(|b| {
                let m = map.apply(g);
                v3([b[0] - m[0], b[1] - m[1], b[2] - m[2]])
            })
            .unwrap_or_else(|| String::from("null"));
        let name: String = asset.joint_names[j].chars().map(|c| if c == '"' || c == '\\' || (c as u32) < 32 { '_' } else { c }).collect();
        let _ = write!(
            s,
            "{}{{\"index\":{j},\"name\":\"{name}\",\"parent\":{},\"glb\":{},\"recognised\":{},\"game_index\":{},\"bind_offset\":{off}}}",
            if j == 0 { "" } else { ",\n" },
            asset.joint_parents.get(j).copied().flatten().map(|p| alloc::format!("{p}")).unwrap_or_else(|| String::from("null")),
            v3(g),
            recognised.get(j).copied().unwrap_or(false),
            t.map(|t| alloc::format!("{t}")).unwrap_or_else(|| String::from("null")),
        );
    }
    s.push_str("\n]}\n");
    let mut path = crate::files::game_folder();
    if path.is_empty() {
        return;
    }
    if !path.ends_with('\\') && !path.ends_with('/') {
        path.push('\\');
    }
    path.push_str("mods\\lucia_skeleton.json");
    let wide: Vec<u16> = path.encode_utf16().collect();
    let wp = viper_rt::sys::WidePath::join(&[&wide], "");
    let ok = viper_rt::sys::write_file_atomic(&wp, s.as_bytes());
    crate::log!("native_mesh: game skeleton ({} bones, {} named missing) written to {path} ok={ok}", binds.len(), missing.len());
}
/// Arm and hand joints moved from where the re-pose leaves them onto the game's joints, so the
/// arm bends at the game's elbow and wrist; replaces the aim and carry hand patches
/// (toml `native_fit_arms`, off unless set to true: tested 12-17, it raised Muspo's shoulders).
pub static NATIVE_FIT_ARMS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Give any model private copies of its outfit parts' meshes, like the old Muspo.glb's route
/// (toml `native_private`, off unless set to true).
pub static NATIVE_PRIVATE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Upper arms take a palette slot whose bone rests exactly on the real upper arm (<= 1 mm,
/// <= 0.5 deg) and point it at the real bone (toml `native_arm_helper`, off unless true).
pub static NATIVE_ARM_HELPER: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Normal [0] and surface [1] maps (width, height, RGBA8) from `<stem>_n.tex` / `<stem>_s.tex`,
/// set by the loader before each install and taken by it.
pub static NATIVE_AUX_TEX: viper_rt::sys::Mutex<[Option<(u32, u32, Vec<u8>)>; 2]> = viper_rt::sys::Mutex::new([None, None]);
/// Multi-part baked textures are linearised (sRGB -> linear) before upload (toml `native_linear_tex`).
pub static NATIVE_LINEAR_TEX: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
const SRGB_TO_LINEAR: [u8; 256] = [0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 10, 10, 10, 11, 11, 12, 12, 12, 13, 13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 17, 18, 18, 19, 19, 20, 20, 21, 22, 22, 23, 23, 24, 24, 25, 25, 26, 27, 27, 28, 29, 29, 30, 30, 31, 32, 32, 33, 34, 35, 35, 36, 37, 37, 38, 39, 40, 41, 41, 42, 43, 44, 45, 45, 46, 47, 48, 49, 50, 51, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 76, 77, 78, 79, 80, 81, 82, 84, 85, 86, 87, 88, 90, 91, 92, 93, 95, 96, 97, 99, 100, 101, 103, 104, 105, 107, 108, 109, 111, 112, 114, 115, 116, 118, 119, 121, 122, 124, 125, 127, 128, 130, 131, 133, 134, 136, 138, 139, 141, 142, 144, 146, 147, 149, 151, 152, 154, 156, 157, 159, 161, 163, 164, 166, 168, 170, 171, 173, 175, 177, 179, 181, 183, 184, 186, 188, 190, 192, 194, 196, 198, 200, 202, 204, 206, 208, 210, 212, 214, 216, 218, 220, 222, 224, 226, 229, 231, 233, 235, 237, 239, 242, 244, 246, 248, 250, 253, 255];
/// Bits 0-2: Jason's detail textures 0x50786037 / 0xF7589342 / 0x7190CD19 shown as the flat
/// default bump texture (toml `native_neutral`).
pub static NATIVE_NEUTRAL_MASK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0b111);
/// Bits 0-3: 0x0814A7FC / 0x50786037 / 0xF7589342 / 0x7190CD19. A host shader whose slot holds a
/// texture whose view we swapped to show our colour (e.g. a drawable's default group binding the
/// skin colour map there as a placeholder) has that slot's texture rebound to the flat map, so the
/// colour atlas is not sampled as normal / detail data (toml `native_shared_detail_flat`; 0 = off).
pub static NATIVE_SHARED_DETAIL_FLAT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Lower parts 12/13 (toml `native_lower_mirror`): 0 off, 1 log which channel each shader input
/// slot reads (torso vs part), 2 also point every slot at the channel the torso reads there.
pub static NATIVE_LOWER_MIRROR: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Keep the lower parts' drawables on the torso's shader group (toml `native_sticky_link`). Off,
/// the first moment the component entries look reset puts them back on their own cloth shader
/// for good.
/// toml `native_link_instance`: link the lower drawables to the torso's instance shader group.
pub static NATIVE_LINK_INSTANCE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub static NATIVE_STICKY_LINK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static STICKY_RELINKS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Lower parts 12/13 (toml `native_lower_fill`, a bit per channel number, e.g. 2^17+2^25+2^26):
/// colour-format channels filled with the torso's commonest value instead of the original
/// character's leftover per-vertex data. 0 = off (values are still logged).
pub static NATIVE_LOWER_FILL: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// Multi-part: the head (but its eyes) goes on a body part (toml `native_head_on_body`).
pub static NATIVE_HEAD_ON_BODY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// Bit mask of components allowed as multi-part hosts (toml `native_hosts = "7,6"`; 0 = any).
pub static NATIVE_HOSTS_MASK: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Use the multi-part install (toml `native_multi`, default on).
pub static NATIVE_MULTI: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// Extra shader texture variables (toml `native_extra_tex`, comma list of hashes) that get the
/// model's colour texture too: skin shaders sample detail layers (stubble, body hair) through
/// other variables, which would otherwise keep the original character's maps.
pub static NATIVE_EXTRA_TEX: [core::sync::atomic::AtomicU32; 16] = [const { core::sync::atomic::AtomicU32::new(0) }; 16];

/// Logs every texture variable of every shader in `sg` (name hash, semantic hash, slot).
pub fn log_group_textures(tag: &str, sg: usize) {
    if !plausible(sg) {
        return;
    }
    let sh_arr = unsafe { rd::<usize>(sg + nm::SG_SHADERS) };
    let sh_cnt = (unsafe { rd::<u16>(sg + nm::SG_COUNT) } as usize).min(MAX_GROUP_SHADERS);
    if !plausible(sh_arr) {
        return;
    }
    for si in 0..sh_cnt {
        let sh = unsafe { rd::<usize>(sh_arr + si * 8) };
        if !plausible(sh) {
            continue;
        }
        let tpl = unsafe { rd::<usize>(sh + nm::SHADER_TEMPLATE) };
        let eff = if plausible(tpl) { unsafe { rd::<usize>(tpl) } } else { 0 };
        if !plausible(eff) {
            continue;
        }
        let lcnt = unsafe { rd::<u8>(eff + nm::EFFECT_LOCAL_COUNT) } as usize;
        let locals = unsafe { rd::<usize>(eff + nm::EFFECT_LOCALS) };
        if !plausible(locals) {
            continue;
        }
        let mut line = String::new();
        let data = unsafe { rd::<usize>(sh + nm::SHADER_DATA) };
        for li in 0..lcnt {
            let lp = locals + li * 16;
            if unsafe { rd::<u8>(lp + 12) } == VAR_TYPE_TEXTURE {
                let name = unsafe { rd::<u32>(lp) };
                line.push_str(&alloc::format!(" {:08x}/{:08x}", name, unsafe { rd::<u32>(lp + 4) }));
                if si == 0 && plausible(data) {
                    let slot = unsafe { rd::<u16>(lp + 8) };
                    let view = instance_get_texture_view(data, slot);
                    let mut words = String::new();
                    if nm_is_readable(view, 0x80) {
                        for k in 0..32 {
                            words.push_str(&alloc::format!(" {:08x}", unsafe { rd::<u32>(view + k * 4) }));
                        }
                        // The view's first pointer-sized fields that point at readable memory: the
                        // texture object behind it, dumped too.
                        for k in 0..8 {
                            let p = unsafe { rd::<usize>(view + k * 8) };
                            if plausible(p) && nm_is_readable(p, 0x80) {
                                words.push_str(&alloc::format!(" | +{:#x}->{p:#x}:", k * 8));
                                for j in 0..32 {
                                    words.push_str(&alloc::format!(" {:08x}", unsafe { rd::<u32>(p + j * 4) }));
                                }
                            }
                        }
                    }
                    crate::log!("native_mesh: texview {tag} eff={eff:#x} {name:08x} slot={slot} view={view:#x}:{words}");
                }
            }
        }
        crate::log!("native_mesh: tex {tag} sg={sg:#x} shader[{si}] eff={eff:#x}:{line}");
    }
}

/// Minimal native swap (toml `native_minimal`): only the buffers are written; no texture binding,
/// LOD repointing or geometry-count change.
pub static NATIVE_MINIMAL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Whether native swaps hide the ped's other components (toml `native_hide_others`, default on).
pub static NATIVE_HIDE_OTHERS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// Whether native swaps overwrite the host's existing buffers in place (toml
/// `native_in_place`, default on) instead of allocating new ones.
pub static NATIVE_IN_PLACE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// Whether native swaps install their own bone palette on the host model (toml
/// `native_own_palette`, default on).
pub static NATIVE_OWN_PALETTE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// Reverses the automatic triangle-winding choice of native swaps (toml `native_flip_winding`).
pub static NATIVE_FLIP_WINDING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Picks the host component whose model palette best covers `targets` (skeleton bones of the
/// `.glb` joints), among components with a real skinned, meshlet-backed geometry. Returns
/// `(comp_idx, drw, model, geom, shader_groups, joint -> palette index)`.
fn choose_host_component(
    dh: usize,
    skel: usize,
    targets: &[Option<usize>],
    parents: &[Option<usize>],
    binds: &[Option<[f32; 3]>],
) -> Option<(usize, usize, usize, usize, Vec<usize>, Vec<u16>)> {
    let rd_ptr = *render_data_ptrs(dh).first()?;
    let comp_count = (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
    let entries_ptr = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
    if comp_count == 0 || !plausible(entries_ptr) {
        return None;
    }
    let mut best: Option<(f32, usize, usize, usize, usize, Vec<usize>, Vec<u16>)> = None;
    for i in 0..comp_count {
        let entry = entries_ptr + i * nm::COMP_ENTRY_STRIDE;
        let drw = unsafe { rd::<usize>(entry + nm::COMP_DRW_HD) };
        if !plausible(drw) {
            continue;
        }
        let lod0 = unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) };
        if !plausible(lod0) {
            continue;
        }
        let models = unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) };
        if !plausible(models) || unsafe { rd::<u16>(lod0 + nm::LOD_COUNT) } == 0 {
            continue;
        }
        let model = unsafe { rd::<usize>(models) };
        let geoms = unsafe { rd::<usize>(model + nm::MODEL_GEOMS) };
        if !plausible(model) || !plausible(geoms) {
            continue;
        }
        let geom = unsafe { rd::<usize>(geoms) };
        let Some(gd) = inspect_geometry(geom) else { continue };
        if !gd.has_meshlets() || !plausible(gd.vb) || !plausible(gd.vdecl) {
            continue;
        }
        let need = (1u64 << 0) | (1u64 << 16) | (1u64 << 20);
        if (gd.attr_mask & need) != need {
            continue;
        }
        let vcl = unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) };
        if !plausible(vcl) {
            continue;
        }
        let vcount = unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10;
        let st20 = unsafe { rd::<u8>(vcl + nm::VCL_STRIDES + 20) };
        let pos_stride = unsafe { rd::<u8>(vcl + nm::VCL_STRIDES) };
        if vcount < 1000 || pos_stride != 8 || (st20 != 16 && st20 != 4) {
            continue;
        }
        let pal = model_palette(model);
        if pal.is_empty() || (st20 == 4 && pal.len() > 256) {
            continue;
        }
        let (map, cost) = map_to_palette(skel, &pal, targets, parents, binds);
        {
            // Per-joint cost (debug): how well this palette covers each target bone.
            let mut line = String::new();
            for (j, t) in targets.iter().enumerate() {
                let (_, c) = map_to_palette(skel, &pal, core::slice::from_ref(t), parents, binds);
                let _ = core::fmt::Write::write_fmt(&mut line, format_args!("{j}:{c:.1} "));
            }
            crate::dlog!("native_mesh: joint costs comp[{i}] {line}");
        }
        let exact: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter(|(_, t)| t.is_some_and(|t| pal.iter().any(|&id| skeleton_bone_index(skel, id) == Some(t as i32))))
            .map(|(j, _)| j)
            .collect();
        crate::dlog!("native_mesh: host candidate comp[{i}] verts={vcount} palette={} st20={st20} cost={cost:.2} exact_joints={exact:?}", pal.len());
        let forced = NATIVE_HOST.load(core::sync::atomic::Ordering::Relaxed);
        let cost = if forced != u32::MAX { if i as u32 == forced { -1.0 } else { cost + 1.0e6 } } else { cost };
        if best.as_ref().is_none_or(|b| cost < b.0) {
            let mut sgs = Vec::new();
            for sg_off in [nm::COMP_SG_HD, nm::COMP_SG_MID, nm::COMP_SG_LOW] {
                let sgp = unsafe { rd::<usize>(entry + sg_off) };
                if plausible(sgp) && !sgs.contains(&sgp) {
                    sgs.push(sgp);
                }
            }
            let drw_sg = unsafe { rd::<usize>(drw + nm::DRAWABLE_SHADER_GROUP) };
            if plausible(drw_sg) && !sgs.contains(&drw_sg) {
                sgs.push(drw_sg);
            }
            best = Some((cost, i, drw, model, geom, sgs, map));
        }
    }
    best.map(|(_, i, drw, model, geom, sgs, map)| (i, drw, model, geom, sgs, map))
}

/// Picks the best host component `(comp_idx, drw, model, geom)` on `dh` for native `.glb`
/// swapping, preferring an active HD skinned component with `DiffuseTex` + `ch20` (`stride=16`).
fn find_best_host_component(dh: usize) -> Option<(usize, usize, usize, usize, Vec<usize>)> {
    let rds = render_data_ptrs(dh);
    let rd_ptr = *rds.first()?;
    let comp_count = (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
    let entries_ptr = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
    if comp_count == 0 || !plausible(entries_ptr) {
        return None;
    }

    let mut best: Option<(i32, usize, usize, usize, usize, Vec<usize>)> = None;

    for i in 0..comp_count {
        let entry = entries_ptr + i * nm::COMP_ENTRY_STRIDE;
        let drw_hd = unsafe { rd::<usize>(entry + nm::COMP_DRW_HD) };
        let drw_mid = unsafe { rd::<usize>(entry + nm::COMP_DRW_MID) };
        let drw_low = unsafe { rd::<usize>(entry + nm::COMP_DRW_LOW) };
        let drw = if plausible(drw_hd) {
            drw_hd
        } else if plausible(drw_mid) {
            drw_mid
        } else if plausible(drw_low) {
            drw_low
        } else {
            continue;
        };

        let lod0 = unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) };
        if !plausible(lod0) {
            continue;
        }
        let models = unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) };
        let mcnt = unsafe { rd::<u16>(lod0 + nm::LOD_COUNT) };
        if !plausible(models) || mcnt == 0 {
            continue;
        }
        let model = unsafe { rd::<usize>(models) };
        if !plausible(model) {
            continue;
        }
        let geoms = unsafe { rd::<usize>(model + nm::MODEL_GEOMS) };
        let gcnt = unsafe { rd::<u16>(model + nm::MODEL_GEOM_COUNT) };
        if !plausible(geoms) || gcnt == 0 {
            continue;
        }
        let geom = unsafe { rd::<usize>(geoms) };
        let Some(gd) = inspect_geometry(geom) else {
            continue;
        };
        if !gd.has_meshlets() || !plausible(gd.vb) || !plausible(gd.vdecl) {
            crate::dlog!("native_mesh: host skip comp[{i}] meshlets={} vb={:#x}", gd.meshlet_count, gd.vb);
            continue;
        }
        let vcl = unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) };
        if !plausible(vcl) {
            continue;
        }
        // Require ch0 (pos), ch16 (weights), ch20 (bone indices).
        if (gd.attr_mask & ((1u64 << 0) | (1u64 << 16) | (1u64 << 20)))
            != ((1u64 << 0) | (1u64 << 16) | (1u64 << 20))
        {
            continue;
        }

        let mut score = 0i32;
        if plausible(drw_hd) {
            score += 40;
        }
        // Prefer the component whose bone palette covers the body (pelvis, spine, limbs, head):
        // our vertices can only reference bones present in the host model's palette.
        let cover = [
            nm::BONE_PELVIS,
            nm::BONE_SPINE3,
            nm::BONE_HEAD,
            nm::BONE_L_THIGH,
            nm::BONE_R_THIGH,
            nm::BONE_L_UPPER_ARM,
            nm::BONE_R_UPPER_ARM,
        ];
        let covered = cover.iter().filter(|&&b| model_palette_index(model, b).is_some()).count();
        score += covered as i32 * 200;
        let vcount = unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10;
        if vcount < 1000 {
            continue;
        }
        let ch20_stride = unsafe { rd::<u8>(vcl + nm::VCL_STRIDES + 20) };
        if ch20_stride == 16 {
            score += 100; // Direct u32[4] bone indices -> supports all 884 crSkeleton bones!
        } else if ch20_stride == 8 {
            score += 60;
        }
        if (gd.attr_mask & (1u64 << 24)) != 0 {
            score += 30; // Has COLOR0 vertex color channel
        }
        if (gd.attr_mask & (1u64 << 28)) != 0 {
            score += 20; // Has UV0
        }
        if gcnt == 1 {
            score += 15;
        }

        // Collect shader groups for this component and check for DiffuseTex.
        let mut sgs = Vec::new();
        for sg_off in [nm::COMP_SG_HD, nm::COMP_SG_MID, nm::COMP_SG_LOW] {
            let s = unsafe { rd::<usize>(entry + sg_off) };
            if plausible(s) && !sgs.contains(&s) {
                sgs.push(s);
            }
        }
        let drw_sg = unsafe { rd::<usize>(drw + nm::DRAWABLE_SHADER_GROUP) };
        if plausible(drw_sg) && !sgs.contains(&drw_sg) {
            sgs.push(drw_sg);
        }

        let mut has_diffuse = false;
        for &sg in &sgs {
            let sh_arr = unsafe { rd::<usize>(sg + nm::SG_SHADERS) };
            let sh_cnt = (unsafe { rd::<u16>(sg + nm::SG_COUNT) } as usize).min(MAX_GROUP_SHADERS);
            if plausible(sh_arr) && sh_cnt > 0 {
                let sh0 = unsafe { rd::<usize>(sh_arr) };
                if shader_var_slot(sh0, nm::HASH_DIFFUSE_TEX, VAR_TYPE_TEXTURE).is_some() {
                    has_diffuse = true;
                    break;
                }
            }
        }
        if has_diffuse {
            score += 50;
        }

        crate::dlog!("native_mesh: host candidate comp[{i}] verts={vcount} covered={covered} score={score}");
        if best.as_ref().is_none_or(|b| score > b.0) {
            best = Some((score, i, drw, model, geom, sgs));
        }
    }

    best.map(|(_, i, drw, model, geom, sgs)| (i, drw, model, geom, sgs))
}

impl NativePedMeshSwap {
    /// Installs a native RAGE9 `.glb` mesh swap onto `ped`, hiding all other outfit components,
    /// replacing the host component's SoA vertex buffer & GPU meshlet buffer with newly allocated
    /// RAGE9 `sgaBuffer`s, and queuing the `.glb`'s albedo texture for `DiffuseTex`.
    pub fn install(
        g: &Game<'_>,
        ped: &Ped<'_>,
        asset: &GlbAsset,
        tex_name: &str,
        scale: f32,
        z_offset: f32,
        baked: Option<(u32, u32, &[u8])>,
    ) -> Option<Self> {
        let ped_ptr = ped.entity().live().ok()?;
        let dh = ped_draw_handler(ped);
        let skel = ped_skeleton(ped);
        if !plausible(dh) || !plausible(skel) {
            crate::dlog!("native_mesh: install aborted (dh={dh:#x} skel={skel:#x})");
            return None;
        }

        let _ = (scale, z_offset);
        let minimal = NATIVE_MINIMAL.load(core::sync::atomic::Ordering::Relaxed);
        // Skeleton bind pose, and the .glb joints matched to skeleton bones.
        let binds = crate::bone_rig::bind_object_positions(skel);
        let parents = crate::bone_rig::skeleton_parents(skel);
        let gjoints = glb_joint_positions(asset);
        let (joint_ids, recognised) = native_joint_ids(asset, skel);
        let targets: Vec<Option<usize>> = joint_ids
            .iter()
            .map(|id| id.and_then(|id| skeleton_bone_index(skel, id)).map(|i| i as usize))
            .collect();
        let pairs: Vec<([f32; 3], [f32; 3])> = targets
            .iter()
            .enumerate()
            .filter(|(j, _)| recognised[*j])
            .filter_map(|(j, t)| Some((*gjoints.get(j)?, binds.get((*t)?).copied().flatten()?)))
            .collect();
        let Some(map) = GlbToBind::fit(&pairs) else {
            crate::dlog!("native_mesh: install aborted (only {} joints matched)", pairs.len());
            return None;
        };
        if !map.scale.is_finite() || map.scale <= 0.0 || map.err > 0.65 {
            crate::log!(
                "native_mesh: install aborted: glb->bind bad fit scale={:.4} err={:.4}m",
                map.scale, map.err
            );
            return None;
        }
        crate::log!(
            "native_mesh: glb->bind scale={:.4} axis={:?} sign={:?} t=({:.3},{:.3},{:.3}) err={:.4}m mirrors={} joints={}",
            map.scale, map.axis, map.sign, map.t[0], map.t[1], map.t[2], map.err, map.mirrors(), pairs.len()
        );

        let (host_comp_idx, host_drw, model, geom, host_sgs, mut joint_pal) =
            choose_host_component(dh, skel, &targets, &parents, &binds)?;
        // Own palette: exactly the bones our joints use, sorted like the game's palettes.
        let own_palette = if NATIVE_OWN_PALETTE.load(core::sync::atomic::Ordering::Relaxed) {
            let ids: Vec<u32> = joint_ids
                .iter()
                .map(|id| id.filter(|&id| skeleton_bone_index(skel, id).is_some()).unwrap_or(nm::BONE_PELVIS))
                .collect();
            let mut pal = ids.clone();
            pal.sort_unstable();
            pal.dedup();
            joint_pal = ids.iter().map(|id| pal.iter().position(|p| p == id).unwrap_or(0) as u16).collect();
            Some(pal)
        } else {
            None
        };
        let gd = inspect_geometry(geom)?;
        let vcl = unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) };
        if !plausible(vcl) || !plausible(gd.meshlet_buf) {
            return None;
        }
        let tpl = unsafe { SoaTemplate::from_live(gd.vdecl, gd.vb)? };

        // Vertex-space positions/normals, per-vertex palette indices.
        let n = asset.positions.len();
        let vs: Vec<[f32; 3]> = asset.positions.iter().map(|&p| bind_to_vertex_space(map.apply(p))).collect();
        let nvs: Vec<[f32; 3]> = (0..n)
            .map(|i| bind_to_vertex_space(map.apply_dir(asset.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]))))
            .collect();
        let pidx: Vec<[u16; 4]> = (0..n)
            .map(|i| {
                let j = asset.joints.get(i).copied().unwrap_or([0; 4]);
                [0, 1, 2, 3].map(|k| joint_pal.get(j[k] as usize).copied().unwrap_or(0))
            })
            .collect();
        // Vertex colours -> palette texture: the ped shader colours from DiffuseTex, so every
        // distinct vertex colour (<= 256, 5-bit quantized) gets a texel of a 16x16 texture and the
        // vertex's UV points at that texel's centre.
        // A baked or caller-shared texture goes with the .glb's own UVs; only without one do the
        // UVs index a palette of its vertex colours.
        let palette = (baked.is_none() && !asset.colors.is_empty()).then(|| build_color_palette(&asset.colors));
        let uvs: Vec<[f32; 2]> = match palette.as_ref() {
            Some((_, slots)) => slots
                .iter()
                .map(|&k| [(k as f32 + 0.5) / 256.0, 0.5])
                .collect(),
            None => asset.uvs.clone(),
        };
        let force = NATIVE_FORCE_INDEX.load(core::sync::atomic::Ordering::Relaxed);
        let pidx: Vec<[u16; 4]> = if force != u32::MAX { alloc::vec![[force as u16; 4]; n] } else { pidx };
        // The ped shader stops at the first zero weight: sort influences by weight, descending.
        let mut pidx = pidx;
        let mut weights: Vec<[f32; 4]> = (0..n).map(|i| asset.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0])).collect();
        for i in 0..n {
            let mut order = [0usize, 1, 2, 3];
            order.sort_by(|&a, &b| weights[i][b].partial_cmp(&weights[i][a]).unwrap_or(core::cmp::Ordering::Equal));
            let (w, p) = (weights[i], pidx[i]);
            weights[i] = order.map(|k| w[k]);
            pidx[i] = order.map(|k| p[k]);
            if weights[i][0] <= 0.0 {
                weights[i] = [1.0, 0.0, 0.0, 0.0];
            }
        }
        let built_vb = build_native_vb(&tpl, &vs, &nvs, &uvs, &asset.colors, &pidx, &weights)?;

        // Meshlets over the vertex-space mesh; winding reversed when the mapping mirrors
        // (or when `NATIVE_FLIP_WINDING` asks for the opposite).
        let flip = map.mirrors() != NATIVE_FLIP_WINDING.load(core::sync::atomic::Ordering::Relaxed);
        let mut packed = asset.clone();
        packed.positions = vs.clone();
        if flip {
            for t in packed.indices.chunks_exact_mut(3) {
                t.swap(1, 2);
            }
        }
        sort_triangles_spatially(&packed.positions, &mut packed.indices);
        let pack = NativeMeshPack::from_glb(&packed, |_| 0);
        let (mut md_words, new_md_hdr) = build_rage_meshlet_buf(&pack)?;
        // Constant per-vertex region (bits 29+30 set, id in bits 17..28) so the clothing
        // visibility mask never culls our vertices.
        let region = NATIVE_REGION.load(core::sync::atomic::Ordering::Relaxed);
        if region != u32::MAX {
            md_words[0] = (md_words[0] & !(0x7FFE_0000)) | (3 << 29) | ((region & 0xFFF) << 17);
        }
        crate::dlog!(
            "native_mesh: region={region:#x} md_w0={:#010x}",
            md_words[0]
        );
        crate::dlog!(
            "native_mesh: host comp[{host_comp_idx}] palette={:?} flip={flip} verts={n} meshlets={}",
            joint_pal,
            pack.meshlets.len()
        );

        let md_bytes = unsafe {
            core::slice::from_raw_parts(md_words.as_ptr() as *const u8, md_words.len() * 4)
        };
        // In place: overwrite the host's existing vertex and meshlet buffers (the renderer keeps
        // the GPU addresses it set up at load, so repointed buffers are never read).
        let orig_vb_cpu = gd.vb_gpu_addr;
        let orig_vb_len = {
            let n0 = (unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10) as usize;
            let mut end = 128usize;
            for ch in 0..52usize {
                if (gd.attr_mask & (1u64 << ch)) != 0 {
                    let off = unsafe { rd::<u32>(vcl + nm::VCL_OFFSETS + ch * 4) } as usize;
                    let st = unsafe { rd::<u8>(vcl + nm::VCL_STRIDES + ch) } as usize;
                    end = end.max(off + st * n0);
                }
            }
            end
        };
        let orig_md_cpu = unsafe { rd::<usize>(gd.meshlet_buf + nm::SGA_BUF_CPU_PTR) };
        let orig_md_len = unsafe { rd::<u32>(gd.meshlet_buf + nm::SGA_BUF_ELEM_COUNT) } as usize * 4;
        // In place: keep the host's own channel offsets and GPU channel table (see `relayout`).
        let built_vb = if NATIVE_IN_PLACE.load(core::sync::atomic::Ordering::Relaxed) && plausible(orig_vb_cpu) {
            let orig = unsafe { core::slice::from_raw_parts(orig_vb_cpu as *const u8, orig_vb_len) };
            match tpl.relayout(&built_vb, orig) {
                Some(v) => v,
                None => {
                    crate::log!(
                        "native_mesh: install aborted: {} vertices, host comp[{host_comp_idx}] has room for {}",
                        built_vb.vert_count, tpl.orig_vert_count
                    );
                    return None;
                }
            }
        } else {
            built_vb
        };
        let in_place = NATIVE_IN_PLACE.load(core::sync::atomic::Ordering::Relaxed)
            && plausible(orig_vb_cpu)
            && plausible(orig_md_cpu)
            && built_vb.bytes.len() <= orig_vb_len
            && md_bytes.len() <= orig_md_len;
        crate::dlog!(
            "native_mesh: in_place={in_place} vb {} / {orig_vb_len} bytes, meshlets {} / {orig_md_len} bytes",
            built_vb.bytes.len(),
            md_bytes.len()
        );
        let (new_vb_sga_buf, new_md_sga_buf, in_place_backup) = if in_place {
            let vb_backup = unsafe { core::slice::from_raw_parts(orig_vb_cpu as *const u8, orig_vb_len) }.to_vec();
            let md_backup = unsafe { core::slice::from_raw_parts(orig_md_cpu as *const u8, orig_md_len) }.to_vec();
            (0usize, 0usize, Some((orig_vb_cpu, vb_backup, orig_md_cpu, md_backup)))
        } else {
            // Allocate native GPU sgaBuffers via RAGE9's sgaBuffer::Create.
            let v = unsafe { create_sga_buffer_from_template(gd.vb, &built_vb.bytes, 4)? };
            let m = unsafe { create_sga_buffer_from_template(gd.meshlet_buf, md_bytes, 4)? };
            (v, m, None)
        };

        // Hide all other ped components, keeping only our host component.
        let direct_backup = if NATIVE_HIDE_DIRECT.load(core::sync::atomic::Ordering::Relaxed) {
            let drw = unsafe { rd::<usize>(dh + nm::DH_DRAWABLE) };
            plausible(drw).then(|| {
                let orig = unsafe { rd::<[u32; 4]>(drw + nm::DRAWABLE_BUCKET_MASKS) };
                unsafe { wr::<[u32; 4]>(drw + nm::DRAWABLE_BUCKET_MASKS, [0; 4]) };
                crate::dlog!("native_mesh: hid direct drawable {drw:#x} buckets={:#x?}", orig);
                (drw, orig)
            })
        } else {
            None
        };
        let comp_guard = if NATIVE_HIDE_OTHERS.load(core::sync::atomic::Ordering::Relaxed) {
            hide_ped_components(ped, Some(host_comp_idx))?
        } else {
            PedComponentGuard { draw_handler: dh, keep_index: Some(host_comp_idx), backups: Vec::new() }
        };

        // Point MID and LOW LODs of the host component to our swapped HD drawable so zooming out
        // never reverts to the original ped mesh.
        let mut saved_lods = Vec::new();
        for rd_ptr in if minimal { Vec::new() } else { render_data_ptrs(dh) } {
            let comp_count =
                (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
            let entries_ptr = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
            if host_comp_idx < comp_count && plausible(entries_ptr) {
                let entry_addr = entries_ptr + host_comp_idx * nm::COMP_ENTRY_STRIDE;
                unsafe {
                    let orig_drw_mid = rd::<usize>(entry_addr + nm::COMP_DRW_MID);
                    let orig_sg_mid = rd::<usize>(entry_addr + nm::COMP_SG_MID);
                    let orig_drw_low = rd::<usize>(entry_addr + nm::COMP_DRW_LOW);
                    let orig_sg_low = rd::<usize>(entry_addr + nm::COMP_SG_LOW);
                    let hd_sg = rd::<usize>(entry_addr + nm::COMP_SG_HD);
                    saved_lods.push(SavedCompLods {
                        source_list:false,private:None, far:0, torso: None, material_link: None,
                        entry_addr,
                        orig_drw_mid,
                        orig_sg_mid,
                        orig_drw_low,
                        orig_sg_low,
                    });
                    wr::<usize>(entry_addr + nm::COMP_DRW_MID, host_drw);
                    wr::<usize>(entry_addr + nm::COMP_DRW_LOW, host_drw);
                    if plausible(hd_sg) {
                        wr::<usize>(entry_addr + nm::COMP_SG_MID, hd_sg);
                        wr::<usize>(entry_addr + nm::COMP_SG_LOW, hd_sg);
                    }
                }
            }
        }

        // Save original VB + VCL + MeshletData + model->geom_count, then patch live pointers.
        let orig_model_geom_count = unsafe { rd::<u16>(model + nm::MODEL_GEOM_COUNT) };
        let palmaps = if own_palette.is_some() { find_cached_palette_maps(dh, skel, model) } else { Vec::new() };
        crate::dlog!("native_mesh: cached palette maps: {palmaps:#x?}");
        let mut palmap_backup: Vec<(usize, Vec<u16>)> = Vec::new();
        let orig_palette_ptr = unsafe { rd::<usize>(model + MODEL_BONE_PALETTE) };
        let orig_matrix_count = unsafe { rd::<u16>(model + nm::MODEL_MATRIX_COUNT) };
        let mut orig_vcl_offsets = [0u32; 52];
        unsafe {
            for ch in 0..52 {
                orig_vcl_offsets[ch] = rd::<u32>(vcl + nm::VCL_OFFSETS + ch * 4);
            }
        }
        let orig_vcl_vert_count = unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) };

        let saved_vb = unsafe {
            SavedVbFull {
                vb: gd.vb,
                vcl,
                orig_elem_count: rd::<u32>(gd.vb + nm::VB_VERT_COUNT),
                orig_cpu_ptr: rd::<usize>(gd.vb + nm::VB_GPU_ADDR),
                orig_d3d_res: rd::<usize>(gd.vb + nm::VB_D3D_RES),
                orig_view: rd::<usize>(gd.vb + nm::VB_VIEW),
                orig_gpu_va: rd::<usize>(gd.vb + nm::VB_GPU_VA),
                orig_vcl_offsets,
                orig_vcl_vert_count,
            }
        };

        let orig_md_buf = gd.meshlet_buf;
        let orig_md_header = gd.meshlet_header;

        if let Some((vbp, _, mdp, _)) = in_place_backup.as_ref() {
            unsafe {
                core::ptr::copy_nonoverlapping(built_vb.bytes.as_ptr(), *vbp as *mut u8, built_vb.bytes.len());
                if !NATIVE_SKIP_MD.load(core::sync::atomic::Ordering::Relaxed) {
                    core::ptr::copy_nonoverlapping(md_bytes.as_ptr(), *mdp as *mut u8, md_bytes.len());
                }
            }
        }
        unsafe {
            // Patch VB fields from newly allocated sgaBuffer
            if !in_place {
            let new_elem_count = rd::<u32>(new_vb_sga_buf + nm::SGA_BUF_ELEM_COUNT);
            let new_cpu_ptr = rd::<usize>(new_vb_sga_buf + nm::SGA_BUF_CPU_PTR);
            let new_d3d_res = rd::<usize>(new_vb_sga_buf + nm::SGA_BUF_D3D_RES);
            let new_view = rd::<usize>(new_vb_sga_buf + nm::SGA_BUF_VIEW);
            let new_gpu_va = rd::<usize>(new_vb_sga_buf + nm::SGA_BUF_GPU_ADDR);

            wr::<u32>(gd.vb + nm::VB_VERT_COUNT, new_elem_count);
            wr::<usize>(gd.vb + nm::VB_GPU_ADDR, new_cpu_ptr);
            wr::<usize>(gd.vb + nm::VB_D3D_RES, new_d3d_res);
            wr::<usize>(gd.vb + nm::VB_VIEW, new_view);
            wr::<usize>(gd.vb + nm::VB_GPU_VA, new_gpu_va);
            }

            // Patch VCL channel offsets and vertex count (preserving low 10 flag bits)
            for ch in 0..52 {
                if built_vb.channel_offsets[ch] != 0 {
                    wr::<u32>(vcl + nm::VCL_OFFSETS + ch * 4, built_vb.channel_offsets[ch]);
                }
            }
            let vcl_low10 = orig_vcl_vert_count & 0x3FF;
            wr::<u32>(vcl + nm::VCL_VERT_COUNT, (built_vb.vert_count << 10) | vcl_low10);

            // Patch MeshletData buffer pointer + header
            if !in_place {
                wr::<usize>(gd.meshlet_data + nm::MD_BUFFER, new_md_sga_buf);
            }
            if !NATIVE_SKIP_MD.load(core::sync::atomic::Ordering::Relaxed) {
                wr::<u64>(gd.meshlet_data + nm::MD_HEADER, new_md_hdr);
            }

            // Install our bone palette, and rewrite the game's cached palette -> bone maps.
            if let Some(pal) = own_palette.as_ref() {
                for &m in &palmaps {
                    let orig: Vec<u16> = (0..pal.len()).map(|k| rd::<u16>(m + k * 2)).collect();
                    for (k, &id) in pal.iter().enumerate() {
                        let bi = skeleton_bone_index(skel, id).unwrap_or(0) as u16;
                        wr::<u16>(m + k * 2, bi);
                    }
                    palmap_backup.push((m, orig));
                }
                wr::<usize>(model + MODEL_BONE_PALETTE, pal.as_ptr() as usize);
                wr::<u16>(model + nm::MODEL_MATRIX_COUNT, pal.len() as u16);
            }

            // Render only geom[0] on the host component
            if orig_model_geom_count > 1 && !minimal {
                wr::<u16>(model + nm::MODEL_GEOM_COUNT, 1);
            }
        }

        // Queue albedo texture (solid 4x4 base_color_factor RGBA if no embedded image).
        let bc = asset
            .materials
            .first()
            .map(|m| m.base_color_factor)
            .unwrap_or([1.0, 1.0, 1.0, 1.0]);
        let rgba = [
            (clamp01(bc[0]) * 255.0 + 0.5) as u8,
            (clamp01(bc[1]) * 255.0 + 0.5) as u8,
            (clamp01(bc[2]) * 255.0 + 0.5) as u8,
            (clamp01(bc[3]) * 255.0 + 0.5) as u8,
        ];
        let mut pixels = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            pixels.extend_from_slice(&rgba);
        }
        let solid = |name: &str, px: [u8; 4]| -> Option<RuntimeTexture> {
            let mut v = Vec::with_capacity(64);
            for _ in 0..16 {
                v.extend_from_slice(&px);
            }
            g.create_texture(name, 4, 4, &v).ok()
        };
        let pending_aux = if minimal {
            [None, None]
        } else {
            [
                solid(&alloc::format!("{tex_name}_n"), [128, 128, 255, 255]),
                solid(&alloc::format!("{tex_name}_s"), [40, 40, 40, 255]),
            ]
        };
        let pending_tex = if minimal {
            None
        } else if let Some((w, h, px)) = baked {
            g.create_texture(tex_name, w, h, px).ok()
        } else if let Some((pal, _)) = palette.as_ref() {
            let mut px = Vec::with_capacity(256 * 2 * 4);
            for _row in 0..2 {
                for k in 0..256 {
                    px.extend_from_slice(&pal.get(k).copied().unwrap_or(rgba));
                }
            }
            g.create_texture(tex_name, 256, 2, &px).ok()
        } else {
            g.create_texture(tex_name, 4, 4, &pixels).ok()
        };

        crate::dlog!(
            "native_mesh: SWAP INSTALLED ped={ped_ptr:#x} comp[{host_comp_idx}] drw={host_drw:#x} verts={} meshlets={} vb_bytes={} md_words={} new_vb={new_vb_sga_buf:#x} new_md={new_md_sga_buf:#x}",
            built_vb.vert_count,
            pack.meshlets.len(),
            built_vb.bytes.len(),
            md_words.len(),
        );

        Some(Self {
            hidden_drawables: Vec::new(),
            killed: Vec::new(),
            parts: Vec::new(),
            remaps:Vec::new(),
            coat_places: Vec::new(),
            env_air: envwind_next::Air::default(), wind_clock: Default::default(),
            env_exposure: envwind_next::SensorCache::default(),
            exposure_log_at: [None; 5],
            palette_sweep_wait: 0,
            avatar_weather: AvatarWeather::default(),
            adaptive_secondary:false, adaptive_last:0,
            si_gp_stamp: None, si_gp_expression: [None;5],
            ped_ptr,
            hosts: alloc::vec![host_comp_idx],
            host_comp_idx,
            host_drw,
            host_sgs,
            comp_guard,
            saved_lods,
            lists: None,
            model,
            orig_model_geom_count,
            own_palette,
            orig_pal_u16: Vec::new(),
            own_pal_u16: Vec::new(),
            palmap_backup,
            exact_restore: Vec::new(),
            exact_keep: (Vec::new(), Vec::new()),
            direct_backup,
            in_place_backup,
            orig_palette_ptr,
            orig_matrix_count,
            saved_vb,
            meshlet_data: gd.meshlet_data,
            orig_md_buf,
            orig_md_header,
            new_vb_sga_buf,
            new_md_sga_buf,
            pending_tex,
            pending_aux,
            fur_normal: None,
            live_test: 0,
            cavity: false,
            glow_path: String::new(),
            glow: None,
            tex_bound: false, color_checks: Vec::new(), color_wait: 0, color_poll: 0, color_index: 0,
            tex_backup: ShaderTextureBackup::default(),
            view_swaps: Vec::new(),
            neutral_swaps: Vec::new(),
            our_view: None,
            reasserts: 0,
            entity: ped.entity().live().unwrap_or(0),
        })
    }

    /// Installs `asset` across several ped components: every joint goes to the component whose own
    /// bone palette covers it best, every triangle to the component of its vertices' dominant
    /// joints, and each part is written in place into that component's buffers with its stock
    /// palette (the game only updates the matrices a component's palette names).
    pub fn install_multi(
        g: &Game<'_>,
        ped: &Ped<'_>,
        asset: &GlbAsset,
        tex_name: &str,
        baked: Option<(u32, u32, &[u8])>,
    ) -> Option<Self> {
        Self::install_multi_inner(g, ped, asset, tex_name, baked, None,None)
    }

    /// [`install_multi`](Self::install_multi) with textures made once by the caller (diffuse,
    /// then normal and specular), so many swaps of the same model share them instead of each
    /// creating its own (the game's pool of runtime textures is small).
    pub fn install_multi_shared(
        g: &Game<'_>,
        ped: &Ped<'_>,
        asset: &GlbAsset,
        textures: (RuntimeTexture, [Option<RuntimeTexture>; 2]),
    ) -> Option<Self> {
        Self::install_multi_inner(g, ped, asset, "", None, Some(textures),None)
    }

    pub fn install_muspo_maps(g:&Game<'_>,ped:&Ped<'_>,asset:&GlbAsset,m:[Option<RuntimeTexture>;4])->Option<Self>{
        let maps=(m[0]?,[Some(m[1]?),Some(m[2]?)]);
        Self::install_multi_inner(g,ped,asset,"",None,Some(maps),Some(m[3]?))
    }

    fn install_multi_inner(
        g: &Game<'_>,
        ped: &Ped<'_>,
        asset: &GlbAsset,
        tex_name: &str,
        baked: Option<(u32, u32, &[u8])>,
        shared: Option<(RuntimeTexture, [Option<RuntimeTexture>; 2])>,
        ready_fur:Option<RuntimeTexture>,
    ) -> Option<Self> {
        *LAST_INSTALL_NOTE.lock() = String::new();
        let ped_ptr = ped.entity().live().ok()?;
        let dh = ped_draw_handler(ped);
        let skel = ped_skeleton(ped);
        if !plausible(dh) || !plausible(skel) {
            set_install_note(alloc::format!("the character has no drawable or skeleton yet (dh={dh:#x} skel={skel:#x})"));
            return None;
        }
        let binds = crate::bone_rig::bind_object_positions(skel);
        let parents = crate::bone_rig::skeleton_parents(skel);
        let gjoints = glb_joint_positions(asset);
        let (joint_ids, recognised) = native_joint_ids(asset, skel);
        let targets: Vec<Option<usize>> =
            joint_ids.iter().map(|id| id.and_then(|id| skeleton_bone_index(skel, id)).map(|i| i as usize)).collect();
        let pairs: Vec<([f32; 3], [f32; 3])> = targets
            .iter()
            .enumerate()
            .filter(|(j, _)| recognised[*j])
            .filter_map(|(j, t)| Some((*gjoints.get(j)?, binds.get((*t)?).copied().flatten()?)))
            .collect();
        let Some(map) = GlbToBind::fit(&pairs) else {
            set_install_note(alloc::format!(
                "only {} of {} joints are humanoid bones the game skeleton has (need 3)",
                pairs.len(),
                asset.joint_names.len()
            ));
            return None;
        };
        if !map.scale.is_finite() || map.scale <= 0.0 || map.err > 0.65 {
            set_install_note(alloc::format!(
                "skeleton does not line up with the character (fit error {:.2}m, scale {:.4})",
                map.err,
                map.scale
            ));
            return None;
        }
        let nj = asset.joint_names.len();
        crate::log!("swap audit: fitted skeleton");
        dump_game_skeleton(skel, &binds, &parents, &map, asset, &gjoints, &targets, &recognised);
        crate::log!("swap audit: before outfit enumeration");

        // Candidate components and their per-joint palette mapping + cost.
        struct Cand {
            idx: usize,
            drw: usize,
            model: usize,
            gd: GeometryDesc,
            vcl: usize,
            map: Vec<u16>,
            cost: Vec<f32>,
            sgs: Vec<usize>,
        }
        let comp_slot = NATIVE_COMP_SLOT.load(core::sync::atomic::Ordering::Relaxed);
        let rd_ptr = *render_data_ptrs(dh).first()?;
        let comp_count = (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
        let entries_ptr = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
        if comp_count == 0 || !plausible(entries_ptr) || !nm_is_readable(entries_ptr, comp_count * nm::COMP_ENTRY_STRIDE) {
            set_install_note(alloc::format!("no skinned outfit part yet: the character's outfit list isn't built (render data {rd_ptr:#x}, {comp_count} parts, entries {entries_ptr:#x})"));
            return None;
        }
        // Snapshot before hiding, LOD overrides or palette edits, including unused slots.
        for rp in render_data_ptrs(dh) {
            let Some(count)=rd_chk::<u32>(rp+nm::RD_COMP_COUNT) else {continue};
            let Some(ep)=rd_chk::<usize>(rp+nm::RD_COMP_ENTRIES).filter(|p|plausible(*p)) else {continue};
            let records=rd_chk::<usize>(rp+nm::RD_COMP_RECORDS).unwrap_or(0);
            for slot in 0..(count as usize).min(MAX_PED_COMPONENTS) {
                let addr=ep+slot*nm::COMP_ENTRY_STRIDE;
                if let Some(entry)=rd_chk::<[u64;12]>(addr) {
                    crate::log!("Motion entry rd={rp:x} slot={slot} {entry:x?}");
                }
                if plausible(records) {
                    if let Some(row)=rd_chk::<[u32;68]>(records+slot*0x110) {
                        crate::log!("Motion record rd={rp:x} slot={slot} {row:x?}");
                    }
                }
            }
        }
        let mut cands: Vec<Cand> = Vec::new();
        for i in 0..comp_count {
            // the suit a fur coat hangs on is bigger than the body pieces and would win the legs, but it isn't one of them
            if crate::fur_coat::is_suit(rd_chk::<usize>(rd_ptr + nm::RD_COMP_RECORDS).filter(|p| plausible(*p)).and_then(|p| rd_chk::<u32>(p + i * 0x110 + 0x10))) {
                continue;
            }
            let entry = entries_ptr + i * nm::COMP_ENTRY_STRIDE;
            let drw = unsafe { rd::<usize>(entry + comp_slot) };
            if !plausible(drw) {
                continue;
            }
            let lod0 = unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) };
            let models = if plausible(lod0) { unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) } } else { 0 };
            let model = if plausible(models) { unsafe { rd::<usize>(models) } } else { 0 };
            let geoms = if plausible(model) { unsafe { rd::<usize>(model + nm::MODEL_GEOMS) } } else { 0 };
            if !plausible(geoms) {
                continue;
            }
            let Some(gd) = inspect_geometry(unsafe { rd::<usize>(geoms) }) else { continue };
            let need = (1u64 << 0) | (1u64 << 16) | (1u64 << 20);
            if !gd.has_meshlets() || !plausible(gd.vb) || !plausible(gd.vdecl) || (gd.attr_mask & need) != need {
                continue;
            }
            let vcl = unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) };
            if !plausible(vcl) {
                continue;
            }
            let vcount = unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10;
            let st20 = unsafe { rd::<u8>(vcl + nm::VCL_STRIDES + 20) };
            let pos_stride = unsafe { rd::<u8>(vcl + nm::VCL_STRIDES) };
            if vcount < 1000 || pos_stride != 8 || (st20 != 16 && st20 != 4) {
                continue;
            }
            let pal = model_palette(model);
            if pal.is_empty() || (st20 == 4 && pal.len() > 256) {
                continue;
            }
            let indices:Vec<_>=pal.iter().map(|&id|skeleton_bone_index(skel,id).unwrap_or(u16::MAX as _)).collect();
            crate::log!("Motion palette slot={i} {indices:?}");
            for (j,name) in asset.joint_names.iter().enumerate().take(21) {
                if let Some(Some(bi))=targets.get(j) {
                    if let Some(p)=binds.get(*bi).copied().flatten(){
                        let mut near:Vec<_>=indices.iter().enumerate().filter_map(|(k,&b)|Some((k,b,dist3(p,binds.get(b as usize).copied().flatten()?)))).collect();
                        near.sort_by(|x,y|x.2.total_cmp(&y.2));
                        near.truncate(3);
                        if matches!(name.as_str(),"Hips"|"L_Thigh"|"R_Thigh"|"L_Calf"|"L_Foot"){crate::log!("Motion near slot={i} {name} idx={bi} {near:?}");}
                    }
                }
            }
            let (mut m, _) = map_to_palette(skel, &pal, &targets, &parents, &binds);
            let mut cost: Vec<f32> = targets
                .iter()
                .map(|t| map_to_palette(skel, &pal, core::slice::from_ref(t), &parents, &binds).1)
                .collect();
            // A joint whose bone this palette has nothing related to rides its `.glb` parent's
            // palette entry (keeping its bind pose on it) when that one is closer.
            for _ in 0..16 {
                let mut changed = false;
                for j in 0..m.len() {
                    let Some(p) = asset.joint_parents.get(j).copied().flatten().map(|p| p as usize) else { continue };
                    if cost[j] >= UNRELATED_COST && p < m.len() && cost[p] < cost[j] {
                        m[j] = m[p];
                        cost[j] = cost[p];
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
            let mut sgs = Vec::new();
            for sg_off in [nm::COMP_SG_HD, nm::COMP_SG_MID, nm::COMP_SG_LOW] {
                let sgp = unsafe { rd::<usize>(entry + sg_off) };
                if plausible(sgp) && !sgs.contains(&sgp) {
                    sgs.push(sgp);
                }
            }
            let drw_sg = unsafe { rd::<usize>(drw + nm::DRAWABLE_SHADER_GROUP) };
            if plausible(drw_sg) && !sgs.contains(&drw_sg) {
                sgs.push(drw_sg);
            }
            cands.push(Cand { idx: i, drw, model, gd, vcl, map: m, cost, sgs });
        }
        if cands.is_empty() {
            set_install_note(String::from("the character has no skinned outfit part to carry the mesh"));
            return None;
        }
        // Preferred host set: restrict to the hosts allowed by NATIVE_HOSTS (if set).
        let allowed = NATIVE_HOSTS_MASK.load(core::sync::atomic::Ordering::Relaxed);
        // Single-host own_palette: when restricted to one component (`allowed` has 1 bit set),
        // replace that host model's bone palette with the exact 14-19 skeleton bones our .glb uses
        // so every joint (arms, legs, wrists, head, torso) articulates with cost=0.0 instead of
        // collapsing missing limbs onto a single spine/pelvis bone.
        let mut multi_own_pal: Option<(usize, usize, Vec<u32>, Vec<u16>, Vec<u16>)> = None;
        if allowed != 0 && allowed.count_ones() == 1 && NATIVE_OWN_PALETTE.load(core::sync::atomic::Ordering::Relaxed) {
            if let Some(c) = cands.iter_mut().find(|c| (allowed >> c.idx) & 1 != 0) {
                let lod0 = unsafe { rd::<usize>(c.drw + nm::DRAWABLE_LODS) };
                let models = if plausible(lod0) { unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) } } else { 0 };
                let model = if plausible(models) { unsafe { rd::<usize>(models) } } else { 0 };
                let orig_pal = model_palette(model);
                let ids: Vec<u32> = joint_ids
                    .iter()
                    .map(|id| id.filter(|&id| skeleton_bone_index(skel, id).is_some()).unwrap_or(nm::BONE_PELVIS))
                    .collect();
                let mut pal = ids.clone();
                pal.sort_unstable();
                pal.dedup();
                if orig_pal.len() >= pal.len() && !pal.is_empty() {
                    let orig_u16: Vec<u16> = orig_pal
                        .iter()
                        .map(|&id| skeleton_bone_index(skel, id).unwrap_or(-1) as u16)
                        .collect();
                    let own_u16: Vec<u16> = pal
                        .iter()
                        .map(|&id| skeleton_bone_index(skel, id).unwrap_or(0) as u16)
                        .collect();
                    c.map = ids.iter().map(|id| pal.iter().position(|p| p == id).unwrap_or(0) as u16).collect();
                    c.cost = alloc::vec![0.0f32; nj];
                    multi_own_pal = Some((c.idx, model, pal, orig_u16, own_u16));
                }
            }
        }
        // Exact bones on every part: a part's palette lacks most of the bones Holo's joints need
        // (her forearms rode the upper arms, so a bent elbow left the hand floating away from the
        // sleeve). Palette slots none of our vertices use are pointed at the exact bones, and
        // put back on restore.
        let mut face_ci: Option<usize> = None;
        let mut head_ci_pre: Option<usize> = None;
        // The part that carries a bone of the character's exactly (see [`NATIVE_PIN_AT`]).
        // (A snapshot of each part's costs before helper slots are re-pointed.)
        let snap: Vec<(usize, Vec<f32>, f32)> = cands
            .iter()
            .map(|c| (c.idx, c.cost.clone(), (unsafe { rd::<u32>(c.vcl + nm::VCL_VERT_COUNT) } >> 10) as f32))
            .collect();
        let part_for_bone = |name: &str| -> Option<usize> {
            let j = asset.joint_names.iter().position(|n| n.eq_ignore_ascii_case(name.trim()))?;
            let max_room = snap.iter().map(|s| s.2).fold(1.0f32, f32::max);
            (0..snap.len())
                .filter(|&ci| allowed == 0 || (allowed >> snap[ci].0) & 1 != 0)
                .map(|ci| (snap[ci].1.get(j).copied().unwrap_or(1e9) - 0.01 * snap[ci].2 / max_room, ci))
                .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal))
                .map(|(_, ci)| ci)
        };
        let pin_at: Vec<(String, u32)> = NATIVE_PIN_AT
            .lock()
            .iter()
            .filter_map(|(j, b)| part_for_bone(b).map(|ci| (j.clone(), cands[ci].idx as u32)))
            .collect();
        if !pin_at.is_empty() {
            let l: Vec<String> = pin_at.iter().map(|(j, c)| alloc::format!("{j}={c}")).collect();
            crate::log!("native_mesh: pins by bone -> {}", l.join(","));
        }
        let mut exact_pals: Vec<(usize, usize, Vec<u32>, Vec<u32>, Vec<u16>, Vec<u16>)> = Vec::new();
        // far-copy: (outfit part, blend index moves near -> far, bone ids for the far copy's own list).
        let mut far_plan: Option<(usize, Vec<(u16, u16)>, Vec<u32>)> = None;
        let head_j = asset.joint_names.iter().position(|n| n.eq_ignore_ascii_case("head"));
        let exact = multi_own_pal.is_none() && allowed == 0 && NATIVE_EXACT_BONES.load(core::sync::atomic::Ordering::Relaxed);
        if multi_own_pal.is_none() && allowed == 0 && cands.len() > 1 && NATIVE_HEAD_ON_BODY.load(core::sync::atomic::Ordering::Relaxed) {
            if let Some(hj) = head_j {
                let mut order: Vec<usize> = (0..cands.len()).collect();
                order.sort_by(|&a, &b| {
                    let ca = cands[a].cost.get(hj).copied().unwrap_or(1e9);
                    let cb = cands[b].cost.get(hj).copied().unwrap_or(1e9);
                    ca.partial_cmp(&cb).unwrap_or(core::cmp::Ordering::Equal)
                });
                head_ci_pre = order.first().copied();
                face_ci = order.iter().copied().skip(1).max_by_key(|&ci| unsafe { rd::<u32>(cands[ci].vcl + nm::VCL_VERT_COUNT) } >> 10);
                let want = NATIVE_FACE_COMP.load(core::sync::atomic::Ordering::Relaxed);
                if let Some(ci) = cands.iter().position(|c| c.idx as u32 == want) {
                    face_ci = Some(ci);
                }
                let at = NATIVE_FACE_AT.lock().clone();
                if let Some(b) = at.strip_prefix('@') {
                    if let Some(ci) = part_for_bone(b) {
                        face_ci = Some(ci);
                    }
                }
            }
        }
        // Helper slots: where a joint rides a helper bone at the same spot (an elbow or roll bone
        // one level below the real one, cost about 1), that helper's own slot is pointed at the
        // real bone. Its stored rest pose already matches, so the sleeve turns fully with the arm.
        // (Any other slot keeps a rest pose of its own and would throw the mesh off.)
        let helper = NATIVE_HELPER_SLOTS.load(core::sync::atomic::Ordering::Relaxed) && multi_own_pal.is_none() && allowed == 0;
        let cands_models: Vec<usize> = cands.iter().map(|c| c.model).collect();
        // Slots re-pointed at a bone elsewhere keep the old bone's rest pose: the vertices on
        // them are moved by (old bone - new bone) at bind so they land where they belong.
        let mut slot_shift: Vec<(usize, u16, [f32; 3])> = Vec::new();
        // (part, slot, old rest pos, old rest rot, new rest pos, new rest rot): face-part slots
        // that keep their old bone's rest pose; vertices on them are pre-moved by old * new^-1.
        let mut slot_fix: Vec<(usize, u16, [f32; 3], [f32; 4], [f32; 3], [f32; 4])> = Vec::new();
        let cands_maps_head: Vec<Option<u16>> = cands.iter().map(|c| head_j.and_then(|h| c.map.get(h).copied())).collect();
        let bind_rots0 = crate::bone_rig::bind_object_rotations(skel);
        let fit0 = |old: u32, new: u32| -> Option<(f32, f32)> {
            let a = skeleton_bone_index(skel, old)? as usize;
            let b = skeleton_bone_index(skel, new)? as usize;
            let pa = binds.get(a).copied().flatten()?;
            let pb = binds.get(b).copied().flatten()?;
            let d = { let (x, y, z) = (pa[0] - pb[0], pa[1] - pb[1], pa[2] - pb[2]); glb::sqrt_f32(x * x + y * y + z * z) };
            let qa = bind_rots0.get(a).copied().flatten()?;
            let qb = bind_rots0.get(b).copied().flatten()?;
            let dot = (qa[0] * qb[0] + qa[1] * qb[1] + qa[2] * qb[2] + qa[3] * qb[3]).abs().min(1.0);
            Some((d, 2.0 * libm_acos(dot) * 57.2958))
        };
        for ci in 0..cands.len() {
            if !helper && Some(ci) != face_ci {
                continue;
            }
            let orig_pal = model_palette(cands[ci].model);
            if orig_pal.is_empty() {
                continue;
            }
            let mut pal = orig_pal.clone();
            let c = &mut cands[ci];
            let mut changed = Vec::new();
            for j in 0..nj {
                // The head keeps its helper: the head part's own head slot sits where its hair and
                // eyes were drawn and the face part matches that (re-pointing it split the face off).
                if !helper || !recognised.get(j).copied().unwrap_or(false) || Some(j) == head_j {
                    continue;
                }
                let cost = c.cost.get(j).copied().unwrap_or(0.0);
                if cost > 1.25 && NATIVE_ARM_HELPER.load(core::sync::atomic::Ordering::Relaxed) {
                    let nm_j = asset.joint_names.get(j).map(|s| s.as_str()).unwrap_or("");
                    if nm_j.eq_ignore_ascii_case("L_UpperArm") || nm_j.eq_ignore_ascii_case("R_UpperArm") {
                        if let Some(Some(id)) = joint_ids.get(j).copied() {
                            let mut pick: Option<(usize, f32, f32)> = None;
                            if !pal.contains(&id) {
                                for k in 0..pal.len() {
                                    if pal[k] != orig_pal[k] {
                                        continue;
                                    }
                                    if (0..nj).any(|o| recognised.get(o).copied().unwrap_or(false) && c.map[o] as usize == k) {
                                        continue;
                                    }
                                    if let Some((dd, aa)) = fit0(orig_pal[k], id) {
                                        if dd <= 0.001 && aa <= 0.5 && pick.map_or(true, |p| dd + aa * 0.003 < p.1 + p.2 * 0.003) {
                                            pick = Some((k, dd, aa));
                                        }
                                    }
                                }
                            }
                            match pick {
                                Some((k, dd, aa)) => {
                                    crate::log!("native_mesh: comp[{}] {} -> same-spot helper slot {k} (old bone {:#x} rests {dd:.3} m, {aa:.1} deg away; was slot {} at cost {cost:.2}) (native_arm_helper)", c.idx, nm_j, orig_pal[k], c.map[j]);
                                    pal[k] = id;
                                    c.map[j] = k as u16;
                                    c.cost[j] = 0.0;
                                    changed.push(j);
                                }
                                None => crate::log!("native_mesh: comp[{}] {} has no same-spot helper slot (native_arm_helper)", c.idx, nm_j),
                            }
                        }
                    } else if nm_j.eq_ignore_ascii_case("Hips") && cost < 4.0 {
                        let old = c.map[j] as usize;
                        if let Some(Some(id)) = joint_ids.get(j).copied().filter(|_| old < pal.len()) {
                            let far = rd_chk::<usize>(entries_ptr + c.idx * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_MID)
                                .filter(|p| plausible(*p)).and_then(drawable_model0).map(model_palette).unwrap_or_default();
                            let busy: Vec<usize> = (0..nj).filter(|&o| o != j && recognised.get(o).copied().unwrap_or(false)).map(|o| c.map[o] as usize).collect();
                            let bone = |k: usize| skeleton_bone_index(skel, orig_pal[k]).map(|i| i as usize);
                            let spot = |k: usize| fit0(orig_pal[k], id).is_some_and(|(d, a)| d <= 0.001 && a <= 0.5);
                            match hips_slot(old, &orig_pal, &pal, &far, &busy, id, &parents, &bone, &spot) {
                                Some(k) => {
                                    crate::log!("native_mesh: comp[{}] Hips -> slot {k} pointed at the pelvis (old bone {:?}; was slot {old}, bone {:?}, which changes size as the legs bend) (native_arm_helper)", c.idx, bone(k), bone(old));
                                    pal[k] = id;
                                    for o in 0..nj {
                                        if o == j || (c.map[o] as usize == old && !recognised.get(o).copied().unwrap_or(false)) {
                                            c.map[o] = k as u16;
                                        }
                                    }
                                    changed.push(j);
                                }
                                None => crate::log!("native_mesh: comp[{}] no free slot rests on the pelvis, the hips stay on slot {old}", c.idx),
                            }
                        }
                    }
                    continue;
                }
                if !(cost > 0.0 && cost <= 1.25) {
                    continue;
                }
                let Some(Some(id)) = joint_ids.get(j).copied() else { continue };
                let k = c.map[j] as usize;
                if k >= pal.len() || pal[k] != orig_pal[k] || skeleton_bone_index(skel, id).is_none() {
                    continue;
                }
                // Only a slot no other recognised joint of ours uses.
                let shared = (0..nj).any(|o| o != j && recognised.get(o).copied().unwrap_or(false) && c.map[o] as usize == k);
                if shared {
                    continue;
                }
                {
                    let (dd, aa) = fit0(orig_pal[k], id).unwrap_or((-1.0, -1.0));
                    crate::log!("native_mesh: comp[{}] {} -> helper slot {k} (old bone {:#x} rests {dd:.3} m, {aa:.0} deg away)", c.idx, asset.joint_names.get(j).map(|s| s.as_str()).unwrap_or("?"), orig_pal[k]);
                }
                pal[k] = id;
                c.cost[j] = 0.0;
                changed.push(j);
            }
            // Spare slots: any joint still off its own bone gets an unused slot of this part
            // pointed at the real bone (a slot's rest pose comes from its bone, so it is exact).
            let face_only = Some(ci) == face_ci && NATIVE_SPARE_FACE.load(core::sync::atomic::Ordering::Relaxed);
            // On the face part a re-pointed slot keeps its old bone's rest pose (a hand bone's
            // slot swung the head round the wrist), so pick the free slot whose old bone rests
            // nearest the new one, in place and turn.
            let bind_rots = crate::bone_rig::bind_object_rotations(skel);
            let fit = |old: u32, new: u32| -> Option<(f32, f32)> {
                let a = skeleton_bone_index(skel, old)? as usize;
                let b = skeleton_bone_index(skel, new)? as usize;
                let pa = binds.get(a).copied().flatten()?;
                let pb = binds.get(b).copied().flatten()?;
                let d = { let (x, y, z) = (pa[0] - pb[0], pa[1] - pb[1], pa[2] - pb[2]); glb::sqrt_f32(x * x + y * y + z * z) };
                let qa = bind_rots.get(a).copied().flatten()?;
                let qb = bind_rots.get(b).copied().flatten()?;
                let dot = (qa[0] * qb[0] + qa[1] * qb[1] + qa[2] * qb[2] + qa[3] * qb[3]).abs().min(1.0);
                Some((d, 2.0 * libm_acos(dot) * 57.2958))
            };
            let rest = |id: u32| -> Option<([f32; 3], [f32; 4])> {
                let i = skeleton_bone_index(skel, id)? as usize;
                Some((binds.get(i).copied().flatten()?, bind_rots.get(i).copied().flatten()?))
            };
            let best_slot = |pal: &[u32], used: &[u16], id: u32| -> Option<(usize, f32, f32)> {
                (0..pal.len())
                    .filter(|&k| !used.contains(&(k as u16)) && pal[k] == orig_pal[k] && !pal.contains(&id))
                    .filter_map(|k| fit(orig_pal[k], id).map(|(d, a)| (k, d, a)))
                    .min_by(|x, y| (x.1 + x.2 * 0.003).partial_cmp(&(y.1 + y.2 * 0.003)).unwrap_or(core::cmp::Ordering::Equal))
            };
            let fit_face = (Some(ci) == face_ci && NATIVE_FACE_FIT.load(core::sync::atomic::Ordering::Relaxed))
                || NATIVE_FIT_ALL.load(core::sync::atomic::Ordering::Relaxed);
            if ((NATIVE_SPARE_SLOTS.load(core::sync::atomic::Ordering::Relaxed) >> c.idx.min(31)) & 1 != 0 || face_only) && multi_own_pal.is_none() && allowed == 0 {
                for j in 0..nj {
                    if !recognised.get(j).copied().unwrap_or(false) || (Some(j) == head_j && Some(ci) == face_ci) {
                        continue;
                    }
                    // Torso and legs only: the arms keep to their own part.
                    let nm_j = asset.joint_names.get(j).map(|s| s.as_str()).unwrap_or("");
                    let trunk = ["Hips", "Spine", "Spine2", "Spine3", "L_Thigh", "R_Thigh", "L_Calf", "R_Calf", "L_Foot", "R_Foot", "L_Toe", "R_Toe"];
                    let neck = ["Spine3", "Spine2", "L_Clavicle", "R_Clavicle"];
                    if face_only && palette_bone_override(nm_j).is_none() {
                        if !neck.iter().any(|t| t.eq_ignore_ascii_case(nm_j)) {
                            continue;
                        }
                    } else if !NATIVE_SPARE_ALL.load(core::sync::atomic::Ordering::Relaxed) && !trunk.iter().any(|t| t.eq_ignore_ascii_case(nm_j)) {
                        continue;
                    }
                    if c.cost.get(j).copied().unwrap_or(0.0) <= 0.0 {
                        continue;
                    }
                    let Some(Some(id)) = joint_ids.get(j).copied() else { continue };
                    let id = match palette_bone_override(nm_j) {
                        Some(o) if skeleton_bone_index(skel, o).is_some() => {
                            crate::log!("native_mesh: comp[{}] {} rides bone {:#x} instead of {:#x}", c.idx, nm_j, o, id);
                            o
                        }
                        _ => id,
                    };
                    if skeleton_bone_index(skel, id).is_none() {
                        continue;
                    }
                    let k = match orig_pal.iter().position(|&x| x == id) {
                        Some(k) => k,
                        None => {
                            let used: Vec<u16> = c.map.clone();
                            let k = if fit_face {
                                let Some((k, d, a)) = best_slot(&pal, &used, id) else { continue };
                                crate::log!("native_mesh: comp[{}] {} -> slot {k} (old bone {:#x} rests {d:.3} m, {a:.0} deg away)", c.idx, nm_j, orig_pal[k]);
                                if d > 0.08 || a > 25.0 {
                                    continue;
                                }
                                if let (Some((po, qo)), Some((pn, qn))) = (rest(orig_pal[k]), rest(id)) {
                                    slot_fix.push((ci, k as u16, po, qo, pn, qn));
                                }
                                k
                            } else {
                                let free = |k: &usize| !used.contains(&(*k as u16)) && pal[*k] == orig_pal[*k] && !pal.contains(&id);
                                let pick = if NATIVE_SPARE_LOW.load(core::sync::atomic::Ordering::Relaxed) {
                                    (0..pal.len()).find(free)
                                } else {
                                    (0..pal.len()).rev().find(free)
                                };
                                let Some(k) = pick else { continue };
                                let (d, a) = fit(orig_pal[k], id).unwrap_or((-1.0, -1.0));
                                crate::log!("native_mesh: comp[{}] {} -> spare slot {k} (old bone {:#x} rests {d:.3} m, {a:.0} deg away)", c.idx, nm_j, orig_pal[k]);
                                // The slot still skins with the old bone's rest pose: pre-move its
                                // vertices by that difference (as the fitted path does).
                                if NATIVE_SPARE_REST.load(core::sync::atomic::Ordering::Relaxed) {
                                    if let (Some((po, qo)), Some((pn, qn))) = (rest(orig_pal[k]), rest(id)) {
                                        slot_fix.push((ci, k as u16, po, qo, pn, qn));
                                    }
                                }
                                k
                            };
                            pal[k] = id;
                            k
                        }
                    };
                    c.map[j] = k as u16;
                    c.cost[j] = 0.0;
                    changed.push(j);
                }
            }
            // The face part: a spare slot for the head bone when it has none (the face rides the
            // neck otherwise and sticks out of the head when she turns it).
            if Some(ci) == face_ci {
                if let Some(hj) = head_j {
                    // Best: the very bone the head part draws the hair and eyes with, when this
                    // part's palette has it too (same bone, same rest pose: the face can't drift).
                    let hair_bone = head_ci_pre.and_then(|h| {
                        let hp = model_palette(cands_models[h]);
                        cands_maps_head[h].and_then(|k| hp.get(k as usize).copied())
                    });
                    let same = hair_bone.and_then(|b| orig_pal.iter().position(|&x| x == b));
                    crate::log!(
                        "native_mesh: face part comp[{}]: hair/eyes ride bone {:?}, here at slot {:?}; head id {:?}",
                        c.idx,
                        hair_bone.map(|b| alloc::format!("{b:#x}")),
                        same,
                        joint_ids.get(hj).copied().flatten().map(|b| alloc::format!("{b:#x}"))
                    );
                    if let (Some(k), true) = (same, NATIVE_FACE_SAME_BONE.load(core::sync::atomic::Ordering::Relaxed)) {
                        let old_slot = c.map[hj];
                        for j in 0..c.map.len() {
                            if j == hj || (c.map[j] == old_slot && asset.joint_parents.get(j).copied().flatten().map(|p| p as usize) == Some(hj)) {
                                c.map[j] = k as u16;
                                c.cost[j] = 0.0;
                            }
                        }
                        crate::log!("native_mesh: comp[{}] face follows the hair's own bone (slot {k})", c.idx);
                        if let Some(head_id) = joint_ids.get(hj).copied().flatten() {
                            let hair_fit = fit(orig_pal[k], head_id);
                            crate::log!("native_mesh: comp[{}] the hair's bone {:#x} rests {:?} (m, deg) from the head bone {head_id:#x}", c.idx, orig_pal[k], hair_fit);
                            if NATIVE_FACE_HEAD_BONE.load(core::sync::atomic::Ordering::Relaxed) && skeleton_bone_index(skel, head_id).is_some() {
                                // Slots other recognised joints use are off limits (slot k is the head's own).
                                let busy = |s: usize| (0..nj).any(|o| recognised.get(o).copied().unwrap_or(false) && c.map[o] as usize == s && s != k);
                                let pick = (0..pal.len())
                                    .filter(|&s| pal[s] == orig_pal[s] && !busy(s) && (orig_pal[s] == head_id || !pal.contains(&head_id)))
                                    .filter_map(|s| fit(orig_pal[s], head_id).map(|(d, a)| (s, d, a)))
                                    .filter(|&(_, d, a)| d <= 0.001 && a <= 0.5)
                                    .min_by(|x, y| (x.1 + x.2 * 0.003).partial_cmp(&(y.1 + y.2 * 0.003)).unwrap_or(core::cmp::Ordering::Equal));
                                match pick {
                                    Some((s, d, a)) => {
                                        let old = orig_pal[s];
                                        pal[s] = head_id;
                                        for j in 0..c.map.len() {
                                            if c.map[j] as usize == k {
                                                c.map[j] = s as u16;
                                                c.cost[j] = 0.0;
                                            }
                                        }
                                        changed.push(hj);
                                        crate::log!("native_mesh: comp[{}] face moved to the head bone {head_id:#x}: slot {s} (old bone {old:#x} rests {d:.3} m, {a:.1} deg away; was slot {k}) (native_face_head_bone)", c.idx);
                                    }
                                    None => crate::log!("native_mesh: comp[{}] no palette slot rests on the head bone {head_id:#x}; the face stays on the hair's bone (native_face_head_bone)", c.idx),
                                }
                            }
                        }
                    } else if c.cost.get(hj).copied().unwrap_or(0.0) > 0.0 {
                        // Point the spare slot at the hair's own bone, so face and hair turn together.
                        let pick = if NATIVE_FACE_SAME_BONE.load(core::sync::atomic::Ordering::Relaxed) {
                            hair_bone.filter(|&b| skeleton_bone_index(skel, b).is_some()).or(joint_ids.get(hj).copied().flatten())
                        } else {
                            joint_ids.get(hj).copied().flatten()
                        };
                        if let Some(head_id) = pick {
                            let used: Vec<u16> = c.map.clone();
                            let spare = if fit_face {
                                best_slot(&pal, &used, head_id).map(|(k, d, a)| {
                                    crate::log!("native_mesh: face slot {k}: old bone {:#x} rests {d:.3} m, {a:.0} deg from {head_id:#x}", orig_pal[k]);
                                    if let (Some((po, qo)), Some((pn, qn))) = (rest(orig_pal[k]), rest(head_id)) {
                                        slot_fix.push((ci, k as u16, po, qo, pn, qn));
                                    }
                                    k
                                })
                            } else {
                                (0..pal.len()).rev().find(|&k| !used.contains(&(k as u16)) && pal[k] == orig_pal[k] && orig_pal[k] != head_id)
                            };
                            if let (Some(k), Some(_)) = (spare, skeleton_bone_index(skel, head_id)) {
                                let old_slot = c.map[hj];
                                pal[k] = head_id;
                                for j in 0..c.map.len() {
                                    if j == hj || (c.map[j] == old_slot && asset.joint_parents.get(j).copied().flatten().map(|p| p as usize) == Some(hj)) {
                                        c.map[j] = k as u16;
                                        c.cost[j] = 0.0;
                                    }
                                }
                                crate::log!("native_mesh: comp[{}] palette slot {k} (bone {:#x}) now carries bone {:#x} for the face", c.idx, orig_pal[k], head_id);
                                let bp = |id: u32| skeleton_bone_index(skel, id).and_then(|i| binds.get(i as usize).copied().flatten());
                                if let (Some(a), Some(b)) = (bp(orig_pal[k]), bp(head_id)) {
                                    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
                                    crate::log!(
                                        "native_mesh: rest of old bone {:?} vs new {:?} (head {:?}): shift ({:.3},{:.3},{:.3})",
                                        a, b, joint_ids.get(hj).copied().flatten().and_then(bp), d[0], d[1], d[2]
                                    );
                                    if NATIVE_SLOT_SHIFT.load(core::sync::atomic::Ordering::Relaxed) {
                                        slot_shift.push((ci, k as u16, d));
                                    }
                                }
                                changed.push(hj);
                            }
                        }
                    }
                }
            }
            // twist: joints of ours that ride a forearm keep to its slot and cost; the slot of the game's own turning bone comes last (below).
            let rolls = roll_joints(asset, nj);
            let mut far_known = false;
            let mut far_before = (Some(ci) == face_ci && NATIVE_FAR_COPY.load(core::sync::atomic::Ordering::Relaxed)
                && NATIVE_PRIVATE.load(core::sync::atomic::Ordering::Relaxed))
                .then(|| (c.map.clone(), pal.clone(), changed.len()));
            if Some(ci) == face_ci && NATIVE_FAR_SAFE.load(core::sync::atomic::Ordering::Relaxed) {
                let entry = entries_ptr + c.idx * nm::COMP_ENTRY_STRIDE;
                let ids: Vec<u32> = joint_ids.iter().filter_map(|x| *x).collect();
                if let Some(far) = far_list(entry, &orig_pal, &ids) {
                    far_known = true;
                    for j in 0..nj {
                        let name = asset.joint_names.get(j).map(|s| s.as_str()).unwrap_or("");
                        let is_head = Some(j) == head_j;
                        let arm = ["L_UpperArm", "R_UpperArm", "L_Forearm", "R_Forearm", "L_Hand", "R_Hand"].iter().any(|t| t.eq_ignore_ascii_case(name));
                        if !(is_head || arm) || !recognised.get(j).copied().unwrap_or(false) {
                            continue;
                        }
                        let Some(Some(id)) = joint_ids.get(j).copied() else { continue };
                        let Some(t) = skeleton_bone_index(skel, id).map(|i| i as usize) else { continue };
                        let k = c.map[j] as usize;
                        if k >= orig_pal.len() || far.get(k) == Some(&orig_pal[k]) {
                            continue;
                        }
                        let used: Vec<usize> = (0..nj).map(|o| c.map[o] as usize).collect();
                        let pick = (0..orig_pal.len())
                            .filter(|&q| far.get(q) == Some(&orig_pal[q]) && pal[q] == orig_pal[q] && !used.contains(&q))
                            .filter_map(|q| {
                                let b = skeleton_bone_index(skel, orig_pal[q])? as usize;
                                let (d, a) = fit(orig_pal[q], id)?;
                                far_steady(name, &parents, b, t, d).or_else(|| far_safe_score(&parents, b, t, is_head, d, a)).map(|x| (q, x, d, a))
                            })
                            .min_by(|x, y| x.1.partial_cmp(&y.1).unwrap_or(core::cmp::Ordering::Equal));
                        let Some((q, _, d, a)) = pick else {
                            crate::log!("native_mesh: comp[{}] {name} slot {k} is {:x?} in the far list and no safe slot fits; left (native_far_safe)", c.idx, far.get(k));
                            continue;
                        };
                        // The head must turn up close, so its slot is pointed at the real bone (as
                        // Jason's face slot always was); so is one resting on the joint. Any other
                        // slot keeps its own bone, which is right near and far.
                        let point = is_head || d <= 0.001;
                        if point {
                            pal[q] = id;
                        }
                        // The old slot goes back to its own bone (nothing of ours uses it now).
                        pal[k] = orig_pal[k];
                        for o in 0..nj {
                            if c.map[o] as usize == k {
                                c.map[o] = q as u16;
                            }
                        }
                        changed.push(j);
                        crate::log!("native_mesh: comp[{}] {name}: slot {k} -> far-safe slot {q} (bone {:#x} in both lists, rests {d:.3} m, {a:.0} deg away; {}) (native_far_safe)", c.idx, orig_pal[q], if point { "near: the real bone" } else { "keeps its own bone" });
                    }
                }
            }
            // chest: see chest_slot. Near and far take that slot, with the slot's own bone.
            if far_known && far_before.is_some() {
                let entry = entries_ptr + c.idx * nm::COMP_ENTRY_STRIDE;
                let ids: Vec<u32> = joint_ids.iter().filter_map(|x| *x).collect();
                if let Some(j) = (0..nj).find(|&j| recognised.get(j).copied().unwrap_or(false) && asset.joint_names.get(j).is_some_and(|n| n.eq_ignore_ascii_case("Spine3"))) {
                    let k = c.map[j] as usize;
                    if let (Some(far), Some(Some(id))) = (far_list(entry, &orig_pal, &ids), joint_ids.get(j).copied()) {
                        let bone = |q: usize| skeleton_bone_index(skel, orig_pal[q]).map(|i| i as usize);
                        let spot = |q: usize| fit(orig_pal[q], id).is_some_and(|(d, a)| d <= 0.001 && a <= 0.5);
                        let q = skeleton_bone_index(skel, id).and_then(|t| chest_slot(k, &orig_pal, &far, t as usize, &parents, &bone, &spot));
                        if let Some(q) = q {
                            pal[k] = orig_pal[k];
                            pal[q] = orig_pal[q];
                            for o in 0..nj {
                                if c.map[o] as usize == k {
                                    c.map[o] = q as u16;
                                }
                            }
                            if let Some((near, near_pal, _)) = far_before.as_mut() {
                                chest_near(near, near_pal, &orig_pal, k, q);
                            }
                            crate::log!("native_mesh: comp[{}] Spine3: slot {k} -> slot {q} near and far (bone {:?} keeps its size, {:?} doesn't) (native_far_safe)", c.idx, bone(q), bone(k));
                        }
                    }
                }
            }
            for &(r, f, ..) in &rolls {
                c.map[r] = c.map[f];
                c.cost[r] = c.cost[f];
            }
            // far-copy: the slots chosen above go to the far copy only; the near mesh keeps its own.
            if let Some((mut map0, pal0, n0)) = far_before {
                let mut turning: Vec<(u16, u16)> = Vec::new();
                for &(r, f, ..) in &rolls {
                    map0[r] = map0[f];
                }
                if NATIVE_TWIST.load(core::sync::atomic::Ordering::Relaxed) && far_known && !rolls.is_empty() {
                    let mut said = String::new();
                    let far = far_list(entries_ptr + c.idx * nm::COMP_ENTRY_STRIDE, &orig_pal, &joint_ids.iter().filter_map(|x| *x).collect::<Vec<u32>>()).unwrap_or_default();
                    for &(r, f, h, lo, hi) in &rolls {
                        let near = roll_slot(&orig_pal, &pal0, &map0, &parents, &binds, [targets[f], targets[h]], [lo, hi], |id| skeleton_bone_index(skel, id).map(|i| i as usize));
                        if let Some((k, at)) = near {
                            map0[r] = k as u16;
                            if let Some(q) = far_roll(k, &orig_pal, &pal, &far) {
                                c.map[r] = q as u16;
                                said.push_str(&alloc::format!(" far {q}"));
                            }
                            turning.push((k as u16, c.map[r]));
                            said.push_str(&alloc::format!(" {}={k} ({:.0} %)", asset.joint_names[r], at * 100.0));
                        }
                    }
                    crate::log!("native_mesh: comp[{}] forearms turn with the hands: {} of {} joints on the game's own turning bones{said} (native_twist)", c.idx, turning.len(), rolls.len());
                }
                let mut moves: Vec<(u16, u16)> = Vec::new();
                for (a, b) in map0.iter().zip(c.map.iter()) {
                    if a != b && !moves.contains(&(*a, *b)) {
                        moves.push((*a, *b));
                    }
                }
                debug_assert!(turning.iter().all(|t| moves.iter().filter(|m| m.0 == t.0).count() <= 1));
                if !moves.is_empty() {
                    crate::log!("native_mesh: comp[{}] far-safe slots only on the far copy, near slots unchanged: {moves:?} (native_far_copy)", c.idx);
                    far_plan = Some((c.idx, moves, pal.clone()));
                }
                c.map = map0;
                pal = pal0;
                changed.truncate(n0);
            }
            if pal != orig_pal {
                let orig_u16: Vec<u16> = orig_pal.iter().map(|&id| skeleton_bone_index(skel, id).unwrap_or(-1) as u16).collect();
                let own_u16: Vec<u16> = pal.iter().map(|&id| skeleton_bone_index(skel, id).unwrap_or(0) as u16).collect();
                let names: Vec<&str> = changed.iter().filter_map(|&j| asset.joint_names.get(j).map(|s| s.as_str())).collect();
                crate::log!("native_mesh: comp[{}] helper slots now follow the real bones of {}", c.idx, names.join(" "));
                exact_pals.push((c.idx, c.model, pal, orig_pal, orig_u16, own_u16));
            }
        }
        let _ = (exact, &head_j);
        // Equal-cost ties go to the component with the most vertex-buffer room.
        let caps: Vec<f32> = cands
            .iter()
            .map(|c| (unsafe { rd::<u32>(c.vcl + nm::VCL_VERT_COUNT) } >> 10) as f32)
            .collect();
        let max_cap = caps.iter().cloned().fold(1.0f32, f32::max);
        let joint_host: Vec<usize> = (0..nj)
            .map(|j| {
                let mut best = (f32::MAX, 0usize);
                for (ci, c) in cands.iter().enumerate() {
                    if allowed != 0 && (allowed >> c.idx) & 1 == 0 {
                        continue;
                    }
                    let cst = c.cost.get(j).copied().unwrap_or(1e9) - 0.5 * caps[ci] / max_cap;
                    if cst < best.0 {
                        best = (cst, ci);
                    }
                }
                best.1
            })
            .collect();
        let jh_log: Vec<usize> = joint_host.iter().map(|&ci| cands[ci].idx).collect();
        {
            let names: Vec<String> = (0..nj)
                .map(|j| alloc::format!("{}:{}", asset.joint_names.get(j).map(|s| s.as_str()).unwrap_or("?"), jh_log[j]))
                .collect();
            crate::log!("native_mesh: joint -> comp {}", names.join(" "));
            let costs: Vec<String> = (0..nj)
                .filter(|&j| recognised.get(j).copied().unwrap_or(false))
                .map(|j| {
                    let per: Vec<String> = cands.iter().map(|c| alloc::format!("{}={:.1}", c.idx, c.cost.get(j).copied().unwrap_or(-1.0))).collect();
                    alloc::format!("{}[{}]", asset.joint_names.get(j).map(|s| s.as_str()).unwrap_or("?"), per.join(","))
                })
                .collect();
            crate::log!("native_mesh: joint costs {}", costs.join(" "));
        }

        // Match the same original helper IDs used by the animated leg parts. A spare
        // palette change cannot make an unrelated helper follow a leg on this runtime.
        let motion_pair=if !WEIGHTS.is_empty() && asset.indices.len()==17010*3 && asset.positions.len()*8==WEIGHTS.len() && NATIVE_SPARE_SLOTS.load(core::sync::atomic::Ordering::Relaxed)==34 && [1,5,7,8,12,13].iter().all(|i|cands.iter().any(|c|c.idx==*i)) {
            let leg=cands.iter().position(|c|c.idx==7)?;
            let body=cands.iter().position(|c|c.idx==8)?;
            let mut matched=true;
            for (j,name) in asset.joint_names.iter().enumerate() {
                let upper=matches!(name.as_str(),"Hips"|"L_Thigh"|"R_Thigh");
                if !upper && !matches!(name.as_str(),"L_Calf"|"R_Calf"|"L_Foot"|"R_Foot"|"L_Toe"|"R_Toe"){continue;}
                let base=cands.iter().find(|c|c.idx==if upper {12}else{13})?;
                let ids=model_palette(base.model);
                let Some(&id)=ids.get(base.map[j] as usize) else {continue};
                for ci in [leg,body] {
                    if ci==body && !upper {continue;}
                    let c=&mut cands[ci];
                    let orig=model_palette(c.model);
                    if let Some(k)=orig.iter().position(|&v|v==id) {
                        c.map[j]=k as u16;
                    } else if ci==leg && upper && c.cost[j]>4.0 {matched=false;}
                    let k=c.map[j] as usize;
                    crate::log!("Motion link {} {} source={id:x} actual={:x} k={k}",c.idx,name,orig[k]);
                }
            }
            matched.then_some((leg,body))
        } else {None};
        let private_copy = motion_pair.is_some() || NATIVE_PRIVATE.load(core::sync::atomic::Ordering::Relaxed);
        if private_copy && motion_pair.is_none() {
            crate::log!("native_mesh: private mesh copies for this model (native_private)");
        }
        // Room in each host's buffers, and what our vertices and triangles take there.
        let room: Vec<(usize, usize, usize)> = cands.iter().map(|c| host_buffer_room(c.vcl, &c.gd)).collect();
        let full_detail = private_copy && motion_pair.is_none() && NATIVE_FULL_DETAIL.load(core::sync::atomic::Ordering::Relaxed);
        let cap: Vec<(usize, usize)> = room.iter().map(|r| if full_detail { (FULL_ROOM.max(r.0), FULL_ROOM.max(r.1)) } else { (r.0, r.1) }).collect();
        if full_detail {
            crate::log!("full detail: {} triangles, {} points; room per piece {} KB (native_full_detail)", asset.indices.len() / 3, asset.positions.len(), FULL_ROOM >> 10);
        }
        let vpv: Vec<f32> = cands
            .iter()
            .map(|c| unsafe { SoaTemplate::from_live(c.gd.vdecl, c.gd.vb) }.map_or(100.0, |t| vb_bytes_per_vertex(&t)))
            .collect();
        let md_per_tri = |a: &GlbAsset| -> f32 {
            // Block lists take 7 to 8 bytes a triangle; working it out for a big model costs time at the swap, and the points fill a block first.
            if full_detail {
                return 8.0;
            }
            let tris = (a.indices.len() / 3).max(1);
            let pack = NativeMeshPack::from_glb(a, |_| 0);
            build_rage_meshlet_buf(&pack).map_or(6.0, |(w, _)| (w.len() * 4) as f32 / tris as f32)
        };
        let host_ok = |ci: usize| allowed == 0 || (allowed >> cands[ci].idx) & 1 != 0;
        let budgets = |mpt: f32, vpt: f32, scale: &[f32]| -> Vec<usize> {
            (0..cands.len())
                .map(|ci| {
                    if !host_ok(ci) {
                        return 0;
                    }
                    let (vb, md) = cap[ci];
                    let by_md = md as f32 / mpt.max(0.5);
                    let by_vb = vb as f32 / (vpv[ci] * vpt).max(1.0);
                    (0.92 * scale[ci] * by_md.min(by_vb)) as usize
                })
                .collect()
        };

        // A mesh bigger than all the room there is gets simplified to fit.
        let total_tris = asset.indices.len() / 3;
        let mpt0 = md_per_tri(asset);
        let vpt0 = asset.positions.len() as f32 / total_tris.max(1) as f32;
        let room_tris: usize = budgets(mpt0, vpt0, &alloc::vec![1.0; cands.len()]).iter().sum();
        let simplified;
        let asset: &GlbAsset = if total_tris > room_tris {
            let target = room_tris * 9 / 10;
            let follow: Vec<u32> = targets.iter().map(|t| t.map_or(u32::MAX, |t| t as u32)).collect();
            simplified = asset.simplified(target, &follow);
            set_install_note(alloc::format!(
                "the model has {total_tris} triangles, the character's buffers hold about {room_tris}: simplified to {} triangles ({} vertices)",
                simplified.indices.len() / 3,
                simplified.positions.len()
            ));
            &simplified
        } else {
            *LAST_INSTALL_NOTE.lock() = String::new();
            asset
        };

        // Per-vertex data in bind/vertex space, weights sorted.
        let n = asset.positions.len();
        let mut pos_lo = [f32::MAX; 3];
        let mut pos_hi = [f32::MIN; 3];
        let mut vs_lo = [f32::MAX; 3];
        let mut vs_hi = [f32::MIN; 3];
        let mut non_finite = 0usize;
        // Per-joint retarget: the one rigid fit leaves each joint a few cm off the game's bone,
        // and a hand bound 5 cm from the wrist swings away from the sleeve once the arm bends.
        // Every vertex moves by its joints' offsets (game bone - fitted joint), weighted.
        let mut joint_delta: Vec<Option<[f32; 3]>> = alloc::vec![None; nj];
        let retarget_full = NATIVE_RETARGET.load(core::sync::atomic::Ordering::Relaxed);
        let retarget_arms = !retarget_full && NATIVE_RETARGET_ARMS.load(core::sync::atomic::Ordering::Relaxed);
        if retarget_full || retarget_arms {
            for j in 0..nj {
                if !recognised.get(j).copied().unwrap_or(false) {
                    continue;
                }
                let (Some(Some(t)), Some(g)) = (targets.get(j), gjoints.get(j)) else { continue };
                let Some(b) = binds.get(*t).copied().flatten() else { continue };
                let f = map.apply(*g);
                let mut d = [b[0] - f[0], b[1] - f[1], b[2] - f[2]];
                let len = glb::sqrt_f32(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
                if len > 0.15 {
                    d = d.map(|x| x * 0.15 / len);
                }
                joint_delta[j] = Some(d);
            }
            for _ in 0..16 {
                let mut changed = false;
                for j in 0..nj {
                    if joint_delta[j].is_none() {
                        if let Some(p) = asset.joint_parents.get(j).copied().flatten().map(|p| p as usize) {
                            if let Some(d) = joint_delta.get(p).copied().flatten() {
                                joint_delta[j] = Some(d);
                                changed = true;
                            }
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
            let worst: Vec<String> = (0..nj)
                .filter(|&j| recognised.get(j).copied().unwrap_or(false))
                .filter_map(|j| joint_delta[j].map(|d| (j, glb::sqrt_f32(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]))))
                .map(|(j, l)| alloc::format!("{}:{:.3}", asset.joint_names.get(j).map(|s| s.as_str()).unwrap_or("?"), l))
                .collect();
            crate::log!("native_mesh: retarget offsets (m) {}", worst.join(" "));
            if retarget_arms {
                for j in 0..nj {
                    let name = asset.joint_names.get(j).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
                    if !(name.contains("arm") || name.contains("hand") || name.contains("finger")) {
                        joint_delta[j] = None;
                    }
                }
                crate::log!("native_mesh: retarget limited to arms, hands and fingers");
            }
        }
        // Re-pose: her mesh is modelled in its own rest pose (arms raised), the game skins it
        // from the character's rest pose (arms lower), so every pose kept her arms out by the
        // difference. Each joint is turned (parent first) so its bone points where the game's
        // bone points at rest, and every vertex follows its joints (weighted).
        let repose: Vec<Option<([[f32; 3]; 3], [f32; 3], [f32; 3])>> = if NATIVE_REPOSE.load(core::sync::atomic::Ordering::Relaxed) {
            fn mm(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
                let mut r = [[0.0f32; 3]; 3];
                for i in 0..3 {
                    for j in 0..3 {
                        r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
                    }
                }
                r
            }
            fn mv(a: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
                [
                    a[0][0] * v[0] + a[0][1] * v[1] + a[0][2] * v[2],
                    a[1][0] * v[0] + a[1][1] * v[1] + a[1][2] * v[2],
                    a[2][0] * v[0] + a[2][1] * v[1] + a[2][2] * v[2],
                ]
            }
            fn norm(v: [f32; 3]) -> Option<[f32; 3]> {
                let l = glb::sqrt_f32(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
                (l > 1e-5).then(|| [v[0] / l, v[1] / l, v[2] / l])
            }
            fn rot(a: [f32; 3], b: [f32; 3]) -> [[f32; 3]; 3] {
                let v = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
                let c = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                if c < -0.999 {
                    return id;
                }
                let k = [[0.0, -v[2], v[1]], [v[2], 0.0, -v[0]], [-v[1], v[0], 0.0]];
                let k2 = mm(&k, &k);
                let f = 1.0 / (1.0 + c);
                let mut r = id;
                for i in 0..3 {
                    for j in 0..3 {
                        r[i][j] += k[i][j] + k2[i][j] * f;
                    }
                }
                r
            }
            let gb: Vec<[f32; 3]> = (0..nj).map(|j| map.apply(gjoints.get(j).copied().unwrap_or([0.0; 3]))).collect();
            let bind_of = |j: usize| -> Option<[f32; 3]> {
                if !recognised.get(j).copied().unwrap_or(false) {
                    return None;
                }
                let t = targets.get(j).copied().flatten()?;
                binds.get(t).copied().flatten()
            };
            let parent = |j: usize| asset.joint_parents.get(j).copied().flatten().map(|p| p as usize);
            let child_of = |j: usize| -> Option<usize> {
                let kids: Vec<usize> = (0..nj).filter(|&c| parent(c) == Some(j) && bind_of(c).is_some()).collect();
                let name = |c: usize| asset.joint_names.get(c).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
                kids.iter().copied().find(|&c| name(c).contains("spine"))
                    .or_else(|| kids.iter().copied().find(|&c| name(c).contains("head")))
                    .or_else(|| (kids.len() == 1).then(|| kids[0]))
            };
            let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            let mut out: Vec<Option<([[f32; 3]; 3], [f32; 3], [f32; 3])>> = alloc::vec![None; nj];
            // Parents first: repeat until every joint whose parent is done is done.
            for _ in 0..64 {
                let mut progress = false;
                for j in 0..nj {
                    if out[j].is_some() {
                        continue;
                    }
                    let (pr, pnew) = match parent(j) {
                        Some(p) => match out[p] {
                            Some((r, o, n)) => (r, {
                                let d = [gb[j][0] - o[0], gb[j][1] - o[1], gb[j][2] - o[2]];
                                let rd = mv(&r, d);
                                [n[0] + rd[0], n[1] + rd[1], n[2] + rd[2]]
                            }),
                            None => continue,
                        },
                        None => (id, gb[j]),
                    };
                    let mut r = pr;
                    if let (Some(c), Some(bj)) = (child_of(j), bind_of(j)) {
                        if let Some(bc) = bind_of(c) {
                            let cur = mv(&pr, [gb[c][0] - gb[j][0], gb[c][1] - gb[j][1], gb[c][2] - gb[j][2]]);
                            if let (Some(a), Some(b)) = (norm(cur), norm([bc[0] - bj[0], bc[1] - bj[1], bc[2] - bj[2]])) {
                                r = mm(&rot(a, b), &pr);
                            }
                        }
                    }
                    // The global fit already sets the pelvis orientation. The very short
                    // pelvis-to-Spine0 vector can point nearly horizontally on Lucia.
                    // Using it as an up axis rolled Holo's belt and tail by 80 degrees.
                    if parent(j).is_none() && asset.joint_names.get(j).is_some_and(|name| name.eq_ignore_ascii_case("Hips")) {
                        r = id;
                    }
                    // Carry the original joint spacing through each rotation.
                    out[j] = Some((r, gb[j], pnew));
                    progress = true;
                }
                if !progress {
                    break;
                }
            }
            let turned: Vec<String> = (0..nj)
                .filter(|&j| recognised.get(j).copied().unwrap_or(false))
                .filter_map(|j| {
                    let (r, _, _) = out[j]?;
                    let tr = (r[0][0] + r[1][1] + r[2][2] - 1.0) * 0.5;
                    let deg = libm_acos(tr.clamp(-1.0, 1.0)) * 57.2958;
                    Some(alloc::format!("{}:{:.0}", asset.joint_names.get(j).map(|s| s.as_str()).unwrap_or("?"), deg))
                })
                .collect();
            crate::log!("native_mesh: re-posed to the game's rest pose (deg) {}", turned.join(" "));
            out
        } else {
            Vec::new()
        };
        // Fit the arms: each recognised arm and hand joint moves from its re-posed place onto
        // the game's joint (at most 15 cm). Children such as fingers follow their parent.
        // Other joints count as zero, so the shoulders blend into the torso.
        let fit_arms = !repose.is_empty() && !retarget_full && !retarget_arms
            && NATIVE_FIT_ARMS.load(core::sync::atomic::Ordering::Relaxed);
        if fit_arms {
            let mut fitted: Vec<String> = Vec::new();
            for j in 0..nj {
                if !recognised.get(j).copied().unwrap_or(false) {
                    continue;
                }
                let name = asset.joint_names.get(j).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
                if !(name.contains("arm") || name.contains("hand")) {
                    continue;
                }
                let Some(Some((_, _, now))) = repose.get(j).copied() else { continue };
                let Some(native) = targets.get(j).copied().flatten().and_then(|t| binds.get(t).copied().flatten()) else { continue };
                let mut d = [native[0] - now[0], native[1] - now[1], native[2] - now[2]];
                let len = glb::sqrt_f32(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
                if !len.is_finite() {
                    continue;
                }
                if len > 0.15 {
                    d = d.map(|x| x * 0.15 / len);
                }
                joint_delta[j] = Some(d);
                fitted.push(alloc::format!("{}:{:.3}", asset.joint_names.get(j).map(|s| s.as_str()).unwrap_or("?"), len));
            }
            for _ in 0..16 {
                let mut changed = false;
                for j in 0..nj {
                    if joint_delta[j].is_none() {
                        if let Some(p) = asset.joint_parents.get(j).copied().flatten().map(|p| p as usize) {
                            if let Some(d) = joint_delta.get(p).copied().flatten() {
                                joint_delta[j] = Some(d);
                                changed = true;
                            }
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
            crate::log!("native_mesh: arm joints fitted to the game's (m) {}; hand patches off", fitted.join(" "));
        }
        let repose_vec = |vi: usize, f: [f32; 3], dir: bool| -> [f32; 3] {
            if repose.is_empty() {
                return f;
            }
            let w = asset.weights.get(vi).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
            let js = asset.joints.get(vi).copied().unwrap_or([0; 4]);
            let mut acc = [0.0f32; 3];
            let mut ws = 0.0f32;
            for k in 0..4 {
                if w[k] <= 0.0 {
                    continue;
                }
                let Some(Some((r, o, n))) = repose.get(js[k] as usize).copied() else { continue };
                let d = if dir { f } else { [f[0] - o[0], f[1] - o[1], f[2] - o[2]] };
                let rd = [
                    r[0][0] * d[0] + r[0][1] * d[1] + r[0][2] * d[2],
                    r[1][0] * d[0] + r[1][1] * d[1] + r[1][2] * d[2],
                    r[2][0] * d[0] + r[2][1] * d[1] + r[2][2] * d[2],
                ];
                for a in 0..3 {
                    acc[a] += w[k] * if dir { rd[a] } else { n[a] + rd[a] };
                }
                ws += w[k];
            }
            if ws > 0.0 { [acc[0] / ws, acc[1] / ws, acc[2] / ws] } else { f }
        };
        // Only wing UVs occupy the lower-left quadrant. Transform both poses
        // through the same rest rotations, then blend the difference in vertex space.
        let mut folds=alloc::vec![[0f32;3];n];
        let mut aim_offsets=alloc::vec![[0f32;3];n];
        let mut relaxed=alloc::vec![[0f32;3];n];
        let mut right_grip=alloc::vec![false;n];
        // Keep the settled armrest pose. Translate each hand onto its native
        // pivot during aim, spreading the correction from elbow to cuff.
        // Not needed while the arm joints are fitted.
        if motion_pair.is_some() && !fit_arms {
            for hand in [8usize,12] {
                let Some((_,_,rest))=repose.get(hand).copied().flatten() else {continue};
                let Some(native)=targets.get(hand).copied().flatten().and_then(|t|binds.get(t).copied().flatten()) else {continue};
                let delta=bind_to_vertex_space([native[0]-rest[0],native[1]-rest[1],native[2]-rest[2]]);
                if !delta.iter().all(|v|v.is_finite() && v.abs()<0.16){continue;}
                let elbow=gjoints[hand-1][0].abs();
                let wrist=gjoints[hand][0].abs();
                if wrist<=elbow {continue;}
                let mut count=0usize;
                for (i,p) in asset.positions.iter().enumerate(){
                    let js=asset.joints[i];
                    let w=asset.weights[i];
                    let mut influence=0f32;
                    for k in 0..4 {
                        if js[k] as usize==hand || js[k] as usize==hand-1 {influence+=w[k];}
                    }
                    let t=((p[0].abs()-elbow)/(wrist-elbow)).clamp(0.,1.);
                    let a=t*t*(3.-2.*t)*influence.clamp(0.,1.);
                    if a<=0. {continue;}
                    for k in 0..3 {aim_offsets[i][k]+=delta[k]*a;}
                    // Rest the wrists slightly inward and down. Rigid translation past
                    // the cuff keeps the hand, bracelet and membrane attached.
                    right_grip[i]=hand==12; // Muspo R_Hand and R_Forearm
                    relaxed[i]=bind_to_vertex_space([if hand==8 {-0.028*a}else{0.028*a},0.,-0.032*a]);
                    count+=1;
                }
                crate::log!("Muspo aim wrist {} correction {:?} affected {}",hand,delta,count);
            }
        }
        if motion_pair.is_some(){
            for (i,&p) in asset.positions.iter().enumerate(){
                let data:&[u8]=&[];
                let mut tucked=p;
                for k in 0..3 {
                    let at=12*i+4*k;
                    tucked[k]+=f32::from_le_bytes(data[at..at+4].try_into().ok()?);
                }
                if tucked==p {continue;}
                let target=bind_to_vertex_space(repose_vec(i,map.apply(tucked),false));
                let base=bind_to_vertex_space(repose_vec(i,map.apply(p),false));
                for k in 0..3 {folds[i][k]=target[k]-base[k];}
            }
        }
        let vs: Vec<[f32; 3]> = asset
            .positions
            .iter()
            .enumerate()
            .map(|(vi, &p)| {
                if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
                    non_finite += 1;
                    return [0.0, 0.0, 0.0];
                }
                for a in 0..3 {
                    pos_lo[a] = pos_lo[a].min(p[a]);
                    pos_hi[a] = pos_hi[a].max(p[a]);
                }
                let mut f = repose_vec(vi, map.apply(p), false);
                let idle=bind_to_vertex_space(relaxed[vi]);
                for k in 0..3 { f[k]+=idle[k]; }
                if joint_delta.iter().any(|d| d.is_some()) {
                    let w = asset.weights.get(vi).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
                    let js = asset.joints.get(vi).copied().unwrap_or([0; 4]);
                    let mut acc = [0.0f32; 3];
                    let mut wsum = 0.0f32;
                    for k in 0..4 {
                        if w[k] > 0.0 {
                            if let Some(d) = joint_delta.get(js[k] as usize).copied().flatten() {
                                for a in 0..3 {
                                    acc[a] += w[k] * d[a];
                                }
                                wsum += w[k];
                            }
                        }
                    }
                    if retarget_arms || fit_arms {
                        // Joints without an offset count as zero, so the blend into the torso is smooth.
                        wsum = w.iter().filter(|x| **x > 0.0).sum::<f32>();
                    }
                    if wsum > 0.0 {
                        for a in 0..3 {
                            f[a] += acc[a] / wsum;
                        }
                    }
                }
                let b = bind_to_vertex_space(f);
                if !b[0].is_finite() || !b[1].is_finite() || !b[2].is_finite() {
                    non_finite += 1;
                    return [0.0, 0.0, 0.0];
                }
                for a in 0..3 {
                    vs_lo[a] = vs_lo[a].min(b[a]);
                    vs_hi[a] = vs_hi[a].max(b[a]);
                }
                b
            })
            .collect();
        crate::log!(
            "native_mesh: glb->bind scale={:.4} axis={:?} sign={:?} t=({:.3},{:.3},{:.3}) err={:.4}m mirrors={} joints={} pos_aabb=({:.2}..{:.2},{:.2}..{:.2},{:.2}..{:.2}) vs_aabb=({:.2}..{:.2},{:.2}..{:.2},{:.2}..{:.2}){}",
            map.scale,
            map.axis,
            map.sign,
            map.t[0],
            map.t[1],
            map.t[2],
            map.err,
            map.mirrors(),
            pairs.len(),
            pos_lo[0], pos_hi[0], pos_lo[1], pos_hi[1], pos_lo[2], pos_hi[2],
            vs_lo[0], vs_hi[0], vs_lo[1], vs_hi[1], vs_lo[2], vs_hi[2],
            if non_finite > 0 { alloc::format!(" non_finite={non_finite}") } else { String::new() }
        );
        let vs_ext = [vs_hi[0] - vs_lo[0], vs_hi[1] - vs_lo[1], vs_hi[2] - vs_lo[2]];
        if !vs_lo[0].is_finite()
            || !vs_hi[0].is_finite()
            || vs_ext[0] > 15.0
            || vs_ext[1] > 15.0
            || vs_ext[2] > 15.0
        {
            set_install_note(alloc::format!(
                "fitted mesh bounds are too large ({:.1}m x {:.1}m x {:.1}m)",
                vs_ext[0], vs_ext[1], vs_ext[2]
            ));
            return None;
        }
        let nvs: Vec<[f32; 3]> =
            (0..n).map(|i| bind_to_vertex_space(repose_vec(i, map.apply_dir(asset.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0])), true))).collect();
        // Forearms: no part has the forearm bone, only an elbow helper that turns about half as
        // far, so a bent arm left the hand (on its exact bone) floating off the sleeve. Along the
        // forearm each vertex's forearm weight is shared with the hand by how far toward the
        // wrist it is, so the sleeve reaches the hand whatever the elbow does.
        let jidx = |name: &str| asset.joint_names.iter().position(|n| n.eq_ignore_ascii_case(name));
        let mut forearm_blend: Vec<(usize, usize, [f32; 3], [f32; 3])> = Vec::new();
        if NATIVE_FOREARM_BLEND.load(core::sync::atomic::Ordering::Relaxed) {
            for (fa, hd) in [("L_Forearm", "L_Hand"), ("R_Forearm", "R_Hand")] {
                let (Some(f), Some(h)) = (jidx(fa), jidx(hd)) else { continue };
                let inexact = cands.iter().all(|c| c.cost.get(f).copied().unwrap_or(0.0) > 0.0);
                let hand_ok = cands.iter().any(|c| c.cost.get(h).copied().unwrap_or(1.0) == 0.0);
                if let (true, true, Some(e), Some(w)) = (inexact, hand_ok, gjoints.get(f).copied(), gjoints.get(h).copied()) {
                    forearm_blend.push((f, h, e, w));
                }
            }
            if !forearm_blend.is_empty() {
                crate::log!("native_mesh: forearm weights shared with the hand on {} arm(s)", forearm_blend.len());
            }
        }
        let mut wsorted: Vec<([f32; 4], [u16; 4])> = Vec::with_capacity(n);
        for i in 0..n {
            let mut w = asset.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
            let mut j = asset.joints.get(i).copied().unwrap_or([0; 4]);
            for &(f, h, e, wr) in &forearm_blend {
                let Some(kf) = (0..4).find(|&k| j[k] as usize == f && w[k] > 0.0) else { continue };
                let p = asset.positions.get(i).copied().unwrap_or(e);
                let d = [wr[0] - e[0], wr[1] - e[1], wr[2] - e[2]];
                let dd = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).max(1e-6);
                let t = (((p[0] - e[0]) * d[0] + (p[1] - e[1]) * d[1] + (p[2] - e[2]) * d[2]) / dd).clamp(0.0, 1.0);
                let moved = w[kf] * t;
                if moved <= 0.0 {
                    continue;
                }
                let kh = (0..4)
                    .find(|&k| j[k] as usize == h && w[k] > 0.0)
                    .or_else(|| (0..4).find(|&k| w[k] <= 0.0))
                    .or_else(|| (0..4).filter(|&k| k != kf).min_by(|&a, &b| w[a].partial_cmp(&w[b]).unwrap_or(core::cmp::Ordering::Equal)));
                let Some(kh) = kh else { continue };
                if j[kh] as usize != h {
                    // Taking over a slot: its weight goes to the forearm entry.
                    w[kf] += w[kh];
                    w[kh] = 0.0;
                    j[kh] = h as u16;
                }
                w[kf] -= moved;
                w[kh] += moved;
            }
            let mut order = [0usize, 1, 2, 3];
            order.sort_by(|&a, &b| w[b].partial_cmp(&w[a]).unwrap_or(core::cmp::Ordering::Equal));
            let mut ws = order.map(|k| w[k]);
            let js = order.map(|k| j[k]);
            if ws[0] <= 0.0 {
                ws = [1.0, 0.0, 0.0, 0.0];
            }
            wsorted.push((ws, js));
        }
        // A baked or caller-shared texture goes with the .glb's own UVs; only without one do the
        // UVs index a palette of its vertex colours.
        let palette = (baked.is_none() && shared.is_none() && !asset.colors.is_empty()).then(|| build_color_palette(&asset.colors));
        let uvs: Vec<[f32; 2]> = match palette.as_ref() {
            Some((_, slots)) => slots.iter().map(|&k| [(k as f32 + 0.5) / 256.0, 0.5]).collect(),
            None => asset.uvs.clone(),
        };
        let flip = map.mirrors() != NATIVE_FLIP_WINDING.load(core::sync::atomic::Ordering::Relaxed);

        // Triangles grouped by the game bone their first vertex follows most, so a limb, a tail
        // or a wing lands on one host whenever there is room; each group's cost on a host is the
        // worst palette cost of any joint its vertices use.
        let tri_count = asset.indices.len() / 3;
        let mut group_of_bone: Vec<(u32, usize)> = Vec::new();
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut group_cost: Vec<Vec<f32>> = Vec::new();
        // The head part's shaders draw the face from per-character textures we can't reach (a
        // dark grey mask): only the eyes stay there, the rest of the head goes to a body part.
        let head_joint = asset.joint_names.iter().position(|n| n.eq_ignore_ascii_case("head"));
        let head_key = head_joint.and_then(|j| targets.get(j).copied().flatten()).map(|b| b as u32);
        let head_ci = head_ci_pre.or_else(|| head_joint.and_then(|j| {
            (0..cands.len()).min_by(|&a, &b| {
                let ca = cands[a].cost.get(j).copied().unwrap_or(1e9);
                let cb = cands[b].cost.get(j).copied().unwrap_or(1e9);
                ca.partial_cmp(&cb).unwrap_or(core::cmp::Ordering::Equal)
            })
        }));
        let head_on_body = NATIVE_HEAD_ON_BODY.load(core::sync::atomic::Ordering::Relaxed) && cands.len() > 1;
        // Arms stay whole on the part where the hands and forearms follow their real bones (on
        // the head part the upper arm, forearm and clavicle share one helper and barely swing).
        let arm_names = ["L_Clavicle", "L_UpperArm", "L_Forearm", "L_Hand", "R_Clavicle", "R_UpperArm", "R_Forearm", "R_Hand"];
        let arm_j: Vec<usize> = arm_names.iter().filter_map(|n| asset.joint_names.iter().position(|x| x.eq_ignore_ascii_case(n))).collect();
        let arm_ci = (0..cands.len()).find(|&ci| {
            ["L_Forearm", "L_Hand", "R_Forearm", "R_Hand"].iter().all(|n| {
                asset.joint_names.iter().position(|x| x.eq_ignore_ascii_case(n)).is_some_and(|j| cands[ci].cost.get(j).copied().unwrap_or(1.0) == 0.0)
            })
        });
        let is_arm_joint = |j: usize| -> bool {
            let mut cur = Some(j);
            for _ in 0..8 {
                let Some(c) = cur else { return false };
                if arm_j.contains(&c) {
                    return true;
                }
                cur = asset.joint_parents.get(c).copied().flatten().map(|p| p as usize);
            }
            false
        };
        let arm_keys: Vec<u32> = (0..nj).filter(|&j| is_arm_joint(j)).filter_map(|j| targets.get(j).copied().flatten().map(|b| b as u32)).collect();
        let want_arm = NATIVE_ARM_COMP.load(core::sync::atomic::Ordering::Relaxed);
        let arm_ci = cands.iter().position(|c| c.idx as u32 == want_arm).or(arm_ci);
        let arm_at = NATIVE_ARM_AT.lock().clone();
        let arm_ci = arm_at.strip_prefix('@').and_then(|b| part_for_bone(b)).or(arm_ci);
        if let Some(a) = arm_ci {
            crate::log!("native_mesh: arms kept on comp[{}]", cands[a].idx);
        }
        let head_all_body = NATIVE_HEAD_ALL_BODY.load(core::sync::atomic::Ordering::Relaxed);
        let mut at_waist = 0usize;
        for (ti, t) in asset.indices.chunks_exact(3).enumerate() {
            let mut key = targets.get(wsorted[t[0] as usize].1[0] as usize).copied().flatten().map_or(u32::MAX, |b| b as u32);
            if asset.joint_names.get(wsorted[t[0] as usize].1[0] as usize).is_some_and(|n| n.eq_ignore_ascii_case("Hips")) {
                if let Some(b) = waist_joint([wsorted[t[0] as usize], wsorted[t[1] as usize], wsorted[t[2] as usize]], &asset.joint_names).and_then(|j| targets.get(j).copied().flatten()) {
                    key = b as u32;
                    at_waist += 1;
                }
            }
            let mut off_head = false;
            let on_head = head_on_body && Some(key) == head_key;
            if head_on_body && Some(key) == head_key {
                let uv = uvs.get(t[0] as usize).copied().unwrap_or([0.0, 0.0]);
                // The face and mouth texels of the atlas (bottom right quadrant, left half); hair,
                // ears and eyes stay on the head part.
                // Hair blended onto the spine goes with the body too: the head part has no spine
                // bone, so its share of the blend would ride a neck bone and kink the strands.
                let mixed = t.iter().any(|&v| {
                    let (ws, js) = wsorted[v as usize];
                    (0..4).any(|k| ws[k] > 0.0 && targets.get(js[k] as usize).copied().flatten().map(|b| b as u32) != head_key)
                });
                // With the whole head on the body part, the eyes (their own texels, right of the
                // face) stay on the head part: it must keep drawing something of hers, or the
                // game keeps showing the original head through it.
                let eye = uv[0] > 0.78 && uv[0] < 0.98 && uv[1] > 0.5 && uv[1] < 0.75;
                let face = if head_all_body { !eye } else { mixed || (uv[0] > 0.5 && uv[0] < 0.76 && uv[1] > 0.5) };
                if face {
                    key |= 0x8000_0000;
                    off_head = true;
                }
            }
            let g = match group_of_bone.iter().find(|(b, _)| *b == key) {
                Some(&(_, g)) => g,
                None => {
                    groups.push(Vec::new());
                    group_cost.push(alloc::vec![0.0; cands.len()]);
                    group_of_bone.push((key, groups.len() - 1));
                    groups.len() - 1
                }
            };
            groups[g].push(ti);
            let group_pin = if off_head {
                None
            } else {
                let name = (0..nj)
                    .find(|&j| targets.get(j).copied().flatten().map(|b| b as u32) == Some(key))
                    .and_then(|j| asset.joint_names.get(j));
                name.and_then(|n| {
                    pin_at
                        .iter()
                        .find(|(p, _)| p.eq_ignore_ascii_case(n))
                        .map(|(_, c)| *c)
                        .or_else(|| NATIVE_PIN.lock().iter().find(|(p, _)| p.eq_ignore_ascii_case(n)).map(|(_, c)| *c))
                })
            };
            for (ci, c) in cands.iter().enumerate() {
                let mut worst = group_cost[g][ci];
                for &v in t {
                    let (ws, js) = wsorted[v as usize];
                    for k in 0..4 {
                        // A weight of a few percent barely moves the vertex: it doesn't rule a part out.
                        if ws[k] > 0.02 {
                            worst = worst.max(c.cost.get(js[k] as usize).copied().unwrap_or(1e9));
                        }
                    }
                }
                // The face goes to its part (head bone in its palette), the rest of the head stays.
                let pin = match (off_head, face_ci) {
                    (true, Some(f)) => ci != f,
                    (true, None) => Some(ci) == head_ci,
                    (false, Some(_)) => on_head && Some(ci) != head_ci,
                    (false, None) => false,
                };
                let arm_pin = arm_ci.is_some_and(|a| a != ci) && arm_keys.contains(&(key & 0x7FFF_FFFF)) && !off_head;
                let user_pin = group_pin.is_some_and(|p| p != c.idx as u32);
                let avoid = (NATIVE_AVOID_MASK.load(core::sync::atomic::Ordering::Relaxed) >> cands[ci].idx.min(31)) & 1 != 0;
                group_cost[g][ci] = worst + if pin || arm_pin || user_pin { 1000.0 } else { 0.0 } + if avoid { 50.0 } else { 0.0 };
            }
        }

        if at_waist > 0 {
            crate::log!("native_mesh: waist: {at_waist} triangles that start on the hips and follow the spine too go with the spine");
        }
        // Build every part first (nothing is written yet); a part that comes out bigger than its
        // host's room shrinks that host's budget and the split is done again.
        struct Built {
            order:Vec<u32>,
            ci: usize,
            order_len: usize,
            tris: usize,
            vb: BuiltSoaVb,
            md_words: Vec<u32>,
            md_hdr: u64,
        }
        let mpt = md_per_tri(asset);
        let vpt = n as f32 / tri_count.max(1) as f32;
        let mut scale = alloc::vec![1.0f32; cands.len()];
        let mut built_parts: Vec<Built> = Vec::new();
        let mut last_tri_host: Vec<usize> = Vec::new();
        let mut fitted = false;
        for _attempt in 0..7 {
            let budget = budgets(mpt, vpt, &scale);
            {
                let b: Vec<String> = cands.iter().zip(&budget).map(|(c, b)| alloc::format!("comp[{}]={}", c.idx, b)).collect();
                crate::log!("native_mesh: room (tris) {} for {} tris", b.join(" "), tri_count);
            }
            // Muspo is packed offline in two adjacency-ordered ranges (topology.py).
            let tri_host: Vec<usize> = if let Some((leg,body))=motion_pair {
                if _attempt!=0 || n!=13571 {break;}
                // The lower outfit palette cannot drive arm-weighted wing roots.
                asset.indices.chunks_exact(3).enumerate().map(|(i,tri)|{
                    let wing=tri.iter().any(|&v|asset.uvs.get(v as usize).is_some_and(|uv|uv[0]<0.5 && uv[1]>0.5));
                    if i<4369 && !wing {leg}else{body}
                }).collect()
            } else if let Some(t)=assign_groups(&groups,&group_cost,&budget,tri_count) {t} else {break;};
            last_tri_host = tri_host.clone();
            {
                let mut summary: Vec<String> = Vec::new();
                for (g, tris) in groups.iter().enumerate() {
                    let key = group_of_bone.iter().find(|(_, gi)| *gi == g).map_or(u32::MAX, |(b, _)| *b);
                    let name = (0..nj)
                        .find(|&j| targets.get(j).copied().flatten().map(|b| b as u32) == Some(key & 0x7FFF_FFFF))
                        .and_then(|j| asset.joint_names.get(j).map(|s| s.as_str()))
                        .unwrap_or("?");
                    let mut per: Vec<(usize, usize)> = Vec::new();
                    for &t in tris {
                        let h = cands[tri_host[t]].idx;
                        match per.iter_mut().find(|p| p.0 == h) {
                            Some(p) => p.1 += 1,
                            None => per.push((h, 1)),
                        }
                    }
                    let per: Vec<String> = per.iter().map(|(h, n)| alloc::format!("{h}:{n}")).collect();
                    summary.push(alloc::format!("{}{}[{}]", name, if key & 0x8000_0000 != 0 { "*" } else { "" }, per.join(",")));
                }
                crate::log!("native_mesh: groups {}", summary.join(" "));
            }
            if crate::debug::enabled() {
                for (g, tris) in groups.iter().enumerate() {
                    let host = tri_host[tris[0]];
                    let costs: Vec<String> = (0..cands.len()).map(|h| alloc::format!("{}:{:.1}/{}", cands[h].idx, group_cost[g][h], budget[h])).collect();
                    crate::log!(
                        "native_mesh: group bone#{} tris={} -> comp[{}] costs [{}]",
                        group_of_bone.iter().find(|(_, gi)| *gi == g).map_or(u32::MAX, |(b, _)| *b),
                        tris.len(),
                        cands[host].idx,
                        costs.join(" ")
                    );
                }
            }
            built_parts.clear();
            let mut overflow = false;
            for (ci, cand) in cands.iter().enumerate() {
                let tris: Vec<[u32; 3]> = asset
                    .indices
                    .chunks_exact(3)
                    .zip(&tri_host)
                    .filter(|(_, &h)| h == ci)
                    .map(|(t, _)| [t[0], t[1], t[2]])
                    .collect();
                if tris.is_empty() {
                    continue;
                }
                let mut remap: alloc::collections::BTreeMap<u32, u32> = alloc::collections::BTreeMap::new();
                let mut order: Vec<u32> = Vec::new();
                let mut local_idx: Vec<u32> = Vec::with_capacity(tris.len() * 3);
                for t in &tris {
                    let tt = if flip { [t[0], t[2], t[1]] } else { *t };
                    for v in tt {
                        let id = *remap.entry(v).or_insert_with(|| {
                            order.push(v);
                            (order.len() - 1) as u32
                        });
                        local_idx.push(id);
                    }
                }
                let sub = |i: &u32| *i as usize;
                let mut p_vs: Vec<[f32; 3]> = order.iter().map(|i| vs[sub(i)]).collect();
                let shifts: Vec<(u16, [f32; 3])> = slot_shift.iter().filter(|_|motion_pair.is_none()).filter(|s| s.0 == ci).map(|s| (s.1, bind_to_vertex_space(s.2))).collect();
                if !shifts.is_empty() {
                    for (k, i) in order.iter().enumerate() {
                        let (w, js) = wsorted[sub(i)];
                        for s in 0..4 {
                            let slot = cand.map.get(js[s] as usize).copied().unwrap_or(u16::MAX);
                            if let Some((_, d)) = shifts.iter().find(|x| x.0 == slot) {
                                for a in 0..3 {
                                    p_vs[k][a] += w[s] * d[a];
                                }
                            }
                        }
                    }
                }
                let mut p_n: Vec<[f32; 3]> = order.iter().map(|i| nvs[sub(i)]).collect();
                let fixes: Vec<&(usize, u16, [f32; 3], [f32; 4], [f32; 3], [f32; 4])> =
                    slot_fix.iter().filter(|f| f.0 == ci).collect();
                if !fixes.is_empty() && NATIVE_SLOT_FIX.load(core::sync::atomic::Ordering::Relaxed) {
                    use crate::facial::{quat_mul, quat_rotate_vec3};
                    let rel: Vec<(u16, [f32; 4], [f32; 3], [f32; 3])> = fixes
                        .iter()
                        .map(|f| {
                            if NATIVE_SLOT_FIX_INV.load(core::sync::atomic::Ordering::Relaxed) {
                                let inv_o = [-f.3[0], -f.3[1], -f.3[2], f.3[3]];
                                (f.1, quat_mul(f.5, inv_o), f.4, f.2)
                            } else {
                                let inv_n = [-f.5[0], -f.5[1], -f.5[2], f.5[3]];
                                (f.1, quat_mul(f.3, inv_n), f.2, f.4)
                            }
                        })
                        .collect();
                    for (k, i) in order.iter().enumerate() {
                        let (w, js) = wsorted[sub(i)];
                        let vb = bind_to_vertex_space(p_vs[k]);
                        let nb = bind_to_vertex_space(p_n[k]);
                        let mut dv = [0.0f32; 3];
                        let mut dn = [0.0f32; 3];
                        for s in 0..4 {
                            if w[s] <= 0.0 {
                                continue;
                            }
                            let slot = cand.map.get(js[s] as usize).copied().unwrap_or(u16::MAX);
                            let Some(&(_, q, po, pn)) = rel.iter().find(|x| x.0 == slot) else { continue };
                            let r = quat_rotate_vec3(q, [vb[0] - pn[0], vb[1] - pn[1], vb[2] - pn[2]]);
                            let rn = quat_rotate_vec3(q, nb);
                            for a in 0..3 {
                                dv[a] += w[s] * (po[a] + r[a] - vb[a]);
                                dn[a] += w[s] * (rn[a] - nb[a]);
                            }
                        }
                        let nv = [vb[0] + dv[0], vb[1] + dv[1], vb[2] + dv[2]];
                        let nn = [nb[0] + dn[0], nb[1] + dn[1], nb[2] + dn[2]];
                        p_vs[k] = bind_to_vertex_space(nv);
                        let l = glb::sqrt_f32(nn[0] * nn[0] + nn[1] * nn[1] + nn[2] * nn[2]).max(1e-6);
                        p_n[k] = bind_to_vertex_space([nn[0] / l, nn[1] / l, nn[2] / l]);
                    }
                    crate::log!("native_mesh: comp[{}] {} slot(s) pre-moved by their old rest pose", cand.idx, rel.len());
                }
                let p_uv: Vec<[f32; 2]> = order.iter().map(|i| uvs.get(sub(i)).copied().unwrap_or([0.0, 0.0])).collect();
                let p_col: Vec<[u8; 4]> =
                    order.iter().map(|i| asset.colors.get(sub(i)).copied().unwrap_or([255, 255, 255, 255])).collect();
                // Diagnostic (`native_force_index`, any value): every vertex rigid on the host's
                // palette entry for joint 0, so skinning is ruled in or out.
                let rigid = NATIVE_FORCE_INDEX.load(core::sync::atomic::Ordering::Relaxed) != u32::MAX;
                let p_w: Vec<[f32; 4]> = if rigid {
                    alloc::vec![[1.0, 0.0, 0.0, 0.0]; order.len()]
                } else {
                    order.iter().map(|i| wsorted[sub(i)].0).collect()
                };
                let p_idx: Vec<[u16; 4]> = if rigid {
                    alloc::vec![[cand.map.first().copied().unwrap_or(0); 4]; order.len()]
                } else {
                    order
                        .iter()
                        .map(|i| wsorted[sub(i)].1.map(|j| cand.map.get(j as usize).copied().unwrap_or(0)))
                        .collect()
                };
                if crate::debug::enabled() {
                    // Vertices weighted (> 10%) to a palette bone more than 0.6 m away in bind pose.
                    let pal = model_palette(cand.model);
                    let bone_bind = |pi: u16| -> Option<[f32; 3]> {
                        let id = *pal.get(pi as usize)?;
                        let bi = skeleton_bone_index(skel, id)? as usize;
                        binds.get(bi).copied().flatten()
                    };
                    let (mut far, mut worst, mut worst_info) = (0usize, 0.0f32, (0u16, 0u32, 0usize));
                    for (k, i) in order.iter().enumerate() {
                        let vb_pos = bind_to_vertex_space(p_vs[k]); // swap back: vertex -> bind space
                        let _ = i;
                        for s in 0..4 {
                            if p_w[k][s] <= 0.1 {
                                continue;
                            }
                            if let Some(b) = bone_bind(p_idx[k][s]) {
                                let d = dist3(vb_pos, b);
                                if d > 0.6 {
                                    far += 1;
                                }
                                if d > worst {
                                    worst = d;
                                    worst_info = (p_idx[k][s], pal.get(p_idx[k][s] as usize).copied().unwrap_or(0), *i as usize);
                                }
                            }
                        }
                    }
                    crate::log!(
                        "native_mesh: part comp[{}] far-weighted={far} worst={worst:.2}m pal_idx={} bone={:#010x} src_vert={}",
                        cand.idx, worst_info.0, worst_info.1, worst_info.2
                    );
                }
                let tpl = unsafe { SoaTemplate::from_live(cand.gd.vdecl, cand.gd.vb)? };
                let Some(vb) = flex_vb(&tpl, &p_vs, &p_n, &p_uv, &p_col, &p_idx, &p_w,private_copy,&local_idx) else {
                    set_install_note(alloc::format!("comp[{}] vertex buffer could not be built ({} vertices)", cand.idx, order.len()));
                    return None;
                };
                // Minimal position+index asset so we never clone embedded texture bytes per part.
                let mut packed = GlbAsset {
                    positions: p_vs.clone(),
                    normals: Vec::new(),
                    tangents: Vec::new(),
                    uvs: Vec::new(),
                    colors: Vec::new(),
                    joints: Vec::new(),
                    weights: Vec::new(),
                    indices: local_idx,
                    triangle_materials: Vec::new(),
                    joint_names: Vec::new(),
                    joint_parents: Vec::new(),
                    inverse_bind_matrices: Vec::new(),
                    materials: Vec::new(),
                    coord_system: asset.coord_system,
                };
                if motion_pair.is_none(){sort_triangles_spatially(&packed.positions, &mut packed.indices);}
                let pack = NativeMeshPack::from_glb(&packed, |_| 0);
                let Some((md_words, md_hdr)) = build_rage_meshlet_buf(&pack) else {
                    // May exceed 16-bit meshlet vertex/prim offset cap on this host; shrink budget
                    // and retry the split across hosts before giving up.
                    scale[ci] *= 0.7;
                    overflow = true;
                    continue;
                };
                {
                    let mut invalid=0usize;
                    let mut degenerate=0usize;
                    let mut high=0usize;
                    for mesh in &pack.meshlets {
                        for &v in &mesh.vertex_indices {
                            high=high.max(v as usize);
                            if v as usize>=vb.vert_count as usize {invalid+=1;}
                        }
                        for tri in &mesh.local_triangles {
                            if tri.iter().any(|&i|i as usize>=mesh.vertex_indices.len() || i as usize>=128){invalid+=1;}
                            if tri[0]==tri[1] || tri[1]==tri[2] || tri[2]==tri[0]{degenerate+=1;}
                        }
                    }
                    let expected=3+4*pack.meshlets.len()+md_words[1] as usize+(md_words[2] as usize+1)/2;
                    let nonfinite=packed.positions.iter().filter(|p|p.iter().any(|f|!f.is_finite())).count();
                    let digest=md_words.iter().fold(0x811c9dc5u32,|v,w|(v^*w).wrapping_mul(16777619));
                    // rtblocks: read the finished list back the way ray tracing does.
                    let rt=rt_list_check(&md_words,&pack.meshlets);
                    crate::log!("ray tracing list host={}: {} of {} triangles come out right, on {} of {} vertices",cand.idx,rt.0,md_words[1],rt.1,vb.vert_count);
                    crate::log!("mesh audit host={} verts={} high={high} invalid={invalid} repeated={degenerate} nonfinite={nonfinite} words={}/{expected} hdr={md_hdr:x} digest={digest:x}",cand.idx,vb.vert_count,md_words.len());
                }
                let (vb_len, md_len, _) = room[ci];
                // Keep the host's own channel offsets and GPU channel table (see `relayout`).
                if !plausible(cand.gd.vb_gpu_addr) {
                    set_install_note(alloc::format!("comp[{}] has no CPU copy of its vertex buffer", cand.idx));
                    return None;
                }
                let orig_vb = unsafe { core::slice::from_raw_parts(cand.gd.vb_gpu_addr as *const u8, vb_len) };
                let laid = tpl.relayout(&vb, orig_vb).or_else(|| {
                    let own = if full_detail { own_layout(&vb, &tpl.strides) } else { None };
                    if own.is_some() {
                        crate::log!("full detail: comp[{}] has {} points, the original {}: own layout, {} bytes instead of {vb_len}", cand.idx, vb.vert_count, tpl.orig_vert_count, vb.bytes.len());
                    } else {
                        crate::log!("full detail: comp[{}] has {} points, the original {}: no layout for it (switched on: {full_detail})", cand.idx, vb.vert_count, tpl.orig_vert_count);
                    }
                    own
                });
                let Some(mut vb) = laid else {
                    crate::dlog!(
                        "native_mesh: multi part comp[{}] verts={} > room {}",
                        cand.idx, order.len(), tpl.orig_vert_count
                    );
                    scale[ci] *= (tpl.orig_vert_count as f32 / order.len().max(1) as f32).min(1.0) * 0.95;
                    overflow = true;
                    continue;
                };
                if matches!(cand.idx,12|13) {
                    let src=cands.iter().find(|c|c.idx==8)?;
                    let torso=unsafe{SoaTemplate::from_live(src.gd.vdecl,src.gd.vb)?};
                    // All UV layers carry the same atlas. Reuse the packed channel 28 stream
                    // for each UV fetch in the skin shader, leaving the float stream intact.
                    if tpl.formats[28]==38 && tpl.strides[28]==4 && vb.channel_offsets[28]>=128 &&
                        torso.header_u32[31]==tpl.header_u32[31] {
                        // The skin program reads the packed normal from slot 18 instead of 19.
                        if tpl.header_u32[18]==0 && tpl.header_u32[19]&255==0x27 && torso.header_u32[18]&255==0x27 {
                            vb.bytes.copy_within(76..80, 72);
                        }
                        let mut count=0;
                        for slot in 0..23 {
                            let word=torso.header_u32[slot];
                            if word==0 {continue;}
                            if (28..=31).any(|ch|torso.formats[ch]==38 && torso.old_offsets[ch]==(word>>8)*2) {
                                let new=((vb.channel_offsets[28]>>1)<<8)|(word&255);
                                vb.bytes[slot*4..slot*4+4].copy_from_slice(&new.to_le_bytes());
                                count+=1;
                            }
                        }
                        crate::log!("Holo packed UV part {} mapped={count} torso={:x?} target={:x?}",cand.idx,&torso.header_u32[..24],&tpl.header_u32[..24]);
                    }
                    // Which source channel each shader input slot reads, torso vs this part, and
                    // (mode 2) the torso's whole slot table mirrored onto this part's channels.
                    let mode = NATIVE_LOWER_MIRROR.load(core::sync::atomic::Ordering::Relaxed);
                    if mode >= 1 {
                        let ch_of = |t: &SoaTemplate, w: u32| -> Option<usize> {
                            (w != 0).then(|| (0..52).find(|&c| t.formats[c] != 0 && t.old_offsets[c] == (w >> 8) * 2)).flatten()
                        };
                        let mut desc = alloc::string::String::new();
                        let mut changed = 0;
                        for slot in 0..23 {
                            let tw = torso.header_u32[slot];
                            let cur = u32::from_le_bytes(vb.bytes[slot * 4..slot * 4 + 4].try_into().ok()?);
                            let tch = ch_of(&torso, tw);
                            let lch = ch_of(&tpl, cur);
                            if tw != 0 || cur != 0 {
                                desc.push_str(&alloc::format!(
                                    " s{slot}:torso={:?}/f{:02x}/cf{} part={:?}/f{:02x}/cf{}",
                                    tch, tw & 255, tch.map_or(0, |c| torso.formats[c]),
                                    lch, cur & 255, lch.map_or(0, |c| tpl.formats[c])
                                ));
                            }
                            if mode < 2 || tch == lch && (tw & 255) == (cur & 255) {
                                continue;
                            }
                            let new = match tch {
                                None if tw == 0 => 0,
                                Some(c) if tpl.formats[c] == torso.formats[c] && tpl.strides[c] == torso.strides[c]
                                    && vb.channel_offsets[c] >= 128 && (vb.channel_offsets[c] as usize) < vb.bytes.len() =>
                                {
                                    ((vb.channel_offsets[c] >> 1) << 8) | (tw & 255)
                                }
                                _ => continue,
                            };
                            vb.bytes[slot * 4..slot * 4 + 4].copy_from_slice(&new.to_le_bytes());
                            changed += 1;
                        }
                        crate::log!("Holo slots part {} mode={mode} changed={changed}:{desc}", cand.idx);
                    }
                    // Colour-format channels we never write keep the original character's per-vertex
                    // data: her torso's on part 8, her trousers' here. Log the commonest values of
                    // each and (toml native_lower_fill) fill this part's with the torso's commonest.
                    let fill = NATIVE_LOWER_FILL.load(core::sync::atomic::Ordering::Relaxed);
                    let top = |base: usize, off: u32, count: u32| -> Vec<(u32, u32)> {
                        let mut h: Vec<(u32, u32)> = Vec::new();
                        for i in 0..count as usize {
                            let a = base + off as usize + i * 4;
                            if !nm_is_readable(a, 4) {
                                break;
                            }
                            let v = unsafe { rd::<u32>(a) };
                            if let Some(e) = h.iter_mut().find(|e| e.0 == v) {
                                e.1 += 1;
                            } else if h.len() < 64 {
                                h.push((v, 1));
                            }
                        }
                        h.sort_by(|a, b| b.1.cmp(&a.1));
                        h.truncate(4);
                        h
                    };
                    let mut info = alloc::string::String::new();
                    for c in [16usize, 17, 24, 25, 26] {
                        if torso.formats[c] != 28 || torso.strides[c] != 4 || tpl.formats[c] != 28 || tpl.strides[c] != 4 {
                            continue;
                        }
                        let t = top(src.gd.vb_gpu_addr, torso.old_offsets[c], torso.orig_vert_count);
                        let p = top(cand.gd.vb_gpu_addr, tpl.old_offsets[c], tpl.orig_vert_count);
                        info.push_str(&alloc::format!(" ch{c}: torso {:08x?} part {:08x?};", t, p));
                        if (fill >> c) & 1 != 0 {
                            if let Some(&(v, _)) = t.first() {
                                let start = vb.channel_offsets[c] as usize;
                                let n = vb.vert_count as usize;
                                if start >= 128 && start + n * 4 <= vb.bytes.len() {
                                    for i in 0..n {
                                        vb.bytes[start + i * 4..start + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                                    }
                                    info.push_str(&alloc::format!(" filled ch{c}={v:08x};"));
                                }
                            }
                        }
                    }
                    crate::log!("Holo colour channels part {}:{info}", cand.idx);
                }
                let md_bytes = md_words.len() * 4;
                crate::log!("Motion size part {} verts={}/{} md={md_bytes}/{md_len}",cand.idx,order.len(),tpl.orig_vert_count);
                crate::dlog!(
                    "native_mesh: multi part comp[{}] verts={} tris={} vb {}/{} md {}/{}",
                    cand.idx, order.len(), tris.len(), vb.bytes.len(), vb_len, md_bytes, md_len
                );
                if vb.bytes.len() > cap[ci].0.max(vb_len) || md_bytes > cap[ci].1.max(md_len) {
                    let fit = (cap[ci].0 as f32 / vb.bytes.len() as f32).min(cap[ci].1 as f32 / md_bytes as f32);
                    scale[ci] *= fit * 0.95;
                    overflow = true;
                }
                built_parts.push(Built { ci, order_len: order.len(), order, tris: tris.len(), vb, md_words, md_hdr });
            }
            if !overflow {
                fitted = true;
                break;
            }
        }
        if !fitted {
            set_install_note(alloc::format!(
                "the model ({} triangles, {} vertices) does not fit the character's outfit buffers",
                tri_count, n
            ));
            return None;
        }
        // Worst palette cost of the groups on each part (0 = every joint on its own bone).
        let split: Vec<String> = built_parts
            .iter()
            .map(|b| {
                let worst = (0..groups.len())
                    .filter(|&g| groups[g].iter().any(|&t| last_tri_host.get(t) == Some(&b.ci)))
                    .map(|g| group_cost[g][b.ci])
                    .fold(0.0f32, f32::max);
                alloc::format!("comp[{}] {}v/{}t cost<={worst:.1}", cands[b.ci].idx, b.order_len, b.tris)
            })
            .collect();
        crate::log!("native_mesh: split over {} outfit parts: {}", built_parts.len(), split.join(", "));
        // 12-19 (toml native_strict_split): a shifted outfit layout (issue 9: after F2 off/on or a
        // character switch) splits the model over 3+ parts with joints on unrelated bones, and one
        // such reveal was followed by a GPU hang. Keep the original character instead.
        if NATIVE_STRICT_SPLIT.load(core::sync::atomic::Ordering::Relaxed) {
            let worst_all = built_parts
                .iter()
                .map(|b| {
                    (0..groups.len())
                        .filter(|&g| groups[g].iter().any(|&t| last_tri_host.get(t) == Some(&b.ci)))
                        .map(|g| group_cost[g][b.ci])
                        .fold(0.0f32, f32::max)
                })
                .fold(0.0f32, f32::max);
            if built_parts.len() != 2 || worst_all > 10.0 {
                crate::log!(
                    "native_mesh: swap refused (native_strict_split): {} outfit parts, worst cost {worst_all:.1}; the original character stays",
                    built_parts.len()
                );
                set_install_note(alloc::format!(
                    "the outfit layout changed ({} parts, worst cost {worst_all:.1})",
                    built_parts.len()
                ));
                return None;
            }
        }

        if asset.indices.len()==17010*3 && asset.positions.len()*8==WEIGHTS.len() && (motion_pair.is_none() || built_parts.len()!=2 ||
            comp_slot!=nm::COMP_DRW_HD || NATIVE_MINIMAL.load(core::sync::atomic::Ordering::Relaxed)) {
            set_install_note(String::from("no skinned outfit part pair for private Holo geometry"));
            return None;
        }
        let mut private=Vec::new();
        let mut far_made: Vec<(usize,usize)> = Vec::new();
        let mut parts: Vec<HostPatch> = Vec::new();
        let mut hosts_used: Vec<usize> = Vec::new();
        let mut sgs_all: Vec<usize> = Vec::new();
        // For the fur coat: where each joint of the body ended up (the part with most of its triangles, the slot there, the bone).
        let coat_places = {
            let mut on = alloc::vec![alloc::vec![0usize; built_parts.len()]; nj];
            for (t, tri) in asset.indices.chunks_exact(3).enumerate() {
                let Some(h) = last_tri_host.get(t).and_then(|&ci| built_parts.iter().position(|b| b.ci == ci)) else { continue };
                if let Some(o) = on.get_mut(wsorted[tri[0] as usize].1[0] as usize) {
                    o[h] += 1;
                }
            }
            let list: Vec<(&str, usize, u8, u16, u16, u16)> = (0..nj)
                .filter_map(|j| {
                    let h = (0..built_parts.len()).max_by_key(|&h| on[j][h])?;
                    let c = &cands[built_parts[h].ci];
                    let slot = *c.map.get(j)?;
                    let (was, now) = match exact_pals.iter().find(|e| e.0 == c.idx) {
                        Some(e) => (*e.4.get(slot as usize)?, *e.5.get(slot as usize)?),
                        None => {
                            let b = skeleton_bone_index(skel, *model_palette(c.model).get(slot as usize)?)? as u16;
                            (b, b)
                        }
                    };
                    Some((asset.joint_names.get(j)?.as_str(), on[j].iter().sum(), h as u8, slot, was, now))
                })
                .collect();
            let (places, odd) = crate::fur_coat::places(&list);
            if !odd.is_empty() {
                crate::log!("fur coat: parts of one place on two bones:{odd}");
            }
            places
        };
        for b in &built_parts {
            let cand = &cands[b.ci];
            let (vb_len, md_len, md_cpu) = room[b.ci];
            if !plausible(md_cpu) || !plausible(cand.gd.vb_gpu_addr) {
                for p in parts.drain(..) {
                    p.restore();
                }
                set_install_note(alloc::format!("comp[{}] has no CPU copy of its buffers", cand.idx));
                return None;
            }
            let built = &b.vb;
            let md_bytes = unsafe { core::slice::from_raw_parts(b.md_words.as_ptr() as *const u8, b.md_words.len() * 4) };
            let md_hdr = b.md_hdr;
            let mut vcl_offsets = [0u32; 52];
            for ch in 0..52 {
                vcl_offsets[ch] = unsafe { rd::<u32>(cand.vcl + nm::VCL_OFFSETS + ch * 4) };
            }
            let orig_geom_count = if plausible(cand.model) {
                unsafe { rd::<u16>(cand.model + nm::MODEL_GEOM_COUNT) }
            } else {
                0
            };
            let lod0 = unsafe { rd::<usize>(cand.drw + nm::DRAWABLE_LODS) };
            let (lod0, orig_lod_count) = if plausible(lod0) && nm_is_readable(lod0, 0x10) {
                let n = unsafe { rd::<u16>(lod0 + nm::LOD_COUNT) };
                let arr = unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) };
                let first = if plausible(arr) { unsafe { rd::<usize>(arr) } } else { 0 };
                let geoms: Vec<u16> = (0..n.min(16) as usize)
                    .map(|i| {
                        let m = if plausible(arr) { unsafe { rd::<usize>(arr + i * 8) } } else { 0 };
                        if plausible(m) { unsafe { rd::<u16>(m + nm::MODEL_GEOM_COUNT) } } else { 0 }
                    })
                    .collect();
                let chans = unsafe { SoaTemplate::from_live(cand.gd.vdecl, cand.gd.vb) }
                    .map(|t| {
                        (0..52usize)
                            .filter(|&c| t.attr_mask & (1u64 << c) != 0)
                            .map(|c| alloc::format!("{c}:{}/{}", t.formats[c], t.strides[c]))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                crate::log!(
                    "native_mesh: comp[{}] LOD0 has {n} models (geoms {geoms:?}); ours is model 0: {}; channels {chans}",
                    cand.idx,
                    first == cand.model
                );
                if let Some(t) = unsafe { SoaTemplate::from_live(cand.gd.vdecl, cand.gd.vb) } {
                    if t.attr_mask & (1u64 << 33) != 0 && t.strides[33] == 16 {
                        let at = cand.gd.vb_gpu_addr + t.old_offsets[33] as usize;
                        let v: Vec<[f32; 4]> = (0..3usize)
                            .filter(|k| nm_is_readable(at + k * 16, 16))
                            .map(|k| unsafe { rd::<[f32; 4]>(at + k * 16) })
                            .collect();
                        crate::log!("native_mesh: comp[{}] original ch33 (first verts) {v:?}", cand.idx);
                    }
                    log_original_sets(cand.idx, &t, cand.gd.vb_gpu_addr, (unsafe { rd::<u32>(cand.vcl + nm::VCL_VERT_COUNT) } >> 10) as usize);
                    if t.attr_mask & (1u64 << 31) != 0 && t.strides[31] == 8 {
                        let at = cand.gd.vb_gpu_addr + t.old_offsets[31] as usize;
                        let nv = (unsafe { rd::<u32>(cand.vcl + nm::VCL_VERT_COUNT) } >> 10).min(4000) as usize;
                        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
                        let mut first = Vec::new();
                        for k in 0..nv {
                            if !nm_is_readable(at + k * 8, 8) {
                                break;
                            }
                            let v = unsafe { rd::<[f32; 2]>(at + k * 8) };
                            if k < 6 {
                                first.push(v);
                            }
                            for a in 0..2 {
                                lo[a] = lo[a].min(v[a]);
                                hi[a] = hi[a].max(v[a]);
                            }
                        }
                        crate::log!("native_mesh: comp[{}] original ch31 first {first:?} range {lo:?}..{hi:?} over {nv}", cand.idx);
                    }
                }
                if first == cand.model { (lod0, n) } else { (0, 0) }
            } else {
                (0, 0)
            };
            let mut patch = HostPatch {
                drawable:cand.drw,
                private_entry:None, far_drw:0, flex:None, springs:None, fold:None,
                lod0,
                orig_lod_count,
                vb_cpu: cand.gd.vb_gpu_addr,
                vb_backup: unsafe { core::slice::from_raw_parts(cand.gd.vb_gpu_addr as *const u8, vb_len) }.to_vec(),
                md_cpu,
                md_gpu: cand.gd.meshlet_gpu_addr,
                md_backup: unsafe { core::slice::from_raw_parts(md_cpu as *const u8, md_len) }.to_vec(),
                vcl: cand.vcl,
                vcl_offsets,
                vcl_count: unsafe { rd::<u32>(cand.vcl + nm::VCL_VERT_COUNT) },
                meshlet_data: cand.gd.meshlet_data,
                md_header: cand.gd.meshlet_header,
                model: cand.model,
                orig_geom_count,
                installed_header: md_hdr,
                installed_vb_head: {
                    let mut h = [0u8; 64];
                    let n = built.bytes.len().min(64);
                    h[..n].copy_from_slice(&built.bytes[..n]);
                    h
                },
            };
            if crate::debug::enabled() {
                crate::log!(
                    "native_mesh: baseline comp[{}] {}",
                    cand.idx,
                    verify_host_buffers(cand.gd.vb_gpu_addr, cand.vcl, md_cpu)
                );
            }
            if crate::debug::enabled() {
                // Where the game's own vertices sit per bone (dominant weight), against the bone's
                // default-pose joint: tells whether the mesh is modelled in the default pose.
                if let Some(t) = unsafe { SoaTemplate::from_live(cand.gd.vdecl, cand.gd.vb) } {
                    let vb = cand.gd.vb_gpu_addr;
                    let nv = (unsafe { rd::<u32>(cand.vcl + nm::VCL_VERT_COUNT) } >> 10) as usize;
                    let pal0 = model_palette(cand.model);
                    let (s16, s20) = (t.strides[16] as usize, t.strides[20] as usize);
                    let (o0, o16, o20) = (t.old_offsets[0] as usize, t.old_offsets[16] as usize, t.old_offsets[20] as usize);
                    if nv > 0 && s16 == 4 && (s20 == 4 || s20 == 8 || s20 == 16) && !pal0.is_empty() {
                        let mut acc: Vec<([f64; 3], usize)> = alloc::vec![([0.0; 3], 0); pal0.len()];
                        for i in 0..nv {
                            let w = unsafe { rd::<[u8; 4]>(vb + o16 + i * 4) };
                            let mut best = 0usize;
                            for k in 1..4 {
                                if w[k] > w[best] {
                                    best = k;
                                }
                            }
                            let slot = unsafe {
                                match s20 {
                                    4 => rd::<[u8; 4]>(vb + o20 + i * 4)[best] as usize,
                                    8 => rd::<[u16; 4]>(vb + o20 + i * 8)[best] as usize,
                                    _ => rd::<[u32; 4]>(vb + o20 + i * 16)[best] as usize,
                                }
                            };
                            if slot >= pal0.len() {
                                continue;
                            }
                            let v = decode_position(vb, o0, i);
                            let b = [v[2], v[1], v[0]];
                            let e = &mut acc[slot];
                            for a in 0..3 {
                                e.0[a] += b[a] as f64;
                            }
                            e.1 += 1;
                        }
                        let mut parts = Vec::new();
                        for (j, id) in joint_ids.iter().enumerate() {
                            let Some(id) = *id else { continue };
                            if !recognised.get(j).copied().unwrap_or(false) {
                                continue;
                            }
                            let Some(k) = pal0.iter().position(|&x| x == id) else { continue };
                            let (sum, n) = acc[k];
                            if n == 0 {
                                continue;
                            }
                            let m = [sum[0] / n as f64, sum[1] / n as f64, sum[2] / n as f64];
                            let bj = skeleton_bone_index(skel, id).and_then(|i| binds.get(i as usize).copied().flatten()).unwrap_or([0.0; 3]);
                            parts.push(alloc::format!(
                                "{}:n{} mean({:.2},{:.2},{:.2}) joint({:.2},{:.2},{:.2})",
                                asset.joint_names.get(j).map(|s| s.as_str()).unwrap_or("?"),
                                n, m[0], m[1], m[2], bj[0], bj[1], bj[2]
                            ));
                        }
                        crate::log!("native_mesh: game verts comp[{}] per bone: {}", cand.idx, parts.join(" | "));
                        let mut big: Vec<(usize, usize)> = acc.iter().enumerate().filter(|(_, e)| e.1 >= 40).map(|(k, e)| (k, e.1)).collect();
                        big.sort_by(|x, y| y.1.cmp(&x.1));
                        let rows: Vec<String> = big
                            .iter()
                            .map(|&(k, n)| {
                                let (sum, _) = acc[k];
                                let m = [sum[0] / n as f64, sum[1] / n as f64, sum[2] / n as f64];
                                let bi = skeleton_bone_index(skel, pal0[k]).map(|i| i as usize);
                                let bj = bi.and_then(|i| binds.get(i).copied().flatten()).unwrap_or([0.0; 3]);
                                let par = bi.and_then(|i| parents.get(i).copied().flatten()).and_then(|p| binds.get(p).copied().flatten()).unwrap_or([0.0; 3]);
                                alloc::format!("slot{k} bone{:#x} n{n} mean({:.2},{:.2},{:.2}) joint({:.2},{:.2},{:.2}) parent({:.2},{:.2},{:.2})", pal0[k], m[0], m[1], m[2], bj[0], bj[1], bj[2], par[0], par[1], par[2])
                            })
                            .collect();
                        crate::log!("native_mesh: game verts comp[{}] busiest bones: {}", cand.idx, rows.join(" | "));
                    } else {
                        crate::log!("native_mesh: game verts comp[{}]: layout s16={s16} s20={s20} nv={nv}", cand.idx);
                    }
                }
            }
            if private_copy {
                let at=entries_ptr+cand.idx*nm::COMP_ENTRY_STRIDE+nm::COMP_DRW_HD;
                if comp_slot!=nm::COMP_DRW_HD || rd_chk::<usize>(at)!=Some(cand.drw) || !nm_is_writable(at,8) {return None;}
                let (dst,m,owner)=unsafe{player_mesh(cand.drw,cand.model,&cand.gd,cand.vcl,built,md_bytes,md_hdr)}?;
                private.push((cand.idx,dst,m));
                patch.private_entry=Some((at,dst));
                patch.flex=Flex::new(owner,built,&b.order,asset,&folds,&aim_offsets,&relaxed,&right_grip,&cand.map, &unsafe {SoaTemplate::from_live(cand.gd.vdecl,cand.gd.vb)?});
                if patch.flex.is_none() && NATIVE_SPRINGS.load(core::sync::atomic::Ordering::Relaxed) {
                    patch.springs=SpringSim::new(owner,m,built,&b.order,asset,&cand.map,cand.idx).map(SpringSim::heavy_init).map(|x| x.light_init(built)).map(|x| x.sheet_init(built,&b.order,asset,&cand.map))
                        .map(|x| x.hang_init(built, unsafe { SoaTemplate::from_live(cand.gd.vdecl, cand.gd.vb) }, built.vert_count as usize));
                }
                if patch.flex.is_none() {
                    patch.fold=HeadFold::new(owner,built,&b.order,asset,cand.idx);
                }
                if let Some((_,moves,ids))=far_plan.as_ref().filter(|p|p.0==cand.idx) {
                    let stride=unsafe{SoaTemplate::from_live(cand.gd.vdecl,cand.gd.vb)}.map_or(0,|t|t.strides[20] as usize);
                    let far=far_copy_bytes(built,stride,moves).and_then(|(bytes,n)|{
                        let mut fb=built.clone();
                        fb.bytes=bytes;
                        let (d,fm,o)=unsafe{player_mesh(cand.drw,cand.model,&cand.gd,cand.vcl,&fb,md_bytes,md_hdr)}?;
                        // Its bone list is our own copy too (player_mesh).
                        let ptr=rd_chk::<usize>(fm+MODEL_BONE_PALETTE)?;
                        if model_palette(fm).len()!=ids.len() || !nm_is_writable(ptr,ids.len()*4) {return None;}
                        for (k,&id) in ids.iter().enumerate() {unsafe{wr::<u32>(ptr+k*4,id);}}
                        Some((d,o,n))
                    });
                    match far {
                        Some((d,o,n)) => {
                            patch.far_drw=d;
                            if let Some(sp)=patch.springs.as_mut() {
                                sp.mirror=(o,unsafe{rd::<usize>(o+nm::SGA_BUF_CPU_PTR)},unsafe{rd::<usize>(o+nm::SGA_BUF_GPU_ADDR)});
                            }
                            far_made.push((cand.idx,d));
                            crate::log!("native_mesh: comp[{}] far copy ready: drawable {d:#x}, {n} blend indices moved (native_far_copy)",cand.idx);
                        }
                        None => {crate::log!("native_mesh: comp[{}] far copy could not be made; the near mesh is used at every distance (native_far_copy)",cand.idx);}
                    }
                }
            } else {
            unsafe {
                core::ptr::copy_nonoverlapping(built.bytes.as_ptr(), cand.gd.vb_gpu_addr as *mut u8, built.bytes.len());
                core::ptr::copy_nonoverlapping(md_bytes.as_ptr(), md_cpu as *mut u8, md_bytes.len());
                for ch in 0..52 {
                    if built.channel_offsets[ch] != 0 {
                        wr::<u32>(cand.vcl + nm::VCL_OFFSETS + ch * 4, built.channel_offsets[ch]);
                    }
                }
                wr::<u32>(cand.vcl + nm::VCL_VERT_COUNT, (built.vert_count << 10) | (patch.vcl_count & 0x3FF));
                wr::<u64>(cand.gd.meshlet_data + nm::MD_HEADER, md_hdr);
                if plausible(cand.model) && orig_geom_count > 1 && !NATIVE_MINIMAL.load(core::sync::atomic::Ordering::Relaxed) {
                    wr::<u16>(cand.model + nm::MODEL_GEOM_COUNT, 1);
                }
                if plausible(patch.lod0) && patch.orig_lod_count > 1 && !NATIVE_MINIMAL.load(core::sync::atomic::Ordering::Relaxed) {
                    wr::<u16>(patch.lod0 + nm::LOD_COUNT, 1);
                }
            }
            let (rvb, rmd) = patch.refresh();
            crate::log!(
                "native_mesh: comp[{}] pushed to GPU copies: vb={:#x} md={:#x} (md cpu={:#x} gpu={:#x})",
                cand.idx, rvb.unwrap_or(u64::MAX), rmd.unwrap_or(u64::MAX), md_cpu, cand.gd.meshlet_gpu_addr
            );
            if crate::debug::enabled() {
                crate::log!(
                    "native_mesh: verify comp[{}] {}",
                    cand.idx,
                    verify_host_buffers(cand.gd.vb_gpu_addr, cand.vcl, md_cpu)
                );
            }
            }
            parts.push(patch);
            hosts_used.push(cand.idx);
            for &sg in cand.sgs.iter().take(1) {
                if !sgs_all.contains(&sg) {
                    sgs_all.push(sg);
                }
            }
        }
        if parts.is_empty() {
            return None;
        }
        let comp_guard = hide_ped_components_keep(ped, &hosts_used)?;
        // Point MID and LOW LODs of every HD host component at its swapped HD drawable so
        // zooming out never reverts to unpatched stock clothing.
        let mut saved_lods = Vec::new();
        if comp_slot == nm::COMP_DRW_HD && !NATIVE_MINIMAL.load(core::sync::atomic::Ordering::Relaxed) {
            for rdp in render_data_ptrs(dh) {
                let cc = (unsafe { rd::<u32>(rdp + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
                let expanded = unsafe { rd::<usize>(rdp + nm::RD_COMP_ENTRIES) };
                for (ep,stride) in [(expanded,nm::COMP_ENTRY_STRIDE),(rd_chk::<usize>(rdp+0x30).unwrap_or(0),0x50)] {
                if stride==0x50 && (private.is_empty() || rd_chk::<u32>(rdp+0x28)!=Some(cc as u32) || ep==expanded){continue;}
                if !plausible(ep) {
                    continue;
                }
                for b in &built_parts {
                    let cand = &cands[b.ci];
                    if cand.idx >= cc {
                        continue;
                    }
                    let entry_addr = ep + cand.idx * stride;
                    if !nm_is_writable(entry_addr,stride){continue;}
                    if stride==0x50 {
                        let live=expanded+cand.idx*nm::COMP_ENTRY_STRIDE;
                        if rd_chk::<usize>(entry_addr+nm::COMP_DRW_HD)!=Some(cand.drw)
                            || rd_chk::<usize>(entry_addr+nm::COMP_SG_HD)!=rd_chk::<usize>(live+nm::COMP_SG_HD){continue;}
                        crate::log!("Private outfit source {} matched",cand.idx);
                    }
                    if nm_is_readable(entry_addr, nm::COMP_ENTRY_STRIDE) {
                        let q: Vec<u64> = (0..12).map(|i| unsafe { rd::<u64>(entry_addr + i * 8) }).collect();
                        crate::log!("Holo comp entry rd={rdp:#x} idx={} cc={cc} {:x?}", cand.idx, q);
                    }
                    unsafe {
                        let orig_drw_mid = rd::<usize>(entry_addr + nm::COMP_DRW_MID);
                        let orig_sg_mid = rd::<usize>(entry_addr + nm::COMP_SG_MID);
                        let orig_drw_low = rd::<usize>(entry_addr + nm::COMP_DRW_LOW);
                        let orig_sg_low = rd::<usize>(entry_addr + nm::COMP_SG_LOW);
                        let original = rd::<usize>(entry_addr + nm::COMP_SG_HD);
                        let torso = (|| {
                            if !matches!(cand.idx,12|13) || !hosts_used.contains(&8) || cc<=8 ||
                                rd::<usize>(entry_addr+nm::COMP_DRW_HD)!=cand.drw {return None;}
                            let donor=ep+8*nm::COMP_ENTRY_STRIDE;
                            let src=cands.iter().find(|c|c.idx==8)?;
                            let sg=rd::<usize>(donor+nm::COMP_SG_HD);
                            if rd::<usize>(donor+nm::COMP_DRW_HD)!=src.drw || !src.sgs.contains(&sg) || !plausible(sg) || sg==original {return None;}
                            let count=rd_chk::<u16>(sg+nm::SG_COUNT)?;
                            if count!=1 || (plausible(original) && rd_chk::<u16>(original+nm::SG_COUNT)?!=1){return None;}
                            let arr=rd_chk::<usize>(sg+nm::SG_SHADERS)?;
                            let sh=rd_chk::<usize>(arr)?;
                            if !plausible(sh){return None;}
                            shader_var_slot(sh,HASH_MATERIAL_COLOR,VAR_TYPE_TEXTURE)?;
                            Some((original,donor,src.drw,sg,cand.drw))
                        })();
                        let mut hd_sg=original;
                        if let Some((_,_,_,sg,_))=torso {
                            wr::<usize>(entry_addr+nm::COMP_SG_HD,sg);
                            hd_sg=sg;
                        }
                        if matches!(cand.idx,12|13){crate::log!("Holo torso shader part {} original={original:#x} active={hd_sg:#x} shared={}",cand.idx,torso.is_some());}
                        let target=private.iter().find(|x|x.0==cand.idx).map(|x|x.1).unwrap_or(cand.drw);
                        if target!=cand.drw {
                            if rd::<usize>(entry_addr+nm::COMP_DRW_HD)!=cand.drw {continue;}
                            wr::<usize>(entry_addr+nm::COMP_DRW_HD,target);
                        }
                        saved_lods.push(SavedCompLods {
                            source_list:stride==0x50, private:(target!=cand.drw).then_some((cand.drw,target)),
                            far:far_of(&far_made,cand.idx),
                            material_link: torso.and_then(|(_,_,src,inst,host)| {
                                let addr=host+nm::DRAWABLE_SHADER_GROUP;
                                let orig=rd_chk::<usize>(addr)?;
                                // native_link_instance: the torso's live instance group (what the
                                // torso itself renders with) instead of its drawable's default one.
                                let donor=if NATIVE_LINK_INSTANCE.load(core::sync::atomic::Ordering::Relaxed) {inst}
                                    else {rd_chk::<usize>(src+nm::DRAWABLE_SHADER_GROUP)?};
                                if orig==donor || !cand.sgs.contains(&orig) || !plausible(donor)
                                    || !nm_is_writable(addr,8)
                                    || rd_chk::<u16>(orig+nm::SG_COUNT)?!=1
                                    || rd_chk::<u16>(donor+nm::SG_COUNT)?!=1 {return None;}
                                let sh=rd_chk::<usize>(rd_chk::<usize>(donor+nm::SG_SHADERS)?)?;
                                if !plausible(sh){return None;}
                                shader_var_slot(sh,HASH_MATERIAL_COLOR,VAR_TYPE_TEXTURE)?;
                                wr::<usize>(addr,donor);
                                crate::log!("Holo drawable part {} original={orig:#x} torso={donor:#x} verified={}",cand.idx,rd::<usize>(addr)==donor);
                                Some((orig,donor))
                            }),
                            torso,
                            entry_addr,
                            orig_drw_mid,
                            orig_sg_mid,
                            orig_drw_low,
                            orig_sg_low,
                        });
                        if stride==0x50 {continue;}
                        let far_target=match far_of(&far_made,cand.idx) {0 => target, f => f};
                        wr::<usize>(entry_addr + nm::COMP_DRW_MID, far_target);
                        wr::<usize>(entry_addr + nm::COMP_DRW_LOW, far_target);
                        if plausible(hd_sg) {
                            wr::<usize>(entry_addr + nm::COMP_SG_MID, hd_sg);
                            wr::<usize>(entry_addr + nm::COMP_SG_LOW, hd_sg);
                        }
                    }
                }
            }
        }
            }
        let direct_backup = if NATIVE_HIDE_DIRECT.load(core::sync::atomic::Ordering::Relaxed) {
            let drw = unsafe { rd::<usize>(dh + nm::DH_DRAWABLE) };
            plausible(drw).then(|| {
                let orig = unsafe { rd::<[u32; 4]>(drw + nm::DRAWABLE_BUCKET_MASKS) };
                unsafe { wr::<[u32; 4]>(drw + nm::DRAWABLE_BUCKET_MASKS, [0; 4]) };
                (drw, orig)
            })
        } else {
            None
        };

        // Textures: baked / palette diffuse + flat normal + neutral specular.
        let solid = |name: &str, px: [u8; 4]| -> Option<RuntimeTexture> {
            let mut v = Vec::with_capacity(64);
            for _ in 0..16 {
                v.extend_from_slice(&px);
            }
            g.create_texture(name, 4, 4, &v).ok()
        };
        let (pending_tex, pending_aux) = if let Some((t, aux)) = shared {
            (Some(t), aux)
        } else {
        let pending_aux = [
            solid(&alloc::format!("{tex_name}_n"), [128, 128, 255, 255]),
            if motion_pair.is_some(){
                g.create_texture(&alloc::format!("{tex_name}_surface"),512,512,&[]).ok()
            }else if let Some(p)=dds_take(2){
                g.create_dds(&alloc::format!("{tex_name}_s"),&p).ok()
            }else if let Some((w,h,px))=NATIVE_AUX_TEX.lock()[1].take(){
                g.create_texture(&alloc::format!("{tex_name}_s"),w,h,&px).ok()
            }else{solid(&alloc::format!("{tex_name}_s"),[40,40,40,255])},
        ];
        let pending_tex = if let Some(p) = dds_take(0) {
            g.create_dds(tex_name, &p).ok()
        } else if let Some((w, h, px)) = baked {
            if NATIVE_LINEAR_TEX.load(core::sync::atomic::Ordering::Relaxed) {
                // The colour views read our texels as linear light: an sRGB image comes out
                // washed out (pale skin, tan hair) unless it is linearised first.
                let lin: Vec<u8> = px
                    .chunks_exact(4)
                    .flat_map(|c| [SRGB_TO_LINEAR[c[0] as usize], SRGB_TO_LINEAR[c[1] as usize], SRGB_TO_LINEAR[c[2] as usize], c[3]])
                    .collect();
                g.create_texture(tex_name, w, h, &lin).ok()
            } else {
                g.create_texture(tex_name, w, h, px).ok()
            }
        } else if let Some((pal, _)) = palette.as_ref() {
            let mut px = Vec::with_capacity(256 * 2 * 4);
            for _row in 0..2 {
                for k in 0..256 {
                    px.extend_from_slice(&pal.get(k).copied().unwrap_or([255, 255, 255, 255]));
                }
            }
            g.create_texture(tex_name, 256, 2, &px).ok()
        } else {
            solid(tex_name, [255, 255, 255, 255])
        };
        (pending_tex, pending_aux)
        };
        // Silence components listed in NATIVE_KILL_MASK (every LOD0 geometry: meshlet count 0).
        let kill = NATIVE_KILL_MASK.load(core::sync::atomic::Ordering::Relaxed);
        let mut killed = Vec::new();
        for i in 0..comp_count {
            if (kill >> i) & 1 == 0 || hosts_used.contains(&i) {
                continue;
            }
            let entry = entries_ptr + i * nm::COMP_ENTRY_STRIDE;
            for off in [nm::COMP_DRW_HD, nm::COMP_DRW_MID, nm::COMP_DRW_LOW] {
                let drw = unsafe { rd::<usize>(entry + off) };
                if !plausible(drw) {
                    continue;
                }
                let lod0 = unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) };
                let models = if plausible(lod0) { unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) } } else { 0 };
                let mcnt = if plausible(lod0) { (unsafe { rd::<u16>(lod0 + nm::LOD_COUNT) }) as usize } else { 0 };
                for mi in 0..mcnt.min(8) {
                    let model = if plausible(models) { unsafe { rd::<usize>(models + mi * 8) } } else { 0 };
                    let Some(md) = inspect_model(model) else { continue };
                    let geoms = unsafe { rd::<usize>(model + nm::MODEL_GEOMS) };
                    for gi in 0..(md.geom_count as usize).min(16) {
                        let Some(gd) = inspect_geometry(unsafe { rd::<usize>(geoms + gi * 8) }) else { continue };
                        if plausible(gd.meshlet_data) && !killed.iter().any(|(m, _)| *m == gd.meshlet_data) {
                            killed.push((gd.meshlet_data, gd.meshlet_header));
                            unsafe { wr::<u64>(gd.meshlet_data + nm::MD_HEADER, gd.meshlet_header & !0x7FFF) };
                        }
                    }
                }
            }
        }
        // Extra drawables (hair, lashes...) named by render-data paths in NATIVE_HIDE_PATHS:
        // each path is `off` (`*(rd + off)`) or `off+off2` (`*(*(rd + off) + off2)`).
        let mut hidden_drawables = Vec::new();
        let paths = *NATIVE_HIDE_PATHS.lock_or_default();
        for &(off, off2) in paths.iter().filter(|p| p.0 != usize::MAX) {
            let mut p = unsafe { rd::<usize>(rd_ptr + off) };
            if off2 != usize::MAX && plausible(p) {
                p = unsafe { rd::<usize>(p + off2) };
            }
            if plausible(p) && crate::native_vehicle::looks_like_drawable(p) {
                let orig = unsafe { rd::<[u32; 4]>(p + nm::DRAWABLE_BUCKET_MASKS) };
                unsafe { wr::<[u32; 4]>(p + nm::DRAWABLE_BUCKET_MASKS, [0; 4]) };
                hidden_drawables.push((p, orig));
            }
        }
        // Exact-bone palettes: written in place (array and each cached palette map), kept for restore.
        let mut remaps=Vec::new();
        let mut exact_restore: Vec<(usize, Vec<u32>)> = Vec::new();
        let mut exact_palmaps: Vec<(usize, Vec<u16>)> = Vec::new();
        let mut exact_keep: (Vec<(usize, Vec<u16>)>, Vec<(usize, Vec<u32>)>) = (Vec::new(), Vec::new());
        for (comp_idx, model, pal, orig_pal, orig_u16, own_u16) in exact_pals {
            if !hosts_used.contains(&comp_idx) || !plausible(model) {
                continue;
            }
            remaps.push((orig_u16.clone(),own_u16.clone()));
            let model=private.iter().find(|x|x.0==comp_idx).map(|x|x.2).unwrap_or(model);
            let ptr = unsafe { rd::<usize>(model + MODEL_BONE_PALETTE) };
            let writable = plausible(ptr)
                && nm_query(ptr).is_some_and(|r| r.writable() && ptr + pal.len() * 4 <= r.base + r.size)
                && nm_is_writable(ptr, pal.len() * 4);
            let pmaps = find_cached_palette_maps_for_want(dh, &orig_u16);
            unsafe {
                for &m in &pmaps {
                    let orig: Vec<u16> = (0..own_u16.len()).map(|k| rd::<u16>(m + k * 2)).collect();
                    for (k, &bi) in own_u16.iter().enumerate() {
                        wr::<u16>(m + k * 2, bi);
                    }
                    exact_palmaps.push((m, orig));
                    exact_keep.0.push((m, own_u16.clone()));
                }
                if writable {
                    for (k, &id) in pal.iter().enumerate() {
                        wr::<u32>(ptr + k * 4, id);
                    }
                    exact_restore.push((ptr, orig_pal));
                    exact_keep.1.push((ptr, pal.clone()));
                }
            }
            crate::log!("native_mesh: comp[{comp_idx}] exact palette written (array writable={writable}, cached maps={})", pmaps.len());
        }
        let (
            pal_model,
            orig_model_geom_count,
            own_palette,
            orig_palette_ptr,
            orig_matrix_count,
            palmap_backup,
            orig_pal_u16,
            own_pal_u16,
        ) = if let Some((comp_idx, model, pal, orig_u16, own_u16)) = multi_own_pal {
            if hosts_used.contains(&comp_idx) && plausible(model) {
                let pmaps = find_cached_palette_maps_for_want(dh, &orig_u16);
                let orig_ptr = unsafe { rd::<usize>(model + MODEL_BONE_PALETTE) };
                let orig_cnt = unsafe { rd::<u16>(model + nm::MODEL_MATRIX_COUNT) };
                let pal_writable = plausible(orig_ptr)
                    && nm_query(orig_ptr)
                        .is_some_and(|r| r.writable() && orig_ptr + pal.len() * 4 <= r.base + r.size)
                    && nm_is_writable(orig_ptr, pal.len() * 4);
                let mut backups = Vec::new();
                let mut saved_orig_ids: Option<Vec<u32>> = None;
                unsafe {
                    for &m in &pmaps {
                        let orig: Vec<u16> = (0..own_u16.len()).map(|k| rd::<u16>(m + k * 2)).collect();
                        for (k, &bi) in own_u16.iter().enumerate() {
                            wr::<u16>(m + k * 2, bi);
                        }
                        backups.push((m, orig));
                    }
                    if pal_writable {
                        let orig_ids: Vec<u32> = (0..pal.len()).map(|k| rd::<u32>(orig_ptr + k * 4)).collect();
                        for (k, &id) in pal.iter().enumerate() {
                            wr::<u32>(orig_ptr + k * 4, id);
                        }
                        saved_orig_ids = Some(orig_ids);
                    }
                }
                crate::dlog!(
                    "native_mesh: OWN_PALETTE_INPLACE comp[{comp_idx}] model={model:#x} orig_len={} own_len={} pmaps={} pal_writable={pal_writable}",
                    orig_u16.len(),
                    pal.len(),
                    pmaps.len()
                );
                (model, 0, saved_orig_ids, orig_ptr, orig_cnt, backups, orig_u16, own_u16)
            } else {
                (0, 0, None, 0, 0, Vec::new(), Vec::new(), Vec::new())
            }
        } else {
            (0, 0, None, 0, 0, Vec::new(), Vec::new(), Vec::new())
        };
        crate::dlog!(
            "native_mesh: MULTI SWAP INSTALLED ped={ped_ptr:#x} hosts={hosts_used:?} verts={n} killed={} hidden_drawables={}",
            killed.len(),
            hidden_drawables.len()
        );
        Some(Self {
            hidden_drawables,
            killed,
            parts,
            remaps,
            coat_places,
            env_air: envwind_next::Air::default(), wind_clock: Default::default(),
            env_exposure: envwind_next::SensorCache::default(),
            exposure_log_at: [None; 5],
            palette_sweep_wait: 0,
            avatar_weather: AvatarWeather::default(),
            adaptive_secondary:false, adaptive_last:0,
            si_gp_stamp: None, si_gp_expression: [None;5],
            ped_ptr,
            hosts: hosts_used.clone(),
            host_comp_idx: hosts_used[0],
            host_drw: 0,
            host_sgs: sgs_all,
            comp_guard,
            saved_lods,
            lists: None,
            model: pal_model,
            orig_model_geom_count,
            own_palette,
            orig_pal_u16,
            own_pal_u16,
            palmap_backup: { let mut v = palmap_backup; v.extend(exact_palmaps); v },
            exact_restore,
            exact_keep,
            direct_backup,
            in_place_backup: None,
            orig_palette_ptr,
            orig_matrix_count,
            saved_vb: SavedVbFull {
                vb: 0,
                vcl: 0,
                orig_elem_count: 0,
                orig_cpu_ptr: 0,
                orig_d3d_res: 0,
                orig_view: 0,
                orig_gpu_va: 0,
                orig_vcl_offsets: [0; 52],
                orig_vcl_vert_count: 0,
            },
            meshlet_data: 0,
            orig_md_buf: 0,
            orig_md_header: 0,
            new_vb_sga_buf: 0,
            new_md_sga_buf: 0,
            pending_tex,
            live_test: 0,
            cavity: CAVITY_NEXT.load(core::sync::atomic::Ordering::Relaxed),
            glow_path: GLOW_NEXT.lock().clone(),
            glow: None,
            fur_normal: if ready_fur.is_some(){ready_fur}else if motion_pair.is_some(){
                g.create_texture(&alloc::format!("{tex_name}_fur"),2048,2048,&[]).ok()
            }else if let Some(p)=dds_take(1){
                g.create_dds(&alloc::format!("{tex_name}_fur"),&p).ok()
            }else if let Some((w,h,px))=NATIVE_AUX_TEX.lock()[0].take(){
                g.create_texture(&alloc::format!("{tex_name}_fur"),w,h,&px).ok()
            }else{None},
            pending_aux,
            tex_bound: false, color_checks: Vec::new(), color_wait: 0, color_poll: 0, color_index: 0,
            tex_backup: ShaderTextureBackup::default(),
            view_swaps: Vec::new(),
            neutral_swaps: Vec::new(),
            our_view: None,
            reasserts: 0,
            entity: ped.entity().live().unwrap_or(0),
        })
    }

    /// Polls the queued albedo `RuntimeTexture` and binds it onto `DiffuseTex` once ready.
    /// 12-24: a picture the game gave up on (20 ticks in a row): all of them again from the `.tex` files.
    fn dds_fall_back(&mut self, g: &Game<'_>, rt: RuntimeTexture) -> bool {
        use core::sync::atomic::Ordering::Relaxed;
        if DDS_BROKEN.load(Relaxed) || !self.glow_path.ends_with("_e.tex") {
            return false;
        }
        if ![Some(rt), self.fur_normal, self.pending_aux[0], self.pending_aux[1]].iter().flatten().any(|t| t.failed(g)) {
            DDS_FAILS.store(0, Relaxed);
            return false;
        }
        if DDS_FAILS.fetch_add(1, Relaxed) < 20 {
            return false;
        }
        DDS_BROKEN.store(true, Relaxed);
        crate::log!("dds: the game gave up on a picture; the .tex files are used for the rest of the session");
        let stem = String::from(self.glow_path.trim_end_matches("_e.tex"));
        let n = viper_rt::sys::now_ms() & 0xFFFF_FFFF;
        self.pending_tex = tex_from_file(g, &alloc::format!("viper_ft_{n:x}"), &alloc::format!("{stem}.tex"), true);
        self.fur_normal = tex_from_file(g, &alloc::format!("viper_ft_{n:x}_n"), &alloc::format!("{stem}_n.tex"), false);
        self.pending_aux[0] = g.create_texture(&alloc::format!("viper_ft_{n:x}_f"), 4, 4, &[128u8, 128, 255, 255].repeat(16)).ok();
        self.pending_aux[1] = tex_from_file(g, &alloc::format!("viper_ft_{n:x}_s"), &alloc::format!("{stem}_s.tex"), false);
        true
    }

    pub fn tick_texture(&mut self, g: &Game<'_>) {
        if self.render_data_moved(){return;}
        self.keep_hidden();
        if self.tex_bound {
            if self.avatar_weather.ever {
                let want=GLOW_TEST.load(core::sync::atomic::Ordering::Relaxed);
                let live=LIVE_TEST.load(core::sync::atomic::Ordering::Relaxed);
                // Clear only this avatar's verified wet view BEFORE built-in debug/glow changes
                // the live material or clones it for RT. Stale/outfit data was rejected above.
                if self.avatar_weather.strength==0. && self.avatar_weather.restore_now ||
                   want!=self.avatar_weather.last_glow || live!=self.avatar_weather.last_test {
                    self.rain_restore_active(g);
                }
                self.avatar_weather.last_glow=want;self.avatar_weather.last_test=live;
            }
            self.live_skin_test(g);
            self.glow_step(g);
            self.glow_list();
            self.keep_views();
            // Initial verification gates reveal. Later checks never hide the player.
            if self.color_wait>0 {
                self.color_wait-=1;
                if self.color_wait==0 {self.check_muspo_colors(g);}
            } else if !self.color_checks.is_empty() && !self.glow_on() {
                if self.color_poll==0 {
                    self.color_poll=9;
                    let idx=self.color_index%self.color_checks.len();
                    self.color_index=idx+1;
                    let (sg,index,original,hash,slot,want)=self.color_checks[idx];
                    // Sample one live local slot. Only resolve the material hash
                    // again on mismatch, never cache a data pointer across ticks.
                    if self.host_sgs.contains(&sg) && index==0 &&
                       rd_chk::<u16>(sg+nm::SG_COUNT)==Some(1) &&
                       rd_chk::<usize>(sg+nm::SG_SHADERS).filter(|p|plausible(*p))
                           .and_then(|p|rd_chk::<usize>(p))==Some(original) {
                        if let Some(data)=rd_chk::<usize>(original+nm::SHADER_DATA).filter(|p|plausible(*p)) {
                            if rd_chk::<usize>(data+0x10).filter(|p|plausible(*p))
                                .and_then(|p|rd_chk::<usize>(p+slot as usize*8)).is_some()
                                && instance_get_texture_view(data,slot)!=want {
                                self.color_poll=90;
                                crate::log!("Muspo color drift group={sg:x} hash={hash:x} slot={slot}");
                                self.check_muspo_colors(g);
                            }
                        }
                    }
                } else {self.color_poll-=1;}
            }
            return;
        }
        let Some(rt) = self.pending_tex else {
            self.tex_bound = true;
            return;
        };
        if self.dds_fall_back(g, rt) {
            return;
        }
        if !rt.is_ready(g) || self.fur_normal.is_some_and(|t|!t.is_ready(g)) || self.pending_aux.iter().flatten().any(|t| !t.is_ready(g)) {
            return;
        }
        if let Some(tex_ptr) = resolve_runtime_texture_ptr(g, rt) {
            let aux = |t: Option<RuntimeTexture>| t.and_then(|t| resolve_runtime_texture_ptr(g, t));
            let bindings = TextureBindings {
                diffuse: Some(tex_ptr),
                bump: aux(self.fur_normal).or_else(||aux(self.pending_aux[0])),
                spec: aux(self.pending_aux[1]),
            };
            let spec2 = NATIVE_SPEC2.load(core::sync::atomic::Ordering::Relaxed);
            let skin_mask = NATIVE_SKIN_MASK.load(core::sync::atomic::Ordering::Relaxed);
            let black = if skin_mask || spec2 == 2 {
                match black_texture(g) {
                    Ok(b) => b,
                    Err(()) => return, // still uploading: next tick
                }
            } else {
                None
            };
            let cavity = if self.cavity {
                match cavity_texture(g) {
                    Ok(c) => c,
                    Err(()) => return, // still uploading: next tick
                }
            } else {
                None
            };
            let mut total = 0usize;
            if crate::debug::enabled() {
                let mut seen: Vec<usize> = Vec::new();
                for &sg in &self.host_sgs {
                    if !seen.contains(&sg) {
                        seen.push(sg);
                        log_group_textures("orig", sg);
                    }
                }
            }
            let mut bind_sgs = self.host_sgs.clone();
            if NATIVE_LOD_SLOTS.load(core::sync::atomic::Ordering::Relaxed) {
                let mut extra = Vec::new();
                for s in &self.saved_lods {
                    for sg in lod_slot_sgs(s) {
                        if !bind_sgs.contains(&sg) && !extra.contains(&sg) {
                            extra.push(sg);
                        }
                    }
                }
                crate::log!("native_mesh: Muspo's textures also go on the MID/LOW materials {extra:x?} (native_lod_slots)");
                bind_sgs.extend(extra);
            }
            for &sg in &bind_sgs {
                total += bind_shader_group_textures(sg, bindings, &mut self.tex_backup);
                // Some ped shaders (e.g. soldiers' outfit shaders) have no DiffuseTex: their
                // colour comes from sampler 0x0149D3C3. Bind the colour there too.
                let alt = if group_has_texture(sg, nm::HASH_DIFFUSE_TEX) {
                    match spec2 { 0 => None, 2 => black, _ => bindings.spec }
                } else {
                    None
                };
                total += bind_shader_group_texture_hashes(sg, &[HASH_ALT_DIFFUSE], alt.unwrap_or(tex_ptr), &mut self.tex_backup);
                let masked = match black {
                    Some(b) if skin_mask => bind_shader_group_texture_hashes(sg, &[HASH_BLOOD_FLOW], b, &mut self.tex_backup),
                    _ => 0,
                };
                total += masked;
                if let (Some(c), true) = (cavity, self.host_sgs.contains(&sg)) {
                    let n = bind_shader_group_texture_hashes(sg, &[HASH_CAVITY], c, &mut self.tex_backup);
                    total += n;
                    crate::log!("native_mesh: sg={sg:#x} cavity map -> fur off, harness on ({n} slots) (native_cavity_map)");
                }
                crate::log!("native_mesh: sg={sg:#x} SpecTexture2 -> {} ; BloodFlowMask -> {} ({masked} slots) (native_spec2 {spec2}, native_skin_mask {skin_mask})",
                    if alt.is_none() { "our colour" } else if spec2 == 2 { "black" } else { "our surface" }, if masked > 0 { "black" } else { "the game's" });
                let extra: Vec<u32> = NATIVE_EXTRA_TEX
                    .iter()
                    .map(|h| h.load(core::sync::atomic::Ordering::Relaxed))
                    .filter(|&h| h != 0)
                    .collect();
                if !extra.is_empty() {
                    total += bind_shader_group_texture_hashes(sg, &extra, tex_ptr, &mut self.tex_backup);
                }
                // The game's shared detail samplers (tiling skin pores / cloth weave) drawn with
                // her UVs give a woolly look: this shader instance's slots get the flat map.
                let fm = NATIVE_FLAT_MASK.load(core::sync::atomic::Ordering::Relaxed);
                if let Some(flat) = aux(self.pending_aux[0]) {
                    let hs: Vec<u32> = [0x0CD2_7763u32, 0x7C00_55B9, 0xC1C0_1CC4]
                        .into_iter()
                        .enumerate()
                        .filter(|(b, _)| (fm >> b) & 1 != 0)
                        .map(|(_, h)| h)
                        .collect();
                    if !hs.is_empty() {
                        let n = bind_shader_group_texture_hashes(sg, &hs, flat, &mut self.tex_backup);
                        crate::log!("native_mesh: sg={sg:#x} detail samplers {hs:08x?} -> flat ({n} slots)");
                        total += n;
                    }
                }
            }
            crate::dlog!(
                "native_mesh: bound DiffuseTex={tex_ptr:#x} across {} shader slots",
                total
            );
            crate::log!("Muspo textures: custom normal={} surface={} bound slots={}",self.fur_normal.is_some(),bindings.spec.is_some(),total);
            // Only the two HD shader instances from the player's outfit.
            // No descriptor writes, including the colour and normal maps.
            if self.parts.len()==2 {
                for &sg in &bind_sgs {
                    let mut detail=0;
                    if let Some(flat)=aux(self.pending_aux[0]) {
                        detail=bind_shader_group_texture_hashes(sg,&[0x5078_6037,0xF758_9342,0x7190_CD19],flat,&mut self.tex_backup);
                    }
                    crate::log!("Holo material instance {sg:#x}, {detail} local detail slots, no global view writes");
                }
            } else {
                self.find_color_views(tex_ptr, bindings.bump);
            }
        } else {
            return;
        }
        if self.parts.len()==2 && self.fur_normal.is_some() {
            self.color_checks.clear();
            self.color_wait=8; self.color_poll=90; self.color_index=0;
            for &sg in &self.host_sgs {
                for hash in [nm::HASH_DIFFUSE_TEX,HASH_ALT_DIFFUSE] {
                    if hash==HASH_ALT_DIFFUSE && NATIVE_SPEC2.load(core::sync::atomic::Ordering::Relaxed)!=0 && group_has_texture(sg,nm::HASH_DIFFUSE_TEX) {continue;}
                    let Some(count)=rd_chk::<u16>(sg+nm::SG_COUNT) else {continue};
                    for index in 0..(count as usize).min(MAX_GROUP_SHADERS) {
                        let Some((sh,slot,view))=Self::muspo_color(sg,index,hash) else {continue};
                        if plausible(view) && OUR_VIEWS.contains(view) {
                            self.color_checks.push((sg,index,sh,hash,slot,view));
                            crate::log!("Muspo color watching group={sg:x} shader={sh:x} hash={hash:x} slot={slot}");
                        }
                    }
                }
            }
        }
        self.tex_bound = true;
    }

    fn muspo_color(sg:usize,index:usize,hash:u32)->Option<(usize,u16,usize)> {
        if !plausible(sg) || index>=rd_chk::<u16>(sg+nm::SG_COUNT)? as usize {return None;}
        let list=rd_chk::<usize>(sg+nm::SG_SHADERS)?;
        if !plausible(list){return None;}
        let sh=rd_chk::<usize>(list+8*index)?;
        if !plausible(sh) || !shader_readable(sh){return None;}
        let slot=shader_var_slot(sh,hash,VAR_TYPE_TEXTURE)?;
        let data=rd_chk::<usize>(sh+nm::SHADER_DATA)?;
        if !plausible(data){return None;}
        let table=rd_chk::<usize>(data+0x10)?;
        if !plausible(table){return None;}
        rd_chk::<usize>(table+8*slot as usize)?;
        Some((sh,slot,instance_get_texture_view(data,slot)))
    }

    pub fn muspo_ready(&self)->bool {
        self.tex_bound && self.color_wait==0 &&
            (self.parts.len()!=2 || self.fur_normal.is_none() ||
             self.host_sgs.iter().all(|sg|self.color_checks.iter().any(|t|t.0==*sg && t.3==nm::HASH_DIFFUSE_TEX)))
    }

    /// Applies the live skin test picked with F3, one change per tick at most.
    fn live_skin_test(&mut self, g: &Game<'_>) {
        let want = LIVE_TEST.load(core::sync::atomic::Ordering::Relaxed);
        if want == self.live_test || self.color_wait > 0 || self.host_sgs.is_empty() || self.glow_on() {
            return;
        }
        // Only the two-part avatars with the usual slot settings: the normal state is known there.
        if self.parts.len() != 2 || self.fur_normal.is_none()
            || NATIVE_SPEC2.load(core::sync::atomic::Ordering::Relaxed) != 1
            || !NATIVE_SKIN_MASK.load(core::sync::atomic::Ordering::Relaxed)
            || NATIVE_FLAT_MASK.load(core::sync::atomic::Ordering::Relaxed) != 3 {
            return;
        }
        for &sg in &self.host_sgs {
            if rd_chk::<u16>(sg + nm::SG_COUNT) != Some(1) {
                return;
            }
        }
        let mut solid = [0usize; 3];
        for (k, out) in solid.iter_mut().enumerate() {
            match live_texture(g, k) {
                Some(t) => *out = t,
                None => return, // still uploading: next tick
            }
        }
        let aux = |t: Option<RuntimeTexture>| t.filter(|t| t.is_ready(g)).and_then(|t| resolve_runtime_texture_ptr(g, t));
        let (Some(bump), Some(flat), Some(spec)) = (aux(self.fur_normal), aux(self.pending_aux[0]), aux(self.pending_aux[1])) else { return };
        let [black, white, matte] = solid;
        let cavity = if self.cavity {
            match cavity_texture(g) {
                Ok(c) => c.unwrap_or(white),
                Err(()) => return,
            }
        } else {
            white
        };
        let normal = |h: u32| match h {
            0xD7C3_8241 => bump,
            0xC1C0_1CC4 | 0x0149_D3C3 => spec,
            0x0814_A7FC => black,
            HASH_CAVITY => cavity,
            0xCDB6_A6B5 => white,
            _ => flat,
        };
        let now = live_slots(want);
        let mut n = 0;
        for &sg in &self.host_sgs {
            for &(h, _) in live_slots(self.live_test) {
                n += bind_shader_group_texture_hashes(sg, &[h], normal(h), &mut self.tex_backup);
            }
            for &(h, what) in now {
                let tex = match what { LiveTex::Black => black, LiveTex::White => white, LiveTex::Matte => matte, LiveTex::Flat => flat };
                n += bind_shader_group_texture_hashes(sg, &[h], tex, &mut self.tex_backup);
            }
        }
        if self.live_test == 0 {
            self.log_skin_inputs();
        }
        crate::log!("live skin test {want} shown ({}); was {}; {n} slots newly saved", live_name(want), self.live_test);
        self.live_test = want;
    }

    /// Log only: the slots the near materials' shader reads (map byte ff = not read) and its constants.
    fn log_skin_inputs(&self) {
        use core::fmt::Write;
        let mut seen: Vec<usize> = Vec::new();
        for &sg in &self.host_sgs {
            for sh in watch_group_shaders(sg) {
                if !plausible(sh) || !shader_readable(sh) || seen.contains(&sh) {
                    continue;
                }
                seen.push(sh);
                let Some(eff) = rd_chk::<usize>(sh + nm::SHADER_TEMPLATE).filter(|p| plausible(*p)).and_then(rd_chk::<usize>).filter(|p| plausible(*p)) else { continue };
                let Some(data) = rd_chk::<usize>(sh + nm::SHADER_DATA).filter(|p| plausible(*p)) else { continue };
                let map = rd_chk::<usize>(eff + 8).filter(|p| plausible(*p)).and_then(rd_chk::<[u8; 16]>).unwrap_or_default();
                crate::log!("skin inputs: group {sg:x} shader {sh:x} effect {eff:x} slot map {map:02x?}");
                let size = rd_chk::<usize>(eff + 0x18).filter(|p| plausible(*p)).and_then(rd_chk::<u16>).unwrap_or(0) as usize;
                // The constants sit right before the slot array (proven 12-18).
                let block = rd_chk::<usize>(data + 0x10).filter(|p| plausible(*p)).map(|p| p - size.min(0x400));
                let table = rd_chk::<usize>(eff + 0x20).filter(|p| plausible(*p)).and_then(rd_chk::<usize>).filter(|p| plausible(*p));
                crate::log!("skin inputs: data {data:x} head {:x?} block {block:x?} size {size:x} table {table:x?}", rd_chk::<[u64; 4]>(data).unwrap_or_default());
                let (Some(block), Some(table)) = (block, table) else { continue };
                if size == 0 || size > 0x400 || !nm_is_readable(block, size) {
                    continue;
                }
                let mut line = String::from("skin inputs: constants");
                for k in 0..64usize {
                    let Some(r) = rd_chk::<[u32; 6]>(table + 0x10 + k * 24) else { break };
                    let (ty, off) = (r[2], r[3] as usize);
                    let words = match ty { 1 | 9 => 1, 0xa => 2, 0xb => 3, 0xc => 4, _ => break };
                    if off + words * 4 > size {
                        break;
                    }
                    let _ = write!(line, " {:08x}/{:08x}@{off:x}=", r[0], r[1]);
                    for w in 0..words {
                        let _ = write!(line, "{},", unsafe { rd::<f32>(block + off + w * 4) });
                    }
                }
                crate::log!("{line}");
            }
        }
    }

    fn check_muspo_colors(&mut self,g:&Game<'_>) {
        for &(sg,index,original,hash,slot,want) in &self.color_checks {
            if !self.host_sgs.contains(&sg) || !OUR_VIEWS.contains(want) {continue;}
            let Some((sh,k,view))=Self::muspo_color(sg,index,hash) else {continue};
            if sh!=original || k!=slot || view==want {continue;}
            let Some(rt)=self.pending_tex else {return};
            if !rt.is_ready(g){return;}
            let Some(tex)=resolve_runtime_texture_ptr(g,rt) else {return};
            if self.render_data_moved() || Self::muspo_color(sg,index,hash)!=Some((sh,k,view)){return;}
            // This slot was backed up at installation. Never touch shared descriptors.
            if rd_chk::<u16>(sg+nm::SG_COUNT)!=Some(1) || index!=0 {continue;}
            set_shader_texture_by_hash(sg,hash,tex);
            let ok=Self::muspo_color(sg,index,hash)==Some((sh,k,want));
            crate::log!("Muspo color refresh group={sg:x} hash={hash:x} matched={ok}");
            if !ok {return;}
        }
    }

    /// Restores the ped's original vertex buffer, meshlet buffer, component LODs,
    /// `model->geom_count`, shader textures, and component visibility masks.
    /// Drops the texture backups so [`restore`](Self::restore) leaves our textures bound: putting
    /// the old ones back makes the game release our views, which crashed on hot reload. Runtime
    /// textures are never freed implicitly, so they stay valid.
    /// Finds the textures the host shaders take their colour from ([`HASH_MATERIAL_COLOR`]) and
    /// notes their view records; [`keep_views`](Self::keep_views) shows our texture through them.
    fn find_color_views(&mut self, tex_ptr: usize, flat_tex: Option<usize>) {
        let Some((_, ours)) = view_record(tex_ptr) else {
            crate::log!("native_mesh: our texture {tex_ptr:#x} has no view record; skin colour stays");
            return;
        };
        self.our_view = Some(unsafe { rd::<[u8; VIEW_LEN]>(ours) });
        let mut seen: Vec<usize> = self.view_swaps.iter().map(|x|x.1).collect();
        seen.extend(self.neutral_swaps.iter().map(|x|x.1));
        for &sg in &self.host_sgs {
            if !plausible(sg) {
                continue;
            }
            let sh_arr = unsafe { rd::<usize>(sg + nm::SG_SHADERS) };
            let sh_cnt = (unsafe { rd::<u16>(sg + nm::SG_COUNT) } as usize).min(MAX_GROUP_SHADERS);
            if !plausible(sh_arr) {
                continue;
            }
            for si in 0..sh_cnt {
                let sh = unsafe { rd::<usize>(sh_arr + si * 8) };
                if !plausible(sh) {
                    continue;
                }
                let data = unsafe { rd::<usize>(sh + nm::SHADER_DATA) };
                // 0xCDB6A6B5 on every skin shader; 0x12F4EBEB is the same skin texture on the
                // body but the face's own colour map on the head shaders.
                let cm = NATIVE_COLOR_MASK.load(core::sync::atomic::Ordering::Relaxed);
                for (bit, hash) in [HASH_MATERIAL_COLOR, 0x12F4_EBEB, 0x0814_A7FC].into_iter().enumerate() {
                if (cm >> bit) & 1 == 0 {
                    continue;
                }
                let Some(slot) = shader_var_slot(sh, hash, VAR_TYPE_TEXTURE) else { continue };
                let p = instance_get_texture_view(data, slot);
                match view_record(p) {
                    Some((tex, at)) if tex!=0 && at != ours && !seen.contains(&at) && unsafe{rd::<u8>(at+11)}==0xc0 => {
                        seen.push(at);
                        let old = unsafe { rd::<[u8; VIEW_LEN]>(at) };
                        crate::log!(
                            "native_mesh: colour view sg={sg:#x} shader[{si}] slot={slot} ptr={p:#x} texture={tex:#x} view={at:#x} words={:02x?}",
                            &old[4..]
                        );
                        self.view_swaps.push((tex, at, old));
                    }
                    Some(_) => {}
                    None => crate::log!("native_mesh: colour slot sg={sg:#x} shader[{si}] slot={slot} ptr={p:#x}: no view record"),
                }
                }
                // Jason's own detail maps (sampled with our UVs they paint his shirt's creases
                // and shading on her): the shader's flat default bump texture instead.
                let mask = NATIVE_NEUTRAL_MASK.load(core::sync::atomic::Ordering::Relaxed);
                let flat = shader_var_slot(sh, 0xD7C3_8241, VAR_TYPE_TEXTURE)
                    .and_then(|s| view_record(instance_get_texture_view(data, s)))
                    .map(|(_, at)| unsafe { rd::<[u8; VIEW_LEN]>(at) });
                if let Some(flat) = flat {
                    for (bit, hash) in [0x5078_6037u32, 0xF758_9342, 0x7190_CD19].into_iter().enumerate() {
                        if (mask >> bit) & 1 == 0 {
                            continue;
                        }
                        let Some(slot) = shader_var_slot(sh, hash, VAR_TYPE_TEXTURE) else { continue };
                        let p = instance_get_texture_view(data, slot);
                        let Some((tex, at)) = view_record(p) else { continue };
                        // Only a character's own (streamed) texture, never a shared default.
                        let old = unsafe { rd::<[u8; VIEW_LEN]>(at) };
                        if at == ours || seen.contains(&at) || old == flat || old[11] != 0xC0 {
                            continue;
                        }
                        seen.push(at);
                        crate::log!("native_mesh: detail view {hash:08x} sg={sg:#x} shader[{si}] texture={tex:#x} view={at:#x} -> flat default");
                        self.neutral_swaps.push((tex, at, old, flat));
                    }
                }
            }
        }
        // The outfit rows: each worn piece's real colour texture (a streamed handle, or a texture
        // object / link), which the per-draw texture lists are built from.
        for row in outfit_rows(self.entity) {
            let handle = unsafe { rd::<u64>(row + 0x18) };
            let tex = if handle >> 63 != 0 { streamed_texture(handle) } else { Some(handle as usize) };
            let Some(tex) = tex else { continue };
            match view_record(tex) {
                Some((t, at)) if t!=0 && at != ours && !seen.contains(&at) && unsafe{rd::<u8>(at+11)}==0xc0 => {
                    seen.push(at);
                    let old = unsafe { rd::<[u8; VIEW_LEN]>(at) };
                    crate::log!("native_mesh: colour view row={row:#x} texture={t:#x} view={at:#x} words={:02x?}", &old[4..]);
                    self.view_swaps.push((t, at, old));
                }
                Some(_) => {}
                None => crate::log!("native_mesh: outfit row {row:#x} colour {handle:#x}: no view record"),
            }
        }
        // A shared default group (the lower parts borrow the torso drawable's) can bind the skin
        // colour texture into normal / detail slots. Its view now shows our atlas, so those slots
        // would read orange/cream colour as normals and masks: give them the flat map instead.
        let sdm = NATIVE_SHARED_DETAIL_FLAT.load(core::sync::atomic::Ordering::Relaxed);
        let cm = NATIVE_COLOR_MASK.load(core::sync::atomic::Ordering::Relaxed);
        if let (true, Some(flat)) = (sdm != 0, flat_tex) {
            let swapped: Vec<usize> = self.view_swaps.iter().map(|s| s.1).collect();
            let mut done: Vec<usize> = Vec::new();
            for &sg in &self.host_sgs {
                if !plausible(sg) || done.contains(&sg) {
                    continue;
                }
                done.push(sg);
                let sh_arr = unsafe { rd::<usize>(sg + nm::SG_SHADERS) };
                let sh_cnt = (unsafe { rd::<u16>(sg + nm::SG_COUNT) } as usize).min(MAX_GROUP_SHADERS);
                if !plausible(sh_arr) {
                    continue;
                }
                let mut hs: Vec<u32> = Vec::new();
                for (bit, hash) in [0x0814_A7FCu32, 0x5078_6037, 0xF758_9342, 0x7190_CD19].into_iter().enumerate() {
                    if (sdm >> bit) & 1 == 0 || (hash == 0x0814_A7FC && (cm >> 2) & 1 != 0) {
                        continue;
                    }
                    let hit = (0..sh_cnt).any(|si| {
                        let sh = unsafe { rd::<usize>(sh_arr + si * 8) };
                        if !plausible(sh) {
                            return false;
                        }
                        let data = unsafe { rd::<usize>(sh + nm::SHADER_DATA) };
                        if !plausible(data) {
                            return false;
                        }
                        shader_var_slot(sh, hash, VAR_TYPE_TEXTURE)
                            .and_then(|s| view_record(instance_get_texture_view(data, s)))
                            .is_some_and(|(_, at)| swapped.contains(&at))
                    });
                    if hit {
                        hs.push(hash);
                    }
                }
                if !hs.is_empty() {
                    let n = bind_shader_group_texture_hashes(sg, &hs, flat, &mut self.tex_backup);
                    crate::log!("native_mesh: shared detail sg={sg:#x} {hs:08x?} held our colour -> flat {flat:#x} ({n} slots)");
                }
            }
        }
        // Every texture variable of every host shader, with the texture behind it: which ones
        // the face actually samples (diagnostic, once per install).
        for (hi, &sg) in self.host_sgs.iter().enumerate() {
            if !plausible(sg) {
                continue;
            }
            let sh_arr = unsafe { rd::<usize>(sg + nm::SG_SHADERS) };
            let sh_cnt = (unsafe { rd::<u16>(sg + nm::SG_COUNT) } as usize).min(MAX_GROUP_SHADERS);
            if !plausible(sh_arr) {
                continue;
            }
            for si in 0..sh_cnt {
                let sh = unsafe { rd::<usize>(sh_arr + si * 8) };
                if !plausible(sh) {
                    continue;
                }
                let tpl = unsafe { rd::<usize>(sh + nm::SHADER_TEMPLATE) };
                let eff = if plausible(tpl) { unsafe { rd::<usize>(tpl) } } else { 0 };
                let data = unsafe { rd::<usize>(sh + nm::SHADER_DATA) };
                if !plausible(eff) || !plausible(data) {
                    continue;
                }
                let lcnt = unsafe { rd::<u8>(eff + nm::EFFECT_LOCAL_COUNT) } as usize;
                let locals = unsafe { rd::<usize>(eff + nm::EFFECT_LOCALS) };
                if !plausible(locals) {
                    continue;
                }
                let mut line = alloc::format!("host[{hi}] sg={sg:#x} shader[{si}] eff={eff:#x}:");
                for li in 0..lcnt {
                    let lp = locals + li * 16;
                    if unsafe { rd::<u8>(lp + 12) } != VAR_TYPE_TEXTURE {
                        continue;
                    }
                    let name = unsafe { rd::<u32>(lp) };
                    let slot = unsafe { rd::<u16>(lp + 8) };
                    let v = instance_get_texture_view(data, slot);
                    let r = view_record(v).map(|(t, at)| {
                        let w = unsafe { rd::<[u8; 8]>(at + 4) };
                        alloc::format!("t={t:#x} v={at:#x}{} {:02x?}", if seen.contains(&at) { "*" } else { "" }, w)
                    });
                    line.push_str(&alloc::format!(" [{name:08x} {}]", r.unwrap_or_else(|| alloc::format!("p={v:#x}"))));
                }
                crate::log!("native_mesh: tex {line}");
                // Read-only: every other variable (floats, vectors) with the raw instance entry
                // and, when it points at readable memory, the first four floats there. Hosts that
                // share an effect but draw differently should differ here.
                let mut pl = alloc::format!("host[{hi}] sg={sg:#x} shader[{si}] sh_hdr={:08x?}:", unsafe { rd::<[u32; 8]>(sh) });
                for li in 0..lcnt {
                    let lp = locals + li * 16;
                    let ty = unsafe { rd::<u8>(lp + 12) };
                    if ty == VAR_TYPE_TEXTURE {
                        continue;
                    }
                    let name = unsafe { rd::<u32>(lp) };
                    let slot = unsafe { rd::<u16>(lp + 8) };
                    let meta = unsafe { rd::<[u8; 4]>(lp + 12) };
                    let ent_at = data + slot as usize * 8;
                    if !nm_is_readable(ent_at, 8) {
                        continue;
                    }
                    let ent = unsafe { rd::<usize>(ent_at) };
                    let vals = if plausible(ent) && nm_is_readable(ent, 16) {
                        let f = unsafe { rd::<[f32; 4]>(ent) };
                        alloc::format!("{:.3?}", f)
                    } else {
                        alloc::format!("{:.3?}", [f32::from_bits(ent as u32), f32::from_bits((ent >> 32) as u32)])
                    };
                    pl.push_str(&alloc::format!(" [{name:08x} t{ty} m{meta:02x?} s{slot} e={ent:#x} {vals}]"));
                }
                crate::log!("native_mesh: params {pl}");
            }
        }
        crate::log!(
            "native_mesh: {} skin colour textures will show the model's texture (ours view={ours:#x} words={:02x?})",
            self.view_swaps.len(),
            &self.our_view.unwrap()[4..]
        );
        self.keep_views();
    }

    /// Writes our view over each noted colour view whose texture still owns it (streaming may
    /// rewrite a view; a texture let go gives its view to another).
    fn keep_views(&mut self) {
        for &(tex, at, old, flat) in &self.neutral_swaps {
            if tex != 0 && view_record(tex).map(|v| v.1) != Some(at) {
                continue;
            }
            if unsafe { rd::<[u8; VIEW_LEN]>(at) } == old {
                unsafe { wr::<[u8; VIEW_LEN]>(at, flat) };
                let _ = gpu_refresh(at, VIEW_LEN);
            }
        }
        let Some(new) = self.our_view else { return };
        for &(tex, at, old) in &self.view_swaps {
            if tex != 0 && view_record(tex).map(|v| v.1) != Some(at) {
                continue;
            }
            if unsafe { rd::<[u8; VIEW_LEN]>(at) } == old {
                unsafe { wr::<[u8; VIEW_LEN]>(at, new) };
                let _ = gpu_refresh(at, VIEW_LEN);
            }
        }
    }

    /// Re-applies what hides the original character when the game resets it: component
    /// visibility, the low-LOD list, and the host components' MID/LOW drawables (pinned to HD).
    /// Diagnostic: logs the player's draw handler, render data, component drawables and outfit
    /// rows whenever they change (weapon on back brought the stock outfit back).
    fn watch_outfit(&self) {
        use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
        static TICK: AtomicU32 = AtomicU32::new(0);
        static LAST: AtomicU64 = AtomicU64::new(0);
        static LINES: AtomicU32 = AtomicU32::new(0);
        if TICK.fetch_add(1, Relaxed) % 10 != 0 || LINES.load(Relaxed) > 1500 { return; }
        let ok = |a: usize, n: usize| plausible(a) && nm_is_readable(a, n);
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix = |v: u64| { h ^= v; h = h.wrapping_mul(0x100000001b3); };
        let mut text = String::new();
        let dh = if ok(self.ped_ptr, g::ENTITY_DRAWABLE + 8) { unsafe { rd::<usize>(self.ped_ptr + g::ENTITY_DRAWABLE) } } else { 0 };
        mix(dh as u64);
        text.push_str(&alloc::format!("dh={dh:#x} (install dh={:#x})", self.comp_guard.draw_handler));
        for rdp in render_data_ptrs(dh) {
            let (cc, ep, mask, low) = unsafe { (
                (rd::<u32>(rdp + nm::RD_COMP_COUNT) as usize).min(MAX_PED_COMPONENTS),
                rd::<usize>(rdp + nm::RD_COMP_ENTRIES),
                rd::<[u32; 2]>(rdp + nm::RD_HIDDEN_MASK),
                rd::<i32>(rdp + nm::RD_LOW_LOD_COUNT)) };
            let known = self.comp_guard.backups.iter().any(|b| b.render_data == rdp);
            mix(rdp as u64); mix(cc as u64); mix(ep as u64);
            text.push_str(&alloc::format!(" | rd={rdp:#x} known={known} cc={cc} entries={ep:#x} mask={mask:08x?} low={low}:"));
            if !ok(ep, cc * nm::COMP_ENTRY_STRIDE) { continue; }
            for i in 0..cc {
                let e = ep + i * nm::COMP_ENTRY_STRIDE;
                let (drw, sg, fl) = unsafe { (rd::<usize>(e + nm::COMP_DRW_HD), rd::<usize>(e + nm::COMP_SG_HD), rd::<u8>(e + nm::COMP_FLAGS)) };
                mix(drw as u64);
                if !self.hosts.contains(&i) { mix(sg as u64); }
                if drw != 0 { text.push_str(&alloc::format!(" {i}:{drw:#x}/{sg:#x}/f{fl:x}")); }
            }
        }
        let rows = outfit_rows(self.entity);
        text.push_str(&alloc::format!(" | rows={}", rows.len()));
        for r in &rows {
            let c = if ok(*r + 0x18, 8) { unsafe { rd::<usize>(*r + 0x18) } } else { 0 };
            mix(*r as u64); mix(c as u64);
            text.push_str(&alloc::format!(" {r:#x}:{c:#x}"));
        }
        if LAST.swap(h, Relaxed) != h {
            LINES.fetch_add(1, Relaxed);
            crate::log!("native_mesh: OUTFIT WATCH {text}");
        }
    }

    /// Whether the game has given the character new render data (a weapon slung on the back
    /// does this, and it stays after the weapon is gone): what we hid and rebound then belongs
    /// to the old render data, which the game may free.
    pub fn render_data_moved(&self) -> bool {
        let _query_scope = NmqScope::enter(2);
        let now=render_data_ptrs(self.comp_guard.draw_handler);
        let old=&self.comp_guard.backups;
        if now.is_empty() || old.len()!=now.len(){return true;}
        for r in now {
            let Some(b)=old.iter().find(|b|b.render_data==r) else{return true};
            if rd_chk::<usize>(r+0x30)!=Some(b.source_entries)
              || rd_chk::<u32>(r+nm::RD_COMP_COUNT).map(|n|n as usize)!=Some(b.entry_flags.len())
              || rd_chk::<usize>(r+nm::RD_COMP_ENTRIES)!=b.entry_flags.first().map(|v|v.0){return true;}
            for (part,&idx) in self.parts.iter().zip(&self.hosts){
                let Some(&(e,_))=b.entry_flags.get(idx) else{return true};
                let expected=part.private_entry.map(|(_,dst)|dst).unwrap_or(part.drawable);
                if part.private_entry.is_some() && (!plausible(b.source_entries) ||
                    rd_chk::<usize>(b.source_entries+idx*0x50+nm::COMP_DRW_HD)!=Some(expected)){return true;}
                if rd_chk::<usize>(e+nm::COMP_DRW_HD)!=Some(expected)
                   || !rd_chk::<usize>(e+nm::COMP_SG_HD).is_some_and(|v|self.host_sgs.contains(&v)){return true;}
            }
        }
        false
    }

    // A fresh outfit may reorder the original drawables. Rebind only the
    // per-character fields. Never restore or rewrite the live mesh buffers here.
    pub fn rebind_outfit(&mut self,ped:&Ped<'_>)->Option<()> {
        let dh=ped_draw_handler(ped);
        if dh==0 || ped.entity().live().ok()?!=self.entity || self.parts.len()!=2 || !self.is_live(){return None;}
        let rds=render_data_ptrs(dh);
        if rds.is_empty(){return None;}
        let mut hosts=Vec::new();
        let mut sources=Vec::new();
        let mut groups=Vec::new();
        let mut lods=Vec::new();
        let mut identity=Vec::new();
        for &r in &rds{
            let cc=rd_chk::<u32>(r+nm::RD_COMP_COUNT)? as usize;
            let ep=rd_chk::<usize>(r+nm::RD_COMP_ENTRIES)?;
            if !(2..=MAX_PED_COMPONENTS).contains(&cc) || !plausible(ep)
              || !nm_is_writable(ep,cc*nm::COMP_ENTRY_STRIDE)
              || !nm_is_writable(r,0x400){return None;}
            let mut found=Vec::new();
            for part in &self.parts{
                let target=part.private_entry.map(|(_,dst)|dst).unwrap_or(part.drawable);
                let idx=(0..cc).find(|i|rd_chk::<usize>(ep+i*nm::COMP_ENTRY_STRIDE+nm::COMP_DRW_HD).is_some_and(|p|p==part.drawable || p==target))?;
                if found.contains(&idx){return None;}
                found.push(idx);
                let e=ep+idx*nm::COMP_ENTRY_STRIDE;
                let sg=rd_chk::<usize>(e+nm::COMP_SG_HD)?;
                if !plausible(sg) || !matches!(rd_chk::<u16>(sg+nm::SG_COUNT),Some(1..=16)){return None;}
                if !groups.contains(&sg){groups.push(sg);}
                let src=rd_chk::<usize>(r+0x30)?;
                if !plausible(src)||rd_chk::<u32>(r+0x28)!=Some(cc as u32){return None;}
                for e in [e,src+idx*0x50] {
                    if !nm_is_writable(e,0x50) ||
                        !rd_chk::<usize>(e+nm::COMP_DRW_HD).is_some_and(|p|p==part.drawable||p==target) ||
                        rd_chk::<usize>(e+nm::COMP_SG_HD)!=Some(sg){return None;}
                    lods.push(SavedCompLods{entry_addr:e,material_link:None,torso:None,
                        source_list:e==src+idx*0x50, private:(target!=part.drawable).then_some((part.drawable,target)),
                        far:part.far_drw,
                        orig_drw_mid:rd_chk(e+nm::COMP_DRW_MID)?, orig_sg_mid:rd_chk(e+nm::COMP_SG_MID)?,
                        orig_drw_low:rd_chk(e+nm::COMP_DRW_LOW)?, orig_sg_low:rd_chk(e+nm::COMP_SG_LOW)?});
                }
            }
            if !hosts.is_empty() && hosts!=found{return None;}
            hosts=found;
            identity.push((r,ep,cc));
            sources.push((r,rd_chk::<usize>(r+0x30)?));
        }
        let mut maps=Vec::new();
        for (orig,want) in &self.remaps {
            if orig.len()!=want.len() || orig==want{continue;}
            for addr in find_cached_palette_maps_for_want(dh,orig){
                if nm_is_writable(addr,want.len()*2){
                    maps.push((addr,orig.clone(),want.clone()));
                }
            }
        }
        if sources.iter().any(|&(r,src)|rd_chk::<usize>(r+0x30)!=Some(src)) || render_data_ptrs(dh)!=rds || identity.iter().any(|&(r,e,c)|rd_chk::<usize>(r+nm::RD_COMP_ENTRIES)!=Some(e)
            ||rd_chk::<u32>(r+nm::RD_COMP_COUNT)!=Some(c as u32)){return None;}
        // When the baseline 14-piece outfit gains one extra attachment,
        // preserve that final item. The 19-piece respawn layout is reordered.
        if hosts.as_slice()==[7,8] && identity.iter().all(|&(_,_,cc)|cc==15) {
            let extra=identity.iter().all(|&(_,ep,_)| {
                let e=ep+14*nm::COMP_ENTRY_STRIDE;
                rd_chk::<usize>(e+nm::COMP_DRW_HD).is_some_and(plausible)
                    && rd_chk::<usize>(e+nm::COMP_SG_HD)==Some(0)
            });
            if extra {hosts.push(14);}
        }
        let guard=hide_ped_components_keep(ped,&hosts)?;
        self.comp_guard=guard;
        for item in &lods {
            if let Some((_,dst))=item.private {
                unsafe {wr::<usize>(item.entry_addr+nm::COMP_DRW_HD,dst);}
            }
        }
        self.saved_lods=lods;
        self.hosts=hosts;
        self.host_comp_idx=self.hosts[0];
        self.host_sgs=groups;
        self.color_checks.clear();
        self.tex_backup.slots.clear();
        self.palmap_backup.clear();
        self.exact_keep.0.clear();
        self.tex_bound=false;
        if self.render_data_moved(){return None;}
        for (at,orig,want) in maps{
            if orig.iter().enumerate().all(|(k,&v)|rd_chk::<u16>(at+2*k)==Some(v)){
                for (k,&v) in want.iter().enumerate(){unsafe{wr::<u16>(at+k*2,v);}}
                self.palmap_backup.push((at,orig));
                self.exact_keep.0.push((at,want));
            }
        }
        crate::log!("Holo rebound outfit {:?} slots {:?} refreshed maps {}, buffers unchanged",identity,self.hosts,self.palmap_backup.len());
        Some(())
    }

    pub fn forget_render_data(&mut self) {
        self.lists = None;
        self.saved_lods.clear();
        self.comp_guard.backups.clear();
        self.palmap_backup.clear();
        self.exact_keep.0.clear();
        self.color_checks.clear();
        self.tex_backup.slots.clear();
    }

    /// Round 19b: rewrites cached palette maps that appeared since the install with an original
    /// map's content (e.g. one for another detail level) to Muspo's map; logs the cache's map
    /// lengths once and when they change.
    fn palmap_sweep(&mut self) {
        use core::sync::atomic::AtomicU64;
        static SIG: AtomicU64 = AtomicU64::new(0);
        let pairs: Vec<(Vec<u16>, Vec<u16>)> = self
            .exact_keep
            .0
            .iter()
            .filter_map(|(m, want)| self.palmap_backup.iter().find(|(a, _)| a == m).map(|(_, o)| (o.clone(), want.clone())))
            .filter(|(o, w)| o.len() >= 2 && o.len() == w.len() && o != w)
            .collect();
        mid_pal_sweep(&self.saved_lods);
        if pairs.is_empty() {
            return;
        }
        self.palmap_sweep_rds(&pairs, &SIG);
    }

    fn palmap_sweep_rds(&mut self, pairs: &[(Vec<u16>, Vec<u16>)], sig: &core::sync::atomic::AtomicU64) {
        use core::sync::atomic::Ordering::Relaxed;
        let mut lens: Vec<(usize, u16)> = Vec::new();
        let mut found: Vec<(usize, u16)> = Vec::new();
        let mut patched = 0usize;
        let rds: Vec<usize> = self.comp_guard.backups.iter().map(|b| b.render_data).filter(|r| plausible(*r)).collect();
        for &rd_ptr in &rds {
            let Some(x) = rd_chk::<usize>(rd_ptr + 0x90).filter(|x| plausible(*x)) else { continue };
            for off in (0..0x1000usize).step_by(8) {
                let Some(y) = rd_chk::<usize>(x + off) else { break };
                if !plausible(y) || !nm_is_readable(y, 4) {
                    continue;
                }
                let cnt = unsafe { rd::<u16>(y) };
                if cnt < 2 || cnt > 1024 || !nm_is_readable(y, 2 + cnt as usize * 2) {
                    continue;
                }
                lens.push((off / 8, cnt));
                found.push((y + 2, cnt));
                let m = y + 2;
                if self.palmap_backup.iter().any(|(a, _)| *a == m) {
                    continue;
                }
                for (orig, want) in pairs {
                    if want.len() > cnt as usize || !nm_is_writable(m, want.len() * 2) {
                        continue;
                    }
                    let same = orig.iter().enumerate().all(|(k, &v)| {
                        let got = unsafe { rd::<u16>(m + k * 2) };
                        got == v || (v == u16::MAX && got == 0)
                    });
                    if same {
                        for (k, &v) in want.iter().enumerate() {
                            unsafe { wr::<u16>(m + k * 2, v) };
                        }
                        self.palmap_backup.push((m, orig.clone()));
                        self.exact_keep.0.push((m, want.clone()));
                        patched += 1;
                        break;
                    }
                }
            }
        }
        for (orig, want) in pairs {
            let changed: Vec<usize> = (0..orig.len().min(want.len())).filter(|&k| orig[k] != want[k]).collect();
            if changed.len() < 2 {
                continue;
            }
            for &(m, cnt) in &found {
                let n = cnt as usize;
                if n < 27 || self.palmap_backup.iter().any(|(a, _)| *a == m) {
                    continue;
                }
                let inr: Vec<usize> = changed.iter().copied().filter(|&k| k < n).collect();
                let hit: Vec<usize> = inr.iter().copied().filter(|&k| unsafe { rd::<u16>(m + k * 2) } == orig[k]).collect();
                if hit.is_empty() {
                    continue;
                }
                let ok = NATIVE_FAR_SLOTS.load(Relaxed) && hit.len() == inr.len() && inr.len() >= 2 && nm_is_writable(m, n * 2);
                crate::log!(
                    "native_mesh: cache map {m:#x} ({n} entries) holds the original bone at re-pointed slots {hit:?} of {inr:?}; {} (native_far_slots)",
                    if ok { "Muspo's bones written at those slots" } else { "left alone" }
                );
                if ok {
                    let cur: Vec<u16> = (0..n).map(|k| unsafe { rd::<u16>(m + k * 2) }).collect();
                    let mut new = cur.clone();
                    for &k in &inr {
                        new[k] = want[k];
                        unsafe { wr::<u16>(m + k * 2, want[k]) };
                    }
                    self.palmap_backup.push((m, cur));
                    self.exact_keep.0.push((m, new));
                    patched += 1;
                }
            }
        }
        if NATIVE_MID_PALETTE.load(Relaxed) {
            for (orig, want) in pairs {
                for &(m, cnt) in &found {
                    let n = cnt as usize;
                    if n + 1 != want.len() || n < 2 || self.palmap_backup.iter().any(|(a, _)| *a == m) || !nm_is_writable(m, n * 2) {
                        continue;
                    }
                    let cur: Vec<u16> = (0..n).map(|k| unsafe { rd::<u16>(m + k * 2) }).collect();
                    let same = (0..n).filter(|&k| cur[k] == orig[k] || cur[k] == orig[k + 1]).count();
                    let ok = same * 5 >= n * 4;
                    crate::log!(
                        "native_mesh: MID palette map {m:#x} ({n} entries): {same} match the original HD map at k or k+1; {} (native_mid_palette)",
                        if ok { "Muspo's map written into it" } else { "left alone" }
                    );
                    if ok {
                        for k in 0..n {
                            unsafe { wr::<u16>(m + k * 2, want[k]) };
                        }
                        self.palmap_backup.push((m, cur));
                        self.exact_keep.0.push((m, want[..n].to_vec()));
                        patched += 1;
                    }
                }
            }
        }
        let mut h: u64 = 1469598103934665603;
        for (i, c) in &lens {
            h = (h ^ (*i as u64) ^ ((*c as u64) << 20)).wrapping_mul(1099511628211);
        }
        if patched > 0 || sig.swap(h, Relaxed) != h {
            crate::log!(
                "native_mesh: palette maps in the cache: {} [slot:length] {:?}; Muspo's map lengths {:?}; {patched} more rewritten now (native_lod_slots)",
                lens.len(),
                lens.iter().take(40).collect::<Vec<_>>(),
                pairs.iter().map(|(o, _)| o.len()).collect::<Vec<_>>()
            );
        }
    }

    /// Keeps the near bone list on every detail level of our parts. True = it is there, so the near mesh fits everywhere.
    fn one_list(&mut self) -> bool {
        let rds = render_data_ptrs(self.comp_guard.draw_handler);
        if !NATIVE_ONE_LIST.load(core::sync::atomic::Ordering::Relaxed) {
            if let Some(l) = self.lists.take() {
                l.undo(&rds);
            }
            return false;
        }
        let [only] = rds[..] else { return false };
        if !self.lists.as_ref().is_some_and(|l| l.same(&rds) && self.hosts.iter().all(|h| l.parts.iter().any(|p| p.0 == *h))) {
            if let Some(l) = self.lists.take() {
                l.undo(&rds);
            }
            let Some(l) = OneList::take(only, &self.hosts).filter(|l| l.parts.len() == self.hosts.len()) else { return false };
            crate::log!("native_mesh: near bone list on every detail level: parts {:?}, bones per level {:?} (native_one_list)", l.parts, l.counts);
            self.lists = Some(l);
        }
        self.lists.as_ref().map(|l| l.apply());
        true
    }

    fn keep_hidden(&mut self) {
        // tick_texture validated the current outfit immediately before this call.
        let mut n = self.comp_guard.reassert(&self.hosts);
        if self.tex_bound && NATIVE_LOD_SLOTS.load(core::sync::atomic::Ordering::Relaxed) {
            use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
            static SWEEP_CALL: AtomicU64 = AtomicU64::new(0);
            static SWEEP_LAST: AtomicU64 = AtomicU64::new(u64::MAX - 16);
            let ticket = SWEEP_CALL.fetch_add(1, Relaxed);
            if self.palette_sweep_wait != 0 {
                self.palette_sweep_wait -= 1;
            } else {
                let last = SWEEP_LAST.load(Relaxed);
                // A due swap retries on its next eligible call. Odd spacing lets a
                // stable partner progress even if the other swap is reinstalled each frame.
                if (17..(1u64 << 63)).contains(&ticket.wrapping_sub(last))
                    && SWEEP_LAST.compare_exchange(last, ticket, Relaxed, Relaxed).is_ok() {
                    self.palette_sweep_wait = 59;
                    self.palmap_sweep();
                }
            }
        }
        // Exact-bone palettes: the game may rebuild them from the original outfit data.
        if NATIVE_KEEP_PALETTE.load(core::sync::atomic::Ordering::Relaxed) {
            let mut drift = 0usize;
            for (m, want) in &self.exact_keep.0 {
                if !nm_is_writable(*m, want.len() * 2) { continue; }
                for (k, &v) in want.iter().enumerate() {
                    unsafe { if rd::<u16>(m + k * 2) != v { wr::<u16>(m + k * 2, v); drift += 1; } }
                }
            }
            for (p, want) in &self.exact_keep.1 {
                if !nm_is_writable(*p, want.len() * 4) { continue; }
                for (k, &v) in want.iter().enumerate() {
                    unsafe { if rd::<u32>(p + k * 4) != v { wr::<u32>(p + k * 4, v); drift += 1; } }
                }
            }
            if drift > 0 {
                n += 1;
                let c = PALETTE_REASSERTS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                if c < 5 || c % 500 == 0 {
                    crate::log!("native_mesh: exact bone palette had been reset ({drift} entries); written again (#{})", c + 1);
                }
            }
        }
        let near_lists = self.one_list();
        for s in &self.saved_lods {
            if s.source_list {
                if self.tex_bound && NATIVE_LOD_SLOTS.load(core::sync::atomic::Ordering::Relaxed) {
                    lod_alias_source(s);
                }
                continue;
            }
            let e = s.entry_addr;
            if !nm_is_readable(e, nm::COMP_ENTRY_STRIDE) {
                continue;
            }
            unsafe {
                let mut hd = rd::<usize>(e + nm::COMP_DRW_HD);
                if let Some((orig,dst))=s.private {
                    if hd==orig {wr::<usize>(e+nm::COMP_DRW_HD,dst);hd=dst;}
                    if hd!=dst {continue;}
                }
                let mut hd_sg = rd::<usize>(e + nm::COMP_SG_HD);
                if let Some((original,donor,drw,sg,host))=s.torso {
                    if hd!=host {continue;}
                    let valid=rd_chk::<usize>(donor+nm::COMP_DRW_HD)==Some(drw)
                        && rd_chk::<usize>(donor+nm::COMP_SG_HD)==Some(sg);
                    if let Some((old,new))=s.material_link {
                        let addr=host+nm::DRAWABLE_SHADER_GROUP;
                        let donor_alive=rd_chk::<usize>(drw+nm::DRAWABLE_SHADER_GROUP)==Some(new)
                            || (NATIVE_LINK_INSTANCE.load(core::sync::atomic::Ordering::Relaxed) && valid);
                        if NATIVE_STICKY_LINK.load(core::sync::atomic::Ordering::Relaxed) {
                            // The game rewrites the component entries many times a second, so `valid`
                            // flickers: keep the drawable on the torso's group for as long as the
                            // torso drawable itself still owns that group (so it is alive).
                            if donor_alive && rd_chk::<usize>(addr)==Some(old) && nm_is_writable(addr,8) {
                                wr::<usize>(addr,new);
                                n += 1;
                                let c=STICKY_RELINKS.fetch_add(1,core::sync::atomic::Ordering::Relaxed);
                                if c<5 || c%500==0 {
                                    crate::log!("native_mesh: drawable {host:#x} was back on its own shader group {old:#x}; relinked to the torso's {new:#x} (#{})",c+1);
                                }
                            } else if !donor_alive && rd_chk::<usize>(addr)==Some(new) && nm_is_writable(addr,8) {
                                wr::<usize>(addr,old);
                            }
                        } else if (!valid || !donor_alive)
                            && rd_chk::<usize>(addr)==Some(new) && nm_is_writable(addr,8) {
                            wr::<usize>(addr,old);
                        }
                    }
                    let target=if valid {sg} else {original};
                    if (hd_sg==original || hd_sg==sg) && hd_sg!=target {
                        wr::<usize>(e+nm::COMP_SG_HD,target);
                        hd_sg=target;
                    }
                }
                if !plausible(hd) {
                    continue;
                }
                for (d, sgo) in [(nm::COMP_DRW_MID, nm::COMP_SG_MID), (nm::COMP_DRW_LOW, nm::COMP_SG_LOW)] {
                    let want = if !near_lists && s.far != 0 && s.private.is_some_and(|(_, p)| p == hd) { s.far } else { hd };
                    if rd::<usize>(e + d) != want {
                        wr::<usize>(e + d, want);
                        n += 1;
                    }
                    if plausible(hd_sg) && rd::<usize>(e + sgo) != hd_sg {
                        wr::<usize>(e + sgo, hd_sg);
                        n += 1;
                    }
                }
            }
        }
        if n > 0 {
            self.reasserts += 1;
            if self.reasserts <= 5 || self.reasserts % 300 == 0 {
                crate::log!("native_mesh: the game showed the original character again ({n} values); hidden again (#{})", self.reasserts);
            }
        }
    }

    /// Puts the original colour views back.
    fn restore_views(&mut self) {
        for s in &self.saved_lods {
            if let (Some((_,_,_,_,host)),Some((old,new)))=(s.torso,s.material_link) {
                let addr=host+nm::DRAWABLE_SHADER_GROUP;
                if rd_chk::<usize>(addr)==Some(new) && nm_is_writable(addr,8)
                    && rd_chk::<u16>(old+nm::SG_COUNT)==Some(1) {
                    unsafe{wr::<usize>(addr,old);}
                }
            }
        }
        for (tex, at, old, flat) in self.neutral_swaps.drain(..) {
            if tex != 0 && view_record(tex).map(|v| v.1) != Some(at) {
                continue;
            }
            if unsafe { rd::<[u8; VIEW_LEN]>(at) } == flat {
                unsafe { wr::<[u8; VIEW_LEN]>(at, old) };
                let _ = gpu_refresh(at, VIEW_LEN);
            }
        }
        for (tex, at, old) in self.view_swaps.drain(..) {
            if tex != 0 && view_record(tex).map(|v| v.1) != Some(at) {
                continue;
            }
            if Some(unsafe { rd::<[u8; VIEW_LEN]>(at) }) == self.our_view {
                unsafe { wr::<[u8; VIEW_LEN]>(at, old) };
                let _ = gpu_refresh(at, VIEW_LEN);
            }
        }
    }

    pub fn forget_textures(&mut self) {
        self.color_checks.clear();
        self.tex_backup.slots.clear();
    }

    /// Whether every patched host still holds our mesh (its drawables haven't streamed out).
    pub fn is_live(&self) -> bool {
        !self.parts.is_empty() && self.parts.iter().all(|p| p.live())
    }

    pub fn restore(&mut self, g: &Game<'_>) {
        if let Some(mut gl) = self.glow.take() {
            gl.show(0);
        }
        if self.render_data_moved(){self.forget_render_data();}
        self.restore_views();
        let all_live = self.parts.iter().all(|p| p.live());
        if all_live {
            self.tex_backup.restore();
        }
        for (d, orig) in self.hidden_drawables.drain(..) {
            if nm_is_readable(d + nm::DRAWABLE_BUCKET_MASKS, 16)
                && unsafe { rd::<[u32; 4]>(d + nm::DRAWABLE_BUCKET_MASKS) } == [0; 4]
                && crate::native_vehicle::looks_like_drawable(d)
            {
                unsafe { wr::<[u32; 4]>(d + nm::DRAWABLE_BUCKET_MASKS, orig) };
            }
        }
        for (md, hdr) in self.killed.drain(..) {
            if all_live
                && nm_is_readable(md + nm::MD_HEADER, 8)
                && unsafe { rd::<u64>(md + nm::MD_HEADER) } == hdr & !0x7FFF
            {
                unsafe { wr::<u64>(md + nm::MD_HEADER, hdr) };
            }
        }
        for p in self.parts.drain(..) {
            p.restore();
        }
        mid_pal_restore();
        for (m, orig) in self.palmap_backup.drain(..) {
            if !all_live {
                continue;
            }
            for (k, v) in orig.iter().enumerate() {
                unsafe { wr::<u16>(m + k * 2, *v) };
            }
        }
        for (ptr, ids) in self.exact_restore.drain(..) {
            if plausible(ptr) && nm_query(ptr).is_some_and(|r| r.writable() && ptr + ids.len() * 4 <= r.base + r.size) && nm_is_writable(ptr, ids.len() * 4) {
                for (k, &id) in ids.iter().enumerate() {
                    unsafe { wr::<u32>(ptr + k * 4, id) };
                }
            }
        }
        if let Some((drw, orig)) = self.direct_backup.take() {
            if plausible(drw) {
                unsafe { wr::<[u32; 4]>(drw + nm::DRAWABLE_BUCKET_MASKS, orig) };
            }
        }
        if let Some((vbp, vb, mdp, md)) = self.in_place_backup.take() {
            unsafe {
                core::ptr::copy_nonoverlapping(vb.as_ptr(), vbp as *mut u8, vb.len());
                core::ptr::copy_nonoverlapping(md.as_ptr(), mdp as *mut u8, md.len());
            }
        }
        if let Some(rt) = self.pending_tex.take() {
            rt.release(g);
        }
        if let Some(t)=self.fur_normal.take(){t.release(g);}
        for t in self.pending_aux.iter_mut() {
            if let Some(rt) = t.take() {
                rt.release(g);
            }
        }
        unsafe {
            if plausible(self.saved_vb.vb) {
                wr::<u32>(self.saved_vb.vb + nm::VB_VERT_COUNT, self.saved_vb.orig_elem_count);
                wr::<usize>(self.saved_vb.vb + nm::VB_GPU_ADDR, self.saved_vb.orig_cpu_ptr);
                wr::<usize>(self.saved_vb.vb + nm::VB_D3D_RES, self.saved_vb.orig_d3d_res);
                wr::<usize>(self.saved_vb.vb + nm::VB_VIEW, self.saved_vb.orig_view);
                wr::<usize>(self.saved_vb.vb + nm::VB_GPU_VA, self.saved_vb.orig_gpu_va);
            }
            if plausible(self.saved_vb.vcl) {
                for ch in 0..52 {
                    wr::<u32>(
                        self.saved_vb.vcl + nm::VCL_OFFSETS + ch * 4,
                        self.saved_vb.orig_vcl_offsets[ch],
                    );
                }
                wr::<u32>(self.saved_vb.vcl + nm::VCL_VERT_COUNT, self.saved_vb.orig_vcl_vert_count);
            }
            if plausible(self.meshlet_data) {
                wr::<usize>(self.meshlet_data + nm::MD_BUFFER, self.orig_md_buf);
                wr::<u64>(self.meshlet_data + nm::MD_HEADER, self.orig_md_header);
            }
            if plausible(self.model) {
                if self.orig_model_geom_count != 0 {
                    wr::<u16>(self.model + nm::MODEL_GEOM_COUNT, self.orig_model_geom_count);
                }
                if let Some(orig_ids) = self.own_palette.as_ref() {
                    if !self.parts.is_empty() {
                        // Multi-part swap overwrote the game's own palette array in place.
                        if plausible(self.orig_palette_ptr)
                            && nm_query(self.orig_palette_ptr)
                                .is_some_and(|r| r.writable() && self.orig_palette_ptr + orig_ids.len() * 4 <= r.base + r.size)
                            && nm_is_writable(self.orig_palette_ptr, orig_ids.len() * 4)
                        {
                            for (k, &id) in orig_ids.iter().enumerate() {
                                wr::<u32>(self.orig_palette_ptr + k * 4, id);
                            }
                        }
                    } else {
                        wr::<usize>(self.model + MODEL_BONE_PALETTE, self.orig_palette_ptr);
                        wr::<u16>(self.model + nm::MODEL_MATRIX_COUNT, self.orig_matrix_count);
                    }
                }
            }
            if let Some(l) = self.lists.take() {
                l.undo(&render_data_ptrs(self.comp_guard.draw_handler));
            }
            for s in &self.saved_lods {
                if plausible(s.entry_addr) {
                    if s.source_list {lod_unalias_source(s);}
                    if let Some((orig,dst))=s.private {
                        if rd_chk::<usize>(s.entry_addr+nm::COMP_DRW_HD)!=Some(dst){continue;}
                        wr::<usize>(s.entry_addr+nm::COMP_DRW_HD,orig);
                    }
                    if s.source_list {continue;}
                    if let Some((original,_,_,sg,host))=s.torso {
                        if rd::<usize>(s.entry_addr+nm::COMP_DRW_HD)!=host {continue;}
                        if rd::<usize>(s.entry_addr+nm::COMP_SG_HD)==sg {
                            wr::<usize>(s.entry_addr+nm::COMP_SG_HD,original);
                        }
                    }
                    wr::<usize>(s.entry_addr + nm::COMP_DRW_MID, s.orig_drw_mid);
                    wr::<usize>(s.entry_addr + nm::COMP_SG_MID, s.orig_sg_mid);
                    wr::<usize>(s.entry_addr + nm::COMP_DRW_LOW, s.orig_drw_low);
                    wr::<usize>(s.entry_addr + nm::COMP_SG_LOW, s.orig_sg_low);
                }
            }
        }
        self.comp_guard.restore();
        crate::dlog!("native_mesh: SWAP RESTORED ped={:#x} comp[{}]", self.ped_ptr, self.host_comp_idx);
    }
}

/// Logs, per ped component, geom[0]'s vertex count, attribute mask, and the position
/// quantization offset/scale stored in its vertex buffer header (`f32` words 24..31).
static SKEL_FOR_PROBE: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

#[allow(dead_code)]
fn log_component_quantization(dh: usize) {
    let Some(&rd_ptr) = render_data_ptrs(dh).first() else { return };
    let comp_count = (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
    let entries = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
    if !plausible(entries) {
        return;
    }
    for i in 0..comp_count {
        let e = entries + i * nm::COMP_ENTRY_STRIDE;
        let drw = unsafe { rd::<usize>(e + nm::COMP_DRW_HD) };
        if !plausible(drw) {
            continue;
        }
        let lod0 = unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) };
        if !plausible(lod0) {
            continue;
        }
        let models = unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) };
        let mcnt = unsafe { rd::<u16>(lod0 + nm::LOD_COUNT) } as usize;
        if !plausible(models) {
            continue;
        }
        for mi in 0..mcnt.min(4) {
            let model = unsafe { rd::<usize>(models + mi * 8) };
            let Some(md) = inspect_model(model) else { continue };
            let geoms = unsafe { rd::<usize>(model + nm::MODEL_GEOMS) };
            if !plausible(geoms) {
                continue;
            }
            {
                let pal = unsafe { rd::<usize>(model + 0x28) };
                if plausible(pal) && (i == 7 || i == 5) {
                    let skel = SKEL_FOR_PROBE.load(core::sync::atomic::Ordering::Relaxed);
                    let mut pl = String::new();
                    for k in 0..(md.matrix_count as usize).min(64) {
                        let id = unsafe { rd::<u32>(pal + k * 4) };
                        let bi = skeleton_bone_index(skel, id);
                        let _ = core::fmt::Write::write_fmt(&mut pl, format_args!("{k}:{id:08x}->{bi:?} "));
                    }
                    crate::dlog!("native_mesh: palette comp[{i}] {pl}");
                }

            }
            for gi in 0..(md.geom_count as usize).min(6) {
                let geom = unsafe { rd::<usize>(geoms + gi * 8) };
                let Some(gd) = inspect_geometry(geom) else { continue };
                if !plausible(gd.vb_gpu_addr) {
                    continue;
                }
                let f = |w: usize| unsafe { rd::<f32>(gd.vb_gpu_addr + w * 4) };
                let vcl = unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) };
                let n = if plausible(vcl) { (unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) }) >> 10 } else { 0 };
                crate::dlog!(
                    "native_mesh: quant comp[{i}] model[{mi}] geom[{gi}] verts={n} mats={} mask={:#x} off=({:.4},{:.4},{:.4}) scale=({:.3e},{:.3e},{:.3e}) w27={:#x} w31={:.2}",
                    md.matrix_count,
                    gd.attr_mask,
                    f(24), f(25), f(26), f(28), f(29), f(30),
                    unsafe { rd::<u32>(gd.vb_gpu_addr + 27 * 4) },
                    f(31)
                );
            }
        }
    }
}

/// Decodes vertex `i`'s position from a RAGE9 SoA vertex buffer at CPU address `vb` whose
/// position channel starts at byte `off`, exactly as the game's mesh shaders do:
/// `A = w0 >> 8`, `B = (w0 & 0xFF) | ((w1 & 0xFFFF) << 8)`, `C = w1 >> 16`, each scaled by header
/// `f32` words 28..30 and offset by words 24..26, then permuted by header word 27
/// (0 = identity, 1 = swap Y/Z, 2 = swap X/Z).
pub fn decode_position(vb: usize, off: usize, i: usize) -> [f32; 3] {
    unsafe {
        let w0 = rd::<u32>(vb + off + i * 8);
        let w1 = rd::<u32>(vb + off + i * 8 + 4);
        let a = (w0 >> 8) as f32;
        let b = ((w0 & 0xFF) | ((w1 & 0xFFFF) << 8)) as f32;
        let c = (w1 >> 16) as f32;
        let f = |w: usize| rd::<f32>(vb + w * 4);
        let x = a * f(28) + f(24);
        let y = b * f(29) + f(25);
        let z = c * f(30) + f(26);
        match rd::<u32>(vb + 27 * 4) {
            0 => [x, y, z],
            1 => [x, z, y],
            _ => [z, y, x],
        }
    }
}

/// Diagnostic: decodes a patched host exactly as the GPU would see it (vertex buffer at `vb`,
/// channel layout `vcl`, meshlet words at `md`) and reports the vertex bounds and triangle edge
/// lengths. Long edges here mean the buffers themselves are wrong, not the skinning.
pub fn verify_host_buffers(vb: usize, vcl: usize, md: usize) -> String {
    let off0 = unsafe { rd::<u32>(vcl + nm::VCL_OFFSETS) } as usize;
    let nverts = (unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10) as usize;
    let w = |k: usize| unsafe { rd::<u32>(md + k * 4) };
    let mcnt = (w(0) & 0x7FFF) as usize;
    let total_prims = w(1) as usize;
    let prims_base = 3 + mcnt * 4;
    let verts_base = prims_base + total_prims;
    let vid = |k: usize| -> usize {
        let d = w(verts_base + k / 2);
        (if k % 2 == 0 { d & 0xFFFF } else { d >> 16 }) as usize
    };
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for i in 0..nverts {
        let p = decode_position(vb, off0, i);
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    let (mut tris, mut long, mut worst, mut bad_idx) = (0usize, 0usize, 0.0f32, 0usize);
    let mut worst_tri = [0usize; 3];
    for m in 0..mcnt {
        let w0 = w(3 + m * 4);
        let w1 = w(3 + m * 4 + 1);
        let vc = ((w0 & 0x7F) + 1) as usize;
        let pc = (((w0 >> 7) & 0x7F) + 1) as usize;
        let (vo, po) = ((w1 & 0xFFFF) as usize, (w1 >> 16) as usize);
        for t in 0..pc {
            let pk = w(prims_base + po + t);
            let loc = [pk & 0x7F, (pk >> 7) & 0x7F, (pk >> 14) & 0x7F].map(|l| l as usize);
            if loc.iter().any(|&l| l >= vc) {
                bad_idx += 1;
                continue;
            }
            let g = loc.map(|l| vid(vo + l));
            if g.iter().any(|&v| v >= nverts) {
                bad_idx += 1;
                continue;
            }
            let p = g.map(|v| decode_position(vb, off0, v));
            let e = dist3(p[0], p[1]).max(dist3(p[1], p[2])).max(dist3(p[0], p[2]));
            tris += 1;
            if e > 0.3 {
                long += 1;
            }
            if e > worst {
                worst = e;
                worst_tri = g;
            }
        }
    }
    alloc::format!(
        "verts={nverts} meshlets={mcnt} tris={tris} bad_idx={bad_idx} long(>0.3m)={long} worst={worst:.3}m at {worst_tri:?} aabb=({:.2}..{:.2},{:.2}..{:.2},{:.2}..{:.2})",
        lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]
    )
}

/// Logs sampled vertices of every ped component next to the bind-pose position of their
/// dominant palette bone, to pin down the vertex space vs the skeleton's object space.
#[allow(dead_code)]
fn log_vertex_vs_bone(dh: usize, skel: usize) {
    let binds = crate::bone_rig::bind_object_positions(skel);
    let Some(&rd_ptr) = render_data_ptrs(dh).first() else { return };
    let comp_count = (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
    let entries = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
    if !plausible(entries) {
        return;
    }
    for ci in 0..comp_count {
        let e = entries + ci * nm::COMP_ENTRY_STRIDE;
        let drw = unsafe { rd::<usize>(e + nm::COMP_DRW_HD) };
        if !plausible(drw) {
            continue;
        }
        let lod0 = unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) };
        if !plausible(lod0) {
            continue;
        }
        let models = unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) };
        if !plausible(models) {
            continue;
        }
        let model = unsafe { rd::<usize>(models) };
        let pal = model_palette(model);
        let geoms = unsafe { rd::<usize>(model + nm::MODEL_GEOMS) };
        if pal.is_empty() || !plausible(geoms) {
            continue;
        }
        let geom = unsafe { rd::<usize>(geoms) };
        let Some(gd) = inspect_geometry(geom) else { continue };
        let vcl = unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) };
        if !plausible(vcl) || !plausible(gd.vb_gpu_addr) || (gd.attr_mask & (1 << 20)) == 0 {
            continue;
        }
        let n = (unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10) as usize;
        let off0 = unsafe { rd::<u32>(vcl + nm::VCL_OFFSETS) } as usize;
        let off16 = unsafe { rd::<u32>(vcl + nm::VCL_OFFSETS + 16 * 4) } as usize;
        let off20 = unsafe { rd::<u32>(vcl + nm::VCL_OFFSETS + 20 * 4) } as usize;
        let st20 = unsafe { rd::<u8>(vcl + nm::VCL_STRIDES + 20) } as usize;
        if n < 100 || (st20 != 16 && st20 != 4) {
            continue;
        }
        let mut line = String::new();
        let mut shown = 0;
        let mut i = 0usize;
        while i < n && shown < 6 {
            let w = unsafe { rd::<u8>(gd.vb_gpu_addr + off16 + i * 4) };
            if w >= 250 {
                let pi = if st20 == 16 {
                    (unsafe { rd::<u32>(gd.vb_gpu_addr + off20 + i * 16) } & 0xFFFF) as usize
                } else {
                    (unsafe { rd::<u8>(gd.vb_gpu_addr + off20 + i * 4) }) as usize
                };
                let p = decode_position(gd.vb_gpu_addr, off0, i);
                let bone = pal.get(pi).and_then(|&id| skeleton_bone_index(skel, id));
                let bp = bone.and_then(|b| binds.get(b as usize).copied().flatten());
                let lateral = bp.is_some_and(|q| q[0].abs() > 0.12);
                if let (Some(b), Some(bp), true) = (bone, bp, lateral) {
                    let _ = core::fmt::Write::write_fmt(
                        &mut line,
                        format_args!(
                            "v=({:.3},{:.3},{:.3}) bone{b}=({:.3},{:.3},{:.3}) | ",
                            p[0], p[1], p[2], bp[0], bp[1], bp[2]
                        ),
                    );
                    shown += 1;
                }
            }
            i += n / 3000 + 1;
        }
        crate::dlog!("native_mesh: vtx comp[{ci}] st20={st20} sel={} {line}", unsafe { rd::<u32>(gd.vb_gpu_addr + 27 * 4) });
    }
}

static MESHLET_TEST: spin_free::Slot = spin_free::Slot::new();

mod spin_free {
    use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    /// Saved (meshlet_data, original buffer, original header) of the meshlet-rebuild test.
    pub struct Slot {
        md: AtomicUsize,
        buf: AtomicUsize,
        hdr: AtomicU64,
    }
    impl Slot {
        pub const fn new() -> Self {
            Self { md: AtomicUsize::new(0), buf: AtomicUsize::new(0), hdr: AtomicU64::new(0) }
        }
        pub fn set(&self, md: usize, buf: usize, hdr: u64) {
            self.buf.store(buf, Ordering::Relaxed);
            self.hdr.store(hdr, Ordering::Relaxed);
            self.md.store(md, Ordering::Relaxed);
        }
        pub fn take(&self) -> Option<(usize, usize, u64)> {
            let md = self.md.swap(0, Ordering::Relaxed);
            (md != 0).then(|| (md, self.buf.load(Ordering::Relaxed), self.hdr.load(Ordering::Relaxed)))
        }
    }
}

static VB_TEST: spin_free::Slot = spin_free::Slot::new();

struct HideSlot(core::sync::atomic::AtomicPtr<PedComponentGuard>);
impl HideSlot {
    fn put(&self, g: PedComponentGuard) {
        let old = self.0.swap(alloc::boxed::Box::into_raw(alloc::boxed::Box::new(g)), core::sync::atomic::Ordering::Relaxed);
        if !old.is_null() {
            drop(unsafe { alloc::boxed::Box::from_raw(old) });
        }
    }
    fn lock_take(&self) -> Option<PedComponentGuard> {
        let p = self.0.swap(core::ptr::null_mut(), core::sync::atomic::Ordering::Relaxed);
        (!p.is_null()).then(|| *unsafe { alloc::boxed::Box::from_raw(p) })
    }
}
static HIDE_TEST: HideSlot = HideSlot(core::sync::atomic::AtomicPtr::new(core::ptr::null_mut()));
static VB_TEST_VCL: core::sync::atomic::AtomicPtr<(usize, [u32; 52])> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());
static VB_TEST_BACKUP: core::sync::atomic::AtomicPtr<Vec<u8>> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// Test: re-encodes the positions of `ped`'s largest component in place with our quantizer
/// (header words 24..31 + channel 0), leaving every other channel as the game wrote it.
/// `stage >= 2` also rewrites weights (ch16 = dominant 255, ch17 = 0); `stage >= 3` also points all
/// four slot-8 indices at the vertex's first index. `stage = 0` restores.
pub fn vb_reencode_test(ped: &Ped<'_>, stage: u32) {
    if let Some((vbp, len, _)) = VB_TEST.take() {
        let b = VB_TEST_BACKUP.swap(core::ptr::null_mut(), core::sync::atomic::Ordering::Relaxed);
        if !b.is_null() {
            let backup = unsafe { alloc::boxed::Box::from_raw(b) };
            unsafe { core::ptr::copy_nonoverlapping(backup.as_ptr(), vbp as *mut u8, len.min(backup.len())) };
        }
        let v = VB_TEST_VCL.swap(core::ptr::null_mut(), core::sync::atomic::Ordering::Relaxed);
        if !v.is_null() {
            let b = unsafe { alloc::boxed::Box::from_raw(v) };
            for ch in 0..52 {
                unsafe { wr::<u32>(b.0 + nm::VCL_OFFSETS + ch * 4, b.1[ch]) };
            }
        }
        crate::dlog!("native_mesh: vb test restored");
    }
    if let Some(g) = HIDE_TEST.lock_take() {
        restore_ped_components(&g);
        crate::dlog!("native_mesh: hide test restored");
    }
    if stage == 0 {
        return;
    }
    if stage == 8 {
        // Hide every component except the largest one, without touching any data.
        let dh = ped_draw_handler(ped);
        let Some(&rd_ptr) = render_data_ptrs(dh).first() else { return };
        let entries = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
        let cc = (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
        let mut best = (0usize, 0usize);
        for i in 0..cc {
            let drw = unsafe { rd::<usize>(entries + i * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_HD) };
            if !plausible(drw) { continue; }
            let lod0 = unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) };
            let models = if plausible(lod0) { unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) } } else { 0 };
            let model = if plausible(models) { unsafe { rd::<usize>(models) } } else { 0 };
            let geoms = if plausible(model) { unsafe { rd::<usize>(model + nm::MODEL_GEOMS) } } else { 0 };
            if !plausible(geoms) { continue; }
            let Some(gd) = inspect_geometry(unsafe { rd::<usize>(geoms) }) else { continue };
            let vcl = if plausible(gd.vb) { unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) } } else { 0 };
            if !plausible(vcl) { continue; }
            let n = (unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10) as usize;
            if n > best.1 { best = (i, n); }
        }
        if let Some(g) = hide_ped_components(ped, Some(best.0)) {
            crate::dlog!("native_mesh: hide test keeps comp[{}]", best.0);
            HIDE_TEST.put(g);
        }
        return;
    }
    let dh = ped_draw_handler(ped);
    let Some(&rd_ptr) = render_data_ptrs(dh).first() else { return };
    let entries = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
    let comp_count = (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
    let mut best: Option<(usize, usize, GeometryDesc, usize)> = None;
    for i in 0..comp_count {
        let drw = unsafe { rd::<usize>(entries + i * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_HD) };
        if !plausible(drw) {
            continue;
        }
        let lod0 = unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) };
        let models = if plausible(lod0) { unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) } } else { 0 };
        let model = if plausible(models) { unsafe { rd::<usize>(models) } } else { 0 };
        let geoms = if plausible(model) { unsafe { rd::<usize>(model + nm::MODEL_GEOMS) } } else { 0 };
        if !plausible(geoms) {
            continue;
        }
        let Some(gd) = inspect_geometry(unsafe { rd::<usize>(geoms) }) else { continue };
        let vcl = if plausible(gd.vb) { unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) } } else { 0 };
        if !plausible(vcl) || !plausible(gd.vb_gpu_addr) {
            continue;
        }
        let n = (unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10) as usize;
        if best.as_ref().is_none_or(|b| n > b.3) {
            best = Some((i, vcl, gd, n));
        }
    }
    let Some((ci, vcl, gd, n)) = best else { return };
    let vb = gd.vb_gpu_addr;
    let off = |ch: usize| unsafe { rd::<u32>(vcl + nm::VCL_OFFSETS + ch * 4) } as usize;
    let st = |ch: usize| unsafe { rd::<u8>(vcl + nm::VCL_STRIDES + ch) } as usize;
    let mut len = 128usize;
    for ch in 0..52 {
        if (gd.attr_mask & (1u64 << ch)) != 0 {
            len = len.max(off(ch) + st(ch) * n);
        }
    }
    if stage == 7 {
        let md_cpu = unsafe { rd::<usize>(gd.meshlet_buf + nm::SGA_BUF_CPU_PTR) };
        let w0 = if plausible(md_cpu) { unsafe { rd::<u32>(md_cpu) } } else { 0 };
        let mut hand = [0u32; 256];
        let mut all = [0u32; 256];
        for i in 0..n {
            let p = decode_position(vb, off(0), i);
            let b = [p[2], p[1], p[0]];
            let f = unsafe { rd::<u8>(vb + off(20) + i * st(20)) } as usize;
            all[f] += 1;
            if b[0].abs() > 0.45 {
                hand[f] += 1;
            }
        }
        let mut hl = String::new();
        let mut al = String::new();
        for v in 0..256 {
            if hand[v] > 0 {
                let _ = core::fmt::Write::write_fmt(&mut hl, format_args!("{v}:{} ", hand[v]));
            }
            if all[v] > 0 {
                let _ = core::fmt::Write::write_fmt(&mut al, format_args!("{v}:{} ", all[v]));
            }
        }
        crate::dlog!("native_mesh: region probe comp[{ci}] md_w0={w0:#010x} hdr32={:#010x} hands[{hl}] all[{al}]", unsafe { rd::<u32>(vb + 32) });
        return;
    }
    let backup = unsafe { core::slice::from_raw_parts(vb as *const u8, len) }.to_vec();
    // Decode to bind space (shader order (C, B, A) after the selector), then re-encode with
    // selector 0: A = bind Z, B = bind Y, C = bind X.
    let bind: Vec<[f32; 3]> = (0..n)
        .map(|i| {
            let p = decode_position(vb, off(0), i); // [x, y, z] slots after our permutation helper
            let sel = unsafe { rd::<u32>(vb + 27 * 4) };
            // decode_position returns (A', B', C') permuted like the shader's (out0,out1,out2);
            // the bone transform consumes (out2, out1, out0).
            let _ = sel;
            [p[2], p[1], p[0]]
        })
        .collect();
    let lift = if stage == 9 { 0.5 } else { 0.0 };
    let vs: Vec<[f32; 3]> = bind.iter().map(|&b| bind_to_vertex_space([b[0], b[1], b[2] + lift])).collect();
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for p in &vs {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    if stage == 4 {
        // Full encoder: own geometry through build_native_vb (new layout + header), in place.
        let Some(tpl) = (unsafe { SoaTemplate::from_live(gd.vdecl, gd.vb) }) else { return };
        let pidx: Vec<[u16; 4]> = (0..n)
            .map(|i| {
                let first = if st(20) == 4 {
                    (unsafe { rd::<u8>(vb + off(20) + i * 4) }) as u16
                } else {
                    (unsafe { rd::<u32>(vb + off(20) + i * 16) } & 0xFFFF) as u16
                };
                [first; 4]
            })
            .collect();
        let weights = alloc::vec![[1.0f32, 0.0, 0.0, 0.0]; n];
        let normals = alloc::vec![[0.0f32, 0.0, 1.0]; n];
        let Some(built) = build_native_vb(&tpl, &vs, &normals, &[], &[], &pidx, &weights) else { return };
        let Some(built) = tpl.relayout(&built, &backup) else {
            crate::dlog!("native_mesh: vb test 4: relayout failed");
            return;
        };
        if built.bytes.len() > len {
            crate::dlog!("native_mesh: vb test 4: built {} > {len}", built.bytes.len());
            return;
        }
        let mut vcl_backup = [0u32; 52];
        unsafe {
            core::ptr::copy_nonoverlapping(built.bytes.as_ptr(), vb as *mut u8, built.bytes.len());
            for ch in 0..52 {
                vcl_backup[ch] = rd::<u32>(vcl + nm::VCL_OFFSETS + ch * 4);
                if built.channel_offsets[ch] != 0 {
                    wr::<u32>(vcl + nm::VCL_OFFSETS + ch * 4, built.channel_offsets[ch]);
                }
            }
        }
        let mut hdr = String::new();
        for w in 0..24usize {
            let _ = core::fmt::Write::write_fmt(&mut hdr, format_args!("{:08x}/{:08x} ", tpl.header_u32[w], u32::from_le_bytes(built.bytes[w * 4..w * 4 + 4].try_into().unwrap())));
        }
        crate::dlog!("native_mesh: vb test stage=4 comp[{ci}] verts={n} bytes={} of {len} hdr old/new: {hdr}", built.bytes.len());
        VB_TEST_VCL.store(alloc::boxed::Box::into_raw(alloc::boxed::Box::new((vcl, vcl_backup))), core::sync::atomic::Ordering::Relaxed);
        VB_TEST_BACKUP.store(alloc::boxed::Box::into_raw(alloc::boxed::Box::new(backup)), core::sync::atomic::Ordering::Relaxed);
        VB_TEST.set(vb, len, 0);
        return;
    }
    let max_q = [16_777_215.0f32, 16_777_215.0, 65_535.0];
    let scale = [0, 1, 2].map(|a| ((hi[a] - lo[a]) / max_q[a]).max(1e-12));
    unsafe {
        for (i, p) in vs.iter().enumerate() {
            let q = |a: usize| (((p[a] - lo[a]) / scale[a] + 0.5) as u32).min(max_q[a] as u32);
            let (a, b, c) = (q(0), q(1), q(2));
            wr::<u32>(vb + off(0) + i * 8, (a << 8) | (b & 0xFF));
            wr::<u32>(vb + off(0) + i * 8 + 4, ((b >> 8) & 0xFFFF) | (c << 16));
        }
        for a in 0..3 {
            wr::<f32>(vb + (24 + a) * 4, lo[a]);
            wr::<f32>(vb + (28 + a) * 4, scale[a]);
        }
        let old_sel = rd::<u32>(vb + 27 * 4);
        wr::<u32>(vb + 27 * 4, 0);
        if stage >= 2 && (gd.attr_mask & (1 << 16)) != 0 {
            for i in 0..n {
                wr::<u32>(vb + off(16) + i * 4, 255);
                if (gd.attr_mask & (1 << 17)) != 0 {
                    wr::<u32>(vb + off(17) + i * 4, 0);
                }
            }
        }
        if stage >= 3 && (gd.attr_mask & (1 << 20)) != 0 {
            for i in 0..n {
                if st(20) == 4 {
                    let b0 = rd::<u8>(vb + off(20) + i * 4) as u32;
                    wr::<u32>(vb + off(20) + i * 4, b0 * 0x0101_0101);
                } else {
                    let w0 = rd::<u32>(vb + off(20) + i * 16) & 0xFFFF;
                    for k in 0..4 {
                        wr::<u32>(vb + off(20) + i * 16 + k * 4, w0);
                    }
                }
            }
        }
        crate::dlog!(
            "native_mesh: vb test stage={stage} comp[{ci}] verts={n} old_sel={old_sel} lo=({:.3},{:.3},{:.3}) st20={} mask={:#x}",
            lo[0], lo[1], lo[2], st(20), gd.attr_mask
        );
    }
    VB_TEST_BACKUP.store(alloc::boxed::Box::into_raw(alloc::boxed::Box::new(backup)), core::sync::atomic::Ordering::Relaxed);
    VB_TEST.set(vb, len, 0);
}

/// Test: rebuilds the meshlet buffer of `ped`'s largest component from its own triangles with
/// [`build_rage_meshlet_buf`] and swaps only that (vertex buffer untouched). If the component
/// disappears, our meshlet encoding is wrong. `restore = true` undoes it.
pub fn meshlet_rebuild_test(ped: &Ped<'_>, restore: bool) {
    if let Some((md, buf, hdr)) = MESHLET_TEST.take() {
        unsafe {
            wr::<usize>(md + nm::MD_BUFFER, buf);
            wr::<u64>(md + nm::MD_HEADER, hdr);
        }
        crate::dlog!("native_mesh: meshlet test restored");
    }
    if restore {
        return;
    }
    let dh = ped_draw_handler(ped);
    let Some(&rd_ptr) = render_data_ptrs(dh).first() else { return };
    let comp_count = (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
    let entries = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
    if !plausible(entries) {
        return;
    }
    let mut best: Option<(usize, usize, GeometryDesc, usize)> = None;
    for i in 0..comp_count {
        let drw = unsafe { rd::<usize>(entries + i * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_HD) };
        if !plausible(drw) {
            continue;
        }
        let lod0 = unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) };
        if !plausible(lod0) {
            continue;
        }
        let models = unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) };
        if !plausible(models) {
            continue;
        }
        let model = unsafe { rd::<usize>(models) };
        let geoms = if plausible(model) { unsafe { rd::<usize>(model + nm::MODEL_GEOMS) } } else { 0 };
        if !plausible(geoms) {
            continue;
        }
        let Some(gd) = inspect_geometry(unsafe { rd::<usize>(geoms) }) else { continue };
        let vcl = if plausible(gd.vb) { unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) } } else { 0 };
        if !gd.has_meshlets() || !plausible(vcl) {
            continue;
        }
        let n = (unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10) as usize;
        if best.as_ref().is_none_or(|b| n > b.3) {
            best = Some((i, vcl, gd, n));
        }
    }
    let Some((ci, vcl, gd, n)) = best else { return };
    let md_cpu = unsafe { rd::<usize>(gd.meshlet_buf + nm::SGA_BUF_CPU_PTR) };
    if !plausible(md_cpu) || !plausible(gd.vb_gpu_addr) {
        return;
    }
    let w = |k: usize| unsafe { rd::<u32>(md_cpu + k * 4) };
    let mc = (w(0) & 0x7FFF) as usize;
    let tp = w(1) as usize;
    let pbase = 3 + 4 * mc;
    let vbase = pbase + tp;
    let vidx = |k: usize| (w(vbase + k / 2) >> (16 * (k & 1))) & 0xFFFF;
    let mut indices = Vec::new();
    for m in 0..mc {
        let d0 = w(3 + 4 * m);
        let d1 = w(4 + 4 * m);
        let pc = (((d0 >> 7) & 0x7F) + 1) as usize;
        let po = (d1 >> 16) as usize;
        let vo = (d1 & 0xFFFF) as usize;
        for t in 0..pc {
            let p = w(pbase + po + t);
            for sh in [0, 7, 14] {
                indices.push(vidx(vo + ((p >> sh) & 0x7F) as usize));
            }
        }
    }
    let off0 = unsafe { rd::<u32>(vcl + nm::VCL_OFFSETS) } as usize;
    let positions: Vec<[f32; 3]> = (0..n).map(|i| decode_position(gd.vb_gpu_addr, off0, i)).collect();
    let asset = GlbAsset {
        positions,
        normals: Vec::new(),
        tangents: Vec::new(),
        uvs: Vec::new(),
        colors: Vec::new(),
        joints: Vec::new(),
        weights: Vec::new(),
        indices,
        triangle_materials: Vec::new(),
        joint_names: Vec::new(),
        joint_parents: Vec::new(),
        inverse_bind_matrices: Vec::new(),
        materials: Vec::new(),
        coord_system: glb::CoordSystem::GltfYUp,
    };
    let pack = NativeMeshPack::from_glb(&asset, |_| 0);
    let Some((words, hdr)) = build_rage_meshlet_buf(&pack) else {
        crate::log!("native_mesh: meshlet test: build failed");
        return;
    };
    let bytes = unsafe { core::slice::from_raw_parts(words.as_ptr() as *const u8, words.len() * 4) };
    let Some(newbuf) = (unsafe { create_sga_buffer_from_template(gd.meshlet_buf, bytes, 4) }) else {
        return;
    };
    MESHLET_TEST.set(gd.meshlet_data, gd.meshlet_buf, gd.meshlet_header);
    unsafe {
        wr::<usize>(gd.meshlet_data + nm::MD_BUFFER, newbuf);
        wr::<u64>(gd.meshlet_data + nm::MD_HEADER, hdr);
    }
    crate::dlog!(
        "native_mesh: meshlet test comp[{ci}] verts={n} tris={} orig_meshlets={mc} new_meshlets={} hdr {:#x} -> {hdr:#x}",
        asset.indices.len() / 3,
        pack.meshlets.len(),
        gd.meshlet_header
    );
}

/// Finds the game's cached palette -> skeleton-index maps (`u16` arrays) for `model`, reached
/// from the render data as `*(*(rd + 0x90) + off) + 2`. They are built once from the model's bone
/// palette, so a swap that installs its own palette must rewrite them too.
pub fn find_cached_palette_maps(dh: usize, skel: usize, model: usize) -> Vec<usize> {
    let pal = model_palette(model);
    if pal.len() < 2 {
        return Vec::new();
    }
    let want: Vec<u16> = pal.iter().map(|&id| skeleton_bone_index(skel, id).unwrap_or(-1) as u16).collect();
    find_cached_palette_maps_for_want(dh, &want)
}

/// Same as [`find_cached_palette_maps`], using a precomputed `want` array of original skeleton
/// bone indices (so it still matches after `model`'s palette pointer has already been replaced).
pub fn find_cached_palette_maps_for_want(dh: usize, want: &[u16]) -> Vec<usize> {
    let mut out = Vec::new();
    if want.len() < 2 {
        return out;
    }
    let writable = |p: usize, len: usize| {
        plausible(p) && nm_query(p).is_some_and(|r| r.writable() && p + len <= r.base + r.size)
    };
    let need_bytes = 2 + want.len() * 2;
    let mut table: Vec<u8> = Vec::new();
    let mut list: Vec<u8> = alloc::vec![0u8; need_bytes];
    for rd_ptr in render_data_ptrs(dh) {
        let Some(x) = rd_chk::<usize>(rd_ptr + 0x90).filter(|x| plausible(*x)) else {
            continue;
        };
        let Some(xr) = nm_query(x).filter(|r| r.readable()) else {
            continue;
        };
        let max_off = ((xr.base + xr.size).saturating_sub(x)).min(0x1000) & !7usize;
        table.resize(max_off, 0);
        if !nm_copy(x, &mut table) {
            continue;
        }
        for off in (0..max_off).step_by(8) {
            let y = usize::from_le_bytes(table[off..off + 8].try_into().unwrap_or([0; 8]));
            if !writable(y, need_bytes) {
                continue;
            }
            if !nm_copy(y, &mut list) {
                let c = NMQ_STALE.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1;
                if c <= 5 || c % 1000 == 0 {
                    crate::log!("native_mesh: bone list {y:#x} (+{need_bytes}) was freed since the last look; skipped (#{c})");
                }
                continue;
            }
            let ok = want.iter().enumerate().all(|(k, &w)| {
                let got = u16::from_le_bytes([list[2 + k * 2], list[3 + k * 2]]);
                got == w || (w == u16::MAX && got == 0)
            });
            if ok && !out.contains(&(y + 2)) {
                out.push(y + 2);
            }
        }
    }
    out
}

/// Searches memory reachable from comp `ci`'s draw entry, the render data, the draw handler and
/// the model (fields and one pointer hop, 0x200 bytes each) for an array holding the skeleton
/// indices of the model's first palette entries (u16 or u32), i.e. a cached palette -> bone map.
#[allow(dead_code)]
fn find_palette_map(dh: usize, skel: usize, ci: usize) {
    let Some(&rd_ptr) = render_data_ptrs(dh).first() else { return };
    let entries = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
    let entry = entries + ci * nm::COMP_ENTRY_STRIDE;
    let drw = unsafe { rd::<usize>(entry + nm::COMP_DRW_HD) };
    let lod0 = if plausible(drw) { unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) } } else { 0 };
    let models = if plausible(lod0) { unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) } } else { 0 };
    let model = if plausible(models) { unsafe { rd::<usize>(models) } } else { 0 };
    let pal = model_palette(model);
    if pal.len() < 4 {
        return;
    }
    let want: Vec<u32> = pal.iter().take(4).map(|&id| skeleton_bone_index(skel, id).unwrap_or(-1) as u32).collect();
    crate::dlog!("native_mesh: palmap search comp[{ci}] want={want:?} entry={entry:#x} rd={rd_ptr:#x} dh={dh:#x} drw={drw:#x} model={model:#x}");
    let roots = [("entry", entry), ("rd", rd_ptr), ("dh", dh), ("drw", drw), ("model", model), ("skel", skel)];
    let scan = |tag: &str, base: usize, hop: usize| {
        if !plausible(base) || !nm_query(base).is_some_and(|r| r.readable() && base + 0x400 <= r.base + r.size) {
            return;
        }
        for off in (0..0x400usize).step_by(2) {
            let a = base + off;
            let u16s = [0, 1, 2, 3].map(|k| unsafe { rd::<u16>(a + k * 2) } as u32);
            let u32s = [0, 1, 2, 3].map(|k| unsafe { rd::<u32>(a + k * 4) });
            if u16s.as_slice() == want.as_slice() {
                crate::dlog!("native_mesh: palmap FOUND u16 at {tag}+hop{hop:#x}+{off:#x} = {a:#x}");
            }
            if off % 4 == 0 && u32s.as_slice() == want.as_slice() {
                crate::dlog!("native_mesh: palmap FOUND u32 at {tag}+hop{hop:#x}+{off:#x} = {a:#x}");
            }
        }
    };
    let ok = |p: usize| {
        plausible(p)
            && (p & 7) == 0
            && nm_query(p).is_some_and(|r| r.readable() && p + 0x400 <= r.base + r.size)
    };
    for (tag, root) in roots {
        if !plausible(root) {
            continue;
        }
        scan(tag, root, usize::MAX);
        for f in (0..0x400usize).step_by(8) {
            let p = unsafe { rd::<usize>(root + f) };
            if !ok(p) {
                continue;
            }
            scan(tag, p, f);
            for f2 in (0..0x200usize).step_by(8) {
                let p2 = unsafe { rd::<usize>(p + f2) };
                if ok(p2) {
                    scan(tag, p2, (f << 16) | f2);
                }
            }
        }
    }
    crate::dlog!("native_mesh: palmap search done");
}

/// Logs every drawable-looking pointer within the draw handler (`dh + 0..0x400`, one hop), with
/// its LOD0 model/geometry vertex counts, to find what else draws the ped (hair, props).
fn probe_handler_drawables(dh: usize) {
    let readable = |p: usize, len: usize| {
        plausible(p) && nm_query(p).is_some_and(|r| r.readable() && p + len <= r.base + r.size)
    };
    // Candidates: draw handler and render data fields, and one pointer hop from the render data.
    let mut cands: Vec<(String, usize)> = Vec::new();
    for off in (0..0x400usize).step_by(8) {
        cands.push((alloc::format!("dh+{off:#x}"), unsafe { rd::<usize>(dh + off) }));
    }
    for rdp in render_data_ptrs(dh) {
        if !readable(rdp, 0x400) {
            continue;
        }
        for off in (0..0x400usize).step_by(8) {
            let p = unsafe { rd::<usize>(rdp + off) };
            cands.push((alloc::format!("rd+{off:#x}"), p));
            if readable(p, 0x200) {
                for o2 in (0..0x200usize).step_by(8) {
                    cands.push((alloc::format!("rd+{off:#x}->+{o2:#x}"), unsafe { rd::<usize>(p + o2) }));
                }
            }
        }
    }
    let mut seen: Vec<usize> = Vec::new();
    crate::dlog!("native_mesh: drawable probe: {} candidate pointers", cands.len());
    for (tag, p) in cands {
        if seen.contains(&p) {
            continue;
        }
        let off = 0usize;
        let _ = off;
        if !readable(p, 0x100) || !crate::native_vehicle::looks_like_drawable(p) {
            continue;
        }
        let lod0 = unsafe { rd::<usize>(p + nm::DRAWABLE_LODS) };
        let models = if readable(lod0, 0x10) { unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) } } else { 0 };
        let mcnt = if readable(lod0, 0x10) { unsafe { rd::<u16>(lod0 + nm::LOD_COUNT) } } else { 0 };
        let mut info = String::new();
        for mi in 0..(mcnt as usize).min(4) {
            let model = if readable(models, 0x20) { unsafe { rd::<usize>(models + mi * 8) } } else { 0 };
            if let Some(md) = inspect_model(model) {
                let geoms = unsafe { rd::<usize>(model + nm::MODEL_GEOMS) };
                let g0 = if readable(geoms, 8) { unsafe { rd::<usize>(geoms) } } else { 0 };
                let vc = inspect_geometry(g0).map_or(0, |g| g.vert_count);
                let _ = core::fmt::Write::write_fmt(&mut info, format_args!("m{mi}(geoms={} verts~{vc}) ", md.geom_count));
            }
        }
        let b = unsafe { rd::<[u32; 4]>(p + nm::DRAWABLE_BUCKET_MASKS) };
        seen.push(p);
        crate::dlog!("native_mesh: drawable {tag} = {p:#x} buckets={b:x?} {info}");
    }
}

/// Dumps the best host component's raw SoA vertex buffer, channel table, and meshlet buffer of
/// `ped` to `<game>\\viper_vbdump.bin` so the encodings can be studied offline.
///
/// Layout: `b"VBD1"`, `attr_mask: u64`, `vert_count: u32`, `formats: [u8; 52]`,
/// `offsets: [u32; 52]`, `strides: [u8; 52]`, `vb_len: u32`, `md_len: u32`, then the VB bytes
/// and the meshlet bytes.
pub fn dump_host_geometry(ped: &Ped<'_>) -> bool {
    let dh = ped_draw_handler(ped);
    if !plausible(dh) {
        return false;
    }
    SKEL_FOR_PROBE.store(ped_skeleton(ped), core::sync::atomic::Ordering::Relaxed);
    probe_handler_drawables(dh);
    let Some((comp, _drw, _model, geom, _)) = find_best_host_component(dh) else {
        return false;
    };
    let Some(gd) = inspect_geometry(geom) else {
        return false;
    };
    let vcl = unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) };
    if !plausible(vcl) || !plausible(gd.vb_gpu_addr) {
        return false;
    }
    let n = unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) } >> 10;
    let mut out = Vec::new();
    out.extend_from_slice(b"VBD1");
    out.extend_from_slice(&gd.attr_mask.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    let mut vb_len = 128usize;
    let mut offs = [0u32; 52];
    let mut strides = [0u8; 52];
    for ch in 0..52usize {
        out.push(unsafe { rd::<u8>(gd.vdecl + nm::VDECL_FORMATS + ch) });
        offs[ch] = unsafe { rd::<u32>(vcl + nm::VCL_OFFSETS + ch * 4) };
        strides[ch] = unsafe { rd::<u8>(vcl + nm::VCL_STRIDES + ch) };
        if (gd.attr_mask & (1u64 << ch)) != 0 {
            vb_len = vb_len.max(offs[ch] as usize + strides[ch] as usize * n as usize);
        }
    }
    for o in offs {
        out.extend_from_slice(&o.to_le_bytes());
    }
    out.extend_from_slice(&strides);
    let md_cpu = if plausible(gd.meshlet_buf) {
        unsafe { rd::<usize>(gd.meshlet_buf + nm::SGA_BUF_CPU_PTR) }
    } else {
        0
    };
    let md_len = if plausible(md_cpu) {
        (unsafe { rd::<u32>(gd.meshlet_buf + nm::SGA_BUF_ELEM_COUNT) } as usize * 4).min(64 << 20)
    } else {
        0
    };
    let vb_len = vb_len.min(64 << 20);
    out.extend_from_slice(&(vb_len as u32).to_le_bytes());
    out.extend_from_slice(&(md_len as u32).to_le_bytes());
    out.extend_from_slice(unsafe { core::slice::from_raw_parts(gd.vb_gpu_addr as *const u8, vb_len) });
    if md_len > 0 {
        out.extend_from_slice(unsafe { core::slice::from_raw_parts(md_cpu as *const u8, md_len) });
    }
    let mut path = crate::files::game_folder();
    path.push_str("\\viper_vbdump.bin");
    let wide: Vec<u16> = path.encode_utf16().collect();
    let wp = viper_rt::sys::WidePath::join(&[&wide], "");
    let ok = viper_rt::sys::write_file_atomic(&wp, &out);
    crate::dlog!(
        "native_mesh: dumped comp[{comp}] geom={geom:#x} verts={n} vb_len={vb_len} md_len={md_len} mesh_hdr={:#x} -> {path} ok={ok}",
        gd.meshlet_header
    );
    ok
}

// --- Live Ped Probing / Diagnostics --------------------------------------------------------------

/// Logs the full native RAGE9 drawable, vertex buffer, index buffer, meshlet buffer, shader
/// texture locals, and skeleton (body + facial) bone indices of `ped` for verification.
pub fn probe_ped(_g: &Game<'_>, ped: &Ped<'_>) {
    let Ok(ped_ptr) = ped.entity().live() else {
        crate::dlog!("native_mesh: ped is not alive");
        return;
    };
    if !plausible(ped_ptr) {
        crate::dlog!("native_mesh: invalid ped ptr {ped_ptr:#x}");
        return;
    }

    let skel = ped_skeleton(ped);
    if plausible(skel) {
        let (prim, total, active) = unsafe {
            (
                rd::<i32>(skel + nm::SKEL_PRIMARY_BONES),
                rd::<u32>(skel + nm::SKEL_TOTAL_BONES),
                rd::<i32>(skel + nm::SKEL_ACTIVE_BONES),
            )
        };
        let pelvis = skeleton_bone_index(skel, nm::BONE_PELVIS);
        let spine3 = skeleton_bone_index(skel, nm::BONE_SPINE3);
        let head = skeleton_bone_index(skel, nm::BONE_HEAD);
        let l_arm = skeleton_bone_index(skel, nm::BONE_L_UPPER_ARM);
        let r_arm = skeleton_bone_index(skel, nm::BONE_R_UPPER_ARM);
        let l_thigh = skeleton_bone_index(skel, nm::BONE_L_THIGH);
        let r_thigh = skeleton_bone_index(skel, nm::BONE_R_THIGH);
        crate::dlog!(
            "native_mesh: ped={ped_ptr:#x} skel={skel:#x} bones=(prim={prim} total={total} active={active}) idx=(pelvis={pelvis:?} spine3={spine3:?} head={head:?} l_arm={l_arm:?} r_arm={r_arm:?} l_thigh={l_thigh:?} r_thigh={r_thigh:?})"
        );

        let f_root = skeleton_bone_index(skel, joaat_lower("FACIAL_C_FacialRoot"));
        let fb_root = skeleton_bone_index(skel, joaat_lower("FB_Root"));
        let f_jaw = skeleton_bone_index(skel, joaat_lower("FB_Jaw"));
        let f_rjaw = skeleton_bone_index(skel, joaat_lower("FB_Retargeting_Jaw"));
        let f_leye = skeleton_bone_index(skel, joaat_lower("FB_L_Eyeball"));
        let f_reye = skeleton_bone_index(skel, joaat_lower("FB_R_Eyeball"));
        let f_llid = skeleton_bone_index(skel, joaat_lower("FB_Retargeting_L_EyeLid"));
        let f_rlid = skeleton_bone_index(skel, joaat_lower("FB_Retargeting_R_EyeLid"));
        let f_lbrow = skeleton_bone_index(skel, joaat_lower("FB_Retargeting_L_EyebrowInner"));
        let f_llip = skeleton_bone_index(skel, joaat_lower("FB_Retargeting_L_LipUpper"));
        let f_rlip = skeleton_bone_index(skel, joaat_lower("FB_Retargeting_R_LipUpper"));
        let f_chin = skeleton_bone_index(skel, joaat_lower("FB_Retargeting_C_Chin"));
        let f_tongue = skeleton_bone_index(skel, joaat_lower("FB_Tongue00"));
        crate::dlog!(
            "native_mesh: facial idx=(root={f_root:?} fb_root={fb_root:?} jaw={f_jaw:?} rjaw={f_rjaw:?} chin={f_chin:?} l_eye={f_leye:?} r_eye={f_reye:?} l_lid={f_llid:?} r_lid={f_rlid:?} l_brow={f_lbrow:?} l_lip={f_llip:?} r_lip={f_rlip:?} tongue={f_tongue:?})"
        );
    } else {
        crate::dlog!("native_mesh: ped={ped_ptr:#x} skel=NULL");
    }

    let dh = unsafe { rd::<usize>(ped_ptr + g::ENTITY_DRAWABLE) };
    if !plausible(dh) {
        crate::dlog!("native_mesh: ped={ped_ptr:#x} draw_handler=NULL");
        return;
    }
    let direct_drw = unsafe { rd::<usize>(dh + nm::DH_DRAWABLE) };
    let rd_render = unsafe { rd::<usize>(dh + nm::DH_RENDER_DATA_RENDER) };
    let rd_main = unsafe { rd::<usize>(dh + nm::DH_RENDER_DATA_MAIN) };
    crate::dlog!(
        "native_mesh: draw_handler={dh:#x} direct_drw={direct_drw:#x} rd_render={rd_render:#x} rd_main={rd_main:#x}"
    );

    if plausible(direct_drw) {
        probe_drawable("direct", direct_drw, true);
    }

    if plausible(rd_render) {
        probe_render_data("render", rd_render, true);
    }
    if plausible(rd_main) && rd_main != rd_render {
        probe_render_data("main", rd_main, !plausible(rd_render));
    }
}

fn probe_render_data(tag: &str, rd_ptr: usize, inspect_drawables: bool) {
    let comp_count = unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) };
    let entries_ptr = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
    let low_lod_count = unsafe { rd::<i32>(rd_ptr + nm::RD_LOW_LOD_COUNT) };
    let hidden_mask = unsafe { rd::<[u32; 2]>(rd_ptr + nm::RD_HIDDEN_MASK) };
    crate::dlog!(
        "native_mesh: render_data[{tag}]={rd_ptr:#x} comps={comp_count} entries={entries_ptr:#x} low_lod={low_lod_count} hidden=[{:#010x}, {:#010x}]",
        hidden_mask[0],
        hidden_mask[1]
    );

    if comp_count == 0 || comp_count as usize > MAX_PED_COMPONENTS || !plausible(entries_ptr) {
        return;
    }

    let mut detailed = 0usize;
    for i in 0..comp_count as usize {
        let entry = entries_ptr + i * nm::COMP_ENTRY_STRIDE;
        let drw_hd = unsafe { rd::<usize>(entry + nm::COMP_DRW_HD) };
        let sg_hd = unsafe { rd::<usize>(entry + nm::COMP_SG_HD) };
        let drw_mid = unsafe { rd::<usize>(entry + nm::COMP_DRW_MID) };
        let sg_mid = unsafe { rd::<usize>(entry + nm::COMP_SG_MID) };
        let drw_low = unsafe { rd::<usize>(entry + nm::COMP_DRW_LOW) };
        let sg_low = unsafe { rd::<usize>(entry + nm::COMP_SG_LOW) };
        let flags = unsafe { rd::<u8>(entry + nm::COMP_FLAGS) };
        crate::dlog!(
            "native_mesh:   comp[{i}] flags={flags:#04x} hd=(drw={drw_hd:#x} sg={sg_hd:#x}) mid=(drw={drw_mid:#x} sg={sg_mid:#x}) low=(drw={drw_low:#x} sg={sg_low:#x})"
        );

        if inspect_drawables {
            let drw = if plausible(drw_hd) {
                drw_hd
            } else if plausible(drw_mid) {
                drw_mid
            } else if plausible(drw_low) {
                drw_low
            } else {
                0
            };
            if drw != 0 {
                probe_drawable("comp", drw, detailed < 2);
                detailed += 1;
            }
        }
    }
}

fn probe_drawable(tag: &str, drw: usize, dump_bytes: bool) {
    let sg = unsafe { rd::<usize>(drw + nm::DRAWABLE_SHADER_GROUP) };
    let lod0 = unsafe { rd::<usize>(drw + nm::DRAWABLE_LODS) };
    let b0 = unsafe { rd::<u32>(drw + nm::DRAWABLE_BUCKET_MASKS) };
    let sg_cnt = if plausible(sg) { unsafe { rd::<u16>(sg + nm::SG_COUNT) } } else { 0 };
    crate::dlog!(
        "native_mesh:   {tag} drw={drw:#x} sg={sg:#x} (shaders={sg_cnt}) lod0={lod0:#x} bucket0={b0:#x}"
    );

    if dump_bytes && plausible(sg) && sg_cnt > 0 {
        let shaders = unsafe { rd::<usize>(sg + nm::SG_SHADERS) };
        if plausible(shaders) {
            let sh0 = unsafe { rd::<usize>(shaders) };
            if plausible(sh0) {
                let tpl = unsafe { rd::<usize>(sh0 + nm::SHADER_TEMPLATE) };
                let eff = if plausible(tpl) { unsafe { rd::<usize>(tpl) } } else { 0 };
                if plausible(eff) {
                    let lcnt = unsafe { rd::<u8>(eff + nm::EFFECT_LOCAL_COUNT) };
                    let locals = unsafe { rd::<usize>(eff + nm::EFFECT_LOCALS) };
                    crate::dlog!("native_mesh:     shader[0]={sh0:#x} eff={eff:#x} locals={lcnt}");
                    if plausible(locals) {
                        for li in 0..(lcnt.min(24) as usize) {
                            let lp = locals + li * 16;
                            let nh = unsafe { rd::<u32>(lp) };
                            let sh = unsafe { rd::<u32>(lp + 4) };
                            let slot = unsafe { rd::<u16>(lp + 8) };
                            let ty = unsafe { rd::<u8>(lp + 12) };
                            if ty == VAR_TYPE_TEXTURE {
                                crate::dlog!(
                                    "native_mesh:       tex local[{li}] name={nh:#010x} sem={sh:#010x} slot={slot}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    if !plausible(lod0) {
        return;
    }
    let models = unsafe { rd::<usize>(lod0 + nm::LOD_MODELS) };
    let mcnt = unsafe { rd::<u16>(lod0 + nm::LOD_COUNT) };
    if !plausible(models) || mcnt == 0 {
        return;
    }
    for mi in 0..(mcnt.min(4) as usize) {
        let model = unsafe { rd::<usize>(models + mi * 8) };
        let Some(mdesc) = inspect_model(model) else {
            continue;
        };
        crate::dlog!(
            "native_mesh:     model[{mi}]={model:#x} geoms={} mat_cnt={} mask={:#x} flags={:#x}",
            mdesc.geom_count,
            mdesc.matrix_count,
            mdesc.mask,
            mdesc.flags
        );
        let geoms = unsafe { rd::<usize>(model + nm::MODEL_GEOMS) };
        if !plausible(geoms) {
            continue;
        }
        for gi in 0..(mdesc.geom_count.min(3) as usize) {
            let geom = unsafe { rd::<usize>(geoms + gi * 8) };
            let Some(gd) = inspect_geometry(geom) else {
                continue;
            };
            crate::dlog!(
                "native_mesh:       geom[{gi}]={geom:#x} vb=(n={} stride={} gpu={:#x}) ib=(n={} stride={} gpu={:#x}) vdecl_mask={:#x} preskin={:#x} md=(cnt={} hdr={:#x} buf={:#x} gpu={:#x})",
                gd.vert_count,
                gd.vert_stride,
                gd.vb_gpu_addr,
                gd.index_count,
                gd.index_stride,
                gd.ib_gpu_addr,
                gd.attr_mask,
                gd.preskin,
                gd.meshlet_count,
                gd.meshlet_header,
                gd.meshlet_buf,
                gd.meshlet_gpu_addr
            );
            if dump_bytes && gi == 0 {
                if plausible(gd.vdecl) && plausible(gd.vb) {
                    let vcl = unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) };
                    let actual_vc = if plausible(vcl) {
                        unsafe { rd::<u32>(vcl + nm::VCL_VERT_COUNT) >> 10 }
                    } else {
                        0
                    };
                    let mut ch_info = String::new();
                    for ch in 0..52usize {
                        if (gd.attr_mask & (1u64 << ch)) != 0 {
                            let fmt = unsafe { rd::<u8>(gd.vdecl + nm::VDECL_FORMATS + ch) };
                            let (off, strd) = if plausible(vcl) {
                                unsafe {
                                    (
                                        rd::<u32>(vcl + nm::VCL_OFFSETS + ch * 4),
                                        rd::<u8>(vcl + nm::VCL_STRIDES + ch),
                                    )
                                }
                            } else {
                                (0, 0)
                            };
                            let _ = core::fmt::Write::write_fmt(
                                &mut ch_info,
                                format_args!("ch{ch}(fmt={fmt} off={off:#x} str={strd}) "),
                            );
                        }
                    }
                    crate::dlog!(
                        "native_mesh:         soa vcl={vcl:#x} actual_verts={actual_vc} channels=[{ch_info}]"
                    );
                }
                if plausible(gd.vb_gpu_addr) && gd.vert_count >= 4 {
                    let vb_flags = unsafe { rd::<u16>(gd.vb + nm::SGA_BUF_FLAGS) };
                    let vb_tf = unsafe { rd::<u16>(gd.vb + nm::SGA_BUF_TYPE_FMT) };
                    let mut vhex = String::new();
                    for wi in 0..32usize.min(gd.vert_count as usize) {
                        let val = unsafe { rd::<u32>(gd.vb_gpu_addr + wi * 4) };
                        let _ = core::fmt::Write::write_fmt(&mut vhex, format_args!("{val:08x} "));
                    }
                    crate::dlog!("native_mesh:         vb flags={vb_flags:#06x} tf={vb_tf:#06x} hdr[0..32]=[{vhex}]");
                    // Sample first 2 vertices of ch0 (pos), ch4 (nrm), ch28 (uv) for format verification.
                    let vcl = unsafe { rd::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT) };
                    if plausible(vcl) {
                        for ch in [0usize, 4, 28] {
                            if (gd.attr_mask & (1u64 << ch)) != 0 {
                                let off = unsafe { rd::<u32>(vcl + nm::VCL_OFFSETS + ch * 4) } as usize;
                                let strd = unsafe { rd::<u8>(vcl + nm::VCL_STRIDES + ch) } as usize;
                                if off >= 0x80 && strd >= 4 && off + strd * 2 <= (gd.vert_count as usize) * 4 {
                                    let w0 = unsafe { rd::<u32>(gd.vb_gpu_addr + off) };
                                    let w1 = unsafe { rd::<u32>(gd.vb_gpu_addr + off + 4) };
                                    let w2 = unsafe { rd::<u32>(gd.vb_gpu_addr + off + strd) };
                                    let w3 = unsafe { rd::<u32>(gd.vb_gpu_addr + off + strd + 4) };
                                    crate::dlog!(
                                        "native_mesh:         sample ch{ch} off={off:#x} str={strd}: v0=[{w0:08x} {w1:08x}] v1=[{w2:08x} {w3:08x}]"
                                    );
                                }
                            }
                        }
                    }
                }
                if plausible(gd.meshlet_buf) && gd.meshlet_count > 0 {
                    let md_elems = unsafe { rd::<u32>(gd.meshlet_buf + nm::SGA_BUF_ELEM_COUNT) };
                    let md_flags = unsafe { rd::<u16>(gd.meshlet_buf + nm::SGA_BUF_FLAGS) };
                    let md_tf = unsafe { rd::<u16>(gd.meshlet_buf + nm::SGA_BUF_TYPE_FMT) };
                    let md_cpu = unsafe { rd::<usize>(gd.meshlet_buf + nm::SGA_BUF_CPU_PTR) };
                    let md_gpu = gd.meshlet_gpu_addr;
                    let src = if plausible(md_cpu) { md_cpu } else { md_gpu };
                    crate::dlog!(
                        "native_mesh:         md_buf elems={md_elems} flags={md_flags:#06x} tf={md_tf:#06x} cpu={md_cpu:#x} gpu={md_gpu:#x}"
                    );
                    if plausible(src) {
                        let nwords = (md_elems as usize).min(64);
                        for row in (0..nwords).step_by(16) {
                            let mut mhex = String::new();
                            for wi in row..(row + 16).min(nwords) {
                                let val = unsafe { rd::<u32>(src + wi * 4) };
                                let _ = core::fmt::Write::write_fmt(&mut mhex, format_args!("{val:08x} "));
                            }
                            crate::dlog!("native_mesh:         md_u32[{row}..]=[{mhex}]");
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn car_pose_blends_and_comes_back() {
        let mut s = Sit::default();
        assert_eq!((s.ask(None), s.step(0.1)), (false, 0.0));
        assert!(s.ask(Some(-1.0)) && !s.ask(Some(-1.0)));
        let (mut was, mut n) = (0.0f32, 0);
        while was > -1.0 {
            let x = s.step(1.0 / 60.0);
            assert!(x <= was && was - x < 0.04, "no jump: {was} {x}");
            (was, n) = (x, n + 1);
            assert!(n < 60);
        }
        // the other side only after the middle
        assert!(!s.ask(Some(1.0)) && s.step(0.02) == -1.0);
        assert!(s.ask(None));
        for _ in 0..60 { s.step(1.0 / 60.0); }
        assert_eq!(s.step(f32::NAN), 0.0);
        s.ask(Some(1.0));
        for _ in 0..60 { s.step(1.0 / 60.0); }
        assert_eq!(s.step(0.0), 1.0);
    }

    #[test]
    fn car_pose_turns_only_the_tails_root() {
        let j = |side, depth, n| SprMood { side, depth, n, ax: [0.0, 1.0] };
        let sat = |sit| MoodPose { wag: 1.0, phase: 1.5, sit, ..MOOD_REST };
        let back = [0.0, 1.0, 0.0];
        let left = spr_mv(&mood_turn(&sat(1.0), &j(0, 0, 11)).unwrap(), back);
        let right = spr_mv(&mood_turn(&sat(-1.0), &j(0, 0, 11)).unwrap(), back);
        // x = the character's left
        assert!((left[0] - 0.342).abs() < 1e-3 && (right[0] + 0.342).abs() < 1e-3 && left[2].abs() < 1e-6, "{left:?} {right:?}");
        for d in 1..11 { assert!(mood_turn(&sat(1.0), &j(0, d, 11)).is_none(), "no wag while sitting"); }
        for side in [-1, 1, 2, -2] { assert_eq!(mood_turn(&sat(1.0), &j(side, 0, 3)), mood_turn(&sat(0.0), &j(side, 0, 3))); }
    }

    #[test]
    fn glb_to_bind_fits_cm_and_tall_scales_accurately() {
        // Real Jason bind positions (pelvis, head, L/R upper arms, L/R feet).
        let jason: [[f32; 3]; 6] = [
            [0.0, 0.012, 0.056],
            [0.0, -0.015, 0.649],
            [0.186, 0.038, 0.451],
            [-0.186, 0.038, 0.451],
            [0.159, 0.063, -0.902],
            [-0.159, 0.063, -0.902],
        ];
        // Same joints in glTF Y-up metres: (x, z+0.95, -y)
        let glb_m: [[f32; 3]; 6] = jason.map(|b| [b[0], b[2] + 0.95, -b[1]]);
        // Centimetre-baked export (100x, no Armature scale node)
        let pairs_cm: Vec<([f32; 3], [f32; 3])> = glb_m
            .iter()
            .zip(&jason)
            .map(|(g, b)| ([g[0] * 100.0, g[1] * 100.0, g[2] * 100.0], *b))
            .collect();
        let fit = GlbToBind::fit(&pairs_cm).expect("fit cm pairs");
        assert!((fit.scale - 0.01).abs() < 1e-4, "scale={}", fit.scale);
        assert!(fit.err < 1e-3, "err={}", fit.err);
        let mapped_head = fit.apply([glb_m[1][0] * 100.0, glb_m[1][1] * 100.0, glb_m[1][2] * 100.0]);
        assert!(dist3(mapped_head, jason[1]) < 1e-3, "mapped_head={mapped_head:?}");

        // Tall 2.5x avatar rescales to ~0.4x.
        let pairs_tall: Vec<([f32; 3], [f32; 3])> = glb_m
            .iter()
            .zip(&jason)
            .map(|(g, b)| ([g[0] * 2.5, g[1] * 2.5, g[2] * 2.5], *b))
            .collect();
        let fit_tall = GlbToBind::fit(&pairs_tall).expect("fit tall pairs");
        assert!((fit_tall.scale - 0.4).abs() < 1e-3, "scale={}", fit_tall.scale);
        assert!(fit_tall.err < 1e-3, "err={}", fit_tall.err);
    }

    #[test]
    fn build_rage_meshlet_buf_rejects_16bit_offset_overflow() {
        // 513 meshlets x 128 vertices = 65,664 total_verts > u16::MAX (65535), while unique
        // vertices stays well below 65535 (128). Must return None rather than wrapping w1.
        let meshlets: Vec<glb::MeshletCluster> = (0..513)
            .map(|_| glb::MeshletCluster {
                vertex_indices: (0..128u32).collect(),
                local_triangles: alloc::vec![[0, 1, 2]],
                bounding_sphere: [0.0, 0.0, 0.0, 1.0],
                cone_axis_cutoff: [0.0, 0.0, 1.0, 1.0],
            })
            .collect();
        let pack = NativeMeshPack {
            vertices: alloc::vec![
                glb::RageSkinnedVertex {
                    pos: [0.0; 3],
                    normal: [0, 0, 32767, 0],
                    tangent: [32767, 0, 0, 32767],
                    uv: [0.0; 2],
                    color: [255; 4],
                    bone_indices: [0; 4],
                    bone_weights: [255, 0, 0, 0],
                };
                128
            ],
            indices: alloc::vec![0, 1, 2],
            meshlets,
            bounding_min: [0.0; 3],
            bounding_max: [1.0; 3],
        };
        assert!(build_rage_meshlet_buf(&pack).is_none());
    }

    #[test]
    fn groups_split_over_related_hosts_before_unrelated_ones() {
        // Hosts: 0 and 1 carry the arm bones (cost 1-2) with 1000 tris of room each; 2 has room
        // for everything but no arm bones (cost 103).
        let groups: Vec<Vec<usize>> = alloc::vec![(0..900).collect(), (900..1500).collect(), (1500..1600).collect()];
        let cost = alloc::vec![
            alloc::vec![1.0, 1.0, 103.0],
            alloc::vec![2.0, 1.0, 103.0],
            alloc::vec![1.8, 1.8, 102.8],
        ];
        let tri_host = assign_groups(&groups, &cost, &[1000, 1000, 5000], 1600).unwrap();
        assert!(tri_host.iter().all(|&h| h != 2), "nothing on the unrelated host while related room is left");
        // Only when related room runs out does the rest go to the unrelated host.
        let tri_host = assign_groups(&groups, &cost, &[700, 700, 5000], 1600).unwrap();
        assert_eq!(tri_host.iter().filter(|&&h| h == 2).count(), 200);
        assert!(assign_groups(&groups, &cost, &[100, 100, 100], 1600).is_none());
    }

    #[test]
    fn joaat_lower_hashes() {
        assert_eq!(joaat_lower(""), 0);
        assert_eq!(joaat_lower("WEAPON_PISTOL"), 0x1B06_D571);
        assert_eq!(joaat_lower("weapon_pistol"), 0x1B06_D571);

        for name in [
            "FACIAL_facialRoot",
            "FACIAL_jaw",
            "FACIAL_L_eye",
            "FACIAL_R_eye",
            "FACIAL_L_lipCorner",
            "FACIAL_R_lipCorner",
        ] {
            assert_eq!(joaat_lower(name), viper_rt::hash::joaat(name), "{name}");
            assert_eq!(
                joaat_lower(name),
                joaat_lower(&name.to_ascii_lowercase()),
                "case-insensitivity for {name}"
            );
        }

        // Verify sampler hashes match layout constants.
        assert_eq!(joaat_lower("DiffuseSampler"), joaat_lower("diffusesampler"));
        const COMPILE_TIME: u32 = joaat_lower("FACIAL_jaw");
        assert_eq!(COMPILE_TIME, joaat_lower("facial_jaw"));
    }

    #[test]
    fn hidden_mask_bit_calculations() {
        // Hide all 0 components -> unchanged
        assert_eq!(compute_hidden_mask([0, 0], 0, None), [0, 0]);

        // Hide all 12 components
        assert_eq!(compute_hidden_mask([0, 0], 12, None), [0x0000_0FFF, 0]);

        // Keep index 0 out of 4
        assert_eq!(compute_hidden_mask([0, 0], 4, Some(0)), [0b1110, 0]);

        // Keep index 31 out of 34 (crosses 32-bit word boundary)
        assert_eq!(
            compute_hidden_mask([0, 0], 34, Some(31)),
            [0x7FFF_FFFF, 0b11]
        );

        // Keep index 33 out of 34 (in second word)
        assert_eq!(
            compute_hidden_mask([0, 0], 34, Some(33)),
            [0xFFFF_FFFF, 0b01]
        );

        // Clamps above 64 without panicking
        assert_eq!(
            compute_hidden_mask([0, 0], 128, None),
            [0xFFFF_FFFF, 0xFFFF_FFFF]
        );

        // Preserves pre-existing bits outside comp_count
        assert_eq!(
            compute_hidden_mask([0x8000_0000, 0x0000_0004], 2, Some(1)),
            [0x8000_0001, 0x0000_0004]
        );
    }

    #[test]
    fn plausible_pointer_validation() {
        assert!(!plausible(0));
        assert!(!plausible(0xFFFF));
        assert!(plausible(0x1_0000));
        assert!(!plausible(0x1_0001));
        assert!(!plausible(0x1_0002));
        assert!(!plausible(0x1_0003));
        assert!(plausible(0x1_0004));
        assert!(plausible(0x0000_7FF7_1234_5678));
        assert!(plausible(0x0000_7FFF_FFFE_FFFC));
        assert!(!plausible(0x0000_7FFF_FFFF_0000));
        assert!(!plausible(usize::MAX));
    }

    #[test]
    fn geometry_desc_flag_helpers() {
        let empty = GeometryDesc::default();
        assert!(!empty.has_meshlets());
        assert!(!empty.has_vertex_buffer());
        assert!(!empty.has_index_buffer());
        assert!(!empty.is_skinned());
        assert!(!empty.has_attr(0));
        assert!(!empty.has_attr(64));
        assert_eq!(empty.attr_count(), 0);

        let raw_hdr = 0xDEAD_BEEF_0000_8000u64 | 42;
        assert_eq!(GeometryDesc::meshlet_count_from_header(raw_hdr), 42);
        let patched_hdr = GeometryDesc::meshlet_header_with_count(raw_hdr, 128);
        assert_eq!(patched_hdr & !0x7FFF_u64, 0xDEAD_BEEF_0000_8000u64);
        assert_eq!(GeometryDesc::meshlet_count_from_header(patched_hdr), 128);

        let desc = GeometryDesc {
            geom: 0x2000_0000,
            vb: 0x2000_1000,
            vert_count: 1024,
            vert_stride: 32,
            vb_gpu_addr: 0x3000_0000,
            ib: 0x2000_2000,
            index_count: 3072,
            index_stride: 2,
            ib_gpu_addr: 0x3001_0000,
            vdecl: 0x2000_3000,
            attr_mask: (1u64 << 0) | (1u64 << 3) | (1u64 << 63),
            preskin: 0x2000_4000,
            meshlet_data: 0x2000_5000,
            meshlet_buf: 0x2000_6000,
            meshlet_header: patched_hdr,
            meshlet_count: GeometryDesc::meshlet_count_from_header(patched_hdr),
            meshlet_gpu_addr: 0x3002_0000,
        };
        assert!(desc.has_meshlets());
        assert!(desc.has_vertex_buffer());
        assert!(desc.has_index_buffer());
        assert!(desc.is_skinned());
        assert!(desc.has_attr(0));
        assert!(!desc.has_attr(1));
        assert!(desc.has_attr(3));
        assert!(desc.has_attr(63));
        assert!(!desc.has_attr(64));
        assert_eq!(desc.attr_count(), 3);
    }

    #[test]
    fn f32_to_f16_conversions() {
        assert_eq!(f32_to_f16(0.0), 0x0000);
        assert_eq!(f32_to_f16(-0.0), 0x8000);
        assert_eq!(f32_to_f16(1.0), 0x3C00);
        assert_eq!(f32_to_f16(-1.0), 0xBC00);
        assert_eq!(f32_to_f16(2.0), 0x4000);
        assert_eq!(f32_to_f16(0.5), 0x3800);
        assert_eq!(f32_to_f16(100_000.0), 0x7BFF); // clamped finite max
    }

    #[test]
    fn rage_soa_vb_and_meshlet_buf_for_ballerina() {
        let path = alloc::format!(
            "{}/../../assets/brainrot/ballerina_cappuccina.glb",
            env!("CARGO_MANIFEST_DIR")
        );
        let bytes = std::fs::read(&path).expect("read ballerina_cappuccina.glb");
        let asset = GlbAsset::from_bytes(&bytes).expect("parse ballerina_cappuccina.glb");

        // Build a template matching live comp[1] (vdecl_mask=0x237330011).
        let mut formats = [0u8; 52];
        let mut old_offsets = [0u32; 52];
        let mut strides = [0u8; 52];
        let chans: &[(usize, u8, u32, u8)] = &[
            (0, 16, 0x80, 8),
            (4, 41, 0x7E0, 4),
            (16, 28, 0xB90, 4),
            (17, 28, 0xF40, 4),
            (20, 3, 0x12F0, 16),
            (21, 3, 0x21B0, 16),
            (24, 28, 0x3070, 4),
            (25, 28, 0x3420, 4),
            (26, 28, 0x37D0, 4),
            (28, 38, 0x3B80, 4),
            (29, 38, 0x3F30, 4),
            (33, 2, 0x42E0, 16),
        ];
        for &(ch, f, o, s) in chans {
            formats[ch] = f;
            old_offsets[ch] = o;
            strides[ch] = s;
        }
        let mut header_u32 = [0u32; 32];
        header_u32[0] = 0x0000_4042; // ch0 off=0x80
        header_u32[1] = 0x0018_3826; // ch24 off=0x3070
        header_u32[2] = 0x0003_F021; // ch4 off=0x7e0
        header_u32[3] = 0x001D_C028; // ch28 off=0x3b80
        header_u32[6] = 0x0005_C826; // ch16 off=0xb90
        header_u32[8] = 0x0009_788C; // ch20 off=0x12f0

        let tpl = SoaTemplate {
            attr_mask: 0x237330011,
            formats,
            old_offsets,
            strides,
            header_u32,
            orig_vert_count: 0,
        };
        let palette: Vec<u32> = (0..asset.joint_names.len() as u32).map(|i| i + 10).collect();
        let built = build_rage_soa_vb_from_template(&asset, &palette, 1, &tpl, 1.0, -1.0)
            .expect("build_rage_soa_vb_from_template");

        assert_eq!(built.vert_count as usize, asset.positions.len());
        assert_eq!(built.bytes.len() % 4, 0);
        // Verify ch0 header dword still points to 0x80 with low byte 0x42.
        let h0 = u32::from_le_bytes(built.bytes[0..4].try_into().unwrap());
        assert_eq!(h0, 0x0000_4042);
        // Verify ch20 header dword points to new ch20 offset with low byte 0x8C.
        let h8 = u32::from_le_bytes(built.bytes[32..36].try_into().unwrap());
        assert_eq!(h8 & 0xFF, 0x8C);
        assert_eq!((h8 >> 8) * 2, built.channel_offsets[20]);

        // Verify meshlet buffer matches exact RAGE9 layout (spatial sort packs meshlets tightly,
        // matching install / install_multi and keeping 16-bit meshlet vertex offsets in range).
        let mut sorted = asset.clone();
        sort_triangles_spatially(&sorted.positions, &mut sorted.indices);
        let pack = NativeMeshPack::from_glb(&sorted, |id| (id & 0x3F) as u8);
        let (md_words, md_hdr) = build_rage_meshlet_buf(&pack).expect("build_rage_meshlet_buf");
        let mcnt = pack.meshlets.len() as u32;
        assert_eq!(md_words[0], 0x8000_0000 | mcnt);
        let total_prims = md_words[1];
        let total_verts = md_words[2];
        assert_eq!(
            md_words.len(),
            3 + (mcnt as usize) * 4 + (total_prims as usize) + (total_verts as usize + 1) / 2
        );
        assert_eq!((md_hdr & 0x7FFF) as u32, mcnt);
        assert_eq!(((md_hdr >> 16) & 0x7F_FFFF) as u32, total_prims);
        assert_eq!(((md_hdr >> 40) & 0x7F_FFFF) as u32, total_verts);
    }
}

/// Like [`bind_shader_group_textures`], for any sampler variables: binds `tex` to each of
/// `hashes` on every shader of the group that has it, saving the previous views.
pub fn bind_shader_group_texture_hashes(sg: usize, hashes: &[u32], tex: usize, backup: &mut ShaderTextureBackup) -> usize {
    if !plausible(sg) || !plausible(tex) {
        return 0;
    }
    let sh_arr = unsafe { rd::<usize>(sg + nm::SG_SHADERS) };
    let sh_cnt = (unsafe { rd::<u16>(sg + nm::SG_COUNT) } as usize).min(MAX_GROUP_SHADERS);
    let mut n = 0;
    if plausible(sh_arr) {
        for si in 0..sh_cnt {
            let shader = unsafe { rd::<usize>(sh_arr + si * 8) };
            if !plausible(shader) {
                continue;
            }
            let data = unsafe { rd::<usize>(shader + nm::SHADER_DATA) };
            if !plausible(data) {
                continue;
            }
            for &var_hash in hashes {
                let Some(slot) = shader_var_slot(shader, var_hash, VAR_TYPE_TEXTURE) else { continue };
                if backup.slots.iter().any(|s| s.shader == shader && s.slot == slot) {
                    continue;
                }
                let prev_view = instance_get_texture_view(data, slot);
                backup.slots.push(SavedShaderSlot { shader, slot, var_type: VAR_TYPE_TEXTURE, var_hash, prev_view, streaming_ref: 0 });
                n += 1;
            }
        }
    }
    for &h in hashes {
        set_shader_texture_by_hash(sg, h, tex);
    }
    if plausible(sh_arr) {
        for si in 0..sh_cnt {
            let shader = unsafe { rd::<usize>(sh_arr + si * 8) };
            let data = if plausible(shader) { unsafe { rd::<usize>(shader + nm::SHADER_DATA) } } else { 0 };
            if !plausible(data) {
                continue;
            }
            for &h in hashes {
                if let Some(slot) = shader_var_slot(shader, h, VAR_TYPE_TEXTURE) {
                    OUR_VIEWS.add(instance_get_texture_view(data, slot));
                }
            }
        }
    }
    n
}

/// The HD drawable of each of `ped`'s outfit components (render data entries), in component
/// order; zero where a component has none. Peds showing the same set share these drawables.
pub fn ped_component_drawables(ped: &Ped<'_>) -> Vec<usize> {
    ped_component_drawables_at(ped, nm::COMP_DRW_HD)
}

/// Like [`ped_component_drawables`], for the drawable at `slot` of each component entry
/// (`COMP_DRW_HD`, `COMP_DRW_MID` or `COMP_DRW_LOW`).
pub fn ped_component_drawables_at(ped: &Ped<'_>, slot: usize) -> Vec<usize> {
    let dh = ped_draw_handler(ped);
    let Some(&rd_ptr) = render_data_ptrs(dh).first() else { return Vec::new() };
    let comp_count = (unsafe { rd::<u32>(rd_ptr + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
    let entries = unsafe { rd::<usize>(rd_ptr + nm::RD_COMP_ENTRIES) };
    if !plausible(entries) || !nm_is_readable(entries, comp_count.max(1) * nm::COMP_ENTRY_STRIDE) {
        return Vec::new();
    }
    (0..comp_count)
        .map(|i| {
            let d = unsafe { rd::<usize>(entries + i * nm::COMP_ENTRY_STRIDE + slot) };
            if plausible(d) { d } else { 0 }
        })
        .collect()
}

/// One-line description of a ped's draw handler (direct drawable, render data, components).
pub fn describe_ped_drawables(ped: &Ped<'_>) -> alloc::string::String {
    let dh = ped_draw_handler(ped);
    if !plausible(dh) {
        return alloc::format!("dh={dh:#x} (none)");
    }
    let direct = unsafe { rd::<usize>(dh + nm::DH_DRAWABLE) };
    let rds = render_data_ptrs(dh);
    let comps: Vec<(u32, usize)> = rds
        .iter()
        .map(|&r| (unsafe { rd::<u32>(r + nm::RD_COMP_COUNT) }, unsafe { rd::<usize>(r + nm::RD_COMP_ENTRIES) }))
        .collect();
    let dverts = if plausible(direct) { crate::native_vehicle::drawable_lod0_verts(direct) } else { 0 };
    let dok = plausible(direct) && crate::native_vehicle::looks_like_drawable(direct);
    alloc::format!("dh={dh:#x} direct={direct:#x} (drawable={dok}, lod0 verts={dverts}) render_data={rds:#x?} comps={comps:x?}")
}

/// Dumps the first 0x300 bytes of a ped's first render data as pointers, marking drawables and
/// one level of pointers to drawables (to find where NPC outfits live).
pub fn dump_ped_render_data(ped: &Ped<'_>) {
    let dh = ped_draw_handler(ped);
    let Some(&r) = render_data_ptrs(dh).first() else { return };
    let mut line = alloc::string::String::new();
    for o in (0..0x300usize).step_by(8) {
        let v = unsafe { rd::<usize>(r + o) };
        if !plausible(v) || !nm_is_readable(v, 0x100) {
            continue;
        }
        let mut tag = "";
        if crate::native_vehicle::looks_like_drawable(v) {
            tag = "DRW";
        } else {
            for k in 0..8 {
                let w = unsafe { rd::<usize>(v + k * 8) };
                if plausible(w) && nm_is_readable(w, 0x100) && crate::native_vehicle::looks_like_drawable(w) {
                    tag = "->DRW";
                    break;
                }
            }
        }
        if !tag.is_empty() {
            let _ = core::fmt::Write::write_fmt(&mut line, format_args!("+{o:#x}={v:#x}{tag}({}) ", crate::native_vehicle::drawable_lod0_verts(v)));
        }
    }
    let cnt = (unsafe { rd::<u32>(r + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
    let entries = unsafe { rd::<usize>(r + nm::RD_COMP_ENTRIES) };
    let _ = core::fmt::Write::write_fmt(&mut line, format_args!("| count={cnt} entries={entries:#x}: "));
    if plausible(entries) {
        for i in 0..cnt {
            let e = entries + i * nm::COMP_ENTRY_STRIDE;
            let d = unsafe { rd::<usize>(e + nm::COMP_DRW_HD) };
            let ok = plausible(d) && crate::native_vehicle::looks_like_drawable(d);
            let _ = core::fmt::Write::write_fmt(
                &mut line,
                format_args!("[{i}] {d:#x} ok={ok} v={} ", if ok { crate::native_vehicle::drawable_lod0_verts(d) } else { 0 }),
            );
        }
    }
    crate::dlog!("native_mesh: npc rd {r:#x}: {line}");
}

/// Per component of `ped`: (LOW, MID, HD) LOD0 vertex counts (0 when the slot is empty).
pub fn ped_component_lod_verts(ped: &Ped<'_>) -> Vec<(u32, u32, u32)> {
    let dh = ped_draw_handler(ped);
    let Some(&r) = render_data_ptrs(dh).first() else { return Vec::new() };
    let cnt = (unsafe { rd::<u32>(r + nm::RD_COMP_COUNT) } as usize).min(MAX_PED_COMPONENTS);
    let entries = unsafe { rd::<usize>(r + nm::RD_COMP_ENTRIES) };
    if !plausible(entries) || !nm_is_readable(entries, cnt.max(1) * nm::COMP_ENTRY_STRIDE) {
        return Vec::new();
    }
    let v = |d: usize| if plausible(d) { crate::native_vehicle::drawable_lod0_verts(d) } else { 0 };
    (0..cnt)
        .map(|i| {
            let e = entries + i * nm::COMP_ENTRY_STRIDE;
            unsafe { (v(rd::<usize>(e + nm::COMP_DRW_LOW)), v(rd::<usize>(e + nm::COMP_DRW_MID)), v(rd::<usize>(e + nm::COMP_DRW_HD))) }
        })
        .collect()
}

/// Texture views this generation bound into game shaders (fixed capacity, lock-free).
pub struct ViewSet([core::sync::atomic::AtomicUsize; 256]);

impl ViewSet {
    pub const fn new() -> Self {
        Self([const { core::sync::atomic::AtomicUsize::new(0) }; 256])
    }
    pub fn contains(&self, v: usize) -> bool {
        v != 0 && self.0.iter().any(|a| a.load(core::sync::atomic::Ordering::Relaxed) == v)
    }
    pub fn add(&self, v: usize) {
        if v == 0 || self.contains(v) {
            return;
        }
        for a in &self.0 {
            if a.compare_exchange(0, v, core::sync::atomic::Ordering::Relaxed, core::sync::atomic::Ordering::Relaxed).is_ok() {
                return;
            }
        }
    }
}

pub static OUR_VIEWS: ViewSet = ViewSet::new();

/// One line per shader of `sg`: its texture samplers (name hash) and the view each holds,
/// marking ours.
pub fn describe_shader_group(sg: usize) -> alloc::string::String {
    let mut out = alloc::string::String::new();
    let (Some(arr), Some(cnt)) = (rd_chk::<usize>(sg + nm::SG_SHADERS), rd_chk::<u16>(sg + nm::SG_COUNT)) else { return out };
    for si in 0..(cnt as usize).min(16) {
        let Some(sh) = rd_chk::<usize>(arr + si * 8) else { continue };
        let Some(tpl) = rd_chk::<usize>(sh + nm::SHADER_TEMPLATE) else { continue };
        let (Some(eff), Some(data)) = (rd_chk::<usize>(tpl), rd_chk::<usize>(sh + nm::SHADER_DATA)) else { continue };
        let (Some(n), Some(locals)) = (rd_chk::<u8>(eff + nm::EFFECT_LOCAL_COUNT), rd_chk::<usize>(eff + nm::EFFECT_LOCALS)) else { continue };
        let n = (n as usize).min(24);
        if !nm_is_readable(locals, n.max(1) * 16) || !nm_is_readable(data, 0x10) {
            continue;
        }
        let _ = core::fmt::Write::write_fmt(&mut out, format_args!("[sh{si} eff {eff:#x}:"));
        for li in 0..n {
            let lp = locals + li * 16;
            let (name, ty) = unsafe { (rd::<u32>(lp), rd::<u8>(lp + 12)) };
            if ty != 0 {
                continue;
            }
            let slot = unsafe { rd::<u16>(lp + 8) };
            let view = instance_get_texture_view(data, slot);
            let ours = if OUR_VIEWS.contains(view) { "*" } else { "" };
            let _ = core::fmt::Write::write_fmt(&mut out, format_args!(" {name:08x}{ours}"));
        }
        out.push_str("] ");
    }
    out
}

/// The colour sampler of ped shaders that have no `DiffuseTex`.
pub const HASH_ALT_DIFFUSE: u32 = 0x0149_D3C3;

/// Reads a `T` at `addr` only if that memory is committed and readable.
struct MeshLog { rows: Vec<((usize, bool), Vec<String>)>, until: u64, last: u64, changes: u32 }
static MESH_LOG: viper_rt::sys::Mutex<MeshLog> = viper_rt::sys::Mutex::new(MeshLog { rows: Vec::new(), until: 0, last: 0, changes: 0 });

/// Log only: one line per object behind the first geometry of `drw`.
fn mesh_rows(drw: usize) -> Vec<String> {
    let mut out = Vec::new();
    let walk = || -> Option<usize> {
        let lod = rd_chk::<usize>(drw + nm::DRAWABLE_LODS)?;
        let model = rd_chk::<usize>(rd_chk::<usize>(lod + nm::LOD_MODELS)?)?;
        rd_chk::<usize>(rd_chk::<usize>(model + nm::MODEL_GEOMS)?)
    };
    let Some(geom) = walk() else {
        out.push(String::from("the path to the geometry is gone"));
        return out;
    };
    match rd_chk::<[usize; 16]>(geom) {
        Some(q) => out.push(alloc::format!("geom {geom:x} {q:x?}")),
        None => { out.push(alloc::format!("geom {geom:x} unreadable")); return out; }
    }
    let md = rd_chk::<usize>(geom + nm::GEOM_MESHLET).unwrap_or(0);
    if let Some(q) = rd_chk::<[usize; 6]>(md) { out.push(alloc::format!("meshlets {md:x} {q:x?}")); }
    for (name, obj) in [
        ("vb", rd_chk::<usize>(geom + nm::GEOM_VB).unwrap_or(0)),
        ("ib", rd_chk::<usize>(geom + nm::GEOM_IB).unwrap_or(0)),
        ("preskin", rd_chk::<usize>(geom + nm::GEOM_PRESKIN).unwrap_or(0)),
        ("mdbuf", rd_chk::<usize>(md + nm::MD_BUFFER).unwrap_or(0)),
    ] {
        if obj == 0 { out.push(alloc::format!("{name} none")); continue; }
        let Some(q) = rd_chk::<[usize; 12]>(obj) else { out.push(alloc::format!("{name} {obj:x} UNREADABLE")); continue; };
        let gpu = q[nm::SGA_BUF_GPU_ADDR / 8];
        let view = q[nm::SGA_BUF_VIEW / 8];
        let v = rd_chk::<[usize; 4]>(view);
        let rec = v.and_then(|v| rd_chk::<[u32; 8]>(v[3]));
        let len = (q[1] as u32 as usize).saturating_mul((q[1] >> 32) as u16 as usize);
        let ends = |a: usize| -> &'static str {
            if !plausible(a) { "not a CPU address" }
            else if !nm_is_readable(a, 16) { "START UNREADABLE" }
            else if len > 16 && !nm_is_readable(a + len - 16, 16) { "END UNREADABLE" }
            else { "ok" }
        };
        out.push(alloc::format!("{name} {obj:x} {q:x?} len={len} mem={} view={v:x?} rec={rec:x?}", ends(gpu)));
    }
    out
}

fn rd_chk<T: Copy>(addr: usize) -> Option<T> {
    (plausible(addr) && nm_is_readable(addr, core::mem::size_of::<T>()))
        .then(|| unsafe { rd::<T>(addr) })
}

/// Address of component `comp`'s entry in each of `ped`'s render data (main and render copies).
pub fn ped_entry_addrs(ped: &Ped<'_>, comp: usize) -> Vec<usize> {
    let dh = ped_draw_handler(ped);
    render_data_ptrs(dh)
        .into_iter()
        .filter_map(|r| {
            let cnt = rd_chk::<u32>(r + nm::RD_COMP_COUNT)? as usize;
            let entries = rd_chk::<usize>(r + nm::RD_COMP_ENTRIES)?;
            let e = entries + comp * nm::COMP_ENTRY_STRIDE;
            (comp < cnt.min(MAX_PED_COMPONENTS) && nm_is_readable(e, nm::COMP_ENTRY_STRIDE))
                .then_some(e)
        })
        .collect()
}

/// Whether `shader` and the template/effect it points at are readable.
fn shader_readable(sh: usize) -> bool {
    let Some(tpl) = rd_chk::<usize>(sh + nm::SHADER_TEMPLATE) else { return false };
    let Some(eff) = rd_chk::<usize>(tpl) else { return false };
    nm_is_readable(eff, 0x100)
}

/// Index of the first shader in `sg` that has a `DiffuseTex` sampler.
pub fn sg_diffuse_shader(sg: usize) -> Option<u16> {
    let arr = rd_chk::<usize>(sg + nm::SG_SHADERS)?;
    let cnt = (rd_chk::<u16>(sg + nm::SG_COUNT)? as usize).min(MAX_GROUP_SHADERS);
    if cnt == 0 || !nm_is_readable(arr, cnt * 8) {
        return None;
    }
    (0..cnt)
        .find(|&i| {
            let sh = unsafe { rd::<usize>(arr + i * 8) };
            shader_readable(sh) && shader_var_slot(sh, nm::HASH_DIFFUSE_TEX, VAR_TYPE_TEXTURE).is_some()
        })
        .map(|i| i as u16)
}

/// The HD shader groups (with a `DiffuseTex` shader) of `ped`'s components other than `skip`.
pub fn ped_spare_diffuse_groups(ped: &Ped<'_>, skip: &[usize]) -> Vec<(usize, u16)> {
    let mut out: Vec<(usize, u16)> = Vec::new();
    let dh = ped_draw_handler(ped);
    let Some(&r) = render_data_ptrs(dh).first() else { return out };
    let Some(cnt) = rd_chk::<u32>(r + nm::RD_COMP_COUNT) else { return out };
    let cnt = (cnt as usize).min(MAX_PED_COMPONENTS);
    let Some(entries) = rd_chk::<usize>(r + nm::RD_COMP_ENTRIES) else { return out };
    for i in 0..cnt {
        if skip.contains(&i) {
            continue;
        }
        let Some(sg) = rd_chk::<usize>(entries + i * nm::COMP_ENTRY_STRIDE + nm::COMP_SG_HD) else { continue };
        if let Some(idx) = sg_diffuse_shader(sg) {
            if !out.iter().any(|(s, _)| *s == sg) {
                out.push((sg, idx));
            }
        }
    }
    out
}

/// As [`ped_spare_diffuse_groups`], with the vertex channel mask of each group's HD drawable.
/// Every shader group the ped's components currently draw with: each entry's HD group and its
/// drawable's own group (`drawable + 0x10`). Cheap enough to call every frame.
pub fn ped_live_shader_groups(ped: &Ped<'_>) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    let dh = ped_draw_handler(ped);
    for r in render_data_ptrs(dh) {
        let Some(cnt) = rd_chk::<u32>(r + nm::RD_COMP_COUNT) else { continue };
        let Some(entries) = rd_chk::<usize>(r + nm::RD_COMP_ENTRIES) else { continue };
        let cnt = (cnt as usize).min(MAX_PED_COMPONENTS);
        // One check for the whole entry array instead of one per field (runs every frame).
        if cnt == 0 || !plausible(entries) || !nm_is_readable(entries, cnt * nm::COMP_ENTRY_STRIDE) {
            continue;
        }
        for i in 0..cnt {
            let e = entries + i * nm::COMP_ENTRY_STRIDE;
            let sg = unsafe { rd::<usize>(e + nm::COMP_SG_HD) };
            if sg != 0 {
                out.push(sg);
            }
            let d = unsafe { rd::<usize>(e + 0x30) };
            if d != 0 {
                if let Some(sg) = rd_chk::<usize>(d + 0x10) {
                    out.push(sg);
                }
            }
        }
    }
    out
}

pub fn ped_spare_diffuse_groups_masked(ped: &Ped<'_>, skip: &[usize]) -> Vec<(usize, u16, u64)> {
    let mut out: Vec<(usize, u16, u64)> = Vec::new();
    let dh = ped_draw_handler(ped);
    let Some(&r) = render_data_ptrs(dh).first() else { return out };
    let Some(cnt) = rd_chk::<u32>(r + nm::RD_COMP_COUNT) else { return out };
    let cnt = (cnt as usize).min(MAX_PED_COMPONENTS);
    let Some(entries) = rd_chk::<usize>(r + nm::RD_COMP_ENTRIES) else { return out };
    for i in 0..cnt {
        if skip.contains(&i) {
            continue;
        }
        let e = entries + i * nm::COMP_ENTRY_STRIDE;
        let (Some(sg), Some(d)) = (rd_chk::<usize>(e + nm::COMP_SG_HD), rd_chk::<usize>(e + 0x30)) else { continue };
        if let Some(idx) = sg_diffuse_shader(sg) {
            let mask = crate::native_vehicle::drawable_attr_mask(d);
            if mask != 0 && !out.iter().any(|(s, _, _)| *s == sg) {
                out.push((sg, idx, mask));
            }
        }
        let _ = i;
    }
    out
}

/// Shader index used by the first LOD0 geometry of `drw`.
pub fn drawable_first_shader_index(drw: usize) -> Option<u16> {
    let lod0 = rd_chk::<usize>(drw + nm::DRAWABLE_LODS)?;
    let models = rd_chk::<usize>(lod0 + nm::LOD_MODELS)?;
    let m = rd_chk::<usize>(models)?;
    let arr = rd_chk::<usize>(m + nm::MODEL_SHADER_IDX)?;
    rd_chk::<u16>(arr)
}

/// The effect (`grcEffect*`) of shader `idx` in group `sg` (0 if unreadable).
pub fn sg_shader_effect(sg: usize, idx: u16) -> usize {
    let Some(arr) = rd_chk::<usize>(sg + nm::SG_SHADERS) else { return 0 };
    let Some(sh) = rd_chk::<usize>(arr + idx as usize * 8) else { return 0 };
    let Some(tpl) = rd_chk::<usize>(sh + nm::SHADER_TEMPLATE) else { return 0 };
    rd_chk::<usize>(tpl).unwrap_or(0)
}

/// Points every LOD0 geometry of `drw` at shader `idx`; returns (shader index array entry, old).
pub fn set_all_geometry_shaders(drw: usize, idx: u16) -> Vec<(usize, u16)> {
    let mut out = Vec::new();
    let Some(lod0) = rd_chk::<usize>(drw + nm::DRAWABLE_LODS) else { return out };
    let Some(models) = rd_chk::<usize>(lod0 + nm::LOD_MODELS) else { return out };
    let Some(mcnt) = rd_chk::<u16>(lod0 + nm::LOD_COUNT) else { return out };
    for mi in 0..(mcnt as usize).min(8) {
        let Some(m) = rd_chk::<usize>(models + mi * 8) else { continue };
        let Some(arr) = rd_chk::<usize>(m + nm::MODEL_SHADER_IDX) else { continue };
        let Some(gc) = rd_chk::<u16>(m + nm::MODEL_GEOM_COUNT) else { continue };
        let gc = (gc as usize).min(32);
        if gc == 0 || !nm_is_readable(arr, gc * 2) {
            continue;
        }
        for gi in 0..gc {
            let a = arr + gi * 2;
            let old = unsafe { rd::<u16>(a) };
            out.push((a, old));
            unsafe { wr::<u16>(a, idx) };
        }
    }
    out
}

// Secondary motion in bind space. The original packed positions are immutable.
// Keep the roots fixed and interpolate three damped links along each lock.
// Rider corrections live entirely on the two private player buffers.
// Blend torso and belt influences together over a longer section of the back.
struct RiderWeights {
    offset:usize, stride:usize, index_offset:usize, last:bool,
    foot:Vec<([u8;4],[u32;4])>, bike:Vec<([u8;4],[u32;4])>
}
fn ease(x:f32)->f32 {let t=x.clamp(0.,1.);t*t*(3.-2.*t)}
impl RiderWeights {
    fn new(b:&BuiltSoaVb,order:&[u32],a:&GlbAsset,map:&[u16],tpl:&SoaTemplate)->Option<Self>{
        let stride=tpl.strides[20] as usize;
        if !matches!(stride,4|16)||tpl.strides[16]!=4||tpl.formats[16]!=28||map.len()<4{return None;}
        let waist=|i:usize|{
            let p=a.positions[i];
            (2285..5006).contains(&i) && p[0].abs()<0.195 && (0.93..1.31).contains(&p[1])
            && a.weights[i].iter().zip(a.joints[i].iter()).all(|(&w,&j)|w<0.001||j<4)
        };
        let start=order.iter().position(|&i|waist(i as usize))?;
        let end=order.iter().rposition(|&i|waist(i as usize))?+1;
        let offset=b.channel_offsets[16] as usize+4*start;
        let index_offset=b.channel_offsets[20] as usize+stride*start;
        if b.channel_offsets[16]<128||b.channel_offsets[20]<128||map[..4].iter().any(|&x|x>=256){return None;}
        let mut foot=Vec::new();let mut bike=Vec::new();let mut count=0;
        for (k,&id) in order[start..end].iter().enumerate(){
            let i=id as usize;
            let w:[u8;4]=b.bytes.get(offset+4*k..offset+4*k+4)?.try_into().ok()?;
            let mut idx=[0u32;4];
            for j in 0..4{
                let off=index_offset+k*stride+j*stride/4;
                idx[j]=if stride==4{*b.bytes.get(off)? as u32}else{u32::from_le_bytes(b.bytes.get(off..off+4)?.try_into().ok()?)};
            }
            foot.push((w,idx));
            if !waist(i){bike.push((w,idx));continue;}
            let y=a.positions[i][1];
            let blend=0.82*ease((y-0.93)/0.09)*ease((1.31-y)/0.12);
            let spine=ease((y-0.94)/0.27);
            let mid=ease((y-1.03)/0.24);
            let high=ease((y-1.13)/0.26);
            let mut weights=[1.-spine,spine-mid,mid-high,high];
            for x in &mut weights{*x*=blend;}
            for (&j,&v) in a.joints[i].iter().zip(a.weights[i].iter()){if j<4{weights[j as usize]+=v*(1.-blend);}}
            let mut keys=[0usize,1,2,3];
            keys.sort_by(|&a,&b|weights[b].total_cmp(&weights[a]));
            bike.push((quantize_weights_u8(keys.map(|j|weights[j])),keys.map(|j|map[j] as u32)));
            count+=1;
        }
        crate::log!("Rider waist {count} vertices, stride {stride}");
        Some(Self{offset,stride,index_offset,last:false,foot,bike})
    }
    fn update(&mut self,cpu:usize,gpu:usize,riding:bool){
        if riding==self.last{return;}
        let data=if riding{&self.bike}else{&self.foot};
        let w=cpu+self.offset;let j=cpu+self.index_offset;
        if !nm_is_writable(w,4*data.len())||!nm_is_writable(j,self.stride*data.len()){return;}
        for (k,&(weights,indices)) in data.iter().enumerate(){
            if self.foot[k]==self.bike[k]{continue;}
            unsafe{
                if self.stride==4{wr::<[u8;4]>(j+4*k,indices.map(|x|x as u8));}
                else {wr::<[u32;4]>(j+16*k,indices);}
                wr::<[u8;4]>(w+4*k,weights);
            }
        }
        let i=gpu_refresh(gpu+self.index_offset,self.stride*data.len());
        let v=gpu_refresh(gpu+self.offset,4*data.len());
        self.last=riding;
        crate::log!("Rider waist active={riding} indices={i:x?} weights={v:x?}");
    }
}

const CHAINS:&[(i32,f32,f32,f32,f32)]=&[];
const WEIGHTS:&[u8]=&[];
struct Flex {
    owner:usize, cpu:usize, gpu:usize, off:usize, inv:[f32;3],
    rest:Vec<u64>, out:Vec<u64>, points:Vec<(usize,usize,[f32;3],[f32;3],[f32;3],bool)>,fold:f32,aim:f32,grip:f32,
    prev:[f32;8],time:u64,speed:[f32;3],x:Vec<[f32;3]>,v:Vec<[f32;3]>,frames:u32,
}
impl Flex {
    fn new(owner:usize,b:&BuiltSoaVb,order:&[u32],a:&GlbAsset,folds:&[[f32;3]],aim_offsets:&[[f32;3]],relaxed:&[[f32;3]],right_grip:&[bool],_map:&[u16],_tpl:&SoaTemplate)->Option<Self>{
        if a.positions.len()*8!=WEIGHTS.len() || order.len()!=b.vert_count as usize || b.channel_offsets[0]<128{return None;}
        let mut points=Vec::new();
        for (k,&id) in order.iter().enumerate(){
            let i=id as usize*8;
            let offset=*folds.get(id as usize)?;
            let aim=*aim_offsets.get(id as usize)?;
            if *WEIGHTS.get(i)?!=255 || offset!=[0.;3] || aim!=[0.;3] {points.push((k,i,offset,aim,relaxed[id as usize],right_grip[id as usize]));}
        }
        let start=points.first()?.0;
        let end=points.last()?.0+1;
        let off=b.channel_offsets[0] as usize+start*8;
        let rest:Vec<u64>=b.bytes.get(off..off+(end-start)*8)?.chunks_exact(8).map(|x|u64::from_le_bytes(x.try_into().unwrap())).collect();
        let mut inv=[0.;3];
        for i in 0..3 {inv[i]=1./f32::from_le_bytes(b.bytes[112+4*i..116+4*i].try_into().ok()?);if !inv[i].is_finite(){return None;}}
        let cpu=rd_chk::<usize>(owner+nm::SGA_BUF_CPU_PTR)?;
        let gpu=rd_chk::<usize>(owner+nm::SGA_BUF_GPU_ADDR)?;
        if !plausible(cpu)||!plausible(gpu)||!nm_is_writable(cpu+off,rest.len()*8){return None;}
        for z in &mut points{z.0-=start;}
        if cpu!=gpu {crate::log!("Muspo stock: separate CPU/GPU addresses; skipping live deformations");return None;}
        crate::log!("Muspo stock: private same-address vertex stream, write tracking");
        crate::log!("Muspo springs vertices={} range={} links={}",points.len(),rest.len(),CHAINS.len());
        Some(Self{owner,cpu,gpu,off,inv,out:rest.clone(),rest,points,fold:0.,aim:0.,grip:0.,prev:[0.;8],time:0,speed:[0.;3],x:alloc::vec![[0.;3];CHAINS.len()],v:alloc::vec![[0.;3];CHAINS.len()],frames:0})
    }
    fn step(&mut self,now:u64,p:[f32;8],bike:bool,armed:bool,aiming:bool){
        let ms=now.saturating_sub(self.time);
        if ms<25 || !p.iter().all(|z|z.is_finite()){return;}
        let old=self.prev;self.prev=p;self.time=now;
        let d=[p[0]-old[0],p[1]-old[1],p[2]-old[2]];
        if ms>180 || d.iter().any(|z|z.abs()>1.8){
            self.speed=[0.;3];self.v.fill([0.;3]);self.x.fill([0.;3]);return;
        }
        let dt=ms as f32*0.001;
        let vel=[(d[0]*p[4]-d[1]*p[3])/dt,(d[0]*p[3]+d[1]*p[4])/dt,d[2]/dt];
        let accel=|i:usize|((vel[i]-self.speed[i])/dt).clamp(-12.,12.);
        let turn=((p[3]*old[4]-p[4]*old[3])/dt).clamp(-4.,4.);
        let head=|i:usize|((p[i]-old[i])/dt).clamp(-1.,1.);
        let steps=(ms+6)/7;let h=dt/steps as f32;
        let pace=(vel[0].abs()+vel[1].abs()).min(6.);
        let drive=[-accel(2)-8.*head(7),accel(1)+6.*head(6),accel(0)-turn*5.+8.*head(5)];
        // Smooth periodic rest motion shared by both render sections.
        let wave=|period:u64|{let t=(now%period) as f32*2./period as f32-1.;4.*t*(1.-t.abs())};
        let sway=wave(2470);
        let bob=wave(1310);
        self.speed=vel;
        for _ in 0..steps {
            for (i,&(parent,stiff,drag,gravity,length)) in CHAINS.iter().enumerate(){
                let wing=i>=74;
                let tail=(3..14).contains(&i);
                let ear=(14..20).contains(&i);
                let w=if tail{18.}else{11.+stiff.clamp(0.,5.)*1.3};
                let damp=0.68+drag.clamp(0.,1.)*0.87;
                let length=length.clamp(0.015,0.27);
                for j in 0..3 {
                    let parent_x=if parent<0{0.}else{self.x[parent as usize][j]};
                    let force=drive[j]-if j==0 {gravity*9.81}else{0.};
                    let bias=if tail{[0.042*bob+0.019*pace,0.018*pace,0.16*sway][j]}
                      else if wing{[0.12*bob,0.045*sway,0.03*bob][j]}
                      else if ear{[0.035*bob,0.08*sway,0.093*bob][j]}
                      else{[0.085*bob,0.04*sway,0.07*sway][j]};
                    let gain=if tail{0.022}else if wing{0.042}else if ear{0.052}else{0.063};
                    let goal=parent_x*0.91+(bias+force*gain/(1.+0.055*stiff.min(5.))).clamp(-0.43,0.43)*length;
                    let v=self.v[i][j]+h*(w*w*(goal-self.x[i][j])-damp*w*self.v[i][j]);
                    self.v[i][j]=v;self.x[i][j]=(self.x[i][j]+v*h).clamp(-0.24,0.24);
                }
            }
        }
        self.out.copy_from_slice(&self.rest);
        let target=if armed || bike {1.0}else{0.0};
        self.fold+=(target-self.fold).clamp(-dt*3.5,dt*5.0);
        let mix=self.fold*self.fold*(3.-2.*self.fold);
        let target=if aiming {1.0}else{0.0};
        self.aim+=(target-self.aim).clamp(-dt*6.,dt*8.);
        let blend=self.aim*self.aim*(3.-2.*self.aim);
        let carry=1.0; // right hand always on the game's hand pivot (phone, props, weapons)
        self.grip+=(carry-self.grip).clamp(-dt*6.,dt*8.);
        let grip=self.grip*self.grip*(3.-2.*self.grip);
        for &(k,idx,fold,correction,idle,right) in &self.points{
            let wrist=if right {grip}else{blend};
            let r=self.rest[k];let mut q=[(r>>8)&0xffffff, (r&255)|((r>>24)&0xffff00),r>>48];
            for i in 0..3{
                let mut delta=0.;
                for j in 0..4{
                    let node=WEIGHTS[idx+j] as usize;if node==255{break;}
                    delta+=self.x[node][i]*(WEIGHTS[idx+j+4] as f32/255.);
                }
                let limit=[0.14,0.20,0.25][i];
                let gain=if bike{0.4}else{1.};
                let z=(delta.clamp(-limit,limit)*gain+mix*(fold[i]-idle[i])+wrist*correction[i]-0.70*(1.-mix)*idle[i])*self.inv[i];
                q[i]=(q[i] as i64+(z+if z<0.{-0.5}else{0.5}) as i64).clamp(0,if i==2{65535}else{16777215}) as u64;
            }
            self.out[k]=(q[0]<<8)|(q[1]&255)|((q[1]&0xffff00)<<24)|(q[2]<<48);
        }
        let len=self.out.len()*8;
        if rd_chk::<usize>(self.owner+nm::SGA_BUF_CPU_PTR)!=Some(self.cpu)||rd_chk::<usize>(self.owner+nm::SGA_BUF_GPU_ADDR)!=Some(self.gpu)||!nm_is_writable(self.cpu+self.off,len){return;}
        unsafe{core::ptr::copy_nonoverlapping(self.out.as_ptr() as *const u8,(self.cpu+self.off) as *mut u8,len);}
        let result=gpu_refresh(self.gpu+self.off,len);
        self.frames+=1;
        if self.frames==60||self.frames%300==0{crate::log!("Muspo spring frame {} armed={} fold={} aim={} grip={} upload={:x?} tail={:?} ear={:?}",self.frames,armed,mix,blend,grip,result,self.x[13],self.x[16]);}
    }
}

impl NativePedMeshSwap {
    pub fn tick_flex(&mut self,ped:&Ped<'_>,now:u64,aiming:bool){
        if !self.is_live()||self.render_data_moved(){return;}
        shoulder_diag(ped,now);
        neck_diag(ped,now);
        let (Ok(p),Ok([r,f,_]))=(ped.position(),ped.entity().basis())else{return};
        let head=ped.head_position().unwrap_or(p)-p;
        let state=[p.x,p.y,p.z,f.x,f.y,head.x*r.x+head.y*r.y,head.x*f.x+head.y*f.y,head.z];
        let bike=ped.vehicle().ok().flatten().and_then(|v|v.wheel_count().ok())==Some(2);
        let armed=ped.is_armed().unwrap_or(false);
        for part in &mut self.parts{if let Some(flex)=part.flex.as_mut(){flex.step(now,state,bike,armed,armed && aiming);}}
        self.tick_springs(ped,now);
        self.tick_fold(ped,now);
    }

    /// First person: see HeadFold.
    fn tick_fold(&mut self,ped:&Ped<'_>,now:u64){
        let Some(cam)=*CAMERA_NOW.lock() else{return};
        let (Ok(head),Ok([r,f,u]))=(ped.head_position(),ped.entity().basis())else{return};
        let skel=ped_skeleton(ped);
        let Some(view)=(unsafe{crate::facial::SkeletonBufferView::from_skeleton(skel)})else{return};
        let e:SprM3=[[r.x,f.x,u.x],[r.y,f.y,u.y],[r.z,f.z,u.z]];
        for part in &mut self.parts{
            if let Some(x)=part.fold.as_mut(){x.step(skel,&view,&e,[head.x,head.y,head.z],cam,part.springs.as_mut(),now);}
        }
    }
}

pub static NATIVE_HEAD_FOLD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_HEAD_FOLD_M: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3e75_c28f);
pub static CAMERA_NOW: viper_rt::sys::Mutex<Option<[f32; 3]>> = viper_rt::sys::Mutex::new(None);

// headfold pure begin
/// How close around the camera everything but the arms goes too (metres).
const FOLD_BALL: f32 = 0.20;

/// Distance of `p` from the line between `a` and `b`.
fn fold_dist(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> f32 {
    let (d, v) = (spr_sub(b, a), spr_sub(p, a));
    let l = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let t = if l > 1e-9 { ((v[0] * d[0] + v[1] * d[1] + v[2] * d[2]) / l).clamp(0.0, 1.0) } else { 0.0 };
    spr_len(spr_sub(v, spr_mul(d, t)))
}

/// Whether the camera is in the head. The picture shown is a frame old, so at speed the head has moved on: its way since the last look counts.
#[derive(Clone, Copy, Default)]
struct FoldGate {
    on: bool,
    near: u8,
    out_since: u64,
    head: Option<[f32; 3]>,
}
impl FoldGate {
    /// The distance used, and whether the head is to be away now.
    fn look(&mut self, cam: [f32; 3], head: [f32; 3], limit: f32, now: u64) -> (f32, bool) {
        // a jump of more than 6 m in one look is a teleport or another character
        let was = self.head.filter(|h| spr_len(spr_sub(*h, head)) < 6.0).unwrap_or(head);
        self.head = Some(head);
        let d = fold_dist(cam, was, head);
        if !d.is_finite() {
            return (d, self.on);
        }
        if !self.on {
            self.near = if d < limit { self.near + 1 } else { 0 };
            self.on = self.near >= 2;
            self.out_since = 0;
        } else if d < limit * 1.7 {
            self.out_since = 0;
        } else if self.out_since == 0 {
            self.out_since = now.max(1);
        } else if now.saturating_sub(self.out_since) >= 150 {
            *self = FoldGate { head: self.head, ..Default::default() };
        }
        (d, self.on)
    }
}

/// Whether a point goes: mostly on head and neck, or close to one of the camera's places.
fn fold_takes(p: [f32; 3], head: bool, eyes: &[[f32; 3]]) -> bool {
    head || eyes.iter().any(|e| spr_len(spr_sub(p, *e)) < FOLD_BALL)
}
// headfold pure end

struct FoldPoint {
    k: u32,
    at: [f32; 3],
    rest: u64,
    head: bool,
    gone: bool,
}

struct HeadFold {
    owner: usize,
    cpu: usize,
    gpu: usize,
    ch0: usize,
    comp: usize,
    lo: [f32; 3],
    sc: [f32; 3],
    pts: Vec<FoldPoint>,
    skel: usize,
    /// head and chest: bone, resting place and turn
    bones: Vec<(usize, [f32; 3], [f32; 4])>,
    to: u64,
    gate: FoldGate,
    looks: u32,
    lines: u32,
    seen: (f32, f32),
    notes: u32,
    note_at: u64,
}

impl HeadFold {
    fn new(owner: usize, b: &BuiltSoaVb, order: &[u32], a: &GlbAsset, comp: usize) -> Option<Self> {
        let ch0 = b.channel_offsets[0] as usize;
        let n = b.vert_count as usize;
        if ch0 == 0 || order.len() < n || b.bytes.len() < ch0 + n * 8 {
            return None;
        }
        let hf = |i: usize| f32::from_le_bytes(b.bytes[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
        let (lo, sc) = ([hf(24), hf(25), hf(26)], [hf(28), hf(29), hf(30)]);
        if !lo.iter().chain(&sc).all(|x| x.is_finite()) || sc.iter().any(|x| *x <= 0.0) {
            return None;
        }
        let kind: Vec<u8> = a.joint_names.iter().map(|j| {
            let j = j.to_ascii_lowercase();
            if j == "head" || j.starts_with("neck") { 1 } else if ["arm", "hand", "finger"].iter().any(|x| j.contains(x)) { 2 } else { 0 }
        }).collect();
        let mut pts = Vec::new();
        for k in 0..n {
            let id = order[k] as usize;
            let (Some(j), Some(w)) = (a.joints.get(id), a.weights.get(id)) else { continue };
            let share = |t: u8| (0..4).filter(|&s| kind.get(j[s] as usize) == Some(&t)).map(|s| w[s]).sum::<f32>();
            let all: f32 = w.iter().sum();
            if !(all > 0.0) {
                continue;
            }
            let (head, arm) = (share(1) / all > 0.5, share(2) / all >= 0.3);
            if !head && arm {
                continue;
            }
            let o = ch0 + k * 8;
            let rest = u64::from_le_bytes(b.bytes[o..o + 8].try_into().unwrap_or([0; 8]));
            let q = spr_unpack(rest);
            pts.push(FoldPoint { k: k as u32, at: [lo[2] + q[2] as f32 * sc[2], lo[1] + q[1] as f32 * sc[1], lo[0] + q[0] as f32 * sc[0]], rest, head, gone: false });
        }
        let heads = pts.iter().filter(|p| p.head).count();
        if heads == 0 {
            return None;
        }
        let cpu = rd_chk::<usize>(owner + nm::SGA_BUF_CPU_PTR)?;
        let gpu = rd_chk::<usize>(owner + nm::SGA_BUF_GPU_ADDR)?;
        if !plausible(cpu) || cpu != gpu || !nm_is_writable(cpu + ch0, n * 8) {
            return None;
        }
        crate::log!("first person comp[{comp}]: {heads} points on head and neck go while the camera is inside the head (native_first_person)");
        Some(Self { owner, cpu, gpu, ch0, comp, lo, sc, pts, skel: 0, bones: Vec::new(), to: 0, gate: FoldGate::default(), looks: 0, lines: 0, seen: (0.0, 0.0), notes: 0, note_at: 0 })
    }

    fn ready(&mut self, skel: usize) -> bool {
        if self.skel == skel {
            return !self.bones.is_empty();
        }
        self.skel = skel;
        self.bones.clear();
        let (p, r) = (crate::bone_rig::bind_object_positions(skel), crate::bone_rig::bind_object_rotations(skel));
        for name in ["Head", "Spine3"] {
            let b = skeleton_bone_index(skel, weight_bone(name)).map(|b| b as usize);
            match b.and_then(|b| Some((b, p.get(b).copied().flatten()?, r.get(b).copied().flatten()?))) {
                Some(x) => self.bones.push(x),
                None if name == "Head" => {
                    crate::log!("first person comp[{}]: no head bone in skeleton {skel:#x}; the head stays", self.comp);
                    return false;
                }
                None => {}
            }
        }
        // the joint in the stream's own numbers (axes: see SpringSim::new)
        let h = self.bones[0].1;
        let at = [h[2], h[1], h[0]];
        let max = [16_777_215.0f32, 16_777_215.0, 65_535.0];
        let mut q = [0u64; 3];
        for i in 0..3 {
            q[i] = ((at[i] - self.lo[i]) / self.sc[i] + 0.5).clamp(0.0, max[i]) as u64;
        }
        self.to = spr_pack(q);
        true
    }

    /// The camera's place in the resting body, as seen from head and chest.
    fn eyes(&self, view: &crate::facial::SkeletonBufferView, e: &SprM3, from_head: [f32; 3]) -> Vec<[f32; 3]> {
        let d = [0, 1, 2].map(|i| e[0][i] * from_head[0] + e[1][i] * from_head[1] + e[2][i] * from_head[2]);
        let read = |b: usize| view.bone_to_slot(b).and_then(|s| view.read_object(s)).filter(|o| o.trans.iter().take(3).chain(&o.rot).all(|x| x.is_finite()));
        let Some(h) = read(self.bones[0].0) else { return Vec::new() };
        let cam = [h.trans[0] + d[0], h.trans[1] + d[1], h.trans[2] + d[2]];
        self.bones.iter().filter_map(|&(b, p, r)| {
            let o = read(b)?;
            let q = spr_qnorm(crate::facial::quat_mul(o.rot, [-r[0], -r[1], -r[2], r[3]]));
            let m = spr_quat_mat(q);
            let v = [cam[0] - o.trans[0], cam[1] - o.trans[1], cam[2] - o.trans[2]];
            Some(spr_add(p, [0, 1, 2].map(|i| m[0][i] * v[0] + m[1][i] * v[1] + m[2][i] * v[2])))
        }).collect()
    }

    fn step(&mut self, skel: usize, view: &crate::facial::SkeletonBufferView, e: &SprM3, head: [f32; 3], cam: [f32; 3], sp: Option<&mut SpringSim>, now: u64) {
        use core::sync::atomic::Ordering::Relaxed;
        let was = self.gate.on;
        let (d, on) = if NATIVE_HEAD_FOLD.load(Relaxed) && self.ready(skel) {
            self.gate.look(cam, head, f32::from_bits(NATIVE_HEAD_FOLD_M.load(Relaxed)), now)
        } else {
            self.gate = FoldGate::default();
            (0.0, false)
        };
        if !on && !was {
            // says where the camera is: once at the start, and when it is close but not close enough
            let near = d < 0.7;
            if self.notes == 0 && d < 1000.0 || near && self.notes < 9 && now >= self.note_at {
                self.notes += 1;
                self.note_at = now + 5000;
                crate::log!("first person comp[{}]: camera {d:.3} m from the head bone, the head stays (goes under {:.2} m)", self.comp, f32::from_bits(NATIVE_HEAD_FOLD_M.load(Relaxed)));
            }
            return;
        }
        if on {
            self.seen = if was { (self.seen.0.min(d), self.seen.1.max(d)) } else { (d, d) };
            self.looks = if was { self.looks.wrapping_add(1) } else { 0 };
            if self.looks % 10 != 0 {
                return;
            }
            let eyes = self.eyes(view, e, spr_sub(cam, head));
            let mut new = false;
            for p in self.pts.iter_mut().filter(|p| !p.gone) {
                p.gone = fold_takes(p.at, p.head, &eyes);
                new |= p.gone;
            }
            if new {
                self.put(sp);
            }
            if !was && self.lines < 12 {
                self.lines += 1;
                let h = self.bones[0].1;
                crate::log!("first person comp[{}]: camera {d:.3} m from the head bone, {:?} from its joint at rest: {} points away", self.comp, eyes.first().map(|x| spr_sub(*x, h).map(|v| (v * 1000.0) as i32)), self.pts.iter().filter(|p| p.gone).count());
            }
        } else {
            let back: Vec<usize> = (0..self.pts.len()).filter(|&i| self.pts[i].gone).collect();
            for &i in &back {
                self.pts[i].gone = false;
            }
            self.restore(&back, sp);
            if self.lines <= 12 {
                crate::log!("first person comp[{}]: head back on, the camera was {:.3} to {:.3} m from the head bone", self.comp, self.seen.0, self.seen.1);
            }
        }
    }

    fn ours(&self) -> bool {
        rd_chk::<usize>(self.owner + nm::SGA_BUF_CPU_PTR) == Some(self.cpu)
            && rd_chk::<usize>(self.owner + nm::SGA_BUF_GPU_ADDR) == Some(self.gpu)
            && self.pts.last().is_some_and(|p| nm_is_writable(self.cpu + self.ch0, (p.k as usize + 1) * 8))
    }

    /// Which part of the stream the springs rewrite (first point, end): those points go through them.
    fn range(&self, sp: &Option<&mut SpringSim>) -> (u32, u32) {
        sp.as_ref().filter(|s| s.owner == self.owner && s.off >= self.ch0).map_or((0, 0), |s| {
            let a = ((s.off - self.ch0) / 8) as u32;
            (a, a + s.out.len() as u32)
        })
    }

    fn put(&self, sp: Option<&mut SpringSim>) {
        if !self.ours() {
            return;
        }
        let (a, b) = self.range(&sp);
        for p in self.pts.iter().filter(|p| p.gone && !(a..b).contains(&p.k)) {
            // SAFETY: inside our own vertex stream, checked by `ours`.
            unsafe { core::ptr::write_unaligned((self.cpu + self.ch0 + p.k as usize * 8) as *mut u64, self.to) };
        }
        if let Some(s) = sp.filter(|_| b > a) {
            s.fold = self.pts.iter().filter(|p| p.gone && (a..b).contains(&p.k)).map(|p| p.k - a).collect();
            s.fold_to = self.to;
            let _ = s.write();
        }
    }

    fn restore(&self, back: &[usize], sp: Option<&mut SpringSim>) {
        if !self.ours() {
            return;
        }
        let (a, b) = self.range(&sp);
        for p in back.iter().map(|&i| &self.pts[i]).filter(|p| !(a..b).contains(&p.k)) {
            // SAFETY: as in `put`.
            unsafe { core::ptr::write_unaligned((self.cpu + self.ch0 + p.k as usize * 8) as *mut u64, p.rest) };
        }
        if let Some(s) = sp.filter(|_| b > a) {
            s.fold.clear();
            let _ = s.write();
        }
    }
}


pub fn stage_muspo_map(g:&Game<'_>,k:usize,name:&str,bytes:Option<&[u8]>)->Option<RuntimeTexture>{
    match k {
        0=>{
            let b=bytes?;
            if b.len()!=8+4096*4096*4 || b[..8]!=[0,16,0,0,0,16,0,0] {return None;}
            let px=&b[8..];
            if !NATIVE_LINEAR_TEX.load(core::sync::atomic::Ordering::Relaxed){return g.create_texture(name,4096,4096,px).ok();}
            let mut lin=px.to_vec();
            for c in lin.chunks_exact_mut(4){for x in &mut c[..3]{*x=SRGB_TO_LINEAR[*x as usize];}}
            g.create_texture(name,4096,4096,&lin).ok()
        },
        1=>g.create_texture(name,4,4,&[128,128,255,255].repeat(16)).ok(),
        2=>g.create_texture(name,512,512,&[]).ok(),
        3=>g.create_texture(name,2048,2048,&[]).ok(),
        _=>None
    }
}

static SD_LAST: [core::sync::atomic::AtomicU32;2] = [core::sync::atomic::AtomicU32::new(0),core::sync::atomic::AtomicU32::new(0)];
static SD_T0: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SD_NEXT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SD_REST: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static SD_RUN: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static SD_HELPERS: viper_rt::sys::Mutex<Vec<[usize;3]>> = viper_rt::sys::Mutex::new(Vec::new());
fn sd_turn(view:&crate::facial::SkeletonBufferView,br:&[Option<[f32;4]>],b:usize)->Option<[f32;4]>{
    let slot=view.bone_to_slot(b)?;
    let o=view.read_object(slot)?;
    let r=br.get(b).copied().flatten()?;
    Some(crate::facial::quat_mul(o.rot,[-r[0],-r[1],-r[2],r[3]]))
}
fn sd_angle(a:[f32;4],b:[f32;4])->f32{
    let d=(a[0]*b[0]+a[1]*b[1]+a[2]*b[2]+a[3]*b[3]).abs().min(1.0);
    2.0*libm_acos(d)*57.2958
}
fn shoulder_diag(ped:&Ped<'_>,now:u64){
    use core::sync::atomic::Ordering::Relaxed;
    let Ok(p)=ped.position() else {return};
    let lx=f32::from_bits(SD_LAST[0].load(Relaxed));
    let ly=f32::from_bits(SD_LAST[1].load(Relaxed));
    let t0=SD_T0.load(Relaxed);
    SD_LAST[0].store(p.x.to_bits(),Relaxed);
    SD_LAST[1].store(p.y.to_bits(),Relaxed);
    SD_T0.store(now,Relaxed);
    if t0==0||now<=t0||now<SD_NEXT.load(Relaxed){return;}
    let dt=(now-t0) as f32/1000.0;
    let dx=p.x-lx;let dy=p.y-ly;
    let v=glb::sqrt_f32(dx*dx+dy*dy)/dt;
    let running=v>4.5;
    if running {
        if SD_RUN.load(Relaxed)>=120{return;}
    } else if v<0.3 {
        if SD_REST.load(Relaxed)>=3{return;}
    } else {return;}
    let skel=ped_skeleton(ped);
    let view=match unsafe{crate::facial::SkeletonBufferView::from_skeleton(skel)}{Some(v)=>v,None=>return};
    let br=crate::bone_rig::bind_object_rotations(skel);
    let ids=[glb::bones::SKEL_L_UPPER_ARM,glb::bones::SKEL_R_UPPER_ARM];
    let mut helpers=SD_HELPERS.lock();
    if helpers.is_empty(){
        let bp=crate::bone_rig::bind_object_positions(skel);
        for side in 0..2usize{
            let a=match skeleton_bone_index(skel,ids[side]){Some(a)=>a as usize,None=>continue};
            let pa=match bp.get(a).copied().flatten(){Some(x)=>x,None=>continue};
            for b in 0..view.total_bones(){
                let mut cur=view.parent_index(b);
                let mut d=1usize;
                let mut hit=false;
                while let Some(c)=cur {
                    if c==a {hit=true;break;}
                    if d>=3 {break;}
                    cur=view.parent_index(c);
                    d+=1;
                }
                if !hit {continue;}
                let pb=match bp.get(b).copied().flatten(){Some(x)=>x,None=>continue};
                let ex=pa[0]-pb[0];let ey=pa[1]-pb[1];let ez=pa[2]-pb[2];
                if glb::sqrt_f32(ex*ex+ey*ey+ez*ez)<0.02 {helpers.push([side,b,d]);}
            }
        }
        crate::log!("shoulder diag: helpers within 2 cm of the shoulder [side,bone,depth] {:?}",&*helpers);
    }
    let mut line=alloc::format!("shoulder diag {} v={:.1}m/s",if running{"run"}else{"rest"},v);
    for side in 0..2usize{
        let a=match skeleton_bone_index(skel,ids[side]){Some(a)=>a as usize,None=>continue};
        let ta=match sd_turn(&view,&br,a){Some(t)=>t,None=>continue};
        let swing=match view.parent_index(a).and_then(|q|sd_turn(&view,&br,q)){Some(tp)=>sd_angle(ta,tp),None=>-1.0};
        line.push_str(&alloc::format!(" | {} arm {} swing {:.0}deg:",if side==0{"L"}else{"R"},a,swing));
        for h in helpers.iter(){
            if h[0]!=side {continue;}
            if let Some(tb)=sd_turn(&view,&br,h[1]){
                line.push_str(&alloc::format!(" {}(d{},p{}) {:.0}",h[1],h[2],view.parent_index(h[1]).unwrap_or(9999),sd_angle(ta,tb)));
            }
        }
    }
    drop(helpers);
    crate::log!("{}",line);
    if running {SD_RUN.fetch_add(1,Relaxed);} else {SD_REST.fetch_add(1,Relaxed);}
    SD_NEXT.store(now+if running{250}else{2000},Relaxed);
}


// ---------------------------------------------------------------------------------------------
// Spring bones (12-18). `<stem>_springs.bin` (springs_export.py) lists spring joints in bind
// space, colliders and per-vertex spring weights. Each tick the joints follow VRM 1.0 spring-bone
// rules (verlet tail, stiffness and gravity per 1/60 s step, bone length kept, colliders push the
// tail out) in the ped's frame with world orientation: walking and driving don't trail the fur,
// the body's own motion and turning do. Each joint's swing becomes a bind-space move of its
// vertices relative to the joint's anchor (the body joint the chain hangs on), written into the
// part's private vertex stream like `Flex`. Every part simulates its own copy from the same input.
// ---------------------------------------------------------------------------------------------
pub static NATIVE_SPRINGS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub static NATIVE_SPRINGS_STIFF: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3f80_0000);
pub static NATIVE_SPRINGS_DRAG: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3f80_0000);
pub static NATIVE_SPRINGS_FILE: viper_rt::sys::Mutex<Option<Vec<u8>>> = viper_rt::sys::Mutex::new(None);
/// 12-26: see `weight_mesh.py`. Toml `native_weight`, `native_weight_pull` (gravity, 1.0).
pub static NATIVE_WEIGHT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_WEIGHT_PULL: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3f80_0000);
pub static NATIVE_WEIGHT_LIGHT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_WEIGHT_FILE: viper_rt::sys::Mutex<Option<Vec<u8>>> = viper_rt::sys::Mutex::new(None);
/// 12-26: see `cloth_mesh.py`. Toml `native_cloth`, `native_cloth_hold`.
pub static NATIVE_CLOTH: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_CLOTH_FILE: viper_rt::sys::Mutex<Option<Vec<u8>>> = viper_rt::sys::Mutex::new(None);
pub static NATIVE_CLOTH_HOLD: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3f80_0000);
/// 12-26: see `hands_mesh.py`. Toml `native_fingers`, `native_mood`, `native_mood_gain`.
pub static NATIVE_FINGERS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_HANDS_FILE: viper_rt::sys::Mutex<Option<Vec<u8>>> = viper_rt::sys::Mutex::new(None);
pub static NATIVE_MOOD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// 12-26: see `happy_mesh.py`. Toml `native_mood_cheer`.
pub static NATIVE_MOOD_CHEER: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_MOOD_EAR_GAIN: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3f80_0000);
pub static NATIVE_MOOD_TAIL_GAIN: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3f80_0000);
pub static NATIVE_MOOD_GAIN: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3f80_0000);

type SprM3 = [[f32; 3]; 3];

/// Rigid map y = m x + t (m: rows).
#[derive(Clone, Copy)]
struct SprXf {
    m: SprM3,
    t: [f32; 3],
}

#[derive(Clone, Copy)]
struct SprJoint {
    src: u16, // its place in the springs file, fingers after them
    wind_step:f32, // per-unit air tip increment for the authenticated semantic kind; 0 = never drive
    parent: i16,
    anchor: u8,
    head: [f32; 3],
    dir: [f32; 3],
    len: f32,
    stiff: f32,
    drag: f32,
    gpow: f32,
    gdir: [f32; 3],
    p0: u32,
    pn: u32,
    cmax: f32,
    smax: f32,
    /// 12-20: the jaw (file kind 5): turned by JAW_RAD, not simulated; `gdir` = its open direction.
    jaw: bool,
    /// 12-20: an eye (file kind 6): turned by EYE_YAW / EYE_PITCH; `gdir` = the model's left-right axis.
    eye: bool,
    /// 12-26: weight, floor and body contact (see `weight_mesh.py`).
    heavy: Option<SprHeavy>,
    /// 12-26: a finger: the anchor that is the game's finger bone (255 = no finger). Its joint's `anchor` is the hand.
    drive: u8,
    /// 12-26: an ear or a tail that shows the mood.
    mood: Option<SprMood>,
}

impl SprJoint {
    /// Whether the points on it need their normals turned.
    fn turns(&self) -> bool {
        self.heavy.is_some() || self.drive != 255 || self.mood.is_some()
    }
}

// hands begin
/// A point of the springs or hands file: vertex of the model, place, joints (255 = none), weights / 255.
type SprFileVert = (u32, [f32; 3], [u8; 4], [u8; 4]);

/// Reads the hands file `h` made for a model of `nv` vertices: adds its finger joints (kind 7), their anchors and points. Returns the anchor
/// index of the game's finger bone of every joint (255 = no finger).
fn hands_apply(h: &[u8], nv: usize, names: &mut Vec<String>, fj: &mut Vec<SprFileJoint>, fk: &mut Vec<u8>, fv: &mut Vec<SprFileVert>) -> Result<Vec<u8>, &'static str> {
    const BAD: &str = "is malformed";
    if h.len() < 20 || h[0..4] != *b"MHND" || spr_u32(h, 4) != Some(1) {
        return Err("is not a version 1 hands file");
    }
    let hd: Vec<usize> = (0..3).map(|k| spr_u32(h, 8 + 4 * k).unwrap_or(0) as usize).collect();
    let (n, nj, nr) = (hd[0], hd[1], hd[2]);
    if n != nv {
        return Err("was made for another model");
    }
    if nj > 64 || nr > nv || h.len() != 20 + 48 * nj + 24 * nr {
        return Err(BAD);
    }
    if fj.len() + nj > 254 || names.len() + nj + 2 > 255 {
        return Err("holds too much");
    }
    let own = fj.len();
    let (mut jn, mut nm_, mut vs) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..nj {
        let o = 20 + 48 * i;
        let (parent, side) = (spr_u16(h, o).ok_or(BAD)? as i16, h[o + 2]);
        let raw = &h[o + 4..o + 36];
        let end = raw.iter().position(|&c| c == 0).unwrap_or(32);
        let nm = String::from(core::str::from_utf8(&raw[..end]).map_err(|_| BAD)?);
        let head = spr_v3(h, o + 36).ok_or(BAD)?;
        if parent >= i as i16 || parent < -1 || side > 1 || !nm.contains("_Finger") || !head.iter().all(|x| x.abs() < 3.0) {
            return Err(BAD);
        }
        jn.push((if parent < 0 { -1 } else { parent + own as i16 }, side, head));
        nm_.push(nm);
    }
    for r in 0..nr {
        let o = 20 + 48 * nj + 24 * r;
        let mut js = [h[o + 16], h[o + 17], h[o + 18], h[o + 19]];
        for j in &mut js {
            if *j != 255 {
                if *j as usize >= nj {
                    return Err(BAD);
                }
                *j += own as u8;
            }
        }
        vs.push((spr_u32(h, o).ok_or(BAD)?, spr_v3(h, o + 4).ok_or(BAD)?, js, [h[o + 20], h[o + 21], h[o + 22], h[o + 23]]));
    }
    let hand: Vec<u8> = ["L_Hand", "R_Hand"].iter().map(|n| {
        let k = names.iter().position(|x| x.eq_ignore_ascii_case(n)).unwrap_or(names.len());
        if k == names.len() {
            names.push(String::from(*n));
        }
        k as u8
    }).collect();
    let mut drive = alloc::vec![255u8; own];
    for (parent, side, head) in jn {
        fj.push((parent, hand[side as usize], head, [head[0], head[1], head[2] - 0.03], 0.0, 1.0, 0.0, [0.0; 3], 0, 0, 0.0));
        fk.push(7);
        drive.push((names.len() + drive.len() - own) as u8);
    }
    names.extend(nm_);
    fv.extend(vs);
    Ok(drive)
}

/// Which joint of an ear (`side` 1 left, -1 right) or the tail (`side` 0) this is: the `depth`th of `n`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SprMood {
    side: i8,
    depth: u8,
    n: u8,
    /// The line the wag turns this piece of the tail around (y, z): straight up for a tail that points back, backwards for one that hangs.
    ax: [f32; 2],
}

fn mood_joints(fj: &[SprFileJoint], fk: &[u8], names: &[String], no_cloth: bool) -> Vec<Option<SprMood>> {
    let mut d = alloc::vec![(0usize, 0u8); fj.len()];
    let mut len = alloc::vec![0u8; fj.len()];
    let mut span = alloc::vec![0.0f32; fj.len()];
    let mut path = alloc::vec![0.0f32; fj.len()];
    let mut wing_ok = alloc::vec![true; fj.len()];
    for i in 0..fj.len() {
        d[i] = if fj[i].0 < 0 { (i, 0) } else { let (r, k) = d[fj[i].0 as usize]; (r, k + 1) };
        let (root, depth) = d[i];
        len[root] = len[root].max(depth + 1);
        let l = spr_len(spr_sub(fj[i].3, fj[i].2));
        path[i] = l + if fj[i].0 >= 0 { path[fj[i].0 as usize] } else { 0.0 };
        span[root] = span[root].max(path[i]);
        wing_ok[root] &= fk[i] == 4 && fj[i].1 == fj[root].1;
    }
    (0..fj.len()).map(|i| {
        let (root, depth) = d[i];
        let n = len[root];
        let [x, y, z] = fj[i].2;
        let (y, z) = (fj[i].3[1] - y, fj[i].3[2] - z);
        let l = crate::glb::sqrt_f32(y * y + z * z);
        let ax = if l > 1e-4 { [-z / l, y / l] } else { [0.0, 1.0] };
        let base = fj[root].2;
        let name = names.get(fj[root].1 as usize).map(|s| s.as_str()).unwrap_or("");
        match fk[i] {
            // A short genuinely weighted midline rear tail can also emote.
            // Very short accessory tufts at its base still do not.
            0 if n >= 3 || (name == "Hips" && base[0].abs() < 0.08 && base[1] > 0.025 && span[root] >= 0.16) =>
                Some(SprMood { side: 0, depth, n, ax }),
            1 if base[0].abs() > 0.02 =>
                Some(SprMood { side: if base[0] > 0.0 { 1 } else { -1 }, depth, n, ax }),
            // Do not drive arm-/hand-owned wing membranes, or any wing in
            // a model with a cloth sheet. Spine anchor + laterally outward
            // root + coherent typed chain are all required. Root only,
            // since every downstream joint is already transformed by it.
            4 if no_cloth && depth == 0 && wing_ok[root] && n >= 2
                && matches!(name, "Spine2" | "Spine3" | "Spine5")
                && x.abs() > 0.035 && (fj[i].3[0] - x) * x.signum() > 0.06 =>
                Some(SprMood { side: if x > 0.0 { 2 } else { -2 }, depth, n, ax }),
            _ => None,
        }
    }).collect()
}

/// The pose the mood asks for, radians: each ear (left, right) back and outwards, the tail up, and its wag.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MoodPose {
    ear: [[f32; 2]; 2],
    up: f32,
    wag: f32,
    wing: f32,
    phase: f32,
    /// How many times harder the tail is held in shape: a limp tail doesn't wag, it trails behind.
    firm: f32,
    /// Sitting in a car: how far the tail is to the side, -1 (right) to 1 (left).
    sit: f32,
}
const MOOD_REST: MoodPose = MoodPose { ear: [[0.0; 2]; 2], up: 0.0, wag: 0.0, wing: 0.0, phase: 0.0, firm: 1.0, sit: 0.0 };
static MOOD_NOW: viper_rt::sys::Mutex<MoodPose> = viper_rt::sys::Mutex::new(MOOD_REST);

fn spr_sin(x: f32) -> f32 {
    spr_cos(x - core::f32::consts::FRAC_PI_2)
}

/// The turn of one joint in bind space (x = the character's left, y = back, z = up); None = none.
fn mood_turn(m: &MoodPose, j: &SprMood) -> Option<SprM3> {
    let d = j.depth as usize;
    let (x, y, z) = if j.side.abs() == 2 {
        // Positive wing means a gentle lift/spread. X is character left,
        // Y is back, Z up. Rotate only the allowed independent root.
        (0.0, -m.wing * j.side.signum() as f32, 0.0)
    } else if j.side != 0 {
        let share = [0.6f32, 0.3, 0.1];
        let all: f32 = share.iter().take(j.n as usize).sum();
        let k = share.get(d).copied().unwrap_or(0.0) / all;
        let e = m.ear[if j.side > 0 { 0 } else { 1 }];
        (-e[0] * k, e[1] * k * j.side as f32, 0.0)
    } else {
        let weights = [0.5f32, 0.3, 0.2];
        let up = weights.get(d).copied().unwrap_or(0.0) / weights.iter().take(j.n as usize).sum::<f32>();
        // the wag runs down the tail
        let mut a = m.phase - 0.12 * d as f32;
        while a < -core::f32::consts::PI {
            a += core::f32::consts::TAU;
        }
        let n = j.n as f32;
        let base = ((n - 8.0) / 3.0).clamp(0.0, 1.0);
        let even = if n <= 2.0 { 1.0 / n } else { (if d == 0 { 0.5 } else { 1.0 }) / n };
        let share = even + (2.0 * (n - d as f32) / (n * (n + 1.0)) - even) * base;
        let wag = if n <= 2.0 { m.wag.min(0.56) } else { m.wag };
        let aside = if d == 0 { -SIT_TAIL * m.sit } else { 0.0 };
        (m.up * up, 0.0, wag * (1.0 - m.sit.abs()) * spr_sin(a) * share + aside)
    };
    if x.abs() + y.abs() + z.abs() < 1e-4 {
        return None;
    }
    let (sx, cx, sy, cy, sz, cz) = (spr_sin(x), spr_cos(x), spr_sin(y), spr_cos(y), spr_sin(z), spr_cos(z));
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    // around (0, ay, az)
    let ([ay, az], q) = (j.ax, 1.0 - cz);
    let rz = [[cz, -az * sz, ay * sz], [az * sz, cz + ay * ay * q, ay * az * q], [-ay * sz, ay * az * q, cz + az * az * q]];
    Some(spr_mm(&rz, &spr_mm(&ry, &rx)))
}

/// What a character feels, 0..1 each, and what the ears and the tail make of it.
#[derive(Clone, Copy)]
struct Feel {
    // the face, smoothed: smile, frown, brows down, up inside, up outside, eyes shut
    f: [f32; 6],
    happy: f32,
    angry: f32,
    alert: f32,
    sad: f32,
    sleep: f32,
    hurt: f32,
    focus: f32,
    tense: f32,
    phase: f32,
    pose: MoodPose,
    /// Time to the next flick of an ear (s), which one, and how far it is.
    flick: f32,
    flick_ear: usize,
    flick_t: f32,
    seed: u32,
    /// Time to the next happy spell of a calm character, and what is left of the one now (s).
    cheer: f32,
    cheer_t: f32,
}
/// What happened: hurt just now, the player aims, wanted level.
#[derive(Clone, Copy, Default)]
struct MoodEvent {
    hurt: bool,
    aim: bool,
    wanted: u32,
}

impl Feel {
    const fn new() -> Self {
        Feel { f: [0.0; 6], happy: 0.0, angry: 0.0, alert: 0.0, sad: 0.0, sleep: 0.0, hurt: 0.0, focus: 0.0, tense: 0.0, phase: 0.0, pose: MOOD_REST, flick: 6.0, flick_ear: 0, flick_t: 1.0, seed: 0x9e37_79b9, cheer: 12.0, cheer_t: 0.0 }
    }

    /// `w`: the shares of the face's shapes (`FACE_CH`), `dt` seconds later.
    fn step(&mut self, w: &[f32; FACE_N], ev: MoodEvent, dt: f32, gain: f32, si_gp: [Option<f32>;5]) {
        use core::sync::atomic::Ordering::Relaxed;
        let sane = |x: f32, fallback: f32, cap: f32| if x.is_finite() { x.clamp(0.0, cap) } else { fallback };
        let gain = sane(gain, 1.0, 1.5);
        let dt = sane(dt, 0.0, 0.1);
        let ear_gain = gain * sane(si_gp[3].unwrap_or_else(|| f32::from_bits(NATIVE_MOOD_EAR_GAIN.load(Relaxed))), 1.0, 1.5);
        let tail_gain = gain * sane(si_gp[4].unwrap_or_else(|| f32::from_bits(NATIVE_MOOD_TAIL_GAIN.load(Relaxed))), 1.0, 1.5);
        let w = |a: usize| sane(w[a], 0.0, 1.0);
        let mid = |a: usize| (w(a) + w(a + 1)) * 0.5;
        let raw = [mid(12), mid(14), mid(6), mid(8), mid(10), w(0).min(w(1))];
        let to = |x: &mut f32, y: f32, up: f32, down: f32| *x += (y - *x) * (dt / if y > *x { up } else { down }).min(1.0);
        for i in 0..6 {
            let t = if i == 5 { 1.2 } else { 0.35 };
            to(&mut self.f[i], raw[i], t, if i == 5 { 0.5 } else { t });
        }
        let [smile, frown, down, inup, outup, shut] = self.f;
        // where a resting face stays below and a clear one reaches 1: 10 minutes of the user's play (work/wingphys/moodana.py)
        // calm for a while: a happy spell of 4 to 7 s every 25 to 55 s; trouble ends it
        let calm = NATIVE_MOOD_CHEER.load(core::sync::atomic::Ordering::Relaxed) && !ev.aim && !ev.hurt && ev.wanted == 0 && self.hurt <= 0.0 && self.angry < 0.3 && self.sad < 0.3 && self.sleep < 0.3
            && down < 0.22 && frown < 0.14 && shut < 0.65;
        if !calm {
            self.cheer = self.cheer.max(15.0);
            self.cheer_t = 0.0;
        } else if self.cheer_t > 0.0 {
            self.cheer_t -= dt;
        } else {
            self.cheer -= dt;
            if self.cheer <= 0.0 {
                self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                self.cheer = 25.0 + ((self.seed >> 14) & 1023) as f32 / 1023.0 * 30.0;
                self.cheer_t = 4.0 + ((self.seed >> 4) & 255) as f32 / 255.0 * 3.0;
            }
        }
        let threat = if ev.aim || ev.hurt || self.hurt > 0.2 { 0.0 } else if ev.wanted > 0 { 0.35 } else { 1.0 };
        let happy = c01((smile - 0.06) / 0.20).max(if self.cheer_t > 0.0 { 0.75 } else { 0.0 }) * threat;
        let angry = c01((down - 0.17) / 0.25 + (frown - 0.10) / 0.5) * c01((down - 0.10) / 0.08) * (1.0 - happy);
        let sad = c01(c01((frown - 0.05) / 0.25) * c01(inup / 0.1) + c01((inup - 0.6 * outup - 0.14) / 0.2)) * (1.0 - happy) * (1.0 - angry);
        let alert = c01((outup - 0.28) / 0.35) * (1.0 - angry);
        to(&mut self.happy, happy, 0.35, if threat < 0.5 { 0.3 } else { 2.1 });
        to(&mut self.angry, angry, 0.3, 1.2);
        to(&mut self.sad, sad, 0.6, 1.5);
        to(&mut self.alert, alert, 0.2, 0.8);
        to(&mut self.sleep, c01((shut - 0.75) / 0.15), 1.5, 0.6);
        if ev.hurt {
            self.hurt = 1.0;
        }
        self.hurt = (self.hurt - dt / 2.5).max(0.0);
        to(&mut self.focus, if ev.aim { 1.0 } else { 0.0 }, 0.2, 0.6);
        to(&mut self.tense, (ev.wanted as f32 / 3.0).min(1.0), 1.0, 3.0);
        let hurt = (self.hurt * 1.6).min(1.0);
        // degrees
        let back = 40.0 * self.angry + 42.0 * hurt + 26.0 * self.focus + 16.0 * self.tense + 10.0 * self.sad + 12.0 * self.sleep - (13.0 * self.alert).max(15.0 * self.happy) * (1.0 - hurt)
            // they bob twice a wag
            + 5.0 * self.happy * (1.0 - hurt) * spr_sin(if self.phase > 0.0 { 2.0 * self.phase - core::f32::consts::PI } else { 2.0 * self.phase + core::f32::consts::PI });
        let out = 28.0 * self.sad + 20.0 * self.sleep + 8.0 * hurt + 5.0 * self.angry - (6.0 * self.alert).max(4.0 * self.happy);
        let up = 22.0 * self.happy + 9.0 * self.alert - 14.0 * self.sad - 18.0 * hurt - 9.0 * self.tense - 5.0 * self.sleep;
        let calm = (1.0 - self.focus.max(self.sleep).max(hurt)).max(0.0);
        let wag = (62.0 * self.happy).max(36.0 * self.angry * (1.0 - self.focus)).max(8.0) * calm;
        let hz = 0.2 + 1.1 * self.happy + 0.3 * self.angry;
        self.phase += core::f32::consts::TAU * hz * dt;
        while self.phase > core::f32::consts::PI {
            self.phase -= core::f32::consts::TAU;
        }
        // now and then one ear flicks
        self.flick -= dt;
        if self.flick <= 0.0 {
            self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            self.flick = 5.0 + ((self.seed >> 16) & 1023) as f32 / 1023.0 * 11.0;
            self.flick_ear = (self.seed >> 28) as usize & 1;
            self.flick_t = 0.0;
        }
        self.flick_t = (self.flick_t + dt / 0.2).min(1.0);
        let fl = 24.0 * spr_sin(self.flick_t * core::f32::consts::PI) * (1.0 - c01(back / 25.0)) * (1.0 - self.sleep);
        let rad = 0.017_453_3;
        let (back, out) = (back.clamp(-20.0, 48.0), out.clamp(-10.0, 34.0));
        let ear = |k: usize| [
            ((back + if k == self.flick_ear { fl } else { 0.0 }) * ear_gain).clamp(-30.0, 60.0) * rad,
            (out * ear_gain).clamp(-16.0, 42.0) * rad,
        ];
        let mix = |a: f32, b: f32| a + (b-a) * (dt / (dt + 0.10));
        let wing = (9.0 * self.happy + 10.0 * self.alert - 10.0 * self.sad - 12.0 * hurt
            - 7.0 * self.focus - 5.0 * self.sleep) * gain;
        let mut e = [ear(0),ear(1)];
        for i in 0..2 { for k in 0..2 { e[i][k] = mix(self.pose.ear[i][k], e[i][k]); } }
        self.pose = MoodPose {
            ear: e,
            up: mix(self.pose.up, (up.clamp(-20.0,26.0) * tail_gain).clamp(-30.0,36.0) * rad),
            wag: mix(self.pose.wag,(wag * tail_gain).clamp(0.0,80.0)*rad),
            wing: mix(self.pose.wing,wing.clamp(-12.0,12.0)*rad),
            phase:self.phase,
            firm: mix(self.pose.firm,1.0 + tail_gain.min(1.0) * (2.2 * self.happy).max(1.2 * self.angry).max(0.8 * self.focus)),
            sit: 0.0,
        };
    }
}

struct GameMood {
    skel: usize,
    feel: Feel,
    sit: Sit,
    last: u64,
    hp: f32,
    hp_at: u64,
    // for one log line a minute
    since: u64,
    sum: [f32; 8],
}
static GAME_MOODS: viper_rt::sys::Mutex<Vec<GameMood>> = viper_rt::sys::Mutex::new(Vec::new());
/// The player's ped, whether they aim, and the wanted level (set once a tick by the mod).
static MOOD_PLAYER: viper_rt::sys::Mutex<(usize, bool, u32)> = viper_rt::sys::Mutex::new((0, false, 0));
pub fn mood_player(ped: usize, aim: bool, wanted: u32) {
    *MOOD_PLAYER.lock() = (ped, aim, wanted);
}

/// The car pose (Shift+F3), off at every start: the tail beside the seat and the wings' skin closer to the back.
pub static NATIVE_SIT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// 20 degrees at the tail's root, and how much closer to the middle the free skin of the wings is asked to hang.
const SIT_TAIL: f32 = 0.349_066;
const SIT_FOLD: f32 = 0.45;
const SIT_TIME: f32 = 0.8;
#[derive(Clone, Copy, Default)]
struct Sit {
    asked: u64,
    want: bool,
    side: f32,
    at: f32,
}
impl Sit {
    /// The seat's side (see `MoodPose::sit`), None = not in a car. True when that is new.
    fn ask(&mut self, seat: Option<f32>) -> bool {
        let new = self.want != seat.is_some();
        self.want = seat.is_some();
        // from one side to the other only by way of the middle
        if let Some(s) = seat.filter(|_| self.at == 0.0) {
            self.side = s;
        }
        new
    }
    fn step(&mut self, dt: f32) -> f32 {
        let d = (if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 }) / SIT_TIME;
        self.at = (self.at + if self.want { d } else { -d }).clamp(0.0, 1.0);
        self.side * self.at * self.at * (3.0 - 2.0 * self.at)
    }
}
/// In a vehicle with four wheels or more: the side towards the middle of the car. Anything unknown counts as no car.
fn sit_seat(ped: &Ped<'_>) -> Option<f32> {
    let v = ped.vehicle().ok().flatten()?;
    if v.wheel_count().ok()? < 4 {
        return None;
    }
    let driver = v.occupant(crate::vehicles::Seat::Driver).ok().flatten().is_some_and(|d| d.entity().address() == ped.entity().address());
    Some(if driver { -1.0 } else { 1.0 })
}

/// Works out the mood of the character being ticked (after `game_face`).
fn game_mood(skel: usize, ped: &Ped<'_>, now: u64, si_gp: [Option<f32>;5]) {
    use core::sync::atomic::Ordering::Relaxed;
    if !NATIVE_MOOD.load(Relaxed) {
        *MOOD_NOW.lock() = MOOD_REST;
        return;
    }
    let w = {
        let fs = GAME_FACES.lock();
        fs.iter().find(|f| f.skel == skel && f.last == now && f.good != 0 && now.saturating_sub(f.good) < 550)
            .map(|f| f.w.map(|x| x * f.mix))
    }.unwrap_or_else(|| FACE_W.lock().0);
    let mut g = GAME_MOODS.lock();
    let k = match g.iter().position(|m| m.skel == skel) {
        Some(k) => k,
        None => {
            if g.len() >= 8 {
                g.remove(0);
            }
            g.push(GameMood { skel, feel: Feel::new(), sit: Sit::default(), last: now, hp: -1.0, hp_at: 0, since: now, sum: [0.0; 8] });
            g.len() - 1
        }
    };
    let m = &mut g[k];
    let dt = (now.saturating_sub(m.last) as f32 / 1000.0).min(0.1);
    m.last = now;
    let mut ev = MoodEvent::default();
    if now.saturating_sub(m.hp_at) >= 150 {
        m.hp_at = now;
        if let Ok((hp, _)) = ped.entity().health() {
            ev.hurt = m.hp > 0.0 && hp < m.hp - 1.0;
            m.hp = hp;
        }
    }
    let p = *MOOD_PLAYER.lock();
    if p.0 != 0 && p.0 == ped.entity().address() {
        (ev.aim, ev.wanted) = (p.1, p.2);
    }
    if ev.hurt && m.feel.hurt < 0.2 {
        crate::log!("mood: skeleton {skel:#x} got hurt ({:.0} health left): ears back, tail low", m.hp);
    }
    m.feel.step(&w, ev, dt, f32::from_bits(NATIVE_MOOD_GAIN.load(Relaxed)), si_gp);
    let f = &m.feel;
    for (s, x) in m.sum.iter_mut().zip([f.happy, f.angry, f.alert, f.sad, f.sleep, f.hurt, f.focus, f.tense]) {
        if x > 0.4 {
            *s += dt;
        }
    }
    let mut pose = f.pose;
    let who = MOOD_PLAYER.lock().0;
    if who != 0 && who == ped.entity().address() {
        if now.saturating_sub(m.sit.asked) >= 250 {
            m.sit.asked = now;
            let on = NATIVE_SIT.load(Relaxed);
            let seat = if on { sit_seat(ped) } else { None };
            if m.sit.ask(seat) {
                crate::log!("car pose: {}", match seat { Some(s) if s < 0.0 => "on, tail to the right (driver)", Some(_) => "on, tail to the left (passenger)", None => "off" });
            }
        }
        pose.sit = m.sit.step(dt);
    }
    *MOOD_NOW.lock() = pose;
    let t = now.saturating_sub(m.since);
    if t >= 60_000 {
        let s = m.sum;
        if s.iter().any(|&x| x > 0.3) {
            crate::log!("mood: skeleton {skel:#x}, seconds of the last {}: happy {:.0}, angry {:.0}, alert {:.0}, sad {:.0}, asleep {:.0}, hurt {:.0}, aiming {:.0}, wanted {:.0}", t / 1000, s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]);
        }
        (m.since, m.sum) = (now, [0.0; 8]);
    }
}

/// World places of a ped's hands.
pub fn ped_hands(ped: &Ped<'_>) -> Vec<crate::Vec3> {
    let skel = ped_skeleton(ped);
    let (Some(view), Ok(at), Ok([r, f, u])) = (unsafe { crate::facial::SkeletonBufferView::from_skeleton(skel) }, ped.entity().position(), ped.entity().basis()) else { return Vec::new() };
    [face_id("SKEL_L_Hand"), face_id("SKEL_R_Hand")]
        .iter()
        .filter_map(|&id| {
            let o = view.read_object(view.bone_to_slot(skeleton_bone_index(skel, id)? as usize)?)?;
            let t = [o.trans[0], o.trans[1], o.trans[2]];
            t.iter().all(|x| x.abs() < 3.0).then(|| at + r * t[0] + f * t[1] + u * t[2])
        })
        .collect()
}

/// The name an object was made with, from its physics (an entity in the object pool).
pub fn object_name(e: usize) -> Option<String> {
    let inst = rd_chk::<usize>(e + 0x38).filter(|p| plausible(*p))?;
    let arch = rd_chk::<usize>(inst + 8).filter(|p| plausible(*p))?;
    let at = rd_chk::<usize>(arch + 0x18).filter(|p| plausible(*p) && nm_is_readable(*p, 64))?;
    // SAFETY: 64 readable bytes, checked just above.
    let raw: [u8; 64] = unsafe { core::ptr::read_unaligned(at as *const [u8; 64]) };
    let end = raw.iter().position(|&c| c == 0)?;
    (end > 2 && raw[..end].iter().all(|c| c.is_ascii_graphic())).then(|| raw[..end].iter().map(|&c| c.to_ascii_lowercase() as char).collect())
}

impl NativePedMeshSwap {
    /// The ped entity this avatar is on.
    pub fn ped_address(&self) -> usize {
        self.entity
    }
}
// hands end

// weight begin
#[derive(Clone, Copy, Debug, PartialEq)]
struct SprHeavy {
    /// What holds the joint in shape, bind space, gravity on the standing body taken out.
    pull: [f32; 3],
    /// Gravity, same unit.
    grav: f32,
    /// Stays this far above the floor (m).
    floor: f32,
}
/// How fast the floor under the body may rise (m/s): a step up or a jump lifts the wings softly.
const SPR_FLOOR_RISE: f32 = 1.5;
/// Steps for `settle` (1.5 s of movement).
const SPR_SETTLE: u32 = 90;
/// Share of its sideways speed a joint keeps for a step while it lies on the floor.
const SPR_FLOOR_SLIDE: f32 = 0.6;
type SprFileJoint = (i16, u8, [f32; 3], [f32; 3], f32, f32, f32, [f32; 3], u16, u16, f32);

/// Reads the weight file `w` made for a springs file of `flen` bytes and works it into the joints, body shapes and pairs.
fn weight_apply(w: &[u8], flen: usize, names: &mut Vec<String>, fj: &mut [SprFileJoint], fc: &mut Vec<(u8, [f32; 3], [f32; 3], f32)>, fq: &mut Vec<(u16, f32)>) -> Result<Vec<Option<SprHeavy>>, &'static str> {
    const BAD: &str = "is malformed";
    if w.len() < 32 || w[0..4] != *b"MWGT" || spr_u32(w, 4) != Some(1) {
        return Err("is not a version 1 weight file");
    }
    let hd: Vec<usize> = (0..6).map(|k| spr_u32(w, 8 + 4 * k).unwrap_or(0) as usize).collect();
    let (fl, nj, na, nc, nq, nr) = (hd[0], hd[1], hd[2], hd[3], hd[4], hd[5]);
    if fl != flen || nj != fj.len() {
        return Err("was made for another springs file");
    }
    if na > 64 || nc > 64 || nq > 8192 || nr > 254 || w.len() != 32 + 32 * na + 32 * nc + 8 * nq + 40 * nr {
        return Err(BAD);
    }
    if names.len() + na > 255 || fc.len() + nc > 255 || fq.len() + nq > 65_535 {
        return Err("holds too much");
    }
    let (mut nm_, mut cs, mut qs) = (Vec::new(), Vec::new(), Vec::new());
    let mut o = 32;
    for _ in 0..na {
        let raw = &w[o..o + 32];
        let end = raw.iter().position(|&c| c == 0).unwrap_or(32);
        nm_.push(String::from(core::str::from_utf8(&raw[..end]).map_err(|_| BAD)?));
        o += 32;
    }
    for _ in 0..nc {
        let an = w[o] as usize;
        let (a, b, r) = (spr_v3(w, o + 4).ok_or(BAD)?, spr_v3(w, o + 16).ok_or(BAD)?, spr_f32(w, o + 28).ok_or(BAD)?);
        if an >= na || !(0.0..1.0).contains(&r) {
            return Err(BAD);
        }
        cs.push(((names.len() + an) as u8, a, b, r));
        o += 32;
    }
    for _ in 0..nq {
        let (c, reach) = (spr_u16(w, o).ok_or(BAD)? as usize, spr_f32(w, o + 4).ok_or(BAD)?);
        if c >= nc || !(0.0..1.0).contains(&reach) {
            return Err(BAD);
        }
        qs.push(((fc.len() + c) as u16, reach));
        o += 8;
    }
    let mut heavy = alloc::vec![None; fj.len()];
    let mut set: Vec<(usize, usize, usize, f32, f32)> = Vec::new();
    for _ in 0..nr {
        let (j, p0, pn) = (spr_u16(w, o).ok_or(BAD)? as usize, spr_u16(w, o + 4).ok_or(BAD)? as usize, spr_u16(w, o + 6).ok_or(BAD)? as usize);
        let pull = spr_v3(w, o + 8).ok_or(BAD)?;
        let v: Vec<f32> = (0..5).map(|k| spr_f32(w, o + 20 + 4 * k)).collect::<Option<Vec<f32>>>().ok_or(BAD)?;
        let (grav, drag, lim, floor) = (v[0], v[1], v[2], v[3]);
        if j >= fj.len() || p0 + pn > nq || heavy[j].is_some() || spr_len(pull) < 1e-3 || !(0.0..100.0).contains(&grav) || !(0.0..=1.0).contains(&drag) || !(0.02..3.1).contains(&lim) || !(0.0..0.5).contains(&floor) {
            return Err(BAD);
        }
        heavy[j] = Some(SprHeavy { pull, grav, floor });
        set.push((j, p0, pn, drag, lim));
        o += 40;
    }
    for (j, p0, pn, drag, lim) in set {
        fj[j].5 = drag;
        fj[j].8 = (fq.len() + p0) as u16;
        fj[j].9 = pn as u16;
        fj[j].10 = lim;
    }
    names.extend(nm_);
    fc.extend(cs);
    fq.extend(qs);
    Ok(heavy)
}

/// The game's own bone for a body shape of the weight file. A part's bone list only holds the bones its skin hangs on: the upper body has no
/// calves or feet, and the list's stand-in for them is the thigh (12-26: the wings then lay at the height of the seat).
fn weight_bone(name: &str) -> u32 {
    face_id(&alloc::format!("SKEL_{}", if name.eq_ignore_ascii_case("Hips") { "Pelvis" } else { name }))
}

/// Shares (0..1) along the bone `p`-`q` and along the body shape's axis `a`-`b` where the two are closest.
fn spr_nearest(p: [f32; 3], q: [f32; 3], a: [f32; 3], b: [f32; 3]) -> (f32, f32) {
    let (d1, d2, r) = (spr_sub(q, p), spr_sub(b, a), spr_sub(p, a));
    let (e1, e2, f) = (spr_dot(d1, d1).max(1e-12), spr_dot(d2, d2), spr_dot(d2, r));
    let c = spr_dot(d1, r);
    if e2 < 1e-12 {
        return ((-c / e1).clamp(0.0, 1.0), 0.0);
    }
    let k = spr_dot(d1, d2);
    let den = e1 * e2 - k * k;
    let mut s = if den > 1e-9 * e1 * e2 { ((k * f - c * e2) / den).clamp(0.0, 1.0) } else { 1.0 };
    let mut t = (k * s + f) / e2;
    if t < 0.0 {
        t = 0.0;
        s = (-c / e1).clamp(0.0, 1.0);
    } else if t > 1.0 {
        t = 1.0;
        s = ((k - c) / e1).clamp(0.0, 1.0);
    }
    (s, t)
}

/// `u` (unit) turned up just so far that the bone's end is not below `z` (its start is at `head`).
fn spr_above(u: [f32; 3], head: [f32; 3], len: f32, z: f32) -> ([f32; 3], bool) {
    let need = ((z - head[2]) / len).clamp(-1.0, 0.95);
    if u[2] >= need {
        return (u, false);
    }
    let h = spr_sqrt(u[0] * u[0] + u[1] * u[1]);
    if h < 1e-4 {
        return (u, false);
    }
    let k = spr_sqrt((1.0 - need * need).max(0.0)) / h;
    ([u[0] * k, u[1] * k, need], true)
}

/// The way of a heavy joint out of the body shapes it touches along its whole length.
fn spr_clear(mut u: [f32; 3], head: [f32; 3], len: f32, pairs: &[(u16, f32)], cw: &[([f32; 3], [f32; 3])]) -> [f32; 3] {
    for &(c, reach) in pairs {
        let (a, b) = cw[c as usize];
        let end = spr_add(head, spr_mul(u, len));
        let (s, t) = spr_nearest(head, end, a, b);
        // near its start the joint can't get out by turning: that is up to the joint before it
        if s < 0.2 {
            continue;
        }
        let d = spr_sub(spr_add(head, spr_mul(u, len * s)), spr_add(a, spr_mul(spr_sub(b, a), t)));
        let l = spr_len(d);
        if l >= reach {
            continue;
        }
        let Some(n) = spr_unit(d) else { continue };
        u = spr_unit(spr_sub(spr_add(end, spr_mul(n, (reach - l) / s)), head)).unwrap_or(u);
    }
    u
}
/// The normals of the points on heavy joints: they turn with the joints.
struct SprLight {
    /// Byte offsets in the vertex stream of the channels that hold them (0 = none), at the first word of `out`.
    at: [usize; 3],
    rest: Vec<u32>,
    out: Vec<u32>,
    /// (which of `verts`, word in `out`, normal, tangent, handedness), bind space.
    v: Vec<(u32, u32, [f32; 3], [f32; 3], f32)>,
    /// The same, ready to go; the ones from `own` on are written by the cloth.
    go: Vec<LitPt>,
    own: usize,
    unique: usize,
    alias: Vec<(u32,u32)>,
    g: Vec<SprC4>,
}

/// Normal, tangent and handedness out of a word of `pack_normal_frame`.
fn unpack_normal_frame(w: u32) -> ([f32; 3], [f32; 3], f32) {
    let fq = |q: u32| (q & 1023) as f32 / 1023.0 * 2.0 - 1.0;
    let (u, v) = (fq(w), fq(w >> 10));
    let z = 1.0 - u.abs() - v.abs();
    let t = (-z).clamp(0.0, 1.0);
    let n = [u + if u >= 0.0 { -t } else { t }, v + if v >= 0.0 { -t } else { t }, z];
    let n = spr_unit(n).unwrap_or([0.0, 0.0, 1.0]);
    let sgn = if n[2] >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (sgn + n[2]);
    let b = n[0] * n[1] * a;
    let b1 = [1.0 + sgn * n[0] * n[0] * a, sgn * b, -sgn * n[0]];
    let b2 = [b, sgn + n[1] * n[1] * a, -n[1]];
    // half the angle: `spr_cos` is only good up to half a turn
    let h = (((w >> 20) & 1023) as f32 / 1023.0 - 0.5) * core::f32::consts::PI;
    let (s, c) = (spr_cos(core::f32::consts::FRAC_PI_2 - h), spr_cos(h));
    let t = spr_sub(spr_mul(b2, 2.0 * s * c), spr_mul(b1, c * c - s * s));
    (n, spr_unit(t).unwrap_or(b1), if w & (1 << 30) != 0 { -1.0 } else { 1.0 })
}


/// Only identical complete computations may alias; no epsilon, no cross-owner or
/// temporal cache. A bounded one-off sort keeps swap overhead predictable.
fn lit_seam_alias(go:&mut [LitPt],rest:&[u32])->(usize,Vec<(u32,u32)>){
    let all=go.len();
    if !(512..=32_768).contains(&all){return (all,Vec::new());}
    let mut keys:Vec<([u32;7],u32)>=go.iter().enumerate().map(|(i,p)|{
        let w=p.w.map(f32::to_bits);
        ([rest[p.k as usize],u32::from_le_bytes(p.j),w[0],w[1],w[2],w[3],p.left.to_bits()],i as u32)
    }).collect();
    keys.sort_unstable();
    let mut duplicate=alloc::vec![false;all];let mut alias=Vec::new();
    let mut prev:Option<[u32;7]>=None;let mut canonical=0;
    for (key,i) in keys.into_iter(){
        let i=i as usize;
        if Some(key)==prev {duplicate[i]=true;alias.push((canonical,go[i].k));}
        else{prev=Some(key);canonical=go[i].k;}
    }
    // Do not pay the per-frame scatter on nearly all-unique small groups.
    if alias.len()<32||alias.len()<all/32{return (all,Vec::new());}
    let mut spill=Vec::with_capacity(alias.len());let mut dst=0;
    for (i,&is_dup) in duplicate.iter().enumerate(){
        let p=go[i];if is_dup{spill.push(p);}else{go[dst]=p;dst+=1;}
    }
    go[dst..].copy_from_slice(&spill);
    (dst,alias)
}

impl SprLight {
    /// `word(k)`: the packed normal of stream vertex `k` (counted like `SprVert::k`).
    fn new(verts: &[SprVert], joints: &[SprJoint], cloth: Option<&mut SprCloth>, word: &dyn Fn(u32) -> u32) -> Option<(Self, u32)> {
        let on: Vec<u32> = verts.iter().enumerate().filter(|(_, v)| (0..4).any(|s| v.j[s] != 255 && v.w[s] > 0.02 && joints[v.j[s] as usize].turns())).map(|(i, _)| i as u32).collect();
        let ck: Vec<u32> = cloth.iter().flat_map(|c| c.pts.iter().map(|p| p.k)).collect();
        let k0 = on.iter().map(|&i| verts[i as usize].k).chain(ck.iter().copied()).min()?;
        let k1 = on.iter().map(|&i| verts[i as usize].k).chain(ck.iter().copied()).max()?;
        let rest: Vec<u32> = (k0..=k1).map(|k| word(k)).collect();
        let v: Vec<(u32, u32, [f32; 3], [f32; 3], f32)> = on.iter().map(|&i| {
            let k = verts[i as usize].k - k0;
            let (n, t, sign) = unpack_normal_frame(rest[k as usize]);
            (i, k, [n[2], n[1], n[0]], [t[2], t[1], t[0]], sign)
        }).collect();
        // a point named twice: the last one counts
        let mut last = alloc::vec![u32::MAX; rest.len()];
        for (i, x) in v.iter().enumerate() {
            last[x.1 as usize] = i as u32;
        }
        let mut under = alloc::vec![false; rest.len()];
        for p in cloth.iter().flat_map(|c| &c.pts).filter(|p| p.share > 0.99) {
            under[(p.k - k0) as usize] = true;
        }
        let mut go: Vec<LitPt> = Vec::with_capacity(v.len());
        let mut own = 0;
        for cloths in [false, true] {
            for (i, &(p, k, n, t, sign)) in v.iter().enumerate() {
                if last[k as usize] == i as u32 && under[k as usize] == cloths {
                    go.push(LitPt::new(&verts[p as usize], k, n, t, sign));
                }
            }
            if !cloths {
                own = go.len();
            }
        }
        // by their number of joints: the processor guesses the loops' ends right
        let many = |p: &LitPt| p.j.iter().filter(|&&j| j != 255).count();
        go[..own].sort_by_key(many);
        let (unique,alias)=lit_seam_alias(&mut go[..own],&rest);
        if let Some(c) = cloth {
            c.light = ck.iter().enumerate().map(|(i, &k)| {
                let (n, t, sign) = unpack_normal_frame(rest[(k - k0) as usize]);
                (i as u32, k - k0, [n[2], n[1], n[0]], [t[2], t[1], t[0]], sign)
            }).collect();
        }
        Some((SprLight { at: [0; 3], out: rest.clone(), rest, v, go, own, unique, alias, g: Vec::new() }, k0))
    }

    /// Turns the normals by the joints' turns `g` (relative to their anchors).
    fn turn(&mut self, g: &[SprXf], _verts: &[SprVert]) {
        spr_c4s(&mut self.g, g);
        for p in self.go[..self.unique].chunks(4) {
            let (w, ok) = lit_four(p, &self.g);
            for (i, p) in p.iter().enumerate() {
                self.out[p.k as usize] = if ok & (1 << i) != 0 { w[i] } else { self.rest[p.k as usize] };
            }
        }
        for &(source,dest) in &self.alias { self.out[dest as usize]=self.out[source as usize]; }
    }

    /// Word `k`, which the cloth was to write but couldn't: as if there were no cloth.
    fn lone(&mut self, k: u32) {
        if let Some(p) = self.go[self.own..].iter().find(|p| p.k == k) {
            let (w, ok) = lit_four(core::slice::from_ref(p), &self.g);
            self.out[k as usize] = if ok & 1 != 0 { w[0] } else { self.rest[k as usize] };
        } else if !self.go[..self.own].iter().any(|p| p.k == k) {
            self.out[k as usize] = self.rest[k as usize];
        }
    }
}
// weight end

#[derive(Clone, Copy)]
struct SprCol {
    anchor: u8,
    a: [f32; 3],
    b: [f32; 3],
    /// 12-26: thickness, for the floor under the body (0 = not used for it).
    r: f32,
}

#[derive(Clone, Copy)]
struct SprVert {
    k: u32,
    pos: [f32; 3],
    j: [u8; 4],
    w: [f32; 4],
}

const SPR_STEP: f32 = 1.0 / 60.0;
const SPR_MAX_STEPS: u32 = 4;
const SPR_COS_MAX: f32 = 0.342_020_14; // 70 deg: swing limit for joints the file gives none
const SPR_SIN_MAX: f32 = 0.939_692_6;

/// cos(x) for 0 <= x <= pi (Taylor to x^12, error < 2e-4).
fn spr_cos(x: f32) -> f32 {
    let x2 = x * x;
    1.0 - x2 / 2.0 * (1.0 - x2 / 12.0 * (1.0 - x2 / 30.0 * (1.0 - x2 / 56.0 * (1.0 - x2 / 90.0 * (1.0 - x2 / 132.0)))))
}

fn spr_dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn spr_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn spr_sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn spr_mul(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn spr_len(a: [f32; 3]) -> f32 {
    spr_sqrt(spr_dot(a, a))
}
fn spr_unit(a: [f32; 3]) -> Option<[f32; 3]> {
    let l = spr_len(a);
    if l > 1e-7 && l.is_finite() {
        Some(spr_mul(a, 1.0 / l))
    } else {
        None
    }
}
fn spr_cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn spr_mv(m: &SprM3, v: [f32; 3]) -> [f32; 3] {
    [spr_dot(m[0], v), spr_dot(m[1], v), spr_dot(m[2], v)]
}
/// m^T v
fn spr_mtv(m: &SprM3, v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2],
        m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2],
        m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2],
    ]
}
fn spr_mm(a: &SprM3, b: &SprM3) -> SprM3 {
    let mut r = [[0.0f32; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    r
}
/// a^T b
fn spr_mtm(a: &SprM3, b: &SprM3) -> SprM3 {
    let mut r = [[0.0f32; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = a[0][i] * b[0][j] + a[1][i] * b[1][j] + a[2][i] * b[2][j];
        }
    }
    r
}
fn spr_qnorm(q: [f32; 4]) -> [f32; 4] {
    let l = spr_sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]);
    if l > 1e-9 && l.is_finite() {
        [q[0] / l, q[1] / l, q[2] / l, q[3] / l]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}
fn spr_quat_mat(q: [f32; 4]) -> SprM3 {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}
fn spr_mat_quat(m: &SprM3) -> [f32; 4] {
    let tr = m[0][0] + m[1][1] + m[2][2];
    let q = if tr > 0.0 {
        let s = spr_sqrt(tr + 1.0) * 2.0;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, 0.25 * s]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = spr_sqrt((1.0 + m[0][0] - m[1][1] - m[2][2]).max(1e-12)) * 2.0;
        [0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
    } else if m[1][1] > m[2][2] {
        let s = spr_sqrt((1.0 + m[1][1] - m[0][0] - m[2][2]).max(1e-12)) * 2.0;
        [(m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
    } else {
        let s = spr_sqrt((1.0 + m[2][2] - m[0][0] - m[1][1]).max(1e-12)) * 2.0;
        [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s, (m[1][0] - m[0][1]) / s]
    };
    spr_qnorm(q)
}
/// Smallest rotation taking unit `a` onto unit `b` (identity if they are opposite; the swing
/// limit keeps joints far from that).
fn spr_from_to(a: [f32; 3], b: [f32; 3]) -> SprM3 {
    let c = spr_dot(a, b);
    if c < -0.9999 || !c.is_finite() {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let [x, y, z] = spr_cross(a, b);
    let k = 1.0 / (1.0 + c);
    [
        [1.0 - (y * y + z * z) * k, -z + x * y * k, y + x * z * k],
        [z + x * y * k, 1.0 - (x * x + z * z) * k, -x + y * z * k],
        [-y + x * z * k, x + y * z * k, 1.0 - (x * x + y * y) * k],
    ]
}
fn spr_apply(x: &SprXf, p: [f32; 3]) -> [f32; 3] {
    spr_add(spr_mv(&x.m, p), x.t)
}
/// `u` (unit) pulled back into the cone (cos `cmax`, sin `smax`) around unit `d0`.
fn spr_limit(u: [f32; 3], d0: [f32; 3], cmax: f32, smax: f32) -> [f32; 3] {
    let c = spr_dot(u, d0);
    if c >= cmax {
        return u;
    }
    match spr_unit(spr_sub(u, spr_mul(d0, c))) {
        Some(v) => spr_add(spr_mul(d0, cmax), spr_mul(v, smax)),
        None => d0,
    }
}
fn spr_u16(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
fn spr_u32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn spr_f32(b: &[u8], o: usize) -> Option<f32> {
    let v = f32::from_bits(spr_u32(b, o)?);
    v.is_finite().then_some(v)
}
fn spr_v3(b: &[u8], o: usize) -> Option<[f32; 3]> {
    Some([spr_f32(b, o)?, spr_f32(b, o + 4)?, spr_f32(b, o + 8)?])
}
// cloth begin
/// Up to four numbers (255 = none) with their weights.
type SprMix = ([u8; 4], [f32; 4]);

struct ClothNode {
    pos: [f32; 3],
    skin: SprMix,
    joints: SprMix,
    /// The neighbour its turn is measured by.
    far: u16,
    held: bool,
    /// Grows out of the arm: no contact with the arms.
    near_arm: bool,
}
struct ClothPt {
    k: u32,
    pos: [f32; 3],
    nodes: SprMix,
    skin: SprMix,
    joints: SprMix,
    share: f32,
}
struct SprCloth {
    /// How much closer to the middle the free skin is asked to hang (car pose).
    fold: f32,
    wind_air:Option<[f32;3]>,wind_free:Vec<bool>,
    nodes: Vec<ClothNode>,
    /// Two nodes, their distance, how firmly it is kept when pulled apart, and how firmly slack is drawn in (skin, not paper).
    links: Vec<(u16, u16, f32, f32, f32)>,
    tris: Vec<[u16; 3]>,
    /// Two triangles on one edge want to lie flat: four nodes, the numbers that add up to nothing when they do (squares sum to 1), how firmly.
    /// Moves no node without moving the others the other way, so it can only take energy out.
    hinges: Vec<([u16; 4], [f32; 4], f32)>,
    /// Body shapes; the ones from `arms` on are arms.
    caps: Vec<SprCol>,
    arms: usize,
    pts: Vec<ClothPt>,
    /// (point, word of `SprLight::out`, normal, tangent, handedness)
    light: Vec<(u32, u32, [f32; 3], [f32; 3], f32)>,
    base: Vec<SprM3>,
    x: Vec<[f32; 3]>,
    px: Vec<[f32; 3]>,
    /// Places relative to the node's first bone, at the last two steps.
    loc: Vec<[f32; 3]>,
    loc_prev: Vec<[f32; 3]>,
    shown: Vec<[f32; 3]>,
    turn: Vec<SprM3>,
    /// The neighbours of every node.
    near: Vec<Vec<u16>>,
    restarts: u32,
    gear: ClothGear,
}
struct ClothFile {
    skin: Vec<String>,
    shapes: Vec<String>,
    c: SprCloth,
}
const CLOTH_ROUNDS: usize = 8;
const CLOTH_DRAG: f32 = 0.05;
/// Pull towards the old place (1/s^2) at `native_cloth_hold` 1.
const CLOTH_HOLD: f32 = 14.0;
/// Farthest a node goes in a step (m).
const CLOTH_FAST: f32 = 0.10;
/// The skin draws itself in down to this part of its length, no further.
const CLOTH_SLACK: f32 = 0.5;
const CLOTH_GAP: f32 = 0.022;
const CLOTH_SETTLE: u32 = 100;
/// How much a node is DRAWN where its neighbours want it, twice: no creases smaller than the net can show. Only for what is drawn: inside the
/// steps this fed energy into the sheet (tested: a tip on the floor wandered 25 cm to and fro beside a sitting avatar).
const CLOTH_SMOOTH: f32 = 0.6;
/// Slow nodes come to rest: extra drag for a node slower than this (m a step).
const CLOTH_CALM: f32 = 0.0025;
const SPR_ONE: SprM3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn mix4(b: &[u8], o: usize, max: usize, scale: bool) -> Option<SprMix> {
    let j: [u8; 4] = b.get(o..o + 4)?.try_into().ok()?;
    let q = b.get(o + 4..o + 8)?;
    let mut w = [0.0f32; 4];
    for s in 0..4 {
        if j[s] != 255 {
            if j[s] as usize >= max {
                return None;
            }
            w[s] = q[s] as f32 / 255.0;
        }
    }
    let all: f32 = w.iter().sum();
    if scale {
        if all < 0.5 {
            return None;
        }
        for x in &mut w {
            *x /= all;
        }
    }
    Some((j, w))
}

/// Reads the cloth file `b` made for a model of `nv` vertices with `nj` spring joints. Bones and joints still have the file's numbers.
fn cloth_read(b: &[u8], nv: usize, nj: usize) -> Result<ClothFile, &'static str> {
    const BAD: &str = "is malformed";
    if b.len() < 44 || b[0..4] != *b"MCLO" || spr_u32(b, 4) != Some(1) {
        return Err("is not a version 1 cloth file");
    }
    let hd: Vec<usize> = (0..9).map(|k| spr_u32(b, 8 + 4 * k).unwrap_or(0) as usize).collect();
    let (n, ns, nc, nn, nl, nt, ncap, np, nh) = (hd[0], hd[1], hd[2], hd[3], hd[4], hd[5], hd[6], hd[7], hd[8]);
    if n != nv {
        return Err("was made for another model");
    }
    if ns > 40 || nc > 40 || nn > 254 || nl > 4000 || nt > 2000 || nh > 4000 || ncap > 40 || np > nv {
        return Err("holds too much");
    }
    let tl = (6 * nt + 3) & !3;
    if nn == 0 || b.len() != 44 + 32 * (ns + nc) + 32 * nn + 16 * nl + tl + 32 * ncap + 36 * np + 28 * nh {
        return Err(BAD);
    }
    let mut o = 44;
    let mut name = |k: usize| -> Option<Vec<String>> {
        let mut r = Vec::new();
        for _ in 0..k {
            let raw = &b[o..o + 32];
            r.push(String::from(core::str::from_utf8(&raw[..raw.iter().position(|&c| c == 0).unwrap_or(32)]).ok()?));
            o += 32;
        }
        Some(r)
    };
    let (skin, shapes) = (name(ns).ok_or(BAD)?, name(nc).ok_or(BAD)?);
    let near = |p: &[f32; 3]| p.iter().all(|x| x.abs() < 3.0);
    let mut nodes = Vec::with_capacity(nn);
    for _ in 0..nn {
        let far = spr_u16(b, o + 28).ok_or(BAD)?;
        let node = ClothNode { pos: spr_v3(b, o).ok_or(BAD)?, skin: mix4(b, o + 12, ns, true).ok_or(BAD)?, joints: mix4(b, o + 20, nj, false).ok_or(BAD)?, far, held: b[o + 30] != 0, near_arm: b[o + 31] != 0 };
        if far as usize >= nn || !near(&node.pos) {
            return Err(BAD);
        }
        nodes.push(node);
        o += 32;
    }
    let mut links = Vec::with_capacity(nl);
    for _ in 0..nl {
        let (i, j) = (spr_u16(b, o).ok_or(BAD)?, spr_u16(b, o + 2).ok_or(BAD)?);
        let v = spr_v3(b, o + 4).ok_or(BAD)?;
        if i as usize >= nn || j as usize >= nn || i == j || !(1e-3..1.0).contains(&v[0]) || !(0.0..=1.0).contains(&v[1]) || !(0.0..=1.0).contains(&v[2]) {
            return Err(BAD);
        }
        links.push((i, j, v[0], v[1], v[2]));
        o += 16;
    }
    let mut tris = Vec::with_capacity(nt);
    for k in 0..nt {
        let t = [0, 1, 2].map(|c| spr_u16(b, o + 6 * k + 2 * c).unwrap_or(u16::MAX));
        if t.iter().any(|&i| i as usize >= nn) {
            return Err(BAD);
        }
        tris.push(t);
    }
    o += tl;
    let mut caps = Vec::with_capacity(ncap);
    let mut arms = ncap;
    for k in 0..ncap {
        let a = b[o];
        let r = spr_f32(b, o + 28).ok_or(BAD)?;
        let c = SprCol { anchor: a, a: spr_v3(b, o + 4).ok_or(BAD)?, b: spr_v3(b, o + 16).ok_or(BAD)?, r };
        if a as usize >= nc || !near(&c.a) || !near(&c.b) || !(0.005..0.5).contains(&r) {
            return Err(BAD);
        }
        if arms == ncap && shapes[a as usize].contains("arm") | shapes[a as usize].contains("Arm") {
            arms = k;
        }
        caps.push(c);
        o += 32;
    }
    let mut pts = Vec::with_capacity(np);
    for _ in 0..np {
        let k = spr_u32(b, o).ok_or(BAD)?;
        let p = ClothPt { k, pos: spr_v3(b, o + 4).ok_or(BAD)?, nodes: mix4(b, o + 16, nn, true).ok_or(BAD)?, skin: mix4(b, o + 24, ns, true).ok_or(BAD)?, joints: ([255; 4], [0.0; 4]), share: spr_f32(b, o + 32).ok_or(BAD)? };
        if k as usize >= nv || !near(&p.pos) || !(0.0..=1.0).contains(&p.share) {
            return Err(BAD);
        }
        pts.push(p);
        o += 36;
    }
    let mut hinges = Vec::with_capacity(nh);
    for _ in 0..nh {
        let j = [0, 1, 2, 3].map(|c| spr_u16(b, o + 2 * c).unwrap_or(u16::MAX));
        let f = [0, 1, 2, 3, 4].map(|c| spr_f32(b, o + 8 + 4 * c).unwrap_or(f32::NAN));
        if j.iter().any(|&i| i as usize >= nn) || f.iter().any(|x| !(x.abs() <= 1.0)) || f[4] < 0.0 {
            return Err(BAD);
        }
        hinges.push((j, [f[0], f[1], f[2], f[3]], f[4]));
        o += 28;
    }
    // Wind never targets a held node, its immediate support ring, or an arm-contact exemption.
    let mut wind_free:Vec<bool>=nodes.iter().map(|n|!n.held&&!n.near_arm).collect();
    for &(i,j,_,_,_) in &links {let(i,j)=(i as usize,j as usize);if nodes[i].held{wind_free[j]=false}if nodes[j].held{wind_free[i]=false}}
    for t in &tris {if t.iter().any(|&i|nodes[i as usize].held){for &i in t{wind_free[i as usize]=false;}}}
    let c = SprCloth { fold: 0.0, wind_air:None,wind_free, light: Vec::new(), base: alloc::vec![SPR_ONE; nn], x: alloc::vec![[0.0; 3]; nn], px: alloc::vec![[0.0; 3]; nn], loc: alloc::vec![[0.0; 3]; nn], loc_prev: alloc::vec![[0.0; 3]; nn], shown: nodes.iter().map(|n| n.pos).collect(), turn: alloc::vec![SPR_ONE; nn], near: alloc::vec![Vec::new(); nn], restarts: 0, gear: ClothGear::default(), nodes, links, tris, hinges, caps, arms, pts };
    Ok(ClothFile { skin, shapes, c })
}

/// The blended bone matrix the game draws a point with.
fn mix_xf(m: &SprMix, a: &[SprXf]) -> SprXf {
    let mut r = SprXf { m: [[0.0; 3]; 3], t: [0.0; 3] };
    for s in 0..4 {
        if m.0[s] != 255 && m.1[s] > 0.0 {
            let x = &a[m.0[s] as usize];
            for i in 0..3 {
                r.m[i] = spr_add(r.m[i], spr_mul(x.m[i], m.1[s]));
            }
            r.t = spr_add(r.t, spr_mul(x.t, m.1[s]));
        }
    }
    r
}
/// `p` (bind space) moved by the spring joints.
fn mix_springs(m: &SprMix, p: [f32; 3], g: &[SprXf]) -> [f32; 3] {
    let mut d = p;
    for s in 0..4 {
        if m.0[s] != 255 && m.1[s] > 0.0 {
            d = spr_add(d, spr_mul(spr_sub(spr_apply(&g[m.0[s] as usize], p), p), m.1[s]));
        }
    }
    d
}
fn spr_inv(m: &SprM3) -> Option<SprM3> {
    let c = [spr_cross(m[1], m[2]), spr_cross(m[2], m[0]), spr_cross(m[0], m[1])];
    let det = spr_dot(m[0], c[0]);
    if !(det.abs() > 1e-3) {
        return None;
    }
    let d = 1.0 / det;
    Some([[c[0][0] * d, c[1][0] * d, c[2][0] * d], [c[0][1] * d, c[1][1] * d, c[2][1] * d], [c[0][2] * d, c[1][2] * d, c[2][2] * d]])
}

impl SprCloth {
    /// The turn of every node's own frame at the places `x` (rows: along its far neighbour, across, normal).
    fn frames(&self, x: &[[f32; 3]]) -> Vec<Option<SprM3>> {
        let mut n = alloc::vec![[0.0f32; 3]; self.nodes.len()];
        for t in &self.tris {
            let [a, b, c] = t.map(|i| x[i as usize]);
            let v = spr_cross(spr_sub(b, a), spr_sub(c, a));
            for &i in t {
                n[i as usize] = spr_add(n[i as usize], v);
            }
        }
        (0..n.len()).map(|i| {
            let n = spr_unit(n[i])?;
            let e = spr_sub(x[self.nodes[i].far as usize], x[i]);
            let t = spr_unit(spr_sub(e, spr_mul(n, spr_dot(n, e))))?;
            Some([t, spr_cross(n, t), n])
        }).collect()
    }

    fn init(mut self) -> Self {
        let rest: Vec<[f32; 3]> = self.nodes.iter().map(|n| n.pos).collect();
        self.base = self.frames(&rest).into_iter().map(|f| f.unwrap_or(SPR_ONE)).collect();
        for t in &self.tris {
            for (a, b) in [(0, 1), (1, 2), (2, 0), (1, 0), (2, 1), (0, 2)] {
                if !self.near[t[a] as usize].contains(&t[b]) {
                    self.near[t[a] as usize].push(t[b]);
                }
            }
        }
        self
    }

    /// Where the mesh was drawn before: skin and springs.
    fn old_places(&self, a: &[SprXf], g: &[SprXf], mut to: Vec<[f32; 3]>) -> Vec<[f32; 3]> {
        to.clear();
        to.extend(self.nodes.iter().map(|n| {
            let mut p = n.pos;
            if !n.held {
                p[0] *= 1.0 - self.fold;
            }
            spr_apply(&mix_xf(&n.skin, a), mix_springs(&n.joints, p, g))
        }));
        to
    }

    /// What never changes, worked out once.
    fn gear_up(&mut self) {
        let held = |i: u16| self.nodes[i as usize].held;
        self.gear.links = self.links.iter().map(|&(i, j, len, apart, draw)| {
            let (wi, wj) = match (held(i), held(j)) {
                (true, _) => (0.0, 1.0),
                (_, true) => (1.0, 0.0),
                _ => (0.5, 0.5),
            };
            ([i, j], [len, len * CLOTH_SLACK, apart, draw], [wi, wj])
        }).collect();
        self.gear.hinges = self.hinges.iter().filter_map(|&(j, f, k)| {
            let mut w = 0.0;
            for s in 0..4 {
                if !held(j[s]) {
                    w += f[s] * f[s];
                }
            }
            (w > 1e-3).then(|| (j, f, [0, 1, 2, 3].map(|s| if held(j[s]) { 0.0 } else { k * f[s] / w })))
        }).collect();
    }

    /// One 1/60 s step. `pull`: gravity (m/s^2), `hold`: pull towards the old place (1/s^2).
    fn step(&mut self, a: &[SprXf], g: &[SprXf], floor: Option<f32>, pull: f32, hold: f32) {
        if self.gear.links.is_empty() {
            self.gear_up();
        }
        let mut gear = core::mem::take(&mut self.gear);
        let old = self.old_places(a, g, core::mem::take(&mut gear.old));
        let mut caps = core::mem::take(&mut gear.caps);
        caps.clear();
        caps.extend(self.caps.iter().map(|c| (spr_apply(&a[c.anchor as usize], c.a), spr_apply(&a[c.anchor as usize], c.b), c.r + CLOTH_GAP)));
        gear.four.clear();
        for (k, c) in caps.chunks(4).enumerate() {
            let of = |f: &dyn Fn(&([f32; 3], [f32; 3], f32), usize) -> f32, none: f32| {
                let g = |i: usize| c.get(i).map_or(none, |x| f(x, 4 * k + i));
                v4(g(0), g(1), g(2), g(3))
            };
            let ab = |x: &([f32; 3], [f32; 3], f32)| spr_sub(x.1, x.0);
            let end = [0, 1, 2].map(|i| of(&|x, _| x.0[i], 0.0));
            let way = [0, 1, 2].map(|i| of(&|x, _| ab(x)[i], 0.0));
            let per = [0, 1, 2].map(|i| of(&|x, _| ab(x)[i] / spr_dot(ab(x), ab(x)).max(1e-9), 0.0));
            // a hair more than its reach: whether it is touched is decided by the exact sums
            let reach = |r: f32| (r + 1e-4) * (r + 1e-4);
            gear.four.push((end, way, per, of(&|x, n| if n < self.arms { reach(x.2) } else { -1.0 }, -1.0), of(&|x, _| reach(x.2), -1.0)));
        }
        let dt2 = SPR_STEP * SPR_STEP;
        let wind=self.wind_air.map(|v|envwind_next::cloth_delta(v,dt2));
        for i in 0..self.nodes.len() {
            let x = self.x[i];
            if self.nodes[i].held {
                (self.px[i], self.x[i]) = (x, old[i]);
                continue;
            }
            let mut v = spr_sub(x, self.px[i]);
            let slow = (1.0 - spr_len(v) / CLOTH_CALM).max(0.0);
            v = spr_mul(v, 1.0 - CLOTH_DRAG - 0.25 * slow);
            v = spr_add(v, spr_mul(spr_sub(old[i], x), hold * dt2));
            v[2] -= pull * dt2;
            if let Some(d)=wind {if self.wind_free[i]{v=spr_add(v,d);}}
            let l = spr_len(v);
            if l > CLOTH_FAST {
                v = spr_mul(v, CLOTH_FAST / l);
            }
            (self.px[i], self.x[i]) = (x, spr_add(x, v));
        }
        gear.x.clear();
        gear.x.extend(self.x.iter().map(|&x| v43(x)));
        for r in 0..CLOTH_ROUNDS {
            let x = &mut gear.x[..];
            for &([i, j], [len, low, apart, draw], [wi, wj]) in &gear.links {
                let (i, j) = (i as usize, j as usize);
                let d = x[j] - x[i];
                let e = (d * d).to();
                let l = spr_sqrt(e[0] + e[1] + e[2]);
                if l < 1e-6 {
                    continue;
                }
                let (to, k) = if l > len { (len, apart) } else { (low, if l > low { draw } else { 0.3 }) };
                let k = (l - to) / l * k;
                x[i] = x[i] + d * v4s(k * wi);
                x[j] = x[j] - d * v4s(k * wj);
            }
            for (j, f, k) in &gear.hinges {
                let j = j.map(|j| j as usize);
                let c = x[j[0]] * v4s(f[0]) + x[j[1]] * v4s(f[1]) + x[j[2]] * v4s(f[2]) + x[j[3]] * v4s(f[3]);
                for s in 0..4 {
                    x[j[s]] = x[j[s]] - c * v4s(k[s]);
                }
            }
            if r % 2 == 1 {
                self.touch(&mut gear, &caps, floor, r + 1 == CLOTH_ROUNDS);
            }
        }
        for (x, g) in self.x.iter_mut().zip(&gear.x) {
            *x = g.to3();
        }
        for i in 0..self.nodes.len() {
            if !self.x[i].iter().all(|c| c.is_finite()) {
                (self.x[i], self.px[i]) = (old[i], old[i]);
            }
            let an = &a[self.nodes[i].skin.0[0] as usize];
            self.loc_prev[i] = self.loc[i];
            self.loc[i] = spr_mtv(&an.m, spr_sub(self.x[i], an.t));
        }
        (gear.old, gear.caps) = (old, caps);
        self.gear = gear;
    }

    /// The nodes' turns at the places `x`, each evened out with its neighbours'.
    fn turns(&self, x: &[[f32; 3]]) -> Vec<Option<SprM3>> {
        let one: Vec<Option<SprM3>> = self.frames(x).iter().zip(&self.base).map(|(f, b)| f.as_ref().map(|f| spr_mtm(f, b))).collect();
        (0..one.len()).map(|i| {
            let (mut m, mut w) = ([[0.0f32; 3]; 3], 0.0);
            for (t, k) in core::iter::once((one[i].as_ref(), 1.0)).chain(self.near[i].iter().map(|&j| (one[j as usize].as_ref(), 0.5))) {
                if let Some(t) = t {
                    for r in 0..3 {
                        m[r] = spr_add(m[r], spr_mul(t[r], k));
                    }
                    w += k;
                }
            }
            if w == 0.0 {
                return None;
            }
            // the nearest pure turn, by its rows
            let a = spr_unit(m[0])?;
            let b = spr_unit(m[1])?;
            let c = spr_cross(a, b);
            let mid = spr_unit(spr_add(a, b))?;
            let dif = spr_unit(spr_sub(a, b))?;
            let h = core::f32::consts::FRAC_1_SQRT_2;
            Some([spr_mul(spr_add(mid, dif), h), spr_mul(spr_sub(mid, dif), h), spr_unit(c)?])
        }).collect()
    }

    /// Every free node a part of the way to where its neighbours, turned as they are, want it.
    fn smooth(&self, x: &[[f32; 3]], k: f32) -> Vec<[f32; 3]> {
        let t = self.turns(x);
        (0..x.len()).map(|i| {
            let (mut to, mut n) = ([0.0f32; 3], 0.0);
            if !self.nodes[i].held {
                for &j in &self.near[i] {
                    let j = j as usize;
                    if let (Some(a), Some(b)) = (&t[i], &t[j]) {
                        let d = spr_sub(self.nodes[i].pos, self.nodes[j].pos);
                        to = spr_add(to, spr_add(x[j], spr_mul(spr_add(spr_mv(a, d), spr_mv(b, d)), 0.5)));
                        n += 1.0;
                    }
                }
            }
            if n < 2.0 { x[i] } else { spr_add(x[i], spr_mul(spr_sub(spr_mul(to, 1.0 / n), x[i]), k)) }
        }).collect()
    }

    /// Free nodes out of the body shapes and up to the floor; what touches is slowed down.
    fn touch(&mut self, gear: &mut ClothGear, caps: &[([f32; 3], [f32; 3], f32)], floor: Option<f32>, last: bool) {
        for i in 0..self.nodes.len() {
            if self.nodes[i].held {
                continue;
            }
            let at = gear.x[i];
            let (p, arms) = ([at.xs(), at.ys(), at.zs()], !self.nodes[i].near_arm);
            let near = gear.four.iter().any(|(end, way, per, body, all)| {
                let v = [p[0] - end[0], p[1] - end[1], p[2] - end[2]];
                let t = v4dot(v, *per).max(v4s(0.0)).min(v4s(1.0));
                let d = [v[0] - way[0] * t, v[1] - way[1] * t, v[2] - way[2] * t];
                v4dot(d, d).lt(if arms { *all } else { *body }).bits() != 0
            });
            let mut x = at.to3();
            let mut on = false;
            if near {
                for (k, &(a, b, r)) in caps.iter().enumerate() {
                    if k >= self.arms && !arms {
                        break;
                    }
                    let ab = spr_sub(b, a);
                    let t = (spr_dot(spr_sub(x, a), ab) / spr_dot(ab, ab).max(1e-9)).clamp(0.0, 1.0);
                    let near = spr_add(a, spr_mul(ab, t));
                    let d = spr_sub(x, near);
                    let l = spr_len(d);
                    if l < r && l > 1e-6 {
                        x = spr_add(near, spr_mul(d, r / l));
                        on = true;
                    }
                }
            }
            if let Some(f) = floor {
                if x[2] < f + 0.012 && x[2] > f - 0.6 {
                    x[2] = f + 0.012;
                    on = true;
                }
            }
            if on {
                gear.x[i] = v43(x);
                if last {
                    self.px[i] = spr_add(self.px[i], spr_mul(spr_sub(x, self.px[i]), 0.35));
                }
            }
        }
    }

    /// From the old place, let fall.
    fn start(&mut self, a: &[SprXf], g: &[SprXf], floor: Option<f32>, pull: f32, hold: f32) {
        self.x = self.old_places(a, g, Vec::new());
        self.px = self.x.clone();
        for _ in 0..CLOTH_SETTLE {
            self.step(a, g, floor, pull, hold);
        }
        self.px = self.x.clone();
        self.loc_prev = self.loc.clone();
        self.show(a, g, 1.0);
    }

    /// What is drawn now: `alpha` of the way between the last two steps, on the anchors as they are now.
    fn show(&mut self, a: &[SprXf], g: &[SprXf], alpha: f32) {
        let old = core::mem::take(&mut self.gear.old);
        let old = self.old_places(a, g, old);
        for i in 0..self.nodes.len() {
            let (p, c) = (self.loc_prev[i], self.loc[i]);
            self.shown[i] = if self.nodes[i].held { old[i] } else { spr_apply(&a[self.nodes[i].skin.0[0] as usize], spr_add(p, spr_mul(spr_sub(c, p), alpha))) };
        }
        for _ in 0..2 {
            self.shown = self.smooth(&self.shown, CLOTH_SMOOTH);
        }
        let now = self.turns(&self.shown);
        for i in 0..self.nodes.len() {
            self.turn[i] = now[i].unwrap_or_else(|| mix_xf(&self.nodes[i].skin, a).m);
        }
        self.gear.old = old;
    }

    /// Takes the skin's triangles (corners counted like `ClothPt::k`): from now on the light goes by how the skin really lies. `rim(k)`: a corner
    /// that is no cloth (where at rest, bones, springs); a triangle with an unknown one is left out. How many triangles and such corners it uses.
    #[allow(dead_code)]
    fn skin(&mut self, tris: &[[u32; 3]], rim: &dyn Fn(u32) -> Option<([f32; 3], SprMix, SprMix)>) -> (usize, usize) {
        // Compatibility entry point for the old standalone pose checker, which lacks authored frames.
        self.skin_grouped(tris,rim,&|_|Some([0.0,0.0,1.0]))
    }
    fn skin_grouped(&mut self, tris: &[[u32; 3]], rim: &dyn Fn(u32) -> Option<([f32; 3], SprMix, SprMix)>, normal:&dyn Fn(u32)->Option<[f32;3]>) -> (usize, usize) {
        let mut cloth = alloc::vec![false; self.pts.iter().map(|p| p.k as usize + 1).max().unwrap_or(0)];
        for p in &self.pts {
            cloth[p.k as usize] = true;
        }
        let is = |k: u32| cloth.get(k as usize).copied().unwrap_or(false);
        // the corners: cloth, then the others
        let mut all: Vec<(u32, [f32; 3])> = self.pts.iter().map(|p| (p.k, p.pos)).collect();
        let mut far: Vec<u32> = tris.iter().filter(|t| t.iter().any(|&k| is(k))).flatten().copied().filter(|&k| k != u32::MAX && !is(k)).collect();
        far.sort_unstable();
        far.dedup();
        let far: Vec<(u32, ([f32; 3], SprMix, SprMix))> = far.iter().filter_map(|&k| Some((k, rim(k)?))).collect();
        all.extend(far.iter().map(|x| (x.0, x.1 .0)));
        // Weld the geometric UV duplicates only when their authored normals also agree. Opposite
        // membrane sides / hard edges need separate face accumulation, or their normals cancel.
        let frames: Vec<_> = all.iter().map(|&(k,p)|(p,normal(k))).collect();
        let (at, spots, _) = clothnorm212::groups(&frames);
        let places: Vec<_> = spots.into_iter().map(v43).collect();
        if places.len() > 65_535 {
            return (0, 0);
        }
        let mut of = alloc::vec![u32::MAX; all.iter().map(|p| p.0 as usize + 1).max().unwrap_or(0)];
        for (p, &at) in all.iter().zip(&at) {
            of[p.0 as usize] = at;
        }
        let mut wet = alloc::vec![false; places.len()];
        for &at in &at[..self.pts.len()] {
            wet[at as usize] = true;
        }
        let gear = &mut self.gear;
        gear.tris = tris.iter().filter_map(|t| {
            let t = t.map(|k| of.get(k as usize).copied().unwrap_or(u32::MAX));
            (t.iter().all(|&x| x != u32::MAX) && t.iter().any(|&x| wet[x as usize]) && t[0] != t[1] && t[1] != t[2] && t[2] != t[0]).then(|| t.map(|x| x as u16))
        }).collect();
        gear.rim = far.iter().zip(&at[self.pts.len()..]).filter(|(_, &at)| !wet[at as usize]).map(|(&(_, (p, m, j)), &at)| (at, p, m, j)).collect();
        gear.rim.dedup_by_key(|x| x.0);
        cloth_faces(&gear.tris, &places, &mut gear.faces);
        gear.seen = at[..self.pts.len()].iter().map(|&at| {
            let f = gear.faces[at as usize].to3();
            let l = spr_len(f);
            (at, if l > 1e-9 { [f[0] / l, f[1] / l, f[2] / l, l * CLOTH_FACE] } else { [0.0; 4] })
        }).collect();
        gear.place = places;
        gear.pts.clear();
        (gear.tris.len(), gear.rim.len())
    }

    /// The offsets of all points before the game's skinning, and their normals and tangents the same way into the light's words.
    fn points(&mut self, a: &[SprXf], g: &[SprXf], floor: Option<f32>, light: Option<&mut SprLight>) -> Vec<(u32, [f32; 3])> {
        let mut gear = core::mem::take(&mut self.gear);
        if gear.pts.is_empty() {
            let mut sprung = alloc::vec![false; light.as_ref().map_or(0, |l| l.out.len())];
            if let Some(l) = light.as_ref() {
                for p in &l.go[..l.own] {
                    sprung[p.k as usize] = true;
                }
            }
            for full in [true, false] {
                for (i, p) in self.pts.iter().enumerate().filter(|(_, p)| (p.share == 1.0) == full) {
                    let mut c = ClothGo { p: [p.pos[0], p.pos[1], p.pos[2], 0.0], n: [0.0; 4], t: [0.0; 4], node_w: [0.0; 4], skin_w: [0.0; 4], node: [255; 4], skin: [255; 4], face: [0.0; 4], i: i as u32, k: p.k, word: u32::MAX, head: 0, share: p.share, at: 0, plain: true };
                    if let Some(&(at, f)) = gear.seen.get(i) {
                        (c.at, c.face) = (at, f);
                    }
                    for (m, to, w) in [(&p.nodes, &mut c.node, &mut c.node_w), (&p.skin, &mut c.skin, &mut c.skin_w)] {
                        let mut n = 0;
                        for s in 0..4 {
                            if m.0[s] != 255 && m.1[s] > 0.0 {
                                (to[n], w[n]) = (m.0[s], m.1[s]);
                                n += 1;
                            }
                        }
                    }
                    if let Some(&(_, w, n, t, sign)) = self.light.get(i).filter(|_| light.is_some()) {
                        (c.n, c.t, c.word, c.head) = ([n[0], n[1], n[2], 0.0], [t[0], t[1], t[2], 0.0], w, lit_head(sign));
                        c.plain = p.share > 0.99 || !sprung.get(w as usize).copied().unwrap_or(false);
                    }
                    gear.pts.push(c);
                }
                if full {
                    gear.full = gear.pts.len();
                }
            }
            let many = |p: &ClothGo| (p.skin.iter().filter(|&&j| j != 255).count(), p.node.iter().filter(|&&j| j != 255).count());
            let full = gear.full;
            gear.pts[..full].sort_by_key(many);
            gear.pts[full..].sort_by_key(many);
        }
        spr_c4s(&mut gear.a, a);
        spr_c4s(&mut gear.g, g);
        gear.turn.clear();
        gear.turn.extend((0..self.nodes.len()).map(|i| ClothTurn { m: spr_c4(&self.turn[i], self.shown[i]), at: v43(self.nodes[i].pos) }));
        gear.missed = 0;
        let skin = light.is_some() && !gear.tris.is_empty();
        let mut fours = core::mem::take(&mut gear.fours);
        fours.clear();
        let mut r = core::mem::take(&mut gear.got);
        r.clear();
        let (full, part) = gear.pts.split_at(gear.full);
        for (b, whole) in full.chunks(4).map(|b| (b, true)).chain(part.chunks(4).map(|b| (b, false))) {
            let mut c = [v4s(0.0); 4];
            let (mut m, mut x, mut n, mut t, mut p, mut was, mut f) = ([c; 4], c, c, c, c, c, c);
            let (mut share, mut word, mut plain) = ([1.0f32; 4], [0u32; 4], [false; 4]);
            for (i, q) in b.iter().enumerate() {
                p[i] = V4::of(&q.p);
                // the blended bone matrix the game draws the point with
                c = [v4s(0.0); 4];
                for s in 0..4 {
                    if q.skin[s] == 255 {
                        break;
                    }
                    let (y, w) = (&gear.a[q.skin[s] as usize], v4s(q.skin_w[s]));
                    c = [c[0] + y[0] * w, c[1] + y[1] * w, c[2] + y[2] * w, c[3] + y[3] * w];
                }
                let (n0, t0) = (V4::of(&q.n), V4::of(&q.t));
                let (nx, ny, nz, tx, ty, tz) = (n0.xs(), n0.ys(), n0.zs(), t0.xs(), t0.ys(), t0.zs());
                for s in 0..4 {
                    if q.node[s] == 255 {
                        break;
                    }
                    let (y, w) = (&gear.turn[q.node[s] as usize], v4s(q.node_w[s]));
                    let d = p[i] - y.at;
                    x[i] = x[i] + (y.m[3] + c4mv(&y.m, d.xs(), d.ys(), d.zs())) * w;
                    n[i] = n[i] + c4mv(&y.m, nx, ny, nz) * w;
                    t[i] = t[i] + c4mv(&y.m, tx, ty, tz) * w;
                    if skin {
                        f[i] = f[i] + c4mv(&y.m, v4s(q.face[0]), v4s(q.face[1]), v4s(q.face[2])) * w;
                    }
                }
                if !whole {
                    // where it was drawn before: springs, then skin
                    let (o, j) = (p[i], &self.pts[q.i as usize].joints);
                    let mut d = o;
                    let g0 = v43([q.face[0], q.face[1], q.face[2]]);
                    let mut e = g0;
                    for s in 0..4 {
                        if j.0[s] != 255 && j.1[s] > 0.0 {
                            let y = &gear.g[j.0[s] as usize];
                            d = d + (c4mv(y, o.xs(), o.ys(), o.zs()) + y[3] - o) * v4s(j.1[s]);
                            e = e + (c4mv(y, g0.xs(), g0.ys(), g0.zs()) - g0) * v4s(j.1[s]);
                        }
                    }
                    f[i] = c4mv(&c, e.xs(), e.ys(), e.zs()) * v4s(1.0 - q.share) + f[i] * v4s(q.share);
                    was[i] = c4mv(&c, d.xs(), d.ys(), d.zs()) + c[3];
                    share[i] = q.share;
                    plain[i] = q.plain;
                    word[i] = light.as_ref().map_or(0, |l| l.out.get(q.word as usize).copied().unwrap_or(0));
                }
                m[i] = c;
            }
            // from here on number by number, four points at a time
            let col = [0, 1, 2, 3].map(|k| v4turn([m[0][k], m[1][k], m[2][k], m[3][k]]));
            let three = |a: [V4; 4]| {
                let a = v4turn(a);
                [a[0], a[1], a[2]]
            };
            let (mut x, mut n, mut t, p) = (three(x), three(n), three(t), three(p));
            let go = |v: [V4; 3]| [0, 1, 2].map(|r| col[0][r] * v[0] + col[1][r] * v[1] + col[2][r] * v[2]);
            if !whole {
                let (was, w) = (three(was), V4::of(&share));
                let o = v4s(1.0) - w;
                let (mut n1, mut t1) = lit_unpack(word);
                let (n0, t0) = (three([0, 1, 2, 3].map(|i| b.get(i).map_or(v4s(0.0), |q| V4::of(&q.n)))), three([0, 1, 2, 3].map(|i| b.get(i).map_or(v4s(0.0), |q| V4::of(&q.t)))));
                let f = plain.map(|x| if x { 1.0f32 } else { 0.0 });
                let first = V4::of(&f).gt(v4s(0.5));
                for r in 0..3 {
                    (n1[r], t1[r]) = (first.pick(n0[r], n1[r]), first.pick(t0[r], t1[r]));
                }
                let (n1, t1) = (go(n1), go(t1));
                for r in 0..3 {
                    x[r] = was[r] * o + x[r] * w;
                    n[r] = n1[r] * o + n[r] * w;
                    t[r] = t1[r] * o + t[r] * w;
                }
            }
            if let Some(f) = floor {
                x[2] = (x[2].lt(v4s(f + 0.004)) & x[2].gt(v4s(f - 0.6))).pick(v4s(f + 0.004), x[2]);
            }
            // the inverse of the blended matrix (`spr_inv`)
            let [c0, c1, c2, at] = col;
            let cross = |a: &[V4; 4], b: &[V4; 4]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let inv = [cross(&c1, &c2), cross(&c2, &c0), cross(&c0, &c1)];
            let det = c0[0] * inv[0][0] + c1[0] * inv[1][0] + c2[0] * inv[2][0];
            let ok = det.abs().gt(v4s(1e-3));
            let d = v4s(1.0) / det;
            let inv = inv.map(|r| r.map(|x| x * d));
            let y = [x[0] - at[0], x[1] - at[1], x[2] - at[2]];
            let d = [0, 1, 2].map(|r| v4dot(inv[r], y) - p[r]);
            let ok = (ok & v4dot(d, d).lt(v4s(9.0))).bits();
            let d = v4turn([d[0], d[1], d[2], v4s(0.0)]);
            for (i, q) in b.iter().enumerate() {
                if ok & (1 << i) != 0 {
                    r.push((q.k, d[i].to3()));
                } else {
                    gear.missed += 1;
                }
            }
            if skin {
                let x = v4turn([x[0], x[1], x[2], v4s(0.0)]);
                for (i, q) in b.iter().enumerate() {
                    gear.place[q.at as usize] = x[i];
                }
            }
            fours.push(ClothFour { n, t, face: three(f), inv, ok });
        }
        if let Some(l) = light {
            if skin {
                for (at, p, m, j) in &gear.rim {
                    gear.place[*at as usize] = v43(spr_apply(&mix_xf(m, a), mix_springs(j, *p, g)));
                }
                cloth_faces(&gear.tris, &gear.place, &mut gear.faces);
            }
            for (b, h) in full.chunks(4).chain(part.chunks(4)).zip(&fours) {
                let (mut n, mut t) = (h.n, h.t);
                if skin {
                    // from the way the nodes say it faces to the way it does, by the shortest turn
                    let now = v4turn([0, 1, 2, 3].map(|i| b.get(i).map_or(v4s(0.0), |q| gear.faces[q.at as usize])));
                    let soft = V4::of(&[0, 1, 2, 3].map(|i| b.get(i).map_or(0.0, |q| q.face[3])));
                    let (from, ok) = v4unit(h.face);
                    let (to, ok2) = v4unit([now[0] + from[0] * soft, now[1] + from[1] * soft, now[2] + from[2] * soft]);
                    let ok = ok & ok2;
                    let sum = [from[0] + to[0], from[1] + to[1], from[2] + to[2]];
                    let per = v4s(1.0) / (v4s(1.0) + v4dot(from, to)).max(v4s(1e-6));
                    let turn = |v: [V4; 3]| {
                        let (a, b) = (v4dot(sum, v) * per, v4dot(from, v) * v4s(2.0));
                        [0, 1, 2].map(|r| ok.pick(v[r] - sum[r] * a + to[r] * b, v[r]))
                    };
                    (n, t) = (turn(n), turn(t));
                }
                let (w, lit) = lit_pack(h.inv.map(|r| v4dot(r, n)), h.inv.map(|r| v4dot(r, t)), [0, 1, 2, 3].map(|i| b.get(i).map_or(0, |q| q.head)));
                for (i, q) in b.iter().enumerate().filter(|(_, q)| q.word != u32::MAX) {
                    if h.ok & lit & (1 << i) != 0 {
                        l.out[q.word as usize] = w[i];
                    } else {
                        l.lone(q.word);
                    }
                }
            }
        }
        gear.fours = fours;
        self.gear = gear;
        r
    }

    /// The longest link against its length: far over 1 = torn out of place.
    fn strain(&self) -> f32 {
        self.links.iter().map(|&(i, j, l, _, _)| spr_len(spr_sub(self.x[i as usize], self.x[j as usize])) / l).fold(0.0, f32::max)
    }
}
// cloth end

// wing-fast begin
use core::arch::x86_64 as sse;

#[inline(always)]
#[allow(unused_unsafe)]
fn spr_sqrt(x: f32) -> f32 {
    if x > 0.0 && x.is_finite() {
        // SAFETY: SSE is part of every x64 processor.
        unsafe { sse::_mm_cvtss_f32(sse::_mm_sqrt_ss(sse::_mm_set_ss(x))) }
    } else {
        0.0
    }
}

/// Four numbers at once.
#[derive(Clone, Copy)]
struct V4(sse::__m128);
#[inline(always)]
fn v4(a: f32, b: f32, c: f32, d: f32) -> V4 {
    V4(unsafe { sse::_mm_setr_ps(a, b, c, d) })
}
#[inline(always)]
fn v4s(a: f32) -> V4 {
    V4(unsafe { sse::_mm_set1_ps(a) })
}
#[inline(always)]
fn v43(a: [f32; 3]) -> V4 {
    v4(a[0], a[1], a[2], 0.0)
}
macro_rules! v4op {
    ($t:ident, $f:ident, $i:ident) => {
        impl core::ops::$t for V4 {
            type Output = V4;
            #[inline(always)]
            #[allow(unused_unsafe)]
            fn $f(self, o: V4) -> V4 {
                V4(unsafe { sse::$i(self.0, o.0) })
            }
        }
    };
}
v4op!(Add, add, _mm_add_ps);
v4op!(Sub, sub, _mm_sub_ps);
v4op!(Mul, mul, _mm_mul_ps);
v4op!(Div, div, _mm_div_ps);
v4op!(BitAnd, bitand, _mm_and_ps);
v4op!(BitOr, bitor, _mm_or_ps);
v4op!(BitXor, bitxor, _mm_xor_ps);
// SAFETY of all of these: SSE2 is part of every x64 processor; the loads and stores go through references.
#[allow(unused_unsafe)]
impl V4 {
    #[inline(always)]
    fn of(a: &[f32; 4]) -> V4 {
        V4(unsafe { sse::_mm_loadu_ps(a.as_ptr()) })
    }
    #[inline(always)]
    fn to(self) -> [f32; 4] {
        let mut r = [0.0f32; 4];
        unsafe { sse::_mm_storeu_ps(r.as_mut_ptr(), self.0) };
        r
    }
    #[inline(always)]
    fn to3(self) -> [f32; 3] {
        let r = self.to();
        [r[0], r[1], r[2]]
    }
    #[inline(always)]
    fn xs(self) -> V4 {
        V4(unsafe { sse::_mm_shuffle_ps::<0x00>(self.0, self.0) })
    }
    #[inline(always)]
    fn ys(self) -> V4 {
        V4(unsafe { sse::_mm_shuffle_ps::<0x55>(self.0, self.0) })
    }
    #[inline(always)]
    fn zs(self) -> V4 {
        V4(unsafe { sse::_mm_shuffle_ps::<0xAA>(self.0, self.0) })
    }
    #[inline(always)]
    fn zyx(self) -> V4 {
        V4(unsafe { sse::_mm_shuffle_ps::<0xC6>(self.0, self.0) })
    }
    #[inline(always)]
    fn sqrt(self) -> V4 {
        V4(unsafe { sse::_mm_sqrt_ps(self.0) })
    }
    #[inline(always)]
    fn min(self, o: V4) -> V4 {
        V4(unsafe { sse::_mm_min_ps(self.0, o.0) })
    }
    #[inline(always)]
    fn max(self, o: V4) -> V4 {
        V4(unsafe { sse::_mm_max_ps(self.0, o.0) })
    }
    #[inline(always)]
    fn abs(self) -> V4 {
        V4(unsafe { sse::_mm_andnot_ps(sse::_mm_set1_ps(-0.0), self.0) })
    }
    #[inline(always)]
    fn neg(self) -> V4 {
        self ^ v4s(-0.0)
    }
    #[inline(always)]
    fn lt(self, o: V4) -> V4 {
        V4(unsafe { sse::_mm_cmplt_ps(self.0, o.0) })
    }
    #[inline(always)]
    fn gt(self, o: V4) -> V4 {
        V4(unsafe { sse::_mm_cmpgt_ps(self.0, o.0) })
    }
    #[inline(always)]
    fn le(self, o: V4) -> V4 {
        V4(unsafe { sse::_mm_cmple_ps(self.0, o.0) })
    }
    /// Per number: where `self` (a mask) is set `a`, else `b`.
    #[inline(always)]
    fn pick(self, a: V4, b: V4) -> V4 {
        V4(unsafe { sse::_mm_or_ps(sse::_mm_and_ps(self.0, a.0), sse::_mm_andnot_ps(self.0, b.0)) })
    }
    #[inline(always)]
    fn bits(self) -> i32 {
        unsafe { sse::_mm_movemask_ps(self.0) }
    }
    /// 1 or -1 by the sign (0 counts as positive).
    #[inline(always)]
    fn sign(self) -> V4 {
        (self.lt(v4s(0.0)) & v4s(-0.0)) | v4s(1.0)
    }
    /// The whole part, as integers.
    #[inline(always)]
    fn int(self) -> sse::__m128i {
        unsafe { sse::_mm_cvttps_epi32(self.0) }
    }
    #[inline(always)]
    fn from_int(i: sse::__m128i) -> V4 {
        V4(unsafe { sse::_mm_cvtepi32_ps(i) })
    }
}
/// The sum of three products, in the order of `spr_dot`.
#[inline(always)]
fn v4dot(a: [V4; 3], b: [V4; 3]) -> V4 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline(always)]
#[allow(unused_unsafe)]
fn v4turn(r: [V4; 4]) -> [V4; 4] {
    unsafe {
        let (a, b) = (sse::_mm_unpacklo_ps(r[0].0, r[1].0), sse::_mm_unpackhi_ps(r[0].0, r[1].0));
        let (c, d) = (sse::_mm_unpacklo_ps(r[2].0, r[3].0), sse::_mm_unpackhi_ps(r[2].0, r[3].0));
        [V4(sse::_mm_movelh_ps(a, c)), V4(sse::_mm_movehl_ps(c, a)), V4(sse::_mm_movelh_ps(b, d)), V4(sse::_mm_movehl_ps(d, b))]
    }
}
/// A map by its columns: `c[0] x + c[1] y + c[2] z + c[3]`.
type SprC4 = [V4; 4];
#[inline(always)]
fn spr_c4(m: &SprM3, t: [f32; 3]) -> SprC4 {
    [v4(m[0][0], m[1][0], m[2][0], 0.0), v4(m[0][1], m[1][1], m[2][1], 0.0), v4(m[0][2], m[1][2], m[2][2], 0.0), v43(t)]
}
fn spr_c4s(to: &mut Vec<SprC4>, x: &[SprXf]) {
    to.clear();
    to.extend(x.iter().map(|x| spr_c4(&x.m, x.t)));
}
#[inline(always)]
fn c4mv(c: &SprC4, x: V4, y: V4, z: V4) -> V4 {
    c[0] * x + c[1] * y + c[2] * z
}

/// The packed place `q` (its three numbers, the fourth is left alone) moved by `d` (bind space); `inv`: steps of the packed form in a metre.
#[inline(always)]
#[allow(unused_unsafe)]
fn spr_put(d: V4, q: &[i32; 4], inv: V4) -> [i32; 4] {
    let z = d.zyx() * inv;
    let z = z + ((z & v4s(-0.0)) | v4s(0.5));
    let mut r = [0i32; 4];
    unsafe {
        let i = z.max(v4s(-1.0e9)).min(v4s(1.0e9)).int();
        let q = sse::_mm_add_epi32(sse::_mm_loadu_si128(q.as_ptr() as *const sse::__m128i), i);
        let q = sse::_mm_andnot_si128(sse::_mm_srai_epi32::<31>(q), q);
        let max = sse::_mm_setr_epi32(16_777_215, 16_777_215, 65_535, i32::MAX);
        let over = sse::_mm_cmpgt_epi32(q, max);
        let q = sse::_mm_or_si128(sse::_mm_and_si128(over, max), sse::_mm_andnot_si128(over, q));
        sse::_mm_storeu_si128(r.as_mut_ptr() as *mut sse::__m128i, q);
    }
    r
}
#[inline(always)]
fn spr_word(q: &[i32; 4]) -> u64 {
    let y = q[1] as u64;
    ((q[0] as u64) << 8) | (y & 255) | ((y & 0xff_ff00) << 24) | ((q[2] as u64) << 48)
}

/// One of `verts`, ready for `output`.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct SprRow {
    p: [f32; 4],
    w: [f32; 4],
    /// The packed place at rest, and which word it is.
    q: [i32; 4],
    j: [u8; 4],
    n: u8,
    /// Whether it may hang through the floor (`heavy_v`), and the anchor it is lifted by.
    low: bool,
    an: u8,
}
/// `verts` sorted by their number of joints; the ones the cloth writes come last.
#[derive(Default)]
struct SprRows {
    rows: Vec<SprRow>,
    end: [usize; 5],
    g: Vec<SprC4>,
}
impl SprRows {
    fn new(verts: &[SprVert], low: &[(u32, u8)], cloth: Option<&SprCloth>, rest: &[u64]) -> Self {
        // a point named twice: the last one counts, as before
        let mut last = alloc::vec![u32::MAX; rest.len()];
        for (i, v) in verts.iter().enumerate() {
            last[v.k as usize] = i as u32;
        }
        let mut under = alloc::vec![false; rest.len()];
        for p in cloth.iter().flat_map(|c| &c.pts) {
            under[p.k as usize] = true;
        }
        let mut lift = alloc::vec![(false, 0u8); verts.len()];
        for &(i, an) in low {
            lift[i as usize] = (true, an);
        }
        let mut all: [Vec<SprRow>; 5] = [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for (i, v) in verts.iter().enumerate() {
            let k = v.k as usize;
            if last[k] != i as u32 {
                continue;
            }
            let q = spr_unpack(rest[k]);
            let mut r = SprRow { p: [v.pos[0], v.pos[1], v.pos[2], 0.0], w: [0.0; 4], q: [q[0] as i32, q[1] as i32, q[2] as i32, v.k as i32], j: [0; 4], n: 0, low: lift[i].0, an: lift[i].1 };
            for s in 0..4 {
                if v.j[s] != 255 && v.w[s] > 0.0 {
                    (r.j[r.n as usize], r.w[r.n as usize]) = (v.j[s], v.w[s]);
                    r.n += 1;
                }
            }
            if under[k] {
                all[4].push(r);
            } else if r.n > 0 {
                all[r.n as usize - 1].push(r);
            }
        }
        let mut s = SprRows::default();
        for (k, a) in all.iter().enumerate() {
            s.rows.extend_from_slice(a);
            s.end[k] = s.rows.len();
        }
        s
    }

    /// Moves the points into `out`. `under`: only the ones the cloth writes too, else all the others. False: one went too far.
    fn go(&mut self, under: bool, g: &[SprXf], anchors: &[SprXf], floor: Option<f32>, inv: [f32; 3], far: f32, out: &mut [u64]) -> bool {
        spr_c4s(&mut self.g, g);
        let (e, r, g, inv) = (self.end, &self.rows, &self.g[..], v43(inv));
        if under {
            return r[e[3]..].iter().all(|r| {
                let r = core::slice::from_ref(r);
                match r[0].n {
                    0 | 1 => spr_rows::<1>(r, g, anchors, floor, inv, far, out),
                    2 => spr_rows::<2>(r, g, anchors, floor, inv, far, out),
                    3 => spr_rows::<3>(r, g, anchors, floor, inv, far, out),
                    _ => spr_rows::<4>(r, g, anchors, floor, inv, far, out),
                }
            });
        }
        spr_rows::<1>(&r[..e[0]], g, anchors, floor, inv, far, out)
            && spr_rows::<2>(&r[e[0]..e[1]], g, anchors, floor, inv, far, out)
            && spr_rows::<3>(&r[e[1]..e[2]], g, anchors, floor, inv, far, out)
            && spr_rows::<4>(&r[e[2]..e[3]], g, anchors, floor, inv, far, out)
    }
}
fn spr_rows<const N: usize>(rows: &[SprRow], g: &[SprC4], anchors: &[SprXf], floor: Option<f32>, inv: V4, far: f32, out: &mut [u64]) -> bool {
    let near = v4s(far / 3.0);
    for r in rows {
        let p = V4::of(&r.p);
        let (x, y, z) = (p.xs(), p.ys(), p.zs());
        let mut d = v4s(0.0);
        for s in 0..N {
            let c = &g[r.j[s] as usize];
            d = d + (c4mv(c, x, y, z) + c[3] - p) * v4s(r.w[s]);
        }
        if let (true, Some(f)) = (r.low, floor) {
            // see `heavy_lift`
            let (a, e) = (&anchors[r.an as usize], d.to3());
            let z = spr_dot(a.m[2], [r.p[0] + e[0], r.p[1] + e[1], r.p[2] + e[2]]) + a.t[2];
            if !(z >= f + 0.004 || z < f - 0.6) {
                d = v43(spr_add(e, spr_mul(a.m[2], f + 0.004 - z)));
            }
        }
        if (d * d).le(near).bits() & 7 != 7 {
            let e = d.to3();
            if !(spr_dot(e, e) <= far) {
                return false;
            }
        }
        let q = spr_put(d, &r.q, inv);
        out[r.q[3] as usize] = spr_word(&q);
    }
    true
}

/// A point of `SprLight::v`, ready for `turn`.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct LitPt {
    n: [f32; 4],
    t: [f32; 4],
    w: [f32; 4],
    j: [u8; 4],
    k: u32,
    /// The top two bits of its word.
    head: u32,
    /// The share of no joint.
    left: f32,
}
impl LitPt {
    fn new(v: &SprVert, k: u32, n: [f32; 3], t: [f32; 3], sign: f32) -> Self {
        let mut r = LitPt { n: [n[0], n[1], n[2], 0.0], t: [t[0], t[1], t[2], 0.0], w: [0.0; 4], j: [255; 4], k, head: lit_head(sign), left: 1.0 };
        let mut c = 0;
        for s in 0..4 {
            if v.j[s] != 255 && v.w[s] > 0.0 {
                (r.j[c], r.w[c]) = (v.j[s], v.w[s]);
                r.left -= v.w[s];
                c += 1;
            }
        }
        r
    }
    #[inline(always)]
    fn turned(&self, g: &[SprC4]) -> (V4, V4) {
        let (n0, t0) = (V4::of(&self.n), V4::of(&self.t));
        let (nx, ny, nz, tx, ty, tz) = (n0.xs(), n0.ys(), n0.zs(), t0.xs(), t0.ys(), t0.zs());
        let (mut n, mut t) = (v4s(0.0), v4s(0.0));
        for s in 0..4 {
            if self.j[s] == 255 {
                break;
            }
            let (c, w) = (&g[self.j[s] as usize], v4s(self.w[s]));
            n = n + c4mv(c, nx, ny, nz) * w;
            t = t + c4mv(c, tx, ty, tz) * w;
        }
        let l = v4s(self.left);
        (n + n0 * l, t + t0 * l)
    }
}
fn lit_head(sign: f32) -> u32 {
    (1 << 31) | if sign < 0.0 { 1 << 30 } else { 0 }
}
/// Turns up to four points and packs them; a word is missing where that can't be done.
#[inline(always)]
fn lit_four(p: &[LitPt], g: &[SprC4]) -> ([u32; 4], i32) {
    let (mut n, mut t, mut h) = ([v4s(0.0); 4], [v4s(0.0); 4], [0u32; 4]);
    for (i, p) in p.iter().enumerate().take(4) {
        (n[i], t[i]) = p.turned(g);
        h[i] = p.head;
    }
    let (n, t) = (v4turn(n), v4turn(t));
    lit_pack([n[0], n[1], n[2]], [t[0], t[1], t[2]], h)
}
/// `spr_unit` for four: the unit vectors, and where there is one.
#[inline(always)]
fn v4unit(a: [V4; 3]) -> ([V4; 3], V4) {
    let l = v4dot(a, a).sqrt();
    let r = v4s(1.0) / l;
    ([a[0] * r, a[1] * r, a[2] * r], l.gt(v4s(1e-7)) & l.le(v4s(f32::MAX)))
}
/// The two directions `pack_normal_frame` measures a tangent by, for the unit normal `n` (axes as in the stream).
#[inline(always)]
fn lit_basis(n: [V4; 3]) -> ([V4; 3], [V4; 3]) {
    let one = v4s(1.0);
    let s = n[2].sign();
    let a = v4s(-1.0) / (s + n[2]);
    let b = n[0] * n[1] * a;
    ([one + s * n[0] * n[0] * a, s * b, s.neg() * n[0]], [b, s + n[1] * n[1] * a, n[1].neg()])
}
/// The normal of two of its numbers (-1..1), before it gets its length.
#[inline(always)]
fn lit_open(u: V4, v: V4) -> [V4; 3] {
    let z = v4s(1.0) - u.abs() - v.abs();
    let t = z.neg().max(v4s(0.0)).min(v4s(1.0));
    [u + (t ^ (u.sign() & v4s(-0.0)).neg()), v + (t ^ (v.sign() & v4s(-0.0)).neg()), z]
}
/// Four normals and tangents (bind space, any length) as `pack_normal_frame` packs them, and in which places that worked.
#[inline(always)]
#[allow(unused_unsafe)]
fn lit_pack(n: [V4; 3], t: [V4; 3], head: [u32; 4]) -> ([u32; 4], i32) {
    use core::f32::consts::{FRAC_PI_2, PI};
    let (one, zero, max) = (v4s(1.0), v4s(0.0), v4s(f32::MAX));
    let (n, ok) = v4unit(n);
    let ok = ok & t[0].abs().le(max) & t[1].abs().le(max) & t[2].abs().le(max);
    let l = v4dot(n, t);
    let (t, has) = v4unit([t[0] - n[0] * l, t[1] - n[1] * l, t[2] - n[2] * l]);
    let (n, t) = ([n[2], n[1], n[0]], [t[2], t[1], t[0]]);
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    let (u, v) = (n[0] / l1, n[1] / l1);
    let back = n[2].lt(zero);
    let (u, v) = (back.pick((one - v.abs()) * u.sign(), u), back.pick((one - u.abs()) * v.sign(), v));
    let q = |x: V4| (((x + one) * v4s(0.5) * v4s(1023.0)) + v4s(0.5)).max(zero).min(v4s(1023.0)).int();
    let fq = |i: sse::__m128i| V4::from_int(i) / v4s(1023.0) * v4s(2.0) - one;
    let (qu, qv) = (q(u), q(v));
    let m = lit_open(fq(qu), fq(qv));
    let l = v4dot(m, m).sqrt().max(v4s(1e-12));
    let (b1, b2) = lit_basis([m[0] / l, m[1] / l, m[2] / l]);
    let (x, y) = (v4dot(t, b1).neg(), v4dot(t, b2));
    // `atan2_approx(y, x)`
    let (ax, ay) = (x.abs(), y.abs());
    let a = ax.min(ay) / ay.max(ax);
    let s = a * a;
    let r = ((v4s(-0.046_496_475) * s + v4s(0.159_314_22)) * s - v4s(0.327_622_76)) * s * a + a;
    let r = ay.gt(ax).pick(v4s(FRAC_PI_2) - r, r);
    let r = x.lt(zero).pick(v4s(PI) - r, r);
    let r = r ^ (y.lt(zero) & v4s(-0.0));
    let r = ay.max(ax).gt(zero).pick(r, zero);
    let qa = has.pick((r + v4s(PI)) / v4s(2.0 * PI) * v4s(1023.0) + v4s(0.5), v4s(512.0)).int();
    let mut w = [0u32; 4];
    unsafe {
        let qa = sse::_mm_and_si128(qa, sse::_mm_set1_epi32(1023));
        let r = sse::_mm_or_si128(sse::_mm_or_si128(qu, sse::_mm_slli_epi32::<10>(qv)), sse::_mm_slli_epi32::<20>(qa));
        let h = sse::_mm_loadu_si128(head.as_ptr() as *const sse::__m128i);
        sse::_mm_storeu_si128(w.as_mut_ptr() as *mut sse::__m128i, sse::_mm_or_si128(r, h));
    }
    (w, ok.bits())
}
/// `spr_cos` for four.
#[inline(always)]
fn v4cos(x: V4) -> V4 {
    let (o, x) = (v4s(1.0), x * x);
    o - x / v4s(2.0) * (o - x / v4s(12.0) * (o - x / v4s(30.0) * (o - x / v4s(56.0) * (o - x / v4s(90.0) * (o - x / v4s(132.0))))))
}
/// `unpack_normal_frame` for four: normals and tangents, bind space.
#[inline(always)]
#[allow(unused_unsafe)]
fn lit_unpack(w: [u32; 4]) -> ([V4; 3], [V4; 3]) {
    let f = |s: u32| v4(((w[0] >> s) & 1023) as f32, ((w[1] >> s) & 1023) as f32, ((w[2] >> s) & 1023) as f32, ((w[3] >> s) & 1023) as f32);
    let one = v4s(1.0);
    let (n, _) = v4unit(lit_open(f(0) / v4s(1023.0) * v4s(2.0) - one, f(10) / v4s(1023.0) * v4s(2.0) - one));
    let (b1, b2) = lit_basis(n);
    let h = (f(20) / v4s(1023.0) - v4s(0.5)) * v4s(core::f32::consts::PI);
    let (s, c) = (v4cos(v4s(core::f32::consts::FRAC_PI_2) - h), v4cos(h));
    let (k2, k1) = (v4s(2.0) * s * c, c * c - s * s);
    let (t, _) = v4unit([b2[0] * k2 - b1[0] * k1, b2[1] * k2 - b1[1] * k1, b2[2] * k2 - b1[2] * k1]);
    ([n[2], n[1], n[0]], [t[2], t[1], t[0]])
}

/// A point of the sheet, ready for `SprCloth::points`.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct ClothGo {
    p: [f32; 4],
    n: [f32; 4],
    t: [f32; 4],
    node_w: [f32; 4],
    skin_w: [f32; 4],
    /// The way the skin faces here at rest; the fourth: how much the nodes' turn counts against the triangles (an area).
    face: [f32; 4],
    node: [u8; 4],
    skin: [u8; 4],
    i: u32,
    k: u32,
    word: u32,
    head: u32,
    share: f32,
    /// Its place in `ClothGear::place`.
    at: u32,
    /// Its light starts from how it is at rest, not from what the springs made of it: full cloth, or no spring turns it (then what stands in
    /// `SprLight::out` is the cloth's own result of the frame before, and would be turned again and again).
    plain: bool,
}
/// Four points half done: normals, tangents and the way the skin should face, the inverse of what the game does, and which of the four are good.
#[derive(Clone, Copy)]
struct ClothFour {
    n: [V4; 3],
    t: [V4; 3],
    face: [V4; 3],
    inv: [[V4; 3]; 3],
    ok: i32,
}
#[derive(Clone, Copy)]
struct ClothTurn {
    m: SprC4,
    at: V4,
}
/// What the cloth works out once, and the memory it works in.
#[derive(Default)]
struct ClothGear {
    /// Two nodes; length, slack length, firmness apart, firmness of slack; how much of it each of the two gives way.
    links: Vec<([u16; 2], [f32; 4], [f32; 2])>,
    /// Four nodes, their numbers, how far each gives way.
    hinges: Vec<([u16; 4], [f32; 4], [f32; 4])>,
    x: Vec<V4>,
    old: Vec<[f32; 3]>,
    caps: Vec<([f32; 3], [f32; 3], f32)>,
    /// The body shapes four at a time: one end, the way to the other end, that divided by its square, reach squared (without arms, with them).
    four: Vec<([V4; 3], [V4; 3], [V4; 3], V4, V4)>,
    a: Vec<SprC4>,
    g: Vec<SprC4>,
    turn: Vec<ClothTurn>,
    /// The points; the first `full` are cloth and nothing else.
    pts: Vec<ClothGo>,
    full: usize,
    got: Vec<(u32, [f32; 3])>,
    /// Points that could not be worked out this time.
    missed: u32,
    /// The skin between the points: triangles of places (points at one spot are one place). Empty: the light turns with the nodes alone.
    tris: Vec<[u16; 3]>,
    /// The corners of these triangles that are no cloth: place, where at rest, bones, springs.
    rim: Vec<(u32, [f32; 3], SprMix, SprMix)>,
    /// Per point of the file: its place, and `ClothGo::face`.
    seen: Vec<(u32, [f32; 4])>,
    /// Where the places are now, and the sum of the triangles' directions there, by area.
    place: Vec<V4>,
    faces: Vec<V4>,
    fours: Vec<ClothFour>,
}
/// 12-26: the light on the cloth goes by the skin's own triangles.
pub static NATIVE_CLOTH_SKIN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// How much the nodes' turn counts against the triangles at their full size: it takes over where they fold together to nothing.
const CLOTH_FACE: f32 = 0.1;
#[inline(always)]
#[allow(unused_unsafe)]
fn v4cross(a: V4, b: V4) -> V4 {
    unsafe {
        let r = |x: V4| V4(sse::_mm_shuffle_ps::<0xC9>(x.0, x.0));
        r(a * r(b) - r(a) * b)
    }
}
fn cloth_faces(tris: &[[u16; 3]], place: &[V4], faces: &mut Vec<V4>) {
    faces.clear();
    faces.resize(place.len(), v4s(0.0));
    for t in tris {
        let [a, b, c] = t.map(|i| i as usize);
        let d = v4cross(place[b] - place[a], place[c] - place[a]);
        for i in [a, b, c] {
            faces[i] = faces[i] + d;
        }
    }
}
// wing-fast end

fn spr_unpack(r: u64) -> [u64; 3] {
    [(r >> 8) & 0xff_ffff, (r & 255) | ((r >> 24) & 0xff_ff00), r >> 48]
}
fn spr_pack(q: [u64; 3]) -> u64 {
    (q[0] << 8) | (q[1] & 255) | ((q[1] & 0xff_ff00) << 24) | (q[2] << 48)
}

/// The points of tail, ears, fingers and other moving parts, which can hang on spare bones the drawing module of the fur
/// coat poses in the player's own skeleton, in the same job as the hairs on them. Written here they'd be a pose apart from the hairs.
struct Hang {
    /// (moving part of the coat, slot of this outfit part, bone it stands for), chosen once the coat has said what it has.
    slots: Vec<(u16, u16, u16)>,
    /// Detail levels whose list is the near one, more or less. In another list our whole mesh hangs wrong, not only these parts: not drawn there.
    here: [bool; 3],
    /// All points of the stream.
    all: usize,
    /// Byte offsets in the vertex stream of the shares and the bone slots of the part's first point, and the size of a slot.
    w: usize,
    b: usize,
    size: usize,
    /// The part's first point in the stream, and how much further the light's first one lies (MAX = no light).
    start: u32,
    light: u32,
    /// The coat's moving parts these points were made for.
    list: Vec<u16>,
    pts: Vec<HangPt>,
    near: Vec<HangRow>,
    /// Points at the edge to the legs, by their place in the stream: only their slot changes.
    edge: Vec<(u32, HangRow)>,
    /// (slot of the spare bone, slots it takes over)
    thighs: Vec<(u32, Vec<u16>)>,
    gate: crate::fur_coat::Gate,
    /// Whether the slots stand for the pool's bones right now.
    fit: bool,
    on: bool,
    turns: u32,
    stuck: bool,
}
struct HangPt {
    /// Places in `out`, in the whole stream, and in the light's `out` (MAX = none).
    k: u32,
    at: u32,
    lit: u32,
    /// Slots and shares of the bones that move it before the part's own.
    s: Vec<(u32, f32)>,
    /// Where it lies at rest, with what the face does.
    pos: u64,
}
#[derive(Clone, Copy)]
struct HangRow {
    old: ([u32; 4], [u8; 4]),
    new: ([u32; 4], [u8; 4]),
}
impl Hang {
    /// The slots the mesh in this stream hangs on. None: can't be read.
    fn used(&self, stream: usize) -> Option<Vec<u16>> {
        let (n, w, b) = (self.all, stream + self.w, stream + self.b);
        if !cfg!(test) && (!nm_is_readable(w, n * 4) || !nm_is_readable(b, n * 4 * self.size)) {
            return None;
        }
        let mut on = [false; 1024];
        for i in 0..n {
            // SAFETY: checked above.
            let (s, w) = unsafe { self.row(stream, i as u32) };
            for k in (0..4).filter(|&k| w[k] > 0) {
                *on.get_mut(s[k] as usize)? = true;
            }
        }
        Some((0..1024u16).filter(|&k| on[k as usize]).collect())
    }
    fn reach(&self, stream: usize, write: bool) -> bool {
        // the checks write to the game's log, which a test doesn't have
        let ok = |at: usize, len: usize| cfg!(test) || if write { nm_is_writable(at, len) } else { nm_is_readable(at, len) };
        let last = self.pts.iter().map(|p| p.at as usize).chain(self.edge.iter().map(|e| e.0 as usize)).max().unwrap_or(0) + 1;
        ok(stream + self.w, last * 4) && ok(stream + self.b, last * 4 * self.size)
    }
    /// # Safety
    /// `reach` said yes for this stream.
    unsafe fn row(&self, stream: usize, at: u32) -> ([u32; 4], [u8; 4]) {
        let (w, b) = (stream + self.w + at as usize * 4, stream + self.b + at as usize * 4 * self.size);
        (if self.size == 4 { core::ptr::read_unaligned(b as *const [u32; 4]) } else { core::ptr::read_unaligned(b as *const [u8; 4]).map(u32::from) }, core::ptr::read_unaligned(w as *const [u8; 4]))
    }
    /// The rows as they are and as they'd be, and the biggest share that had no place. None: they can't be read or written that way.
    fn rows(&self, stream: usize) -> Option<(Vec<HangRow>, f32)> {
        if !self.reach(stream, false) {
            return None;
        }
        let mut lost = 0.0f32;
        let rows = self.pts.iter().map(|p| {
            // SAFETY: checked above.
            let old = unsafe { self.row(stream, p.at) };
            let (b, w, l) = crate::fur_coat::carry_row(core::array::from_fn(|i| (old.0[i], old.1[i])), &p.s)?;
            let b = crate::fur_coat::on_thigh(b, &self.thighs);
            lost = lost.max(l);
            (self.size == 4 || b.iter().all(|&x| x < 256)).then(|| HangRow { old, new: (b, quantize_weights_u8(w)) })
        }).collect::<Option<Vec<_>>>()?;
        Some((rows, lost))
    }
    fn put(&self, stream: usize, new: bool) -> bool {
        if self.near.len() != self.pts.len() || !self.reach(stream, true) {
            return false;
        }
        // SAFETY: inside our own vertex stream, checked above.
        unsafe {
            let rows = || self.pts.iter().map(|p| p.at).zip(&self.near).chain(self.edge.iter().map(|e| (e.0, &e.1)));
            if !rows().all(|(at, r)| self.row(stream, at) == if new { r.old } else { r.new }) {
                return false;
            }
            for (at, r) in rows() {
                let (b, w) = if new { r.new } else { r.old };
                let to = stream + self.b + at as usize * 4 * self.size;
                if self.size == 4 { core::ptr::write_unaligned(to as *mut [u32; 4], b) } else { core::ptr::write_unaligned(to as *mut [u8; 4], b.map(|x| x as u8)) }
                core::ptr::write_unaligned((stream + self.w + at as usize * 4) as *mut [u8; 4], w);
            }
        }
        true
    }
}

impl SpringSim {
    /// `t`: how the part's stream is laid out, `all`: its points.
    fn hang_init(mut self, b: &BuiltSoaVb, t: Option<SoaTemplate>, all: usize) -> Self {
        let Some(t) = t else { return self };
        let (cw, cb) = (b.channel_offsets[16] as usize, b.channel_offsets[20] as usize);
        let size = match (t.formats[20], t.strides[20]) { (3, 16) => 4usize, (_, 4) => 1, _ => 0 };
        if size == 0 || cw < 128 || cb < 128 || t.strides[16] != 4 {
            crate::log!("fur coat: comp[{}] keeps its moving parts as they are (slot format {}/{} bytes)", self.comp, t.formats[20], t.strides[20]);
            return self;
        }
        // the light's `out` starts this many points after the stream's first
        let light = self.light.as_ref().and_then(|l| (0..3).find(|&c| l.at[c] != 0 && b.frames[c] != 0).map(|c| ((l.at[c] - b.frames[c] as usize) / 4) as u32)).unwrap_or(u32::MAX);
        let start = ((self.off - b.channel_offsets[0] as usize) / 8) as u32;
        self.hang = Some(Hang { slots: Vec::new(), here: [true; 3], all, w: cw, b: cb, size, start, light, list: Vec::new(), pts: Vec::new(), near: Vec::new(), edge: Vec::new(), thighs: Vec::new(), gate: Default::default(), fit: false, on: false, turns: 0, stuck: false });
        self
    }
    /// The coat's moving parts that move points of this outfit part, the ones with the most points first.
    fn hang_parts(&self, list: &[u16]) -> Vec<u16> {
        let mut n = alloc::vec![0usize; list.len()];
        for v in &self.verts {
            for x in (0..4).filter(|&x| v.j[x] != 255 && v.w[x] > 0.0) {
                if let Some(k) = list.iter().position(|&l| l == self.joints[v.j[x] as usize].src) {
                    n[k] += 1;
                }
            }
        }
        let mut o: Vec<u16> = (0..list.len() as u16).filter(|&k| n[k as usize] > 0).collect();
        o.sort_by_key(|&k| core::cmp::Reverse(n[k as usize]));
        o
    }
    /// Finds the points, once `slots` are chosen.
    fn hang_points(&mut self, h: &mut Hang, list: &[u16]) {
        h.list = list.to_vec();
        h.pts.clear();
        h.near.clear();
        let mut on = alloc::vec![u32::MAX; self.rest.len()];
        for (i, v) in self.verts.iter().enumerate() {
            on[v.k as usize] = i as u32;
        }
        let mut taken = alloc::vec![false; self.rest.len()];
        for p in self.cloth.iter().flat_map(|c| &c.pts) {
            taken[p.k as usize] = true;
        }
        let slot = |j: u8| list.iter().position(|&l| l == self.joints[j as usize].src).and_then(|k| h.slots.iter().find(|s| s.0 as usize == k)).map(|s| s.1 as u32);
        let (mut left, mut lit_n) = (0usize, 0usize);
        for (i, v) in self.verts.iter().enumerate() {
            if on[v.k as usize] != i as u32 || taken[v.k as usize] {
                continue;
            }
            let (mut s, mut other): (Vec<(u32, f32)>, f32) = (Vec::new(), 0.0);
            for n in (0..4).filter(|&n| v.j[n] != 255 && v.w[n] > 0.0) {
                match slot(v.j[n]) { Some(x) => s.push((x, v.w[n])), None => other += v.w[n] }
            }
            // moved by something the coat doesn't know: written as before
            if s.is_empty() || other > 0.02 {
                left += 1;
                continue;
            }
            let at = h.start + v.k;
            let lit = at.checked_sub(h.light).filter(|&x| self.light.as_ref().is_some_and(|l| (x as usize) < l.rest.len())).unwrap_or(u32::MAX);
            lit_n += (lit != u32::MAX) as usize;
            h.pts.push(HangPt { k: v.k, at, lit, s, pos: self.rest[v.k as usize] });
        }
        let all = h.pts.len();
        match if all > 0 { h.rows(self.cpu) } else { None } {
            Some((r, lost)) => {
                h.near = r;
                let mine: Vec<u32> = h.pts.iter().map(|p| p.at).collect();
                let mut inside = alloc::vec![false; h.all];
                mine.iter().for_each(|&a| inside[a as usize] = true);
                h.edge = if h.thighs.is_empty() || h.used(self.cpu).is_none() { Vec::new() } else {
                    (0..h.all as u32).filter(|&a| !inside[a as usize]).filter_map(|a| {
                        // SAFETY: `used` said it can be read.
                        let old = unsafe { h.row(self.cpu, a) };
                        let b = crate::fur_coat::on_thigh(old.0, &h.thighs);
                        (b != old.0).then_some((a, HangRow { old, new: (b, old.1) }))
                    }).collect()
                };
                crate::log!("fur coat: comp[{}] {} points at the edge to the legs follow the legs' bones", self.comp, h.edge.len());
                crate::log!("fur coat: comp[{}] {all} points of moving parts can hang on {} of the player's bones ({lit_n} with light, {left} stay, biggest share without a place {lost:.3})", self.comp, h.slots.len());
            }
            None => {
                h.pts.clear();
                crate::log!("fur coat: comp[{}] {all} points of moving parts can't hang on the player's bones, {left} others", self.comp);
            }
        }
    }
    /// Hangs them on their bones, or takes them off again. Called right before the points are written.
    fn hang_turn(&mut self) -> bool {
        let able = self.fold.is_empty();
        let Some(mut h) = self.hang.take() else { return false };
        let want = h.gate.look(self.coat_carried, able && h.fit && !h.pts.is_empty());
        let change = want != h.on && !h.stuck;
        if change {
            let mine = rd_chk::<usize>(self.owner + nm::SGA_BUF_CPU_PTR) == Some(self.cpu) && rd_chk::<usize>(self.owner + nm::SGA_BUF_GPU_ADDR) == Some(self.gpu);
            if !mine || !h.put(self.cpu, want) {
                crate::log!("fur coat: comp[{}] the points of moving parts are not as expected, left alone from now on (on={})", self.comp, h.on);
                h.stuck = true;
                self.hang = Some(h);
                return false;
            }
            h.on = want;
            h.turns += 1;
            if h.turns <= 40 {
                crate::log!("fur coat: comp[{}] moving parts {} the player's bones (change {})", self.comp, if want { "on" } else { "off" }, h.turns);
            }
        }
        self.hang = Some(h);
        change
    }
}

#[cfg(test)]
mod hang_tests {
    use super::*;
    #[test]
    fn points_change_over_on_a_copy_and_back() {
        for size in [4usize, 1] {
            // 40 points: shares at 256, slots at 1024, everything else 0xAB
            let mut m = alloc::vec![0xABu8; 4096];
            for i in 0..40 {
                m[256 + 4 * i..260 + 4 * i].copy_from_slice(&[200, 55, 0, 0]);
                for (k, s) in [185u32, 25, 185, 185].into_iter().enumerate() {
                    m[1024 + (4 * i + k) * size..1024 + (4 * i + k + 1) * size].copy_from_slice(&s.to_le_bytes()[..size]);
                }
            }
            let before = m.clone();
            let at = m.as_mut_ptr() as usize;
            let mut h = Hang { slots: alloc::vec![(0, 8, 0), (1, 33, 0)], here: [true; 3], all: 40, w: 256, b: 1024, size, start: 0, light: u32::MAX, list: Vec::new(), near: Vec::new(), edge: Vec::new(), thighs: Vec::new(), gate: Default::default(), fit: true, on: false, turns: 0, stuck: false,
                pts: [3u32, 7, 39].map(|k| HangPt { k, at: k, lit: u32::MAX, s: alloc::vec![(8, 0.5), (33, 0.1)], pos: 0 }).into() };
            assert_eq!(h.used(at).unwrap(), [25, 185]);
            h.near = h.rows(at).unwrap().0;
            h.edge = alloc::vec![(20, HangRow { old: ([185, 25, 185, 185], [200, 55, 0, 0]), new: ([185, 9, 185, 185], [200, 55, 0, 0]) })];
            assert!(!h.put(at, false)); // it isn't on yet
            assert!(h.put(at, true) && !h.put(at, true));
            assert_eq!(unsafe { h.row(at, 20) }, ([185, 9, 185, 185], [200, 55, 0, 0]));
            let (b, w) = unsafe { h.row(at, 7) };
            assert_eq!(b, [8, 185, 33, 25]);
            assert_eq!(w.iter().map(|&x| x as u32).sum::<u32>(), 255);
            assert!((w[0] as i32 - 128).abs() <= 1 && (w[1] as i32 - 80).abs() <= 1 && (w[2] as i32 - 26).abs() <= 1, "{w:?}");
            let now = core::hint::black_box(&m).clone();
            assert!((0..4096).filter(|&i| now[i] != before[i]).all(|i| [3usize, 7, 20, 39].iter().any(|k| (256 + 4 * k..260 + 4 * k).contains(&i) || (1024 + 4 * k * size..1024 + 4 * (k + 1) * size).contains(&i))));
            assert!(h.put(at, false));
            assert_eq!(core::hint::black_box(&m), &before);
            m[256 + 28] = 9; // someone else changed a point: hands off, all of them
            let was = m.clone();
            assert!(!h.put(m.as_mut_ptr() as usize, true));
            assert_eq!(m, was);
        }
    }
}

struct SpringSim {
    hang: Option<Hang>,
    coat_carried: u64, // when the drawing module last posed those bones
    wind_air:Option<[f32;3]>,wind_eligible:bool,
    owner: usize,
    cpu: usize,
    gpu: usize,
    off: usize,
    model: usize,
    comp: usize,
    inv: [f32; 3],
    rest: Vec<u64>,
    out: Vec<u64>,
    verts: Vec<SprVert>,
    joints: Vec<SprJoint>,
    cols: Vec<SprCol>,
    pairs: Vec<(u16, f32)>,
    /// 12-26: height of the floor under the body (sim space), and the vertices that hang on heavy joints: (which of `verts`, anchor).
    floor: Option<f32>,
    heavy_v: Vec<(u32, u8)>,
    light: Option<SprLight>,
    cloth: Option<SprCloth>,
    anchor_slot: Vec<u16>,
    /// 12-26: the game's bone id of a body shape (0 = by `anchor_slot`).
    anchor_id: Vec<u32>,
    /// 12-26: for the game's finger bones: the anchor that is their hand (255 = no finger). While the game doesn't move the bone it goes with the hand.
    anchor_of: Vec<u8>,
    /// 12-26: what the mood does to each joint, bind space.
    mood_m: Vec<Option<SprM3>>,
    mood_firm: f32,
    cosmetic_cadence:avatar_quality::Schedule,
    finger_bad: u32,
    anchor_bone: Vec<(u32, usize)>,
    skel: usize,
    bind_p: Vec<Option<[f32; 3]>>,
    bind_r: Vec<Option<[f32; 4]>>,
    a_q: Vec<[f32; 4]>,
    a_t: Vec<[f32; 3]>,
    p_q: Vec<[f32; 4]>,
    p_t: Vec<[f32; 3]>,
    cur: Vec<[f32; 3]>,
    prev: Vec<[f32; 3]>,
    /// 12-18: `cur` / `prev` relative to the joint's anchor at that step, for the shown blend.
    loc: Vec<[f32; 3]>,
    loc_prev: Vec<[f32; 3]>,
    xf: Vec<SprXf>,
    coat_w: Option<[f32; FACE_N]>, // the shares of face and breathing in the drawn points
    coat_g: Vec<SprXf>, // the turns the drawn points were made with (empty = at rest)
    acc: f32,
    last: u64,
    live: bool,
    idle: bool,
    /// 12-20: blink offsets (stream vertex, offset in stream units at full blink).
    blink: Vec<(u32, [f32; 3])>,
    frames: u32,
    steps: u32,
    resets: u32,
    min_cos: f32,
    /// 12-22: anchors that are hands (they turn faster than the body), and resets of single anchors.
    anchor_hand: Vec<bool>,
    part_resets: u32,
    /// far-copy: (owner, cpu, gpu) of the far copy's vertices, same layout (0 = none).
    mirror: (usize, usize, usize),
    /// first person: the points (of `out`) drawn at `fold_to` in the near copy.
    fold: Vec<u32>,
    fold_to: u64,
    /// 12-26: `verts` ready for `output` (made at its first call).
    rows: SprRows,
    /// faces: points with face shapes (stream vertex, first record, records) and the records (shape, offset in stream units).
    face_v: Vec<(u32, u32, u32)>,
    face_r: Vec<(u8, [f32; 3])>,
    /// Present and actually mapped on this part, not merely declared in a sidecar header.
    speech_caps: u8,
}

impl SpringSim {
    fn new(owner: usize, model: usize, b: &BuiltSoaVb, order: &[u32], a: &GlbAsset, map: &[u16], comp: usize) -> Option<Self> {
        let guard = NATIVE_SPRINGS_FILE.lock();
        let f: &[u8] = guard.as_ref()?.as_slice();
        let refuse = |why: String| -> Option<Self> {
            crate::log!("springs comp[{comp}]: {why}; no springs on this part");
            None
        };
        if f.len() < 32 || f[0..4] != *b"MSPR" || spr_u32(f, 4) != Some(1) {
            return refuse(String::from("not a version 1 springs file"));
        }
        let hd: Vec<usize> = (0..6).map(|k| spr_u32(f, 8 + 4 * k).unwrap_or(0) as usize).collect();
        let (nv, nj, nc, na, nr, nq) = (hd[0], hd[1], hd[2], hd[3], hd[4], hd[5]);
        let need = 32 + 32 * na + 64 * nj + 32 * nc + 8 * nq + 24 * nr;
        let blk = if f.len() >= need + 8 && f[need..need + 4] == *b"BLNK" { spr_u32(f, need + 4).unwrap_or(0) as usize } else { usize::MAX };
        let blink_ok = blk != usize::MAX && f.len() == need + 8 + 16 * blk;
        if (f.len() != need && !blink_ok) || nj == 0 || nj > 254 || na == 0 || na > 255 || nc > 255 {
            return refuse(alloc::format!("springs file size {} does not match its header ({need})", f.len()));
        }
        if nv != a.positions.len() {
            return refuse(alloc::format!("springs file is for {nv} vertices, the model has {}", a.positions.len()));
        }
        let mut o = 32;
        let mut names: Vec<String> = Vec::with_capacity(na);
        for _ in 0..na {
            let raw = &f[o..o + 32];
            let end = raw.iter().position(|&c| c == 0).unwrap_or(32);
            names.push(String::from(core::str::from_utf8(&raw[..end]).ok()?));
            o += 32;
        }
        // joints, file order (parents first)
        let mut fk: Vec<u8> = Vec::with_capacity(nj);
        let mut fj: Vec<(i16, u8, [f32; 3], [f32; 3], f32, f32, f32, [f32; 3], u16, u16, f32)> = Vec::with_capacity(nj);
        for i in 0..nj {
            let parent = spr_u16(f, o)? as i16;
            let anchor = f[o + 2];
            let head = spr_v3(f, o + 4)?;
            let tail = spr_v3(f, o + 16)?;
            let (stiff, drag, gpow) = (spr_f32(f, o + 28)?, spr_f32(f, o + 32)?, spr_f32(f, o + 36)?);
            let gdir = spr_v3(f, o + 40)?;
            let (p0, pn) = (spr_u16(f, o + 56)?, spr_u16(f, o + 58)?);
            let lim = spr_f32(f, o + 60)?;
            if parent >= i as i16 || parent < -1 || anchor as usize >= na || p0 as usize + pn as usize > nq {
                return refuse(alloc::format!("joint {i} in the springs file is malformed"));
            }
            fj.push((parent, anchor, head, tail, stiff, drag, gpow, gdir, p0, pn, lim));
            fk.push(f[o + 3]);
            o += 64;
        }
        let mut fc: Vec<(u8, [f32; 3], [f32; 3], f32)> = Vec::with_capacity(nc);
        for i in 0..nc {
            let anchor = f[o];
            if anchor as usize >= na {
                return refuse(alloc::format!("collider {i} in the springs file is malformed"));
            }
            fc.push((anchor, spr_v3(f, o + 4)?, spr_v3(f, o + 16)?, 0.0));
            o += 32;
        }
        let mut fq: Vec<(u16, f32)> = Vec::with_capacity(nq);
        for i in 0..nq {
            let c = spr_u16(f, o)?;
            let reach = spr_f32(f, o + 4)?;
            if c as usize >= nc {
                return refuse(alloc::format!("collider pair {i} in the springs file is malformed"));
            }
            fq.push((c, reach));
            o += 8;
        }
        let own = names.len();
        let mut heavy: Vec<Option<SprHeavy>> = alloc::vec![None; nj];
        if NATIVE_WEIGHT.load(core::sync::atomic::Ordering::Relaxed) {
            if let Some(w) = NATIVE_WEIGHT_FILE.lock().as_ref() {
                match weight_apply(w, f.len(), &mut names, &mut fj, &mut fc, &mut fq) {
                    Ok(h) => heavy = h,
                    Err(why) => crate::log!("springs comp[{comp}]: the weight file {why}, wings and tail move as before"),
                }
            }
        }
        // the points of the springs file, then those of the hands file
        let mut fv: Vec<SprFileVert> = Vec::with_capacity(nr + 1200);
        for r in 0..nr {
            let ro = o + 24 * r;
            let b4 = |k: usize| [f[ro + k], f[ro + k + 1], f[ro + k + 2], f[ro + k + 3]];
            fv.push((spr_u32(f, ro)?, spr_v3(f, ro + 4)?, b4(16), b4(20)));
        }
        let weight_end = names.len();
        let mut drive = alloc::vec![255u8; nj];
        if NATIVE_FINGERS.load(core::sync::atomic::Ordering::Relaxed) {
            if let Some(h) = NATIVE_HANDS_FILE.lock().as_ref() {
                match hands_apply(h, nv, &mut names, &mut fj, &mut fk, &mut fv) {
                    Ok(d) => drive = d,
                    Err(why) => crate::log!("springs comp[{comp}]: the hands file {why}, the hands stay stiff"),
                }
            }
        }
        // the cloth file's bones (as the part draws them), then its body shapes (the game's own bones)
        let cloth_at = names.len();
        let mut shape_at = usize::MAX;
        let mut cloth: Option<ClothFile> = None;
        if NATIVE_CLOTH.load(core::sync::atomic::Ordering::Relaxed) {
            if let Some(b) = NATIVE_CLOTH_FILE.lock().as_ref() {
                match cloth_read(b, nv, nj) {
                    Ok(c) if names.len() + c.skin.len() + c.shapes.len() <= 255 => {
                        names.extend(c.skin.iter().cloned());
                        shape_at = names.len();
                        names.extend(c.shapes.iter().cloned());
                        cloth = Some(c);
                    }
                    Ok(_) => crate::log!("springs comp[{comp}]: the cloth file holds too many bones, the wing's sheet as before"),
                    Err(why) => crate::log!("springs comp[{comp}]: the cloth file {why}, the wing's sheet as before"),
                }
            }
        }
        let (nj, nr) = (fj.len(), fv.len());
        let mut wind_locked=[false;255];
        if let Some(f)=&cloth {
            for n in f.c.nodes.iter().filter(|n|n.held) {
                for h in 0..4 { let j=n.joints.0[h];if j!=255 && n.joints.1[h]>0.0{wind_locked[j as usize]=true;} }
            }
        }
        let sheet_was_authored=cloth.is_some() || NATIVE_CLOTH_FILE.lock().is_some();
        for i in 0..nj {
            // Facial/driven or unknown chains must not inherit our force through a spring ancestor.
            if fk[i]>4 || drive.get(i).copied().unwrap_or(255)!=255 {wind_locked[i]=true;}
            if fk[i]==4 {
                let a=names[fj[i].1 as usize].as_str();
                let independent=["Spine","Spine0","Spine1","Spine2","Spine3","Spine4","Spine5","Chest","UpperChest"].iter().any(|x|a.eq_ignore_ascii_case(x));
                if sheet_was_authored || !independent {wind_locked[i]=true;}
            }
        }
        for i in (0..nj).rev(){let p=fj[i].0;if wind_locked[i]&&p>=0{wind_locked[p as usize]=true;}}
        // Block descendants of unrecognised/face/finger chains, even if a child happens to have
        // an eligible kind. Do not block an unrelated leaf just because an ancestor holds a pin.
        let mut wr=[0u8;255];let mut wl=[0u8;255];let mut longest=[0u8;255];
        for i in 0..nj {
            let p=fj[i].0;
            if p>=0 {wr[i]=wr[p as usize];wl[i]=wl[p as usize].saturating_add(1);}
            else {wr[i]=i as u8;wl[i]=1;}
            let r=wr[i] as usize;longest[r]=longest[r].max(wl[i]);
        }
        for i in 0..nj {if longest[wr[i] as usize]>20 {wind_locked[i]=true;}}
        let mut unsafe_chain=[false;255];let mut wind_depth=[0u8;255];
        for i in 0..nj {let p=fj[i].0;unsafe_chain[i]=fk[i]>4 || drive.get(i).copied().unwrap_or(255)!=255 || (p>=0&&unsafe_chain[p as usize]);
            if p>=0 && fk[p as usize]<=4 && !wind_locked[p as usize] && !unsafe_chain[p as usize]{wind_depth[i]=wind_depth[p as usize].saturating_add(1);}
        }
        heavy.resize(nj, None);
        let moods = mood_joints(&fj, &fk, &names, cloth.is_none() && NATIVE_CLOTH_FILE.lock().is_none());
        let (na, nc) = (names.len(), fc.len());
        // this part's vertices: built stream position channel, checked against the file
        let n = b.vert_count as usize;
        let ch0 = b.channel_offsets[0] as usize;
        if order.len() != n || ch0 < 128 || ch0 + n * 8 > b.bytes.len() || b.bytes.len() < 128 {
            return refuse(String::from("unexpected vertex stream layout"));
        }
        let hf = |w: usize| f32::from_le_bytes(b.bytes[w * 4..w * 4 + 4].try_into().unwrap_or([0; 4]));
        let lo = [hf(24), hf(25), hf(26)];
        let sc = [hf(28), hf(29), hf(30)];
        let mut inv = [0.0f32; 3];
        for i in 0..3 {
            inv[i] = 1.0 / sc[i];
            if !inv[i].is_finite() || !lo[i].is_finite() {
                return refuse(String::from("vertex stream has no usable position scale"));
            }
        }
        let word = |k: usize| u64::from_le_bytes(b.bytes[ch0 + k * 8..ch0 + k * 8 + 8].try_into().unwrap_or([0; 8]));
        let mut local = alloc::vec![u32::MAX; nv];
        for (k, &id) in order.iter().enumerate() {
            if (id as usize) < nv {
                local[id as usize] = k as u32;
            }
        }
        let mut verts: Vec<SprVert> = Vec::new();
        let (mut bad, mut worst) = (0usize, 0.0f32);
        for r in 0..nr {
            let (idx, pos, js, ws) = fv[r];
            let idx = idx as usize;
            if idx >= nv || js.iter().any(|&j| j != 255 && j as usize >= nj) {
                return refuse(alloc::format!("vertex record {r} in the springs file is malformed"));
            }
            let k = local[idx];
            if k == u32::MAX {
                continue;
            }
            let q = spr_unpack(word(k as usize));
            let vs = [lo[0] + q[0] as f32 * sc[0], lo[1] + q[1] as f32 * sc[1], lo[2] + q[2] as f32 * sc[2]];
            let bind = [vs[2], vs[1], vs[0]];
            let d = spr_len(spr_sub(bind, pos));
            worst = worst.max(d);
            if d > 0.002 {
                bad += 1;
            }
            let mut w = [0.0f32; 4];
            for s in 0..4 {
                w[s] = if js[s] == 255 { 0.0 } else { ws[s] as f32 / 255.0 };
            }
            verts.push(SprVert { k, pos: bind, j: js, w });
        }
        if verts.is_empty() {
            crate::log!("springs comp[{comp}]: no spring vertices on this part");
            return None;
        }
        if bad > 2 + verts.len() / 100 {
            return refuse(alloc::format!(
                "{bad} of {} spring vertices are not where the file says (worst {:.1} mm): file and model differ",
                verts.len(),
                worst * 1000.0
            ));
        }
        let mut blink: Vec<(u32, [f32; 3])> = Vec::new();
        if blink_ok {
            for r in 0..blk {
                let ro = need + 8 + 16 * r;
                let idx = spr_u32(f, ro)? as usize;
                let d = spr_v3(f, ro + 4)?;
                if idx < nv && local[idx] != u32::MAX && d.iter().all(|x| x.is_finite() && x.abs() < 0.2) {
                    blink.push((local[idx], [d[2] * inv[0], d[1] * inv[1], d[0] * inv[2]]));
                }
            }
            crate::log!("springs comp[{comp}]: blink shape on {} vertices", blink.len());
        }
        let (mut face_v, face_r) = face_read(comp, nv, &local, &inv, &|k| {
            let q = spr_unpack(word(k as usize));
            [lo[2] + q[2] as f32 * sc[2], lo[1] + q[1] as f32 * sc[1], lo[0] + q[0] as f32 * sc[0]]
        });
        // the sheet's points on this part
        let mut cloth: Option<SprCloth> = cloth.map(|f| f.c);
        if let Some(c) = cloth.as_mut() {
            let all = c.pts.len();
            c.pts.retain(|p| local[p.k as usize] != u32::MAX);
            let mut on = alloc::vec![u32::MAX; n];
            for (i, v) in verts.iter().enumerate().rev() {
                on[v.k as usize] = i as u32;
            }
            let mut far = 0;
            for p in &mut c.pts {
                p.k = local[p.k as usize];
                let q = spr_unpack(word(p.k as usize));
                let at = [lo[2] + q[2] as f32 * sc[2], lo[1] + q[1] as f32 * sc[1], lo[0] + q[0] as f32 * sc[0]];
                if spr_len(spr_sub(at, p.pos)) > 0.002 {
                    far += 1;
                }
                p.pos = at;
                if let Some(v) = verts.get(on[p.k as usize] as usize) {
                    p.joints = (v.j, v.w);
                }
            }
            if c.pts.is_empty() || far > 2 + all / 100 {
                if far > 0 {
                    crate::log!("springs comp[{comp}]: {far} of {all} points of the cloth file are not where it says, the wing's sheet as before");
                }
                cloth = None;
            }
        }
        // joints, colliders and anchors this part needs
        let mut used = alloc::vec![false; nj];
        for m in cloth.iter().flat_map(|c| c.nodes.iter().map(|n| &n.joints)) {
            for &j in m.0.iter().filter(|&&j| j != 255) {
                used[j as usize] = true;
            }
        }
        for v in &verts {
            for &j in &v.j {
                if j != 255 {
                    used[j as usize] = true;
                }
            }
        }
        for i in (0..nj).rev() {
            if used[i] && fj[i].0 >= 0 {
                used[fj[i].0 as usize] = true;
            }
        }
        let mut jmap = alloc::vec![u8::MAX; nj];
        let mut cmap = alloc::vec![u16::MAX; nc];
        let mut amap = alloc::vec![u8::MAX; na];
        let mut anchor_names: Vec<String> = Vec::new();
        let take_anchor = |x: u8, amap: &mut Vec<u8>, anchor_names: &mut Vec<String>| -> u8 {
            if amap[x as usize] == u8::MAX {
                amap[x as usize] = anchor_names.len() as u8;
                anchor_names.push(names[x as usize].clone());
            }
            amap[x as usize]
        };
        let mut joints: Vec<SprJoint> = Vec::new();
        let mut cols: Vec<SprCol> = Vec::new();
        let mut pairs: Vec<(u16, f32)> = Vec::new();
        for i in 0..nj {
            if !used[i] {
                continue;
            }
            let (parent, anchor, head, tail, stiff, drag, gpow, gdir, p0, pn, lim) = fj[i];
            let (cmax, smax) = if lim > 0.0175 && lim < 3.1416 {
                let c = spr_cos(lim).clamp(-1.0, 1.0);
                (c, spr_sqrt((1.0 - c * c).max(0.0)))
            } else {
                (SPR_COS_MAX, SPR_SIN_MAX)
            };
            let seg = spr_sub(tail, head);
            let len = spr_len(seg);
            let Some(dir) = spr_unit(seg) else {
                return refuse(alloc::format!("joint {i} has no length"));
            };
            let anchor = take_anchor(anchor, &mut amap, &mut anchor_names);
            let first = pairs.len() as u32;
            for p in p0 as usize..p0 as usize + pn as usize {
                let (c, reach) = fq[p];
                if cmap[c as usize] == u16::MAX {
                    cmap[c as usize] = cols.len() as u16;
                    let (ca, pa, pb, r) = fc[c as usize];
                    let ca = take_anchor(ca, &mut amap, &mut anchor_names);
                    cols.push(SprCol { anchor: ca, a: pa, b: pb, r });
                }
                pairs.push((cmap[c as usize], reach));
            }
            jmap[i] = joints.len() as u8;
            let elastic=heavy[i].map_or(stiff,|h|spr_len(h.pull)+h.grav.abs());
            let wind_step=envwind_next::joint_step(fk[i],len,elastic,heavy[i].is_some(),!wind_locked[i]&&!unsafe_chain[i],SPR_STEP)*envwind_next::chain_gain(wind_depth[i]);
            joints.push(SprJoint {
                src: i as u16,
                wind_step,
                parent: if parent < 0 { -1 } else { jmap[parent as usize] as i16 },
                anchor,
                head,
                dir,
                len,
                stiff,
                drag,
                gpow,
                gdir,
                p0: first,
                pn: pairs.len() as u32 - first,
                cmax,
                smax,
                jaw: fk[i] == 5,
                eye: fk[i] == 6,
                heavy: heavy[i],
                drive: if drive[i] == 255 { 255 } else { take_anchor(drive[i], &mut amap, &mut anchor_names) },
                mood: moods[i],
            });
        }
        if joints.iter().any(|j| j.heavy.is_some()) {
            for (c, &(ca, pa, pb, r)) in fc.iter().enumerate() {
                if r > 0.0 && cmap[c] == u16::MAX {
                    let ca = take_anchor(ca, &mut amap, &mut anchor_names);
                    cols.push(SprCol { anchor: ca, a: pa, b: pb, r });
                }
            }
        }
        if let Some(c) = cloth.as_mut() {
            let mut take = |m: &mut SprMix| {
                for j in m.0.iter_mut().filter(|j| **j != 255) {
                    *j = take_anchor((cloth_at + *j as usize) as u8, &mut amap, &mut anchor_names);
                }
            };
            c.nodes.iter_mut().for_each(|n| take(&mut n.skin));
            c.pts.iter_mut().for_each(|p| take(&mut p.skin));
            for s in &mut c.caps {
                s.anchor = take_anchor((shape_at + s.anchor as usize) as u8, &mut amap, &mut anchor_names);
            }
            for m in c.nodes.iter_mut().map(|n| &mut n.joints).chain(c.pts.iter_mut().map(|p| &mut p.joints)) {
                for j in m.0.iter_mut().filter(|j| **j != 255) {
                    *j = jmap[*j as usize];
                }
            }
        }
        let mut anchor_id = alloc::vec![0u32; anchor_names.len()];
        for x in own..na {
            if amap[x] != u8::MAX && (x < weight_end || x >= shape_at || names[x].contains("_Finger")) {
                anchor_id[amap[x] as usize] = if x < weight_end || x >= shape_at { weight_bone(&names[x]) } else { face_id(&names[x]) };
            }
        }
        let mut anchor_of = alloc::vec![255u8; anchor_names.len()];
        for j in &joints {
            if j.drive != 255 {
                anchor_of[j.drive as usize] = j.anchor;
            }
        }
        for v in &mut verts {
            for s in 0..4 {
                if v.j[s] != 255 {
                    v.j[s] = jmap[v.j[s] as usize];
                }
            }
        }
        let mut anchor_slot: Vec<u16> = Vec::new();
        for (k, nm_) in anchor_names.iter().enumerate() {
            // a finger bone is no joint of the model: it stands in for its hand
            let nm_ = if anchor_of[k] != 255 { &anchor_names[anchor_of[k] as usize] } else { nm_ };
            let Some(j) = a.joint_names.iter().position(|x| x.eq_ignore_ascii_case(nm_)) else {
                return refuse(alloc::format!("anchor joint {nm_} is not in the model"));
            };
            let Some(&slot) = map.get(j) else {
                return refuse(alloc::format!("anchor joint {nm_} has no palette slot"));
            };
            anchor_slot.push(slot);
        }
        // the range of the position stream this part rewrites
        let start = verts.iter().map(|v| v.k).chain(cloth.iter().flat_map(|c| c.pts.iter().map(|p| p.k))).chain(blink.iter().map(|b| b.0)).chain(face_v.iter().map(|b| b.0)).min()? as usize;
        let end = verts.iter().map(|v| v.k).chain(cloth.iter().flat_map(|c| c.pts.iter().map(|p| p.k))).chain(blink.iter().map(|b| b.0)).chain(face_v.iter().map(|b| b.0)).max()? as usize + 1;
        for v in &mut verts {
            v.k -= start as u32;
        }
        let cloth = cloth.map(|mut c| {
            c.pts.iter_mut().for_each(|p| p.k -= start as u32);
            crate::log!("springs comp[{comp}]: cloth: {} points of the wing's sheet on {} nodes ({} held), {} links, {} body shapes", c.pts.len(), c.nodes.len(), c.nodes.iter().filter(|n| n.held).count(), c.links.len(), c.caps.len());
            c.init()
        });
        for b in &mut blink {
            b.0 -= start as u32;
        }
        for b in &mut face_v {
            b.0 -= start as u32;
        }
        let rest: Vec<u64> = (start..end).map(|k| word(k)).collect();
        let off = ch0 + start * 8;
        let cpu = rd_chk::<usize>(owner + nm::SGA_BUF_CPU_PTR)?;
        let gpu = rd_chk::<usize>(owner + nm::SGA_BUF_GPU_ADDR)?;
        if !plausible(cpu) || !plausible(gpu) || cpu != gpu || !nm_is_writable(cpu + off, rest.len() * 8) {
            return refuse(String::from("the private vertex stream is not a same-address writable buffer"));
        }
        let live_ok = rd_chk::<u64>(cpu + off) == rest.first().copied() && rd_chk::<u64>(cpu + off + (rest.len() - 1) * 8) == rest.last().copied();
        if !live_ok {
            return refuse(String::from("the private vertex stream does not hold the built vertices"));
        }
        let nj_ = joints.len();
        let wind_eligible=joints.iter().any(|j|j.wind_step>0.)||cloth.as_ref().is_some_and(|c|c.wind_free.iter().any(|&x|x));
        let na_ = anchor_names.len();
        let (mut lo_deg, mut hi_deg) = (180.0f32, 0.0f32);
        for jt in &joints {
            let d = libm_acos(jt.cmax.clamp(-1.0, 1.0)) * 57.2958;
            lo_deg = lo_deg.min(d);
            hi_deg = hi_deg.max(d);
        }
        if joints.iter().any(|j| j.heavy.is_some()) {
            crate::log!("springs comp[{comp}]: weight, floor and body contact on {} joints", joints.iter().filter(|j| j.heavy.is_some()).count());
        }
        let (nf, nmood) = (joints.iter().filter(|j| j.drive != 255).count(), joints.iter().filter(|j| j.mood.is_some()).count());
        if nf + nmood > 0 {
            crate::log!("springs comp[{comp}]: {nf} finger joints follow the game's (native_fingers), {nmood} ear and tail joints show the mood (native_mood)");
        }
        crate::log!(
            "springs comp[{comp}]: {} vertices (stream {start}..{end}), {nj_} joints (swing limits {lo_deg:.0}-{hi_deg:.0} deg), {} colliders, {} pairs, anchors {:?} at slots {:?}; file positions within {:.2} mm",
            verts.len(),
            cols.len(),
            pairs.len(),
            anchor_names,
            anchor_slot,
            worst * 1000.0
        );
        Some(Self {
            owner,
            cpu,
            gpu,
            off,
            model,
            comp,
            inv,
            out: rest.clone(),
            rest,
            verts,
            joints,
            floor: None,
            wind_air:None,wind_eligible,
            heavy_v: Vec::new(),
            light: None,
            cloth,
            cols,
            pairs,
            anchor_hand: anchor_names.iter().map(|x| x.to_ascii_lowercase().ends_with("_hand")).collect(),
            part_resets: 0, mirror: (0, 0, 0), fold: Vec::new(), fold_to: 0, rows: SprRows::default(), speech_caps: face_speech_caps(&face_r), face_v, face_r,
            anchor_bone: alloc::vec![(0, 0); anchor_slot.len()],
            anchor_slot,
            anchor_id,
            anchor_of,
            mood_m: alloc::vec![None; nj_],
            mood_firm: 1.0,
            cosmetic_cadence:avatar_quality::Schedule::default(),
            finger_bad: 0,
            skel: 0,
            bind_p: Vec::new(),
            bind_r: Vec::new(),
            a_q: alloc::vec![[0.0, 0.0, 0.0, 1.0]; na_],
            a_t: alloc::vec![[0.0; 3]; na_],
            p_q: alloc::vec![[0.0, 0.0, 0.0, 1.0]; na_],
            p_t: alloc::vec![[0.0; 3]; na_],
            cur: alloc::vec![[0.0; 3]; nj_],
            prev: alloc::vec![[0.0; 3]; nj_],
            loc: alloc::vec![[0.0; 3]; nj_],
            loc_prev: alloc::vec![[0.0; 3]; nj_],
            xf: alloc::vec![SprXf { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] }; nj_],
            coat_w: None,
            coat_g: Vec::new(),
            hang: None,
            coat_carried: 0,
            acc: 0.0,
            last: 0,
            live: false,
            idle: false,
            blink,
            frames: 0,
            steps: 0,
            resets: 0,
            min_cos: 1.0,
        })
    }

    /// Points to turn the normals of, if this part's stream packs them the way we know.
    fn light_init(mut self, b: &BuiltSoaVb) -> Self {
        let Some(at) = b.frames.iter().map(|&x| x as usize).find(|&x| x != 0) else { return self };
        if !NATIVE_WEIGHT_LIGHT.load(core::sync::atomic::Ordering::Relaxed) || !(self.cloth.is_some() || self.joints.iter().any(|j| j.turns())) {
            return self;
        }
        let start = (self.off - b.channel_offsets[0] as usize) / 8;
        let word = |k: u32| b.bytes.get(at + (start + k as usize) * 4..at + (start + k as usize) * 4 + 4).and_then(|x| x.try_into().ok()).map_or(0, u32::from_le_bytes);
        let Some((mut l, k0)) = SprLight::new(&self.verts, &self.joints, self.cloth.as_mut(), &word) else { return self };
        l.at = b.frames.map(|x| if x == 0 { 0 } else { x as usize + (start + k0 as usize) * 4 });
        let ok = l.at.iter().all(|&o| o == 0 || (rd_chk::<u32>(self.cpu + o) == l.rest.first().copied() && rd_chk::<u32>(self.cpu + o + (l.rest.len() - 1) * 4) == l.rest.last().copied()));
        crate::log!("springs comp[{}]: normals of {} points turn with their joints, channels at {:?}, in place={ok}", self.comp, l.v.len(), l.at);
        if ok {
            self.light = Some(l);
        } else if let Some(c) = self.cloth.as_mut() {
            c.light.clear();
        }
        self
    }

    /// Writes the turned normals into the stream at `cpu`.
    fn light_write(&self, cpu: usize, hung: bool) {
        let Some(l) = &self.light else { return };
        let turned = self.hang.as_ref().filter(|_| hung).map(|h| {
            let mut o = l.out.clone();
            for p in h.pts.iter().filter(|p| p.lit != u32::MAX) {
                o[p.lit as usize] = l.rest[p.lit as usize];
            }
            o
        });
        let words = turned.as_ref().unwrap_or(&l.out);
        for &o in l.at.iter().filter(|&&o| o != 0) {
            if nm_is_writable(cpu + o, l.out.len() * 4) {
                // SAFETY: inside our own vertex stream, whose layout `light_init` checked.
                unsafe { core::ptr::copy_nonoverlapping(words.as_ptr() as *const u8, (cpu + o) as *mut u8, l.out.len() * 4) };
            }
        }
    }

    /// Gives the cloth the triangles of the skin it moves. `map`: the part's bone slot of each joint of the model.
    fn sheet_init(mut self, b: &BuiltSoaVb, order: &[u32], a: &GlbAsset, map: &[u16]) -> Self {
        if self.light.is_none() || !NATIVE_CLOTH_SKIN.load(core::sync::atomic::Ordering::Relaxed) {
            return self;
        }
        let Some(mut c) = self.cloth.take() else { return self };
        let ch0 = b.channel_offsets[0] as usize;
        let start = (self.off - ch0) / 8;
        let mut local = alloc::vec![u32::MAX; a.positions.len()];
        for (k, &id) in order.iter().enumerate().skip(start) {
            if let Some(x) = local.get_mut(id as usize) {
                *x = (k - start) as u32;
            }
        }
        let tris: Vec<[u32; 3]> = a.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|i| local.get(t[i] as usize).copied().unwrap_or(u32::MAX))).collect();
        let rim = |k: u32| -> Option<([f32; 3], SprMix, SprMix)> {
            let at = start + k as usize;
            let id = *order.get(at)? as usize;
            let f = |w: usize| Some(f32::from_le_bytes(b.bytes.get(w * 4..w * 4 + 4)?.try_into().ok()?));
            let q = spr_unpack(u64::from_le_bytes(b.bytes.get(ch0 + at * 8..ch0 + at * 8 + 8)?.try_into().ok()?));
            let p = [f(26)? + q[2] as f32 * f(30)?, f(25)? + q[1] as f32 * f(29)?, f(24)? + q[0] as f32 * f(28)?];
            let (js, ws) = (a.joints.get(id)?, a.weights.get(id)?);
            let all: f32 = ws.iter().sum();
            let mut m: SprMix = ([255; 4], [0.0; 4]);
            for s in 0..4 {
                if ws[s] > 0.0 && all > 0.5 {
                    // the anchor that is this bone as the part draws it
                    let slot = *map.get(js[s] as usize)?;
                    let x = (0..self.anchor_slot.len()).find(|&x| self.anchor_slot[x] == slot && self.anchor_id[x] == 0 && self.anchor_of[x] == 255)?;
                    (m.0[s], m.1[s]) = (x as u8, ws[s] / all);
                }
            }
            let j = self.verts.iter().find(|v| v.k == k).map_or(([255; 4], [0.0; 4]), |v| (v.j, v.w));
            Some((p, m, j))
        };
        // Raw GLB authored normals (dot products are invariant under the model-coordinate rotation).
        // The same stream-to-original vertex index that sheet_init uses for UV/skin.
        let normal = |k:u32| -> Option<[f32;3]> {
            let id=*order.get(start.checked_add(k as usize)?)? as usize;
            a.normals.get(id).copied()
        };
        let (n, r) = c.skin_grouped(&tris, &rim, &normal);
        crate::log!("springs comp[{}]: the light on the cloth goes by {n} triangles of the skin, {r} corners beside it", self.comp);
        self.cloth = Some(c);
        self
    }

    // weight-impl begin
    /// Every joint relative to its anchor.
    fn rel(&self, anchors: &[SprXf]) -> Vec<SprXf> {
        (0..self.joints.len())
            .map(|i| {
                let a = anchors[self.joints[i].anchor as usize];
                let t = self.xf[i];
                SprXf { m: spr_mtm(&a.m, &t.m), t: spr_mtv(&a.m, spr_sub(t.t, a.t)) }
            })
            .collect()
    }

    /// The cloth's turn: 0 = one step, 1 = start anew, 2 = work out what is drawn (`alpha` between the last two steps).
    fn cloth_do(&mut self, what: u8, anchors: &[SprXf], alpha: f32) {
        use core::sync::atomic::Ordering::Relaxed;
        let Some(mut c) = self.cloth.take() else { return };
        c.wind_air=if what==0 {self.wind_air}else{None};
        let g = self.rel(anchors);
        let (pull, hold) = (9.81 * f32::from_bits(NATIVE_WEIGHT_PULL.load(Relaxed)), CLOTH_HOLD * f32::from_bits(NATIVE_CLOTH_HOLD.load(Relaxed)));
        match what {
            0 => c.step(anchors, &g, self.floor, pull, hold),
            1 => c.start(anchors, &g, self.floor, pull, hold),
            _ => {
                if c.strain() > 4.0 {
                    c.start(anchors, &g, self.floor, pull, hold);
                    c.restarts += 1;
                }
                c.show(anchors, &g, alpha);
            }
        }
        self.cloth = Some(c);
    }

    /// The offsets of the cloth's points (stream vertex, offset in bind space); their normals go into the light's words.
    fn cloth_out(&mut self, anchors: &[SprXf], g: &[SprXf]) -> Vec<(u32, [f32; 3])> {
        match self.cloth.as_mut() {
            Some(c) => c.points(anchors, g, self.floor, self.light.as_mut()),
            None => Vec::new(),
        }
    }

    /// Lists the vertices that hang on heavy joints.
    fn heavy_init(mut self) -> Self {
        for (i, v) in self.verts.iter().enumerate() {
            let mut w = 0.0;
            let mut an = 0;
            for s in 0..4 {
                if v.j[s] != 255 && self.joints[v.j[s] as usize].heavy.is_some() {
                    w += v.w[s];
                    an = self.joints[v.j[s] as usize].anchor;
                }
            }
            if w > 0.5 {
                self.heavy_v.push((i as u32, an));
            }
        }
        self
    }

    /// After a start, a pause or a jump: lets heavy joints fall into place at once, so they are not seen dropping from their stiff shape.
    fn settle(&mut self, anchors: &[SprXf]) {
        if self.heavy_v.is_empty() {
            return;
        }
        for _ in 0..SPR_SETTLE {
            self.substep(anchors, f32::from_bits(NATIVE_SPRINGS_STIFF.load(core::sync::atomic::Ordering::Relaxed)), 1.0);
        }
        for i in 0..self.joints.len() {
            self.prev[i] = self.cur[i];
            self.loc_prev[i] = self.loc[i];
        }
    }

    /// Moves the floor to the lowest point of the body: down at once, up at `SPR_FLOOR_RISE`.
    fn floor_step(&mut self, anchors: &[SprXf], dt: f32) {
        let mut low = f32::MAX;
        for c in self.cols.iter().filter(|c| c.r > 0.0) {
            let x = &anchors[c.anchor as usize];
            low = low.min(spr_apply(x, c.a)[2].min(spr_apply(x, c.b)[2]) - c.r);
        }
        self.floor = if low > -4.0 && low < 4.0 { Some(self.floor.map_or(low, |f| if low < f { low } else { (f + SPR_FLOOR_RISE * dt).min(low) })) } else { None };
    }

    /// One step of a heavy joint: where its end goes (unit direction from its head).
    fn heavy_step(&self, i: usize, h: &SprHeavy, par: &SprXf, head: [f32; 3], d0: [f32; 3], cw: &[([f32; 3], [f32; 3])], smul: f32, dmul: f32) -> ([f32; 3], bool) {
        let jt = &self.joints[i];
        let (cur, prev) = (self.cur[i], self.prev[i]);
        // both what holds it and what pulls it down: the standing shape stays the same
        let firm = if jt.mood.is_some_and(|m| m.side == 0) { self.mood_firm } else { 1.0 };
        let g = h.grav * f32::from_bits(NATIVE_WEIGHT_PULL.load(core::sync::atomic::Ordering::Relaxed));
        let mut next = spr_add(cur, spr_mul(spr_sub(cur, prev), 1.0 - (jt.drag * dmul).clamp(0.0, 1.0)));
        next = spr_add(next, spr_mul(spr_mv(&par.m, self.moody(i, h.pull)), smul * SPR_STEP * firm));
        next[2] -= g * SPR_STEP * firm;
        if let Some(air)=self.wind_air {if jt.wind_step>0. {next=spr_add(next,spr_mul(air,jt.wind_step*smul.clamp(0.05,1.0)));}}
        let mut u = spr_unit(spr_sub(next, head)).unwrap_or(d0);
        u = spr_clear(u, head, jt.len, &self.pairs[jt.p0 as usize..(jt.p0 + jt.pn) as usize], cw);
        self.heavy_end(jt, h, head, d0, u)
    }

    /// The bend limit, then the floor, which has the last word.
    fn heavy_end(&self, jt: &SprJoint, h: &SprHeavy, head: [f32; 3], d0: [f32; 3], u: [f32; 3]) -> ([f32; 3], bool) {
        let u = spr_limit(u, d0, jt.cmax, jt.smax);
        match self.floor {
            Some(f) => spr_above(u, head, jt.len, f + h.floor),
            None => (u, false),
        }
    }

    /// Lifts the points of heavy joints that are still below the floor (the skin between two joints): their offsets, bind space.
    fn heavy_lift(&self, anchors: &[SprXf], v: &SprVert, anchor: u8, d: [f32; 3]) -> [f32; 3] {
        let Some(f) = self.floor else { return d };
        let x = &anchors[anchor as usize];
        let z = spr_apply(x, spr_add(v.pos, d))[2];
        // more than this below: not lying on it, the body itself is somewhere else (a ledge, water)
        if z >= f + 0.004 || z < f - 0.6 {
            return d;
        }
        spr_add(d, spr_mul(x.m[2], f + 0.004 - z))
    }
    // weight-impl end

    /// Each anchor's bind -> sim transform now (sim = world orientation, origin at the ped).
    fn anchors(&mut self, skel: usize, view: &crate::facial::SkeletonBufferView, e: &SprM3) -> bool {
        if skel != self.skel {
            self.bind_p = crate::bone_rig::bind_object_positions(skel);
            self.bind_r = crate::bone_rig::bind_object_rotations(skel);
            self.skel = skel;
            self.live = false;
            for x in &mut self.anchor_bone {
                *x = (0, 0);
            }
        }
        let pal = model_palette(self.model);
        let qe = spr_mat_quat(e);
        for i in 0..self.anchor_slot.len() {
            let Some(&id) = pal.get(self.anchor_slot[i] as usize) else { return false };
            if id == 0 {
                return false;
            }
            let own = self.anchor_id[i];
            if own != 0 {
                if self.anchor_bone[i].0 != own {
                    let Some(bi) = skeleton_bone_index(skel, own) else {
                        crate::log!("springs comp[{}]: bone {own:#x} is not in this skeleton, the part's own list is used", self.comp);
                        self.anchor_id[i] = 0;
                        let hand = self.anchor_of[i] as usize;
                        if hand != 255 {
                            (self.a_q[i], self.a_t[i]) = (self.a_q[hand], self.a_t[hand]);
                            continue;
                        }
                        return false;
                    };
                    self.anchor_bone[i] = (own, bi as usize);
                }
            } else if self.anchor_bone[i].0 != id {
                let Some(bi) = skeleton_bone_index(skel, id) else { return false };
                self.anchor_bone[i] = (id, bi as usize);
            }
            let bi = self.anchor_bone[i].1;
            let hand = self.anchor_of[i] as usize;
            if hand != 255 {
                // (hands come before their fingers in this list)
                let (hq, ht) = (self.a_q[hand], self.a_t[hand]);
                (self.a_q[i], self.a_t[i]) = (hq, ht);
                let got = view.bone_to_slot(bi).and_then(|s| view.read_object(s)).and_then(|o| {
                    let (pb, rb) = (self.bind_p.get(bi).copied().flatten()?, self.bind_r.get(bi).copied().flatten()?);
                    let q = spr_qnorm(crate::facial::quat_mul(qe, crate::facial::quat_mul(o.rot, [-rb[0], -rb[1], -rb[2], rb[3]])));
                    let at = spr_mv(e, [o.trans[0], o.trans[1], o.trans[2]]);
                    let t = spr_sub(at, spr_mv(&spr_quat_mat(q), pb));
                    let off = spr_len(spr_sub(at, spr_add(spr_mv(&spr_quat_mat(hq), pb), ht)));
                    (q.iter().chain(&t).all(|x| x.is_finite()) && off < 0.2).then_some((q, t))
                });
                match got {
                    Some((q, t)) => (self.a_q[i], self.a_t[i]) = (q, t),
                    None => self.finger_bad += 1,
                }
                continue;
            }
            let Some(o) = view.bone_to_slot(bi).and_then(|s| view.read_object(s)) else { return false };
            let (Some(pb), Some(rb)) = (self.bind_p.get(bi).copied().flatten(), self.bind_r.get(bi).copied().flatten()) else {
                return false;
            };
            let q = spr_qnorm(crate::facial::quat_mul(qe, crate::facial::quat_mul(o.rot, [-rb[0], -rb[1], -rb[2], rb[3]])));
            let m = spr_quat_mat(q);
            let t = spr_sub(spr_mv(e, [o.trans[0], o.trans[1], o.trans[2]]), spr_mv(&m, pb));
            if !t.iter().all(|x| x.is_finite()) || !q.iter().all(|x| x.is_finite()) {
                return false;
            }
            self.a_q[i] = q;
            self.a_t[i] = t;
        }
        true
    }

    fn mood_set(&mut self, m: &MoodPose) {
        self.mood_firm = m.firm;
        if let Some(c) = self.cloth.as_mut() {
            c.fold = SIT_FOLD * m.sit.abs();
        }
        for i in 0..self.joints.len() {
            self.mood_m[i] = self.joints[i].mood.and_then(|j| mood_turn(m, &j));
        }
    }

    fn anchor_xf(&self, f: f32) -> Vec<SprXf> {
        (0..self.a_q.len())
            .map(|i| {
                let (a, mut p) = (self.a_q[i], self.p_q[i]);
                if a[0] * p[0] + a[1] * p[1] + a[2] * p[2] + a[3] * p[3] < 0.0 {
                    p = [-p[0], -p[1], -p[2], -p[3]];
                }
                let q = spr_qnorm([p[0] + (a[0] - p[0]) * f, p[1] + (a[1] - p[1]) * f, p[2] + (a[2] - p[2]) * f, p[3] + (a[3] - p[3]) * f]);
                SprXf { m: spr_quat_mat(q), t: spr_add(self.p_t[i], spr_mul(spr_sub(self.a_t[i], self.p_t[i]), f)) }
            })
            .collect()
    }

    fn parent_xf(&self, i: usize, anchors: &[SprXf]) -> SprXf {
        let jt = self.joints[i];
        if jt.parent < 0 {
            anchors[jt.anchor as usize]
        } else {
            self.xf[jt.parent as usize]
        }
    }

    /// A finger: turned like the game's, around its own place on the avatar.
    fn finger(&self, jt: &SprJoint, par: &SprXf, anchors: &[SprXf]) -> Option<SprXf> {
        let m = anchors.get(jt.drive as usize).filter(|_| jt.drive != 255)?.m;
        Some(SprXf { m, t: spr_sub(spr_apply(par, jt.head), spr_mv(&m, jt.head)) })
    }

    /// `v` (bind space) of joint `i` as the mood turns it.
    fn moody(&self, i: usize, v: [f32; 3]) -> [f32; 3] {
        match &self.mood_m[i] {
            Some(m) => spr_mv(m, v),
            None => v,
        }
    }

    /// All joints at rest under `anchors`.
    fn rest_state(&mut self, anchors: &[SprXf]) {
        for i in 0..self.joints.len() {
            let jt = self.joints[i];
            let par = self.parent_xf(i, anchors);
            if let Some(x) = self.finger(&jt, &par, anchors) {
                self.xf[i] = x;
                continue;
            }
            let tail = spr_apply(&par, spr_add(jt.head, spr_mul(jt.dir, jt.len)));
            self.cur[i] = tail;
            self.prev[i] = tail;
            let a = anchors[jt.anchor as usize];
            self.loc[i] = spr_mtv(&a.m, spr_sub(tail, a.t));
            self.loc_prev[i] = self.loc[i];
            self.xf[i] = par;
        }
    }

    /// The joints on the anchors in `hit` at rest; a chain keeps one anchor from root to tip.
    fn rest_some(&mut self, anchors: &[SprXf], hit: &[bool]) {
        for i in 0..self.joints.len() {
            let jt = self.joints[i];
            if !hit[jt.anchor as usize] || jt.drive != 255 {
                continue;
            }
            let par = self.parent_xf(i, anchors);
            if jt.heavy.is_some() {
                let tail = spr_apply(&anchors[jt.anchor as usize], self.loc[i]);
                self.cur[i] = tail;
                self.prev[i] = tail;
                self.loc_prev[i] = self.loc[i];
                let (head, d0) = (spr_apply(&par, jt.head), spr_mv(&par.m, jt.dir));
                self.frame(i, &par, head, d0, spr_unit(spr_sub(tail, head)).unwrap_or(d0));
                continue;
            }
            let tail = spr_apply(&par, spr_add(jt.head, spr_mul(jt.dir, jt.len)));
            self.cur[i] = tail;
            self.prev[i] = tail;
            let a = anchors[jt.anchor as usize];
            self.loc[i] = spr_mtv(&a.m, spr_sub(tail, a.t));
            self.loc_prev[i] = self.loc[i];
            self.xf[i] = par;
        }
    }

    /// Joint frame from its parent frame and where its tail is.
    fn frame(&mut self, i: usize, par: &SprXf, head: [f32; 3], d0: [f32; 3], u: [f32; 3]) {
        let rot = spr_from_to(d0, u);
        self.xf[i] = SprXf { m: spr_mm(&rot, &par.m), t: spr_add(spr_mv(&rot, spr_sub(par.t, head)), head) };
        let c = spr_dot(u, d0);
        if c < self.min_cos {
            self.min_cos = c;
        }
    }

    /// One 1/60 s VRM spring-bone step.
    fn substep(&mut self, anchors: &[SprXf], smul: f32, dmul: f32) {
        let cw: Vec<([f32; 3], [f32; 3])> =
            self.cols.iter().map(|c| (spr_apply(&anchors[c.anchor as usize], c.a), spr_apply(&anchors[c.anchor as usize], c.b))).collect();
        for i in 0..self.joints.len() {
            let jt = self.joints[i];
            let par = self.parent_xf(i, anchors);
            if let Some(x) = self.finger(&jt, &par, anchors) {
                self.xf[i] = x;
                continue;
            }
            let head = spr_apply(&par, jt.head);
            let d0 = spr_mv(&par.m, jt.dir);
            let aim = if self.mood_m[i].is_some() { spr_mv(&par.m, self.moody(i, jt.dir)) } else { d0 };
            if jt.jaw || jt.eye {
                let u = if jt.eye { eye_dir(d0, spr_mv(&par.m, jt.gdir)) } else { jaw_dir(d0, spr_mv(&par.m, jt.gdir)) };
                let next = spr_add(head, spr_mul(u, jt.len));
                self.prev[i] = self.cur[i];
                self.cur[i] = next;
                let a = anchors[jt.anchor as usize];
                self.loc_prev[i] = self.loc[i];
                self.loc[i] = spr_mtv(&a.m, spr_sub(next, a.t));
                self.frame(i, &par, head, d0, u);
                continue;
            }
            if let Some(h) = jt.heavy {
                let (u, lies) = self.heavy_step(i, &h, &par, head, aim, &cw, smul, dmul);
                let u = if u.iter().all(|x| x.is_finite()) { u } else { d0 };
                let next = spr_add(head, spr_mul(u, jt.len));
                let cur = self.cur[i];
                self.prev[i] = if lies { [next[0] + (cur[0] - next[0]) * SPR_FLOOR_SLIDE, next[1] + (cur[1] - next[1]) * SPR_FLOOR_SLIDE, next[2]] } else { cur };
                self.cur[i] = next;
                let a = anchors[jt.anchor as usize];
                self.loc_prev[i] = self.loc[i];
                self.loc[i] = spr_mtv(&a.m, spr_sub(next, a.t));
                self.frame(i, &par, head, d0, u);
                continue;
            }
            let drag = (jt.drag * dmul).clamp(0.0, 1.0);
            let (cur, prev) = (self.cur[i], self.prev[i]);
            let mut next = spr_add(cur, spr_mul(spr_sub(cur, prev), 1.0 - drag));
            // Wind leans the equilibrium of eligible free joints. The original aim
            // still governs collisions and the authored cone limit below.
            let wind_aim = if let Some(air) = self.wind_air.filter(|_| jt.wind_step > 0.) {
                let tangent = spr_sub(air, spr_mul(aim, spr_dot(air, aim)));
                let offset = spr_mul(tangent, 0.60);
                let len = spr_len(offset);
                let offset = if len > 0.60 { spr_mul(offset, 0.60 / len) } else { offset };
                spr_unit(spr_add(aim, offset)).unwrap_or(aim)
            } else { aim };
            next = spr_add(next, spr_mul(wind_aim, jt.stiff * smul * SPR_STEP));
            next = spr_add(next, spr_mul(jt.gdir, jt.gpow * SPR_STEP));
            if let Some(air)=self.wind_air {if jt.wind_step>0. {next=spr_add(next,spr_mul(air,jt.wind_step*smul.clamp(0.05,1.0)));}}
            let mut u = spr_unit(spr_sub(next, head)).unwrap_or(d0);
            next = spr_add(head, spr_mul(u, jt.len));
            for p in jt.p0..jt.p0 + jt.pn {
                let (c, reach) = self.pairs[p as usize];
                let (a, b) = cw[c as usize];
                let ab = spr_sub(b, a);
                let t = (spr_dot(spr_sub(next, a), ab) / spr_dot(ab, ab).max(1e-12)).clamp(0.0, 1.0);
                let near = spr_add(a, spr_mul(ab, t));
                let d = spr_sub(next, near);
                let dl = spr_len(d);
                if dl < reach {
                    let push = spr_unit(d).unwrap_or(d0);
                    next = spr_add(near, spr_mul(push, reach));
                    u = spr_unit(spr_sub(next, head)).unwrap_or(d0);
                    next = spr_add(head, spr_mul(u, jt.len));
                }
            }
            let lim = spr_limit(u, aim, jt.cmax, jt.smax);
            if lim != u {
                u = lim;
                next = spr_add(head, spr_mul(u, jt.len));
            }
            if !next.iter().all(|x| x.is_finite()) {
                next = spr_add(head, spr_mul(d0, jt.len));
                u = d0;
            }
            self.prev[i] = cur;
            self.cur[i] = next;
            let a = anchors[jt.anchor as usize];
            self.loc_prev[i] = self.loc[i];
            self.loc[i] = spr_mtv(&a.m, spr_sub(next, a.t));
            self.frame(i, &par, head, d0, u);
        }
    }

    /// Re-attach every joint to the anchors as they are now. Each tail is taken `alpha` of the way
    /// from its previous step to its latest one, relative to its anchor so the body's own motion adds
    /// no lag (12-18: steps are a fixed 1/60 s and frames are not, so showing the latest step alone
    /// moved the springs 17 or 33 ms of motion per frame, unevenly).
    fn pose(&mut self, anchors: &[SprXf], alpha: f32) {
        for i in 0..self.joints.len() {
            let jt = self.joints[i];
            let par = self.parent_xf(i, anchors);
            if let Some(x) = self.finger(&jt, &par, anchors) {
                self.xf[i] = x;
                continue;
            }
            let head = spr_apply(&par, jt.head);
            let d0 = spr_mv(&par.m, jt.dir);
            let aim = if self.mood_m[i].is_some() { spr_mv(&par.m, self.moody(i, jt.dir)) } else { d0 };
            if jt.jaw || jt.eye {
                let u = if jt.eye { eye_dir(d0, spr_mv(&par.m, jt.gdir)) } else { jaw_dir(d0, spr_mv(&par.m, jt.gdir)) };
                self.frame(i, &par, head, d0, u);
                continue;
            }
            let (lp, lc) = (self.loc_prev[i], self.loc[i]);
            let tail = spr_apply(&anchors[jt.anchor as usize], spr_add(lp, spr_mul(spr_sub(lc, lp), alpha)));
            let u = spr_limit(spr_unit(spr_sub(tail, head)).unwrap_or(d0), aim, jt.cmax, jt.smax);
            let u = if let Some(h) = &jt.heavy { self.heavy_end(&jt, h, head, aim, u).0 } else { u };
            self.frame(i, &par, head, d0, u);
        }
    }

    /// Moves every spring vertex by its joints' swing, relative to their anchors, into `out`.
    fn output(&mut self, anchors: &[SprXf], now: u64, skel: usize) -> bool {
        let g = self.rel(anchors);
        self.coat_g.clone_from(&g);
        self.coat_w = None;
        self.out.copy_from_slice(&self.rest);
        let max_q = [16_777_215i64, 16_777_215, 65_535];
        if self.rows.rows.is_empty() {
            self.rows = SprRows::new(&self.verts, &self.heavy_v, self.cloth.as_ref(), &self.rest);
        }
        let far = if self.heavy_v.is_empty() { 9.0 } else { 16.0 };
        if !self.rows.go(false, &g, anchors, self.floor, self.inv, far, &mut self.out) {
            return false;
        }
        if let Some(l) = self.light.as_mut() {
            if self.cosmetic_cadence.stride==0 || self.cosmetic_cadence.refresh{l.turn(&g, &self.verts);}
        }
        let cloth = self.cloth_out(anchors, &g);
        if let Some(c) = self.cloth.as_mut() {
            // a point the cloth could not work out goes with the joints, as without cloth
            if c.gear.missed > 0 && !self.rows.go(true, &g, anchors, self.floor, self.inv, far, &mut self.out) {
                return false;
            }
            let inv = v43(self.inv);
            for &(k, d) in &cloth {
                let q = spr_unpack(self.rest[k as usize]);
                self.out[k as usize] = spr_word(&spr_put(v43(d), &[q[0] as i32, q[1] as i32, q[2] as i32, 0], inv));
            }
            c.gear.got = cloth;
        }
        let moved: Vec<u64> = match self.hang.as_ref() {
            Some(h) => h.pts.iter().map(|p| core::mem::replace(&mut self.out[p.k as usize], self.rest[p.k as usize])).collect(),
            None => Vec::new(),
        };
        let bw = f32::from_bits(BLINK_W.load(core::sync::atomic::Ordering::Relaxed));
        if bw > 0.0 {
            for &(k, dq) in &self.blink {
                let k = k as usize;
                let mut q = spr_unpack(self.out[k]);
                for i in 0..3 {
                    let z = dq[i] * bw;
                    let d = (z + if z < 0.0 { -0.5 } else { 0.5 }) as i64;
                    q[i] = (q[i] as i64 + d).clamp(0, max_q[i]) as u64;
                }
                self.out[k] = spr_pack(q);
            }
        }
        if !self.face_v.is_empty() {
            let mut weights = FACE_W.lock().0;
            weights[BREATH_CH] = breath_share(now, skel);
            face_add(&weights, &self.face_v, &self.face_r, &mut self.out);
            self.coat_w = Some(weights);
        }
        if let Some(h) = self.hang.as_mut() {
            for (p, &m) in h.pts.iter_mut().zip(&moved) {
                let o = &mut self.out[p.k as usize];
                p.pos = *o;
                let (now, was, m) = (spr_unpack(*o), spr_unpack(self.rest[p.k as usize]), spr_unpack(m));
                *o = spr_pack(core::array::from_fn(|i| (m[i] as i64 + now[i] as i64 - was[i] as i64).clamp(0, max_q[i]) as u64));
            }
        }
        true
    }

    fn write(&self) -> bool {
        // the near copy's points that hang on bones of their own lie at rest; the far copy has them moved
        let near = self.hang.as_ref().filter(|h| h.on).map(|h| {
            let mut o = self.out.clone();
            for p in &h.pts {
                o[p.k as usize] = p.pos;
            }
            o
        });
        let len = self.out.len() * 8;
        if rd_chk::<usize>(self.owner + nm::SGA_BUF_CPU_PTR) != Some(self.cpu)
            || rd_chk::<usize>(self.owner + nm::SGA_BUF_GPU_ADDR) != Some(self.gpu)
            || !nm_is_writable(self.cpu + self.off, len)
        {
            return false;
        }
        let folded = (!self.fold.is_empty()).then(|| {
            let mut o = near.clone().unwrap_or_else(|| self.out.clone());
            for &k in &self.fold {
                if let Some(x) = o.get_mut(k as usize) {
                    *x = self.fold_to;
                }
            }
            o
        });
        unsafe {
            core::ptr::copy_nonoverlapping(folded.as_ref().or(near.as_ref()).unwrap_or(&self.out).as_ptr() as *const u8, (self.cpu + self.off) as *mut u8, len);
        }
        self.light_write(self.cpu, near.is_some());
        let (o, cpu, gpu) = self.mirror;
        if o != 0
            && rd_chk::<usize>(o + nm::SGA_BUF_CPU_PTR) == Some(cpu)
            && rd_chk::<usize>(o + nm::SGA_BUF_GPU_ADDR) == Some(gpu)
            && nm_is_writable(cpu + self.off, len)
        {
            // SAFETY: the far copy is as long as the near one and laid out the same; checked above.
            unsafe { core::ptr::copy_nonoverlapping(self.out.as_ptr() as *const u8, (cpu + self.off) as *mut u8, len) };
            self.light_write(cpu, false);
        }
        let _ = gpu_refresh(self.gpu + self.off, len);
        true
    }

    fn step(&mut self, skel: usize, view: &crate::facial::SkeletonBufferView, e: &SprM3, now: u64) {
        use core::sync::atomic::Ordering::Relaxed;
        let far = SPRINGS_FAR.load(Relaxed);
        if !NATIVE_SPRINGS.load(Relaxed) || far {
            if !self.idle {
                self.coat_g.clear();
                self.coat_w = None;
                self.out.copy_from_slice(&self.rest);
                for p in self.hang.iter_mut().flat_map(|h| &mut h.pts) {
                    p.pos = self.rest[p.k as usize];
                }
                if let Some(l) = self.light.as_mut() {
                    l.out.copy_from_slice(&l.rest);
                }
                let ok = self.write();
                self.idle = true;
                self.live = false;
                self.last = 0;
                if far {
                    crate::log!("springs comp[{}]: at rest while far away (native_springs_far_m), rest pose written={ok}", self.comp);
                } else {
                    crate::log!("springs comp[{}]: switched off, rest pose written={ok}", self.comp);
                }
            }
            if self.hang_turn() {
                let _ = self.write();
            }
            return;
        }
        if self.idle {
            self.idle = false;
            self.live = false;
        }
        let gap = if self.last == 0 { u64::MAX } else { now.saturating_sub(self.last) };
        if gap < 12 {
            return;
        }
        self.last = now;
        if !self.anchors(skel, view, e) {
            self.live = false;
            return;
        }
        let now_xf = self.anchor_xf(1.0);
        let refresh=self.cosmetic_cadence.due(now,!self.live || gap>250);
        if refresh {self.mood_set(&MOOD_NOW.lock());}else{self.mood_firm=MOOD_NOW.lock().firm;}
        let mut why = "";
        if !self.live {
            why = "start";
        } else if gap > 250 {
            why = "pause";
        } else {
            let (mut hit, mut on) = (alloc::vec![false; self.a_q.len()], 0usize);
            let mut springy = alloc::vec![false; self.a_q.len()];
            for j in &self.joints {
                springy[j.anchor as usize] = true;
            }
            for i in 0..self.a_q.len() {
                let (a, p) = (self.a_q[i], self.p_q[i]);
                let dq = (a[0] * p[0] + a[1] * p[1] + a[2] * p[2] + a[3] * p[3]).abs();
                let c = self.bind_p.get(self.anchor_bone[i].1).copied().flatten().unwrap_or([0.0; 3]);
                let was = spr_add(spr_mv(&spr_quat_mat(p), c), self.p_t[i]);
                let moved = spr_len(spr_sub(spr_apply(&now_xf[i], c), was));
                // cos of half the turn: 45 deg, for the hands 100 deg.
                if dq < if self.anchor_hand[i] { 0.643 } else { 0.924 } || moved > 0.75 {
                    self.p_q[i] = self.a_q[i];
                    self.p_t[i] = self.a_t[i];
                    if springy[i] {
                        hit[i] = true;
                        on += 1;
                    }
                }
            }
            if on > 0 && on == springy.iter().filter(|&&x| x).count() {
                why = "jump";
            } else if on > 0 {
                self.rest_some(&now_xf, &hit);
                self.part_resets += 1;
                if self.part_resets <= 4 || crate::debug::enabled() {
                    crate::log!("springs comp[{}]: jump of anchors {:?}, only their springs to rest", self.comp, (0..hit.len()).filter(|&i| hit[i]).collect::<Vec<_>>());
                }
            }
        }
        if !why.is_empty() {
            self.wind_air=None;
            self.floor = None;
            self.floor_step(&now_xf, 0.0);
            self.rest_state(&now_xf);
            self.settle(&now_xf);
            self.cloth_do(1, &now_xf, 1.0);
            self.p_q.copy_from_slice(&self.a_q);
            self.p_t.copy_from_slice(&self.a_t);
            self.acc = 0.0;
            self.live = true;
            self.resets += 1;
            if self.resets <= 4 || crate::debug::enabled() {
                crate::log!("springs comp[{}]: reset ({why})", self.comp);
            }
            if self.output(&now_xf,now,skel) {
                let _ = self.write();
            }
            return;
        }
        // 12-18: each step gets the anchors at its own time between the last tick and this one
        // (`lead` = time since the last step, as of the last tick), and the shown pose blends the
        // last two steps by the time left over, so the springs move evenly however the frames fall.
        let gap_s = gap as f32 / 1000.0;
        let lead = self.acc;
        self.acc += gap_s;
        let mut n = (self.acc / SPR_STEP) as u32;
        let clamped = n > SPR_MAX_STEPS;
        if clamped {
            n = SPR_MAX_STEPS;
            self.acc = 0.0;
        } else {
            self.acc -= n as f32 * SPR_STEP;
        }
        let smul = f32::from_bits(NATIVE_SPRINGS_STIFF.load(Relaxed));
        let dmul = f32::from_bits(NATIVE_SPRINGS_DRAG.load(Relaxed));
        for s in 0..n {
            let f = if clamped { (s + 1) as f32 / n as f32 } else { (((s + 1) as f32 * SPR_STEP - lead) / gap_s).clamp(0.0, 1.0) };
            let xs = self.anchor_xf(f);
            if !self.heavy_v.is_empty() {
                self.floor_step(&xs, SPR_STEP);
            }
            self.substep(&xs, smul, dmul);
            self.cloth_do(0, &xs, 1.0);
        }
        self.p_q.copy_from_slice(&self.a_q);
        self.p_t.copy_from_slice(&self.a_t);
        let alpha = if clamped { 1.0 } else { (self.acc / SPR_STEP).clamp(0.0, 1.0) };
        self.pose(&now_xf, alpha);
        self.cloth_do(2, &now_xf, alpha);
        if !self.output(&now_xf,now,skel) {
            self.live = false;
            self.coat_g.clear();
            self.coat_w = None;
            self.out.copy_from_slice(&self.rest);
            if let Some(l) = self.light.as_mut() {
                l.out.copy_from_slice(&l.rest);
            }
            let _ = self.write();
            crate::log!("springs comp[{}]: a vertex moved too far, back to rest", self.comp);
            return;
        }
        self.hang_turn();
        let _ = self.write();
        self.frames += 1;
        self.steps += n;
        if self.frames == 120 || self.frames % 1800 == 0 {
            let deg = libm_acos(self.min_cos.clamp(-1.0, 1.0)) * 57.2958;
            crate::log!(
                "springs comp[{}]: frame {} steps {} resets {} (single anchors {}) widest swing {:.0} deg, stiffness x{smul} drag x{dmul}, finger bones not usable {} times",
                self.comp,
                self.frames,
                self.steps,
                self.resets,
                self.part_resets,
                deg,
                self.finger_bad
            );
            if let Some(c) = &self.cloth {
                crate::log!("springs comp[{}]: cloth: longest link {:.2} of its length, started anew {} times", self.comp, c.strain(), c.restarts);
            }
            self.min_cos = 1.0;
        }
    }
}

impl NativePedMeshSwap {
    pub fn set_avatar_expressions(&mut self, v:[Option<f32>;5]) {self.si_gp_expression=v;}
    fn tick_springs(&mut self, ped: &Ped<'_>, now: u64) {
        if !self.parts.iter().any(|p| p.springs.is_some()) {
            return;
        }
        let skel = ped_skeleton(ped);
        let Some(view) = (unsafe { crate::facial::SkeletonBufferView::from_skeleton(skel) }) else { return };
        let Ok([r, f, u]) = ped.entity().basis() else { return };
        let e: SprM3 = [[r.x, f.x, u.x], [r.y, f.y, u.y], [r.z, f.z, u.z]];
        if !e.iter().all(|row| row.iter().all(|x| x.is_finite())) {
            return;
        }
        GAME_JAW_DEG.store(f32::NAN.to_bits(), core::sync::atomic::Ordering::Relaxed);
        game_jaw(skel, &view, now);
        let mut shapes = false;
        let mut speech_caps = 0u8;
        for s in self.parts.iter().filter_map(|p| p.springs.as_ref()) {
            shapes |= !s.face_v.is_empty();
            speech_caps |= s.speech_caps;
        }
        game_face(skel, &view, now, shapes, speech_caps & 7 == 7, speech_caps & 24 == 24, self.si_gp_expression);
        game_mood(skel, ped, now, self.si_gp_expression);
        let wind_force = self.env_air.frame_active(now);
        if self.env_air.strength > 0. && self.exposure_log_due(4, now) {
            let eligible_parts = self.parts.iter().filter(|part|
                part.springs.as_ref().is_some_and(|spring| spring.wind_eligible)
            ).count();
            crate::log!("SI_EXPOSURE wind force entity={:#x} solver_air={wind_force:?} eligible_parts={eligible_parts}", self.entity);
        }
        for part in &mut self.parts {
            if let Some(sp) = part.springs.as_mut() {
                sp.wind_air=if sp.wind_eligible{wind_force}else{None};
                sp.step(skel, &view, &e, now);
            }
        }
        self.coat_skin(ped, skel, now);
    }

    /// Tells the fur coat what this body's skin does. Only while a coat of this very wearer asks for it.
    fn coat_skin(&mut self, ped: &Ped<'_>, skel: usize, now: u64) {
        let source = ped.entity().live().unwrap_or(0);
        // still air when wind is off or can't reach: the fur swings with the body all the same
        let wind = self.wind_clock.capture(crate::fur_coat::clock(), source, skel, 1, Some(self.env_air.for_fur(now)));
        let wet = self.avatar_weather.shown_wet;
        let Some(who) = ped.model().ok().and_then(|m| crate::fur_coat::person_of(m.hash() as u64)) else { return };
        let pending = self.parts.iter().filter_map(|p| p.springs.as_ref()?.hang.as_ref()).any(|h| h.list.is_empty());
        let mut looked: (Vec<bool>, Vec<[Vec<u16>; 3]>) = Default::default();
        let seen = core::cell::RefCell::new(&mut looked);
        let legs = core::cell::Cell::new(None);
        let reply = crate::fur_coat::publish_skin(
            who,
            source,
            skel,
            wind,
            wet,
            || {
                // these are two bytes each and may start anywhere; `rd_chk` wants multiples of four
                let word = |a: usize| (a > 0x1_0000 && nm_is_readable(a, 2)).then(|| unsafe { rd::<u16>(a) });
                render_data_ptrs(ped_draw_handler(ped)).into_iter().find_map(|r| {
                    let (starts, table, bones) = (rd_chk::<usize>(r + 0xa0)?, rd_chk::<usize>(r + 0xa8)?, rd_chk::<usize>(r + 0xb0)?);
                    let (cards, n) = (rd_chk::<usize>(table + 0x18)?, rd_chk::<u32>(r + 0xb8)? as usize);
                    let (card, bone) = (|i: usize| word(cards + 2 * i), |i: usize| if i < n && n <= 4096 { word(bones + 2 * i) } else { None });
                    let got = crate::fur_coat::skin_roles(&self.coat_places, |h| self.hosts.get(h).and_then(|&part| word(starts + 8 * part)).map(|x| x as usize), card, bone)?;
                    // the near list of each part, and the two further ones where the near copy is drawn there too
                    let at = |part: usize, d: usize| word(starts + 8 * part + 2 * d).map(|x| x as usize);
                    let mut s = seen.borrow_mut();
                    legs.set(Some(got));
                    s.0 = self.hosts.iter().zip(&self.parts).map(|(&part, p)| {
                        p.springs.as_ref().and_then(|s| Some((s.hang.as_ref()?, s.mirror.0 != 0))).is_some_and(|(h, far)| {
                            (0..if far { 1 } else { 3 }).filter(|&d| h.here[d]).all(|d| crate::fur_coat::hang_fits(&h.slots, at(part, d), card, bone))
                        })
                    }).collect();
                    if pending {
                        s.1 = self.hosts.iter().zip(&self.parts).map(|(&part, p)| {
                            let len = model_palette(p.model).len();
                            core::array::from_fn(|d| at(part, d).map_or(Vec::new(), |a| (0..len).map(|k| card(a + k).and_then(|c| bone(c as usize)).unwrap_or(u16::MAX)).collect()))
                        }).collect();
                    }
                    Some(got)
                })
            },
            |wants| {
                let mut v: Vec<(u16, [f32; 12])> = Vec::new();
                for sp in self.parts.iter().filter_map(|p| p.springs.as_ref()) {
                    for (j, g) in sp.joints.iter().zip(&sp.coat_g) {
                        if wants.contains(&j.src) && !v.iter().any(|x| x.0 == j.src) {
                            let (m, t) = (&g.m, &g.t);
                            v.push((j.src, [m[0][0], m[0][1], m[0][2], t[0], m[1][0], m[1][1], m[1][2], t[1], m[2][0], m[2][1], m[2][2], t[2]]));
                        }
                    }
                }
                v
            },
            || self.parts.iter().filter_map(|p| p.springs.as_ref()).find_map(|s| s.coat_w),
            |list| {
                let fit = seen.borrow();
                let hs = || self.parts.iter().enumerate().filter_map(|(k, p)| Some((k, p.springs.as_ref()?.hang.as_ref()?)));
                let hung = hs().filter(|(k, h)| fit.0.get(*k) == Some(&true) && !h.pts.is_empty() && h.list == list).flat_map(|(_, h)| h.slots.iter().copied()).collect();
                (hung, hs().any(|(_, h)| h.on))
            },
        );
        let (fit, lists) = looked;
        if pending && !reply.list.is_empty() && lists.len() == self.parts.len() && lists.iter().all(|l| !l[0].is_empty()) {
            // bones something of the avatar hangs on, near or far
            let mut avoid: Vec<u16> = Vec::new();
            for (p, l) in self.parts.iter().zip(&lists) {
                let used = p.springs.as_ref().and_then(|s| {
                    let h = s.hang.as_ref()?;
                    let mut u = h.used(s.cpu)?;
                    if s.mirror.0 != 0 {
                        u.extend(h.used(s.mirror.1)?);
                    }
                    Some(u)
                });
                for l in l {
                    match &used {
                        Some(u) => avoid.extend(u.iter().filter_map(|&k| l.get(k as usize))),
                        None => avoid.extend(l),
                    }
                }
            }
            for (p, l) in self.parts.iter_mut().zip(&lists) {
                let Some(sp) = p.springs.as_mut() else { continue };
                let Some(mut h) = sp.hang.take() else { continue };
                if h.list.is_empty() {
                    let mut parts = sp.hang_parts(&reply.list);
                    let n = reply.list.len() as u16;
                    let thighs = match (legs.get(), h.used(sp.cpu)) {
                        (Some(r), Some(u)) if n as usize + 2 <= crate::fur_coat::EXTRAS => crate::fur_coat::other_thighs(crate::fur_coat::person_at(who), &l[0], &u, &r),
                        _ => Vec::new(),
                    };
                    parts.splice(0..0, thighs.iter().map(|t| n + t.0));
                    h.here = core::array::from_fn(|d| 2 * l[d].iter().zip(&l[0]).filter(|x| x.0 == x.1).count() > l[0].len());
                    h.slots = crate::fur_coat::own_slots(crate::fur_coat::person_at(who), &parts, &l[0], &mut avoid);
                    h.thighs = thighs.into_iter().filter_map(|t| Some((h.slots.iter().find(|s| s.0 == n + t.0)?.1 as u32, t.1))).collect();
                    crate::log!("fur coat: comp[{}] {} of {} moving parts get a bone, detail levels {:?}: {:?}", sp.comp, h.slots.len(), parts.len(), h.here, h.slots);
                    sp.hang_points(&mut h, &reply.list);
                }
                sp.hang = Some(h);
            }
        }
        for (k, sp) in self.parts.iter_mut().enumerate().filter_map(|(k, p)| Some((k, p.springs.as_mut()?))) {
            sp.coat_carried = reply.carried;
            let Some(mut h) = sp.hang.take() else { continue };
            let f = fit.get(k).copied().unwrap_or(false) && h.list == reply.list;
            if f != h.fit && !reply.list.is_empty() {
                crate::log!("fur coat: comp[{}] bone list {} for moving parts", sp.comp, if f { "right" } else { "not right" });
            }
            h.fit = f;
            sp.hang = Some(h);
        }
    }
}


// 12-19: character switch fix (work/regular/switchfix_lib.py / switchfix_mesh.py).
pub static NATIVE_PLAY_AS_FORCE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_STRICT_SPLIT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub static NATIVE_KEEP_NPC: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);


impl NativePedMeshSwap {
    /// 12-19: why `rebind_outfit` can't rebind now (read-only; mirrors its checks).
    pub fn rebind_diag(&self, ped: &Ped<'_>) -> String {
        use core::fmt::Write;
        let mut o = String::new();
        let dh = ped_draw_handler(ped);
        let ent = ped.entity().live().unwrap_or(0);
        let _ = write!(o, "dh {dh:#x} (was {:#x}), entity {} , parts {}, live [", self.comp_guard.draw_handler,
            if ent == self.entity { "same" } else { "CHANGED" }, self.parts.len());
        for p in &self.parts {
            let lods = rd_chk::<usize>(p.drawable + nm::DRAWABLE_LODS);
            let priv_ok = p.private_entry.map(|(_, d)| rd_chk::<usize>(d + nm::DRAWABLE_LODS).is_some_and(plausible));
            let _ = write!(o, "{}{} ", if lods == Some(p.lod0) { "orig-ok" } else { "ORIG-LODS-CHANGED" },
                match priv_ok { Some(true) => "/priv-ok", Some(false) => "/PRIV-BAD", None => "" });
        }
        let _ = write!(o, "], hosts {:?}", self.hosts);
        if dh == 0 { return o; }
        for &r in &render_data_ptrs(dh) {
            let cc = rd_chk::<u32>(r + nm::RD_COMP_COUNT).unwrap_or(0) as usize;
            let ep = rd_chk::<usize>(r + nm::RD_COMP_ENTRIES).unwrap_or(0);
            let src = rd_chk::<usize>(r + 0x30).unwrap_or(0);
            let sc = rd_chk::<u32>(r + 0x28).unwrap_or(0);
            let _ = write!(o, " | rd {r:#x} comps {cc} src {src:#x} n {sc}");
            if !plausible(ep) || !(2..=MAX_PED_COMPONENTS).contains(&cc) { let _ = write!(o, " (entries {ep:#x} bad)"); continue; }
            for (k, p) in self.parts.iter().enumerate() {
                let target = p.private_entry.map(|(_, d)| d).unwrap_or(p.drawable);
                let at = |base: usize, stride: usize| (0..cc).find(|i| rd_chk::<usize>(base + i * stride + nm::COMP_DRW_HD).is_some_and(|q| q == p.drawable || q == target))
                    .map(|i| (i, rd_chk::<usize>(base + i * stride + nm::COMP_DRW_HD) == Some(target) && target != p.drawable, rd_chk::<usize>(base + i * stride + nm::COMP_SG_HD).unwrap_or(0)));
                let e = at(ep, nm::COMP_ENTRY_STRIDE);
                let sl = if plausible(src) { at(src, 0x50) } else { None };
                let _ = write!(o, "; part{k}: entry {} src {}",
                    e.map_or(String::from("NOT FOUND"), |(i, pv, sg)| alloc::format!("{i}{} sg {sg:#x}", if pv { " ours" } else { " orig" })),
                    sl.map_or(String::from("NOT FOUND"), |(i, pv, sg)| alloc::format!("{i}{} sg {sg:#x}", if pv { " ours" } else { " orig" })));
            }
            let _ = write!(o, "; HD [");
            for i in 0..cc.min(20) {
                let _ = write!(o, "{:x} ", rd_chk::<usize>(ep + i * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_HD).unwrap_or(0) & 0xffffff);
            }
            let _ = write!(o, "]");
        }
        let _ = write!(o, "; part drawables [");
        for p in &self.parts {
            let _ = write!(o, "{:x}/{:x} ", p.drawable & 0xffffff, p.private_entry.map_or(0, |(_, d)| d & 0xffffff));
        }
        let _ = write!(o, "]");
        o
    }
}


impl NativePedMeshSwap {
    /// 12-19: her outfit pieces were unloaded (an NPC far away). Puts her outfit visibility back on
    /// the render data that is still live (hide mask, low-LOD count, and entry flags when the entry
    /// list is unchanged) and drops the swap without writing to the unloaded pieces or releasing
    /// textures a material may still hold (kept for the next install). Returns how many render datas
    /// were un-hidden, and the textures.
    pub fn drop_after_unload(self, dh: usize) -> (usize, SwapTextures) {
        let live = render_data_ptrs(dh);
        let mut n = 0;
        for b in &self.comp_guard.backups {
            if !live.contains(&b.render_data) || !nm_is_writable(b.render_data, 0x400) {
                continue;
            }
            unsafe {
                wr::<[u32; 2]>(b.render_data + nm::RD_HIDDEN_MASK, b.hidden_mask);
                wr::<i32>(b.render_data + nm::RD_LOW_LOD_COUNT, b.low_lod_count);
                if rd_chk::<usize>(b.render_data + nm::RD_COMP_ENTRIES) == b.entry_flags.first().map(|v| v.0)
                    && rd_chk::<u32>(b.render_data + nm::RD_COMP_COUNT).map(|c| c as usize) == Some(b.entry_flags.len())
                {
                    for &(e, f) in &b.entry_flags {
                        if nm_is_writable(e, 0x50) {
                            wr::<u8>(e + nm::COMP_FLAGS, f);
                        }
                    }
                }
            }
            n += 1;
        }
        let t = self.forget_keep_textures();
        (n, t)
    }
}

/// 12-19: whether the ped's outfit entries `idx` all hold an HD drawable (detailed pieces loaded).
pub fn ped_hd_loaded(ped: &Ped<'_>, idx: &[usize]) -> bool {
    let dh = ped_draw_handler(ped);
    if dh == 0 {
        return false;
    }
    let rds = render_data_ptrs(dh);
    !rds.is_empty()
        && rds.iter().all(|&r| {
            let cc = rd_chk::<u32>(r + nm::RD_COMP_COUNT).unwrap_or(0) as usize;
            let ep = rd_chk::<usize>(r + nm::RD_COMP_ENTRIES).unwrap_or(0);
            plausible(ep)
                && idx.iter().all(|&i| i < cc && rd_chk::<usize>(ep + i * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_HD).is_some_and(plausible))
        })
}


/// 12-19 round 7: a dropped swap's textures: colour, [flat normal, surface], normal map.
pub type SwapTextures = (Option<RuntimeTexture>, [Option<RuntimeTexture>; 2], Option<RuntimeTexture>);

impl NativePedMeshSwap {
    /// Takes the textures out (to reuse them) and drops the swap without writing to its memory.
    pub fn forget_keep_textures(mut self) -> SwapTextures {
        let t = (self.pending_tex.take(), [self.pending_aux[0].take(), self.pending_aux[1].take()], self.fur_normal.take());
        core::mem::forget(self);
        t
    }

    /// [`install_multi`](Self::install_multi) with the textures of a dropped swap.
    pub fn install_multi_reuse(
        g: &Game<'_>,
        ped: &Ped<'_>,
        asset: &GlbAsset,
        tex_name: &str,
        tex: RuntimeTexture,
        aux: [Option<RuntimeTexture>; 2],
        fur: Option<RuntimeTexture>,
    ) -> Option<Self> {
        Self::install_multi_inner(g, ped, asset, tex_name, None, Some((tex, aux)), fur)
    }
}

struct SlotWatch {
    key: (usize, usize),
    tick: u32,
    lines: u32,
    shaders: Vec<(usize, usize, usize)>,
    slots: Vec<(usize, usize, u32, u16, usize)>,
    entries: Vec<(usize, usize, [usize; 6])>,
}

static SLOT_WATCH: viper_rt::sys::Mutex<Option<SlotWatch>> = viper_rt::sys::Mutex::new(None);
const SLOT_WATCH_EVERY: u32 = 20;
const SLOT_WATCH_LINES: u32 = 80;

fn watch_group_shaders(sg: usize) -> Vec<usize> {
    let mut v = Vec::new();
    let (Some(list), Some(cnt)) = (rd_chk::<usize>(sg + nm::SG_SHADERS), rd_chk::<u16>(sg + nm::SG_COUNT)) else { return v };
    if !plausible(list) {
        return v;
    }
    for i in 0..(cnt as usize).min(MAX_GROUP_SHADERS) {
        v.push(rd_chk::<usize>(list + 8 * i).unwrap_or(0));
    }
    v
}

fn watch_shader_slots(sh: usize) -> Vec<(u32, u16, usize)> {
    let mut v = Vec::new();
    if !plausible(sh) || !shader_readable(sh) {
        return v;
    }
    let Some(tpl) = rd_chk::<usize>(sh + nm::SHADER_TEMPLATE) else { return v };
    if !plausible(tpl) {
        return v;
    }
    let Some(eff) = rd_chk::<usize>(tpl) else { return v };
    if !plausible(eff) {
        return v;
    }
    let lcnt = rd_chk::<u8>(eff + nm::EFFECT_LOCAL_COUNT).unwrap_or(0) as usize;
    let locals = rd_chk::<usize>(eff + nm::EFFECT_LOCALS).unwrap_or(0);
    let data = rd_chk::<usize>(sh + nm::SHADER_DATA).unwrap_or(0);
    if !plausible(locals) || !plausible(data) {
        return v;
    }
    for li in 0..lcnt.min(128) {
        let lp = locals + li * 16;
        if rd_chk::<u8>(lp + 12) != Some(VAR_TYPE_TEXTURE) {
            continue;
        }
        let (Some(name), Some(slot)) = (rd_chk::<u32>(lp), rd_chk::<u16>(lp + 8)) else { continue };
        if slot > 64 {
            continue;
        }
        v.push((name, slot, rd_chk::<usize>(data + 8 * slot as usize).unwrap_or(0)));
    }
    v
}

impl NativePedMeshSwap {
    fn watch_label(&self, g: &Game<'_>, sh: usize, slot: u16) -> String {
        let data = rd_chk::<usize>(sh + nm::SHADER_DATA).unwrap_or(0);
        if !plausible(data) {
            return String::from("?");
        }
        let view = instance_get_texture_view(data, slot);
        let ours = [
            (self.pending_tex, "our colour"),
            (self.fur_normal, "our normal map"),
            (self.pending_aux[0], "our flat normal"),
            (self.pending_aux[1], "our surface"),
        ];
        for (t, name) in ours {
            if t.and_then(|t| resolve_runtime_texture_ptr(g, t)) == Some(view) && view != 0 {
                return alloc::format!("{name} {view:x}");
            }
        }
        if plausible(view) && OUR_VIEWS.contains(view) {
            return alloc::format!("ours(view) {view:x}");
        }
        alloc::format!("game {view:x}")
    }

    fn watch_entries(&self) -> Vec<(usize, usize, [usize; 6])> {
        let mut v = Vec::new();
        let dh = self.comp_guard.draw_handler;
        if dh == 0 {
            return v;
        }
        for &r in &render_data_ptrs(dh) {
            let cc = rd_chk::<u32>(r + nm::RD_COMP_COUNT).unwrap_or(0) as usize;
            let ep = rd_chk::<usize>(r + nm::RD_COMP_ENTRIES).unwrap_or(0);
            if !plausible(ep) {
                continue;
            }
            for &i in &self.hosts {
                if i >= cc {
                    continue;
                }
                let e = ep + i * nm::COMP_ENTRY_STRIDE;
                let w = [nm::COMP_DRW_LOW, nm::COMP_SG_LOW, nm::COMP_DRW_MID, nm::COMP_SG_MID, nm::COMP_DRW_HD, nm::COMP_SG_HD]
                    .map(|o| rd_chk::<usize>(e + o).unwrap_or(0));
                v.push((r, i, w));
            }
        }
        v
    }

    /// 12-19 round 7, log only: every texture slot of the host materials, the groups' material
    /// pointers and the host outfit entries, checked every 20 ticks; changes are logged with what
    /// the slot now holds (one of our textures or the game's).
    /// Log only: the buffers behind our private mesh and the original part it was copied from.
    /// `when` empty = log only what changed since the last call.
    pub fn mesh_log(&self, when: &str) {
        let now = viper_rt::sys::now_ms() as u64;
        let mut st = MESH_LOG.lock();
        if !when.is_empty() { st.until = now + 8000; }
        // Every tick for 8 s after the install or the reveal, then once every 500 ms.
        if when.is_empty() && now > st.until && now.saturating_sub(st.last) < 500 { return; }
        st.last = now;
        for p in &self.parts {
            let Some((_, private)) = p.private_entry else { continue };
            for (who, drw) in [("orig", p.drawable), ("ours", private)] {
                let rows = mesh_rows(drw);
                let key = (drw, who == "ours");
                let old = st.rows.iter().position(|(k, _)| *k == key);
                if when.is_empty() {
                    let Some(i) = old else { continue };
                    if st.rows[i].1 == rows { continue; }
                    st.changes += 1;
                    if st.changes <= 60 {
                        for r in rows.iter().filter(|r| !st.rows[i].1.contains(r)) {
                            crate::log!("mesh log: CHANGED {who} {drw:#x} {r}");
                        }
                    }
                } else {
                    for r in &rows { crate::log!("mesh log: {when} {who} {drw:#x} {r}"); }
                }
                match old { Some(i) => st.rows[i].1 = rows, None => st.rows.push((key, rows)) }
            }
        }
        // Outfits seen long ago are dropped, so the list stays short.
        while st.rows.len() > 12 { st.rows.remove(0); }
    }

    pub fn slot_watch(&self, g: &Game<'_>) {
        if !self.tex_bound || self.render_data_moved() || self.host_sgs.is_empty() {
            return;
        }
        let key = (self.entity, self.host_sgs[0]);
        let mut st = SLOT_WATCH.lock();
        if st.as_ref().map(|w| w.key) != Some(key) {
            let mut w = SlotWatch { key, tick: 0, lines: 0, shaders: Vec::new(), slots: Vec::new(), entries: self.watch_entries() };
            let mut seen: Vec<usize> = Vec::new();
            for &sg in &self.host_sgs {
                if seen.contains(&sg) {
                    continue;
                }
                seen.push(sg);
                let comp = w.entries.iter().find(|e| e.2[5] == sg || e.2[3] == sg || e.2[1] == sg).map(|e| e.1);
                for (si, sh) in watch_group_shaders(sg).into_iter().enumerate() {
                    w.shaders.push((sg, si, sh));
                    let mut line = alloc::format!("slot watch: start group {sg:x} (comp {comp:?}) shader {si} {sh:x}:");
                    for (name, slot, raw) in watch_shader_slots(sh) {
                        w.slots.push((sg, si, name, slot, raw));
                        line += &alloc::format!(" {name:08x}@{slot}={}", self.watch_label(g, sh, slot));
                    }
                    crate::log!("{line}");
                }
            }
            let mut line = String::from("slot watch: start entries");
            for (r, i, e) in &w.entries {
                line += &alloc::format!(" | rd {r:x} comp {i}: low {:x}/{:x} mid {:x}/{:x} hd {:x}/{:x}", e[0], e[1], e[2], e[3], e[4], e[5]);
            }
            crate::log!("{line}");
            *st = Some(w);
            return;
        }
        let Some(w) = st.as_mut() else { return };
        w.tick += 1;
        if w.tick % SLOT_WATCH_EVERY != 0 || w.lines > SLOT_WATCH_LINES {
            return;
        }
        let mut out: Vec<String> = Vec::new();
        let mut i = 0;
        while i < w.shaders.len() {
            let (sg, si, old) = w.shaders[i];
            let now = watch_group_shaders(sg).get(si).copied().unwrap_or(0);
            if now != old {
                w.shaders[i].2 = now;
                w.slots.retain(|s| !(s.0 == sg && s.1 == si));
                let mut line = alloc::format!("slot watch: group {sg:x} shader {si}: material {old:x} -> {now:x} (replaced by the game); now:");
                for (name, slot, raw) in watch_shader_slots(now) {
                    w.slots.push((sg, si, name, slot, raw));
                    line += &alloc::format!(" {name:08x}@{slot}={}", self.watch_label(g, now, slot));
                }
                out.push(line);
            }
            i += 1;
        }
        for k in 0..w.slots.len() {
            let (sg, si, name, slot, old) = w.slots[k];
            let Some(&(_, _, sh)) = w.shaders.iter().find(|s| s.0 == sg && s.1 == si) else { continue };
            let data = rd_chk::<usize>(sh + nm::SHADER_DATA).unwrap_or(0);
            if !plausible(data) {
                continue;
            }
            let now = rd_chk::<usize>(data + 8 * slot as usize).unwrap_or(0);
            if now != old {
                w.slots[k].4 = now;
                out.push(alloc::format!("slot watch: group {sg:x} shader {si} {sh:x} {name:08x}@{slot}: {old:x} -> {now:x} = {}", self.watch_label(g, sh, slot)));
            }
        }
        let ent = self.watch_entries();
        if ent != w.entries {
            let mut line = String::from("slot watch: entries changed");
            for (r, i, e) in &ent {
                let was = w.entries.iter().find(|x| x.0 == *r && x.1 == *i).map(|x| x.2);
                if was == Some(*e) {
                    continue;
                }
                line += &alloc::format!(" | rd {r:x} comp {i}: low {:x}/{:x} mid {:x}/{:x} hd {:x}/{:x} (was {})", e[0], e[1], e[2], e[3], e[4], e[5],
                    was.map_or(String::from("none"), |x| alloc::format!("{:x}/{:x} {:x}/{:x} {:x}/{:x}", x[0], x[1], x[2], x[3], x[4], x[5])));
            }
            out.push(line);
            w.entries = ent;
        }
        for line in out {
            w.lines += 1;
            if w.lines > SLOT_WATCH_LINES {
                crate::log!("slot watch: more than {SLOT_WATCH_LINES} changes for this swap; no more logged");
                break;
            }
            crate::log!("{line}");
        }
    }
}


/// 12-19 round 8: `ENTITY::_ENSURE_ENTITY_IS_HIGH_PRIORITY` (0x7CD027BC15860A21, handler RVA
/// 0x03C08000), `(Handle entity, bool on, bool p2)`. In the 1.0.2.1 exe it registers the entity with
/// a streaming manager (request type 0x1d, priority 5) and sets bit 0 (on) and bit 1 (!p2) of its
/// record. Called through the handler only if its first bytes and its hash store match the exe.
pub fn ensure_entity_high_priority(h: crate::ScriptHandle, on: bool, p2: bool) -> bool {
    const RVA: u32 = 0x03C0_8000;
    const SIG: [u8; 15] = [0x56, 0x57, 0x48, 0x83, 0xec, 0x38, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xce, 0x78, 0x41];
    const ID_RVA: u32 = 0x03C0_8053;
    const ID: [u8; 10] = [0x48, 0xb9, 0x21, 0x0a, 0x86, 0x15, 0xbc, 0x27, 0xd0, 0x7c];
    let a = game_addr(RVA);
    let b = game_addr(ID_RVA);
    if !nm_is_readable(a, 16) || !nm_is_readable(b, 10) {
        return false;
    }
    let ok = unsafe {
        core::slice::from_raw_parts(a as *const u8, SIG.len()) == SIG && core::slice::from_raw_parts(b as *const u8, ID.len()) == ID
    };
    if !ok {
        return false;
    }
    let mut args = viper_rt::command::Args::new();
    args.handle(h).bool(on).bool(p2);
    // SAFETY: the handler checked above; (Handle, bool, bool) -> nothing.
    unsafe { viper_rt::command::invoke(a, &args, 0) };
    true
}


/// 12-19 round 8b: a ped's model info, read like the exe's lookup at RVA 0x04E59150 (model index at
/// entity+0x9C; pool record index from the table at 0x0ABBEED8; record = base + index * stride).
pub fn ped_model_info(ent: usize) -> Option<(u32, usize)> {
    let idx = rd_chk::<u32>(ent + 0x9C)?;
    if idx & 0x3E_0000 != 0x6_0000 {
        return None;
    }
    let mul = rd_chk::<u32>(game_addr(0x0ABB_EECC))?;
    let arr = rd_chk::<usize>(game_addr(0x0ABB_EED8))?;
    if !plausible(arr) {
        return None;
    }
    let k = (idx & 0x1_FFFF).wrapping_mul(mul).wrapping_add(0x12) as usize;
    let slot = rd_chk::<u16>(arr + 2 * k)?;
    if slot == 0xFFFF {
        return None;
    }
    let pool = rd_chk::<usize>(game_addr(0x0ABB_EEE8))?;
    if !plausible(pool) {
        return None;
    }
    let stride = rd_chk::<usize>(pool + 0x128)?;
    let base = rd_chk::<usize>(pool + 0x120)?;
    let mi = base.checked_add((slot as usize).checked_mul(stride)?)?;
    plausible(mi).then_some((idx, mi))
}

fn model_floats(at: usize, len: usize) -> String {
    use core::fmt::Write;
    let mut o = String::new();
    for off in (0..len).step_by(4) {
        let Some(v) = rd_chk::<f32>(at + off) else { break };
        let a = v.abs();
        let x = a * 20.0;
        if v.is_finite() && (0.05..=5000.0).contains(&a) && (x - ((x + 0.5) as u64) as f32).abs() < 1e-3 {
            let _ = write!(o, " {off:x}={v}");
        }
    }
    o
}

/// 12-19 round 8b, log only: model index, model info, its +0x88 data (where GET_PED_QUALITY reads
/// +0x118), and the round-looking floats in both.
pub fn model_data_dump_ped(ped: &Ped<'_>) -> String {
    match ped.entity().live() {
        Ok(e) => model_data_dump(e),
        Err(_) => String::from("no live entity"),
    }
}

pub fn model_data_dump(ent: usize) -> String {
    let Some((idx, mi)) = ped_model_info(ent) else {
        return alloc::format!("entity {ent:#x}: model info not found (index {:?})", rd_chk::<u32>(ent + 0x9C));
    };
    let init = rd_chk::<usize>(mi + 0x88).unwrap_or(0);
    let q = if plausible(init) { rd_chk::<u32>(init + 0x118) } else { None };
    alloc::format!(
        "entity {ent:#x} index {idx:#x} model info {mi:#x} data {init:#x} quality {q:?} | model info floats:{} | data floats:{}",
        model_floats(mi, 0x200),
        if plausible(init) { model_floats(init, 0x300) } else { String::from(" -") }
    )
}


fn handler_at(rva: u32, sig: &[u8], id_rva: u32, id: &[u8]) -> Option<usize> {
    let a = game_addr(rva);
    let b = game_addr(id_rva);
    if !nm_is_readable(a, sig.len()) || !nm_is_readable(b, id.len()) {
        return None;
    }
    let ok = unsafe { core::slice::from_raw_parts(a as *const u8, sig.len()) == sig && core::slice::from_raw_parts(b as *const u8, id.len()) == id };
    ok.then_some(a)
}

/// 12-19 round 9: `STREAMING::SET_HD_AREA(Vec3 pos, f32 radius)` (0x05CA34B247746FA5, handler RVA
/// 0x04462210 â†’ 0x022033D0: area at 0x071290D0, enabled byte 0x071290C0; read each frame by
/// 0x022004B0, which queries the world in the box and raises detail there).
pub fn set_hd_area(x: f32, y: f32, z: f32, r: f32) -> bool {
    let Some(a) = handler_at(
        0x0446_2210,
        &[0x56, 0x57, 0x48, 0x83, 0xec, 0x38, 0x83, 0x79, 0x10, 0x00, 0x48, 0x89, 0xce, 0x78, 0x37],
        0x0446_2259,
        &[0x48, 0xb9, 0xa5, 0x6f, 0x74, 0x47, 0xb2, 0x34, 0xca, 0x05],
    ) else {
        return false;
    };
    let mut args = viper_rt::command::Args::new();
    args.push_slots(&[x.to_bits() as u64 | (y.to_bits() as u64) << 32, z.to_bits() as u64]).f32(r);
    // SAFETY: handler checked above; (Vec3, f32) -> nothing.
    unsafe { viper_rt::command::invoke(a, &args, 0) };
    true
}

/// 12-19 round 9: `STREAMING::CLEAR_HD_AREA()` (0xB1AD8D7227C4DDBC, handler RVA 0x0445CE50).
pub fn clear_hd_area() -> bool {
    let Some(a) = handler_at(
        0x0445_CE50,
        &[0x56, 0x48, 0x83, 0xec, 0x20, 0x83, 0x79, 0x10, 0x00, 0x78, 0x21],
        0x0445_CE7F,
        &[0x48, 0xb9, 0xbc, 0xdd, 0xc4, 0x27, 0x72, 0x8d, 0xad, 0xb1],
    ) else {
        return false;
    };
    let args = viper_rt::command::Args::new();
    // SAFETY: handler checked above; () -> nothing.
    unsafe { viper_rt::command::invoke(a, &args, 0) };
    true
}

struct PedDiff {
    ent: usize,
    dh: usize,
    snap: Vec<u32>,
    counts: Vec<u8>,
    tick: u32,
    recent: Vec<(u32, u16, u32, u32)>,
}

static PED_DIFF: viper_rt::sys::Mutex<Option<PedDiff>> = viper_rt::sys::Mutex::new(None);
const PED_DIFF_PED: usize = 0x2000;
const PED_DIFF_DH: usize = 0x800;

fn ped_diff_read(ent: usize, dh: usize) -> Option<Vec<u32>> {
    if !nm_is_readable(ent, PED_DIFF_PED) {
        return None;
    }
    let mut v: Vec<u32> = unsafe { core::slice::from_raw_parts(ent as *const u32, PED_DIFF_PED / 4) }.to_vec();
    if plausible(dh) && nm_is_readable(dh, PED_DIFF_DH) {
        v.extend_from_slice(unsafe { core::slice::from_raw_parts(dh as *const u32, PED_DIFF_DH / 4) });
    } else {
        v.extend(core::iter::repeat(0).take(PED_DIFF_DH / 4));
    }
    Some(v)
}

/// 12-19 round 9, log only: every 4 calls, compares her ped (0x2000 bytes) and draw handler (0x800)
/// with the last copy; counts how often each word changes and keeps the changes of the last ~60 calls.
pub fn ped_diff_tick(ped: &Ped<'_>) {
    let Ok(ent) = ped.entity().live() else { return };
    let dh = ped_draw_handler(ped);
    let mut st = PED_DIFF.lock();
    if st.as_ref().map(|w| (w.ent, w.dh)) != Some((ent, dh)) {
        if let Some(snap) = ped_diff_read(ent, dh) {
            let n = snap.len();
            *st = Some(PedDiff { ent, dh, snap, counts: alloc::vec![0; n], tick: 0, recent: Vec::new() });
        }
        return;
    }
    let Some(w) = st.as_mut() else { return };
    w.tick += 1;
    if w.tick % 4 != 0 {
        return;
    }
    let Some(now) = ped_diff_read(ent, dh) else { return };
    let t = w.tick;
    w.recent.retain(|r| t.wrapping_sub(r.0) <= 60);
    for i in 0..now.len().min(w.snap.len()) {
        if now[i] != w.snap[i] {
            w.counts[i] = w.counts[i].saturating_add(1);
            if w.recent.len() < 4096 {
                w.recent.push((t, i as u16, w.snap[i], now[i]));
            }
        }
    }
    w.snap = now;
}

/// 12-19 round 9, log only: the rarely changing words (changed at most 6 times so far) that changed
/// in the last ~60 calls, at an unload or reload of her outfit pieces.
pub fn ped_diff_log(event: &str) {
    use core::fmt::Write;
    let st = PED_DIFF.lock();
    let Some(w) = st.as_ref() else { return };
    let mut o = String::new();
    let mut n = 0;
    for &(t, i, a, b) in &w.recent {
        if w.counts[i as usize] > 6 {
            continue;
        }
        n += 1;
        if n > 48 {
            break;
        }
        let i = i as usize * 4;
        let (base, off) = if i < PED_DIFF_PED { ("ped", i) } else { ("dh", i - PED_DIFF_PED) };
        let _ = write!(o, " {base}+{off:x}:{a:x}->{b:x}(n{},t-{})", w.counts[i / 4], w.tick.wrapping_sub(t));
    }
    crate::log!("native_mesh: ped diff at {event} (ped {:#x}, dh {:#x}, {} rare changes):{o}", w.ent, w.dh, n);
}


const HDW_N: usize = 256;
const HDW_W: usize = 30;
#[allow(clippy::declare_interior_mutable_const)]
const HDW_Z64: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const HDW_ROW: [core::sync::atomic::AtomicU64; HDW_W] = [HDW_Z64; HDW_W];
static HDW_RECS: [[core::sync::atomic::AtomicU64; HDW_W]; HDW_N] = [HDW_ROW; HDW_N];
#[allow(clippy::declare_interior_mutable_const)]
const HDW_ZB: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static HDW_READY: [core::sync::atomic::AtomicBool; HDW_N] = [HDW_ZB; HDW_N];
#[allow(clippy::declare_interior_mutable_const)]
const HDW_ZU: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_ADDR: [core::sync::atomic::AtomicUsize; 4] = [HDW_ZU; 4];
static HDW_LEN: [core::sync::atomic::AtomicUsize; 4] = [HDW_ZU; 4];
static HDW_SEEN: [core::sync::atomic::AtomicU64; 256] = [HDW_Z64; 256];
static HDW_SEEN_N: [core::sync::atomic::AtomicUsize; 256] = [HDW_ZU; 256];
static HDW_SLOT_N: [core::sync::atomic::AtomicUsize; 4] = [HDW_ZU; 4];
static HDW_CAP: [core::sync::atomic::AtomicUsize; 4] = [HDW_ZU; 4];

/// Clears the repeat table and per-slot counts (the watch moved to other addresses).
fn hdw_reset_keys() {
    use core::sync::atomic::Ordering::Relaxed;
    for i in 0..256 {
        HDW_SEEN[i].store(0, Relaxed);
        HDW_SEEN_N[i].store(0, Relaxed);
    }
    for i in 0..4 {
        HDW_SLOT_N[i].store(0, Relaxed);
    }
}
static HDW_KEYMODE: [core::sync::atomic::AtomicUsize; 4] = [HDW_ZU; 4];
static HDW_PREV: [core::sync::atomic::AtomicUsize; 4] = [HDW_ZU; 4];
static HDW_NAMEIX: [core::sync::atomic::AtomicUsize; 4] = [HDW_ZU; 4];
static HDW_COUNT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_SHOWN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_OTHER: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_REPEAT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_OTHER_SHOWN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_LO: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_HI: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_ARMED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static HDW_EVER: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static HDW_VEH: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_MODE: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_THREADS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_BUSY: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static HDW_FULL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
const HDW_NAMES: [&str; 9] = ["comp 7 HD drawable", "comp 8 HD drawable", "entries pointer", "draw handler +0x2c", "her request frame (var+0x3c4)", "her detail level (var+0x2f0)", "her apply frame (var+0x3c8)", "her entity flags (+0x94)", "her rebuild-job slot (dh+0xa28)"];

#[repr(C, align(16))]
struct HdwCtx([u8; 0x4D0]);

struct HdwApi {
    snap: unsafe extern "system" fn(u32, u32) -> isize,
    first: unsafe extern "system" fn(isize, *mut u32) -> i32,
    next: unsafe extern "system" fn(isize, *mut u32) -> i32,
    open: unsafe extern "system" fn(u32, i32, u32) -> isize,
    suspend: unsafe extern "system" fn(isize) -> u32,
    resume: unsafe extern "system" fn(isize) -> u32,
    getc: unsafe extern "system" fn(isize, *mut u8) -> i32,
    setc: unsafe extern "system" fn(isize, *const u8) -> i32,
    close: unsafe extern "system" fn(isize) -> i32,
    pid: unsafe extern "system" fn() -> u32,
    tid: unsafe extern "system" fn() -> u32,
    create: unsafe extern "system" fn(*mut core::ffi::c_void, usize, unsafe extern "system" fn(*mut core::ffi::c_void) -> u32, *mut core::ffi::c_void, u32, *mut u32) -> isize,
    wait: unsafe extern "system" fn(isize, u32) -> u32,
    add_veh: unsafe extern "system" fn(u32, unsafe extern "system" fn(*mut [usize; 2]) -> i32) -> *mut core::ffi::c_void,
}

fn hdw_api() -> Option<HdwApi> {
    unsafe {
        let k = |n: &str| viper_rt::win32::resolve_proc("kernel32.dll", n);
        Some(HdwApi {
            snap: core::mem::transmute(k("CreateToolhelp32Snapshot")?),
            first: core::mem::transmute(k("Thread32First")?),
            next: core::mem::transmute(k("Thread32Next")?),
            open: core::mem::transmute(k("OpenThread")?),
            suspend: core::mem::transmute(k("SuspendThread")?),
            resume: core::mem::transmute(k("ResumeThread")?),
            getc: core::mem::transmute(k("GetThreadContext")?),
            setc: core::mem::transmute(k("SetThreadContext")?),
            close: core::mem::transmute(k("CloseHandle")?),
            pid: core::mem::transmute(k("GetCurrentProcessId")?),
            tid: core::mem::transmute(k("GetCurrentThreadId")?),
            create: core::mem::transmute(k("CreateThread")?),
            wait: core::mem::transmute(k("WaitForSingleObject")?),
            add_veh: core::mem::transmute(k("AddVectoredExceptionHandler")?),
        })
    }
}

/// Vectored exception handler: claims only data-breakpoint traps on our 4 debug-register slots.
unsafe extern "system" fn hdw_veh(info: *mut [usize; 2]) -> i32 {
    use core::sync::atomic::Ordering::*;
    if info.is_null() {
        return 0;
    }
    let er = (*info)[0] as *const u32;
    let cx = (*info)[1] as *mut u8;
    if er.is_null() || cx.is_null() || core::ptr::read(er) != 0x8000_0004 || !HDW_EVER.load(Relaxed) {
        return 0;
    }
    let dr6p = cx.add(0x68) as *mut u64;
    let dr6 = core::ptr::read(dr6p);
    let hit = (dr6 & 0xF) as usize;
    if hit == 0 {
        return 0;
    }
    if HDW_ARMED.load(Relaxed) {
        hdw_record(hit, cx);
    }
    core::ptr::write(dr6p, dr6 & !0xF);
    if dr6 & 0x4000 != 0 {
        return 0;
    }
    -1
}

unsafe fn hdw_record(hit: usize, cx: *const u8) {
    use core::sync::atomic::Ordering::*;
    let rip = core::ptr::read(cx.add(0xF8) as *const u64) as usize;
    let (lo, hi) = (HDW_LO.load(Relaxed), HDW_HI.load(Relaxed));
    let which = hit.trailing_zeros() as usize;
    if which >= 4 {
        return;
    }
    let game = rip >= lo && rip < hi;
    // Game return addresses on the stack, nearest first.
    let sbase: usize;
    core::arch::asm!("mov {}, gs:[0x8]", out(reg) sbase, options(nostack, readonly, preserves_flags));
    let rsp = core::ptr::read(cx.add(0x98) as *const u64) as usize;
    let end = core::cmp::min(rsp.saturating_add(0x2000), sbase) & !7;
    let mut st = [0usize; 12];
    let mut p = (rsp + 7) & !7;
    let mut n = 0;
    while p + 8 <= end && n < 12 {
        let v = core::ptr::read_volatile(p as *const usize);
        if v >= lo && v < hi {
            st[n] = v;
            n += 1;
        }
        p += 8;
    }
    let a = HDW_ADDR[which].load(Relaxed);
    if !game {
        if HDW_OTHER.fetch_add(1, Relaxed) >= 6 {
            return;
        }
    } else {
        // At most 3 records per (slot, writer, call path, extra). extra: the new byte (mode 1), r15's
        // low byte (mode 2: the request's level flags in 0x142778520) or a fold of the new dword (3).
        let extra: u64 = match HDW_KEYMODE[which].load(Relaxed) {
            1 if a != 0 => core::ptr::read_volatile(a as *const u8) as u64,
            2 => core::ptr::read(cx.add(0xF0) as *const u64) & 0xFF,
            3 if a != 0 => {
                let v = core::ptr::read_volatile(a as *const u32);
                ((v ^ (v >> 8) ^ (v >> 16) ^ (v >> 24)) & 0xFF) as u64
            }
            _ => 0,
        };
        let path = (st[0] as u64) ^ (st[1] as u64).rotate_left(21) ^ (st[2] as u64).rotate_left(42);
        let mut key = (rip as u64) ^ path.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (extra << 52) ^ ((which as u64) << 60);
        if key == 0 {
            key = 1;
        }
        let mut slot = ((key ^ (key >> 29)) as usize >> 3) % 256;
        let mut found = false;
        for _ in 0..256 {
            let k = HDW_SEEN[slot].load(Relaxed);
            if k == key || (k == 0 && HDW_SEEN[slot].compare_exchange(0, key, Relaxed, Relaxed).is_ok()) {
                found = true;
                if HDW_SEEN_N[slot].fetch_add(1, Relaxed) >= 3 {
                    HDW_REPEAT.fetch_add(1, Relaxed);
                    return;
                }
                break;
            }
            slot = (slot + 1) % 256;
        }
        if !found || HDW_SLOT_N[which].fetch_add(1, Relaxed) >= HDW_CAP[which].load(Relaxed).max(1) {
            HDW_REPEAT.fetch_add(1, Relaxed);
            return;
        }
    }
    let i = HDW_COUNT.fetch_add(1, Relaxed);
    if i >= HDW_N {
        return;
    }
    let r = &HDW_RECS[i];
    let tid: usize;
    core::arch::asm!("mov {}, gs:[0x48]", out(reg) tid, options(nostack, readonly, preserves_flags));
    r[0].store(hit as u64 | if game { 0 } else { 0x100 }, Relaxed);
    r[1].store(rip as u64, Relaxed);
    r[2].store(tid as u64, Relaxed);
    r[3].store(if a != 0 { core::ptr::read_volatile(a as *const u64) } else { 0 }, Relaxed);
    for (k, off) in [0x78usize, 0x80, 0x88, 0x90, 0xA0, 0xA8, 0xB0, 0xB8, 0xC0, 0xD8, 0xE0, 0xE8, 0xF0, 0x98].iter().enumerate() {
        r[4 + k].store(core::ptr::read(cx.add(*off) as *const u64), Relaxed);
    }
    for k in 0..12 {
        r[18 + k].store(st[k] as u64, Relaxed);
    }
    HDW_READY[i].store(true, Release);
}

unsafe extern "system" fn hdw_setter(_: *mut core::ffi::c_void) -> u32 {
    use core::sync::atomic::Ordering::*;
    let Some(a) = hdw_api() else { return 1 };
    let pid = (a.pid)();
    let me = (a.tid)();
    let snap = (a.snap)(4, 0);
    if snap == -1 || snap == 0 {
        return 2;
    }
    let arm = HDW_MODE.load(Relaxed) == 1;
    let mut dr = [0u64; 4];
    let mut dr7 = 0u64;
    if arm {
        for i in 0..4 {
            let ad = HDW_ADDR[i].load(Relaxed);
            if ad != 0 {
                dr[i] = ad as u64;
                let len = match HDW_LEN[i].load(Relaxed) { 8 => 0b10u64, 4 => 0b11, 2 => 0b01, _ => 0b00 };
                dr7 |= 1 << (2 * i);
                dr7 |= (0b01u64 | (len << 2)) << (16 + 4 * i);
            }
        }
    }
    let mut te = [0u32; 7];
    te[0] = 28;
    let (mut done, mut busy) = (0usize, 0usize);
    let mut ok = (a.first)(snap, te.as_mut_ptr()) != 0;
    while ok {
        if te[3] == pid && te[2] != me {
            let h = (a.open)(0x001A, 0, te[2]);
            if h != 0 {
                if (a.suspend)(h) != u32::MAX {
                    let mut buf = HdwCtx([0u8; 0x4D0]);
                    let c = buf.0.as_mut_ptr();
                    core::ptr::write(c.add(0x30) as *mut u32, 0x0010_0010);
                    if (a.getc)(h, c) != 0 {
                        let old7 = core::ptr::read(c.add(0x70) as *const u64);
                        let old = [0usize, 1, 2, 3].map(|i| core::ptr::read(c.add(0x48 + 8 * i) as *const u64));
                        let ours = old7 & 0xFF == 0 || (0..4).all(|i| old7 >> (2 * i) & 3 == 0 || old[i] == HDW_ADDR[i].load(Relaxed) as u64 || old[i] == HDW_PREV[i].load(Relaxed) as u64 || old[i] == dr[i]);
                        if ours || !arm {
                            if !arm && !ours {
                                busy += 1;
                            } else {
                                for i in 0..4 {
                                    core::ptr::write(c.add(0x48 + 8 * i) as *mut u64, dr[i]);
                                }
                                core::ptr::write(c.add(0x68) as *mut u64, 0);
                                core::ptr::write(c.add(0x70) as *mut u64, dr7);
                                if (a.setc)(h, c) != 0 {
                                    done += 1;
                                }
                            }
                        } else {
                            busy += 1;
                        }
                    }
                    (a.resume)(h);
                }
                (a.close)(h);
            }
        }
        te[0] = 28;
        ok = (a.next)(snap, te.as_mut_ptr()) != 0;
    }
    (a.close)(snap);
    HDW_THREADS.store(done, Relaxed);
    HDW_BUSY.store(busy, Relaxed);
    0
}

fn hdw_run(mode: usize) -> Result<(usize, usize), &'static str> {
    use core::sync::atomic::Ordering::*;
    let a = hdw_api().ok_or("Windows thread functions not found")?;
    HDW_MODE.store(mode, Relaxed);
    unsafe {
        let h = (a.create)(core::ptr::null_mut(), 0, hdw_setter, core::ptr::null_mut(), 0, core::ptr::null_mut());
        if h == 0 {
            return Err("CreateThread failed");
        }
        let w = (a.wait)(h, 5000);
        (a.close)(h);
        if w != 0 {
            return Err("the helper thread did not finish in 5 s");
        }
    }
    Ok((HDW_THREADS.load(Relaxed), HDW_BUSY.load(Relaxed)))
}

pub fn hdwatch_armed() -> bool {
    HDW_ARMED.load(core::sync::atomic::Ordering::Relaxed)
}

/// 12-19 round 10, log only: watches NPC Lucia's outfit entries 7/8 HD drawable slots, her render
/// data's entries pointer and her draw handler +0x2c with hardware write watchpoints on every thread.
pub fn hdwatch_arm(dh: usize) -> String {
    use core::sync::atomic::Ordering::*;
    let Some(&rd) = render_data_ptrs(dh).first() else {
        return String::from("hd watch: no render data; not armed");
    };
    let ep = rd_chk::<usize>(rd + nm::RD_COMP_ENTRIES).unwrap_or(0);
    let cc = rd_chk::<u32>(rd + nm::RD_COMP_COUNT).unwrap_or(0);
    if !plausible(ep) || cc < 9 {
        return alloc::format!("hd watch: outfit entries not readable (rd {rd:#x}); not armed");
    }
    let Some(a) = hdw_api() else {
        return String::from("hd watch: Windows thread functions not found; not armed");
    };
    if HDW_VEH.load(Relaxed) == 0 {
        let h = unsafe { (a.add_veh)(1, hdw_veh) };
        if h.is_null() {
            return String::from("hd watch: AddVectoredExceptionHandler failed; not armed");
        }
        HDW_VEH.store(h as usize, Relaxed);
    }
    HDW_LO.store(game_addr(0x1000), Relaxed);
    HDW_HI.store(game_addr(0x05F4_1000), Relaxed);
    let slots = [(ep + 7 * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_HD, 8), (ep + 8 * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_HD, 8), (rd + nm::RD_COMP_ENTRIES, 8), (dh + 0x2c, 4)];
    if slots.iter().enumerate().any(|(i, sl)| HDW_ADDR[i].load(Relaxed) != sl.0) {
        hdw_reset_keys();
    }
    for (i, &(ad, len)) in slots.iter().enumerate() {
        HDW_CAP[i].store(24, Relaxed);
        HDW_PREV[i].store(HDW_ADDR[i].load(Relaxed), Relaxed);
        HDW_ADDR[i].store(ad, Relaxed);
        HDW_LEN[i].store(len, Relaxed);
        HDW_KEYMODE[i].store(0, Relaxed);
        HDW_NAMEIX[i].store(i, Relaxed);
    }
    HDW_EVER.store(true, Relaxed);
    HDW_ARMED.store(true, Relaxed);
    match hdw_run(1) {
        Ok((n, busy)) => alloc::format!(
            "hd watch armed on {n} threads ({busy} skipped: debug registers in use): comp 7 HD slot {:#x} (now {:#x}), comp 8 HD slot {:#x} (now {:#x}), entries pointer {:#x} (rd {rd:#x}, now {ep:#x}), draw handler +0x2c {:#x} (now {:#x})",
            slots[0].0, rd_chk::<usize>(slots[0].0).unwrap_or(0), slots[1].0, rd_chk::<usize>(slots[1].0).unwrap_or(0), slots[2].0, slots[3].0, rd_chk::<u32>(slots[3].0).unwrap_or(0)
        ),
        Err(e) => {
            HDW_ARMED.store(false, Relaxed);
            alloc::format!("hd watch: {e}; not armed")
        }
    }
}

/// Clears the watchpoints on every thread (the handler stays registered and keeps claiming any late hit).
pub fn hdwatch_disarm() -> String {
    use core::sync::atomic::Ordering::*;
    HDW_ARMED.store(false, Relaxed);
    match hdw_run(2) {
        Ok((n, busy)) => alloc::format!("hd watch cleared on {n} threads ({busy} left alone); {} writes recorded, {} repeats skipped, {} by code outside the game", HDW_COUNT.load(Relaxed).min(HDW_N), HDW_REPEAT.load(Relaxed), HDW_OTHER.load(Relaxed)),
        Err(e) => alloc::format!("hd watch: clearing failed ({e})"),
    }
}

/// Logs the writes recorded since the last call.
pub fn hdwatch_drain() {
    use core::sync::atomic::Ordering::*;
    let n = HDW_COUNT.load(Acquire).min(HDW_N);
    let mut i = HDW_SHOWN.load(Relaxed);
    let base = game_addr(0);
    let (lo, hi) = (HDW_LO.load(Relaxed), HDW_HI.load(Relaxed));
    let rel = |v: u64| -> String {
        let v = v as usize;
        if v >= lo && v < hi { alloc::format!("game+{:x}", v - base) } else { alloc::format!("{v:#x}") }
    };
    while i < n {
        if !HDW_READY[i].load(Acquire) {
            break;
        }
        let r: [u64; HDW_W] = core::array::from_fn(|k| HDW_RECS[i][k].load(Relaxed));
        let which = (r[0] & 0xF).trailing_zeros() as usize;
        let mut stk = String::new();
        for k in 0..12 {
            if r[18 + k] == 0 {
                break;
            }
            stk.push(' ');
            stk.push_str(&rel(r[18 + k]));
        }
        crate::log!(
            "native_mesh: hd watch #{i}: {} <- {:#x} by {}{} (thread {}) | rax {:x} rcx {:x} rdx {:x} rbx {:x} rbp {:x} rsi {:x} rdi {:x} r8 {:x} r9 {:x} r12 {:x} r13 {:x} r14 {:x} r15 {:x} rsp {:x} | stack{stk}",
            HDW_NAMES[HDW_NAMEIX[which.min(3)].load(Relaxed).min(8)], r[3], rel(r[1]), if r[0] & 0x100 != 0 { " (outside the game)" } else { "" }, r[2],
            r[4], r[5], r[6], r[7], r[8], r[9], r[10], r[11], r[12], r[13], r[14], r[15], r[16], r[17]
        );
        i += 1;
    }
    HDW_SHOWN.store(i, Relaxed);
    let o = HDW_OTHER.load(Relaxed);
    if o > HDW_OTHER_SHOWN.swap(o, Relaxed) && o > 6 {
        crate::log!("native_mesh: hd watch: {o} writes so far by code outside the game (the mod itself or the emulator), first 6 shown");
    }
    if HDW_COUNT.load(Relaxed) >= HDW_N && !HDW_FULL.swap(true, Relaxed) {
        crate::log!("native_mesh: hd watch: record buffer full ({HDW_N}); later writes are not recorded");
    }
}


/// 12-19 round 12: a checked read without rd_chk's 4-byte alignment rule.
fn rd_any<T: Copy>(addr: usize) -> Option<T> {
    (addr >= 0x1_0000 && addr < 0x0000_7FFF_FFFF_0000 && nm_is_readable(addr, core::mem::size_of::<T>()))
        .then(|| unsafe { core::ptr::read_unaligned(addr as *const T) })
}

/// 12-19 round 12: the steps of hdw_var_obj, for the log when it finds nothing.
fn hdw_var_why(ent: usize) -> String {
    let id = rd_any::<u32>(ent + 0x9c).unwrap_or(0);
    let mul = rd_any::<u32>(game_addr(0x0ABB_EECC));
    let tab = rd_any::<usize>(game_addr(0x0ABB_EED8));
    let idx = ((id & 0x1_FFFF).wrapping_mul(mul.unwrap_or(0)).wrapping_add(7)) as usize;
    let slot = tab.and_then(|t| rd_any::<u16>(t + 2 * idx));
    let mgr = rd_any::<usize>(game_addr(0x0ABB_EEE8));
    let base = mgr.and_then(|m| rd_any::<usize>(m + 0x70));
    let stride = mgr.and_then(|m| rd_any::<usize>(m + 0x78));
    let v = match (slot, base, stride) {
        (Some(sl), Some(b), Some(st)) if sl != 0xFFFF => b.wrapping_add(sl as usize * st),
        _ => 0,
    };
    alloc::format!(
        "id {id:#x} (type ok {}), n {mul:?}, table {tab:x?}, slot {slot:x?}, pool {base:x?} stride {stride:x?}, var {v:#x}, var+8 {:x?}",
        id & 0x3E_0000 == 0x6_0000,
        if v != 0 { rd_any::<usize>(v + 8) } else { None }
    )
}

/// 12-19 round 11: her ped's streaming component (entity component 7), found like the game's
/// 0x140FE83B0 (pure reads), and checked: its +8 points back at the entity.
fn hdw_var_obj(ent: usize) -> Option<usize> {
    let id = rd_any::<u32>(ent + 0x9c)?;
    if id & 0x3E_0000 != 0x6_0000 {
        return None;
    }
    let mul = rd_any::<u32>(game_addr(0x0ABB_EECC))?;
    let tab = rd_any::<usize>(game_addr(0x0ABB_EED8))?;
    let idx = ((id & 0x1_FFFF).wrapping_mul(mul).wrapping_add(7)) as usize;
    let slot = rd_any::<u16>(tab + 2 * idx)?;
    if slot == 0xFFFF {
        return None;
    }
    let mgr = rd_any::<usize>(game_addr(0x0ABB_EEE8))?;
    let base = rd_any::<usize>(mgr + 0x70)?;
    let stride = rd_any::<usize>(mgr + 0x78)?;
    let v = base.wrapping_add((slot as usize).wrapping_mul(stride));
    (plausible(v) && rd_any::<usize>(v + 8).map(|x| x & !0xF) == Some(ent)).then_some(v)
}

/// 12-19 round 11, log only: her streaming component's detail level, request/apply frames, assets and
/// per-asset levels.
pub fn hdw_var_dump(ped: &Ped<'_>) -> String {
    let Ok(ent) = ped.entity().live() else { return String::from("hd var: no entity") };
    let Some(v) = hdw_var_obj(ent) else {
        return alloc::format!("hd var: streaming data not found (entity {ent:#x}: {})", hdw_var_why(ent));
    };
    let fr = rd_any::<u32>(game_addr(0x0ABB_EF44)).unwrap_or(0);
    let vd = v + 0xc8;
    let na = rd_any::<u32>(vd + 0x8c).unwrap_or(0);
    let nl = rd_any::<u32>(vd + 0x234).unwrap_or(0);
    let la = rd_any::<usize>(vd + 0x238).unwrap_or(0);
    let aa = rd_any::<usize>(vd + 0x90).unwrap_or(0);
    let mut lv = String::new();
    for i in 0..nl.min(24) as usize {
        lv.push_str(&alloc::format!("{}", rd_any::<u8>(la + i).unwrap_or(0xff)));
    }
    let mut assets = String::new();
    for i in 0..na.min(6) as usize {
        assets.push_str(&alloc::format!(" {:x}", rd_any::<usize>(aa + 8 * i).unwrap_or(0)));
    }
    let mut raw = String::new();
    for off in (0x2e0..0x300).step_by(8) {
        raw.push_str(&alloc::format!(" {:x}", rd_any::<u64>(v + off).unwrap_or(0)));
    }
    let mut raw2 = String::new();
    for off in (0x3c0..0x3d8).step_by(8) {
        raw2.push_str(&alloc::format!(" {:x}", rd_any::<u64>(v + off).unwrap_or(0)));
    }
    let img = |x: usize| -> String {
        let b = game_addr(0);
        if x >= b && x < b + 0x0B00_0000 { alloc::format!("game+{:x}", x - b) } else { alloc::format!("{x:#x}") }
    };
    let mut lod = String::new();
    for off in (0x1c0..0x1dc).step_by(4) {
        lod.push_str(&alloc::format!(" {:x}", rd_any::<u32>(vd + off).unwrap_or(0)));
    }
    raw2.push_str(&alloc::format!(
        " | types: var {} data {} | data+1c0:{lod}",
        img(rd_any::<usize>(v).unwrap_or(0)),
        img(rd_any::<usize>(vd).unwrap_or(0))
    ));
    alloc::format!(
        "hd var {v:#x} (entity {ent:#x}, flags +94 {:#x}): level {}, request frame {}, apply frame {} (now {fr}); {na} assets:{assets}; levels [{lv}] | var+2e0:{raw} | var+3c0:{raw2}",
        rd_any::<u32>(ent + 0x94).unwrap_or(0),
        rd_any::<u8>(v + 0x2f0).unwrap_or(0xff),
        rd_any::<u32>(v + 0x3c4).unwrap_or(0),
        rd_any::<u32>(v + 0x3c8).unwrap_or(0)
    )
}

/// 12-19 round 11, log only: watches her streaming component's request frame (var+0x3c4, written by
/// the request function for her ped), detail level (var+0x2f0), apply frame (var+0x3c8) and her
/// entity flags (+0x94). Falls back to round 10's outfit-slot watch if her component isn't found.
pub fn hdwatch_arm_var(ped: &Ped<'_>, dh: usize) -> String {
    use core::sync::atomic::Ordering::*;
    let Ok(ent) = ped.entity().live() else {
        return alloc::format!("{} (no entity for the streaming watch)", hdwatch_arm(dh));
    };
    // (address, length, key mode, name)
    let (slots, what) = match hdw_var_obj(ent) {
        Some(v) => ([(v + 0x3c4, 4usize, 2usize, 4usize), (v + 0x2f0, 1, 1, 5), (v + 0x3c8, 4, 0, 6), (dh + 0xa28, 8, 0, 8)], alloc::format!("her streaming data {v:#x}")),
        None => ([(0, 0, 0, 4), (0, 0, 0, 5), (0, 0, 0, 6), (dh + 0xa28, 8, 0, 8)], alloc::format!("only the rebuild-job slot: her streaming data not found ({})", hdw_var_why(ent))),
    };
    let v = slots[0].0.wrapping_sub(0x3c4);
    const CAPS: [usize; 4] = [40, 24, 16, 24];
    if HDW_ARMED.load(Relaxed) && slots.iter().enumerate().all(|(i, sl)| HDW_ADDR[i].load(Relaxed) == sl.0) {
        hdw_reset_keys();
        return alloc::format!("hd watch already on {what} (repeat table cleared)");
    }
    let Some(a) = hdw_api() else {
        return String::from("hd watch: Windows thread functions not found; not armed");
    };
    if HDW_VEH.load(Relaxed) == 0 {
        let h = unsafe { (a.add_veh)(1, hdw_veh) };
        if h.is_null() {
            return String::from("hd watch: AddVectoredExceptionHandler failed; not armed");
        }
        HDW_VEH.store(h as usize, Relaxed);
    }
    HDW_LO.store(game_addr(0x1000), Relaxed);
    HDW_HI.store(game_addr(0x05F4_1000), Relaxed);
    if slots.iter().enumerate().any(|(i, sl)| HDW_ADDR[i].load(Relaxed) != sl.0) {
        hdw_reset_keys();
    }
    for (i, &(ad, len, km, ni)) in slots.iter().enumerate() {
        HDW_CAP[i].store(CAPS[i], Relaxed);
        HDW_PREV[i].store(HDW_ADDR[i].load(Relaxed), Relaxed);
        HDW_ADDR[i].store(ad, Relaxed);
        HDW_LEN[i].store(len, Relaxed);
        HDW_KEYMODE[i].store(km, Relaxed);
        HDW_NAMEIX[i].store(ni, Relaxed);
    }
    HDW_EVER.store(true, Relaxed);
    HDW_ARMED.store(true, Relaxed);
    match hdw_run(1) {
        Ok((n, busy)) => alloc::format!(
            "hd watch armed on {n} threads ({busy} skipped: debug registers in use): {what} (request frame +3c4, level +2f0 = {}, apply frame +3c8), rebuild-job slot {:#x} (now {:#x})",
            if slots[1].0 != 0 { rd_any::<u8>(v + 0x2f0).unwrap_or(0xff) } else { 0xff },
            dh + 0xa28,
            rd_any::<usize>(dh + 0xa28).unwrap_or(0)
        ),
        Err(e) => {
            HDW_ARMED.store(false, Relaxed);
            alloc::format!("hd watch: {e}; not armed")
        }
    }
}


/// 12-19 round 11: a new phase (unload, reload): writes seen before are recorded again.
pub fn hdwatch_new_phase() {
    if HDW_ARMED.load(core::sync::atomic::Ordering::Relaxed) {
        hdw_reset_keys();
    }
}


/// 12-19 round 12, log only: a short line about her streaming data whenever her detail level or
/// per-asset levels change, and once a second, with her distance from the player.
pub fn hdw_var_tick(ped: &Ped<'_>, player: &Ped<'_>) {
    use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static LAST_MS: AtomicU64 = AtomicU64::new(0);
    static LAST_SIG: AtomicU64 = AtomicU64::new(0);
    let Ok(ent) = ped.entity().live() else { return };
    let Some(v) = hdw_var_obj(ent) else { return };
    let vd = v + 0xc8;
    let lvl = rd_any::<u8>(vd + 0x228).unwrap_or(0xff);
    let nl = rd_any::<u32>(vd + 0x234).unwrap_or(0).min(16) as usize;
    let la = rd_any::<usize>(vd + 0x238).unwrap_or(0);
    let mut levels = String::new();
    let mut sig: u64 = (v as u64) ^ ((lvl as u64) << 56) ^ ((nl as u64) << 48);
    for i in 0..nl {
        let b = rd_any::<u8>(la + i).unwrap_or(0xff);
        levels.push_str(&alloc::format!("{b}"));
        sig = sig.rotate_left(5) ^ b as u64;
    }
    let now = viper_rt::sys::now_ms();
    let changed = LAST_SIG.swap(sig, Relaxed) != sig;
    if !changed && now.saturating_sub(LAST_MS.load(Relaxed)) < 5000 {
        return;
    }
    LAST_MS.store(now, Relaxed);
    let far = match (ped.position(), player.position()) {
        (Ok(a), Ok(b)) => (a - b).length(),
        _ => -1.0,
    };
    let fr = rd_any::<u32>(game_addr(0x0ABB_EF44)).unwrap_or(0);
    crate::log!(
        "native_mesh: hd var{}: {far:.1} m, level {lvl}, levels [{levels}], mode {}, last applied {}, request frame -{} apply frame -{} (frame {fr})",
        if changed { " CHANGED" } else { "" },
        rd_any::<u32>(v + 0x328).unwrap_or(u32::MAX),
        rd_any::<u8>(v + 0x3ce).unwrap_or(0xff),
        fr.wrapping_sub(rd_any::<u32>(v + 0x3c4).unwrap_or(0)),
        fr.wrapping_sub(rd_any::<u32>(v + 0x3c8).unwrap_or(0))
    );
}


/// 12-19 round 13 (toml native_hd_pin): keeps a ped's outfit streaming at full detail (HD).
/// The ped streaming component (entity component 7, vtable RVA 0x0651EAD0) holds its outfit
/// streaming data at +0xC8. The target detail level (component +0x2F0, 0 = HD) is written only by
/// the setter at RVA 0x000B4370(data, level); the ped decision at 0x039968C0 calls it through the
/// thunk at 0x04F3F630 (`add rcx,0xC8; jmp`) with a level from the renderer's LOD for the ped (0 only
/// within about 8-10 m). The setter forces level 0 when data+0x260 (component +0x328) is 1.
pub static NATIVE_HD_PIN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

const HDPIN_SETTER_RVA: u32 = 0x000B_4370;
const HDPIN_THUNK_RVA: u32 = 0x04F3_F630;
const HDPIN_CALL_RVA: u32 = 0x0399_69FC;
const HDPIN_VTABLE_RVA: u32 = 0x0651_EAD0;
/// The setter's first 0x3E bytes. Bytes 0x0C.. (the mode logic) must match exactly; a changed
/// start (a redirect) is accepted and logged.
const HDPIN_SETTER_SIG: [u8; 0x3E] = [
    0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28, // push r15 .. sub rsp,28h
    0x8B, 0x81, 0x60, 0x02, 0x00, 0x00, // mov eax,[rcx+260h]        mode
    0x48, 0x89, 0xCE, // mov rsi,rcx
    0x0F, 0xB6, 0xCA, // movzx ecx,dl                level asked for
    0xBA, 0x02, 0x00, 0x00, 0x00, // mov edx,2
    0x83, 0xF8, 0x02, 0x0F, 0x44, 0xD1, // cmp eax,2 ; cmove edx,ecx
    0x80, 0xF9, 0x03, 0x0F, 0x45, 0xD1, // cmp cl,3 ; cmovne edx,ecx
    0x31, 0xFF, // xor edi,edi
    0x83, 0xF8, 0x01, 0x0F, 0x45, 0xFA, // cmp eax,1 ; cmovne edi,edx   mode 1 -> level 0
    0x40, 0x3A, 0xBE, 0x28, 0x02, 0x00, 0x00, // cmp dil,[rsi+228h]     current level
    0x0F, 0x84, 0xB9, 0x00, 0x00, 0x00, // je (no change)
];
const HDPIN_N: usize = 4;
const HDPIN_ZU: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
const HDPIN_Z32: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static HDPIN_ENT: [core::sync::atomic::AtomicUsize; HDPIN_N] = [HDPIN_ZU; HDPIN_N];
static HDPIN_VAR: [core::sync::atomic::AtomicUsize; HDPIN_N] = [HDPIN_ZU; HDPIN_N];
static HDPIN_ORIG: [core::sync::atomic::AtomicU32; HDPIN_N] = [HDPIN_Z32; HDPIN_N];
static HDPIN_REDO: [core::sync::atomic::AtomicU32; HDPIN_N] = [HDPIN_Z32; HDPIN_N];
/// 0 = the game code not checked yet, 1 = it matches, 2 = it doesn't (no pin this session).
static HDPIN_CODE: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
static HDPIN_CODE_REDIRECTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static HDPIN_FAIL_AT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn hdpin_hex(b: &[u8]) -> String {
    let mut s = String::new();
    for x in b {
        s.push_str(&alloc::format!("{x:02x}"));
    }
    s
}

/// The game code the pin relies on, checked once per session.
fn hdpin_code() -> Result<(), String> {
    use core::sync::atomic::Ordering::Relaxed;
    match HDPIN_CODE.load(Relaxed) {
        1 => return Ok(()),
        2 => return Err(String::from("the game's detail-level code didn't match (logged before)")),
        _ => {}
    }
    let r = hdpin_code_check();
    HDPIN_CODE.store(if r.is_ok() { 1 } else { 2 }, Relaxed);
    r
}

fn hdpin_code_check() -> Result<(), String> {
    let s = game_addr(HDPIN_SETTER_RVA);
    let t = game_addr(HDPIN_THUNK_RVA);
    let c = game_addr(HDPIN_CALL_RVA);
    if !nm_is_readable(s, HDPIN_SETTER_SIG.len())
        || !nm_is_readable(t, 12)
        || !nm_is_readable(c, 8)
    {
        return Err(String::from("the game's detail-level code is not readable"));
    }
    // SAFETY: readable, checked above.
    let (sb, tb, cb) = unsafe {
        (
            core::slice::from_raw_parts(s as *const u8, HDPIN_SETTER_SIG.len()),
            core::slice::from_raw_parts(t as *const u8, 12),
            core::slice::from_raw_parts(c as *const u8, 8),
        )
    };
    if sb[0x0C..] != HDPIN_SETTER_SIG[0x0C..] {
        return Err(alloc::format!("the detail-level setter (game+{HDPIN_SETTER_RVA:x}) is not the analysed code: {}", hdpin_hex(sb)));
    }
    let t_to = (t + 12).wrapping_add(i32::from_le_bytes([tb[8], tb[9], tb[10], tb[11]]) as isize as usize);
    if tb[..8] != [0x48, 0x81, 0xC1, 0xC8, 0x00, 0x00, 0x00, 0xE9] || t_to != s {
        return Err(alloc::format!("the setter's thunk (game+{HDPIN_THUNK_RVA:x}) is not the analysed code: {}", hdpin_hex(tb)));
    }
    let c_to = (c + 8).wrapping_add(i32::from_le_bytes([cb[4], cb[5], cb[6], cb[7]]) as isize as usize);
    if cb[..4] != [0x48, 0x89, 0xF1, 0xE8] || c_to != t {
        return Err(alloc::format!("the ped decision's call (game+{HDPIN_CALL_RVA:x}) is not the analysed code: {}", hdpin_hex(cb)));
    }
    HDPIN_CODE_REDIRECTED.store(sb[..0x0C] != HDPIN_SETTER_SIG[..0x0C], core::sync::atomic::Ordering::Relaxed);
    Ok(())
}

/// `ent`'s streaming component, checked: component 7 pointing back at the entity, the ped
/// streaming type, mode 0..2, level 0..3, at most 64 assets, writable. With its mode and level.
fn hdpin_var(ent: usize) -> Result<(usize, u32, u8), String> {
    let v = hdw_var_obj(ent).ok_or_else(|| alloc::format!("her streaming data was not found ({})", hdw_var_why(ent)))?;
    let vt = rd_any::<usize>(v).unwrap_or(0);
    if vt != game_addr(HDPIN_VTABLE_RVA) {
        return Err(alloc::format!("her streaming data {v:#x} has an unexpected type ({vt:#x})"));
    }
    let mode = rd_any::<u32>(v + 0x328).unwrap_or(u32::MAX);
    let lvl = rd_any::<u8>(v + 0x2f0).unwrap_or(0xff);
    let na = rd_any::<u32>(v + 0xc8 + 0x8c).unwrap_or(u32::MAX);
    if mode > 2 || lvl > 3 || na > 64 {
        return Err(alloc::format!("her streaming data {v:#x} doesn't look as expected (mode {mode}, level {lvl}, {na} assets)"));
    }
    if !nm_is_writable(v + 0x328, 4) {
        return Err(alloc::format!("her streaming data {v:#x} is not writable"));
    }
    Ok((v, mode, lvl))
}

/// Pins `ped`'s outfit streaming at full detail (mode 1), remembering the old mode. Called every
/// tick while the swap is on the ped (or waiting to go back on it): nothing happens while the pin
/// holds; it writes 1 again if the game changed it, and follows a moved component. Returns a line
/// for the log when it did something, or failed (failures at most every 10 s).
pub fn hd_pin_keep(ped: &Ped<'_>) -> Option<String> {
    let _query_scope = NmqScope::enter(1);
    use core::sync::atomic::Ordering::Relaxed;
    if !NATIVE_HD_PIN.load(Relaxed) {
        return None;
    }
    let Ok(ent) = ped.entity().live() else { return None };
    let slot = (0..HDPIN_N).find(|&i| HDPIN_ENT[i].load(Relaxed) == ent);
    if let Some(i) = slot {
        let v = HDPIN_VAR[i].load(Relaxed);
        if v != 0 && rd_any::<u32>(v + 0x328) == Some(1) && hdw_var_obj(ent) == Some(v) {
            return None;
        }
    }
    let fail = |e: String| -> Option<String> {
        let now = viper_rt::sys::now_ms().max(1);
        let last = HDPIN_FAIL_AT.load(Relaxed);
        if last != 0 && now.saturating_sub(last) < 10_000 {
            return None;
        }
        HDPIN_FAIL_AT.store(now, Relaxed);
        Some(alloc::format!("outfit detail not pinned: {e}"))
    };
    if let Err(e) = hdpin_code() {
        return fail(e);
    }
    let (v, mode, lvl) = match hdpin_var(ent) {
        Ok(x) => x,
        Err(e) => return fail(e),
    };
    let Some(i) = slot.or_else(|| (0..HDPIN_N).find(|&i| HDPIN_ENT[i].load(Relaxed) == 0)) else {
        return fail(String::from("all pin slots are in use"));
    };
    let line = if slot.is_some() && HDPIN_VAR[i].load(Relaxed) == v {
        let n = HDPIN_REDO[i].fetch_add(1, Relaxed) + 1;
        HDPIN_ORIG[i].store(mode, Relaxed);
        alloc::format!("outfit detail pinned again: the game had set mode {mode} (time {n}, level {lvl})")
    } else {
        HDPIN_ORIG[i].store(mode, Relaxed);
        HDPIN_REDO[i].store(0, Relaxed);
        alloc::format!(
            "outfit detail pinned to full: streaming data {v:#x}, mode {mode} -> 1, level {lvl}{}{}",
            if slot.is_some() { " (her streaming data moved)" } else { "" },
            if HDPIN_CODE_REDIRECTED.load(Relaxed) { "; the setter's start is changed (redirected), its mode logic is the analysed code" } else { "" }
        )
    };
    // SAFETY: checked by hdpin_var (her component, the ped streaming type, writable).
    unsafe { wr::<u32>(v + 0x328, 1) };
    HDPIN_VAR[i].store(v, Relaxed);
    HDPIN_ENT[i].store(ent, Relaxed);
    Some(line)
}

/// Whether `ped`'s outfit streaming is pinned at full detail right now (by hd_pin_keep).
pub fn hd_pinned(ped: &Ped<'_>) -> bool {
    use core::sync::atomic::Ordering::Relaxed;
    let Ok(ent) = ped.entity().live() else { return false };
    (0..HDPIN_N).any(|i| {
        let v = HDPIN_VAR[i].load(Relaxed);
        HDPIN_ENT[i].load(Relaxed) == ent && v != 0 && rd_any::<u32>(v + 0x328) == Some(1)
    })
}

/// Ends every pin: puts the old mode back where the streaming data is still the pinned one (same
/// entity, the ped streaming type, mode 1); otherwise forgets it without writing. Log lines.
pub fn hd_pin_release_all(why: &str) -> Vec<String> {
    use core::sync::atomic::Ordering::Relaxed;
    let mut out = Vec::new();
    for i in 0..HDPIN_N {
        let ent = HDPIN_ENT[i].swap(0, Relaxed);
        let v = HDPIN_VAR[i].swap(0, Relaxed);
        if ent == 0 {
            continue;
        }
        let orig = HDPIN_ORIG[i].load(Relaxed);
        let same = v != 0
            && hdw_var_obj(ent) == Some(v)
            && rd_any::<usize>(v) == Some(game_addr(HDPIN_VTABLE_RVA))
            && rd_any::<u32>(v + 0x328) == Some(1);
        if !same {
            out.push(alloc::format!("outfit detail pin dropped without writing ({why}): her streaming data is gone or no longer the pinned one"));
        } else if orig == 1 {
            out.push(alloc::format!("outfit detail pin ended ({why}): mode left at 1, as the game had it"));
        } else if orig <= 2 && nm_is_writable(v + 0x328, 4) {
            // SAFETY: the pinned component, checked just above.
            unsafe { wr::<u32>(v + 0x328, orig) };
            out.push(alloc::format!("outfit detail pin released ({why}): mode 1 -> {orig}"));
        } else {
            out.push(alloc::format!("outfit detail pin dropped without writing ({why}): old mode {orig} not restorable"));
        }
    }
    out
}


/// 12-19 round 17 (toml native_query_cache, default on): reuse memory regions within one tick.
pub static NATIVE_QUERY_CACHE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NMQ_CALLS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static NMQ_QUERIES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static NMQ_US: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static NMQ_THREAD: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static NMQ_LOCK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
// (base, size, protect | committed << 32); size 0 = empty.
static mut NMQ_CACHE: [(usize, usize, u64); 64] = [(0, 0, 0); 64];
static mut NMQ_NEXT: usize = 0;
/// When each entry of NMQ_CACHE was asked for (ms).
static mut NMQ_BORN: [u64; 64] = [0; 64];

// Start maintenance early. A permutation spreads adjacent ring slots, not just all 64.
fn nm_slot_ttl(keep: u64, slot: usize) -> u64 {
    let spread = (keep / 4).min(1500);
    let phase = ((slot % 64) * 37) % 64;
    keep.saturating_sub(spread * phase as u64 / 63)
}
use core::sync::atomic::AtomicU64 as NmqCounter;
// Full TTL is a hard upper limit for a cache answer, independent of the
// one-per-tick maintenance budget. Zero retains the original tick-local mode.
static NMQ_ENTRY_MAX_MS: NmqCounter = NmqCounter::new(0);
#[inline]
fn nm_cache_cutoff() -> Option<(u64, u64)> {
    let cap = NMQ_ENTRY_MAX_MS.load(core::sync::atomic::Ordering::Relaxed);
    (cap != 0).then(|| (viper_rt::sys::now_ms(), cap))
}
#[inline]
fn nm_valid_hit(c: &[(usize, usize, u64); 64], born: &[u64; 64], p: usize,
                cutoff: Option<(u64, u64)>) -> Option<(usize, usize, u64)> {
    c.iter().copied().enumerate().find_map(|(i, e)| {
        if e.1 == 0 || p < e.0 || p - e.0 >= e.1 { return None; }
        if cutoff.is_some_and(|(now, cap)| now == 0 || born[i] == 0 ||
            !now.checked_sub(born[i]).is_some_and(|age| age < cap)) {
            NMQ_STALE_SKIPS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            return None;
        }
        Some(e)
    })
}
static NMQ_SCOPE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static NMQ_DETAIL: [[NmqCounter; 3]; 3] = [const { [const { NmqCounter::new(0) }; 3] }; 3];
static NMQ_REASON: [NmqCounter; 4] = [const { NmqCounter::new(0) }; 4];
static NMQ_EVICTIONS: NmqCounter = NmqCounter::new(0);
static NMQ_STALE_SKIPS: NmqCounter = NmqCounter::new(0);
static NMQ_FLUSHES: NmqCounter = NmqCounter::new(0);
static NMQ_DETAIL_AT: NmqCounter = NmqCounter::new(0);

struct NmqScope(Option<u32>);
impl NmqScope {
    fn enter(category: u32) -> Self {
        use core::sync::atomic::Ordering::Relaxed;
        let owner = NMQ_THREAD.load(Relaxed) == viper_rt::sys::thread_id();
        Self(owner.then(|| NMQ_SCOPE.swap(category, Relaxed)))
    }
}
impl Drop for NmqScope {
    fn drop(&mut self) {
        if let Some(old) = self.0 {
            NMQ_SCOPE.store(old, core::sync::atomic::Ordering::Relaxed);
        }
    }
}
// Actual OS queries on the tick thread; not cache hits.
// Categories: other, pin, moved. Reasons: miss, lock busy, uncached, fresh.
fn nm_query_detail(us: u64, reason: usize) {
    use core::sync::atomic::Ordering::Relaxed;
    if NMQ_THREAD.load(Relaxed) != viper_rt::sys::thread_id() {
        return;
    }
    let row = &NMQ_DETAIL[NMQ_SCOPE.load(Relaxed).min(2) as usize];
    row[0].fetch_add(1, Relaxed);
    row[1].fetch_add(us, Relaxed);
    row[2].fetch_max(us, Relaxed);
    NMQ_REASON[reason].fetch_add(1, Relaxed);
}
fn nm_query_detail_report() {
    use core::sync::atomic::Ordering::Relaxed;
    let now = viper_rt::sys::now_ms();
    if now.saturating_sub(NMQ_DETAIL_AT.load(Relaxed)) < 5000 {
        return;
    }
    NMQ_DETAIL_AT.store(now, Relaxed);
    let stats: [[u64; 3]; 3] = core::array::from_fn(|i| core::array::from_fn(|j| NMQ_DETAIL[i][j].swap(0, Relaxed)));
    let reason: [u64; 4] = core::array::from_fn(|i| NMQ_REASON[i].swap(0, Relaxed));
    let evicted = NMQ_EVICTIONS.swap(0, Relaxed);
    let flushed = NMQ_FLUSHES.swap(0, Relaxed);
    let stale = NMQ_STALE_SKIPS.swap(0, Relaxed);
    let [other, pin, moved] = stats;
    if other[0] + pin[0] + moved[0] + evicted + flushed + stale == 0 {
        return;
    }
    crate::log!("memory query detail (window; count/total/max ms): pin {}/{:.2}/{:.2}, moved {}/{:.2}/{:.2}, other {}/{:.2}/{:.2}; misses {} lock busy {} uncached {} fresh {}; expired {} full clears {} stale overlaps skipped {}",
        pin[0], pin[1] as f64/1000.0, pin[2] as f64/1000.0,
        moved[0], moved[1] as f64/1000.0, moved[2] as f64/1000.0,
        other[0], other[1] as f64/1000.0, other[2] as f64/1000.0,
        reason[0], reason[1], reason[2], reason[3], evicted, flushed, stale);
}

/// Called by the mod at the start of its tick: forget the regions of the previous tick, and
/// cache only on this thread.
pub fn nm_query_tick_start() {
    use core::sync::atomic::Ordering::*;
    let (qn, qus) = (viper_rt::sys::QUERY_N.swap(0, Relaxed), viper_rt::sys::QUERY_US.swap(0, Relaxed));
    if qus >= 20_000 && NMQ_SLOW.fetch_add(1, Relaxed) < 40 {
        crate::log!("native_mesh: {qn} memory queries took {} ms since the last tick started", qus / 1000);
    }
    NMQ_THREAD.store(viper_rt::sys::thread_id(), Relaxed);
    nm_query_detail_report();
    // With fast checks the cache only answers writability, and is kept 5 s.
    let now = viper_rt::sys::now_ms();
    let fast = NATIVE_FAST_CHECKS.load(Relaxed);
    let keep = if !fast { 0 } else if NATIVE_RPM_CHECKS.load(Relaxed) { 5000 } else { NATIVE_QUERY_CACHE_MS.load(Relaxed).min(10_000) };
    NMQ_ENTRY_MAX_MS.store(keep, Relaxed);
    if fast {
        let gap = now.saturating_sub(NMQ_LAST_TICK_MS.swap(now, Relaxed)) > 250;
        if !gap && keep >= 1000 {
            if NMQ_LOCK.compare_exchange(false, true, Acquire, Relaxed).is_ok() {
                // SAFETY: guarded by NMQ_LOCK.
                unsafe {
                    let c = &mut *core::ptr::addr_of_mut!(NMQ_CACHE);
                    let born = &*core::ptr::addr_of!(NMQ_BORN);
                    let old = (0..c.len()).filter(|&i| c[i].1 != 0 && now.saturating_sub(born[i]) >= nm_slot_ttl(keep, i)).min_by_key(|&i| born[i].saturating_add(nm_slot_ttl(keep, i)));
                    if let Some(i) = old {
                        c[i].1 = 0;
                        NMQ_EVICTIONS.fetch_add(1, Relaxed);
                    }
                }
                NMQ_LOCK.store(false, Release);
            }
            return;
        }
        if !gap && now.saturating_sub(NMQ_CLEARED_MS.load(Relaxed)) < keep {
            return;
        }
        NMQ_CLEARED_MS.store(now, Relaxed);
    }
    if NMQ_LOCK.compare_exchange(false, true, Acquire, Relaxed).is_ok() {
        // SAFETY: guarded by NMQ_LOCK.
        unsafe {
            let c = &mut *core::ptr::addr_of_mut!(NMQ_CACHE);
            if c.iter().any(|e| e.1 != 0) {
                NMQ_FLUSHES.fetch_add(1, Relaxed);
            }
            for e in c.iter_mut() {
                e.1 = 0;
            }
            *core::ptr::addr_of_mut!(NMQ_NEXT) = 0;
        }
        NMQ_LOCK.store(false, Release);
    }
}

fn nm_query(p: usize) -> Option<viper_rt::sys::Region> {
    use core::sync::atomic::Ordering::*;
    let cache = NATIVE_QUERY_CACHE.load(Relaxed) && NMQ_THREAD.load(Relaxed) == viper_rt::sys::thread_id();
    let locked = cache && NMQ_LOCK.compare_exchange(false, true, Acquire, Relaxed).is_ok();
    if locked {
        // SAFETY: guarded by NMQ_LOCK.
        let hit = unsafe {
            let c = &*core::ptr::addr_of!(NMQ_CACHE);
            let born = &*core::ptr::addr_of!(NMQ_BORN);
            nm_valid_hit(c, born, p, nm_cache_cutoff())
        };
        NMQ_LOCK.store(false, Release);
        if let Some((base, size, pc)) = hit {
            return Some(viper_rt::sys::Region { base, size, committed: pc >> 32 != 0, protect: pc as u32 });
        }
    }
    let t0 = viper_rt::sys::now_us();
    let r = viper_rt::sys::query(p);
    let elapsed = viper_rt::sys::now_us().saturating_sub(t0);
    NMQ_US.fetch_add(elapsed, Relaxed);
    NMQ_QUERIES.fetch_add(1, Relaxed);
    nm_query_detail(elapsed, if !cache { 2 } else if !locked { 1 } else { 0 });
    if let (true, Some(r)) = (cache, r.as_ref()) {
        if r.size != 0 && r.base <= p && NMQ_LOCK.compare_exchange(false, true, Acquire, Relaxed).is_ok() {
            // SAFETY: guarded by NMQ_LOCK.
            unsafe {
                let c = &mut *core::ptr::addr_of_mut!(NMQ_CACHE);
                let n = &mut *core::ptr::addr_of_mut!(NMQ_NEXT);
                c[*n % 64] = (r.base, r.size, r.protect as u64 | ((r.committed as u64) << 32));
                (*core::ptr::addr_of_mut!(NMQ_BORN))[*n % 64] = viper_rt::sys::now_ms();
                *n = (*n + 1) % 64;
            }
            NMQ_LOCK.store(false, Release);
        }
    }
    r
}

/// Windows' own answer for `p`, kept in the region cache in place of whatever covered `p` there.
pub fn nm_query_fresh(p: usize) -> Option<viper_rt::sys::Region> {
    use core::sync::atomic::Ordering::*;
    let t0 = viper_rt::sys::now_us();
    let r = viper_rt::sys::query(p);
    let elapsed = viper_rt::sys::now_us().saturating_sub(t0);
    NMQ_US.fetch_add(elapsed, Relaxed);
    NMQ_QUERIES.fetch_add(1, Relaxed);
    nm_query_detail(elapsed, 3);
    let cache = NATIVE_QUERY_CACHE.load(Relaxed) && NMQ_THREAD.load(Relaxed) == viper_rt::sys::thread_id();
    if let (true, Some(r)) = (cache, r.as_ref()) {
        if r.size != 0 && r.base <= p && NMQ_LOCK.compare_exchange(false, true, Acquire, Relaxed).is_ok() {
            // SAFETY: guarded by NMQ_LOCK.
            unsafe {
                let c = &mut *core::ptr::addr_of_mut!(NMQ_CACHE);
                for e in c.iter_mut() {
                    if e.1 != 0 && p >= e.0 && p - e.0 < e.1 {
                        e.1 = 0;
                    }
                }
                let n = &mut *core::ptr::addr_of_mut!(NMQ_NEXT);
                c[*n % 64] = (r.base, r.size, r.protect as u64 | ((r.committed as u64) << 32));
                (*core::ptr::addr_of_mut!(NMQ_BORN))[*n % 64] = viper_rt::sys::now_ms();
                *n = (*n + 1) % 64;
            }
            NMQ_LOCK.store(false, Release);
        }
    }
    r
}

/// `[addr, addr + len)` can be read, without asking Windows: the region cache says so and it was tried just now.
/// `false` only means that this is not known.
pub fn nm_known_readable(addr: usize, len: usize) -> bool {
    use core::sync::atomic::Ordering::*;
    if len == 0 || !NATIVE_QUERY_CACHE.load(Relaxed) || NMQ_THREAD.load(Relaxed) != viper_rt::sys::thread_id() {
        return false;
    }
    let Some(end) = addr.checked_add(len) else { return false };
    if NMQ_LOCK.compare_exchange(false, true, Acquire, Relaxed).is_err() {
        return false;
    }
    let mut p = addr;
    // SAFETY: guarded by NMQ_LOCK.
    unsafe {
        let c = &*core::ptr::addr_of!(NMQ_CACHE);
        let born = &*core::ptr::addr_of!(NMQ_BORN);
        let cutoff = nm_cache_cutoff();
        while p < end {
            let hit = nm_valid_hit(c, born, p, cutoff);
            let ok = hit.filter(|&(base, size, pc)| viper_rt::sys::Region { base, size, committed: pc >> 32 != 0, protect: pc as u32 }.readable());
            let Some((base, size, _)) = ok else { break };
            p = base.saturating_add(size);
        }
    }
    NMQ_LOCK.store(false, Release);
    p >= end && nm_live(addr, len) && NMQ_BAD_FN.load(Relaxed) > 1
}

/// 12-22 (toml native_distance_probe, default off): the log-only distance probes.
pub static NATIVE_DISTANCE_PROBE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub static NATIVE_FAST_CHECKS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_MID_PAL_IDS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_FAR_SLOTS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_MID_PALETTE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static NATIVE_RPM_CHECKS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub static NATIVE_QUERY_CACHE_MS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(2000);
pub static NMQ_PROBES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static NMQ_PROBE_US: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static NMQ_RPM: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static NMQ_CLEARED_MS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// ReadProcessMemory on this process: `[addr, addr + len)` readable, probing one spot per page.
/// None when the function isn't available.
fn nm_probe(addr: usize, len: usize) -> Option<bool> {
    use core::sync::atomic::Ordering::Relaxed;
    type Rpm = unsafe extern "system" fn(isize, *const u8, *mut u8, usize, *mut usize) -> i32;
    let mut f = NMQ_RPM.load(Relaxed);
    if f == 0 {
        // SAFETY: looks up an export of kernel32 by name.
        f = unsafe { viper_rt::win32::resolve_proc("kernel32.dll", "ReadProcessMemory") }.map(|p| p as usize).unwrap_or(1);
        NMQ_RPM.store(f, Relaxed);
    }
    if f <= 1 {
        return None;
    }
    // SAFETY: kernel32's ReadProcessMemory; it copies or fails, it never faults on a bad source.
    let rpm: Rpm = unsafe { core::mem::transmute(f) };
    let t0 = viper_rt::sys::now_us();
    let mut buf = [0u8; 64];
    let mut read = |a: usize, n: usize| -> bool {
        let mut got = 0usize;
        NMQ_PROBES.fetch_add(1, Relaxed);
        unsafe { rpm(-1, a as *const u8, buf.as_mut_ptr(), n, &mut got) != 0 && got == n }
    };
    let end = addr + len;
    let mut ok = true;
    let mut p = addr;
    while ok && p < end {
        let page_end = ((p | 0xFFF) + 1).min(end);
        ok = read(p, (page_end - p).min(64));
        if ok && page_end - p > 64 {
            ok = read(page_end - 1, 1);
        }
        p = page_end;
    }
    NMQ_PROBE_US.fetch_add(viper_rt::sys::now_us().saturating_sub(t0), Relaxed);
    Some(ok)
}

static NMQ_SLOW: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static NMQ_BAD_FN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static NMQ_STALE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static NMQ_LAST_TICK_MS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Whether `[addr, addr + len)` can be read right now: one byte per page (per 64 KB when it is long) and the last one.
fn nm_live(addr: usize, len: usize) -> bool {
    use core::sync::atomic::Ordering::Relaxed;
    type Bad = unsafe extern "system" fn(*const u8, usize) -> i32;
    let mut f = NMQ_BAD_FN.load(Relaxed);
    if f == 0 {
        // SAFETY: looks up an export of kernel32 by name.
        f = unsafe { viper_rt::win32::resolve_proc("kernel32.dll", "IsBadReadPtr") }.map(|p| p as usize).unwrap_or(1);
        NMQ_BAD_FN.store(f, Relaxed);
        crate::log!("native_mesh: live memory check {}", if f > 1 { "on" } else { "not available, region cache only" });
    }
    if f <= 1 || len == 0 {
        return true;
    }
    // SAFETY: kernel32's IsBadReadPtr; it reads one byte and answers, it never faults on a bad address.
    let bad: Bad = unsafe { core::mem::transmute(f) };
    let end = addr + len;
    let step = if len <= 0x1_0000 { 0x1000usize } else { 0x1_0000 };
    let mut p = addr;
    while p < end {
        if unsafe { bad(p as *const u8, 1) } != 0 {
            return false;
        }
        p = (p & !(step - 1)) + step;
    }
    unsafe { bad((end - 1) as *const u8, 1) == 0 }
}

fn nm_span(addr: usize, len: usize, write: bool) -> bool {
    if !nm_span_map(addr, len, write) {
        return false;
    }
    if nm_live(addr, len) {
        return true;
    }
    let c = NMQ_STALE.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1;
    if c <= 5 || c % 1000 == 0 {
        crate::log!("native_mesh: {addr:#x} (+{len}) was freed since the last look; skipped (#{c})");
    }
    false
}

fn nm_span_map(addr: usize, len: usize, write: bool) -> bool {
    NMQ_CALLS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    if NATIVE_FAST_CHECKS.load(core::sync::atomic::Ordering::Relaxed) {
        let user = |p: usize| p >= 0x1_0000 && p < 0x0000_7FFF_FFFF_0000;
        if !user(addr) || len == 0 || addr.checked_add(len).map_or(true, |e| !user(e - 1)) {
            return false;
        }
        if let Some(ok) = NATIVE_RPM_CHECKS.load(core::sync::atomic::Ordering::Relaxed).then(|| nm_probe(addr, len)).flatten() {
            if !ok || !write {
                return ok;
            }
            // Writable: the protection of each region, from the region cache (kept 5 s).
            let end = addr + len;
            let mut p = addr;
            while p < end {
                let Some(r) = nm_query(p) else { return false };
                if !(r.writable() && r.readable()) {
                    return false;
                }
                let rend = r.base.saturating_add(r.size);
                if rend <= p {
                    return false;
                }
                p = rend;
            }
            return true;
        }
    }
    let user = |p: usize| p >= 0x1_0000 && p < 0x0000_7FFF_FFFF_0000;
    if !user(addr) || len == 0 {
        return false;
    }
    let Some(end) = addr.checked_add(len) else { return false };
    if !user(end - 1) {
        return false;
    }
    let mut p = addr;
    while p < end {
        let Some(r) = nm_query(p) else { return false };
        if !(if write { r.writable() && r.readable() } else { r.readable() }) {
            return false;
        }
        let rend = r.base.saturating_add(r.size);
        if rend <= p {
            return false;
        }
        p = rend;
    }
    true
}

pub fn nm_is_readable(addr: usize, len: usize) -> bool {
    nm_span(addr, len, false)
}

pub fn nm_is_writable(addr: usize, len: usize) -> bool {
    nm_span(addr, len, true)
}


/// 12-19 round 22: set by the mod each tick: Muspo is on a far NPC, springs rest.
pub static SPRINGS_FAR: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// 12-19 round 22 (toml native_springs_far_m): distance in metres (f32 bits); 0 = never.
pub static NATIVE_SPRINGS_FAR_M: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x40E0_0000);


static ND_NEXT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static ND_LINES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
fn neck_diag(ped: &Ped<'_>, now: u64) {
    use core::sync::atomic::Ordering::Relaxed;
    if now < ND_NEXT.load(Relaxed) || ND_LINES.load(Relaxed) >= 120 {
        return;
    }
    ND_NEXT.store(now + 1000, Relaxed);
    let skel = ped_skeleton(ped);
    let Some(view) = (unsafe { crate::facial::SkeletonBufferView::from_skeleton(skel) }) else { return };
    let ids: [(&str, u32); 10] = [
        ("pelvis", glb::bones::SKEL_PELVIS),
        ("spine3", glb::bones::SKEL_SPINE3),
        ("spine5", 0x5b481bcd),
        ("neck0", glb::bones::SKEL_NECK0),
        ("neck1", glb::bones::SKEL_NECK1),
        ("head", glb::bones::SKEL_HEAD),
        ("hair", 0x89ea2ed6),
        ("neckhelper", 0x28bfd429),
        ("lclav", 0x6d115efd),
        ("lforearm", 0xec086023),
    ];
    let obj = |id: u32| -> Option<(usize, crate::facial::TransformV)> {
        let b = skeleton_bone_index(skel, id)? as usize;
        let sl = view.bone_to_slot(b)?;
        Some((b, view.read_object(sl)?))
    };
    let Some((_, pel)) = obj(glb::bones::SKEL_PELVIS) else { return };
    let mut line = alloc::string::String::new();
    for (nm, id) in ids {
        match obj(id) {
            Some((b, o)) => {
                let d = [o.trans[0] - pel.trans[0], o.trans[1] - pel.trans[1], o.trans[2] - pel.trans[2]];
                line.push_str(&alloc::format!(" {nm}#{b}=({:.2},{:.2},{:.2})", d[0], d[1], d[2]));
                if matches!(nm, "neck0" | "neck1" | "head" | "hair" | "neckhelper") {
                    let st = (|| {
                        let sl = view.bone_to_slot(b)?;
                        let loc = view.read_local(sl)?;
                        let p = view.parent_index(b)?;
                        let po = view.read_object(view.bone_to_slot(p)?)?;
                        let c = crate::facial::TransformV::compose(po, loc);
                        let e = [c.trans[0] - o.trans[0], c.trans[1] - o.trans[1], c.trans[2] - o.trans[2]];
                        Some((p, glb::sqrt_f32(e[0] * e[0] + e[1] * e[1] + e[2] * e[2])))
                    })();
                    if let Some((p, e)) = st {
                        line.push_str(&alloc::format!("[p{p} stale {:.3}]", e));
                    }
                }
            }
            None => line.push_str(&alloc::format!(" {nm}=none")),
        }
    }
    let pp = ped.position().ok();
    ND_LINES.fetch_add(1, Relaxed);
    crate::log!(
        "neck diag: ped {:?} pelvis ({:.2},{:.2},{:.2}) |{}",
        pp.map(|p| (p.x, p.y, p.z)),
        pel.trans[0], pel.trans[1], pel.trans[2],
        line
    );
}


/// Round 25: (palette array, original ids, Muspo's ids) of each MID model palette written.
static MIDPAL_BACKUP: viper_rt::sys::Mutex<Vec<(usize, Vec<u32>, Vec<u32>)>> = viper_rt::sys::Mutex::new(Vec::new());
static MIDPAL_LOGGED: viper_rt::sys::Mutex<Vec<(usize, u64)>> = viper_rt::sys::Mutex::new(Vec::new());

fn drawable_model0(drw: usize) -> Option<usize> {
    let lod0 = rd_chk::<usize>(drw + nm::DRAWABLE_LODS)?;
    let models = rd_chk::<usize>(lod0 + nm::LOD_MODELS)?;
    let m = rd_chk::<usize>(models)?;
    plausible(m).then_some(m)
}

fn mid_pal_sweep(lods: &[SavedCompLods]) {
    use core::sync::atomic::Ordering::Relaxed;
    if !NATIVE_LOD_SLOTS.load(Relaxed) {
        return;
    }
    for s in lods {
        let Some((_, dst)) = s.private else { continue };
        if !s.source_list || s.orig_drw_mid == 0 || s.orig_drw_mid == dst || s.orig_drw_mid == s.far || !plausible(s.orig_drw_mid) {
            continue;
        }
        let (Some(mm), Some(om)) = (drawable_model0(s.orig_drw_mid), drawable_model0(dst)) else { continue };
        let (Some(ptr), mp, op) = (rd_chk::<usize>(mm + MODEL_BONE_PALETTE), model_palette(mm), model_palette(om)) else { continue };
        if mp.is_empty() || op.is_empty() || !plausible(ptr) {
            continue;
        }
        let mut bk = MIDPAL_BACKUP.lock();
        let orig: Vec<u32> = match bk.iter().find(|x| x.0 == ptr) {
            Some(x) => x.1.clone(),
            None => mp.clone(),
        };
        let n = orig.len().min(op.len());
        let diffs: Vec<usize> = (0..n).filter(|&k| orig[k] != op[k]).collect();
        let mut h: u64 = 1469598103934665603;
        for &k in &diffs {
            h = (h ^ k as u64).wrapping_mul(1099511628211);
        }
        let on = NATIVE_MID_PAL_IDS.load(Relaxed);
        let mut wrote = 0usize;
        if on && !diffs.is_empty() && nm_is_writable(ptr, mp.len() * 4) {
            let mut want = mp.clone();
            for &k in &diffs {
                want[k] = op[k];
            }
            for &k in &diffs {
                if mp[k] != want[k] {
                    unsafe { wr::<u32>(ptr + k * 4, want[k]) };
                    wrote += 1;
                }
            }
            if !bk.iter().any(|x| x.0 == ptr) {
                bk.push((ptr, orig.clone(), want));
            }
        }
        drop(bk);
        let mut lg = MIDPAL_LOGGED.lock();
        if lg.iter().any(|x| *x == (ptr, h)) && wrote == 0 {
            continue;
        }
        if !lg.iter().any(|x| *x == (ptr, h)) {
            lg.push((ptr, h));
        }
        drop(lg);
        let show: Vec<alloc::string::String> = diffs.iter().take(24).map(|&k| alloc::format!("{k}:{:x}->{:x}", orig[k], op[k])).collect();
        crate::log!(
            "native_mesh: MID model palette {ptr:#x} (model {mm:#x}): {} ids vs Muspo's {}; differs at {} slot(s) [{}]; {} (native_mid_pal_ids)",
            orig.len(),
            op.len(),
            diffs.len(),
            show.join(" "),
            if wrote > 0 { alloc::format!("Muspo's ids written ({wrote})") } else if on { alloc::string::String::from("nothing to write") } else { alloc::string::String::from("left alone") }
        );
    }
}

fn mid_pal_restore() {
    let mut bk = MIDPAL_BACKUP.lock();
    let mut n = 0usize;
    for (ptr, orig, want) in bk.drain(..) {
        if !nm_is_writable(ptr, orig.len() * 4) {
            continue;
        }
        for k in 0..orig.len().min(want.len()) {
            unsafe {
                if orig[k] != want[k] && rd::<u32>(ptr + k * 4) == want[k] {
                    wr::<u32>(ptr + k * 4, orig[k]);
                    n += 1;
                }
            }
        }
    }
    drop(bk);
    MIDPAL_LOGGED.lock().clear();
    if n > 0 {
        crate::log!("native_mesh: MID model palette ids put back ({n}) (native_mid_pal_ids)");
    }
}


pub static NATIVE_DUMP_PLAYER: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
static DUMP_SEEN: viper_rt::sys::Mutex<Vec<u64>> = viper_rt::sys::Mutex::new(Vec::new());
static DUMP_WAIT: viper_rt::sys::Mutex<(u64, u32)> = viper_rt::sys::Mutex::new((0, 0));

fn dump_bone_names() -> Vec<(alloc::string::String, u32)> {
    use alloc::string::String;
    let mut names: Vec<(String, u32)> = Vec::new();
    {
        use crate::glb::bones::*;
        for id in [
            SKEL_ROOT, SKEL_PELVIS, SKEL_SPINE0, SKEL_SPINE1, SKEL_SPINE2, SKEL_SPINE3, SKEL_SPINE4, SKEL_SPINE5,
            SKEL_NECK0, SKEL_NECK1, SKEL_NECK2, SKEL_NECK3, SKEL_HEAD,
            SKEL_L_CLAVICLE, SKEL_L_UPPER_ARM, SKEL_L_FOREARM, SKEL_L_HAND,
            SKEL_R_CLAVICLE, SKEL_R_UPPER_ARM, SKEL_R_FOREARM, SKEL_R_HAND,
            SKEL_L_THIGH, SKEL_L_CALF, SKEL_L_FOOT, SKEL_L_TOE0,
            SKEL_R_THIGH, SKEL_R_CALF, SKEL_R_FOOT, SKEL_R_TOE0,
        ] {
            if let Some(n) = crate::glb::body_bone_name(id) {
                names.push((String::from(n), id));
            }
        }
    }
    for side in ["L", "R"] {
        for f in ["00", "01", "02", "03", "10", "11", "12", "13", "20", "21", "22", "23", "30", "31", "32", "33", "40", "41", "42", "43"] {
            let n = alloc::format!("SKEL_{side}_Finger{f}");
            let id = joaat_lower(&n);
            names.push((n, id));
        }
        for n in [
            alloc::format!("PH_{side}_Hand"), alloc::format!("IK_{side}_Hand"), alloc::format!("RB_{side}_ArmRoll"),
            alloc::format!("RB_{side}_ForeArmRoll"), alloc::format!("RB_{side}_ThighRoll"), alloc::format!("MH_{side}_Elbow"),
            alloc::format!("MH_{side}_Knee"), alloc::format!("PH_{side}_Foot"), alloc::format!("IK_{side}_Foot"),
        ] {
            let id = joaat_lower(&n);
            names.push((n, id));
        }
    }
    for n in ["IK_Head", "IK_Root", "RB_Neck_1", "FACIAL_facialRoot"] {
        names.push((String::from(n), joaat_lower(n)));
    }
    names
}

/// 12-19 round 25: once per player model per session, the skeleton file and outfit-part log.
pub fn dump_player_layout(ped: &Ped<'_>, model: u64, label: &str, now: u64) {
    use alloc::string::String;
    use core::fmt::Write as _;
    use core::sync::atomic::Ordering::Relaxed;
    if !NATIVE_DUMP_PLAYER.load(Relaxed) || DUMP_SEEN.lock().contains(&model) {
        return;
    }
    {
        let mut w = DUMP_WAIT.lock();
        if w.0 != model {
            *w = (model, 0);
            DUMP_WAIT_AT.store(now + 5000, Relaxed);
            return;
        }
        if now < DUMP_WAIT_AT.load(Relaxed) {
            return;
        }
        w.1 += 1;
        if w.1 > 30 {
            crate::log!("native_mesh: player layout for {label}: outfit still not readable after 30 tries; given up");
            DUMP_SEEN.lock().push(model);
            return;
        }
    }
    let skel = ped_skeleton(ped);
    let dh = ped_draw_handler(ped);
    if !plausible(skel) || !plausible(dh) {
        return;
    }
    let Some(&rd_ptr) = render_data_ptrs(dh).first() else { return };
    let Some(count) = rd_chk::<u32>(rd_ptr + nm::RD_COMP_COUNT) else { return };
    let Some(ep) = rd_chk::<usize>(rd_ptr + nm::RD_COMP_ENTRIES).filter(|p| plausible(*p)) else { return };
    let binds = crate::bone_rig::bind_object_positions(skel);
    let parents = crate::bone_rig::skeleton_parents(skel);
    if binds.is_empty() {
        return;
    }
    DUMP_SEEN.lock().push(model);
    let names = dump_bone_names();
    let mut by_index: Vec<Option<(String, u32)>> = alloc::vec![None; binds.len()];
    let mut missing: Vec<String> = Vec::new();
    for (n, id) in names {
        match skeleton_bone_index(skel, id).map(|i| i as usize) {
            Some(i) if i < by_index.len() => by_index[i] = Some((n, id)),
            _ => missing.push(alloc::format!("\"{n}\"")),
        }
    }
    // Outfit parts.
    let comp_slot = NATIVE_COMP_SLOT.load(Relaxed);
    let mut usable = 0usize;
    for i in 0..(count as usize).min(MAX_PED_COMPONENTS) {
        let entry = ep + i * nm::COMP_ENTRY_STRIDE;
        let Some(drw) = rd_chk::<usize>(entry + comp_slot).filter(|p| plausible(*p)) else {
            crate::log!("native_mesh: player layout {label} comp[{i}]: empty");
            continue;
        };
        let lod0 = rd_chk::<usize>(drw + nm::DRAWABLE_LODS).filter(|p| plausible(*p)).unwrap_or(0);
        let models = if lod0 != 0 { rd_chk::<usize>(lod0 + nm::LOD_MODELS).filter(|p| plausible(*p)).unwrap_or(0) } else { 0 };
        let mdl = if models != 0 { rd_chk::<usize>(models).filter(|p| plausible(*p)).unwrap_or(0) } else { 0 };
        let geoms = if mdl != 0 { rd_chk::<usize>(mdl + nm::MODEL_GEOMS).filter(|p| plausible(*p)).unwrap_or(0) } else { 0 };
        let gd = if geoms != 0 { rd_chk::<usize>(geoms).and_then(inspect_geometry) } else { None };
        let Some(gd) = gd else {
            crate::log!("native_mesh: player layout {label} comp[{i}]: drawable {drw:#x}, no geometry");
            continue;
        };
        let need = (1u64 << 0) | (1u64 << 16) | (1u64 << 20);
        let vcl = rd_chk::<usize>(gd.vb + nm::VB_CHANNEL_LAYOUT).filter(|p| plausible(*p)).unwrap_or(0);
        let (vcount, st20, pos_stride) = if vcl != 0 {
            (
                rd_chk::<u32>(vcl + nm::VCL_VERT_COUNT).unwrap_or(0) >> 10,
                rd_chk::<u8>(vcl + nm::VCL_STRIDES + 20).unwrap_or(0),
                rd_chk::<u8>(vcl + nm::VCL_STRIDES).unwrap_or(0),
            )
        } else {
            (0, 0, 0)
        };
        let pal = model_palette(mdl);
        let ok = gd.has_meshlets() && plausible(gd.vdecl) && (gd.attr_mask & need) == need && vcl != 0 && vcount >= 1000 && pos_stride == 8 && (st20 == 16 || st20 == 4) && !pal.is_empty() && !(st20 == 4 && pal.len() > 256);
        let (vb_len, md_len) = if vcl != 0 && plausible(gd.meshlet_buf) {
            let r = host_buffer_room(vcl, &gd);
            (r.0, r.1)
        } else {
            (0, 0)
        };
        let bpv = if vcl != 0 { unsafe { SoaTemplate::from_live(gd.vdecl, gd.vb) }.map_or(0.0, |t| vb_bytes_per_vertex(&t)) } else { 0.0 };
        if ok {
            usable += 1;
        }
        let idx: Vec<i32> = pal.iter().map(|&id| skeleton_bone_index(skel, id).unwrap_or(-1)).collect();
        let named: Vec<String> = idx
            .iter()
            .enumerate()
            .filter_map(|(k, &b)| by_index.get(b as usize).cloned().flatten().map(|(n, _)| alloc::format!("{k}:{n}")))
            .collect();
        crate::log!(
            "native_mesh: player layout {label} comp[{i}]: {} vertices {vcount}, room vb {vb_len} md {md_len} bytes ({bpv:.1} B/vertex), palette {} | named {} | indices {:?}",
            if ok { "USABLE" } else { "not usable" },
            pal.len(),
            named.join(" "),
            idx
        );
    }
    // Skeleton file.
    let rots = crate::bone_rig::bind_object_rotations(skel);
    let num = |x: f32| if x.is_finite() { alloc::format!("{x:.5}") } else { String::from("null") };
    let v3 = |v: [f32; 3]| alloc::format!("[{},{},{}]", num(v[0]), num(v[1]), num(v[2]));
    let v4 = |v: [f32; 4]| alloc::format!("[{},{},{},{}]", num(v[0]), num(v[1]), num(v[2]), num(v[3]));
    let mut s = alloc::format!("{{\n\"version\":1,\n\"character\":\"{label}\",\n\"model\":\"{model:#x}\",\n\"game_bones\":[\n");
    let mut first = true;
    for i in 0..binds.len() {
        let Some(b) = binds[i] else { continue };
        let (name, id) = match &by_index[i] {
            Some((n, id)) => (alloc::format!("\"{n}\""), alloc::format!("{id}")),
            None => (String::from("null"), String::from("null")),
        };
        let parent = parents.get(i).copied().flatten().map(|p| alloc::format!("{p}")).unwrap_or_else(|| String::from("null"));
        let rot = rots.get(i).copied().flatten().map(v4).unwrap_or_else(|| String::from("null"));
        let _ = write!(s, "{}{{\"index\":{i},\"name\":{name},\"id\":{id},\"parent\":{parent},\"bind\":{},\"rot\":{rot}}}", if first { "" } else { ",\n" }, v3(b));
        first = false;
    }
    let _ = write!(s, "\n],\n\"missing\":[{}]\n}}\n", missing.join(","));
    let mut path = crate::files::game_folder();
    if path.is_empty() {
        return;
    }
    if !path.ends_with('\\') && !path.ends_with('/') {
        path.push('\\');
    }
    let safe: String = label.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    let _ = write!(path, "mods\\player_{safe}_skeleton.json");
    let wide: Vec<u16> = path.encode_utf16().collect();
    let wp = viper_rt::sys::WidePath::join(&[&wide], "");
    let ok = viper_rt::sys::write_file_atomic(&wp, s.as_bytes());
    crate::log!(
        "native_mesh: player layout for {label} (model {model:#x}): {} outfit parts, {usable} usable; skeleton ({} bones, {} named missing) written to {path} ok={ok}",
        count, binds.len(), missing.len()
    );
}
static DUMP_WAIT_AT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// 12-20: how far the jaw of the character being ticked is open now (radians, f32 bits).
pub static JAW_RAD: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The jaw's direction turned open by JAW_RAD towards `o` (both in sim space, `o` at right angles).
fn jaw_dir(d0: [f32; 3], o: [f32; 3]) -> [f32; 3] {
    let a = f32::from_bits(JAW_RAD.load(core::sync::atomic::Ordering::Relaxed));
    if !(a > 0.0) {
        return d0;
    }
    let c = spr_cos(a.min(0.6));
    let s = spr_sqrt((1.0 - c * c).max(0.0));
    spr_unit(spr_add(spr_mul(d0, c), spr_mul(o, s))).unwrap_or(d0)
}

// jaw-hinge begin
/// The jaw hinge under `head`: on the middle line 1-3 cm above the head bone, with the chin bone (which carries
/// the lower teeth and the tongue) two steps below it.
fn jaw_hinge(par: &[Option<usize>], pos: &[Option<[f32; 3]>], head: usize) -> Option<usize> {
    let hp = pos.get(head).copied().flatten()?;
    let rel = |b: usize| pos.get(b).copied().flatten().map(|p| [p[0] - hp[0], p[1] - hp[1], p[2] - hp[2]]);
    for c in 0..par.len() {
        let Some(r) = rel(c) else { continue };
        if r[0].abs() > 0.006 || !(-0.11..=-0.07).contains(&r[1]) || !(-0.04..=-0.005).contains(&r[2]) { continue }
        if par.iter().filter(|p| **p == Some(c)).count() < 2 { continue }
        let Some(j) = par[c].and_then(|m| par.get(m).copied().flatten()) else { continue };
        let Some(q) = rel(j) else { continue };
        if q[0].abs() > 0.006 || q[1].abs() > 0.012 || !(0.010..=0.030).contains(&q[2]) { continue }
        let (mut x, mut n) = (par[j], 0);
        while let Some(p) = x {
            if p == head { return Some(j) }
            n += 1;
            if n > 16 { break }
            x = par.get(p).copied().flatten();
        }
    }
    None
}

/// How far the hinge is open, in degrees from shut: the turn about its own x, positive = open.
fn hinge_open(loc: [f32; 4], bind: [f32; 4]) -> f32 {
    let [bx, by, bz, bw] = [-bind[0], -bind[1], -bind[2], bind[3]];
    let [x, y, z, w] = loc;
    let qx = bw * x + bx * w + by * z - bz * y;
    let qw = bw * w - bx * x - by * y - bz * z;
    let n = glb::sqrt_f32(qx * qx + qw * qw);
    if !(n > 1e-4) { return 0.0 }
    let a = 2.0 * libm_acos((qw.abs() / n).min(1.0)) * 57.2958;
    if (qx < 0.0) != (qw < 0.0) { -a } else { a }
}

/// Muspo's jaw for a hinge opening: small resting movement stays shut, at most 25 degrees.
fn hinge_to_jaw(deg: f32) -> f32 {
    if deg.is_finite() { (deg - 2.0).clamp(0.0, 25.0) } else { 0.0 }
}

struct GameJaw {
    skel: usize,
    bone: Option<usize>,
    last: u64,
    noted: bool,
    // for one log line a minute
    since: u64,
    max: f32,
    max_talk: f32,
    open_ms: u64,
    talk_ms: u64,
    run_ms: u64,
    long_ms: u64,
}
static GAME_JAWS: viper_rt::sys::Mutex<Vec<GameJaw>> = viper_rt::sys::Mutex::new(Vec::new());

fn game_jaw(skel: usize, view: &crate::facial::SkeletonBufferView, now: u64) {
    let mut g = GAME_JAWS.lock();
    let k = match g.iter().position(|j| j.skel == skel) {
        Some(k) => k,
        None => {
            if g.len() >= 8 {
                g.remove(0);
            }
            let bone = skeleton_bone_index(skel, 0x34c5_3e77).and_then(|h| {
                jaw_hinge(&crate::bone_rig::skeleton_parents(skel), &crate::bone_rig::bind_object_positions(skel), h as usize)
            });
            match bone {
                Some(b) => crate::log!("jaw: the game's jaw hinge is bone {b}; the jaw follows it (skeleton {skel:#x})"),
                None => crate::log!("jaw: no jaw hinge found under the head (skeleton {skel:#x}); talking flag only"),
            }
            g.push(GameJaw { skel, bone, last: now, noted: false, since: now, max: 0.0, max_talk: 0.0, open_ms: 0, talk_ms: 0, run_ms: 0, long_ms: 0 });
            g.len() - 1
        }
    };
    let j = &mut g[k];
    let Some(b) = j.bone else { return };
    let (Some(slot), Some(bind)) = (view.bone_to_slot(b), view.read_bind_local(b)) else { return };
    let Some(loc) = view.read_local(slot) else { return };
    if !loc.rot.iter().all(|x| x.is_finite()) {
        return;
    }
    let deg = hinge_open(loc.rot, bind.rot);
    GAME_JAW_DEG.store(deg.to_bits(), core::sync::atomic::Ordering::Relaxed);
    let open = hinge_to_jaw(deg);
    let cur = f32::from_bits(JAW_RAD.load(core::sync::atomic::Ordering::Relaxed));
    let rad = open * 0.017_453_3;
    if rad > cur {
        JAW_RAD.store(rad.to_bits(), core::sync::atomic::Ordering::Relaxed);
    }
    if open > 3.0 && !j.noted {
        j.noted = true;
        crate::log!("jaw: the game's jaw hinge opens ({deg:.1} deg); following it");
    }
    let dt = now.saturating_sub(j.last).min(500);
    j.last = now;
    j.max = j.max.max(deg);
    if cur > 0.0 {
        j.talk_ms += dt;
        j.max_talk = j.max_talk.max(deg);
    }
    if rad.max(cur) > 0.0524 {
        j.open_ms += dt;
        j.run_ms += dt;
        j.long_ms = j.long_ms.max(j.run_ms);
    } else {
        j.run_ms = 0;
    }
    let t = now.saturating_sub(j.since);
    if t >= 60_000 {
        if j.open_ms > 0 {
            crate::log!("jaw: bone {b}, last {} s: game's jaw up to {:.1} deg ({:.1} while talking), talking {} %, avatar's jaw open more than 3 deg {} % of the time, longest {:.1} s",
                t / 1000, j.max, j.max_talk, j.talk_ms * 100 / t, j.open_ms * 100 / t, j.long_ms as f32 / 1000.0);
        }
        (j.since, j.max, j.max_talk, j.open_ms, j.talk_ms, j.long_ms) = (now, 0.0, 0.0, 0, 0, 0);
    }
}
// jaw-hinge end

// faces begin
/// 12-26 (toml native_faces): the avatar's face follows the game's.
pub static NATIVE_FACES: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// Strength of all shapes but the blink (native_face_gain, 1.0), and the avatar's eye turn per degree of the game's (native_face_gaze, 0.45), f32 bits.
pub static NATIVE_FACE_GAIN: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3f80_0000);
/// How far the avatar's mouth opens for the game's (native_face_mouth, 1.0), f32 bits.
pub static NATIVE_FACE_MOUTH: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3f80_0000);
pub static NATIVE_FACE_GAZE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3ee6_6666);
/// `<stem>_faces.bin` of the model being installed.
pub static NATIVE_FACES_FILE: viper_rt::sys::Mutex<Option<Vec<u8>>> = viper_rt::sys::Mutex::new(None);
/// The game's jaw hinge of the character being ticked (degrees, f32 bits; NaN = not read).
static GAME_JAW_DEG: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x7fc0_0000);
const FACE_N: usize = 36;
const BREATH_CH: usize = 35;
/// Fraction of speech pose supplied by authored full-mouth shapes, when present.
pub static NATIVE_VISEME_MIX: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3e80_0000); // 0.25

/// The shapes, in the order `face_shares` gives them.
const FACE_CH: [&str; FACE_N] = [
    "BlinkL", "BlinkR", "WideL", "WideR", "SquintL", "SquintR", "BrowDownL", "BrowDownR", "BrowInUpL", "BrowInUpR", "BrowOutUpL", "BrowOutUpR", "SmileL", "SmileR", "FrownL", "FrownR",
    "StretchL", "StretchR", "Pucker", "Funnel", "UpperUpL", "UpperUpR", "LowerDownL", "LowerDownR", "CheekL", "CheekR", "SneerL", "SneerR", "Closed", "Press", "MouthL", "MouthR", "VisOpen", "VisSpread", "VisRound", "Breath",
];
/// The shares of the character being ticked.
struct FaceW([f32; FACE_N]);

fn breath_share(now_ms: u64, skel: usize) -> f32 {
    // The same skeleton phase keeps split drawables in sync and varies it across avatars.
    const PERIOD: u64 = 4400;
    const INHALE: f32 = 1600.0;
    let offset = ((skel >> 4) as u64).wrapping_mul(97) % PERIOD;
    let ms = ((now_ms % PERIOD + offset) % PERIOD) as f32;
    let t = if ms < INHALE {
        ms / INHALE
    } else {
        (PERIOD as f32 - ms) / (PERIOD as f32 - INHALE)
    };
    0.65 * t * t * (3.0 - 2.0 * t)
}
static FACE_W: viper_rt::sys::Mutex<FaceW> = viper_rt::sys::Mutex::new(FaceW([0.0; FACE_N]));

/// The face file's points that lie on this part: `<stem>_faces.bin` = "MFAC", 1, model points, shapes C, points V, records R (u32 each);
/// C names of 12 bytes; V x (u32 point, 3 f32 place, u32 first record, u32 records); R x (u32 shape, 3 f32 offset).
fn face_read(comp: usize, nv: usize, local: &[u32], inv: &[f32; 3], place: &dyn Fn(u32) -> [f32; 3]) -> (Vec<(u32, u32, u32)>, Vec<(u8, [f32; 3])>) {
    let guard = NATIVE_FACES_FILE.lock();
    let Some(f) = guard.as_ref() else { return (Vec::new(), Vec::new()) };
    match face_parse(f, nv, local, inv, place) {
        Ok((v, r, worst)) => {
            crate::log!("faces comp[{comp}]: {} points, {} offsets; file positions within {:.2} mm", v.len(), r.len(), worst * 1000.0);
            (v, r)
        }
        Err(why) => {
            crate::log!("faces comp[{comp}]: {why}; made-up eyes and blinking stay on this part");
            (Vec::new(), Vec::new())
        }
    }
}
fn face_parse(f: &[u8], nv: usize, local: &[u32], inv: &[f32; 3], place: &dyn Fn(u32) -> [f32; 3]) -> Result<(Vec<(u32, u32, u32)>, Vec<(u8, [f32; 3])>, f32), &'static str> {
    let h = |k: usize| spr_u32(f, 4 + 4 * k).map(|x| x as usize);
    let (Some(ver), Some(n), Some(c), Some(v), Some(r)) = (h(0), h(1), h(2), h(3), h(4)) else { return Err("the face file is too short") };
    if f[0..4] != *b"MFAC" || ver != 1 || c > 64 || v > 60_000 || r > 400_000 || f.len() != 24 + 12 * c + 24 * v + 16 * r { return Err("not a version 1 face file") }
    if n != nv { return Err("the face file is for another model") }
    let mut chan = [u8::MAX; 64];
    for k in 0..c {
        let raw = &f[24 + 12 * k..36 + 12 * k];
        let end = raw.iter().position(|&x| x == 0).unwrap_or(12);
        if let Some(i) = FACE_CH.iter().position(|x| x.as_bytes() == &raw[..end]) { chan[k] = i as u8; }
    }
    let (vo, ro) = (24 + 12 * c, 24 + 12 * c + 24 * v);
    let (mut out, mut rec) = (Vec::new(), Vec::new());
    let (mut bad, mut worst) = (0usize, 0.0f32);
    for i in 0..v {
        let o = vo + 24 * i;
        let (Some(id), Some(p), Some(a), Some(m)) = (spr_u32(f, o), spr_v3(f, o + 4), spr_u32(f, o + 16), spr_u32(f, o + 20)) else { return Err("a point in the face file is malformed") };
        if id as usize >= nv || a as usize + m as usize > r { return Err("a point in the face file is malformed") }
        let k = local[id as usize];
        if k == u32::MAX { continue; }
        let d = spr_len(spr_sub(place(k), p));
        worst = worst.max(d);
        if !(d <= 0.002) { bad += 1; }
        let first = rec.len() as u32;
        for q in a as usize..(a + m) as usize {
            let (Some(s), Some(d)) = (spr_u32(f, ro + 16 * q), spr_v3(f, ro + 16 * q + 4)) else { return Err("an offset in the face file is malformed") };
            if s as usize >= c || d.iter().any(|x| x.abs() > 0.12) { return Err("an offset in the face file is malformed") }
            if chan[s as usize] != u8::MAX { rec.push((chan[s as usize], [d[2] * inv[0], d[1] * inv[1], d[0] * inv[2]])); }
        }
        if rec.len() as u32 > first { out.push((k, first, rec.len() as u32 - first)); }
    }
    if bad > 2 + out.len() / 100 { return Err("the face file's points are not where the model has them") }
    Ok((out, rec, worst))
}

/// Adds the shapes by their shares to the packed positions.
fn face_add(w: &[f32; FACE_N], points: &[(u32, u32, u32)], rec: &[(u8, [f32; 3])], out: &mut [u64]) {
    if w.iter().all(|x| *x < 0.002) { return; }
    let max_q = [16_777_215i64, 16_777_215, 65_535];
    for &(k, a, n) in points {
        let mut d = [0.0f32; 3];
        for (c, o) in &rec[a as usize..(a + n) as usize] {
            let s = w[*c as usize];
            if s >= 0.002 { d = spr_add(d, spr_mul(*o, s)); }
        }
        if d == [0.0; 3] { continue; }
        let mut q = spr_unpack(out[k as usize]);
        for i in 0..3 {
            q[i] = (q[i] as i64 + (d[i] + if d[i] < 0.0 { -0.5 } else { 0.5 }) as i64).clamp(0, max_q[i]) as u64;
        }
        out[k as usize] = spr_pack(q);
    }
}

const fn face_id(s: &str) -> u32 {
    let b = s.as_bytes();
    let (mut h, mut i) = (0u32, 0);
    while i < b.len() {
        let c = if b[i] >= b'A' && b[i] <= b'Z' { b[i] + 32 } else { b[i] };
        h = h.wrapping_add(c as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}
/// The bones used, as places in `FaceSet::at`.
const FACE_BONES: [u32; 22] = [
    face_id("FB_Retargeting_C_MouthUpper"), face_id("FB_Retargeting_C_LipUpper"), face_id("FB_Retargeting_L_LipUpper"), face_id("FB_Retargeting_R_LipUpper"),
    face_id("FB_Retargeting_C_MouthLower"), face_id("FB_Retargeting_C_LipLower"), face_id("FB_L_Eyeball"), face_id("FB_R_Eyeball"),
    face_id("FB_Retargeting_L_EyeLid"), face_id("FB_Retargeting_R_EyeLid"), face_id("FB_Retargeting_L_Cheek"), face_id("FB_Retargeting_R_Cheek"),
    face_id("FB_Retargeting_L_EyebrowInner"), face_id("FB_Retargeting_R_EyebrowInner"), face_id("FB_Retargeting_L_EyebrowOuter"), face_id("FB_Retargeting_R_EyebrowOuter"),
    face_id("FACIAL_C_FacialRoot"), face_id("FB_RetargetingRoot"), face_id("FB_Retargeting_Jaw"), face_id("FB_Retargeting_L_LipLower"), face_id("FB_Retargeting_R_LipLower"), face_id("FB_Retargeting_Nose"),
];
/// The small face set of one skeleton: its bones at rest, chained up from its own roots.
struct FaceSet {
    base: usize,
    par: Vec<i16>,
    at: [usize; 22],
    /// The bones used and what they hang on. The others are left alone: two of them mark the point looked at, metres away.
    need: Vec<bool>,
    r0: Vec<SprM3>,
    p0: Vec<[f32; 3]>,
    /// Rows: towards the character's left, up, forward.
    axes: SprM3,
}
/// Rotation and place of every bone of the set from its locals (rotation, translation); None if one is not usable.
fn face_chain(par: &[i16], need: &[bool], loc: &dyn Fn(usize) -> Option<([f32; 4], [f32; 3])>) -> Option<(Vec<SprM3>, Vec<[f32; 3]>)> {
    let (mut r, mut p): (Vec<SprM3>, Vec<[f32; 3]>) = (Vec::with_capacity(par.len()), Vec::with_capacity(par.len()));
    for (i, &a) in par.iter().enumerate() {
        if !need[i] {
            r.push([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
            p.push([0.0; 3]);
            continue;
        }
        let (q, t) = loc(i)?;
        let l = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
        if !(0.8..=1.2).contains(&l) || !t.iter().all(|x| x.abs() < 1.0) || a >= i as i16 { return None; }
        let m = spr_quat_mat(spr_qnorm(q));
        if a < 0 {
            r.push(m);
            p.push(t);
        } else {
            let (pr, pp) = (r[a as usize], p[a as usize]);
            r.push(spr_mm(&pr, &m));
            p.push(spr_add(pp, spr_mv(&pr, t)));
        }
    }
    Some((r, p))
}
impl FaceSet {
    fn new(base: usize, ids: &[u32], par: Vec<i16>, rest: &dyn Fn(usize) -> Option<([f32; 4], [f32; 3])>) -> Option<Self> {
        let mut at = [0usize; 22];
        for (k, id) in FACE_BONES.iter().enumerate() {
            at[k] = ids.iter().position(|x| x == id)?;
        }
        let mut need = alloc::vec![false; par.len()];
        for &k in &at {
            let mut x = k as i32;
            while x >= 0 && !need[x as usize] {
                need[x as usize] = true;
                let up = par[x as usize] as i32;
                if up >= x { return None; }
                x = up;
            }
        }
        let (r0, p0) = face_chain(&par, &need, rest)?;
        let a = spr_unit(spr_sub(p0[at[14]], p0[at[15]]))?;
        let u = spr_sub(spr_mul(spr_add(p0[at[12]], p0[at[13]]), 0.5), p0[at[5]]);
        let u = spr_unit(spr_sub(u, spr_mul(a, spr_dot(u, a))))?;
        Some(Self { base, par, at, need, r0, p0, axes: [a, u, spr_cross(a, u)] })
    }
}
fn c01(x: f32) -> f32 { x.clamp(0.0, 1.0) }
/// Shares of the shapes, the gaze (degrees to the left, up) and the gap between the lips (mm from rest).
fn face_shares(s: &FaceSet, r: &[SprM3], p: &[[f32; 3]]) -> Option<([f32; FACE_N], [f32; 2], f32)> {
    let mm = |v: [f32; 3]| spr_mul(spr_mv(&s.axes, v), 1000.0);
    // movement from rest, in the face's axes; `inn`: without its parent's movement
    let mv = |k: usize| mm(spr_sub(p[s.at[k]], s.p0[s.at[k]]));
    let inn = |k: usize, q: usize| {
        let (i, j) = (s.at[k], s.at[q]);
        let now = spr_mtv(&r[j], spr_sub(p[i], p[j]));
        let was = spr_mtv(&s.r0[j], spr_sub(s.p0[i], s.p0[j]));
        mm(spr_mv(&s.r0[j], spr_sub(now, was)))
    };
    // turn from rest: rotation vector in degrees, in the face's axes
    let turn = |k: usize| {
        let i = s.at[k];
        let (a, b) = (&r[i], &s.r0[i]);
        let mut d = [[0.0f32; 3]; 3];
        for x in 0..3 {
            for y in 0..3 {
                d[x][y] = a[x][0] * b[y][0] + a[x][1] * b[y][1] + a[x][2] * b[y][2];
            }
        }
        let v = [d[2][1] - d[1][2], d[0][2] - d[2][0], d[1][0] - d[0][1]];
        let ang = libm_acos(((d[0][0] + d[1][1] + d[2][2] - 1.0) * 0.5).clamp(-1.0, 1.0)) * 57.2958;
        spr_mv(&s.axes, spr_mul(spr_unit(v).unwrap_or([0.0; 3]), ang))
    };
    let mut w = [0.0f32; FACE_N];
    let (uc, lc) = (inn(1, 0), inn(5, 4));
    let gap = mv(1)[1] - mv(5)[1];
    let op = c01((gap - 2.0) / 8.0);
    let (mut out_, mut fwd_) = ([0.0f32; 2], [0.0f32; 2]);
    let mut gaze = [0.0f32; 2];
    for i in 0..2 {
        let g = if i == 0 { 1.0 } else { -1.0 };
        let ul = inn(2 + i, 0);
        let (out, up, fw) = (ul[0] * g, ul[1], ul[2]);
        (out_[i], fwd_[i]) = (out, fw);
        let (lid, ey) = (turn(8 + i)[0], turn(6 + i));
        gaze[0] += ey[1] * 0.5;
        gaze[1] -= ey[0] * 0.5;
        w[i] = c01((lid - 3.0 - 0.25 * ey[0].max(0.0)) / 33.0);  // shut at 36 deg; the game's lids reach 40 to 45
        w[2 + i] = c01(-(lid + 1.5) / 8.0);
        let (ck, bi, bo) = (mv(10 + i)[2], mv(12 + i)[1], mv(14 + i)[1]);
        w[4 + i] = 0.6 * c01((ck - 5.0) / 8.0) * (1.0 - w[i]);
        w[6 + i] = 0.8 * c01((-bi - 0.15) / 2.2);
        w[8 + i] = c01((bi - 0.4) / 4.0);
        w[10 + i] = c01((bo - 0.8) / 5.0);
        w[12 + i] = c01((0.7 * (up - 0.35 * uc[1].max(0.0)).max(0.0) + 0.6 * out.max(0.0) + 0.3 * (-fw).max(0.0) - 0.8) / 8.0);
        w[14 + i] = c01((-up - 0.4) / 4.0);
        w[16 + i] = 0.7 * c01((out - 0.6 * up.max(0.0) - 1.0) / 5.0);
        w[20 + i] = 0.6 * c01((uc[1] - 1.0) / 7.0);
        w[22 + i] = 0.8 * c01((-lc[1] - 0.8) / 5.0);
        w[24 + i] = 0.7 * c01((ck - 3.0) / 9.0);
    }
    let pk = c01(((-(out_[0] + out_[1]) * 0.5).max(0.0) + 0.6 * ((fwd_[0] + fwd_[1]) * 0.5).max(0.0) - 0.6) / 4.5);
    w[18] = pk * (1.0 - op);
    w[19] = pk * op;
    for i in 0..2 {
        w[12 + i] *= 1.0 - 0.8 * pk;
        w[16 + i] *= 1.0 - pk;
    }
    // A bone thrown far off (a half-written frame): not used.
    if !(gap.abs() < 60.0) || !w.iter().chain(gaze.iter()).all(|x| x.is_finite()) || [1usize, 2, 3, 5, 10, 11, 12, 13, 14, 15].iter().any(|&k| !(spr_len(mv(k)) < 60.0)) { return None; }
    Some((w, gaze, gap))
}

/// Degrees the avatar's jaw opens for the game's lips `gap` mm apart on a jaw `deg` open. `base` is how far they have been held
/// apart lately: talking counts in full, lips left a little open count less.
fn mouth_open(deg: f32, gap: f32, base: f32) -> f32 {
    let x = 1.6 * (gap - 0.7 - 0.6 * base).max(0.0);
    let talk = x / (1.0 + x / 26.0);
    // shut lips on an open jaw (p, b, m, chewing) keep the avatar's mouth shut too
    let wide = if deg.is_finite() { hinge_to_jaw(deg.min(gap.max(0.0) / 1.6)) } else { 0.0 };
    talk.max(wide)
}

// viseme helpers begin
#[inline]
fn face_speech_caps(rec: &[(u8, [f32; 3])]) -> u8 {
    rec.iter().fold(0, |bits, (ch, d)| {
        if !d.iter().any(|x| x.is_finite() && *x != 0.0) { return bits; }
        bits | match *ch { 0 => 8, 1 => 16, v @ 32..=34 => 1 << (v - 32), _ => 0 }
    })
}
/// Trust a missed face frame briefly, not an entire stale vowel. Existing slower fade is kept for the eyes.
fn speech_fresh(age_ms: u64) -> f32 {
    1.0 - c01(age_ms.saturating_sub(50) as f32 / 100.0)
}
/// Split a bounded fraction of one mouth pose across three complete authored shapes. No audio,
/// guessed consonant/tongue pose, alternate skeleton reads or per-tick heap allocation.
fn speech_mix(open_deg: f32, gap: f32, spread: f32, round: f32, dial: f32) -> (f32, [f32; 3]) {
    if ![open_deg, gap, spread, round, dial].iter().all(|x| x.is_finite()) {
        return (0.0, [0.0; 3]);
    }
    let opening = c01(open_deg / 25.0);
    // Straight-to-rest lip closures and held silence should not leave a grin or puckered muzzle.
    let engage = c01((gap - 0.7) / 2.5) * c01(open_deg / 2.5);
    let replace = c01(dial) * engage;
    let round = c01(round);
    let spread = c01(spread) * (1.0 - round);
    let normal = (1.0 - round - spread).max(0.0);
    // A spread/rounded shape can be more expressive than an undifferentiated open shape, but
    // neither can add a second jaw. Every pose is scaled by the calibrated opening envelope.
    (replace, [replace * opening * normal, replace * opening * spread, replace * opening * round])
}
// viseme helpers end
struct GameFace {
    skel: usize,
    total: usize,
    set: Option<FaceSet>,
    /// Shares, gaze and lip gap now (smoothed), and how much of it counts (0 = made-up eyes, 1 = the game's).
    w: [f32; FACE_N],
    gaze: [f32; 2],
    gap: f32,
    held: f32,
    mix: f32,
    last: u64,
    good: u64,
    on: bool,
    // for one log line a minute
    since: u64,
    max: [f32; FACE_N],
    blinks: u32,
    shut: bool,
    ticks: u32,
    used: u32,
    logs: u32,
}
static GAME_FACES: viper_rt::sys::Mutex<Vec<GameFace>> = viper_rt::sys::Mutex::new(Vec::new());

/// The sub-skeleton that holds the small face set: where it starts, its bones' ids and parents.
fn face_find(skel: usize) -> Option<(usize, Vec<u32>, Vec<i16>)> {
    let n = rd_chk::<i32>(skel + 0x14).filter(|n| (1..=16).contains(n))? as usize;
    let mut base = 0usize;
    for i in 0..n {
        let sd = rd_chk::<usize>(skel + 0x18 + 8 * i).filter(|p| plausible(*p))?;
        let m = rd_chk::<u16>(sd + 0x6c)? as usize;
        let bones = rd_chk::<usize>(sd + 0x28).filter(|p| plausible(*p))?;
        if (22..=128).contains(&m) && nm_is_readable(bones, m * 0x50) {
            // SAFETY: checked just above.
            let ids: Vec<u32> = (0..m).map(|b| unsafe { core::ptr::read_unaligned((bones + b * 0x50 + 0x1c) as *const u32) }).collect();
            if ids.contains(&FACE_BONES[16]) && ids.contains(&FACE_BONES[17]) {
                let par = rd_chk::<usize>(sd + 0x40).filter(|p| plausible(*p) && nm_is_readable(*p, m * 2))?;
                // SAFETY: checked just above.
                let par = (0..m).map(|b| unsafe { core::ptr::read_unaligned((par + b * 2) as *const i16) }).collect();
                return Some((base, ids, par));
            }
        }
        base += m;
    }
    None
}

/// Sets the shares for the character being ticked, and puts the game's lids, gaze and lip gap in place of the made-up ones.
fn game_face(skel: usize, view: &crate::facial::SkeletonBufferView, now: u64, shapes: bool, has_visemes: bool, paired_lids: bool, si_gp: [Option<f32>;5]) {
    use core::sync::atomic::Ordering::Relaxed;
    let mut fw = FACE_W.lock();
    fw.0 = [0.0; FACE_N];
    if !shapes || !NATIVE_FACES.load(Relaxed) { return; }
    let mut g = GAME_FACES.lock();
    let total = view.total_bones();
    if let Some(k) = g.iter().position(|f| f.skel == skel && f.total != total) { g.remove(k); }
    let k = match g.iter().position(|f| f.skel == skel) {
        Some(k) => k,
        None => {
            if g.len() >= 8 { g.remove(0); }
            let set = face_find(skel).and_then(|(base, ids, par)| {
                FaceSet::new(base, &ids, par, &|i| view.read_bind_local(base + i).map(|x| (x.rot, [x.trans[0], x.trans[1], x.trans[2]])))
            });
            match &set {
                Some(s) => crate::log!("faces: the game's face set is at bone {} ({} bones); the avatar's face follows it (skeleton {skel:#x}, native_faces)", s.base, s.par.len()),
                None => crate::log!("faces: no face set found (skeleton {skel:#x}); made-up eyes and blinking stay"),
            }
            g.push(GameFace { skel, total, set, w: [0.0; FACE_N], gaze: [0.0; 2], gap: 0.0, held: 0.0, mix: 0.0, last: now, good: 0, on: false, since: now, max: [0.0; FACE_N], blinks: 0, shut: false, ticks: 0, used: 0, logs: 0 });
            g.len() - 1
        }
    };
    let f = &mut g[k];
    let dt = (now.saturating_sub(f.last) as f32 / 1000.0).min(0.25);
    let fresh = f.good == 0 || now.saturating_sub(f.good) > 500;
    f.last = now;
    let Some(set) = &f.set else { return };
    let got = face_chain(&set.par, &set.need, &|i| {
        let x = view.read_local(view.bone_to_slot(set.base + i)?)?;
        Some((x.rot, [x.trans[0], x.trans[1], x.trans[2]]))
    })
    .and_then(|(r, p)| face_shares(set, &r, &p));
    f.ticks += 1;
    if let Some((w, gaze, gap)) = got {
        f.used += 1;
        // about 20 ms of smoothing
        let a = if fresh { 1.0 } else { (dt / (dt + 0.02)).clamp(0.0, 1.0) };
        for i in 0..FACE_N { f.w[i] += (w[i] - f.w[i]) * a; }
        for i in 0..2 { f.gaze[i] += (gaze[i] - f.gaze[i]) * a; }
        f.gap += (gap - f.gap) * a;
        let to = f.gap.clamp(0.0, 5.0);
        f.held += (to - f.held) * if fresh { 1.0 } else { (dt / if to < f.held { 0.15 } else { 2.0 }).min(1.0) };
        f.good = now.max(1);
    }
    // one unusable frame keeps the last face; after 0.3 s without the game's face it fades to the made-up one
    let on = f.good != 0 && now.saturating_sub(f.good) < 300;
    if on != f.on {
        f.on = on;
        f.logs += 1;
        if f.logs <= 20 { crate::log!("faces: skeleton {skel:#x}: the game's face bones are {}", if on { "on, the avatar follows them" } else { "off, made-up eyes and blinking" }); }
    }
    f.mix = if on { (f.mix + dt / 0.25).min(1.0) } else { (f.mix - dt / 0.25).max(0.0) };
    let mix = f.mix;
    let gain = si_gp[0].unwrap_or_else(|| f32::from_bits(NATIVE_FACE_GAIN.load(Relaxed)));
    for i in 0..FACE_N {
        fw.0[i] = c01(f.w[i] * if i < 2 { 1.0 } else { gain }) * mix;
        f.max[i] = f.max[i].max(fw.0[i]);
    }
    let shut = f.w[0].min(f.w[1]) > 0.6;
    if shut && !f.shut { f.blinks += 1; }
    f.shut = shut;
    let blend = |s: &core::sync::atomic::AtomicU32, v: f32| {
        let was = f32::from_bits(s.load(Relaxed));
        s.store((was + (v - was) * mix).to_bits(), Relaxed);
    };
    // A speech-only VRChat avatar may have valid mouth poses but no facial lid targets.
    // Keep its existing spring blink (if present); never apply a partial lid plus that blink.
    if paired_lids {
        blend(&BLINK_W, 0.0);
    } else {
        fw.0[0] = 0.0;
        fw.0[1] = 0.0;
    }
    let eye = f32::from_bits(NATIVE_FACE_GAZE.load(Relaxed));
    blend(&EYE_YAW, (f.gaze[0] * eye).clamp(-13.0, 13.0) * 0.017_453_3);
    blend(&EYE_PITCH, (f.gaze[1] * eye).clamp(-10.0, 10.0) * 0.017_453_3);
    let deg = f32::from_bits(GAME_JAW_DEG.load(Relaxed));
    // A valid lip gap does not require the auxiliary hinge to be readable. Never let an
    // old face sample dominate the existing fallback jaw when the facial bones disappear.
    if f.good != 0 && mix > 0.0 {
        let confidence = speech_fresh(now.saturating_sub(f.good));
        let strength = si_gp[1].unwrap_or_else(|| f32::from_bits(NATIVE_FACE_MOUTH.load(Relaxed)));
        let strength = if strength.is_finite() { strength.clamp(0.0, 3.0) } else { 1.0 };
        let open = (mouth_open(deg, f.gap, f.held) * strength).clamp(0.0, 25.0);
        let (replace, vis) = if has_visemes {
            speech_mix(open, f.gap, f.w[16].max(f.w[17]) / 0.7, f.w[18] + f.w[19], si_gp[2].unwrap_or_else(|| f32::from_bits(NATIVE_VISEME_MIX.load(Relaxed))))
        } else { (0.0, [0.0; 3]) };
        // Expression gains and jaw gain remain separately adjustable. A complete pose is
        // traded against the same share of legacy lip/jaw motion; brows, eyes and cheeks
        // are untouched. Keep the mood input (smile/frown) intact for the appendage solver.
        for i in 16..24 { fw.0[i] *= 1.0 - replace * confidence; }
        for i in 0..3 { fw.0[32+i] = vis[i] * mix * confidence; }
        let was = f32::from_bits(JAW_RAD.load(Relaxed));
        let to = open * (1.0 - replace) * 0.017_453_3;
        JAW_RAD.store((was + (to - was) * (mix * confidence)).to_bits(), Relaxed);
    }
    let t = now.saturating_sub(f.since);
    if t >= 60_000 {
        let m = |i: usize| (f.max[i].max(f.max[i + 1]) * 100.0) as u32;
        crate::log!("faces: skeleton {skel:#x}, last {} s: face read on {} of {} ticks, {} blinks; most: smile {} %, frown {} %, brows up {} / {} %, brows down {} %, squint {} %, pucker {} %, lips up {} %, down {} %",
            t / 1000, f.used, f.ticks, f.blinks, m(12), m(14), m(8), m(10), m(6), m(4), m(18), m(20), m(22));
        (f.since, f.max, f.blinks, f.ticks, f.used) = (now, [0.0; FACE_N], 0, 0, 0);
    }
}
// faces end

/// 12-20: the character being ticked: blink (0 open .. 1 shut) and eye turn (radians), f32 bits.
pub static BLINK_W: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub static EYE_YAW: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub static EYE_PITCH: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// An eye's direction turned by EYE_YAW (towards `side`) and EYE_PITCH (up).
fn eye_dir(d0: [f32; 3], side: [f32; 3]) -> [f32; 3] {
    let y = f32::from_bits(EYE_YAW.load(core::sync::atomic::Ordering::Relaxed)).clamp(-0.5, 0.5);
    let p = f32::from_bits(EYE_PITCH.load(core::sync::atomic::Ordering::Relaxed)).clamp(-0.5, 0.5);
    if y == 0.0 && p == 0.0 {
        return d0;
    }
    let up = spr_cross(d0, side);
    spr_unit(spr_add(d0, spr_add(spr_mul(side, y), spr_mul(up, p)))).unwrap_or(d0)
}

struct EyeFinder {
    skel: usize,
    head: usize,
    bones: Vec<usize>,
    prev: Vec<[f32; 4]>,
    maxa: Vec<f32>,
    motion: Vec<f32>,
    start: u64,
    last: u64,
    samples: u32,
    done: bool,
}
static EYE_FINDERS: viper_rt::sys::Mutex<Vec<EyeFinder>> = viper_rt::sys::Mutex::new(Vec::new());

fn quat_angle(a: [f32; 4], b: [f32; 4]) -> f32 {
    let d = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]).abs().min(1.0);
    2.0 * libm_acos(d) * 57.2958
}

/// Log only: for 40 s, how far each bone under the game's head bone turns from its rest and how
/// much it moves; then the 16 busiest, once per skeleton.
fn eye_finder(skel: usize, view: &crate::facial::SkeletonBufferView, now: u64) {
    let mut g = EYE_FINDERS.lock();
    let k = match g.iter().position(|f| f.skel == skel) {
        Some(k) => k,
        None => {
            if g.len() >= 4 {
                return;
            }
            let Some(head) = skeleton_bone_index(skel, 0x34c5_3e77).map(|h| h as usize) else { return };
            let par = crate::bone_rig::skeleton_parents(skel);
            let mut bones = Vec::new();
            for b in 0..par.len() {
                let (mut x, mut n) = (par[b], 0);
                while let Some(p) = x {
                    if p == head {
                        bones.push(b);
                        break;
                    }
                    n += 1;
                    if n > 16 {
                        break;
                    }
                    x = par.get(p).copied().flatten();
                }
            }
            let nb = bones.len();
            g.push(EyeFinder { skel, head, bones, prev: alloc::vec![[0.0; 4]; nb], maxa: alloc::vec![0.0; nb], motion: alloc::vec![0.0; nb], start: now, last: 0, samples: 0, done: false });
            g.len() - 1
        }
    };
    let f = &mut g[k];
    if f.done || now.saturating_sub(f.last) < 50 {
        return;
    }
    f.last = now;
    for i in 0..f.bones.len() {
        let b = f.bones[i];
        let (Some(slot), Some(bind)) = (view.bone_to_slot(b), view.read_bind_local(b)) else { continue };
        let Some(loc) = view.read_local(slot) else { continue };
        let q = loc.rot;
        if !q.iter().all(|x| x.is_finite()) {
            continue;
        }
        f.maxa[i] = f.maxa[i].max(quat_angle(q, bind.rot));
        if f.samples > 0 {
            f.motion[i] += quat_angle(q, f.prev[i]);
        }
        f.prev[i] = q;
    }
    f.samples += 1;
    if now.saturating_sub(f.start) < 40_000 {
        return;
    }
    f.done = true;
    let secs = (now - f.start) as f32 / 1000.0;
    let pos = crate::bone_rig::bind_object_positions(skel);
    let par = crate::bone_rig::skeleton_parents(skel);
    let hp = pos.get(f.head).copied().flatten().unwrap_or([0.0; 3]);
    let mut ord: Vec<usize> = (0..f.bones.len()).collect();
    ord.sort_by(|&a, &b| f.motion[b].partial_cmp(&f.motion[a]).unwrap_or(core::cmp::Ordering::Equal));
    let mut s = String::new();
    for &i in ord.iter().take(16) {
        let b = f.bones[i];
        let p = pos.get(b).copied().flatten().map(|p| [p[0] - hp[0], p[1] - hp[1], p[2] - hp[2]]).unwrap_or([0.0; 3]);
        s += &alloc::format!(
            " | {b}(p{}) at ({:.3},{:.3},{:.3}) max {:.1} deg, moves {:.1} deg/s",
            par.get(b).copied().flatten().map(|x| x as i64).unwrap_or(-1),
            p[0], p[1], p[2], f.maxa[i], f.motion[i] / secs
        );
    }
    crate::log!("native_mesh: eye finder: skeleton {skel:#x}, head bone {}, {} bones under it, {} samples in {secs:.0} s; busiest:{s}", f.head, f.bones.len(), f.samples);
}

// 12-21: ChatGPT's trace 2 distance probe (log only), from work/trace-eyes3/distance2.rs.
// Snapshot the existing mod's u16 palette, including its length. Never dereference
// retained palette addresses directly. Read only the current process's own data.
fn trace_palette<F:FnOnce(usize,&mut [u8])->bool>(first:usize,n:usize,indices:[usize;2],get:F)->Option<[u16;2]>{
    if !(100..=512).contains(&n) || first&1!=0 || first<0x10002 || indices.iter().any(|&k| k>=n) {return None}
    let start=first.checked_sub(2)?;
    let size=2*(n+1);
    if start.checked_add(size)?>0x0000_8000_0000_0000 {return None}
    let mut buf=[0u8;1026];
    if !get(start,&mut buf[..size]) || u16::from_le_bytes([buf[0],buf[1]]) as usize!=n {return None}
    Some(indices.map(|i|u16::from_le_bytes([buf[2*i+2],buf[2*i+3]])))
}
fn trace_flag<F:FnOnce(usize)->Option<u32>>(a:usize,get:F)->Option<u8>{
    Some(get(a&!3)?.to_le_bytes()[a&3])
}
fn trace_copy(start:usize,buf:&mut [u8])->bool{
    // 12-21: a checked plain copy instead of a kernel read of our own memory.
    if start<0x1_0000 || start.checked_add(buf.len()).map_or(true,|e|e>0x0000_7FFF_FFFF_0000) || !nm_is_readable(start,buf.len()) {return false}
    unsafe{core::ptr::copy_nonoverlapping(start as *const u8,buf.as_mut_ptr(),buf.len())};
    true
}

impl NativePedMeshSwap {
    // Observation only. Keep separate clocks for player and NPC.
    pub fn distance_sample(&self,g:&Game<'_>,ped:&Ped<'_>,npc:bool,now:u64)->Option<String>{
        use core::sync::atomic::{AtomicU64,Ordering::Relaxed};
        static NEXT:[AtomicU64;2]=[AtomicU64::new(0),AtomicU64::new(0)];
        let ix=npc as usize;
        if now<NEXT[ix].load(Relaxed){return None}
        NEXT[ix].store(now+if npc{250}else{1250},Relaxed);
        let hash=ped.entity().model().ok()?.hash();
        let j=hash==0xfbf1dae41545b75d;
        let who=match hash{0x6b13b6b43f959856=>"Lucia",0xfbf1dae41545b75d=>"Jason",_=>return None};
        let pos=ped.position().ok()?;
        let cam=g.rendered_camera();
        let player=g.player().and_then(|p|p.position()).map(|p|(p-pos).length()).unwrap_or(-1.);
        let mut s=alloc::format!("{} npc={} cam={:.2} player={:.2} fov={:.1} hosts={:?}",who,npc,(cam.position-pos).length(),player,cam.fov,self.hosts);
        let sk=ped_skeleton(ped);
        if let Some(v)=unsafe{crate::facial::SkeletonBufferView::from_skeleton(sk)}{
            s.push_str(&alloc::format!(" active={}",v.active_bones()));
            for (name,id) in [("N",glb::bones::SKEL_NECK0),("H",glb::bones::SKEL_HEAD),("hair",0x89ea2ed6)] {
                let obs=(||{
                    let b=skeleton_bone_index(sk,id)? as usize;
                    let slot=v.bone_to_slot(b)?;
                    let o=v.read_object(slot)?;
                    let p=v.read_object(v.bone_to_slot(v.parent_index(b)?)?)?;
                    let c=crate::facial::TransformV::compose(p,v.read_local(slot)?);
                    let mut e=0.;let mut dot=0.;
                    for i in 0..3 {e+=(o.trans[i]-c.trans[i])*(o.trans[i]-c.trans[i]);}
                    for i in 0..4 {dot+=o.rot[i]*c.rot[i];}
                    Some(alloc::format!(" {name}={b}/{slot}({:.3},{:.3},{:.3}) err={:.4}/{:.5}",o.trans[0],o.trans[1],o.trans[2],glb::sqrt_f32(e),1.-dot.abs()))
                })();
                if let Some(t)=obs{s.push_str(&t)}else{s.push_str(&alloc::format!(" {name}=?"))}
            }
        }
        let ix=if j{[25,185]}else{[26,98]};
        let mut maps=0;
        for (addr,w) in self.exact_keep.0.iter().filter(|(_,w)|w.len()>ix[1]).take(6) {
            maps+=1;
            let got=trace_palette(*addr,w.len(),ix,trace_copy);
            s.push_str(&alloc::format!(" m{}@{:x}",w.len(),addr));
            if let Some(values)=got{
                for (i,v) in ix.into_iter().zip(values){
                    s.push_str(&alloc::format!(" map{}[{i}]={v}/{}",w.len(),w[i]));
                }
            }else{s.push_str(" unavailable");}
        }
        if maps==0{s.push_str(" maps=none");}
        Some(s)
    }
    pub fn distance_lists(&self)->String{
        let mut s=String::new();
        for (k,b) in self.comp_guard.backups.iter().enumerate(){
            let r=b.render_data;
            if !plausible(r){continue}
            let Some(cc)=rd_chk::<u32>(r+nm::RD_COMP_COUNT) else{continue};
            let live=rd_chk::<usize>(r+nm::RD_COMP_ENTRIES).unwrap_or(0);
            let src=rd_chk::<usize>(r+0x30).unwrap_or(0);
            let mask=rd_chk::<[u32;2]>(r+nm::RD_HIDDEN_MASK);
            s.push_str(&alloc::format!(" rd{k}={r:x} low={:?}",rd_chk::<i32>(r+nm::RD_LOW_LOD_COUNT)));
            for &i in &self.hosts{
                if i>=cc as usize || i>=64 || !plausible(live){continue}
                let e=live+i*nm::COMP_ENTRY_STRIDE;
                let f=trace_flag(e+nm::COMP_FLAGS,rd_chk::<u32>);
                let h=mask.map(|m|(m[i>>5]>>(i&31))&1);
                s.push_str(&alloc::format!(" [{i}]f{:?}h{:?}",f,h));
                for (tag,a) in [("L",e),("S",src.wrapping_add(i*0x50))]{
                    if tag=="S" && (!plausible(src)||src==live||rd_chk::<u32>(r+0x28)!=Some(cc)){continue}
                    let old=self.saved_lods.iter().find(|l|l.entry_addr==a);
                    let private=old.and_then(|l|l.private);
                    s.push_str(tag);
                    let hd_sg=rd_chk::<usize>(a+nm::COMP_SG_HD).unwrap_or(0);
                    for (d,m) in [(nm::COMP_DRW_HD,nm::COMP_SG_HD),(nm::COMP_DRW_MID,nm::COMP_SG_MID),(nm::COMP_DRW_LOW,nm::COMP_SG_LOW)]{
                        let ptr=rd_chk::<usize>(a+d).unwrap_or(0);
                        let sg=rd_chk::<usize>(a+m).unwrap_or(0);
                        s.push(if ptr==0{'-'}else if private.is_some_and(|(_,dst)|dst==ptr){'P'}else if old.is_some_and(|l|l.orig_drw_mid==ptr||l.orig_drw_low==ptr||l.private.is_some_and(|(orig,_)|orig==ptr)){'O'}else{'?'});
                        s.push(if sg==0{'-'}else if sg==hd_sg{'h'}else{'d'});
                    }
                }
            }
        }
        s
    }
}


/// 12-21 (toml native_far_safe, default on): head and arm joints use slots that name the same bone
/// in the near and far bone lists.
pub static NATIVE_FAR_SAFE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// Original far lists by their near list, for installs that find our own mesh in the far slot.
static FAR_LISTS: viper_rt::sys::Mutex<Vec<(Vec<u32>, Vec<u32>)>> = viper_rt::sys::Mutex::new(Vec::new());

/// The original MID model's bone ids for an outfit entry (read only).
fn far_list(entry: usize, near: &[u32], joints: &[u32]) -> Option<Vec<u32>> {
    let far = rd_chk::<usize>(entry + nm::COMP_DRW_MID).filter(|p| plausible(*p)).and_then(drawable_model0).map(model_palette).unwrap_or_default();
    // A list naming one of our joints that the near list lacks is our own mesh's.
    let ours = far.iter().any(|x| joints.contains(x) && !near.contains(x));
    let mut known = FAR_LISTS.lock();
    if !far.is_empty() && !ours {
        if !known.iter().any(|x| x.0 == near && x.1 == far) {
            known.retain(|x| x.0 != near);
            known.push((near.to_vec(), far.clone()));
        }
        let n = (0..near.len()).filter(|&k| far.get(k) != Some(&near[k])).count();
        crate::log!("native_mesh: far bone list: {} ids vs {} near, {n} slot(s) differ (native_far_safe)", far.len(), near.len());
        return Some(far);
    }
    let got = known.iter().find(|x| x.0 == near).map(|x| x.1.clone());
    crate::log!("native_mesh: the far slot holds {}; {} (native_far_safe)", if ours { "our own mesh" } else { "no bone list" }, if got.is_some() { "using the list seen before" } else { "slots left as they are" });
    got
}

// waist begin
/// The strongest spine joint of a triangle, if one of its points follows the spine by more than 2 %.
fn waist_joint(p: [([f32; 4], [u16; 4]); 3], names: &[String]) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (w, j) in p {
        for k in 0..4 {
            let j = j[k] as usize;
            if w[k] > 0.02 && best.is_none_or(|b| w[k] > b.1) && names.get(j).is_some_and(|n| n.len() > 5 && n.as_bytes()[..5].eq_ignore_ascii_case(b"spine")) {
                best = Some((j, w[k]));
            }
        }
    }
    best.map(|b| b.0)
}
// waist end

// twist begin
pub static NATIVE_TWIST: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// The model's joints along the forearms: (joint, forearm, hand, from, to), the last two as parts of the way from elbow to wrist.
fn roll_joints(asset: &GlbAsset, nj: usize) -> Vec<(usize, usize, usize, f32, f32)> {
    let at = |n: &str| asset.joint_names.iter().take(nj).position(|x| x.eq_ignore_ascii_case(n));
    let mut out = Vec::new();
    for (side, f, h) in [("L_ForearmRoll", "L_Forearm", "L_Hand"), ("R_ForearmRoll", "R_Forearm", "R_Hand")] {
        let (Some(f), Some(h)) = (at(f), at(h)) else { continue };
        for (end, lo, hi) in [("A", 0.50f32, 0.66f32), ("B", 0.78, 0.92)] {
            if let Some(r) = at(&alloc::format!("{side}{end}")) {
                out.push((r, f, h, lo, hi));
            }
        }
    }
    out
}

/// The slot of the game's own bone that turns with the hand: child of the forearm, within 3 mm of the line to the hand, between `span` of the way.
/// None when there is no such bone, more than one, its slot was re-pointed, or a joint of ours is on it already.
fn roll_slot(orig: &[u32], pal: &[u32], used: &[u16], parents: &[Option<usize>], binds: &[Option<[f32; 3]>], ends: [Option<usize>; 2], span: [f32; 2], index: impl Fn(u32) -> Option<usize>) -> Option<(usize, f32)> {
    let fore = ends[0]?;
    let (a, b) = (binds.get(fore).copied().flatten()?, binds.get(ends[1]?).copied().flatten()?);
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let l2 = u[0] * u[0] + u[1] * u[1] + u[2] * u[2];
    if !(0.01..0.25).contains(&l2) {
        return None;
    }
    let mut hit: Option<(usize, f32)> = None;
    for (k, &id) in orig.iter().enumerate() {
        if pal.get(k) != Some(&id) || used.contains(&(k as u16)) {
            continue;
        }
        let Some(i) = index(id) else { continue };
        if parents.get(i).copied().flatten() != Some(fore) {
            continue;
        }
        let Some(p) = binds.get(i).copied().flatten() else { continue };
        let d = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
        let t = (d[0] * u[0] + d[1] * u[1] + d[2] * u[2]) / l2;
        let off = [d[0] - t * u[0], d[1] - t * u[1], d[2] - t * u[2]];
        if t < span[0] || t > span[1] || off[0] * off[0] + off[1] * off[1] + off[2] * off[2] > 9e-6 {
            continue;
        }
        if hit.is_some() {
            return None;
        }
        hit = Some((k, t));
    }
    hit
}
/// The far copy's slot for the turning bone that near slot `k` holds: the same slot, or the one the far list has that bone in. None: the forearm's.
fn far_roll(k: usize, orig: &[u32], pal: &[u32], far: &[u32]) -> Option<usize> {
    let bone = *orig.get(k)?;
    let free = |q: usize| pal.get(q) == orig.get(q);
    if far.get(k) == Some(&bone) && free(k) {
        return Some(k);
    }
    (0..far.len().min(orig.len())).find(|&q| far[q] == bone && free(q))
}
#[cfg(test)]
mod far_roll_tests {
    #[test]
    fn the_far_copy_turns_on_the_same_bone_or_not_at_all() {
        let near = [10u32, 11, 12, 13, 14];
        assert_eq!(super::far_roll(2, &near, &near, &[10, 11, 12, 13]), Some(2));
        assert_eq!(super::far_roll(3, &near, &near, &[10, 11, 13, 14]), Some(2));
        assert_eq!(super::far_roll(4, &near, &near, &[10, 11, 12, 13]), None);
        assert_eq!(super::far_roll(2, &near, &[10, 11, 99, 13, 14], &near), None);
        assert_eq!(super::far_roll(2, &near, &near, &[]), None);
    }
}
// twist end

/// 12-28: helper bones on the pelvis that keep their size however far the legs bend (bone, its parent): Lucia's and Jason's.
const HIPS_STEADY: [(usize, usize); 2] = [(79, 75), (81, 77)];

/// The slot of this part that is to carry the hips: one whose bone rests on the pelvis and that nothing else of ours uses. A steady
/// helper first, if the part's far list names the same bone there; otherwise the slot they have now.
fn hips_slot(old: usize, orig: &[u32], pal: &[u32], far: &[u32], busy: &[usize], pelvis: u32, parents: &[Option<usize>],
    bone: &dyn Fn(usize) -> Option<usize>, spot: &dyn Fn(usize) -> bool) -> Option<usize> {
    if pal.contains(&pelvis) {
        return None;
    }
    let free = |k: usize| pal[k] == orig[k] && !busy.contains(&k) && spot(k);
    // (a far list that names the pelvis is our own mesh's and says nothing)
    let same_far = |k: usize| far.is_empty() || far.contains(&pelvis) || far.get(k) == Some(&orig[k]);
    let steady = |k: usize| bone(k).is_some_and(|b| HIPS_STEADY.iter().any(|&(x, p)| x == b && parents.get(b).copied().flatten() == Some(p)));
    (0..orig.len()).find(|&k| free(k) && steady(k) && same_far(k)).or_else(|| free(old).then_some(old))
}

/// 12-28: Jason's helper bone that rests on the chest joint and keeps its size (bone, its parent, a child of SKEL_Spine3).
const CHEST_STEADY: (usize, usize) = (497, 482);

/// The slot that carries the chest on the far copy, if it isn't the one in use: that helper's, when both lists name it there.
fn chest_slot(old: usize, orig: &[u32], far: &[u32], t: usize, parents: &[Option<usize>], bone: &dyn Fn(usize) -> Option<usize>, spot: &dyn Fn(usize) -> bool) -> Option<usize> {
    let up = |x: usize| parents.get(x).copied().flatten();
    if old >= orig.len() || up(CHEST_STEADY.0) != Some(CHEST_STEADY.1) || up(CHEST_STEADY.1) != Some(t) {
        return None;
    }
    (0..orig.len()).find(|&q| bone(q) == Some(CHEST_STEADY.0) && far.get(q) == Some(&orig[q]) && spot(q)).filter(|&q| q != old)
}

/// The near copy's part of it: everything on slot `old` goes to `new`, and both slots carry their own bones again.
fn chest_near(map: &mut [u16], pal: &mut [u32], orig: &[u32], old: usize, new: usize) {
    map.iter_mut().filter(|m| **m as usize == old).for_each(|m| *m = new as u16);
    pal[old] = orig[old];
    pal[new] = orig[new];
}

/// 12-28: bones of Lucia that are known to stay with their joint (joint, bone, its parent, how far it rests from the joint in
/// metres). Ahead of anything `far_safe_score` finds.
const FAR_STEADY: [(&str, usize, usize, f32); 3] = [("R_UpperArm", 416, 415, 0.2666), ("R_Hand", 356, 342, 0.0188), ("L_Hand", 145, 117, 0.0251)];
fn far_steady(joint: &str, parents: &[Option<usize>], b: usize, t: usize, d: f32) -> Option<f32> {
    let up = |x: usize| parents.get(x).copied().flatten();
    FAR_STEADY.iter().any(|&(j, bone, parent, rest)| {
        j.eq_ignore_ascii_case(joint) && bone == b && up(b) == Some(parent) && (parent == t || up(parent) == Some(t)) && (d - rest).abs() < 0.01
    }).then_some(-1.0)
}

/// How well bone `b` stands in for joint bone `t` (lower is better), or None. Only childless bones
/// (fingers and twist chains have children). Arms: up to two levels below the joint, <= 15 cm and
/// <= 6 deg. Head: also a bone hanging on the two neck bones below it, <= 25 deg.
fn far_safe_score(parents: &[Option<usize>], b: usize, t: usize, head: bool, d: f32, a: f32) -> Option<f32> {
    if parents.iter().any(|p| *p == Some(b)) || d > 0.15 || a > if head { 25.0 } else { 6.0 } {
        return None;
    }
    let up = |x: usize| parents.get(x).copied().flatten();
    let (p1, p2) = (up(b), up(b).and_then(up));
    let level = if p1 == Some(t) { 1.0 } else if p2 == Some(t) { 2.0 } else {
        let n1 = up(t);
        let n2 = n1.and_then(up);
        if head && p1.is_some() && (p1 == n1 || p1 == n2) { 3.0 } else { return None }
    };
    Some(d + a * 0.003 + level * 0.002)
}


/// 12-21: what SpecTexture2 gets on shaders with a DiffuseTex (toml native_spec2): 0 our colour (the
/// old behaviour), 1 our surface map, 2 black.
pub static NATIVE_SPEC2: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);
/// 12-21: BloodFlowMask gets a black texture instead of the character's own (toml native_skin_mask).
pub static NATIVE_SKIN_MASK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
const HASH_BLOOD_FLOW: u32 = 0x0814_A7FC;
/// The shared black texture and how many ticks it has been waited for.
static BLACK_TEX: viper_rt::sys::Mutex<(Option<RuntimeTexture>, u32)> = viper_rt::sys::Mutex::new((None, 0));

/// The black texture: `Err` while it uploads, `Ok(None)` when it can't be had (the slot is then left
/// as it was, so a failed upload never holds the avatar back).
fn black_texture(g: &Game<'_>) -> Result<Option<usize>, ()> {
    let mut st = BLACK_TEX.lock();
    if st.0.is_none() {
        st.0 = g.create_texture("viper_mask_black", 4, 4, &[0u8, 0, 0, 255].repeat(16)).ok();
        st.1 = 0;
    }
    let Some(t) = st.0 else { return Ok(None) };
    if t.is_ready(g) {
        return Ok(resolve_runtime_texture_ptr(g, t));
    }
    st.1 += 1;
    if st.1 > 120 { Ok(None) } else { Err(()) }
}

/// Whether any shader in the group has texture variable `hash`.
fn group_has_texture(sg: usize, hash: u32) -> bool {
    watch_group_shaders(sg).into_iter().any(|sh| {
        plausible(sh) && shader_readable(sh) && shader_var_slot(sh, hash, VAR_TYPE_TEXTURE).is_some()
    })
}


/// 12-21 (toml native_uv_mode, F4 steps through it): which extra UV sets are parked, see uvsets_mesh.py.
pub static NATIVE_UV_MODE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);

fn uv_parked(mode: u32, ch: usize) -> bool {
    match mode {
        1 | 5 => (29..=31).contains(&ch),
        2 => ch == 29,
        3 => ch == 30,
        4 => ch == 31,
        _ => false,
    }
}

/// A small patch near the corner instead of one point: a UV that never changes has no direction, and
/// a shader that derives one from it could divide by zero.
fn park_uv(u: [f32; 2]) -> [f32; 2] {
    u.map(|c| 0.002 + 0.02 * if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 })
}

/// Log only: ranges and first values of the original vertex colours (24-26) and UV sets (28-31).
fn log_original_sets(idx: usize, t: &SoaTemplate, vb: usize, count: usize) {
    let nv = count.min(4000);
    if nv == 0 {
        return;
    }
    let scale = f32::from_bits(t.header_u32[31]);
    let read = |ch: usize| -> Option<Vec<[u8; 4]>> {
        if t.attr_mask & (1u64 << ch) == 0 || t.strides[ch] != 4 {
            return None;
        }
        let at = vb + t.old_offsets[ch] as usize;
        nm_is_readable(at, nv * 4).then(|| (0..nv).map(|k| unsafe { rd::<[u8; 4]>(at + k * 4) }).collect())
    };
    let base = read(28);
    let mut line = alloc::format!("native_mesh: comp[{idx}] original sets over {nv} verts, uv scale {scale}:");
    for ch in [24usize, 25, 26] {
        if let Some(v) = read(ch) {
            let (mut lo, mut hi) = ([255u8; 4], [0u8; 4]);
            for c in &v {
                for a in 0..4 {
                    lo[a] = lo[a].min(c[a]);
                    hi[a] = hi[a].max(c[a]);
                }
            }
            line += &alloc::format!(" | col{ch} {lo:?}..{hi:?}");
        }
    }
    for ch in 28..=31usize {
        if let Some(v) = read(ch) {
            let uv = |c: &[u8; 4]| [i16::from_le_bytes([c[0], c[1]]), i16::from_le_bytes([c[2], c[3]])].map(|x| x as f32 / 32767.0 * scale);
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for c in &v {
                let u = uv(c);
                for a in 0..2 {
                    lo[a] = lo[a].min(u[a]);
                    hi[a] = hi[a].max(u[a]);
                }
            }
            let same = base.as_ref().map_or(0, |b| b.iter().zip(&v).filter(|(x, y)| x == y).count());
            line += &alloc::format!(" | uv{ch} {lo:.3?}..{hi:.3?} same as uv28: {same} first {:.3?} {:.3?}", uv(&v[0]), uv(&v[nv / 2]));
        }
    }
    crate::log!("{line}");
}


/// 12-21 (toml native_vcol_mode, F3 steps through it): the first vertex colour, see vcolor_mesh.py.
pub static NATIVE_VCOL_MODE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);

fn skin_vertex_colour(mode: u32) -> [u8; 4] {
    match mode {
        1 => [64, 64, 16, 255],
        2 => [255, 255, 16, 255],
        3 => [64, 64, 255, 255],
        _ => [255, 255, 255, 255],
    }
}


/// 12-21: the live skin test picked with F3 (0 = normal), see livetest_mesh.py.
pub static LIVE_TEST: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub const LIVE_TESTS: u32 = 3;
const HASH_CAVITY: u32 = 0x12F4_EBEB;
/// Toml native_cavity_map (default on), and whether the avatar being loaded gets the map.
pub static NATIVE_CAVITY_MAP: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static CAVITY_NEXT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static CAVITY_TEX: viper_rt::sys::Mutex<(Option<RuntimeTexture>, u32)> = viper_rt::sys::Mutex::new((None, 0));

/// Muspo's cavity map: white in the bottom right quarter of the atlas, black elsewhere. 512 wide, so
/// the soft edge stays inside the tiles' 4 px padding. `Err` while it uploads, `Ok(None)` when it
/// can't be had (the slot then stays as it was).
fn cavity_texture(g: &Game<'_>) -> Result<Option<usize>, ()> {
    const N: usize = 512;
    let mut st = CAVITY_TEX.lock();
    if st.0.is_none() {
        let mut px = [0u8, 0, 0, 255].repeat(N * N);
        for y in N / 2..N {
            px[(y * N + N / 2) * 4..(y + 1) * N * 4].fill(255);
        }
        st.0 = g.create_texture("viper_cavity_muspo", N as u32, N as u32, &px).ok();
        st.1 = 0;
    }
    let Some(t) = st.0 else { return Ok(None) };
    if t.is_ready(g) {
        return Ok(resolve_runtime_texture_ptr(g, t));
    }
    st.1 += 1;
    if st.1 > 120 { Ok(None) } else { Err(()) }
}

#[derive(Clone, Copy)]
#[allow(dead_code)]
enum LiveTex { Black, White, Matte, Flat }

fn live_slots(test: u32) -> &'static [(u32, LiveTex)] {
    use LiveTex::*;
    match test {
        1 => &[(HASH_CAVITY, White)],
        2 => &[(HASH_CAVITY, Black)],
        _ => &[],
    }
}

pub fn live_name(test: u32) -> &'static str {
    match test {
        0 => "normal (fur fix on)",
        1 => "old look, grain everywhere",
        _ => "grain off everywhere",
    }
}

/// 4x4 textures for the live test: 0 black, 1 white, 2 matte (roughness and occlusion full).
/// `None` while one uploads or when it can't be had. Kept for the whole session.
static LIVE_TEX: viper_rt::sys::Mutex<[Option<RuntimeTexture>; 3]> = viper_rt::sys::Mutex::new([None, None, None]);

fn live_texture(g: &Game<'_>, k: usize) -> Option<usize> {
    let mut st = LIVE_TEX.lock();
    if st[k].is_none() {
        let (name, px) = [("viper_live_black", [0u8, 0, 0, 255]), ("viper_live_white", [255; 4]), ("viper_live_matte", [0, 255, 255, 255])][k];
        st[k] = g.create_texture(name, 4, 4, &px.repeat(16)).ok();
    }
    let t = st[k]?;
    t.is_ready(g).then(|| resolve_runtime_texture_ptr(g, t)).flatten()
}


// ---------------------------------------------------------------------------------------------
// Real glow (12-21, key F3). See work/regular/glow12_mesh.py.
// ---------------------------------------------------------------------------------------------
/// The glow step picked with F3 (0 = off), and the emission map of the avatar being loaded.
pub static GLOW_TEST: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// 12-24 (toml native_dds, default on): `<stem>.dds`, `_n.dds`, `_s.dds`, `_e.dds` instead of the `.tex` files.
pub static NATIVE_DDS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
/// The game gave up on one: the `.tex` files for the rest of the session.
static DDS_BROKEN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static DDS_FAILS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// The finished pictures of the next install: colour, bumps, shine.
pub static DDS_NEXT: viper_rt::sys::Mutex<[Option<String>; 3]> = viper_rt::sys::Mutex::new([None, None, None]);

fn dds_take(k: usize) -> Option<String> {
    DDS_NEXT.lock()[k].take()
}

fn dds_at(path: String) -> Option<String> {
    use core::sync::atomic::Ordering::Relaxed;
    if !NATIVE_DDS.load(Relaxed) || DDS_BROKEN.load(Relaxed) {
        return None;
    }
    let f = crate::textures::dds_file(&path)?;
    crate::log!("dds: {}x{}, {} copies, {}, {} bytes from {path}", f.width, f.height, f.levels, if f.bc5 { "BC5" } else { "BC7" }, f.len);
    Some(path)
}

/// Looks for the finished pictures of the model `stem` (its path without `.glb`; empty: none) and puts them in [`DDS_NEXT`].
/// Whether there is a colour picture; without one the others are not used either.
pub fn dds_prepare(stem: &str) -> bool {
    let mut next = [None, None, None];
    if !stem.is_empty() {
        next[0] = dds_at(alloc::format!("{stem}.dds"));
        if next[0].is_some() {
            next[1] = dds_at(alloc::format!("{stem}_n.dds"));
            next[2] = dds_at(alloc::format!("{stem}_s.dds"));
        }
    }
    let found = next[0].is_some();
    *DDS_NEXT.lock() = next;
    found
}

/// A picture from a `.tex` file, as the install makes it.
fn tex_from_file(g: &Game<'_>, name: &str, path: &str, colour: bool) -> Option<RuntimeTexture> {
    let wide: Vec<u16> = path.encode_utf16().collect();
    let mut b = viper_rt::sys::read_file(&viper_rt::sys::WidePath::join(&[&wide], ""), 4096 * 4096 * 4 + 8)?;
    let (w, h) = (u32::from_le_bytes(b.get(0..4)?.try_into().ok()?), u32::from_le_bytes(b.get(4..8)?.try_into().ok()?));
    if w == 0 || h == 0 || w > 4096 || h > 4096 || b.len() != 8 + w as usize * h as usize * 4 {
        return None;
    }
    if colour && NATIVE_LINEAR_TEX.load(core::sync::atomic::Ordering::Relaxed) {
        for c in b[8..].chunks_exact_mut(4) {
            for x in &mut c[..3] {
                *x = SRGB_TO_LINEAR[*x as usize];
            }
        }
    }
    g.create_texture(name, w, h, &b[8..]).ok()
}

pub static GLOW_NEXT: viper_rt::sys::Mutex<String> = viper_rt::sys::Mutex::new(String::new());
/// (name, which of the two look-alike templates, strength, all-white map, white paint)
const GLOW_STEPS: [(&str, usize, f32, bool, bool); 6] = [
    ("very soft (5)", 0, 5.0, false, false),
    ("soft (25)", 0, 25.0, false, false),
    ("between (50)", 0, 50.0, false, false),
    ("medium (100)", 0, 100.0, false, false),
    ("bright (400)", 0, 400.0, false, false),
    ("very bright (1500)", 0, 1500.0, false, false),
];
/// The toml's level last seen: F3 stays in charge until the toml value itself changes.
static GLOW_TOML: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub fn glow_from_toml(level: u32) {
    let level = level.min(GLOW_STEPS.len() as u32);
    if GLOW_TOML.swap(level, core::sync::atomic::Ordering::Relaxed) != level {
        GLOW_TEST.store(level, core::sync::atomic::Ordering::Relaxed);
        crate::log!("glow: level {level} ({}) from the toml (native_glow)", glow_name(level));
    }
}
pub const GLOW_TESTS: u32 = GLOW_STEPS.len() as u32 + 1;
pub fn glow_name(k: u32) -> &'static str {
    if k == 0 { "off" } else { GLOW_STEPS.get(k as usize - 1).map_or("?", |s| s.0) }
}

const GL_EMISSIVE_TEX: u32 = 0xad65aba5;
const GL_SPEC2: u32 = 0x0149d3c3;
const GL_DIFFUSE: u32 = 0xc8e8c282;
/// Start of the game's texture descriptors, as the builder at GL_BUILD_RVA reads it.
const GL_HEAP_RVA: u32 = 0x0A94_3AA8;
const GL_WIN: usize = 64 << 20;
/// How far the search goes when there is nothing within GL_WIN.
const GL_FAR: usize = 256 << 20;
const GL_CHUNK: usize = 256 << 10;
const GL_TRIES: u32 = 4096;
const GL_BUDGET_US: u64 = 2000;
const GL_CB: usize = 0x120;
const GL_BLOCK: usize = 0x168;
const GL_BUILD_RVA: u32 = 0x04F9_66A0;
const GL_BUILD_SIG: [u8; 16] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x38];
const GL_ALLOC_RVA: u32 = 0x04F9_7130;
const GL_ALLOC_SIG: [u8; 6] = [0xba, 0x10, 0x00, 0x00, 0x00, 0xe9];
const GL_FLAG_RVA: u32 = 0x0760_E1E0;
/// Offsets that must be right before anything is built: (name, type, offset).
const GL_CHECK: [(u32, u32, u32); 6] = [
    (0x5eebed48, 9, 12), (0x605d899e, 9, 16), (0x7ab0fd74, 0xb, 20),
    (0xaee83fa0, 0xa, 40), (0x5fcb8723, 0xb, 64), (0x6022028b, 0xc, 240),
];
/// The game's own constants (LED collar); everything not listed is 0. Strength (offset 12) is ours.
const GL_CONSTS: [(usize, f32); 27] = [
    (0, 0.2), (16, -1.0), (20, 1.0), (24, 1.0), (28, 1.0), (40, 1.0), (60, 0.0),
    (64, 1.0), (68, 1.0), (72, 1.0), (80, 1.0), (96, 1.0), (100, 1.0), (104, 1.0),
    (112, 0.05), (140, 1.0), (156, 1.0), (164, 1.0), (168, 1.0), (176, 0.15), (192, 0.1), (196, 2.0),
    (208, 1.0), (220, 1.0), (248, 24.0), (252, 24.0), (256, -1.0),
];
const GL_WORDS: [(usize, u32); 3] = [(260, 0xBF80_0000), (272, 0xE4E4_E4E4), (276, 0xFFAA_5500)];

/// The templates found so far (they stay put for the session) and the textures: emission maps by
/// path, and the game's plain SpecTexture2 value (0,0,127). Kept for the whole session.
static GLOW_TPLS: viper_rt::sys::Mutex<Vec<usize>> = viper_rt::sys::Mutex::new(Vec::new());
static GLOW_TEX: viper_rt::sys::Mutex<Vec<(String, RuntimeTexture)>> = viper_rt::sys::Mutex::new(Vec::new());

/// Our glowing materials and the shader template of the skin each one replaced.
static GLOW_SRC: viper_rt::sys::Mutex<Vec<(usize, usize)>> = viper_rt::sys::Mutex::new(Vec::new());

/// The template material `sh` stands for: its own, or for a glowing one of ours that of the skin under it.
fn glow_true_template(sh: usize, tpl: usize) -> usize {
    if !GLOW_TPLS.lock().contains(&tpl) {
        return tpl;
    }
    GLOW_SRC.lock().iter().rev().find(|s| s.0 == sh).map_or(tpl, |s| s.1)
}

struct GlowMat {
    /// A medium or low detail material: drawn at a distance.
    far: bool,
    slot: usize,
    old: usize,
    new: [usize; GLOW_STEPS.len()],
}

struct Glow {
    stage: u8,
    img: (usize, usize),
    wins: Vec<(usize, usize)>,
    wi: usize,
    pos: usize,
    mats: Vec<GlowMat>,
    /// The material groups `mats` belongs to.
    sgs: Vec<usize>,
    /// Materials of earlier outfits, in case the game goes back to one that still wears ours.
    past: Vec<GlowMat>,
    shown: u32,
    seen: u32,
    /// How often the search for the glow shader came back empty.
    retry: u32,
    /// Entries already judged not to be the glow shader, in this search.
    no: alloc::collections::BTreeSet<usize>,
    /// Ticks, time and longest tick of this search (us).
    cost: (u32, u64, u64),
    /// Ray tracing list: ticks it was not as expected, and how often our group was put on it.
    list: (u32, u32),
}

/// 12-23 (toml native_glow_list, default on): the glow's group goes on the character's ray tracing list.
pub static NATIVE_GLOW_LIST: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
// glow-list begin
/// u32 how many shaders there are, then a pointer at +4 (their 48-byte records, group number at +4), then at +0x10 how many groups.
const GL_EFFECTS_RVA: u32 = 0x0842_0A44;
const GL_GROUPS_RVA: u32 = 0x0842_0A54;
/// The shader's number in its template, and the list in the draw handler: pointer, u32 words, u32 bits.
const GL_TPL_EFFECT: usize = 0xD14;
const GL_DH_LIST: usize = 0x8E8;

/// The ray tracing group a material belongs to (the game's 0x52ED320). None when it has none.
fn glow_group(mat: usize) -> Option<u32> {
    let k = rd_chk::<u16>(rd_chk::<usize>(mat + nm::SHADER_TEMPLATE)? + GL_TPL_EFFECT)? as u32;
    let n = rd_chk::<u32>(game_addr(GL_EFFECTS_RVA))?;
    let recs = rd_chk::<usize>(game_addr(GL_EFFECTS_RVA) + 4)?;
    if k >= n || n > 0x1000 {
        return None;
    }
    rd_chk::<u32>(recs + k as usize * 48 + 4).filter(|&g| g < rd_chk::<u32>(game_addr(GL_GROUPS_RVA)).unwrap_or(0).min(0x3FF))
}

/// Start and length (u32 words) of a character's list. None unless its size is exactly what the game makes.
fn glow_list_of(dh: usize) -> Option<(usize, usize)> {
    let groups = rd_chk::<u32>(game_addr(GL_GROUPS_RVA)).filter(|&g| g > 0 && g < 0x400)?;
    let list = rd_chk::<usize>(dh + GL_DH_LIST)?;
    let words = rd_chk::<u32>(dh + GL_DH_LIST + 8)?;
    let bits = rd_chk::<u32>(dh + GL_DH_LIST + 12)?;
    (bits == (groups + 31) & !31 && words == bits / 32 && plausible(list)).then_some((list, words as usize))
}

/// The groups of `mats` that are not marked yet. None when the list isn't as expected or no group of `skins` is marked: then the
/// game is busy with it, or this isn't the list we think it is.
fn glow_unmarked(dh: usize, skins: &[usize], mats: &[usize]) -> Option<(usize, Vec<u32>)> {
    let (list, words) = glow_list_of(dh)?;
    let on = |g: u32| (g as usize) < words * 32 && rd_chk::<u32>(list + g as usize / 32 * 4).is_some_and(|w| w >> (g % 32) & 1 == 1);
    if !skins.iter().any(|&m| glow_group(m).is_some_and(on)) {
        return None;
    }
    let mut miss: Vec<u32> = mats.iter().filter_map(|&m| glow_group(m)).filter(|&g| !on(g)).collect();
    miss.sort_unstable();
    miss.dedup();
    Some((list, miss))
}

/// 12-26 (toml native_glow_guard, default on): marks only for materials of ours that the outfit wears now.
pub static NATIVE_GLOW_GUARD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// The materials of `made` (place on the outfit, ours) that are still in their place. None at all when the glow was built for another outfit
/// (`built_for`) than the one worn now (`worn`): the game may have freed those materials, and the places too.
fn glow_worn(built_for: &[usize], worn: &[usize], made: &[(usize, usize)]) -> Vec<usize> {
    if built_for.is_empty() || built_for != worn {
        return Vec::new();
    }
    made.iter().filter(|x| x.1 != 0 && rd_chk::<usize>(x.0) == Some(x.1)).map(|x| x.1).collect()
}
// glow-list end

/// 12-24 (toml native_glow_rays, 0 to 1): the share of the glow's strength that ray tracing gets,
/// of at most 50: a brighter level (F3) must not bring the grain back.
pub static NATIVE_GLOW_RAYS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0x3CF5_C28F); // 0.03
// ray-dim begin
use core::sync::atomic::{AtomicU32 as RdU32, AtomicUsize as RdUsize, Ordering::{Acquire as RdAcq, Relaxed as RdRel, Release as RdOut}};
/// The game's function that writes a mesh part's record for ray tracing, and where the one for characters calls it.
const RD_REC_RVA: u32 = 0x04EE_0570;
const RD_SITES: [u32; 3] = [0x0326_7908, 0x0029_2CF1, 0x0029_2DC9];
const RD_MAX: usize = 512;
/// (our glowing material, its dimmer copy). Neither is ever freed.
static RD_MAP: [[RdUsize; 2]; RD_MAX] = [const { [const { RdUsize::new(0) }; 2] }; RD_MAX];
static RD_MADE: RdUsize = RdUsize::new(0);
/// The shader templates our glowing materials have: everything else is let through at once.
static RD_TPLS: [RdUsize; 4] = [const { RdUsize::new(0) }; 4];
static RD_ORIG: RdUsize = RdUsize::new(0);
static RD_USED: RdU32 = RdU32::new(0);
/// 0 = not tried yet, 1 = the calls go through us, 2 = refused.
static RD_STATE: RdU32 = RdU32::new(0);

type RdRecord = unsafe extern "C" fn(*mut usize, usize, u32, u32, usize, usize) -> usize;

/// The dimmer copy of `mat`, 0 when it has none. `mat` is a live material of the game, or 0.
unsafe fn rd_twin(mat: usize) -> usize {
    let n = RD_MADE.load(RdAcq).min(RD_MAX);
    if mat == 0 || n == 0 {
        return 0;
    }
    let tpl = unsafe { *(mat as *const usize) };
    if tpl == 0 || !RD_TPLS.iter().any(|t| t.load(RdRel) == tpl) {
        return 0;
    }
    RD_MAP[..n].iter().find(|p| p[0].load(RdAcq) == mat).map_or(0, |p| p[1].load(RdRel))
}

/// Stands in for the game's function. Runs on the game's drawing threads: no locks, no log, nothing allocated.
unsafe extern "C" fn rd_record(ctx: *mut usize, out: usize, a: u32, b: u32, c: usize, d: usize) -> usize {
    let f: RdRecord = unsafe { core::mem::transmute(RD_ORIG.load(RdRel)) };
    let mat = if ctx.is_null() { 0 } else { unsafe { core::ptr::read_volatile(ctx) } };
    let twin = unsafe { rd_twin(mat) };
    if twin == 0 {
        return unsafe { f(ctx, out, a, b, c, d) };
    }
    // `ctx` is the caller's own, on its stack: nobody else sees the copy in it.
    unsafe { core::ptr::write_volatile(ctx, twin) };
    let r = unsafe { f(ctx, out, a, b, c, d) };
    unsafe { core::ptr::write_volatile(ctx, mat) };
    RD_USED.fetch_add(1, RdRel);
    r
}

fn rd_add(mat: usize, twin: usize, tpl: usize) {
    if !RD_TPLS.iter().any(|t| t.load(RdRel) == tpl) {
        let Some(t) = RD_TPLS.iter().find(|t| t.load(RdRel) == 0) else { return };
        t.store(tpl, RdRel);
    }
    let n = RD_MADE.load(RdRel);
    let p = &RD_MAP[n % RD_MAX];
    p[0].store(0, RdOut);
    p[1].store(twin, RdOut);
    p[0].store(mat, RdOut);
    RD_MADE.store(n + 1, RdOut);
}

fn rd_counts() -> (usize, u32) {
    (RD_MADE.load(RdRel), RD_USED.load(RdRel))
}
// ray-dim end

fn rd_calls() -> [viper_rt::hooks::CallSite; 3] {
    RD_SITES.map(|call_rva| viper_rt::hooks::CallSite { call_rva, original_rva: RD_REC_RVA, replacement: rd_record as *const core::ffi::c_void })
}

/// Sends the three calls through [`rd_record`], once. The game's code is compared first; if it differs nothing is changed.
fn rd_install() -> bool {
    match RD_STATE.load(RdRel) {
        1 => return true,
        2 => return false,
        _ => {}
    }
    let base = viper_rt::hooks::game_base();
    RD_ORIG.store(base + RD_REC_RVA as usize, RdOut);
    // SAFETY: the game's own image; `rd_record` has the shape of the function it stands in for.
    let r = unsafe { viper_rt::hooks::redirect_with_tail_jumps(base, viper_rt::hooks::game_size(), &rd_calls(), &[]) };
    let ok = matches!(r, Ok(viper_rt::hooks::HookStatus::Installed));
    RD_STATE.store(if ok { 1 } else { 2 }, RdOut);
    match r {
        Ok(_) if ok => crate::log!("glow: rays get their own copy of the glow (3 calls redirected)"),
        Ok(_) => crate::log!("glow: the ray tracing calls are already redirected by something else: rays get all of the glow"),
        Err(e) => crate::log!("glow: the ray tracing calls are not as expected ({e}): rays get all of the glow"),
    }
    ok
}

// 12-31 (toml native_pose_room): every picture the game writes its posed characters into two pools, 26 and 52 MB. One fur coat is
// 25 MB, so with two of them the second pool runs over in every picture and characters end up in the other one: their shadows jump.
// Measured: 54 to 57 MB with both coats on, 26 to 35 with one. The game makes the pools once, early; only the number of elements (4 bytes
// each) in its code is changed, before it runs. The limits follow later, and only if the pools really have the new size.
struct PosePool { site: u32, old: u32, new: u32, buffer: u32, limit: u32 }
const POSE_POOLS: [PosePool; 2] = [
    PosePool { site: 0x027C_0546, old: 0x64_0000, new: 0x100_0000, buffer: 0x0856_2638, limit: 0x0856_2650 },
    PosePool { site: 0x027C_05F0, old: 0xC8_0000, new: 0x190_0000, buffer: 0x0856_2660, limit: 0x0856_2678 },
];
/// What both pools hold together, for the game's "nearly full".
const POSE_ALL: u32 = 0x078A_9B98;
/// 0 not tried, 1 waits for the pools, 2 done or given up.
static POSE_STATE: RdU32 = RdU32::new(0);

/// mov edx, elements
fn pose_code(n: u32) -> [u8; 5] {
    let b = n.to_le_bytes();
    [0xBA, b[0], b[1], b[2], b[3]]
}

/// The new limits in bytes and their sum, if pools of `have` elements are all of the new size.
fn pose_limits(have: [u32; 2]) -> Option<([u32; 2], u32)> {
    if have.iter().zip(&POSE_POOLS).any(|(h, p)| *h != p.new) {
        return None;
    }
    // The game keeps a place as 24 bits of 16 bytes, and refuses from 0x0FFFFFF0 on.
    let l = [have[0].checked_mul(4)?, have[1].checked_mul(4)?];
    (l.iter().all(|x| *x < 0x0FFF_FFF0)).then_some(())?;
    Some((l, l[0].checked_add(l[1])?))
}

/// As early as the mod runs. Does nothing once the game has made its pools.
pub fn pose_room_early(on: bool) {
    if POSE_STATE.load(RdRel) != 0 {
        return;
    }
    if !on {
        POSE_STATE.store(2, RdRel);
        crate::log!("pose room: off (native_pose_room)");
        return;
    }
    // SAFETY: two words of the game's own data, read only.
    let made = POSE_POOLS.iter().any(|p| unsafe { core::ptr::read_volatile(game_addr(p.buffer) as *const usize) } != 0);
    if made {
        // After a reload of the mod the pools can have the new size already: the check below tells.
        POSE_STATE.store(1, RdRel);
        crate::log!("pose room: the game has made its pools already");
        return;
    }
    let (base, size) = (viper_rt::hooks::game_base(), viper_rt::hooks::game_size());
    for (i, p) in POSE_POOLS.iter().enumerate() {
        // SAFETY: one number in the game's start-up code, compared first; that code runs once, later.
        if let Err(e) = unsafe { viper_rt::hooks::patch_bytes(base, size, p.site, &pose_code(p.old), &pose_code(p.new), true) } {
            for q in &POSE_POOLS[..i] {
                // SAFETY: as above, back to what it was.
                let _ = unsafe { viper_rt::hooks::patch_bytes(base, size, q.site, &pose_code(q.old), &pose_code(q.new), false) };
            }
            POSE_STATE.store(2, RdRel);
            crate::log!("pose room: OFF, the game's code is not as expected ({e}): shadows can jump with two coats");
            return;
        }
    }
    POSE_STATE.store(1, RdRel);
    crate::log!("pose room: larger pools asked for, before the game makes them");
}

/// Every half second until the pools are there.
pub fn pose_room_check() {
    if POSE_STATE.load(RdRel) != 1 {
        return;
    }
    let mut have = [0u32; 2];
    for (h, p) in have.iter_mut().zip(&POSE_POOLS) {
        let Some(b) = rd_chk::<usize>(game_addr(p.buffer)).filter(|&b| plausible(b)) else { return };
        let Some(n) = rd_chk::<u32>(b + 8) else { return };
        // The game writes its own limit after the pool; before that there is nothing to change.
        if rd_chk::<u32>(game_addr(p.limit)).unwrap_or(0) == 0 {
            return;
        }
        *h = n;
    }
    if rd_chk::<u32>(game_addr(POSE_ALL)).unwrap_or(0) == 0 {
        return;
    }
    POSE_STATE.store(2, RdRel);
    let Some((limits, all)) = pose_limits(have) else {
        crate::log!("pose room: TOO LATE, the pools have {} and {} elements: shadows can jump with two coats", have[0], have[1]);
        return;
    };
    for (p, l) in POSE_POOLS.iter().zip(limits) {
        // SAFETY: aligned words of the game's data, which it only reads after start-up; the pools were checked to be that large.
        unsafe { (*(game_addr(p.limit) as *const RdU32)).store(l, RdOut) };
    }
    // SAFETY: as above.
    unsafe { (*(game_addr(POSE_ALL) as *const RdU32)).store(all, RdOut) };
    crate::log!("pose room: on, {} and {} MB instead of 26 and 52", limits[0] / 1_000_000, limits[1] / 1_000_000);
}

#[cfg(test)]
mod pose_room_tests {
    use super::*;
    #[test]
    fn limits_only_for_the_new_pools() {
        assert_eq!(pose_limits([0x100_0000, 0x190_0000]), Some(([0x400_0000, 0x640_0000], 0xA40_0000)));
        assert_eq!(pose_limits([0x64_0000, 0xC8_0000]), None);
        assert_eq!(pose_limits([0x100_0000, 0xC8_0000]), None);
        // Two coats of 888,000 points at 28 bytes and the most others measured fit in one pool, and two coats alone in the smaller one.
        assert!(2 * 888_000 * 28 + 10_000_000 < 0x640_0000 && 2 * 888_000 * 28 < 0x400_0000);
    }
    #[test]
    fn code_is_the_games() {
        assert_eq!(pose_code(0x64_0000), [0xBA, 0x00, 0x00, 0x64, 0x00]);
        assert_eq!(pose_code(0xC8_0000), [0xBA, 0x00, 0x00, 0xC8, 0x00]);
    }
}

/// 12-31 (toml native_coat_rays): which fur coats ray tracing gets. 0 none, 1 that of the played character, 2 all, 3 (default) the
/// played one's if the game's space for posed points leaves room for everybody else.
/// The game poses all characters for ray tracing into one space a frame. Two coats (888,000 points each) fill it; every character after
/// that is refused, and its shadow is then that of a plain stand-in body in another pose. What is drawn doesn't come from there.
pub static NATIVE_COAT_RAYS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(3);
/// The only call of the function that hands one character to ray tracing: (its frame data, the item whose first word is the draw handler).
const CR_SITE: u32 = 0x0326_28E2;
const CR_FN: u32 = 0x0326_6D10;
/// u32 points used this frame, and how many there is space for.
const CR_USED: u32 = 0x0840_D90C;
const CR_SPACE: u32 = 0x0842_07DC;
/// A coat and everybody else.
const CR_ROOM: u32 = 1_900_000;
static CR_OUT: [RdUsize; 8] = [const { RdUsize::new(0) }; 8];
static CR_ORIG: RdUsize = RdUsize::new(0);
static CR_STATE: RdU32 = RdU32::new(0);
/// Characters left out, and characters handed over when the space was already full.
static CR_LEFT: RdU32 = RdU32::new(0);
static CR_FULL: RdU32 = RdU32::new(0);

/// Whether ray tracing gets a coat.
pub fn coat_in_rays(setting: u32, space: u32, played: bool) -> bool {
    match setting {
        0 => false,
        1 => played,
        2 => true,
        _ => played && space >= CR_ROOM,
    }
}

/// Stands in for the game's function. Runs on the game's drawing threads: no locks, no log, nothing allocated.
unsafe extern "C" fn cr_character(frame: usize, item: *const usize) -> usize {
    let dh = unsafe { *item };
    if dh != 0 && CR_OUT.iter().any(|x| x.load(RdRel) == dh) {
        CR_LEFT.fetch_add(1, RdRel);
        return 0;
    }
    let f: unsafe extern "C" fn(usize, *const usize) -> usize = unsafe { core::mem::transmute(CR_ORIG.load(RdRel)) };
    let r = unsafe { f(frame, item) };
    if unsafe { core::ptr::read_volatile(game_addr(CR_USED) as *const u32) >= core::ptr::read_volatile(game_addr(CR_SPACE) as *const u32) } {
        CR_FULL.fetch_add(1, RdRel);
    }
    r
}

fn cr_calls() -> [viper_rt::hooks::CallSite; 1] {
    [viper_rt::hooks::CallSite { call_rva: CR_SITE, original_rva: CR_FN, replacement: cr_character as *const core::ffi::c_void }]
}

/// The draw handlers of the coats there are now, and whether each belongs to the played character. Every half second.
pub fn coat_rays(coats: &[(usize, bool)]) {
    let set = NATIVE_COAT_RAYS.load(RdRel);
    if CR_STATE.load(RdRel) == 0 {
        if coats.is_empty() || set == 2 {
            return;
        }
        let base = viper_rt::hooks::game_base();
        CR_ORIG.store(base + CR_FN as usize, RdOut);
        // SAFETY: the game's own image, its code is compared first; `cr_character` has the shape of the function it stands in for.
        let r = unsafe { viper_rt::hooks::redirect_with_tail_jumps(base, viper_rt::hooks::game_size(), &cr_calls(), &[]) };
        let ok = matches!(r, Ok(viper_rt::hooks::HookStatus::Installed));
        CR_STATE.store(if ok { 1 } else { 2 }, RdOut);
        crate::log!("fur coat rays: {}", if ok { "on" } else { "OFF, the game's call is not as expected: shadows can jump with two coats" });
    }
    if CR_STATE.load(RdRel) != 1 {
        return;
    }
    let space = rd_chk::<u32>(game_addr(CR_SPACE)).unwrap_or(0);
    let mut out = [0usize; 8];
    for (o, c) in out.iter_mut().zip(coats.iter().filter(|c| !coat_in_rays(set, space, c.1))) {
        *o = c.0;
    }
    let mut new = false;
    for (x, o) in CR_OUT.iter().zip(out) {
        new |= x.swap(o, RdRel) != o;
    }
    static LINES: RdU32 = RdU32::new(0);
    static SAID: RdU32 = RdU32::new(0);
    let (left, full) = (CR_LEFT.load(RdRel), CR_FULL.load(RdRel));
    let more = full.wrapping_sub(SAID.load(RdRel)) >= 1000 || (full != 0 && SAID.load(RdRel) == 0);
    if (new || more) && LINES.fetch_add(1, RdRel) < 60 {
        SAID.store(full, RdRel);
        crate::log!("fur coat rays: {} of {} coats left out (setting {set}), space for {space} points; left out {left} times, space full {full} times", out.iter().filter(|o| **o != 0).count(), coats.len());
    }
}

/// The draw handler of a character that wears the coat `item` and nothing else. None for everybody else.
pub fn coat_handler(ped: &crate::Ped<'_>, items: &[u32]) -> Option<(usize, usize)> {
    use viper_rt::layout::game::ped_outfit as po;
    let dh = ped_draw_handler(ped);
    if !plausible(dh) {
        return None;
    }
    render_data_ptrs(dh).into_iter().find_map(|r| {
        if rd_chk::<u32>(r + nm::RD_COMP_COUNT)? != 1 {
            return None;
        }
        let rec = rd_chk::<usize>(r + nm::RD_COMP_RECORDS).filter(|&x| plausible(x))?;
        let item = rd_chk::<u32>(rec + po::RDREC_ITEM_HASH)?;
        items.iter().position(|&i| i == item).map(|k| (dh, k))
    })
}

/// Puts the game's calls back (the mod is being unloaded).
pub fn ray_dim_uninstall() {
    if CR_STATE.swap(0, RdRel) == 1 {
        // SAFETY: checked and redirected by coat_rays.
        unsafe { viper_rt::hooks::restore_calls(viper_rt::hooks::game_base(), &cr_calls()) };
    }
    if RD_STATE.swap(0, RdRel) == 1 {
        // SAFETY: checked and redirected by rd_install.
        unsafe { viper_rt::hooks::restore_calls(viper_rt::hooks::game_base(), &rd_calls()) };
    }
}

fn gl_ok(p: usize) -> bool {
    p >= 0x1_0000 && p < 0x0000_7FFF_FFFF_0000
}

fn gl_rd<T: Copy>(p: usize) -> Option<T> {
    (gl_ok(p) && (cfg!(test) || crate::native_vehicle::is_readable(p, core::mem::size_of::<T>()))).then(|| unsafe { core::ptr::read_unaligned(p as *const T) })
}

/// The same through the mod's region cache, for game data that stays put (shader entries, templates, views).
fn gl_rdc<T: Copy>(p: usize) -> Option<T> {
    (gl_ok(p) && nm_is_readable(p, core::mem::size_of::<T>())).then(|| unsafe { core::ptr::read_unaligned(p as *const T) })
}

fn gl_writable(p: usize, len: usize) -> bool {
    gl_ok(p) && (cfg!(test) || nm_is_writable(p, len) || crate::native_vehicle::is_writable(p, len))
}

/// (name, slot, type) of every variable of a shader entry.
fn gl_vars(e: usize) -> Vec<(u32, u16, u8)> {
    let n = gl_rdc::<u8>(e + 4).unwrap_or(0) as usize;
    let l = gl_rdc::<usize>(e + nm::EFFECT_LOCALS).unwrap_or(0);
    if n == 0 || !gl_ok(l) || !nm_is_readable(l, n * 16) {
        return Vec::new();
    }
    (0..n).map(|i| unsafe { (rd::<u32>(l + i * 16), rd::<u16>(l + i * 16 + 8), rd::<u8>(l + i * 16 + 12)) }).collect()
}

/// ped_standard_emissive_layer's entry (its _secmo twin looks the same).
fn gl_is_glow_entry(e: usize) -> bool {
    if gl_rdc::<u8>(e) != Some(1) || gl_rdc::<u8>(e + 1) != Some(8) || gl_rdc::<u8>(e + 4) != Some(56) || gl_rdc::<u16>(e + 6) != Some(GL_BLOCK as u16) {
        return false;
    }
    let v = gl_vars(e);
    v.iter().any(|x| x.0 == GL_EMISSIVE_TEX && x.2 == VAR_TYPE_TEXTURE) && v.iter().any(|x| x.0 == GL_CHECK[0].0 && x.2 == 3)
}

/// The constant table: records of {type, offset, ?, ?, name, name2} after an 0x18-byte head whose last
/// two words name the buffer itself.
fn gl_layout_ok(e: usize) -> bool {
    let cb = gl_rd::<usize>(e + 0x18).and_then(gl_rd::<u16>).unwrap_or(0) as usize;
    let lay = gl_rd::<usize>(e + 0x20).and_then(gl_rd::<usize>).unwrap_or(0);
    // Records of 24 bytes from +0x18: type, offset, .., name at +0x10. In one read when it all is readable.
    let raw: Vec<[u32; 6]> = match gl_rd::<[[u32; 6]; 48]>(lay + 0x18) {
        Some(r) => r.to_vec(),
        None => (0..48).map_while(|k| gl_rd::<[u32; 6]>(lay + 0x18 + k * 24)).collect(),
    };
    let all: Vec<(u32, u32, u32)> = raw.iter().map(|r| (r[4], r[0], r[1])).collect();
    let ok = cb == GL_CB && GL_CHECK.iter().all(|c| all.contains(c));
    if !ok {
        crate::log!("glow: the constant table is not as expected (size {cb:#x}): {:x?}", &all[..all.len().min(16)]);
    }
    ok
}

/// The function's first bytes, and whether they are the game's own or a jump (VODKA redirects one).
fn gl_sig_ok(rva: u32, sig: &[u8]) -> bool {
    let a = game_addr(rva);
    if !crate::native_vehicle::is_readable(a, 16) {
        return false;
    }
    let got: [u8; 16] = unsafe { rd(a) };
    got.starts_with(sig) || match got[0] {
        0xe9 => {
            let t = (a as isize + 5 + i32::from_le_bytes([got[1], got[2], got[3], got[4]]) as isize) as usize;
            crate::native_vehicle::is_readable(t, 16)
        }
        0xff if got[1] == 0x25 => {
            let slot = (a as isize + 6 + i32::from_le_bytes([got[2], got[3], got[4], got[5]]) as isize) as usize;
            gl_rd::<usize>(slot).is_some_and(|t| crate::native_vehicle::is_readable(t, 16))
        }
        _ => false,
    }
}

/// A texture of the glow by name, made on first use: `Ok(None)` while it uploads.
fn glow_texture(g: &Game<'_>, key: &str) -> Result<Option<usize>, ()> {
    let mut st = GLOW_TEX.lock();
    if !st.iter().any(|t| t.0 == key) {
        let t = if key.is_empty() {
            g.create_texture("viper_glow_spec2", 4, 4, &[0u8, 0, 127, 255].repeat(16)).ok()
        } else if key == "white" {
            g.create_texture("viper_glow_white", 4, 4, &[255u8; 64]).ok()
        } else if key.ends_with(COAT_MAP) {
            // one colour per tile: smaller copies would let a tile's glow run into the dark one beside it
            use core::sync::atomic::Ordering::Relaxed;
            let mips = crate::textures::DDS_MIPS.swap(false, Relaxed);
            let t = tex_from_file(g, &alloc::format!("viper_glow_coat{}", st.len()), key, false);
            crate::textures::DDS_MIPS.store(mips, Relaxed);
            crate::log!("fur coat glow: map {} from {key}", if t.is_some() { "made" } else { "NOT usable" });
            t
        } else if let Some(k) = wet_surface(key) {
            // the same values as the skin's three wet surface pictures
            g.create_texture(&alloc::format!("viper_{key}"), 4, 4, &[0u8, k, 0, 254].repeat(16)).ok()
        } else if let Some(k) = (1..=3u8).find(|k| key.ends_with(&*alloc::format!("_coat_wet{k}.tex"))) {
            use core::sync::atomic::Ordering::Relaxed;
            let mips = crate::textures::DDS_MIPS.swap(false, Relaxed);
            let t = tex_from_file(g, &alloc::format!("viper_wet_coat{k}_{}", st.len()), key, true);
            crate::textures::DDS_MIPS.store(mips, Relaxed);
            crate::log!("fur coat wet: picture {k} {} from {key}", if t.is_some() { "made" } else { "NOT usable" });
            t
        } else if let Some(p) = key.strip_suffix(".tex").and_then(|s| dds_at(alloc::format!("{s}.dds"))) {
            crate::log!("glow: emission map from {p}");
            g.create_dds(&alloc::format!("viper_glow_map{}", st.len()), &p).ok()
        } else {
            let wide: Vec<u16> = key.encode_utf16().collect();
            let b = viper_rt::sys::read_file(&viper_rt::sys::WidePath::join(&[&wide], ""), 4096 * 4096 * 4 + 8).ok_or(())?;
            let (w, h) = match (b.get(0..4), b.get(4..8)) {
                (Some(w), Some(h)) => (u32::from_le_bytes([w[0], w[1], w[2], w[3]]), u32::from_le_bytes([h[0], h[1], h[2], h[3]])),
                _ => return Err(()),
            };
            if w == 0 || h == 0 || w > 4096 || h > 4096 || b.len() != 8 + w as usize * h as usize * 4 {
                return Err(());
            }
            crate::log!("glow: emission map {w}x{h} from {key}");
            g.create_texture(&alloc::format!("viper_glow_map{}", st.len()), w, h, &b[8..]).ok()
        };
        st.push((String::from(key), t.ok_or(())?));
    }
    let Some(t) = st.iter().find(|t| t.0 == key).map(|t| t.1) else { return Err(()) };
    checked_owned_texture_view(g,t).map(|x|x.map(|r|r.1))
}
fn checked_owned_texture_view(g:&Game<'_>,t:RuntimeTexture)->Result<Option<(usize,usize)>,()>{
    if !t.is_ready(g) {
        return Ok(None);
    }
    // A slot takes the texture's view, not the texture (as the game's SetTextureByHash does).
    let Some(p) = resolve_runtime_texture_ptr(g, t) else { return Ok(None) };
    let view = gl_rd::<usize>(p + 0x28).unwrap_or(0);
    if view == 0 {
        return Ok(None);
    }
    if !gl_rd::<usize>(view + 8).is_some_and(gl_ok) || !gl_rd::<usize>(view + 0x18).is_some_and(gl_ok) {
        crate::log!("glow: texture {p:#x} has no usable view ({view:#x})");
        return Err(());
    }
    Ok(Some((p,view)))
}

/// the skin material that fills in for inputs the coat's own lacks. 0 = none.
static GLOW_ALT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Wet fur: the surface picture the next material gets instead of the coat's own. 0 = its own.
static GLOW_SPEC: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// The view material `mat` has for texture `name`, 0 = none.
fn texture_view_of(mat: usize, name: u32) -> usize {
    let (Some(e), Some(data)) = (gl_rd::<usize>(mat).and_then(gl_rd::<usize>), gl_rd::<usize>(mat + nm::SHADER_DATA)) else { return 0 };
    gl_vars(e).iter().find(|v| v.2 == VAR_TYPE_TEXTURE && v.0 == name).map_or(0, |v| instance_get_texture_view(data, v.1))
}

// coat-glow begin
/// The coat's own glow map: `<model>_coat_e.tex`.
const COAT_MAP: &str = "_coat_e.tex";
struct CoatGlow {
    gl: Glow,
    sgs: Vec<usize>,
    /// The picture each material was made with. The game may give the coat another one while it loads.
    pics: Vec<usize>,
    again: u32,
    waited: u32,
    /// Wet copies: (which material, glow step or 0, wet step, the copy or 0 = could not be made).
    wets: Vec<(usize, u32, u8, usize)>,
    wet_shown: u8,
    wet_off: bool,
}
/// How rough the coat is at each wet step, 255 = dull.
const WET_ROUGH: [u8; 3] = [206, 167, 127];
fn wet_surface(key: &str) -> Option<u8> {
    match key { "wet_fur_1" => Some(WET_ROUGH[0]), "wet_fur_2" => Some(WET_ROUGH[1]), "wet_fur_3" => Some(WET_ROUGH[2]), _ => None }
}
impl CoatGlow {
    /// What place `i` should hold: the wet copy, else the dry one of this glow step, else the coat's own.
    fn wanted(&self, i: usize, want: u32, wet: u8) -> usize {
        let m = &self.gl.mats[i];
        let dry = if want == 0 { m.old } else { m.new.get(want as usize - 1).copied().filter(|&p| p != 0).unwrap_or(m.old) };
        if wet == 0 { return dry; }
        self.wets.iter().find(|w| (w.0, w.1, w.2) == (i, want, wet) && w.3 != 0).map_or(dry, |w| w.3)
    }
    /// Only places that hold the coat's own material or one of ours are touched.
    fn put(&mut self, want: u32, wet: u8) -> usize {
        let mut n = 0;
        for i in 0..self.gl.mats.len() {
            let to = self.wanted(i, want, wet);
            let m = &self.gl.mats[i];
            let Some(cur) = gl_rd::<usize>(m.slot).filter(|&c| c != 0) else { continue };
            if (cur == m.old || m.new.contains(&cur) || self.wets.iter().any(|w| w.0 == i && w.3 == cur)) && gl_writable(m.slot, 8) {
                // SAFETY: a live material pointer of the coat, checked above, as in `Glow::show`.
                unsafe { core::ptr::write_volatile(m.slot as *mut usize, to) };
                n += 1;
            }
        }
        self.gl.shown = want;
        self.wet_shown = wet;
        n
    }
    /// Makes one missing wet copy. Some(true) = all there, None = not possible.
    fn wet_fill(&mut self, want: u32, wet: u8, map: usize, spec2: usize, colour: usize, surface: usize, alt: usize) -> Option<bool> {
        use core::sync::atomic::Ordering::Relaxed;
        let Some(i) = (0..self.gl.mats.len()).find(|&i| !self.wets.iter().any(|w| (w.0, w.1, w.2) == (i, want, wet))) else { return Some(true) };
        let tpl = GLOW_TPLS.lock().first().copied()?;
        let strength = if want == 0 { 0.0 } else { GLOW_STEPS.get(want as usize - 1)?.2 };
        let (old, far) = (self.gl.mats[i].old, self.gl.mats[i].far);
        GLOW_ALT.store(alt, Relaxed);
        GLOW_SPEC.store(surface, Relaxed);
        let made = glow_make(old, tpl, strength, colour, map, spec2);
        if let Some(p) = made {
            let mut src = GLOW_SRC.lock();
            if src.len() >= 512 { src.drain(..256); }
            src.push((p, gl_rd::<usize>(old + nm::SHADER_TEMPLATE).unwrap_or(0)));
            drop(src);
            let rays = f32::from_bits(NATIVE_GLOW_RAYS.load(Relaxed));
            if strength > 0.0 && rays < 1.0 && rd_install() {
                if let Some(q) = glow_make(old, tpl, strength.min(50.0) * rays, colour, map, spec2) { rd_add(p, q, tpl); }
            }
        }
        GLOW_ALT.store(0, Relaxed);
        GLOW_SPEC.store(0, Relaxed);
        if made.is_none() && !far { return None; }
        self.wets.push((i, want, wet, made.unwrap_or(0)));
        Some(false)
    }
}
static COAT_GLOW: viper_rt::sys::Mutex<Option<CoatGlow>> = viper_rt::sys::Mutex::new(None);

fn coat_map_path(glow: &str) -> Option<String> {
    glow.strip_suffix("_e.tex").map(|s| alloc::format!("{s}{COAT_MAP}"))
}

/// One small step at a time, only while the coat was just seen alive. `near` and `far` are the shader groups its three
/// detail levels are drawn with, `dh` its draw handler. The coat glows when the skin does, with the same strength.
pub fn coat_glow_step(g: &Game<'_>, dh: usize, near: &[usize], far: &[usize], swap: &NativePedMeshSwap) {
    use core::sync::atomic::Ordering::Relaxed;
    let skin = swap.glow.as_ref().filter(|x| x.stage == 4);
    let want = skin.map_or(0, |x| x.shown).min(GLOW_STEPS.len() as u32 + 1);
    if want as usize > GLOW_STEPS.len() || near.is_empty() {
        return;
    }
    let wet = swap.avatar_weather.shown_wet.min(3);
    let mut st = COAT_GLOW.lock();
    let all: Vec<usize> = near.iter().chain(far).copied().collect();
    if st.as_ref().is_none_or(|c| c.sgs != all) {
        if want == 0 && wet == 0 {
            return;
        }
        // Another coat: the old one's places are left alone, the game may have freed them.
        crate::log!("fur coat glow: a coat with {} near and {} far materials", near.len(), far.len());
        *st = Some(CoatGlow {
            gl: Glow { stage: 2, img: (0, 0), wins: Vec::new(), wi: 0, pos: 0, mats: Vec::new(), sgs: Vec::new(), past: Vec::new(), shown: 0, seen: 0, retry: 0, no: Default::default(), cost: (0, 0, 0), list: (0, 0) },
            sgs: all,
            pics: Vec::new(),
            again: 0,
            waited: 0,
            wets: Vec::new(),
            wet_shown: 0,
            wet_off: false,
        });
    }
    let Some(c) = st.as_mut() else { return };
    if c.gl.stage == 9 {
        return;
    }
    let Some(path) = coat_map_path(&swap.glow_path) else { return };
    if c.gl.stage == 2 && GLOW_TPLS.lock().is_empty() {
        return; // the glow shader is not found yet
    }
    let (map, spec2) = match (glow_texture(g, &path), glow_texture(g, "")) {
        (Ok(Some(a)), Ok(Some(b))) => (a, b),
        (Err(()), _) | (_, Err(())) => {
            crate::log!("fur coat glow: OFF, a picture is not usable");
            c.gl.stage = 9;
            return;
        }
        _ => return, // still loading
    };
    if c.gl.stage == 2 {
        c.gl.build(near, far);
        crate::log!("fur coat glow: {} materials to do (stage {})", c.gl.mats.len(), c.gl.stage);
        return;
    }
    let pics: Vec<usize> = c.gl.mats.iter().map(|m| texture_view_of(m.old, GL_DIFFUSE)).collect();
    if (want != 0 || wet != 0) && pics.contains(&0) {
        c.waited += 1;
        if c.waited == 50 {
            crate::log!("fur coat glow: the coat's picture is not there yet: {pics:x?}");
        }
        return;
    }
    if (want != 0 || wet != 0) && c.pics != pics {
        if !c.pics.is_empty() {
            c.again += 1;
            crate::log!("fur coat glow: the coat got another picture ({}. time)", c.again);
            c.put(0, 0);
            if c.again > 8 {
                c.gl.stage = 9;
                return;
            }
        }
        c.wets.clear();
        for m in &mut c.gl.mats {
            m.new = [0; GLOW_STEPS.len()];
        }
        c.pics = pics;
    }
    if want != 0 && c.gl.mats.iter().any(|m| m.new[want as usize - 1] == 0) {
        let alt = skin.and_then(|x| x.mats.iter().find(|m| !m.far)).map_or(0, |m| m.old);
        GLOW_ALT.store(alt, Relaxed);
        let made = c.gl.fill(want as usize - 1, map, map, spec2);
        GLOW_ALT.store(0, Relaxed);
        if made.is_none() {
            crate::log!("fur coat glow: OFF, its material could not be made");
            c.put(0, 0);
            c.gl.stage = 9;
        }
        return;
    }
    // Wet: one copy a step. Until all are there the coat keeps what it shows.
    let mut wet = if c.wet_off { 0 } else { wet };
    if wet != 0 {
        let key = swap.glow_path.strip_suffix("_e.tex").map(|s| alloc::format!("{s}_coat_wet{wet}.tex")).unwrap_or_default();
        match (glow_texture(g, &key), glow_texture(g, ["wet_fur_1", "wet_fur_2", "wet_fur_3"][wet as usize - 1])) {
            (Ok(Some(colour)), Ok(Some(surface))) => {
                let alt = skin.and_then(|x| x.mats.iter().find(|m| !m.far)).map_or(0, |m| m.old);
                match c.wet_fill(want, wet, map, spec2, colour, surface, alt) {
                    Some(true) => {}
                    Some(false) => return,
                    None => {
                        crate::log!("fur coat wet: OFF, a wet material could not be made; the coat stays dry");
                        c.wet_off = true;
                        wet = 0;
                    }
                }
            }
            (Err(()), _) | (_, Err(())) => {
                crate::log!("fur coat wet: OFF, a wet picture is not usable; the coat stays dry");
                c.wet_off = true;
                wet = 0;
            }
            _ => return, // still loading
        }
    }
    if (c.gl.shown, c.wet_shown) != (want, wet) {
        let n = c.put(want, wet);
        crate::log!("fur coat glow: {}, wet step {wet} on {n} of {} materials", glow_name(want), c.gl.mats.len());
    }
    // As for the skin: a material's group must be on the character's ray tracing list, or the rays miss the coat.
    if (want == 0 && wet == 0) || !NATIVE_GLOW_LIST.load(Relaxed) || !plausible(dh) {
        return;
    }
    let skins: Vec<usize> = c.gl.mats.iter().map(|m| m.old).collect();
    let worn: Vec<usize> = (0..c.gl.mats.len()).map(|i| (c.wanted(i, want, wet), &c.gl.mats[i])).filter(|(p, m)| *p != m.old && rd_chk::<usize>(m.slot) == Some(*p)).map(|x| x.0).collect();
    let Some((list, miss)) = glow_unmarked(dh, &skins, &worn) else { return };
    for &k in &miss {
        let at = list + k as usize / 32 * 4;
        if gl_writable(at, 4) {
            // SAFETY: a live u32 of the list, checked above, as in `glow_list`.
            unsafe { core::sync::atomic::AtomicU32::from_ptr(at as *mut u32) }.fetch_or(1 << (k % 32), Relaxed);
        }
    }
    if !miss.is_empty() {
        c.gl.list.1 += 1;
        if c.gl.list.1 <= 10 {
            crate::log!("fur coat glow: group {miss:?} put on the coat's ray tracing list ({}. time)", c.gl.list.1);
        }
    }
}

/// The coat as it is right now: its draw handler and the shader groups of its near and far detail. None unless the
/// drawing module still shows this very copy, it belongs to the player and is another character than them.
pub fn coat_groups(g: &Game<'_>, item: u32, (handle, owner, address): ([u64; 2], usize, usize)) -> Option<(usize, Vec<usize>, Vec<usize>)> {
    use viper_rt::layout::game::ped_outfit as po;
    let player = g.player().ok()?;
    if owner != player.entity().address() || address == owner {
        return None;
    }
    let child = g.entity_from_handle(crate::ScriptHandle(handle)).ok()?.as_ped()?;
    if !child.entity().is_alive() || child.entity().address() != address {
        return None;
    }
    let dh = ped_draw_handler(&child);
    if !plausible(dh) || dh == ped_draw_handler(&player) {
        return None;
    }
    let (mut near, mut far) = (Vec::new(), Vec::new());
    for r in render_data_ptrs(dh) {
        let n = (rd_chk::<u32>(r + nm::RD_COMP_COUNT)? as usize).min(MAX_PED_COMPONENTS);
        let (e, rec) = (rd_chk::<usize>(r + nm::RD_COMP_ENTRIES)?, rd_chk::<usize>(r + nm::RD_COMP_RECORDS)?);
        if !plausible(e) || !plausible(rec) {
            return None;
        }
        for i in 0..n {
            if rd_chk::<u32>(rec + i * po::RDREC_SIZE + po::RDREC_ITEM_HASH) != Some(item) {
                continue;
            }
            for (k, s) in [nm::COMP_SG_HD, nm::COMP_SG_MID, nm::COMP_SG_LOW].into_iter().enumerate() {
                let sg = rd_chk::<usize>(e + i * nm::COMP_ENTRY_STRIDE + s).unwrap_or(0);
                if !plausible(sg) || near.contains(&sg) || far.contains(&sg) {
                    continue;
                }
                if k == 0 { near.push(sg) } else { far.push(sg) }
            }
        }
    }
    Some((dh, near, far))
}

#[cfg(test)]
mod coat_ray_tests {
    use super::*;
    #[test]
    fn a_coat_only_when_there_is_room() {
        // the game's three sizes
        for (space, one) in [(0x10_0000, false), (0x30_0000, true), (0x60_0000, true)] {
            assert_eq!((coat_in_rays(3, space, true), coat_in_rays(3, space, false)), (one, false));
        }
        assert!(!coat_in_rays(0, 0x60_0000, true) && coat_in_rays(1, 1, true) && !coat_in_rays(1, 1, false) && coat_in_rays(2, 1, false));
    }
}

#[cfg(test)]
mod wet_fur_tests {
    use super::*;
    fn coat(cells: &[usize; 4]) -> CoatGlow {
        let mk = |k: usize, far| GlowMat { far, slot: &cells[k] as *const usize as usize, old: 0x1111_0000, new: [0, 0, 0x3333_0000, 0, 0, 0] };
        let mats = alloc::vec![mk(0, false), mk(1, false), mk(2, true), mk(3, true)];
        CoatGlow {
            gl: Glow { stage: 4, img: (0, 0), wins: Vec::new(), wi: 0, pos: 0, mats, sgs: Vec::new(), past: Vec::new(), shown: 3, seen: 0, retry: 0, no: Default::default(), cost: (0, 0, 0), list: (0, 0) },
            sgs: Vec::new(), pics: Vec::new(), again: 0, waited: 0,
            wets: alloc::vec![(0, 3, 1, 0x4444_0000), (1, 3, 1, 0x4445_0000), (2, 3, 1, 0), (0, 3, 3, 0x5555_0000), (0, 0, 3, 0x6666_0000)],
            wet_shown: 0, wet_off: false,
        }
    }
    #[test]
    fn wet_goes_on_changes_and_comes_off_again() {
        // the last place holds something foreign: never touched
        let cells: alloc::boxed::Box<[usize; 4]> = alloc::boxed::Box::new([0x3333_0000, 0x3333_0000, 0x3333_0000, 0x2222_0000]);
        let see = || unsafe { core::ptr::read_volatile(&*cells) };
        let mut c = coat(&cells);
        assert_eq!(c.put(3, 1), 3);
        assert_eq!(see(), [0x4444_0000, 0x4445_0000, 0x3333_0000, 0x2222_0000]); // a far one that failed stays dry
        assert_eq!((c.gl.shown, c.wet_shown), (3, 1));
        c.put(3, 3);
        assert_eq!(see(), [0x5555_0000, 0x3333_0000, 0x3333_0000, 0x2222_0000]);
        c.put(0, 3); // glow off while wet
        assert_eq!(see(), [0x6666_0000, 0x1111_0000, 0x1111_0000, 0x2222_0000]);
        c.put(3, 0);
        assert_eq!(see(), [0x3333_0000, 0x3333_0000, 0x3333_0000, 0x2222_0000]);
        c.put(3, 1);
        c.put(0, 0);
        assert_eq!(see(), [0x1111_0000, 0x1111_0000, 0x1111_0000, 0x2222_0000]);
    }
    #[test]
    fn wet_steps_rain_water_and_drying() {
        use weather_response::*;
        let run = |rain: f32, water: bool, s: &mut WetState, t: &mut u64, secs: u64| {
            let mut last = 0;
            for _ in 0..secs * 4 { *t += 250; last = s.step(*t, Some([0.; 3]), rain, water, 1.0); }
            last
        };
        let (mut s, mut t) = (WetState::default(), 1000);
        assert_eq!(run(0., false, &mut s, &mut t, 5), 0);
        assert_eq!(run(0.31, false, &mut s, &mut t, 30), 1); // drizzle
        assert_eq!(run(0.62, false, &mut s, &mut t, 30), 2); // shower
        assert_eq!(run(0.92, false, &mut s, &mut t, 30), 3); // rain
        assert_eq!(run(0., false, &mut s, &mut t, 10), 2); // dries step by step
        assert_eq!(run(0., false, &mut s, &mut t, 12), 1);
        assert_eq!(run(0., false, &mut s, &mut t, 25), 0);
        assert_eq!(run(0., true, &mut s, &mut t, 1), 3); // into the water: soaked at once
        // switched off: always dry
        let mut off = WetState::default();
        for k in 1..40 { assert_eq!(off.step(k * 250, Some([0.; 3]), 1., true, 0.), 0); }
    }
    #[test]
    fn wet_pictures_and_surfaces() {
        let wet = [Some((1, 2)), None, Some((5, 6))];
        assert_eq!(wet_target((9, 9), &wet, 0), Some((9, 9)));
        assert_eq!(wet_target((9, 9), &wet, 1), Some((1, 2)));
        assert_eq!(wet_target((9, 9), &wet, 2), None);
        assert_eq!(wet_target((9, 9), &wet, 4), None);
        assert_eq!(["wet_fur_1", "wet_fur_3", "white", ""].map(wet_surface), [Some(206), Some(127), None, None]);
        assert!(!"C:/x/M_coat_wet1.tex".ends_with(COAT_MAP));
    }
}
#[cfg(test)]
mod coat_glow_tests {
    use super::*;
    #[test]
    fn the_coat_has_a_glow_map_of_its_own() {
        assert_eq!(coat_map_path("C:/x/Fox_e.tex").as_deref(), Some("C:/x/Fox_coat_e.tex"));
        assert_eq!(coat_map_path(""), None);
        assert!("C:/x/Fox_coat_e.tex".ends_with(COAT_MAP) && !"C:/x/Fox_e.tex".ends_with(COAT_MAP));
    }
    #[test]
    fn only_places_that_hold_ours_or_the_coats_are_touched() {
        let mut cells: alloc::boxed::Box<[usize; 3]> = alloc::boxed::Box::new([0x1111_0000, 0x2222_0000, 0]);
        let at = |k: usize, c: &[usize; 3]| &c[k] as *const usize as usize;
        let mk = |slot| GlowMat { far: false, slot, old: 0x1111_0000, new: [0, 0, 0x3333_0000, 0, 0, 0] };
        let mats = alloc::vec![mk(at(0, &cells)), mk(at(1, &cells)), mk(at(2, &cells))];
        let mut gl = Glow { stage: 4, img: (0, 0), wins: Vec::new(), wi: 0, pos: 0, mats, sgs: Vec::new(), past: Vec::new(), shown: 0, seen: 0, retry: 0, no: Default::default(), cost: (0, 0, 0), list: (0, 0) };
        assert_eq!(gl.show(3), 1);
        assert_eq!(unsafe { core::ptr::read_volatile(&*cells) }, [0x3333_0000, 0x2222_0000, 0]);
        assert_eq!(gl.show(0), 1);
        assert_eq!(unsafe { core::ptr::read_volatile(&*cells) }, [0x1111_0000, 0x2222_0000, 0]);
        cells[0] = 1;
    }
}

/// A glowing material on template `tpl` with the textures of skin material `src`.
fn glow_make(src: usize, tpl: usize, strength: f32, paint: usize, map: usize, spec2: usize) -> Option<usize> {
    let se = gl_rd::<usize>(src).and_then(gl_rd::<usize>)?;
    let sdata = gl_rd::<usize>(src + nm::SHADER_DATA)?;
    let e = gl_rd::<usize>(tpl)?;
    let svars = gl_vars(se);
    let wet_spec = GLOW_SPEC.load(core::sync::atomic::Ordering::Relaxed);
    let mut views = [0usize; 8];
    for (name, slot, ty) in gl_vars(e) {
        if ty != VAR_TYPE_TEXTURE || slot as usize >= views.len() {
            continue;
        }
        views[slot as usize] = match name {
            GL_EMISSIVE_TEX => map,
            GL_SPEC2 => spec2,
            GL_DIFFUSE if paint != 0 => paint,
            nm::HASH_SPEC_TEX if wet_spec != 0 => wet_spec,
            _ => svars.iter().find(|v| v.2 == VAR_TYPE_TEXTURE && v.0 == name).map(|v| instance_get_texture_view(sdata, v.1)).unwrap_or(0),
        };
        // a coat may lack an input the skin has (only set while the coat's material is made)
        let alt = GLOW_ALT.load(core::sync::atomic::Ordering::Relaxed);
        if views[slot as usize] == 0 && alt != 0 && name != GL_DIFFUSE {
            views[slot as usize] = texture_view_of(alt, name);
        }
    }
    if views.contains(&0) {
        crate::log!("glow: a texture is missing: {views:x?}");
        return None;
    }
    let alloc_fn: unsafe extern "C" fn(usize) -> usize = unsafe { core::mem::transmute(game_addr(GL_ALLOC_RVA)) };
    let build_fn: unsafe extern "C" fn(usize) = unsafe { core::mem::transmute(game_addr(GL_BUILD_RVA)) };
    let hdr = unsafe { alloc_fn(0x40) };
    let blk = unsafe { alloc_fn(GL_BLOCK) };
    if !plausible(hdr) || !plausible(blk) {
        return None;
    }
    let (cb, slots) = (blk + 8, blk + 8 + GL_CB);
    unsafe {
        core::ptr::write_bytes(hdr as *mut u8, 0, 0x40);
        core::ptr::write_bytes(blk as *mut u8, 0, GL_BLOCK);
        core::ptr::write(blk as *mut usize, cb);
        for (off, v) in GL_CONSTS {
            core::ptr::write((cb + off) as *mut f32, v);
        }
        for (off, v) in GL_WORDS {
            core::ptr::write((cb + off) as *mut u32, v);
        }
        core::ptr::write((cb + 12) as *mut f32, strength);
        for (i, v) in views.iter().enumerate() {
            core::ptr::write((slots + i * 8) as *mut usize, *v);
        }
        core::ptr::write(hdr as *mut usize, tpl);
        core::ptr::write((hdr + 8) as *mut usize, blk);
        core::ptr::write((hdr + 0x10) as *mut usize, slots);
        let q = rd::<u64>(src + 0x38) & !0x8000u64;
        core::ptr::write((hdr + 0x38) as *mut u64, (q & !0xFFFF_0000u64) | ((GL_BLOCK as u64) << 16));
        build_fn(hdr);
    }
    let recs = gl_rd::<usize>(hdr + 0x30).unwrap_or(0);
    let r0 = gl_rd::<usize>(recs).unwrap_or(0);
    let same = gl_rd::<[u64; 32]>(r0).is_some_and(|a| Some(a) == gl_rd::<[u64; 32]>(cb)) && gl_rd::<usize>(recs + 16).is_some_and(gl_ok);
    crate::log!("glow: material {hdr:#x} (template {tpl:#x}, strength {strength}) from {src:#x}: textures {views:x?}, GPU copy {}", if same { "matches" } else { "WRONG" });
    // What the graphics card will really read: table[order[slot]] = (view's descriptor - heap start) / 32.
    let heap = gl_rd::<usize>(game_addr(GL_HEAP_RVA)).unwrap_or(0);
    let order = gl_rd::<usize>(e + 8).and_then(gl_rd::<[u8; 8]>).unwrap_or([0xFF; 8]);
    let table = gl_rd::<usize>(recs + 16).and_then(gl_rd::<[u32; 8]>).unwrap_or_default();
    let want: Vec<u32> = views.iter().map(|&v| gl_rdc::<usize>(v + 0x18).map_or(u32::MAX, |d| (d.wrapping_sub(heap) >> 5) as u32)).collect();
    let fits = |i: usize| table.get(order[i] as usize) == Some(&want[i]);
    let good = (0..8).all(fits);
    // Ours must be right, or the shader would read some other texture (or none).
    let ours = (0..8).filter(|&i| views[i] == map || views[i] == spec2 || (paint != 0 && views[i] == paint) || (wet_spec != 0 && views[i] == wet_spec)).all(fits);
    crate::log!("glow: texture table {table:?}, order {order:?}, size {:?}, expected {want:?}: {}", gl_rd::<u8>(tpl + 0xCFD), if good { "right" } else if ours { "ours right, others DIFFERENT" } else { "DIFFERENT, not used" });
    (same && ours).then_some(hdr)
}

impl Glow {
    /// Points the near materials at step `k`'s glowing ones (0 = the skin again). Only slots that still
    /// hold one of these materials are touched. Returns how many were set.
    fn show(&mut self, k: u32) -> usize {
        let mut n = 0;
        for m in &self.mats {
            let want = if k == 0 { m.old } else { m.new.get(k as usize - 1).copied().filter(|&p| p != 0).unwrap_or(m.old) };
            let Some(cur) = gl_rd::<usize>(m.slot).filter(|&c| c != 0) else { continue }; // 0 also marks a level not built yet
            if (cur == m.old || m.new.contains(&cur)) && gl_writable(m.slot, 8) {
                unsafe { core::ptr::write_volatile(m.slot as *mut usize, want) };
                n += 1;
            }
        }
        self.shown = k;
        n
    }

    fn start(&mut self, sgs: &[usize]) {
        GLOW_TPLS.lock().retain(|&t| gl_rd::<usize>(t).is_some_and(gl_is_glow_entry));
        if !GLOW_TPLS.lock().is_empty() {
            self.stage = 2;
            return;
        }
        let base = viper_rt::link::game_base();
        let size = gl_rd::<u32>(base + 0x3c).and_then(|lf| gl_rd::<u32>(base + lf as usize + 0x50)).unwrap_or(0) as usize;
        self.img = (base, base + size);
        let tpl = sgs.first().and_then(|&sg| gl_rd::<usize>(sg + nm::SG_SHADERS)).and_then(gl_rd::<usize>).and_then(gl_rd::<usize>).unwrap_or(0);
        if !gl_ok(tpl) || !gl_sig_ok(GL_BUILD_RVA, &GL_BUILD_SIG) || !gl_sig_ok(GL_ALLOC_RVA, &GL_ALLOC_SIG) || gl_rd::<u8>(game_addr(GL_FLAG_RVA)) != Some(1) {
            crate::log!("glow: the game's material functions are not as expected, no glow");
            self.stage = 9;
            return;
        }
        let (at, near) = (tpl & !0xFFFF, tpl.saturating_sub(16 << 20) & !0xFFFF);
        self.wins = alloc::vec![(near, at), (at, tpl.saturating_add(GL_WIN)), (tpl.saturating_sub(GL_WIN) & !0xFFFF, near)];
        self.wins.push((tpl.saturating_add(GL_WIN) & !0xFFFF, tpl.saturating_add(GL_FAR)));
        self.wins.push((tpl.saturating_sub(GL_FAR) & !0xFFFF, tpl.saturating_sub(GL_WIN) & !0xFFFF));
        self.pos = self.wins[0].0;
        self.no.clear();
        self.cost = (0, 0, 0);
        self.stage = 1;
        crate::log!("glow: looking for the glow shader near {tpl:#x}");
    }

    /// Looks for the two glow templates, for GL_BUDGET_US a tick.
    fn scan(&mut self) {
        let t0 = viper_rt::sys::now_us();
        while self.stage == 1 && viper_rt::sys::now_us().saturating_sub(t0) < GL_BUDGET_US {
            self.scan_some(t0);
            if self.stage == 1 && GLOW_TPLS.lock().len() >= 2 {
                self.wi = self.wins.len(); // both found: done
            }
        }
        let us = viper_rt::sys::now_us().saturating_sub(t0);
        self.cost = (self.cost.0 + 1, self.cost.1 + us, self.cost.2.max(us));
        if self.stage != 1 {
            crate::log!("glow: the search took {} ticks, {} us in all, at most {} us in one tick; {} other shader entries seen", self.cost.0, self.cost.1, self.cost.2, self.no.len());
            self.no.clear();
        }
    }

    /// Up to 256 KB of it. Stops early when the tick's time is used up; `pos` is where to go on.
    fn scan_some(&mut self, t0: u64) {
        let Some(&(_, we)) = self.wins.get(self.wi) else {
            let t = GLOW_TPLS.lock().clone();
            crate::log!("glow: search done, templates {t:x?}{}", if self.wins.get(1).is_some_and(|w| t.iter().any(|x| x.abs_diff(w.0) > GL_WIN)) { " (more than 64 MB away)" } else { "" });
            self.stage = if !t.is_empty() {
                2
            } else if self.retry < 6 {
                self.retry += 1;
                5
            } else {
                9
            };
            self.seen = 0;
            return;
        };
        let end = (self.pos + GL_CHUNK).min(we);
        let mut p = self.pos;
        while p < end {
            if p != self.pos && viper_rt::sys::now_us().saturating_sub(t0) >= GL_BUDGET_US {
                self.pos = p;
                return;
            }
            let Some(r) = nm_query(p) else { break };
            let rend = r.base.saturating_add(r.size);
            if rend <= p {
                break;
            }
            // At most 64 KB at a time, so that every page of it is tried right before it is read.
            let seg = rend.min(end).min((p & !0xFFFF) + 0x1_0000);
            let in_image = p < self.img.1 && seg > self.img.0;
            if r.readable() && r.protect & 0x600 == 0 && seg >= p + 16 && !in_image && nm_live(p, seg - p) {
                let mut tries = 0u32;
                let mut a = (p + 7) & !7;
                while a + 16 <= seg && tries < GL_TRIES {
                    let vp = unsafe { rd::<usize>(a) };
                    if gl_ok(vp) && vp & 7 == 0 && unsafe { rd::<u64>(a + 8) } == u64::MAX {
                        tries += 1;
                        if self.no.contains(&vp) {
                            a += 8;
                            continue;
                        }
                        let yes = gl_is_glow_entry(vp);
                        if !yes {
                            self.no.insert(vp);
                            if viper_rt::sys::now_us().saturating_sub(t0) >= GL_BUDGET_US {
                                self.pos = a + 8;
                                return;
                            }
                        }
                        if yes && !GLOW_TPLS.lock().contains(&a) {
                            crate::log!("glow: shader template {a:#x} (entry {vp:#x}), head {:x?}", gl_rd::<[u64; 14]>(a).unwrap_or_default());
                            GLOW_TPLS.lock().push(a);
                        }
                    }
                    a += 8;
                }
            }
            p = seg;
        }
        self.pos = end;
        if GLOW_TPLS.lock().len() >= 2 {
            self.wi = self.wins.len();
        } else if self.pos >= we {
            self.wi += 1;
            if let Some(w) = self.wins.get(self.wi) {
                self.pos = w.0;
            }
        }
    }

    /// Finds the materials to replace. A slot that still wears one of ours (the outfit came back) is taken over.
    fn build(&mut self, sgs: &[usize], far: &[usize]) {
        self.stage = 9;
        self.shown = 0;
        let tpls = GLOW_TPLS.lock().clone();
        if !tpls.iter().all(|&t| gl_rd::<usize>(t).is_some_and(gl_layout_ok)) {
            return;
        }
        for (sg, far) in sgs.iter().map(|&s| (s, false)).chain(far.iter().map(|&s| (s, true))) {
            let (Some(slot), Some(1)) = (gl_rd::<usize>(sg + nm::SG_SHADERS), gl_rd::<u16>(sg + nm::SG_COUNT)) else { continue };
            let Some(old) = gl_rd::<usize>(slot).filter(|&p| gl_ok(p)) else { continue };
            if let Some(i) = self.past.iter().position(|m| m.slot == slot && m.new.contains(&old)) {
                let m = self.past.swap_remove(i);
                self.mats.push(m);
                self.shown = u32::MAX; // so the wanted level (or off) is set again
                continue;
            }
            if self.mats.iter().any(|m| m.slot == slot) || !gl_writable(slot, 8) || !group_has_texture(sg, nm::HASH_DIFFUSE_TEX) || group_has_texture(sg, GL_EMISSIVE_TEX) {
                continue;
            }
            self.mats.push(GlowMat { far, slot, old, new: [0usize; GLOW_STEPS.len()] });
        }
        self.sgs = sgs.to_vec();
        if !self.mats.is_empty() {
            self.stage = 4;
        }
    }

    /// Builds one missing material for level `k`. Some(true) = all there, None = failed.
    fn fill(&mut self, k: usize, map: usize, white: usize, spec2: usize) -> Option<bool> {
        let tpls = GLOW_TPLS.lock().clone();
        let &(_, t, strength, all, paint) = GLOW_STEPS.get(k)?;
        let tpl = tpls.get(t).copied().or(tpls.first().copied())?;
        let Some(i) = self.mats.iter().position(|m| m.new[k] == 0) else { return Some(true) };
        let m = &self.mats[i];
        // The slot must still hold what the material is copied from.
        let held = gl_rd::<usize>(m.slot).is_some_and(|c| c == m.old || (c != 0 && m.new.contains(&c)));
        let made = if held { glow_make(m.old, tpl, strength, if paint { white } else { 0 }, if all { white } else { map }, spec2) } else { None };
        match made {
            Some(p) => {
                let mut src = GLOW_SRC.lock();
                if src.len() >= 512 {
                    src.drain(..256);
                }
                src.push((p, gl_rd::<usize>(m.old + nm::SHADER_TEMPLATE).unwrap_or(0)));
                drop(src);
                let rays = f32::from_bits(NATIVE_GLOW_RAYS.load(core::sync::atomic::Ordering::Relaxed));
                if rays < 1.0 && rd_install() {
                    match glow_make(m.old, tpl, strength.min(50.0) * rays, if paint { white } else { 0 }, if all { white } else { map }, spec2) {
                        Some(q) => rd_add(p, q, tpl),
                        None => crate::log!("glow: no dimmer copy for the rays of {p:#x}, they get all of it"),
                    }
                }
                self.mats[i].new[k] = p;
            }
            None if m.far => {
                crate::log!("glow: a far material could not be made (slot held {held}); it keeps the skin");
                self.mats.remove(i);
            }
            None => return None,
        }
        Some(false)
    }
}

impl NativePedMeshSwap {
    /// The medium and low detail materials our mesh is drawn with at a distance.
    fn glow_far_sgs(&self) -> Vec<usize> {
        let mut v = Vec::new();
        if NATIVE_LOD_SLOTS.load(core::sync::atomic::Ordering::Relaxed) {
            for sg in self.saved_lods.iter().flat_map(lod_slot_sgs) {
                if !self.host_sgs.contains(&sg) && !v.contains(&sg) {
                    v.push(sg);
                }
            }
        }
        v
    }

    fn glow_on(&self) -> bool {
        self.glow.as_ref().is_some_and(|x| x.shown != 0)
    }

    /// Keeps the shown glow's group on the character's ray tracing list.
    fn glow_list(&mut self) {
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
        let dh = self.comp_guard.draw_handler;
        let Some(x) = self.glow.as_mut().filter(|x| x.stage == 4 && x.shown != 0 && x.shown as usize <= GLOW_STEPS.len()) else { return };
        if !NATIVE_GLOW_LIST.load(Relaxed) || !plausible(dh) {
            return;
        }
        let k = x.shown as usize - 1;
        let skins: Vec<usize> = x.mats.iter().map(|m| m.old).collect();
        let mut mats: Vec<usize> = x.mats.iter().map(|m| m.new[k]).filter(|&p| p != 0).collect();
        if NATIVE_GLOW_GUARD.load(Relaxed) {
            let made: Vec<(usize, usize)> = x.mats.iter().map(|m| (m.slot, m.new[k])).collect();
            let worn = glow_worn(&x.sgs, &self.host_sgs, &made);
            if worn.is_empty() {
                // Once for each outfit change, the first 20 times.
                static SAID: AtomicU32 = AtomicU32::new(0);
                static LAST: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
                let now = self.host_sgs.first().copied().unwrap_or(0) ^ x.sgs.first().copied().unwrap_or(0).rotate_left(7);
                if LAST.swap(now, Relaxed) != now && SAID.fetch_add(1, Relaxed) < 20 {
                    crate::log!("glow: ray tracing list left alone until the glow is on the outfit worn now (its {} old materials say groups {:?}) (native_glow_guard)", mats.len(), mats.iter().map(|&m| glow_group(m)).collect::<Vec<_>>());
                }
                return;
            }
            mats = worn;
        }
        let Some((list, miss)) = glow_unmarked(dh, &skins, &mats) else {
            x.list.0 += 1;
            if x.list.0 == 300 {
                let g = |v: &[usize]| v.iter().map(|&m| glow_group(m)).collect::<Vec<_>>();
                crate::log!("glow: the ray tracing list is not as expected and is left alone: list {:x?}, groups skin {:?} glow {:?}", glow_list_of(dh), g(&skins), g(&mats));
            }
            return;
        };
        for &g in &miss {
            let at = list + g as usize / 32 * 4;
            if gl_writable(at, 4) {
                // SAFETY: a live u32 of the list, checked above. The game reads it once a frame and adds marks itself.
                unsafe { AtomicU32::from_ptr(at as *mut u32) }.fetch_or(1 << (g % 32), Relaxed);
            }
        }
        if !miss.is_empty() {
            x.list.1 += 1;
            if x.list.1 <= 40 {
                let s: Vec<_> = skins.iter().map(|&m| glow_group(m)).collect();
                crate::log!("glow: ray tracing list: group {miss:?} put on it ({}. time, skin's groups {s:?})", x.list.1);
            }
        }
    }

    /// One small step a tick: nothing at all until F3 is pressed.
    fn glow_step(&mut self, g: &Game<'_>) {
        let want = GLOW_TEST.load(core::sync::atomic::Ordering::Relaxed);
        if self.glow_path.is_empty() || self.color_wait > 0 || self.live_test != 0 || (self.glow.is_none() && want == 0) {
            return;
        }
        if let Some(x) = self.glow.as_mut().filter(|x| !x.sgs.is_empty() && x.sgs != self.host_sgs) {
            // Another outfit. Wait until our textures are on it, then start over there. The old
            // outfit's slots are left alone: the game may have freed them.
            if !self.tex_bound || self.host_sgs.is_empty() {
                return;
            }
            crate::log!("glow: new outfit, {} -> {} groups, starting over (stage {})", x.sgs.len(), self.host_sgs.len(), x.stage);
            x.sgs.clear();
            let mut last = core::mem::take(&mut x.mats);
            x.past.append(&mut last);
            let extra = x.past.len().saturating_sub(32);
            x.past.drain(..extra);
            (x.stage, x.shown, x.seen) = (2, 0, 100);
        }
        if let Some(x) = self.glow.as_mut().filter(|x| x.stage == 4 && x.shown == want && x.seen < 121) {
            x.seen += 1;
            if want != 0 && (x.seen == 1 || x.seen == 120) {
                for m in &x.mats {
                    let new = m.new.get(want as usize - 1).copied().unwrap_or(0);
                    let r = gl_rd::<usize>(new + 0x30).and_then(gl_rd::<[u64; 4]>).unwrap_or_default();
                    crate::log!("glow: check {}: slot holds ours {}, frame stamps {:x} {:x}", x.seen, gl_rd::<usize>(m.slot) == Some(new), r[1], r[3]);
                }
                let (made, used) = rd_counts();
                crate::log!("glow: check {}: dimmer copies for the rays: {made} made, used {used} times so far", x.seen);
            }
        }
        if self.glow.as_ref().is_some_and(|x| x.stage == 9 || (x.stage == 4 && x.shown == want)) {
            return;
        }
        if self.host_sgs.is_empty() || self.render_data_moved() {
            return;
        }
        let mut gl = self.glow.take().unwrap_or_else(|| alloc::boxed::Box::new(Glow { stage: 0, img: (0, 0), wins: Vec::new(), wi: 0, pos: 0, mats: Vec::new(), sgs: Vec::new(), past: Vec::new(), shown: 0, seen: 99, retry: 0, no: Default::default(), cost: (0, 0, 0), list: (0, 0) }));
        match gl.stage {
            0 => {
                if glow_texture(g, &self.glow_path).is_err() || glow_texture(g, "").is_err() || glow_texture(g, "white").is_err() {
                    crate::log!("glow: no usable emission map ({}), no glow for this avatar", self.glow_path);
                    gl.stage = 9;
                } else {
                    gl.start(&self.host_sgs);
                }
            }
            1 => gl.scan(),
            5 => {
                gl.seen += 1;
                if gl.seen > 400 {
                    crate::log!("glow: looking again ({} of 6)", gl.retry);
                    (gl.seen, gl.wi) = (0, 0);
                    gl.start(&self.host_sgs);
                }
            }
            2 => {
                let t = [glow_texture(g, &self.glow_path), glow_texture(g, "white"), glow_texture(g, "")];
                gl.seen += 1;
                if t.iter().any(|t| t.is_err()) || gl.seen > 900 {
                    crate::log!("glow: textures not usable {t:x?}, no glow for this avatar");
                    gl.stage = 9;
                } else if let [Ok(Some(map)), Ok(Some(white)), Ok(Some(spec2))] = t {
                    let _ = (map, white, spec2);
                    let far = self.glow_far_sgs();
                    gl.build(&self.host_sgs, &far);
                    crate::log!("glow: {} materials to do, {} of them for the distance {far:x?}", gl.mats.len(), gl.mats.iter().filter(|m| m.far).count());
                    if gl.stage == 9 {
                        crate::log!("glow: could not be built, no glow for this avatar");
                    }
                }
            }
            4 if want != 0 && gl.mats.iter().any(|m| m.new[want as usize - 1] == 0) => {
                let t = [glow_texture(g, &self.glow_path), glow_texture(g, "white"), glow_texture(g, "")];
                if let [Ok(Some(map)), Ok(Some(white)), Ok(Some(spec2))] = t {
                    if gl.fill(want as usize - 1, map, white, spec2).is_none() {
                        crate::log!("glow: level {want} could not be built, glow off for this outfit");
                        gl.show(0);
                        gl.stage = 9;
                    }
                }
            }
            4 => {
                let n = gl.show(want);
                crate::log!("glow test {want} shown ({}) on {n} of {} materials", glow_name(want), gl.mats.len());
                gl.seen = 0;
            }
            _ => {}
        }
        self.glow = Some(gl);
    }
}


/// 12-22 (toml native_far_copy, default on): the far-safe slots go on a second copy of the face part, for the
/// medium and low detail slots only.
pub static NATIVE_FAR_COPY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

fn far_of(made: &[(usize, usize)], idx: usize) -> usize {
    made.iter().find(|x| x.0 == idx).map_or(0, |x| x.1)
}

// far-copy-bytes begin
/// The built vertex bytes with the blend indices (channel 20) moved, and how many were.
fn far_copy_bytes(b: &BuiltSoaVb, stride: usize, moves: &[(u16, u16)]) -> Option<(Vec<u8>, usize)> {
    let (at, n) = (b.channel_offsets[20] as usize, b.vert_count as usize);
    let w = match stride { 4 => 1usize, 8 => 2, 16 => 4, _ => return None };
    if at < 128 || at + n * stride > b.bytes.len() || moves.is_empty() { return None; }
    if w == 1 && moves.iter().any(|m| m.0 > 255 || m.1 > 255) { return None; }
    let mut out = b.bytes.clone();
    let mut hit = 0;
    for e in out[at..at + n * stride].chunks_exact_mut(w) {
        let mut v = [0u8; 4];
        v[..w].copy_from_slice(e);
        let k = u32::from_le_bytes(v);
        if let Some(m) = moves.iter().find(|m| m.0 as u32 == k) {
            e.copy_from_slice(&(m.1 as u32).to_le_bytes()[..w]);
            hit += 1;
        }
    }
    (hit > 0).then_some((out, hit))
}
// far-copy-bytes end

// scenes begin
impl NativePedMeshSwap {
    /// 12-24: whether the character wears a finished outfit without the pieces our mesh sits on. An outfit that is still
    /// being built or loaded (no list, or most pieces without their near mesh) is not a "yes": waiting is right then.
    pub fn outfit_lacks_us(&self, ped: &Ped<'_>) -> bool {
        let want: Vec<[usize; 2]> = self.parts.iter().map(|p| [p.drawable, p.private_entry.map_or(p.drawable, |(_, d)| d)]).collect();
        lacks_pieces(&render_data_ptrs(ped_draw_handler(ped)), &want)
    }
}

fn lacks_pieces(rds: &[usize], want: &[[usize; 2]]) -> bool {
    let mut built = false;
    for &r in rds {
        let cc = rd_chk::<u32>(r + nm::RD_COMP_COUNT).unwrap_or(0) as usize;
        let ep = rd_chk::<usize>(r + nm::RD_COMP_ENTRIES).unwrap_or(0);
        if !(2..=MAX_PED_COMPONENTS).contains(&cc) || !plausible(ep) {
            return false;
        }
        let hd: Vec<usize> = (0..cc).filter_map(|i| rd_chk::<usize>(ep + i * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_HD)).filter(|p| plausible(*p)).collect();
        if hd.len() * 2 < cc {
            return false;
        }
        if want.iter().all(|w| hd.iter().any(|p| w.contains(p))) {
            return false;
        }
        built = true;
    }
    built
}

/// 12-24: a character's outfit in a few words, for the scene log.
pub fn outfit_short(dh: usize) -> String {
    use core::fmt::Write;
    let mut o = String::new();
    if dh == 0 {
        return String::from("not drawn");
    }
    for &r in render_data_ptrs(dh).iter().take(2) {
        let cc = rd_chk::<u32>(r + nm::RD_COMP_COUNT).unwrap_or(0) as usize;
        let ep = rd_chk::<usize>(r + nm::RD_COMP_ENTRIES).unwrap_or(0);
        let _ = write!(o, "{cc} parts");
        if !plausible(ep) || !(2..=MAX_PED_COMPONENTS).contains(&cc) {
            o.push_str(" (not built) ");
            continue;
        }
        o.push_str(" [");
        for i in 0..cc.min(24) {
            let _ = write!(o, "{:x} ", rd_chk::<usize>(ep + i * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_HD).unwrap_or(0) & 0xff_ffff);
        }
        o.push_str("] ");
    }
    o
}
// scenes end

/// 12-24: the outfit entries whose near mesh has exactly `points[0]` and `points[1]` points (the game's body pieces), in every
/// outfit list of the character. None while a list is not built, a piece is missing or not loaded, or our own mesh is there.
pub fn hosts_on(dh: usize, points: [u32; 2]) -> Option<[usize; 2]> {
    if !plausible(dh) {
        return None;
    }
    let mut out = None;
    for r in render_data_ptrs(dh) {
        let cc = rd_chk::<u32>(r + nm::RD_COMP_COUNT)? as usize;
        let ep = rd_chk::<usize>(r + nm::RD_COMP_ENTRIES).filter(|p| plausible(*p))?;
        if !(2..=MAX_PED_COMPONENTS).contains(&cc) {
            return None;
        }
        let mut got = [usize::MAX; 2];
        for i in 0..cc {
            let n = near_points(ep + i * nm::COMP_ENTRY_STRIDE + nm::COMP_DRW_HD).unwrap_or(0);
            for k in 0..2 {
                if n == points[k] && got[k] == usize::MAX {
                    got[k] = i;
                }
            }
        }
        if got.contains(&usize::MAX) {
            return None;
        }
        out = out.or(Some(got));
    }
    out
}

fn near_points(slot: usize) -> Option<u32> {
    let p = |a: usize| rd_chk::<usize>(a).filter(|p| plausible(*p));
    let geom = p(p(p(p(p(slot)? + nm::DRAWABLE_LODS)? + nm::LOD_MODELS)?)? + nm::MODEL_GEOMS)?;
    let gd = inspect_geometry(rd_chk::<usize>(geom)?)?;
    let vcl = p(gd.vb + nm::VB_CHANNEL_LAYOUT)?;
    Some(rd_chk::<u32>(vcl + nm::VCL_VERT_COUNT)? >> 10)
}

/// 12-27: a picture from a `.tex` file with its colours as they are, for the game's menus.
pub fn tex_plain(g: &Game<'_>, name: &str, path: &str) -> Option<RuntimeTexture> {
    tex_from_file(g, name, path, false)
}

/// 12-27: copies `out.len()` bytes from `addr`. False when any of it isn't there (any more); never faults.
fn nm_copy(addr: usize, out: &mut [u8]) -> bool {
    use core::sync::atomic::Ordering::Relaxed;
    type Rpm = unsafe extern "system" fn(isize, *const u8, *mut u8, usize, *mut usize) -> i32;
    if out.is_empty() {
        return true;
    }
    let mut f = NMQ_RPM.load(Relaxed);
    if f == 0 {
        // SAFETY: looks up an export of kernel32 by name.
        f = unsafe { viper_rt::win32::resolve_proc("kernel32.dll", "ReadProcessMemory") }.map(|p| p as usize).unwrap_or(1);
        NMQ_RPM.store(f, Relaxed);
    }
    if f <= 1 {
        if !nm_is_readable(addr, out.len()) {
            return false;
        }
        // SAFETY: tried right before.
        unsafe { core::ptr::copy_nonoverlapping(addr as *const u8, out.as_mut_ptr(), out.len()) };
        return true;
    }
    // SAFETY: kernel32's ReadProcessMemory; it copies or fails, it never faults on a bad source.
    let rpm: Rpm = unsafe { core::mem::transmute(f) };
    let mut got = 0usize;
    unsafe { rpm(-1, addr as *const u8, out.as_mut_ptr(), out.len(), &mut got) != 0 && got == out.len() }
}

mod clothnorm212 {
// Stand-In generic authored cloth normal groups. Install-time only, no game pointers.
use alloc::vec::Vec;
type V = [f32;3];
pub const MIN_DOT_SQUARED: f32 = 0.998001; // cos^2(~2.56 degrees), retain hard splits
const MAX_CLASSES_PER_EXACT_POSITION: usize = 32;
fn same(a:Option<V>,b:Option<V>)->bool {
    let (Some(a),Some(b))=(a,b) else{return false};
    let norm=|v:V|v[0]*v[0]+v[1]*v[1]+v[2]*v[2];
    let (x,y)=(norm(a),norm(b));
    if !(0.25..=4.0).contains(&x) || !(0.25..=4.0).contains(&y) {return false;}
    let dot=a[0]*b[0]+a[1]*b[1]+a[2]*b[2];
    dot>0.0 && dot*dot>=MIN_DOT_SQUARED*x*y
}
/// Separate *lighting* groups. Actual GLB geometry, skin influences, topology and simulation nodes
/// remain unchanged. Exact-position UV duplicates weld if their authored normals agree. Comparing
/// to the first representative avoids transitive chains that could join opposite material sides.
/// Missing/malformed normal: keep its corner separate. More than 32 classes at one position:
/// preserve remaining corners as separate (bounded adversarial install cost).
pub fn groups(corners:&[(V,Option<V>)])->(Vec<u32>,Vec<V>,usize) {
    let mut order:Vec<usize>=(0..corners.len()).collect();
    let key=|i:usize|corners[i].0.map(|x|x.to_bits());
    order.sort_unstable_by_key(|&i|(key(i),i));
    let mut assigned=alloc::vec![0u32;corners.len()];
    let mut places=Vec::<V>::new();
    let mut reps:Vec<(Option<V>,u32)>=Vec::new();
    let mut prev=None;
    let mut unique=0usize;
    for id in order {
        let p=key(id);
        if prev!=Some(p) {
            reps.clear();prev=Some(p);unique+=1;
        }
        let n=corners[id].1;
        let same=if reps.len()<MAX_CLASSES_PER_EXACT_POSITION {reps.iter().find(|(k,_)|same(n,*k)).map(|(_,g)|*g)} else {None};
        let g=if let Some(g)=same{g}else{
            let g=places.len() as u32;places.push(corners[id].0);
            if reps.len()<MAX_CLASSES_PER_EXACT_POSITION {reps.push((n,g));}
            g
        };
        assigned[id]=g;
    }
    let splits=places.len().saturating_sub(unique);
    (assigned,places,splits)
}


}

// Stand-In: weather estimates a shared outdoor breeze; no game wind vector is available.
// No allocations, entity reads, random state or per-vertex work in this module.
mod envwind_next {
    pub type V = [f32;3];
    pub const ZERO: V = [0.0;3];
    pub const SENSE_MS:u64=80;
    pub const EXPOSURE_MS:u64=400;
    pub const MAX_GAP:u64=250;
    pub fn finite(v:V)->bool {v.iter().all(|x|x.is_finite())}
    fn sized(v:V,cap:f32)->V {
        let l2=v.iter().map(|x|x*x).sum::<f32>();
        if !l2.is_finite(){return ZERO}
        if l2>cap*cap {let k=cap/super::spr_sqrt(l2);v.map(|x|x*k)}else{v}
    }
    fn wave(now:u64,period:u64,offset:u64)->f32 {
        let t=((now%period+offset)%period) as f32/period as f32;
        let x=1.0-(2.0*t-1.0).abs();
        2.0*x*x*(3.0-2.0*x)-1.0
    }
    // Same weather and clock = same world breeze for every avatar, not per-part noise.
    pub fn ambient(now:u64, speed:f32)->V {
        if !speed.is_finite() || speed<=0.0{return ZERO}
        let g=(0.70+0.19*wave(now,7300,1250)+0.11*wave(now,3100,450))*speed.min(10.0);
        [g*(0.56+0.62*wave(now,39800,2340)),g*(0.37+0.62*wave(now,27100,3900)),g*0.055*wave(now,6900,1500)]
    }
    // Named 1.0.2.1 weather.xml entries, verified against the Kerosene catalog.
    // Values are Stand-In exposure coefficients, not native precipitation rates.
    pub(super) fn rdna_weather(hash: u32) -> Option<(f32, f32)> {
        match hash {
            0xcf3a0f21|0x8063d721|0x57f53c65|0x4c624f34|0x744768b7|0x5ebc0df0|0x9033ff87|0xe7392360|0x4965bb04|0x065b91ae|0xc8702166|0x84afb8dc|0x03b6a39b|0x5c46ef51|0xa710cc6b|0xa12d089e|0x03f7cf58|0xb6d609db|0x939fde02|0x194e77f6|0xf0d2dfee|0xa16949be|0x8c065e51|0x0f245231|0xa0730cc0|0x1fef95b5|0x73e28c8a|0x43f7d610|0x5f207315|0xa981634b|0x4329ef95|0xe6bd6234 => Some((0.00, 2.10)),
            0x1a537e25|0x42e1b4e4|0x7fd1ed76|0x67523c6f|0x748a55e2 => Some((0.31, 3.30)),
            0x45fe30ac|0x29fedf36|0xfb24bc2d|0x8a190ddb|0x36b0ae4d|0xffd5d8b7|0x15e652cd|0x33001e02|0x28591695|0x4049fa3a|0xabf218ce|0xc804e97e|0x414ea9a1|0xc9fdcc1f|0x09a18f8e|0x8a3bc54c|0xd7247f6a|0x01596b6e|0x4686f736|0x92b2c984 => Some((0.62, 4.40)),
            0x4c70f697|0x5f161be1|0x69826357|0x638b5a04|0x58882776|0x3fd1fe72 => Some((0.84, 5.30)),
            0x2f55e2be|0x53c9e2f1|0xb277204a|0x2fa24e77 => Some((0.92, 5.50)),
            0xc989b7ca|0x06695aa4|0x03653f47|0x2ceddaa8|0xf5d36c70|0x48277893|0x504870d9|0x0b40af36|0x2392c7ac => Some((1.00, 8.00)),
            0x65579a43|0xd3219601|0xcf40f840|0x84fd42dc|0x5b0fc684|0xce56f454|0x12704df4|0x437ddd7d => Some((0.72, 6.60)),
            0xfa4d667f|0x770d508e|0xcae7fd46 => Some((1.00, 7.60)),
            _ => None,
        }
    }

    pub fn weather_speed(w:u32)->f32 {
        if let Some((_, speed)) = rdna_weather(w) {return speed;}
        use crate::weather::*;
        match w { SUNNY=>1.8,CLEAR=>2.1,MISTY|FOG=>0.65,CLOUDS=>2.8,OVERCAST=>3.1,DARK_OVERCAST=>4.0,
            DRIZZLE=>3.3,SHOWER=>4.4,RAIN=>5.5,THUNDER=>6.6,THUNDERSTORM=>7.6,HAIL=>6.7,HURRICANE|SANDSTORM=>9.0,_=>0.0 }
    }
    pub type Exposure=(u32,u32,f32,bool,bool); // previous, next, blend, interior, vehicle
    #[derive(Clone,Copy,Default)]
    pub struct SensorCache { pub last:Option<u64>, pub value:Option<Exposure> }
    impl SensorCache {
        pub fn due(&self,now:u64)->bool {self.last.is_none_or(|t|now<t || now-t>=EXPOSURE_MS)}
    }
    #[derive(Clone,Copy,Default)]
    pub struct Air {pub strength:f32,pub last_sample:Option<u64>,last_frame:Option<u64>,last_pos:V,velocity:V,filtered:V}
    impl Air {
        pub fn configure(&mut self,on:bool,gain:f32) {
            let next=if on && gain.is_finite(){gain.clamp(0.,1.5)}else{0.};
            if next<=0. && self.strength>0.{self.reset()}
            self.strength=next;
        }
        pub fn reset(&mut self){let gain=self.strength;*self=Self::default();self.strength=gain;}
        pub fn frame_active(&self, now:u64)->Option<V>{
            if self.strength<=0. || self.last_frame!=Some(now) || self.filtered==ZERO {None}else{Some(self.filtered)}
        }
        pub fn for_fur(&self,now:u64)->V{if self.strength>0. && finite(self.filtered) && self.last_frame.is_some_and(|t|now>=t && now-t<=SENSE_MS){self.filtered}else{ZERO}}
        pub fn motion_due(&self,now:u64)->bool{self.last_sample.is_none_or(|t|now<t||now-t>=SENSE_MS)}
        /// Records *measured* world velocity, not d(position)/dt. Position only rejects warps.
        pub fn motion(&mut self,now:u64, pos:V,vel:V)->bool{
            if !finite(pos)||!finite(vel)||vel.iter().any(|v|v.abs()>120.) {self.reset();return false}
            let broken=self.last_sample.is_none_or(|t|{
                if now<t||now-t>MAX_GAP{return true}
                let dt=(now-t) as f32*0.001;
                let dist2=(0..3).map(|k|(pos[k]-self.last_pos[k])*(pos[k]-self.last_pos[k])).sum::<f32>();
                // A measured fast fall is valid motion. Reject displacement inconsistent with the reported speed.
                let speed = super::spr_sqrt(vel.iter().map(|v| v*v).sum::<f32>());
                let allowed = 1.75 + speed.max(14.)*dt;
                dist2 > allowed*allowed
            });
            if broken {self.reset()}
            self.last_sample=Some(now);self.last_pos=pos;
            // Vertical speed matters for a jump, but should not stand fur on end in a fall.
            self.velocity=sized([vel[0],vel[1],0.35*vel[2]],10.0);
            if broken{self.last_frame=Some(now)}
            broken
        }
        pub fn tick(&mut self,now:u64,exposure:Option<Exposure>){
            if self.strength<=0.{return}
            let Some((from,to,blend,indoors,vehicle))=exposure else {self.reset();return};
            if vehicle||!blend.is_finite(){self.reset();return}
            let Some(t)=self.last_frame else {self.last_frame=Some(now);return};
            if now<t || now-t>MAX_GAP || self.last_sample.is_none_or(|s|now<s || now-s>MAX_GAP) {self.reset();return}
            let dt=(now-t) as f32*0.001; self.last_frame=Some(now);
            if dt<=0.{return}
            let a=if indoors{ZERO}else{
                let v=weather_speed(from);ambient(now,v+(weather_speed(to)-v)*blend.clamp(0.,1.))
            };
            // Normalised relative air: a fast sprint reaches about one unit. Exposure is smoothed
            // over ~180 ms; vehicle/cutscene/replacement/teleport suspensions clear it immediately.
            let target=sized([0,1,2].map(|k|(a[k]-self.velocity[k])/8.),1.).map(|x|x*self.strength);
            let k=dt/(0.18+dt);
            self.filtered=[0,1,2].map(|i|self.filtered[i]+(target[i]-self.filtered[i])*k);
            if target==ZERO && self.filtered.iter().all(|x|x.abs()<0.00015){self.filtered=ZERO}
        }
    }
    /// Tip increment per fixed step per unit of filtered air, modulated by the existing elastic scale.
    /// Zero for unauthored kinds, unsafe aliases, pins, their ancestors, face and finger channels.
    pub fn joint_step(kind:u8,l:f32,elastic:f32,heavy:bool,eligible:bool,dt:f32)->f32{
        if !eligible || !l.is_finite() || !elastic.is_finite() || l<=0.0001 || !dt.is_finite() || dt<=0.{return 0.}
        let ratio=match kind{0=>0.14,1=>0.23,2=>0.53,3=>0.30,4=>0.13,_=>return 0.};
        // Weighted wing/tail solver uses its own restoring force, not VRM's joint.stiff.
        let r=if heavy{ratio*0.60}else if kind==4{ratio}else{ratio*1.45};
        (elastic.abs().clamp(0.05,5.0)*r*dt).min(l.clamp(0.,0.7)*if heavy{0.035}else{0.072})
    }
    // Long chains inherit motion from ancestors: decay the per-link EXTRA load rather than
    // amplifying a 50-link tail or a hair strand fifty times. Computed only at import.
    pub fn chain_gain(depth:u8)->f32{let x=1.0+0.32*(depth as f32);1.0/(x*x)}
    /// The cloth integrator takes acceleration in m/s^2, unlike the native joint integrators.
    pub fn cloth_delta(air:V,dt2:f32)->V {air.map(|x|x*(2.8*dt2))}
}

impl NativePedMeshSwap {
    fn exposure_log_due(&mut self, lane: usize, now: u64) -> bool {
        let last = &mut self.exposure_log_at[lane];
        if last.is_some_and(|t| now >= t && now - t < 5000) { return false; }
        *last = Some(now);
        true
    }

    pub fn log_exposure_profile(
        &mut self, now: u64, asset: &str, slot: Option<usize>, stamp: bool,
        wind: Option<bool>, strength: Option<f32>, wet: Option<f32>,
    ) {
        if self.exposure_log_due(0, now) {
            crate::log!("SI_EXPOSURE profile entity={:#x} asset={asset} slot={slot:?} stamped={stamp} wind={wind:?} strength={strength:?} wet={wet:?}", self.entity);
        }
    }

    /// Per-installed-avatar option. Missing profile, NaN, zero strength, or an explicit disable is off.
    pub fn set_avatar_wind(&mut self,enabled:bool,strength:f32){self.env_air.configure(enabled,strength);}
    /// Read-only, bounded per-ped cache shared by opt-in visuals and physics; never changes game weather.
    pub fn avatar_environment_sample(&mut self,g:&Game<'_>,ped:&Ped<'_>,now:u64)->Option<envwind_next::Exposure>{
        if self.entity!=ped.entity().address(){return None}
        if self.env_exposure.due(now) {
            self.env_exposure.last=Some(now);
            self.env_exposure.value=(||{
                let interior=match ped.entity().interior() {
                    Ok(value) => value.is_some(),
                    Err(err) => {
                        if self.exposure_log_due(1, now) { crate::log!("SI_EXPOSURE sensor entity={:#x} rejected: interior query {:?}", self.entity, err); }
                        return None;
                    }
                };
                let vehicle=match ped.vehicle() {
                    Ok(value) => value.is_some(),
                    Err(err) => {
                        if self.exposure_log_due(1, now) { crate::log!("SI_EXPOSURE sensor entity={:#x} rejected: vehicle query {:?}", self.entity, err); }
                        return None;
                    }
                };
                let w=g.weather_state();
                if self.exposure_log_due(1, now) {
                    crate::log!("SI_EXPOSURE sensor entity={:#x} from={:#010x} to={:#010x} blend={:?} interior={interior} vehicle={vehicle}", self.entity,w.from,w.to,w.blend);
                }
                // Unknown weather IDs are not guessed. A finite unknown->unknown blend still permits
                // real motion-relative air but has zero ambient breeze and no implied precipitation.
                w.blend.is_finite().then_some((w.from,w.to,w.blend.clamp(0.,1.),interior,vehicle))
            })();
        }
        self.env_exposure.value
    }
    /// Two-wheel vehicles use the same distinction as the existing wing pose code.
    fn wind_exposure<'g>(
        &mut self, g:&Game<'_>, ped:&'g Ped<'g>, now:u64,
    ) -> (Option<envwind_next::Exposure>, Option<crate::Vehicle<'g>>) {
        let sample = self.avatar_environment_sample(g,ped,now);
        if !sample.is_some_and(|(_,_,_,_,vehicle)|vehicle) {return (sample,None);}
        let bike = ped.vehicle().ok().flatten().filter(|v|v.wheel_count().ok()==Some(2));
        let outside = sample.map(|(a,b,x,interior,vehicle)|(a,b,x,interior,vehicle && bike.is_none()));
        (outside,bike)
    }

    pub fn sample_avatar_wind(&mut self,g:&Game<'_>,ped:&Ped<'_>,now:u64,allowed:bool) {
        use core::sync::atomic::Ordering::Relaxed;
        if self.env_air.strength<=0. {return}
        let trace = self.exposure_log_due(2, now);
        if !allowed || self.entity!=ped.entity().address() || !NATIVE_SPRINGS.load(Relaxed) || SPRINGS_FAR.load(Relaxed) {
            if trace { crate::log!("SI_EXPOSURE wind entity={:#x} skipped: scene/entity/springs/far gate (allowed={allowed} same_entity={} springs={} far={})", self.entity,self.entity==ped.entity().address(),NATIVE_SPRINGS.load(Relaxed),SPRINGS_FAR.load(Relaxed)); }
            self.env_air.reset();return
        }
        if !self.parts.iter().filter_map(|p|p.springs.as_ref()).any(|s|s.wind_eligible && (s.last==0||now.saturating_sub(s.last)>=12)){if trace { crate::log!("SI_EXPOSURE wind entity={:#x} skipped: no eligible spring update",self.entity); } return}
        let (mut sensed,bike)=self.wind_exposure(g,ped,now);
        if sensed.is_none_or(|(_,_,_,_,vehicle)|vehicle){if trace { crate::log!("SI_EXPOSURE wind entity={:#x} skipped: unavailable exposure or vehicle {sensed:?}",self.entity); } self.env_air.reset();return}
        if self.env_air.motion_due(now) {
            let velocity = match bike { Some(ref v) => v.velocity(), None => ped.entity().velocity() };
            let (Ok(p),Ok(v))=(ped.position(),velocity)else{self.env_air.reset();return};
            let prior=self.env_air.last_sample.is_some();
            let warp=self.env_air.motion(now,[p.x,p.y,p.z],[v.x,v.y,v.z]);
            if warp && prior {self.env_exposure.last=None;sensed=self.wind_exposure(g,ped,now).0;}
        }
        self.env_air.tick(now,sensed);
        if trace { crate::log!("SI_EXPOSURE wind entity={:#x} sampled exposure={sensed:?} two_wheel={}",self.entity,bike.is_some()); }
    }
}


mod avatar_quality{
// Camera distance is scaled by vertical FOV; cinematic closeups and player always full quality.
pub fn interval(enabled:bool,npc:bool,scene:bool,cam:[f32;3],ped:[f32;3],fov:f32)->u64{
    if !enabled || !npc || scene || !fov.is_finite() || !(35.0..=110.0).contains(&fov) ||
        !cam.iter().chain(ped.iter()).all(|x|x.is_finite() && x.abs()<100000.) {return 0;}
    let a=cam[0]-ped[0];let b=cam[1]-ped[1];let c=cam[2]-ped[2];
    let d2=a*a+b*b+c*c;
    // Never attenuate within 6 metres, even at very wide angles.
    let scale=(60./fov).max(1.);
    if d2>=(18.*scale)*(18.*scale){64}
    else if d2>=(6.*scale)*(6.*scale){33}
    else{0}
}
#[derive(Default)]pub struct Schedule {pub stride:u64, next:u64, prev:u64, pub refresh:bool}
impl Schedule{
    pub fn due(&mut self,now:u64,reset:bool)->bool{
        let ok=reset || self.stride==0 || self.prev!=self.stride || now>=self.next || self.next.saturating_sub(now)>self.stride;
        self.prev=self.stride;self.refresh=ok;if ok{self.next=now.saturating_add(self.stride)}ok
    }
}

}

impl NativePedMeshSwap{
    fn tick_adaptive_quality(&mut self,npc:bool,scene:bool,cam:[f32;3],fov:f32,at:Option<[f32;3]>){
        let stride=at.map_or(0,|p|avatar_quality::interval(self.adaptive_secondary,npc,scene,cam,p,fov));
        if stride==self.adaptive_last{return;}
        self.adaptive_last=stride;
        for p in &mut self.parts{
            if let Some(sp)=p.springs.as_mut(){
                // Never decimate an arm membrane; never change spring integration, anchors, face or their output.
                sp.cosmetic_cadence.stride=if sp.cloth.is_some(){0}else{stride};
            }
        }
    }
}

mod weather_response{
// Stand-In: cosmetic exposure only. No game weather or physics is written.
pub const TIERS: [(f32,f32);3]=[(0.10,0.05),(0.51,0.45),(0.84,0.78)];
#[derive(Default)]
pub struct WetState { pub level:f32,pub tier:u8, pub last:u64, pos:Option<[f32;3]> }
pub fn gain(v:f32)->f32 {if v.is_finite(){v.clamp(0.,1.)}else{0.}}
pub fn advance_tier(level:f32,mut t:u8)->u8{
    t=t.min(3);while t<3 && level>=TIERS[t as usize].0 {t+=1;}
    while t>0 && level<=TIERS[t as usize-1].1 {t-=1;}t
}
impl WetState{
    pub fn step(&mut self, now:u64, pos:Option<[f32;3]>, rain:f32, in_water:bool, strength:f32)->u8 {
        let p=pos.filter(|p|p.iter().all(|v|v.is_finite()));
        let reset=self.last==0 || now<self.last || now.saturating_sub(self.last)>2500 ||
            p.zip(self.pos).map_or(true,|(a,b)| (a[0]-b[0])*(a[0]-b[0])+(a[1]-b[1])*(a[1]-b[1])+(a[2]-b[2])*(a[2]-b[2])>625.);
        let strength = gain(strength);
        if reset || strength == 0. { self.level=0.; self.tier=0; }
        if strength > 0. && p.is_some() && in_water {
            self.level = self.level.max(strength);
        } else if !reset && strength > 0. {
            let dt=now.saturating_sub(self.last).min(750) as f32*0.001;
            let target=gain(rain)*strength;
            if target>self.level {self.level=(self.level+dt/11.).min(target)}
            else{self.level=(self.level-dt/40.).max(target)}
        }
        self.tier=advance_tier(self.level,self.tier);
        self.pos=p;self.last=now;self.tier
    }
}
pub fn project_rain(sample:Option<(u32,u32,f32,bool,bool)>)->f32{
    use crate::weather::*;
    fn strength(k:u32)->Option<f32>{
        if let Some((rain, _)) = super::envwind_next::rdna_weather(k) {return Some(rain);}
        Some(match k{
        SUNNY|CLEAR|MISTY|FOG|CLOUDS|OVERCAST|DARK_OVERCAST|SANDSTORM=>0.,
        DRIZZLE=>0.31,SHOWER=>0.62,RAIN=>0.92,THUNDER=>0.62,THUNDERSTORM|HURRICANE=>1.,HAIL=>0.55,
        _=>return None,
    })}
    let Some((a,b,x,false,false))=sample else{return 0.};
    if !x.is_finite() || !(0.0..=1.0).contains(&x){return 0.;}
    match(strength(a),strength(b)){(Some(p),Some(q))=>p+(q-p)*x,
        (Some(p),_) if x==0.=>p,(_,Some(q)) if x==1.=>q,_=>0.}
}
// A different current texture is never ours. Preserve the last good tier during async loading,
// but fail dry for unavailable/failed variants and for a shader claimed by the other character.
pub fn choose_surface(base:(usize,usize),wanted:Option<(usize,usize)>,current:usize,owned_wet:bool,shared:bool,pending:bool)->Option<(usize,usize)>{
    if current!=base.1 && !owned_wet{return None;}
    if shared{return Some(base);}
    match wanted{Some(t)=>Some(t),None if pending=>None,None=>Some(base)}
}

}
#[derive(Default)]
struct AvatarWeather {
    strength:f32, ever:bool, checked:u64, wet:weather_response::WetState, base_checked:Option<RuntimeTexture>,
    // 0 ungated, 1 validated DDS, 2 validated raw, 255 unsupported. Session assets are immutable.
    kind:u8, dims:(u32,u32), tried:[bool;3], maps:[Option<RuntimeTexture>;3],
    noted:u8, restore_now:bool,last_glow:u32,last_test:u32,
    soaked_color:[Option<RuntimeTexture>;3], soaked_requested:[bool;3],
    /// The step the skin really shows. The fur coat goes by it, so both change together.
    shown_wet:u8,
}
// Request slots are not reclaimed while live shaders may still reference their views.
// The hard ceiling bounds new mappings/uploads to two complete avatars per session.
static AVATAR_RAIN_MAPS:viper_rt::sys::Mutex<Vec<(String,Option<RuntimeTexture>)>>=viper_rt::sys::Mutex::new(Vec::new());
static AVATAR_SOAKED_MAPS:viper_rt::sys::Mutex<Vec<(String,RuntimeTexture)>>=viper_rt::sys::Mutex::new(Vec::new());

/// The picture of a wet step, `None` while it is not there.
fn wet_target(dry:(usize,usize),wet:&[Option<(usize,usize)>;3],level:usize)->Option<(usize,usize)>{
    if level==0 {Some(dry)} else {wet.get(level-1).copied().flatten()}
}

fn soaked_request(g:&Game<'_>,stem:&str,level:usize)->Option<RuntimeTexture>{
    use core::sync::atomic::Ordering::Relaxed;
    if !NATIVE_DDS.load(Relaxed) || DDS_BROKEN.load(Relaxed) {return None;}
    let mut path=alloc::format!("{stem}_soaked{level}.dds");
    if level>=2 && crate::textures::dds_file(&path).is_none() {path=alloc::format!("{stem}_soaked.dds");}
    let mut all=AVATAR_SOAKED_MAPS.lock();
    if let Some((_,r))=all.iter().find(|(key,_)|key==&path){return Some(*r);}
    if all.len()>=6{return None;}
    let dry=crate::textures::dds_file(&alloc::format!("{stem}.dds"))?;
    let wet=crate::textures::dds_file(&path)?;
    if dry.bc5 || wet.bc5 || (wet.width,wet.height)!=(dry.width,dry.height){return None;}
    let key=alloc::format!("standin_soaked_{}",all.len());
    let rt=g.create_dds(&key,&path).ok()?;
    all.push((path,rt));
    Some(rt)
}

fn rain_read(path:&str,max:usize)->Option<Vec<u8>>{
    let wide:Vec<u16>=path.encode_utf16().collect();
    viper_rt::sys::read_file(&viper_rt::sys::WidePath::join(&[&wide],""),max)
}
fn rain_cap(stem:&str)->Option<(u8,u32,u32)>{
    let b=rain_read(&alloc::format!("{stem}_weather.bin"),144)?;
    if b.len()!=144 || b.get(0..4)!=Some(&b"SWET"[..]) || b[4]!=1 || b[6]!=0 || b[7]!=0{return None;}
    let w=u32::from_le_bytes(b[8..12].try_into().ok()?);let h=u32::from_le_bytes(b[12..16].try_into().ok()?);
    let ok=match b[5]{1=>[w,h].iter().all(|v|v.is_power_of_two() && (4..=2048).contains(v)),2=>(1..=256).contains(&w)&&(1..=256).contains(&h),_=>false};
    ok.then_some((b[5],w,h))
}
fn rain_request(g:&Game<'_>,stem:&str,i:usize,kind:u8,d:(u32,u32))->Option<RuntimeTexture>{
    if !(1..=3).contains(&i){return None;}
    let path=alloc::format!("{stem}_wet{i}.{}",if kind==1{"dds"}else{"tex"});
    let mut all=AVATAR_RAIN_MAPS.lock();
    if let Some(e)=all.iter().find(|e|e.0==path){return e.1;}
    if all.len()>=6{return None;}
    let name=alloc::format!("standin_rain_{:x}_{}",viper_rt::sys::now_ms()&0xffffffff,all.len());
    let t=if kind==1{
        if !NATIVE_DDS.load(core::sync::atomic::Ordering::Relaxed) || DDS_BROKEN.load(core::sync::atomic::Ordering::Relaxed){return None;}
        let f=crate::textures::dds_file(&path)?;
        if f.bc5 || (f.width,f.height)!=d {return None;} g.create_dds(&name,&path).ok()
    }else if kind==2{
        // Raw fallback is bounded at a 256² authored surface. No full-size DDS decode on the game thread.
        let bytes=rain_read(&path,8+256*256*4)?;
        if bytes.len()!=8+d.0 as usize*d.1 as usize*4 || bytes[0..4]!=d.0.to_le_bytes() || bytes[4..8]!=d.1.to_le_bytes(){return None;}
        g.create_texture(&name,d.0,d.1,&bytes[8..]).ok()
    }else{None};
    all.push((path,t));t
}
// This is the same, checked runtime texture-to-view path used in glow_texture.
// Use documented existing per-shader setter; never edit a global descriptor, texture or shader constant.
fn rain_view(g:&Game<'_>,r:RuntimeTexture)->Option<(usize,usize)>{
    checked_owned_texture_view(g,r).ok().flatten()
}
impl NativePedMeshSwap {
    pub fn set_environment_profile(&mut self,wetness_strength:f32,adaptive_secondary:bool){
        let next=weather_response::gain(wetness_strength);
        if self.avatar_weather.strength>0. && next==0. {self.avatar_weather.restore_now=true;self.avatar_weather.checked=0;}
        self.avatar_weather.strength=next;self.adaptive_secondary=adaptive_secondary;
    }

    fn rain_texture_slot(&self,sg:usize,hash:u32)->Option<(usize,u16,usize)>{
        let shaders=watch_group_shaders(sg);
        let [expected]=shaders.as_slice() else{return None;};
        let (sh,slot,current)=Self::muspo_color(sg,0,hash)?;if sh!=*expected{return None;}
        let original=self.tex_backup.slots.iter().any(|s|s.shader==sh && s.slot==slot && s.var_hash==hash);
        let ours=self.glow.as_ref().is_some_and(|x|x.stage==4 && x.sgs==self.host_sgs && x.mats.iter().any(|m|m.new.contains(&sh) &&
            self.tex_backup.slots.iter().any(|s|s.shader==m.old && s.var_hash==hash)));
        (original||ours).then_some((sh,slot,current))
    }
    fn rain_slots(&self,sg:usize)->Option<(usize,u16,usize)>{
        self.rain_texture_slot(sg,nm::HASH_SPEC_TEX)
    }

    /// `level` 0 = dry. Near and far groups, only where the skin's own dry or wet picture is found.
    fn bind_soaked_color(&mut self,g:&Game<'_>,level:usize,peer_groups:&[usize])->bool{
        if level>3 {return false;}
        let Some(dry)=self.pending_tex.and_then(|r|rain_view(g,r)) else{return false;};
        if level>0 && !self.avatar_weather.soaked_requested[level-1] {
            self.avatar_weather.soaked_requested[level-1]=true;
            if let Some(stem)=self.glow_path.strip_suffix("_e.tex"){
                self.avatar_weather.soaked_color[level-1]=soaked_request(g,stem,level);
            }
        }
        let wet=self.avatar_weather.soaked_color.map(|r|r.and_then(|r|rain_view(g,r)));
        if level==0 {self.avatar_weather.shown_wet=0;}
        if level>0 && wet[level-1].is_none() && self.avatar_weather.soaked_color[level-1].is_some_and(|r|!r.failed(g)) {return false;} // still loading
        let to=wet_target(dry,&wet,level).unwrap_or(dry);
        let hash=nm::HASH_DIFFUSE_TEX;
        let (mut changed,mut worn)=(false,false);
        let hosts=self.host_sgs.len();
        let groups:Vec<usize>=self.host_sgs.iter().copied().chain(self.glow_far_sgs()).collect();
        for (at,&sg) in groups.iter().enumerate(){
            if level>0 && peer_groups.contains(&sg){continue;}
            let Some((sh,slot,current))=self.rain_texture_slot(sg,hash) else{continue;};
            if current==to.1 {worn|=at<hosts;continue;}
            if current!=dry.1 && !wet.iter().flatten().any(|v|v.1==current) {continue;}
            if !set_shader_texture_by_hash(sg,hash,to.0) {continue;}
            if Self::muspo_color(sg,0,hash)!=Some((sh,slot,to.1)){continue;}
            OUR_VIEWS.add(to.1);
            for check in &mut self.color_checks {
                if check.0==sg && check.2==sh && check.3==hash && check.4==slot && check.5==current {check.5=to.1;}
            }
            worn|=at<hosts;
            changed=true;
        }
        if worn || to==dry {self.avatar_weather.shown_wet=level as u8;}
        changed
    }
    fn rain_restore_active(&mut self,g:&Game<'_>){
        if !self.tex_bound || self.color_wait!=0 || !self.is_live() || self.render_data_moved(){return;}
        self.bind_soaked_color(g,0,&[]);
        let Some(base)=self.pending_aux[1].and_then(|rt|rain_view(g,rt)) else{return;};
        let variants=self.avatar_weather.maps.map(|r|r.and_then(|r|rain_view(g,r)));
        for &sg in &self.host_sgs{
            let Some((sh,slot,v))=self.rain_slots(sg) else {continue;};
            if variants.iter().flatten().any(|x|x.1==v) && set_shader_texture_by_hash(sg,nm::HASH_SPEC_TEX,base.0) &&
                Self::muspo_color(sg,0,nm::HASH_SPEC_TEX).is_some_and(|x|x==(sh,slot,base.1)){OUR_VIEWS.add(base.1);}
        }
        self.avatar_weather.restore_now=false;self.avatar_weather.checked=0;
    }

    fn avatar_water_contact(g: &Game<'_>, ped: &Ped<'_>) -> Option<bool> {
        // RDNA 1.0.2.1 native catalog: IS_ENTITY_IN_WATER(Entity) -> BOOL.
        const IS_ENTITY_IN_WATER: u64 = 0x53bb_98dc_221a_3eda;
        let mut args = viper_rt::command::Args::new();
        args.handle(ped.entity().handle().ok()?);
        // SAFETY: one valid script handle, one result slot, read-only query.
        let result = unsafe { g.call_by_hash(IS_ENTITY_IN_WATER, &args, 1) }?;
        match result.u32() { 0 => Some(false), 1 => Some(true), _ => None }
    }

    /// Called only for a verified active swap and after texture binding/reveal. Never touches a different ped.
    pub fn tick_avatar_environment(&mut self,g:&Game<'_>,ped:&Ped<'_>,now:u64,cam:[f32;3],fov:f32,npc:bool,scene:bool,peer_groups:&[usize]){
        if !self.adaptive_secondary && self.adaptive_last==0 && self.avatar_weather.strength==0. && !self.avatar_weather.ever{return;}
        if ped.entity().live().ok()!=Some(self.entity){return;}
        // Always evaluate distance on return to a close view: never keep a far cadence on a camera cut.
        let need_distance=self.adaptive_secondary && npc && !scene;
        let weather_due=(self.avatar_weather.strength>0. || self.avatar_weather.ever) && (now<self.avatar_weather.checked || now.saturating_sub(self.avatar_weather.checked)>=250 || self.avatar_weather.checked==0);
        if !need_distance && self.adaptive_last==0 && !weather_due{return;}
        let at=if need_distance || weather_due {ped.position().ok().map(|p|[p.x,p.y,p.z])}else{None};
        self.tick_adaptive_quality(npc,scene,cam,fov,at);
        if !weather_due{return;}
        self.avatar_weather.checked=now;
        let trace = self.exposure_log_due(3, now);
        macro_rules! rain_skip {
            ($reason:literal) => {{
                if trace { crate::log!("SI_EXPOSURE wet entity={:#x} skipped: {}",self.entity,$reason); }
                return;
            }};
        }
        if !self.tex_bound || self.color_wait!=0 || self.live_test!=0 || !self.is_live() || self.render_data_moved(){rain_skip!("texture not bound, swap moved, or still settling");}
        // Limit to the editor's normal, validated character materials. Unsupported/external shaders stay unchanged.
        let Some(stem)=self.glow_path.strip_suffix("_e.tex") else{rain_skip!("no supported texture stem");};
        if stem.is_empty() || self.parts.len()!=2 || self.host_sgs.len()>4{rain_skip!("unsupported mesh part or shader group count");}
        if self.avatar_weather.kind==0{
            match rain_cap(stem){
                Some((k,w,h))=>{self.avatar_weather.kind=k;self.avatar_weather.dims=(w,h);},
                None=>{self.avatar_weather.kind=255;crate::log!("standin rain: no verified staged weather surfaces; dry surface kept");}
            }
        }
        if self.avatar_weather.kind==255{rain_skip!("verified weather sidecars unavailable");}
        let opt=self.avatar_weather.strength;
        let sample=if !scene && opt>0.{self.avatar_environment_sample(g,ped,now)}else{None};
        let rain = weather_response::project_rain(sample);
        // Water contact is independent of rain and shelter, but a vehicle hull blocks it.
        let water = if scene || opt <= 0. { Some(false) }
            else { match ped.vehicle() {
                Ok(None) => Self::avatar_water_contact(g, ped),
                Ok(Some(_)) => Some(false),
                Err(_) => None,
            } };
        let tier=self.avatar_weather.wet.step(now,at,rain,water == Some(true),opt) as usize;
        if trace { crate::log!("SI_EXPOSURE wet entity={:#x} scene={scene} sample={sample:?} water={water:?} projected_rain={rain:.3} strength={opt:.2} tier={tier}",self.entity); }
        if tier==0 && !self.avatar_weather.ever{return;}
        let Some(dry_t)=self.pending_aux[1] else{return;};
        let Some(base)=rain_view(g,dry_t) else{return;};
        if self.avatar_weather.kind==1 && (!NATIVE_DDS.load(core::sync::atomic::Ordering::Relaxed) || DDS_BROKEN.load(core::sync::atomic::Ordering::Relaxed)){
            if self.avatar_weather.ever {self.rain_restore_active(g);}self.avatar_weather.kind=255;return;
        }
        if self.avatar_weather.base_checked!=Some(dry_t){
            let Some(dict)=dry_t.dict(g) else{return;};
            let infos=dict.textures(g);let [dry]=infos.as_slice() else{return;};
            if (dry.width as u32,dry.height as u32)!=self.avatar_weather.dims{return;}
            self.avatar_weather.base_checked=Some(dry_t);
        }
        // No surface upload/bind on an unknown or shared shader. Resolve ownership at each bind.
        let prior=self.avatar_weather.maps.map(|r|r.and_then(|r|rain_view(g,r)));
        if !self.host_sgs.iter().any(|&sg|self.rain_slots(sg).is_some_and(|(_,_,v)|v==base.1 || prior.iter().flatten().any(|x|x.1==v))){return;}
        if !self.host_sgs.iter().any(|sg|!peer_groups.contains(sg)) && !self.avatar_weather.ever{return;}
        // Never let a transient wet original feed the glow/RT clone builder. Changes to glow
        // normalize the active source first; once a verified active HD clone exists it can respond.
        let want=GLOW_TEST.load(core::sync::atomic::Ordering::Relaxed);
        if want!=0 && !self.glow.as_ref().is_some_and(|x|(x.stage==4 && x.shown==want && x.sgs==self.host_sgs) || x.stage==9){return;}
        self.avatar_weather.last_glow=want;self.avatar_weather.last_test=LIVE_TEST.load(core::sync::atomic::Ordering::Relaxed);
        if tier>0 && !self.avatar_weather.tried[tier-1]{
            self.avatar_weather.tried[tier-1]=true;
            let stem=self.glow_path.trim_end_matches("_e.tex");
            self.avatar_weather.maps[tier-1]=rain_request(g,stem,tier,self.avatar_weather.kind,self.avatar_weather.dims);
        }
        let variants=self.avatar_weather.maps.map(|r|r.and_then(|r|rain_view(g,r)));
        let desired=if tier==0 {Some(base)}else{variants[tier-1]};
        let pending=tier>0 && desired.is_none() && self.avatar_weather.maps[tier-1].is_some_and(|r|!r.failed(g));
        // Revalidate currently worn HD group, its only shader, local hash slot and current *specific avatar* view.
        // Glow/diagnostic global settings never change. A foreign shader in a formerly owned group is not overwritten.
        let mut bound=false;
        for &sg in &self.host_sgs{
            let Some((sh,slot,current))=self.rain_slots(sg) else{continue;};
            let owned_wet=variants.iter().flatten().any(|x|x.1==current);
            let Some(target)=weather_response::choose_surface(base,desired,current,owned_wet,peer_groups.contains(&sg),pending)else{continue;};
            if target.1==current{continue;}
            if set_shader_texture_by_hash(sg,nm::HASH_SPEC_TEX,target.0){
                if Self::muspo_color(sg,0,nm::HASH_SPEC_TEX).is_some_and(|(s,q,v)|s==sh && q==slot && v==target.1){
                    OUR_VIEWS.add(target.1);self.avatar_weather.ever|=target.1!=base.1;bound=true;
                }
            }
        }
        if tier == 0 {
            self.bind_soaked_color(g,0,&[]);
        } else if let Some(target)=desired {
            if self.host_sgs.iter().any(|&sg|!peer_groups.contains(&sg) && self.rain_slots(sg).is_some_and(|(_,_,v)|v==target.1)) &&
               self.bind_soaked_color(g,tier,peer_groups) {
                crate::log!("SI_EXPOSURE soaked color bound entity={:#x} tier={tier}",self.entity);
            }
        }
        if trace { crate::log!("SI_EXPOSURE wet bind entity={:#x} tier={tier} ready={} pending={pending} changed={bound}",self.entity,desired.is_some()); }
        if bound && self.avatar_weather.noted&(1u8<<tier)==0{
            self.avatar_weather.noted|=1u8<<tier;
            crate::log!("standin rain: avatar-local roughness tier {} verified, weather/shelter estimate",tier);
        }
    }
}
