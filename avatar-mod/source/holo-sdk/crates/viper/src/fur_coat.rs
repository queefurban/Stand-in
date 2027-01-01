//! The fur coat of the player's avatar. A separate module draws it (`modmee_core.dll`). This side only
//! asks it to show or hide the coat with the avatar, and tells it how the avatar's skin moves.
//! Without that module or without a coat nothing here does anything.
use alloc::{format,vec::Vec};
use core::{ffi::c_void,sync::atomic::{AtomicU64,AtomicU32,Ordering::SeqCst}};
use crate::{Game,Ped,native_mesh::NativePedMeshSwap};

const VARIANT:u32=0x44e21c90;
const fn pack(lo:u32,hi:u32)->u64{lo as u64|((hi as u64)<<32)}
/// Whoever a coat can be for. The drawing module has one coat in use, that of the played character, and says with its entry and the suit it hangs on whose it is.
pub struct Person{name:&'static str,model:u64,suit:u32,item:u32,
 /// Bones (place in the skeleton, id) only the replaced head and outfit pieces used. The skin of the coat's moving part k can hang on number k:
 /// the drawing module poses them together with the hairs.
 pool:&'static [(u16,u32)],
 /// Bones that carry a thigh or stay close to one, left and right, and the thighs' places in `ROLES`.
 thighs:[(usize,[u16;7]);2]}
impl Person{const fn suit_state(&self)->u64{pack(self.suit,VARIANT)} const fn kit_state(&self)->u64{pack(self.item,VARIANT)}}
static PEOPLE:[Person;2]=[
 Person{name:"Jason",model:0xfbf1dae41545b75d,suit:0xfe635241,item:0xbd55110c,pool:&[(13,0x3aad80e2),(14,0xf8417029),(15,0xc09bd34f),(16,0xf4143e04),(18,0x3396c2f1),(27,0x0fdcb412),(50,0xd1557bf7),(51,0xb2ae51e4),(52,0xe6d3bf69),(53,0x4a90605e),(55,0x8d2f1152),(64,0xd42f2067),(79,0x3082960e),(80,0xdc0ac9bd),(82,0x3ac8c682),(84,0xa6cbb422),(85,0xfdc379bb),(102,0x8f1aa0f9),(103,0x2c1b7282),(104,0xa1d4255c),(105,0x05a5b129),(106,0x6b038453),(124,0x1de5b192),(128,0x3684e7f0),(130,0x073a2901),(131,0x5efb1f22),(132,0x31221477),(136,0x8a010d97),(138,0x7e68f267),(139,0x5e73adcb),(143,0x68824e3a),(145,0x35e3210a),(146,0xc36bf923),(150,0xc4540470),(152,0xfc93b19b),(153,0x9c046b90),(154,0x426bf26a),(167,0x4601793a),(170,0x8d54ede4),(171,0x628246ed),(174,0x9cd817a3),(176,0x350dbd42),(179,0x997733ea),(180,0x25f17531),(183,0xaa0601d5),(184,0x85b2d268),(188,0xdb7bcb6e),(192,0xd734ffce),(222,0xfbe4a1c8),(225,0x69c0fdd8),(226,0x2129cead),(227,0xe372de24),(228,0x7b5b7ed1),(229,0x0a6e86c4),(230,0xb52bf88e),(284,0x3027c26f),(310,0x9bc6c3e5),(332,0xb872b882),(336,0x3f3e7de1),(338,0xad2d283b),(339,0x276c0251),(340,0x8209f238),(344,0xd9922f36),(346,0x44944320),(347,0xe5d0ada8),(351,0xfc3c7a36),(353,0x7e236bb7),(354,0x1bb01def),(358,0x998a3537),(360,0xa4060825),(361,0xa77a6660),(362,0xeceef6d6),(375,0x91b0c5ea),(378,0x9c873418),(379,0x2abec1aa),(382,0x61b1b749),(384,0xa16cbc47),(387,0x8b5098dd),(388,0xed0d782b),(391,0xceba4b8d),(392,0xe25856d8),(396,0x714f3cd4),(400,0xcbe2b7fa),(411,0x6ee6bf55),(412,0x63779edf),(413,0x84bd47ca),(414,0x352a3a7f),(420,0xe28cbfb4),(421,0xb7b6bc68),(423,0xef03cfef),(424,0xd75ed90e),(425,0xca15a082),(426,0xc7c697aa),(427,0x774485c1),(438,0x593d2cf9),(439,0x7260a99f),(440,0x7605afb9),(441,0xd3195e21),(452,0x9b443fe9),(472,0x25ac3d14),(506,0x0b9b50fb),(508,0xad0d186f),(510,0x602c49ba),(517,0x659c5414),(520,0xbf909be4)],thighs:[(1,[2,28,29,35,78,79,80]),(2,[39,65,66,72,83,84,85])]},
 Person{name:"Lucia",model:0x6b13b6b43f959856,suit:0xdb6ffe03,item:0x570fcb50,pool:&[(15,0x3aad80e2),(16,0xf8417029),(13,0xc09bd34f),(14,0xf4143e04),(18,0x3396c2f1),(25,0x0fdcb412),(51,0xd1557bf7),(52,0xb2ae51e4),(49,0xe6d3bf69),(50,0x4a90605e),(54,0x8d2f1152),(61,0xd42f2067),(77,0x3082960e),(78,0xdc0ac9bd),(80,0x3ac8c682),(83,0xa6cbb422),(84,0xfdc379bb),(81,0x8f1aa0f9),(103,0x2c1b7282),(104,0xa1d4255c),(102,0x05a5b129),(101,0x6b038453),(122,0x1de5b192),(126,0x3684e7f0),(128,0x073a2901),(129,0x5efb1f22),(130,0x31221477),(134,0x8a010d97),(137,0x7e68f267),(136,0x5e73adcb),(141,0x68824e3a),(143,0x35e3210a),(144,0xc36bf923),(148,0xc4540470),(151,0xfc93b19b),(150,0x9c046b90),(152,0x426bf26a),(165,0x4601793a),(168,0x8d54ede4),(169,0x628246ed),(172,0x9cd817a3),(174,0x350dbd42),(177,0x997733ea),(178,0x25f17531),(184,0xaa0601d5),(185,0x85b2d268),(189,0xdb7bcb6e),(193,0xd734ffce),(225,0xfbe4a1c8),(226,0x69c0fdd8),(227,0x2129cead),(228,0xe372de24),(229,0x7b5b7ed1),(230,0x0a6e86c4),(231,0xb52bf88e),(296,0x3027c26f),(326,0x9bc6c3e5),(347,0xb872b882),(351,0x3f3e7de1),(353,0xad2d283b),(354,0x276c0251),(355,0x8209f238),(359,0xd9922f36),(361,0x44944320),(362,0xe5d0ada8),(366,0xfc3c7a36),(368,0x7e236bb7),(369,0x1bb01def),(373,0x998a3537),(375,0xa4060825),(376,0xa77a6660),(377,0xeceef6d6),(390,0x91b0c5ea),(393,0x9c873418),(406,0x2abec1aa),(395,0x61b1b749),(397,0xa16cbc47),(400,0x8b5098dd),(401,0xed0d782b),(409,0xceba4b8d),(410,0xe25856d8),(414,0x714f3cd4),(418,0xcbe2b7fa),(429,0x6ee6bf55),(430,0x63779edf),(432,0x84bd47ca),(431,0x352a3a7f),(440,0xe28cbfb4),(439,0xb7b6bc68),(446,0xef03cfef),(442,0xd75ed90e),(444,0xca15a082),(443,0xc7c697aa),(445,0x774485c1),(459,0x593d2cf9),(460,0x7260a99f),(461,0x7605afb9),(462,0xd3195e21),(484,0x9b443fe9),(539,0x0b9b50fb),(541,0xad0d186f),(543,0x602c49ba)],thighs:[(1,[2,27,28,34,76,77,78]),(2,[38,63,64,70,82,83,84])]}];
static WHO:AtomicU32=AtomicU32::new(0);
pub fn person()->&'static Person{&PEOPLE[WHO.load(SeqCst) as usize]}
fn whose(kit:u64,suit:u64)->Option<u32>{PEOPLE.iter().position(|p|p.kit_state()==kit&&p.suit_state()==suit).map(|i|i as u32)}
/// The module's word for the coat and the suit: are they a known pair? Then the coat in use is for that person.
fn suit_known(kit:u64,suit:u64)->bool{whose(kit,suit).map(|i|WHO.store(i,SeqCst)).is_some()}
pub fn clock()->u64{viper_rt::sys::now_ms ( )}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Denied{NoService,InvalidName,Mapping,Torn,Header,Stale,State,Owner,Changed}
fn seq(x:u64)->bool{x!=0&&x&1==0}
fn parse_name(s:&str,prefix:&str,pid:u32)->Option<u64>{
 if pid==0{return None}
 let stem=format!("Local\\{prefix}_{pid:08X}_");
 let suffix=s.strip_prefix(&stem)?;
 if suffix.len()!=16||!suffix.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_lowercase()){return None}
 let life=u64::from_str_radix(suffix,16).ok()?;
 (life!=0).then_some(life)
}
type Open=unsafe extern "system" fn(u32,i32,*const u16)->*mut c_void;
type View=unsafe extern "system" fn(*mut c_void,u32,u32,u32,usize)->*const c_void;
type Close=unsafe extern "system" fn(*mut c_void)->i32;
type Unmap=unsafe extern "system" fn(*const c_void)->i32;
struct Mapping<const N:usize>{ptr:*const AtomicU64,handle:*mut c_void,unmap:Unmap,close:Close,life:u64}
impl<const N:usize> Drop for Mapping<N>{fn drop(&mut self){unsafe{(self.unmap)(self.ptr.cast());(self.close)(self.handle);}}}
unsafe fn proc(name:&str)->Option<*const c_void>{
 viper_rt::win32::resolve_proc("kernelbase.dll",name).or_else(||viper_rt::win32::resolve_proc("kernel32.dll",name))
}
impl<const N:usize> Mapping<N>{
 fn open(env:&str,prefix:&str)->Result<Self,Denied>{Self::open_access(env,prefix,4)}
 fn open_access(env:&str,prefix:&str,access:u32)->Result<Self,Denied>{
  let name=viper_rt::win32::env_var(env).ok_or(Denied::NoService)?;
  let life=parse_name(&name,prefix,viper_rt::win32::current_process_id()).ok_or(Denied::InvalidName)?;
  let mut wide:Vec<u16>=name.encode_utf16().collect();wide.push(0);
  unsafe{
   let open:Open=core::mem::transmute(proc("OpenFileMappingW").ok_or(Denied::Mapping)?);
   let view:View=core::mem::transmute(proc("MapViewOfFile").ok_or(Denied::Mapping)?);
   let unmap:Unmap=core::mem::transmute(proc("UnmapViewOfFile").ok_or(Denied::Mapping)?);
   let close:Close=core::mem::transmute(proc("CloseHandle").ok_or(Denied::Mapping)?);
   let h=open(access,0,wide.as_ptr());if h.is_null(){return Err(Denied::Mapping)}
   let p=view(h,access,0,0,N*8);
   if p.is_null(){close(h);return Err(Denied::Mapping)}
   if (p as usize)&7!=0{unmap(p);close(h);return Err(Denied::Mapping)}
   Ok(Self{ptr:p.cast(),handle:h,unmap,close,life})
  }
 }
 fn read(&self)->Result<[u64;N],Denied>{
  let p=unsafe{core::slice::from_raw_parts(self.ptr,N)};
  let before=p[0].load(SeqCst);if !seq(before){return Err(Denied::Torn)}
  let mut out=[0;N];for i in 0..N{out[i]=p[i].load(SeqCst);}
  if out[0]!=before||p[0].load(SeqCst)!=before{return Err(Denied::Torn)}
  Ok(out)
 }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct Actor{address:usize,slot:u32,handle:[u64;2],model:u64}
fn actor(p:&Ped<'_>)->Option<Actor>{
 let e=p.entity();if !e.is_alive(){return None}
 let handle=e.handle().ok()?;if handle.is_none(){return None}
 Some(Actor{address:e.address(),slot:e.slot(),handle:handle.0,model:p.model().ok()?.hash()})
}

// ---- switching the coat with the avatar
const ACT_ENV:&str="MODMEE_PRIVATE_COAT_ACTIVATE_V1";
const STATE_ENV:&str="MODMEE_PRIVATE_COAT_ACTSTATE_V1";
const ACT_PREFIX:&str="StandInPrivateCoatActivateV1";
const STATE_PREFIX:&str="StandInPrivateCoatActStateV1";
const ACT_MAGIC:u64=0x31444e414d4d4f43;
const STATE_MAGIC:u64=0x3154415453434953;
const ACT_TTL:u64=250;
const ACT_WAIT:u64=30_000;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Activation{pub life:u64,pub nonce:u64,pub source:[u64;2],pub source_address:usize,pub source_slot:u32,pub start:u64}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum IntentState{Idle,Armed,Pending,Ready,Stopped}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct IntentProof{pub activation:Activation,pub sequence:u64,pub load:u64,pub state:IntentState}
fn activation_header(s:&[u64;16],life:u64,now:u64)->Result<(),Denied>{
 if !seq(s[0]){return Err(Denied::Torn)}
 if life==0||s[1]!=STATE_MAGIC||s[2]!=1||s[3]!=128||s[4]!=life||s[15]>3||s[14]>4||(s[14]!=0&&s[5]!=0){return Err(Denied::Header)}
 if s[6]==0||now.checked_sub(s[6]).is_none_or(|age|age>ACT_TTL){return Err(Denied::Stale)}
 Ok(())
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct IdleSource{pub life:u64,pub sequence:u64,pub source:[u64;2],pub source_address:usize,pub source_slot:u32,pub readiness:u64}
/// V50 provider's read-only answer to "would ARM get past its first checks now?".
/// Advisory for refusing early only; Armed5 remains the sole authority.
pub const IDLE_READY:u64=1;
pub fn idle_blocker(readiness:u64)->Option<&'static str>{
 match readiness{
  IDLE_READY=>None,
  2=>Some("coat_not_selected"),
  3=>Some("provider_wardrobe_busy"),
  4=>Some("provider_outfit_mismatch"),
  _=>Some("provider_readiness_unknown"),
 }
}
fn idle_header(s:&[u64;16],life:u64,now:u64)->Result<(),Denied>{
 activation_header(s,life,now)?;
 // Producer Idle0 is only available dormant protocol, not no-child authority.
 // Exact role/loaded generation/no-child evidence is exclusively Armed5.
 if s[5]!=0||s[7..12]!=[0;5]||!suit_known(s[12],s[13]){return Err(Denied::State)}
 Ok(())
}
pub fn idle_source(g:&Game<'_>)->Result<IdleSource,Denied>{
 let state=Mapping::<16>::open(STATE_ENV,STATE_PREFIX)?;
 let s=state.read()?;idle_header(&s,state.life,crate::fur_coat::clock())?;
 let p=g.player().map_err(|_|Denied::Owner)?;let a=actor(&p).ok_or(Denied::Owner)?;
 if a.model!=person().model||a.handle[0]==0{return Err(Denied::Owner)}
 let p2=g.player().map_err(|_|Denied::Owner)?;
 if actor(&p2)!=Some(a)||state.read()?!=s{return Err(Denied::Changed)}
 Ok(IdleSource{life:state.life,sequence:s[0],source:a.handle,source_address:a.address,source_slot:a.slot,readiness:s[14]})
}
fn activation_status(s:&[u64;16],a:Activation,now:u64)->Result<IntentProof,Denied>{
 activation_header(s,a.life,now)?;
 let state=match s[5]{
  0 if s[7]==0&&s[11]==0=>IntentState::Idle,
  5=>IntentState::Armed,1=>IntentState::Pending,2=>IntentState::Ready,
  3|4=>IntentState::Stopped,_=>return Err(Denied::State)
 };
 if state!=IntentState::Idle&&
 (s[7]!=a.nonce||a.nonce==0||s[8..10]!=a.source||s[10]==0||
  s[12]!=person().kit_state()||s[13]!=person().suit_state()){return Err(Denied::Owner)}
 if matches!(state,IntentState::Armed|IntentState::Pending|IntentState::Ready)&&s[11]!=0{return Err(Denied::State)}
 Ok(IntentProof{activation:a,sequence:s[0],load:s[10],state})
}
fn activation_frame(a:Activation,sequence:u64,op:u64,now:u64)->[u64;16]{
 [sequence,ACT_MAGIC,1,128,a.life,op,now,a.nonce,a.source[0],a.source[1],person().model,person().kit_state(),person().suit_state(),0,0,0]
}
fn command_header(c:&[u64;16],a:Activation)->bool{
 seq(c[0])&&c[1]==ACT_MAGIC&&c[2]==1&&c[3]==128&&c[4]==a.life&&
 c[7]==a.nonce&&c[8..10]==a.source&&c[10]==person().model&&c[11]==person().kit_state()&&
 c[12]==person().suit_state()&&c[13..16]==[0,0,0]
}
fn source_matches(g:&Game<'_>,a:Activation)->Result<(),Denied>{
 let p=g.player().map_err(|_|Denied::Owner)?;let actual=actor(&p).ok_or(Denied::Owner)?;
 if actual.model!=person().model||actual.handle!=a.source||actual.address!=a.source_address||actual.slot!=a.source_slot{return Err(Denied::Owner)}
 Ok(())
}
fn write_exact_command(command:&Mapping<16>,previous:&[u64;16],frame:&[u64;16])->Result<(),Denied>{
 if previous[0]&1!=0||previous[0]>u64::MAX-2||frame[0]!=previous[0]+2{return Err(Denied::State)}
 let w=unsafe{core::slice::from_raw_parts(command.ptr,16)};
 if previous.iter().enumerate().any(|(i,&v)|w[i].load(SeqCst)!=v){return Err(Denied::Changed)}
 if w[0].compare_exchange(previous[0],previous[0]+1,SeqCst,SeqCst).is_err(){return Err(Denied::Changed)}
 for i in 1..16{w[i].store(frame[i],SeqCst)}
 w[0].store(frame[0],SeqCst);Ok(())
}
/// One explicit user F2 may ARM. No fallback if a profile was not preselected.
pub fn request_arm(g:&Game<'_>)->Result<Activation,Denied>{
 let state=Mapping::<16>::open(STATE_ENV,STATE_PREFIX)?;
 let now=crate::fur_coat::clock();let s=state.read()?;idle_header(&s,state.life,now)?;
 if idle_blocker(s[14]).is_some(){return Err(Denied::Changed)}
 let p=g.player().map_err(|_|Denied::Owner)?;let actual=actor(&p).ok_or(Denied::Owner)?;
 if actual.model!=person().model||actual.handle[0]==0{return Err(Denied::Owner)}
 let a=Activation{life:state.life,nonce:now.checked_mul(65536).and_then(|x|x.checked_add(1)).filter(|&v|v!=0).ok_or(Denied::State)?,source:actual.handle,source_address:actual.address,source_slot:actual.slot,start:now};
 let command=Mapping::<16>::open_access(ACT_ENV,ACT_PREFIX,6)?;
 if command.life!=a.life{return Err(Denied::InvalidName)}
 let w=unsafe{core::slice::from_raw_parts(command.ptr,16)};
 let mut previous=[0;16];for i in 0..16{previous[i]=w[i].load(SeqCst)}
 // Provider may initialize the empty command as all zero or an exact
 // versioned idle header; no unknown/replayed operation is accepted.
 let empty=previous==[0;16]||(seq(previous[0])&&previous[1]==ACT_MAGIC&&previous[2]==1&&previous[3]==128&&previous[4]==a.life&&previous[5..]==[0;11]);
 if !empty||previous[0]>u64::MAX-2{return Err(Denied::State)}
 source_matches(g,a)?;if state.read()?!=s{return Err(Denied::Changed)}
 write_exact_command(&command,&previous,&activation_frame(a,previous[0]+2,1,now))?;
 Ok(a)
}

// V51: after arming, the coat link only asks for the coat and reports on it.
// Nothing here grants or blocks writes to the player's own avatar.
const RUN_TTL:u64=5_000;
fn run_status(s:&[u64;16],a:Activation,now:u64)->Result<IntentState,Denied>{
 if s[6]==0||now.saturating_sub(s[6])>RUN_TTL{return Err(Denied::Stale)}
 activation_status(s,a,s[6]).map(|p|p.state)
}
pub fn coat_state(a:Activation)->Result<IntentState,Denied>{
 let state=Mapping::<16>::open(STATE_ENV,STATE_PREFIX)?;
 if state.life!=a.life{return Err(Denied::InvalidName)}
 let s=state.read()?;
 let r=run_status(&s,a,crate::fur_coat::clock())?;
 if r==IntentState::Stopped{
  static SAID:AtomicU64=AtomicU64::new(0);
  if SAID.swap(a.nonce,SeqCst)!=a.nonce{crate::log!("fur coat: the drawing module stopped, reason={}",s[11]);}
 }
 Ok(r)
}
fn run_command_ok(c:&[u64;16],a:Activation)->bool{command_header(c,a)&&matches!(c[5],1..=3)}
/// Ask the provider to show or hide the coat of this same request.
pub fn coat_command(a:Activation,show:bool)->Result<(),Denied>{
 let command=Mapping::<16>::open_access(ACT_ENV,ACT_PREFIX,6)?;
 if command.life!=a.life{return Err(Denied::InvalidName)}
 let previous=command.read()?;
 if !run_command_ok(&previous,a)||previous[0]>u64::MAX-2{return Err(Denied::State)}
 write_exact_command(&command,&previous,&activation_frame(a,previous[0]+2,if show{3}else{2},crate::fur_coat::clock()))
}

#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub enum Coat{#[default] Off,Asked,On,Away,Blocked}
#[derive(Clone,Copy,Debug,Default)]
pub struct CoatRun{pub state:Coat,since:u64,sent:u64,polled:u64,ready_since:u64,slow:bool,showing:bool,hidden:bool}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum Seen{Separate,Unknown,Shared}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum Step{Nothing,Show,Hide,On,Away,Slow}
impl CoatRun{
 fn step(&mut self,now:u64,want:bool,provider:Option<IntentState>,seen:Seen)->Step{
  use IntentState::*;
  let resend=self.sent==0||now.saturating_sub(self.sent)>=2000;
  // Blocked is final for this session, but the hide is repeated until the
  // provider reports that the coat is gone.
  if self.state==Coat::Blocked{
   if self.hidden{return Step::Nothing}
   if !self.showing&&matches!(provider,Some(Armed)|Some(Stopped)){self.hidden=true;return Step::Nothing}
   if resend{self.sent=now;self.showing=false;return Step::Hide}
   return Step::Nothing
  }
  if !want{
   if self.state==Coat::Off{return Step::Nothing}
   // Armed may still be the answer from before an unread show command.
   if (provider==Some(Armed)&&!self.showing)||provider==Some(Stopped){self.state=Coat::Off;self.sent=0;self.showing=false;return Step::Nothing}
   if resend||self.showing{self.sent=now;self.showing=false;return Step::Hide}
   return Step::Nothing
  }
  if self.state==Coat::Off{self.state=Coat::Asked;self.since=now;self.sent=now;self.ready_since=0;self.slow=false;self.showing=true;return Step::Show}
  if seen==Seen::Shared{self.state=Coat::Blocked;self.sent=now;self.showing=false;self.hidden=false;return Step::Hide}
  match provider{
   Some(Ready)=>{
    if self.state==Coat::On{return Step::Nothing}
    if self.ready_since==0{self.ready_since=now}
    // The provider already checked that its copy is a separate actor.
    if seen==Seen::Separate||now.saturating_sub(self.ready_since)>=3000{self.state=Coat::On;return Step::On}
    Step::Nothing
   }
   Some(Armed) if resend=>{self.sent=now;self.showing=true;Step::Show}
   Some(Pending)|Some(Stopped) if self.state==Coat::On=>{self.state=Coat::Away;self.since=now;self.ready_since=0;self.slow=false;Step::Away}
   Some(Pending)|Some(Armed)|Some(Stopped)=>{
    self.ready_since=0;
    if !self.slow&&now.saturating_sub(self.since)>=20000{self.slow=true;Step::Slow}else{Step::Nothing}
   }
   _=>Step::Nothing
  }
 }
}

struct Run{asked:Option<Activation>,armed:bool,coat:CoatRun,until:u64,next:u64,why:&'static str}
impl Run{const NEW:Run=Run{asked:None,armed:false,coat:CoatRun{state:Coat::Off,since:0,sent:0,polled:0,ready_since:0,slow:false,showing:false,hidden:false},until:0,next:0,why:""};}
static RUN:viper_rt::sys::Mutex<Run>=viper_rt::sys::Mutex::new(Run::NEW);
/// F3: the fur off, the avatar on. Until F3 again, F2, or another character is played.
static BARE:core::sync::atomic::AtomicBool=core::sync::atomic::AtomicBool::new(false);
/// What the player is told.
fn bare_press(on:bool,r:&Run,bare:bool)->(bool,&'static str){
 if !on{return(bare,"Press F2 first, then F3 takes the fur off and on")}
 if !r.armed||r.coat.state==Coat::Blocked{return(bare,"No fur here to switch, or it isn't on yet")}
 (!bare,if bare{"Fur on"}else{"Fur off"})
}
pub fn press_fur(on:bool)->&'static str{
 let r=RUN.lock();let was=BARE.load(SeqCst);let(now,said)=bare_press(on,&r,was);
 BARE.store(now,SeqCst);crate::log!("fur coat: F3: {said}");said
}
/// F2 was pressed. From then on the coat is asked for as long as the avatar is on: again after a change of character, and as soon as the wardrobe is ready.
pub fn pressed(on:bool){BARE.store(false,SeqCst);let mut r=RUN.lock();if on&&r.asked.is_none(){r.until=u64::MAX;r.next=0;r.why="";}}
/// The module took the request back: another character is played, or it has to start over.
fn given_back(state:Option<IntentState>,command:&[u64;16],life:u64)->bool{
 state==Some(IntentState::Idle)&&seq(command[0])&&command[1]==ACT_MAGIC&&command[4]==life&&command[5..]==[0;11]
}
/// Whose coats the module has (1 Jason, 2 Lucia), and whether the one in use isn't chosen in the wardrobe.
fn coats_here()->Option<(u64,bool)>{
 let m=Mapping::<16>::open(STATE_ENV,STATE_PREFIX).ok()?;
 (0..3).find_map(|_|{let s=m.read().ok()?;activation_header(&s,m.life,clock()).ok()?;Some((s[15],s[5]==0&&s[14]==2&&whose(s[12],s[13])==Some(1)))})
}
/// Lucia's coat is in use: she keeps what she wears. Her default outfit would take the suit off that the coat hangs on.
pub fn keeps_outfit(g:&Game<'_>)->bool{
 g.player().ok().and_then(|p|p.model().ok()).is_some_and(|m|m.hash()==PEOPLE[1].model)&&coats_here().is_some_and(|(here,unchosen)|here&2!=0&&!unchosen)
}
/// The copy that wears the coat (its handle, whose it is, its address), as the drawing module last told it.
fn child_of(v:&[u64;32],life:u64,now:u64)->Result<([u64;2],usize,usize),Denied>{
 if !seq(v[0]){return Err(Denied::Torn)}
 if life==0||v[1]!=0x313054414f434953||v[2]!=1||v[3]!=256||v[4]!=life{return Err(Denied::Header)}
 if v[5]!=31||v[9]!=person().kit_state()||v[18]==0||v[20]==0||v[21]==0{return Err(Denied::State)}
 if v[6]==0||now.saturating_sub(v[6])>RUN_TTL{return Err(Denied::Stale)}
 Ok(([v[18],v[19]],v[20]as usize,v[21]as usize))
}
fn child(a:Activation)->Result<([u64;2],usize,usize),Denied>{
 let m=Mapping::<32>::open("MODMEE_PRIVATE_COAT_V1","StandInPrivateCoatV1")?;
 if m.life!=a.life{return Err(Denied::InvalidName)}
 child_of(&m.read()?,m.life,clock())
}
/// Hairs on glowing skin glow with it.
fn glow(g:&Game<'_>,a:Activation,sw:&NativePedMeshSwap){
 static LAST:AtomicU32=AtomicU32::new(0);
 let c=match child(a){Ok(c)=>c,Err(e)=>{if LAST.swap(e as u32+1,SeqCst)!=e as u32+1{crate::log!("fur coat glow: waits, {e:?}");}return}};
 let Some((dh,near,far))=crate::native_mesh::coat_groups(g,person().item,c) else{return};
 if !near.iter().chain(&far).any(|s|sw.host_sgs.contains(s)){crate::native_mesh::coat_glow_step(g,dh,&near,&far,sw)}
}
/// Once every half second: the coats there are, whoever wears them, for ray tracing.
fn rays(g:&Game<'_>){
 static NEXT:AtomicU64=AtomicU64::new(0);
 let now=clock();if now<NEXT.load(SeqCst){return}
 NEXT.store(now+500,SeqCst);
 let items=[PEOPLE[0].item,PEOPLE[1].item];
 let me=g.player().ok().and_then(|p|p.model().ok()).map(|m|m.hash());
 let v:Vec<(usize,bool)>=g.peds().iter().filter_map(|p|crate::native_mesh::coat_handler(p,&items)).map(|(dh,k)|(dh,me==Some(PEOPLE[k].model))).collect();
 crate::native_mesh::coat_rays(&v);
 crate::native_mesh::pose_room_check();
}
/// Once a frame. `on`: the avatar is switched on, `avatar`: it is drawn right now.
pub fn tick(g:&Game<'_>,on:bool,avatar:bool,swap:Option<&NativePedMeshSwap>){
 rays(g);
 let now=clock();let mut r=RUN.lock();
 let Some(a)=r.asked else{
  if !on||now>=r.until||now<r.next{return}
  r.next=now+if r.why.is_empty(){150}else{300};
  match request_arm(g){
   Ok(a)=>{r.asked=Some(a);r.until=u64::MAX;r.next=now+200;crate::log!("fur coat: asked for");}
   // F2 may come before the drawing module is up (it needs up to a minute after the start): looked for once a second, for ten minutes.
   Err(Denied::NoService)=>{if r.until==u64::MAX{r.until=now+600_000;crate::log!("fur coat: not yet: no drawing module so far");}r.next=now+1000;}
   Err(e)=>{
    let why=blocker(g).unwrap_or(match e{Denied::Owner=>if person().name=="Lucia"{"Lucia has to be played"}else{"Jason has to be played"},_=>"the drawing module isn't ready"});
    static LINES:AtomicU32=AtomicU32::new(0);
    if why!=r.why{r.why=why;if LINES.fetch_add(1,SeqCst)<60{crate::log!("fur coat: not yet: {why}");}}
   }
  }
  return
 };
 if now<r.next{return}
 r.next=now+100;
 let provider=coat_state(a).ok();
 if provider==Some(IntentState::Idle)&&Mapping::<16>::open(ACT_ENV,ACT_PREFIX).and_then(|m|Ok((m.read()?,m.life))).is_ok_and(|(c,life)|given_back(provider,&c,life)){
  crate::log!("fur coat: starts over");BARE.store(false,SeqCst);
  *r=Run{until:r.until,next:now+100,..Run::NEW};
  return
 }
 if !r.armed{
  match provider{
   Some(IntentState::Armed)=>{r.armed=true;crate::log!("fur coat: ready");}
   Some(IntentState::Stopped)=>{if r.why!="stopped"{r.why="stopped";crate::log!("fur coat: can't be used until the game is started again");}return}
   _=>return
  }
 }
 // Once shown it stays through the short gaps when the game rebuilds the outfit.
 let want=on&&!BARE.load(SeqCst)&&(avatar||r.coat.state!=Coat::Off);
 let before=r.coat;
 let step=r.coat.step(now,want,provider,Seen::Unknown);
 let sent=match step{Step::Show=>coat_command(a,true),Step::Hide=>coat_command(a,false),_=>Ok(())};
 if sent.is_err(){r.coat=before;return}
 match step{
  Step::Show=>crate::log!("fur coat: show"),Step::Hide=>crate::log!("fur coat: hide"),Step::On=>crate::log!("fur coat: on"),
  Step::Away=>crate::log!("fur coat: gone for a moment"),Step::Slow=>crate::log!("fur coat: still not there after 20 s"),Step::Nothing=>{}
 }
 if let (true,Coat::On,Some(IntentState::Ready),Some(sw))=(want,r.coat.state,provider,swap){glow(g,a,sw)}
}
fn blocker(g:&Game<'_>)->Option<&'static str>{
 match idle_source(g).ok()?.readiness{IDLE_READY=>None,2=>Some("the coat isn't chosen in the wardrobe"),3=>Some("the wardrobe is busy"),4=>Some("the outfit doesn't fit"),_=>None}
}

/// The suit the coat hangs on, by the item number in the outfit list.
pub fn is_suit(item:Option<u32>)->bool{PEOPLE.iter().any(|p|item==Some(p.suit))}

// ---- how the skin moves
/// One line to the drawing module for each person: both can have fur on at the same time.
const SKIN_LINE:[(&str,&str);2]=[("MODMEE_PRIVATE_COAT_SKIN_V1","StandInPrivateCoatSkinV1"),("MODMEE_PRIVATE_COAT_SKIN_V1L","StandInPrivateCoatSkinV1L")];
const SKIN_MAGIC:u64=0x314e494b53434953;
pub const SKIN_WORDS:usize=512;
pub const EXTRAS:usize=64;
pub const SHAPES:usize=36;
const SKIN_ROLE:usize=10;
const SKIN_TURN:usize=40;
const SKIN_SHAPE:usize=SKIN_TURN+6*EXTRAS+2;
const SKIN_SHAPED:usize=SKIN_SHAPE+SHAPES/2;
/// Written here: the skin of so many moving parts can hang on the bones of `pool`, and whether it does.
const SKIN_ASK:usize=SKIN_TURN+6*EXTRAS;
/// Written by the drawing module: when it last posed those bones in the wearer's own skeleton (0 = it doesn't).
const SKIN_CARRIED:usize=SKIN_WORDS-3;
/// Which bones carry which moving parts: four to a word, bone number and part times 1024.
const SKIN_HANG:usize=SKIN_SHAPED+8;
/// First word this side never writes.
const SKIN_END:usize=SKIN_HANG+HANG/4;
/// Written by the drawing module: how many moving parts the coat has, and which (four to a word).
const SKIN_WANT:usize=SKIN_WORDS-32;
const _:()=assert!(SKIN_ROLE+ROLES.len()<=SKIN_TURN&&SKIN_END<=SKIN_WANT&&SKIN_WANT+1+EXTRAS/4<=SKIN_WORDS-3);
/// Points go onto the bones once they were posed ten times running, and off when they weren't for more than four looks.
/// Counts looks, not time: a stall stops both sides.
#[derive(Clone,Copy,Default)]
pub struct Gate{last:u64,same:u32,good:u32,on:bool}
impl Gate{
 pub fn look(&mut self,carried:u64,able:bool)->bool{
  if carried==0||!able{*self=Self::default();return false}
  if carried!=self.last{self.last=carried;self.same=0;self.good=(self.good+1).min(1000);}else{self.same+=1;}
  if self.same>4{self.good=0;self.on=false;}else if self.good>=10{self.on=true;}
  self.on
 }
}
/// Bones and shares of a point that was moved by `moved` before its own four moved it: the four biggest, and the share that had no place.
/// The unused places repeat the strongest.
pub fn carry_row(own:[(u32,u8);4],moved:&[(u32,f32)])->Option<([u32;4],[f32;4],f32)>{
 let left=1.0-moved.iter().map(|s|s.1).sum::<f32>();
 if !(left>=-0.02){return None}
 let sum=own.iter().map(|o|o.1 as f32).sum::<f32>();if !(sum>0.0){return None}
 let mut v:Vec<(u32,f32)>=Vec::new();
 let mut add=|b:u32,w:f32|{if w>0.001{if let Some(x)=v.iter_mut().find(|x|x.0==b){x.1+=w}else{v.push((b,w))}}};
 for (b,w) in own{add(b,w as f32/sum*left.max(0.0));}
 for &(b,w) in moved{add(b,w);}
 if v.is_empty(){return None}
 v.sort_by(|a,b|b.1.total_cmp(&a.1));
 let lost=v.iter().skip(4).map(|x|x.1).sum::<f32>();v.truncate(4);
 let all=v.iter().map(|x|x.1).sum::<f32>();
 let mut out=([v[0].0;4],[0.0;4],lost);
 for (k,x) in v.iter().enumerate(){out.0[k]=x.0;out.1[k]=x.1/all;}
 Some(out)
}
/// The game draws an outfit part with the part's own bones, whatever its slots were changed to. So its moving points hang on bones of the pool that it has
/// itself (`ids`: the bone of each slot) and that nothing of the avatar uses (`avoid`: bones). One for each of `parts`, as far as they go: (part of the coat, slot, bone).
pub fn own_slots(who:&Person,parts:&[u16],ids:&[u16],avoid:&mut Vec<u16>)->Vec<(u16,u16,u16)>{
 let mut free=ids.iter().enumerate().filter(|(k,b)|who.pool.iter().any(|p|p.0==**b)&&!ids[..*k].contains(b));
 let mut out=Vec::new();
 for &e in parts{
  let Some((k,&b))=free.by_ref().find(|x|!avoid.contains(x.1)) else{break};
  avoid.push(b);out.push((e,k as u16,b));
 }
 out
}
/// The upper outfit piece meets the legs at the hips, but has none of the bones the legs hang on: its edge moved a little differently, a crack. Those points get a
/// spare bone that the drawing module poses exactly like the legs' one. (side, slots of this piece to give up), `ids`: its bones, `used`: slots its points are on.
pub fn other_thighs(who:&Person,ids:&[u16],used:&[u16],roles:&[u16;ROLES.len()])->Vec<(u16,Vec<u16>)>{
 let mut out=Vec::new();
 for (side,(r,near)) in who.thighs.iter().enumerate(){
  let legs=roles[*r];
  if legs==u16::MAX||!near.contains(&legs){continue}
  let v:Vec<u16>=used.iter().copied().filter(|&k|ids.get(k as usize).is_some_and(|b|*b!=legs&&near.contains(b))).collect();
  if !v.is_empty(){out.push((side as u16,v));}
 }
 out
}
/// A point's four slots with some of them replaced.
pub fn on_thigh(b:[u32;4],to:&[(u32,Vec<u16>)])->[u32;4]{b.map(|x|to.iter().find(|t|t.1.iter().any(|&k|k as u32==x)).map_or(x,|t|t.0))}
/// Do the slots stand for these bones, in this list? (as `skin_roles`)
pub fn hang_fits(slots:&[(u16,u16,u16)],at:Option<usize>,card:impl Fn(usize)->Option<u16>,bone:impl Fn(usize)->Option<u16>)->bool{
 !slots.is_empty()&&at.is_some_and(|s|slots.iter().all(|p|card(s+p.1 as usize).and_then(|x|bone(x as usize))==Some(p.2)))
}
/// Most bones the skin of moving parts can hang on.
pub const HANG:usize=96;
/// What the coat of this wearer tells the avatar mod. Empty without a coat.
#[derive(Clone,Default,Debug,PartialEq)]
pub struct Reply{pub list:Vec<u16>,pub carried:u64}
/// The body parts the coat knows, in its order.
pub const ROLES:[&str;24]=["Hips","L_Thigh","R_Thigh","L_Calf","R_Calf","L_Foot","R_Foot","Spine3","Spine5","L_Clavicle","R_Clavicle","L_UpperArm","R_UpperArm","L_Forearm","R_Forearm","L_Hand","R_Hand","Head","L_ForearmRollA","L_ForearmRollB","R_ForearmRollA","R_ForearmRollB","Neck0","Spine2"];
/// Where the installed avatar hangs one of them: which of its outfit parts, the palette slot there, and the bone
/// that slot stood for before the install and after it (the game swaps between the two lists).
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Place{pub role:u8,pub host:u8,pub slot:u16,pub was:u16,pub now:u16}
/// `joints`: (name, triangles on it, outfit part, slot, bone before, bone after). The chest is two joints, and each has its own
/// place in the coat: the game can bend them apart. An avatar without the upper one has the lower one speak for both.
pub fn places(joints:&[(&str,usize,u8,u16,u16,u16)])->(Vec<Place>,alloc::string::String){
 let mut out=Vec::new();let mut odd=alloc::string::String::new();
 let upper=joints.iter().any(|j|j.1>0&&j.0.eq_ignore_ascii_case("Spine3"));
 for (k,&r) in ROLES.iter().enumerate(){
  let same=|n:&str|n.eq_ignore_ascii_case(r)||(r=="Spine3"&&!upper&&n.eq_ignore_ascii_case("Spine2"));
  let Some(b)=joints.iter().filter(|j|same(j.0)&&j.1>0).max_by_key(|j|j.1) else{continue};
  for j in joints.iter().filter(|j|same(j.0)&&j.1>0&&j.5!=b.5){odd.push_str(&format!(" {} ({} triangles) on bone {} but {} ({}) on {}",j.0,j.1,j.5,b.0,b.1,b.5));}
  out.push(Place{role:k as u8,host:b.2,slot:b.3,was:b.4,now:b.5});
 }
 (out,odd)
}
/// The bone each part really hangs on this frame. `at(host)` is where the part's near list starts in `cards`,
/// `cards[at+slot]` a place in `bones`. Only the two bones the install knows; too few = another list than ours.
pub fn skin_roles(places:&[Place],at:impl Fn(usize)->Option<usize>,card:impl Fn(usize)->Option<u16>,bone:impl Fn(usize)->Option<u16>)->Option<[u16;ROLES.len()]>{
 let mut out=[u16::MAX;ROLES.len()];let mut known=0;
 for p in places{
  let Some(x)=at(p.host as usize).and_then(|s|card(s+p.slot as usize)).and_then(|c|bone(c as usize)) else{continue};
  if x==p.was||x==p.now{out[p.role as usize]=x;known+=1;}
 }
 (known>0&&known+3>=places.len()).then_some(out)
}
/// The joints the coat asks for, in its order. None: not a usable list.
pub fn wants(count:u64,word:impl Fn(usize)->u64)->Option<Vec<u16>>{
 if count==0||count>EXTRAS as u64+1{return None}
 Some((0..count as usize-1).map(|k|(word(k/4)>>(16*(k%4)))as u16).collect())
}
pub fn skin_frame(life:u64,now:u64,source:usize,skel:usize,roles:Option<&[u16;ROLES.len()]>,wants:&[u16],turns:&[(u16,[f32;12])],shapes:Option<[f32;SHAPES]>)->[u64;SKIN_WORDS]{
 let mut w=[0u64;SKIN_WORDS];
 w[1]=SKIN_MAGIC;w[2]=4;w[3]=(SKIN_WORDS*8)as u64;w[4]=life;w[5]=now;w[6]=source as u64;w[7]=skel as u64;
 if let Some(r)=roles{for (k,&b) in r.iter().enumerate(){if b!=u16::MAX{w[SKIN_ROLE+k]=b as u64+1;w[9]+=1;}}}
 for (k,&j) in wants.iter().enumerate().take(EXTRAS){
  let Some((_,m))=turns.iter().find(|t|t.0==j) else{continue};
  if !m.iter().all(|x|x.is_finite()){continue}
  w[8]|=1<<k;
  for i in 0..6{w[SKIN_TURN+6*k+i]=pack(m[2*i].to_bits(),m[2*i+1].to_bits());}
 }
 if let Some(s)=shapes.filter(|s|s.iter().all(|x|x.is_finite())){
  for i in 0..SHAPES/2{w[SKIN_SHAPE+i]=pack(s[2*i].to_bits(),s[2*i+1].to_bits());}
  w[SKIN_SHAPED]=1;
 }
 w
}
fn put_hung(f:&mut [u64;SKIN_WORDS],hung:&[(u16,u16,u16)],on:bool){
 if hung.len()>HANG||hung.iter().any(|h|h.0 as usize>=EXTRAS||h.2>1023){return}
 for (i,h) in hung.iter().enumerate(){f[SKIN_HANG+i/4]|=((h.2|h.0<<10) as u64)<<(16*(i%4));}
 f[SKIN_ASK]=hung.len() as u64;f[SKIN_ASK+1]=on as u64;
}
#[path="fur_wind.rs"] mod fur_wind;
pub use fur_wind::{WindClock,WindSample};
const _:()=assert!(fur_wind::START==SKIN_SHAPED+1&&fur_wind::END<=SKIN_HANG&&fur_wind::WORDS==SKIN_WORDS);
/// The closures are only called when the coat of this very wearer asks.
/// Whose body is this?
pub fn person_of(model:u64)->Option<usize>{PEOPLE.iter().position(|p|p.model==model)}
pub fn person_at(i:usize)->&'static Person{&PEOPLE[i]}
pub fn publish_skin(who:usize,source:usize,skel:usize,wind:WindSample,wet:u8,roles:impl FnOnce()->Option<[u16;ROLES.len()]>,turns:impl FnOnce(&[u16])->Vec<(u16,[f32;12])>,shapes:impl FnOnce()->Option<[f32;SHAPES]>,hang:impl FnOnce(&[u16])->(Vec<(u16,u16,u16)>,bool))->Reply{
 let Ok(m)=Mapping::<SKIN_WORDS>::open_access(SKIN_LINE[who].0,SKIN_LINE[who].1,6) else{return Reply::default()};
 let w=unsafe{core::slice::from_raw_parts(m.ptr,SKIN_WORDS)};
 if source==0||w[SKIN_WORDS-1].load(SeqCst)!=source as u64{return Reply::default()}
 let Some(list)=wants(w[SKIN_WANT].load(SeqCst),|i|w[SKIN_WANT+1+i].load(SeqCst)) else{return Reply::default()};
 let r=roles();let mut f=skin_frame(m.life,clock(),source,skel,r.as_ref(),&list,&turns(&list),shapes());
 let (hung,on)=hang(&list);put_hung(&mut f,&hung,on);
 let back=Reply{carried:w[SKIN_CARRIED].load(SeqCst),list};
 let before=w[0].load(SeqCst);
 if before&1!=0||before>u64::MAX-2||w[0].compare_exchange(before,before+1,SeqCst,SeqCst).is_err(){return back}
 fur_wind::put(&mut f,wind,before+2,wet);
 for i in 1..SKIN_END{w[i].store(f[i],SeqCst)}
 w[0].store(before+2,SeqCst);
 static SAID:[AtomicU64;2]=[AtomicU64::new(u64::MAX),AtomicU64::new(u64::MAX)];
 let key=f[8].count_ones()as u64|(f[9]<<32);
 static LINES:AtomicU32=AtomicU32::new(0);
 if SAID[who].swap(key,SeqCst)!=key&&LINES.fetch_add(1,SeqCst)<60{crate::log!("fur coat: {}: {} of {} body bones known, {} of {} moving parts, bones {:?}",PEOPLE[who].name,f[9],ROLES.len(),f[8].count_ones(),back.list.len(),r);}
 back
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn the_list_of_joints(){
  let words=[pack(5|(7<<16),9|(300<<16)),11];
  assert_eq!(wants(6,|i|words[i]),Some(alloc::vec![5,7,9,300,11]));
  assert_eq!(wants(1,|_|0),Some(Vec::new()));assert_eq!(wants(0,|_|0),None);assert_eq!(wants(EXTRAS as u64+2,|_|0),None);
 }
 #[test]fn a_frame_has_only_what_was_asked_for_and_finite(){
  let t=|j:u16,v:f32|(j,[v;12]);let mut bad=[1f32;12];bad[3]=f32::NAN;
  let f=skin_frame(3,1000,77,88,None,&[4,9,2],&[t(2,0.5),t(100,1.0),(9,bad)],Some([0.25;SHAPES]));
  assert_eq!((f[1],f[2],f[4],f[5],f[6],f[7]),(SKIN_MAGIC,4,3,1000,77,88));assert_eq!(f[8],1<<2);
  assert_eq!(f[SKIN_TURN+12],pack(0.5f32.to_bits(),0.5f32.to_bits()));assert!(f[SKIN_TURN..SKIN_TURN+12].iter().all(|&x|x==0));
  assert_eq!(f[SKIN_SHAPED],1);assert!(f[SKIN_END..].iter().all(|&x|x==0));
 }
 #[test]fn moving_parts_change_over_only_while_the_bones_are_posed(){
  let mut g=Gate::default();
  for t in 1..10{assert!(!g.look(t,true));}
  assert!(g.look(10,true));for _ in 0..4{assert!(g.look(10,true));}
  assert!(g.look(11,true));for _ in 0..4{assert!(g.look(11,true));}
  assert!(!g.look(11,true)&&!g.look(12,true));for t in 13..21{assert!(!g.look(t,true));}
  assert!(g.look(21,true)&&!g.look(22,false)&&!g.look(23,true));for t in 24..40{g.look(t,true);}assert!(!g.look(0,true));
 }
 #[test]fn shares_of_a_moved_point(){
  let own=[(185,255),(3,0),(3,0),(3,0)];
  let (b,w,l)=carry_row(own,&[(8,0.6),(33,0.15)]).unwrap();
  assert_eq!((b,l),([8,185,33,8],0.0));assert!((w[0]-0.6).abs()<1e-6&&(w[1]-0.25).abs()<1e-6&&(w[2]-0.15).abs()<1e-6&&w[3]==0.0);
  assert_eq!(carry_row(own,&[(8,1.0)]).unwrap(),([8;4],[1.0,0.0,0.0,0.0],0.0));assert_eq!(carry_row(own,&[]).unwrap().0,[185;4]);
  let (b,w,l)=carry_row([(1,100),(2,100),(3,55),(9,0)],&[(8,0.35),(33,0.35)]).unwrap(); // five: the smallest goes
  assert_eq!(b,[8,33,1,2]);assert!((l-0.3*55.0/255.0).abs()<1e-5&&(w.iter().sum::<f32>()-1.0).abs()<1e-5);
  assert!(carry_row(own,&[(8,0.9),(33,0.3)]).is_none());assert!(carry_row([(1,0);4],&[(8,0.3)]).is_none());assert!(carry_row(own,&[(8,f32::NAN)]).is_none());
 }
 #[test]fn every_part_uses_bones_it_has(){
  for (n,who) in PEOPLE.iter().enumerate(){
  let q=|k:usize|who.pool[k].0;let one=[1,q(0),q(1),2,q(2),q(0),q(3)];let two=[q(3),q(4),1,q(1),q(5)];
  let mut avoid=alloc::vec![1,2,q(1)];
  let a=own_slots(who,&[7,8],&one,&mut avoid);assert_eq!(a,[(7,1,q(0)),(8,4,q(2))]);
  let b=own_slots(who,&[8,9,10,11],&two,&mut avoid);assert_eq!(b,[(8,0,q(3)),(9,1,q(4)),(10,4,q(5))]); // one too few: the last stays
  let mut r=[u16::MAX;ROLES.len()];r[1]=35;r[2]=72;assert_eq!((ROLES[1],ROLES[2]),("L_Thigh","R_Thigh"));
  let t=other_thighs(&PEOPLE[0],&[5,29,79,66,35],&[0,1,2,3],&r);assert_eq!(t,[(0,alloc::vec![1,2]),(1,alloc::vec![3])]);
  assert!(other_thighs(&PEOPLE[0],&[35,72,81],&[0,1,2],&r).is_empty()&&other_thighs(&PEOPLE[0],&[29],&[0],&[u16::MAX;ROLES.len()]).is_empty());
  assert_eq!(on_thigh([1,0,3,2],&[(7,alloc::vec![1,2]),(8,alloc::vec![3])]),[7,0,8,7]);
  assert_eq!(avoid.len(),8);
  let fits=|at,l:&[u16]|hang_fits(&b,at,|i|(i>=10).then_some(i as u16-10),|i|l.get(i).copied());
  assert!(fits(Some(10),&two)&&!fits(Some(11),&two)&&!fits(None,&two)&&!fits(Some(10),&one)&&!hang_fits(&[],Some(0),|_|Some(0),|_|Some(0)));
  let mut f=[0u64;SKIN_WORDS];put_hung(&mut f,&b,true);assert_eq!((f[SKIN_ASK],f[SKIN_ASK+1]),(3,1));
  for (i,h) in b.iter().enumerate(){let x=f[SKIN_HANG]>>(16*i)&0xffff;assert_eq!(((x>>10) as u16,(x&1023) as u16),(h.0,h.2));}
  let mut f=[0u64;SKIN_WORDS];put_hung(&mut f,&[(64,0,5)],true);assert_eq!(f,[0;SKIN_WORDS]);
  }
 }
 #[test]fn the_suit_says_whose_coat_it_is(){
  let (j,l)=(&PEOPLE[0],&PEOPLE[1]);assert!(j.item!=l.item);
  assert_eq!((whose(j.kit_state(),j.suit_state()),whose(l.kit_state(),l.suit_state()),whose(j.kit_state(),l.suit_state()),whose(l.kit_state(),j.suit_state()),whose(0,0)),(Some(0),Some(1),None,None,None));
  let mut c=[0u64;16];c[0]=8;c[1]=ACT_MAGIC;c[2]=1;c[3]=128;c[4]=7;
  assert!(given_back(Some(IntentState::Idle),&c,7)&&!given_back(Some(IntentState::Idle),&c,8)&&!given_back(Some(IntentState::Armed),&c,7)&&!given_back(None,&c,7));
  let mut d=c;d[7]=5;assert!(!given_back(Some(IntentState::Idle),&d,7));d=c;d[0]=9;assert!(!given_back(Some(IntentState::Idle),&d,7));
  assert!(is_suit(Some(0xfe635241))&&is_suit(Some(0xdb6ffe03))&&!is_suit(Some(PEOPLE[0].item))&&!is_suit(None));
  let l=&PEOPLE[1];let mut r=[u16::MAX;ROLES.len()];r[1]=34;r[2]=70;
  assert_eq!(other_thighs(l,&[5,28,77,64,34],&[0,1,2,3],&r),[(0,alloc::vec![1,2]),(1,alloc::vec![3])]);
 }
 #[test]fn places_come_from_the_install(){
  let j=[("Hips",900,0,26,82,1),("Spine2",300,1,23,497,497),("Spine3",800,1,64,510,498),("Neck0",50,1,25,318,318),("Head",0,1,9,221,307),("tail",70,1,3,4,4)];
  let (p,odd)=places(&j);let at=|n:&str|ROLES.iter().position(|r|*r==n).unwrap();
  let has=|n:&str|p.iter().find(|x|x.role as usize==at(n)).copied();
  assert_eq!(p.len(),4);assert!(has("Head").is_none()&&has("Spine5").is_none());assert_eq!((has("Spine3").unwrap().slot,has("Spine2").unwrap().slot),(64,23));assert!(odd.is_empty());
  let (one,_)=places(&j[..2]);assert_eq!(one.iter().map(|x|(x.role as usize,x.slot)).collect::<Vec<_>>(),[(at("Hips"),26),(at("Spine3"),23),(at("Spine2"),23)]);
  let run=|hips:u16,neck:u16|skin_roles(&p,|h|Some(h*100),|s|Some(s as u16),move|c|Some(match c{26=>hips,123=>497,164=>498,125=>neck,_=>9}));
  let r=run(82,318).unwrap();assert_eq!((r[at("Hips")],r[at("Spine3")],r[at("Spine2")],r[at("Neck0")],r[at("Head")]),(82,498,497,318,u16::MAX));
  assert_eq!(run(1,318).unwrap()[at("Hips")],1);assert_eq!(run(7,318).unwrap()[at("Hips")],u16::MAX);
  assert_eq!(skin_roles(&p,|_|Some(0),|_|Some(0),|_|Some(7)),None);assert_eq!(skin_roles(&[],|_|Some(0),|_|Some(0),|_|Some(7)),None);
 }
 #[test]fn the_copy_is_only_believed_when_fresh_and_ours(){
  let mut v=[0u64;32];v[0]=2;v[1]=0x313054414f434953;v[2]=1;v[3]=256;v[4]=7;v[5]=31;v[6]=1000;v[9]=person().kit_state();v[18]=5;v[19]=6;v[20]=70;v[21]=80;
  assert_eq!(child_of(&v,7,1001).ok(),Some(([5,6],70,80)));assert!(child_of(&v,8,1001).is_err());assert!(child_of(&v,7,1001+RUN_TTL).is_err());
  for (k,x) in [(0,3),(5,30),(9,1),(18,0),(20,0),(21,0)]{let mut w=v;w[k]=x;assert!(child_of(&w,7,1001).is_err(),"{k}");}
 }
 #[test]fn f3_takes_the_fur_off_and_on(){
  let mut r=Run::NEW;
  assert_eq!(bare_press(false,&r,false).0,false);assert_eq!(bare_press(true,&r,false).0,false);
  r.armed=true;r.coat.state=Coat::On;let a=bare_press(true,&r,false);assert_eq!(a,(true,"Fur off"));assert_eq!(bare_press(true,&r,true),(false,"Fur on"));
  r.coat.state=Coat::Blocked;assert!(!bare_press(true,&r,false).0);
  // off and on again while the avatar stays
  let mut c=CoatRun::default();use IntentState::*;
  assert_eq!(c.step(0,true,Some(Armed),Seen::Unknown),Step::Show);c.step(100,true,Some(Ready),Seen::Separate);assert_eq!(c.state,Coat::On);
  assert_eq!(c.step(5000,false,Some(Ready),Seen::Unknown),Step::Hide);assert_eq!(c.step(5100,false,Some(Armed),Seen::Unknown),Step::Nothing);assert_eq!(c.state,Coat::Off);
  assert_eq!(c.step(6000,true,Some(Armed),Seen::Unknown),Step::Show);
 }
 #[test]fn the_coat_follows_the_avatar(){
  use IntentState::*;let mut c=CoatRun::default();
  assert_eq!(c.step(1000,false,Some(Armed),Seen::Unknown),Step::Nothing);
  assert_eq!(c.step(1100,true,Some(Armed),Seen::Unknown),Step::Show);
  assert_eq!(c.step(1200,true,Some(Pending),Seen::Unknown),Step::Nothing);
  assert_eq!(c.step(2000,true,Some(Ready),Seen::Unknown),Step::Nothing);
  assert_eq!(c.step(5100,true,Some(Ready),Seen::Unknown),Step::On);
  assert_eq!(c.step(5200,false,Some(Ready),Seen::Unknown),Step::Hide);
  assert_eq!(c.step(5300,false,Some(Armed),Seen::Unknown),Step::Nothing);assert_eq!(c.state,Coat::Off);
  assert_eq!(c.step(5400,true,Some(Armed),Seen::Unknown),Step::Show);
 }
 /// Against the drawing module's own reader: tests/wire.cmd gives the list and reads the frame back.
 #[test]fn the_drawing_module_reads_what_we_write(){
  let (Ok(want),Ok(out))=(std::env::var("FUR_WANT"),std::env::var("FUR_FRAME")) else{return};
  let w:Vec<u64>=std::fs::read(want).unwrap().chunks(8).map(|c|u64::from_le_bytes(c.try_into().unwrap())).collect();assert_eq!(w.len(),SKIN_WORDS);
  let list=wants(w[SKIN_WANT],|i|w[SKIN_WANT+1+i]).unwrap();
  let turns:Vec<(u16,[f32;12])>=list.iter().rev().map(|&j|{let (s,c)=(0.01*(j%97) as f32).sin_cos();(j,[c,-s,0.0,j as f32*0.001,s,c,0.0,0.25,0.0,0.0,1.0,-0.5])}).collect();
  let roles:[u16;ROLES.len()]=core::array::from_fn(|i|std::env::var("FUR_BONES").unwrap().split(',').nth(i).unwrap().parse().unwrap());
  let mut f=skin_frame(5,1000,77,88,Some(&roles),&list,&turns,Some(core::array::from_fn(|i|i as f32*0.02)));f[0]=2;
  std::fs::write(out,f.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
 }
}
