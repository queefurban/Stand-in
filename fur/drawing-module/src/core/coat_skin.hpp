// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
// V56: puts the private fur coat exactly on the avatar's skin. The coat takes
// the body's bones as they are; what the avatar does beyond its bones (ears,
// jaw, fingers, tail base, a slot re-pointed to another bone) comes from the
// avatar mod and goes into carrier bones only the coat uses.
#include <array>
#include <iterator>
#include <atomic>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include "coat_bones.hpp"
namespace modmee::coat {
inline constexpr int words=512,roleWord=10,turnWord=40;
inline constexpr uint64_t magic=0x314e494b53434953ull;
struct Wire {std::atomic<uint64_t> word[words]{};};
static_assert(sizeof(Wire)==8*words && roleWord+roles<=turnWord && turnWord+6*extras+2+shapes/2+1+7<=words-3);
inline constexpr int askWord=turnWord+6*extras,onWord=askWord+1,carriedWord=words-3; // the mod: the ears can hang on the player's bones, and do. This side: when they were posed
inline constexpr int shapeWord=onWord+1,shapesOn=shapeWord+shapes/2,windWord=shapesOn+1; // V59: the shares of breathing and face, two to a word, and whether they count
inline constexpr int holdWord=words-2,holdMax=4; // holdWord: frames plus one, written by this side
// Optional producer-owned extension of unchanged V3 256-word packet.
// This side's list for the avatar mod: how many moving parts the coat has plus one, then their places in the springs file, four to a word.
inline constexpr int wantWord=words-32;
static_assert(windWord+7<=wantWord && wantWord+1+(extras+3)/4<=carriedWord);
inline void sayWants(Wire& w){
    w.word[wantWord].store(0);
    for(int i=0;i<(extras+3)/4;++i){uint64_t x=0;for(int k=0;k<4;++k)if(4*i+k<extraCount)x|=uint64_t(uint16_t(extra[4*i+k].joint))<<(16*k);w.word[wantWord+1+i].store(x);}
    w.word[wantWord].store(uint64_t(extraCount)+1);
}
struct SkinWind {
 int wet=0; // 0 dry to 3 soaked
 bool valid=false,reset=false;uint32_t dt_ms=0;float xyz[3]{};
 uint64_t life=0,source=0,skeleton=0,sample=0,epoch=0,seq=0;
};
inline SkinWind readWind(const uint64_t* v,uint64_t source,uint64_t now){
 SkinWind a;
 if(v[windWord+0]!=0x0031444e49574953ull||!v[0]||(v[0]&1)||v[windWord+6]!=v[0]||!v[4]||!v[6]||v[6]!=source||!v[7]||!v[windWord+4]||!v[windWord+5])return a;
 const uint32_t flags=uint32_t(v[windWord+1]),dt=uint32_t(v[windWord+1]>>32);
 if((flags&~15u)||!(flags&1u)||dt>250||((flags&2u)&&dt!=0)||v[windWord+3]>>32)return a;
 if(v[windWord+4]>now+50 || now>v[windWord+4]+150 || v[windWord+4]>v[5]+50 || v[5]>v[windWord+4]+150)return a;
 std::memcpy(a.xyz,&v[windWord+2],8);const uint32_t vz=uint32_t(v[windWord+3]);std::memcpy(a.xyz+2,&vz,4);
 float n=0;for(float x:a.xyz){if(!std::isfinite(x)||std::abs(x)>1.5001f)return SkinWind{};n+=x*x;}
 if(n>1.5001f*1.5001f)return SkinWind{};
 a.wet=int(flags>>2&3);a.valid=true;a.reset=(flags&2u)!=0;a.dt_ms=dt;a.life=v[4];a.source=v[6];a.skeleton=v[7];a.sample=v[windWord+4];a.epoch=v[windWord+5];a.seq=v[0];return a;
}


struct Skin {
    SkinWind wind{};
    int real[roles]{};            // place in `bone` of what the skin really hangs on, -1 = not known
    float turn[extras][12]{};     // bind space, three rows of four
    bool has[extras]{};
    int known=0,turns=0;
    int ask=0;bool on=false;      // skin of moving parts can hang on so many bones of the body, and does
    struct {int bone,extra;} hang[carriers]{}; // these bones (place in `bone`), these moving parts
    float share[shapes]{};        // of breathing and face, as the skin has them now
    int64_t age=-1;               // ms, -1 = nothing usable
};
inline Skin rest(){Skin s;for(auto& r:s.real)r=-1;return s;}
inline bool ofCoat(int i){for(int k=0;k<extraCount;++k)if(extra[k].bone==i)return true;for(int k=0;k<shiftCount;++k)if(shift[k].bone==i)return true;for(int k=0;k<tipCount;++k)if(tip[k].bone==i)return true;return false;}
// Which bones of the body carry the skin of which moving parts: four to a word, bone number and part times 1024. All of them or none.
inline constexpr int hangWord=windWord+7;
static_assert(hangWord+carriers/4<=wantWord && extras<=64);
// Parts one and two past the coat's own: the thighs. The outfit's upper piece has none of the bones the legs hang on, so its lower edge gets a copy: no crack at the hips.
inline constexpr int thighRole=1;
inline int upRole(const Skin& s,int part){return part>=extraCount?thighRole+part-extraCount:extra[part].anchor;}
inline void readHang(Skin& s,const uint64_t* v){
    s.ask=0;
    if(v[askWord]>uint64_t(carriers))return;
    const int n=int(v[askWord]);
    for(int i=0;i<n;++i){
        const int x=int(v[hangWord+i/4]>>(16*(i%4))&0xffff),b=at_().placeOf.at[x&1023],e=x>>10;
        if(b<0 || !at_().placeOf.leaf[b] || bone[b].parent<0 || e>=extraCount+2 || e>=extras)return;
        for(const auto& r:role)if(r.bone==b || r.other==b)return;
        for(int k=0;k<i;++k)if(s.hang[k].bone==b)return;
        s.hang[i]={b,e};
    }
    s.ask=n;
}
inline Skin read(const Wire& w,uint64_t source,uint64_t now){
    Skin s=rest();
    uint64_t v[words]{};
    bool ok=false;
    for(int n=0;n<3 && !ok;++n){
        v[0]=w.word[0].load();
        if(!v[0] || (v[0]&1))continue;
        for(int i=1;i<words;++i)v[i]=w.word[i].load();
        ok=v[0]==w.word[0].load();
    }
    if(!ok || v[1]!=magic || v[2]!=4 || v[3]!=sizeof(Wire) || !source || v[6]!=source || v[5]>now+50 || now>v[5]+400)return s;
    s.age=now>v[5]?int64_t(now-v[5]):0;readHang(s,v);s.on=v[onWord]==1;s.wind=readWind(v,source,now);
    if(v[shapesOn]==1){
        std::memcpy(s.share,v+shapeWord,sizeof s.share);bool fine=true;
        for(float x:s.share){uint32_t u;std::memcpy(&u,&x,4);if((u&0x7f800000u)==0x7f800000u || x<-.01f || x>1.5f)fine=false;}
        if(!fine)std::memset(s.share,0,sizeof s.share);
    }
    for(int k=0;k<roles;++k){
        const int b=int(v[roleWord+k]&0xffff)-1;
        if(b==bone[role[k].bone].index)s.real[k]=role[k].bone;
        else if(b>=0)for(int i=0;i<bones && s.real[k]<0;++i)if(bone[i].index==b && !ofCoat(i))s.real[k]=i; // any avatar: every bone this side knows, but none the coat moves itself
        if(s.real[k]>=0)++s.known;
    }
    for(int k=0;k<extraCount;++k)if(v[8]>>k&1){
        float* m=s.turn[k];
        for(int i=0;i<6;++i){const uint64_t x=v[turnWord+6*k+i];std::memcpy(m+2*i,&x,8);}
        bool fine=true;
        for(int i=0;i<12;++i)if(!std::isfinite(m[i]) || std::abs(m[i])>(i%4==3?3.f:1.01f))fine=false;
        for(int r=0;fine && r<3;++r){
            const float l=m[4*r]*m[4*r]+m[4*r+1]*m[4*r+1]+m[4*r+2]*m[4*r+2];
            if(std::abs(l-1.f)>.02f)fine=false;
        }
        s.has[k]=fine;s.turns+=fine;
    }
    return s;
}
#include "coat_tips.hpp"
struct Xf {float q[4]{0,0,0,1},at[3]{},size[3]{1,1,1};};
inline void mul(const float* a,const float* b,float* o){
    const float r[4]={a[3]*b[0]+a[0]*b[3]+a[1]*b[2]-a[2]*b[1],a[3]*b[1]-a[0]*b[2]+a[1]*b[3]+a[2]*b[0],
                      a[3]*b[2]+a[0]*b[1]-a[1]*b[0]+a[2]*b[3],a[3]*b[3]-a[0]*b[0]-a[1]*b[1]-a[2]*b[2]};
    std::memcpy(o,r,sizeof r);
}
inline void turn(const float* q,const float* v,float* o){
    const float x=2*(q[1]*v[2]-q[2]*v[1]),y=2*(q[2]*v[0]-q[0]*v[2]),z=2*(q[0]*v[1]-q[1]*v[0]);
    const float r[3]={v[0]+q[3]*x+q[1]*z-q[2]*y,v[1]+q[3]*y+q[2]*x-q[0]*z,v[2]+q[3]*z+q[0]*y-q[1]*x};
    std::memcpy(o,r,sizeof r);
}
inline void back(const float* q,const float* v,float* o){const float c[4]={-q[0],-q[1],-q[2],q[3]};turn(c,v,o);}
inline void unit(float* q){const float l=1.f/std::sqrt(q[0]*q[0]+q[1]*q[1]+q[2]*q[2]+q[3]*q[3]);for(int i=0;i<4;++i)q[i]*=l;}
inline void quat(const float* m,float* q){ // rows of four, rotation part
    const float t=m[0]+m[5]+m[10];
    if(t>0){const float s=std::sqrt(t+1.f)*2;q[3]=.25f*s;q[0]=(m[9]-m[6])/s;q[1]=(m[2]-m[8])/s;q[2]=(m[4]-m[1])/s;}
    else if(m[0]>m[5] && m[0]>m[10]){const float s=std::sqrt(1.f+m[0]-m[5]-m[10])*2;q[3]=(m[9]-m[6])/s;q[0]=.25f*s;q[1]=(m[1]+m[4])/s;q[2]=(m[2]+m[8])/s;}
    else if(m[5]>m[10]){const float s=std::sqrt(1.f+m[5]-m[0]-m[10])*2;q[3]=(m[2]-m[8])/s;q[0]=(m[1]+m[4])/s;q[1]=.25f*s;q[2]=(m[6]+m[9])/s;}
    else {const float s=std::sqrt(1.f+m[10]-m[0]-m[5])*2;q[3]=(m[4]-m[1])/s;q[0]=(m[2]+m[8])/s;q[1]=(m[6]+m[9])/s;q[2]=.25f*s;}
    unit(q);
}
inline bool load(const float* row,Xf& x){
    std::memcpy(x.q,row,16);std::memcpy(x.at,row+4,12);std::memcpy(x.size,row+8,12);
    float l=0;bool ok=true;
    for(int i=0;i<4;++i)l+=x.q[i]*x.q[i];
    for(int i=0;i<3;++i)if(!std::isfinite(x.at[i]) || std::abs(x.at[i])>64.f || !(x.size[i]>.05f && x.size[i]<8.f))ok=false;
    return ok && l>.9f && l<1.1f;
}
// Where the skin of bone `b` takes the bind-space point `p`.
inline void place(const Xf& w,const Bone& b,const float* p,float* o){
    float v[3]={p[0]-b.at[0],p[1]-b.at[1],p[2]-b.at[2]};
    back(b.rot,v,v);for(int i=0;i<3;++i)v[i]*=w.size[i];
    turn(w.q,v,o);for(int i=0;i<3;++i)o[i]+=w.at[i];
}
// The transform that makes carrier `c` move its points as skin of `b` after `g`.
inline Xf through(const Xf& w,const Bone& b,const float* g,const Bone& c){
    Xf r;
    float p[3]={c.at[0],c.at[1],c.at[2]},q[4]={c.rot[0],c.rot[1],c.rot[2],c.rot[3]};
    if(g){
        float gq[4];quat(g,gq);mul(gq,q,q);
        float t[3];for(int i=0;i<3;++i)t[i]=g[4*i]*p[0]+g[4*i+1]*p[1]+g[4*i+2]*p[2]+g[4*i+3];
        std::memcpy(p,t,sizeof p);
    }
    place(w,b,p,r.at);
    float in[4];const float c4[4]={-b.rot[0],-b.rot[1],-b.rot[2],b.rot[3]};
    mul(c4,q,in);unit(in);mul(w.q,in,r.q);unit(r.q);
    for(int a=0;a<3;++a){ // an uneven size seen along the carrier's own axes
        float e[3]={a==0?1.f:0.f,a==1?1.f:0.f,a==2?1.f:0.f};
        turn(in,e,e);
        r.size[a]=std::sqrt(e[0]*e[0]*w.size[0]*w.size[0]+e[1]*e[1]*w.size[1]*w.size[1]+e[2]*e[2]*w.size[2]*w.size[2]);
    }
    return r;
}
// The body bone as moving part `k` goes with it. The game makes some bones wider one way than another (the chest while
// breathing, up to 7 %). A bone that is turned differently can't copy that, and the skin's bone and the hairs' one are turned
// differently: they came apart by a centimetre. So the part takes the middle size, and its joint stays where the body has it.
inline Xf evened(const Xf& w,const Bone& b,int k,const float* g){
    if(k<0 || k>=extraCount || !extra[k].even)return w;
    const float* h=extra[k].at;float p[3]={h[0],h[1],h[2]},to[3],got[3];
    if(g)for(int i=0;i<3;++i)p[i]=g[4*i]*h[0]+g[4*i+1]*h[1]+g[4*i+2]*h[2]+g[4*i+3];
    Xf r=w;const float m=std::cbrt(w.size[0]*w.size[1]*w.size[2]);for(float& x:r.size)x=m;
    place(w,b,p,to);place(r,b,p,got);for(int i=0;i<3;++i)r.at[i]+=to[i]-got[i];
    return r;
}
// What `shift[k]` does to its points in bind space: first the shape, then the turn of its anchor.
inline int shifted(const Skin& s,int k,float* g){
    const auto& h=shift[k];
    float t[3]{};
    for(int c=0;c<shapes;++c)if(s.share[c]!=0.f)for(int a=0;a<3;++a)t[a]+=s.share[c]*h.at[c][a];
    const float* m=h.onExtra && s.has[h.anchor]?s.turn[h.anchor]:nullptr;
    for(int r=0;r<3;++r){
        for(int a=0;a<3;++a)g[4*r+a]=m?m[4*r+a]:(r==a?1.f:0.f);
        g[4*r+3]=m?m[4*r]*t[0]+m[4*r+1]*t[1]+m[4*r+2]*t[2]+m[4*r+3]:t[r];
    }
    const int r=h.onExtra?extra[h.anchor].anchor:h.anchor;
    return s.real[r]>=0?s.real[r]:role[r].bone; // the bone the skin hangs on
}
// After the skeleton update: `buf` holds locals and globals of the coat.
// Returns how many bones were set (then update again), 0 = nothing to do.
inline int dress(float* buf,const int16_t* map,int n,int count,const Skin& s,Breeze* air=nullptr){
    if(!buf || !map || n<1)return 0;
    Xf was[bones],want[bones];
    bool ok[bones]{},moved[bones]{};
    for(int i=0;i<bones;++i){
        const int b=bone[i].index,slot=b<count?map[b]:-1;
        ok[i]=slot>=0 && slot<n && load(buf+12*(n+1+slot),was[i]);
        want[i]=was[i];
    }
    for(int k=0;k<roles;++k){
        const int c=role[k].bone,r=s.real[k];
        if(r<0 || r==c || !ok[c] || !ok[r])continue;
        want[c]=through(was[r],bone[r],nullptr,bone[c]);moved[c]=true;
    }
    for(int k=0;k<extraCount;++k){
        const auto& e=extra[k];
        const int c=e.bone,a=role[e.anchor].bone,r=s.real[e.anchor]>=0 && ok[s.real[e.anchor]]?s.real[e.anchor]:a;
        if(!ok[c] || !ok[r])continue;
        const float* m=s.has[k]?s.turn[k]:nullptr;
        want[c]=through(evened(was[r],bone[r],k,m),bone[r],m,bone[c]);moved[c]=true;
    }
    for(int k=0;k<shiftCount;++k){
        float g[12];
        const int c=shift[k].bone,r=shifted(s,k,g),a=shift[k].onExtra?role[extra[shift[k].anchor].anchor].bone:role[shift[k].anchor].bone,b=ok[r]?r:a;
        if(!ok[c] || !ok[b])continue;
        const int e=shift[k].onExtra?shift[k].anchor:-1;
        want[c]=through(evened(was[b],bone[b],e,e>=0 && s.has[e]?s.turn[e]:nullptr),bone[b],g,bone[c]);moved[c]=true;
    }
    for(int k=0;k<tipCount;++k){
        const auto& h=tip[k];const float* m=h.onExtra && s.has[h.anchor]?s.turn[h.anchor]:nullptr;
        const int part=h.onExtra?extra[h.anchor].anchor:h.anchor,a=role[part].bone,r=s.real[part]>=0 && ok[s.real[part]]?s.real[part]:a,c=h.bone;
        if(!ok[c] || !ok[r])continue;
        const Xf body=evened(was[r],bone[r],h.onExtra?h.anchor:-1,m);
        // where the skin has the middle of the patch, and a little further along its two directions
        auto at=[&](const float* d,float f,float* o){float p[3],t[3];for(int i=0;i<3;++i)t[i]=p[i]=h.mid[i]+(d?d[i]*f:0.f);if(m)for(int i=0;i<3;++i)t[i]=m[4*i]*p[0]+m[4*i+1]*p[1]+m[4*i+2]*p[2]+m[4*i+3];place(body,bone[r],t,o);};
        float p[3],lay[3],flat[3],got[3];at(nullptr,0,p);at(h.lay,.01f,lay);at(h.wet,1.f,flat);
        float l=0;for(int i=0;i<3;++i){lay[i]-=p[i];flat[i]-=p[i];l+=lay[i]*lay[i];}l=std::sqrt(l);if(!(l>1e-5f))continue;for(float& x:lay)x/=l;
        if(air)air->patch(k,h,p,lay,flat);
        want[c]=through(body,bone[r],m,bone[c]);place(want[c],bone[c],h.mid,got); // an unevenly sized bone can't be copied exactly: exact in the middle of the patch
        for(int i=0;i<3;++i)want[c].at[i]+=p[i]-got[i]+(air?air->out[k][i]:0.f);
        moved[c]=true;
    }
    int done=0;
    for(int i=0;i<bones;++i){
        const int p=bone[i].parent;
        if(p<0 || !ok[i] || !ok[p] || !(moved[i] || moved[p]))continue;
        const int slot=map[bone[i].index];
        if(slot==map[bone[p].index]){want[i]=want[p];moved[i]=moved[p];continue;}
        const Xf& P=want[p];
        const Xf& w=want[i];
        float* l=buf+12*slot;
        const float inv[4]={-P.q[0],-P.q[1],-P.q[2],P.q[3]};
        float q[4],d[3]={w.at[0]-P.at[0],w.at[1]-P.at[1],w.at[2]-P.at[2]};
        mul(inv,w.q,q);unit(q);back(P.q,d,d);
        std::memcpy(l,q,sizeof q);
        for(int a=0;a<3;++a){l[4+a]=d[a]/P.size[a];l[8+a]=w.size[a]/P.size[a];}
        moved[i]=true;++done;
    }
    return done;
}
// The skin of every moving part (tail, ears, fingers) hangs on a bone of the player's own skeleton that nothing
// visible uses (`Skin::hang`), posed in the same job as the hairs on it. What the bones were is put back before the
// next pose and when the coat goes.
inline Xf wantNow[carriers],upNow[carriers];inline float setNow[carriers][12]; // of the last pose, for the log
struct Carry {
    float was[carriers][12],set[carriers][12];
    int slot[carriers]{},count_=0;
    bool on=false;
    void back(float* buf,int n){
        if(on)for(int i=0;i<count_;++i){
            float* l=buf+12*slot[i];
            if(slot[i]>=0 && slot[i]<n && !std::memcmp(l,set[i],48))std::memcpy(l,was[i],48); // else the game wrote a new one
        }
        on=false;
    }
    // After the skeleton update; update again if true. All of them or none.
    bool dress(float* buf,const int16_t* map,int n,int count,const Skin& s){
        back(buf,n);count_=s.ask;
        if(!buf || !map || n<1 || !count_)return false;
        Xf want[carriers],up[carriers];
        for(int i=0;i<count_;++i){
            const auto& c=bone[s.hang[i].bone];
            if(c.parent<0)return false;
            const int part=s.hang[i].extra;
            const bool own=part<extraCount;
            const int r=upRole(s,part),from=s.real[r]>=0?s.real[r]:role[r].bone;
            const int up_=bone[c.parent].index;
            const int a=c.index<count?map[c.index]:-1,p=up_<count?map[up_]:-1,h=bone[from].index<count?map[bone[from].index]:-1;
            if(a<0 || p<0 || h<0 || a>=n || p>=n || h>=n || a==p || a==h)return false; // a detail level without this bone
            for(int k=0;k<i;++k)if(slot[k]==a)return false;
            Xf w;
            if(!load(buf+12*(n+1+h),w) || !load(buf+12*(n+1+p),up[i]))return false;
            const float* turn=own && s.has[part]?s.turn[part]:nullptr;
            w=evened(w,bone[from],own?part:-1,turn);
            want[i]=through(w,bone[from],turn,c);
            // The body's bones aren't quite the same size in every direction, and this one can be half a metre from its part: with its joint where the hairs' is, nothing adds up.
            const auto& hair=bone[own?extra[part].bone:from];const Xf to=through(w,bone[from],turn,hair);
            float at[3];place(want[i],c,hair.at,at);
            for(int k=0;k<3;++k)want[i].at[k]+=to.at[k]-at[k];
            slot[i]=a;
        }
        for(int i=0;i<count_;++i){
            const Xf& P=up[i];
            const Xf& w=want[i];
            float* l=buf+12*slot[i];
            std::memcpy(was[i],l,48);
            const float inv[4]={-P.q[0],-P.q[1],-P.q[2],P.q[3]};
            float q[4],d[3]={w.at[0]-P.at[0],w.at[1]-P.at[1],w.at[2]-P.at[2]};
            mul(inv,w.q,q);unit(q);modmee::coat::back(P.q,d,d);
            std::memcpy(l,q,sizeof q);
            for(int a=0;a<3;++a){l[4+a]=d[a]/P.size[a];l[8+a]=w.size[a]/P.size[a];}
            std::memcpy(set[i],l,48);std::memcpy(setNow[i],l,48);wantNow[i]=w;upNow[i]=P;
        }
        return on=true;
    }
};
// These parts of the coat take the very same turns as the skin's of this pose.
inline void share(Skin& to,const Skin& body){
    for(int k=0;k<body.ask;++k){const int i=body.hang[k].extra,r=upRole(body,i);to.real[r]=body.real[r];if(i<extraCount){to.has[i]=body.has[i];std::memcpy(to.turn[i],body.turn[i],sizeof to.turn[0]);}}
}
// The whole coat hangs on its root: a tiny root folds it away for one pose.
// The size is put back before the next pose is made.
struct Fold {
    float size[3]{1,1,1};bool on=false;
    static constexpr float tiny=.001f;
    void before(float* rootLocal){
        if(on && std::abs(rootLocal[8]-tiny)<1e-6f)std::memcpy(rootLocal+8,size,12);
        on=false;
    }
    void after(float* rootLocal){
        std::memcpy(size,rootLocal+8,12);for(int i=0;i<3;++i)rootLocal[8+i]=tiny;on=true;
    }
};
// First person: the camera sits in the head. Every bone of the coat that belongs to head or neck is made tiny, so
// its hairs shrink to nothing; all others stay where they are. Undone before the next pose.
inline constexpr int headRole=17,neckRole=22;
inline constexpr float headNear=.24f; // as the avatar mod: in below this, out above 1.7 times that
struct HeadFold {
    float was[bones][12],set[bones][12];int slot[bones]{},count_=0;
    void before(float* buf,int n){
        for(int i=0;i<count_;++i){float* l=buf+12*slot[i];
            if(slot[i]<n)for(int k=0;k<12;++k)if(l[k]==set[i][k])l[k]=was[i][k];} // what has been written anew since stays
        count_=0;
    }
    static void which(const Skin& s,bool* head){
        auto of=[](int r){return r==headRole||r==neckRole;};
        for(int i=0;i<bones;++i)head[i]=false;
        for(int r:{headRole,neckRole})head[role[r].bone]=true;
        for(int k=0;k<extraCount;++k)if(of(extra[k].anchor))head[extra[k].bone]=true;
        for(int k=0;k<shiftCount;++k)if(of(shift[k].onExtra?extra[shift[k].anchor].anchor:shift[k].anchor))head[shift[k].bone]=true;
        for(int k=0;k<tipCount;++k)if(of(tip[k].onExtra?extra[tip[k].anchor].anchor:tip[k].anchor))head[tip[k].bone]=true;
    }
    // After the skeleton update; update again if true.
    bool after(float* buf,const int16_t* map,int n,int count,const Skin& s){
        count_=0;if(!buf||!map||n<1)return false;
        bool head[bones];which(s,head);Xf w[bones];bool ok[bones];
        for(int i=0;i<bones;++i){const int b=bone[i].index,at=b<count?map[b]:-1;ok[i]=at>=0&&at<n&&load(buf+12*(n+1+at),w[i]);}
        // a place the coat shares with a bone of the body can't be folded: the body part under it would go too
        for(int i=0;i<bones;++i)if(head[i]&&ok[i])for(int k=0;k<bones;++k)if(k!=i&&!head[k]&&ok[k]&&map[bone[k].index]==map[bone[i].index]){head[i]=false;break;}
        constexpr float tiny=.001f;
        for(int i=0;i<bones;++i){
            const int p=bone[i].parent;if(p<0||!ok[i]||!ok[p]||!(head[i]||head[p])||map[bone[i].index]==map[bone[p].index])continue;
            bool seen=false;for(int k=0;k<count_;++k)seen|=slot[k]==map[bone[i].index];if(seen)continue;
            float* l=buf+12*map[bone[i].index];std::memcpy(was[count_],l,48);
            const Xf& P=w[p];const float ps=head[p]?tiny:1.f;float d[3];for(int a=0;a<3;++a)d[a]=w[i].at[a]-P.at[a];back(P.q,d,d);
            for(int a=0;a<3;++a){l[4+a]=d[a]/(P.size[a]*ps);l[8+a]=w[i].size[a]*(head[i]?tiny:1.f)/(P.size[a]*ps);}
            std::memcpy(set[count_],l,48);slot[count_++]=map[bone[i].index];
        }
        return count_>0;
    }
};
inline float headGap(const float* body,const int16_t* map,int n,int count,const float* m,const float* cam){
    const int b=bone[role[headRole].bone].index,slot=b<count?map[b]:-1;Xf x;
    if(slot<0 || slot>=n || !load(body+12*(n+1+slot),x))return 1e9f;
    float r=0;for(int a=0;a<3;++a){const float d=x.at[0]*m[a]+x.at[1]*m[4+a]+x.at[2]*m[8+a]+m[12+a]-cam[a];r+=d*d;}
    return std::sqrt(r);
}
inline bool inHead(bool was,float d){
    uint32_t u;std::memcpy(&u,&d,4);
    return (u&0x7f800000u)!=0x7f800000u && d<headNear*(was?1.7f:1.f);
}
// How far is `p` from the body's middle lines (trunk, head, arms), in metres?
inline float gap(const float* p,const float* a,const float* b){
    float d[3],v[3],l=0,t=0,r=0;
    for(int i=0;i<3;++i){d[i]=b[i]-a[i];v[i]=p[i]-a[i];l+=d[i]*d[i];t+=d[i]*v[i];}
    t=l>1e-9f?std::clamp(t/l,0.f,1.f):0.f;
    for(int i=0;i<3;++i){const float x=v[i]-t*d[i];r+=x*x;}
    return std::sqrt(r);
}
inline constexpr int lineBones[]={1,27,50,35,40,43,38,42,44}; // places in `bone`, the same for both characters
inline constexpr int lines[][2]={{0,1},{1,2},{1,3},{3,4},{4,5},{1,6},{6,7},{7,8}};
inline float nearest(const float* body,const int16_t* map,int n,int count,const float* m,const float* cam){
    float p[std::size(lineBones)][3];bool ok[std::size(lineBones)]{};
    for(size_t i=0;i<std::size(lineBones);++i){
        const int b=bone[lineBones[i]].index,slot=b<count?map[b]:-1;Xf x;
        if(slot<0 || slot>=n || !load(body+12*(n+1+slot),x))continue;
        for(int a=0;a<3;++a)p[i][a]=x.at[0]*m[a]+x.at[1]*m[4+a]+x.at[2]*m[8+a]+m[12+a];
        ok[i]=true;
    }
    float best=1e9f;
    for(const auto& l:lines)if(ok[l[0]] && ok[l[1]])best=std::min(best,gap(cam,p[l[0]],p[l[1]]));
    if(ok[1] && ok[2]){ // the head goes on past its joint
        float top[3];float d[3],l=0;for(int i=0;i<3;++i){d[i]=p[2][i]-p[1][i];l+=d[i]*d[i];}
        l=std::sqrt(l);if(l>.01f){for(int i=0;i<3;++i)top[i]=p[2][i]+d[i]/l*.28f;best=std::min(best,gap(cam,p[2],top));}
    }
    return best;
}
// The turn of the matrix, but the place the game gives for the ped in the world.
inline bool stand(float* m,float x,float y,float z){
    if(x==0.f && y==0.f && z==0.f)return false; // the game's answer for "no such ped"
    m[12]=x;m[13]=y;m[14]=z;return true;
}
// The gap the camera will have at the next look if it goes on coming closer like this. Only within
// 25 cm of the limit: from further away a quick swing nearly always ends outside the body (V59 blinked).
inline float ahead(float last,float now,float near_){return last>now && last<50.f && now<near_+.25f?now-(last-now):now;}
// Away below `near`, back 6 cm further out, so it can't flicker at the edge.
inline bool away(bool was,float d,float limit){
    uint32_t u;std::memcpy(&u,&d,4); // fast maths takes the test for "not a number" out
    return (u&0x7f800000u)!=0x7f800000u && d<limit+(was?.06f:0.f);
}
inline char earsRow[900]; // parts more than 1 mm apart: part, bone it hangs on, mm, how much of it at the joint itself
// How far are skin and hairs of the moving parts apart, in mm? As `compare`, carrier against carrier. -1 = can't say.
inline float ears(const float* body,const int16_t* bodyMap,int bodyN,int bodyCount,const float* coat,const int16_t* coatMap,int coatN,int coatCount,const Skin& s){
    auto get=[](const float* buf,const int16_t* map,int n,int count,int b,Xf& x){
        const int slot=b<count?map[b]:-1;
        return slot>=0 && slot<n && load(buf+12*(n+1+slot),x);
    };
    Xf a,b,x,y;
    if(!s.ask || !get(body,bodyMap,bodyN,bodyCount,bone[pelvis].index,a) || !get(coat,coatMap,coatN,coatCount,bone[pelvis].index,b))return -1;
    float worst=0;int row=0;earsRow[0]=0;
    for(int i=0;i<s.ask;++i){
        const auto& c=bone[s.hang[i].bone];const int part=s.hang[i].extra,r=upRole(s,part);const bool own=part<extraCount;const auto& hair=bone[own?extra[part].bone:s.real[r]>=0?s.real[r]:role[r].bone];
        if(!get(body,bodyMap,bodyN,bodyCount,c.index,x) || !(own?get(coat,coatMap,coatN,coatCount,hair.index,y):get(body,bodyMap,bodyN,bodyCount,hair.index,y)))return -1;
        float most=0,joint=0;
        for(int k=0;k<4;++k){
            float p[3]={hair.at[0],hair.at[1],hair.at[2]},u[3],v[3],l=0;
            if(k)p[k-1]+=.08f;
            place(x,c,p,u);place(y,hair,p,v);
            for(int i2=0;i2<3;++i2){u[i2]-=a.at[i2];v[i2]-=(own?b:a).at[i2];}
            back(a.q,u,u);back((own?b:a).q,v,v);
            for(int i2=0;i2<3;++i2)l+=(u[i2]-v[i2])*(u[i2]-v[i2]);
            l=1000.f*std::sqrt(l);most=std::max(most,l);if(!k)joint=l;
        }
        worst=std::max(worst,most);
        if(most>1 && row<800){auto gapOf=[](const Xf& m,const Xf& n){return 1000*std::sqrt((m.at[0]-n.at[0])*(m.at[0]-n.at[0])+(m.at[1]-n.at[1])*(m.at[1]-n.at[1])+(m.at[2]-n.at[2])*(m.at[2]-n.at[2]));};
            Xf p2{};get(body,bodyMap,bodyN,bodyCount,bone[c.parent].index,p2);const float* l=body+12*bodyMap[c.index];float loc=0,turned=0;for(int q=0;q<12;++q)loc=std::max(loc,std::abs(l[q]-setNow[i][q]));for(int q=0;q<4;++q)turned+=x.q[q]*wantNow[i].q[q];
            row+=snprintf(earsRow+row,sizeof earsRow-row," %d>%d:%.1f/%.1f local %.4f bone %.1f turn %.4f parent %.1f size %.3f %.3f %.3f/%.3f %.3f %.3f|",s.hang[i].extra,c.index,most,joint,loc,gapOf(x,wantNow[i]),1-std::abs(turned),gapOf(p2,upNow[i]),p2.size[0],p2.size[1],p2.size[2],x.size[0],x.size[1],x.size[2]);}
    }
    return worst;
}
// How far apart are coat and skin, in mm? Both seen from their own pelvis, so
// it doesn't matter where the two actors stand. For the log only.
struct Fit {float worst=-1,mean=0;int at=-1,compared=0,missing=0;};
inline Fit compare(const float* body,const int16_t* bodyMap,int bodyN,int bodyCount,const float* coat,const int16_t* coatMap,int coatN,int coatCount,const Skin& s){
    Fit f;
    auto get=[](const float* buf,const int16_t* map,int n,int count,int i,Xf& x){
        const int b=bone[i].index,slot=b<count?map[b]:-1;
        return slot>=0 && slot<n && load(buf+12*(n+1+slot),x);
    };
    Xf a,b;
    if(!get(body,bodyMap,bodyN,bodyCount,pelvis,a) || !get(coat,coatMap,coatN,coatCount,pelvis,b))return f;
    double sum=0;
    auto test=[&](int from,const float* g,int carrier,int name,int part=-1,const float* turned=nullptr){
        Xf x,y;
        if(!get(body,bodyMap,bodyN,bodyCount,from,x) || !get(coat,coatMap,coatN,coatCount,carrier,y)){++f.missing;return;}
        x=evened(x,bone[from],part,turned);
        for(int k=0;k<4;++k){ // the joint and a point 8 cm along each axis
            float p[3]={bone[carrier].at[0],bone[carrier].at[1],bone[carrier].at[2]},u[3],v[3];
            if(k)p[k-1]+=.08f;
            float t[3]={p[0],p[1],p[2]};
            if(g)for(int i=0;i<3;++i)t[i]=g[4*i]*p[0]+g[4*i+1]*p[1]+g[4*i+2]*p[2]+g[4*i+3];
            place(x,bone[from],t,u);place(y,bone[carrier],p,v);
            for(int i=0;i<3;++i){u[i]-=a.at[i];v[i]-=b.at[i];}
            back(a.q,u,u);back(b.q,v,v);
            const float d=1000.f*std::sqrt((u[0]-v[0])*(u[0]-v[0])+(u[1]-v[1])*(u[1]-v[1])+(u[2]-v[2])*(u[2]-v[2]));
            sum+=d;++f.compared;
            if(d>f.worst){f.worst=d;f.at=name;}
        }
    };
    for(int k=0;k<roles;++k)test(s.real[k]>=0?s.real[k]:role[k].bone,nullptr,role[k].bone,k);
    for(int k=0;k<extraCount;++k){
        const int r=s.real[extra[k].anchor]>=0?s.real[extra[k].anchor]:role[extra[k].anchor].bone;
        test(r,s.has[k]?s.turn[k]:nullptr,extra[k].bone,roles+k,k,s.has[k]?s.turn[k]:nullptr);
    }
    for(int k=0;k<shiftCount;++k){float g[12];const int r=shifted(s,k,g);const int e=shift[k].onExtra?shift[k].anchor:-1;test(r,g,shift[k].bone,roles+extras+k,e,e>=0 && s.has[e]?s.turn[e]:nullptr);}
    f.mean=f.compared?float(sum/f.compared):0;
    return f;
}
}
