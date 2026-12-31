// Xil isolated multi-helper coat runtime proposal. NO game hook or install.
// Requires expanded coat allocation and runtime proof of every helper map.
// Original V60 clothes/body/ear/shape paths must complete first.
#pragma once
#include "coat_skin.hpp"
#include "helper_reach.hpp"
#include <array>
#include <algorithm>
#include <cmath>
#include <cstring>
#include <cstdint>
namespace xil::fur_multi {
using modmee::coat::Bone;using modmee::coat::Xf;
inline constexpr int max_helpers=67; // 86 existing +67 =153 offline format cap
inline constexpr float max_offset=.0145f; // hard global upper bound; LUT caps every actual anchor
inline constexpr float max_affine_error=.0001f;
// A tip bone cannot copy a squeezed body bone exactly. What counts is how far the hair tips end up off,
// at the tips themselves: this much is a hair leaning a little, more in a single frame is only counted.
inline constexpr float tip_error_fatal=.060f;
//  // 0.10mm over a full 1m basis (rounded native bind quats)
struct Entry{Bone source,helper;int parent_index;};
struct Lease{
 uintptr_t actor=0,wearer=0;uint64_t generation=0,frame=0,wind_frame=0;
 float* data=nullptr;const int16_t* map=nullptr;int slots=0,bones=0;
 bool private_copy=false,expanded_active=false,ids_verified=false,source_current=false,physics_enabled=false,visible=false;
};
enum class Status{NoPoseRequired,RestClones,MotionClones,RefuseAndFallback};
inline bool owned(const Lease& l) noexcept {
 return l.private_copy&&l.actor&&l.wearer&&l.generation&&l.data&&l.map&&l.slots>0&&l.slots<=2048&&l.bones>0&&l.bones<=4096&&l.ids_verified;
}
inline int slot(const Lease& l,int i) noexcept {
 if(i<0||i>=l.bones)return -1;const int s=l.map[i];return s>=0&&s<l.slots?s:-1;
}
inline bool independent(const Lease& l,int bone,int h) noexcept {
 if(h<0)return false;
 for(int i=0;i<l.bones;++i)if(i!=bone&&l.map[i]==h)return false;
 return true;
}
inline float distance(const float* a,const float* b) noexcept {
 float sum=0;for(int i=0;i<3;++i){const float d=a[i]-b[i];sum+=d*d;}return std::sqrt(sum);
}
inline Xf compose(const Xf& p,const Xf& local) noexcept {
 Xf w;modmee::coat::mul(p.q,local.q,w.q);modmee::coat::unit(w.q);
 float d[3]{local.at[0]*p.size[0],local.at[1]*p.size[1],local.at[2]*p.size[2]};
 modmee::coat::turn(p.q,d,w.at);
 for(int i=0;i<3;++i){w.at[i]+=p.at[i];w.size[i]=p.size[i]*local.size[i];}
 return w;
}
inline bool compare_affine(const Entry& e,const Xf& src,const Xf& got,const float* translation) noexcept {
 for(int axis=-1;axis<3;++axis){float pt[3]{e.helper.at[0],e.helper.at[1],e.helper.at[2]};if(axis>=0)pt[axis]+=1.f;float expected[3],actual[3];modmee::coat::place(src,e.source,pt,expected);modmee::coat::place(got,e.helper,pt,actual);for(int i=0;i<3;++i)expected[i]+=translation[i];if(!(distance(expected,actual)<=max_affine_error))return false;}return true;
}
/// Largest distance (metres, times the tips' weight) between where the skin takes the outermost tips and where the helper takes them.
inline float tip_error(const Entry& e,const Reach& r,const Xf& src,const Xf& got,const float* move) noexcept {
 float worst=0;
 for(const auto& p:r.ends){float a[3],b[3];modmee::coat::place(src,e.source,p,a);modmee::coat::place(got,e.helper,p,b);for(int i=0;i<3;++i)a[i]+=move[i];worst=std::max(worst,distance(a,b));}
 return worst*r.weight;
}
/// The helper's local transform that carries its hair tips best: exact at their middle.
inline bool fit_local(const Entry& e,const Reach& r,const Xf& src,const Xf& parent,const float* move,Xf& local,float& off) noexcept {
 Xf want=modmee::coat::through(src,e.source,nullptr,e.helper);
 float a[3],b[3];modmee::coat::place(src,e.source,r.mid,a);modmee::coat::place(want,e.helper,r.mid,b);
 for(int i=0;i<3;++i)want.at[i]+=a[i]-b[i]+move[i];
 const float inv[4]{-parent.q[0],-parent.q[1],-parent.q[2],parent.q[3]};
 modmee::coat::mul(inv,want.q,local.q);modmee::coat::unit(local.q);
 float d[3]{want.at[0]-parent.at[0],want.at[1]-parent.at[1],want.at[2]-parent.at[2]};
 modmee::coat::back(parent.q,d,d);
 for(int i=0;i<3;++i){local.at[i]=d[i]/parent.size[i];local.size[i]=want.size[i]/parent.size[i];if(!std::isfinite(local.at[i])||!std::isfinite(local.size[i]))return false;}
 off=tip_error(e,r,src,compose(parent,local),move);
 return std::isfinite(off);
}
inline bool local_from_source(const Entry& e,const Xf& src,const Xf& parent,const float* translation,Xf& local) noexcept {
 Xf want=modmee::coat::through(src,e.source,nullptr,e.helper);
 for(int i=0;i<3;++i)want.at[i]+=translation[i];
 const float inv[4]{-parent.q[0],-parent.q[1],-parent.q[2],parent.q[3]};
 modmee::coat::mul(inv,want.q,local.q);modmee::coat::unit(local.q);
 float d[3]{want.at[0]-parent.at[0],want.at[1]-parent.at[1],want.at[2]-parent.at[2]};
 modmee::coat::back(parent.q,d,d);
 for(int i=0;i<3;++i){local.at[i]=d[i]/parent.size[i];local.size[i]=want.size[i]/parent.size[i];}
 // Exact source-skin affine identity across four independent points. A
 // nonuniform-scale relative bind rotation can shear; V60 through() is a
 // TRS approximation. This gate refuses that case, not just its visible errors.
 const auto got=compose(parent,local);
 for(int axis=-1;axis<3;++axis){
  float pt[3]{e.helper.at[0],e.helper.at[1],e.helper.at[2]};if(axis>=0)pt[axis]+=1.f;
  float expected[3],actual[3];
  modmee::coat::place(src,e.source,pt,expected);modmee::coat::place(got,e.helper,pt,actual);
  for(int i=0;i<3;++i)expected[i]+=translation[i];
  if(!(distance(expected,actual)<=max_affine_error))return false;
 }
 return true;
}
struct Row {int id=-1,slot=-1;float was[12]{},set[12]{},delta[3]{};};
struct Pose{
 uintptr_t actor=0,wearer=0;uint64_t generation=0;float* data=nullptr;
 int applied=0;std::array<Row,max_helpers> rows{};
 // What the last refusal or the worst fit was, for the log.
 const char* why="";int whyAt=-1,whyA=-1,whyB=-1,whyC=-1;float worst=0;int worstAt=-1;int bad=0;
 Status refuse(const char* w,int at=-1,int a=-1,int b=-1,int c=-1) noexcept {why=w;whyAt=at;whyA=a;whyB=b;whyC=c;return Status::RefuseAndFallback;}
 // Caller must either keep the expanded coat visible only with valid rest
 // clones, or detach/hide it as a whole before retiring the lease. Never
 // write stale actor memory. Restore only our exact writes.
 int before(const Lease& l) noexcept {
  if(!applied)return 0;
  int done=0;
  if(owned(l)&&actor==l.actor&&wearer==l.wearer&&generation==l.generation&&data==l.data){
   for(int k=0;k<applied;++k){
    auto& r=rows[k];int s=slot(l,r.id);
    if(s==r.slot&&independent(l,r.id,s)){
     float* p=l.data+12*s;
     if(!std::memcmp(p,r.set,sizeof r.set)){std::memcpy(p,r.was,sizeof r.was);++done;}
    }
   }
  }
  applied=0;data=nullptr;return done;
 }
 Status after(const Lease& l,const Entry* entries,int num,const float (*offset)[3]) noexcept {
  if(!l.expanded_active)return Status::NoPoseRequired;
  // Default OFF means rest-clone all weighted helpers, NOT leave stock poses
  // on expanded tips. If any preflight fails, caller must refuse/detach
  // expanded kit and restore original maxfur. Never partially animate it.
  if(applied||!owned(l)||!l.source_current||!entries||num<0||num>max_helpers)return refuse(applied?"still applied":!l.ids_verified?"bone ids":!l.source_current?"old source":"lease",-1,l.slots,l.bones);
  float frameWorst=0;
  const bool motion=l.physics_enabled&&l.visible&&l.frame&&l.frame==l.wind_frame&&offset;
  std::array<Xf,max_helpers> pending{};
  std::array<int,max_helpers> ss{};float delta[max_helpers][3]{};
  for(int i=0;i<num;++i){
   const auto& e=entries[i]; const int h=slot(l,e.helper.index),s=slot(l,e.source.index),p=slot(l,e.parent_index);
   if(h<0||s<0||p<0||h==s||h==p||!independent(l,e.helper.index,h))return refuse(h<0||s<0||p<0?"bone has no place":"bone shares its place",i,h,s,p);
   for(int j=0;j<num;++j){
    // New helpers are proven leaves, may not act as another source/parent.
    if(e.helper.index==entries[j].source.index||e.helper.index==entries[j].parent_index||
        (i!=j&&e.helper.index==entries[j].helper.index))return refuse("table",i);
   }
   Xf source,parent;
   if(!modmee::coat::load(l.data+12*(l.slots+1+s),source)||!modmee::coat::load(l.data+12*(l.slots+1+p),parent))return refuse("pose not readable",i,h,s,p);
   float d[3]{};
   if(motion){
    double n=0;for(int k=0;k<3;++k){if(!std::isfinite(offset[i][k]))return refuse("push not finite",i);n+=double(offset[i][k])*offset[i][k];}
    const float gain=n>double(max_offset)*max_offset?float(max_offset/std::sqrt(n)):1.f;
    for(int k=0;k<3;++k)d[k]=offset[i][k]*gain;
   }
   float off=0;
   if(!fit_local(e,reach[i],source,parent,d,pending[i],off))return refuse("fit not finite",i,h,s,p);
   frameWorst=std::max(frameWorst,off);if(off>worst){worst=off;worstAt=i;}
   ss[i]=h;std::memcpy(delta[i],d,12);
  }
  bad=frameWorst>tip_error_fatal?bad+1:0;
  if(bad>=20)return refuse("hair tips too far off",worstAt);
  // No writes before all entries are validated. Existing actor pose outside
  // helper locals stays byte-identical. Integration calls update() once after.
  for(int i=0;i<num;++i){
   auto& r=rows[i];r.id=entries[i].helper.index;r.slot=ss[i];
   float* p=l.data+12*r.slot;std::memcpy(r.was,p,sizeof r.was);
   std::memcpy(p,pending[i].q,16);std::memcpy(p+4,pending[i].at,12);std::memcpy(p+8,pending[i].size,12);
   std::memcpy(r.set,p,sizeof r.set);std::memcpy(r.delta,delta[i],12);
  }
  actor=l.actor;wearer=l.wearer;generation=l.generation;data=l.data;applied=num;
  return motion?Status::MotionClones:Status::RestClones;
 }
 /// How far the tips really are off after the engine's own update: metres, negative = not readable.
 float real_error(const Lease& l,const Entry* entries,int num) const noexcept {
  if(!owned(l)||actor!=l.actor||wearer!=l.wearer||generation!=l.generation||data!=l.data||num!=applied||!entries)return -1.f;
  float most=0;
  for(int i=0;i<num;++i){const auto& e=entries[i];const int s=slot(l,e.source.index),h=slot(l,e.helper.index);if(s<0||h!=rows[i].slot||!independent(l,e.helper.index,h))return -1.f;Xf source,helper;if(!modmee::coat::load(l.data+12*(l.slots+1+s),source)||!modmee::coat::load(l.data+12*(l.slots+1+h),helper))return -1.f;most=std::max(most,tip_error(e,reach[i],source,helper,rows[i].delta));}
  return most;
 }
};
}

