
use std::{env, fs, path::PathBuf};
fn main() {
    let mut args = env::args_os().skip(1);
    let src = PathBuf::from(args.next().expect("dry DDS"));
    let dst = PathBuf::from(args.next().expect("wet DDS"));
    assert!(fs::metadata(&src).unwrap().len() <= 100 * 1024 * 1024);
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
    for block in bytes[128..end].chunks_exact_mut(16) {
        let dry=u128::from_le_bytes(block.try_into().unwrap());
        let (start,bits,count)=match dry.trailing_zeros(){1=>(8,6,4),3=>(10,7,4),6=>(7,7,2),m=>panic!("unexpected BC7 mode {m}")};
        let mask=(1u128<<bits)-1;
        let color_mask=((1u128<<(bits*count*3))-1)<<start;
        let mut wet=dry;
        for i in 0..count*3 {
            let shift=start+i*bits;
            let channel=(dry>>shift)&mask;
            wet^=(channel^((channel*86+50)/100))<<shift;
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

