
use std::{env, fs, path::PathBuf};
fn main() {
    let mut args = env::args_os().skip(1);
    let src = PathBuf::from(args.next().expect("dry DDS"));
    let dst = PathBuf::from(args.next().expect("wet DDS"));
    assert!(fs::metadata(&src).unwrap().len() <= 100 * 1024 * 1024);
    // 128 x 128 bytes: how many percent of its brightness each place of the picture keeps, top row first
    let map = args.next().map(|p| fs::read(p).unwrap());
    assert!(map.as_ref().is_none_or(|m| m.len() == 128*128 && m.iter().all(|&p| p <= 100)));
    let keep = |u: f32, v: f32| -> u128 {
        let Some(m) = &map else { return 86 };
        let at = |x: i32, y: i32| m[(y.clamp(0,127)*128 + x.clamp(0,127)) as usize] as f32;
        let (x, y) = (u*128. - 0.5, v*128. - 0.5);
        let (i, j) = (x.floor(), y.floor());
        let (f, g, i, j) = (x-i, y-j, i as i32, j as i32);
        ((at(i,j)*(1.-f) + at(i+1,j)*f)*(1.-g) + (at(i,j+1)*(1.-f) + at(i+1,j+1)*f)*g).round() as u128
    };
    let mut bytes = fs::read(src).unwrap();
    assert!(bytes.len() >= 144);
    let field = |off| u32::from_le_bytes(bytes[off..off+4].try_into().unwrap());
    assert_eq!(&bytes[0..4], b"DDS ");
    assert_eq!(&bytes[84..88], b"BC7 ");
    let (w,h,mips) = (field(16),field(12),field(28));
    assert!(w.is_power_of_two() && h.is_power_of_two() && w<=8192 && h<=8192);
    assert_eq!(mips,32-w.max(h).leading_zeros());
    let end=128+16*(0..mips).map(|i| ((w>>i).max(1).div_ceil(4)*(h>>i).max(1).div_ceil(4)) as usize).sum::<usize>();
    let pad = bytes.len().checked_sub(end).expect("truncated mip data");
    assert!((65536..=262144).contains(&pad) && pad % 16 == 0);
    assert!(bytes[end..].chunks_exact(16).all(|block| block == &bytes[end-16..end]));
    let mut changed=0usize;
    let mut places = (0..mips).flat_map(|i| {
        let (cols, rows) = ((w>>i).max(1).div_ceil(4), (h>>i).max(1).div_ceil(4));
        (0..rows).flat_map(move |y| (0..cols).map(move |x| ((x as f32+0.5)/cols as f32, (y as f32+0.5)/rows as f32)))
    });
    for block in bytes[128..end].chunks_exact_mut(16) {
        let (u,v) = places.next().unwrap();
        let percent = keep(u,v);
        let dry=u128::from_le_bytes(block.try_into().unwrap());
        let (start,bits,count)=match dry.trailing_zeros(){1=>(8,6,4),3=>(10,7,4),6=>(7,7,2),m=>panic!("unexpected BC7 mode {m}")};
        let mask=(1u128<<bits)-1;
        let color_mask=((1u128<<(bits*count*3))-1)<<start;
        let mut wet=dry;
        for i in 0..count*3 {
            let shift=start+i*bits;
            let channel=(dry>>shift)&mask;
            wet^=(channel^((channel*percent+50)/100))<<shift;
        }
        assert_eq!((wet^dry)&!color_mask,0);
        changed+=usize::from(wet!=dry);
        block.copy_from_slice(&wet.to_le_bytes());
    }
    let padding: [u8;16]=bytes[end-16..end].try_into().unwrap();
    for block in bytes[end..].chunks_exact_mut(16){block.copy_from_slice(&padding);}
    fs::write(dst,bytes).unwrap();
    println!("{w}x{h}, {mips} mip levels, {changed} RGB blocks changed. Alpha endpoints, indices and p-bits untouched.");
}

