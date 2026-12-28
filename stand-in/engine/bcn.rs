// 12-24: compresses a .tex picture (u32 width, u32 height, RGBA8, rows top first) into a DDS file with all smaller copies.
// usage: bcn <in.tex> <out.dds> <color|raw|normal> [threads]
//   color  = sRGB picture, stored as linear light like the mod does today (BC7)   raw = values as they are (BC7)
//   normal = red and green only (BC5); the game's skin shader rebuilds blue
// The DDS has no DX10 part: the game's reader (0x24970B0) knows the names "BC7 " and "BC5U".
use std::convert::TryInto; use std::io::Write;
const W2: [i32; 4] = [0, 21, 43, 64];
const W3: [i32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const W4: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];
// bit i = texel i belongs to the second half (the first 32 of BC7's 64 shapes)
const PART: [&str; 32] = ["0011001100110011","0001000100010001","0111011101110111","0001001100110111","0000000100010011","0011011101111111","0001001101111111","0000000100110111",
 "0000000000010011","0011011111111111","0000000101111111","0000000000010111","0001011111111111","0000000011111111","0000111111111111","0000000000001111",
 "0000100011101111","0111000100000000","0000000010001110","0111001100010000","0011000100000000","0000100011001110","0000000010001100","0111001100110001",
 "0011000100010000","0000100010001100","0110011001100110","0011011001101100","0001011111101000","0000111111110000","0111000110001110","0011100110011100"];
const ANCH: [usize; 32] = [15,15,15,15,15,15,15,15,15,15,15,15,15,15,15,15,15,2,8,2,2,8,8,15,2,8,2,2,8,8,2,2];
type V = [f32; 4];
struct Bits(u128, u32);
impl Bits { fn put(&mut self, v: u32, n: u32) { self.0 |= ((v as u128) & ((1u128 << n) - 1)) << self.1; self.1 += n; } }
#[inline] fn lerp8(a: i32, b: i32, w: i32) -> i32 { (a * (64 - w) + b * w + 32) >> 6 }
fn line(px: &[V; 16], wt: &[f32; 16], idx: &[usize], ch: usize) -> (V, V) {
    // weighted mean and main direction, then the two ends
    let mut m = [0f32; 4]; let mut sw = 0.;
    for &i in idx { for c in 0..ch { m[c] += px[i][c] * wt[i]; } sw += wt[i]; }
    for c in 0..ch { m[c] /= sw; }
    let mut cov = [[0f32; 4]; 4];
    for &i in idx { let mut d = [0f32; 4]; for c in 0..ch { d[c] = px[i][c] - m[c]; } for a in 0..ch { for b in a..ch { cov[a][b] += d[a] * d[b] * wt[i]; } } }
    for a in 0..ch { for b in 0..a { cov[a][b] = cov[b][a]; } }
    let mut v = [0f32; 4]; let mut k = 0; for c in 1..ch { if cov[c][c] > cov[k][k] { k = c; } }
    v[..ch].copy_from_slice(&cov[k][..ch]);
    for _ in 0..6 { let mut n = [0f32; 4]; let mut l = 0f32; for a in 0..ch { for b in 0..ch { n[a] += cov[a][b] * v[b]; } l = l.max(n[a].abs()); } if l < 1e-9 { break; } for a in 0..ch { v[a] = n[a] / l; } }
    let l = v.iter().map(|x| x * x).sum::<f32>().sqrt(); if l < 1e-9 { return (m, m); }
    for c in 0..ch { v[c] /= l; }
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for &i in idx { let t: f32 = (0..ch).map(|c| (px[i][c] - m[c]) * v[c]).sum(); lo = lo.min(t); hi = hi.max(t); }
    let e = |t: f32| { let mut r = [0f32; 4]; for c in 0..ch { r[c] = (m[c] + v[c] * t).clamp(0., 255.); } r };
    (e(lo), e(hi))
}
fn refit(px: &[V; 16], wt: &[f32; 16], idx: &[usize], sel: &[u8; 16], w: &[i32], ch: usize) -> Option<(V, V)> {
    let (mut aa, mut ab, mut bb) = (0f32, 0f32, 0f32); let (mut ax, mut bx) = ([0f32; 4], [0f32; 4]);
    for &i in idx { let b = w[sel[i] as usize] as f32 / 64.; let a = 1. - b; aa += a * a * wt[i]; ab += a * b * wt[i]; bb += b * b * wt[i]; for c in 0..ch { ax[c] += a * px[i][c] * wt[i]; bx[c] += b * px[i][c] * wt[i]; } }
    let d = aa * bb - ab * ab; if d.abs() < 1e-6 { return None; }
    let (mut p, mut q) = ([0f32; 4], [0f32; 4]);
    for c in 0..ch { p[c] = ((ax[c] * bb - bx[c] * ab) / d).clamp(0., 255.); q[c] = ((bx[c] * aa - ax[c] * ab) / d).clamp(0., 255.); }
    Some((p, q))
}
/// error of the best choice per texel; sel gets the choices
fn pick(px: &[V; 16], wt: &[f32; 16], idx: &[usize], e0: &[i32; 4], e1: &[i32; 4], w: &[i32], cw: &[f32; 4], sel: &mut [u8; 16]) -> f32 {
    let n = w.len(); let mut pal = [[0f32; 4]; 16];
    for k in 0..n { for c in 0..4 { pal[k][c] = lerp8(e0[c], e1[c], w[k]) as f32; } }
    let mut sum = 0.;
    for &i in idx { let mut b = f32::MAX; let mut bk = 0; for k in 0..n { let mut e = 0.; for c in 0..4 { let d = px[i][c] - pal[k][c]; e += d * d * cw[c]; } if e < b { b = e; bk = k; } } sum += b * wt[i]; sel[i] = bk as u8; }
    sum
}
/// nearest value with `bits` bits plus the extra low bit p, in the 8-bit scale
fn quant(v: f32, bits: u32, p: i32) -> (i32, i32) {
    let tot = bits + 1; let mx = (1 << bits) - 1; let full = |q: i32| { let x = (q << 1) | p; (x << (8 - tot)) | (x >> (2 * tot as i32 - 8).max(0)) };
    let g = ((v * ((1 << tot) - 1) as f32 / 255. - p as f32) / 2.).round() as i32; let mut best = (0, 0, f32::MAX);
    for q in [g - 1, g, g + 1] { let q = q.clamp(0, mx); let f = full(q); let e = (f as f32 - v).abs(); if e < best.2 { best = (q, f, e); } }
    (best.0, best.1)
}
struct Sub { q: [[i32; 4]; 2], p: [i32; 2], sel: [u8; 16], err: f32 }
fn fit(px: &[V; 16], wt: &[f32; 16], idx: &[usize], w: &[i32], bits: u32, ch: usize, shared: bool, cw: &[f32; 4], rounds: usize) -> Sub {
    let (mut a, mut b) = line(px, wt, idx, ch); let mut best = Sub { q: [[0; 4]; 2], p: [0; 2], sel: [0; 16], err: f32::MAX };
    for _ in 0..rounds {
        let before = best.err;
        for pp in 0..4 { let (p0, p1) = (pp & 1, pp >> 1); if shared && p0 != p1 { continue; }
            let (mut q, mut f) = ([[0; 4]; 2], [[255; 4]; 2]);
            for c in 0..ch { let x = quant(a[c], bits, p0); q[0][c] = x.0; f[0][c] = x.1; let x = quant(b[c], bits, p1); q[1][c] = x.0; f[1][c] = x.1; }
            let mut sel = [0u8; 16]; let e = pick(px, wt, idx, &f[0], &f[1], w, cw, &mut sel);
            if e < best.err { best = Sub { q, p: [p0, p1], sel, err: e }; } }
        if best.err >= before * 0.995 { break; }
        match refit(px, wt, idx, &best.sel, w, ch) { Some(x) => (a, b) = x, None => break }
    }
    best
}
fn anchor(s: &mut Sub, at: usize, idx: &[usize], n: usize) { if s.sel[at] as usize >= n / 2 { s.q.swap(0, 1); s.p.swap(0, 1); for &i in idx { s.sel[i] = (n - 1) as u8 - s.sel[i]; } } }
fn bc7(px: &[V; 16], wt: &[f32; 16]) -> ([u8; 16], f32) {
    let all: [usize; 16] = core::array::from_fn(|i| i); let opaque = px.iter().all(|p| p[3] >= 254.5);
    let cw = [1., 1., 1., if opaque { 0.02 } else { 1. }]; let sw: f32 = wt.iter().sum();
    let mut s = fit(px, wt, &all, &W4, 7, 4, false, &cw, 4); let mut best = s.err; anchor(&mut s, 0, &all, 16);
    let mut b = Bits(0, 0); b.put(1 << 6, 7); for c in 0..4 { b.put(s.q[0][c] as u32, 7); b.put(s.q[1][c] as u32, 7); } b.put(s.p[0] as u32, 1); b.put(s.p[1] as u32, 1);
    for i in 0..16 { b.put(s.sel[i] as u32, if i == 0 { 3 } else { 4 }); }
    if !opaque || best < 0.35 * sw { return (b.0.to_le_bytes(), best); }
    // two halves with a colour line each: which shapes leave the least over?
    let mut m2 = [[0f32; 10]; 16];
    for i in 0..16 { let p = px[i]; let w = wt[i]; m2[i] = [w, p[0] * w, p[1] * w, p[2] * w, p[0] * p[0] * w, p[0] * p[1] * w, p[0] * p[2] * w, p[1] * p[1] * w, p[1] * p[2] * w, p[2] * p[2] * w]; }
    let mut tot = [0f32; 10]; for m in &m2 { for k in 0..10 { tot[k] += m[k]; } }
    let left = |s: &[f32; 10]| -> f32 { let w = s[0].max(1e-6); let (x, y, z) = (s[1] / w, s[2] / w, s[3] / w);
        let c = [s[4] - x * s[1], s[5] - x * s[2], s[6] - x * s[3], s[7] - y * s[2], s[8] - y * s[3], s[9] - z * s[3]];
        let mut v = [c[0] + c[1] + c[2], c[1] + c[3] + c[4], c[2] + c[4] + c[5]]; if v.iter().all(|a| a.abs() < 1e-6) { v = [1., -1., 0.5]; } let mut l = 0f32;
        for _ in 0..4 { let n = [c[0] * v[0] + c[1] * v[1] + c[2] * v[2], c[1] * v[0] + c[3] * v[1] + c[4] * v[2], c[2] * v[0] + c[4] * v[1] + c[5] * v[2]]; l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt(); if l < 1e-9 { return 0.; } v = [n[0] / l, n[1] / l, n[2] / l]; }
        (c[0] + c[3] + c[5] - l).max(0.) };
    let mut rank = [(0f32, 0usize); 32];
    for (k, r) in rank.iter_mut().enumerate() { let mut o = [0f32; 10]; let sh = PART[k].as_bytes(); for i in 0..16 { if sh[i] == b'1' { for j in 0..10 { o[j] += m2[i][j]; } } } let z: [f32; 10] = core::array::from_fn(|j| tot[j] - o[j]); *r = (left(&z) + left(&o), k); }
    rank.sort_by(|a, b| a.0.total_cmp(&b.0)); let mut out = b.0;
    for &(_, k) in rank.iter().take(4) {
        let sh = PART[k].as_bytes(); let (mut za, mut oa) = ([0usize; 16], [0usize; 16]); let (mut zn, mut on) = (0, 0); for i in 0..16 { if sh[i] == b'1' { oa[on] = i; on += 1; } else { za[zn] = i; zn += 1; } } let sets = [&za[..zn], &oa[..on]];
        for (mode, bits, shared, w) in [(1u32, 6u32, true, &W3[..]), (3, 7, false, &W2[..])] {
            let mut s0 = fit(px, wt, sets[0], w, bits, 3, shared, &cw, 3); if s0.err >= best { continue; } let mut s1 = fit(px, wt, sets[1], w, bits, 3, shared, &cw, 3); let e = s0.err + s1.err; if e >= best { continue; }
            best = e; anchor(&mut s0, 0, sets[0], w.len()); anchor(&mut s1, ANCH[k], sets[1], w.len());
            let mut b = Bits(0, 0); b.put(1 << mode, mode + 1); b.put(k as u32, 6);
            for c in 0..3 { for s in [&s0, &s1] { b.put(s.q[0][c] as u32, bits); b.put(s.q[1][c] as u32, bits); } }
            for s in [&s0, &s1] { b.put(s.p[0] as u32, 1); if !shared { b.put(s.p[1] as u32, 1); } }
            let n = if mode == 1 { 3 } else { 2 };
            for i in 0..16 { let v = if sh[i] == b'1' { s1.sel[i] } else { s0.sel[i] }; b.put(v as u32, if i == 0 || i == ANCH[k] { n - 1 } else { n }); }
            debug_assert_eq!(b.1, 128); out = b.0;
        }
    }
    (out.to_le_bytes(), best)
}
fn bc4(v: &[f32; 16]) -> ([u8; 8], f32) {
    let (lo, hi) = v.iter().fold((f32::MAX, f32::MIN), |a, &x| (a.0.min(x), a.1.max(x)));
    let run = |h: i32, l: i32| -> (f32, [u8; 16]) { let mut p = [0f32; 8]; p[0] = h as f32; p[1] = l as f32; for k in 1..7 { p[k + 1] = ((7 - k) as f32 * h as f32 + k as f32 * l as f32) / 7.; }
        let mut s = [0u8; 16]; let mut e = 0.; for i in 0..16 { let mut b = f32::MAX; for k in 0..8 { let d = (v[i] - p[k]).powi(2); if d < b { b = d; s[i] = k as u8; } } e += b; } (e, s) };
    let (mut h, mut l) = ((hi.round() as i32).min(255), (lo.round() as i32).max(0)); if h == l { if h < 255 { h += 1 } else { l -= 1 } }
    let (mut e, mut s) = run(h, l);
    loop { let mut better = false; for (dh, dl) in [(-1, 0), (1, 0), (0, 1), (0, -1), (-1, 1), (-2, 0), (0, 2), (-2, 2)] { let (a, b) = (h + dh, l + dl); if a > 255 || b < 0 || a <= b { continue; } let r = run(a, b); if r.0 < e - 1e-4 { (e, s) = r; h = a; l = b; better = true; } } if !better { break; } }
    let mut b = Bits(0, 0); b.put(h as u32, 8); b.put(l as u32, 8); for i in 0..16 { b.put(s[i] as u32, 3); }
    let mut o = [0u8; 8]; o.copy_from_slice(&b.0.to_le_bytes()[..8]); (o, e)
}
fn main() {
    let a: Vec<String> = std::env::args().collect(); let mode = a[3].as_str(); assert!(["color", "raw", "normal"].contains(&mode)); let th: usize = a.get(4).map_or(8, |x| x.parse().unwrap());
    let b = std::fs::read(&a[1]).unwrap(); let (mut w, mut h) = (u32::from_le_bytes(b[0..4].try_into().unwrap()) as usize, u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize); assert_eq!(b.len(), 8 + w * h * 4);
    let lin: Vec<f32> = (0..256).map(|i| { let s = i as f32 / 255.; if mode != "color" { i as f32 } else { 255. * if s < 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) } } }).collect();
    let mut px: Vec<V> = vec![[0.; 4]; w * h]; let ch = (w * h).div_ceil(th);
    std::thread::scope(|s| for (o, i) in px.chunks_mut(ch).zip(b[8..].chunks(ch * 4)) { let lin = &lin; s.spawn(move || for (o, c) in o.iter_mut().zip(i.chunks_exact(4)) { *o = [lin[c[0] as usize], lin[c[1] as usize], lin[c[2] as usize], c[3] as f32]; }); });
    drop(b);
    let bc5 = mode == "normal"; let levels = 32 - (w.max(h) as u32).leading_zeros(); let mut out = Vec::with_capacity(w * h * 4 / 3 + 1024); let put = |o: &mut Vec<u8>, x: u32| o.extend_from_slice(&x.to_le_bytes());
    out.extend_from_slice(b"DDS "); for x in [124, 0x000A_1007, h as u32, w as u32, (w * h) as u32, 0, levels] { put(&mut out, x); } for _ in 0..11 { put(&mut out, 0); }
    put(&mut out, 32); put(&mut out, 4); out.extend_from_slice(if bc5 { b"BC5U" } else { b"BC7 " }); for x in [0, 0, 0, 0, 0, 0x0040_1008, 0, 0, 0, 0] { put(&mut out, x); } assert_eq!(out.len(), 128);
    for lv in 0..levels {
        let (bw, bh) = (w.div_ceil(4), h.div_ceil(4)); let start = out.len(); out.resize(start + bw * bh * 16, 0); let err = std::sync::Mutex::new((0f64, 0f64));
        let next = std::sync::atomic::AtomicUsize::new(0); let rows: Vec<std::sync::Mutex<&mut [u8]>> = out[start..].chunks_mut(bw * 16).map(std::sync::Mutex::new).collect();
        std::thread::scope(|s| for _ in 0..th { s.spawn(|| { let mut e = (0f64, 0f64); loop { let by = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed); if by >= bh { break; } let mut row = rows[by].lock().unwrap();
            for bx in 0..bw { let t: [V; 16] = core::array::from_fn(|i| px[(by * 4 + i / 4).min(h - 1) * w + (bx * 4 + i % 4).min(w - 1)]); let o = &mut row[bx * 16..bx * 16 + 16];
                if bc5 { for c in 0..2 { let v: [f32; 16] = core::array::from_fn(|i| t[i][c]); let r = bc4(&v); o[c * 8..c * 8 + 8].copy_from_slice(&r.0); e.0 += r.1 as f64; } e.1 += 32.; }
                else { // dark texels count more, as the eye sees them
                    let wt: [f32; 16] = if mode == "color" { core::array::from_fn(|i| { let y = 0.3 * t[i][0] + 0.55 * t[i][1] + 0.15 * t[i][2]; (8. / (y + 8.)).powf(1.2) }) } else { [1.; 16] };
                    let r = bc7(&t, &wt); o.copy_from_slice(&r.0); e.0 += r.1 as f64; e.1 += 48.; } } } let mut g = err.lock().unwrap(); g.0 += e.0; g.1 += e.1; }); });
        let g = err.into_inner().unwrap(); if lv < 3 { println!("level {lv} {w}x{h}: mean square error {:.3} (weighted)", g.0 / g.1); } drop(rows);
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1)); if lv + 1 == levels { break; }
        let mut nx: Vec<V> = vec![[0.; 4]; nw * nh]; let r = nh.div_ceil(th);
        std::thread::scope(|s| for (k, o) in nx.chunks_mut(r * nw).enumerate() { let px = &px; s.spawn(move || for (i, o) in o.iter_mut().enumerate() { let (x, y) = (i % nw, k * r + i / nw); for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] { let q = &px[(y * 2 + dy).min(h - 1) * w + (x * 2 + dx).min(w - 1)]; for c in 0..4 { o[c] += q[c] / 4.; } } }); });
        px = nx; w = nw; h = nh;
    }
    // 256 KB of the last block behind the end: the game copies the smallest copies without looking where the file ends
    let n = out.len(); let last: Vec<u8> = out[n-16..].to_vec(); for _ in 0..16384 { out.extend_from_slice(&last); }
    std::fs::File::create(&a[2]).unwrap().write_all(&out).unwrap(); println!("{} {} bytes, {levels} levels", a[2], out.len());
}
