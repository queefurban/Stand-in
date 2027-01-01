// SPDX-License-Identifier: GPL-3.0-or-later
// Fur that moves: how far each patch of hair tips is pushed right now, by the air, by the body's own movement and by water.
// Included by coat_skin.hpp, which puts the tips' bones there in the same step as the rest of the coat.
#pragma once
struct Breeze {
    struct Tuft {float at[3]{},lean[3]{},rate[3]{},lift=0,liftRate=0;bool seen=false;};
    static constexpr float airGain=.85f,swingGain=.45f,gust=.45f,damp=.34f;
    Tuft tuft[tips]{};float out[tips][3]{};
    uint64_t tick=0,life=0,who=0;double clock=0;float wet=0,most=0,power=0;
    // of the step at hand
    float air[3]{},dt=0;bool live=false;
    void clear(){for(auto& t:tuft)t=Tuft{};std::memset(out,0,sizeof out);tick=life=who=0;wet=0;}
    // `m`: the body's place in the world, four to a row. `held`: the body stands still too (pause), so everything stays as it is.
    void begin(const SkinWind& a,const float* m,uint64_t now,bool held){
        live=false;dt=0;
        if(held)return;
        if(!a.valid || !m || now+50<a.sample || now>a.sample+150){clear();return;}
        if(!tick || life!=a.life || who!=a.source || a.sample<tick){clear();life=a.life;who=a.source;tick=a.sample;wet=soaked(a.wet);live=true;return;}
        live=true;
        if(a.sample==tick)return; // the same moment again: another pose of one tick
        dt=float(a.sample-tick)*.001f;tick=a.sample;
        if(dt>.25f){for(auto& t:tuft)t=Tuft{};dt=0;return;}
        clock+=dt;const float goal=soaked(a.wet),step=dt*(goal>wet?.9f:.35f);
        wet=goal>wet?std::min(goal,wet+step):std::max(goal,wet-step);
        for(int k=0;k<3;++k)air[k]=m[4*k]*a.xyz[0]+m[4*k+1]*a.xyz[1]+m[4*k+2]*a.xyz[2]; // in the body's own axes
        power=std::sqrt(air[0]*air[0]+air[1]*air[1]+air[2]*air[2]);
    }
    static float soaked(int step){constexpr float s[4]={0,.4f,.72f,1.f};return s[std::clamp(step,0,3)];}
    // p: where the patch is, lay and flat: its own directions now (flat with its length in metres).
    void patch(int i,const Tip& h,const float* p,const float* lay,const float* flat){
        auto& t=tuft[i];
        if(live && dt>0){
            float v[3]{};
            if(t.seen){float gone=0;for(int k=0;k<3;++k){const float d=p[k]-t.at[k];gone+=d*d;v[k]=d/dt;}if(gone>.25f){v[0]=v[1]=v[2]=0;t=Tuft{};}}
            const float n0=std::max(power,1e-4f),blow=std::min(1.f,power*1.2f);
            // a gust reaches the parts one after the other, down the wind and down the body
            const double run=(p[0]*air[0]+p[1]*air[1]+p[2]*air[2])/n0*6.-p[2]*4.+i*.35;
            const float flap=float(.62*std::sin(clock*15.1-run*1.6)+.38*std::sin(clock*24.3-run*2.7)),swell=float(std::sin(clock*3.7-run)*.6+std::sin(clock*2.3-run*.7+1.)*.4);
            const float wave=1.f+gust*flap+.25f*swell;
            float goal[3],n=0,along=0,vlay=0,upwind=0;
            for(int k=0;k<3;++k){goal[k]=air[k]*airGain*wave-v[k]*swingGain;n+=goal[k]*goal[k];}
            n=std::sqrt(n);if(n>1.f)for(auto& g:goal)g/=n;
            for(int k=0;k<3;++k){along+=goal[k]*lay[k];vlay+=v[k]*lay[k];upwind+=air[k]*lay[k];}
            for(int k=0;k<3;++k)goal[k]-=along*lay[k]; // the lay has room of its own
            const float up=std::clamp(blow*(-.42f-.30f*swell-.55f*flap)+.35f*upwind-.22f*vlay,-1.f,1.f);
            const float om=6.2831853f*h.hz;const int parts=std::max(1,int(std::ceil(dt/.006f)));const float s=dt/float(parts);
            for(int q=0;q<parts;++q){
                for(int k=0;k<3;++k){t.rate[k]+=s*(om*om*(goal[k]-t.lean[k])-2.f*damp*om*t.rate[k]);t.lean[k]+=s*t.rate[k];}
                t.liftRate+=s*(om*om*(up-t.lift)-2.f*damp*om*t.liftRate);t.lift+=s*t.liftRate;
            }
            if(!(std::abs(t.lift)<8.f))t.lift=t.liftRate=0;else if(std::abs(t.lift)>1.f){t.lift=t.lift>0?1.f:-1.f;t.liftRate*=.5f;}
            n=0;for(int k=0;k<3;++k){t.at[k]=p[k];n+=t.lean[k]*t.lean[k];}
            n=std::sqrt(n);if(!(n<8.f))t=Tuft{};else if(n>1.f)for(int k=0;k<3;++k){t.lean[k]/=n;t.rate[k]*=.5f;}
            t.seen=true;
        }
        if(live){
            const float dry=1.f-.65f*wet; // wet fur is heavy and sticks
            float side=0,l=0;for(int k=0;k<3;++k)side+=t.lean[k]*lay[k]; // the body may have turned since
            for(int k=0;k<3;++k){out[i][k]=dry*((t.lean[k]-side*lay[k])*h.side+lay[k]*t.lift*(t.lift>0?h.fwd:h.back))+wet*flat[k];l+=out[i][k]*out[i][k];}
            l=std::sqrt(l);if(l>.03f)for(auto& x:out[i])x*=.03f/l;
            most=std::max(most,l);
        }
    }
};
