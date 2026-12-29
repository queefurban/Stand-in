//! Takes the original character's hair pieces off before the native mesh swap.
//!
//! Head hair, beards, brows and lashes are strand "grooms" the game finds from the worn piece,
//! not from the outfit mesh: they keep drawing on the head bones after the mesh is replaced
//! (Jason's beard over the new face, his hair floating beside the new head). Taking the pieces
//! off removes their grooms. The kinds come from the game's clothing catalogue (layout from the
//! appearance_menu mod's `catalog.rs`).

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use viper::appearance::Outfit;
use viper::{Game, Ped};
use viper_rt::engine::rd;
use viper_rt::link::game_addr;

#[allow(dead_code)]
#[path = "../../holo-sdk/mods/appearance_menu/src/kinds.rs"]
mod kinds;

const PIECES: u32 = 0x0AB5_66C0;
const SITES: [(u32, [u8; 7]); 2] = [
    (0x03E4_6589, [0x48, 0x8b, 0x35, 0x30, 0x01, 0xd1, 0x06]),
    (0x03E4_65F9, [0x48, 0x8b, 0x35, 0x30, 0x01, 0xd1, 0x06]),
];
const PIECE_SIZE: usize = 0x58;
const PIECE_KIND: usize = 0x18;
const PARENT: usize = 0x04;

/// Hair kinds whose pieces carry grooms: style kinds only (colours stay, they draw nothing).
const HAIR_KINDS: [(u32, &str); 11] = [
    (0x129C_4311, "stubble"),
    (0x1A19_EE85, "mustache"),
    (0x37FF_DDAF, "legacyhair"),
    (0x44D2_709F, "beard"),
    (0x5438_003C, "hairaccs"),
    (0x5A0F_0F72, "chin"),
    (0x7C50_AD43, "brows"),
    (0x83A6_64E7, "lashes"),
    (0x864B_03AE, "hair"),
    (0xBF71_443E, "hairpresets"),
    (0xF693_CF81, "chops"),
];

/// When pieces were last taken off (ms): the swap waits for the game to redo the character.
pub static STRIPPED_AT: AtomicU64 = AtomicU64::new(0);

fn readable(at: usize, len: usize) -> bool {
    if !(0x1_0000..0x7FFF_FFFE_0000).contains(&at) {
        return false;
    }
    // 12-22: through the region cache, then tried for real. A query for every read took 0.25 to 0.7 s for one outfit.
    viper::native_mesh::nm_is_readable(at, len)
}

fn get<T: Copy>(at: usize) -> Option<T> {
    // SAFETY: checked readable right before.
    readable(at, core::mem::size_of::<T>()).then(|| unsafe { rd::<T>(at) })
}

/// The catalogue record of a piece (hash table of 0xD0-byte groups, 16 slots of 12 bytes).
fn record(hash: u32) -> Option<usize> {
    let t: usize = get(game_addr(PIECES))?;
    if get::<u8>(t + 0x28)? != 1 {
        return None;
    }
    let records: usize = get(t + 0x10)?;
    let n = (get::<u32>(t + 0x18)? & 0x0FFF_FFFF) as usize;
    let groups: usize = get(t + 0x20)?;
    if !n.is_power_of_two() || n > 0x1_0000 {
        return None;
    }
    // 12-20: one readable check over the whole group array, then direct reads.
    if !readable(groups, n * 0xD0) {
        return None;
    }
    for g in 0..n {
        // SAFETY: the whole array was checked readable just before.
        let row: [u8; 0xD0] = unsafe { rd::<[u8; 0xD0]>(groups + g * 0xD0) };
        {
        let (ctrl,keys)=row.split_at(16);
        for (c, k) in ctrl.iter().zip(keys.chunks_exact(12)) {
            if *c < 0x80 && k[..4] == hash.to_le_bytes() {
                let index = u32::from_le_bytes([k[4], k[5], k[6], k[7]]) as usize;
                let rec = records + index * PIECE_SIZE;
                return (index < n * 16 && get::<u32>(rec)? == hash).then_some(rec);
            }
        }
        }
    }
    None
}

/// A piece's kind: its own, or the one it inherits.
static KIND_CACHE: viper_rt::sys::Mutex<Vec<(u32, u32)>> = viper_rt::sys::Mutex::new(Vec::new());

fn kind_of(hash: u32) -> u32 {
    if let Some(&(_, k)) = KIND_CACHE.lock().iter().find(|&&(h, _)| h == hash) {
        return k;
    }
    let k = kind_of_slow(hash);
    let mut c = KIND_CACHE.lock();
    if k != 0 && c.len() < 4096 {
        c.push((hash, k));
    }
    k
}

fn kind_of_slow(hash: u32) -> u32 {
    let mut at = record(hash);
    for _ in 0..8 {
        let Some(r) = at else { break };
        match get::<u32>(r + PIECE_KIND) {
            Some(k) if k != 0 => return k,
            _ => {}
        }
        at = get::<u32>(r + PARENT).filter(|h| *h != 0).and_then(record);
    }
    0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerScan {
    Clean,
    Removed { count: usize, deferred: bool, failed: bool },
    Deferred,
    Failed,
    Unsupported,
}

#[derive(Default)]
pub struct Layers {
    known: Vec<(u32,u32)>,
    due: u64,
    passes: u8,
    last_change: u64,
    changes: u8,
    next_attempt: u64,
    failures: u8,
    generation: u64,
    blocked: bool,
}
impl Layers {
    /// Merge pending work; repeated rebind/reveal signals never postpone it or bypass backoff.
    fn request(&mut self, now:u64, delay:u64, passes:u8, new_generation:bool) {
        if new_generation {
            self.generation = self.generation.wrapping_add(1);
            if self.passes == 0 {
                self.failures = 0;
                // Unsupported results are checked again only on an actual rebind/reveal.
                self.blocked = false;
            }
        }
        if self.blocked { return; }
        let when = now.saturating_add(delay).max(self.next_attempt);
        self.due = if self.passes == 0 { when } else { self.due.min(when) };
        self.passes = self.passes.max(passes);
    }

    pub fn before_rebind(&mut self,g:&Game<'_>,ped:&Ped<'_>,now:u64)->bool {
        if now.saturating_sub(self.last_change)<1800 {return false;}
        self.request(now,0,1,false);
        self.check(g,ped,now)
    }

    pub fn soon(&mut self, now:u64) {
        let delay = if now.saturating_sub(self.last_change)<1800 {1800} else {0};
        self.request(now,delay,2,true);
    }

    pub fn schedule(&mut self, now:u64) {
        self.request(now,1800,1,true);
    }

    fn ready(&mut self, now:u64)->bool {
        if self.passes==0 || now<self.due || self.blocked {return false;}
        if now.saturating_sub(self.last_change)>90_000 {self.changes=0;}
        let from=self.last_change.saturating_add(Self::gap(self.changes));
        let earliest = self.next_attempt.max(if self.last_change>0 {from} else {0});
        if now<earliest {
            self.due=earliest;
            return false;
        }
        self.passes-=1;
        self.next_attempt=now.saturating_add(1800);
        self.due=now.saturating_add(2200);
        true
    }

    fn finish(&mut self, now:u64, outcome:LayerScan)->usize {
        let incomplete = match outcome {
            LayerScan::Clean => {
                self.changes=0;
                self.failures=0;
                false
            }
            LayerScan::Removed { count, deferred, failed } => {
                self.last_change=now;
                self.changes=self.changes.saturating_add(1);
                self.passes=self.passes.max(1);
                self.next_attempt=self.next_attempt.max(now.saturating_add(Self::gap(self.changes)));
                viper::log!("model-replacement: outfit refresh removed {} restored layers",count);
                if !deferred && !failed {self.failures=0;}
                deferred || failed
            }
            LayerScan::Deferred | LayerScan::Failed => true,
            LayerScan::Unsupported => {
                self.passes=0;
                self.blocked=true;
                viper::log!("layers inspection: unsupported catalogue; generation {}",self.generation);
                false
            }
        };
        if incomplete {
            self.failures=self.failures.saturating_add(1);
            // Five consecutive incomplete inspections, including partial removals.
            self.blocked=self.failures>=5;
            let delay=match self.failures {1=>2200,2=>4000,3=>8000,_=>15000};
            self.next_attempt=self.next_attempt.max(now.saturating_add(delay));
            if self.blocked { self.passes=0; } else {
                self.due=self.next_attempt;
                self.passes=self.passes.max(1);
            }
            viper::log!("layers inspection: {:?}; generation {}; attempts {}; retry {}",outcome,self.generation,self.failures,!self.blocked);
        }
        match outcome {LayerScan::Removed{count,..}=>count,_=>0}
    }

    pub fn check(&mut self,g:&Game<'_>,ped:&Ped<'_>,now:u64)->bool {
        if !self.ready(now) {return false;}
        let outcome=inspect(g,ped,self);
        self.finish(now,outcome)>0
    }

    fn gap(n:u8)->u64 {
        match n {0..=1=>1800, 2..=4=>3000, 5..=8=>6000, 9..=18=>15_000, _=>60_000}
    }
}

pub fn strip(g: &Game<'_>, ped: &Ped<'_>, layers:&mut Layers) -> usize {
    let now=viper_rt::sys::now_ms();
    layers.request(now,0,1,false);
    if !layers.ready(now) {return 0;}
    let outcome=inspect(g,ped,layers);
    layers.finish(now,outcome)
}

fn inspect(g: &Game<'_>, ped: &Ped<'_>, layers:&mut Layers) -> LayerScan {
    for (rva,want) in &SITES {
        match get::<[u8; 7]>(game_addr(*rva)) {
            Some(got) if got != *want => {
                viper::log!("model-replacement: hair: the clothing catalogue isn't where expected; hair stays");
                return LayerScan::Unsupported;
            }
            None => return LayerScan::Deferred,
            _ => {}
        }
    }
    let Ok(o) = Outfit::of(g, ped) else { return LayerScan::Deferred };
    let items = o.items(g);
    o.release(g);
    if items.is_empty() {return LayerScan::Deferred;}
    let mut off: Vec<(u32, &str)> = Vec::new();
    let (mut deferred,mut failed)=(false,false);
    for it in &items {
        let k = if let Some(&(_,k))=layers.known.iter().find(|&&(h,_)|h==it.hash) {k} else {
            let k=kind_of(it.hash);
            if k!=0 && layers.known.len()<256 {layers.known.push((it.hash,k));}
            k
        };
        if k==0 {deferred=true;continue;}
        // Skin layers the game paints in the head/body texture space (tan, sunburn, oil, dirt,
        // marks) and body-hair grooms land on the new mesh's UVs as dark patches: off too.
        let layer = kinds::find(k).and_then(|(n, w)| {
            // Hair colours tint the head part's shader (Holo's hair came out Jason's brown).
            let body_hair = matches!(
                n,
                "chesthair" | "leghair" | "armpithair" | "bodyhair" | "genitalhair" | "haircolor" | "beardcolor" | "browscolor" | "lashescolor" | "chesthaircolor" | "leghaircolor"
            );
            (body_hair
                || w.starts_with("Tattoos /") || n.starts_with("tattoo")
                || w.starts_with("Skin / Tan")
                || w.starts_with("Skin / Wet")
                || w.starts_with("Skin / Other marks")
                || w.starts_with("Special / Dirt"))
                .then_some(if n.is_empty() { w } else { n })
        });
        if let Some(name) = HAIR_KINDS.iter().find(|(h, _)| *h == k).map(|(_, n)| *n).or(layer) {
            if ped.take_off(it.hash).is_ok() {
                off.push((it.hash, name));
            } else {
                failed=true;
            }
        }
    }
    if !off.is_empty() {
        STRIPPED_AT.store(viper_rt::sys::now_ms(), Ordering::Relaxed);
        viper::log!(
            "model-replacement: took off {} hair and skin-layer pieces of {} worn so they don't draw on the new model: {:x?}",
            off.len(),
            items.len(),
            off
        );
    }
    if !off.is_empty() {
        LayerScan::Removed{count:off.len(),deferred,failed}
    } else if failed {LayerScan::Failed}
    else if deferred {LayerScan::Deferred}
    else {LayerScan::Clean}
}
