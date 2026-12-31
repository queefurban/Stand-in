// Offline full-coat motion driver, same-frame V3 wind extension. No game API.
// World air is already relative; project into captured actor basis, no second subtraction.
#pragma once
#include "coat_skin.hpp"
#include "model_motion.hpp"
#include "actual_helper_table.hpp"
#include "helper_room.hpp"
#include <algorithm>
#include <array>
#include <cmath>
namespace xil::fur_multi {
struct Tuft{float at[3]{},lean[3]{},rate[3]{},lift=0,liftRate=0,lay[3]{};bool seen=false;}; // lift: along the lay, -1 = up against it
struct Driver {
 static constexpr float air_gain=.85f,swing_gain=.45f,gust=.45f,hz=3.0f,damp=.34f;
 std::array<Tuft,28> tuft{};
 uint64_t epoch=0,tick=0,life=0,who=0;double clock=0;float most=0;
 void clear() noexcept {tuft={};epoch=tick=life=who=0;}
 bool offsets(const modmee::coat::Skin& captured,const modmee::motion::Placement& place,const Lease& l,uint64_t now,float (&out)[28][3]) noexcept {
  std::memset(out,0,sizeof out);
  const auto& air=captured.wind;
  if(!air.valid||!place.valid()||air.source!=l.wearer||now+50<air.sample||now>air.sample+150){clear();return false;}
  if(!epoch||air.reset||epoch!=air.epoch||life!=air.life||who!=air.source||air.sample<tick){
   clear();epoch=air.epoch;life=air.life;who=air.source;tick=air.sample;return false;
  }
  if(air.sample!=tick){
   if(!air.dt_ms){clear();return false;}
   const float dt=float(air.sample-tick)*.001f;tick=air.sample;
   if(dt>.25f){tuft={};}
   clock+=dt;
   float w[3];for(int k=0;k<3;++k)w[k]=place.m[4*k]*air.xyz[0]+place.m[4*k+1]*air.xyz[1]+place.m[4*k+2]*air.xyz[2]; // the air in the body's own axes
   float power=0;for(float x:w)power+=x*x;power=std::sqrt(power);
   float to[3]{};if(power>1e-4f)for(int k=0;k<3;++k)to[k]=w[k]/power;
   power=std::min(1.f,power*1.2f);
   for(int i=0;i<28;++i){
    const auto& e=actual_helpers[i];const int s=slot(l,e.source.index);Xf x;
    if(s<0||!modmee::coat::load(l.data+12*(l.slots+1+s),x)){clear();return false;}
    auto& t=tuft[i];float p[3];modmee::coat::place(x,e.source,reach[i].mid,p);
    float v[3]{};
    if(t.seen){float gone=0;for(int k=0;k<3;++k){const float d=p[k]-t.at[k];gone+=d*d;v[k]=d/dt;}if(gone>.25f){v[0]=v[1]=v[2]=0;t=Tuft{};}}
    {const float inv[4]{-e.source.rot[0],-e.source.rot[1],-e.source.rot[2],e.source.rot[3]};float q[4];modmee::coat::mul(x.q,inv,q);modmee::coat::turn(q,room[i].axis,t.lay);}
    // A gust reaches the parts one after the other, down the wind and down the body.
    const double run=(p[0]*to[0]+p[1]*to[1]+p[2]*to[2])*6.-p[2]*4.+i*.35;
    const float flap=float(.62*std::sin(clock*15.1-run*1.6)+.38*std::sin(clock*24.3-run*2.7)),swell=float(std::sin(clock*3.7-run)*.6+std::sin(clock*2.3-run*.7+1.)*.4);
    const float wave=1.f+gust*flap+.25f*swell;
    float goal[3],n=0;
    for(int k=0;k<3;++k){goal[k]=w[k]*air_gain*wave-v[k]*swing_gain;n+=goal[k]*goal[k];}
    n=std::sqrt(n);if(n>1.f)for(auto& g:goal)g/=n;
    float along=0,vlay=0,upwind=0;for(int k=0;k<3;++k){along+=goal[k]*t.lay[k];vlay+=v[k]*t.lay[k];upwind+=w[k]*t.lay[k];}
    for(int k=0;k<3;++k)goal[k]-=along*t.lay[k]; // the lay has room of its own
    const float up=std::clamp(power*(-.42f-.30f*swell-.55f*flap)+.35f*upwind-.22f*vlay,-1.f,1.f);
    const float om=6.2831853f*hz;int parts=std::max(1,int(std::ceil(dt/.006f)));const float h=dt/float(parts);
    for(int q=0;q<parts;++q)for(int k=0;k<3;++k){t.rate[k]+=h*(om*om*(goal[k]-t.lean[k])-2.f*damp*om*t.rate[k]);t.lean[k]+=h*t.rate[k];}
    for(int q=0;q<parts;++q){t.liftRate+=h*(om*om*(up-t.lift)-2.f*damp*om*t.liftRate);t.lift+=h*t.liftRate;}
    if(!(std::abs(t.lift)<8.f)){t.lift=t.liftRate=0;}else if(std::abs(t.lift)>1.f){t.lift=t.lift>0?1.f:-1.f;t.liftRate*=.5f;}
    n=0;for(int k=0;k<3;++k){t.at[k]=p[k];n+=t.lean[k]*t.lean[k];}
    n=std::sqrt(n);if(!(n<8.f)){t=Tuft{};}else if(n>1.f)for(int k=0;k<3;++k){t.lean[k]/=n;t.rate[k]*=.5f;}
    t.seen=true;
   }
  }
  for(int i=0;i<28;++i){float n=0;for(int k=0;k<3;++k){out[i][k]=tuft[i].lean[k]*room[i].side+tuft[i].lay[k]*tuft[i].lift*(tuft[i].lift>0?room[i].fwd:room[i].back);n+=out[i][k]*out[i][k];}most=std::max(most,std::sqrt(n)*reach[i].weight);}
  return true;
 }
};
}
