/* The air at the avatar and how wet it is, in the packet for the fur coat. */
pub const WORDS:usize=512;
pub const START:usize=445;
pub const END:usize=452; // exclusive
pub const MAGIC:u64=0x0031_444e_4957_4953;
pub const VALID:u32=1;
pub const RESET:u32=2;
pub const MAX_AGE_MS:u64=150;
pub const MAX_SKEW_MS:u64=50;
pub const MAX_GAP_MS:u64=250;
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct WindSample { pub flags:u32,pub dt_ms:u32,pub air:[f32;3],pub tick_ms:u64,pub epoch:u64 }
impl WindSample{
 pub fn valid(&self)->bool{self.flags&VALID!=0}
 pub fn reset(&self)->bool{self.flags&RESET!=0}
}
fn sane(v:[f32;3])->bool{
 v.iter().all(|x|x.is_finite() && x.abs()<=1.5001) && v.iter().map(|x|x*x).sum::<f32>()<=1.5001*1.5001
}
#[derive(Default)]
pub struct WindClock {tick:u64,source:usize,skel:usize,epoch:u64,valid:bool}
impl WindClock {
 /// Capture only the already sampled exact tick input. None is an explicit
 /// reset (stale, off, exposure/game gate not active), not guessed zero air.
 pub fn capture(&mut self,now:u64,source:usize,skel:usize,epoch:u64,air:Option<[f32;3]>)->WindSample{
  let valid=source!=0&&skel!=0&&epoch!=0&&now!=0&&air.is_some_and(sane);
  let gap=now.checked_sub(self.tick);
  let reset=!valid||!self.valid||source!=self.source||skel!=self.skel||epoch!=self.epoch||gap.is_none_or(|x|x>MAX_GAP_MS);
  let dt_ms=if reset{0}else{gap.unwrap_or(0) as u32};
  self.tick=now;self.source=source;self.skel=skel;self.epoch=epoch;self.valid=valid;
  WindSample{flags:(if valid{VALID}else{0})|(if reset{RESET}else{0}),dt_ms,air:if valid{air.unwrap_or([0.;3])}else{[0.;3]},tick_ms:now,epoch}
 }
}
fn pack(lo:u32,hi:u32)->u64{lo as u64|((hi as u64)<<32)}
fn recent(now:u64,then:u64)->bool{then!=0 && then<=now.saturating_add(MAX_SKEW_MS)&&now.saturating_sub(then)<=MAX_AGE_MS}
/// Called only after the producer owns the odd seqlock; receives the next even
/// committed sequence and publishes all fields under the existing V3 lock.
/// `wet`: 0 dry to 3 soaked, in the two bits after the flags.
pub fn put(f:&mut[u64;WORDS],s:WindSample,seq:u64,wet:u8){
 let good=seq!=0&&seq&1==0&&f[4]!=0&&f[6]!=0&&f[7]!=0&&recent(f[5],s.tick_ms)&&s.epoch!=0&&s.valid()&&sane(s.air)&&s.flags&!(VALID|RESET)==0&&s.dt_ms<=MAX_GAP_MS as u32&&(!s.reset()||s.dt_ms==0);
 f[START..END].fill(0);
 f[445]=MAGIC;
 f[446]=if good{pack(s.flags|(wet.min(3) as u32)<<2,s.dt_ms)}else{RESET as u64};
 if good{
   f[447]=pack(s.air[0].to_bits(),s.air[1].to_bits());
   f[448]=s.air[2].to_bits() as u64;
 }
 f[449]=s.tick_ms;f[450]=s.epoch;f[451]=seq;
}
/// Reference pure reader for cross-language replay. Caller has already verified
/// stable even V3 seqlock and exact source actor; this checks extension only.
/// None means no physics authority/reset to unmodified bind pose; ordinary
/// V3 coat parsing is unchanged. Use the stable sequence and identity tuple
/// (life/source/skel/epoch) to dedupe and reset downstream solver state.
pub fn get(f:&[u64;WORDS],now:u64)->Option<WindSample>{
 if f[0]==0||f[0]&1!=0||f[2]!=4||f[3]!=4096||f[4]==0||f[6]==0||f[7]==0||f[445]!=MAGIC||f[451]!=f[0]||f[448]>>32!=0||!recent(now,f[5])||!recent(now,f[449])||!recent(f[5],f[449])||f[450]==0{return None}
 let flags=f[446] as u32&!12;let dt=(f[446]>>32)as u32;
 if flags&!(VALID|RESET)!=0||flags&VALID==0||dt>MAX_GAP_MS as u32||flags&RESET!=0&&dt!=0{return None;}
 let v=[f32::from_bits(f[447]as u32),f32::from_bits((f[447]>>32)as u32),f32::from_bits(f[448]as u32)];
 if !sane(v){return None}
 Some(WindSample{flags,dt_ms:dt,air:v,tick_ms:f[449],epoch:f[450]})
}
#[cfg(test)]
mod tests {
 use super::*;
 fn packet(t:u64)->[u64;WORDS]{let mut f=[0;WORDS];f[0]=20;f[1]=0x314e494b53434953;f[2]=4;f[3]=4096;f[4]=5;f[5]=t;f[6]=77;f[7]=99;f[444]=1;f[509]=7;f[510]=8;f[511]=77;f}
 #[test] fn extension_preserves_exact_legacy_fields(){
  let mut f=packet(1000);let before=f;
  let s=WindClock::default().capture(1000,77,99,1,Some([-0.4,0.5,-0.3]));
  put(&mut f,s,20,0);
  assert_eq!(&f[..START],&before[..START]);assert_eq!(&f[END..],&before[END..]);assert_eq!(get(&f,1000),Some(s));assert!(s.reset()&&s.valid());
 }
 #[test] fn invalid_stale_torn(){
  let mut f=packet(1000);assert!(get(&f,1000).is_none());
  let mut c=WindClock::default();let s=c.capture(1000,77,99,4,Some([0.,1.5,0.]));put(&mut f,s,20,0);
  assert!(get(&f,1150).is_some());assert!(get(&f,1151).is_none());assert!(get(&f,949).is_none());
  for (i,v) in [(0,21),(451,22),(448,1<<32),(446,0x100),(446,pack(VALID,251)),(447,pack(f32::NAN.to_bits(),0)),(450,0),(7,0),(449,1100)] {
    let mut bad=f;bad[i]=v;assert!(get(&bad,1000).is_none(),"bad {i}");
  }
  let bad=c.capture(1001,77,99,4,Some([1.5,1.5,0.]));assert!(!bad.valid()&&bad.reset());put(&mut f,bad,20,0);assert!(get(&f,1001).is_none());
 }
 #[test] fn wetness_rides_along(){
  let mut f=packet(1000);let s=WindClock::default().capture(1000,77,99,1,Some([0.;3]));put(&mut f,s,20,3);
  assert_eq!(f[446]>>2&3,3);assert_eq!(get(&f,1000),Some(s));put(&mut f,s,20,9);assert_eq!(f[446]>>2&3,3);
 }
 #[test] fn resets_identity_and_tick(){
  let mut c=WindClock::default();
  let first=c.capture(1000,77,99,2,Some([0.;3]));assert_eq!((first.flags,first.dt_ms),(VALID|RESET,0));
  let s=c.capture(1030,77,99,2,Some([-0.5,0.2,0.]));assert_eq!((s.flags,s.dt_ms),(VALID,30));
  let same=c.capture(1030,77,99,2,Some([0.;3]));assert_eq!((same.flags,same.dt_ms),(VALID,0));
  for (t,src,sk,ep) in [(1060,77,99,3),(1090,78,99,3),(1120,78,100,3),(1400,78,100,3),(1390,78,100,3)]{
    let s=c.capture(t,src,sk,ep,Some([0.;3]));assert_eq!((s.flags,s.dt_ms),(VALID|RESET,0));}
  let s=c.capture(1420,78,100,3,None);assert_eq!((s.flags,s.dt_ms),(RESET,0));
  let s=c.capture(1450,78,100,3,Some([0.;3]));assert_eq!((s.flags,s.dt_ms),(VALID|RESET,0));
 }
 #[test] fn write_freshness_and_reserved(){
  let mut f=packet(1000);let s=WindClock::default().capture(800,77,99,1,Some([0.1,0.,0.]));put(&mut f,s,20,0);assert_eq!(f[446],RESET as u64);assert!(get(&f,1000).is_none());
  let s=WindClock::default().capture(1000,77,99,1,Some([0.1,0.,0.]));put(&mut f,s,20,0);assert!(f[452..509].iter().all(|x|*x==0));assert_eq!(f[509..],[7,8,77]);
 }
}

